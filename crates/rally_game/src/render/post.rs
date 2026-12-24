//! Post-processing: the 3D view is rendered into an offscreen target, then bloomed
//! (emissive mask in alpha + soft luma knee), colour graded, vignetted and anti-aliased
//! (MSAA resolve when available, FXAA otherwise) onto the default framebuffer per viewport.
//!
//! `Quality::Max` adds ambient occlusion (half resolution) and sun shafts (quarter
//! resolution). Both read the scene depth, which `DepthCopy` resolves out of the multisampled
//! buffer; miniquad has no call for that, so it talks to GL directly.
use super::maxfx::PostView;
use super::shaders;
use macroquad::miniquad::*;

/// Per-biome cozy colour grade
#[derive(Clone, Copy, Debug)]
pub struct Grade {
    /// multiplier applied in the shadows (split toning)
    pub lift: [f32; 3],
    /// multiplier applied in the highlights
    pub gain: [f32; 3],
    pub saturation: f32,
    pub contrast: f32,
    pub vignette: f32,
    pub warmth: f32,
    pub bloom: f32,
    /// extra wide-halation amount
    pub softness: f32,
    pub exposure: f32,
    /// luma threshold for the bloom knee (bright sky, snow glints)
    pub threshold: f32,
    pub knee: f32,
}

impl Default for Grade {
    fn default() -> Self {
        Grade {
            lift: [0.97, 0.96, 1.03],
            gain: [1.03, 1.0, 0.96],
            saturation: 1.06,
            contrast: 1.04,
            vignette: 0.55,
            warmth: 0.5,
            bloom: 0.9,
            softness: 0.15,
            exposure: 1.0,
            threshold: 0.86,
            knee: 0.6,
        }
    }
}

#[repr(C)]
struct PassUniforms {
    rect: [f32; 4],
    texel: [f32; 4],
}

#[repr(C)]
struct CompositeUniforms {
    rect: [f32; 4],
    texel: [f32; 4],
    lift: [f32; 3],
    gain: [f32; 3],
    grade: [f32; 4],
    extra: [f32; 4],
    /// x speed streak amount
    motion: [f32; 4],
}

// (f32 arrays only: no padding between the two parts)
#[repr(C)]
struct CompositeUniformsMax {
    base: CompositeUniforms,
    /// xy sun in the viewport, z flare, w shaft strength
    sun: [f32; 4],
    /// rgb sun colour, w occlusion strength
    sun_c: [f32; 4],
}

#[repr(C)]
struct FxUniforms {
    rect: [f32; 4],
    texel: [f32; 4],
    proj: [f32; 4],
    bounds: [f32; 4],
}

/// Single-sample copy of the multisampled scene depth
struct DepthCopy {
    raw: gl::GLuint,
    fbo: gl::GLuint,
    scene_fbo: gl::GLuint,
    tex: TextureId,
}

impl DepthCopy {
    /// `None` when the driver can't resolve this depth format
    fn new(ctx: &mut dyn RenderingBackend, scene: RenderPass, w: u32, h: u32) -> Option<DepthCopy> {
        let mut raw = 0;
        let mut fbo = 0;
        let mut bound: gl::GLint = 0;
        let mut scene_fbo: gl::GLint = 0;
        ctx.begin_pass(Some(scene), PassAction::Nothing);
        unsafe {
            gl::glGetIntegerv(gl::GL_FRAMEBUFFER_BINDING, &mut scene_fbo);
        }
        ctx.end_render_pass();
        let ok = unsafe {
            while gl::glGetError() != 0 {}
            gl::glGetIntegerv(gl::GL_FRAMEBUFFER_BINDING, &mut bound);
            gl::glGenTextures(1, &mut raw);
            gl::glBindTexture(gl::GL_TEXTURE_2D, raw);
            // the very same sized format as miniquad's Depth32 renderbuffer: a depth blit
            // needs both sides to match
            gl::glTexImage2D(gl::GL_TEXTURE_2D, 0, gl::GL_DEPTH_COMPONENT32 as i32, w as i32, h as i32, 0, gl::GL_DEPTH_COMPONENT, gl::GL_FLOAT, std::ptr::null());
            for (k, v) in [(gl::GL_TEXTURE_MIN_FILTER, gl::GL_NEAREST), (gl::GL_TEXTURE_MAG_FILTER, gl::GL_NEAREST), (gl::GL_TEXTURE_WRAP_S, gl::GL_CLAMP_TO_EDGE), (gl::GL_TEXTURE_WRAP_T, gl::GL_CLAMP_TO_EDGE)] {
                gl::glTexParameteri(gl::GL_TEXTURE_2D, k, v as i32);
            }
            gl::glBindTexture(gl::GL_TEXTURE_2D, 0);
            gl::glGenFramebuffers(1, &mut fbo);
            gl::glBindFramebuffer(gl::GL_FRAMEBUFFER, fbo);
            gl::glFramebufferTexture2D(gl::GL_FRAMEBUFFER, gl::GL_DEPTH_ATTACHMENT, gl::GL_TEXTURE_2D, raw, 0);
            let none = [0u32]; // GL_NONE: depth only
            gl::glDrawBuffers(1, none.as_ptr());
            let complete = gl::glCheckFramebufferStatus(gl::GL_FRAMEBUFFER) == gl::GL_FRAMEBUFFER_COMPLETE;
            gl::glBindFramebuffer(gl::GL_FRAMEBUFFER, bound as u32);
            complete
        };
        // miniquad caches texture bindings; ours went behind its back
        ctx.commit_frame();
        let copy = DepthCopy { raw, fbo, scene_fbo: scene_fbo as u32, tex: TextureId::from_raw_id(RawId::OpenGl(raw)) };
        if ok {
            copy.resolve(w, h);
            if unsafe { gl::glGetError() } == 0 {
                return Some(copy);
            }
        }
        copy.delete();
        None
    }

    fn resolve(&self, w: u32, h: u32) {
        unsafe {
            let mut bound: gl::GLint = 0;
            gl::glGetIntegerv(gl::GL_FRAMEBUFFER_BINDING, &mut bound);
            gl::glBindFramebuffer(gl::GL_READ_FRAMEBUFFER, self.scene_fbo);
            gl::glBindFramebuffer(gl::GL_DRAW_FRAMEBUFFER, self.fbo);
            gl::glDisable(gl::GL_SCISSOR_TEST);
            gl::glBlitFramebuffer(0, 0, w as i32, h as i32, 0, 0, w as i32, h as i32, gl::GL_DEPTH_BUFFER_BIT, gl::GL_NEAREST);
            gl::glBindFramebuffer(gl::GL_FRAMEBUFFER, bound as u32);
        }
    }

    fn delete(self) {
        unsafe {
            gl::glDeleteFramebuffers(1, &self.fbo);
            gl::glDeleteTextures(1, &self.raw);
        }
    }
}

/// Targets of the Max effects
struct FxTargets {
    /// `None` without MSAA: the scene's own depth texture can be read directly
    depth: Option<DepthCopy>,
    ao: Target,
    ao2: Target,
    shafts: Target,
}

struct Target {
    tex: TextureId,
    pass: RenderPass,
    w: u32,
    h: u32,
}

impl Target {
    fn new(ctx: &mut dyn RenderingBackend, w: u32, h: u32) -> Target {
        let tex = ctx.new_render_texture(TextureParams { format: TextureFormat::RGBA8, width: w, height: h, min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, wrap: TextureWrap::Clamp, ..Default::default() });
        let pass = ctx.new_render_pass(tex, None);
        Target { tex, pass, w, h }
    }
    fn delete(self, ctx: &mut dyn RenderingBackend) {
        ctx.delete_render_pass(self.pass);
        ctx.delete_texture(self.tex);
    }
}

/// Size-dependent render targets
pub struct PostTargets {
    pub w: u32,
    pub h: u32,
    pub msaa: bool,
    /// colour attachment (MSAA renderbuffer when `msaa`)
    color: TextureId,
    depth: TextureId,
    /// resolved texture to sample (== color without MSAA)
    pub scene_tex: TextureId,
    resolve: Option<TextureId>,
    pub scene_pass: RenderPass,
    qa: Target,
    qb: Target,
    ea: Target,
    eb: Target,
    fx: Option<FxTargets>,
}

pub fn depth_format() -> TextureFormat {
    // 16-bit depth is far too coarse for a 0.25..2200 m frustum; desktop GL gets a float/24+ bit
    // buffer. GLES2 (Android later) only guarantees 16-bit depth textures.
    if cfg!(any(target_os = "android", target_arch = "wasm32")) { TextureFormat::Depth } else { TextureFormat::Depth32 }
}

impl PostTargets {
    pub fn new(ctx: &mut dyn RenderingBackend, w: u32, h: u32, want_msaa: bool, want_fx: bool) -> PostTargets {
        let msaa = want_msaa && ctx.info().features.resolve_attachments;
        let samples = if msaa { 4 } else { 1 };
        let color = ctx.new_render_texture(TextureParams { format: TextureFormat::RGBA8, width: w, height: h, min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, sample_count: samples, ..Default::default() });
        let depth = ctx.new_render_texture(TextureParams { format: depth_format(), width: w, height: h, min_filter: FilterMode::Nearest, mag_filter: FilterMode::Nearest, sample_count: samples, ..Default::default() });
        let (scene_tex, resolve, scene_pass) = if msaa {
            let r = ctx.new_render_texture(TextureParams { format: TextureFormat::RGBA8, width: w, height: h, min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..Default::default() });
            let pass = ctx.new_render_pass_mrt(&[color], Some(&[r]), Some(depth));
            (r, Some(r), pass)
        } else {
            (color, None, ctx.new_render_pass(color, Some(depth)))
        };
        let q = |d: u32| ((w / d).max(1), (h / d).max(1));
        let (qw, qh) = q(4);
        let (ew, eh) = q(8);
        let fx = if want_fx {
            let copy = if msaa { DepthCopy::new(ctx, scene_pass, w, h) } else { None };
            // without a readable depth buffer the effects stay off (see `finish`)
            let (aw, ah) = q(2);
            Some(FxTargets { depth: copy, ao: Target::new(ctx, aw, ah), ao2: Target::new(ctx, aw, ah), shafts: Target::new(ctx, qw, qh) })
        } else {
            None
        };
        PostTargets {
            w,
            h,
            msaa,
            color,
            depth,
            scene_tex,
            resolve,
            scene_pass,
            qa: Target::new(ctx, qw, qh),
            qb: Target::new(ctx, qw, qh),
            ea: Target::new(ctx, ew, eh),
            eb: Target::new(ctx, ew, eh),
            fx,
        }
    }

    /// Made for the Max effects
    pub fn has_fx(&self) -> bool {
        self.fx.is_some()
    }

    pub fn delete(self, ctx: &mut dyn RenderingBackend) {
        ctx.delete_render_pass(self.scene_pass);
        ctx.delete_texture(self.color);
        ctx.delete_texture(self.depth);
        if let Some(r) = self.resolve {
            ctx.delete_texture(r);
        }
        self.qa.delete(ctx);
        self.qb.delete(ctx);
        self.ea.delete(ctx);
        self.eb.delete(ctx);
        if let Some(f) = self.fx {
            if let Some(d) = f.depth {
                d.delete();
            }
            f.ao.delete(ctx);
            f.ao2.delete(ctx);
            f.shafts.delete(ctx);
        }
    }
}

/// Size-independent post pipelines
pub struct PostPipes {
    bright: Pipeline,
    down: Pipeline,
    blur: Pipeline,
    composite: Pipeline,
    quad_vb: BufferId,
    quad_ib: BufferId,
    max: Option<MaxPipes>,
    max_tried: bool,
}

struct MaxPipes {
    ao: Pipeline,
    ao_blur: Pipeline,
    shafts: Pipeline,
    composite: Pipeline,
    white: TextureId,
    black: TextureId,
}

fn fx_meta() -> ShaderMeta {
    let mut m = pass_meta();
    m.uniforms.uniforms.extend([UniformDesc::new("proj", UniformType::Float4), UniformDesc::new("bounds", UniformType::Float4)]);
    m
}

fn pass_meta() -> ShaderMeta {
    ShaderMeta {
        images: vec!["tex".to_string()],
        uniforms: UniformBlockLayout { uniforms: vec![UniformDesc::new("rect", UniformType::Float4), UniformDesc::new("texel", UniformType::Float4)] },
    }
}

fn composite_meta() -> ShaderMeta {
    ShaderMeta {
        images: vec!["scene".to_string(), "bloom1".to_string(), "bloom2".to_string()],
        uniforms: UniformBlockLayout {
            uniforms: vec![
                UniformDesc::new("rect", UniformType::Float4),
                UniformDesc::new("texel", UniformType::Float4),
                UniformDesc::new("lift", UniformType::Float3),
                UniformDesc::new("gain", UniformType::Float3),
                UniformDesc::new("grade", UniformType::Float4),
                UniformDesc::new("extra", UniformType::Float4),
                UniformDesc::new("motion", UniformType::Float4),
            ],
        },
    }
}

/// Screen rectangle in physical pixels, origin top-left
#[derive(Clone, Copy, Debug)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// 0..1 high-speed factor of this viewport's camera (speed streaks)
    pub speed: f32,
    /// camera and sun, for the Max effects
    pub cam: PostView,
}

/// A viewport's part of the scene target: uv rect (x, y, w, h)
fn uv_rect(vp: &PxRect, t: &PostTargets, scale: f32) -> [f32; 4] {
    let gl_y = t.h as i32 - (vp.y + vp.h);
    // the scene was drawn into the dynamic-resolution sub-rect; sample exactly that
    let (rx, ry, rw, rh) = super::dynres::scale_rect(vp.x, gl_y, vp.w, vp.h, scale);
    let (sw, sh) = (t.w as f32, t.h as f32);
    [rx as f32 / sw, ry as f32 / sh, rw as f32 / sw, rh as f32 / sh]
}

fn post_pipeline(ctx: &mut dyn RenderingBackend, fs: &str, meta: ShaderMeta) -> Result<Pipeline, String> {
    let sh = ctx.new_shader(ShaderSource::Glsl { vertex: shaders::POST_VS, fragment: fs }, meta).map_err(|e| format!("{e:?}"))?;
    Ok(ctx.new_pipeline(&[BufferLayout::default()], &[VertexAttribute::new("in_pos", VertexFormat::Float2)], sh, PipelineParams { depth_test: Comparison::Always, depth_write: false, ..Default::default() }))
}

impl PostPipes {
    pub fn new(ctx: &mut dyn RenderingBackend) -> PostPipes {
        let mk = |ctx: &mut dyn RenderingBackend, fs: &str, meta: ShaderMeta| post_pipeline(ctx, fs, meta).unwrap_or_else(|e| panic!("post shader compile failed: {e}"));
        let bright = mk(ctx, shaders::BRIGHT_FS, pass_meta());
        let down = mk(ctx, shaders::DOWN_FS, pass_meta());
        let blur = mk(ctx, shaders::BLUR_FS, pass_meta());
        let composite = mk(ctx, shaders::COMPOSITE_FS, composite_meta());
        let verts: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];
        let idx: [u16; 6] = [0, 1, 2, 0, 2, 3];
        let quad_vb = ctx.new_buffer(BufferType::VertexBuffer, BufferUsage::Immutable, BufferSource::slice(&verts));
        let quad_ib = ctx.new_buffer(BufferType::IndexBuffer, BufferUsage::Immutable, BufferSource::slice(&idx));
        PostPipes { bright, down, blur, composite, quad_vb, quad_ib, max: None, max_tried: false }
    }

    /// Compile the Max effects (once). After an error Max runs without them.
    pub fn prepare_max(&mut self, ctx: &mut dyn RenderingBackend) -> Result<(), String> {
        if self.max_tried {
            return Ok(());
        }
        self.max_tried = true;
        let mut cm = composite_meta();
        cm.images.extend(["occlusion".to_string(), "shafts".to_string()]);
        cm.uniforms.uniforms.extend([UniformDesc::new("sun", UniformType::Float4), UniformDesc::new("sun_c", UniformType::Float4)]);
        self.max = Some(MaxPipes {
            ao: post_pipeline(ctx, shaders::AO_FS, fx_meta())?,
            ao_blur: post_pipeline(ctx, shaders::AO_BLUR_FS, pass_meta())?,
            shafts: post_pipeline(ctx, shaders::SHAFTS_FS, fx_meta())?,
            composite: post_pipeline(ctx, shaders::COMPOSITE_FS_MAX, cm)?,
            white: ctx.new_texture_from_rgba8(1, 1, &[255; 4]),
            black: ctx.new_texture_from_rgba8(1, 1, &[0, 0, 0, 255]),
        });
        Ok(())
    }

    pub fn has_max(&self) -> bool {
        self.max.is_some()
    }

    /// Ambient occlusion and sun shafts of every viewport. False = no depth to work from.
    fn run_fx(&self, ctx: &mut dyn RenderingBackend, t: &PostTargets, m: &MaxPipes, fx: &FxTargets, viewports: &[PxRect], scale: f32) -> bool {
        let depth = match (&fx.depth, t.msaa) {
            (Some(d), _) => {
                d.resolve(t.w, t.h);
                d.tex
            }
            (None, false) => t.depth,
            (None, true) => return false,
        };
        let (sw, sh) = (t.w as f32, t.h as f32);
        for vp in viewports {
            let r = uv_rect(vp, t, scale);
            let bounds = [r[0] + 0.5 / sw, r[1] + 0.5 / sh, r[0] + r[2] - 0.5 / sw, r[1] + r[3] - 0.5 / sh];
            let c = &vp.cam;
            let u = FxUniforms { rect: r, texel: [1.0 / sw, 1.0 / sh, c.proj[2], c.proj[3]], proj: [c.proj[0], c.proj[1], r[2], r[3]], bounds };
            self.run_part(ctx, &m.ao, depth, &fx.ao, &u);
            if c.shafts > 0.003 {
                let s = c.sun_color;
                let u = FxUniforms { rect: r, texel: [c.sun[0], c.sun[1], vp.w as f32 / vp.h.max(1) as f32, c.shafts], proj: [s[0], s[1], s[2], 0.0], bounds };
                self.run_part(ctx, &m.shafts, depth, &fx.shafts, &u);
            }
        }
        let (aw, ah) = (fx.ao.w as f32, fx.ao.h as f32);
        self.run(ctx, &m.ao_blur, fx.ao.tex, &fx.ao2, [1.0 / aw, 0.0, 0.0, 0.0]);
        self.run(ctx, &m.ao_blur, fx.ao2.tex, &fx.ao, [0.0, 1.0 / ah, 0.0, 0.0]);
        true
    }

    /// Run a full-screen effect over one viewport's part of `dst`
    fn run_part(&self, ctx: &mut dyn RenderingBackend, pipe: &Pipeline, src: TextureId, dst: &Target, u: &FxUniforms) {
        let (w, h) = (dst.w as f32, dst.h as f32);
        let (x0, y0) = ((u.rect[0] * w).round() as i32, (u.rect[1] * h).round() as i32);
        let (x1, y1) = (((u.rect[0] + u.rect[2]) * w).round() as i32, ((u.rect[1] + u.rect[3]) * h).round() as i32);
        ctx.begin_pass(Some(dst.pass), PassAction::Nothing);
        ctx.apply_viewport(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1));
        ctx.apply_scissor_rect(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1));
        ctx.apply_pipeline(pipe);
        ctx.apply_bindings(&Bindings { vertex_buffers: vec![self.quad_vb], index_buffer: self.quad_ib, images: vec![src] });
        ctx.apply_uniforms(UniformsSource::table(u));
        ctx.draw(0, 6, 1);
        ctx.end_render_pass();
    }

    fn run(&self, ctx: &mut dyn RenderingBackend, pipe: &Pipeline, src: TextureId, dst: &Target, texel: [f32; 4]) {
        ctx.begin_pass(Some(dst.pass), PassAction::Nothing);
        ctx.apply_viewport(0, 0, dst.w as i32, dst.h as i32);
        ctx.apply_scissor_rect(0, 0, dst.w as i32, dst.h as i32);
        ctx.apply_pipeline(pipe);
        ctx.apply_bindings(&Bindings { vertex_buffers: vec![self.quad_vb], index_buffer: self.quad_ib, images: vec![src] });
        ctx.apply_uniforms(UniformsSource::table(&PassUniforms { rect: [0.0, 0.0, 1.0, 1.0], texel }));
        ctx.draw(0, 6, 1);
        ctx.end_render_pass();
    }

    /// Bloom chain over the whole scene target, then composite each viewport to the screen.
    pub fn finish(&self, ctx: &mut dyn RenderingBackend, t: &PostTargets, viewports: &[PxRect], grade: &Grade, time: f32, scale: f32) {
        let (sw, sh) = (t.w as f32, t.h as f32);
        // bright pass: full -> 1/4 (4 bilinear taps cover a 4x4 block)
        self.run(ctx, &self.bright, t.scene_tex, &t.qa, [1.0 / sw, 1.0 / sh, grade.threshold, grade.knee]);
        let (qw, qh) = (t.qa.w as f32, t.qa.h as f32);
        self.run(ctx, &self.blur, t.qa.tex, &t.qb, [1.0 / qw, 0.0, 0.0, 0.0]);
        self.run(ctx, &self.blur, t.qb.tex, &t.qa, [0.0, 1.0 / qh, 0.0, 0.0]);
        // wide level: 1/4 -> 1/8, blurred twice for a soft halo
        self.run(ctx, &self.down, t.qa.tex, &t.ea, [0.5 / qw, 0.5 / qh, 0.0, 0.0]);
        let (ew, eh) = (t.ea.w as f32, t.ea.h as f32);
        for _ in 0..2 {
            self.run(ctx, &self.blur, t.ea.tex, &t.eb, [1.0 / ew, 0.0, 0.0, 0.0]);
            self.run(ctx, &self.blur, t.eb.tex, &t.ea, [0.0, 1.0 / eh, 0.0, 0.0]);
        }
        let max = self.max.as_ref().zip(t.fx.as_ref());
        let fx_ok = !super::debug::debug_skip("fx") && max.is_some_and(|(m, fx)| self.run_fx(ctx, t, m, fx, viewports, scale));
        // composite
        ctx.begin_default_pass(PassAction::Nothing);
        ctx.apply_pipeline(max.map_or(&self.composite, |(m, _)| &m.composite));
        for vp in viewports {
            let gl_y = t.h as i32 - (vp.y + vp.h);
            ctx.apply_viewport(vp.x, gl_y, vp.w, vp.h);
            ctx.apply_scissor_rect(vp.x, gl_y, vp.w, vp.h);
            let c = &vp.cam;
            let mut images = vec![t.scene_tex, t.qa.tex, t.ea.tex];
            if let Some((m, fx)) = max {
                images.push(if fx_ok { fx.ao.tex } else { m.white });
                images.push(if fx_ok && c.shafts > 0.003 { fx.shafts.tex } else { m.black });
            }
            ctx.apply_bindings(&Bindings { vertex_buffers: vec![self.quad_vb], index_buffer: self.quad_ib, images });
            let u = CompositeUniforms {
                rect: uv_rect(vp, t, scale),
                texel: [1.0 / sw, 1.0 / sh, if t.msaa { 0.0 } else { 1.0 }, grade.bloom],
                lift: grade.lift,
                gain: grade.gain,
                grade: [grade.saturation, grade.contrast, grade.vignette, grade.warmth],
                extra: [vp.w as f32 / vp.h.max(1) as f32, grade.softness, time, grade.exposure],
                motion: [vp.speed, 0.0, 0.0, 0.0],
            };
            if max.is_some() {
                let s = c.sun_color;
                ctx.apply_uniforms(UniformsSource::table(&CompositeUniformsMax { base: u, sun: [c.sun[0], c.sun[1], c.flare, 0.55], sun_c: [s[0], s[1], s[2], 0.85] }));
            } else {
                ctx.apply_uniforms(UniformsSource::table(&u));
            }
            ctx.draw(0, 6, 1);
        }
        ctx.end_render_pass();
    }
}
