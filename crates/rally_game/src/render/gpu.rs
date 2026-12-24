//! Thin layer over miniquad: the lit/fogged/shadowed vertex-colour world shader (opaque,
//! alpha-blended and overlay pipelines), sky + water + shadow-depth pipelines, static GPU
//! meshes with bounding boxes for frustum culling, a streaming buffer for dynamic geometry,
//! and the frame structure for shadow map + offscreen scene + post-processing.
//!
//! Frame flow for the race view (see `game::RaceSession::draw_3d`):
//! `begin_frame` -> per viewport { `begin_shadow` .. casters .. `end_shadow`,
//! `begin_scene` .. world .. `end_scene` } -> `finish_frame` (bloom/grade/composite to screen).
//! `begin_3d`/`end_3d` still draw straight to the screen (menus, car preview).
//!
//! `Quality::Max` swaps in a second set of world/sky/water programs (`MaxGpu`) and adds two
//! passes per viewport: a cached far shadow cascade (`begin_far_shadow`) and the mirrored
//! scene for water (`begin_mirror`). If any of its shaders fails to compile, the frame falls
//! back to High.
use super::mesh::{MeshBuilder, Vertex};
use super::post::{Grade, PostPipes, PostTargets, PxRect};
use super::perf::{self, Sec};
use super::shaders;
use super::maxfx::{self, PostView};
use super::shadow::{far_light_view, light_view, ShadowMap, FAR_SHADOW_DEPTH, FAR_SHADOW_RADIUS, FAR_SHADOW_STEP, SHADOW_RADIUS};
use super::quality::Quality;
use macroquad::math::{Mat4, Vec3, Vec4};
use macroquad::miniquad::*;
use macroquad::window::get_internal_gl;

/// World shader uniforms (order must match `meta()`)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Uniforms {
    pub view_proj: Mat4,
    pub model: Mat4,
    pub shadow_mat: Mat4,
    pub sun_dir: [f32; 3],
    pub sun_color: [f32; 3],
    pub sky_amb: [f32; 3],
    pub ground_amb: [f32; 3],
    pub fog_color: [f32; 3],
    pub fog_sun: [f32; 3],
    pub cam_pos: [f32; 3],
    pub tint: [f32; 4],
    pub params: [f32; 4],
    pub params2: [f32; 4],
    pub params3: [f32; 4],
    pub params4: [f32; 4],
    /// x snow cover, y wetness, z lightning flash, w overcast
    pub params5: [f32; 4],
    /// x light count, y night
    pub params6: [f32; 4],
    /// per light: xyz position, w range
    pub light_pos: [[f32; 4]; MAX_LIGHTS],
    /// per light: xyz direction, w cos outer
    pub light_dir: [[f32; 4]; MAX_LIGHTS],
    /// per light: rgb colour * intensity, w cos inner
    pub light_col: [[f32; 4]; MAX_LIGHTS],
}

fn meta() -> ShaderMeta {
    ShaderMeta {
        images: vec!["shadow_map".to_string()],
        uniforms: UniformBlockLayout {
            uniforms: vec![
                UniformDesc::new("view_proj", UniformType::Mat4),
                UniformDesc::new("model", UniformType::Mat4),
                UniformDesc::new("shadow_mat", UniformType::Mat4),
                UniformDesc::new("sun_dir", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("sky_amb", UniformType::Float3),
                UniformDesc::new("ground_amb", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float3),
                UniformDesc::new("fog_sun", UniformType::Float3),
                UniformDesc::new("cam_pos", UniformType::Float3),
                UniformDesc::new("tint", UniformType::Float4),
                UniformDesc::new("params", UniformType::Float4),
                UniformDesc::new("params2", UniformType::Float4),
                UniformDesc::new("params3", UniformType::Float4),
                UniformDesc::new("params4", UniformType::Float4),
                UniformDesc::new("params5", UniformType::Float4),
                UniformDesc::new("params6", UniformType::Float4),
                UniformDesc::new("light_pos", UniformType::Float4).array(MAX_LIGHTS),
                UniformDesc::new("light_dir", UniformType::Float4).array(MAX_LIGHTS),
                UniformDesc::new("light_col", UniformType::Float4).array(MAX_LIGHTS),
            ],
        },
    }
}

/// `base` without its alignment padding, followed by the uniforms a Max program adds. (Mat4 is
/// 16-byte aligned, so the plain blocks end in padding that miniquad would read as data.)
fn with_extra<T, const N: usize>(base: &T, used_bytes: usize, extra: &[f32]) -> [f32; N] {
    let n = used_bytes / 4;
    assert!(n + extra.len() == N && used_bytes <= std::mem::size_of::<T>());
    let mut out = [0.0f32; N];
    // SAFETY: every uniform block is repr(C) and made of f32s only up to `used_bytes`
    out[..n].copy_from_slice(unsafe { std::slice::from_raw_parts(base as *const T as *const f32, n) });
    out[n..].copy_from_slice(extra);
    out
}

const WORLD_BYTES: usize = std::mem::offset_of!(Uniforms, light_col) + MAX_LIGHTS * 16;
/// mat4 shadow_mat2, vec4 sky_a, sky_b, maxp
const WORLD_EXTRA: usize = 16 + 12;
const WATER_BYTES: usize = std::mem::offset_of!(WaterUniforms, params) + 16;

fn meta_max() -> ShaderMeta {
    let mut m = meta();
    m.images.extend(["shadow_far".to_string(), "noise_tex".to_string()]);
    m.uniforms.uniforms.extend([
        UniformDesc::new("shadow_mat2", UniformType::Mat4),
        UniformDesc::new("sky_a", UniformType::Float4),
        UniformDesc::new("sky_b", UniformType::Float4),
        UniformDesc::new("maxp", UniformType::Float4),
    ]);
    m
}

#[repr(C)]
struct ShadowUniforms {
    view_proj: Mat4,
    model: Mat4,
    params: [f32; 4],
}

fn shadow_meta() -> ShaderMeta {
    ShaderMeta {
        images: vec![],
        uniforms: UniformBlockLayout {
            uniforms: vec![UniformDesc::new("view_proj", UniformType::Mat4), UniformDesc::new("model", UniformType::Mat4), UniformDesc::new("params", UniformType::Float4)],
        },
    }
}

#[repr(C)]
struct SkyUniforms {
    view_proj: Mat4,
    model: Mat4,
    sky_top: [f32; 3],
    sky_horizon: [f32; 3],
    fog_color: [f32; 3],
    sun_dir: [f32; 3],
    sun_color: [f32; 3],
    params: [f32; 4],
    /// x overcast, y lightning flash, z precipitation
    params2: [f32; 4],
    /// x aurora strength
    params3: [f32; 4],
}

fn sky_meta() -> ShaderMeta {
    ShaderMeta {
        images: vec![],
        uniforms: UniformBlockLayout {
            uniforms: vec![
                UniformDesc::new("view_proj", UniformType::Mat4),
                UniformDesc::new("model", UniformType::Mat4),
                UniformDesc::new("sky_top", UniformType::Float3),
                UniformDesc::new("sky_horizon", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float3),
                UniformDesc::new("sun_dir", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("params", UniformType::Float4),
                UniformDesc::new("params2", UniformType::Float4),
                UniformDesc::new("params3", UniformType::Float4),
            ],
        },
    }
}

#[repr(C)]
struct WaterUniforms {
    view_proj: Mat4,
    sun_dir: [f32; 3],
    sun_color: [f32; 3],
    sky_color: [f32; 3],
    fog_color: [f32; 3],
    fog_sun: [f32; 3],
    cam_pos: [f32; 3],
    shallow: [f32; 3],
    params: [f32; 4],
}

fn water_meta() -> ShaderMeta {
    ShaderMeta {
        images: vec![],
        uniforms: UniformBlockLayout {
            uniforms: vec![
                UniformDesc::new("view_proj", UniformType::Mat4),
                UniformDesc::new("sun_dir", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("sky_color", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float3),
                UniformDesc::new("fog_sun", UniformType::Float3),
                UniformDesc::new("cam_pos", UniformType::Float3),
                UniformDesc::new("shallow", UniformType::Float3),
                UniformDesc::new("params", UniformType::Float4),
            ],
        },
    }
}

fn water_meta_max() -> ShaderMeta {
    let mut m = water_meta();
    m.images.extend(["reflection".to_string(), "noise_tex".to_string()]);
    m.uniforms.uniforms.push(UniformDesc::new("refl", UniformType::Float4));
    m
}

pub struct GpuChunk {
    pub vb: BufferId,
    pub ib: BufferId,
    pub count: i32,
    pub min: Vec3,
    pub max: Vec3,
}

pub struct GpuMesh {
    pub chunks: Vec<GpuChunk>,
}

/// Lighting / fog environment for a frame
#[derive(Clone, Copy, Debug)]
pub struct Environment {
    pub sun_dir: Vec3,
    pub sun_color: [f32; 3],
    /// sky (upper hemisphere) ambient; the ground bounce is derived from it
    pub ambient: [f32; 3],
    pub fog_color: [f32; 3],
    pub fog_density: f32,
    pub time: f32,
    /// 0 = day .. 1 = night (headlights on, stars, dark weather)
    pub night: f32,
    /// 0..1 northern lights in the night sky (taiga nights)
    pub aurora: f32,
}

/// Maximum dynamic lights per draw (headlights at night)
pub const MAX_LIGHTS: usize = 10;

/// A spot light (car headlamp). Intensity is baked into `color`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpotLight {
    pub pos: Vec3,
    pub dir: Vec3,
    pub color: [f32; 3],
    /// distance where the light has faded out (m)
    pub range: f32,
    /// cosine of the full-brightness cone half-angle
    pub cos_inner: f32,
    /// cosine of the cone edge
    pub cos_outer: f32,
}

impl Environment {
    /// Warm ground bounce for hemisphere ambient
    pub fn ground_ambient(&self) -> [f32; 3] {
        let a = self.ambient;
        [a[0] * 0.92, a[1] * 0.82, a[2] * 0.66]
    }

    /// Fog colour looking towards the sun (warm forward scattering)
    pub fn fog_sun(&self) -> [f32; 3] {
        let f = self.fog_color;
        let s = self.sun_color;
        [(f[0] * 0.75 + s[0] * 0.3).min(1.0), (f[1] * 0.75 + s[1] * 0.24).min(1.0), (f[2] * 0.8 + s[2] * 0.1).min(1.0)]
    }
}

/// Weather as the renderer sees it for one viewport (all 0 = clear). Set per viewport with
/// `Gpu::set_weather`; every draw (world, fx, cars, sky, water) then uses the adjusted
/// lighting/fog, so weather blends smoothly with each player's own position.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherLook {
    /// 0..1 cloud cover: dimmer & cooler sun, softer shadows, grey sky
    pub overcast: f32,
    /// 0..1 extra fog
    pub fog: f32,
    /// 0..1 rain / snowfall intensity (darker clouds)
    pub precip: f32,
    /// 0..1 wet surfaces (terrain/props; roads are baked)
    pub wetness: f32,
    /// 0..1 fresh snow cover on upward faces (snowfall)
    pub snow: f32,
    /// 0..1 lightning flash brightness this frame
    pub flash: f32,
    /// fog tints towards dusty sand instead of grey (desert haze)
    pub dusty: bool,
    /// Roads get wet in the shader too (time-based weather: the baked road is dry)
    pub wet_roads: bool,
    /// 0..1 the viewer's high beams reach through the rain at night (thins the fog a little,
    /// so high beam shows more of the road than low beam in a downpour)
    pub beam: f32,
}

/// How much of the fog a full high beam cuts through (0.3 = ~40% further in a downpour)
pub const HIGH_BEAM_FOG_CUT: f32 = 0.3;

impl WeatherLook {
    pub fn is_clear(&self) -> bool {
        *self == WeatherLook::default()
    }

    /// Lighting/fog environment under this weather
    pub fn apply(&self, env: &Environment) -> Environment {
        if self.is_clear() {
            return *env;
        }
        let mix3 = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
        let mut e = *env;
        let oc = self.overcast.clamp(0.0, 1.0);
        let dim = 1.0 - 0.68 * oc;
        let cool = mix3([1.0, 1.0, 1.0], [0.9, 0.95, 1.05], oc);
        e.sun_color = [env.sun_color[0] * dim * cool[0], env.sun_color[1] * dim * cool[1], env.sun_color[2] * dim * cool[2]];
        // diffuse skylight: flatter, slightly brighter ambient so overcast stays cosy, not gloomy
        // at night the clouds and murk are lit by the moon only
        let dark = 1.0 - 0.9 * env.night;
        let dk = |c: [f32; 3]| [c[0] * dark, c[1] * dark, c[2] * (dark * 1.1).min(1.0)];
        let sky_light = dk(mix3([0.66, 0.68, 0.74], [0.50, 0.52, 0.58], self.precip));
        e.ambient = mix3(env.ambient, sky_light, oc * 0.75);
        let grey = if self.dusty {
            [0.86, 0.74, 0.58]
        } else if self.snow > 0.0 {
            mix3([0.74, 0.77, 0.82], [0.86, 0.88, 0.92], self.snow)
        } else {
            mix3([0.72, 0.75, 0.80], [0.56, 0.59, 0.64], self.precip)
        };
        let grey = dk(grey);
        let murk = (self.fog * 0.95 + oc * 0.5 + self.precip * 0.3).min(1.0);
        e.fog_color = mix3(env.fog_color, grey, murk);
        // beyond ~0.85 the fog closes in hard: ~25 m at 1 (a race by memory)
        let thick = ((self.fog - 0.85) / 0.15).clamp(0.0, 1.0);
        let thick = thick * thick * (3.0 - 2.0 * thick);
        // (an absolute floor: circuits have much clearer base air than rally stages)
        e.fog_density = (env.fog_density * (1.0 + 7.5 * self.fog + 1.8 * self.precip + 16.0 * thick)).max(0.1 * thick);
        e.fog_density *= 1.0 - HIGH_BEAM_FOG_CUT * self.beam.clamp(0.0, 1.0);
        if self.flash > 0.0 {
            let f = self.flash;
            e.ambient = [e.ambient[0] + 0.55 * f, e.ambient[1] + 0.57 * f, e.ambient[2] + 0.65 * f];
            e.fog_color = mix3(e.fog_color, [0.85, 0.87, 0.95], f * 0.35);
        }
        e
    }

    /// Sky gradient under this weather
    pub fn sky(&self, env_w: &Environment, top: [f32; 3], horizon: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        let mix3 = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
        let oc = self.overcast.clamp(0.0, 1.0);
        let dark = 1.0 - 0.92 * env_w.night;
        let top_oc = mix3([0.55, 0.59, 0.66], [0.36, 0.39, 0.45], self.precip).map(|c| c * dark);
        let t = mix3(top, top_oc, oc);
        let h = mix3(horizon, env_w.fog_color, (oc * 0.85 + self.fog * 0.6).min(1.0));
        // thick fog: no sky at all, just the murk
        let m = self.murk();
        (mix3(t, env_w.fog_color, m), mix3(h, env_w.fog_color, m))
    }

    /// 0..1 how far fog has closed in beyond normal fog (thick fog / cloudburst spray):
    /// hides the far hills and the sky too
    pub fn murk(&self) -> f32 {
        let t = ((self.fog - 0.8) / 0.2).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// View matrices for one viewport
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub view: Mat4,
    pub proj: Mat4,
    pub view_proj: Mat4,
    pub eye: Vec3,
    /// Frustum planes (xyz normal, w distance), pointing inward
    pub planes: [Vec4; 6],
}

impl View {
    pub fn new(view: Mat4, proj: Mat4, eye: Vec3) -> View {
        let vp = proj * view;
        let r0 = vp.row(0);
        let r1 = vp.row(1);
        let r2 = vp.row(2);
        let r3 = vp.row(3);
        let mut planes = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r3 + r2, r3 - r2];
        for p in planes.iter_mut() {
            let l = p.truncate().length();
            *p /= l;
        }
        View { view, proj, view_proj: vp, eye, planes }
    }

    pub fn aabb_visible(&self, min: Vec3, max: Vec3) -> bool {
        for p in &self.planes {
            let v = Vec3::new(if p.x > 0.0 { max.x } else { min.x }, if p.y > 0.0 { max.y } else { min.y }, if p.z > 0.0 { max.z } else { min.z });
            if p.truncate().dot(v) + p.w < 0.0 {
                return false;
            }
        }
        true
    }

    pub fn sphere_visible(&self, c: Vec3, r: f32) -> bool {
        self.planes.iter().all(|p| p.truncate().dot(c) + p.w > -r)
    }

    /// Camera forward direction (inward normal of the near plane)
    pub fn forward(&self) -> Vec3 {
        self.planes[4].truncate().normalize_or_zero()
    }
}

/// What a surface is made of; only the Max programs look at it (grain, leaves, clear coat)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Material {
    #[default]
    Plain,
    Ground,
    Road,
    /// scenery: everything that sways in the wind is treated as leaves
    Props,
    Paint,
    Glass,
}

/// Draw style flags. Construct with `..Default::default()` — new fields get added over time.
#[derive(Clone, Copy, Debug)]
pub struct DrawParams {
    /// Colour multiplier. With `unlit = 1`, values > 1 are emissive and bloom (brake lights).
    pub tint: [f32; 4],
    pub unlit: f32,
    pub rim: f32,
    pub fog: bool,
    /// Specular glint strength (0 = matte; ~0.6 car paint)
    pub gloss: f32,
    /// Darken towards the bottom of the mesh in model space: (y_bottom, y_top); equal = off
    pub ao_y: [f32; 2],
    /// Pull towards the camera in clip space (road decals): ~1e-5
    pub depth_bias: f32,
    /// Rendered into the sun shadow map (opaque draws only)
    pub cast_shadow: bool,
    /// Samples the sun shadow map
    pub receive_shadow: bool,
    /// Skip chunks farther than this from the eye (0 = no limit)
    pub cull_dist: f32,
    /// Opaque meshes only: vertex alpha encodes gloss (255 = matte) instead of wind sway.
    /// Used by the road (ice sheen, mud puddles).
    pub vertex_gloss: bool,
    /// Upper limit for the fog amount (0 = none); for distant scenery with baked haze
    pub fog_max: f32,
    pub material: Material,
}

impl Default for DrawParams {
    fn default() -> Self {
        DrawParams { tint: [1.0; 4], unlit: 0.0, rim: 0.0, fog: true, gloss: 0.0, ao_y: [0.0, 0.0], depth_bias: 0.0, cast_shadow: true, receive_shadow: true, cull_dist: 0.0, vertex_gloss: false, fog_max: 0.0, material: Material::Plain }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// default framebuffer (window MSAA)
    Screen,
    /// offscreen scene target (post-processing on)
    Scene,
    /// shadow depth pass
    Shadow,
    /// mirrored scene for water (Max)
    Mirror,
}

struct ShadowState {
    mat: Mat4,
    texel_uv: f32,
    texel_world: f32,
    depth_bias: f32,
}

/// A viewport's far shadow cascade. The scenery in it stands still, so it is only redrawn
/// once the camera has moved `FAR_SHADOW_STEP` metres.
struct FarShadow {
    map: ShadowMap,
    mat: Mat4,
    center: Vec3,
    sun: Vec3,
    /// which scene it shows (0 = nothing yet)
    key: u64,
}

struct Mirror {
    color: TextureId,
    depth: TextureId,
    pass: RenderPass,
    w: u32,
    h: u32,
}

impl Mirror {
    fn new(ctx: &mut dyn RenderingBackend, w: u32, h: u32) -> Mirror {
        let color = ctx.new_render_texture(TextureParams { format: TextureFormat::RGBA8, width: w, height: h, min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..Default::default() });
        let depth = ctx.new_render_texture(TextureParams { format: super::post::depth_format(), width: w, height: h, min_filter: FilterMode::Nearest, mag_filter: FilterMode::Nearest, ..Default::default() });
        let pass = ctx.new_render_pass(color, Some(depth));
        Mirror { color, depth, pass, w, h }
    }
    fn delete(self, ctx: &mut dyn RenderingBackend) {
        ctx.delete_render_pass(self.pass);
        ctx.delete_texture(self.color);
        ctx.delete_texture(self.depth);
    }
}

/// Everything only `Quality::Max` needs; created the first time it is chosen
struct MaxGpu {
    opaque: Pipeline,
    alpha: Pipeline,
    overlay: Pipeline,
    sky: Pipeline,
    water: Pipeline,
    noise: TextureId,
    /// per viewport
    far: Vec<Option<FarShadow>>,
    /// the cascade the current viewport samples
    far_now: Option<usize>,
    mirror: Option<Mirror>,
    /// the mirror image belongs to the viewport being drawn
    mirror_ready: bool,
}

pub struct Gpu {
    max: Option<MaxGpu>,
    /// a Max shader failed on this driver: Max looks like High
    max_broken: bool,
    /// weather-adjusted sky of the current viewport (what glossy surfaces mirror)
    sky_now: ([f32; 3], [f32; 3]),
    /// 0..1 fair-weather cloud cover for Max's drawn sky
    cloud_cover: f32,
    post_view: PostView,
    /// current scene viewport in target pixels
    scene_rect: (i32, i32, i32, i32),
    pub opaque: Pipeline,
    pub alpha: Pipeline,
    /// Alpha-blended, no depth test (overlays)
    pub overlay: Pipeline,
    shadow_pipe: Pipeline,
    sky_pipe: Pipeline,
    water_pipe: Pipeline,
    stream: StreamRing,
    stream_cap: usize,
    white: TextureId,
    target: Target,
    shadow_map: Option<ShadowMap>,
    shadow: Option<ShadowState>,
    light_vp: Mat4,
    post_pipes: Option<PostPipes>,
    post: Option<PostTargets>,
    /// MSAA was requested but the offscreen target failed; stick to FXAA
    msaa_broken: bool,
    frame_viewports: Vec<PxRect>,
    frame_quality: Quality,
    /// dynamic resolution controller + scale used for this frame's scene viewports
    pub dynres: super::dynres::DynRes,
    frame_scale: f32,
    /// when false, no draw samples the shadow map (e.g. volumetric fx particles)
    shadow_receive: bool,
    /// weather for the viewport being drawn
    weather: WeatherLook,
    /// high-speed factor for the next `begin_scene` (speed streaks in post)
    view_speed: f32,
    /// dynamic lights for the viewport being drawn (headlights at night)
    lights: Vec<SpotLight>,
}

pub const STREAM_VERTS: usize = 60_000;
/// Small stream buffers (most dynamic draws: shadows, ribbons, small fx batches)
const SMALL_STREAM_VERTS: usize = 4096;
const SMALL_STREAM_N: usize = 48;
const LARGE_STREAM_N: usize = 10;

/// Rings of streaming vertex/index buffers. Every `draw_dynamic` takes the next buffer of the
/// right size class instead of overwriting one shared buffer, so the driver never has to wait
/// for (or copy) a buffer that earlier draws in the same frame are still reading.
struct StreamRing {
    small: Vec<(BufferId, BufferId)>,
    large: Vec<(BufferId, BufferId)>,
    si: usize,
    li: usize,
}

impl StreamRing {
    fn new(ctx: &mut dyn RenderingBackend) -> StreamRing {
        let mk = |ctx: &mut dyn RenderingBackend, verts: usize| {
            (
                ctx.new_buffer(BufferType::VertexBuffer, BufferUsage::Stream, BufferSource::empty::<Vertex>(verts)),
                ctx.new_buffer(BufferType::IndexBuffer, BufferUsage::Stream, BufferSource::empty::<u16>(verts * 2)),
            )
        };
        StreamRing {
            small: (0..SMALL_STREAM_N).map(|_| mk(ctx, SMALL_STREAM_VERTS)).collect(),
            large: (0..LARGE_STREAM_N).map(|_| mk(ctx, STREAM_VERTS)).collect(),
            si: 0,
            li: 0,
        }
    }

    fn next(&mut self, verts: usize, indices: usize) -> (BufferId, BufferId) {
        if super::debug::perf_legacy() {
            return self.large[0];
        }
        if verts <= SMALL_STREAM_VERTS && indices <= SMALL_STREAM_VERTS * 2 {
            self.si = (self.si + 1) % self.small.len();
            self.small[self.si]
        } else {
            self.li = (self.li + 1) % self.large.len();
            self.large[self.li]
        }
    }
}

/// miniquad 0.4 only enables GL_DEPTH_TEST for pipelines that also write depth; transparent
/// pipelines still need depth testing (without writing), so re-enable it by hand.
fn force_depth_test() {
    unsafe {
        use macroquad::miniquad::gl;
        gl::glEnable(gl::GL_DEPTH_TEST);
        gl::glDepthFunc(gl::GL_LEQUAL);
        gl::glDepthMask(0);
    }
}

fn depth_mask_on() {
    unsafe {
        macroquad::miniquad::gl::glDepthMask(1);
    }
}

fn ctx() -> &'static mut dyn RenderingBackend {
    unsafe { get_internal_gl().quad_context }
}

fn world_attrs() -> [VertexAttribute; 3] {
    [VertexAttribute::new("in_pos", VertexFormat::Float3), VertexAttribute::new("in_normal", VertexFormat::Float3), VertexAttribute::new("in_color", VertexFormat::Byte4)]
}

/// The opaque / alpha / overlay pipelines of a world program
fn world_pipelines(ctx: &mut dyn RenderingBackend, shader: ShaderId) -> [Pipeline; 3] {
    let layout = [BufferLayout::default()];
    let attrs = world_attrs();
    let opaque = ctx.new_pipeline(&layout, &attrs, shader, PipelineParams { depth_test: Comparison::LessOrEqual, depth_write: true, cull_face: CullFace::Nothing, ..Default::default() });
    let blend = Some(BlendState::new(Equation::Add, BlendFactor::Value(BlendValue::SourceAlpha), BlendFactor::OneMinusValue(BlendValue::SourceAlpha)));
    // keep destination alpha (it carries the bloom mask in the scene target)
    let keep_alpha = Some(BlendState::new(Equation::Add, BlendFactor::Zero, BlendFactor::One));
    let mut blended = |depth_test| ctx.new_pipeline(&layout, &attrs, shader, PipelineParams { depth_test, depth_write: false, cull_face: CullFace::Nothing, color_blend: blend, alpha_blend: keep_alpha, ..Default::default() });
    [opaque, blended(Comparison::LessOrEqual), blended(Comparison::Always)]
}

fn solid_pipeline(ctx: &mut dyn RenderingBackend, shader: ShaderId) -> Pipeline {
    ctx.new_pipeline(&[BufferLayout::default()], &world_attrs(), shader, PipelineParams { depth_test: Comparison::LessOrEqual, depth_write: true, cull_face: CullFace::Nothing, ..Default::default() })
}

impl MaxGpu {
    fn new(ctx: &mut dyn RenderingBackend) -> Result<MaxGpu, String> {
        let mut sh = |name: &str, vertex: &str, fragment: &str, meta: ShaderMeta| ctx.new_shader(ShaderSource::Glsl { vertex, fragment }, meta).map_err(|e| format!("{name}: {e:?}"));
        let world = sh("world", shaders::WORLD_VS_MAX, shaders::WORLD_FS_MAX, meta_max())?;
        let mut sm = sky_meta();
        sm.images.push("noise_tex".to_string());
        let sky = sh("sky", shaders::SKY_VS, shaders::SKY_FS_MAX, sm)?;
        let water = sh("water", shaders::WATER_VS, shaders::WATER_FS_MAX, water_meta_max())?;
        let [opaque, alpha, overlay] = world_pipelines(ctx, world);
        Ok(MaxGpu {
            opaque,
            alpha,
            overlay,
            sky: solid_pipeline(ctx, sky),
            water: solid_pipeline(ctx, water),
            noise: maxfx::noise_texture(ctx),
            far: Vec::new(),
            far_now: None,
            mirror: None,
            mirror_ready: false,
        })
    }

    /// Free the big targets (the player left Max)
    fn release(&mut self, ctx: &mut dyn RenderingBackend) {
        for f in self.far.drain(..).flatten() {
            f.map.delete(ctx);
        }
        if let Some(m) = self.mirror.take() {
            m.delete(ctx);
        }
        self.far_now = None;
        self.mirror_ready = false;
    }
}

impl Gpu {
    pub fn new() -> Gpu {
        let ctx = ctx();
        let shader = ctx
            .new_shader(ShaderSource::Glsl { vertex: shaders::WORLD_VS, fragment: shaders::WORLD_FS }, meta())
            .unwrap_or_else(|e| panic!("shader compile failed: {e:?}"));
        let [opaque, alpha, overlay] = world_pipelines(ctx, shader);
        let sh = ctx.new_shader(ShaderSource::Glsl { vertex: shaders::SHADOW_VS, fragment: shaders::SHADOW_FS }, shadow_meta()).unwrap_or_else(|e| panic!("shadow shader compile failed: {e:?}"));
        let shadow_pipe = solid_pipeline(ctx, sh);
        let sky = ctx.new_shader(ShaderSource::Glsl { vertex: shaders::SKY_VS, fragment: shaders::SKY_FS }, sky_meta()).unwrap_or_else(|e| panic!("sky shader compile failed: {e:?}"));
        let sky_pipe = solid_pipeline(ctx, sky);
        let water = ctx.new_shader(ShaderSource::Glsl { vertex: shaders::WATER_VS, fragment: shaders::WATER_FS }, water_meta()).unwrap_or_else(|e| panic!("water shader compile failed: {e:?}"));
        let water_pipe = solid_pipeline(ctx, water);
        let stream = StreamRing::new(ctx);
        // packed depth 1.0 everywhere = never in shadow
        let white = ctx.new_texture_from_rgba8(1, 1, &[255, 255, 255, 255]);
        ctx.texture_set_filter(white, FilterMode::Nearest, MipmapFilterMode::None);
        Gpu {
            max: None,
            max_broken: false,
            sky_now: ([0.45, 0.65, 0.9], [0.85, 0.9, 0.95]),
            cloud_cover: 0.0,
            post_view: PostView::default(),
            scene_rect: (0, 0, 1, 1),
            opaque,
            alpha,
            overlay,
            shadow_pipe,
            sky_pipe,
            water_pipe,
            stream,
            stream_cap: STREAM_VERTS,
            white,
            target: Target::Screen,
            shadow_map: None,
            shadow: None,
            light_vp: Mat4::IDENTITY,
            post_pipes: None,
            post: None,
            msaa_broken: false,
            frame_viewports: Vec::new(),
            frame_quality: Quality::High,
            dynres: super::dynres::DynRes::new(),
            frame_scale: 1.0,
            shadow_receive: true,
            weather: WeatherLook::default(),
            view_speed: 0.0,
            lights: Vec::new(),
        }
    }

    pub fn upload(&mut self, mesh: &MeshBuilder) -> GpuMesh {
        let ctx = ctx();
        let chunks = mesh
            .chunks
            .iter()
            .filter(|c| !c.indices.is_empty())
            .map(|c| GpuChunk {
                vb: ctx.new_buffer(BufferType::VertexBuffer, BufferUsage::Immutable, BufferSource::slice(&c.vertices)),
                ib: ctx.new_buffer(BufferType::IndexBuffer, BufferUsage::Immutable, BufferSource::slice(&c.indices)),
                count: c.indices.len() as i32,
                min: c.min,
                max: c.max,
            })
            .collect();
        GpuMesh { chunks }
    }

    pub fn free(&mut self, mesh: GpuMesh) {
        let ctx = ctx();
        for c in mesh.chunks {
            ctx.delete_buffer(c.vb);
            ctx.delete_buffer(c.ib);
        }
    }

    /// Flush macroquad's 2D batch and start a raw 3D pass straight to the screen in the given
    /// viewport (physical pixels, origin top-left). No shadows / post (menus, car preview).
    pub fn begin_3d(&mut self, x: i32, y: i32, w: i32, h: i32, clear_depth: bool) {
        unsafe {
            get_internal_gl().flush();
        }
        self.target = Target::Screen;
        self.shadow = None;
        self.weather = WeatherLook::default();
        let ctx = ctx();
        let (_, sh) = macroquad::miniquad::window::screen_size();
        ctx.begin_default_pass(PassAction::Nothing);
        let gl_y = sh as i32 - (y + h);
        ctx.apply_viewport(x, gl_y, w, h);
        ctx.apply_scissor_rect(x, gl_y, w, h);
        if clear_depth {
            // glClear ignores the depth buffer while depth writes are masked, so bind a
            // depth-writing pipeline first.
            ctx.apply_pipeline(&self.opaque);
            depth_mask_on();
            ctx.clear(None, Some(1.0), None);
        }
    }

    pub fn end_3d(&mut self) {
        depth_mask_on();
        let ctx = ctx();
        ctx.end_render_pass();
    }

    // ------------------------------------------------------------------ frame structure

    /// Create or free what only Max needs. Returns the quality to really use.
    fn prepare_max(&mut self, q: Quality) -> Quality {
        let ctx = ctx();
        if !q.is_max() {
            if let Some(m) = &mut self.max {
                m.release(ctx);
            }
            return q;
        }
        if self.max.is_none() && !self.max_broken {
            match MaxGpu::new(ctx) {
                Ok(m) => self.max = Some(m),
                Err(e) => {
                    eprintln!("Max graphics are not available here, using High instead: {e}");
                    self.max_broken = true;
                }
            }
        }
        if self.max_broken { Quality::High } else { q }
    }

    /// The Max programs draw the current target
    fn use_max(&self) -> bool {
        self.max.is_some() && self.frame_quality.is_max() && self.target == Target::Scene
    }

    /// Start a 3D frame for the race view at quality `q` (usually `render::quality()`).
    /// Creates / resizes offscreen targets as needed. Returns true when shadows are on.
    pub fn begin_frame(&mut self, q: Quality) -> bool {
        unsafe {
            get_internal_gl().flush();
        }
        let q = self.prepare_max(q);
        self.frame_quality = q;
        self.frame_viewports.clear();
        // dynamic resolution only applies to the offscreen (post-processed) path
        self.frame_scale = if q.post() { self.dynres.update(macroquad::time::get_frame_time()) } else { 1.0 };
        self.shadow = None;
        let ctx = ctx();
        // shadow map
        let want = q.shadow_size();
        if self.shadow_map.as_ref().map(|s| s.size) != Some(want).filter(|&s| s > 0) {
            if let Some(s) = self.shadow_map.take() {
                s.delete(ctx);
            }
            if want > 0 {
                self.shadow_map = Some(ShadowMap::new(ctx, want));
            }
        }
        // post targets
        if q.post() {
            if self.post_pipes.is_none() {
                self.post_pipes = Some(PostPipes::new(ctx));
            }
            if q.is_max() {
                if let Err(e) = self.post_pipes.as_mut().unwrap().prepare_max(ctx) {
                    eprintln!("Max post effects are not available here: {e}");
                }
            }
            let (w, h) = macroquad::miniquad::window::screen_size();
            let (w, h) = ((w as u32).max(1), (h as u32).max(1));
            let want_msaa = q.msaa() && !self.msaa_broken;
            let want_fx = q.is_max() && self.post_pipes.as_ref().is_some_and(|p| p.has_max());
            let ok = self.post.as_ref().map_or(false, |p| p.w == w && p.h == h && p.has_fx() == want_fx && (p.msaa == want_msaa || (want_msaa && !ctx.info().features.resolve_attachments)));
            if !ok {
                if let Some(p) = self.post.take() {
                    p.delete(ctx);
                }
                let mut t = PostTargets::new(ctx, w, h, want_msaa, want_fx);
                if t.msaa && !framebuffer_complete(ctx, t.scene_pass) {
                    // some drivers refuse MSAA float depth: fall back to FXAA
                    t.delete(ctx);
                    self.msaa_broken = true;
                    t = PostTargets::new(ctx, w, h, false, want_fx);
                }
                self.post = Some(t);
            }
        } else if let Some(p) = self.post.take() {
            p.delete(ctx);
        }
        self.shadow_map.is_some() && std::env::var("COZY_NOSHADOW").is_err()
    }

    /// Start rendering the sun shadow map for `view`. Returns the light view to cull casters
    /// with (pass it to the usual `draw` calls; only opaque `cast_shadow` draws are rendered).
    pub fn begin_shadow(&mut self, view: &View, env: &Environment) -> Option<View> {
        let sm = self.shadow_map.as_ref()?;
        let (lv, texel) = light_view(view, env.sun_dir, sm.size, SHADOW_RADIUS);
        perf::begin(Sec::Shadow);
        perf::gpu_begin(0);
        let ctx = ctx();
        ctx.begin_pass(Some(sm.pass), PassAction::Nothing);
        ctx.apply_viewport(0, 0, sm.size as i32, sm.size as i32);
        ctx.apply_scissor_rect(0, 0, sm.size as i32, sm.size as i32);
        ctx.apply_pipeline(&self.shadow_pipe);
        depth_mask_on();
        ctx.clear(Some((1.0, 1.0, 1.0, 1.0)), Some(1.0), None);
        self.target = Target::Shadow;
        self.light_vp = lv.view_proj;
        // depth units: ortho depth range is 2 * 260 m
        self.shadow = Some(ShadowState { mat: lv.view_proj, texel_uv: 1.0 / sm.size as f32, texel_world: texel, depth_bias: (texel * 1.2 + 0.04) / 520.0 });
        Some(lv)
    }

    /// Max: start redrawing the far shadow cascade of viewport `vp` if the camera has moved on
    /// (`key` = which scene is shown). Returns the light view to draw the scenery with, then
    /// call `end_shadow`; `None` = the cascade is still good, or this quality has none.
    pub fn begin_far_shadow(&mut self, vp: usize, view: &View, env: &Environment, key: u64) -> Option<View> {
        if !self.frame_quality.is_max() || super::debug::debug_skip("far_shadow") {
            return None;
        }
        let size = self.frame_quality.far_shadow_size();
        let m = self.max.as_mut()?;
        let ctx = ctx();
        while m.far.len() <= vp {
            m.far.push(None);
        }
        m.far_now = Some(vp);
        let f = m.far[vp].get_or_insert_with(|| FarShadow { map: ShadowMap::new(ctx, size), mat: Mat4::IDENTITY, center: Vec3::ZERO, sun: Vec3::ZERO, key: 0 });
        if f.key == key && f.sun == env.sun_dir && f.center.distance(view.eye) < FAR_SHADOW_STEP {
            return None;
        }
        let lv = far_light_view(view.eye, env.sun_dir, size);
        (f.key, f.sun, f.center, f.mat) = (key, env.sun_dir, view.eye, lv.view_proj);
        perf::begin(Sec::Shadow);
        perf::gpu_begin(0);
        ctx.begin_pass(Some(f.map.pass), PassAction::Nothing);
        ctx.apply_viewport(0, 0, size as i32, size as i32);
        ctx.apply_scissor_rect(0, 0, size as i32, size as i32);
        ctx.apply_pipeline(&self.shadow_pipe);
        depth_mask_on();
        ctx.clear(Some((1.0, 1.0, 1.0, 1.0)), Some(1.0), None);
        self.target = Target::Shadow;
        self.light_vp = lv.view_proj;
        Some(lv)
    }

    /// Max: start drawing the scene mirrored in the water plane y = `level`. Returns the
    /// mirrored view to draw with (then `end_mirror`), or `None` when there is nothing to do.
    pub fn begin_mirror(&mut self, view: &View, level: f32) -> Option<View> {
        if !self.frame_quality.is_max() || view.eye.y < level + 0.1 || super::debug::debug_skip("mirror") {
            return None;
        }
        let m = self.max.as_mut()?;
        let ctx = ctx();
        let (w, h) = macroquad::miniquad::window::screen_size();
        let (w, h) = ((w as u32 / 2).max(1), (h as u32 / 2).max(1));
        if m.mirror.as_ref().is_some_and(|x| x.w != w || x.h != h) {
            m.mirror.take().unwrap().delete(ctx);
        }
        let t = m.mirror.get_or_insert_with(|| Mirror::new(ctx, w, h));
        perf::begin(Sec::Scene);
        ctx.begin_pass(Some(t.pass), PassAction::Nothing);
        ctx.apply_viewport(0, 0, w as i32, h as i32);
        ctx.apply_scissor_rect(0, 0, w as i32, h as i32);
        ctx.apply_pipeline(&self.opaque);
        depth_mask_on();
        ctx.clear(Some((0.0, 0.0, 0.0, 0.0)), Some(1.0), None);
        self.target = Target::Mirror;
        m.mirror_ready = true;
        Some(maxfx::mirrored_view(view, level))
    }

    pub fn end_mirror(&mut self) {
        depth_mask_on();
        ctx().end_render_pass();
        self.target = Target::Screen;
        perf::end(Sec::Scene);
    }

    pub fn end_shadow(&mut self) {
        let ctx = ctx();
        ctx.end_render_pass();
        self.target = Target::Screen;
        perf::gpu_end(0);
        perf::end(Sec::Shadow);
    }

    /// Start drawing the 3D world for one viewport (physical pixels, origin top-left).
    /// Draws into the offscreen scene target when post-processing is on.
    pub fn begin_scene(&mut self, x: i32, y: i32, w: i32, h: i32) {
        perf::begin(Sec::Scene);
        perf::gpu_begin(1);
        let ctx = ctx();
        let (_, sh) = macroquad::miniquad::window::screen_size();
        let gl_y = sh as i32 - (y + h);
        let (vx, vy, vw, vh) = if let Some(p) = &self.post {
            ctx.begin_pass(Some(p.scene_pass), PassAction::Nothing);
            self.target = Target::Scene;
            let first = self.frame_viewports.is_empty();
            self.frame_viewports.push(PxRect { x, y, w, h, speed: self.view_speed, cam: self.post_view });
            if first && self.frame_scale < 0.999 {
                // the unused part of the target must not hold stale pixels (bloom reads it)
                ctx.apply_viewport(0, 0, p.w as i32, p.h as i32);
                ctx.apply_scissor_rect(0, 0, p.w as i32, p.h as i32);
                ctx.apply_pipeline(&self.opaque);
                depth_mask_on();
                ctx.clear(Some((0.0, 0.0, 0.0, 0.0)), Some(1.0), None);
            }
            super::dynres::scale_rect(x, gl_y, w, h, self.frame_scale)
        } else {
            ctx.begin_default_pass(PassAction::Nothing);
            self.target = Target::Screen;
            (x, gl_y, w, h)
        };
        self.scene_rect = (vx, vy, vw, vh);
        ctx.apply_viewport(vx, vy, vw, vh);
        ctx.apply_scissor_rect(vx, vy, vw, vh);
        ctx.apply_pipeline(&self.opaque);
        depth_mask_on();
        ctx.clear(Some((0.0, 0.0, 0.0, 0.0)), Some(1.0), None);
    }

    pub fn end_scene(&mut self) {
        depth_mask_on();
        let ctx = ctx();
        ctx.end_render_pass();
        if let Some(m) = &mut self.max {
            (m.mirror_ready, m.far_now) = (false, None);
        }
        perf::gpu_end(1);
        perf::end(Sec::Scene);
    }

    /// Bloom, grade and composite all viewports drawn this frame onto the screen.
    pub fn finish_frame(&mut self, grade: &Grade, time: f32) {
        self.shadow = None;
        self.weather = WeatherLook::default();
        self.target = Target::Screen;
        let (Some(pipes), Some(t)) = (&self.post_pipes, &self.post) else {
            return;
        };
        perf::begin(Sec::Post);
        perf::gpu_begin(2);
        pipes.finish(ctx(), t, &self.frame_viewports, grade, time, self.frame_scale);
        perf::gpu_end(2);
        perf::end(Sec::Post);
    }

    /// Globally allow/suppress shadow-map sampling for subsequent draws (default: allowed).
    /// Used around fx so soft dust/smoke stays light instead of catching car shadows.
    pub fn set_shadow_receive(&mut self, on: bool) {
        self.shadow_receive = on;
    }

    /// 0..1 high-speed factor of the next viewport (radial speed streaks in post; 0 = off)
    pub fn set_view_speed(&mut self, f: f32) {
        self.view_speed = f.clamp(0.0, 1.0);
    }

    /// Camera and sun of the next viewport for Max's post effects (occlusion, sun shafts).
    /// Call after `set_weather`.
    pub fn set_post_view(&mut self, view: &View, env: &Environment) {
        let wl = self.weather;
        let clear = (1.0 - 1.15 * wl.overcast).max(0.0) * (1.0 - wl.fog * 0.8).max(0.0) * (1.0 - wl.murk());
        self.post_view = PostView::new(view, env.sun_dir, env.sun_color, env.night, clear);
    }

    /// Fair-weather cloud cover (0..1) of the sky the Max programs draw
    pub fn set_cloud_cover(&mut self, c: f32) {
        self.cloud_cover = c.clamp(0.0, 1.0);
    }

    /// The sky draws its own clouds (no cloud meshes needed)
    pub fn sky_has_clouds(&self) -> bool {
        self.frame_quality.is_max() && self.max.is_some()
    }

    /// Weather for the following draws (per viewport; reset by `finish_frame` / `begin_3d`)
    pub fn set_weather(&mut self, w: WeatherLook) {
        self.weather = w;
    }

    /// Spot lights for the following draws (at most MAX_LIGHTS are used)
    pub fn set_lights(&mut self, lights: &[SpotLight]) {
        self.lights.clear();
        self.lights.extend(lights.iter().take(MAX_LIGHTS).copied());
    }


    pub fn weather(&self) -> WeatherLook {
        self.weather
    }

    /// True when the current pass renders the shadow map
    pub fn in_shadow_pass(&self) -> bool {
        self.target == Target::Shadow
    }

    // ------------------------------------------------------------------ drawing

    fn uniforms(&self, view: &View, env: &Environment, model: Mat4, p: &DrawParams, blended: bool) -> Uniforms {
        let wl = self.weather;
        let env = &wl.apply(env);
        let (shadow_mat, shadow_on, texel_uv, texel_world, sbias) = match (&self.shadow, p.receive_shadow && self.shadow_receive) {
            (Some(s), true) if !super::debug::debug_skip("pcf") => (s.mat, 1.0, s.texel_uv, s.texel_world, s.depth_bias),
            _ => (Mat4::IDENTITY, 0.0, 0.0, 0.0, 0.0),
        };
        let out_mode = if blended {
            2.0
        } else if matches!(self.target, Target::Scene | Target::Mirror) {
            1.0
        } else {
            0.0
        };
        let ao = p.ao_y[1] != p.ao_y[0];
        Uniforms {
            view_proj: view.view_proj,
            model,
            shadow_mat,
            sun_dir: env.sun_dir.to_array(),
            sun_color: env.sun_color,
            sky_amb: env.ambient,
            ground_amb: env.ground_ambient(),
            fog_color: env.fog_color,
            fog_sun: env.fog_sun(),
            cam_pos: view.eye.to_array(),
            tint: p.tint,
            params: [if p.fog { env.fog_density } else { 0.0 }, p.unlit, env.time, p.rim],
            // overcast softens (fades) sun shadows
            params2: [p.gloss, if blended || p.vertex_gloss { 0.0 } else { 1.0 }, shadow_on * (1.0 - 0.72 * wl.overcast.clamp(0.0, 1.0)), if ao { p.ao_y[1] } else { 0.0 }],
            params3: [p.depth_bias, out_mode, texel_uv, p.ao_y[0]],
            params4: [texel_world, sbias, if p.vertex_gloss && !blended { 1.0 } else { 0.0 }, p.fog_max],
            // wetness + 2 = roads take it as well (see shader)
            params5: [wl.snow, wl.wetness + if wl.wet_roads { 2.0 } else { 0.0 }, wl.flash, wl.overcast],
            params6: [if p.unlit > 0.5 { 0.0 } else { self.lights.len() as f32 }, env.night, 0.0, 0.0],
            light_pos: std::array::from_fn(|i| self.lights.get(i).map_or([0.0; 4], |l| [l.pos.x, l.pos.y, l.pos.z, l.range])),
            light_dir: std::array::from_fn(|i| self.lights.get(i).map_or([0.0, -1.0, 0.0, 1.0], |l| [l.dir.x, l.dir.y, l.dir.z, l.cos_outer])),
            light_col: std::array::from_fn(|i| self.lights.get(i).map_or([0.0; 4], |l| [l.color[0], l.color[1], l.color[2], l.cos_inner])),
        }
    }

    fn shadow_image(&self) -> TextureId {
        match (&self.shadow, &self.shadow_map) {
            (Some(_), Some(m)) => m.color,
            _ => self.white,
        }
    }

    /// Bind the world program for pipeline 0 opaque / 1 alpha / 2 overlay with its uniforms;
    /// returns the textures its draws need.
    fn apply_world(&self, view: &View, env: &Environment, model: Mat4, p: &DrawParams, pipeline: u8) -> Vec<TextureId> {
        let ctx = ctx();
        let max = if self.use_max() { self.max.as_ref() } else { None };
        ctx.apply_pipeline(match (pipeline, max) {
            (0, None) => &self.opaque,
            (1, None) => &self.alpha,
            (_, None) => &self.overlay,
            (0, Some(m)) => &m.opaque,
            (1, Some(m)) => &m.alpha,
            (_, Some(m)) => &m.overlay,
        });
        if pipeline == 1 {
            force_depth_test();
        } else {
            depth_mask_on();
        }
        let base = self.uniforms(view, env, model, p, pipeline != 0);
        let Some(m) = max else {
            ctx.apply_uniforms(UniformsSource::table(&base));
            return vec![self.shadow_image()];
        };
        let far = m.far_now.and_then(|i| m.far.get(i)?.as_ref()).filter(|_| base.params2[2] > 0.0);
        let wl = &self.weather;
        let texel = 1.0 / self.frame_quality.far_shadow_size().max(1) as f32;
        let texel_m = FAR_SHADOW_RADIUS * 2.0 * texel;
        let (top, hor) = self.sky_now;
        let clouds = if p.fog && p.receive_shadow { 0.42 * self.cloud_cover * (1.0 - env.night) * (1.0 - 1.4 * wl.overcast).max(0.0) } else { 0.0 };
        let mut extra = [0.0f32; WORLD_EXTRA];
        extra[..16].copy_from_slice(&far.map_or(Mat4::IDENTITY, |f| f.mat).to_cols_array());
        // sky_a: zenith, cloud shadow strength; sky_b: horizon, material;
        // maxp: far shadow texel (uv), its bias, on/off, near shadow texel (m)
        extra[16..].copy_from_slice(&[
            top[0], top[1], top[2], clouds,
            hor[0], hor[1], hor[2], p.material as u8 as f32,
            texel, (texel_m * 0.9 + 0.15) / (2.0 * FAR_SHADOW_DEPTH), if far.is_some() { 1.0 } else { 0.0 }, base.params4[0].max(1e-3),
        ]);
        let block: [f32; WORLD_BYTES / 4 + WORLD_EXTRA] = with_extra(&base, WORLD_BYTES, &extra);
        ctx.apply_uniforms(UniformsSource::table(&block));
        vec![self.shadow_image(), far.map_or(self.white, |f| f.map.color), m.noise]
    }

    fn chunk_visible(view: &View, c: &GpuChunk, model: &Mat4, identity_rot: bool, cull_dist: f32) -> bool {
        let t = model.w_axis.truncate();
        if identity_rot {
            let (min, max) = (c.min + t, c.max + t);
            if cull_dist > 0.0 {
                let closest = view.eye.clamp(min, max);
                if closest.distance_squared(view.eye) > cull_dist * cull_dist {
                    return false;
                }
            }
            view.aabb_visible(min, max)
        } else {
            let center = model.transform_point3((c.min + c.max) * 0.5);
            let scale = model.x_axis.truncate().length().max(model.y_axis.truncate().length()).max(model.z_axis.truncate().length());
            let r = (c.max - c.min).length() * 0.5 * scale;
            if cull_dist > 0.0 && center.distance(view.eye) - r > cull_dist {
                return false;
            }
            view.sphere_visible(center, r)
        }
    }

    /// Draw a static mesh. Culls chunks by their (transformed) bounds when model is a
    /// pure translation/identity; otherwise tests a bounding sphere.
    /// During a shadow pass only opaque, shadow-casting draws are rendered (as depth).
    pub fn draw(&mut self, mesh: &GpuMesh, view: &View, env: &Environment, model: Mat4, p: &DrawParams, alpha: bool) {
        let ctx = ctx();
        let shadow_pass = self.target == Target::Shadow;
        let images = if shadow_pass {
            if alpha || !p.cast_shadow || p.tint[3] < 0.99 {
                return;
            }
            ctx.apply_pipeline(&self.shadow_pipe);
            ctx.apply_uniforms(UniformsSource::table(&ShadowUniforms { view_proj: view.view_proj, model, params: [0.0, 1.0, env.time, 0.0] }));
            vec![]
        } else {
            self.apply_world(view, env, model, p, alpha as u8)
        };
        let identity_rot = model.x_axis.truncate() == Vec3::X && model.y_axis.truncate() == Vec3::Y && model.z_axis.truncate() == Vec3::Z;
        for c in &mesh.chunks {
            if !Self::chunk_visible(view, c, &model, identity_rot, p.cull_dist) {
                continue;
            }
            ctx.apply_bindings(&Bindings { vertex_buffers: vec![c.vb], index_buffer: c.ib, images: images.clone() });
            ctx.draw(0, c.count, 1);
            perf::count_draw(c.count, shadow_pass);
        }
        if alpha {
            depth_mask_on();
        }
    }

    /// Draw immediate geometry (re-uploaded every call). Pipeline: 0 opaque, 1 alpha, 2 overlay.
    pub fn draw_dynamic(&mut self, verts: &[Vertex], indices: &[u16], view: &View, env: &Environment, model: Mat4, p: &DrawParams, pipeline: u8) {
        if indices.is_empty() {
            return;
        }
        let shadow_pass = self.target == Target::Shadow;
        if shadow_pass && (pipeline != 0 || !p.cast_shadow) {
            return;
        }
        let n = verts.len().min(self.stream_cap);
        perf::count_upload(n * std::mem::size_of::<Vertex>() + indices.len().min(self.stream_cap * 2) * 2);
        perf::count_draw(indices.len().min(self.stream_cap * 2) as i32, shadow_pass);
        let ctx = ctx();
        let ni = indices.len().min(self.stream_cap * 2);
        // never rewrite a buffer the GPU may still be reading this frame (implicit sync stalls)
        let (svb, sib) = self.stream.next(n, ni);
        ctx.buffer_update(svb, BufferSource::slice(&verts[..n]));
        ctx.buffer_update(sib, BufferSource::slice(&indices[..ni]));
        if shadow_pass {
            ctx.apply_pipeline(&self.shadow_pipe);
            ctx.apply_uniforms(UniformsSource::table(&ShadowUniforms { view_proj: view.view_proj, model, params: [0.0, 1.0, env.time, 0.0] }));
            ctx.apply_bindings(&Bindings { vertex_buffers: vec![svb], index_buffer: sib, images: vec![] });
            ctx.draw(0, ni as i32, 1);
            return;
        }
        let images = self.apply_world(view, env, model, p, pipeline);
        ctx.apply_bindings(&Bindings { vertex_buffers: vec![svb], index_buffer: sib, images });
        ctx.draw(0, ni as i32, 1);
        depth_mask_on();
    }

    /// Draw a MeshBuilder's chunks through the stream buffer (for per-frame geometry).
    pub fn draw_builder(&mut self, mesh: &MeshBuilder, view: &View, env: &Environment, model: Mat4, p: &DrawParams, pipeline: u8) {
        for ch in &mesh.chunks {
            self.draw_dynamic(&ch.vertices, &ch.indices, view, env, model, p, pipeline);
        }
    }

    /// Sky dome (per-pixel gradient + sun). `mesh` is a unit-ish dome centred on the eye.
    pub fn draw_sky(&mut self, mesh: &GpuMesh, view: &View, env: &Environment, sky_top: [f32; 3], sky_horizon: [f32; 3]) {
        if self.target == Target::Shadow {
            return;
        }
        let ctx = ctx();
        // (the mirror image wants the clouds too)
        let max = if self.use_max() || self.target == Target::Mirror { self.max.as_ref() } else { None };
        ctx.apply_pipeline(max.map_or(&self.sky_pipe, |m| &m.sky));
        depth_mask_on();
        let images: Vec<TextureId> = max.iter().map(|m| m.noise).collect();
        let wl = self.weather;
        let env = &wl.apply(env);
        let (sky_top, sky_horizon) = wl.sky(env, sky_top, sky_horizon);
        self.sky_now = (sky_top, sky_horizon);
        let u = SkyUniforms {
            view_proj: view.view_proj,
            model: Mat4::from_translation(view.eye),
            sky_top,
            sky_horizon,
            fog_color: env.fog_color,
            sun_dir: env.sun_dir.to_array(),
            sun_color: env.sun_color,
            params: [if self.target == Target::Screen { 0.0 } else { 1.0 }, 0.0011, (1.0 - 0.95 * wl.overcast).max(0.0) * (1.0 - wl.murk()), env.time],
            params2: [wl.overcast, wl.flash, wl.precip, env.night],
            params3: [env.aurora, self.cloud_cover, 0.0, 0.0],
        };
        ctx.apply_uniforms(UniformsSource::table(&u));
        for c in &mesh.chunks {
            ctx.apply_bindings(&Bindings { vertex_buffers: vec![c.vb], index_buffer: c.ib, images: images.clone() });
            ctx.draw(0, c.count, 1);
        }
    }

    /// Stylised water. Vertex colour = deep colour, alpha = depth (0..4 m).
    pub fn draw_water(&mut self, mesh: &GpuMesh, view: &View, env: &Environment, sky_color: [f32; 3], shallow: [f32; 3]) {
        if self.target == Target::Shadow {
            return;
        }
        let ctx = ctx();
        let max = if self.use_max() { self.max.as_ref() } else { None };
        ctx.apply_pipeline(max.map_or(&self.water_pipe, |m| &m.water));
        depth_mask_on();
        let env = &self.weather.apply(env);
        let sky_color = if self.weather.is_clear() { sky_color } else { let (t, h) = self.weather.sky(env, sky_color, env.fog_color); [(t[0] + h[0]) * 0.5, (t[1] + h[1]) * 0.5, (t[2] + h[2]) * 0.5] };
        let u = WaterUniforms {
            view_proj: view.view_proj,
            sun_dir: env.sun_dir.to_array(),
            sun_color: env.sun_color,
            sky_color,
            fog_color: env.fog_color,
            fog_sun: env.fog_sun(),
            cam_pos: view.eye.to_array(),
            shallow,
            params: [env.fog_density, if self.target == Target::Scene { 1.0 } else { 0.0 }, env.time, 0.09],
        };
        let images = match max {
            Some(m) => {
                let img = m.mirror.as_ref().filter(|_| m.mirror_ready);
                let (x, y, w, h) = self.scene_rect;
                let refl = if img.is_some() { [x as f32, y as f32, 1.0 / w.max(1) as f32, 1.0 / h.max(1) as f32] } else { [0.0; 4] };
                let block: [f32; WATER_BYTES / 4 + 4] = with_extra(&u, WATER_BYTES, &refl);
                ctx.apply_uniforms(UniformsSource::table(&block));
                vec![img.map_or(self.white, |t| t.color), m.noise]
            }
            None => {
                ctx.apply_uniforms(UniformsSource::table(&u));
                vec![]
            }
        };
        for c in &mesh.chunks {
            if !view.aabb_visible(c.min - Vec3::Y, c.max + Vec3::Y) {
                continue;
            }
            ctx.apply_bindings(&Bindings { vertex_buffers: vec![c.vb], index_buffer: c.ib, images: images.clone() });
            ctx.draw(0, c.count, 1);
        }
    }
}

/// Check the offscreen framebuffer is usable (binds it, queries status, unbinds).
fn framebuffer_complete(ctx: &mut dyn RenderingBackend, pass: RenderPass) -> bool {
    ctx.begin_pass(Some(pass), PassAction::Nothing);
    let status = unsafe { macroquad::miniquad::gl::glCheckFramebufferStatus(macroquad::miniquad::gl::GL_FRAMEBUFFER) };
    ctx.end_render_pass();
    status == macroquad::miniquad::gl::GL_FRAMEBUFFER_COMPLETE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floats(m: &ShaderMeta) -> usize {
        m.uniforms.uniforms.iter().map(|u| u.uniform_type.size() / 4 * u.array_count).sum()
    }

    #[test]
    fn uniform_blocks_match_their_layouts() {
        assert_eq!(floats(&meta()), WORLD_BYTES / 4);
        assert_eq!(floats(&meta_max()), WORLD_BYTES / 4 + WORLD_EXTRA);
        assert_eq!(floats(&water_meta()), WATER_BYTES / 4);
        assert_eq!(floats(&water_meta_max()), WATER_BYTES / 4 + 4);
    }
}
