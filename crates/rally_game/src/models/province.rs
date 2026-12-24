//! Scenery of the two Philippine biomes (child module of `props`), plus the arching leaf that
//! the palms and banana plants everywhere are made of.
use super::*;

/// A leaf that arches out from a stem: a strip along a curved midrib, folded into a roof
/// shape, narrowing to a tip.
pub(super) struct Leaf {
    pub len: f32,
    /// half width at the widest point
    pub width: f32,
    /// how steeply it starts (0 level, 1 = 45 degrees up)
    pub rise: f32,
    /// how far the tip sinks below that line (in leaf lengths)
    pub droop: f32,
    /// how far the edges hang below the midrib (0 flat .. 1)
    pub fold: f32,
    pub segs: usize,
    /// feathered edge (palm fronds) instead of a smooth one (banana)
    pub feather: bool,
}

/// `yaw` points the leaf away from the stem; `col` at the root, `tip` at the end
pub(super) fn arch_leaf(m: &mut MeshBuilder, f: &Frame, root: Vec3, yaw: f32, l: &Leaf, col: [f32; 3], tip: [f32; 3]) {
    let d = Vec3::new(yaw.cos(), 0.0, yaw.sin());
    let side = Vec3::new(-yaw.sin(), 0.0, yaw.cos());
    let rib = |t: f32| {
        // the outer part bends down and so reaches less far out
        let out = t - l.droop * 0.32 * t * t;
        root + (d * out + Vec3::Y * (l.rise * t - l.droop * t * t)) * l.len
    };
    let half = |t: f32| l.width * (0.25 + t * 5.0).min(1.0) * (1.0 - t.powi(3)).max(0.0);
    let edge = |t: f32, w: f32, s: f32| rib(t) + side * (s * w) - Vec3::Y * (w * l.fold);
    let n = l.segs;
    for k in 0..n {
        let (t0, t1) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
        for s in [-1.0f32, 1.0] {
            // feathered: every segment starts narrow and flares outwards towards the tip
            let (w0, w1) = if l.feather { (half(t0) * 0.55, half((t0 + t1) * 0.5) * 1.12) } else { (half(t0), half(t1)) };
            let sweep = if l.feather { 0.10 } else { 0.0 };
            let (a, b) = (rib(t0), rib(t1));
            let (ea, eb) = (edge(t0, w0, s), edge((t1 + sweep).min(1.0 + sweep * 0.5), w1, s));
            // lit from above on both faces, so the undersides never go black
            let c = mix(col, tip, (t0 + t1) * 0.5);
            let c = rgb(shade(c, if s > 0.0 { 1.07 } else { 0.92 }));
            for tri in [[a, ea, eb], [a, eb, b]] {
                let mut nn = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
                if nn.length_squared() < 1e-9 {
                    continue;
                }
                if nn.y < 0.0 {
                    nn = -nn;
                }
                let nn = (f.base.transform_vector3(nn).normalize_or_zero() + Vec3::Y * 0.7).normalize();
                m.tri_n(f.p_v(tri[0]), f.p_v(tri[1]), f.p_v(tri[2]), nn, c);
            }
        }
    }
}

/// A round stem along `pts` (radius at each point), `sides` faces, banded colours
pub(super) fn stem(m: &mut MeshBuilder, f: &Frame, pts: &[(Vec3, f32)], sides: usize, col: impl Fn(usize) -> [f32; 3]) {
    let rings: Vec<Vec<Vec3>> = pts
        .iter()
        .map(|(c, r)| (0..sides).map(|i| { let a = i as f32 / sides as f32 * TAU; f.p_v(*c + Vec3::new(a.cos() * r, 0.0, -a.sin() * r)) }).collect())
        .collect();
    m.loft(&rings, |s, _| rgb(col(s)), None, None);
}

/// Centre line of a palm trunk (local): it leaves the ground at a slant and curves upright
fn palm_spine(f: &Frame) -> impl Fn(f32) -> Vec3 {
    let a = f.r(3.0) * TAU;
    let lean = 0.5 + 1.5 * f.r(4.0);
    let h = 5.4 + 1.5 * f.r(5.0);
    move |t: f32| Vec3::new(a.cos(), 0.0, a.sin()) * (lean * (1.6 * t - 0.6 * t * t)) + Vec3::Y * (h * t)
}

/// Coconut palm: slender curved trunk with leaf-scar rings, a full head of drooping fronds
pub(super) fn palm(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let spine = palm_spine(f);
    let bark = style.trunk;
    let rings = 5;
    let pts: Vec<(Vec3, f32)> = (0..=rings).map(|k| { let t = k as f32 / rings as f32; (spine(t), if k == 0 { 0.36 } else { 0.215 - 0.09 * t }) }).collect();
    stem(m, f, &pts, 5, |s| shade(bark, if s % 2 == 0 { 0.94 } else { 1.10 }));
    let top = spine(1.0);
    let leaf = shade(style.leaves[1], 0.92 + 0.16 * f.r(6.0));
    let mk = m.mark();
    let n = 9;
    for k in 0..n {
        let a = k as f32 * 2.399 + f.seed;
        // young fronds stand up in the middle, old ones hang
        let age = k as f32 / (n - 1) as f32;
        let l = Leaf { len: 2.7 + 0.5 * f.r(k as f32 + 9.0), width: 0.50, rise: 0.95 - 1.0 * age, droop: 0.75 + 0.28 * age, fold: 0.55, segs: 4, feather: true };
        let c = shade(leaf, 1.12 - 0.28 * age);
        arch_leaf(m, f, top, a, &l, shade(c, 0.86), mix(c, [0.80, 0.84, 0.36], 0.30));
    }
    if p.variant % 3 == 1 {
        // a dry frond hanging against the trunk
        let l = Leaf { len: 2.1, width: 0.3, rise: -0.7, droop: 0.65, fold: 0.6, segs: 2, feather: true };
        arch_leaf(m, f, top, f.seed + 1.3, &l, [0.66, 0.50, 0.30], [0.74, 0.60, 0.38]);
    }
    let top_y = f.p_v(top).y;
    m.sway_since(mk, move |q| ((q.y - top_y + 2.6) / 3.2).clamp(0.12, 1.0) * 0.55);
    let nut = if p.variant % 2 == 0 { [0.52, 0.62, 0.26] } else { [0.72, 0.50, 0.24] };
    for k in 0..4 {
        let a = k as f32 * 1.7 + f.seed;
        m.blob(f.at(top.x + a.cos() * 0.22, top.y - 0.24, top.z + a.sin() * 0.22), Vec3::new(0.17, 0.2, 0.17), 2, 5, rgb(shade(nut, 0.9 + 0.08 * k as f32)));
    }
}

/// Far stand-in for a palm: the trunk and a star of drooping fronds
pub fn far_palm(far: &mut MeshBuilder, p: &Prop, style: &BiomeStyle) {
    let f = prop_frame(p);
    let spine = palm_spine(&f);
    let (mid, top) = (spine(0.5), spine(1.0));
    let bark = rgb(shade(style.trunk, 0.98));
    far.beam(f.p(0.0, 0.0, 0.0), f.p_v(mid), 0.34 * f.s, bark);
    far.beam(f.p_v(mid), f.p_v(top), 0.26 * f.s, bark);
    let leaf = shade(style.leaves[1], 0.92 + 0.16 * f.r(6.0));
    for k in 0..7 {
        let a = k as f32 / 7.0 * TAU + f.seed;
        let (d, s) = (Vec3::new(a.cos(), 0.0, a.sin()), Vec3::new(-a.sin(), 0.0, a.cos()));
        let drop = if k % 2 == 0 { 0.2 } else { 0.9 };
        let kink = top + d * 1.5 + Vec3::Y * (0.45 - drop * 0.4);
        let tip = top + d * 2.6 - Vec3::Y * (0.6 + drop);
        let c = rgb(shade(leaf, 1.04 - 0.12 * (k % 2) as f32));
        far.tri_n(f.p_v(top), f.p_v(kink - s * 0.45), f.p_v(kink + s * 0.45), Vec3::Y, c);
        far.tri_n(f.p_v(kink - s * 0.45), f.p_v(tip), f.p_v(kink + s * 0.45), (d + Vec3::Y).normalize(), c);
    }
}

/// Banana plant: two or three fleshy stems, big paddle leaves arching out, now and then a
/// bunch of bananas with its purple flower
pub(super) fn banana(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let leaf = mix(style.leaves[1], [0.52, 0.76, 0.26], 0.45);
    let stalks = [(0.0f32, 0.0f32, 1.0f32), (0.55, 0.35, 0.68), (-0.45, 0.5, 0.5)];
    for (si, (x, z, s)) in stalks.iter().take(2 + p.variant as usize % 2).enumerate() {
        let h = 1.75 * s;
        let lean = Vec3::new(*x * 0.35, 0.0, *z * 0.35);
        let (foot, top) = (Vec3::new(*x, 0.0, *z), Vec3::new(*x, h, *z) + lean);
        stem(m, f, &[(foot, 0.2 * s), (foot.lerp(top, 0.5), 0.15 * s), (top, 0.09 * s)], 5, |k| if k == 0 { [0.52, 0.48, 0.28] } else { [0.52, 0.64, 0.30] });
        let mk = m.mark();
        let n = if si == 0 { 7 } else { 5 };
        for k in 0..n {
            let a = k as f32 * 2.399 + f.seed + si as f32;
            let age = k as f32 / (n - 1) as f32;
            let l = Leaf { len: (1.7 + 0.35 * f.r(k as f32 + 3.0)) * s, width: 0.34 * s, rise: 1.5 - 1.1 * age, droop: 0.95 + 0.2 * age, fold: 0.38, segs: 4, feather: false };
            let c = shade(leaf, 1.10 - 0.24 * age);
            arch_leaf(m, f, top, a, &l, mix(c, [0.86, 0.92, 0.52], 0.18), if k == n - 1 { mix(c, [0.72, 0.60, 0.30], 0.5) } else { c });
        }
        let base = f.pos.y;
        m.sway_since(mk, move |q| ((q.y - base - 0.7) / 1.8).clamp(0.05, 1.0) * 0.5);
        if si == 0 && p.variant % 3 == 0 {
            let a = f.seed * 1.7;
            let out = top + Vec3::new(a.cos(), 0.0, a.sin()) * 0.42;
            m.beam(f.p_v(top), f.p_v(out - Vec3::Y * 0.05), 0.06 * f.s, rgb([0.45, 0.58, 0.28]));
            m.beam(f.p_v(out), f.p_v(out - Vec3::Y * 0.85), 0.05 * f.s, rgb([0.45, 0.58, 0.28]));
            for row in 0..3 {
                m.frustum(f.at(out.x, out.y - 0.2 - row as f32 * 0.2, out.z), 0.2 - row as f32 * 0.03, 0.13, 0.09, 6, rgb(shade([0.92, 0.80, 0.26], 1.0 - 0.08 * row as f32)), rgb([0.70, 0.72, 0.26]));
            }
            m.frustum(f.at(out.x, out.y - 1.0, out.z), 0.02, 0.1, 0.15, 5, rgb([0.52, 0.18, 0.32]), rgb([0.52, 0.18, 0.32]));
        }
    }
}

/// Clump of bamboo: culms standing close together that arch over under their feathery tips
pub(super) fn bamboo(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let culm = [0.50, 0.58, 0.26];
    let leaf = mix(style.leaves[1], [0.44, 0.62, 0.24], 0.5);
    let n = 8 + p.variant as usize % 2;
    let mk = m.mark();
    for k in 0..n {
        let q = k as f32 / n as f32;
        let a = k as f32 * 2.399 + f.seed;
        let r0 = 0.15 + 0.4 * q.sqrt();
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        let h = 7.2 + 2.2 * f.r(k as f32 + 2.0) - 1.6 * q;
        let bend = 0.7 + 1.9 * q + 0.7 * f.r(k as f32 + 20.0);
        // upright below, bowing over near the tip
        let at = |t: f32| d * (r0 + bend * (0.25 * t + 0.75 * t.powi(4))) + Vec3::Y * (h * (t - 0.10 * t.powi(6)));
        let tone = 0.86 + 0.26 * f.r(k as f32 + 40.0);
        let pts: Vec<(Vec3, f32)> = [0.0f32, 0.3, 0.6, 0.85, 1.0].iter().map(|&t| (at(t), 0.085 * (1.0 - 0.8 * t))).collect();
        stem(m, f, &pts, 3, |s| shade(culm, tone * (1.0 + 0.06 * s as f32)));
        // sprays of leaves, wider and denser towards the top
        for j in 0..7 {
            let t = 0.42 + 0.093 * j as f32;
            let l = Leaf { len: 1.75 - 0.12 * j as f32, width: 0.40, rise: 0.55, droop: 1.05, fold: 0.45, segs: 2, feather: true };
            let c = shade(leaf, 0.76 + 0.06 * j as f32 + 0.12 * f.r((k * 7 + j) as f32));
            arch_leaf(m, f, at(t), a + j as f32 * 2.4, &l, shade(c, 0.84), mix(c, [0.76, 0.82, 0.40], 0.28));
        }
    }
    let base = f.pos.y;
    let s = f.s;
    m.sway_since(mk, move |q| ((q.y - base) / (8.0 * s)).clamp(0.0, 1.0).powi(2) * 0.8);
}

/// Mango tree: short thick trunk, a wide dense dome of dark leaves, golden mangoes on stalks
pub(super) fn mango_tree(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bark = shade(style.trunk, 0.72);
    stem(m, f, &[(Vec3::ZERO, 0.62), (Vec3::Y * 0.5, 0.42), (Vec3::Y * 2.6, 0.34)], 7, |k| shade(bark, 1.0 - 0.1 * k as f32));
    for k in 0..4 {
        let a = k as f32 * 1.57 + f.seed;
        m.beam(f.p(0.0, 2.1 + 0.1 * k as f32, 0.0), f.p(a.cos() * 2.1, 4.3, a.sin() * 2.1), 0.26 * f.s, rgb(bark));
    }
    let c = mix(shade(style.leaves[0], 1.02 + 0.12 * f.r(1.0)), [0.34, 0.54, 0.18], 0.35);
    let mk = m.mark();
    lump(m, f, Vec3::new(0.0, 5.6, 0.0), Vec3::new(2.6, 1.9, 2.6), 3, 8, shade(c, 1.08), 1.0);
    for k in 0..6 {
        let a = k as f32 * 1.0472 + f.seed;
        let r = 2.0 + 0.5 * f.r(k as f32 + 5.0);
        let y = 4.45 + 0.7 * f.r(k as f32);
        lump(m, f, Vec3::new(a.cos() * r, y, a.sin() * r), Vec3::new(1.75, 1.35, 1.75), 3, 7, shade(c, 0.90 + 0.17 * f.r(k as f32 + 70.0)), k as f32 + 2.0);
        // young leaves flush coppery at the tips of some branches
        if (k + p.variant as usize) % 3 == 0 {
            lump(m, f, Vec3::new(a.cos() * (r + 0.75), y + 0.7, a.sin() * (r + 0.75)), Vec3::new(0.7, 0.42, 0.7), 2, 5, mix(c, [0.78, 0.46, 0.26], 0.42), k as f32 + 9.0);
        }
    }
    sway_up(m, mk, f.pos.y, 3.2 * f.s, 4.0 * f.s, 0.28);
    for k in 0..12 {
        let a = k as f32 * 2.399 + f.seed;
        let r = 1.7 + 1.5 * f.r(k as f32 + 30.0);
        let y = 3.55 - 0.45 * f.r(k as f32 + 50.0);
        m.beam(f.p(a.cos() * r, y + 0.9, a.sin() * r), f.p(a.cos() * r, y + 0.12, a.sin() * r), 0.025 * f.s, rgb([0.42, 0.50, 0.24]));
        m.blob(f.at(a.cos() * r, y, a.sin() * r), Vec3::new(0.13, 0.18, 0.12), 2, 5, rgb(if k % 3 == 0 { [0.62, 0.70, 0.26] } else { [0.98, 0.70, 0.22] }));
    }
}

/// Bougainvillea: a green mound buried under papery blossom, sprays arching out of it
pub(super) fn bougainvillea(m: &mut MeshBuilder, f: &Frame, p: &Prop, style: &BiomeStyle) {
    let bloom = [[0.88, 0.16, 0.50], [0.98, 0.52, 0.22], [0.98, 0.94, 0.92], [0.72, 0.24, 0.72]][p.variant as usize % 4];
    let green = shade(style.leaves[0], 1.1);
    let mk = m.mark();
    lump(m, f, Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.95, 0.85, 0.95), 2, 7, green, 1.0);
    for k in 0..9 {
        // blossom in uneven bunches all over the bush, not a ring round it
        let a = k as f32 * 2.399 + f.seed;
        let up = 1.0 - (k as f32 + 0.5) / 9.0;
        let r = 0.85 * (1.0 - up * up).sqrt();
        let s = 0.36 + 0.16 * f.r(k as f32 + 3.0);
        lump(m, f, Vec3::new(a.cos() * r, 0.62 + 0.92 * up, a.sin() * r), Vec3::new(s, s * 0.85, s), 2, 5, shade(bloom, 0.86 + 0.2 * f.r(k as f32 + 11.0)), k as f32 + 2.0);
    }
    for k in 0..7 {
        let a = k as f32 * 0.9 + f.seed * 2.0;
        let l = Leaf { len: 1.3 + 0.5 * f.r(k as f32 + 9.0), width: 0.17, rise: 1.5, droop: 1.35, fold: 0.4, segs: 4, feather: true };
        let c = if k % 3 == 2 { green } else { bloom };
        arch_leaf(m, f, Vec3::new(a.cos() * 0.35, 1.0, a.sin() * 0.35), a, &l, shade(c, 0.9), mix(c, WHITE, 0.15));
    }
    sway_up(m, mk, f.pos.y, 0.2 * f.s, 1.3 * f.s, 0.35);
}

/// Wheel of a small vehicle: tyre with a hub, axle along local X
fn small_wheel(m: &mut MeshBuilder, f: &Frame, c: Vec3, r: f32, w: f32) {
    let q = f.base * Mat4::from_translation(c) * Mat4::from_rotation_z(FRAC_PI_2);
    m.cylinder(q, r, w, 12, rgb(DARK), rgb(shade(DARK, 1.15)));
    m.cylinder(q, r * 0.55, w + 0.015, 8, rgb([0.80, 0.81, 0.84]), rgb([0.86, 0.87, 0.90]));
}

/// Tricycle: a motorbike with a covered sidecar in fiesta colours
pub(super) fn tricycle(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let paints = [[0.90, 0.24, 0.22], [0.18, 0.46, 0.84], [0.98, 0.74, 0.18], [0.20, 0.62, 0.40], [0.56, 0.32, 0.76]];
    let body = paints[p.variant as usize % 5];
    let trim = paints[(p.variant as usize + 2) % 5];
    let chrome = [0.86, 0.87, 0.90];
    // the bike, on the left (-X)
    let bx = -0.62;
    small_wheel(m, f, Vec3::new(bx, 0.3, -0.78), 0.3, 0.05);
    small_wheel(m, f, Vec3::new(bx, 0.3, 0.52), 0.3, 0.06);
    m.bevel_box(f.at(bx, 0.70, -0.18), Vec3::new(0.13, 0.13, 0.30), 0.06, rgb(body));
    m.bevel_box(f.at(bx, 0.74, 0.32), Vec3::new(0.12, 0.06, 0.36), 0.04, rgb([0.18, 0.16, 0.18]));
    m.bevel_box(f.at(bx, 0.40, -0.10), Vec3::new(0.12, 0.14, 0.2), 0.04, rgb([0.55, 0.56, 0.60]));
    for sx in [-0.06f32, 0.06] {
        m.beam(f.p(bx + sx, 0.3, -0.78), f.p(bx + sx, 0.95, -0.55), 0.04, rgb(chrome));
    }
    m.beam(f.p(bx - 0.3, 1.0, -0.48), f.p(bx + 0.3, 1.0, -0.48), 0.035, rgb(chrome));
    m.cylinder(f.at(bx, 0.86, -0.68) * Mat4::from_rotation_x(FRAC_PI_2), 0.09, 0.05, 8, rgb(chrome), rgb([1.0, 0.95, 0.78]));
    // sidecar: a rounded tub, windscreen, roof on posts carried on over the bike
    small_wheel(m, f, Vec3::new(0.86, 0.28, 0.12), 0.28, 0.06);
    m.bevel_box(f.at(0.30, 0.52, -0.05), Vec3::new(0.48, 0.24, 0.80), 0.12, rgb(body));
    m.bevel_box(f.at(0.30, 0.55, -0.02), Vec3::new(0.495, 0.06, 0.805), 0.04, rgb(trim));
    m.bevel_box(f.at(0.30, 0.62, -0.66), Vec3::new(0.42, 0.30, 0.18), 0.10, rgb(shade(body, 1.05)));
    m.cube(f.at(0.30, 0.80, 0.30), Vec3::new(0.40, 0.06, 0.20), rgb([0.30, 0.20, 0.20]));
    m.cube(f.at(0.30, 1.02, 0.52), Vec3::new(0.40, 0.26, 0.04), rgb([0.30, 0.20, 0.20]));
    m.cube(f.atr(0.30, 1.16, -0.70, Quat::from_rotation_x(-0.18)), Vec3::new(0.40, 0.24, 0.015), rgb([0.62, 0.80, 0.88]));
    for (x, z) in [(-0.16f32, -0.74f32), (0.76, -0.74), (-0.16, 0.72), (0.76, 0.72)] {
        m.beam(f.p(x, 0.7, z), f.p(x, 1.62, z), 0.04, rgb(chrome));
    }
    m.bevel_box(f.at(0.02, 1.66, 0.0), Vec3::new(0.86, 0.05, 0.92), 0.04, rgb(trim));
    m.bevel_box(f.at(0.02, 1.72, 0.0), Vec3::new(0.70, 0.03, 0.76), 0.03, rgb(shade(trim, 1.08)));
    // name plate over the windscreen, fringe and little flags
    m.cube(f.at(0.30, 1.52, -0.80), Vec3::new(0.40, 0.09, 0.02), rgb(WHITE));
    let name = ["GANDA", "SWERTE", "LAKBAY", "SAYA", "BIYAHE"][p.variant as usize % 5];
    block_text(m, f.p(0.30, 1.52, -0.83), f.base.transform_vector3(Vec3::NEG_X).normalize(), Vec3::Y, 0.11, name, rgb(shade(body, 0.8)));
    for k in 0..7 {
        let x = -0.72 + k as f32 * 0.24;
        m.tri(f.p(x, 1.62, -0.94), f.p(x + 0.2, 1.62, -0.94), f.p(x + 0.1, 1.44, -0.94), rgb(PASTELS[(k + p.variant as usize) % 6]));
    }
    m.beam(f.p(-0.12, 0.5, 0.3), f.p(bx, 0.45, 0.3), 0.05, rgb(chrome));
    m.beam(f.p(-0.12, 0.5, -0.3), f.p(bx, 0.45, -0.3), 0.05, rgb(chrome));
}

/// Banderitas: strings of paper flags fanned across the road between two bamboo poles
pub(super) fn banderitas(m: &mut MeshBuilder, p: &Prop) {
    let base = Mat4::from_rotation_translation(Quat::from_rotation_y(p.rot_y), p.pos);
    let at = |x: f32, y: f32, z: f32| base.transform_point3(Vec3::new(x, y, z));
    let half = 5.0 * p.scale;
    let (top, sag) = (6.1, 0.95);
    for sx in [-1.0f32, 1.0] {
        // the poles reach well into the ground: the verge may lie lower than the road
        m.beam(at(sx * half, -2.0, 0.0), at(sx * half, top + 0.35, 0.0), 0.13, rgb([0.72, 0.68, 0.36]));
        for k in 0..4 {
            m.cube(base * Mat4::from_translation(Vec3::new(sx * half, 1.0 + k as f32 * 1.5, 0.0)), Vec3::new(0.08, 0.025, 0.08), rgb([0.56, 0.52, 0.28]));
        }
    }
    let v = p.variant as usize;
    let strings = [-1.0f32, 0.0, 1.0];
    let line = |s: f32, t: f32| at((t * 2.0 - 1.0) * half, top - 4.0 * sag * t * (1.0 - t) - s.abs() * 0.12, s * 5.2 * 4.0 * t * (1.0 - t) * 0.5);
    let n = (half * 2.0 / 0.62) as usize;
    let mk = m.mark();
    for (si, s) in strings.iter().enumerate() {
        for k in 0..10 {
            m.beam(line(*s, k as f32 / 10.0), line(*s, (k + 1) as f32 / 10.0), 0.03, rgb(CREAM));
        }
        for k in 0..n {
            let (a, b) = (line(*s, (k as f32 + 0.12) / n as f32), line(*s, (k as f32 + 0.88) / n as f32));
            let c = rgb(PASTELS[(k + si * 2 + v) % 6]);
            let d = Vec3::Y * -0.46;
            if (si + v) % 2 == 0 {
                m.tri(a, b, (a + b) * 0.5 + d, c);
            } else {
                // swallow-tailed paper cut
                let mid = (a + b) * 0.5 + d * 0.62;
                m.tri(a, mid, a + d, c);
                m.tri(a, b, mid, c);
                m.tri(b, b + d, mid, c);
            }
        }
    }
    let (x_axis, y0) = (base.transform_vector3(Vec3::X), p.pos.y);
    let pos = p.pos;
    m.sway_since(mk, move |q| {
        let t = ((q - pos).dot(x_axis) / (2.0 * half) + 0.5).clamp(0.0, 1.0);
        let rope = y0 + top - 4.0 * sag * t * (1.0 - t);
        // the ropes stir a little in the middle, the flags flutter
        (t * (1.0 - t) * 0.5 + ((rope - q.y) / 0.5).clamp(0.0, 1.0) * 0.45).min(1.0)
    });
}

/// Where a parol's star hangs (local) and its half size
pub const PAROL_STAR: Vec3 = Vec3::new(0.0, 2.55, -0.34);

/// Parol: a five-pointed star lantern of paper and capiz hung from a bamboo pole
pub(super) fn parol(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let cols = [([0.96, 0.24, 0.28], [1.0, 0.86, 0.36]), ([0.24, 0.62, 0.92], [1.0, 0.95, 0.80]), ([0.98, 0.62, 0.18], [0.92, 0.24, 0.42]), ([0.30, 0.74, 0.46], [1.0, 0.86, 0.36])];
    let (outer, inner) = cols[p.variant as usize % 4];
    m.beam(f.p(0.0, 0.0, 0.0), f.p(0.0, 3.35, 0.0), 0.08, rgb([0.72, 0.68, 0.36]));
    m.beam(f.p(0.0, 3.3, 0.04), f.p(0.0, 3.3, -0.4), 0.045, rgb([0.72, 0.68, 0.36]));
    let c = PAROL_STAR;
    m.beam(f.p(0.0, 3.3, c.z), f.p(0.0, c.y + 0.5, c.z), 0.015, rgb(DARK));
    let mk = m.mark();
    let pt = |k: usize, r: f32| { let a = FRAC_PI_2 + k as f32 / 10.0 * TAU; c + Vec3::new(a.cos() * r, a.sin() * r, 0.0) };
    for face_z in [-0.13f32, 0.13] {
        let hub = c + Vec3::Z * face_z;
        for k in 0..10 {
            let r = |k: usize| if k % 2 == 0 { 0.5 } else { 0.21 };
            let (a, b) = (pt(k, r(k)), pt((k + 1) % 10, r(k + 1)));
            face(m, &[f.p_v(hub), f.p_v(a), f.p_v(b)], f.base.transform_vector3(Vec3::Z * face_z), rgb(shade(outer, if k % 2 == 0 { 1.08 } else { 0.9 })));
        }
        m.disc(f.p_v(hub + Vec3::Z * face_z.signum() * 0.012), f.base.transform_vector3(Vec3::Z * face_z), 0.13 * f.s, 8, rgb(inner));
    }
    // paper tassels on the two lower points
    for k in [4usize, 6] {
        let q = pt(k, 0.5);
        for j in 0..3 {
            let x = (j as f32 - 1.0) * 0.05;
            m.tri(f.p_v(q + Vec3::new(x - 0.025, 0.0, 0.0)), f.p_v(q + Vec3::new(x + 0.025, 0.0, 0.0)), f.p_v(q + Vec3::new(x * 1.8, -0.42, 0.02)), rgb(if j == 1 { inner } else { outer }));
        }
    }
    m.sway_since(mk, |_| 0.12);
}

/// Barangay basketball: a plywood backboard on a coconut trunk over a patch of concrete
pub(super) fn basket_hoop(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let slab = [0.70, 0.68, 0.64];
    // the slab is mostly buried, so a slight slope never opens a gap under it
    m.cube(f.at(0.0, -0.21, -3.4), Vec3::new(3.6, 0.25, 3.3), rgb(slab));
    let paint = [[0.24, 0.50, 0.78], [0.80, 0.34, 0.26], [0.26, 0.58, 0.42]][p.variant as usize % 3];
    let flat = |m: &mut MeshBuilder, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, c: [f32; 3]| {
        face(m, &[f.p(x0, y, z0), f.p(x1, y, z0), f.p(x1, y, z1), f.p(x0, y, z1)], Vec3::Y, rgb(c));
    };
    flat(m, -1.2, -4.3, 1.2, -0.3, 0.052, mix(slab, paint, 0.7));
    for (x0, z0, x1, z1) in [(-1.25f32, -4.35f32, -1.17f32, -0.3f32), (1.17, -4.35, 1.25, -0.3), (-1.25, -4.35, 1.25, -4.27)] {
        flat(m, x0, z0, x1, z1, 0.064, WHITE);
    }
    let post = [0.52, 0.42, 0.32];
    m.beam(f.p(0.0, -0.3, 0.12), f.p(0.0, 3.5, 0.0), 0.2, rgb(post));
    m.beam(f.p(0.0, 2.2, 0.0), f.p(0.0, 2.95, -0.5), 0.1, rgb(shade(post, 0.85)));
    m.beam(f.p(0.0, 3.3, 0.0), f.p(0.0, 3.3, -0.5), 0.1, rgb(shade(post, 0.85)));
    m.cube(f.at(0.0, 3.3, -0.55), Vec3::new(0.9, 0.55, 0.035), rgb(WHITE));
    for (x, y, hx, hy) in [(0.0f32, 3.83f32, 0.9f32, 0.03f32), (0.0, 2.77, 0.9, 0.03), (-0.87, 3.3, 0.03, 0.55), (0.87, 3.3, 0.03, 0.55), (0.0, 3.42, 0.3, 0.025), (0.0, 3.02, 0.3, 0.025), (-0.28, 3.22, 0.025, 0.2), (0.28, 3.22, 0.025, 0.2)] {
        m.cube(f.at(x, y, -0.59), Vec3::new(hx, hy, 0.012), rgb(paint));
    }
    // ring and net
    let c = Vec3::new(0.0, 2.95, -0.88);
    let ring = |k: usize, r: f32, y: f32| { let a = k as f32 / 10.0 * TAU; f.p(c.x + a.cos() * r, c.y + y, c.z + a.sin() * r) };
    for k in 0..10 {
        m.beam(ring(k, 0.24, 0.0), ring(k + 1, 0.24, 0.0), 0.035, rgb([0.95, 0.42, 0.18]));
    }
    let mk = m.mark();
    for k in 0..10 {
        m.beam(ring(k, 0.24, 0.0), ring(k + 1, 0.15, -0.4), 0.014, rgb(WHITE));
        m.beam(ring(k + 1, 0.24, 0.0), ring(k, 0.15, -0.4), 0.014, rgb(WHITE));
    }
    m.sway_since(mk, |_| 0.1);
    // a ball somebody left behind
    m.blob(f.at(1.9, 0.18, -2.4), Vec3::splat(0.13), 3, 7, rgb([0.92, 0.48, 0.20]));
}

/// Waiting shed: painted concrete, a bench and a roof against sun and rain
pub(super) fn waiting_shed(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let (wall, base, roof) = [([0.96, 0.92, 0.80], [0.24, 0.56, 0.46], [0.74, 0.30, 0.24]), ([0.94, 0.94, 0.92], [0.24, 0.46, 0.74], [0.26, 0.46, 0.66]), ([0.98, 0.88, 0.62], [0.84, 0.42, 0.28], [0.30, 0.54, 0.40])][p.variant as usize % 3];
    let (hx, hz, h) = (2.1f32, 1.1f32, 2.35f32);
    let concrete = [0.72, 0.70, 0.66];
    m.cube(f.at(0.0, -0.1, 0.0), Vec3::new(hx + 0.25, 0.25, hz + 0.25), rgb(concrete));
    // back wall and low sides, painted in two tones
    m.cube(f.at(0.0, 0.15 + h * 0.5, hz), Vec3::new(hx, h * 0.5, 0.08), rgb(wall));
    m.cube(f.at(0.0, 0.55, hz - 0.02), Vec3::new(hx + 0.02, 0.4, 0.1), rgb(base));
    for sx in [-1.0f32, 1.0] {
        m.cube(f.at(sx * hx, 0.55, 0.0), Vec3::new(0.08, 0.4, hz), rgb(base));
        m.cube(f.at(sx * hx, 0.99, 0.0), Vec3::new(0.11, 0.05, hz + 0.02), rgb(wall));
        m.cube(f.at(sx * hx, 0.15 + h * 0.5, -hz), Vec3::new(0.11, h * 0.5, 0.11), rgb(wall));
    }
    // bench along the back
    m.cube(f.at(0.0, 0.58, hz - 0.36), Vec3::new(hx - 0.25, 0.05, 0.22), rgb([0.66, 0.46, 0.30]));
    for sx in [-0.6f32, 0.6] {
        m.cube(f.at(sx * hx, 0.34, hz - 0.36), Vec3::new(0.08, 0.2, 0.18), rgb(concrete));
    }
    gable(m, f, hx, hz, h + 0.15, h + 0.95, 0.38, roof, wall);
    m.cube(f.at(0.0, h - 0.28, -hz - 0.36), Vec3::new(1.75, 0.17, 0.04), rgb(WHITE));
    let name = ["WAITING SHED", "MABUHAY", "INGAT PO"][p.variant as usize % 3];
    block_text(m, f.p(0.0, h - 0.28, -hz - 0.43), f.base.transform_vector3(Vec3::NEG_X).normalize(), Vec3::Y, 0.21, name, rgb(shade(base, 0.85)));
    // potted plants by the posts
    for sx in [-1.0f32, 1.0] {
        m.frustum(f.at(sx * (hx + 0.45), 0.2, -hz + 0.2), 0.14, 0.2, 0.2, 6, rgb([0.78, 0.44, 0.30]), rgb([0.40, 0.30, 0.24]));
        let mk = m.mark();
        for k in 0..5 {
            let l = Leaf { len: 0.6, width: 0.1, rise: 1.3, droop: 0.9, fold: 0.3, segs: 2, feather: false };
            arch_leaf(m, f, Vec3::new(sx * (hx + 0.45), 0.38, -hz + 0.2), k as f32 * 1.26 + f.seed, &l, [0.26, 0.54, 0.24], [0.46, 0.72, 0.34]);
        }
        m.sway_since(mk, |_| 0.08);
    }
}

/// Bangka: a slim boat with upswept ends, steadied by bamboo floats on curved arms
pub(super) fn bangka(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let trims = [[0.20, 0.52, 0.86], [0.92, 0.30, 0.26], [0.98, 0.74, 0.22], [0.24, 0.64, 0.46], [0.94, 0.46, 0.62]];
    let trim = trims[p.variant as usize % 5];
    let hull = [0.97, 0.96, 0.92];
    let l = 3.6;
    // cross-sections from bow (-Z) to stern: keel, chine, gunwale
    let n = 8;
    let sec = |k: usize| {
        let t = k as f32 / n as f32 * 2.0 - 1.0;
        let w = 0.42 * (1.0 - t.abs().powf(2.4)).max(0.03);
        let lift = 0.75 * t.abs().powi(4);
        let z = t * l;
        [Vec3::new(-w, 0.42 + lift, z), Vec3::new(-w * 0.8, 0.02 + lift, z), Vec3::new(0.0, -0.2 + lift, z), Vec3::new(w * 0.8, 0.02 + lift, z), Vec3::new(w, 0.42 + lift, z)]
    };
    for k in 0..n {
        let (a, b) = (sec(k), sec(k + 1));
        for j in 0..4 {
            let c = if j == 0 || j == 3 { hull } else { trim };
            let mid = (a[j] + a[j + 1] + b[j] + b[j + 1]) * 0.25;
            face(m, &[f.p_v(a[j]), f.p_v(a[j + 1]), f.p_v(b[j + 1]), f.p_v(b[j])], f.base.transform_vector3(Vec3::new(mid.x, -0.2, 0.0)), rgb(c));
        }
        // painted gunwales and the deck inside
        for j in [0usize, 4] {
            m.beam(f.p_v(a[j]), f.p_v(b[j]), 0.07, rgb(trim));
        }
        let d = Vec3::Y * -0.16;
        face(m, &[f.p_v(a[0] + d), f.p_v(a[4] + d), f.p_v(b[4] + d), f.p_v(b[0] + d)], Vec3::Y, rgb([0.66, 0.48, 0.32]));
    }
    let bamboo = [0.80, 0.72, 0.42];
    for z in [-1.35f32, 1.25] {
        for sx in [-1.0f32, 1.0] {
            let (a, b, c) = (Vec3::new(sx * 0.3, 0.48, z), Vec3::new(sx * 1.35, 0.62, z), Vec3::new(sx * 1.95, 0.06, z));
            m.beam(f.p_v(a), f.p_v(b), 0.06, rgb(bamboo));
            m.beam(f.p_v(b), f.p_v(c), 0.055, rgb(bamboo));
        }
    }
    for sx in [-1.0f32, 1.0] {
        m.beam(f.p(sx * 1.95, 0.05, -2.3), f.p(sx * 1.95, 0.05, 2.1), 0.1, rgb(shade(bamboo, 1.05)));
        m.beam(f.p(sx * 1.95, 0.05, -2.3), f.p(sx * 1.95, 0.3, -2.75), 0.08, rgb(bamboo));
    }
    if p.variant % 2 == 0 {
        // canvas awning on bamboo hoops
        for (x, z) in [(-0.42f32, -0.7f32), (0.42, -0.7), (-0.42, 1.0), (0.42, 1.0)] {
            m.beam(f.p(x, 0.4, z), f.p(x, 1.35, z), 0.045, rgb(bamboo));
        }
        let (y0, y1) = (1.35, 1.58);
        for sx in [-1.0f32, 1.0] {
            face(m, &[f.p(sx * 0.62, y0, -0.95), f.p(sx * 0.62, y0, 1.25), f.p(0.0, y1, 1.25), f.p(0.0, y1, -0.95)], Vec3::Y, rgb(if sx > 0.0 { trim } else { shade(trim, 0.92) }));
        }
    } else {
        // striped sail
        m.beam(f.p(0.0, 0.3, -0.7), f.p(0.0, 4.2, -0.6), 0.08, rgb(bamboo));
        let mk = m.mark();
        for k in 0..4 {
            let (t0, t1) = (k as f32 / 4.0, (k + 1) as f32 / 4.0);
            let row = |t: f32, z: f32| f.p(0.25 * (1.0 - t) * z, 1.1 + 2.9 * t, -0.55 + z * 2.2 * (1.0 - t));
            // a thin cloth glows with the light behind it: lit from above on both faces
            let (n, c) = (Vec3::new(0.3, 0.95, -0.1).normalize(), rgb(if k % 2 == 0 { trim } else { WHITE }));
            m.tri_n(row(t0, 0.0), row(t0, 1.0), row(t1, 1.0), n, c);
            m.tri_n(row(t0, 0.0), row(t1, 1.0), row(t1, 0.0), n, c);
        }
        m.sway_since(mk, |_| 0.1);
    }
}

/// One side of a thatched roof, laid in overlapping courses with ragged lower edges.
/// `eave0..eave1` is the lower edge, `ridge0..ridge1` the upper one.
#[allow(clippy::too_many_arguments)]
fn thatch(m: &mut MeshBuilder, f: &Frame, eave: [Vec3; 2], ridge: [Vec3; 2], out: Vec3, courses: usize, teeth: usize, col: [f32; 3]) {
    let at = |t: f32, u: f32, lift: f32| eave[0].lerp(eave[1], u).lerp(ridge[0].lerp(ridge[1], u), t) + out * lift;
    for c in 0..courses {
        let (t0, t1) = (c as f32 / courses as f32, (c + 1) as f32 / courses as f32);
        for k in 0..teeth {
            let (u0, u1) = (k as f32 / teeth as f32, (k + 1) as f32 / teeth as f32);
            let h = h01(f.seed + c as f32 * 3.1, k as f32 * 1.7);
            let cc = rgb(shade(col, 0.86 + 0.22 * h + 0.05 * c as f32));
            let (a, b) = (at(t0, u0, 0.09), at(t0, u1, 0.09));
            let (d, e) = (at(t1 + 0.02, u1, 0.0), at(t1 + 0.02, u0, 0.0));
            // ragged ends hang over the course below
            let tip = at(t0 - 0.16 / courses as f32 - 0.10 * h / courses as f32, u0 + (u1 - u0) * (0.3 + 0.4 * h), 0.07);
            for pts in [[a, b, d], [a, d, e], [a, tip, b]] {
                face(m, &pts.map(|q| f.p_v(q)), f.base.transform_vector3(out), cc);
            }
        }
    }
    // dark underside
    let n = f.base.transform_vector3(-out);
    face(m, &[at(0.0, 0.0, -0.05), at(0.0, 1.0, -0.05), at(1.0, 1.0, -0.05), at(1.0, 0.0, -0.05)].map(|q| f.p_v(q)), n, rgb(shade(col, 0.62)));
}

/// Bahay kubo: bamboo hut on stilts, woven walls, steep nipa roof, a ladder; variant 1 is a
/// sari-sari store (shop window with a counter and a sign)
pub(super) fn bahay_kubo(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let bamboo = [0.80, 0.68, 0.38];
    let nipa = [0.60, 0.48, 0.29];
    let (hx, hz, floor, wall) = (2.3f32, 2.0f32, 1.1f32, 2.0f32);
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (0.0, -1.0), (0.0, 1.0)] {
        m.beam(f.p(sx * (hx - 0.1), -0.4, sz * (hz - 0.1)), f.p(sx * (hx - 0.1), floor, sz * (hz - 0.1)), 0.17, rgb(shade(bamboo, 0.72)));
    }
    m.cube(f.at(0.0, floor, 0.0), Vec3::new(hx + 0.18, 0.08, hz + 0.18), rgb(shade(bamboo, 0.85)));
    // sawali walls: woven panels in two tones between bamboo posts
    let weave = [[0.86, 0.74, 0.50], [0.76, 0.62, 0.39]];
    let (cx, cy) = (6usize, 3usize);
    for (axis, half, off) in [(0usize, hx, hz), (1, hz, hx)] {
        for s in [-1.0f32, 1.0] {
            let pt = |u: f32, v: f32| {
                let (a, y) = ((u * 2.0 - 1.0) * half, floor + 0.08 + v * (wall - 0.08));
                if axis == 0 { f.p(a, y, s * off) } else { f.p(s * off, y, a) }
            };
            let n = f.base.transform_vector3(if axis == 0 { Vec3::Z * s } else { Vec3::X * s });
            for i in 0..cx {
                for j in 0..cy {
                    let (u0, u1) = (i as f32 / cx as f32, (i + 1) as f32 / cx as f32);
                    let (v0, v1) = (j as f32 / cy as f32, (j + 1) as f32 / cy as f32);
                    face(m, &[pt(u0, v0), pt(u1, v0), pt(u1, v1), pt(u0, v1)], n, rgb(weave[(i + j) % 2]));
                }
            }
            let lift = n.normalize_or_zero() * 0.03;
            for i in 0..=3 {
                let u = i as f32 / 3.0;
                m.beam(pt(u, 0.0) + lift, pt(u, 1.0) + lift, 0.09, rgb(bamboo));
            }
            m.beam(pt(0.0, 0.33) + lift, pt(1.0, 0.33) + lift, 0.06, rgb(shade(bamboo, 0.92)));
        }
    }
    // steep nipa roof, ridge along X
    let (y0, y1, o) = (floor + wall - 0.2, floor + wall + 2.2, 0.65);
    let rise = y1 - y0;
    for sz in [-1.0f32, 1.0] {
        let e = [Vec3::new(-hx - o, y0, sz * (hz + o)), Vec3::new(hx + o, y0, sz * (hz + o))];
        let r = [Vec3::new(-hx - o * 0.3, y1, 0.0), Vec3::new(hx + o * 0.3, y1, 0.0)];
        thatch(m, f, e, r, Vec3::new(0.0, hz + o, sz * rise).normalize(), 4, 8, nipa);
    }
    for sx in [-1.0f32, 1.0] {
        let x = sx * (hx + o * 0.3);
        face(m, &[f.p(x, y0, -hz - o), f.p(x, y0, hz + o), f.p(x, y1, 0.0)], f.base.transform_vector3(Vec3::X * sx), rgb(shade(nipa, 0.86)));
        // crossed bamboo barge poles standing proud of the ridge
        for sz in [-1.0f32, 1.0] {
            m.beam(f.p(x + sx * 0.12, y0 + 0.1, sz * (hz + o)), f.p(x + sx * 0.12, y1 + 0.35, -sz * 0.35), 0.09, rgb(bamboo));
        }
    }
    m.beam(f.p(-hx - 0.3, y1 + 0.08, 0.0), f.p(hx + 0.3, y1 + 0.08, 0.0), 0.24, rgb(shade(nipa, 0.78)));
    let right = f.base.transform_vector3(Vec3::NEG_X).normalize();
    if p.variant % 2 == 1 {
        // sari-sari store: open shop window with a counter, goods and a painted sign
        m.cube(f.at(0.0, floor + 1.1, -hz - 0.04), Vec3::new(1.4, 0.55, 0.05), rgb([0.24, 0.18, 0.15]));
        m.cube(f.at(0.0, floor + 0.52, -hz - 0.28), Vec3::new(1.5, 0.05, 0.28), rgb(bamboo));
        for row in 0..2 {
            for k in 0..9 {
                let x = (k as f32 - 4.0) * 0.29;
                let h = 0.09 + 0.05 * h01(f.seed + k as f32, row as f32);
                m.cube(f.at(x, floor + 0.62 + row as f32 * 0.42 + h, -hz - 0.12), Vec3::new(0.085, h, 0.05), rgb(PASTELS[(k * 5 + row * 2) % 6]));
            }
            m.cube(f.at(0.0, floor + 0.98 + row as f32 * 0.42, -hz - 0.11), Vec3::new(1.36, 0.02, 0.07), rgb(shade(bamboo, 0.8)));
        }
        // striped awning over the counter
        for k in 0..8 {
            let (x0, x1) = (-1.6 + k as f32 * 0.4, -1.2 + k as f32 * 0.4);
            face(m, &[f.p(x0, floor + 1.86, -hz - 0.05), f.p(x1, floor + 1.86, -hz - 0.05), f.p(x1, floor + 1.52, -hz - 1.0), f.p(x0, floor + 1.52, -hz - 1.0)], Vec3::Y, rgb(if k % 2 == 0 { [0.88, 0.28, 0.28] } else { WHITE }));
        }
        m.cube(f.at(0.0, y0 + 0.72, -hz - 0.62), Vec3::new(1.55, 0.3, 0.05), rgb([0.98, 0.82, 0.26]));
        block_text(m, f.p(0.0, y0 + 0.72, -hz - 0.69), right, Vec3::Y, 0.28, "SARI-SARI", rgb([0.80, 0.18, 0.24]));
        // a bench outside
        m.cube(f.at(-0.2, 0.42, -hz - 1.5), Vec3::new(1.0, 0.04, 0.17), rgb(bamboo));
        for sx in [-1.0f32, 0.6] {
            m.cube(f.at(sx, 0.1, -hz - 1.5), Vec3::new(0.05, 0.3, 0.14), rgb(shade(bamboo, 0.8)));
        }
    } else {
        // window with a propped-up shutter, the door and a wide bamboo ladder
        m.cube(f.at(-1.1, floor + 1.15, -hz - 0.03), Vec3::new(0.48, 0.42, 0.05), rgb([0.25, 0.19, 0.16]));
        face(m, &[f.p(-1.62, floor + 1.62, -hz - 0.08), f.p(-0.58, floor + 1.62, -hz - 0.08), f.p(-0.58, floor + 1.25, -hz - 0.75), f.p(-1.62, floor + 1.25, -hz - 0.75)], Vec3::Y, rgb(shade(nipa, 1.2)));
        m.beam(f.p(-1.1, floor + 0.75, -hz - 0.08), f.p(-1.1, floor + 1.25, -hz - 0.7), 0.04, rgb(bamboo));
        m.cube(f.at(0.9, floor + 0.9, -hz - 0.03), Vec3::new(0.48, 0.88, 0.05), rgb([0.28, 0.21, 0.17]));
        for sx in [-1.0f32, 1.0] {
            m.beam(f.p(0.9 + sx * 0.42, -0.1, -hz - 1.1), f.p(0.9 + sx * 0.42, floor + 0.1, -hz - 0.1), 0.08, rgb(bamboo));
        }
        for k in 1..5 {
            let t = k as f32 / 5.0;
            m.plank(f.p(0.46, floor * t, -hz - 1.1 + t), f.p(1.34, floor * t, -hz - 1.1 + t), 0.2 * f.s, 0.05 * f.s, Vec3::Y, rgb(shade(bamboo, 0.92)));
        }
        // washing on a line at the side
        let (a, b) = (Vec3::new(hx + 0.2, floor + 1.5, -1.2), Vec3::new(hx + 2.0, floor + 0.9, -1.2));
        m.beam(f.p(b.x, 0.0, b.z), f.p_v(b), 0.07, rgb(bamboo));
        m.beam(f.p_v(a), f.p_v(b), 0.02, rgb(CREAM));
        let mk = m.mark();
        for k in 0..4 {
            let q = a.lerp(b, 0.16 + 0.22 * k as f32);
            let (w, h) = (0.17, 0.42 + 0.1 * (k % 2) as f32);
            let n = f.base.transform_vector3(Vec3::new(0.1, 0.6, -1.0)).normalize();
            let c = rgb(PASTELS[(k * 2 + p.variant as usize) % 6]);
            let v = [f.p(q.x - w, q.y, q.z), f.p(q.x + w, q.y - 0.1, q.z), f.p(q.x + w, q.y - h, q.z), f.p(q.x - w, q.y - h, q.z)];
            m.tri_n(v[0], v[1], v[2], n, c);
            m.tri_n(v[0], v[2], v[3], n, c);
        }
        m.sway_since(mk, |_| 0.12);
    }
    // life under and beside the house: water jars, firewood
    for (x, z, r) in [(-1.5f32, -0.6f32, 0.26f32), (-1.0, -0.9, 0.2)] {
        m.blob(f.at(x, r * 0.95, z), Vec3::new(r, r * 1.1, r), 3, 7, rgb([0.66, 0.36, 0.24]));
        m.cylinder(f.at(x, r * 2.0, z), r * 0.55, 0.05, 7, rgb([0.60, 0.32, 0.22]), rgb([0.30, 0.18, 0.14]));
    }
    for k in 0..5 {
        let (row, i) = (k / 3, k % 3);
        m.beam(f.p(0.5, 0.1 + row as f32 * 0.17, 0.3 + i as f32 * 0.2 + row as f32 * 0.1), f.p(1.7, 0.1 + row as f32 * 0.17, 0.3 + i as f32 * 0.2 + row as f32 * 0.1), 0.16, rgb(shade([0.56, 0.40, 0.27], 0.9 + 0.07 * k as f32)));
    }
}

/// Closed loft of ellipses along local Z: (z, y, half width, half height)
pub(super) fn barrel(m: &mut MeshBuilder, f: &Frame, secs: &[(f32, f32, f32, f32)], sides: usize, col: impl Fn(usize) -> [f32; 3]) {
    let rings: Vec<Vec<Vec3>> = secs
        .iter()
        .map(|&(z, y, w, h)| (0..sides).map(|i| { let a = (i as f32 + 0.5) / sides as f32 * TAU; f.p(-a.sin() * w, y + a.cos() * h, z) }).collect())
        .collect();
    let (c0, c1) = (rgb(col(0)), rgb(col(secs.len() - 1)));
    m.loft(&rings, |s, _| rgb(col(s)), Some(c0), Some(c1));
}

/// Carabao: grey water buffalo with wide swept-back horns; now and then a cattle egret rides
/// along (variant 1: darker, wet from the mud)
pub(super) fn carabao(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let hide = if p.variant % 2 == 1 { [0.33, 0.30, 0.31] } else { [0.46, 0.43, 0.44] };
    let dark = shade(hide, 0.72);
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let x = sx * 0.3;
        let z = sz * 0.62;
        m.beam(f.p(x, 0.95, z), f.p(x, 0.42, z + 0.04), 0.24, rgb(shade(hide, 0.9)));
        m.beam(f.p(x, 0.46, z + 0.04), f.p(x, 0.06, z), 0.15, rgb(dark));
        m.cube(f.at(x, 0.05, z - 0.02), Vec3::new(0.09, 0.06, 0.1), rgb([0.2, 0.18, 0.18]));
    }
    barrel(m, f, &[(-1.0, 1.18, 0.2, 0.24), (-0.72, 1.1, 0.4, 0.42), (-0.2, 1.02, 0.52, 0.46), (0.45, 1.04, 0.5, 0.44), (0.85, 1.12, 0.36, 0.34), (1.0, 1.14, 0.16, 0.18)], 8, |s| shade(hide, if s % 2 == 0 { 1.0 } else { 1.05 }));
    let graze = p.variant % 3 == 0;
    let (hy, hz) = if graze { (0.55, -1.38) } else { (1.32, -1.36) };
    m.beam(f.p(0.0, 1.16, -0.85), f.p(0.0, hy + 0.04, hz + 0.12), 0.34, rgb(shade(hide, 0.97)));
    let drop = if graze { 0.30 } else { 0.16 };
    barrel(m, f, &[(hz + 0.24, hy + 0.06, 0.16, 0.18), (hz, hy + 0.02, 0.2, 0.2), (hz - 0.24, hy - drop * 0.6, 0.14, 0.14), (hz - 0.42, hy - drop, 0.13, 0.11)], 7, |s| if s >= 2 { dark } else { hide });
    let horn = [0.36, 0.33, 0.31];
    for sx in [-1.0f32, 1.0] {
        // crescent horns sweeping out, back and up
        let pts = [Vec3::new(sx * 0.12, hy + 0.16, hz + 0.06), Vec3::new(sx * 0.42, hy + 0.20, hz + 0.16), Vec3::new(sx * 0.68, hy + 0.36, hz + 0.34), Vec3::new(sx * 0.66, hy + 0.62, hz + 0.50), Vec3::new(sx * 0.48, hy + 0.80, hz + 0.56)];
        for k in 0..4 {
            m.beam(f.p_v(pts[k]), f.p_v(pts[k + 1]), (0.12 - 0.022 * k as f32) * f.s, rgb(mix(horn, [0.72, 0.68, 0.60], k as f32 / 4.0)));
        }
        m.blob(f.atr(sx * 0.32, hy + 0.04, hz + 0.16, Quat::from_rotation_z(sx * -0.35)), Vec3::new(0.17, 0.05, 0.08), 2, 5, rgb(dark));
        m.blob(f.at(sx * 0.17, hy + 0.06, hz - 0.14), Vec3::splat(0.028), 2, 4, rgb([0.1, 0.08, 0.08]));
    }
    let mk = m.mark();
    m.beam(f.p(0.0, 1.22, 0.98), f.p(0.05, 0.62, 1.12), 0.05, rgb(hide));
    m.blob(f.at(0.05, 0.56, 1.13), Vec3::new(0.05, 0.12, 0.05), 2, 4, rgb(dark));
    m.sway_since(mk, |_| 0.05);
    if p.variant % 2 == 0 {
        // an egret on the back
        let e = Vec3::new(0.05, 1.62, 0.25);
        for sx in [-1.0f32, 1.0] {
            m.beam(f.p(e.x + sx * 0.04, 1.44, e.z), f.p(e.x + sx * 0.03, e.y, e.z), 0.018, rgb([0.35, 0.32, 0.25]));
        }
        m.blob(f.atr(e.x, e.y + 0.08, e.z, Quat::from_rotation_x(0.35)), Vec3::new(0.08, 0.09, 0.17), 3, 6, rgb(WHITE));
        m.beam(f.p(e.x, e.y + 0.12, e.z - 0.1), f.p(e.x, e.y + 0.34, e.z - 0.15), 0.045, rgb(WHITE));
        m.blob(f.at(e.x, e.y + 0.37, e.z - 0.17), Vec3::new(0.045, 0.045, 0.06), 2, 5, rgb([1.0, 0.92, 0.78]));
        m.beam(f.p(e.x, e.y + 0.365, e.z - 0.2), f.p(e.x, e.y + 0.34, e.z - 0.34), 0.022, rgb([0.96, 0.72, 0.22]));
    }
}

/// Jeepney: long, chrome-bright and painted in loud colours, horses on the bonnet, baggage on
/// the roof (front -Z)
pub(super) fn jeepney(m: &mut MeshBuilder, f: &Frame, p: &Prop) {
    let paints = [[0.88, 0.22, 0.22], [0.16, 0.44, 0.82], [0.96, 0.70, 0.14], [0.18, 0.58, 0.36]];
    let v = p.variant as usize;
    let body = paints[v % 4];
    let stripe = paints[(v + 2) % 4];
    let accent = [[1.0, 0.86, 0.32], [1.0, 0.95, 0.86], [0.92, 0.26, 0.42]][v % 3];
    let chrome = [0.84, 0.86, 0.90];
    let steel = [0.62, 0.65, 0.71];
    for (x, z) in [(-0.86f32, -2.15f32), (0.86, -2.15), (-0.86, 1.25), (0.86, 1.25)] {
        small_wheel(m, f, Vec3::new(x, 0.42, z), 0.42, 0.14);
        // fender arching over the wheel
        let arc: Vec<Vec3> = (0..=5).map(|k| { let a = PI * (0.06 + 0.88 * k as f32 / 5.0); Vec3::new(x * 1.07, 0.42 + a.sin() * 0.54, z - a.cos() * 0.60) }).collect();
        for k in 0..5 {
            m.plank(f.p_v(arc[k]), f.p_v(arc[k + 1]), 0.42 * f.s, 0.05 * f.s, (f.p_v((arc[k] + arc[k + 1]) * 0.5) - f.p(x * 1.07, 0.42, z)).normalize_or_zero(), rgb(if z < 0.0 { body } else { stripe }));
        }
    }
    // bonnet tapering to a tall chrome grille
    let sec = |z: f32, w: f32, y0: f32, y1: f32| vec![f.p(-w, y0, z), f.p(-w, y1 - 0.12, z), f.p(-w + 0.14, y1, z), f.p(w - 0.14, y1, z), f.p(w, y1 - 0.12, z), f.p(w, y0, z)];
    m.loft(&[sec(-3.0, 0.50, 0.55, 1.20), sec(-2.3, 0.60, 0.52, 1.30), sec(-1.75, 0.74, 0.50, 1.38)], |_, _| rgb(body), Some(rgb(chrome)), None);
    m.bevel_box(f.at(0.0, 0.88, -3.03), Vec3::new(0.46, 0.33, 0.05), 0.04, rgb(chrome));
    for k in 0..7 {
        m.cube(f.at((k as f32 - 3.0) * 0.115, 0.90, -3.085), Vec3::new(0.022, 0.24, 0.012), rgb([0.16, 0.16, 0.2]));
    }
    m.cube(f.at(0.0, 1.27, -3.03), Vec3::new(0.24, 0.05, 0.04), rgb(accent));
    for sx in [-1.0f32, 1.0] {
        let q = |x: f32, y: f32, z: f32| f.at(sx * x, y, z) * Mat4::from_rotation_x(FRAC_PI_2);
        m.cylinder(q(0.72, 0.98, -2.86), 0.17, 0.10, 10, rgb(chrome), rgb(chrome));
        m.cylinder(q(0.72, 0.98, -2.97), 0.13, 0.025, 10, rgb([1.0, 0.96, 0.80]), rgb([1.0, 0.96, 0.80]));
        m.cylinder(q(0.60, 0.66, -3.14), 0.08, 0.04, 8, rgb(chrome), rgb([1.0, 0.80, 0.30]));
        // little silver horses rearing on the bonnet
        let (hx, hz) = (0.26 * sx, -2.62);
        m.beam(f.p(hx, 1.27, hz + 0.10), f.p(hx, 1.46, hz + 0.02), 0.035, rgb(chrome));
        m.blob(f.atr(hx, 1.49, hz, Quat::from_rotation_x(0.75)), Vec3::new(0.04, 0.05, 0.11), 2, 5, rgb(chrome));
        m.beam(f.p(hx, 1.53, hz - 0.05), f.p(hx, 1.65, hz - 0.11), 0.045, rgb(chrome));
        m.beam(f.p(hx, 1.65, hz - 0.10), f.p(hx, 1.61, hz - 0.19), 0.035, rgb(chrome));
        m.beam(f.p(hx, 1.47, hz - 0.06), f.p(hx, 1.45, hz - 0.18), 0.022, rgb(chrome));
        // wing mirrors on long arms
        m.beam(f.p(sx * 0.9, 1.42, -1.80), f.p(sx * 1.16, 1.58, -2.02), 0.03, rgb(chrome));
        m.cube(f.at(sx * 1.17, 1.62, -2.04), Vec3::new(0.09, 0.11, 0.02), rgb(chrome));
    }
    m.bevel_box(f.at(0.0, 0.50, -3.14), Vec3::new(0.92, 0.075, 0.07), 0.04, rgb(chrome));
    m.bevel_box(f.at(0.0, 0.52, 2.42), Vec3::new(0.88, 0.07, 0.08), 0.04, rgb(chrome));
    // long passenger body with painted sides under a row of open windows
    m.bevel_box(f.at(0.0, 0.98, 0.28), Vec3::new(0.95, 0.42, 2.08), 0.06, rgb(body));
    m.cube(f.at(0.0, 1.36, 0.28), Vec3::new(0.80, 0.03, 1.95), rgb([0.32, 0.18, 0.20]));
    let names = ["LAKBAY", "BAHALA NA", "GANDA"];
    for sx in [-1.0f32, 1.0] {
        let x = sx * 0.965;
        let out = f.base.transform_vector3(Vec3::X * sx);
        // chrome rails, a band in the second colour, a sunburst running down the side
        m.cube(f.at(x, 1.38, 0.28), Vec3::new(0.02, 0.035, 2.08), rgb(chrome));
        m.cube(f.at(x, 0.66, 0.28), Vec3::new(0.02, 0.035, 2.08), rgb(chrome));
        for k in 0..6 {
            let z = -1.55 + k as f32 * 0.62;
            let c = [stripe, accent, WHITE][k % 3];
            face(m, &[f.p(x + sx * 0.012, 0.70, z), f.p(x + sx * 0.012, 0.70, z + 0.42), f.p(x + sx * 0.012, 0.86, z + 0.86), f.p(x + sx * 0.012, 0.86, z + 0.44)], out, rgb(c));
        }
        let right = f.base.transform_vector3(if sx > 0.0 { Vec3::NEG_Z } else { Vec3::Z }).normalize();
        block_text(m, f.p(x + sx * 0.03, 1.13, 0.35), right, Vec3::Y, 0.30 * f.s, names[v % 3], rgb(accent));
        for k in 0..7 {
            let z = -1.72 + k as f32 * 0.665;
            m.beam(f.p(sx * 0.92, 1.38, z), f.p(sx * 0.92, 2.0, z), 0.055, rgb(chrome));
        }
        // rolled-up rain covers and a fringe under the roof
        m.beam(f.p(sx * 0.95, 1.94, -1.7), f.p(sx * 0.95, 1.94, 2.26), 0.09, rgb(accent));
        for k in 0..12 {
            let z = -1.66 + k as f32 * 0.325;
            face(m, &[f.p(x, 1.91, z), f.p(x, 1.91, z + 0.29), f.p(x, 1.77, z + 0.145)], out, rgb(PASTELS[(k + v) % 6]));
        }
    }
    // windscreen in two panes under a sun visor
    m.cube(f.atr(0.0, 1.68, -1.80, Quat::from_rotation_x(-0.10)), Vec3::new(0.86, 0.27, 0.02), rgb([0.44, 0.62, 0.74]));
    for x in [-0.88f32, 0.0, 0.88] {
        m.beam(f.p(x, 1.38, -1.85), f.p(x, 2.0, -1.78), 0.06, rgb(chrome));
    }
    m.cube(f.atr(0.0, 1.99, -1.98, Quat::from_rotation_x(-0.35)), Vec3::new(0.94, 0.02, 0.22), rgb(stripe));
    // roof with name board, lamps, horns and a rack full of baggage
    m.bevel_box(f.at(0.0, 2.05, 0.26), Vec3::new(1.0, 0.07, 2.16), 0.05, rgb([0.94, 0.94, 0.92]));
    m.bevel_box(f.at(0.0, 2.27, -1.80), Vec3::new(0.82, 0.17, 0.06), 0.05, rgb(stripe));
    m.bevel_box(f.at(0.0, 2.27, -1.83), Vec3::new(0.76, 0.12, 0.06), 0.03, rgb(shade(stripe, 0.7)));
    block_text(m, f.p(0.0, 2.27, -1.905), f.base.transform_vector3(Vec3::NEG_X).normalize(), Vec3::Y, 0.18 * f.s, "MABUHAY", rgb(WHITE));
    for k in 0..5 {
        let x = (k as f32 - 2.0) * 0.40;
        m.blob(f.at(x, 2.48, -1.80), Vec3::splat(0.055), 2, 6, rgb(PASTELS[(k + v) % 6]));
    }
    for sx in [-1.0f32, 1.0] {
        m.frustum(f.at(sx * 0.62, 2.18, -1.52) * Mat4::from_rotation_x(-FRAC_PI_2), 0.03, 0.1, 0.22, 7, rgb(chrome), rgb(shade(chrome, 0.5)));
        m.beam(f.p(sx * 0.86, 2.30, -0.9), f.p(sx * 0.86, 2.30, 2.2), 0.035, rgb(steel));
        for k in 0..4 {
            let z = -0.9 + k as f32 * 1.033;
            m.beam(f.p(sx * 0.86, 2.1, z), f.p(sx * 0.86, 2.30, z), 0.03, rgb(steel));
        }
    }
    // sacks of rice, a basket, a crate of mangoes, a roll of mats
    for (x, z, c) in [(-0.4f32, -0.4f32, [0.90, 0.84, 0.70]), (0.25, -0.5, [0.86, 0.78, 0.62]), (-0.1, 0.1, [0.92, 0.86, 0.74])] {
        m.blob(f.at(x, 2.27, z), Vec3::new(0.36, 0.17, 0.24), 3, 7, rgb(c));
    }
    m.frustum(f.at(-0.42, 2.28, 0.85), 0.2, 0.28, 0.16, 8, rgb([0.72, 0.52, 0.30]), rgb([0.50, 0.68, 0.30]));
    m.cube(f.at(0.35, 2.25, 0.82), Vec3::new(0.3, 0.13, 0.22), rgb([0.70, 0.50, 0.32]));
    for k in 0..6 {
        m.blob(f.at(0.16 + (k % 3) as f32 * 0.19, 2.40, 0.72 + (k / 3) as f32 * 0.2), Vec3::new(0.09, 0.08, 0.09), 2, 5, rgb([0.98, 0.72, 0.22]));
    }
    m.cylinder(f.at(0.0, 2.27, 1.55) * Mat4::from_rotation_z(FRAC_PI_2), 0.15, 0.7, 8, rgb([0.86, 0.46, 0.42]), rgb([0.96, 0.86, 0.66]));
    // open rear entrance with a step and a pair of flags
    m.cube(f.at(0.0, 1.15, 2.37), Vec3::new(0.42, 0.36, 0.02), rgb([0.22, 0.16, 0.18]));
    m.cube(f.at(0.0, 0.42, 2.58), Vec3::new(0.45, 0.03, 0.16), rgb(steel));
    for sx in [-1.0f32, 1.0] {
        m.cube(f.at(sx * 0.70, 1.00, 2.37), Vec3::new(0.10, 0.14, 0.02), rgb([0.80, 0.14, 0.14]));
        m.beam(f.p(sx * 0.9, 2.1, 2.3), f.p(sx * 0.9, 2.75, 2.3), 0.025, rgb(chrome));
        m.tri(f.p(sx * 0.9, 2.75, 2.3), f.p(sx * 0.9, 2.52, 2.3), f.p(sx * 0.9, 2.63, 2.66), rgb(PASTELS[(v + 3) % 6]));
    }
}
