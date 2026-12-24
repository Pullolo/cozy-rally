//! What stands on the horizon: cumulus clouds (Low / High; Max draws its own in the sky
//! shader), three layers of hills beyond the terrain, and the odd landmark.
use super::mesh::{mix, rgb, shade, MeshBuilder};
use macroquad::math::{Mat4, Vec3};
use rally_core::biome::{Biome, BiomeStyle};
use rally_core::noise;
use rally_core::rng::{hash2, Rng};
use rally_core::track::Track;
use std::f32::consts::{PI, TAU};

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smooth-shaded puff (sphere with radial normals) for fluffy clouds
fn puff(m: &mut MeshBuilder, c: Vec3, s: Vec3, col: impl Fn(Vec3) -> [u8; 4], flat_bottom: f32) {
    let rings = 5;
    let segs = 9;
    let mut pts = Vec::new();
    for r in 0..=rings {
        let phi = r as f32 / rings as f32 * PI;
        let mut row = Vec::new();
        for k in 0..segs {
            let th = k as f32 / segs as f32 * TAU;
            let d = Vec3::new(phi.sin() * th.cos(), phi.cos(), phi.sin() * th.sin());
            let mut p = d * s;
            p.y = p.y.max(-s.y * flat_bottom);
            let nn = Vec3::new(d.x / s.x, d.y / s.y, d.z / s.z).normalize();
            row.push((c + p, nn));
        }
        pts.push(row);
    }
    for r in 0..rings {
        for k in 0..segs {
            let t = (k + 1) % segs;
            let v = [pts[r][k], pts[r][t], pts[r + 1][t], pts[r + 1][k]];
            let cv = |i: usize| (v[i].0, v[i].1, col(v[i].0));
            if r > 0 {
                m.tri_smooth([cv(0), cv(2), cv(1)]);
            }
            if r + 1 < rings {
                m.tri_smooth([cv(0), cv(3), cv(2)]);
            }
        }
    }
}

/// Fair-weather cumulus: heaps of puffs on a common flat base, piled highest in the middle
pub fn clouds_mesh(track: &Track, st: &BiomeStyle) -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let mut rng = Rng::new(track.params.seed ^ 0xC10D);
    let r = 800.0;
    let count = match track.biome {
        Biome::Desert => 9,
        Biome::Autumn | Biome::Philippines => 17,
        _ => 14,
    };
    for _ in 0..count {
        let a = rng.range(0.0, 6.28);
        let el: f32 = rng.range(0.07, 0.42);
        let dist = r * rng.range(0.75, 1.0);
        let c = Vec3::new(el.cos() * a.cos(), el.sin(), el.cos() * a.sin()) * dist;
        let size = rng.range(0.55, 1.25) * (0.6 + el);
        let tangent = Vec3::new(-a.sin(), 0.0, a.cos());
        let inward = Vec3::new(-a.cos(), 0.0, -a.sin());
        // haze: low clouds melt into the horizon colour
        let haze = smoothstep(0.35, 0.05, el) * 0.5;
        let white = mix([1.0, 0.995, 0.98], st.sky_horizon, haze);
        let belly = mix(mix([0.80, 0.85, 0.95], st.sky_top, 0.10), st.sky_horizon, haze * 0.7);
        let half = rng.range(48.0, 92.0) * size;
        let tall = rng.range(0.55, 1.15);
        let top = half * tall;
        let base_y = c.y;
        let tint = |p: Vec3| rgb(mix(belly, white, smoothstep(base_y - top * 0.05, base_y + top * 0.55, p.y)));
        // a row along the base, then smaller heaps climbing towards the middle
        for (row, n) in [(0usize, 5usize), (1, 3), (2, 2)] {
            for k in 0..n {
                let t = if n > 1 { (k as f32 / (n - 1) as f32 - 0.5) * 2.0 } else { 0.0 };
                let spread = [1.0, 0.55, 0.22][row];
                let rad = half * [0.40, 0.34, 0.26][row] * (1.0 - t.abs() * [0.42, 0.25, 0.1][row]) * rng.range(0.86, 1.18);
                let up = top * [0.10, 0.42, 0.78][row] * (1.0 - t.abs() * 0.3);
                let center = c + tangent * (t * spread * half + rng.range(-0.08, 0.08) * half) + inward * (rng.range(-0.15, 0.25) * half) + Vec3::Y * up;
                puff(&mut m, center, Vec3::new(rad * 1.15, rad * 0.84, rad), tint, if row == 0 { 0.25 } else { 1.0 });
            }
        }
    }
    m
}

/// The outline of the terrain: hills follow its rectangle, not a circle. (A circle sized from
/// the longer side left the corners of long point-to-point stages OUTSIDE the ring: a stage
/// starting near a corner then looked straight at the inner wall of the hills.)
struct Outline {
    center: Vec3,
    hx: f32,
    hz: f32,
}

impl Outline {
    fn new(track: &Track) -> Outline {
        let hf = &track.terrain;
        let size = hf.size();
        Outline { center: Vec3::new(hf.origin.x + size.x * 0.5, 0.0, hf.origin.y + size.y * 0.5), hx: size.x * 0.5 * 1.02, hz: size.y * 0.5 * 1.02 }
    }

    /// Distance from the centre to the terrain edge in direction `a`
    fn edge(&self, a: f32) -> f32 {
        let (c, s) = (a.cos().abs().max(1e-4), a.sin().abs().max(1e-4));
        (self.hx / c).min(self.hz / s)
    }
}

/// Facet turned towards the viewer in the middle of the map
fn facet(m: &mut MeshBuilder, center: Vec3, p: [Vec3; 3], col: [f32; 3]) {
    let mut n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
    let to = (center - p[0]) * Vec3::new(1.0, 0.0, 1.0);
    if n.dot(to.normalize_or_zero() + Vec3::Y) < 0.0 {
        n = -n;
    }
    m.tri_n(p[0], p[1], p[2], n, rgb(col));
}

const SEGS: usize = 132;
const ROWS: usize = 5;

/// Layered distant hills/mountains with baked aerial perspective (farther = paler): faceted
/// slopes that catch the sun, with trees along the nearest ones.
pub fn hills_mesh(track: &Track, st: &BiomeStyle) -> MeshBuilder {
    let hf = &track.terrain;
    let out = Outline::new(track);
    let center = out.center;
    let mut m = MeshBuilder::new();
    let seed = track.params.seed as u32 + 11;
    let haze = mix(st.fog, st.sky_horizon, 0.5);
    let layers: [(f32, f32, f32, f32, f32); 3] = [
        // (distance beyond the terrain, height scale, haze amount, noise freq, slope width)
        (420.0, 5.5, 0.42, 2.5, 170.0),
        (230.0, 3.4, 0.22, 3.4, 120.0),
        (70.0, 1.6, 0.06, 5.0, 60.0),
    ];
    let far_c = match track.biome {
        Biome::Snow => [0.80, 0.84, 0.95],
        // far forested ridges fading to violet in the haze
        Biome::Taiga => [0.42, 0.46, 0.60],
        // far birch woods: a pinkish-grey haze of bare twigs over white
        Biome::BirchForest => [0.66, 0.62, 0.70],
        Biome::Desert => mix(st.cliff, [0.9, 0.6, 0.5], 0.3),
        // granite domes, dusty mauve in the haze
        Biome::CottonSavanna => [0.66, 0.56, 0.54],
        Biome::Autumn => [0.62, 0.48, 0.52],
        // bare pale limestone islands and mountains (Pag, Velebit) in the sea haze
        Biome::Croatia => [0.74, 0.73, 0.70],
        // jungle-covered mountains, blue in the humid air
        Biome::Philippines | Biome::RiceTerraces => [0.26, 0.46, 0.50],
        _ => [0.42, 0.55, 0.62],
    };
    // Croatian Coast: where the terrain's edge lies under the sea the hills become a chain of
    // islands rising from the water; where it is mountain they carry the mountain on.
    // Per ring vertex: how much it is land (0 sea .. 1 land) and the terrain edge height.
    let croatia = track.biome == Biome::Croatia;
    let water = track.water_level.unwrap_or(0.0);
    let angle = |i: f32| i / SEGS as f32 * TAU;
    let (landness, edge_h): (Vec<f32>, Vec<f32>) = if croatia {
        let raw: Vec<(f32, f32)> = (0..SEGS)
            .map(|i| {
                let a = angle(i as f32);
                let d = Vec3::new(a.cos(), 0.0, a.sin());
                let mut h = f32::MIN;
                for k in [0.9f32, 0.95, 0.99] {
                    let p = center + d * out.edge(a) / 1.02 * k;
                    h = h.max(hf.height(p.x, p.z));
                }
                (smoothstep(water + 1.0, water + 10.0, h), h.max(water))
            })
            .collect();
        // smoothed round the ring so coast and mountain fade into each other
        (0..SEGS)
            .map(|i| {
                let (mut l, mut e) = (0.0, 0.0);
                for k in -5i32..=5 {
                    let r = raw[(i as i32 + k).rem_euclid(SEGS as i32) as usize];
                    l += r.0;
                    e += r.1;
                }
                (l / 11.0, e / 11.0)
            })
            .unzip()
    } else {
        (Vec::new(), Vec::new())
    };
    // snow on the far peaks where it belongs
    let snowy_far = matches!(track.biome, Biome::Meadow | Biome::Autumn | Biome::Forest | Biome::Taiga | Biome::BirchForest);
    for (li, &(dist, hs, hz, freq, width)) in layers.iter().enumerate() {
        m.begin_chunk();
        let lseed = seed + li as u32 * 31;
        let h_at = |a: f32| -> f32 {
            let n = noise::fbm(a.cos() * freq + 10.0, a.sin() * freq + 10.0, 4, lseed) * 0.5 + 0.5;
            let ridged = 1.0 - (noise::fbm(a.cos() * freq * 1.7 + 3.0, a.sin() * freq * 1.7, 3, lseed + 5)).abs();
            let mut h = (n * 0.7 + ridged * 0.3) * st.hill_amp * hs;
            if track.biome == Biome::Desert && li == 1 {
                // mesas: flat tops
                h = (h / 26.0).round() * 26.0 + h * 0.15;
            }
            h + 8.0
        };
        // (top height, bottom height) of the ring at vertex i (Croatian Coast)
        let coast_h = |fi: f32, a: f32| -> (f32, f32) {
            let (i, j, t) = (fi as usize % SEGS, (fi as usize + 1) % SEGS, fi.fract());
            let land = landness[i] + (landness[j] - landness[i]) * t;
            let edge = edge_h[i] + (edge_h[j] - edge_h[i]) * t;
            // islands: long humps with open sea between them; none on the nearest layer
            let n = noise::fbm(a.cos() * freq * 0.9 + 50.0, a.sin() * freq * 0.9, 3, lseed + 77);
            let (thr, tall) = [(-0.1, 0.22), (0.0, 0.26), (9.0, 0.0)][li];
            let isl = smoothstep(thr, thr + 0.3, n);
            let island = isl * (0.35 + 0.65 * (1.0 - (noise::fbm(a.cos() * freq * 3.0, a.sin() * freq * 3.0, 2, lseed + 9)).abs())) * st.hill_amp * hs * tall;
            let h_sea = water - 3.0 + (island + 3.0) * isl;
            let h_land = edge + (h_at(a) - 8.0) * 0.9 + 6.0;
            let top = h_sea + (h_land - h_sea) * land;
            let bottom = (water - 3.0) + (edge - 8.0 - (water - 3.0)) * land;
            (top, bottom)
        };
        // a point on the slope: `fi` round the ring, `t` 0 foot .. 1 ridge
        let slope = |fi: f32, t: f32| -> Vec3 {
            let a = angle(fi);
            let d = Vec3::new(a.cos(), 0.0, a.sin());
            let (h, b) = if croatia { coast_h(fi, a) } else { (h_at(a), -30.0) };
            // spurs and gullies running down the slope
            let spur = noise::fbm(a.cos() * freq * 7.0 + t * 1.3, a.sin() * freq * 7.0 - t * 0.9, 2, lseed + 17) * (PI * t).sin();
            let r = out.edge(a) + dist - width * (1.0 - t) - spur * width * 0.42;
            center + d * r + Vec3::Y * (b + (h - b) * (t.powf(0.92) + spur * 0.10))
        };
        let base = match (li, track.biome) {
            // taiga: dark spruce-covered hills dusted with snow, all the way to the horizon
            (1, Biome::Taiga) => mix(far_c, st.leaves[0], 0.4),
            (_, Biome::Taiga) if li > 1 => mix(st.leaves[0], st.ground_a, 0.25),
            // birch woods to the horizon: mauve twig haze over the snow
            (1, Biome::BirchForest) => mix(far_c, st.leaves[0], 0.3),
            (_, Biome::BirchForest) if li > 1 => mix(st.leaves[0], st.ground_a, 0.45),
            (0, _) => far_c,
            (1, _) => mix(far_c, st.ground_a, 0.45),
            _ => mix(st.ground_a, st.leaves[0], 0.35),
        };
        let snow = track.biome == Biome::Snow || (li == 0 && snowy_far);
        let tone = |p: Vec3, t: f32, i: usize, row: usize| -> [f32; 3] {
            let speck = 0.92 + 0.16 * hash2(i as i32, row as i32 * 7 + li as i32, lseed);
            let mut c = shade(mix(shade(base, 0.82), base, t), speck);
            if li == 0 && snow {
                let line = smoothstep(st.hill_amp * hs * 0.55, st.hill_amp * hs * 0.85, p.y);
                c = mix(c, [0.97, 0.97, 1.0], line * 0.9);
            }
            mix(c, haze, hz + 0.06 * (1.0 - t))
        };
        let grid: Vec<Vec<Vec3>> = (0..=ROWS).map(|row| (0..SEGS).map(|i| slope(i as f32 + 0.5 * (row % 2) as f32, row as f32 / ROWS as f32)).collect()).collect();
        for row in 0..ROWS {
            let t = (row as f32 + 0.5) / ROWS as f32;
            for i in 0..SEGS {
                let j = (i + 1) % SEGS;
                let (lo, hi) = (&grid[row], &grid[row + 1]);
                let tris = if row % 2 == 0 { [[lo[i], hi[i], lo[j]], [hi[i], hi[j], lo[j]]] } else { [[lo[i], hi[i], hi[j]], [lo[i], hi[j], lo[j]]] };
                for (k, tri) in tris.into_iter().enumerate() {
                    let c = tone((tri[0] + tri[1] + tri[2]) / 3.0, t, i * 2 + k, row);
                    facet(&mut m, center, tri, c);
                }
            }
        }
        if li == 2 {
            ridge_trees(&mut m, track, st, seed, haze, &slope, |fi| if croatia { landness[fi as usize % SEGS] } else { 1.0 });
        }
    }
    if track.biome == Biome::Philippines {
        volcano(&mut m, track, st, &out, haze);
    }
    m
}

/// Trees on the nearest hills, so the terrain's edge runs on into wooded slopes
fn ridge_trees(m: &mut MeshBuilder, track: &Track, st: &BiomeStyle, seed: u32, haze: [f32; 3], slope: &impl Fn(f32, f32) -> Vec3, land: impl Fn(f32) -> f32) {
    let (count, conifer) = match track.biome {
        Biome::Desert => return,
        Biome::CottonSavanna => (90, false),
        Biome::Snow | Biome::Taiga | Biome::Forest => (620, true),
        Biome::Croatia | Biome::Coast => (300, false),
        _ => (460, false),
    };
    let mut rng = Rng::new(seed as u64 ^ 0x7EE5);
    m.begin_chunk();
    for k in 0..count {
        let (fi, t) = (rng.range(0.0, SEGS as f32), rng.range(0.25f32, 1.0).sqrt());
        if land(fi) < 0.7 {
            continue;
        }
        let p = slope(fi, t);
        let s = rng.range(4.0, 7.5);
        let c = mix(shade(st.leaves[if k % 5 == 0 { 1 } else { 0 }], rng.range(0.82, 1.12)), haze, 0.10);
        if conifer {
            let c = if track.biome == Biome::Forest { c } else { mix(c, [0.92, 0.94, 1.0], 0.28) };
            m.frustum(Mat4::from_translation(p + Vec3::Y * s), s * 0.55, 0.0, s * 1.25, 5, rgb(c), rgb(shade(c, 0.8)));
        } else {
            m.blob(Mat4::from_translation(p + Vec3::Y * s * 0.35) * Mat4::from_rotation_y(fi * 9.0), Vec3::new(s, s * 0.82, s), 3, 6, rgb(c));
        }
    }
}

/// A perfect cone of a volcano (in the spirit of Mayon) with a wisp of steam, ahead of the
/// start line where everybody gets to see it
fn volcano(m: &mut MeshBuilder, track: &Track, st: &BiomeStyle, out: &Outline, haze: [f32; 3]) {
    let s0 = &track.samples[track.start_index().min(track.samples.len() - 1)];
    let ahead = s0.pos + Vec3::new(s0.tangent.x, 0.0, s0.tangent.z).normalize_or(Vec3::X) * 6000.0 - out.center;
    let a0 = ahead.z.atan2(ahead.x) + 0.16;
    let d = Vec3::new(a0.cos(), 0.0, a0.sin());
    // about the same size in the sky on short and long stages, within the far plane (2200 m)
    let near = out.edge(a0);
    let h = (0.30 * (near + 300.0)).clamp(300.0, 480.0);
    let r = h * 1.6;
    let foot = out.center + d * (near + r * 0.72 + 90.0) - Vec3::Y * 20.0;
    let seed = track.params.seed as u32 ^ 0x3A40;
    const SIDES: usize = 40;
    let rings = [1.0f32, 0.78, 0.60, 0.45, 0.33, 0.23, 0.15, 0.09, 0.05];
    let pt = |k: usize, i: usize| {
        let u = rings[k];
        let a = (i as f32 + 0.5 * (k % 2) as f32) / SIDES as f32 * TAU;
        // gullies cut by lahars, deepest halfway up
        let cut = noise::fbm(a.cos() * 5.0, a.sin() * 5.0 + u, 2, seed) * 0.10 * (PI * u).sin();
        let rr = r * u * (1.0 + cut);
        // the famous concave profile
        foot + Vec3::new(a.cos() * rr, h * (1.0 - u).powf(2.15), a.sin() * rr)
    };
    m.begin_chunk();
    for k in 0..rings.len() - 1 {
        for i in 0..SIDES {
            let j = (i + 1) % SIDES;
            let t = 1.0 - rings[k];
            let (a, b, c, e) = (pt(k, i), pt(k, j), pt(k + 1, i), pt(k + 1, j));
            let tris = if k % 2 == 0 { [[a, c, b], [c, e, b]] } else { [[a, c, e], [a, e, b]] };
            for (q, tri) in tris.into_iter().enumerate() {
                let h01 = hash2(i as i32 * 2 + q as i32, k as i32, seed);
                // forest, then bare slate-blue rock, ash-pale round the crater
                let c = mix(mix(shade(st.leaves[0], 0.95), [0.36, 0.36, 0.42], smoothstep(0.30, 0.62, t + (h01 - 0.5) * 0.18)), [0.66, 0.62, 0.64], smoothstep(0.80, 0.97, t + (h01 - 0.5) * 0.1));
                facet(m, out.center, tri, mix(shade(c, 0.86 + 0.16 * h01), haze, 0.04));
            }
        }
    }
    // steam drifting off the summit
    let top = foot + Vec3::Y * h;
    let side = Vec3::new(-d.z, 0.0, d.x);
    let white = mix([1.0, 0.99, 0.98], haze, 0.12);
    for k in 0..7 {
        let t = k as f32 / 6.0;
        let s = 13.0 + 26.0 * t;
        let p = top + Vec3::Y * (2.0 + 58.0 * t.powf(0.7)) + side * (120.0 * t * t + 8.0 * (k % 2) as f32);
        puff(m, p, Vec3::new(s * 1.3, s * 0.8, s), |_| rgb(white), 1.0);
    }
}
