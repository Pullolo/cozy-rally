//! Helpers for `Quality::Max`: the tiling noise texture its shaders share, the mirrored view
//! for water reflections, and the camera data post-processing needs per viewport.
use super::gpu::View;
use macroquad::math::{Mat4, Vec3, Vec4};
use macroquad::miniquad::*;

pub const NOISE_SIZE: usize = 512;

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h & 0xFF_FFFF) as f32 / 16_777_216.0
}

/// Gradient noise that tiles every `period` cells, about -0.7..0.7
fn perlin(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let g = |cx: i32, cy: i32, dx: f32, dy: f32| {
        let a = hash(cx.rem_euclid(period), cy.rem_euclid(period), seed) * std::f32::consts::TAU;
        a.cos() * dx + a.sin() * dy
    };
    let ease = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (ease(fx), ease(fy));
    let a = g(ix, iy, fx, fy) + (g(ix + 1, iy, fx - 1.0, fy) - g(ix, iy, fx, fy)) * u;
    let b = g(ix, iy + 1, fx, fy - 1.0) + (g(ix + 1, iy + 1, fx - 1.0, fy - 1.0) - g(ix, iy + 1, fx, fy - 1.0)) * u;
    a + (b - a) * v
}

/// Tiling RGBA noise: r soft fbm, g fine grain, b cells (0 at the seams, 1 in the middle of a
/// pebble), a the cell's own random value.
pub fn noise_pixels(n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n * n * 4];
    const CELLS: i32 = 64;
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            let mut fbm = 0.0;
            let (mut amp, mut per) = (1.0f32, 5i32);
            for o in 0..5u32 {
                fbm += perlin(u * per as f32, v * per as f32, per, 11 + o) * amp;
                amp *= 0.5;
                per *= 2;
            }
            // unrelated lattice sizes, so no grid shows through
            let grain = [(53, 0.40), (97, 0.55), (139, 0.60), (211, 0.45)].iter().map(|&(p, a)| perlin(u * p as f32, v * p as f32, p, 70 + p as u32) * a).sum::<f32>();
            // cells: distance to the nearest and second nearest jittered point
            let (cx, cy) = (u * CELLS as f32, v * CELLS as f32);
            let (ix, iy) = (cx.floor() as i32, cy.floor() as i32);
            let (mut d1, mut d2, mut id) = (9.0f32, 9.0f32, 0.0f32);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (gx, gy) = ((ix + dx).rem_euclid(CELLS), (iy + dy).rem_euclid(CELLS));
                    let px = (ix + dx) as f32 + 0.15 + 0.7 * hash(gx, gy, 31);
                    let py = (iy + dy) as f32 + 0.15 + 0.7 * hash(gx, gy, 37);
                    let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                    if d < d1 {
                        d2 = d1;
                        d1 = d;
                        id = hash(gx, gy, 41);
                    } else if d < d2 {
                        d2 = d;
                    }
                }
            }
            let k = (y * n + x) * 4;
            out[k] = to8(fbm * 0.78 + 0.5);
            out[k + 1] = to8(grain * 0.75 + 0.5);
            out[k + 2] = to8((d2 - d1) * 1.5);
            out[k + 3] = to8(id);
        }
    }
    out
}

pub fn noise_texture(ctx: &mut dyn RenderingBackend) -> TextureId {
    let px = noise_pixels(NOISE_SIZE);
    let tex = ctx.new_texture(
        TextureAccess::Static,
        TextureSource::Bytes(&px),
        TextureParams {
            format: TextureFormat::RGBA8,
            width: NOISE_SIZE as u32,
            height: NOISE_SIZE as u32,
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            wrap: TextureWrap::Repeat,
            allocate_mipmaps: true,
            ..Default::default()
        },
    );
    ctx.texture_generate_mipmaps(tex);
    tex
}

/// `view` mirrored in the horizontal plane y = `level`, with the near plane bent onto the
/// water (oblique projection) so nothing below the surface shows up in the mirror image.
pub fn mirrored_view(view: &View, level: f32) -> View {
    let mirror = Mat4::from_translation(Vec3::new(0.0, 2.0 * level, 0.0)) * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
    let v = view.view * mirror;
    let eye = Vec3::new(view.eye.x, 2.0 * level - view.eye.y, view.eye.z);
    let plane = v.inverse().transpose() * Vec4::new(0.0, 1.0, 0.0, -(level - 0.06));
    let mut m = view.proj.to_cols_array();
    let q = Vec4::new((plane.x.signum() + m[8]) / m[0], (plane.y.signum() + m[9]) / m[5], -1.0, (1.0 + m[10]) / m[14]);
    let c = plane * (2.0 / plane.dot(q));
    m[2] = c.x;
    m[6] = c.y;
    m[10] = c.z + 1.0;
    m[14] = c.w;
    View::new(v, Mat4::from_cols_array(&m), eye)
}

/// What the Max post passes need to know about a viewport's camera
#[derive(Clone, Copy, Debug)]
pub struct PostView {
    /// tan(half fov) x / y, near, far
    pub proj: [f32; 4],
    /// sun position in the viewport (0..1, origin bottom-left)
    pub sun: [f32; 2],
    /// sun shaft strength (0 = the sun is behind the camera, or hidden by weather)
    pub shafts: f32,
    /// lens ghost strength
    pub flare: f32,
    pub sun_color: [f32; 3],
}

impl Default for PostView {
    fn default() -> Self {
        PostView { proj: [1.0, 1.0, 0.25, 2200.0], sun: [0.5, 2.0], shafts: 0.0, flare: 0.0, sun_color: [1.0; 3] }
    }
}

impl PostView {
    /// `clear` 0..1 = how much direct sun the weather lets through
    pub fn new(view: &View, sun_dir: Vec3, sun_color: [f32; 3], night: f32, clear: f32) -> PostView {
        let m = view.proj.to_cols_array();
        let (a, b) = (m[10], m[14]);
        let mut pv = PostView { proj: [1.0 / m[0], 1.0 / m[5], b / (a - 1.0), b / (a + 1.0)], sun_color, ..Default::default() };
        let c = view.view_proj * (view.eye + sun_dir * 1000.0).extend(1.0);
        if c.w > 1.0 {
            pv.sun = [c.x / c.w * 0.5 + 0.5, c.y / c.w * 0.5 + 0.5];
            // fade out as the sun leaves the picture
            let away = (pv.sun[0] - pv.sun[0].clamp(0.0, 1.0)).hypot(pv.sun[1] - pv.sun[1].clamp(0.0, 1.0));
            let near = (1.0 - away * 2.2).clamp(0.0, 1.0);
            // a low sun throws the strongest shafts
            let low = 1.0 - 0.55 * ((sun_dir.y - 0.3) / 0.5).clamp(0.0, 1.0);
            pv.shafts = near * clear * low * if night > 0.5 { 0.35 } else { 0.95 };
            pv.flare = if away > 0.0 || night > 0.5 { 0.0 } else { clear * 0.8 };
        }
        pv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_keeps_screen_position_of_the_surface() {
        let eye = Vec3::new(3.0, 5.0, 10.0);
        let v = View::new(Mat4::look_at_rh(eye, Vec3::new(0.0, 1.0, -20.0), Vec3::Y), Mat4::perspective_rh_gl(1.0, 1.6, 0.25, 2200.0), eye);
        let m = mirrored_view(&v, 1.0);
        for p in [Vec3::new(0.0, 1.0, -10.0), Vec3::new(8.0, 1.0, -40.0)] {
            let (a, b) = (v.view_proj * p.extend(1.0), m.view_proj * p.extend(1.0));
            assert!((a.x / a.w - b.x / b.w).abs() < 1e-3 && (a.y / a.w - b.y / b.w).abs() < 1e-3);
        }
        // something above the water shows up below it, something under water is clipped away
        let above = m.view_proj * Vec4::new(0.0, 4.0, -20.0, 1.0);
        assert!(above.z > -above.w && above.z < above.w);
        let below = m.view_proj * Vec4::new(0.0, -1.0, -20.0, 1.0);
        assert!(below.z < -below.w);
    }

    #[test]
    fn camera_planes_come_back_from_the_projection() {
        let v = View::new(Mat4::look_at_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y), Mat4::perspective_rh_gl(1.0, 1.5, 0.25, 2200.0), Vec3::ZERO);
        let pv = PostView::new(&v, Vec3::NEG_Z, [1.0; 3], 0.0, 1.0);
        assert!((pv.proj[2] - 0.25).abs() < 1e-3 && (pv.proj[3] - 2200.0).abs() < 15.0, "{:?}", pv.proj);
        assert!((pv.sun[0] - 0.5).abs() < 1e-3 && pv.shafts > 0.0);
        let back = PostView::new(&v, Vec3::Z, [1.0; 3], 0.0, 1.0);
        assert_eq!(back.shafts, 0.0);
    }

    #[test]
    fn noise_uses_its_range() {
        let n = 128;
        let px = noise_pixels(n);
        for c in 0..4 {
            let v: Vec<f32> = px.iter().skip(c).step_by(4).map(|&b| b as f32 / 255.0).collect();
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt();
            assert!((0.3..0.7).contains(&mean) && sd > 0.08, "channel {c}: mean {mean} sd {sd}");
        }
    }
}
