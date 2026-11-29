//! Car dressings for event races (rally_core::special::Dressing): extra meshes drawn with
//! the car's matrix. They fit any car by probing its body mesh for the surface height.
use super::parts::{block_text, MeshExt};
use crate::render::mesh::{rgb, MeshBuilder};
use macroquad::math::{Mat4, Vec3};

const WHITE: [f32; 3] = [0.98, 0.98, 0.97];
const RIBBON_PINK: [f32; 3] = [0.98, 0.72, 0.8];
const FLOWERS: [[f32; 3]; 4] = [[0.98, 0.98, 0.96], [0.98, 0.72, 0.8], [0.95, 0.45, 0.5], [0.99, 0.88, 0.55]];

/// A dressing: static decorations plus the tin cans' attachment points (car local)
pub struct DressingModel {
    pub mesh: MeshBuilder,
    /// Rear bumper points the tin cans hang from (car local)
    pub can_mounts: Vec<Vec3>,
}

/// Highest body point near (x, z) in car-local metres (None: nothing there)
fn top_y(body: &MeshBuilder, x: f32, z: f32, r: f32) -> Option<f32> {
    let mut best: Option<f32> = None;
    for ch in &body.chunks {
        for v in &ch.vertices {
            let (dx, dz) = (v.pos[0] - x, v.pos[2] - z);
            if dx * dx + dz * dz < r * r {
                best = Some(best.map_or(v.pos[1], |b: f32| b.max(v.pos[1])));
            }
        }
    }
    best
}

fn bounds(body: &MeshBuilder) -> (Vec3, Vec3) {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for ch in &body.chunks {
        for v in &ch.vertices {
            let p = Vec3::from(v.pos);
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    (lo, hi)
}

/// Wedding car: white ribbons in a V over the bonnet to a big bow with flowers, a JUST
/// MARRIED sign on the tail and four tin cans (drawn by the game, they swing and rattle)
pub fn wedding(body: &MeshBuilder) -> DressingModel {
    let mut m = MeshBuilder::new();
    let (lo, hi) = bounds(body);
    let (front, rear) = (lo.z, hi.z);
    let len = rear - front;
    let hw = hi.x.min(-lo.x).max(0.5);
    let surf = |x: f32, z: f32| top_y(body, x, z, 0.09).or_else(|| top_y(body, x, z, 0.2)).unwrap_or(hi.y * 0.5);
    // bow on the bonnet, ~30% back from the nose
    let zb = front + len * 0.27;
    let bow = Vec3::new(0.0, surf(0.0, zb) + 0.05, zb);
    // ribbons from the front corners of the bonnet to the bow, following the surface
    for sx in [-1.0f32, 1.0] {
        let a = Vec3::new(sx * hw * 0.72, 0.0, front + 0.14);
        let mut prev: Option<Vec3> = None;
        for k in 0..=12 {
            let t = k as f32 / 12.0;
            let x = a.x + (bow.x - a.x) * t;
            let z = a.z + (bow.z - a.z) * t;
            let p = Vec3::new(x, surf(x, z) + 0.022, z);
            if let Some(q) = prev {
                m.plank(q, p, 0.075, 0.012, Vec3::Y, rgb(WHITE));
            }
            prev = Some(p);
        }
        // bow loops
        m.blob(Mat4::from_translation(bow + Vec3::new(sx * 0.13, 0.03, 0.0)) * Mat4::from_rotation_z(sx * 0.4), Vec3::new(0.14, 0.07, 0.05), 2, 7, rgb(WHITE));
        // tails fluttering back
        let tail0 = bow + Vec3::new(sx * 0.04, 0.0, 0.03);
        let tail1 = Vec3::new(sx * 0.16, surf(sx * 0.16, bow.z + 0.32) + 0.02, bow.z + 0.32);
        m.plank(tail0, tail1, 0.06, 0.01, Vec3::Y, rgb(RIBBON_PINK));
    }
    // knot + a little bunch of flowers on it
    m.blob(Mat4::from_translation(bow + Vec3::Y * 0.03), Vec3::new(0.06, 0.05, 0.05), 2, 6, rgb(WHITE));
    for k in 0..7 {
        let a = k as f32 / 7.0 * std::f32::consts::TAU;
        let p = bow + Vec3::new(a.cos() * 0.09, 0.08 + (k % 2) as f32 * 0.03, a.sin() * 0.07 - 0.04);
        m.blob(Mat4::from_translation(p), Vec3::splat(0.045), 1, 5, rgb(FLOWERS[k % 4]));
    }
    m.blob(Mat4::from_translation(bow + Vec3::new(0.0, 0.07, -0.08)), Vec3::new(0.12, 0.035, 0.06), 1, 6, rgb([0.42, 0.68, 0.38]));
    // JUST MARRIED sign on the tail (facing back, +Z)
    let ys = surf(0.0, rear - 0.06) - 0.16;
    let sc = Vec3::new(0.0, ys, rear + 0.035);
    m.cube(Mat4::from_translation(sc), Vec3::new(0.27, 0.095, 0.012), rgb(WHITE));
    m.cube(Mat4::from_translation(sc - Vec3::Z * 0.004), Vec3::new(0.29, 0.11, 0.008), rgb(RIBBON_PINK));
    let ink = rgb([0.85, 0.3, 0.42]);
    block_text(&mut m, sc + Vec3::new(0.0, 0.042, 0.016), Vec3::X, Vec3::Y, 0.05, "JUST", ink);
    block_text(&mut m, sc + Vec3::new(0.0, -0.035, 0.016), Vec3::X, Vec3::Y, 0.05, "MARRIED", ink);
    // tin cans hang from the rear bumper, low down
    let yb = lo.y + 0.12;
    let can_mounts = [-0.42f32, -0.14, 0.14, 0.42].iter().map(|f| Vec3::new(f * hw * 1.3, yb, rear - 0.05)).collect();
    DressingModel { mesh: m, can_mounts }
}

/// One tin can on its string, built in world space each frame: string from `a` (bumper) to
/// the can resting at `c` (on the ground)
pub fn tin_can(m: &mut MeshBuilder, a: Vec3, c: Vec3, k: usize) {
    m.beam(a, c, 0.025, rgb([0.95, 0.95, 0.9]));
    let d = (c - a) * Vec3::new(1.0, 0.0, 1.0);
    let dir = d.normalize_or_zero();
    let cols = [[0.78, 0.8, 0.84], [0.95, 0.75, 0.3], [0.78, 0.8, 0.84], [0.9, 0.45, 0.45]];
    // the can lies on its side along the pull direction
    let rot = Mat4::from_quat(macroquad::math::Quat::from_rotation_arc(Vec3::Y, if dir == Vec3::ZERO { Vec3::Z } else { dir }));
    m.cylinder(Mat4::from_translation(c + dir * 0.11 + Vec3::Y * 0.075) * rot, 0.075, 0.11, 8, rgb(cols[k % 4]), rgb([0.85, 0.86, 0.9]));
}
