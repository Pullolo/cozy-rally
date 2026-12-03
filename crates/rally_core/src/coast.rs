//! Croatian Coast: hills that go down to the sea.
//!
//! The land is shaped relative to the road, so every stretch of it hangs on a hillside above
//! the sea, like the coast roads of a real Croatian rally: on one side the ground falls in a
//! long karst slope to coves and pebble beaches, on the other it climbs into limestone
//! mountains. Loops keep the sea outside (the road circles a mountain, open sea all round);
//! stages keep it on the outside of their overall bend.
//!
//! `CoastField` is a coarse grid (10 m) holding, per cell, which side of the nearest road
//! stretch it lies on (smoothed, so hairpins blend instead of tearing) and that stretch's
//! height. `shape` turns the biome's natural karst height into the coastal terrain; the track
//! generators then blend it into the road as for every other biome.
use crate::noise;
use glam::Vec2;

/// How far the sea lies below the lowest point of the road (m)
pub const SEA_BELOW_ROAD: f32 = 34.0;

pub struct CoastField {
    origin: Vec2,
    cell: f32,
    nx: usize,
    nz: usize,
    /// +1 mountain side, -1 sea side, smoothed across hairpins
    side: Vec<f32>,
    /// height of the nearest road stretch (smoothed)
    road_h: Vec<f32>,
    /// distance to the nearest road sample
    dist: Vec<f32>,
    water: f32,
    seed: u32,
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Separable box blur (radius r cells) of a row-major grid, `passes` times
fn blur(v: &mut [f32], nx: usize, nz: usize, r: usize, passes: usize) {
    let mut tmp = v.to_vec();
    for _ in 0..passes {
        for z in 0..nz {
            for x in 0..nx {
                let (a, b) = (x.saturating_sub(r), (x + r).min(nx - 1));
                let s: f32 = (a..=b).map(|k| v[z * nx + k]).sum();
                tmp[z * nx + x] = s / (b - a + 1) as f32;
            }
        }
        for z in 0..nz {
            for x in 0..nx {
                let (a, b) = (z.saturating_sub(r), (z + r).min(nz - 1));
                let s: f32 = (a..=b).map(|k| tmp[k * nx + x]).sum();
                v[z * nx + x] = s / (b - a + 1) as f32;
            }
        }
    }
}

impl CoastField {
    /// `pts`/`elev`: the road centre line and its heights; `water`: sea level.
    pub fn build(pts: &[Vec2], elev: &[f32], closed: bool, min: Vec2, max: Vec2, water: f32, seed: u32) -> CoastField {
        let n = pts.len();
        let cell = 10.0;
        let nx = ((max.x - min.x) / cell).ceil() as usize + 1;
        let nz = ((max.y - min.y) / cell).ceil() as usize + 1;
        let right = |i: usize| -> Vec2 {
            let (a, b) = if closed { (pts[(i + n - 1) % n], pts[(i + 1) % n]) } else { (pts[i.saturating_sub(1)], pts[(i + 1).min(n - 1)]) };
            let t = (b - a).normalize_or_zero();
            Vec2::new(-t.y, t.x)
        };
        // the sea lies on the outer side: the side of the road facing away from the centroid
        let c = pts.iter().fold(Vec2::ZERO, |a, p| a + *p) / n.max(1) as f32;
        let outer: f32 = (0..n).step_by(4).map(|i| (pts[i] - c).dot(right(i)).signum()).sum();
        let sea_right = outer >= 0.0;

        // nearest road sample per cell: seeded near the road, then propagated (two sweeps each way)
        let mut idx = vec![u32::MAX; nx * nz];
        let mut d2 = vec![f32::MAX; nx * nz];
        let cpos = |x: usize, z: usize| Vec2::new(min.x + x as f32 * cell, min.y + z as f32 * cell);
        for (k, p) in pts.iter().enumerate() {
            let cx = ((p.x - min.x) / cell).round() as isize;
            let cz = ((p.y - min.y) / cell).round() as isize;
            for z in cz - 2..=cz + 2 {
                for x in cx - 2..=cx + 2 {
                    if x < 0 || z < 0 || x >= nx as isize || z >= nz as isize {
                        continue;
                    }
                    let i = z as usize * nx + x as usize;
                    let d = cpos(x as usize, z as usize).distance_squared(*p);
                    if d < d2[i] {
                        d2[i] = d;
                        idx[i] = k as u32;
                    }
                }
            }
        }
        let fwd: [(isize, isize); 4] = [(-1, 0), (-1, -1), (0, -1), (1, -1)];
        for _ in 0..2 {
            for dir in [1isize, -1] {
                let zs: Vec<usize> = if dir > 0 { (0..nz).collect() } else { (0..nz).rev().collect() };
                let xs: Vec<usize> = if dir > 0 { (0..nx).collect() } else { (0..nx).rev().collect() };
                for &z in &zs {
                    for &x in &xs {
                        let i = z * nx + x;
                        let here = cpos(x, z);
                        for (dx, dz) in fwd {
                            let (ox, oz) = (x as isize + dx * dir, z as isize + dz * dir);
                            if ox < 0 || oz < 0 || ox >= nx as isize || oz >= nz as isize {
                                continue;
                            }
                            let k = idx[oz as usize * nx + ox as usize];
                            if k == u32::MAX {
                                continue;
                            }
                            let d = here.distance_squared(pts[k as usize]);
                            if d < d2[i] {
                                d2[i] = d;
                                idx[i] = k;
                            }
                        }
                    }
                }
            }
        }
        let mut side = vec![0.0; nx * nz];
        let mut road_h = vec![0.0; nx * nz];
        let mut dist = vec![0.0; nx * nz];
        for z in 0..nz {
            for x in 0..nx {
                let i = z * nx + x;
                let k = idx[i].min(n as u32 - 1) as usize;
                let lat = (cpos(x, z) - pts[k]).dot(right(k));
                let s = (lat / 12.0).clamp(-1.0, 1.0);
                side[i] = if sea_right { -s } else { s };
                road_h[i] = elev[k];
                dist[i] = d2[i].sqrt();
            }
        }
        blur(&mut side, nx, nz, 3, 3);
        blur(&mut road_h, nx, nz, 3, 2);
        CoastField { origin: min, cell, nx, nz, side, road_h, dist, water, seed }
    }

    /// Bilinear (side, road height, distance to the road) at a point
    fn sample(&self, x: f32, z: f32) -> (f32, f32, f32) {
        let gx = ((x - self.origin.x) / self.cell).clamp(0.0, (self.nx - 1) as f32);
        let gz = ((z - self.origin.y) / self.cell).clamp(0.0, (self.nz - 1) as f32);
        let ix = (gx.floor() as usize).min(self.nx - 2);
        let iz = (gz.floor() as usize).min(self.nz - 2);
        let (fx, fz) = (gx - ix as f32, gz - iz as f32);
        let bl = |v: &[f32]| {
            let d = |x: usize, z: usize| v[z * self.nx + x];
            let a = d(ix, iz) + (d(ix + 1, iz) - d(ix, iz)) * fx;
            let b = d(ix, iz + 1) + (d(ix + 1, iz + 1) - d(ix, iz + 1)) * fx;
            a + (b - a) * fz
        };
        (bl(&self.side), bl(&self.road_h), bl(&self.dist))
    }

    /// The coastal terrain height at (x, z) from the biome's natural karst height `nat`
    pub fn shape(&self, nat: f32, x: f32, z: f32) -> f32 {
        let (side, rh, d) = self.sample(x, z);
        let seed = self.seed;
        let land = smoothstep(-0.45, 0.45, side);
        // the karst relief, measured from the road
        let rel = nat - rh;
        // coves and headlands along the shore
        let wob = noise::fbm(x * 0.007, z * 0.007, 2, seed + 7);
        // mountain side: a steep rocky hillside straight off the verge (the road is cut into
        // it), then the limestone ridges climbing on behind
        // tall cliffs on some stretches, lower terraced slopes (where the villages sit) on others
        let tall = smoothstep(-0.25, 0.2, noise::fbm(x * 0.005 + 3.0, z * 0.005, 2, seed + 5));
        let cut = 7.0 + 30.0 * tall + 5.0 * noise::fbm(x * 0.02, z * 0.02, 2, seed + 9);
        let ridge = 44.0 + 30.0 * noise::fbm(x * 0.004 + 9.0, z * 0.004, 2, seed + 3);
        // broken rock: ledges and buttresses on the cut face
        let rough = noise::fbm(x * 0.07, z * 0.07, 3, seed + 11) * 5.0 * smoothstep(12.0, 40.0, d);
        let h_land = rh + cut * smoothstep(6.0, 36.0, d) + ridge * smoothstep(30.0, 300.0, d + wob * 30.0) + rel * smoothstep(10.0, 60.0, d) * 0.55 + rough;
        // (never sinking under the sea: no lakes up in the karst)
        let h_land = h_land.max(self.water + 3.0);
        // sea side: a steep fall from under the guardrail straight down to the water, a rocky
        // shore, then the deep sea; coves where the fall runs out further
        let above = (rh - self.water).max(4.0);
        let run = (above * 1.15).clamp(40.0, 150.0) * (1.0 + 0.35 * wob);
        let t = ((d - 7.0) / run).clamp(0.0, 1.0);
        let fall = 0.25 * t * t * (3.0 - 2.0 * t) + 0.75 * (1.0 - (1.0 - t) * (1.0 - t));
        let floor = self.water - 14.0;
        let rough = noise::fbm(x * 0.07, z * 0.07, 3, seed + 13) * 4.0 * t * (1.0 - t) * 4.0;
        let h_sea = rh + (floor - rh) * fall + rel * 0.25 * t * (1.0 - t) + rough;
        if land <= 0.0 {
            return h_sea;
        }
        if land >= 1.0 {
            return h_land;
        }
        h_sea + (h_land - h_sea) * land
    }
}
