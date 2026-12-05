//! Props: trees, rocks, buildings, critters, signs and festive bits, per biome.
//! Everything is appended in world space; foliage, flags and grass get a wind-sway weight
//! (vertex alpha, see `mesh::sway`) that depends only on position so shared corners never crack.
use super::parts::{block_text, h01, MeshExt};
use crate::render::mesh::{mix, rgb, shade, MeshBuilder};
use macroquad::math::{Mat4, Quat, Vec3};
use rally_core::biome::{Biome, BiomeStyle};
use rally_core::track::{Prop, PropKind};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const WOOD: [f32; 3] = [0.62, 0.45, 0.30];
const WOOD_D: [f32; 3] = [0.45, 0.32, 0.22];
const CREAM: [f32; 3] = [0.98, 0.94, 0.84];
const WHITE: [f32; 3] = [0.97, 0.97, 0.95];
const DARK: [f32; 3] = [0.22, 0.21, 0.24];
const SNOW: [f32; 3] = [0.96, 0.97, 1.0];
const STONE: [f32; 3] = [0.62, 0.6, 0.58];
const PASTELS: [[f32; 3]; 6] = [[0.95, 0.45, 0.42], [0.40, 0.65, 0.92], [0.98, 0.82, 0.35], [0.50, 0.78, 0.50], [0.78, 0.55, 0.90], [0.98, 0.62, 0.35]];

fn biome_of(style: &BiomeStyle) -> Biome {
    match style.name {
        "Maple Woods" => Biome::Autumn,
        "Frosty Peaks" => Biome::Snow,
        "Canyon Dunes" => Biome::Desert,
        "Seaside Cliffs" => Biome::Coast,
        "Mountain Forest" => Biome::Forest,
        "Snowy Taiga" => Biome::Taiga,
        "Polish Countryside" => Biome::Poland,
        "Philippine Province" => Biome::Philippines,
        "Rice Terraces" => Biome::RiceTerraces,
        "Cotton Savanna" => Biome::CottonSavanna,
        "Croatian Coast" => Biome::Croatia,
        "Snowy Birch Forest" => Biome::BirchForest,
        _ => Biome::Meadow,
    }
}

/// Local frame of a prop: uniform scale, yaw, position.
struct Frame {
    base: Mat4,
    pos: Vec3,
    s: f32,
    seed: f32,
}

impl Frame {
    fn at(&self, x: f32, y: f32, z: f32) -> Mat4 {
        self.base * Mat4::from_translation(Vec3::new(x, y, z))
    }
    fn atr(&self, x: f32, y: f32, z: f32, r: Quat) -> Mat4 {
        self.base * Mat4::from_rotation_translation(r, Vec3::new(x, y, z))
    }
    fn p(&self, x: f32, y: f32, z: f32) -> Vec3 {
        self.base.transform_point3(Vec3::new(x, y, z))
    }
    fn r(&self, k: f32) -> f32 {
        h01(self.seed, k)
    }
}

/// Sway weight growing with height above the prop base (0 at `y0`, `w` at `y0 + h`).
fn sway_up(m: &mut MeshBuilder, mk: super::parts::Mark, base_y: f32, y0: f32, h: f32, w: f32) {
    m.sway_since(mk, move |p| (((p.y - base_y) - y0) / h).clamp(0.0, 1.0) * w);
}

/// Gabled roof along local X over walls of half size (hx, hz), eaves at y0, ridge at y1.
fn gable(m: &mut MeshBuilder, f: &Frame, hx: f32, hz: f32, y0: f32, y1: f32, o: f32, roof: [f32; 3], wall: [f32; 3]) {
    let t = 0.14;
    for sz in [-1.0f32, 1.0] {
        let e0 = f.p(-hx - o, y0 - o * 0.5, sz * (hz + o));
        let e1 = f.p(hx + o, y0 - o * 0.5, sz * (hz + o));
        let r0 = f.p(-hx - o, y1, 0.0);
        let r1 = f.p(hx + o, y1, 0.0);
        let up = Vec3::Y * t;
        m.quad(e0 + up, e1 + up, r1 + up, r0 + up, rgb(roof));
        m.quad(e0, e1, r1, r0, rgb(shade(roof, 0.8)));
        m.quad(e0, e1, e1 + up, e0 + up, rgb(shade(roof, 0.75)));
        for (a, b) in [(e0, r0), (e1, r1)] {
            m.quad(a, b, b + up, a + up, rgb(shade(roof, 0.75)));
        }
    }
    for sx in [-1.0f32, 1.0] {
        m.tri(f.p(sx * hx, y0, -hz), f.p(sx * hx, y0, hz), f.p(sx * hx, y1, 0.0), rgb(wall));
    }
    // ridge cap
    m.beam(f.p(-hx - o - 0.04, y1 + t, 0.0), f.p(hx + o + 0.04, y1 + t, 0.0), 0.16, rgb(shade(roof, 0.7)));
}

/// Window with frame + cross on a wall facing local `n` (x/z), centred at local c.
fn window(m: &mut MeshBuilder, f: &Frame, c: Vec3, n: Vec3, w: f32, h: f32, frame: [f32; 3], glass: [f32; 3], shutters: Option<[f32; 3]>) {
    let right = Vec3::Y.cross(n).normalize();
    let q = |m: &mut MeshBuilder, cc: Vec3, hw: f32, hh: f32, lift: f32, col: [f32; 3]| {
        let o = cc + n * lift;
        m.quad(f.p_v(o - right * hw - Vec3::Y * hh), f.p_v(o + right * hw - Vec3::Y * hh), f.p_v(o + right * hw + Vec3::Y * hh), f.p_v(o - right * hw + Vec3::Y * hh), rgb(col));
    };
    // frame / glass / mullions 3 cm apart (no coplanar overlap at distance)
    q(m, c, w * 0.5 + 0.08, h * 0.5 + 0.08, 0.03, frame);
    q(m, c, w * 0.5, h * 0.5, 0.06, glass);
    q(m, c, 0.03, h * 0.5, 0.09, frame);
    q(m, c, w * 0.5, 0.03, 0.09, frame);
    if let Some(sh) = shutters {
        for s in [-1.0f32, 1.0] {
            q(m, c + right * s * (w * 0.5 + 0.2), 0.16, h * 0.5 + 0.04, 0.06, sh);
        }
    }
}

trait FrameV {
    fn p_v(&self, v: Vec3) -> Vec3;
}
impl FrameV for Frame {
    fn p_v(&self, v: Vec3) -> Vec3 {
        self.base.transform_point3(v)
    }
}

fn flower_box(m: &mut MeshBuilder, f: &Frame, c: Vec3, n: Vec3, w: f32) {
    let right = Vec3::Y.cross(n).normalize();
    let o = c + n * 0.15;
    m.cube(f.base * Mat4::from_translation(o) * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Z, n)), Vec3::new(w * 0.5, 0.1, 0.12), rgb(WOOD));
    let mk = m.mark();
    for k in 0..5 {
        let x = (k as f32 / 4.0 - 0.5) * w * 0.85;
        let col = PASTELS[(k + (f.seed * 7.0) as usize) % 6];
        m.blob(f.base * Mat4::from_translation(o + right * x + Vec3::Y * 0.16), Vec3::new(0.11, 0.09, 0.11), 2, 5, rgb(col));
    }
    m.sway_since(mk, |_| 0.15);
}

/// Irregular ground patch (fallen leaves / petals) that fades towards the ground colour at its rim.
fn litter(m: &mut MeshBuilder, f: &Frame, r: f32, col: [f32; 3], ground: [f32; 3]) {
    let segs = 9;
    let inner = mix(ground, col, 0.22);
    let outer = mix(ground, col, 0.09);
    let pt = |i: usize, k: f32| {
        let a = i as f32 / segs as f32 * TAU;
        let rr = r * k * (0.7 + 0.45 * h01(f.seed + i as f32, 3.3));
        f.p(a.cos() * rr + 0.2, 0.035, a.sin() * rr)
    };
    let c = f.p(0.2, 0.035, 0.0);
    for i in 0..segs {
        let j = (i + 1) % segs;
        m.tri(c, pt(i, 0.6), pt(j, 0.6), rgb(inner));
        m.quad(pt(i, 0.6), pt(i, 1.0), pt(j, 1.0), pt(j, 0.6), rgb(outer));
    }
}

fn leaf_c(style: &BiomeStyle, k: usize, f: &Frame) -> [f32; 3] {
    shade(style.leaves[k % 3], 0.9 + 0.2 * f.r(1.0))
}

// ------------------------------------------------------------------ vegetation

fn tree(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let trunk = rgb(style.trunk);
    let b = biome_of(style);
    m.frustum(f.at(0.0, 0.9, 0.0), 0.28, 0.16, 0.9, 5, trunk, trunk);
    if p.variant % 3 != 1 {
        m.beam(f.p(0.0, 1.4, 0.0), f.p(0.55, 2.2, 0.1), 0.16, trunk);
    }
    let ci = if b == Biome::Autumn { p.variant as usize % 3 } else { p.variant as usize % 2 };
    let c = leaf_c(style, ci, f);
    let mk = m.mark();
    match p.variant % 3 {
        1 => {
            m.blob(f.at(0.0, 3.3, 0.0), Vec3::new(1.25, 1.9, 1.25), 3, 7, rgb(c));
            m.blob(f.at(0.35, 4.7, 0.1), Vec3::new(0.7, 0.75, 0.7), 2, 6, rgb(shade(c, 1.08)));
        }
        _ => {
            m.blob(f.at(0.0, 2.9, 0.0), Vec3::new(1.6, 1.35, 1.6), 3, 7, rgb(c));
            m.blob(f.at(0.55, 3.75, 0.2), Vec3::new(1.05, 0.9, 1.05), 3, 6, rgb(shade(c, 1.08)));
            m.blob(f.at(-0.7, 2.5, -0.45), Vec3::new(0.95, 0.8, 0.95), 2, 6, rgb(shade(c, 0.94)));
        }
    }
    if p.variant % 3 == 2 && b != Biome::Autumn {
        // fruit / blossom dots
        let fc = if b == Biome::Coast { [1.0, 0.72, 0.3] } else { [0.92, 0.3, 0.3] };
        for k in 0..6 {
            let a = k as f32 * 2.1 + f.seed;
            let v = Vec3::new(a.cos() * 1.45, 2.6 + (k % 3) as f32 * 0.5, a.sin() * 1.45);
            m.blob(f.at(v.x, v.y, v.z), Vec3::splat(0.14), 2, 4, rgb(fc));
        }
    }
    sway_up(m, mk, f.pos.y, 1.8 * f.s, 3.5 * f.s, 0.55);
}

fn birch(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let b = biome_of(style);
    let bark = rgb([0.94, 0.93, 0.88]);
    m.frustum(f.at(0.0, 1.6, 0.0), 0.15, 0.09, 1.6, 6, bark, bark);
    for k in 0..4 {
        let y = 0.5 + k as f32 * 0.65 + f.r(k as f32) * 0.2;
        let r = 0.15 - y * 0.01875 + 0.03;
        m.cube(f.atr(0.0, y, 0.0, Quat::from_rotation_y(k as f32 * 1.3)), Vec3::new(r, 0.035, 0.05), rgb(DARK));
    }
    let c = match b {
        Biome::Autumn => [0.98, 0.78, 0.25],
        Biome::Snow => [0.85, 0.75, 0.35],
        // hoarfrost on the bare winter birches
        Biome::Taiga | Biome::BirchForest => [0.90, 0.91, 0.96],
        _ => mix(style.leaves[1], [0.75, 0.85, 0.35], 0.4),
    };
    let mk = m.mark();
    m.blob(f.at(0.0, 3.4, 0.0), Vec3::new(0.95, 1.4, 0.95), 3, 6, rgb(c));
    m.blob(f.at(0.3, 2.6, 0.25), Vec3::new(0.7, 0.85, 0.7), 2, 6, rgb(shade(c, 0.92)));
    if p.variant % 2 == 0 {
        m.blob(f.at(-0.3, 4.4, -0.1), Vec3::new(0.5, 0.65, 0.5), 2, 5, rgb(shade(c, 1.08)));
    }
    sway_up(m, mk, f.pos.y, 1.8 * f.s, 3.2 * f.s, 0.7);
}

fn blossom(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let trunk = rgb([0.42, 0.28, 0.24]);
    m.frustum(f.at(0.0, 0.8, 0.0), 0.24, 0.16, 0.8, 5, trunk, trunk);
    m.beam(f.p(0.0, 1.4, 0.0), f.p(0.9, 2.4, 0.2), 0.16, trunk);
    m.beam(f.p(0.0, 1.4, 0.0), f.p(-0.8, 2.3, -0.3), 0.15, trunk);
    let pinks = [[0.99, 0.78, 0.85], [0.97, 0.66, 0.78], [1.0, 0.88, 0.92]];
    let mk = m.mark();
    for (k, (x, y, z, r)) in [(0.0f32, 2.9f32, 0.0f32, 1.4f32), (1.0, 2.6, 0.3, 1.0), (-0.9, 2.5, -0.3, 1.0), (0.2, 3.6, -0.2, 0.9)].iter().enumerate() {
        let c = pinks[(k + p.variant as usize) % 3];
        m.blob(f.at(*x, *y, *z), Vec3::new(*r, r * 0.8, *r), 3, 7, rgb(c));
    }
    sway_up(m, mk, f.pos.y, 1.6 * f.s, 3.0 * f.s, 0.55);
    if p.variant % 3 == 0 {
        litter(m, f, 1.8, [0.98, 0.8, 0.86], mix(style.ground_a, style.ground_b, 0.5));
    }
}

fn pine(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let trunk = rgb(style.trunk);
    let snowy = biome_of(style).is_snowy();
    m.frustum(f.at(0.0, 0.6, 0.0), 0.22, 0.16, 0.6, 5, trunk, trunk);
    let c = shade(style.leaves[0], 0.85 + 0.1 * (p.variant % 3) as f32);
    let mk = m.mark();
    let tiers: &[(f32, f32)] = if p.variant % 2 == 0 { &[(1.6, 1.5), (2.7, 1.15), (3.7, 0.8)] } else { &[(1.5, 1.3), (2.4, 1.05), (3.25, 0.82), (4.05, 0.55)] };
    for (i, (y, r)) in tiers.iter().enumerate() {
        let col = shade(c, 1.0 + i as f32 * 0.06);
        m.frustum(f.at(0.0, *y, 0.0), *r, 0.0, 0.75, 7, rgb(col), rgb(shade(col, 0.7)));
        if snowy {
            m.frustum(f.at(0.0, y + 0.42, 0.0), r * 0.55, 0.0, 0.34, 7, rgb(SNOW), rgb(SNOW));
        }
    }
    sway_up(m, mk, f.pos.y, 1.0 * f.s, 3.5 * f.s, 0.4);
}

/// Tall beech (~16 m): long smooth grey trunk, a few limbs, crown high up
fn tall_tree(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = rgb(shade(style.trunk, 1.0 + 0.08 * f.r(2.0)));
    let h = 9.5 + 1.5 * f.r(3.0);
    m.frustum(f.at(0.0, h * 0.5, 0.0), 0.42, 0.2, h * 0.5, 6, bark, bark);
    // root flare
    m.frustum(f.at(0.0, 0.35, 0.0), 0.62, 0.42, 0.35, 6, bark, bark);
    let lean = if p.variant % 2 == 0 { 1.0 } else { -1.0 };
    m.beam(f.p(0.0, h * 0.62, 0.0), f.p(1.6 * lean, h * 0.85, 0.5), 0.13, bark);
    m.beam(f.p(0.0, h * 0.75, 0.0), f.p(-1.3 * lean, h * 0.95, -0.6), 0.11, bark);
    let c = leaf_c(style, p.variant as usize, f);
    let mk = m.mark();
    m.blob(f.at(0.0, h + 1.6, 0.0), Vec3::new(2.6, 2.2, 2.6), 3, 7, rgb(c));
    m.blob(f.at(1.5 * lean, h + 0.4, 0.5), Vec3::new(1.8, 1.4, 1.8), 2, 7, rgb(shade(c, 0.92)));
    m.blob(f.at(-1.2 * lean, h + 0.9, -0.7), Vec3::new(1.7, 1.5, 1.7), 2, 7, rgb(shade(c, 1.06)));
    m.blob(f.at(0.3, h + 3.4, 0.2), Vec3::new(1.5, 1.2, 1.5), 2, 6, rgb(shade(c, 1.12)));
    sway_up(m, mk, f.pos.y, (h - 1.0) * f.s, 5.0 * f.s, 0.5);
}

/// Tall narrow spruce (~17 m): bare lower trunk, many drooping tiers
fn spruce(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let trunk = rgb(shade(style.trunk, 0.85));
    m.frustum(f.at(0.0, 2.0, 0.0), 0.32, 0.22, 2.0, 5, trunk, trunk);
    let c = shade(style.leaves[2], 0.9 + 0.1 * (p.variant % 3) as f32);
    let mk = m.mark();
    let tiers = 7;
    for i in 0..tiers {
        let t = i as f32 / (tiers - 1) as f32;
        let y = 3.4 + t * 12.0;
        let r = 2.4 * (1.0 - t) + 0.45;
        let col = shade(c, 0.92 + t * 0.16);
        m.frustum(f.at(0.0, y, 0.0), r, 0.0, 1.15, 7, rgb(col), rgb(shade(col, 0.7)));
    }
    sway_up(m, mk, f.pos.y, 4.0 * f.s, 12.0 * f.s, 0.35);
}

/// Stack of felled logs along local X (4 m), cut ends showing
fn log_pile(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = rgb(shade(style.trunk, 0.95));
    let cut = rgb([0.86, 0.70, 0.48]);
    let rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let rows: &[usize] = if p.variant % 2 == 0 { &[4, 3, 2] } else { &[5, 4] };
    let r = 0.26;
    for (row, &n) in rows.iter().enumerate() {
        for k in 0..n {
            let z = (k as f32 - (n - 1) as f32 * 0.5) * r * 2.0;
            let y = r + row as f32 * r * 1.75;
            let x = f.r(k as f32 + row as f32 * 7.0) * 0.3 - 0.15;
            m.cylinder(f.atr(x, y, z, rot), r * (0.9 + 0.2 * f.r(k as f32 * 3.0)), 2.0, 7, bark, cut);
        }
    }
}

/// Snow-laden taiga spruce (~13 m): short bare trunk, dark drooping tiers, each carrying a
/// heavy snow cap that leaves a green fringe underneath. Kept lean (~300 vertices): the
/// taiga has thousands of them.
fn snow_spruce(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let trunk = rgb(shade(style.trunk, 0.8));
    m.frustum(f.at(0.0, 1.3, 0.0), 0.3, 0.2, 1.3, 4, trunk, trunk);
    let c = shade(style.leaves[(p.variant % 2) as usize], 0.88 + 0.16 * f.r(4.0));
    // how much snow it carries (fresh dump vs. wind-shaken)
    let load = 0.5 + 0.18 * f.r(5.0);
    let mk = m.mark();
    let tiers = 5;
    let segs = 6;
    let spin = f.r(6.0) * std::f32::consts::TAU;
    for i in 0..tiers {
        let t = i as f32 / (tiers - 1) as f32;
        let y = 2.8 + t * 8.6;
        let r = 2.6 * (1.0 - t) + 0.55;
        let hh = 1.45 - 0.3 * t;
        let col = shade(c, 0.9 + t * 0.14);
        // twist each tier so the facets don't line up
        let rot = Quat::from_rotation_y(spin + i as f32 * 0.5);
        m.frustum(f.atr(0.0, y, 0.0, rot), r, 0.0, hh, segs, rgb(col), rgb(shade(col, 0.6)));
        // snow cap: the sides of a slightly wider cone over the upper part of the tier (its
        // base would be hidden inside the tier, so it has none)
        let cut = 1.0 - load;
        let base_y = y - hh + 2.0 * hh * cut;
        let top = f.p(0.0, y + hh + 0.06, 0.0);
        let cr = r * (1.0 - cut) * 1.08 + 0.04;
        let snow = rgb(shade(SNOW, 0.97 + 0.04 * f.r(i as f32 + 9.0)));
        let ring = |k: usize| {
            let a = spin + i as f32 * 0.5 + k as f32 / segs as f32 * std::f32::consts::TAU;
            f.p(a.cos() * cr, base_y, a.sin() * cr)
        };
        for k in 0..segs {
            m.tri(ring((k + 1) % segs), ring(k), top, snow);
        }
    }
    sway_up(m, mk, f.pos.y, 3.0 * f.s, 10.0 * f.s, 0.25);
}

/// Scots pine of the northern forest (~14 m): long bare trunk glowing orange up top, a
/// flat-topped crown of dark clumps, each with snow lying on it
fn snow_pine(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let low = rgb(shade(style.trunk, 0.85));
    let high = rgb([0.78, 0.46, 0.28]);
    let h = 10.0 + 1.5 * f.r(3.0);
    m.frustum(f.at(0.0, h * 0.5, 0.0), 0.32, 0.17, h * 0.5, 5, low, high);
    let lean = if p.variant % 2 == 0 { 1.0 } else { -1.0 };
    m.beam(f.p(0.0, h * 0.85, 0.0), f.p(1.4 * lean, h * 0.97, 0.4), 0.1, high);
    let c = shade(style.leaves[0], 0.95 + 0.12 * f.r(1.0));
    let mk = m.mark();
    let clumps = [(0.0f32, h + 1.2, 0.0f32, 2.0f32, 1.05f32), (1.6 * lean, h + 0.3, 0.4, 1.45, 0.75), (-1.1 * lean, h + 0.6, -0.6, 1.35, 0.72)];
    for (k, (x, y, z, rx, ry)) in clumps.iter().enumerate() {
        m.blob(f.at(*x, *y, *z), Vec3::new(*rx, *ry, *rx), 2, 6, rgb(shade(c, 0.92 + 0.06 * k as f32)));
        // snow lying on top of the clump
        m.blob(f.at(*x, y + ry * 0.55, *z), Vec3::new(rx * 0.82, ry * 0.42, rx * 0.82), 2, 6, rgb(SNOW));
    }
    sway_up(m, mk, f.pos.y, (h - 1.0) * f.s, 4.0 * f.s, 0.35);
}

fn palm(m: &mut MeshBuilder, f: &Frame, style: &BiomeStyle) {
    let trunk = rgb(style.trunk);
    let mut prev = Vec3::ZERO;
    for i in 0..5 {
        let y = i as f32 * 0.9;
        let p2 = Vec3::new((y * 0.15).powi(2), y + 0.9, 0.0);
        let mid = (prev + p2) * 0.5;
        m.frustum(f.base * Mat4::from_translation(mid), 0.22 - i as f32 * 0.02, 0.2 - i as f32 * 0.02, 0.45, 5, if i % 2 == 0 { trunk } else { rgb(shade(style.trunk, 0.85)) }, trunk);
        prev = p2;
    }
    let leaf = style.leaves[1];
    let mk = m.mark();
    for k in 0..7 {
        let a = k as f32 / 7.0 * TAU + f.seed;
        let rot = Quat::from_rotation_y(a) * Quat::from_rotation_z(-0.45);
        m.box_tapered(f.base * Mat4::from_translation(prev + Vec3::new(a.cos() * 1.1, 0.0, -a.sin() * 1.1)) * Mat4::from_quat(rot), Vec3::new(1.3, 0.04, 0.32), 0.35, rgb(shade(leaf, 0.9 + 0.05 * (k % 3) as f32)));
    }
    let top_y = f.pos.y + prev.y * f.s;
    m.sway_since(mk, move |q| ((q.y - top_y + 1.0) / 1.5).clamp(0.0, 1.0) * 0.6);
    for k in 0..3 {
        let a = k as f32 * 2.1;
        m.blob(f.base * Mat4::from_translation(prev + Vec3::new(a.cos() * 0.25, -0.25, a.sin() * 0.25)), Vec3::splat(0.17), 2, 5, rgb([0.55, 0.4, 0.25]));
    }
}

fn bush(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let b = biome_of(style);
    let base = if b.is_snowy() { [0.35, 0.5, 0.42] } else { style.leaves[p.variant as usize % 2] };
    let c = rgb(shade(base, 0.85));
    let mk = m.mark();
    m.blob(f.at(0.0, 0.45, 0.0), Vec3::new(0.9, 0.6, 0.9), 2, 6, c);
    m.blob(f.at(0.55, 0.35, 0.3), Vec3::new(0.6, 0.45, 0.6), 2, 5, rgb(shade(base, 0.95)));
    m.blob(f.at(-0.4, 0.3, 0.4), Vec3::new(0.5, 0.38, 0.5), 2, 5, rgb(shade(base, 0.8)));
    if b.is_snowy() {
        m.blob(f.at(0.0, 0.85, 0.0), Vec3::new(0.65, 0.22, 0.65), 2, 6, rgb(SNOW));
    }
    sway_up(m, mk, f.pos.y, 0.2 * f.s, 0.8 * f.s, 0.25);
    if p.variant % 3 == 1 && b != Biome::Desert {
        let berry = if b.is_snowy() { [0.85, 0.2, 0.25] } else { [[0.9, 0.25, 0.35], [0.45, 0.35, 0.8], [0.98, 0.95, 0.98]][(f.seed * 3.0) as usize % 3] };
        for k in 0..7 {
            let a = k as f32 * 2.4 + f.seed;
            m.blob(f.at(a.cos() * 0.75, 0.45 + (k % 3) as f32 * 0.15, a.sin() * 0.75), Vec3::splat(0.09), 1, 4, rgb(berry));
        }
    }
}

fn rock(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let b = biome_of(style);
    let c = shade(style.cliff, 0.85 + 0.1 * (p.variant % 3) as f32);
    m.box_tapered(f.base * Mat4::from_translation(Vec3::new(0.0, 0.35, 0.0)) * Mat4::from_rotation_x(0.2), Vec3::new(0.9, 0.6, 0.75), 0.6, rgb(c));
    m.box_tapered(f.base * Mat4::from_translation(Vec3::new(0.5, 0.25, 0.4)) * Mat4::from_rotation_z(0.3), Vec3::new(0.45, 0.35, 0.4), 0.5, rgb(shade(style.cliff, 1.05)));
    match b {
        Biome::Meadow | Biome::Autumn | Biome::Coast if p.variant % 2 == 0 => {
            m.blob(f.at(-0.05, 0.92, 0.05), Vec3::new(0.6, 0.12, 0.5), 2, 6, rgb([0.42, 0.62, 0.3]));
        }
        Biome::Snow | Biome::Taiga | Biome::BirchForest => {
            m.blob(f.at(-0.05, 0.9, 0.05), Vec3::new(0.6, 0.14, 0.5), 2, 6, rgb(SNOW));
        }
        _ => {}
    }
}

fn cactus(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let c = rgb([0.36, 0.62, 0.38]);
    let c2 = rgb([0.42, 0.7, 0.42]);
    m.frustum(f.at(0.0, 1.1, 0.0), 0.3, 0.27, 1.1, 8, c, c);
    m.blob(f.at(0.0, 2.2, 0.0), Vec3::new(0.27, 0.22, 0.27), 2, 8, c2);
    for (sx, h) in [(1.0f32, 1.1f32), (-1.0, 1.5)] {
        if sx < 0.0 && p.variant % 2 == 1 {
            continue;
        }
        m.cylinder(f.at(sx * 0.42, h, 0.0) * Mat4::from_rotation_z(FRAC_PI_2), 0.15, 0.16, 6, c, c);
        m.cylinder(f.at(sx * 0.58, h + 0.38, 0.0), 0.15, 0.38, 6, c, c);
        m.blob(f.at(sx * 0.58, h + 0.76, 0.0), Vec3::splat(0.15), 2, 6, c2);
    }
    if p.variant % 3 != 2 {
        m.blob(f.at(0.0, 2.43, 0.0), Vec3::new(0.12, 0.08, 0.12), 2, 5, rgb(style.leaves[2]));
    }
}

fn flowers(m: &mut MeshBuilder, f: &Frame, style: &BiomeStyle) {
    let mk = m.mark();
    for k in 0..7 {
        let a = k as f32 * 1.7 + f.seed;
        let r = 0.25 + (k as f32 * 0.37) % 0.7;
        let pos = Vec3::new(a.cos() * r, 0.0, a.sin() * r);
        let c = [style.leaves[2], [1.0, 0.95, 0.6], [0.95, 0.95, 1.0], [0.75, 0.6, 0.95]][k % 4];
        m.tri(f.p_v(pos - Vec3::X * 0.03), f.p_v(pos + Vec3::X * 0.03), f.p_v(pos + Vec3::Y * 0.34), rgb([0.3, 0.55, 0.25]));
        m.blob(f.base * Mat4::from_translation(pos + Vec3::Y * 0.36), Vec3::new(0.1, 0.06, 0.1), 2, 5, rgb(c));
        if k % 2 == 0 {
            m.blob(f.base * Mat4::from_translation(pos + Vec3::Y * 0.4), Vec3::splat(0.04), 1, 4, rgb([0.98, 0.85, 0.3]));
        }
    }
    sway_up(m, mk, f.pos.y, 0.0, 0.4 * f.s, 0.6);
}

fn grass(m: &mut MeshBuilder, f: &Frame, style: &BiomeStyle) {
    let b = biome_of(style);
    let g = match b {
        Biome::Autumn => [0.72, 0.62, 0.3],
        Biome::Desert => [0.78, 0.7, 0.42],
        Biome::Snow | Biome::Taiga => [0.55, 0.62, 0.5],
        // dry winter stalks and seed heads poking out of the drift
        Biome::BirchForest => [0.70, 0.58, 0.40],
        _ => shade(style.ground_a, 0.85),
    };
    let mk = m.mark();
    for k in 0..6 {
        let a = k as f32 * 1.1 + f.seed;
        let r = 0.1 + (k % 3) as f32 * 0.12;
        let p0 = Vec3::new(a.cos() * r, 0.0, a.sin() * r);
        let lean = Vec3::new(a.cos(), 0.0, a.sin()) * 0.18;
        let h = 0.45 + (k % 3) as f32 * 0.15;
        let side = Vec3::new(-a.sin(), 0.0, a.cos()) * 0.05;
        m.tri(f.p_v(p0 - side), f.p_v(p0 + side), f.p_v(p0 + lean + Vec3::Y * h), rgb(shade(g, 0.9 + 0.08 * (k % 3) as f32)));
    }
    sway_up(m, mk, f.pos.y, 0.0, 0.6 * f.s, 0.8);
}

fn mushroom(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let caps = [[0.9, 0.25, 0.22], [0.95, 0.6, 0.3], [0.85, 0.7, 0.55]];
    let cap = caps[p.variant as usize % 3];
    for (k, (x, z, s)) in [(0.0f32, 0.0f32, 1.0f32), (0.35, 0.2, 0.65), (-0.25, 0.3, 0.5)].iter().enumerate() {
        m.frustum(f.at(*x, 0.15 * s, *z), 0.07 * s, 0.06 * s, 0.15 * s, 4, rgb(CREAM), rgb(CREAM));
        m.blob(f.at(*x, 0.3 * s, *z), Vec3::new(0.22 * s, 0.13 * s, 0.22 * s), 2, 6, rgb(cap));
        if p.variant % 3 == 0 && k == 0 {
            for d in 0..4 {
                let a = d as f32 * 1.6;
                m.blob(f.at(x + a.cos() * 0.12 * s, 0.39 * s, z + a.sin() * 0.12 * s), Vec3::splat(0.035 * s), 1, 4, rgb(WHITE));
            }
        }
    }
}

fn flower_field(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let palettes: [[[f32; 3]; 2]; 4] = [
        [[0.68, 0.55, 0.9], [0.6, 0.45, 0.85]],  // lavender
        [[0.95, 0.35, 0.4], [0.98, 0.85, 0.35]], // tulips
        [[0.98, 0.8, 0.25], [0.95, 0.7, 0.2]],   // sunflowers
        [[0.97, 0.97, 1.0], [0.98, 0.65, 0.75]], // daisies & pinks
    ];
    let pal = palettes[p.variant as usize % 4];
    // soft soil rows
    for row in 0..5 {
        let z = (row as f32 - 2.0) * 1.2;
        m.cube(f.at(0.0, 0.02, z), Vec3::new(4.2, 0.04, 0.4), rgb(shade(style.ground_a, 0.82)));
    }
    let mk = m.mark();
    for row in 0..5 {
        for k in 0..12 {
            let x = (k as f32 - 5.5) * 0.7 + (f.r(k as f32 + row as f32 * 13.0) - 0.5) * 0.2;
            let z = (row as f32 - 2.0) * 1.2;
            let c = pal[(k + row) % 2];
            let h = 0.45 + f.r(k as f32 * 3.1 + row as f32) * 0.2;
            let b = Vec3::new(x, 0.0, z);
            m.tri(f.p_v(b - Vec3::X * 0.06), f.p_v(b + Vec3::X * 0.06), f.p_v(b + Vec3::Y * h), rgb([0.32, 0.56, 0.26]));
            let t = b + Vec3::Y * h;
            let s = 0.13;
            let pts = [t + Vec3::new(-s, 0.0, 0.0), t + Vec3::new(0.0, 0.0, -s), t + Vec3::new(s, 0.0, 0.0), t + Vec3::new(0.0, 0.0, s)];
            let tip = t + Vec3::Y * s * 1.2;
            for i in 0..4 {
                m.tri(f.p_v(pts[i]), f.p_v(pts[(i + 1) % 4]), f.p_v(tip), rgb(shade(c, 0.92 + 0.08 * (i % 2) as f32)));
            }
        }
    }
    sway_up(m, mk, f.pos.y, 0.0, 0.6 * f.s, 0.5);
}

// ------------------------------------------------------------------ farm & village

fn plinth(m: &mut MeshBuilder, f: &Frame, hx: f32, hz: f32) {
    m.cube(f.at(0.0, -1.0, 0.0), Vec3::new(hx + 0.15, 1.2, hz + 0.15), rgb(STONE));
}

fn cottage(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let b = biome_of(style);
    // Polish cottages are whitewashed (and painted with flowers, see `zalipie`)
    let walls = if b == Biome::Poland { [0.97, 0.97, 0.95] } else { [[0.98, 0.94, 0.84], [0.96, 0.88, 0.8], [0.9, 0.92, 0.96]][p.variant as usize % 3] };
    let roof = match b {
        Biome::Poland => [[0.78, 0.35, 0.28], [0.58, 0.46, 0.32], [0.36, 0.44, 0.6]][p.variant as usize % 3],
        Biome::Coast => [0.35, 0.55, 0.8],
        Biome::Autumn => [0.65, 0.35, 0.25],
        Biome::Snow | Biome::Taiga | Biome::BirchForest => SNOW,
        _ => [[0.85, 0.42, 0.35], [0.82, 0.68, 0.42], [0.45, 0.6, 0.82]][p.variant as usize % 3],
    };
    let (hx, hz, h) = (3.0, 2.3, 2.6);
    plinth(m, f, hx, hz);
    m.cube(f.at(0.0, h * 0.5, 0.0), Vec3::new(hx, h * 0.5, hz), rgb(walls));
    // timber corners
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        m.cube(f.at(sx * hx, h * 0.5 - 0.03, sz * hz), Vec3::new(0.12, h * 0.5 - 0.03, 0.12), rgb(WOOD_D));
    }
    gable(m, f, hx, hz, h, h + 2.0, 0.45, roof, walls);
    // chimney
    m.cube(f.at(1.6, h + 2.0, 0.9), Vec3::new(0.3, 0.9, 0.3), rgb([0.75, 0.45, 0.38]));
    m.cube(f.at(1.6, h + 2.9, 0.9), Vec3::new(0.36, 0.08, 0.36), rgb(STONE));
    // door + windows front (-Z) and back
    let door = PASTELS[(p.variant as usize + 1) % 6];
    m.cube(f.at(0.0, 0.95, -hz - 0.04), Vec3::new(0.5, 0.95, 0.05), rgb(door));
    m.blob(f.at(0.32, 0.95, -hz - 0.1), Vec3::splat(0.06), 1, 4, rgb([0.95, 0.85, 0.4]));
    m.cube(f.at(0.0, 2.0, -hz - 0.2), Vec3::new(0.75, 0.05, 0.3), rgb(roof));
    let sh = Some(shade(door, 0.9));
    for sx in [-1.0f32, 1.0] {
        window(m, f, Vec3::new(sx * 1.8, 1.45, -hz), Vec3::NEG_Z, 0.8, 0.8, WHITE, [0.55, 0.72, 0.85], sh);
        flower_box(m, f, Vec3::new(sx * 1.8, 0.9, -hz), Vec3::NEG_Z, 1.0);
        window(m, f, Vec3::new(sx * 1.4, 1.45, hz), Vec3::Z, 0.8, 0.8, WHITE, [0.55, 0.72, 0.85], sh);
    }
    window(m, f, Vec3::new(hx, 1.45, 0.0), Vec3::X, 0.7, 0.7, WHITE, [0.55, 0.72, 0.85], None);
    window(m, f, Vec3::new(-hx, 3.3, 0.0), Vec3::NEG_X, 0.6, 0.6, WHITE, [0.55, 0.72, 0.85], None);
    if b == Biome::Poland {
        // Zalipie: bright flowers painted all over the white walls
        zalipie(m, f, hx, hz, h, p.variant as usize);
    }
    // front path stones
    for k in 0..3 {
        m.cube(f.at(0.1 * (k % 2) as f32, 0.03, -hz - 0.9 - k as f32 * 0.8), Vec3::new(0.35, 0.05, 0.3), rgb(STONE));
    }
}

fn barn(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let red = [[0.78, 0.3, 0.26], [0.85, 0.55, 0.3], [0.55, 0.6, 0.75]][p.variant as usize % 3];
    let (hx, hz, h) = (3.2, 4.0, 3.2);
    plinth(m, f, hx, hz);
    m.cube(f.at(0.0, h * 0.5, 0.0), Vec3::new(hx, h * 0.5, hz), rgb(red));
    // gambrel roof (ridge along Z)
    let roof = rgb([0.4, 0.38, 0.42]);
    let prof = [(-hx - 0.4, h - 0.2), (-hx * 0.65, h + 1.6), (0.0, h + 2.4), (hx * 0.65, h + 1.6), (hx + 0.4, h - 0.2)];
    for k in 0..4 {
        let (a, b) = (prof[k], prof[k + 1]);
        m.quad(f.p(a.0, a.1, -hz - 0.3), f.p(b.0, b.1, -hz - 0.3), f.p(b.0, b.1, hz + 0.3), f.p(a.0, a.1, hz + 0.3), roof);
    }
    for sz in [-1.0f32, 1.0] {
        let z = sz * hz;
        m.poly(&[f.p(-hx, h, z), f.p(-hx * 0.65, h + 1.6, z), f.p(0.0, h + 2.4, z), f.p(hx * 0.65, h + 1.6, z), f.p(hx, h, z)], rgb(red));
        // big doors with white X trim
        let zz = z + sz * 0.03;
        m.quad(f.p(-1.4, 0.0, zz), f.p(1.4, 0.0, zz), f.p(1.4, 2.6, zz), f.p(-1.4, 2.6, zz), rgb(shade(red, 0.85)));
        let zt = z + sz * 0.11;
        for (a, b) in [((-1.4, 0.0), (1.4, 2.6)), ((1.4, 0.0), (-1.4, 2.6)), ((-1.4, 2.6), (1.4, 2.6)), ((-1.4, 0.0), (-1.4, 2.6)), ((1.4, 0.0), (1.4, 2.6)), ((0.0, 0.0), (0.0, 2.6))] {
            m.beam(f.p(a.0, a.1, zt), f.p(b.0, b.1, zt), 0.14, rgb(WHITE));
        }
        window(m, f, Vec3::new(0.0, h + 1.0, z), Vec3::Z * sz, 0.8, 0.7, WHITE, [0.35, 0.3, 0.3], None);
    }
    // weathervane
    m.beam(f.p(0.0, h + 2.4, 0.0), f.p(0.0, h + 3.4, 0.0), 0.06, rgb(DARK));
    m.tri(f.p(0.0, h + 3.3, -0.4), f.p(0.0, h + 3.3, 0.4), f.p(0.0, h + 3.6, 0.3), rgb(DARK));
}

fn windmill(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    plinth(m, f, 2.0, 2.0);
    let body = [CREAM, [0.92, 0.88, 0.82], WHITE][p.variant as usize % 3];
    m.frustum(f.at(0.0, 3.5, 0.0), 2.1, 1.35, 3.5, 8, rgb(body), rgb(body));
    m.frustum(f.at(0.0, 7.6, 0.0), 1.55, 0.2, 0.9, 8, rgb([0.75, 0.38, 0.3]), rgb([0.75, 0.38, 0.3]));
    m.cube(f.at(0.0, 1.0, -1.95), Vec3::new(0.5, 1.0, 0.1), rgb(WOOD));
    window(m, f, Vec3::new(0.0, 4.5, -1.6), Vec3::NEG_Z, 0.6, 0.7, WOOD_D, [0.55, 0.72, 0.85], None);
    // sails
    let hub = Vec3::new(0.0, 7.2, -1.7);
    m.cylinder(f.at(hub.x, hub.y, hub.z) * Mat4::from_rotation_x(FRAC_PI_2), 0.28, 0.25, 8, rgb(WOOD_D), rgb(WOOD_D));
    let spin = p.variant as f32 * 0.4 + 0.3;
    for k in 0..4 {
        let a = spin + k as f32 * FRAC_PI_2;
        let d = Vec3::new(a.cos(), a.sin(), 0.0);
        let side = Vec3::new(-a.sin(), a.cos(), 0.0);
        let h = hub - Vec3::Z * 0.3;
        m.beam(f.p_v(h), f.p_v(h + d * 5.0), 0.16, rgb(WOOD_D));
        let q = [h + d * 1.0, h + d * 4.8, h + d * 4.8 + side * 1.0, h + d * 1.0 + side * 1.0];
        m.quad(f.p_v(q[0]), f.p_v(q[1]), f.p_v(q[2]), f.p_v(q[3]), rgb(WHITE));
        for t in [0.33f32, 0.66] {
            m.beam(f.p_v(h + d * (1.0 + 3.8 * t) - Vec3::Z * 0.05), f.p_v(h + d * (1.0 + 3.8 * t) + side * 1.0 - Vec3::Z * 0.05), 0.06, rgb(WOOD_D));
        }
    }
}

fn fence(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let b = biome_of(style);
    let picket = b == Biome::Coast || (b == Biome::Meadow && p.variant % 2 == 1);
    let col = if picket { WHITE } else if b.is_snowy() { [0.5, 0.38, 0.28] } else { WOOD };
    for x in [-2.0f32, 0.0, 2.0] {
        m.cube(f.at(x, 0.55, 0.0), Vec3::new(0.08, 0.55, 0.08), rgb(shade(col, 0.9)));
    }
    if picket {
        m.cube(f.at(0.0, 0.35, 0.0), Vec3::new(2.0, 0.05, 0.03), rgb(col));
        m.cube(f.at(0.0, 0.75, 0.0), Vec3::new(2.0, 0.05, 0.03), rgb(col));
        for k in 0..9 {
            let x = -1.8 + k as f32 * 0.45;
            let z = -0.05;
            m.quad(f.p(x - 0.07, 0.05, z), f.p(x + 0.07, 0.05, z), f.p(x + 0.07, 0.85, z), f.p(x - 0.07, 0.85, z), rgb(col));
            m.tri(f.p(x - 0.07, 0.85, z), f.p(x + 0.07, 0.85, z), f.p(x, 0.97, z), rgb(col));
        }
    } else {
        for y in [0.45f32, 0.85] {
            m.beam(f.p(-2.05, y, 0.0), f.p(2.05, y + 0.04, 0.0), 0.11, rgb(col));
        }
        if b.is_snowy() {
            m.cube(f.at(0.0, 0.92, 0.0), Vec3::new(2.0, 0.04, 0.11), rgb(SNOW));
        }
    }
}

fn hay_bale(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let c = [0.93, 0.80, 0.45];
    if p.variant % 2 == 0 {
        m.cylinder(f.at(0.0, 0.5, 0.0) * Mat4::from_rotation_z(FRAC_PI_2), 0.5, 0.95, 9, rgb(c), rgb([0.85, 0.72, 0.38]));
        m.cylinder(f.at(0.0, 0.5, 0.0) * Mat4::from_rotation_z(FRAC_PI_2), 0.535, 0.06, 9, rgb([0.8, 0.5, 0.3]), rgb([0.8, 0.5, 0.3]));
    } else {
        m.bevel_box(f.at(0.0, 0.42, 0.0), Vec3::new(1.0, 0.42, 0.5), 0.08, rgb(c));
        for x in [-0.5f32, 0.5] {
            m.cube(f.at(x, 0.42, 0.0), Vec3::new(0.03, 0.45, 0.53), rgb([0.8, 0.5, 0.3]));
        }
    }
}

fn picnic(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let c = PASTELS[p.variant as usize % 6];
    for i in 0..4 {
        for j in 0..4 {
            let col = if (i + j) % 2 == 0 { c } else { WHITE };
            let (x, z) = (-0.9 + i as f32 * 0.6, -0.9 + j as f32 * 0.6);
            m.quad(f.p(x - 0.3, 0.04, z - 0.3), f.p(x + 0.3, 0.04, z - 0.3), f.p(x + 0.3, 0.04, z + 0.3), f.p(x - 0.3, 0.04, z + 0.3), rgb(col));
        }
    }
    // basket with handle
    m.bevel_box(f.at(0.5, 0.2, 0.3), Vec3::new(0.3, 0.17, 0.22), 0.04, rgb([0.78, 0.55, 0.32]));
    m.beam(f.p(0.25, 0.37, 0.3), f.p(0.5, 0.55, 0.3), 0.04, rgb(WOOD_D));
    m.beam(f.p(0.5, 0.55, 0.3), f.p(0.75, 0.37, 0.3), 0.04, rgb(WOOD_D));
    // plates + cake
    for (x, z) in [(-0.5f32, -0.4f32), (-0.3, 0.45)] {
        m.cylinder(f.at(x, 0.08, z), 0.18, 0.015, 8, rgb(WHITE), rgb(WHITE));
    }
    m.cylinder(f.at(-0.1, 0.17, 0.0), 0.2, 0.09, 8, rgb([0.98, 0.85, 0.75]), rgb([0.98, 0.6, 0.7]));
    m.blob(f.at(-0.1, 0.3, 0.0), Vec3::splat(0.05), 1, 4, rgb([0.9, 0.2, 0.25]));
}

fn camper(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let c = PASTELS[(p.variant as usize + 2) % 6];
    m.bevel_box(f.at(0.0, 1.35, 0.0), Vec3::new(1.05, 0.95, 2.3), 0.3, rgb(CREAM));
    m.cube(f.at(0.0, 0.95, 0.0), Vec3::new(1.08, 0.5, 2.32), rgb(c));
    m.cube(f.at(0.0, 1.5, 0.0), Vec3::new(1.11, 0.06, 2.35), rgb(shade(c, 0.85)));
    for z in [-1.4f32, 1.4] {
        for sx in [-1.0f32, 1.0] {
            m.cylinder(f.at(sx * 1.0, 0.38, z) * Mat4::from_rotation_z(FRAC_PI_2), 0.38, 0.14, 10, rgb(DARK), rgb([0.85, 0.85, 0.85]));
        }
    }
    // windscreen + side windows
    m.quad(f.p(-0.9, 1.6, -2.32), f.p(0.9, 1.6, -2.32), f.p(0.85, 2.05, -2.2), f.p(-0.85, 2.05, -2.2), rgb([0.55, 0.72, 0.85]));
    for z in [-0.6f32, 0.9] {
        window(m, f, Vec3::new(1.05, 1.8, z), Vec3::X, 0.9, 0.45, WHITE, [0.55, 0.72, 0.85], None);
    }
    // striped awning + chairs
    for k in 0..6 {
        let z0 = -1.5 + k as f32 * 0.5;
        let col = if k % 2 == 0 { c } else { WHITE };
        m.quad(f.p(1.08, 2.15, z0), f.p(1.08, 2.15, z0 + 0.5), f.p(2.4, 1.85, z0 + 0.5), f.p(2.4, 1.85, z0), rgb(col));
    }
    for z in [-1.5f32, 1.5] {
        m.beam(f.p(2.4, 0.0, z), f.p(2.4, 1.85, z), 0.05, rgb(DARK));
    }
    for (k, z) in [-0.5f32, 0.6].iter().enumerate() {
        let cc = PASTELS[(p.variant as usize + 4 + k) % 6];
        m.cube(f.at(2.0, 0.45, *z), Vec3::new(0.25, 0.04, 0.25), rgb(cc));
        m.cube(f.atr(2.22, 0.75, *z, Quat::from_rotation_z(0.2)), Vec3::new(0.03, 0.3, 0.25), rgb(cc));
        for (dx, dz) in [(-0.2f32, -0.2f32), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)] {
            m.beam(f.p(2.0 + dx, 0.0, z + dz), f.p(2.0 + dx * 0.6, 0.45, z + dz * 0.6), 0.03, rgb(DARK));
        }
    }
}

fn tent(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let c = PASTELS[p.variant as usize % 6];
    // A-frame ridge tent with a striped side
    let (hl, hw, h) = (1.4, 1.2, 1.5);
    for sx in [-1.0f32, 1.0] {
        for k in 0..4 {
            let z0 = -hl + k as f32 * hl * 0.5;
            let col = if k % 2 == 0 { c } else { WHITE };
            m.quad(f.p(sx * hw, 0.0, z0), f.p(sx * hw, 0.0, z0 + hl * 0.5), f.p(0.0, h, z0 + hl * 0.5), f.p(0.0, h, z0), rgb(col));
        }
    }
    m.tri(f.p(-hw, 0.0, hl), f.p(hw, 0.0, hl), f.p(0.0, h, hl), rgb(shade(c, 0.9)));
    m.tri(f.p(-hw, 0.0, -hl), f.p(hw, 0.0, -hl), f.p(0.0, h, -hl), rgb(shade(c, 0.9)));
    m.tri(f.p(-0.45, 0.0, -hl - 0.035), f.p(0.45, 0.0, -hl - 0.035), f.p(0.0, 1.0, -hl - 0.035), rgb(DARK));
    m.beam(f.p(0.0, 0.0, -hl - 0.05), f.p(0.0, h + 0.3, -hl - 0.05), 0.05, rgb(WOOD_D));
    let mk = m.mark();
    m.tri(f.p(0.0, h + 0.3, -hl - 0.05), f.p(0.0, h + 0.05, -hl - 0.05), f.p(0.45, h + 0.2, -hl - 0.05), rgb(PASTELS[(p.variant as usize + 3) % 6]));
    sway_up(m, mk, f.pos.y, h, 0.5, 0.7);
}

fn hay_wagon(m: &mut MeshBuilder, f: &Frame, _p: &Prop) {
    m.cube(f.at(0.0, 0.85, 0.0), Vec3::new(1.0, 0.1, 1.8), rgb(WOOD));
    for sx in [-1.0f32, 1.0] {
        m.cube(f.at(sx * 1.0, 1.1, 0.0), Vec3::new(0.05, 0.25, 1.83), rgb(WOOD_D));
        for z in [-1.2f32, 1.2] {
            m.cylinder(f.at(sx * 1.08, 0.5, z) * Mat4::from_rotation_z(FRAC_PI_2), 0.5, 0.06, 10, rgb(WOOD_D), rgb([0.8, 0.3, 0.25]));
        }
    }
    m.bevel_box(f.at(0.0, 1.45, 0.0), Vec3::new(0.95, 0.5, 1.7), 0.25, rgb([0.95, 0.82, 0.45]));
    m.blob(f.at(0.0, 1.95, 0.2), Vec3::new(0.8, 0.35, 1.2), 2, 7, rgb([0.97, 0.86, 0.5]));
    m.beam(f.p(0.0, 0.8, -1.8), f.p(0.0, 0.4, -3.0), 0.08, rgb(WOOD_D));
    for k in 0..3 {
        m.blob(f.at(-0.4 + k as f32 * 0.4, 2.2, -0.6 + k as f32 * 0.5), Vec3::new(0.25, 0.12, 0.35), 1, 5, rgb([0.95, 0.6, 0.25]));
    }
}

fn beehive(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    for (k, x) in [-0.8f32, 0.8].iter().enumerate() {
        if k == 1 && p.variant % 2 == 1 {
            continue;
        }
        m.cube(f.at(*x, 0.15, 0.0), Vec3::new(0.35, 0.15, 0.35), rgb(WOOD_D));
        for j in 0..3 {
            let col = if j % 2 == 0 { WHITE } else { [0.98, 0.85, 0.4] };
            m.cube(f.at(*x, 0.42 + j as f32 * 0.26, 0.0), Vec3::new(0.32, 0.12, 0.32), rgb(col));
        }
        m.box_tapered(f.at(*x, 1.22, 0.0), Vec3::new(0.4, 0.1, 0.4), 0.6, rgb([0.75, 0.42, 0.32]));
        m.cube(f.at(*x, 0.34, -0.33), Vec3::new(0.12, 0.02, 0.02), rgb(DARK));
    }
    for k in 0..4 {
        let a = k as f32 * 1.7 + f.seed;
        let v = Vec3::new(a.cos() * 0.9, 1.0 + (k % 2) as f32 * 0.4, a.sin() * 0.6);
        m.blob(f.at(v.x, v.y, v.z), Vec3::new(0.07, 0.05, 0.05), 1, 4, rgb([0.98, 0.8, 0.2]));
    }
}

fn pumpkin(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let n = 2 + p.variant as usize % 3;
    for k in 0..n {
        let a = k as f32 * 2.3 + f.seed;
        let r = if k == 0 { 0.0 } else { 0.7 };
        let s = if k == 0 { 1.0 } else { 0.7 };
        let (x, z) = (a.cos() * r, a.sin() * r);
        let col = if k == 2 { [0.95, 0.85, 0.6] } else { [0.95, 0.52, 0.18] };
        for j in 0..3 {
            let ang = j as f32 * PI / 3.0;
            m.blob(f.atr(x, 0.3 * s, z, Quat::from_rotation_y(ang)), Vec3::new(0.42 * s, 0.32 * s, 0.22 * s), 2, 6, rgb(shade(col, 0.95 + 0.05 * (j % 2) as f32)));
        }
        m.frustum(f.at(x, 0.66 * s, z), 0.05 * s, 0.035 * s, 0.07 * s, 5, rgb([0.4, 0.5, 0.22]), rgb([0.4, 0.5, 0.22]));
        m.blob(f.atr(x + 0.12 * s, 0.6 * s, z, Quat::from_rotation_y(a)), Vec3::new(0.16 * s, 0.03, 0.1 * s), 1, 5, rgb([0.35, 0.55, 0.25]));
    }
}

fn scarecrow(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    m.beam(f.p(0.0, 0.0, 0.0), f.p(0.0, 2.0, 0.0), 0.1, rgb(WOOD_D));
    m.beam(f.p(-0.9, 1.45, 0.0), f.p(0.9, 1.45, 0.0), 0.08, rgb(WOOD_D));
    let shirt = [[0.75, 0.3, 0.28], [0.35, 0.5, 0.75], [0.45, 0.6, 0.35]][p.variant as usize % 3];
    let mk = m.mark();
    m.box_tapered(f.at(0.0, 1.2, 0.0), Vec3::new(0.38, 0.4, 0.2), 1.2, rgb(shirt));
    m.cube(f.at(0.0, 1.47, 0.0), Vec3::new(0.82, 0.1, 0.15), rgb(shade(shirt, 0.85)));
    for sx in [-1.0f32, 1.0] {
        m.tri(f.p(sx * 0.82, 1.38, 0.0), f.p(sx * 1.05, 1.25, 0.08), f.p(sx * 0.95, 1.5, -0.05), rgb([0.95, 0.85, 0.5]));
    }
    m.sway_since(mk, |_| 0.12);
    m.blob(f.at(0.0, 1.85, 0.0), Vec3::new(0.22, 0.25, 0.22), 2, 7, rgb([0.85, 0.75, 0.55]));
    m.blob(f.at(-0.07, 1.9, -0.2), Vec3::splat(0.03), 1, 4, rgb(DARK));
    m.blob(f.at(0.07, 1.9, -0.2), Vec3::splat(0.03), 1, 4, rgb(DARK));
    m.cylinder(f.at(0.0, 2.03, 0.0), 0.42, 0.02, 9, rgb([0.9, 0.78, 0.45]), rgb([0.9, 0.78, 0.45]));
    m.frustum(f.at(0.0, 2.15, 0.0), 0.22, 0.15, 0.12, 9, rgb([0.9, 0.78, 0.45]), rgb([0.88, 0.75, 0.42]));
    m.cylinder(f.at(0.0, 2.08, 0.0), 0.225, 0.03, 9, rgb([0.8, 0.3, 0.3]), rgb([0.8, 0.3, 0.3]));
    // a crow friend
    m.blob(f.at(0.75, 1.62, 0.0), Vec3::new(0.08, 0.08, 0.13), 2, 5, rgb(DARK));
    m.blob(f.at(0.75, 1.72, -0.1), Vec3::splat(0.06), 1, 5, rgb(DARK));
}

// ------------------------------------------------------------------ critters

fn legs(m: &mut MeshBuilder, f: &Frame, hx: f32, hz: f32, top: f32, col: [f32; 3]) {
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        m.beam(f.p(sx * hx, top, sz * hz), f.p(sx * hx, 0.0, sz * hz), 0.1, rgb(col));
    }
}

fn sheep(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let wool = if p.variant % 4 == 3 { [0.45, 0.4, 0.42] } else { [0.97, 0.96, 0.92] };
    legs(m, f, 0.2, 0.3, 0.45, DARK);
    m.blob(f.at(0.0, 0.62, 0.0), Vec3::new(0.42, 0.33, 0.55), 3, 7, rgb(wool));
    for k in 0..4 {
        let a = k as f32 * 1.57 + 0.4;
        m.blob(f.at(a.cos() * 0.25, 0.85, a.sin() * 0.35), Vec3::splat(0.2), 2, 5, rgb(shade(wool, 1.02)));
    }
    let graze = p.variant % 2 == 0;
    let (hy, hz) = if graze { (0.3, -0.65) } else { (0.75, -0.62) };
    m.blob(f.at(0.0, hy, hz), Vec3::new(0.14, 0.15, 0.2), 2, 6, rgb([0.3, 0.28, 0.3]));
    m.blob(f.at(0.0, hy + 0.12, hz + 0.08), Vec3::new(0.16, 0.08, 0.12), 2, 5, rgb(wool));
    for sx in [-1.0f32, 1.0] {
        m.blob(f.at(sx * 0.17, hy + 0.04, hz + 0.06), Vec3::new(0.09, 0.03, 0.05), 1, 4, rgb([0.3, 0.28, 0.3]));
    }
}

fn cow(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let brown = p.variant % 3 == 2;
    let body = if brown { [0.75, 0.52, 0.35] } else { [0.97, 0.96, 0.93] };
    legs(m, f, 0.3, 0.6, 0.7, if brown { [0.6, 0.42, 0.3] } else { [0.95, 0.94, 0.9] });
    m.bevel_box(f.at(0.0, 0.95, 0.0), Vec3::new(0.42, 0.36, 0.8), 0.18, rgb(body));
    if !brown {
        for (x, y, z, r) in [(0.45f32, 1.0f32, 0.2f32, 0.22f32), (-0.45, 0.9, -0.3, 0.25), (0.45, 0.85, -0.4, 0.15), (0.0, 1.34, 0.3, 0.2)] {
            let n = if y > 1.3 { Vec3::Y } else { Vec3::X * x.signum() };
            m.disc(f.p(x, y, z), f.base.transform_vector3(n), r * f.s, 7, rgb(DARK));
        }
    }
    for k in 0..4 {
        m.beam(f.p(-0.2 + (k % 2) as f32 * 0.4, 0.0, 0.62 * if k < 2 { -1.0 } else { 1.0 }), f.p(-0.2 + (k % 2) as f32 * 0.4, 0.05, 0.62 * if k < 2 { -1.0 } else { 1.0 }), 0.16, rgb(DARK));
    }
    let graze = p.variant % 2 == 0;
    let (hy, hz) = if graze { (0.45, -0.95) } else { (1.15, -0.95) };
    m.bevel_box(f.at(0.0, hy, hz), Vec3::new(0.2, 0.22, 0.25), 0.08, rgb(body));
    m.bevel_box(f.at(0.0, hy - 0.1, hz - 0.22), Vec3::new(0.18, 0.12, 0.08), 0.05, rgb([0.95, 0.7, 0.7]));
    for sx in [-1.0f32, 1.0] {
        m.beam(f.p(sx * 0.15, hy + 0.2, hz + 0.05), f.p(sx * 0.3, hy + 0.32, hz), 0.05, rgb(CREAM));
        m.blob(f.at(sx * 0.28, hy + 0.12, hz + 0.1), Vec3::new(0.1, 0.04, 0.06), 1, 4, rgb(body));
    }
    let mk = m.mark();
    m.beam(f.p(0.0, 1.2, 0.8), f.p(0.05, 0.6, 0.9), 0.04, rgb(body));
    sway_up(m, mk, f.pos.y + 1.2 * f.s, -10.0, 1.0, 0.0);
}

fn deer(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let fur = [0.72, 0.5, 0.32];
    legs(m, f, 0.14, 0.35, 0.65, shade(fur, 0.85));
    m.blob(f.at(0.0, 0.85, 0.0), Vec3::new(0.25, 0.25, 0.5), 3, 7, rgb(fur));
    for k in 0..3 {
        m.disc(f.p(0.25, 0.9, -0.15 + k as f32 * 0.2), f.base.transform_vector3(Vec3::X), 0.04 * f.s, 5, rgb(WHITE));
    }
    m.beam(f.p(0.0, 0.95, -0.38), f.p(0.0, 1.35, -0.5), 0.14, rgb(fur));
    m.blob(f.at(0.0, 1.42, -0.58), Vec3::new(0.12, 0.12, 0.2), 2, 6, rgb(fur));
    m.blob(f.at(0.0, 1.4, -0.77), Vec3::splat(0.04), 1, 4, rgb(DARK));
    m.blob(f.at(0.0, 0.95, 0.5), Vec3::new(0.08, 0.1, 0.05), 1, 4, rgb(WHITE));
    for sx in [-1.0f32, 1.0] {
        m.blob(f.at(sx * 0.12, 1.55, -0.52), Vec3::new(0.1, 0.04, 0.05), 1, 4, rgb(fur));
        if p.variant % 2 == 0 {
            let b = f.p(sx * 0.06, 1.52, -0.55);
            let t = f.p(sx * 0.25, 1.95, -0.5);
            m.beam(b, t, 0.04, rgb([0.85, 0.75, 0.6]));
            m.beam(f.p(sx * 0.16, 1.73, -0.53), f.p(sx * 0.12, 1.9, -0.68), 0.035, rgb([0.85, 0.75, 0.6]));
        }
    }
}

/// Reindeer: stocky, grey-brown with a pale shaggy neck and big branching antlers
fn reindeer(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let fur = [[0.50, 0.42, 0.36], [0.58, 0.52, 0.46], [0.40, 0.34, 0.30]][p.variant as usize % 3];
    let pale = [0.90, 0.88, 0.84];
    legs(m, f, 0.16, 0.38, 0.6, shade(fur, 0.8));
    m.blob(f.at(0.0, 0.85, 0.0), Vec3::new(0.3, 0.3, 0.56), 3, 7, rgb(fur));
    // pale mane hanging under the neck
    m.blob(f.at(0.0, 0.92, -0.42), Vec3::new(0.2, 0.26, 0.18), 2, 6, rgb(pale));
    m.beam(f.p(0.0, 1.0, -0.42), f.p(0.0, 1.32, -0.56), 0.17, rgb(fur));
    m.blob(f.at(0.0, 1.36, -0.66), Vec3::new(0.13, 0.13, 0.22), 2, 6, rgb(shade(fur, 0.9)));
    m.blob(f.at(0.0, 1.32, -0.87), Vec3::splat(0.05), 1, 4, rgb(DARK));
    m.blob(f.at(0.0, 0.95, 0.56), Vec3::new(0.09, 0.08, 0.05), 1, 4, rgb(pale));
    let horn = rgb([0.86, 0.78, 0.64]);
    for sx in [-1.0f32, 1.0] {
        m.blob(f.at(sx * 0.13, 1.5, -0.6), Vec3::new(0.1, 0.04, 0.05), 1, 4, rgb(fur));
        // main beam sweeps back and up, tines forward
        let a = f.p(sx * 0.07, 1.48, -0.62);
        let b = f.p(sx * 0.3, 1.9, -0.45);
        let c = f.p(sx * 0.36, 2.25, -0.62);
        m.beam(a, b, 0.045, horn);
        m.beam(b, c, 0.04, horn);
        m.beam(f.p(sx * 0.24, 1.8, -0.5), f.p(sx * 0.2, 1.95, -0.76), 0.035, horn);
        m.beam(f.p(sx * 0.34, 2.08, -0.54), f.p(sx * 0.42, 2.2, -0.8), 0.03, horn);
    }
}

/// Spectators' campfire on the snow: stone ring, crossed logs, flames, log benches and a
/// few fans in bobble hats warming their hands (variant: how many)
fn campfire(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    // trampled snow ring
    m.blob(f.at(0.0, 0.0, 0.0), Vec3::new(2.2, 0.06, 2.2), 2, 9, rgb([0.86, 0.87, 0.92]));
    for k in 0..9 {
        let a = k as f32 / 9.0 * std::f32::consts::TAU;
        m.blob(f.at(a.cos() * 0.62, 0.08, a.sin() * 0.62), Vec3::new(0.16, 0.1, 0.14), 1, 5, rgb(shade(STONE, 0.8 + 0.15 * f.r(k as f32))));
    }
    let bark = rgb(shade(style.trunk, 0.7));
    for k in 0..3 {
        let a = k as f32 * 1.05;
        let d = Vec3::new(a.cos(), 0.0, a.sin()) * 0.45;
        m.beam(f.p(-d.x, 0.08, -d.z), f.p(d.x, 0.3, d.z), 0.09, bark);
    }
    m.blob(f.at(0.0, 0.12, 0.0), Vec3::new(0.35, 0.08, 0.35), 2, 6, rgb([0.95, 0.42, 0.18]));
    m.frustum(f.at(0.0, 0.42, 0.0), 0.3, 0.0, 0.34, 6, rgb([1.0, 0.55, 0.18]), rgb([1.0, 0.55, 0.18]));
    m.frustum(f.at(0.06, 0.52, 0.04), 0.16, 0.0, 0.36, 5, rgb([1.0, 0.86, 0.35]), rgb([1.0, 0.86, 0.35]));
    // two log benches
    for (z, rot) in [(-1.6f32, 0.0f32), (1.6, 0.3)] {
        m.cylinder(f.atr(0.0, 0.22, z, Quat::from_rotation_y(rot) * Quat::from_rotation_z(FRAC_PI_2)), 0.2, 1.1, 7, bark, rgb([0.86, 0.70, 0.48]));
    }
    let hats = [[0.9, 0.3, 0.3], [0.35, 0.55, 0.9], [0.98, 0.82, 0.3], [0.5, 0.78, 0.5], [0.8, 0.5, 0.9]];
    let n = 2 + (p.variant % 4) as usize;
    for k in 0..n {
        let a = k as f32 / n as f32 * std::f32::consts::TAU + 0.4;
        let (x, z) = (a.cos() * 1.5, a.sin() * 1.5);
        let coat = PASTELS[(k + p.variant as usize) % 6];
        person(m, f, x, z, shade(coat, 0.85), Some(hats[(k * 2 + p.variant as usize) % 5]), z.abs() > 1.2);
        // bobble on the hat
        let y = if z.abs() > 1.2 { 1.45 } else { 1.8 };
        m.blob(f.at(x, y, z), Vec3::splat(0.08), 1, 4, rgb(WHITE));
    }
}

// ------------------------------------------------------------------ race-side furniture

fn chevron(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    for x in [-0.6f32, 0.6] {
        m.cube(f.at(x, 0.7, 0.05), Vec3::new(0.05, 0.7, 0.05), rgb(WHITE));
    }
    let (hw, y0, y1) = (0.85, 1.0, 1.65);
    m.bevel_box(f.at(0.0, (y0 + y1) * 0.5, 0.0), Vec3::new(hw + 0.05, (y1 - y0) * 0.5 + 0.05, 0.035), 0.03, rgb(WHITE));
    // layers 3 cm apart so nothing z-fights at 150 m (board front z=-0.035, panel -0.065, arrows -0.095)
    m.cube(f.at(0.0, (y0 + y1) * 0.5, -0.035), Vec3::new(hw - 0.02, (y1 - y0) * 0.5 - 0.02, 0.03), rgb([0.99, 0.84, 0.3]));
    let red = rgb([0.86, 0.24, 0.22]);
    // board front is local -Z, so the viewer's right is local -X
    let dir = if p.variant % 2 == 0 { -1.0 } else { 1.0 };
    let z = -0.095;
    for k in 0..3 {
        let x = (k as f32 - 1.0) * 0.5 * dir;
        let (yc, hh, w, t) = ((y0 + y1) * 0.5, 0.24, 0.18, 0.14);
        let tip = Vec3::new(x + w * dir, yc, z);
        let top = Vec3::new(x - w * dir, yc + hh, z);
        let bot = Vec3::new(x - w * dir, yc - hh, z);
        let tip_i = tip - Vec3::X * t * dir;
        let top_i = top - Vec3::X * t * dir;
        let bot_i = bot - Vec3::X * t * dir;
        m.quad(f.p_v(top_i), f.p_v(top), f.p_v(tip), f.p_v(tip_i), red);
        m.quad(f.p_v(tip_i), f.p_v(tip), f.p_v(bot), f.p_v(bot_i), red);
    }
    // back of the board: wooden brace
    m.cube(f.at(0.0, 1.33, 0.115), Vec3::new(hw * 0.9, 0.05, 0.02), rgb(WOOD_D));
}

fn arrow_sign(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    m.cube(f.at(0.0, 0.9, 0.0), Vec3::new(0.07, 0.9, 0.07), rgb(WOOD_D));
    // front is local -Z: viewer's right is local -X
    let dir = if p.variant % 2 == 0 { -1.0 } else { 1.0 };
    let col = rgb([0.98, 0.88, 0.5]);
    let z = -0.11;
    let y = 1.45;
    let pts = [Vec3::new(-0.6 * dir, y - 0.18, z), Vec3::new(0.25 * dir, y - 0.18, z), Vec3::new(0.25 * dir, y - 0.32, z), Vec3::new(0.7 * dir, y, z), Vec3::new(0.25 * dir, y + 0.32, z), Vec3::new(0.25 * dir, y + 0.18, z), Vec3::new(-0.6 * dir, y + 0.18, z)];
    let w: Vec<Vec3> = pts.iter().map(|v| f.p_v(*v)).collect();
    m.poly(&[w[0], w[1], w[5], w[6]], col);
    m.poly(&[w[2], w[3], w[4]], col);
    let back: Vec<Vec3> = pts.iter().map(|v| f.p_v(*v + Vec3::Z * 0.06)).collect();
    m.poly(&[back[0], back[1], back[5], back[6]], rgb(WOOD));
    m.poly(&[back[2], back[3], back[4]], rgb(WOOD));
    m.cube(f.at(-0.1 * dir, y, z - 0.035), Vec3::new(0.32, 0.03, 0.005), rgb([0.85, 0.4, 0.3]));
}

fn flag_pole(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    m.cylinder(f.at(0.0, 2.5, 0.0), 0.05, 2.5, 5, rgb(WHITE), rgb(WHITE));
    m.blob(f.at(0.0, 5.05, 0.0), Vec3::splat(0.09), 1, 5, rgb([0.98, 0.82, 0.35]));
    let c = PASTELS[p.variant as usize % 6];
    let c2 = PASTELS[(p.variant as usize + 2) % 6];
    let mk = m.mark();
    m.quad(f.p(0.0, 4.9, 0.0), f.p(1.3, 4.85, 0.0), f.p(1.3, 4.45, 0.0), f.p(0.0, 4.4, 0.0), rgb(c));
    m.quad(f.p(0.0, 4.4, 0.0), f.p(1.3, 4.45, 0.0), f.p(1.3, 4.05, 0.0), f.p(0.0, 4.0, 0.0), rgb(c2));
    let pole = f.p(0.0, 0.0, 0.0);
    let s = f.s;
    m.sway_since(mk, move |q| ((Vec3::new(q.x - pole.x, 0.0, q.z - pole.z).length()) / (1.3 * s)).clamp(0.0, 1.0) * 0.9);
}

fn bunting(m: &mut MeshBuilder, p: &Prop) {
    let len = 10.0 * p.scale;
    let dir = Vec3::new(p.rot_y.cos(), 0.0, -p.rot_y.sin());
    let a = p.pos;
    let b = p.pos + dir * len;
    // poles: b's foot uses the same base height (props are on gentle ground)
    for q in [a, b] {
        m.cylinder(Mat4::from_translation(q + Vec3::Y * 1.6), 0.06, 1.7, 5, rgb(WOOD), rgb(WOOD));
        m.blob(Mat4::from_translation(q + Vec3::Y * 3.35), Vec3::splat(0.1), 1, 5, rgb([0.98, 0.82, 0.35]));
    }
    let top = 3.2;
    let rope = |t: f32| -> Vec3 { a.lerp(b, t) + Vec3::Y * (top - 0.7 * 4.0 * t * (1.0 - t)) };
    let segs = 8;
    for i in 0..segs {
        m.beam(rope(i as f32 / segs as f32), rope((i + 1) as f32 / segs as f32), 0.025, rgb(WHITE));
    }
    let n = (len / 0.7) as usize;
    let mk = m.mark();
    for k in 0..n {
        let t0 = (k as f32 + 0.15) / n as f32;
        let t1 = (k as f32 + 0.85) / n as f32;
        let (p0, p1) = (rope(t0), rope(t1));
        let tip = (p0 + p1) * 0.5 - Vec3::Y * 0.42;
        m.tri(p0, p1, tip, rgb(PASTELS[(k + p.variant as usize) % 6]));
    }
    let (ay, by) = (a.y, b.y);
    m.sway_since(mk, move |q| {
        let t = ((q - a).dot(dir) / len).clamp(0.0, 1.0);
        let ry = ay + (by - ay) * t + top - 0.7 * 4.0 * t * (1.0 - t);
        ((ry - q.y) / 0.42).clamp(0.0, 1.0) * 0.7
    });
}

fn spectator(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    // bold, saturated shirts + big heads so crowds read at a distance
    let shirts = [[0.95, 0.3, 0.3], [0.25, 0.5, 0.95], [1.0, 0.8, 0.15], [0.3, 0.8, 0.35], [0.8, 0.35, 0.9], [1.0, 0.55, 0.15], [0.15, 0.78, 0.8], [0.98, 0.98, 0.96]];
    let skins = [[0.98, 0.82, 0.68], [0.85, 0.65, 0.48], [0.6, 0.42, 0.3], [0.95, 0.75, 0.6]];
    let hairs = [[0.3, 0.22, 0.15], [0.85, 0.65, 0.3], [0.15, 0.12, 0.12], [0.7, 0.35, 0.2]];
    let v = p.variant as usize;
    let k = (f.r(5.0) * 100.0) as usize;
    let shirt_c = shirts[(v + k) % 8];
    let shirt = rgb(shirt_c);
    let skin = rgb(skins[k % 4]);
    let kid = k % 5 == 0;
    let s = if kid { 0.75 } else { 1.0 };
    let at = |x: f32, y: f32, z: f32| f.at(x * s, y * s, z * s);
    m.frustum(at(0.0, 0.38, 0.0), 0.17 * s, 0.15 * s, 0.38 * s, 5, rgb([0.28, 0.3, 0.45]), rgb([0.28, 0.3, 0.45]));
    m.blob(at(0.0, 1.0, 0.0), Vec3::new(0.3, 0.34, 0.22) * s, 2, 7, shirt);
    m.blob(at(0.0, 1.56, 0.0), Vec3::splat(0.23 * s), 3, 7, skin);
    m.blob(at(0.0, 1.66, 0.05), Vec3::new(0.24, 0.15, 0.22) * s, 2, 7, rgb(hairs[(k / 3) % 4]));
    m.blob(at(-0.08, 1.58, -0.21), Vec3::splat(0.028 * s), 1, 4, rgb(DARK));
    m.blob(at(0.08, 1.58, -0.21), Vec3::splat(0.028 * s), 1, 4, rgb(DARK));
    let arm = |m: &mut MeshBuilder, sx: f32, tip: Vec3| {
        let a = f.p(sx * 0.24 * s, 1.2 * s, 0.0);
        let t = f.p_v(tip * s);
        m.beam(a, t, 0.1 * s, shirt);
        m.blob(Mat4::from_translation(t), Vec3::splat(0.07 * s * f.s), 1, 4, skin);
    };
    match v % 6 {
        1 | 4 => {
            // waving a big flag
            arm(m, -1.0, Vec3::new(-0.45, 1.85, -0.05));
            arm(m, 1.0, Vec3::new(0.4, 1.7, -0.1));
            m.beam(f.p(0.4 * s, 1.5 * s, -0.1 * s), f.p(0.4 * s, 2.5 * s, -0.1 * s), 0.035, rgb(WOOD_D));
            let fc = PASTELS[(v + k + 1) % 6];
            let mk = m.mark();
            m.quad(f.p(0.4 * s, 2.5 * s, -0.1 * s), f.p(0.4 * s + 0.75, 2.45 * s, -0.1 * s), f.p(0.4 * s + 0.75, 2.05 * s, -0.1 * s), f.p(0.4 * s, 2.05 * s, -0.1 * s), rgb(fc));
            let px = f.p(0.4 * s, 0.0, -0.1 * s);
            m.sway_since(mk, move |q| (Vec3::new(q.x - px.x, 0.0, q.z - px.z).length() / 0.75).clamp(0.0, 1.0) * 0.8);
        }
        2 => {
            // umbrella
            arm(m, 1.0, Vec3::new(0.3, 1.35, -0.15));
            arm(m, -1.0, Vec3::new(-0.45, 1.8, -0.05));
            m.beam(f.p(0.3 * s, 1.0 * s, -0.15 * s), f.p(0.3 * s, 2.35 * s, -0.15 * s), 0.03, rgb(DARK));
            let uc = PASTELS[(k + 2) % 6];
            let c = f.p(0.3 * s, 2.4 * s, -0.15 * s);
            let segs = 8;
            for i in 0..segs {
                let a0 = i as f32 / segs as f32 * TAU;
                let a1 = (i + 1) as f32 / segs as f32 * TAU;
                let r = 0.8;
                let e = |a: f32| c + Vec3::new(a.cos() * r, -0.32, a.sin() * r);
                m.tri(c + Vec3::Y * 0.1, e(a0), e(a1), rgb(if i % 2 == 0 { uc } else { WHITE }));
            }
        }
        _ => {
            // cheering, both arms up in a V
            arm(m, -1.0, Vec3::new(-0.48, 1.9, -0.05));
            arm(m, 1.0, Vec3::new(0.48, 1.9, -0.05));
            if v % 6 == 3 {
                // bobble hat
                let hc = rgb(PASTELS[(k + 3) % 6]);
                m.frustum(at(0.0, 1.76, 0.0), 0.23 * s, 0.16 * s, 0.08 * s, 7, hc, hc);
                m.blob(at(0.0, 1.9, 0.0), Vec3::splat(0.07 * s), 1, 5, rgb(WHITE));
            }
        }
    }
}

fn cone(m: &mut MeshBuilder, f: &Frame) {
    m.cube(f.at(0.0, 0.03, 0.0), Vec3::new(0.26, 0.03, 0.26), rgb([1.0, 0.5, 0.15]));
    m.frustum(f.at(0.0, 0.38, 0.0), 0.2, 0.03, 0.34, 8, rgb([1.0, 0.5, 0.15]), rgb([1.0, 0.5, 0.15]));
    m.frustum(f.at(0.0, 0.4, 0.0), 0.125, 0.105, 0.06, 8, rgb(WHITE), rgb(WHITE));
}

// ------------------------------------------------------------------ biome specials

fn lighthouse(m: &mut MeshBuilder, f: &Frame) {
    plinth(m, f, 2.2, 2.2);
    let bands = 5;
    let h = 11.0;
    for k in 0..bands {
        let y0 = k as f32 * h / bands as f32;
        let y1 = y0 + h / bands as f32;
        let r0 = 2.0 - y0 * 0.07;
        let r1 = 2.0 - y1 * 0.07;
        let c = if k % 2 == 0 { WHITE } else { [0.9, 0.32, 0.3] };
        m.frustum(f.at(0.0, (y0 + y1) * 0.5, 0.0), r0, r1, (y1 - y0) * 0.5, 10, rgb(c), rgb(c));
    }
    m.cylinder(f.at(0.0, h + 0.1, 0.0), 1.75, 0.1, 10, rgb(DARK), rgb(DARK));
    for k in 0..12 {
        let a = k as f32 / 12.0 * TAU;
        m.beam(f.p(a.cos() * 1.65, h + 0.2, a.sin() * 1.65), f.p(a.cos() * 1.65, h + 0.8, a.sin() * 1.65), 0.05, rgb(DARK));
    }
    m.cylinder(f.at(0.0, h + 0.8, 0.0), 1.68, 0.03, 12, rgb(DARK), rgb(DARK));
    m.cylinder(f.at(0.0, h + 1.0, 0.0), 1.0, 0.8, 10, rgb([1.0, 0.95, 0.7]), rgb([1.0, 0.95, 0.7]));
    m.frustum(f.at(0.0, h + 2.2, 0.0), 1.25, 0.15, 0.45, 10, rgb([0.9, 0.32, 0.3]), rgb([0.9, 0.32, 0.3]));
    m.blob(f.at(0.0, h + 2.75, 0.0), Vec3::splat(0.2), 2, 6, rgb([0.98, 0.82, 0.35]));
    m.cube(f.at(0.0, 0.9, -1.95), Vec3::new(0.45, 0.9, 0.1), rgb([0.35, 0.5, 0.75]));
    for y in [3.5f32, 6.5, 9.0] {
        let r = 2.0 - y * 0.07;
        window(m, f, Vec3::new(0.0, y, -r), Vec3::NEG_Z, 0.4, 0.6, DARK, [0.55, 0.72, 0.85], None);
    }
    // keeper's hut
    let hf = Frame { base: f.base * Mat4::from_translation(Vec3::new(3.6, 0.0, 0.5)), pos: f.pos, s: f.s, seed: f.seed };
    hf_cottage_small(m, &hf);
}

fn hf_cottage_small(m: &mut MeshBuilder, f: &Frame) {
    m.cube(f.at(0.0, -0.5, 0.0), Vec3::new(1.7, 0.7, 1.5), rgb(STONE));
    m.cube(f.at(0.0, 1.0, 0.0), Vec3::new(1.5, 1.0, 1.3), rgb(WHITE));
    gable(m, f, 1.5, 1.3, 2.0, 3.1, 0.3, [0.35, 0.55, 0.8], WHITE);
    m.cube(f.at(0.0, 0.8, -1.33), Vec3::new(0.35, 0.8, 0.04), rgb([0.9, 0.32, 0.3]));
}

fn beach_umbrella(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let c = PASTELS[p.variant as usize % 6];
    m.beam(f.p(0.0, 0.0, 0.0), f.p(0.1, 2.3, 0.0), 0.06, rgb(WHITE));
    let top = Vec3::new(0.1, 2.45, 0.0);
    let segs = 10;
    let mk = m.mark();
    for i in 0..segs {
        let a0 = i as f32 / segs as f32 * TAU;
        let a1 = (i + 1) as f32 / segs as f32 * TAU;
        let e = |a: f32| top + Vec3::new(a.cos() * 1.5, -0.55, a.sin() * 1.5);
        m.tri(f.p_v(top), f.p_v(e(a0)), f.p_v(e(a1)), rgb(if i % 2 == 0 { c } else { WHITE }));
    }
    sway_up(m, mk, f.pos.y, 1.9 * f.s, 0.5 * f.s, 0.15);
    // towel + beach ball
    let tc = PASTELS[(p.variant as usize + 3) % 6];
    m.quad(f.p(0.6, 0.05, -0.5), f.p(1.4, 0.05, -0.5), f.p(1.4, 0.05, 1.3), f.p(0.6, 0.05, 1.3), rgb(tc));
    m.quad(f.p(0.6, 0.08, -0.2), f.p(1.4, 0.08, -0.2), f.p(1.4, 0.08, 0.0), f.p(0.6, 0.08, 0.0), rgb(WHITE));
    if p.variant % 2 == 0 {
        // beach ball: one sphere, segments coloured by angle (no overlapping shells)
        let mk = m.mark();
        m.blob(f.at(-0.9, 0.25, 0.6), Vec3::splat(0.25), 3, 8, rgb(WHITE));
        let c = f.p(-0.9, 0.25, 0.6);
        m.recolor_tris_since(mk, |cen| {
            let a = (cen.z - c.z).atan2(cen.x - c.x);
            let k = (((a / TAU) + 1.0) * 4.0) as usize % 4;
            rgb([[0.95, 0.4, 0.4], WHITE, [0.4, 0.6, 0.95], [0.98, 0.85, 0.35]][k])
        });
    }
}

fn boat(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let c = PASTELS[p.variant as usize % 6];
    // hull: loft of U-shaped rings along Z
    let rings: Vec<Vec<Vec3>> = [(-2.0f32, 0.05f32, 0.25f32), (-1.4, 0.55, 0.05), (0.0, 0.85, 0.0), (1.4, 0.75, 0.05), (1.9, 0.6, 0.15)]
        .iter()
        .map(|&(z, w, lift)| {
            [(-w, 0.7), (-w * 0.9, 0.25), (-w * 0.5, 0.0), (w * 0.5, 0.0), (w * 0.9, 0.25), (w, 0.7)]
                .iter()
                .map(|&(x, y)| f.p(x, y + lift - 0.25, z))
                .collect()
        })
        .collect();
    m.loft(&rings, |_, k| rgb(if k == 0 || k == 4 { WHITE } else { c }), Some(rgb(c)), Some(rgb(c)));
    m.cube(f.at(0.0, 0.32, 0.0), Vec3::new(0.75, 0.04, 1.6), rgb(WOOD));
    m.cube(f.at(0.0, 0.4, 0.2), Vec3::new(0.7, 0.05, 0.15), rgb(WOOD_D));
    if p.variant % 2 == 0 {
        m.beam(f.p(0.0, 0.3, -0.4), f.p(0.0, 3.6, -0.4), 0.08, rgb(WOOD_D));
        let mk = m.mark();
        m.tri(f.p(0.0, 3.5, -0.35), f.p(0.0, 0.7, -0.35), f.p(0.0, 0.7, 1.4), rgb(WHITE));
        m.tri(f.p(0.0, 3.3, -0.45), f.p(0.0, 0.9, -0.45), f.p(0.0, 0.9, -1.5), rgb(shade(c, 1.1)));
        sway_up(m, mk, f.pos.y, 0.5, 3.0, 0.25);
    } else {
        for sx in [-1.0f32, 1.0] {
            m.beam(f.p(sx * 0.6, 0.45, 0.2), f.p(sx * 1.6, -0.1, 0.5), 0.05, rgb(WOOD));
        }
    }
}

fn mesa(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let layers = [style.cliff, shade(style.cliff, 1.12), mix(style.cliff, [0.95, 0.8, 0.6], 0.4), shade(style.cliff, 0.92)];
    let mut y = -2.0;
    let mut r = 1.0;
    let n = 3 + p.variant as usize % 2;
    for k in 0..n {
        let h = 2.4 + f.r(k as f32) * 1.4;
        let rot = Quat::from_rotation_y(f.r(k as f32 + 5.0) * 0.8);
        m.box_tapered(f.base * Mat4::from_rotation_translation(rot, Vec3::new((f.r(k as f32 + 9.0) - 0.5) * 0.6, y + h * 0.5, 0.0)), Vec3::new(4.5 * r, h * 0.5, 3.6 * r), 0.9, rgb(layers[k % 4]));
        y += h;
        r *= 0.9;
    }
    m.box_tapered(f.at(0.0, y + 0.2, 0.0), Vec3::new(3.6 * r, 0.25, 2.9 * r), 0.92, rgb(shade(style.cliff, 1.15)));
    // rubble
    for k in 0..4 {
        let a = k as f32 * 1.6 + f.seed;
        m.box_tapered(f.at(a.cos() * 5.0, 0.3, a.sin() * 4.2) * Mat4::from_rotation_y(a), Vec3::new(0.7, 0.5, 0.6), 0.6, rgb(shade(style.cliff, 0.9)));
    }
}

fn tumbleweed(m: &mut MeshBuilder, f: &Frame) {
    let c = [0.72, 0.58, 0.38];
    m.blob(f.at(0.0, 0.45, 0.0), Vec3::splat(0.42), 2, 6, rgb(shade(c, 0.9)));
    for k in 0..6 {
        let a = k as f32 * 1.05 + f.seed;
        let d = Vec3::new(a.cos(), (k as f32 * 0.9).sin() * 0.8, a.sin()).normalize() * 0.55;
        m.beam(f.p(-d.x, 0.45 - d.y, -d.z), f.p(d.x, 0.45 + d.y, d.z), 0.04, rgb(c));
    }
}

fn adobe(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let wall = [[0.9, 0.72, 0.55], [0.95, 0.8, 0.62], [0.88, 0.65, 0.5]][p.variant as usize % 3];
    plinth(m, f, 2.8, 2.3);
    m.bevel_box(f.at(0.0, 1.3, 0.0), Vec3::new(2.8, 1.4, 2.3), 0.3, rgb(wall));
    m.bevel_box(f.at(1.0, 2.9, 0.4), Vec3::new(1.5, 0.6, 1.4), 0.2, rgb(shade(wall, 1.04)));
    for k in 0..4 {
        let z = -1.6 + k as f32 * 1.05;
        m.beam(f.p(-3.2, 2.45, z), f.p(-2.6, 2.45, z), 0.16, rgb(WOOD_D));
        m.beam(f.p(2.6, 2.45, z), f.p(3.2, 2.45, z), 0.16, rgb(WOOD_D));
    }
    m.cube(f.at(-0.8, 1.0, -2.32), Vec3::new(0.5, 1.0, 0.05), rgb([0.35, 0.6, 0.75]));
    window(m, f, Vec3::new(1.2, 1.5, -2.3), Vec3::NEG_Z, 0.7, 0.6, [0.35, 0.6, 0.75], [0.3, 0.25, 0.25], None);
    // chili string + pots
    for k in 0..5 {
        m.blob(f.at(0.2, 2.0 - k as f32 * 0.17, -2.42), Vec3::new(0.06, 0.09, 0.06), 1, 4, rgb([0.85, 0.2, 0.18]));
    }
    for (k, x) in [-2.0f32, -1.6].iter().enumerate() {
        m.frustum(f.at(*x, 0.25, -2.7), 0.18, 0.26, 0.25, 7, rgb([0.82, 0.45, 0.3]), rgb([0.4, 0.3, 0.25]));
        if k == 0 {
            m.cylinder(f.at(*x, 0.75, -2.7), 0.1, 0.3, 6, rgb([0.36, 0.62, 0.38]), rgb([0.42, 0.7, 0.42]));
        }
    }
}

fn snowman(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    m.blob(f.at(0.0, 0.5, 0.0), Vec3::splat(0.55), 3, 8, rgb(SNOW));
    m.blob(f.at(0.0, 1.25, 0.0), Vec3::splat(0.4), 3, 8, rgb(SNOW));
    m.blob(f.at(0.0, 1.85, 0.0), Vec3::splat(0.28), 3, 8, rgb(SNOW));
    m.frustum(f.at(0.0, 1.85, -0.38), 0.06, 0.0, 0.14, 5, rgb([0.98, 0.55, 0.2]), rgb([0.98, 0.55, 0.2]));
    m.frustum(f.at(0.0, 1.85, -0.38) * Mat4::from_rotation_x(-FRAC_PI_2), 0.06, 0.0, 0.15, 5, rgb([0.98, 0.55, 0.2]), rgb([0.98, 0.55, 0.2]));
    for sx in [-1.0f32, 1.0] {
        m.blob(f.at(sx * 0.1, 1.95, -0.24), Vec3::splat(0.035), 1, 4, rgb(DARK));
        m.beam(f.p(sx * 0.35, 1.3, 0.0), f.p(sx * 0.85, 1.65, 0.05), 0.04, rgb(WOOD_D));
    }
    for k in 0..3 {
        m.blob(f.at(0.0, 1.1 + k as f32 * 0.15, -0.39 + (k as f32 - 1.0).abs() * 0.02), Vec3::splat(0.035), 1, 4, rgb(DARK));
    }
    let sc = PASTELS[p.variant as usize % 6];
    m.cylinder(f.at(0.0, 1.6, 0.0), 0.3, 0.06, 8, rgb(sc), rgb(sc));
    m.beam(f.p(0.18, 1.6, -0.22), f.p(0.25, 1.2, -0.3), 0.08, rgb(sc));
    if p.variant % 2 == 0 {
        m.cylinder(f.at(0.0, 2.1, 0.0), 0.28, 0.02, 8, rgb(DARK), rgb(DARK));
        m.cylinder(f.at(0.0, 2.3, 0.0), 0.18, 0.2, 8, rgb(DARK), rgb(DARK));
        m.cylinder(f.at(0.0, 2.15, 0.0), 0.21, 0.04, 8, rgb([0.85, 0.25, 0.25]), rgb([0.85, 0.25, 0.25]));
    } else {
        m.blob(f.at(0.0, 2.08, 0.0), Vec3::new(0.27, 0.16, 0.27), 2, 7, rgb(sc));
        m.blob(f.at(0.0, 2.27, 0.0), Vec3::splat(0.08), 1, 5, rgb(WHITE));
    }
}

fn ski_cabin(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let (hx, hz, h) = (3.0, 2.4, 2.6);
    plinth(m, f, hx, hz);
    // the taiga's cabins are painted Falu red
    let festive = biome_of(style) == Biome::BirchForest;
    let logs = if biome_of(style) == Biome::Taiga { [[0.66, 0.22, 0.18], [0.6, 0.19, 0.16]] } else { [[0.55, 0.38, 0.26], [0.5, 0.34, 0.23]] };
    for k in 0..8 {
        // logs stack edge to edge (no overlapping bands) and alternate a little in depth
        let y = 0.17 + k as f32 * 0.33;
        let c = rgb(logs[k % 2]);
        let (d, t, e) = if k % 2 == 0 { (0.0, 0.33, 0.22) } else { (0.03, 0.29, 0.16) };
        m.beam(f.p(-hx - e, y, -hz + d), f.p(hx + e, y, -hz + d), t, c);
        m.beam(f.p(-hx - e, y, hz - d), f.p(hx + e, y, hz - d), t, c);
        m.beam(f.p(-hx + d, y + 0.16, -hz - e), f.p(-hx + d, y + 0.16, hz + e), t, c);
        m.beam(f.p(hx - d, y + 0.16, -hz - e), f.p(hx - d, y + 0.16, hz + e), t, c);
    }
    gable(m, f, hx, hz, h, h + 2.6, 0.5, SNOW, logs[0]);
    m.cube(f.at(-1.5, h + 2.0, 0.8), Vec3::new(0.3, 1.0, 0.3), rgb(STONE));
    m.cube(f.at(0.0, 0.95, -hz - 0.17), Vec3::new(0.5, 0.95, 0.05), rgb([0.75, 0.3, 0.28]));
    for sx in [-1.0f32, 1.0] {
        window(m, f, Vec3::new(sx * 1.8, 1.5, -hz - 0.17), Vec3::NEG_Z, 0.8, 0.7, [0.95, 0.9, 0.8], [1.0, 0.85, 0.5], Some([0.3, 0.45, 0.35]));
    }
    // skis leaning on the wall
    for (k, x) in [1.0f32, 1.25].iter().enumerate() {
        let c = PASTELS[(p.variant as usize + k * 3) % 6];
        m.plank(f.p(*x, 0.0, -hz - 0.4), f.p(*x + 0.1, 1.8, -hz - 0.25), 0.1, 0.03, f.base.transform_vector3(Vec3::NEG_Z), rgb(c));
    }
    // snow drifts
    for k in 0..3 {
        m.blob(f.at(-hx + k as f32 * 2.5, 0.0, hz + 0.4), Vec3::new(1.0, 0.4, 0.6), 2, 6, rgb(SNOW));
    }
    if festive {
        cabin_festive(m, f, hx, hz, h);
    }
}

fn frozen_pond(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let segs = 14;
    let r = 5.0;
    let pts: Vec<Vec3> = (0..segs)
        .map(|i| {
            let a = i as f32 / segs as f32 * TAU;
            let rr = r * (0.85 + 0.15 * (a * 3.0 + f.seed).sin());
            f.p(a.cos() * rr, 0.06, a.sin() * rr * 0.75)
        })
        .collect();
    let c = f.p(0.0, 0.06, 0.0);
    for i in 0..segs {
        let col = if i % 3 == 0 { [0.78, 0.9, 0.98] } else { [0.7, 0.85, 0.95] };
        m.tri(c, pts[i], pts[(i + 1) % segs], rgb(col));
    }
    for i in 0..segs {
        if i % 2 == 0 {
            let q = pts[i];
            m.blob(Mat4::from_translation(q), Vec3::new(0.7, 0.25, 0.7) * f.s, 2, 6, rgb(SNOW));
        }
    }
    // skating penguin-ish friend
    if p.variant % 2 == 0 {
        m.blob(f.at(1.0, 0.45, 0.5), Vec3::new(0.25, 0.38, 0.22), 2, 7, rgb(DARK));
        m.blob(f.at(1.0, 0.42, 0.33), Vec3::new(0.17, 0.28, 0.08), 2, 6, rgb(WHITE));
        m.frustum(f.at(1.0, 0.65, 0.22) * Mat4::from_rotation_x(-FRAC_PI_2), 0.04, 0.0, 0.06, 4, rgb([0.98, 0.65, 0.2]), rgb([0.98, 0.65, 0.2]));
        m.cylinder(f.at(1.0, 0.82, 0.5), 0.17, 0.05, 7, rgb([0.9, 0.3, 0.3]), rgb([0.9, 0.3, 0.3]));
    }
}


// ------------------------------------------------------------------ open-stage furniture
// Board fronts are local -Z (they face the approaching driver); layers stay >= 3 cm apart.

fn checker_row(m: &mut MeshBuilder, f: &Frame, x0: f32, x1: f32, y0: f32, y1: f32, z: f32, cells: usize) {
    let w = (x1 - x0) / cells as f32;
    let hh = (y1 - y0) * 0.5;
    for k in 0..cells {
        for row in 0..2 {
            let c = if (k + row) % 2 == 0 { [0.12, 0.12, 0.14] } else { WHITE };
            let (xa, ya) = (x0 + k as f32 * w, y0 + row as f32 * hh);
            m.quad(f.p(xa, ya, z), f.p(xa + w, ya, z), f.p(xa + w, ya + hh, z), f.p(xa, ya + hh, z), rgb(c));
        }
    }
}

fn text_on(m: &mut MeshBuilder, f: &Frame, x: f32, y: f32, z: f32, h: f32, t: &str, col: [f32; 3]) {
    // front face is -Z: the viewer's right is local -X
    block_text(m, f.p(x, y, z), f.base.transform_vector3(Vec3::NEG_X).normalize(), f.base.transform_vector3(Vec3::Y).normalize(), h * f.s, t, rgb(col));
}

fn gantry(m: &mut MeshBuilder, p: &Prop) {
    let hspan = 5.0 * p.scale;
    let f = Frame { base: Mat4::from_rotation_translation(Quat::from_rotation_y(p.rot_y), p.pos), pos: p.pos, s: 1.0, seed: p.pos.x };
    let circuit = p.variant == 2;
    let finish = p.variant % 2 == 1 || circuit;
    let (main, trim) = if circuit { ([0.25, 0.3, 0.42], WHITE) } else if finish { ([0.95, 0.35, 0.35], WHITE) } else { ([0.35, 0.72, 0.62], WHITE) };
    let top = 5.0;
    // truss legs
    for sx in [-1.0f32, 1.0] {
        let x = sx * hspan;
        m.cube(f.at(x, 0.15, 0.0), Vec3::new(0.5, 0.15, 0.5), rgb(STONE));
        for (dx, dz) in [(-0.22f32, -0.22f32), (0.22, -0.22), (0.22, 0.22), (-0.22, 0.22)] {
            m.beam(f.p(x + dx, 0.3, dz), f.p(x + dx, top + 0.4, dz), 0.08, rgb(trim));
        }
        for k in 0..5 {
            let y0 = 0.4 + k as f32 * 1.0;
            m.beam(f.p(x - 0.22, y0, -0.22), f.p(x + 0.22, y0 + 1.0, -0.22), 0.05, rgb(main));
            m.beam(f.p(x - 0.22, y0, 0.22), f.p(x + 0.22, y0 + 1.0, 0.22), 0.05, rgb(main));
        }
        // balloons on top of the legs
        for (k, c) in [[0.98, 0.6, 0.75], [0.98, 0.85, 0.35], [0.5, 0.75, 0.95]].iter().enumerate() {
            let a = k as f32 * 2.1;
            m.blob(f.at(x + a.cos() * 0.35, top + 1.6 + k as f32 * 0.25, a.sin() * 0.35), Vec3::new(0.3, 0.38, 0.3), 3, 6, rgb(*c));
        }
    }
    // beam with banner on both faces
    m.bevel_box(f.at(0.0, top + 0.45, 0.0), Vec3::new(hspan + 0.3, 0.5, 0.25), 0.08, rgb(main));
    for sz in [-1.0f32, 1.0] {
        let z = sz * 0.28;
        if finish {
            checker_row(m, &f, -hspan, hspan, top + 0.75, top + 0.92, z, 24);
            checker_row(m, &f, -hspan, hspan, top - 0.02, top + 0.15, z, 24);
        } else {
            m.quad(f.p(-hspan, top + 0.78, z), f.p(hspan, top + 0.78, z), f.p(hspan, top + 0.86, z), f.p(-hspan, top + 0.86, z), rgb(trim));
            m.quad(f.p(-hspan, top + 0.04, z), f.p(hspan, top + 0.04, z), f.p(hspan, top + 0.12, z), f.p(-hspan, top + 0.12, z), rgb(trim));
        }
        let word = if circuit { "" } else if finish { "FINISH" } else { "START" };
        // readable from the side this face looks at
        let (dir, zt) = (if sz < 0.0 { Vec3::NEG_X } else { Vec3::X }, sz * 0.31);
        block_text(m, f.p(0.0, top + 0.45, zt), f.base.transform_vector3(dir), Vec3::Y, 0.42, word, rgb(WHITE));
    }
    if circuit {
        // start lights: five pods with two rows of red lamps
        for k in 0..5 {
            let x = (k as f32 - 2.0) * 0.7;
            m.bevel_box(f.at(x, top - 0.55, 0.0), Vec3::new(0.25, 0.42, 0.15), 0.05, rgb(DARK));
            for row in 0..2 {
                m.disc(f.p(x, top - 0.35 - row as f32 * 0.4, -0.2), f.base.transform_vector3(Vec3::NEG_Z), 0.15, 10, rgb([0.95, 0.25, 0.22]));
            }
        }
    }
    if !finish {
        // countdown light box under the beam: five big round lamps
        m.bevel_box(f.at(0.0, top - 0.45, 0.0), Vec3::new(1.5, 0.3, 0.15), 0.05, rgb(DARK));
        for k in 0..5 {
            let x = (k as f32 - 2.0) * 0.55;
            let c = if k < 3 { [0.95, 0.25, 0.22] } else { [0.35, 0.9, 0.4] };
            m.cylinder(f.at(x, top - 0.45, -0.17) * Mat4::from_rotation_x(FRAC_PI_2), 0.2, 0.02, 10, rgb(DARK), rgb(DARK));
            m.disc(f.p(x, top - 0.45, -0.22), f.base.transform_vector3(Vec3::NEG_Z), 0.16, 10, rgb(c));
        }
    }
    // pennants hanging under the beam
    let mk = m.mark();
    let n = (hspan * 2.0 / 0.8) as usize;
    for k in 0..n {
        let x = -hspan + (k as f32 + 0.5) * hspan * 2.0 / n as f32;
        m.tri(f.p(x - 0.3, top - 0.05, 0.0), f.p(x + 0.3, top - 0.05, 0.0), f.p(x, top - 0.6, 0.0), rgb(PASTELS[k % 6]));
    }
    let y0 = p.pos.y + top - 0.05;
    m.sway_since(mk, move |q| ((y0 - q.y) / 0.55).clamp(0.0, 1.0) * 0.6);
}

fn stage_board(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let kind = p.variant & 7;
    let num = p.variant >> 3;
    for x in [-0.95f32, 0.95] {
        m.cube(f.at(x, 1.0, 0.08), Vec3::new(0.06, 1.0, 0.06), rgb(WOOD_D));
    }
    let (bg, fg, word) = match kind {
        0 => (WHITE, [0.12, 0.12, 0.14], "FINISH"),
        1 => ([0.9, 0.25, 0.25], WHITE, "STOP"),
        2 => ([0.99, 0.84, 0.3], [0.2, 0.18, 0.24], "SPLIT"),
        _ => ([0.99, 0.84, 0.3], [0.2, 0.18, 0.24], "START"),
    };
    let (y0, y1) = (1.15, 2.25);
    m.bevel_box(f.at(0.0, (y0 + y1) * 0.5, 0.0), Vec3::new(1.15, (y1 - y0) * 0.5, 0.03), 0.03, rgb(shade(bg, 0.9)));
    m.cube(f.at(0.0, (y0 + y1) * 0.5, -0.035), Vec3::new(1.08, (y1 - y0) * 0.5 - 0.06, 0.02), rgb(bg));
    let z = -0.085;
    match kind {
        0 => {
            checker_row(m, f, -1.0, 1.0, 1.95, 2.13, z, 10);
            text_on(m, f, 0.0, 1.55, z, 0.3, word, fg);
        }
        2 => {
            text_on(m, f, 0.0, 1.88, z, 0.32, word, fg);
            text_on(m, f, 0.0, 1.43, z, 0.36, &format!("{}", num.max(1)), fg);
        }
        3 => {
            text_on(m, f, 0.2, 1.7, z, 0.27, word, fg);
            // little stopwatch
            m.disc(f.p(-0.82, 1.7, z), f.base.transform_vector3(Vec3::NEG_Z), 0.2 * f.s, 12, rgb(WHITE));
            m.beam(f.p(-0.82, 1.7, z - 0.03), f.p(-0.82, 1.84, z - 0.03), 0.03, rgb(fg));
            m.beam(f.p(-0.82, 1.7, z - 0.03), f.p(-0.71, 1.7, z - 0.03), 0.03, rgb(fg));
        }
        _ => {
            text_on(m, f, 0.0, 1.7, z, 0.4, word, fg);
        }
    }
    // flag on top
    m.beam(f.p(1.0, 2.0, 0.08), f.p(1.0, 3.0, 0.08), 0.04, rgb(WOOD_D));
    let mk = m.mark();
    let fc = if kind == 1 { [0.9, 0.25, 0.25] } else { [0.98, 0.84, 0.3] };
    m.quad(f.p(1.0, 3.0, 0.08), f.p(1.6, 2.95, 0.08), f.p(1.6, 2.6, 0.08), f.p(1.0, 2.6, 0.08), rgb(fc));
    let px = f.p(1.0, 0.0, 0.08);
    m.sway_since(mk, move |q| (Vec3::new(q.x - px.x, 0.0, q.z - px.z).length() / 0.6).clamp(0.0, 1.0) * 0.8);
}

fn person(m: &mut MeshBuilder, f: &Frame, x: f32, z: f32, shirt: [f32; 3], hat: Option<[f32; 3]>, seated: bool) {
    let y = if seated { -0.35 } else { 0.0 };
    if !seated {
        m.frustum(f.at(x, 0.38, z), 0.16, 0.14, 0.38, 5, rgb([0.28, 0.3, 0.45]), rgb([0.28, 0.3, 0.45]));
    }
    m.blob(f.at(x, 1.0 + y, z), Vec3::new(0.28, 0.33, 0.21), 2, 7, rgb(shirt));
    m.blob(f.at(x, 1.55 + y, z), Vec3::splat(0.21), 3, 7, rgb([0.96, 0.78, 0.62]));
    if let Some(h) = hat {
        m.frustum(f.at(x, 1.72 + y, z), 0.22, 0.17, 0.07, 7, rgb(h), rgb(h));
    } else {
        m.blob(f.at(x, 1.65 + y, z + 0.04), Vec3::new(0.22, 0.14, 0.2), 2, 7, rgb([0.35, 0.25, 0.18]));
    }
}

fn timing_hut(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    plinth(m, f, 1.3, 1.0);
    let wall = [[0.98, 0.94, 0.84], [0.9, 0.95, 0.98]][p.variant as usize % 2];
    m.cube(f.at(0.0, 1.1, 0.0), Vec3::new(1.3, 1.1, 1.0), rgb(wall));
    m.box_tapered(f.at(0.0, 2.35, 0.0), Vec3::new(1.55, 0.15, 1.25), 0.85, rgb([0.9, 0.35, 0.32]));
    // serving window facing the road (-Z) with a timekeeper inside
    m.cube(f.at(0.0, 1.45, -1.0), Vec3::new(0.8, 0.45, 0.03), rgb(DARK));
    person(m, f, 0.0, -0.55, [0.95, 0.6, 0.3], Some([0.98, 0.84, 0.3]), true);
    m.cube(f.at(0.0, 0.98, -1.12), Vec3::new(0.9, 0.04, 0.16), rgb(WOOD));
    // big clock on the roof
    m.bevel_box(f.at(0.0, 2.85, 0.0), Vec3::new(0.75, 0.32, 0.12), 0.04, rgb(DARK));
    text_on(m, f, 0.0, 2.85, -0.15, 0.3, "0 00", [1.0, 0.65, 0.25]);
    m.cube(f.at(0.0, 2.85, -0.15), Vec3::new(0.025, 0.025, 0.01), rgb([1.0, 0.65, 0.25]));
    // parasol, table and a second official with a clipboard
    m.beam(f.p(2.0, 0.0, -0.6), f.p(2.0, 2.2, -0.6), 0.05, rgb(WHITE));
    let c = f.p(2.0, 2.3, -0.6);
    for i in 0..8 {
        let a0 = i as f32 / 8.0 * TAU;
        let a1 = (i + 1) as f32 / 8.0 * TAU;
        let e = |a: f32| c + Vec3::new(a.cos() * 1.1, -0.35, a.sin() * 1.1) * f.s;
        m.tri(c + Vec3::Y * 0.12, e(a0), e(a1), rgb(if i % 2 == 0 { [0.95, 0.35, 0.35] } else { WHITE }));
    }
    m.cube(f.at(2.0, 0.75, -0.6), Vec3::new(0.5, 0.03, 0.4), rgb(WHITE));
    for (dx, dz) in [(-0.4f32, -0.3f32), (0.4, -0.3), (0.4, 0.3), (-0.4, 0.3)] {
        m.beam(f.p(2.0 + dx, 0.0, -0.6 + dz), f.p(2.0 + dx, 0.75, -0.6 + dz), 0.04, rgb(DARK));
    }
    person(m, f, 2.0, 0.2, [0.4, 0.6, 0.9], None, false);
    m.cube(f.at(2.05, 1.05, -0.05), Vec3::new(0.15, 0.2, 0.02), rgb(WHITE));
}

fn marshal_post(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    // marshal in an orange tabard waving a yellow flag
    person(m, f, 0.0, 0.0, [1.0, 0.55, 0.15], Some(WHITE), false);
    m.cube(f.at(0.0, 1.05, -0.21), Vec3::new(0.2, 0.12, 0.02), rgb([0.98, 0.95, 0.7]));
    m.beam(f.p(0.24, 1.2, 0.0), f.p(0.45, 1.75, -0.1), 0.1, rgb([1.0, 0.55, 0.15]));
    m.beam(f.p(0.45, 1.5, -0.1), f.p(0.45, 2.45, -0.1), 0.035, rgb(WOOD_D));
    let mk = m.mark();
    let fc = if p.variant % 3 == 0 { [0.35, 0.75, 0.95] } else { [0.99, 0.85, 0.2] };
    m.quad(f.p(0.45, 2.45, -0.1), f.p(1.15, 2.4, -0.1), f.p(1.15, 1.95, -0.1), f.p(0.45, 1.95, -0.1), rgb(fc));
    let px = f.p(0.45, 0.0, -0.1);
    m.sway_since(mk, move |q| (Vec3::new(q.x - px.x, 0.0, q.z - px.z).length() / 0.7).clamp(0.0, 1.0) * 0.8);
    // radio point sign + folding chair + fire extinguisher
    m.beam(f.p(-1.0, 0.0, 0.2), f.p(-1.0, 1.9, 0.2), 0.06, rgb(WHITE));
    m.bevel_box(f.at(-1.0, 1.9, 0.15), Vec3::new(0.32, 0.32, 0.025), 0.03, rgb([0.25, 0.45, 0.85]));
    m.disc(f.p(-1.0, 1.9, 0.095), f.base.transform_vector3(Vec3::NEG_Z), 0.2 * f.s, 10, rgb(WHITE));
    text_on(m, f, -1.0, 1.9, 0.065, 0.2, "R", [0.25, 0.45, 0.85]);
    m.cube(f.at(-0.6, 0.45, 0.6), Vec3::new(0.22, 0.03, 0.22), rgb([0.3, 0.55, 0.85]));
    m.cube(f.atr(-0.6, 0.72, 0.82, Quat::from_rotation_x(-0.2)), Vec3::new(0.22, 0.25, 0.03), rgb([0.3, 0.55, 0.85]));
    m.cylinder(f.at(0.5, 0.25, 0.5), 0.09, 0.25, 7, rgb([0.9, 0.2, 0.2]), rgb(DARK));
}

fn safety_tape(m: &mut MeshBuilder, p: &Prop) {
    let len = 10.0 * p.scale;
    let dir = Vec3::new(p.rot_y.cos(), 0.0, -p.rot_y.sin());
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    let a = p.pos;
    let posts = (len / 2.5).ceil() as usize;
    for k in 0..=posts {
        let q = a + dir * (len * k as f32 / posts as f32);
        m.cube(Mat4::from_translation(q + Vec3::Y * 0.55), Vec3::new(0.04, 0.55, 0.04), rgb(WHITE));
    }
    // tape: alternating red / white strips, sagging a little between posts (sways)
    let segs = (len / 0.9) as usize;
    let mk = m.mark();
    for k in 0..segs {
        let t0 = k as f32 / segs as f32;
        let t1 = (k + 1) as f32 / segs as f32;
        let sag = |t: f32| {
            let u = (t * posts as f32).fract();
            0.08 * 4.0 * u * (1.0 - u)
        };
        let p0 = a + dir * (len * t0) + Vec3::Y * (0.95 - sag(t0));
        let p1 = a + dir * (len * t1) + Vec3::Y * (0.95 - sag(t1));
        let c = if k % 2 == 0 { [0.92, 0.25, 0.22] } else { WHITE };
        m.quad(p0 - Vec3::Y * 0.05, p1 - Vec3::Y * 0.05, p1 + Vec3::Y * 0.05, p0 + Vec3::Y * 0.05, rgb(c));
    }
    let n = posts as f32;
    m.sway_since(mk, move |q| {
        let t = ((q - a).dot(dir) / len).clamp(0.0, 1.0);
        let u = (t * n).fract();
        4.0 * u * (1.0 - u) * 0.35
    });
    let _ = side;
}

fn warning_sign(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    m.cube(f.at(0.0, 0.9, 0.06), Vec3::new(0.05, 0.9, 0.05), rgb([0.75, 0.75, 0.78]));
    let (c, r) = (Vec3::new(0.0, 2.05, 0.0), 0.62);
    let tri = |m: &mut MeshBuilder, rr: f32, z: f32, col: [f32; 3]| {
        let p = |a: f32| f.p(c.x + a.cos() * rr, c.y + a.sin() * rr, z);
        m.tri(p(FRAC_PI_2), p(FRAC_PI_2 + TAU / 3.0), p(FRAC_PI_2 + 2.0 * TAU / 3.0), rgb(col));
    };
    tri(m, r, 0.0, [0.9, 0.22, 0.2]);
    tri(m, r + 0.02, 0.03, [0.85, 0.85, 0.88]);
    tri(m, r * 0.7, -0.03, WHITE);
    let ink = rgb([0.15, 0.14, 0.18]);
    let z = -0.06;
    let q = |m: &mut MeshBuilder, x0: f32, y0: f32, x1: f32, y1: f32| {
        m.quad(f.p(x0, y0, z), f.p(x1, y0, z), f.p(x1, y1, z), f.p(x0, y1, z), ink);
    };
    let cy = c.y - 0.08;
    match p.variant % 5 {
        0 | 1 => {
            // hairpin: up arrow that hooks over and comes back down (viewer's left = local +X)
            let s = if p.variant % 5 == 0 { 1.0 } else { -1.0 };
            q(m, -0.04 - s * 0.07, cy - 0.16, 0.04 - s * 0.07, cy + 0.08);
            q(m, -0.04 + s * 0.07, cy - 0.06, 0.04 + s * 0.07, cy + 0.08);
            let (xa, xb) = if s > 0.0 { (-0.11, 0.11) } else { (-0.11, 0.11) };
            q(m, xa, cy + 0.08, xb, cy + 0.15);
            let tipx = s * 0.07;
            m.tri(f.p(tipx - 0.09, cy - 0.06, z), f.p(tipx + 0.09, cy - 0.06, z), f.p(tipx, cy - 0.17, z), ink);
        }
        2 => {
            // jump: crest with a little car leaping
            for k in 0..6 {
                let x0 = -0.25 + k as f32 * 0.083;
                let h = (1.0 - ((x0 + 0.04) / 0.25).powi(2)).max(0.0) * 0.12;
                q(m, x0, cy - 0.15, x0 + 0.085, cy - 0.15 + 0.03 + h);
            }
            q(m, -0.08, cy + 0.04, 0.1, cy + 0.1);
            q(m, -0.03, cy + 0.1, 0.06, cy + 0.14);
        }
        3 => {
            // ford: car over waves
            q(m, -0.12, cy + 0.02, 0.12, cy + 0.08);
            q(m, -0.05, cy + 0.08, 0.06, cy + 0.13);
            for row in 0..2 {
                for k in 0..4 {
                    let x = -0.2 + k as f32 * 0.11;
                    let y = cy - 0.08 - row as f32 * 0.07 + if k % 2 == 0 { 0.015 } else { 0.0 };
                    q(m, x, y, x + 0.1, y + 0.025);
                }
            }
        }
        _ => {
            q(m, -0.03, cy - 0.04, 0.03, cy + 0.16);
            q(m, -0.03, cy - 0.13, 0.03, cy - 0.08);
        }
    }
}

fn bridge_rail(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let stone = [STONE, [0.7, 0.66, 0.6], [0.66, 0.6, 0.55]][p.variant as usize % 3];
    m.cube(f.at(0.0, 0.0, 0.0), Vec3::new(2.0, 0.7, 0.22), rgb(stone));
    m.cube(f.at(0.0, 0.74, 0.0), Vec3::new(2.05, 0.06, 0.28), rgb(shade(stone, 1.1)));
    m.cube(f.at(-2.0, 0.3, 0.0), Vec3::new(0.25, 1.05, 0.32), rgb(shade(stone, 0.92)));
    m.blob(f.at(-2.0, 1.4, 0.0), Vec3::splat(0.14), 2, 6, rgb(shade(stone, 1.15)));
}


// ------------------------------------------------------------------ circuit furniture
// Segments run along local X; fronts (local -Z) face the track.

const BRANDS: [(&str, [f32; 3], [f32; 3]); 8] = [
    ("SNUG TEA", [0.98, 0.94, 0.84], [0.75, 0.35, 0.3]),
    ("BUNNY OIL", [0.35, 0.55, 0.85], [0.98, 0.97, 0.94]),
    ("PIE & CO", [0.98, 0.82, 0.35], [0.45, 0.28, 0.2]),
    ("COCOA", [0.5, 0.32, 0.25], [0.98, 0.9, 0.75]),
    ("MOSSY TYRES", [0.4, 0.65, 0.4], [0.98, 0.97, 0.94]),
    ("HONEYBEE", [0.2, 0.2, 0.24], [0.98, 0.82, 0.3]),
    ("WOOLY", [0.95, 0.6, 0.7], [0.98, 0.97, 0.94]),
    ("PUFFIN AIR", [0.3, 0.7, 0.78], [0.98, 0.97, 0.94]),
];

/// Little logo next to a brand name: heart, sun, leaf, cup...
fn logo(m: &mut MeshBuilder, f: &Frame, x: f32, y: f32, z: f32, s: f32, kind: usize, col: [f32; 3]) {
    let n = f.base.transform_vector3(Vec3::NEG_Z).normalize();
    let c = f.p(x, y, z);
    let up = Vec3::Y;
    let right = up.cross(n).normalize();
    match kind % 4 {
        0 => {
            m.disc(c + (right * -0.5 + up * 0.35) * s, n, s * 0.55, 8, rgb(col));
            m.disc(c + (right * 0.5 + up * 0.35) * s, n, s * 0.55, 8, rgb(col));
            m.tri(c + (right * -1.02 + up * 0.25) * s, c + (right * 1.02 + up * 0.25) * s, c - up * 1.1 * s, rgb(col));
        }
        1 => {
            m.disc(c, n, s * 0.55, 10, rgb(col));
            for k in 0..8 {
                let a = k as f32 / 8.0 * TAU;
                let d = right * a.cos() + up * a.sin();
                let t = right * -a.sin() + up * a.cos();
                m.tri(c + d * s * 0.62 + t * s * 0.13, c + d * s * 0.62 - t * s * 0.13, c + d * s, rgb(col));
            }
        }
        2 => {
            let pts = [c - up * s, c + right * s * 0.55 - up * 0.2 * s, c + right * s * 0.4 + up * 0.5 * s, c + up * s, c - right * s * 0.4 + up * 0.5 * s, c - right * s * 0.55 - up * 0.2 * s];
            m.poly(&pts, rgb(col));
        }
        _ => {
            let q = |m: &mut MeshBuilder, x0: f32, y0: f32, x1: f32, y1: f32| m.quad(c + right * x0 + up * y0, c + right * x1 + up * y0, c + right * x1 + up * y1, c + right * x0 + up * y1, rgb(col));
            q(m, -0.5 * s, -0.6 * s, 0.4 * s, 0.4 * s);
            q(m, 0.4 * s, -0.1 * s, 0.75 * s, 0.25 * s);
            q(m, -0.7 * s, -0.75 * s, 0.6 * s, -0.62 * s);
        }
    }
}

fn ad_board(m: &mut MeshBuilder, f: &Frame, x: f32, y: f32, w: f32, h: f32, brand: usize) {
    let (name, bg, fg) = BRANDS[brand % BRANDS.len()];
    m.cube(f.at(x, y, 0.0), Vec3::new(w * 0.5, h * 0.5, 0.04), rgb(shade(bg, 0.85)));
    m.cube(f.at(x, y, -0.045), Vec3::new(w * 0.5 - 0.05, h * 0.5 - 0.05, 0.02), rgb(bg));
    let th = (h * 0.5).min(w / (name.len() as f32 * 1.2 + 2.5));
    let tw = name.len() as f32 * th * 1.2;
    text_on(m, f, x - th * 0.9, y, -0.1, th, name, fg);
    logo(m, f, x + tw * 0.5 + th * 0.4, y, -0.1, th * 0.55, brand, fg);
}

fn pit_building(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let (hx, hz, h) = (6.0, 4.0, 3.4);
    // tarmac apron towards the pit lane
    m.cube(f.at(0.0, 0.0, -hz - 4.15), Vec3::new(hx - 0.03, 0.05, 4.0), rgb([0.42, 0.42, 0.46]));
    m.cube(f.at(0.0, 0.06, -hz - 7.5), Vec3::new(hx, 0.02, 0.08), rgb(WHITE));
    plinth(m, f, hx, hz);
    m.cube(f.at(0.0, h * 0.5, 0.0), Vec3::new(hx, h * 0.5, hz), rgb([0.92, 0.92, 0.9]));
    let doors = [[0.35, 0.55, 0.85], [0.95, 0.45, 0.42], [0.45, 0.72, 0.5], [0.98, 0.8, 0.35]];
    for k in 0..3 {
        // front is -Z: the viewer's left is local +X, so number the bays from +X
        let x = 4.0 - k as f32 * 4.0;
        let c = doors[(p.variant as usize + k) % 4];
        m.cube(f.at(x, 1.35, -hz - 0.04), Vec3::new(1.6, 1.35, 0.04), rgb(c));
        for r in 0..5 {
            m.cube(f.at(x, 0.3 + r as f32 * 0.5, -hz - 0.1), Vec3::new(1.6, 0.02, 0.02), rgb(shade(c, 0.8)));
        }
        text_on(m, f, x, 2.95, -hz - 0.04, 0.35, &format!("{}", (p.variant as usize * 3 + k) % 9 + 1), [0.25, 0.25, 0.3]);
    }
    // upper hospitality floor with glass + roof terrace
    m.cube(f.at(0.0, h + 1.3, 0.5), Vec3::new(hx, 1.3, hz - 0.5), rgb([0.85, 0.87, 0.9]));
    m.cube(f.at(0.0, h + 1.3, -hz + 0.45), Vec3::new(hx - 0.1, 1.0, 0.04), rgb([0.55, 0.72, 0.85]));
    m.cube(f.at(0.0, h + 2.65, 0.0), Vec3::new(hx + 0.3, 0.08, hz + 0.3), rgb([0.3, 0.32, 0.38]));
    for k in 0..7 {
        m.beam(f.p(-hx + k as f32 * 2.0, h + 2.7, -hz - 0.2), f.p(-hx + k as f32 * 2.0, h + 3.5, -hz - 0.2), 0.05, rgb(WHITE));
    }
    m.beam(f.p(-hx, h + 3.5, -hz - 0.2), f.p(hx, h + 3.5, -hz - 0.2), 0.06, rgb(WHITE));
    for k in 0..3 {
        let x = -3.5 + k as f32 * 3.2 + f.r(k as f32);
        m.blob(f.at(x, h + 3.2, -hz + 0.4), Vec3::new(0.25, 0.32, 0.2), 2, 6, rgb(PASTELS[(k + p.variant as usize) % 6]));
        m.blob(f.at(x, h + 3.65, -hz + 0.4), Vec3::splat(0.18), 2, 6, rgb([0.96, 0.78, 0.62]));
    }
    ad_board(m, f, 0.0, h + 0.4, 9.0, 0.6, p.variant as usize);
}

fn pit_wall(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    m.cube(f.at(0.0, 0.5, 0.0), Vec3::new(2.0, 0.5, 0.2), rgb([0.88, 0.88, 0.86]));
    for k in 0..4 {
        let c = if k % 2 == 0 { [0.9, 0.25, 0.22] } else { WHITE };
        m.cube(f.at(-1.5 + k as f32, 1.04, 0.0), Vec3::new(0.5, 0.04, 0.22), rgb(c));
    }
    // debris fence
    for x in [-2.0f32, 0.0] {
        m.beam(f.p(x, 1.1, 0.1), f.p(x, 2.8, 0.1), 0.06, rgb([0.6, 0.62, 0.66]));
    }
    for y in [1.6f32, 2.2, 2.8] {
        m.beam(f.p(-2.0, y, 0.1), f.p(2.0, y, 0.1), 0.025, rgb([0.6, 0.62, 0.66]));
    }
    if p.variant % 3 == 0 {
        // pit-wall stand with a little awning and a crew member
        m.cube(f.at(0.5, 1.3, 0.8), Vec3::new(0.8, 0.04, 0.5), rgb([0.3, 0.32, 0.38]));
        m.box_tapered(f.at(0.5, 2.6, 0.8), Vec3::new(1.0, 0.06, 0.7), 0.9, rgb(PASTELS[(p.variant as usize / 3) % 6]));
        person(m, f, 0.5, 1.1, PASTELS[(p.variant as usize + 2) % 6], Some(WHITE), true);
    }
}

fn grandstand(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let hx = 6.0;
    let seats = [[0.35, 0.55, 0.85], [0.95, 0.45, 0.42], [0.98, 0.8, 0.35], [0.45, 0.72, 0.5]][p.variant as usize % 4];
    for row in 0..5 {
        let z = row as f32 * 1.0;
        let y = row as f32 * 0.6;
        m.cube(f.at(0.0, y * 0.5, z), Vec3::new(hx, y * 0.5 + 0.25, 0.5), rgb([0.78, 0.78, 0.76]));
        m.cube(f.at(0.0, y + 0.35, z + 0.2), Vec3::new(hx - 0.1, 0.1, 0.25), rgb(seats));
        // crowd: bodies + heads in mixed colours, some flags
        for k in 0..10 {
            if h01(f.seed + row as f32 * 3.1, k as f32) < 0.2 {
                continue;
            }
            let x = -hx + 0.6 + k as f32 * 1.2 + (h01(f.seed, k as f32 + row as f32) - 0.5) * 0.3;
            let c = PASTELS[(k * 7 + row * 3 + p.variant as usize) % 6];
            m.blob(f.at(x, y + 0.75, z - 0.05), Vec3::new(0.25, 0.3, 0.18), 2, 5, rgb(c));
            m.blob(f.at(x, y + 1.2, z - 0.05), Vec3::splat(0.17), 2, 5, rgb([[0.98, 0.82, 0.68], [0.85, 0.65, 0.48], [0.6, 0.42, 0.3]][(k + row) % 3]));
            if (k + row) % 5 == 0 {
                m.beam(f.p(x + 0.2, y + 1.0, z - 0.1), f.p(x + 0.25, y + 1.9, z - 0.1), 0.03, rgb(WOOD_D));
                let mk = m.mark();
                let px = f.p(x + 0.25, 0.0, z - 0.1);
                m.quad(f.p(x + 0.25, y + 1.9, z - 0.1), f.p(x + 0.8, y + 1.85, z - 0.1), f.p(x + 0.8, y + 1.55, z - 0.1), f.p(x + 0.25, y + 1.55, z - 0.1), rgb(PASTELS[(k + 3) % 6]));
                m.sway_since(mk, move |q| (Vec3::new(q.x - px.x, 0.0, q.z - px.z).length() / 0.55).clamp(0.0, 1.0) * 0.8);
            }
        }
    }
    // roof on pillars with a banner strip
    for x in [-hx, 0.0, hx] {
        m.beam(f.p(x, 0.0, 4.8), f.p(x, 5.2, 4.8), 0.18, rgb(WHITE));
    }
    m.box_tapered(f.at(0.0, 5.3, 2.4), Vec3::new(hx + 0.4, 0.12, 2.9), 0.97, rgb(seats));
    ad_board(m, f, 0.0, 4.7, 8.0, 0.55, p.variant as usize + 3);
    m.cube(f.at(0.0, 1.5, 5.0), Vec3::new(hx, 1.5, 0.1), rgb([0.7, 0.7, 0.68]));
}

fn armco(m: &mut MeshBuilder, f: &Frame) {
    for x in [-2.0f32, 0.0] {
        m.cube(f.at(x, 0.4, 0.08), Vec3::new(0.05, 0.4, 0.05), rgb([0.55, 0.57, 0.6]));
    }
    let steel = rgb([0.82, 0.84, 0.88]);
    m.cube(f.at(0.0, 0.62, -0.02), Vec3::new(2.0, 0.14, 0.03), steel);
    m.cube(f.at(0.0, 0.62, -0.075), Vec3::new(1.97, 0.04, 0.02), rgb([0.7, 0.72, 0.76]));
}

fn tyre_wall(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let bands = [[0.92, 0.25, 0.22], WHITE, [0.35, 0.55, 0.85], [0.98, 0.8, 0.3]];
    let band = bands[p.variant as usize % 4];
    for k in 0..5 {
        let x = -1.6 + k as f32 * 0.8;
        for row in 0..2 {
            let y = 0.15 + row as f32 * 0.3;
            let c = if (k + row) % 2 == 0 { [0.17, 0.16, 0.19] } else { band };
            m.cylinder(f.at(x, y, 0.0), 0.38, 0.14, 8, rgb([0.17, 0.16, 0.19]), rgb([0.12, 0.12, 0.14]));
            m.cylinder(f.at(x, y, 0.0), 0.395, 0.05, 8, rgb(c), rgb(c));
        }
    }
    // belt across the front
    m.cube(f.at(0.0, 0.3, -0.42), Vec3::new(2.0, 0.28, 0.02), rgb([0.25, 0.27, 0.32]));
}

fn brake_board(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    m.cube(f.at(0.0, 0.8, 0.06), Vec3::new(0.06, 0.8, 0.05), rgb(WHITE));
    m.bevel_box(f.at(0.0, 1.55, 0.0), Vec3::new(0.55, 0.42, 0.03), 0.03, rgb([0.15, 0.15, 0.18]));
    m.cube(f.at(0.0, 1.55, -0.035), Vec3::new(0.5, 0.37, 0.02), rgb(WHITE));
    let n = p.variant.clamp(1, 3);
    text_on(m, f, 0.0, 1.55, -0.085, 0.36, &format!("{}00", n), [0.15, 0.15, 0.18]);
    for k in 0..n {
        let y = 1.02 - k as f32 * 0.14;
        m.cube(f.at(0.0, y, -0.03), Vec3::new(0.45, 0.04, 0.02), rgb([0.15, 0.15, 0.18]));
    }
}

fn ad_banner(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    for x in [-2.9f32, 2.9] {
        m.cube(f.at(x, 0.55, 0.08), Vec3::new(0.05, 0.55, 0.05), rgb([0.55, 0.57, 0.6]));
    }
    ad_board(m, f, 0.0, 0.75, 6.0, 0.9, p.variant as usize);
}

fn track_bridge(m: &mut MeshBuilder, p: &Prop) {
    let hspan = 5.0 * p.scale;
    let f = Frame { base: Mat4::from_rotation_translation(Quat::from_rotation_y(p.rot_y), p.pos), pos: p.pos, s: 1.0, seed: p.pos.x };
    let deck = 6.5;
    for sx in [-1.0f32, 1.0] {
        let x = sx * (hspan + 1.2);
        m.cube(f.at(x, deck * 0.5, 0.0), Vec3::new(1.2, deck * 0.5, 1.4), rgb([0.85, 0.86, 0.88]));
        // stair flights
        for k in 0..8 {
            let y = k as f32 * deck / 8.0;
            m.cube(f.at(x + sx * 1.9, y + 0.2, -1.0 + k as f32 * 0.3), Vec3::new(0.7, 0.1, 0.18), rgb([0.7, 0.7, 0.72]));
        }
    }
    // arched deck: segments following a gentle arch
    let segs = 10;
    let w = hspan + 1.2;
    for k in 0..segs {
        let t0 = k as f32 / segs as f32;
        let t1 = (k + 1) as f32 / segs as f32;
        let y = |t: f32| deck + 0.8 * (t * PI).sin();
        let (a, b) = (f.p(-w + 2.0 * w * t0, y(t0), 0.0), f.p(-w + 2.0 * w * t1, y(t1), 0.0));
        m.plank(a, b, 2.4, 0.3, Vec3::Y, rgb([0.95, 0.94, 0.9]));
        for sz in [-1.0f32, 1.0] {
            let (ra, rb) = (f.p(-w + 2.0 * w * t0, y(t0) + 1.0, sz * 1.15), f.p(-w + 2.0 * w * t1, y(t1) + 1.0, sz * 1.15));
            m.beam(ra, rb, 0.06, rgb([0.35, 0.55, 0.85]));
            m.beam(ra, ra - Vec3::Y * 0.85, 0.05, rgb([0.35, 0.55, 0.85]));
        }
    }
    // sponsor panels on both faces
    for sz in [-1.0f32, 1.0] {
        // each face gets its own board hung on that side of the deck
        let g = Frame { base: f.base * Mat4::from_rotation_y(if sz < 0.0 { 0.0 } else { PI }) * Mat4::from_translation(Vec3::new(0.0, 0.0, -1.3)), pos: f.pos, s: 1.0, seed: f.seed };
        ad_board(m, &g, 0.0, deck - 0.8, 2.0 * w * 0.8, 0.7, (p.variant as usize) + if sz < 0.0 { 0 } else { 4 });
    }
    // a few people waving from the bridge
    for k in 0..4 {
        let x = -w * 0.6 + k as f32 * w * 0.4;
        m.blob(f.at(x, deck + 1.2 + 0.8 * ((x / (2.0 * w) + 0.5) * PI).sin(), 0.3), Vec3::new(0.25, 0.32, 0.2), 2, 6, rgb(PASTELS[k % 6]));
        m.blob(f.at(x, deck + 1.7 + 0.8 * ((x / (2.0 * w) + 0.5) * PI).sin(), 0.3), Vec3::splat(0.18), 2, 6, rgb([0.96, 0.78, 0.62]));
    }
}

fn marker_post(m: &mut MeshBuilder, f: &Frame) {
    for k in 0..4 {
        let c = if k % 2 == 0 { [0.98, 0.55, 0.2] } else { WHITE };
        m.cube(f.at(0.0, 0.15 + k as f32 * 0.3, 0.0), Vec3::new(0.07, 0.15, 0.07), rgb(c));
    }
}

/// Floodlight mast: tapered pole on a concrete foot, a curved arm reaching toward the track
/// (-Z) and a flat lamp head with a pale lens underneath (lit by night.rs after dark)
fn lamp_post(m: &mut MeshBuilder, f: &Frame) {
    use rally_core::track::{LAMP_HEAD_Y, LAMP_HEAD_Z};
    let steel = rgb([0.52, 0.55, 0.6]);
    let dark = rgb([0.3, 0.32, 0.36]);
    m.cube(f.at(0.0, 0.3, 0.0), Vec3::new(0.32, 0.3, 0.32), rgb([0.72, 0.71, 0.68]));
    m.frustum(f.at(0.0, 0.6 + (LAMP_HEAD_Y - 0.4) * 0.5, 0.0), 0.16, 0.09, (LAMP_HEAD_Y - 0.4) * 0.5, 8, steel, steel);
    // arm: three short segments bending out over the run-off
    let top = LAMP_HEAD_Y + 0.35;
    for k in 0..3 {
        let t = (k as f32 + 0.5) / 3.0;
        let z = LAMP_HEAD_Z * t;
        let y = top - 0.25 * t * t;
        let tilt = Quat::from_rotation_x(-0.15 - 0.25 * t);
        m.cube(f.atr(0.0, y, z, tilt), Vec3::new(0.06, 0.06, LAMP_HEAD_Z.abs() / 6.0 + 0.05), steel);
    }
    // lamp head and lens
    m.cube(f.at(0.0, LAMP_HEAD_Y + 0.12, LAMP_HEAD_Z), Vec3::new(0.38, 0.12, 0.3), dark);
    m.cube(f.at(0.0, LAMP_HEAD_Y - 0.02, LAMP_HEAD_Z), Vec3::new(0.32, 0.03, 0.24), rgb([0.86, 0.86, 0.8]));
}

/// The local frame a prop is built in (position, yaw, scale and its variation seed)
fn prop_frame(p: &Prop) -> Frame {
    let base = Mat4::from_scale_rotation_translation(Vec3::splat(p.scale), Quat::from_rotation_y(p.rot_y), p.pos);
    Frame { base, pos: p.pos, s: p.scale, seed: (p.pos.x * 0.37 + p.pos.z * 0.71).fract() * 10.0 }
}

/// Append a prop (world space) to `m`
pub fn add_prop(m: &mut MeshBuilder, p: &Prop, style: &BiomeStyle) {
    let f = prop_frame(p);
    use PropKind::*;
    match p.kind {
        Tree => tree(m, &f, p, style),
        Birch => birch(m, &f, p, style),
        Blossom => blossom(m, &f, p, style),
        Pine => pine(m, &f, p, style),
        TallTree => tall_tree(m, &f, p, style),
        Spruce => spruce(m, &f, p, style),
        LogPile => log_pile(m, &f, p, style),
        SnowSpruce => snow_spruce(m, &f, p, style),
        SnowPine => snow_pine(m, &f, p, style),
        Reindeer => reindeer(m, &f, p),
        Campfire => campfire(m, &f, p, style),
        Palm => palm(m, &f, style),
        Bush => bush(m, &f, p, style),
        Rock => rock(m, &f, p, style),
        Cactus => cactus(m, &f, p, style),
        Flowers => flowers(m, &f, style),
        Grass => grass(m, &f, style),
        Mushroom => mushroom(m, &f, p),
        FlowerField => flower_field(m, &f, p, style),
        Spectator => spectator(m, &f, p),
        HayBale => hay_bale(m, &f, p),
        Tent => tent(m, &f, p),
        Cone => cone(m, &f),
        Fence => fence(m, &f, p, style),
        Chevron => chevron(m, &f, p),
        ArrowSign => arrow_sign(m, &f, p),
        Cottage => cottage(m, &f, p, style),
        Barn => barn(m, &f, p),
        Windmill => windmill(m, &f, p),
        Picnic => picnic(m, &f, p),
        Camper => camper(m, &f, p),
        Sheep => sheep(m, &f, p),
        Cow => cow(m, &f, p),
        Deer => deer(m, &f, p),
        Bunting => bunting(m, p),
        FlagPole => flag_pole(m, &f, p),
        Lighthouse => lighthouse(m, &f),
        BeachUmbrella => beach_umbrella(m, &f, p),
        Boat => boat(m, &f, p),
        Mesa => mesa(m, &f, p, style),
        Tumbleweed => tumbleweed(m, &f),
        Adobe => adobe(m, &f, p),
        Snowman => snowman(m, &f, p),
        SkiCabin => ski_cabin(m, &f, p, style),
        FrozenPond => frozen_pond(m, &f, p),
        Pumpkin => pumpkin(m, &f, p),
        Scarecrow => scarecrow(m, &f, p),
        HayWagon => hay_wagon(m, &f, p),
        Beehive => beehive(m, &f, p),
        Gantry => gantry(m, p),
        StageBoard => stage_board(m, &f, p),
        TimingHut => timing_hut(m, &f, p),
        MarshalPost => marshal_post(m, &f, p),
        SafetyTape => safety_tape(m, p),
        WarningSign => warning_sign(m, &f, p),
        BridgeRail => bridge_rail(m, &f, p),
        PitBuilding => pit_building(m, &f, p),
        PitWall => pit_wall(m, &f, p),
        Grandstand => grandstand(m, &f, p),
        Armco => armco(m, &f),
        TyreWall => tyre_wall(m, &f, p),
        BrakeBoard => brake_board(m, &f, p),
        AdBanner => ad_banner(m, &f, p),
        TrackBridge => track_bridge(m, p),
        MarkerPost => marker_post(m, &f),
        LampPost => lamp_post(m, &f),
        Church => church(m, &f, p),
        WeddingGate => wedding_gate(m, p),
        Oak => oak(m, &f, p, style),
        StorkNest => stork_nest(m, &f, p),
        Shrine => shrine(m, &f, p),
        WheatField => wheat_field(m, &f, p, style),
        BahayKubo => bahay_kubo(m, &f, p),
        Carabao => carabao(m, &f, p),
        Jeepney => jeepney(m, &f, p),
        Banana => banana(m, &f, p, style),
        RicePaddy => rice_paddy(m, &f, p),
        CottonField => cotton_field(m, &f, p),
        Baobab => baobab(m, &f, p, style),
        Acacia => acacia(m, &f, p, style),
        RoundHut => round_hut(m, &f, p),
        Zebu => zebu(m, &f, p),
        BlackPine => black_pine(m, &f, p, style),
        Cypress => cypress(m, &f, p, style),
        Olive => olive(m, &f, p, style),
        StoneWall => stone_wall(m, &f),
        StoneHouse => stone_house(m, &f, p),
        Sailboat => sailboat(m, &f, p),
        Lavender => lavender(m, &f, p),
        WinterBirch => winter_birch(m, &f, p, style),
        ChristmasTree => christmas_tree(m, &f, p, style),
        Lantern => lantern(m, &f, p),
        Sleigh => sleigh(m, &f, p),
    }
}

// ------------------------------------------------------------------ event races (special.rs)

/// Face with its normal turned toward `out` (winding fixed up automatically)
fn face(m: &mut MeshBuilder, pts: &[Vec3], out: Vec3, color: [u8; 4]) {
    let n = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    if n.dot(out) >= 0.0 {
        m.poly(pts, color);
    } else {
        let rev: Vec<Vec3> = pts.iter().rev().copied().collect();
        m.poly(&rev, color);
    }
}

/// A frame inside another one: offset `local`, extra yaw
fn sub_frame(f: &Frame, local: Vec3, yaw: f32) -> Frame {
    let base = f.base * Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), local);
    Frame { base, pos: base.transform_point3(Vec3::ZERO), s: f.s, seed: f.seed + local.x * 3.1 + local.z * 1.7 }
}

/// Big old oak: thick gnarly trunk, a few heavy limbs and a broad, lumpy crown
fn oak(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let trunk = rgb(shade(style.trunk, 0.9));
    let v = p.variant as usize;
    m.frustum(f.at(0.0, 2.6, 0.0), 0.62, 0.4, 2.6, 7, trunk, trunk);
    m.frustum(f.at(0.0, 0.25, 0.0), 0.85, 0.62, 0.25, 7, trunk, trunk);
    let limbs = [(0.0f32, 1.0f32), (2.2, 0.8), (4.1, 0.9)];
    for (k, (a, l)) in limbs.iter().enumerate() {
        let a = a + f.r(k as f32) * 0.8 + v as f32;
        let tip = Vec3::new(a.cos() * 2.6 * l, 7.3 + k as f32 * 0.4, a.sin() * 2.6 * l);
        m.beam(f.p(0.0, 4.6 + k as f32 * 0.5, 0.0), f.p_v(tip), 0.34, trunk);
    }
    let c0 = leaf_c(style, 0, f);
    let c1 = leaf_c(style, 1, f);
    let mk = m.mark();
    let blobs = [(0.0f32, 9.6f32, 0.0f32, 3.6f32, 2.6f32), (2.4, 8.6, 0.8, 2.6, 2.1), (-2.2, 8.8, -0.9, 2.7, 2.2), (0.6, 8.4, -2.3, 2.4, 2.0), (-0.8, 8.5, 2.3, 2.5, 2.0), (0.9, 11.4, 0.5, 2.3, 1.8)];
    for (k, (x, y, z, r, h)) in blobs.iter().enumerate() {
        let c = if (k + v) % 2 == 0 { c0 } else { shade(c1, 1.04) };
        m.blob(f.at(*x, *y, *z), Vec3::new(*r, *h, *r), 3, 8, rgb(c));
    }
    sway_up(m, mk, f.pos.y, 6.5 * f.s, 6.0 * f.s, 0.35);
}

// ------------------------------------------------------------------ Polish Countryside

/// Painted flowers (Zalipie style) on the walls of a cottage of half size (hx, hz), wall height h
fn zalipie(m: &mut MeshBuilder, f: &Frame, hx: f32, hz: f32, h: f32, v: usize) {
    let petals = [[0.92, 0.25, 0.3], [0.25, 0.45, 0.88], [0.98, 0.78, 0.2], [0.85, 0.35, 0.7], [0.98, 0.55, 0.25]];
    let leaf = [0.28, 0.6, 0.3];
    // (wall normal, centre offset along the wall's own right axis) pairs
    for (n, half) in [(Vec3::NEG_Z, hx), (Vec3::Z, hx), (Vec3::X, hz), (Vec3::NEG_X, hz)] {
        let right = Vec3::Y.cross(n).normalize();
        let base = n * if n.x != 0.0 { hx } else { hz };
        for k in 0..7 {
            let u = (k as f32 / 6.0 - 0.5) * (half * 2.0 - 0.6);
            // keep clear of the door and windows (around 1.45 m high, +-1.8 m)
            let y = if k % 2 == 0 { 0.45 } else { h - 0.35 };
            let c = base + n * 0.035 + right * u + Vec3::Y * y;
            let col = petals[(k + v + (n.x * 3.0 + n.z * 5.0).abs() as usize) % 5];
            for j in 0..5 {
                let a = j as f32 / 5.0 * TAU;
                let pc = c + (right * a.cos() + Vec3::Y * a.sin()) * 0.17;
                m.blob(f.base * Mat4::from_translation(pc), Vec3::splat(0.11), 1, 5, rgb(col));
            }
            m.blob(f.base * Mat4::from_translation(c + n * 0.03), Vec3::splat(0.08), 1, 5, rgb([0.98, 0.9, 0.4]));
            for sx in [-1.0f32, 1.0] {
                m.blob(f.base * Mat4::from_translation(c + right * sx * 0.32 - Vec3::Y * 0.12), Vec3::new(0.14, 0.06, 0.05), 1, 5, rgb(leaf));
            }
        }
    }
}

/// White stork on its big stick nest atop a wooden pole (variant 1: two storks)
fn stork_nest(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let pole = 7.0;
    m.beam(f.p(0.0, 0.0, 0.0), f.p(0.0, pole, 0.0), 0.22, rgb(WOOD_D));
    m.cube(f.at(0.0, pole, 0.0), Vec3::new(0.6, 0.05, 0.6), rgb(WOOD));
    // the nest: a thick ring of sticks
    m.frustum(f.at(0.0, pole + 0.3, 0.0), 0.75, 0.95, 0.3, 10, rgb([0.55, 0.42, 0.28]), rgb([0.45, 0.34, 0.22]));
    for k in 0..10 {
        let a = k as f32 / 10.0 * TAU;
        m.beam(f.p(a.cos() * 0.7, pole + 0.5, a.sin() * 0.7), f.p((a + 0.8).cos() * 1.0, pole + 0.55, (a + 0.8).sin() * 1.0), 0.05, rgb([0.48, 0.36, 0.24]));
    }
    let n = if p.variant % 2 == 1 { 2 } else { 1 };
    for i in 0..n {
        let x = if n == 2 { (i as f32 - 0.5) * 0.6 } else { 0.0 };
        let y0 = pole + 0.6;
        let g = sub_frame(f, Vec3::new(x, 0.0, 0.0), i as f32 * 2.4 + f.seed);
        // long red legs, white body, black wing tips, long red bill
        for sx in [-1.0f32, 1.0] {
            m.beam(g.p(sx * 0.07, y0, 0.0), g.p(sx * 0.07, y0 + 0.55, 0.0), 0.035, rgb([0.92, 0.3, 0.22]));
        }
        m.blob(g.at(0.0, y0 + 0.85, 0.0), Vec3::new(0.22, 0.24, 0.42), 3, 8, rgb(WHITE));
        for sx in [-1.0f32, 1.0] {
            m.blob(g.at(sx * 0.2, y0 + 0.86, 0.15), Vec3::new(0.06, 0.16, 0.36), 2, 6, rgb([0.12, 0.11, 0.13]));
        }
        m.beam(g.p(0.0, y0 + 0.95, -0.3), g.p(0.0, y0 + 1.42, -0.42), 0.07, rgb(WHITE));
        m.blob(g.at(0.0, y0 + 1.48, -0.44), Vec3::new(0.1, 0.1, 0.12), 2, 6, rgb(WHITE));
        m.beam(g.p(0.0, y0 + 1.46, -0.52), g.p(0.0, y0 + 1.36, -0.85), 0.04, rgb([0.95, 0.35, 0.2]));
        m.blob(g.at(-0.05, y0 + 1.5, -0.5), Vec3::splat(0.02), 1, 4, rgb(DARK));
        m.blob(g.at(0.05, y0 + 1.5, -0.5), Vec3::splat(0.02), 1, 4, rgb(DARK));
    }
}

/// Kapliczka: a little white wayside shrine with a roof, a cross, flowers and a candle
fn shrine(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let roofc = [[0.3, 0.42, 0.58], [0.55, 0.32, 0.25], [0.32, 0.5, 0.38]][p.variant as usize % 3];
    m.cube(f.at(0.0, 0.15, 0.0), Vec3::new(0.55, 0.15, 0.55), rgb(STONE));
    m.cube(f.at(0.0, 1.0, 0.0), Vec3::new(0.38, 0.75, 0.38), rgb(WHITE));
    // niche with a little figure
    m.cube(f.at(0.0, 1.25, -0.36), Vec3::new(0.22, 0.3, 0.04), rgb([0.32, 0.45, 0.72]));
    m.blob(f.at(0.0, 1.25, -0.4), Vec3::new(0.08, 0.18, 0.06), 2, 6, rgb([0.95, 0.92, 0.85]));
    // roof
    let (hx, y0, y1) = (0.55f32, 1.75f32, 2.3f32);
    for sz in [-1.0f32, 1.0] {
        let q = [f.p(-hx, y0, sz * hx), f.p(hx, y0, sz * hx), f.p(hx, y1, 0.0), f.p(-hx, y1, 0.0)];
        let out = f.p_v(Vec3::new(0.0, 1.0, sz)) - f.p_v(Vec3::ZERO);
        face(m, &q, out, rgb(roofc));
    }
    for sx in [-1.0f32, 1.0] {
        let t = [f.p(sx * hx * 0.7, y0, -hx), f.p(sx * hx * 0.7, y0, hx), f.p(sx * hx * 0.7, y1 - 0.05, 0.0)];
        face(m, &t, f.p_v(Vec3::new(sx, 0.0, 0.0)) - f.p_v(Vec3::ZERO), rgb(WHITE));
    }
    m.beam(f.p(0.0, y1, 0.0), f.p(0.0, y1 + 0.5, 0.0), 0.04, rgb([0.9, 0.75, 0.3]));
    m.beam(f.p(-0.14, y1 + 0.36, 0.0), f.p(0.14, y1 + 0.36, 0.0), 0.04, rgb([0.9, 0.75, 0.3]));
    // flowers and a red candle at its foot
    for k in 0..5 {
        let x = (k as f32 - 2.0) * 0.2;
        m.blob(f.at(x, 0.36, -0.5), Vec3::splat(0.07), 1, 5, rgb(PASTELS[(k + 1) % 6]));
    }
    m.cylinder(f.at(0.32, 0.42, -0.48), 0.05, 0.1, 6, rgb([0.85, 0.2, 0.25]), rgb([0.98, 0.85, 0.4]));
}

/// Golden wheat with red poppies and blue cornflowers, ~8 x 6 m
fn wheat_field(m: &mut MeshBuilder, f: &Frame, _p: &Prop, style: &BiomeStyle) {
    m.cube(f.at(0.0, 0.03, 0.0), Vec3::new(4.2, 0.05, 3.2), rgb(shade(style.ground_b, 0.92)));
    let mk = m.mark();
    for row in 0..7 {
        for k in 0..16 {
            let x = (k as f32 - 7.5) * 0.52 + (f.r(k as f32 + row as f32 * 17.0) - 0.5) * 0.25;
            let z = (row as f32 - 3.0) * 0.9 + (f.r(k as f32 * 2.3 + row as f32) - 0.5) * 0.3;
            let h = 0.85 + f.r(k as f32 * 1.7 + row as f32 * 3.0) * 0.25;
            let b = Vec3::new(x, 0.0, z);
            let gold = shade([0.93, 0.78, 0.36], 0.9 + 0.15 * f.r(k as f32 + 0.3 + row as f32));
            m.tri(f.p_v(b - Vec3::X * 0.07), f.p_v(b + Vec3::X * 0.07), f.p_v(b + Vec3::Y * h), rgb(shade(gold, 0.85)));
            m.blob(f.base * Mat4::from_translation(b + Vec3::Y * h), Vec3::new(0.06, 0.16, 0.06), 1, 4, rgb(gold));
            let r = f.r(k as f32 * 5.3 + row as f32 * 7.1);
            if r > 0.86 {
                let c = if r > 0.95 { [0.3, 0.45, 0.92] } else { [0.92, 0.18, 0.15] };
                m.blob(f.base * Mat4::from_translation(b + Vec3::new(0.2, h * 0.75, 0.1)), Vec3::new(0.1, 0.05, 0.1), 1, 5, rgb(c));
            }
        }
    }
    let base_y = f.pos.y;
    m.sway_since(mk, move |q| ((q.y - base_y) / 1.0).clamp(0.0, 1.0) * 0.5);
}

// ------------------------------------------------------------------ Philippine Province

/// Bahay kubo: bamboo hut on stilts, woven walls, steep nipa roof, a ladder; variant 1 is a
/// sari-sari store (shop window with a counter and a sign)
fn bahay_kubo(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    if p.variant == 2 {
        return ifugao_hut(m, f);
    }
    let bamboo = [0.82, 0.72, 0.42];
    let weave = [0.88, 0.78, 0.55];
    let nipa = [0.62, 0.52, 0.32];
    let (hx, hz, floor, wall) = (2.3f32, 2.0f32, 1.1f32, 2.0f32);
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (0.0, -1.0), (0.0, 1.0)] {
        m.beam(f.p(sx * (hx - 0.1), 0.0, sz * (hz - 0.1)), f.p(sx * (hx - 0.1), floor, sz * (hz - 0.1)), 0.14, rgb(shade(bamboo, 0.85)));
    }
    m.cube(f.at(0.0, floor, 0.0), Vec3::new(hx + 0.1, 0.08, hz + 0.1), rgb(shade(bamboo, 0.9)));
    m.cube(f.at(0.0, floor + wall * 0.5, 0.0), Vec3::new(hx, wall * 0.5, hz), rgb(weave));
    // bamboo frame lines on the walls
    for sz in [-1.0f32, 1.0] {
        for k in 0..5 {
            let x = (k as f32 / 4.0 - 0.5) * hx * 2.0;
            m.beam(f.p(x, floor, sz * (hz + 0.03)), f.p(x, floor + wall, sz * (hz + 0.03)), 0.07, rgb(bamboo));
        }
        m.beam(f.p(-hx, floor + wall * 0.55, sz * (hz + 0.04)), f.p(hx, floor + wall * 0.55, sz * (hz + 0.04)), 0.06, rgb(bamboo));
    }
    // steep nipa roof (ridge along X) with a thick hanging fringe
    let (y0, y1, o) = (floor + wall, floor + wall + 2.2, 0.6);
    for sz in [-1.0f32, 1.0] {
        let q = [f.p(-hx - o, y0 - 0.2, sz * (hz + o)), f.p(hx + o, y0 - 0.2, sz * (hz + o)), f.p(hx + o * 0.3, y1, 0.0), f.p(-hx - o * 0.3, y1, 0.0)];
        face(m, &q, f.p_v(Vec3::new(0.0, 1.0, sz)) - f.p_v(Vec3::ZERO), rgb(nipa));
        let d = Vec3::Y * -0.14;
        let q2 = [q[0] + d, q[1] + d, q[2] + d, q[3] + d];
        face(m, &q2, f.p_v(Vec3::new(0.0, -1.0, -sz)) - f.p_v(Vec3::ZERO), rgb(shade(nipa, 0.7)));
    }
    for sx in [-1.0f32, 1.0] {
        let t = [f.p(sx * (hx + o * 0.3), y0 - 0.2, -hz - o), f.p(sx * (hx + o * 0.3), y0 - 0.2, hz + o), f.p(sx * (hx + o * 0.3), y1, 0.0)];
        face(m, &t, f.p_v(Vec3::new(sx, 0.0, 0.0)) - f.p_v(Vec3::ZERO), rgb(shade(nipa, 0.9)));
    }
    m.beam(f.p(-hx - 0.2, y1 + 0.05, 0.0), f.p(hx + 0.2, y1 + 0.05, 0.0), 0.16, rgb(shade(nipa, 0.75)));
    if p.variant % 2 == 1 {
        // sari-sari store: open shop window with a counter, goods and a painted sign
        m.cube(f.at(0.0, floor + 1.1, -hz - 0.02), Vec3::new(1.3, 0.55, 0.03), rgb([0.22, 0.18, 0.16]));
        m.cube(f.at(0.0, floor + 0.55, -hz - 0.25), Vec3::new(1.4, 0.05, 0.25), rgb(bamboo));
        for k in 0..7 {
            let x = (k as f32 - 3.0) * 0.36;
            m.cube(f.at(x, floor + 1.15, -hz - 0.06), Vec3::new(0.1, 0.14, 0.04), rgb(PASTELS[k % 6]));
        }
        m.cube(f.at(0.0, y0 + 0.15, -hz - 0.65), Vec3::new(1.5, 0.32, 0.05), rgb([0.98, 0.85, 0.3]));
        block_text(m, f.p(0.0, y0 + 0.15, -hz - 0.71), f.base.transform_vector3(Vec3::NEG_X).normalize(), Vec3::Y, 0.28, "SARI-SARI", rgb([0.85, 0.2, 0.25]));
        // banderitas along the eaves
        for k in 0..14 {
            let x = (k as f32 / 13.0 - 0.5) * (hx + o) * 2.0;
            let sag = (1.0 - (k as f32 / 13.0 * 2.0 - 1.0).powi(2)) * 0.25;
            let c = f.p(x, y0 - 0.35 - sag, -hz - o - 0.05);
            m.tri(c + f.base.transform_vector3(Vec3::new(-0.1, 0.0, 0.0)), c + f.base.transform_vector3(Vec3::new(0.1, 0.0, 0.0)), c + f.base.transform_vector3(Vec3::new(0.0, -0.28, 0.0)), rgb(PASTELS[(k * 5) % 6]));
        }
    } else {
        // window with a propped-up shutter and a bamboo ladder to the door
        window(m, f, Vec3::new(-1.1, floor + 1.15, -hz), Vec3::NEG_Z, 0.8, 0.7, bamboo, [0.25, 0.2, 0.18], None);
        m.cube(f.at(0.9, floor + 0.85, -hz - 0.02), Vec3::new(0.45, 0.85, 0.03), rgb([0.28, 0.22, 0.18]));
        for sx in [-1.0f32, 1.0] {
            m.beam(f.p(0.9 + sx * 0.3, 0.0, -hz - 0.9), f.p(0.9 + sx * 0.3, floor + 0.1, -hz - 0.05), 0.06, rgb(bamboo));
        }
        for k in 1..4 {
            let t = k as f32 / 4.0;
            m.beam(f.p(0.6, floor * t, -hz - 0.9 + 0.85 * t), f.p(1.2, floor * t, -hz - 0.9 + 0.85 * t), 0.04, rgb(bamboo));
        }
    }
}

/// Carabao: grey water buffalo with wide swept-back horns (variant 1: standing in mud, darker)
fn carabao(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let hide = if p.variant % 2 == 1 { [0.32, 0.3, 0.32] } else { [0.45, 0.43, 0.45] };
    legs(m, f, 0.32, 0.6, 0.75, shade(hide, 0.85));
    m.bevel_box(f.at(0.0, 1.0, 0.0), Vec3::new(0.48, 0.4, 0.85), 0.22, rgb(hide));
    let graze = p.variant % 3 == 0;
    let (hy, hz) = if graze { (0.55, -1.0) } else { (1.1, -1.0) };
    m.bevel_box(f.at(0.0, hy, hz), Vec3::new(0.22, 0.24, 0.3), 0.08, rgb(hide));
    m.bevel_box(f.at(0.0, hy - 0.1, hz - 0.28), Vec3::new(0.16, 0.12, 0.08), 0.05, rgb(shade(hide, 0.7)));
    // the great curved horns
    for sx in [-1.0f32, 1.0] {
        let a = f.p(sx * 0.15, hy + 0.2, hz + 0.05);
        let b = f.p(sx * 0.6, hy + 0.3, hz + 0.25);
        let c = f.p(sx * 0.7, hy + 0.55, hz + 0.45);
        m.beam(a, b, 0.09, rgb([0.82, 0.78, 0.68]));
        m.beam(b, c, 0.07, rgb([0.82, 0.78, 0.68]));
        m.blob(f.at(sx * 0.26, hy + 0.12, hz + 0.12), Vec3::new(0.1, 0.04, 0.06), 1, 4, rgb(hide));
    }
    let mk = m.mark();
    m.beam(f.p(0.0, 1.2, 0.85), f.p(0.05, 0.55, 0.95), 0.05, rgb(hide));
    sway_up(m, mk, f.pos.y + 1.2 * f.s, -10.0, 1.0, 0.0);
}

/// Jeepney: long, chrome-bright and painted in loud colours, with a horse on the bonnet
fn jeepney(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let paints = [[0.95, 0.3, 0.3], [0.25, 0.55, 0.92], [0.98, 0.78, 0.2], [0.3, 0.72, 0.4]];
    let body = paints[p.variant as usize % 4];
    let stripe = paints[(p.variant as usize + 2) % 4];
    let chrome = [0.88, 0.89, 0.91];
    // wheels
    for (x, z) in [(-0.95f32, -1.7f32), (0.95, -1.7), (-0.95, 1.6), (0.95, 1.6)] {
        m.cylinder(f.at(x, 0.42, z) * Mat4::from_rotation_z(FRAC_PI_2), 0.42, 0.16, 10, rgb(DARK), rgb(chrome));
    }
    // bonnet and front grille
    m.bevel_box(f.at(0.0, 0.9, -2.35), Vec3::new(0.85, 0.32, 0.65), 0.08, rgb(body));
    m.cube(f.at(0.0, 0.85, -3.02), Vec3::new(0.7, 0.28, 0.03), rgb(chrome));
    for sx in [-1.0f32, 1.0] {
        m.cylinder(f.at(sx * 0.55, 0.95, -3.06) * Mat4::from_rotation_x(FRAC_PI_2), 0.13, 0.03, 8, rgb([1.0, 0.96, 0.8]), rgb([1.0, 0.96, 0.8]));
    }
    // the little silver horse on the bonnet
    m.blob(f.at(0.0, 1.32, -2.7), Vec3::new(0.06, 0.12, 0.14), 2, 5, rgb(chrome));
    m.beam(f.p(0.0, 1.22, -2.7), f.p(0.0, 1.38, -2.85), 0.05, rgb(chrome));
    // passenger body: long box with open windows, painted stripes and a roof rack
    m.bevel_box(f.at(0.0, 1.05, 0.0), Vec3::new(0.95, 0.42, 1.85), 0.06, rgb(body));
    m.cube(f.at(0.0, 0.85, 0.0), Vec3::new(0.97, 0.08, 1.87), rgb(stripe));
    m.cube(f.at(0.0, 1.85, -0.1), Vec3::new(0.97, 0.06, 2.05), rgb(chrome));
    for k in 0..6 {
        let z = -1.5 + k as f32 * 0.6;
        for sx in [-1.0f32, 1.0] {
            m.beam(f.p(sx * 0.95, 1.45, z), f.p(sx * 0.95, 1.85, z), 0.05, rgb(chrome));
        }
    }
    m.cube(f.at(0.0, 1.63, -1.82), Vec3::new(0.9, 0.2, 0.04), rgb([0.55, 0.72, 0.85]));
    // roof with a painted name board and little flags
    m.bevel_box(f.at(0.0, 1.95, -0.1), Vec3::new(1.0, 0.07, 2.1), 0.04, rgb(WHITE));
    m.cube(f.at(0.0, 2.15, -2.05), Vec3::new(0.8, 0.14, 0.04), rgb(stripe));
    block_text(m, f.p(0.0, 2.15, -2.1), f.base.transform_vector3(Vec3::NEG_X).normalize(), Vec3::Y, 0.18, "MABUHAY", rgb(WHITE));
    for k in 0..5 {
        let x = (k as f32 - 2.0) * 0.4;
        m.beam(f.p(x, 2.0, 1.95), f.p(x, 2.5, 1.95), 0.03, rgb(chrome));
        m.tri(f.p(x, 2.5, 1.95), f.p(x + 0.25, 2.42, 1.95), f.p(x, 2.32, 1.95), rgb(PASTELS[(k + p.variant as usize) % 6]));
    }
    m.cube(f.at(0.0, 0.55, 2.0), Vec3::new(0.7, 0.06, 0.15), rgb(chrome));
}

/// Banana plant: a short trunk and big drooping leaves (bright yellow-green)
fn banana(m: &mut MeshBuilder, f: &Frame, _p: &Prop, style: &BiomeStyle) {
    m.frustum(f.at(0.0, 0.9, 0.0), 0.18, 0.12, 0.9, 6, rgb([0.5, 0.62, 0.3]), rgb([0.5, 0.62, 0.3]));
    let leaf = mix(style.leaves[1], [0.6, 0.85, 0.3], 0.35);
    let mk = m.mark();
    for k in 0..6 {
        let a = k as f32 / 6.0 * TAU + f.seed;
        let rot = Quat::from_rotation_y(a) * Quat::from_rotation_z(-0.25 - 0.2 * (k % 2) as f32);
        m.box_tapered(f.base * Mat4::from_translation(Vec3::new(a.cos() * 0.75, 1.85 - (k % 2) as f32 * 0.2, -a.sin() * 0.75)) * Mat4::from_quat(rot), Vec3::new(0.85, 0.03, 0.3), 0.55, rgb(shade(leaf, 0.9 + 0.06 * (k % 3) as f32)));
    }
    let base = f.pos.y;
    m.sway_since(mk, move |q| ((q.y - base - 1.2) / 1.0).clamp(0.0, 1.0) * 0.5);
}

// ------------------------------------------------------------------ Rice Terraces

/// A paddy on a terrace step: water mirroring the sky, grassy bunds round it and rows of rice
/// along the contour (local X). Variant 0 young rice, 1 taller, 2 golden and ripe.
fn rice_paddy(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let (hx, hz) = (3.5f32, 2.0f32);
    // the water itself is the glossy terrain under the paddy (scene.rs GroundPainter::gloss)
    // low bunds (little earth walls topped with grass) on the four sides
    let bund = [0.58, 0.84, 0.36];
    for sz in [-1.0f32, 1.0] {
        m.cube(f.at(0.0, 0.05, sz * hz), Vec3::new(hx + 0.18, 0.08, 0.18), rgb(bund));
    }
    for sx in [-1.0f32, 1.0] {
        m.cube(f.at(sx * hx, 0.05, 0.0), Vec3::new(0.18, 0.08, hz), rgb(bund));
    }
    let (h, col, head) = match p.variant % 3 {
        0 => (0.34f32, [0.58, 0.90, 0.34], None),
        1 => (0.55, [0.48, 0.82, 0.30], None),
        _ => (0.7, [0.92, 0.80, 0.36], Some([0.98, 0.88, 0.46])),
    };
    let mk = m.mark();
    for row in 0..4 {
        let z = (row as f32 / 3.0 - 0.5) * (hz * 2.0 - 0.9);
        for k in 0..7 {
            let x = (k as f32 / 6.0 - 0.5) * (hx * 2.0 - 0.9) + (f.r(k as f32 + row as f32 * 5.0) - 0.5) * 0.2;
            let hh = h * (0.85 + f.r(k as f32 * 2.1 + row as f32) * 0.3);
            let b = Vec3::new(x, 0.0, z);
            // two crossed blades per clump
            // (normals point up, like grass: the blades catch the sky instead of going dark)
            for (dx, dz) in [(0.14f32, 0.0f32), (0.0, 0.14)] {
                m.tri_n(f.p_v(b - Vec3::new(dx, 0.0, dz)), f.p_v(b + Vec3::new(dx, 0.0, dz)), f.p_v(b + Vec3::new(dx * 0.3, hh, dz * 0.3)), Vec3::Y, rgb(shade(col, 0.92 + 0.1 * (k % 2) as f32)));
            }
            if let Some(hc) = head {
                m.blob(f.base * Mat4::from_translation(b + Vec3::new(0.05, hh, 0.0)), Vec3::new(0.06, 0.1, 0.06), 1, 4, rgb(hc));
            }
        }
    }
    let base = f.pos.y;
    m.sway_since(mk, move |q| ((q.y - base) / 0.7).clamp(0.0, 1.0) * 0.55);
}

/// Ifugao hut: a small house on four thick posts (with rat guards) under a tall pyramid of thatch
fn ifugao_hut(m: &mut MeshBuilder, f: &Frame) {
    let wood = [0.42, 0.30, 0.22];
    let thatch = [0.70, 0.58, 0.36];
    let (r, floor) = (1.3f32, 1.7f32);
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        m.beam(f.p(sx * r * 0.8, 0.0, sz * r * 0.8), f.p(sx * r * 0.8, floor, sz * r * 0.8), 0.2, rgb(wood));
        m.cylinder(f.at(sx * r * 0.8, floor - 0.35, sz * r * 0.8), 0.32, 0.04, 8, rgb(shade(wood, 1.2)), rgb(shade(wood, 1.2)));
    }
    m.cube(f.at(0.0, floor + 0.08, 0.0), Vec3::new(r + 0.1, 0.08, r + 0.1), rgb(shade(wood, 0.9)));
    m.cube(f.at(0.0, floor + 0.75, 0.0), Vec3::new(r, 0.6, r), rgb(shade(wood, 1.1)));
    m.cube(f.at(0.0, floor + 0.65, -r - 0.02), Vec3::new(0.35, 0.45, 0.03), rgb(DARK));
    // the tall pyramid roof, flaring out over the walls
    let (y0, top, o) = (floor + 1.1, floor + 4.6, 1.15);
    let c = [f.p(-r - o, y0, -r - o), f.p(r + o, y0, -r - o), f.p(r + o, y0, r + o), f.p(-r - o, y0, r + o)];
    let apex = f.p(0.0, top, 0.0);
    for k in 0..4 {
        let (a, b) = (c[k], c[(k + 1) % 4]);
        let mid = (a + b) * 0.5;
        let out = (mid - f.p(0.0, y0, 0.0)) + Vec3::Y * 0.5;
        face(m, &[a, b, apex], out, rgb(shade(thatch, 0.92 + 0.06 * (k % 2) as f32)));
        face(m, &[a, b, apex], -out, rgb(shade(thatch, 0.6)));
    }
    m.beam(apex - Vec3::Y * 0.1, apex + Vec3::Y * 0.5, 0.08, rgb(wood));
    // a ladder up to the door
    for sx in [-1.0f32, 1.0] {
        m.beam(f.p(sx * 0.25, 0.0, -r - 1.0), f.p(sx * 0.25, floor, -r - 0.1), 0.06, rgb(wood));
    }
    for k in 1..4 {
        let t = k as f32 / 4.0;
        m.beam(f.p(-0.25, floor * t, -r - 1.0 + 0.9 * t), f.p(0.25, floor * t, -r - 1.0 + 0.9 * t), 0.04, rgb(wood));
    }
}

// ------------------------------------------------------------------ Cotton Savanna

/// A strip of cotton field: four rows of bushes on red earth, dotted with open white bolls
/// (variant 1: greener, a few creamy-pink flowers; 2: a heap of picked cotton and sacks at
/// the end of the rows)
fn cotton_field(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let v = p.variant % 3;
    let leaf = if v == 1 { [0.34, 0.50, 0.22] } else { [0.40, 0.46, 0.24] };
    let white = [0.99, 0.98, 0.95];
    let mk = m.mark();
    for (row, z) in [-2.25f32, -0.75, 0.75, 2.25].iter().enumerate() {
        for (k, (x0, x1)) in [(-3.95f32, 0.0f32), (0.0, 3.95)].iter().enumerate() {
            let h = 0.55 + f.r(row as f32 * 3.0 + k as f32) * 0.18;
            let c = shade(leaf, 0.9 + 0.16 * f.r(row as f32 + k as f32 * 7.0));
            m.box_tapered(f.at((x0 + x1) * 0.5, h * 0.5, *z), Vec3::new((x1 - x0) * 0.5, h * 0.5, 0.36), 0.62, rgb(c));
        }
        // open bolls on top and down the sides (normals up so they stay bright)
        let n = if v == 1 { 4 } else { 11 };
        for k in 0..n {
            let x = -3.7 + 7.4 * (k as f32 + f.r(k as f32 + row as f32 * 13.0) * 0.8) / n as f32;
            let side = (f.r(k as f32 * 3.1 + row as f32) - 0.5) * 0.5;
            let y = 0.5 + f.r(k as f32 * 1.9 + row as f32 * 5.0) * 0.22 - side.abs() * 0.3;
            let b = Vec3::new(x, y, z + side);
            let r = 0.13;
            m.tri_n(f.p_v(b + Vec3::new(-r, 0.0, 0.0)), f.p_v(b + Vec3::new(r, 0.0, 0.0)), f.p_v(b + Vec3::new(0.0, r * 1.4, 0.0)), Vec3::Y, rgb(white));
            m.tri_n(f.p_v(b + Vec3::new(0.0, 0.0, -r)), f.p_v(b + Vec3::new(0.0, 0.0, r)), f.p_v(b + Vec3::new(0.0, r * 1.4, 0.0)), Vec3::Y, rgb(white));
        }
        if v == 1 {
            for k in 0..3 {
                let x = -3.0 + 6.0 * f.r(k as f32 * 5.7 + row as f32 * 2.0);
                let b = Vec3::new(x, 0.62, *z);
                let c = if k % 2 == 0 { [0.98, 0.92, 0.72] } else { [0.96, 0.74, 0.80] };
                m.tri_n(f.p_v(b + Vec3::new(-0.12, 0.0, 0.0)), f.p_v(b + Vec3::new(0.12, 0.0, 0.0)), f.p_v(b + Vec3::new(0.0, 0.16, 0.0)), Vec3::Y, rgb(c));
            }
        }
    }
    let base = f.pos.y;
    m.sway_since(mk, move |q| ((q.y - base) / 0.8).clamp(0.0, 1.0) * 0.25);
    if v == 2 {
        // the day's picking: a soft white heap and a few full sacks
        m.blob(f.at(5.2, 0.35, 0.0), Vec3::new(1.3, 0.75, 1.1), 3, 8, rgb(white));
        m.blob(f.at(5.6, 0.55, 0.6), Vec3::new(0.7, 0.6, 0.6), 2, 7, rgb(shade(white, 0.97)));
        for (k, (x, z)) in [(4.6f32, -1.6f32), (5.5, -1.5), (6.4, -1.2)].iter().enumerate() {
            m.bevel_box(f.atr(*x, 0.4, *z, Quat::from_rotation_y(k as f32 * 0.4)), Vec3::new(0.32, 0.4, 0.28), 0.12, rgb([0.92, 0.88, 0.80]));
        }
    }
}

/// Baobab: a vast bottle-shaped trunk, smooth and grey, with a crown of short twisting
/// branches (variant 1: bare, dry season)
fn baobab(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = shade(style.trunk, 0.95 + 0.1 * f.r(2.0));
    let segs = 10;
    m.frustum(f.at(0.0, 0.6, 0.0), 1.85, 1.95, 0.6, segs, rgb(shade(bark, 0.92)), rgb(bark));
    m.frustum(f.at(0.0, 2.6, 0.0), 1.95, 1.55, 1.4, segs, rgb(bark), rgb(bark));
    m.frustum(f.at(0.0, 4.9, 0.0), 1.55, 1.0, 0.9, segs, rgb(shade(bark, 1.04)), rgb(bark));
    m.frustum(f.at(0.0, 6.2, 0.0), 1.0, 0.7, 0.4, segs, rgb(shade(bark, 1.06)), rgb(bark));
    let leafy = p.variant % 2 == 0;
    let mk = m.mark();
    for k in 0..7 {
        let a = k as f32 / 7.0 * TAU + f.r(k as f32) * 0.6;
        let (s, c) = a.sin_cos();
        let root = Vec3::new(c * 0.45, 6.4, s * 0.45);
        let mid = Vec3::new(c * 2.0, 7.6 + f.r(k as f32 + 9.0) * 0.6, s * 2.0);
        let tip = Vec3::new(c * 3.2 + s * 0.6, 8.6 + f.r(k as f32 + 3.0) * 0.9, s * 3.2 - c * 0.6);
        m.beam(f.p_v(root), f.p_v(mid), 0.32, rgb(bark));
        m.beam(f.p_v(mid), f.p_v(tip), 0.18, rgb(shade(bark, 1.05)));
        let tip2 = Vec3::new(c * 2.6 - s * 0.8, 9.0, s * 2.6 + c * 0.8);
        m.beam(f.p_v(mid), f.p_v(tip2), 0.13, rgb(shade(bark, 1.05)));
        if leafy {
            let lc = leaf_c(style, k % 2, f);
            m.blob(f.at(tip.x, tip.y + 0.2, tip.z), Vec3::new(1.2, 0.7, 1.2), 2, 6, rgb(lc));
            m.blob(f.at(tip2.x, tip2.y + 0.2, tip2.z), Vec3::new(0.9, 0.55, 0.9), 2, 6, rgb(shade(lc, 1.06)));
        }
    }
    sway_up(m, mk, f.pos.y, 7.0 * f.s, 3.0 * f.s, 0.18);
}

/// Umbrella acacia: a slim forked trunk under a wide flat crown
fn acacia(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = rgb(shade([0.42, 0.34, 0.28], 0.95 + 0.1 * f.r(1.0)));
    let lean = (f.r(4.0) - 0.5) * 0.8;
    let fork = Vec3::new(lean, 2.4, 0.0);
    m.beam(f.p(0.0, 0.0, 0.0), f.p_v(fork), 0.2, bark);
    let arms = [Vec3::new(lean + 1.6, 4.3, 0.5), Vec3::new(lean - 1.4, 4.2, -0.6), Vec3::new(lean + 0.2, 4.5, 1.4)];
    for a in arms {
        m.beam(f.p_v(fork), f.p_v(a), 0.12, bark);
    }
    let c = leaf_c(style, p.variant as usize % 2, f);
    let mk = m.mark();
    m.blob(f.at(lean + 0.1, 4.8, 0.2), Vec3::new(3.4, 0.5, 3.0), 2, 9, rgb(c));
    m.blob(f.at(lean + 1.5, 4.55, 0.8), Vec3::new(1.9, 0.42, 1.7), 2, 7, rgb(shade(c, 0.92)));
    m.blob(f.at(lean - 1.4, 4.6, -0.7), Vec3::new(1.8, 0.4, 1.6), 2, 7, rgb(shade(c, 1.06)));
    sway_up(m, mk, f.pos.y, 4.0 * f.s, 1.5 * f.s, 0.3);
}

/// Round hut: red-brown mud walls with a painted band, a dark doorway (-Z) and a tall
/// conical thatched roof; variant 1 is a small granary up on stones
fn round_hut(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let thatch = [0.84, 0.72, 0.44];
    let segs = 12;
    if p.variant % 2 == 1 {
        let clay = [0.80, 0.58, 0.40];
        for k in 0..4 {
            let a = k as f32 * 1.57 + 0.78;
            m.blob(f.at(a.cos() * 0.75, 0.2, a.sin() * 0.75), Vec3::new(0.3, 0.25, 0.3), 2, 5, rgb(STONE));
        }
        m.frustum(f.at(0.0, 1.25, 0.0), 0.95, 1.1, 0.8, segs, rgb(clay), rgb(clay));
        m.frustum(f.at(0.0, 2.6, 0.0), 1.45, 0.0, 0.6, segs, rgb(thatch), rgb(shade(thatch, 0.6)));
        m.beam(f.p(0.0, 3.1, 0.0), f.p(0.0, 3.5, 0.0), 0.07, rgb([0.45, 0.34, 0.24]));
        return;
    }
    let mud = [[0.74, 0.46, 0.32], [0.80, 0.56, 0.38], [0.70, 0.50, 0.38]][(f.r(1.0) * 2.99) as usize];
    let r = 2.0;
    m.cylinder(f.at(0.0, 1.1, 0.0), r, 1.1, segs, rgb(mud), rgb(mud));
    // painted band: white and terracotta triangles round the wall
    let band_c = [[0.96, 0.92, 0.84], [0.62, 0.30, 0.20]];
    for k in 0..segs * 2 {
        let a0 = k as f32 / (segs * 2) as f32 * TAU;
        let a1 = (k + 1) as f32 / (segs * 2) as f32 * TAU;
        let am = (a0 + a1) * 0.5;
        let rr = r * 1.02;
        let (b0, b1) = (Vec3::new(a0.cos() * rr, 0.75, a0.sin() * rr), Vec3::new(a1.cos() * rr, 0.75, a1.sin() * rr));
        let top = Vec3::new(am.cos() * rr, 1.05, am.sin() * rr);
        face(m, &[f.p_v(b0), f.p_v(b1), f.p_v(top)], f.base.transform_vector3(Vec3::new(am.cos(), 0.0, am.sin())), rgb(band_c[k % 2]));
    }
    m.cube(f.at(0.0, 0.8, -r - 0.01), Vec3::new(0.42, 0.8, 0.06), rgb(DARK));
    // the roof: a tall cone of thatch with a wide eave and a little top-knot
    m.frustum(f.at(0.0, 3.1, 0.0), r + 0.75, 0.0, 1.2, segs, rgb(thatch), rgb(shade(thatch, 0.55)));
    m.frustum(f.at(0.0, 4.45, 0.0), 0.28, 0.06, 0.2, 6, rgb(shade(thatch, 0.85)), rgb(thatch));
}

/// Zebu: pale humped cattle with lyre horns (variant 1 lying down, 2 darker)
fn zebu(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let v = p.variant % 3;
    let hide = if v == 2 { [0.56, 0.44, 0.38] } else { [0.90, 0.88, 0.84] };
    let down = v == 1;
    let y = if down { 0.45 } else { 0.95 };
    if !down {
        legs(m, f, 0.28, 0.55, 0.7, shade(hide, 0.85));
    }
    m.bevel_box(f.at(0.0, y, 0.0), Vec3::new(0.4, 0.34, 0.78), 0.17, rgb(hide));
    // the hump over the shoulders and the dewlap under the neck
    m.blob(f.at(0.0, y + 0.38, -0.42), Vec3::new(0.24, 0.24, 0.28), 2, 6, rgb(shade(hide, 0.92)));
    let (hy, hz) = if down { (0.75, -0.95) } else { (1.15, -0.98) };
    m.blob(f.at(0.0, hy - 0.35, hz + 0.25), Vec3::new(0.1, 0.25, 0.2), 2, 5, rgb(shade(hide, 0.95)));
    m.bevel_box(f.at(0.0, hy, hz), Vec3::new(0.18, 0.2, 0.27), 0.07, rgb(hide));
    m.bevel_box(f.at(0.0, hy - 0.1, hz - 0.25), Vec3::new(0.14, 0.11, 0.07), 0.04, rgb(shade(hide, 0.6)));
    for sx in [-1.0f32, 1.0] {
        let a = f.p(sx * 0.12, hy + 0.18, hz + 0.05);
        let b = f.p(sx * 0.32, hy + 0.42, hz + 0.02);
        let c = f.p(sx * 0.26, hy + 0.7, hz - 0.05);
        m.beam(a, b, 0.06, rgb([0.86, 0.82, 0.70]));
        m.beam(b, c, 0.045, rgb([0.40, 0.34, 0.28]));
        m.blob(f.at(sx * 0.27, hy + 0.08, hz + 0.1), Vec3::new(0.12, 0.04, 0.06), 2, 4, rgb(hide));
    }
    let mk = m.mark();
    m.beam(f.p(0.0, y + 0.25, 0.78), f.p(0.05, y - 0.35, 0.88), 0.04, rgb(hide));
    sway_up(m, mk, f.pos.y + (y + 0.25) * f.s, -10.0, 1.0, 0.0);
}

/// Village church: white walls with brick trim, red roof, a front tower with a green
/// onion spire, flowers and ribbons around the door (-Z, toward the road)
fn church(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    if p.variant % 2 == 1 {
        return baroque_church(m, f);
    }
    let wall = [0.97, 0.95, 0.9];
    let brick = [0.72, 0.38, 0.3];
    let roof = [0.78, 0.36, 0.28];
    let copper = [0.38, 0.66, 0.56];
    let gold = [0.98, 0.8, 0.3];
    let glass = [0.48, 0.62, 0.82];
    plinth(m, f, 4.2, 7.4);
    // nave (z -3.5 .. 6.5)
    let (hx, z0, z1, h) = (3.6f32, -3.5f32, 6.5f32, 6.0f32);
    let zc = (z0 + z1) * 0.5;
    let hz = (z1 - z0) * 0.5;
    m.cube(f.at(0.0, h * 0.5, zc), Vec3::new(hx, h * 0.5, hz), rgb(wall));
    m.cube(f.at(0.0, 0.25, zc), Vec3::new(hx + 0.06, 0.25, hz + 0.06), rgb(brick));
    for (sx, z) in [(-1.0f32, z0), (1.0, z0), (-1.0, z1), (1.0, z1)] {
        m.cube(f.at(sx * hx, h * 0.5, z), Vec3::new(0.2, h * 0.5 + 0.02, 0.2), rgb(brick));
    }
    m.cube(f.at(0.0, h - 0.15, zc), Vec3::new(hx + 0.08, 0.15, hz + 0.08), rgb(brick));
    // roof, ridge along Z
    let (ey, ry, ex) = (h - 0.1, h + 3.3, hx + 0.45);
    let (rz0, rz1) = (z0 - 0.3, z1 + 0.35);
    for sx in [-1.0f32, 1.0] {
        let q = [f.p(sx * ex, ey, rz0), f.p(sx * ex, ey, rz1), f.p(0.0, ry, rz1), f.p(0.0, ry, rz0)];
        let out = f.p_v(Vec3::new(sx, 1.0, 0.0)) - f.p_v(Vec3::ZERO);
        face(m, &q, out, rgb(roof));
        let lift = Vec3::Y * -0.12;
        let q2 = [q[0] + lift, q[1] + lift, q[2] + lift, q[3] + lift];
        face(m, &q2, -out, rgb(shade(roof, 0.7)));
    }
    m.beam(f.p(0.0, ry + 0.06, rz0), f.p(0.0, ry + 0.06, rz1), 0.18, rgb(shade(roof, 0.75)));
    for (z, n) in [(z1, 1.0f32), (z0, -1.0)] {
        let g = [f.p(-hx, h, z), f.p(hx, h, z), f.p(0.0, ry - 0.1, z)];
        let out = f.p_v(Vec3::new(0.0, 0.0, n)) - f.p_v(Vec3::ZERO);
        face(m, &g, out, rgb(wall));
    }
    // apse behind the altar
    m.frustum(f.at(0.0, h * 0.42, z1 + 0.2), 2.6, 2.6, h * 0.42, 8, rgb(wall), rgb(wall));
    m.frustum(f.at(0.0, h * 0.84 + 1.0, z1 + 0.2), 3.0, 0.15, 1.1, 8, rgb(roof), rgb(roof));
    // tall arched windows along the nave
    for sx in [-1.0f32, 1.0] {
        for z in [-1.4f32, 1.6, 4.4] {
            window(m, f, Vec3::new(sx * hx, 3.3, z), Vec3::new(sx, 0.0, 0.0), 0.9, 2.1, WHITE, glass, None);
            m.blob(f.at(sx * (hx + 0.05), 4.45, z), Vec3::new(0.08, 0.5, 0.5), 1, 6, rgb(brick));
        }
    }
    // front tower (z -7.1 .. -3.5)
    let (tz, th, tw) = (-5.3f32, 12.0f32, 1.9f32);
    m.cube(f.at(0.0, th * 0.5, tz), Vec3::new(tw, th * 0.5, tw), rgb(wall));
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        m.cube(f.at(sx * tw, th * 0.5, tz + sz * tw), Vec3::new(0.18, th * 0.5 + 0.02, 0.18), rgb(brick));
    }
    for y in [6.4f32, th - 0.2] {
        m.cube(f.at(0.0, y, tz), Vec3::new(tw + 0.1, 0.18, tw + 0.1), rgb(brick));
    }
    // belfry openings with a bell inside
    for (n, c) in [(Vec3::NEG_Z, Vec3::new(0.0, 9.6, tz - tw)), (Vec3::Z, Vec3::new(0.0, 9.6, tz + tw)), (Vec3::X, Vec3::new(tw, 9.6, tz)), (Vec3::NEG_X, Vec3::new(-tw, 9.6, tz))] {
        let right = Vec3::Y.cross(n).normalize();
        let o = c + n * 0.03;
        let pts = [o - right * 0.55 - Vec3::Y * 0.9, o + right * 0.55 - Vec3::Y * 0.9, o + right * 0.55 + Vec3::Y * 0.7, o - right * 0.55 + Vec3::Y * 0.7];
        let out = f.p_v(n) - f.p_v(Vec3::ZERO);
        face(m, &pts.map(|q| f.p_v(q)), out, rgb([0.24, 0.2, 0.22]));
        m.blob(f.at(o.x + n.x * 0.02, o.y + 0.7, o.z + n.z * 0.02), Vec3::new(0.55, 0.35, 0.55), 1, 8, rgb([0.24, 0.2, 0.22]));
    }
    m.frustum(f.at(0.0, 9.3, tz), 0.25, 0.55, 0.45, 8, rgb(gold), rgb(gold));
    // clock face above the door
    m.cylinder(f.at(0.0, 7.6, tz - tw - 0.02) * Mat4::from_rotation_x(FRAC_PI_2), 0.7, 0.04, 12, rgb(WHITE), rgb(WHITE));
    m.beam(f.p(0.0, 7.6, tz - tw - 0.09), f.p(0.0, 8.05, tz - tw - 0.09), 0.06, rgb(DARK));
    m.beam(f.p(0.0, 7.6, tz - tw - 0.09), f.p(0.3, 7.6, tz - tw - 0.09), 0.06, rgb(DARK));
    // onion spire
    m.frustum(f.at(0.0, th + 0.25, tz), tw + 0.35, tw - 0.2, 0.25, 8, rgb(copper), rgb(copper));
    m.cylinder(f.at(0.0, th + 1.0, tz), 1.2, 0.5, 8, rgb(wall), rgb(wall));
    m.blob(f.at(0.0, th + 2.6, tz), Vec3::new(1.55, 1.45, 1.55), 4, 10, rgb(copper));
    m.frustum(f.at(0.0, th + 4.2, tz), 0.6, 0.05, 0.6, 8, rgb(copper), rgb(copper));
    m.cylinder(f.at(0.0, th + 4.7, tz), 0.32, 0.3, 8, rgb(wall), rgb(wall));
    m.blob(f.at(0.0, th + 5.3, tz), Vec3::new(0.5, 0.48, 0.5), 3, 8, rgb(copper));
    m.beam(f.p(0.0, th + 5.6, tz), f.p(0.0, th + 7.2, tz), 0.09, rgb(gold));
    m.beam(f.p(-0.45, th + 6.7, tz), f.p(0.45, th + 6.7, tz), 0.09, rgb(gold));
    // door with an arch, flower garland and white ribbons for the wedding
    let dz = tz - tw - 0.05;
    m.cube(f.at(0.0, 1.35, dz + 0.02), Vec3::new(0.95, 1.35, 0.06), rgb([0.5, 0.32, 0.22]));
    m.beam(f.p(0.0, 0.05, dz - 0.05), f.p(0.0, 2.65, dz - 0.05), 0.06, rgb([0.36, 0.22, 0.16]));
    let mut arch = vec![f.p(-0.95, 2.7, dz)];
    for k in 0..=8 {
        let a = PI - k as f32 / 8.0 * PI;
        arch.push(f.p(a.cos() * 0.95, 2.7 + a.sin() * 0.75, dz));
    }
    let out = f.p_v(Vec3::NEG_Z) - f.p_v(Vec3::ZERO);
    face(m, &arch, out, rgb([0.5, 0.32, 0.22]));
    for k in 0..15 {
        let a = PI - k as f32 / 14.0 * PI;
        let (r, cy) = (1.35, 2.75);
        let col = if k % 3 == 1 { [0.98, 0.98, 0.96] } else { PASTELS[k % 6] };
        m.blob(f.at(a.cos() * r, cy + a.sin() * r * 0.85, dz - 0.18), Vec3::splat(0.2), 2, 6, rgb(if k % 2 == 0 { [0.4, 0.66, 0.36] } else { col }));
    }
    for sx in [-1.0f32, 1.0] {
        // ribbon bows on both sides of the door, tails hanging down
        let c = Vec3::new(sx * 1.45, 1.8, dz - 0.15);
        m.blob(f.at(c.x - 0.18, c.y, c.z), Vec3::new(0.2, 0.12, 0.05), 2, 6, rgb(WHITE));
        m.blob(f.at(c.x + 0.18, c.y, c.z), Vec3::new(0.2, 0.12, 0.05), 2, 6, rgb(WHITE));
        m.beam(f.p(c.x - 0.05, c.y, c.z), f.p(c.x - 0.2, c.y - 0.9, c.z), 0.06, rgb(WHITE));
        m.beam(f.p(c.x + 0.05, c.y, c.z), f.p(c.x + 0.2, c.y - 0.85, c.z), 0.06, rgb(WHITE));
        // potted flowers
        m.frustum(f.at(sx * 1.6, 0.3, dz - 0.6), 0.25, 0.32, 0.3, 8, rgb([0.78, 0.45, 0.32]), rgb([0.4, 0.3, 0.22]));
        m.blob(f.at(sx * 1.6, 0.85, dz - 0.6), Vec3::splat(0.4), 2, 7, rgb([0.42, 0.68, 0.38]));
        for k in 0..4 {
            let a = k as f32 * 1.6 + sx;
            m.blob(f.at(sx * 1.6 + a.cos() * 0.25, 1.0 + (k % 2) as f32 * 0.12, dz - 0.6 + a.sin() * 0.25), Vec3::splat(0.1), 1, 5, rgb(PASTELS[(k + 2) % 6]));
        }
    }
    // steps
    m.cube(f.at(0.0, 0.08, dz - 0.9), Vec3::new(1.6, 0.12, 0.6), rgb(STONE));
    m.cube(f.at(0.0, 0.22, dz - 0.5), Vec3::new(1.4, 0.12, 0.4), rgb(shade(STONE, 1.05)));
}

/// Philippine baroque church (in the spirit of Paoay and Miag-ao): a broad coral-stone facade
/// with a pediment and volutes toward the road (-Z), giant stepped buttresses along the nave,
/// a terracotta roof and a separate stepped bell tower beside it
fn baroque_church(m: &mut MeshBuilder, f: &Frame) {
    let stone = [0.84, 0.76, 0.62];
    let dark = shade(stone, 0.78);
    let roof = [0.72, 0.38, 0.28];
    plinth(m, f, 5.2, 7.6);
    // nave
    let (hx, z0, z1, h) = (4.2f32, -4.0f32, 7.0f32, 7.0f32);
    let zc = (z0 + z1) * 0.5;
    let hz = (z1 - z0) * 0.5;
    m.cube(f.at(0.0, h * 0.5, zc), Vec3::new(hx, h * 0.5, hz), rgb(stone));
    let (ey, ry, ex) = (h - 0.1, h + 2.8, hx + 0.35);
    for sx in [-1.0f32, 1.0] {
        let q = [f.p(sx * ex, ey, z0 + 0.2), f.p(sx * ex, ey, z1 + 0.3), f.p(0.0, ry, z1 + 0.3), f.p(0.0, ry, z0 + 0.2)];
        face(m, &q, f.p_v(Vec3::new(sx, 1.0, 0.0)) - f.p_v(Vec3::ZERO), rgb(roof));
        let d = Vec3::Y * -0.12;
        face(m, &[q[0] + d, q[1] + d, q[2] + d, q[3] + d], f.p_v(Vec3::new(-sx, -1.0, 0.0)) - f.p_v(Vec3::ZERO), rgb(shade(roof, 0.7)));
        // giant stepped buttresses (built against earthquakes)
        for k in 0..4 {
            let z = z0 + 1.2 + k as f32 * 2.6;
            m.cube(f.at(sx * (hx + 0.9), 2.4, z), Vec3::new(0.9, 2.4, 0.55), rgb(dark));
            m.cube(f.at(sx * (hx + 0.5), 5.4, z), Vec3::new(0.5, 0.8, 0.5), rgb(dark));
            let t = [f.p(sx * (hx + 1.8), 4.8, z - 0.55), f.p(sx * (hx + 1.8), 4.8, z + 0.55), f.p(sx * hx, 6.6, z)];
            face(m, &t, f.p_v(Vec3::new(sx, 1.0, 0.0)) - f.p_v(Vec3::ZERO), rgb(shade(dark, 0.95)));
        }
        for z in [-1.2f32, 2.6, 5.2] {
            window(m, f, Vec3::new(sx * hx, 4.6, z), Vec3::new(sx, 0.0, 0.0), 0.7, 1.4, dark, [0.35, 0.3, 0.28], None);
        }
    }
    m.cube(f.at(0.0, h + 0.05, z1), Vec3::new(hx, 0.1, 0.1), rgb(dark));
    let g = [f.p(-hx, h, z1 + 0.02), f.p(hx, h, z1 + 0.02), f.p(0.0, ry - 0.1, z1 + 0.02)];
    face(m, &g, f.p_v(Vec3::Z) - f.p_v(Vec3::ZERO), rgb(stone));
    // the facade: wider and taller than the nave, in tiers with pilasters
    let fz = z0 - 0.4;
    m.cube(f.at(0.0, 4.5, fz), Vec3::new(5.0, 4.5, 0.45), rgb(stone));
    m.cube(f.at(0.0, 10.0, fz), Vec3::new(3.4, 1.0, 0.4), rgb(stone));
    for x in [-4.6f32, -2.0, 2.0, 4.6] {
        m.cube(f.at(x, 4.5, fz - 0.3), Vec3::new(0.32, 4.5, 0.2), rgb(dark));
    }
    for y in [3.6f32, 9.0] {
        m.cube(f.at(0.0, y, fz - 0.32), Vec3::new(5.1, 0.18, 0.28), rgb(dark));
    }
    // pediment with volutes and a cross
    let pz = fz - 0.05;
    let ped = [f.p(-3.4, 11.0, pz - 0.4), f.p(3.4, 11.0, pz - 0.4), f.p(0.0, 13.0, pz - 0.4)];
    face(m, &ped, f.p_v(Vec3::NEG_Z) - f.p_v(Vec3::ZERO), rgb(stone));
    for sx in [-1.0f32, 1.0] {
        m.blob(f.at(sx * 3.6, 9.4, fz - 0.25), Vec3::new(0.55, 0.55, 0.3), 2, 8, rgb(dark));
        m.blob(f.at(sx * 4.9, 9.1, fz - 0.2), Vec3::new(0.35, 0.35, 0.3), 2, 8, rgb(stone));
    }
    m.beam(f.p(0.0, 13.0, pz - 0.4), f.p(0.0, 14.2, pz - 0.4), 0.1, rgb(dark));
    m.beam(f.p(-0.35, 13.8, pz - 0.4), f.p(0.35, 13.8, pz - 0.4), 0.1, rgb(dark));
    // arched door, round window, niches with saints
    m.cube(f.at(0.0, 1.6, fz - 0.47), Vec3::new(1.0, 1.6, 0.04), rgb([0.42, 0.28, 0.2]));
    let mut arch = vec![f.p(-1.0, 3.2, fz - 0.48)];
    for k in 0..=8 {
        let a = PI - k as f32 / 8.0 * PI;
        arch.push(f.p(a.cos() * 1.0, 3.2 + a.sin() * 0.8, fz - 0.48));
    }
    face(m, &arch, f.p_v(Vec3::NEG_Z) - f.p_v(Vec3::ZERO), rgb([0.42, 0.28, 0.2]));
    m.cylinder(f.at(0.0, 6.6, fz - 0.47) * Mat4::from_rotation_x(FRAC_PI_2), 0.85, 0.04, 12, rgb(dark), rgb(dark));
    m.cylinder(f.at(0.0, 6.6, fz - 0.5) * Mat4::from_rotation_x(FRAC_PI_2), 0.6, 0.04, 12, rgb([0.45, 0.6, 0.78]), rgb([0.45, 0.6, 0.78]));
    for sx in [-1.0f32, 1.0] {
        m.cube(f.at(sx * 3.3, 5.6, fz - 0.47), Vec3::new(0.45, 0.75, 0.04), rgb(dark));
        m.blob(f.at(sx * 3.3, 5.6, fz - 0.55), Vec3::new(0.16, 0.42, 0.12), 2, 6, rgb([0.95, 0.92, 0.85]));
    }
    // flowers for the fiesta at the steps
    for k in 0..8 {
        let x = (k as f32 - 3.5) * 0.55;
        m.blob(f.at(x, 0.35, fz - 1.2), Vec3::splat(0.22), 2, 6, rgb(if k % 2 == 0 { [0.36, 0.62, 0.3] } else { PASTELS[k % 6] }));
    }
    m.cube(f.at(0.0, 0.1, fz - 1.0), Vec3::new(2.2, 0.14, 0.6), rgb(STONE));
    // separate bell tower (campanario), stepped, beside the church
    let bx = 8.5;
    let bz = 0.5;
    let tiers = [(1.8f32, 0.0f32, 6.0f32), (1.45, 6.0, 4.0), (1.1, 10.0, 3.0)];
    for (i, (r, y0, ht)) in tiers.iter().enumerate() {
        m.cube(f.at(bx, y0 + ht * 0.5, bz), Vec3::new(*r, ht * 0.5, *r), rgb(if i % 2 == 0 { stone } else { shade(stone, 0.93) }));
        m.cube(f.at(bx, y0 + ht, bz), Vec3::new(r + 0.15, 0.15, r + 0.15), rgb(dark));
        if i > 0 {
            for (n, c) in [(Vec3::NEG_Z, Vec3::new(bx, y0 + ht * 0.55, bz - r)), (Vec3::X, Vec3::new(bx + r, y0 + ht * 0.55, bz)), (Vec3::NEG_X, Vec3::new(bx - r, y0 + ht * 0.55, bz)), (Vec3::Z, Vec3::new(bx, y0 + ht * 0.55, bz + r))] {
                let right = Vec3::Y.cross(n).normalize();
                let o = c + n * 0.03;
                let pts = [o - right * 0.4 - Vec3::Y * 0.7, o + right * 0.4 - Vec3::Y * 0.7, o + right * 0.4 + Vec3::Y * 0.6, o - right * 0.4 + Vec3::Y * 0.6];
                face(m, &pts.map(|q| f.p_v(q)), f.p_v(n) - f.p_v(Vec3::ZERO), rgb([0.25, 0.2, 0.2]));
            }
        }
    }
    m.blob(f.at(bx, 13.4, bz), Vec3::new(0.95, 0.8, 0.95), 3, 8, rgb(roof));
    m.beam(f.p(bx, 14.0, bz), f.p(bx, 15.0, bz), 0.08, rgb(dark));
    m.beam(f.p(bx - 0.3, 14.65, bz), f.p(bx + 0.3, 14.65, bz), 0.08, rgb(dark));
}

/// Villager in Polish folk costume holding the wedding ribbon (variant: man / woman, colours)
fn villager(m: &mut MeshBuilder, f: &Frame, v: usize) {
    let skins = [[0.98, 0.82, 0.68], [0.95, 0.75, 0.6], [0.88, 0.68, 0.52]];
    let skin = rgb(skins[v % 3]);
    let woman = v % 2 == 0;
    if woman {
        // striped skirt (Łowicz-style bright stripes)
        let stripes = [[0.95, 0.35, 0.3], [0.98, 0.62, 0.2], [0.35, 0.68, 0.4], [0.3, 0.45, 0.85], [0.98, 0.82, 0.3]];
        for k in 0..4 {
            let y0 = k as f32 * 0.2;
            let (r0, r1) = (0.42 - k as f32 * 0.04, 0.38 - k as f32 * 0.04);
            m.frustum(f.at(0.0, y0 + 0.1, 0.0), r0, r1, 0.1, 9, rgb(stripes[(k + v) % 5]), rgb(stripes[(k + v) % 5]));
        }
        m.blob(f.at(0.0, 1.02, 0.0), Vec3::new(0.27, 0.3, 0.21), 2, 7, rgb(WHITE));
        m.cube(f.at(0.0, 0.98, -0.12), Vec3::new(0.2, 0.18, 0.08), rgb([0.15, 0.13, 0.16]));
    } else {
        m.frustum(f.at(0.0, 0.4, 0.0), 0.2, 0.17, 0.4, 6, rgb([0.95, 0.95, 0.92]), rgb([0.95, 0.95, 0.92]));
        m.blob(f.at(0.0, 1.02, 0.0), Vec3::new(0.3, 0.34, 0.22), 2, 7, rgb(WHITE));
        m.cube(f.at(0.0, 1.0, -0.13), Vec3::new(0.24, 0.24, 0.08), rgb([0.85, 0.25, 0.25]));
    }
    m.blob(f.at(0.0, 1.52, 0.0), Vec3::splat(0.21), 3, 7, skin);
    m.blob(f.at(0.0, 1.6, 0.05), Vec3::new(0.22, 0.14, 0.21), 2, 7, rgb([[0.85, 0.65, 0.3], [0.35, 0.24, 0.16], [0.6, 0.38, 0.2]][v % 3]));
    m.blob(f.at(-0.07, 1.54, -0.19), Vec3::splat(0.026), 1, 4, rgb(DARK));
    m.blob(f.at(0.07, 1.54, -0.19), Vec3::splat(0.026), 1, 4, rgb(DARK));
    if woman {
        // wianek: a crown of flowers with ribbons down the back
        for k in 0..8 {
            let a = k as f32 / 8.0 * TAU;
            m.blob(f.at(a.cos() * 0.2, 1.68, a.sin() * 0.2), Vec3::splat(0.065), 1, 5, rgb(PASTELS[(k + v) % 6]));
        }
        for k in 0..3 {
            let x = (k as f32 - 1.0) * 0.08;
            m.beam(f.p(x, 1.62, 0.2), f.p(x * 1.5, 1.0, 0.27), 0.04, rgb(PASTELS[(k + v + 2) % 6]));
        }
    } else {
        // black hat with a feather
        m.cylinder(f.at(0.0, 1.73, 0.0), 0.3, 0.02, 10, rgb([0.15, 0.13, 0.16]), rgb([0.15, 0.13, 0.16]));
        m.cylinder(f.at(0.0, 1.82, 0.0), 0.17, 0.09, 8, rgb([0.15, 0.13, 0.16]), rgb([0.15, 0.13, 0.16]));
        m.beam(f.p(0.12, 1.85, 0.05), f.p(0.25, 2.15, 0.15), 0.035, rgb([0.95, 0.3, 0.3]));
    }
    // both hands forward, holding the ribbon at ~1.1 m
    let sleeve = if woman { WHITE } else { [0.96, 0.96, 0.94] };
    for sx in [-1.0f32, 1.0] {
        let a = f.p(sx * 0.24, 1.22, 0.0);
        let t = f.p(sx * 0.12, 1.1, -0.42);
        m.beam(a, t, 0.1, rgb(sleeve));
        m.blob(Mat4::from_translation(t), Vec3::splat(0.07), 1, 4, skin);
    }
}

/// Wedding gate (brama weselna): decorated posts at local x = +-5 m * scale, villagers
/// beside them and a table with sweets. The ribbon between the posts is drawn by the game.
fn wedding_gate(m: &mut MeshBuilder, p: &Prop) {
    let hspan = 5.0 * p.scale;
    let f = Frame { base: Mat4::from_rotation_translation(Quat::from_rotation_y(p.rot_y), p.pos), pos: p.pos, s: 1.0, seed: p.pos.x * 0.37 + p.pos.z * 0.11 };
    let v = p.variant as usize;
    let birch = [0.95, 0.93, 0.88];
    for (side, sx) in [-1.0f32, 1.0].into_iter().enumerate() {
        let x = sx * hspan;
        m.cube(f.at(x, 0.05, 0.0), Vec3::new(0.3, 0.1, 0.3), rgb(STONE));
        m.beam(f.p(x, 0.0, 0.0), f.p(x, 2.7, 0.0), 0.16, rgb(birch));
        for k in 0..6 {
            m.cube(f.at(x, 0.3 + k as f32 * 0.42, 0.0), Vec3::new(0.09, 0.03, 0.06), rgb(DARK));
        }
        // garland of leaves and flowers spiralling up the post
        let mk = m.mark();
        for k in 0..12 {
            let y = 0.25 + k as f32 * 0.21;
            let a = k as f32 * 1.4 + side as f32;
            let col = if k % 3 == 0 { PASTELS[(k + v) % 6] } else { [0.36, 0.62, 0.32] };
            m.blob(f.at(x + a.cos() * 0.16, y, a.sin() * 0.16), Vec3::splat(if k % 3 == 0 { 0.11 } else { 0.14 }), 2, 6, rgb(col));
        }
        // bouquet on top with streamers
        m.blob(f.at(x, 2.9, 0.0), Vec3::new(0.38, 0.3, 0.38), 2, 7, rgb([0.4, 0.66, 0.36]));
        for k in 0..6 {
            let a = k as f32 / 6.0 * TAU;
            m.blob(f.at(x + a.cos() * 0.26, 3.05, a.sin() * 0.26), Vec3::splat(0.12), 1, 5, rgb(PASTELS[(k + v + side) % 6]));
        }
        for k in 0..3 {
            let z = (k as f32 - 1.0) * 0.15;
            m.beam(f.p(x, 2.85, z), f.p(x + sx * 0.25, 1.7 + k as f32 * 0.2, z * 2.0), 0.05, rgb(PASTELS[(k * 2 + v) % 6]));
        }
        let px = f.p(x, 0.0, 0.0);
        m.sway_since(mk, move |q| ((q.y - px.y - 2.4) / 1.0).clamp(0.0, 1.0) * 0.3);
        // two villagers by each post, facing the road
        for k in 0..2 {
            let lx = sx * (hspan + 0.8 + k as f32 * 0.9);
            let lz = -0.7 + k as f32 * 1.3;
            let yaw = if sx > 0.0 { FRAC_PI_2 } else { -FRAC_PI_2 } + (k as f32 - 0.5) * 0.4;
            let g = sub_frame(&f, Vec3::new(lx, 0.0, lz), yaw);
            villager(m, &g, v + side * 2 + k);
        }
    }
    // table with a white cloth, a basket of sweets and a cake
    let tx = hspan + 2.8;
    let tz = 2.2;
    m.cube(f.at(tx, 0.74, tz), Vec3::new(0.9, 0.04, 0.5), rgb(WHITE));
    m.cube(f.at(tx, 0.55, tz - 0.5), Vec3::new(0.9, 0.2, 0.01), rgb(WHITE));
    for (lx, lz) in [(-0.8f32, -0.4f32), (0.8, -0.4), (0.8, 0.4), (-0.8, 0.4)] {
        m.beam(f.p(tx + lx, 0.0, tz + lz), f.p(tx + lx, 0.72, tz + lz), 0.06, rgb(WOOD_D));
    }
    m.frustum(f.at(tx - 0.4, 0.88, tz), 0.22, 0.28, 0.12, 8, rgb(WOOD), rgb(WOOD));
    for k in 0..6 {
        let a = k as f32 * 1.1;
        m.blob(f.at(tx - 0.4 + a.cos() * 0.13, 1.02, tz + a.sin() * 0.13), Vec3::splat(0.07), 1, 5, rgb(PASTELS[k % 6]));
    }
    m.cylinder(f.at(tx + 0.35, 0.88, tz), 0.26, 0.1, 10, rgb([0.98, 0.95, 0.9]), rgb([0.98, 0.95, 0.9]));
    m.cylinder(f.at(tx + 0.35, 1.04, tz), 0.18, 0.07, 10, rgb([0.98, 0.95, 0.9]), rgb([0.98, 0.85, 0.88]));
    m.blob(f.at(tx + 0.35, 1.14, tz), Vec3::splat(0.06), 1, 5, rgb([0.95, 0.35, 0.4]));
}

#[allow(dead_code)]
/// Every prop kind/variant worth showing for a biome (dev showroom catalogue)
pub fn catalogue_kinds(b: Biome) -> Vec<(PropKind, u8)> {
    use PropKind::*;
    let mut v: Vec<(PropKind, u8)> = Vec::new();
    let common = [(Tree, 0u8), (Tree, 1), (Tree, 2), (Bush, 0), (Bush, 1), (Rock, 0), (Rock, 1), (Flowers, 0), (Grass, 0), (Fence, 0), (Fence, 1), (Chevron, 0), (Chevron, 1), (ArrowSign, 0), (HayBale, 0), (HayBale, 1)];
    v.extend_from_slice(&common);
    for k in 0..6 {
        v.push((Spectator, k));
    }
    v.extend_from_slice(&[(Tent, 0), (Camper, 1), (Picnic, 2), (FlagPole, 0), (Bunting, 0), (Cone, 0)]);
    v.extend_from_slice(&[(Gantry, 2), (PitBuilding, 0), (PitWall, 0), (Grandstand, 0), (Armco, 0), (TyreWall, 0), (BrakeBoard, 3), (BrakeBoard, 1), (AdBanner, 0), (AdBanner, 4), (TrackBridge, 0), (MarkerPost, 0), (LampPost, 0)]);
    v.extend_from_slice(&[(Gantry, 0), (Gantry, 1), (StageBoard, 0), (StageBoard, 1), (StageBoard, 2 | (2 << 3)), (StageBoard, 3), (TimingHut, 0), (MarshalPost, 0), (SafetyTape, 0), (WarningSign, 0), (WarningSign, 1), (WarningSign, 2), (WarningSign, 3), (WarningSign, 4), (BridgeRail, 0)]);
    let special: &[(PropKind, u8)] = match b {
        Biome::Meadow => &[(Church, 0), (WeddingGate, 0), (Oak, 0), (Oak, 1), (Birch, 0), (Blossom, 0), (Pine, 0), (Mushroom, 0), (Cottage, 0), (Barn, 0), (Windmill, 0), (Sheep, 0), (Sheep, 1), (Cow, 0), (Cow, 1), (Beehive, 0), (FlowerField, 0), (FlowerField, 1)],
        Biome::Autumn => &[(Birch, 1), (Pine, 1), (Mushroom, 1), (Barn, 1), (Cottage, 1), (Pumpkin, 2), (Scarecrow, 0), (HayWagon, 0), (Deer, 0), (Deer, 1), (FlowerField, 2)],
        Biome::Snow => &[(Pine, 0), (Pine, 1), (Birch, 0), (SkiCabin, 0), (Snowman, 0), (Snowman, 1), (FrozenPond, 0), (Deer, 0)],
        Biome::Desert => &[(Cactus, 0), (Cactus, 1), (Palm, 0), (Mesa, 0), (Tumbleweed, 0), (Adobe, 0), (Cow, 2)],
        Biome::Coast => &[(Palm, 0), (Lighthouse, 0), (BeachUmbrella, 0), (BeachUmbrella, 1), (Boat, 0), (Boat, 1), (Cottage, 2), (Sheep, 0)],
        Biome::Forest => &[(TallTree, 0), (TallTree, 1), (Spruce, 0), (Spruce, 1), (Birch, 0), (LogPile, 0), (SkiCabin, 0), (Deer, 0)],
        Biome::Poland => &[(Oak, 0), (StorkNest, 0), (StorkNest, 1), (Shrine, 0), (WheatField, 0), (Cottage, 0), (Cottage, 1), (Barn, 0), (Windmill, 0), (Church, 0), (WeddingGate, 0), (Cow, 0)],
        Biome::RiceTerraces => &[(RicePaddy, 0), (RicePaddy, 1), (RicePaddy, 2), (BahayKubo, 2), (Carabao, 0), (Banana, 0), (Palm, 0)],
        Biome::CottonSavanna => &[(CottonField, 0), (CottonField, 1), (CottonField, 2), (Baobab, 0), (Baobab, 1), (Acacia, 0), (RoundHut, 0), (RoundHut, 1), (Zebu, 0), (Zebu, 1), (Zebu, 2)],
        Biome::Croatia => &[(BlackPine, 0), (BlackPine, 1), (Cypress, 0), (Olive, 0), (Olive, 2), (StoneWall, 0), (StoneHouse, 0), (StoneHouse, 1), (StoneHouse, 2), (Sailboat, 0), (Sailboat, 1), (Lavender, 0), (Lighthouse, 0), (Sheep, 0)],
        Biome::Philippines => &[(Palm, 0), (Banana, 0), (BahayKubo, 0), (BahayKubo, 1), (Carabao, 0), (Carabao, 1), (Jeepney, 0), (Jeepney, 1), (Jeepney, 2), (Church, 1)],
        Biome::Taiga => &[(SnowSpruce, 0), (SnowSpruce, 1), (SnowPine, 0), (SnowPine, 1), (Birch, 0), (LogPile, 0), (SkiCabin, 0), (FrozenPond, 0), (Reindeer, 0), (Reindeer, 1), (Campfire, 1), (Campfire, 3)],
        Biome::BirchForest => &[(WinterBirch, 0), (WinterBirch, 1), (WinterBirch, 2), (WinterBirch, 3), (ChristmasTree, 0), (ChristmasTree, 1), (Lantern, 0), (Sleigh, 0), (Sleigh, 1), (SkiCabin, 0), (SnowSpruce, 0), (LogPile, 0), (Snowman, 0), (FrozenPond, 0), (Deer, 0)],
    };
    v.extend_from_slice(special);
    v
}

// ------------------------------------------------------------------ Croatian Coast

/// Sun-bleached karst limestone (walls, houses)
const LIMESTONE: [f32; 3] = [0.88, 0.85, 0.77];
const TERRACOTTA: [f32; 3] = [0.82, 0.44, 0.28];
/// Dalmatian green shutters
const SHUTTER: [f32; 3] = [0.26, 0.50, 0.38];

/// Mediterranean black pine: a tall, slightly leaning trunk whose branches carry flat,
/// cloud-like pads of dark needles, layered down the upper trunk (the pines above the sea on
/// the coast roads)
fn black_pine(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = shade([0.48, 0.38, 0.32], 0.9 + 0.15 * f.r(1.0));
    let a = f.r(2.0) * TAU;
    let lean = Vec3::new(a.cos(), 0.0, a.sin()) * (0.4 + 0.8 * f.r(3.0));
    let h = 6.8 + 1.8 * f.r(4.0);
    let mid = Vec3::Y * (h * 0.55) + lean * 0.45;
    let top = Vec3::Y * h + lean;
    m.frustum(f.at(0.0, 0.3, 0.0), 0.4, 0.27, 0.3, 6, rgb(shade(bark, 0.9)), rgb(bark));
    m.beam(f.p(0.0, 0.0, 0.0), f.p_v(mid), 0.4, rgb(bark));
    m.beam(f.p_v(mid), f.p_v(top), 0.3, rgb(shade(bark, 1.05)));
    let c = shade(style.leaves[0], 0.95 + 0.1 * f.r(5.0));
    let pads = 5 + p.variant as usize % 2;
    let mut tips = Vec::with_capacity(pads);
    for k in 0..pads {
        let kf = k as f32;
        let a = kf / pads as f32 * TAU + f.r(kf + 7.0) * 0.9;
        // lower pads reach further out, the crown narrows to the top
        let y = h - 3.4 + 3.2 * (kf / pads as f32) + f.r(kf + 13.0) * 0.8;
        let out = (1.4 + f.r(kf + 11.0) * 1.4) * (1.25 - 0.4 * (y - (h - 3.4)) / 3.2);
        let tip = Vec3::new(a.cos() * out, y, a.sin() * out) + lean * (y / h);
        let from = Vec3::Y * (y - 1.2) + lean * ((y - 1.2) / h);
        m.beam(f.p_v(from), f.p_v(tip), 0.16, rgb(bark));
        tips.push(tip);
    }
    let mk = m.mark();
    for (k, tip) in tips.iter().enumerate() {
        let r = 1.6 + f.r(k as f32 + 17.0) * 0.9;
        let pc = shade(c, 0.88 + 0.16 * f.r(k as f32 + 19.0));
        m.blob(f.at(tip.x, tip.y + 0.2, tip.z), Vec3::new(r, 0.62, r * 0.9), 2, 8, rgb(pc));
        // sunlit top of the pad
        m.blob(f.at(tip.x + 0.2, tip.y + 0.62, tip.z - 0.1), Vec3::new(r * 0.68, 0.36, r * 0.62), 2, 7, rgb(shade(pc, 1.14)));
    }
    m.blob(f.at(top.x, top.y + 0.4, top.z), Vec3::new(2.4, 0.75, 2.2), 2, 9, rgb(shade(c, 1.04)));
    m.blob(f.at(top.x - 0.3, top.y + 0.95, top.z + 0.2), Vec3::new(1.6, 0.45, 1.5), 2, 8, rgb(shade(c, 1.16)));
    sway_up(m, mk, f.pos.y, (h - 3.5) * f.s, 4.5 * f.s, 0.3);
}

/// Cypress: a slim dark flame of a tree, by chapels, cemeteries and garden gates
fn cypress(m: &mut MeshBuilder, f: &Frame, _p: &Prop, style: &BiomeStyle) {
    let h = 7.5 + 2.0 * f.r(1.0);
    let trunk = rgb(shade(style.trunk, 0.85));
    m.frustum(f.at(0.0, 0.4, 0.0), 0.2, 0.15, 0.4, 5, trunk, trunk);
    let c = shade(mix(style.leaves[0], [0.12, 0.26, 0.16], 0.5), 0.92 + 0.12 * f.r(2.0));
    let mk = m.mark();
    m.blob(f.at(0.0, h * 0.4, 0.0), Vec3::new(0.95, h * 0.38, 0.95), 4, 8, rgb(c));
    m.frustum(f.at(0.0, h * 0.78, 0.0), 0.72, 0.04, h * 0.2, 8, rgb(shade(c, 1.07)), rgb(c));
    // a few tufts so the column isn't a perfect spindle
    for k in 0..3 {
        let a = k as f32 * 2.2 + f.seed;
        let y = h * (0.3 + 0.16 * k as f32);
        m.blob(f.at(a.cos() * 0.6, y, a.sin() * 0.6), Vec3::new(0.45, 0.9, 0.45), 2, 6, rgb(shade(c, 0.94 + 0.06 * k as f32)));
    }
    sway_up(m, mk, f.pos.y, h * 0.35 * f.s, h * 0.65 * f.s, 0.25);
}

/// Olive tree: a gnarled, twisting grey trunk under a loose silver-green crown
fn olive(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = [0.52, 0.47, 0.42];
    let a = f.r(1.0) * TAU;
    let (ca, sa) = (a.cos(), a.sin());
    let knee = Vec3::new(ca * 0.45, 1.1, sa * 0.45);
    m.blob(f.at(0.0, 0.25, 0.0), Vec3::new(0.6, 0.35, 0.55), 2, 6, rgb(shade(bark, 0.88)));
    m.beam(f.p(0.0, 0.0, 0.0), f.p_v(knee), 0.46, rgb(bark));
    m.beam(f.p(-ca * 0.15, 0.0, -sa * 0.15), f.p_v(knee + Vec3::new(-0.3, 0.2, 0.2)), 0.3, rgb(shade(bark, 0.92)));
    let tips = [Vec3::new(ca * 1.5 - 0.3, 2.5, sa * 1.5), Vec3::new(-ca * 1.0, 2.7, -sa * 1.0 + 0.4), Vec3::new(sa * 0.6, 3.0, -ca * 0.6)];
    for t in tips {
        m.beam(f.p_v(knee), f.p_v(t), 0.22, rgb(shade(bark, 1.04)));
    }
    let c0 = style.leaves[1];
    let silver = mix(c0, [0.80, 0.84, 0.74], 0.3);
    let mk = m.mark();
    for (k, t) in tips.iter().enumerate() {
        let col = shade(if k % 2 == 0 { c0 } else { silver }, 0.95 + 0.1 * f.r(k as f32 + 3.0));
        m.blob(f.at(t.x, t.y + 0.45, t.z), Vec3::new(1.45, 0.9, 1.35), 2, 7, rgb(col));
    }
    m.blob(f.at(0.1, 3.7, 0.0), Vec3::new(1.35, 0.75, 1.25), 2, 7, rgb(shade(silver, 1.05)));
    sway_up(m, mk, f.pos.y, 2.0 * f.s, 2.5 * f.s, 0.35);
    if p.variant % 3 == 2 {
        // a net spread under the tree for the olive harvest
        m.quad(f.p(-2.2, 0.04, -2.0), f.p(2.2, 0.04, -2.0), f.p(2.2, 0.04, 2.0), f.p(-2.2, 0.04, 2.0), rgb([0.34, 0.56, 0.40]));
    }
}

/// Dry stone wall (suhozid): pale limestone stacked without mortar, a row of rough capstones
fn stone_wall(m: &mut MeshBuilder, f: &Frame) {
    let grey = [0.80, 0.80, 0.77];
    let c = shade(grey, 0.88 + 0.1 * f.r(1.0));
    m.cube(f.at(0.0, 0.2, 0.0), Vec3::new(2.05, 0.22, 0.36), rgb(shade(c, 0.94)));
    m.cube(f.at(0.0, 0.58, 0.0), Vec3::new(2.03, 0.2, 0.29), rgb(c));
    let mut x = -2.0;
    let mut k = 0.0;
    while x < 1.95 {
        let w = (0.35 + 0.35 * f.r(k + 2.0)).min(2.0 - x);
        let hh = 0.09 + 0.07 * f.r(k + 5.0);
        let col = shade(grey, 0.84 + 0.2 * f.r(k + 9.0));
        m.cube(f.at(x + w * 0.5, 0.78 + hh, (f.r(k + 7.0) - 0.5) * 0.08), Vec3::new(w * 0.5 - 0.02, hh, 0.23), rgb(col));
        x += w;
        k += 1.0;
    }
    // a few big stones standing proud of both faces
    for j in 0..4 {
        let jf = j as f32;
        let sz = if j % 2 == 0 { -1.0 } else { 1.0 };
        let col = shade(grey, 0.82 + 0.2 * f.r(jf + 21.0));
        m.cube(f.at(-1.5 + jf + f.r(jf + 23.0) * 0.4, 0.3 + f.r(jf + 25.0) * 0.3, sz * 0.31), Vec3::new(0.24, 0.13, 0.06), rgb(col));
    }
}

/// Stone house with a terracotta roof (variant 0 cottage with a vine pergola, 1 two storeys
/// with a balcony, 2 a chapel with a bell gable); the door (-Z) faces the road
fn stone_house(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let v = p.variant % 3;
    if v == 2 {
        chapel(m, f);
        return;
    }
    let wall = shade(LIMESTONE, 0.93 + 0.08 * f.r(1.0));
    let roof = shade(TERRACOTTA, 0.9 + 0.14 * f.r(2.0));
    let two = v == 1;
    let (hx, hz, h) = if two { (3.1, 2.6, 5.0) } else { (2.9, 2.3, 2.7) };
    let glass = [0.42, 0.52, 0.62];
    plinth(m, f, hx, hz);
    m.cube(f.at(0.0, h * 0.5, 0.0), Vec3::new(hx, h * 0.5, hz), rgb(wall));
    // dressed quoins on the front corners
    let rows = (h / 0.5) as usize;
    for sx in [-1.0f32, 1.0] {
        for k in 0..rows {
            let long = k % 2 == 0;
            let q = Vec3::new(if long { 0.26 } else { 0.16 }, 0.23, 0.07);
            m.cube(f.at(sx * (hx - q.x + 0.02), 0.25 + k as f32 * 0.5, -hz - 0.04), q, rgb(shade(wall, 1.07)));
        }
    }
    gable(m, f, hx, hz, h, h + 1.35, 0.35, roof, wall);
    m.cube(f.at(-hx * 0.55, h + 1.3, 0.8), Vec3::new(0.28, 0.75, 0.28), rgb(wall));
    m.cube(f.at(-hx * 0.55, h + 2.1, 0.8), Vec3::new(0.36, 0.1, 0.36), rgb(roof));
    // door under a stone lintel, geraniums in terracotta pots
    m.cube(f.at(0.0, 1.0, -hz - 0.04), Vec3::new(0.5, 1.0, 0.05), rgb([0.40, 0.30, 0.22]));
    m.cube(f.at(0.0, 2.08, -hz - 0.06), Vec3::new(0.66, 0.09, 0.07), rgb(shade(wall, 1.1)));
    for sx in [-1.0f32, 1.0] {
        let pot = Vec3::new(sx * 0.95, 0.22, -hz - 0.35);
        m.frustum(f.at(pot.x, pot.y, pot.z), 0.16, 0.22, 0.22, 6, rgb(TERRACOTTA), rgb(shade(TERRACOTTA, 0.7)));
        m.blob(f.at(pot.x, 0.6, pot.z), Vec3::new(0.26, 0.22, 0.26), 2, 6, rgb([0.30, 0.52, 0.28]));
        for k in 0..3 {
            let a = k as f32 * 2.1 + sx;
            m.blob(f.at(pot.x + a.cos() * 0.16, 0.74, pot.z + a.sin() * 0.16), Vec3::splat(0.08), 1, 4, rgb([0.92, 0.22, 0.30]));
        }
    }
    let sh = Some(SHUTTER);
    for sx in [-1.0f32, 1.0] {
        window(m, f, Vec3::new(sx * 1.85, 1.45, -hz), Vec3::NEG_Z, 0.7, 0.9, WHITE, glass, sh);
        window(m, f, Vec3::new(sx * 1.4, 1.45, hz), Vec3::Z, 0.7, 0.9, WHITE, glass, sh);
    }
    window(m, f, Vec3::new(hx, 1.45, 0.0), Vec3::X, 0.6, 0.8, WHITE, glass, sh);
    if two {
        for sx in [-1.0f32, 1.0] {
            window(m, f, Vec3::new(sx * 1.85, 3.75, -hz), Vec3::NEG_Z, 0.7, 0.9, WHITE, glass, sh);
            window(m, f, Vec3::new(sx * 1.4, 3.75, hz), Vec3::Z, 0.7, 0.9, WHITE, glass, sh);
        }
        // balcony over the door: a stone slab on corbels, iron railing, a french window
        let z = -hz - 0.55;
        m.cube(f.at(0.0, 2.75, z), Vec3::new(1.15, 0.07, 0.55), rgb(shade(wall, 1.05)));
        for sx in [-0.8f32, 0.8] {
            m.cube(f.at(sx, 2.55, -hz - 0.3), Vec3::new(0.1, 0.13, 0.3), rgb(shade(wall, 0.95)));
        }
        let iron = rgb([0.20, 0.22, 0.24]);
        m.beam(f.p(-1.12, 3.55, z - 0.52), f.p(1.12, 3.55, z - 0.52), 0.05, iron);
        for k in 0..9 {
            let x = -1.1 + k as f32 * 0.275;
            m.beam(f.p(x, 2.8, z - 0.52), f.p(x, 3.55, z - 0.52), 0.035, iron);
        }
        for sx in [-1.0f32, 1.0] {
            m.beam(f.p(sx * 1.12, 3.55, z - 0.52), f.p(sx * 1.12, 3.55, -hz), 0.05, iron);
        }
        window(m, f, Vec3::new(0.0, 3.65, -hz), Vec3::NEG_Z, 0.8, 1.4, WHITE, glass, sh);
    } else {
        // vine pergola on the sunny side: four posts, beams, a roof of grape leaves
        let x0 = hx + 0.3;
        let wood = rgb(WOOD_D);
        for (x, z) in [(x0, -1.6f32), (x0 + 2.4, -1.6), (x0 + 2.4, 1.6), (x0, 1.6)] {
            m.beam(f.p(x, 0.0, z), f.p(x, 2.3, z), 0.12, wood);
        }
        for z in [-1.6f32, 1.6] {
            m.beam(f.p(x0 - 0.2, 2.3, z), f.p(x0 + 2.6, 2.3, z), 0.1, wood);
        }
        let mk = m.mark();
        m.blob(f.at(x0 + 1.2, 2.5, 0.0), Vec3::new(1.6, 0.28, 2.0), 2, 8, rgb([0.38, 0.58, 0.26]));
        m.blob(f.at(x0 + 0.8, 2.62, 0.6), Vec3::new(0.9, 0.2, 0.9), 2, 6, rgb([0.46, 0.64, 0.30]));
        for k in 0..4 {
            let a = k as f32 * 1.7;
            m.blob(f.at(x0 + 1.2 + a.cos() * 1.1, 2.18, a.sin() * 1.3), Vec3::new(0.1, 0.18, 0.1), 1, 4, rgb([0.42, 0.26, 0.46]));
        }
        m.sway_since(mk, |_| 0.12);
        // a table under the vine
        m.cube(f.at(x0 + 1.2, 0.72, 0.0), Vec3::new(0.5, 0.04, 0.8), rgb(WOOD));
        m.cube(f.at(x0 + 1.2, 0.36, 0.0), Vec3::new(0.08, 0.36, 0.08), rgb(WOOD_D));
    }
}

/// Small stone chapel: nave along local Z, the door (-Z) under a rose window, and on the
/// front gable a pierced bell-cote (preslica) with its bell and a cross
fn chapel(m: &mut MeshBuilder, f: &Frame) {
    let wall = shade(LIMESTONE, 1.0);
    let roof = shade(TERRACOTTA, 0.95);
    let (hx, hz, h) = (2.0, 3.2, 3.4);
    let rh = 1.5;
    plinth(m, f, hx, hz);
    m.cube(f.at(0.0, h * 0.5, 0.0), Vec3::new(hx, h * 0.5, hz), rgb(wall));
    let rf = sub_frame(f, Vec3::ZERO, FRAC_PI_2);
    gable(m, &rf, hz, hx, h, h + rh, 0.3, roof, wall);
    // bell-cote standing on the front gable
    let z = -hz - 0.02;
    let (b0, b1) = (h + rh - 0.4, h + rh + 1.5);
    m.cube(f.at(0.0, (b0 + b1) * 0.5, z + 0.15), Vec3::new(0.7, (b1 - b0) * 0.5, 0.16), rgb(wall));
    m.cube(f.at(0.0, b1 - 0.75, z - 0.02), Vec3::new(0.34, 0.42, 0.03), rgb([0.16, 0.16, 0.2]));
    m.cube(f.at(0.0, b1 - 0.75, z + 0.32), Vec3::new(0.34, 0.42, 0.03), rgb([0.16, 0.16, 0.2]));
    m.frustum(f.at(0.0, b1 - 0.75, z + 0.15), 0.12, 0.24, 0.24, 8, rgb([0.78, 0.60, 0.30]), rgb([0.6, 0.45, 0.2]));
    m.frustum(f.at(0.0, b1 + 0.18, z + 0.15), 0.85, 0.0, 0.2, 4, rgb(roof), rgb(roof));
    m.beam(f.p(0.0, b1 + 0.35, z + 0.15), f.p(0.0, b1 + 1.05, z + 0.15), 0.07, rgb(DARK));
    m.beam(f.p(-0.22, b1 + 0.82, z + 0.15), f.p(0.22, b1 + 0.82, z + 0.15), 0.07, rgb(DARK));
    // door, rose window, slit windows down the sides
    m.cube(f.at(0.0, 1.1, -hz - 0.04), Vec3::new(0.55, 1.1, 0.05), rgb([0.42, 0.28, 0.20]));
    m.cube(f.at(0.0, 2.28, -hz - 0.06), Vec3::new(0.72, 0.1, 0.07), rgb(shade(wall, 1.08)));
    let n = f.base.transform_vector3(Vec3::NEG_Z);
    m.disc(f.p(0.0, h + 0.45, -hz - 0.05), n, 0.42, 10, rgb(shade(wall, 0.9)));
    m.disc(f.p(0.0, h + 0.45, -hz - 0.08), n, 0.3, 10, rgb([0.46, 0.56, 0.78]));
    for sx in [-1.0f32, 1.0] {
        for zz in [-1.4f32, 1.4] {
            window(m, f, Vec3::new(sx * hx, 2.1, zz), Vec3::new(sx, 0.0, 0.0), 0.3, 1.0, shade(wall, 1.08), [0.40, 0.48, 0.66], None);
        }
    }
    // stone steps up to the door
    for k in 0..2 {
        m.cube(f.at(0.0, 0.05 + k as f32 * 0.12, -hz - 0.6 + k as f32 * 0.25), Vec3::new(0.9, 0.08, 0.35), rgb(STONE));
    }
}

/// Sailboat on the sea: a white hull with a coloured stripe, a little cabin, a tall mast;
/// under sail (heeling a little) or at anchor with the sail furled (variant % 3 == 0)
fn sailboat(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let trims = [[0.18, 0.34, 0.62], [0.85, 0.30, 0.28], [0.22, 0.52, 0.56], [0.92, 0.72, 0.28], [0.20, 0.22, 0.30], [0.55, 0.40, 0.70]];
    let trim = trims[p.variant as usize % 6];
    let sailing = p.variant % 3 != 0;
    let heel = if sailing { 0.12 } else { 0.0 };
    let g = Frame { base: f.base * Mat4::from_rotation_z(heel), pos: f.pos, s: f.s, seed: f.seed };
    let f = &g;
    let rings: Vec<Vec<Vec3>> = [(-3.4f32, 0.15f32, 0.35f32), (-2.4, 0.95, 0.12), (-0.4, 1.3, 0.0), (1.8, 1.2, 0.04), (3.2, 0.9, 0.18)]
        .iter()
        .map(|&(z, w, lift)| [(-w, 0.75), (-w * 0.92, 0.25), (-w * 0.45, -0.35), (w * 0.45, -0.35), (w * 0.92, 0.25), (w, 0.75)].iter().map(|&(x, y)| f.p(x, y + lift - 0.25, z)).collect())
        .collect();
    m.loft(&rings, |_, k| rgb(if k == 0 || k == 4 { trim } else { WHITE }), Some(rgb(WHITE)), Some(rgb(WHITE)));
    m.cube(f.at(0.0, 0.48, 0.0), Vec3::new(1.15, 0.04, 2.8), rgb([0.80, 0.66, 0.48]));
    m.cube(f.at(0.0, 0.8, 0.3), Vec3::new(0.7, 0.3, 1.0), rgb(WHITE));
    for sx in [-1.0f32, 1.0] {
        m.cube(f.at(sx * 0.71, 0.85, 0.3), Vec3::new(0.02, 0.1, 0.6), rgb([0.3, 0.38, 0.48]));
    }
    let mast = 9.0;
    m.beam(f.p(0.0, 0.5, -0.6), f.p(0.0, mast, -0.6), 0.12, rgb([0.86, 0.86, 0.88]));
    m.beam(f.p(0.0, 1.6, -0.6), f.p(0.0, 1.6, 2.6), 0.1, rgb([0.7, 0.7, 0.74]));
    if sailing {
        let mk = m.mark();
        // mainsail with a gentle belly, and the jib
        m.tri(f.p(0.0, mast - 0.3, -0.5), f.p(0.0, 1.7, -0.5), f.p(0.25, 1.75, 1.0), rgb(WHITE));
        m.tri(f.p(0.0, mast - 0.3, -0.5), f.p(0.25, 1.75, 1.0), f.p(0.0, 1.7, 2.55), rgb(shade(WHITE, 0.94)));
        m.tri(f.p(0.0, mast - 1.2, -0.7), f.p(0.0, 0.9, -0.7), f.p(0.15, 0.9, -3.2), rgb(shade(WHITE, 0.97)));
        m.sway_since(mk, |_| 0.12);
        // a white wake behind the boat
        m.tri(f.p(0.0, 0.1, 3.1), f.p(-1.4, 0.1, 9.0), f.p(1.4, 0.1, 9.0), rgb([0.92, 0.96, 0.98]));
    } else {
        m.cube(f.at(0.0, 1.78, 1.0), Vec3::new(0.14, 0.14, 1.5), rgb(trim));
    }
}

/// Lavender in bloom: rows of round grey-green clumps under purple flower spikes
fn lavender(m: &mut MeshBuilder, f: &Frame, _p: &Prop) {
    let purples = [[0.62, 0.48, 0.84], [0.56, 0.42, 0.78], [0.70, 0.56, 0.88]];
    let mk = m.mark();
    for r in 0..3 {
        for k in 0..4 {
            let (rf, kf) = (r as f32, k as f32);
            let x = -2.4 + kf * 1.6 + (f.r(rf * 4.0 + kf) - 0.5) * 0.3;
            let z = -1.2 + rf * 1.2;
            let s = 0.85 + 0.3 * f.r(rf * 7.0 + kf + 3.0);
            m.blob(f.at(x, 0.22 * s, z), Vec3::new(0.55 * s, 0.32 * s, 0.5 * s), 2, 6, rgb([0.48, 0.56, 0.44]));
            m.blob(f.at(x, 0.55 * s, z), Vec3::new(0.48 * s, 0.24 * s, 0.44 * s), 2, 6, rgb(purples[(r + k) % 3]));
        }
    }
    m.sway_since(mk, |_| 0.2);
}

// ------------------------------------------------------------------ Snowy Birch Forest

/// Warm white of fairy lights and candle flames (vertex colours top out at 1)
const FAIRY: [f32; 3] = [1.0, 0.93, 0.62];
const BAUBLE_RED: [f32; 3] = [0.76, 0.10, 0.14];
const GOLD: [f32; 3] = [0.96, 0.76, 0.30];
const SPRUCE_GREEN: [f32; 3] = [0.14, 0.32, 0.24];

/// A leaning trunk from local `base` rising `h` metres toward `top_off` (horizontal offset of
/// its top). Returns (axis start, unit axis, length).
fn lean_axis(base: Vec3, h: f32, top_off: Vec3) -> (Vec3, Vec3, f32) {
    let d = Vec3::Y * h + top_off;
    let len = d.length();
    (base, d / len, len)
}

/// One white birch trunk with its dark lenticel marks (flat quads just proud of the bark).
/// The tube has no end caps: its foot is buried in the drift and its tip inside the crown
/// (there are thousands of these, so every hidden triangle counts).
fn birch_trunk(m: &mut MeshBuilder, f: &Frame, base: Vec3, axis: Vec3, len: f32, r0: f32, r1: f32, bark: [f32; 3], seed: f32, marks: usize) {
    const SEGS: usize = 5;
    let rot = Quat::from_rotation_arc(Vec3::Y, axis);
    let bark_c = rgb(bark);
    let ring = |k: usize, r: f32, y: f32| {
        let a = k as f32 / SEGS as f32 * TAU;
        f.p_v(base + rot * Vec3::new(a.cos() * r, y, a.sin() * r))
    };
    for k in 0..SEGS {
        let j = (k + 1) % SEGS;
        m.quad(ring(j, r0, 0.0), ring(k, r0, 0.0), ring(k, r1, len), ring(j, r1, len), bark_c);
    }
    for k in 0..marks {
        let t = 0.06 + 0.74 * (k as f32 + h01(seed, k as f32 + 0.5) * 0.6) / marks as f32;
        let a = h01(seed, k as f32 * 3.7) * TAU;
        let c = base + axis * (len * t);
        let r = r0 + (r1 - r0) * t + 0.012;
        let out = Vec3::new(a.cos(), 0.0, a.sin());
        let tan = axis.cross(out).normalize_or_zero();
        let w = (0.05 + 0.08 * h01(seed, k as f32 * 1.9)) * (1.0 - t * 0.5);
        let hh = 0.02 + 0.025 * h01(seed, k as f32 * 2.3);
        let o = c + out * r;
        // lean the mark round the trunk a little so it reads from the side as well
        let col = rgb(shade(DARK, 0.85 + 0.3 * h01(seed, k as f32)));
        m.quad(f.p_v(o - tan * w - axis * hh), f.p_v(o + tan * w - axis * hh), f.p_v(o + tan * w + axis * hh), f.p_v(o - tan * w + axis * hh), col);
    }
}

/// Lumpy ellipsoid for birch twig masses, coloured per facet by its slope: snow lying on the
/// upward faces, the lilac-grey twig haze on the sides and a darker underside
fn twig_mass(m: &mut MeshBuilder, f: &Frame, c: Vec3, r: Vec3, twig: [f32; 3], seed: f32) {
    const RINGS: usize = 4;
    const SEGS: usize = 5;
    let spin = h01(seed, 1.0) * TAU;
    let mut pts = [[Vec3::ZERO; SEGS]; RINGS + 1];
    for (ri, row) in pts.iter_mut().enumerate() {
        let phi = ri as f32 / RINGS as f32 * PI;
        for (si, p) in row.iter_mut().enumerate() {
            let th = spin + (si as f32 + 0.5 * (ri % 2) as f32) / SEGS as f32 * TAU;
            // break up the outline a little (poles stay put so the mass closes)
            let j = if ri == 0 || ri == RINGS { 1.0 } else { 0.86 + 0.26 * h01(seed, (ri * SEGS + si) as f32 * 1.7) };
            *p = c + Vec3::new(phi.sin() * th.cos() * r.x * j, phi.cos() * r.y, phi.sin() * th.sin() * r.z * j);
        }
    }
    let snow = mix(SNOW, twig, 0.07);
    let under = shade(twig, 0.8);
    let mut face = |a: Vec3, b: Vec3, d: Vec3| {
        let n = (b - a).cross(d - a).normalize_or_zero();
        let col = if n.y > 0.2 {
            snow
        } else if n.y > 0.02 {
            mix(twig, snow, 0.4)
        } else if n.y < -0.35 {
            under
        } else {
            twig
        };
        m.tri(f.p_v(a), f.p_v(b), f.p_v(d), rgb(col));
    };
    for ri in 0..RINGS {
        for si in 0..SEGS {
            let t = (si + 1) % SEGS;
            let (a, b, cc, d) = (pts[ri][si], pts[ri][t], pts[ri + 1][t], pts[ri + 1][si]);
            if ri != 0 {
                face(a, b, d);
            }
            if ri != RINGS - 1 {
                face(b, cc, d);
            }
        }
    }
}

/// Bare birch crown: a narrow oval of twig masses (a lilac-grey haze with snow on top)
/// overlapping up the top of the trunk, staggered either side of it, plus a few bare branches
/// reaching out below them
fn birch_crown(m: &mut MeshBuilder, f: &Frame, base: Vec3, axis: Vec3, len: f32, twig: [f32; 3], bark: [f32; 3], seed: f32, masses: usize, girth: f32) {
    let spin = h01(seed, 21.0) * TAU;
    let branch_c = rgb(shade(bark, 0.62));
    // bare lower branches: thin three-sided spikes angled up and out
    for k in 0..2 {
        let ht = 0.42 + 0.12 * k as f32 + 0.04 * h01(seed, k as f32 * 2.9);
        let a = spin + 1.1 + k as f32 * 2.2;
        let out = Vec3::new(a.cos(), 0.0, a.sin());
        let from = base + axis * (len * ht);
        let to = from + (out * 1.0 + Vec3::Y * 0.9).normalize() * (1.4 + 0.8 * h01(seed, k as f32 * 7.1)) * girth;
        let d = (to - from).normalize_or_zero();
        let s1 = d.cross(Vec3::Y).normalize_or(Vec3::X);
        let s2 = d.cross(s1).normalize_or_zero();
        let r = 0.05 * girth;
        let ring = [from + s1 * r, from + (s2 * 0.87 - s1 * 0.5) * r, from + (-s2 * 0.87 - s1 * 0.5) * r];
        for i in 0..3 {
            m.tri(f.p_v(ring[i]), f.p_v(ring[(i + 1) % 3]), f.p_v(to), branch_c);
        }
    }
    for k in 0..masses {
        let t = if masses > 1 { k as f32 / (masses - 1) as f32 } else { 1.0 };
        let ht = 0.6 + 0.32 * t + 0.03 * (h01(seed, k as f32 * 2.9) - 0.5);
        let a = spin + k as f32 * 2.6;
        let out = Vec3::new(a.cos(), 0.0, a.sin());
        let c = base + axis * (len * ht) + out * (0.45 - 0.25 * t) * girth;
        let rx = (1.35 - 0.45 * t) * girth * (0.88 + 0.24 * h01(seed, k as f32 * 3.1));
        let ry = (2.0 - 0.35 * t) * girth;
        let col = shade(twig, 0.92 + 0.16 * h01(seed, k as f32 * 4.4));
        twig_mass(m, f, c, Vec3::new(rx, ry, rx * (0.85 + 0.2 * h01(seed, k as f32 * 5.7))), col, seed + k as f32 * 13.0);
    }
}

/// Tall winter birch (~17 m at scale 1), see `PropKind::WinterBirch`
fn winter_birch(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = shade(style.trunk, 0.97 + 0.05 * f.r(1.0));
    let twig = style.leaves[0];
    let h = 13.5 + 3.0 * f.r(3.0);
    let a = f.r(4.0) * TAU;
    let lean = Vec3::new(a.cos(), 0.0, a.sin()) * (0.3 + 0.6 * f.r(5.0)) * if p.variant % 2 == 0 { 1.0 } else { -1.0 };
    let twin = p.variant % 4 == 2;
    let (b0, ax0, l0) = lean_axis(Vec3::new(if twin { -0.25 } else { 0.0 }, -0.4, 0.0), h, lean);
    birch_trunk(m, f, b0, ax0, l0, 0.23, 0.06, bark, f.seed, 6);
    let mk = m.mark();
    birch_crown(m, f, b0, ax0, l0, twig, bark, f.seed, 3, 1.0);
    if twin {
        // a second, slimmer stem from the same stool, leaning the other way
        let (b1, ax1, l1) = lean_axis(Vec3::new(0.25, -0.4, 0.1), h * 0.84, -lean * 1.4 + Vec3::new(0.0, 0.0, 0.5));
        birch_trunk(m, f, b1, ax1, l1, 0.18, 0.05, bark, f.seed + 3.3, 4);
        birch_crown(m, f, b1, ax1, l1, twig, bark, f.seed + 3.3, 2, 0.85);
    }
    sway_up(m, mk, f.pos.y, h * 0.5 * f.s, h * 0.6 * f.s, 0.35);
    if p.variant % 4 == 3 {
        // a red ribbon tied round the trunk at eye height, the bow toward the road (-Z)
        let y = 1.75;
        let c = b0 + ax0 * ((y - b0.y) / ax0.y);
        let r = 0.23 + (0.06 - 0.23) * ((y - b0.y) / l0) + 0.02;
        let red = rgb(BAUBLE_RED);
        m.cylinder(f.at(c.x, y, c.z), r, 0.06, 6, red, red);
        let front = Vec3::new(c.x, y, c.z - r - 0.03);
        for sx in [-1.0f32, 1.0] {
            m.blob(f.atr(front.x + sx * 0.11, front.y + 0.02, front.z, Quat::from_rotation_z(sx * 0.35)), Vec3::new(0.11, 0.07, 0.035), 2, 5, red);
            m.plank(f.p(front.x + sx * 0.02, y - 0.02, front.z), f.p(front.x + sx * 0.09, y - 0.32, front.z - 0.02), 0.06, 0.012, f.base.transform_vector3(Vec3::NEG_Z), rgb(shade(BAUBLE_RED, 0.9)));
        }
        m.blob(f.at(front.x, front.y, front.z - 0.01), Vec3::new(0.045, 0.045, 0.035), 2, 5, rgb(shade(BAUBLE_RED, 0.8)));
    }
}

/// Small bulb of warm light (fairy lights, lantern flames)
fn bulb(m: &mut MeshBuilder, f: &Frame, p: Vec3, r: f32, col: [f32; 3]) {
    m.blob(f.at(p.x, p.y, p.z), Vec3::splat(r), 2, 4, rgb(col));
}

/// Five-pointed star standing upright in local XY at `c` (faces -Z and +Z)
fn star(m: &mut MeshBuilder, f: &Frame, c: Vec3, r: f32, col: [f32; 3]) {
    let pt = |k: usize| {
        let a = FRAC_PI_2 + k as f32 * PI / 5.0;
        let rr = if k % 2 == 0 { r } else { r * 0.45 };
        Vec3::new(c.x + a.cos() * rr, c.y + a.sin() * rr, c.z)
    };
    let front = Vec3::new(c.x, c.y, c.z - 0.04);
    let back = Vec3::new(c.x, c.y, c.z + 0.04);
    for k in 0..10 {
        let (a, b) = (pt(k), pt((k + 1) % 10));
        m.tri(f.p_v(front), f.p_v(b), f.p_v(a), rgb(col));
        m.tri(f.p_v(back), f.p_v(a), f.p_v(b), rgb(shade(col, 0.85)));
    }
}

/// A wrapped present: a box with a ribbon cross and a little bow on top
fn present(m: &mut MeshBuilder, f: &Frame, c: Vec3, half: Vec3, yaw: f32, paper: [f32; 3], ribbon: [f32; 3]) {
    let r = Quat::from_rotation_y(yaw);
    m.cube(f.atr(c.x, c.y + half.y, c.z, r), half, rgb(paper));
    m.cube(f.atr(c.x, c.y + half.y, c.z, r), Vec3::new(half.x + 0.01, half.y + 0.01, 0.025), rgb(ribbon));
    m.cube(f.atr(c.x, c.y + half.y, c.z, r), Vec3::new(0.025, half.y + 0.01, half.z + 0.01), rgb(ribbon));
    m.blob(f.at(c.x, c.y + half.y * 2.0 + 0.03, c.z), Vec3::new(0.07, 0.04, 0.07), 2, 5, rgb(ribbon));
}

/// Decorated young spruce (~4.5 m at scale 1), see `PropKind::ChristmasTree`
/// Christmas tree tiers: (centre height, base radius, half height) of each cone
const TREE_TIERS: [(f32, f32, f32); 5] = [(0.95, 1.35, 0.75), (1.8, 1.1, 0.7), (2.6, 0.84, 0.62), (3.3, 0.58, 0.55), (3.9, 0.34, 0.45)];
/// Height of the star on top of a Christmas tree (local, scale 1)
const TREE_STAR_Y: f32 = 4.55;
/// The coloured string of fairy lights: red, gold, blue, warm white, green
const LIGHTS_MULTI: [[f32; 3]; 5] = [[1.0, 0.14, 0.1], [1.0, 0.62, 0.1], [0.16, 0.36, 1.0], [1.0, 0.9, 0.55], [0.2, 0.95, 0.28]];

/// Fairy lights of a Christmas tree in its local frame, (position, colour): a string
/// spiralling five times round the tree just proud of the needles, warm white with a few gold
/// bulbs, or (variant bit 1) the coloured string
fn tree_lights(f: &Frame, variant: u8) -> Vec<(Vec3, [f32; 3])> {
    let spin = f.r(6.0) * TAU;
    // cone radius at height y (outer skin of the tiers)
    let skin = |y: f32| -> f32 {
        let mut best = 0.0f32;
        for &(ty, r, hh) in &TREE_TIERS {
            let t = (y - (ty - hh)) / (2.0 * hh);
            if (0.0..=1.0).contains(&t) {
                best = best.max(r * (1.0 - t));
            }
        }
        best
    };
    let multi = variant & 2 != 0;
    let n = 48;
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let t = (k as f32 + 0.5) / n as f32;
        let y = 4.15 - t * 3.7;
        let a = spin + 0.7 + t * 5.0 * TAU;
        let r = skin(y) * 0.95 + 0.05;
        if r < 0.1 {
            continue;
        }
        let col = if multi {
            LIGHTS_MULTI[k % LIGHTS_MULTI.len()]
        } else if k % 6 == 3 {
            GOLD
        } else {
            FAIRY
        };
        out.push((Vec3::new(a.cos() * r, y, a.sin() * r), col));
    }
    out
}

/// World positions and colours of every fairy light on a Christmas tree prop (the night
/// glow draws one at each bulb: night.rs)
pub fn christmas_lights(p: &Prop) -> Vec<(Vec3, [f32; 3])> {
    let f = prop_frame(p);
    tree_lights(&f, p.variant).into_iter().map(|(q, c)| (f.p_v(q), c)).collect()
}

/// World position of the star on top of a Christmas tree prop
pub fn christmas_star(p: &Prop) -> Vec3 {
    prop_frame(p).p(0.0, TREE_STAR_Y, 0.0)
}

fn christmas_tree(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let trunk = rgb(shade([0.46, 0.32, 0.24], 0.9));
    m.frustum(f.at(0.0, 0.25, 0.0), 0.14, 0.11, 0.35, 5, trunk, trunk);
    let green = shade(style.leaves[1], 0.95 + 0.1 * f.r(2.0));
    let tiers = TREE_TIERS;
    let spin = f.r(6.0) * TAU;
    let mk = m.mark();
    for (i, &(y, r, hh)) in tiers.iter().enumerate() {
        let col = shade(green, 0.9 + i as f32 * 0.05);
        m.frustum(f.atr(0.0, y, 0.0, Quat::from_rotation_y(spin + i as f32 * 0.6)), r, 0.0, hh, 7, rgb(col), rgb(shade(col, 0.6)));
        // a light dusting of snow on each tier (the decorations still show)
        m.frustum(f.atr(0.0, y + hh * 0.55, 0.0, Quat::from_rotation_y(spin + i as f32 * 0.6 + 0.3)), r * 0.42, 0.0, hh * 0.42, 7, rgb(SNOW), rgb(SNOW));
    }
    sway_up(m, mk, f.pos.y, 1.0 * f.s, 3.5 * f.s, 0.12);
    // the string of fairy lights (static, so the night glows stay on their bulbs)
    for (q, col) in tree_lights(f, p.variant) {
        bulb(m, f, q, 0.06, col);
    }
    // red and gold baubles hanging from the tier rims
    for k in 0..12 {
        let t = (k as f32 + 0.5) / 12.0;
        let (ty, r, hh) = tiers[(t * 3.99) as usize];
        let y = ty - hh + 0.12 + 0.1 * f.r(k as f32 + 30.0);
        let a = spin + k as f32 * 2.399 + 0.4;
        let rr = r * 0.88;
        let col = if k % 3 == 1 { GOLD } else { BAUBLE_RED };
        m.blob(f.at(a.cos() * rr, y - 0.08, a.sin() * rr), Vec3::splat(0.1 + 0.03 * f.r(k as f32)), 2, 6, rgb(col));
    }
    star(m, f, Vec3::new(0.0, TREE_STAR_Y, 0.0), 0.3, GOLD);
    if p.variant % 2 == 1 {
        // presents at its foot, toward the road
        let papers = [[0.80, 0.16, 0.18], [0.96, 0.93, 0.84], [0.22, 0.46, 0.34], [0.86, 0.70, 0.30]];
        let ribbons = [GOLD, BAUBLE_RED, GOLD, [0.96, 0.93, 0.84]];
        let spots = [(-0.55f32, -0.95f32, 0.22f32), (0.35, -1.05, 0.17), (0.95, -0.55, 0.2), (-1.0, -0.25, 0.15)];
        for (k, &(x, z, s)) in spots.iter().enumerate() {
            let pi = (k + (f.seed * 3.0) as usize) % 4;
            present(m, f, Vec3::new(x, 0.0, z), Vec3::new(s * 1.2, s, s), f.r(k as f32 + 40.0) * 0.8, papers[pi], ribbons[pi]);
        }
    }
}

/// Lantern on a little wooden post, see `PropKind::Lantern`
fn lantern(m: &mut MeshBuilder, f: &Frame, _p: &Prop) {
    let wood = rgb(shade(WOOD_D, 0.95));
    m.cube(f.at(0.0, 0.7, 0.0), Vec3::new(0.06, 0.7, 0.06), wood);
    // the arm reaching toward the road, the lantern hanging from it
    m.cube(f.at(0.0, 1.38, -0.2), Vec3::new(0.035, 0.035, 0.24), wood);
    m.cube(f.at(0.0, 1.43, 0.0), Vec3::new(0.08, 0.03, 0.08), rgb(SNOW));
    let iron = rgb([0.16, 0.15, 0.17]);
    let (lx, lz) = (0.0, -0.38);
    m.beam(f.p(lx, 1.36, lz), f.p(lx, 1.27, lz), 0.015, iron);
    m.cube(f.at(lx, 1.06, lz), Vec3::new(0.1, 0.012, 0.1), iron);
    m.cube(f.at(lx, 1.13, lz), Vec3::new(0.075, 0.07, 0.075), rgb(FAIRY));
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        m.cube(f.at(lx + sx * 0.085, 1.13, lz + sz * 0.085), Vec3::new(0.012, 0.075, 0.012), iron);
    }
    m.frustum(f.atr(lx, 1.25, lz, Quat::from_rotation_y(PI * 0.25)), 0.13, 0.02, 0.05, 4, iron, iron);
    m.frustum(f.atr(lx, 1.29, lz, Quat::from_rotation_y(PI * 0.25)), 0.08, 0.0, 0.03, 4, rgb(SNOW), rgb(SNOW));
    // a sprig of spruce and a red bow on the post
    let mk = m.mark();
    for (x, y, rx) in [(-0.09f32, 1.02f32, 0.14f32), (0.07, 0.96, 0.12)] {
        m.blob(f.at(x, y, -0.07), Vec3::new(rx, 0.06, 0.07), 2, 5, rgb(SPRUCE_GREEN));
    }
    m.sway_since(mk, |_| 0.1);
    let red = rgb(BAUBLE_RED);
    for sx in [-1.0f32, 1.0] {
        m.blob(f.atr(sx * 0.06, 1.04, -0.1, Quat::from_rotation_z(sx * 0.3)), Vec3::new(0.06, 0.04, 0.02), 2, 5, red);
        m.plank(f.p(sx * 0.01, 1.02, -0.1), f.p(sx * 0.05, 0.86, -0.11), 0.035, 0.01, f.base.transform_vector3(Vec3::NEG_Z), red);
    }
}

/// Red wooden sleigh, see `PropKind::Sleigh`
fn sleigh(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let red = [0.70, 0.14, 0.14];
    let iron = rgb([0.22, 0.21, 0.24]);
    for sz in [-0.45f32, 0.45] {
        // runners with a curl at the front (+X)
        m.beam(f.p(-1.1, 0.05, sz), f.p(0.9, 0.05, sz), 0.06, iron);
        m.beam(f.p(0.9, 0.05, sz), f.p(1.25, 0.3, sz), 0.06, iron);
        m.beam(f.p(1.25, 0.3, sz), f.p(1.15, 0.55, sz), 0.06, iron);
        for x in [-0.8f32, 0.0, 0.7] {
            m.beam(f.p(x, 0.05, sz), f.p(x, 0.32, sz), 0.05, iron);
        }
    }
    m.cube(f.at(-0.1, 0.45, 0.0), Vec3::new(0.95, 0.14, 0.52), rgb(red));
    // sides, a high curved back and the dashboard
    m.cube(f.at(-0.1, 0.72, 0.5), Vec3::new(0.95, 0.16, 0.03), rgb(red));
    m.cube(f.at(-0.1, 0.72, -0.5), Vec3::new(0.95, 0.16, 0.03), rgb(red));
    m.box_tapered(f.at(-1.0, 0.85, 0.0), Vec3::new(0.07, 0.3, 0.52), 0.85, rgb(shade(red, 0.9)));
    m.box_tapered(f.at(0.82, 0.68, 0.0), Vec3::new(0.05, 0.15, 0.52), 0.8, rgb(shade(red, 0.9)));
    for sz in [-0.53f32, 0.53] {
        m.cube(f.at(-0.1, 0.89, sz), Vec3::new(0.97, 0.025, 0.035), rgb(GOLD));
    }
    // seat with a cream blanket
    m.cube(f.at(-0.25, 0.68, 0.0), Vec3::new(0.3, 0.1, 0.46), rgb(shade(red, 0.75)));
    m.cube(f.at(-0.25, 0.8, 0.0), Vec3::new(0.32, 0.03, 0.47), rgb(CREAM));
    if p.variant % 2 == 1 {
        let papers = [[0.96, 0.93, 0.84], [0.22, 0.46, 0.34], [0.86, 0.70, 0.30], [0.80, 0.16, 0.18]];
        let ribbons = [BAUBLE_RED, GOLD, BAUBLE_RED, GOLD];
        let spots = [(-0.75f32, 0.6f32, -0.2f32, 0.17f32), (-0.7, 0.6, 0.22, 0.14), (-0.75, 0.94, 0.0, 0.12), (0.35, 0.6, 0.1, 0.15)];
        for (k, &(x, y, z, s)) in spots.iter().enumerate() {
            present(m, f, Vec3::new(x, y, z), Vec3::new(s, s, s * 1.15), f.r(k as f32 + 50.0) * 0.6, papers[k], ribbons[k]);
        }
    }
    // snow settled on the back and the runners' curls
    m.blob(f.at(-1.0, 1.17, 0.0), Vec3::new(0.1, 0.05, 0.5), 2, 5, rgb(SNOW));
}

/// Festive trims on a log cabin in the birch forest: a wreath on the door and a string of
/// warm lights along the front eave
fn cabin_festive(m: &mut MeshBuilder, f: &Frame, hx: f32, hz: f32, h: f32) {
    // wreath: a ring of spruce sprigs with a red bow at the bottom
    let (wy, wz, wr) = (1.45, -hz - 0.25, 0.26);
    for k in 0..9 {
        let a = k as f32 / 9.0 * TAU;
        m.blob(f.at(a.cos() * wr, wy + a.sin() * wr, wz), Vec3::new(0.1, 0.1, 0.06), 2, 4, rgb(shade(SPRUCE_GREEN, 0.9 + 0.2 * (k % 2) as f32)));
    }
    for k in 0..3 {
        let a = k as f32 / 3.0 * TAU + 0.5;
        m.blob(f.at(a.cos() * wr, wy + a.sin() * wr, wz - 0.05), Vec3::splat(0.04), 2, 4, rgb(BAUBLE_RED));
    }
    for sx in [-1.0f32, 1.0] {
        m.blob(f.atr(sx * 0.07, wy - wr, wz - 0.06, Quat::from_rotation_z(sx * 0.3)), Vec3::new(0.08, 0.05, 0.025), 2, 5, rgb(BAUBLE_RED));
    }
    // fairy lights sagging between the rafters along the front eave
    let (x0, x1) = (-hx - 0.4, hx + 0.4);
    let (ey, ez) = (h - 0.32, -hz - 0.42);
    let spans = 5;
    let wire = rgb([0.12, 0.14, 0.12]);
    for s in 0..spans {
        let xa = x0 + (x1 - x0) * s as f32 / spans as f32;
        let xb = x0 + (x1 - x0) * (s + 1) as f32 / spans as f32;
        let mid = Vec3::new((xa + xb) * 0.5, ey - 0.16, ez);
        m.beam(f.p(xa, ey, ez), f.p_v(mid), 0.015, wire);
        m.beam(f.p_v(mid), f.p(xb, ey, ez), 0.015, wire);
        for k in 0..3 {
            let t = (k as f32 + 0.5) / 3.0;
            let x = xa + (xb - xa) * t;
            let sag = 0.16 * (1.0 - (2.0 * t - 1.0).powi(2));
            bulb(m, f, Vec3::new(x, ey - sag - 0.05, ez), 0.05, if (s + k) % 4 == 0 { GOLD } else { FAIRY });
        }
    }
}
