//! Static world geometry built from a Track: painted terrain, road, start/checkpoint
//! structures, props (with baked ground AO), ground detail (grass tufts, flowers, pebbles),
//! stylised water, sky dome + clouds and layered distant hills. Also the per-biome look
//! (colour grade) and the scene draw passes (shadow casters / opaque / transparent).
use super::gpu::{DrawParams, Environment, Gpu, GpuMesh, Material, View};
use super::mesh::{mix, rgb, rgba, shade, sway, MeshBuilder, MeshChunk, Vertex};
use super::post::Grade;
use crate::models;
use macroquad::math::{Mat4, Quat, Vec3};
use rally_core::biome::{Biome, BiomeStyle};
use rally_core::noise;
use rally_core::rng::{hash2, Rng};
use rally_core::surface::Surface;
use rally_core::track::{PropKind, Track, SHOULDER};
use std::collections::HashMap;

static SCENE_KEY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub struct Scene {
    /// terrain tiles with distance LOD
    pub terrain: TerrainSet,
    /// road surface decals (drawn with a depth bias, no shadow casting)
    pub road: GpuMesh,
    /// start arch, balloons, checkpoint flags
    pub structures: GpuMesh,
    /// props in spatial tiles with far LOD
    pub props: Vec<PropTile>,
    /// grass tufts / flowers / pebbles near the road (distance culled)
    pub detail: GpuMesh,
    pub water: Option<GpuMesh>,
    pub sky: GpuMesh,
    pub clouds: GpuMesh,
    pub hills: GpuMesh,
    /// ground beyond the terrain edge (dry biomes only)
    pub apron: Option<GpuMesh>,
    pub env: Environment,
    pub sky_top: [f32; 3],
    pub sky_horizon: [f32; 3],
    pub water_level: Option<f32>,
    pub water_shallow: [f32; 3],
    /// How much of the sky's zenith blue the water mirrors (0 horizon .. 1 zenith)
    pub water_sky: f32,
    pub grade: Grade,
    pub biome: Biome,
    pub time_of_day: TimeOfDay,
    /// unique per built scene (tells cached render targets apart)
    pub key: u64,
}

/// Draw distance for ground detail (metres)
pub const DETAIL_DIST: f32 = 85.0;
const ROAD_BIAS: f32 = 6e-6;

fn n3(v: [f32; 3]) -> Vec3 {
    Vec3::from(v).normalize()
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Per-biome cozy colour grade
pub fn grade_for(biome: Biome) -> Grade {
    let d = Grade::default();
    match biome {
        Biome::Meadow => Grade { lift: [0.96, 0.97, 1.04], gain: [1.04, 1.01, 0.95], saturation: 1.08, warmth: 0.6, ..d },
        Biome::Autumn => Grade { lift: [0.98, 0.94, 1.02], gain: [1.05, 0.99, 0.92], saturation: 1.05, warmth: 0.9, bloom: 1.0, softness: 0.25, ..d },
        Biome::Snow => Grade { lift: [0.95, 0.96, 1.06], gain: [1.03, 1.0, 0.97], saturation: 1.04, contrast: 1.06, warmth: 0.35, threshold: 0.94, knee: 0.35, ..d },
        Biome::Desert => Grade { lift: [0.98, 0.95, 1.03], gain: [1.04, 1.0, 0.94], saturation: 1.02, warmth: 0.7, threshold: 0.9, knee: 0.45, ..d },
        Biome::Coast => Grade { lift: [0.95, 0.98, 1.05], gain: [1.04, 1.01, 0.96], saturation: 1.1, warmth: 0.45, ..d },
        // cool, slightly misty mountain woods
        Biome::Forest => Grade { lift: [0.96, 0.98, 1.03], gain: [1.03, 1.02, 0.97], saturation: 1.0, warmth: 0.45, softness: 0.2, ..d },
        // golden-hour winter: warm sunlit snow, lilac shade, soft glow round the low sun
        Biome::Taiga => Grade { lift: [0.96, 0.95, 1.05], gain: [1.05, 1.0, 0.95], saturation: 1.06, contrast: 1.05, warmth: 0.6, threshold: 0.92, knee: 0.4, softness: 0.15, ..d },
        // bright summer: golden fields, clear blue
        Biome::Poland => Grade { lift: [0.96, 0.97, 1.04], gain: [1.05, 1.01, 0.94], saturation: 1.1, warmth: 0.55, ..d },
        // lush tropical: rich greens, warm soft light
        Biome::Philippines => Grade { lift: [0.96, 0.98, 1.03], gain: [1.05, 1.02, 0.94], saturation: 1.14, warmth: 0.6, softness: 0.12, ..d },
        // fresh mountain greens, a soft misty glow
        Biome::RiceTerraces => Grade { lift: [0.96, 0.98, 1.04], gain: [1.04, 1.03, 0.95], saturation: 1.14, warmth: 0.45, softness: 0.18, ..d },
        // warm and golden, red earth glowing, a soft dusty bloom round the sun
        Biome::CottonSavanna => Grade { lift: [0.98, 0.96, 1.03], gain: [1.06, 1.0, 0.92], saturation: 1.03, warmth: 0.75, threshold: 0.9, knee: 0.45, softness: 0.12, ..d },
        // Adriatic summer: crisp, clear light, a deep blue sea, warm white stone
        Biome::Croatia => Grade { lift: [0.95, 0.97, 1.05], gain: [1.05, 1.02, 0.95], saturation: 1.1, contrast: 1.04, warmth: 0.3, ..d },
        // a soft white winter afternoon: warm light on the snow, lilac shade, a gentle glow
        Biome::BirchForest => Grade { lift: [0.96, 0.96, 1.05], gain: [1.05, 1.0, 0.96], saturation: 1.05, contrast: 1.04, warmth: 0.55, threshold: 0.93, knee: 0.4, softness: 0.2, ..d },
    }
}

// ---------------------------------------------------------------------------------- mood

/// Time of day for a track. Picked per seed (about one track in three is golden hour);
/// `COZY_TOD=day|golden` overrides for testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeOfDay {
    Day,
    Golden,
    /// Sunset (event races): the sun on the horizon, a pink-violet sky
    Sunset,
    /// Night race (TrackParams::night): moonlight, stars, headlights
    Night,
}

pub fn time_of_day(track: &Track) -> TimeOfDay {
    if track.params.night {
        return TimeOfDay::Night;
    }
    match std::env::var("COZY_TOD").ok().as_deref() {
        Some("day") => return TimeOfDay::Day,
        Some("golden") => return TimeOfDay::Golden,
        Some("sunset") => return TimeOfDay::Sunset,
        _ => {}
    }
    // event races pick their own light (the event of the day varies it)
    if let Some(sp) = rally_core::special::of_params(&track.params) {
        return match sp.look {
            rally_core::special::Look::Golden => TimeOfDay::Golden,
            rally_core::special::Look::Sunset => TimeOfDay::Sunset,
            rally_core::special::Look::Day => TimeOfDay::Day,
        };
    }
    // autumn is already a warm late-afternoon palette
    if track.biome != Biome::Autumn && hash2(track.params.seed as i32, 913, 77) < 0.33 { TimeOfDay::Golden } else { TimeOfDay::Day }
}

/// The biome palette adjusted for the time of day (sky, sun, fog, ambient).
pub fn look_for(track: &Track, tod: TimeOfDay) -> BiomeStyle {
    let mut st = track.style.clone();
    if tod == TimeOfDay::Golden {
        let d = Vec3::from(st.sun_dir).normalize();
        let flat = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
        let low = (flat * 0.93 + Vec3::Y * 0.36).normalize();
        st.sun_dir = low.to_array();
        st.sun_color = [1.18, 0.84, 0.58];
        st.sky_top = mix(st.sky_top, [0.42, 0.50, 0.78], 0.5);
        st.sky_horizon = mix(st.sky_horizon, [1.0, 0.80, 0.62], 0.65);
        st.fog = mix(st.fog, [0.98, 0.80, 0.66], 0.6);
        st.ambient = mix(st.ambient, [0.50, 0.44, 0.52], 0.6);
        st.fog_density *= 1.1;
    }
    if tod == TimeOfDay::Sunset {
        // the sun sits on the horizon: long shadows, peach light, a violet sky overhead
        let d = Vec3::from(st.sun_dir).normalize();
        let flat = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
        st.sun_dir = (flat * 0.985 + Vec3::Y * 0.17).normalize().to_array();
        st.sun_color = [1.28, 0.70, 0.44];
        st.sky_top = mix(st.sky_top, [0.36, 0.34, 0.66], 0.75);
        st.sky_horizon = mix(st.sky_horizon, [1.0, 0.64, 0.50], 0.85);
        st.fog = mix(st.fog, [0.98, 0.70, 0.60], 0.75);
        st.ambient = mix(st.ambient, [0.50, 0.38, 0.50], 0.7);
        st.fog_density *= 1.15;
    }
    if tod == TimeOfDay::Night {
        // a clear, cool moonlit night: the moon hangs fairly high opposite the old sun so
        // trees throw long soft moon shadows; the world beyond the headlights falls into a
        // deep blue that still shows silhouettes against a starry sky
        let d = Vec3::from(st.sun_dir).normalize();
        let flat = Vec3::new(-d.x, 0.0, -d.z).normalize_or_zero();
        st.sun_dir = (flat * 0.72 + Vec3::Y * 0.69).normalize().to_array();
        let snow = track.biome.is_snowy();
        // snow and sand reflect the moon: those nights are brighter
        let bright = match track.biome {
            Biome::Snow | Biome::Taiga | Biome::BirchForest => 1.6,
            Biome::Desert => 1.25,
            _ => 1.0,
        };
        st.sun_color = [0.12 * bright, 0.15 * bright, 0.27 * bright];
        st.ambient = [0.030 * bright, 0.038 * bright, 0.075 * bright];
        st.sky_top = [0.010, 0.016, 0.050];
        st.sky_horizon = if snow { [0.07, 0.10, 0.19] } else { [0.05, 0.07, 0.16] };
        st.fog = [0.020, 0.028, 0.065];
        st.fog_density = st.fog_density.max(0.0045) * 1.6;
        if track.biome == Biome::Taiga {
            // the aurora tints the snow and the sky low down a faint green
            st.sky_horizon = [0.05, 0.12, 0.15];
            st.ambient = [st.ambient[0], st.ambient[1] + 0.014, st.ambient[2] + 0.004];
        }
    }
    st
}

// ---------------------------------------------------------------------------------- terrain

/// Paints the ground: base palette, meadows, dirt patches, shade under tree clusters.
pub struct GroundPainter<'a> {
    track: &'a Track,
    seed: u32,
    /// tree canopy density on a 4 m grid
    canopy: HashMap<(i32, i32), f32>,
}

const CANOPY_CELL: f32 = 4.0;

impl<'a> GroundPainter<'a> {
    pub fn new(track: &'a Track) -> GroundPainter<'a> {
        let mut canopy: HashMap<(i32, i32), f32> = HashMap::new();
        for p in &track.props {
            let (w, r) = match p.kind {
                PropKind::Tree => (1.0, 3.2),
                PropKind::Pine => (0.9, 2.6),
                PropKind::TallTree => (1.0, 4.2),
                PropKind::Oak => (1.0, 5.5),
                PropKind::Spruce => (1.0, 3.0),
                PropKind::SnowSpruce => (1.0, 3.0),
                PropKind::SnowPine => (0.9, 2.8),
                PropKind::Palm => (0.5, 2.4),
                PropKind::Bush => (0.4, 1.6),
                PropKind::Acacia => (0.6, 3.6),
                PropKind::BlackPine => (0.8, 3.4),
                PropKind::Olive => (0.8, 2.6),
                PropKind::Cypress => (0.6, 1.1),
                PropKind::Baobab => (0.8, 4.5),
                // bare birch crowns: only a little blue shade on the snow
                PropKind::WinterBirch => (0.45, 2.6),
                _ => continue,
            };
            let r = r * p.scale;
            let c0 = ((p.pos.x - r) / CANOPY_CELL).floor() as i32;
            let c1 = ((p.pos.x + r) / CANOPY_CELL).floor() as i32;
            let r0 = ((p.pos.z - r) / CANOPY_CELL).floor() as i32;
            let r1 = ((p.pos.z + r) / CANOPY_CELL).floor() as i32;
            for cz in r0..=r1 {
                for cx in c0..=c1 {
                    let cc = Vec3::new((cx as f32 + 0.5) * CANOPY_CELL, 0.0, (cz as f32 + 0.5) * CANOPY_CELL);
                    let d = Vec3::new(p.pos.x, 0.0, p.pos.z).distance(cc);
                    let v = w * (1.0 - smoothstep(r * 0.4, r + CANOPY_CELL * 0.5, d));
                    if v > 0.0 {
                        *canopy.entry((cx, cz)).or_insert(0.0) += v;
                    }
                }
            }
        }
        GroundPainter { track, seed: track.params.seed as u32, canopy }
    }

    /// Rice terraces: (how much this is a paddy, how much of it is open water). The flat verge
    /// along the road is the road's own embankment, not a paddy.
    fn paddy_at(&self, x: f32, z: f32, ny: f32) -> (f32, f32) {
        let flat = smoothstep(0.978, 0.995, ny) * smoothstep(14.0, 24.0, self.track.road_distance(x, z));
        // most paddies are flooded (mirrors of the sky); some are green with young rice
        let water = smoothstep(-0.25, 0.05, noise::fbm(x * 0.045, z * 0.045, 2, self.seed + 91));
        (flat, water)
    }

    /// Gloss of the ground (0 matte): the flooded paddies of the rice terraces shine
    pub fn gloss(&self, x: f32, z: f32, ny: f32) -> f32 {
        if self.track.biome != Biome::RiceTerraces {
            return 0.0;
        }
        let (flat, water) = self.paddy_at(x, z, ny);
        flat * (0.25 + 0.75 * water)
    }

    fn canopy_at(&self, x: f32, z: f32) -> f32 {
        let cx = (x / CANOPY_CELL).floor() as i32;
        let cz = (z / CANOPY_CELL).floor() as i32;
        self.canopy.get(&(cx, cz)).copied().unwrap_or(0.0).min(1.5)
    }

    /// Ground colour at a point (y = height, ny = normal.y). `speckle` adds per-facet variety.
    pub fn color(&self, x: f32, y: f32, z: f32, ny: f32, speckle: bool) -> [f32; 3] {
        let st = &self.track.style;
        let seed = self.seed;
        let biome = self.track.biome;
        let v = noise::fbm(x * 0.018, z * 0.018, 3, seed + 3) * 0.5 + 0.5;
        let mut col = mix(st.ground_a, st.ground_b, smoothstep(0.2, 0.8, v));
        // large soft meadow patches (lighter, warmer)
        let meadow = smoothstep(0.15, 0.55, noise::fbm(x * 0.009 + 40.0, z * 0.009, 2, seed + 17));
        let dirt = smoothstep(0.45, 0.7, noise::fbm(x * 0.03 + 7.0, z * 0.03 - 3.0, 3, seed + 29));
        let canopy = self.canopy_at(x, z);
        match biome {
            Biome::Poland => {
                // patchwork of green pasture and golden wheat
                let field = smoothstep(0.1, 0.45, noise::fbm(x * 0.011 - 20.0, z * 0.011, 2, seed + 23));
                col = mix(st.ground_a, [0.90, 0.76, 0.34], field * 0.85);
                col = mix(col, shade(st.road_edge, 0.8), dirt * 0.25);
                col = mix(col, [0.24, 0.45, 0.24], (canopy * 0.55).min(0.6));
            }
            Biome::Philippines => {
                // bright young rice in the flats, red earth showing through, deep green under the palms
                let flat = smoothstep(0.92, 0.99, ny);
                col = mix(col, [0.52, 0.80, 0.26], flat * meadow * 0.7);
                col = mix(col, [0.68, 0.40, 0.26], dirt * 0.35);
                col = mix(col, [0.18, 0.42, 0.20], (canopy * 0.6).min(0.65));
            }
            Biome::RiceTerraces => {
                // paddies on the flats (water mirroring the sky, or young rice), a bright
                // grassy bund along every terrace edge (the contour lines), deep green walls
                let (flat, water) = self.paddy_at(x, z, ny);
                let paddy = mix([0.48, 0.80, 0.28], [0.34, 0.54, 0.66], water);
                col = mix(col, paddy, flat * 0.92);
                let bund = smoothstep(0.92, 0.95, ny) * smoothstep(0.988, 0.975, ny);
                col = mix(col, [0.56, 0.84, 0.32], bund * 0.9);
                let wall = smoothstep(0.92, 0.8, ny);
                col = mix(col, mix([0.24, 0.46, 0.20], [0.42, 0.44, 0.36], dirt * 0.3), wall * 0.88);
                col = mix(col, [0.22, 0.42, 0.20], (canopy * 0.5).min(0.55));
            }
            Biome::CottonSavanna => {
                // golden grass with greener swales, red laterite showing through, and the
                // cotton parcels: red tilled soil under rows of white (or still green) cotton
                col = mix(col, [0.86, 0.74, 0.42], meadow * 0.3);
                col = mix(col, [0.74, 0.42, 0.28], dirt * 0.45);
                let pseed = self.track.params.seed as u32;
                if let Some((_, e)) = rally_core::track::cotton_parcel(pseed, x, z) {
                    let green = noise::value2(x * 0.006, z * 0.006, pseed ^ 0x9a1) > 0.45;
                    let crop = if green { [0.44, 0.54, 0.28] } else { [0.96, 0.94, 0.88] };
                    let field = mix([0.66, 0.40, 0.28], crop, if green { 0.55 } else { 0.5 });
                    col = mix(col, field, smoothstep(0.0, 1.5, e) * 0.9);
                }
                col = mix(col, [0.52, 0.46, 0.26], (canopy * 0.45).min(0.5));
            }
            Biome::Croatia => {
                // karst garrigue: sun-bleached grass and dark maquis, pale limestone breaking
                // through everywhere, pockets of red terra rossa in the flat hollows, and pine
                // needles under the trees
                col = mix(col, [0.70, 0.68, 0.48], meadow * 0.25);
                col = mix(col, [0.28, 0.42, 0.22], dirt * 0.45);
                let karst = smoothstep(0.44, 0.7, noise::fbm(x * 0.06 + 11.0, z * 0.06, 3, seed + 41) * 0.5 + 0.5);
                col = mix(col, shade(st.cliff, 0.98), karst * 0.6);
                let rossa = smoothstep(0.58, 0.8, noise::fbm(x * 0.012 - 5.0, z * 0.012 + 2.0, 2, seed + 43) * 0.5 + 0.5) * smoothstep(0.9, 0.98, ny);
                col = mix(col, [0.70, 0.40, 0.27], rossa * 0.65);
                col = mix(col, [0.40, 0.40, 0.26], (canopy * 0.45).min(0.5));
            }
            Biome::Meadow | Biome::Coast => {
                col = mix(col, [0.72, 0.82, 0.42], meadow * 0.35);
                col = mix(col, shade(st.road_edge, 1.05), dirt * 0.45);
                // deep cool green under trees
                col = mix(col, [0.24, 0.45, 0.26], (canopy * 0.55).min(0.6));
            }
            Biome::Autumn => {
                col = mix(col, [0.80, 0.56, 0.26], meadow * 0.35);
                col = mix(col, shade(st.road_edge, 1.1), dirt * 0.4);
                // leaf litter under the trees: rusty red-orange
                col = mix(col, [0.70, 0.32, 0.16], (canopy * 0.5).min(0.55));
            }
            Biome::Snow => {
                // blue shadows in hollows, a hint of rock and pine needles
                let hollow = smoothstep(0.55, 0.25, v);
                col = mix(col, [0.80, 0.86, 0.98], hollow * 0.5);
                col = mix(col, [0.62, 0.70, 0.66], (canopy * 0.25).min(0.3));
            }
            Biome::Taiga => {
                // lilac-blue shade in the hollows, wind-packed drifts, and the thinner,
                // needle-strewn snow under the spruce canopy
                let hollow = smoothstep(0.55, 0.25, v);
                col = mix(col, [0.78, 0.82, 0.96], hollow * 0.45);
                col = mix(col, [1.0, 0.99, 0.98], meadow * 0.25);
                col = mix(col, [0.66, 0.70, 0.74], (canopy * 0.3).min(0.35));
            }
            Biome::BirchForest => {
                // the drift: lilac-blue in the hollows between its waves, sparkling white on
                // the crests, cool blue shade under the birches and on the plough's cut
                let hollow = smoothstep(0.55, 0.25, v);
                col = mix(col, [0.80, 0.83, 0.97], hollow * 0.4);
                col = mix(col, [1.0, 1.0, 1.0], meadow * 0.3);
                col = mix(col, [0.82, 0.85, 0.96], (canopy * 0.35).min(0.3));
                let cut = smoothstep(0.985, 0.9, ny);
                col = mix(col, [0.78, 0.83, 0.97], cut * 0.55);
            }
            Biome::Forest => {
                col = mix(col, [0.46, 0.58, 0.28], meadow * 0.3);
                col = mix(col, shade(st.shoulder, 1.05), dirt * 0.2);
                // brown needle and beech-leaf litter under the canopy
                col = mix(col, [0.40, 0.31, 0.21], (canopy * 0.5).min(0.6));
            }
            Biome::Desert => {
                // wind-swept dune banding
                let band = ((y * 1.3 + noise::fbm(x * 0.05, z * 0.05, 2, seed + 5) * 2.0).sin() * 0.5 + 0.5) * 0.12;
                col = shade(col, 0.97 + band);
                col = mix(col, [0.86, 0.56, 0.38], dirt * 0.3);
                col = mix(col, [0.62, 0.62, 0.38], (canopy * 0.25).min(0.3));
            }
        }
        if let Some(w) = self.track.water_level {
            let beach = ((w + 1.4 - y) / 1.4).clamp(0.0, 1.0);
            let sand = if biome.is_snowy() {
                [0.80, 0.84, 0.90]
            } else if biome == Biome::Croatia {
                // white pebble beaches (and a pale seabed under the clear water)
                [0.92, 0.90, 0.84]
            } else {
                mix(st.shoulder, [0.93, 0.86, 0.66], 0.6)
            };
            col = mix(col, sand, smoothstep(0.0, 1.0, beach));
            // wet sand right at the waterline
            col = mix(col, shade(sand, 0.8), smoothstep(0.55, 1.0, beach) * 0.6);
        }
        let steep = ((0.86 - ny) / 0.16).clamp(0.0, 1.0);
        // rice terraces: the steep steps are grassy walls, the rock only peeks through
        let rock = match biome {
            Biome::RiceTerraces => 0.22,
            // under a metre of snow even the steep bits stay white
            Biome::BirchForest => 0.15,
            _ => 1.0,
        };
        col = mix(col, st.cliff, steep * rock);
        if biome == Biome::Croatia && steep > 0.0 {
            // limestone cliffs: pale bedding layers, with dark scrub clinging to the ledges
            let seed = self.track.params.seed as u32;
            let band = (y * 0.13 + noise::fbm(x * 0.03, z * 0.03, 2, seed + 45) * 0.8).fract();
            let strata = 0.86 + 0.16 * smoothstep(0.05, 0.3, band) - 0.08 * smoothstep(0.8, 1.0, band);
            col = mix(col, shade(st.cliff, strata), steep);
            let scrub = smoothstep(0.52, 0.72, noise::fbm(x * 0.11 + 4.0, z * 0.11, 2, seed + 47) * 0.5 + 0.5);
            col = mix(col, [0.24, 0.36, 0.21], scrub * steep * 0.75);
        }
        if biome == Biome::Snow && y > 18.0 {
            col = mix(col, [0.97, 0.98, 1.0], ((y - 18.0) / 6.0).clamp(0.0, 1.0) * (1.0 - steep * 0.5));
        }
        if speckle {
            let s = hash2((x * 2.0).floor() as i32, (z * 2.0).floor() as i32, seed);
            col = shade(col, 0.95 + s * 0.08);
            // wildflower confetti in meadow patches
            if matches!(biome, Biome::Meadow | Biome::Coast | Biome::Croatia) && steep < 0.3 && canopy < 0.3 {
                let f = hash2((x * 1.3).floor() as i32, (z * 1.3).floor() as i32, seed + 77);
                if f < 0.07 * meadow {
                    let fc = [[0.98, 0.90, 0.95], [0.98, 0.88, 0.45], [0.88, 0.70, 0.92]][(f * 1000.0) as usize % 3];
                    col = mix(col, fc, 0.3);
                }
            }
        }
        col
    }
}

/// How far to sink each RENDER terrain vertex under the road ribbon (metres, per heightfield
/// vertex). The terrain mesh's 2.5 m triangles chord the crowned/banked/cresting road profile
/// differently from the road ribbon's own vertices, so without this the ground pokes through
/// the road. The physics heightfield is untouched (the ribbon follows it exactly); only the
/// hidden terrain underneath is pushed down: fully under the road, fading out across the
/// shoulder so there is no visible step at the shoulder's outer edge.
pub fn road_sink(track: &Track) -> Vec<f32> {
    const SINK: f32 = 0.24;
    let hf = &track.terrain;
    let n = track.samples.len();
    let mut dist = vec![f32::MAX; hf.nx * hf.nz];
    let mut hw_at = vec![0.0f32; hf.nx * hf.nz];
    for i in 0..n {
        if !track.is_loop() && i + 1 >= n {
            break; // open stage: no segment back to the start
        }
        let a = &track.samples[i];
        let b = &track.samples[(i + 1) % n];
        let (a2, b2) = (macroquad::math::Vec2::new(a.pos.x, a.pos.z), macroquad::math::Vec2::new(b.pos.x, b.pos.z));
        let reach = a.half_width.max(b.half_width) + SHOULDER + hf.cell;
        let lo = a2.min(b2) - macroquad::math::Vec2::splat(reach);
        let hi = a2.max(b2) + macroquad::math::Vec2::splat(reach);
        let ix0 = (((lo.x - hf.origin.x) / hf.cell).floor().max(0.0) as usize).min(hf.nx - 1);
        let ix1 = (((hi.x - hf.origin.x) / hf.cell).ceil().max(0.0) as usize).min(hf.nx - 1);
        let iz0 = (((lo.y - hf.origin.y) / hf.cell).floor().max(0.0) as usize).min(hf.nz - 1);
        let iz1 = (((hi.y - hf.origin.y) / hf.cell).ceil().max(0.0) as usize).min(hf.nz - 1);
        let ab = b2 - a2;
        let len2 = ab.length_squared().max(1e-6);
        for iz in iz0..=iz1 {
            for ix in ix0..=ix1 {
                let q = macroquad::math::Vec2::new(hf.origin.x + ix as f32 * hf.cell, hf.origin.y + iz as f32 * hf.cell);
                let t = ((q - a2).dot(ab) / len2).clamp(0.0, 1.0);
                let d = (a2 + ab * t).distance(q);
                let k = iz * hf.nx + ix;
                if d < dist[k] {
                    dist[k] = d;
                    hw_at[k] = a.half_width + (b.half_width - a.half_width) * t;
                }
            }
        }
    }
    dist.iter()
        .zip(hw_at.iter())
        .map(|(&d, &hw)| if d == f32::MAX { 0.0 } else { SINK * (1.0 - smoothstep(hw + 0.4, hw + SHOULDER, d)) })
        .collect()
}

/// One terrain tile (24 x 24 heightfield cells) with up to three LODs: 2.5 m, 5 m and 10 m
/// cells. Fine LODs are only built near the road (the "corridor"); the rest of the map only
/// ever needs the coarse ones. Each LOD has skirts along the tile border to hide cracks.
pub struct TerrainTile {
    pub lods: [Option<GpuMesh>; 3],
    pub min: Vec3,
    pub max: Vec3,
}

const TERRAIN_TILE: usize = 24;
/// Camera distance (to the tile box) up to which each LOD is used
pub const TERRAIN_LOD_DIST: [f32; 2] = [170.0, 420.0];
/// Tiles farther than this from the road never get the finest LOD (corridor)
const CORRIDOR: f32 = 90.0;
/// ... and never the medium LOD beyond this (long stages: the far hinterland is 10 m cells)
const CORRIDOR_MID: f32 = 450.0;
/// Super-tiles (4 x 4 tiles) get one merged 20 m-cell mesh, drawn when the whole block is
/// farther than `SUPER_DIST` (one draw call instead of 16 for distant terrain)
const SUPER: usize = 4;
pub const SUPER_DIST: f32 = 650.0;

/// All terrain: LOD tiles plus merged far super-tiles
pub struct TerrainSet {
    pub tiles: Vec<TerrainTile>,
    pub supers: Vec<SuperTile>,
}

pub struct SuperTile {
    /// indices into `TerrainSet::tiles`
    pub tiles: Vec<usize>,
    pub far: GpuMesh,
    pub min: Vec3,
    pub max: Vec3,
}

fn terrain_tile_mesh(track: &Track, painter: &GroundPainter, sink: &[f32], tx: usize, tz: usize, step: usize, size: usize) -> MeshBuilder {
    let hf = &track.terrain;
    let ix1 = (tx + size).min(hf.nx - 1);
    let iz1 = (tz + size).min(hf.nz - 1);
    // coarse vertices near the road take the lowest fine height around them, so coarse
    // triangles stay under the road ribbon
    let h_at = |ix: usize, iz: usize| -> f32 {
        let k = iz * hf.nx + ix;
        let mut h = hf.get(ix, iz) - sink[k];
        if step > 1 && sink[k] > 0.0 {
            let r = step as isize;
            for dz in -r..=r {
                for dx in -r..=r {
                    let (x, z) = ((ix as isize + dx).clamp(0, hf.nx as isize - 1) as usize, (iz as isize + dz).clamp(0, hf.nz as isize - 1) as usize);
                    h = h.min(hf.get(x, z) - sink[z * hf.nx + x]);
                }
            }
        }
        h
    };
    let pos = |ix: usize, iz: usize| Vec3::new(hf.origin.x + ix as f32 * hf.cell, h_at(ix, iz), hf.origin.y + iz as f32 * hf.cell);
    let mut m = MeshBuilder::new();
    let xs: Vec<usize> = (tx..=ix1).step_by(step).chain(std::iter::once(ix1)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let zs: Vec<usize> = (tz..=iz1).step_by(step).chain(std::iter::once(iz1)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let mut edge_cols: HashMap<(usize, usize), [u8; 4]> = HashMap::new();
    for zi in 0..zs.len() - 1 {
        for xi in 0..xs.len() - 1 {
            let (x0, x1, z0, z1) = (xs[xi], xs[xi + 1], zs[zi], zs[zi + 1]);
            let p00 = pos(x0, z0);
            let p10 = pos(x1, z0);
            let p01 = pos(x0, z1);
            let p11 = pos(x1, z1);
            for (a, b, c) in [(p00, p11, p10), (p00, p01, p11)] {
                let n = (b - a).cross(c - a).normalize();
                let cen = (a + b + c) / 3.0;
                // alpha carries the gloss (255 matte); only drawn as gloss on the rice terraces
                let col = rgba(painter.color(cen.x, cen.y, cen.z, n.y, true), 1.0 - painter.gloss(cen.x, cen.z, n.y) * 0.8);
                m.tri_n(a, b, c, n, col);
                edge_cols.insert((xi, zi), col);
            }
        }
    }
    // skirts: hang a strip below every border edge so LOD seams never show sky/background
    let depth = 0.6 + step as f32 * 0.7;
    let skirt = |m: &mut MeshBuilder, a: Vec3, b: Vec3, col: [u8; 4]| {
        let n = Vec3::Y;
        let (a2, b2) = (a - Vec3::Y * depth, b - Vec3::Y * depth);
        m.tri_smooth([(a, n, col), (b, n, col), (b2, n, col)]);
        m.tri_smooth([(a, n, col), (b2, n, col), (a2, n, col)]);
    };
    let (nxs, nzs) = (xs.len() - 1, zs.len() - 1);
    for xi in 0..nxs {
        skirt(&mut m, pos(xs[xi], zs[0]), pos(xs[xi + 1], zs[0]), edge_cols[&(xi, 0)]);
        skirt(&mut m, pos(xs[xi], zs[nzs]), pos(xs[xi + 1], zs[nzs]), edge_cols[&(xi, nzs - 1)]);
    }
    for zi in 0..nzs {
        skirt(&mut m, pos(xs[0], zs[zi]), pos(xs[0], zs[zi + 1]), edge_cols[&(0, zi)]);
        skirt(&mut m, pos(xs[nxs], zs[zi]), pos(xs[nxs], zs[zi + 1]), edge_cols[&(nxs - 1, zi)]);
    }
    m
}

pub fn terrain_tiles(track: &Track, painter: &GroundPainter, gpu: &mut Gpu) -> TerrainSet {
    let hf = &track.terrain;
    let sink = road_sink(track);
    // a finer terrain grid (rice terraces, 1.25 m) keeps the tiles 60 m wide and steps its
    // LODs by 1 / 3 / 6 cells; full detail only right along the road
    let fine = hf.cell < 2.0;
    let tile = if fine { TERRAIN_TILE * 2 } else { TERRAIN_TILE };
    let steps: [usize; 3] = if fine { [1, 3, 6] } else { [1, 2, 4] };
    let corridor0 = if fine { 35.0 } else { CORRIDOR };
    let mut out = Vec::new();
    let mut verts = [0usize; 3];
    let mut keys: Vec<(usize, usize)> = Vec::new();
    for tz in (0..hf.nz - 1).step_by(tile) {
        for tx in (0..hf.nx - 1).step_by(tile) {
            keys.push((tx / (tile * SUPER), tz / (tile * SUPER)));
            let c = macroquad::math::Vec2::new(hf.origin.x + (tx as f32 + tile as f32 * 0.5) * hf.cell, hf.origin.y + (tz as f32 + tile as f32 * 0.5) * hf.cell);
            // corridor: distance from the tile to the road (coarse field shared with the tracks)
            let road_d = track.road_distance(c.x, c.y) - tile as f32 * hf.cell * 0.71;
            let mut lods: [Option<GpuMesh>; 3] = [None, None, None];
            let mut min = Vec3::splat(f32::MAX);
            let mut max = Vec3::splat(f32::MIN);
            for (li, step) in steps.into_iter().enumerate() {
                // fine LODs only where they can ever be seen up close: the road corridor
                if (li == 0 && road_d > corridor0 || li == 1 && road_d > CORRIDOR_MID) && !super::perf_legacy() {
                    continue;
                }
                let m = terrain_tile_mesh(track, painter, &sink, tx, tz, step, tile);
                verts[li] += m.vertex_count();
                for ch in &m.chunks {
                    min = min.min(ch.min);
                    max = max.max(ch.max);
                }
                lods[li] = Some(gpu.upload(&m));
            }
            out.push(TerrainTile { lods, min, max });
        }
    }
    // merged far super-tiles
    let mut groups: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        groups.entry(*k).or_default().push(i);
    }
    let mut gk: Vec<_> = groups.keys().cloned().collect();
    gk.sort();
    let mut supers = Vec::new();
    let mut sv = 0usize;
    for k in gk {
        let tiles = groups.remove(&k).unwrap();
        let m = terrain_tile_mesh(track, painter, &sink, k.0 * tile * SUPER, k.1 * tile * SUPER, 8, tile * SUPER);
        sv += m.vertex_count();
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &t in &tiles {
            min = min.min(out[t].min);
            max = max.max(out[t].max);
        }
        supers.push(SuperTile { tiles, far: gpu.upload(&m), min, max });
    }
    if super::bench::enabled() {
        println!("terrain: {} tiles, verts per LOD {}k / {}k / {}k, {} super-tiles {}k", out.len(), verts[0] / 1000, verts[1] / 1000, verts[2] / 1000, supers.len(), sv / 1000);
    }
    TerrainSet { tiles: out, supers }
}

// ---------------------------------------------------------------------------------- road

/// Ground-hugging triangle with per-vertex colours, wound counter-clockwise seen from above
/// and with its geometric (upward) normal.
fn tri_up(m: &mut MeshBuilder, v: [(Vec3, [u8; 4]); 3]) {
    let mut n = (v[1].0 - v[0].0).cross(v[2].0 - v[0].0).normalize_or_zero();
    let (a, b, c) = if n.y < 0.0 {
        n = -n;
        (v[0], v[2], v[1])
    } else {
        (v[0], v[1], v[2])
    };
    m.tri_smooth([(a.0, n, a.1), (b.0, n, b.1), (c.0, n, c.1)]);
}

/// Surface mix of the road at sample `i`: (surface, next surface, blend 0..1 towards next).
/// The single place to switch over to the per-sample track fields
/// (`samples[i].surface`, `surface_next`, `surface_blend`) once they exist.
pub fn road_mix_at(track: &Track, i: usize) -> (Surface, Surface, f32) {
    let smp = &track.samples[i % track.samples.len()];
    (smp.surface, smp.surface_next, smp.surface_blend)
}

/// Lerpable visual description of a road cross-section.
#[derive(Clone, Copy, Debug)]
pub struct RoadLook {
    pub base: [f32; 3],
    pub rut: [f32; 3],
    pub edge: [f32; 3],
    /// white edge lines (tarmac)
    pub lines: f32,
    /// dashed centre line (tarmac)
    pub dash: f32,
    /// specular sheen (ice, wet mud)
    pub gloss: f32,
    /// glossy dark puddles in the ruts (mud)
    pub puddles: f32,
    /// pale drifts creeping in from the edges (sand, snow)
    pub drifts: f32,
    pub drift_color: [f32; 3],
    /// loose stones scattered on the surface (gravel, dirt)
    pub stones: f32,
}

impl RoadLook {
    pub fn lerp(&self, o: &RoadLook, t: f32) -> RoadLook {
        let f = |a: f32, b: f32| a + (b - a) * t;
        RoadLook {
            base: mix(self.base, o.base, t),
            rut: mix(self.rut, o.rut, t),
            edge: mix(self.edge, o.edge, t),
            lines: f(self.lines, o.lines),
            dash: f(self.dash, o.dash),
            gloss: f(self.gloss, o.gloss),
            puddles: f(self.puddles, o.puddles),
            drifts: f(self.drifts, o.drifts),
            drift_color: mix(self.drift_color, o.drift_color, t),
            stones: f(self.stones, o.stones),
        }
    }
}

/// The look of a road surface; the biome's own road surface keeps its tuned palette.
pub fn road_look(surface: Surface, st: &BiomeStyle) -> RoadLook {
    let l = |base: [f32; 3], rut: [f32; 3], edge: [f32; 3]| RoadLook { base, rut, edge, lines: 0.0, dash: 0.0, gloss: 0.0, puddles: 0.0, drifts: 0.0, drift_color: base, stones: 0.0 };
    let mut look = match surface {
        Surface::Asphalt => RoadLook { lines: 1.0, dash: 1.0, gloss: 0.12, ..l([0.38, 0.38, 0.43], [0.34, 0.34, 0.39], [0.55, 0.53, 0.50]) },
        Surface::Gravel => RoadLook { stones: 1.0, ..l([0.78, 0.69, 0.54], [0.66, 0.57, 0.44], [0.68, 0.59, 0.45]) },
        Surface::Dirt | Surface::Grass => RoadLook { stones: 0.5, ..l([0.60, 0.45, 0.32], [0.47, 0.34, 0.24], [0.52, 0.39, 0.27]) },
        Surface::Snow => RoadLook { drifts: 0.6, drift_color: [0.97, 0.98, 1.0], ..l([0.90, 0.92, 0.96], [0.72, 0.79, 0.92], [0.86, 0.89, 0.95]) },
        Surface::Ice => RoadLook { gloss: 0.9, drifts: 0.4, drift_color: [0.95, 0.97, 1.0], ..l([0.74, 0.86, 0.95], [0.64, 0.79, 0.92], [0.84, 0.90, 0.96]) },
        Surface::Mud => RoadLook { gloss: 0.25, puddles: 1.0, stones: 0.2, ..l([0.45, 0.33, 0.24], [0.33, 0.24, 0.17], [0.42, 0.32, 0.22]) },
        Surface::Sand => RoadLook { drifts: 0.8, drift_color: [0.95, 0.86, 0.66], ..l([0.88, 0.76, 0.56], [0.80, 0.67, 0.48], [0.85, 0.72, 0.52]) },
    };
    if surface == st.road_surface {
        look.base = st.road;
        look.rut = shade(st.road, 0.86);
        look.edge = st.road_edge;
        if surface == Surface::Snow {
            look.rut = mix(st.road, [0.70, 0.78, 0.93], 0.6);
        }
        if st.name == "Snowy Birch Forest" {
            // fresh snow on the road, tyre tracks pressed into it a little bluer and smoother,
            // loose snow drifting in from the edges
            look.rut = mix(st.road, [0.70, 0.77, 0.92], 0.55);
            look.drifts = 0.75;
        }
        if st.name == "Snowy Taiga" {
            // sand-gritted packed snow with polished blue-ice ruts: reads clearly against
            // the fresh snow on the banks
            look.rut = mix(st.road, [0.58, 0.66, 0.84], 0.7);
            look.stones = 0.3;
            look.drifts = 0.45;
        }
    }
    look
}

/// Blended road look at sample `i` (smooth over the transition)
pub fn road_look_at(track: &Track, i: usize) -> RoadLook {
    let (a, b, t) = road_mix_at(track, i);
    let la = road_look(a, &track.style);
    if t <= 0.0 || a == b {
        return la;
    }
    la.lerp(&road_look(b, &track.style), smoothstep(0.0, 1.0, t))
}

/// Feathered per-vertex look: the transition boundary wanders across the road with noise so
/// patches get irregular outlines instead of a straight seam.
fn road_look_vertex(track: &Track, i: usize, lat: f32, seed: u32) -> RoadLook {
    // exact (organic) patch / transition shape across the road
    let m = track.surface_mix_at(i as f32 * rally_core::track::SAMPLE_SPACING, lat);
    let (a, b, t) = (m.a, m.b, m.t);
    let la = road_look(a, &track.style);
    if a == b || t <= 0.0 {
        return la;
    }
    let s = i as f32 * 2.0;
    let wobble = noise::fbm(s * 0.09, lat * 0.35, 3, seed + 61) * 0.45;
    let tt = smoothstep(0.0, 1.0, ((t - 0.5) * 1.6 + 0.5 + wobble).clamp(0.0, 1.0));
    la.lerp(&road_look(b, &track.style), tt)
}

#[derive(Clone, Copy, PartialEq)]
enum StripKind {
    Edge,
    Line,
    Road,
    Rut,
}

/// Lateral breakpoints across the road (shared by all surfaces so looks can blend)
fn road_strips(hw: f32) -> Vec<(f32, f32, StripKind)> {
    let r1 = -hw * 0.42;
    let r2 = hw * 0.42;
    vec![
        (-hw, -hw + 0.6, StripKind::Edge),
        (-hw + 0.6, -hw + 0.85, StripKind::Line),
        (-hw + 0.85, r1 - 0.45, StripKind::Road),
        (r1 - 0.45, r1 + 0.45, StripKind::Rut),
        (r1 + 0.45, r2 - 0.45, StripKind::Road),
        (r2 - 0.45, r2 + 0.45, StripKind::Rut),
        (r2 + 0.45, hw - 0.85, StripKind::Road),
        (hw - 0.85, hw - 0.6, StripKind::Line),
        (hw - 0.6, hw, StripKind::Edge),
    ]
}

/// Circuit cross-section: solid white edge lines and one clean tarmac surface
fn circuit_strips(hw: f32) -> Vec<(f32, f32, StripKind)> {
    vec![(-hw, -hw + 0.28, StripKind::Line), (-hw + 0.28, hw - 0.28, StripKind::Road), (hw - 0.28, hw, StripKind::Line)]
}

const CIRCUIT_TARMAC: [f32; 3] = [0.33, 0.33, 0.36];
pub const CIRCUIT_RUNOFF_TARMAC: [f32; 3] = [0.43, 0.43, 0.46];

/// Where the rubbered-in racing line sits laterally at sample `i` (m from the centre): drifts
/// to the inside of corners at the apex, back out on the straights.
fn rubber_line(track: &Track, i: usize) -> f32 {
    let n = track.samples.len() as isize;
    let mut c = 0.0;
    let mut wsum = 0.0;
    for k in -14..=14isize {
        let w = 1.0 - (k.abs() as f32 / 15.0);
        c += track.samples[((i as isize + k).rem_euclid(n)) as usize].curvature * w;
        wsum += w;
    }
    let c = c / wsum;
    let hw = track.samples[i].half_width;
    // positive curvature = left turn -> inside is left (negative lateral)
    -(c * 60.0).clamp(-1.0, 1.0) * hw * 0.55
}

fn circuit_road_color(track: &Track, i: usize, kind: StripKind, s: f32, lat: f32, seed: u32) -> ([f32; 3], f32) {
    if kind == StripKind::Line {
        return ([0.95, 0.95, 0.93], 0.15);
    }
    let wear = 0.965 + (noise::fbm(s * 0.04, lat * 0.25, 2, seed + 41) * 0.5 + 0.5) * 0.06;
    let mut c = shade(CIRCUIT_TARMAC, wear);
    // rubber: a soft darker band along the racing line
    let d = (lat - rubber_line(track, i % track.samples.len())).abs();
    let rubber = 1.0 - smoothstep(0.6, 2.0, d);
    c = shade(c, 1.0 - 0.13 * rubber);
    (c, 0.1 + 0.05 * rubber)
}

/// Colour (rgb) and gloss for a road vertex
fn road_vertex_color(look: &RoadLook, kind: StripKind, s: f32, lat: f32, hw: f32, seed: u32) -> ([f32; 3], f32) {
    let wear = 0.95 + (noise::fbm(s * 0.05, lat * 0.3, 2, seed + 41) * 0.5 + 0.5) * 0.08;
    let mut gloss = look.gloss;
    let mut c = match kind {
        StripKind::Edge => look.edge,
        StripKind::Line => mix(look.base, [0.95, 0.95, 0.92], look.lines),
        StripKind::Road => look.base,
        StripKind::Rut => look.rut,
    };
    c = shade(c, wear);
    if look.puddles > 0.0 && kind != StripKind::Edge {
        let p = smoothstep(0.52, 0.66, noise::fbm(s * 0.07, lat * 0.25, 3, seed + 83) * 0.5 + 0.5) * look.puddles;
        c = mix(c, shade(look.rut, 0.7), p * 0.8);
        gloss = gloss.max(p * 0.85);
    }
    if look.drifts > 0.0 {
        // drifts creep in from the edges with an organic outline
        let edge_prox = smoothstep(hw * 0.25, hw, lat.abs());
        let n = noise::fbm(s * 0.045, lat * 0.2, 3, seed + 97) * 0.5 + 0.5;
        let d = smoothstep(0.45, 0.7, n * 0.7 + edge_prox * 0.5) * look.drifts;
        c = mix(c, look.drift_color, d * 0.75);
    }
    (c, gloss)
}

/// Rain on the road (baked: stage weather depends only on arc length): darker albedo, a wet
/// sheen, and glossy puddles in the ruts where `Track::puddle_at` says water collects.
fn wet_road(track: &Track, s: f32, lat: f32, (c, g): ([f32; 3], f32)) -> ([f32; 3], f32) {
    // time-based weather changes during the race: the shader wets the road instead
    if track.conditions.keys.is_empty() || track.conditions.is_timed() {
        return (c, g);
    }
    let w = track.weather_at(s);
    if w.snow || w.wetness <= 0.02 {
        return (c, g);
    }
    let wet = w.wetness.clamp(0.0, 1.0);
    let mut c = shade(c, 1.0 - 0.32 * wet);
    let mut g = g.max(wet * 0.45);
    let pd = track.puddle_at(s, lat);
    if pd > 0.0 {
        // standing water: dark, slightly blue-grey, mirror-glossy
        c = mix(c, [0.24, 0.27, 0.32], pd * 0.7);
        g = g.max(pd);
    }
    (c, g)
}

pub fn road_mesh(track: &Track, painter: &GroundPainter) -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let st = &track.style;
    let n = track.samples.len();
    let hf = &track.terrain;
    let seed = track.params.seed as u32;
    let ground = |p: Vec3, lift: f32| Vec3::new(p.x, hf.height(p.x, p.z) + lift, p.z);
    let flat_right = |i: usize| {
        let s = &track.samples[i % n];
        Vec3::new(s.right.x, 0.0, s.right.z).normalize()
    };
    // vertex colour with gloss in alpha (255 = matte); see DrawParams::vertex_gloss
    let enc = |(c, g): ([f32; 3], f32)| rgba(c, 1.0 - g.clamp(0.0, 1.0) * 0.8);
    let mut bank_hint = None;
    for i in 0..n {
        if i % 16 == 0 {
            m.begin_chunk();
        }
        if !track.is_loop() && i + 1 >= n {
            break; // open stage: no segment back to the start
        }
        let ib = (i + 1) % n;
        let a = &track.samples[i];
        let b = &track.samples[ib];
        let fa = flat_right(i);
        let fb = flat_right(ib);
        let sb_scale = b.half_width / a.half_width;
        let (sa, sb) = (i as f32 * 2.0, (i + 1) as f32 * 2.0);
        let circuit = track.is_circuit();
        let strips = if circuit { circuit_strips(a.half_width) } else { road_strips(a.half_width) };
        for (from, to, kind) in strips {
            // subdivide wide strips so the road follows the crowned terrain exactly
            let pieces = ((to - from) / 1.1).ceil().max(1.0) as usize;
            for k in 0..pieces {
                let l0 = from + (to - from) * k as f32 / pieces as f32;
                let l1 = from + (to - from) * (k + 1) as f32 / pieces as f32;
                let lift = if kind == StripKind::Line { 0.045 } else { 0.04 };
                let a0 = ground(a.pos + fa * l0, lift);
                let a1 = ground(a.pos + fa * l1, lift);
                let b0 = ground(b.pos + fb * l0 * sb_scale, lift);
                let b1 = ground(b.pos + fb * l1 * sb_scale, lift);
                let col = |idx: usize, s: f32, l: f32, hw: f32| {
                    if circuit {
                        return enc(wet_road(track, s, l, circuit_road_color(track, idx, kind, s, l, seed)));
                    }
                    let look = road_look_vertex(track, idx, l, seed);
                    enc(wet_road(track, s, l, road_vertex_color(&look, kind, s, l, hw, seed)))
                };
                let (ca0, ca1) = (col(i, sa, l0, a.half_width), col(i, sa, l1, a.half_width));
                let (cb0, cb1) = (col(ib, sb, l0, b.half_width), col(ib, sb, l1, b.half_width));
                tri_up(&mut m, [(a0, ca0), (b1, cb1), (a1, ca1)]);
                tri_up(&mut m, [(a0, ca0), (b0, cb0), (b1, cb1)]);
            }
        }
        // shoulders: blend from the road edge colour into the painted ground
        let (la, lb) = (road_look_at(track, i), road_look_at(track, ib));
        for side in [-1.0f32, 1.0] {
            let steps = [0.0, 0.5, 1.2, SHOULDER];
            for k in 0..steps.len() - 1 {
                let la0 = side * (a.half_width + steps[k]);
                let la1 = side * (a.half_width + steps[k + 1]);
                let lb0 = side * (b.half_width + steps[k]);
                let lb1 = side * (b.half_width + steps[k + 1]);
                let lift = 0.035;
                let p = [ground(a.pos + fa * la0, lift), ground(a.pos + fa * la1, lift), ground(b.pos + fb * lb1, lift), ground(b.pos + fb * lb0, lift)];
                let t = |d: f32| smoothstep(0.0, SHOULDER, d);
                let edge_kind = |e: rally_core::track::CircuitEdge| if side < 0.0 { e.runoff_left.kind } else { e.runoff_right.kind };
                let col = |pt: Vec3, d: f32, look: &RoadLook| {
                    let g = painter.color(pt.x, pt.y, pt.z, 1.0, false);
                    if circuit {
                        // circuits: tidy verge in the colour of the run-off it leads to
                        return match edge_kind(track.edge(i)) {
                            rally_core::track::RunoffKind::Tarmac => rgb(shade(CIRCUIT_RUNOFF_TARMAC, 0.98)),
                            _ => rgb(mix(g, [0.42, 0.62, 0.30], 0.15)),
                        };
                    }
                    let sh = mix(st.shoulder, look.edge, 0.35 * (1.0 - t(d)));
                    rgb(mix(sh, g, t(d)))
                };
                let c = [col(p[0], steps[k], &la), col(p[1], steps[k + 1], &la), col(p[2], steps[k + 1], &lb), col(p[3], steps[k], &lb)];
                tri_up(&mut m, [(p[0], c[0]), (p[1], c[1]), (p[2], c[2])]);
                tri_up(&mut m, [(p[0], c[0]), (p[2], c[2]), (p[3], c[3])]);
            }
        }
        if track.biome == Biome::BirchForest && !circuit {
            snow_banks(&mut m, track, painter, i, ib, &mut bank_hint);
        }
        // dashed centre line (tarmac), fading with the look
        let dash = if circuit { 0.0 } else { la.dash.min(lb.dash) };
        if dash > 0.05 && (i / 3) % 2 == 0 {
            let a0 = ground(a.pos - fa * 0.12, 0.05);
            let a1 = ground(a.pos + fa * 0.12, 0.05);
            let b0 = ground(b.pos - fb * 0.12, 0.05);
            let b1 = ground(b.pos + fb * 0.12, 0.05);
            let ca = rgba(mix(la.base, [0.97, 0.9, 0.5], la.dash), 1.0 - la.gloss * 0.8);
            let cb = rgba(mix(lb.base, [0.97, 0.9, 0.5], lb.dash), 1.0 - lb.gloss * 0.8);
            tri_up(&mut m, [(a0, ca), (a1, ca), (b1, cb)]);
            tri_up(&mut m, [(a0, ca), (b1, cb), (b0, cb)]);
        }
    }
    // chequered start line (stages: start and finish line)
    m.begin_chunk();
    for li in start_finish_indices(track) {
    let s0 = &track.samples[li];
    let fr = Vec3::new(s0.right.x, 0.0, s0.right.z).normalize();
    let fwd = Vec3::new(s0.tangent.x, 0.0, s0.tangent.z).normalize();
    let cells = 12;
    for row in 0..2 {
        for k in 0..cells {
            let l0 = -s0.half_width + k as f32 * (2.0 * s0.half_width / cells as f32);
            let l1 = l0 + 2.0 * s0.half_width / cells as f32;
            let z0 = row as f32 * 0.8 - 0.8;
            let z1 = z0 + 0.8;
            let c = if (k + row) % 2 == 0 { [0.97, 0.97, 0.97] } else { [0.16, 0.16, 0.2] };
            let p = |l: f32, z: f32| ground(s0.pos + fr * l + fwd * z, 0.06);
            m.quad(p(l0, z0), p(l1, z0), p(l1, z1), p(l0, z1), rgb(c));
        }
    }
    }
    if track.is_circuit() {
        circuit_dressing(&mut m, track);
    }
    m
}

/// Snowy Birch Forest: the plough's cut into the drift along both road edges, between samples
/// `i` and `ib`. The terrain grid (2.5 m) can only hold the drift as a soft ramp; this ribbon
/// draws the same drift (`snowdrift_shaped`) climbing crisply from the verge, then blends back
/// onto the terrain. Where another stretch of road is nearer (hairpins) it stays flat.
fn snow_banks(m: &mut MeshBuilder, track: &Track, painter: &GroundPainter, i: usize, ib: usize, hint: &mut Option<usize>) {
    const RINGS: [f32; 9] = [0.0, 0.18, 0.4, 0.66, 0.95, 1.35, 1.9, 2.7, 3.6];
    let hf = &track.terrain;
    let seed = track.noise_seed();
    let n = track.samples.len();
    let flat_right = |k: usize| {
        let s = &track.samples[k % n];
        Vec3::new(s.right.x, 0.0, s.right.z).normalize()
    };
    for side in [-1.0f32, 1.0] {
        // (position, colour) per ring at both samples
        let mut rows: [[(Vec3, [u8; 4], bool); 9]; 2] = [[(Vec3::ZERO, [0; 4], true); 9]; 2];
        for (row, &k) in [i, ib].iter().enumerate() {
            let s = &track.samples[k];
            let fr = flat_right(k);
            let edge = s.half_width + SHOULDER;
            // banked road surface height at the verge
            let road_y = s.pos.y + s.right.y * edge * side;
            for (r, &d) in RINGS.iter().enumerate() {
                let p = s.pos + fr * side * (edge + d);
                let ground = hf.height(p.x, p.z);
                // distance beyond the nearest road edge (another stretch may be closer)
                let q = track.query(Vec3::new(p.x, ground, p.z), *hint);
                *hint = Some(q.index);
                let d_eff = (q.dist - track.samples[q.index].half_width - SHOULDER).min(d);
                let ours = d_eff > d * 0.6 - 0.05;
                let y = if r == 0 {
                    ground + 0.035
                } else if r == RINGS.len() - 1 || !ours {
                    ground + 0.03
                } else {
                    (road_y + rally_core::track::snowdrift_shaped(seed, p.x, p.z, d_eff, 0.85)).max(ground + 0.03)
                };
                let g = painter.color(p.x, y, p.z, 1.0, false);
                // the cut face in cool lilac-blue shade, fresh white on top
                let face = smoothstep(0.0, 0.25, d) * (1.0 - smoothstep(0.6, 1.4, d));
                let c = mix(g, [0.80, 0.84, 0.97], face * 0.45);
                rows[row][r] = (Vec3::new(p.x, y, p.z), rgb(c), ours);
            }
        }
        for r in 0..RINGS.len() - 1 {
            let (a0, a1, b0, b1) = (rows[0][r], rows[0][r + 1], rows[1][r], rows[1][r + 1]);
            if !(a0.2 && a1.2 && b0.2 && b1.2) {
                continue;
            }
            tri_up(m, [(a0.0, a0.1), (a1.0, a1.1), (b1.0, b1.1)]);
            tri_up(m, [(a0.0, a0.1), (b1.0, b1.1), (b0.0, b0.1)]);
        }
    }
}

/// Sample indices that get a chequered line + arch: the start/finish line on loops, the start
/// and the finish line on point-to-point stages.
fn start_finish_indices(track: &Track) -> Vec<usize> {
    if track.is_loop() { vec![0] } else { vec![track.start_index(), track.finish_index()] }
}

/// Start arch, balloons, bunting and checkpoint flags (they cast shadows; flags sway).
pub fn structures_mesh(track: &Track) -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let hf = &track.terrain;
    let ground = |p: Vec3, lift: f32| Vec3::new(p.x, hf.height(p.x, p.z) + lift, p.z);
    for li in start_finish_indices(track) {
    let s0 = &track.samples[li];
    let fr = Vec3::new(s0.right.x, 0.0, s0.right.z).normalize();
    let fwd = Vec3::new(s0.tangent.x, 0.0, s0.tangent.z).normalize();
    let hw = s0.half_width + 1.2;
    let post = rgb([0.95, 0.95, 0.92]);
    for side in [-1.0f32, 1.0] {
        let base = ground(s0.pos + fr * side * hw, 0.0);
        m.cube(Mat4::from_translation(base + Vec3::Y * 2.6), Vec3::new(0.25, 2.6, 0.25), post);
        // balloons (bobbing in the wind)
        for (k, c) in [[0.95, 0.4, 0.4], [0.4, 0.7, 0.95], [0.98, 0.85, 0.35]].iter().enumerate() {
            let off = Vec3::new(side * (0.3 + k as f32 * 0.2), 5.6 + k as f32 * 0.35, (k as f32 - 1.0) * 0.35);
            m.blob(Mat4::from_translation(base + off), Vec3::new(0.32, 0.4, 0.32), 3, 6, sway(rgb(*c), 0.5));
        }
    }
    let rot = Mat4::from_cols(fr.extend(0.0), Vec3::Y.extend(0.0), (-fwd).extend(0.0), Vec3::ZERO.extend(1.0));
    let top = ground(s0.pos, 0.0).y.max(ground(s0.pos + fr * hw, 0.0).y).max(ground(s0.pos - fr * hw, 0.0).y);
    let center = Vec3::new(s0.pos.x, top + 5.0, s0.pos.z);
    m.cube(Mat4::from_translation(center) * rot, Vec3::new(hw + 0.3, 0.55, 0.2), rgb([0.98, 0.55, 0.45]));
    m.cube(Mat4::from_translation(center) * rot * Mat4::from_translation(Vec3::new(0.0, 0.0, -0.21)), Vec3::new(hw * 0.7, 0.32, 0.02), rgb([0.98, 0.95, 0.85]));
    m.cube(Mat4::from_translation(center) * rot * Mat4::from_translation(Vec3::new(0.0, 0.0, 0.21)), Vec3::new(hw * 0.7, 0.32, 0.02), rgb([0.98, 0.95, 0.85]));
    // bunting flags along the arch
    for k in 0..10 {
        let l = -hw + (k as f32 + 0.5) * (2.0 * hw / 10.0);
        let c = [[0.95, 0.4, 0.4], [0.4, 0.7, 0.95], [0.98, 0.85, 0.35], [0.5, 0.8, 0.5]][k % 4];
        let p = center + fr * l - Vec3::Y * 0.6;
        let col = rgb(c);
        m.tri_smooth([(p - fr * 0.3, -fwd, col), (p + fr * 0.3, -fwd, col), (p - Vec3::Y * 0.5, -fwd, sway(col, 0.6))]);
    }
    }
    // checkpoint flags
    for (ci, &idx) in track.checkpoints.iter().enumerate().skip(1) {
        let smp = &track.samples[idx];
        let fr = Vec3::new(smp.right.x, 0.0, smp.right.z).normalize();
        let c = if ci % 2 == 0 { [0.98, 0.75, 0.3] } else { [0.4, 0.75, 0.95] };
        for side in [-1.0f32, 1.0] {
            let base = ground(smp.pos + fr * side * (smp.half_width + SHOULDER + 0.6), 0.0);
            m.cylinder(Mat4::from_translation(base + Vec3::Y * 1.6), 0.06, 1.6, 5, rgb([0.95, 0.95, 0.95]), rgb([0.95, 0.95, 0.95]));
            let top = base + Vec3::Y * 3.1;
            let dir = -smp.tangent;
            let n = dir.cross(Vec3::Y).normalize_or_zero();
            let col = rgb(c);
            m.tri_smooth([(top, n, col), (top - Vec3::Y * 0.8, n, col), (top + dir * 1.1 - Vec3::Y * 0.4, n, sway(col, 0.9))]);
        }
    }
    m
}

// ---------------------------------------------------------------------------------- props

/// Props of one spatial tile: full detail near the camera, a generic low-poly stand-in far away.
pub struct PropTile {
    pub near: GpuMesh,
    pub far: Option<GpuMesh>,
    pub min: Vec3,
    pub max: Vec3,
}

/// Props tile size (m)
const PROP_TILE: f32 = 48.0;
/// Tiles whose closest point is within this distance draw full-detail props
pub const PROP_LOD_DIST: f32 = 150.0;

/// Baked ambient occlusion: darken & cool everything close to the ground
fn bake_ground_ao(m: &mut MeshBuilder, track: &Track) {
    let hf = &track.terrain;
    for ch in m.chunks.iter_mut() {
        for v in ch.vertices.iter_mut() {
            let h = v.pos[1] - hf.height(v.pos[0], v.pos[2]);
            let ao = lerp(0.68, 1.0, smoothstep(-0.05, 0.9, h));
            let c = v.color;
            v.color = [(c[0] as f32 * ao) as u8, (c[1] as f32 * ao) as u8, (c[2] as f32 * (ao * 0.9 + 0.1)) as u8, c[3]];
        }
    }
}

/// Far stand-in for any prop, derived from its full mesh: small props vanish, tree-like
/// shapes become trunk + crown blob (or cone for pines), everything else a tapered block,
/// all in the prop's own average colours. ~10x fewer vertices.
fn add_far_prop(far: &mut MeshBuilder, near: &MeshBuilder, base: Vec3) {
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    let mut count = 0usize;
    for ch in &near.chunks {
        for v in &ch.vertices {
            let p = Vec3::from(v.pos);
            min = min.min(p);
            max = max.max(p);
            count += 1;
        }
    }
    if count == 0 {
        return;
    }
    let size = max - min;
    let h = size.y;
    // tiny things (flowers, cones, pebbles, small signs) are invisible from far away
    if h < 1.1 && size.x.max(size.z) < 1.6 {
        return;
    }
    let split = min.y + h * 0.42;
    let (mut lo_c, mut hi_c) = ([0.0f32; 3], [0.0f32; 3]);
    let (mut lo_n, mut hi_n) = (0.0f32, 0.0f32);
    let (mut lo_min, mut lo_max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let (mut hi_min, mut hi_max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let (mut top_min, mut top_max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for ch in &near.chunks {
        for v in &ch.vertices {
            let p = Vec3::from(v.pos);
            let c = [v.color[0] as f32 / 255.0, v.color[1] as f32 / 255.0, v.color[2] as f32 / 255.0];
            if p.y < split {
                lo_n += 1.0;
                lo_c = [lo_c[0] + c[0], lo_c[1] + c[1], lo_c[2] + c[2]];
                lo_min = lo_min.min(p);
                lo_max = lo_max.max(p);
            } else {
                hi_n += 1.0;
                hi_c = [hi_c[0] + c[0], hi_c[1] + c[1], hi_c[2] + c[2]];
                hi_min = hi_min.min(p);
                hi_max = hi_max.max(p);
            }
            if p.y > min.y + h * 0.8 {
                top_min = top_min.min(p);
                top_max = top_max.max(p);
            }
        }
    }
    let avg = |c: [f32; 3], n: f32| [c[0] / n.max(1.0), c[1] / n.max(1.0), c[2] / n.max(1.0)];
    let all_c = avg([lo_c[0] + hi_c[0], lo_c[1] + hi_c[1], lo_c[2] + hi_c[2]], lo_n + hi_n);
    let width = |a: Vec3, b: Vec3| (b.x - a.x).max(b.z - a.z).max(0.0);
    let crown_w = if hi_n > 0.0 { width(hi_min, hi_max) } else { 0.0 };
    let base_w = if lo_n > 0.0 { width(lo_min, lo_max) } else { 0.0 };
    let tree_like = h > 2.2 && hi_n > 0.0 && crown_w > base_w * 1.8;
    let center = Vec3::new((min.x + max.x) * 0.5, 0.0, (min.z + max.z) * 0.5);
    if tree_like {
        let trunk_top = split + (max.y - split) * 0.2;
        let tc = if lo_n > 0.0 { avg(lo_c, lo_n) } else { all_c };
        let tw = (base_w * 0.35).clamp(0.12, 0.5);
        far.box_tapered(Mat4::from_translation(Vec3::new(base.x, (min.y + trunk_top) * 0.5, base.z)), Vec3::new(tw, (trunk_top - min.y) * 0.5, tw), 0.8, rgb(tc));
        let cc = avg(hi_c, hi_n);
        let crown_c = Vec3::new((hi_min.x + hi_max.x) * 0.5, 0.0, (hi_min.z + hi_max.z) * 0.5);
        let cy0 = hi_min.y.max(split);
        let pointy = top_max.x > top_min.x && width(top_min, top_max) < crown_w * 0.45;
        if pointy {
            // pine: cone
            let half = (max.y - cy0) * 0.5;
            far.frustum(Mat4::from_translation(Vec3::new(crown_c.x, cy0 + half, crown_c.z)), crown_w * 0.5, 0.0, half, 6, rgb(cc), rgb(shade(cc, 0.8)));
        } else {
            let r = Vec3::new((hi_max.x - hi_min.x) * 0.5, (max.y - cy0) * 0.5, (hi_max.z - hi_min.z) * 0.5);
            far.blob(Mat4::from_translation(Vec3::new(crown_c.x, cy0 + r.y, crown_c.z)), r, 3, 6, rgb(cc));
        }
    } else {
        let top_scale = if hi_n > 0.0 && base_w > 0.01 { (crown_w / base_w.max(crown_w)).clamp(0.45, 1.0) } else { 0.8 };
        far.box_tapered(Mat4::from_translation(Vec3::new(center.x, min.y + h * 0.5, center.z)), Vec3::new(size.x * 0.42, h * 0.5, size.z * 0.42), top_scale, rgb(all_c));
    }
}

/// Far stand-in for a conifer that is widest at the bottom (snow spruce): a short trunk and
/// one cone in the tree's average (snow-and-needle) colour. `add_far_prop` would see no
/// crown wider than the base and make it a block.
fn far_conifer(far: &mut MeshBuilder, near: &MeshBuilder, base: Vec3) {
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let (mut c, mut n) = ([0.0f32; 3], 0.0f32);
    for ch in &near.chunks {
        for v in &ch.vertices {
            let p = Vec3::from(v.pos);
            min = min.min(p);
            max = max.max(p);
            c = [c[0] + v.color[0] as f32, c[1] + v.color[1] as f32, c[2] + v.color[2] as f32];
            n += 255.0;
        }
    }
    if n == 0.0 {
        return;
    }
    let h = max.y - min.y;
    let r = (max.x - min.x).max(max.z - min.z) * 0.5;
    let col = shade([c[0] / n, c[1] / n, c[2] / n], 0.9);
    let y0 = min.y + h * 0.12;
    far.box_tapered(Mat4::from_translation(Vec3::new(base.x, (min.y + y0) * 0.5, base.z)), Vec3::new(r * 0.1, (y0 - min.y) * 0.5, r * 0.1), 0.8, rgb([0.35, 0.25, 0.2]));
    let half = (max.y - y0) * 0.5;
    far.frustum(Mat4::from_translation(Vec3::new(base.x, y0 + half, base.z)), r * 0.95, 0.0, half, 6, rgb(col), rgb(shade(col, 0.8)));
}

/// Circuits: is `p` on the track, kerbs, verge or a non-grass run-off (where nothing grows)?
fn circuit_clear_zone(track: &Track, p: Vec3, hint: &mut Option<usize>) -> bool {
    let q = track.query(p, *hint);
    *hint = Some(q.index);
    let hw = track.samples[q.index].half_width;
    let e = track.edge(q.index);
    let (kerb, ro) = if q.lateral < 0.0 { (e.kerb_left, e.runoff_left) } else { (e.kerb_right, e.runoff_right) };
    let clear = if ro.kind == rally_core::track::RunoffKind::Grass { 0.0 } else { ro.width };
    q.dist < (hw + kerb).max(hw + SHOULDER + clear) + 0.4
}

/// Small swaying vegetation (grass tufts, flowers, small bushes): wind-weighted vertices and low
fn is_small_foliage(m: &MeshBuilder) -> bool {
    let mut sway = false;
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for ch in &m.chunks {
        for v in &ch.vertices {
            sway |= v.color[3] < 255;
            lo = lo.min(v.pos[1]);
            hi = hi.max(v.pos[1]);
        }
    }
    sway && hi - lo < 1.6
}

pub fn prop_tiles(track: &Track, gpu: &mut Gpu) -> Vec<PropTile> {
    let mut tiles: HashMap<(i32, i32), (MeshBuilder, MeshBuilder)> = HashMap::new();
    let mut one = MeshBuilder::new();
    let mut hint = None;
    for p in &track.props {
        let key = ((p.pos.x / PROP_TILE).floor() as i32, (p.pos.z / PROP_TILE).floor() as i32);
        one.chunks.clear();
        models::add_prop(&mut one, p, &track.style);
        if track.is_circuit() && circuit_clear_zone(track, p.pos, &mut hint) && is_small_foliage(&one) {
            // no grass / flowers growing through kerbs, gravel traps, tarmac run-off or the track
            continue;
        }
        let t = tiles.entry(key).or_default();
        t.0.append(&one);
        if p.kind == PropKind::SnowSpruce {
            far_conifer(&mut t.1, &one, p.pos);
        } else {
            add_far_prop(&mut t.1, &one, p.pos);
        }
    }
    let mut keys: Vec<_> = tiles.keys().cloned().collect();
    keys.sort();
    let mut out = Vec::with_capacity(keys.len());
    let (mut nv, mut fv) = (0usize, 0usize);
    for k in keys {
        let (mut near, mut far) = tiles.remove(&k).unwrap();
        bake_ground_ao(&mut near, track);
        bake_ground_ao(&mut far, track);
        nv += near.vertex_count();
        fv += far.vertex_count();
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        for c in near.chunks.iter().chain(far.chunks.iter()) {
            if !c.vertices.is_empty() {
                min = min.min(c.min);
                max = max.max(c.max);
            }
        }
        if min.x > max.x {
            continue;
        }
        let far = if far.vertex_count() > 0 { Some(gpu.upload(&far)) } else { None };
        out.push(PropTile { near: gpu.upload(&near), far, min, max });
    }
    if super::bench::enabled() {
        println!("props: {} tiles, {}k verts full detail, {}k verts far LOD", out.len(), nv / 1000, fv / 1000);
    }
    out
}

// ---------------------------------------------------------------------------------- detail

struct Detail<'a> {
    m: &'a mut MeshBuilder,
    rng: Rng,
}

impl Detail<'_> {
    /// A tuft of `blades` thin triangles, base colour `base`, tips `tip`
    fn tuft(&mut self, p: Vec3, size: f32, blades: usize, base: [f32; 3], tip: [f32; 3]) {
        let up = Vec3::Y;
        for _ in 0..blades {
            let a = self.rng.range(0.0, std::f32::consts::TAU);
            let dir = Vec3::new(a.cos(), 0.0, a.sin());
            let side = Vec3::new(-dir.z, 0.0, dir.x);
            let off = dir * self.rng.range(0.0, 0.12) * size;
            let h = size * self.rng.range(0.6, 1.0);
            let w = 0.05 * size + 0.02;
            let lean = dir * h * self.rng.range(0.2, 0.55);
            let b = p + off;
            let t = b + up * h + lean;
            let tc = mix(tip, base, self.rng.range(0.0, 0.3));
            self.m.tri_smooth([(b - side * w, up, rgb(base)), (b + side * w, up, rgb(base)), (t, up, sway(rgb(tc), 1.0))]);
        }
    }

    fn flower(&mut self, p: Vec3, color: [f32; 3], stem: [f32; 3]) {
        let h = self.rng.range(0.22, 0.42);
        let up = Vec3::Y;
        let a = self.rng.range(0.0, std::f32::consts::TAU);
        let side = Vec3::new(a.cos(), 0.0, a.sin()) * 0.018;
        let top = p + up * h;
        self.m.tri_smooth([(p - side, up, rgb(stem)), (p + side, up, rgb(stem)), (top, up, sway(rgb(stem), 0.8))]);
        // little star of petals facing up
        let r = self.rng.range(0.06, 0.09);
        let petals = 5;
        let centre = sway(rgb([1.0, 0.9, 0.45]), 0.8);
        let pc = sway(rgb(color), 0.8);
        for k in 0..petals {
            let a0 = a + k as f32 / petals as f32 * std::f32::consts::TAU;
            let a1 = a0 + 0.9;
            let p0 = top + Vec3::new(a0.cos(), 0.15, a0.sin()) * r;
            let p1 = top + Vec3::new(a1.cos(), 0.15, a1.sin()) * r;
            self.m.tri_smooth([(top + up * 0.01, up, centre), (p1, up, pc), (p0, up, pc)]);
        }
    }

    fn pebble(&mut self, p: Vec3, size: f32, color: [f32; 3]) {
        let rot = Quat::from_rotation_y(self.rng.range(0.0, 6.28)) * Quat::from_rotation_x(self.rng.range(-0.2, 0.2));
        let m = Mat4::from_rotation_translation(rot, p + Vec3::Y * size * 0.2);
        self.m.box_tapered(m, Vec3::new(size, size * 0.45, size * 0.8), 0.55, rgb(color));
    }

    fn leaf(&mut self, p: Vec3, color: [f32; 3]) {
        let a = self.rng.range(0.0, 6.28);
        let d = Vec3::new(a.cos(), 0.0, a.sin()) * 0.11;
        let s = Vec3::new(-d.z, 0.0, d.x) * 0.6;
        let q = p + Vec3::Y * 0.03;
        let c = rgb(color);
        let n = Vec3::Y;
        self.m.tri_smooth([(q - d, n, c), (q + s, n, c), (q + d, n, c)]);
        self.m.tri_smooth([(q - d, n, c), (q + d, n, c), (q - s, n, c)]);
    }
}

/// Grass tufts, flowers, pebbles and leaves scattered along the road, merged per 32 m tile.
pub fn detail_mesh(track: &Track, painter: &GroundPainter) -> MeshBuilder {
    let st = &track.style;
    let hf = &track.terrain;
    let biome = track.biome;
    let n = track.samples.len();
    let mut tiles: HashMap<(i32, i32), MeshBuilder> = HashMap::new();
    let mut rng = Rng::new(track.params.seed ^ 0xD37A11);
    let flowers: [[f32; 3]; 5] = [[0.98, 0.97, 0.95], [0.99, 0.86, 0.35], [0.96, 0.62, 0.72], [0.74, 0.64, 0.95], [0.55, 0.72, 0.98]];
    let mut hint = None;
    for i in 0..n {
        let smp = &track.samples[i];
        // loose stones on gravel / dirt sections (thinning out across surface transitions)
        let look = road_look_at(track, i);
        let stones = (look.stones * 4.0 * rng.f32()).round() as usize;
        for _ in 0..stones {
            let fr = Vec3::new(smp.right.x, 0.0, smp.right.z).normalize();
            let along = Vec3::new(smp.tangent.x, 0.0, smp.tangent.z).normalize();
            // mostly near the edges and between the ruts, where tyres don't sweep them away
            let u = rng.range(-1.0, 1.0);
            let lat = u.signum() * (u.abs().powf(0.6)) * (smp.half_width + 0.3);
            let p = smp.pos + fr * lat + along * rng.range(-1.0, 1.0);
            let y = hf.height(p.x, p.z) + 0.03;
            let key = ((p.x / 32.0).floor() as i32, (p.z / 32.0).floor() as i32);
            let mut d = Detail { m: tiles.entry(key).or_default(), rng: Rng::new(rng.next_u64()) };
            let c = mix(look.edge, look.rut, rng.f32());
            d.pebble(Vec3::new(p.x, y, p.z), rng.range(0.035, 0.075), shade(c, rng.range(0.85, 1.12)));
        }
        let fr = Vec3::new(smp.right.x, 0.0, smp.right.z).normalize();
        let along = Vec3::new(smp.tangent.x, 0.0, smp.tangent.z).normalize();
        for side in [-1.0f32, 1.0] {
            let count = match biome {
                Biome::Snow | Biome::Taiga | Biome::BirchForest => 5,
                Biome::Desert => 6,
                _ => 12,
            };
            for _ in 0..count {
                // denser close to the road, thinning out with distance
                let u = rng.f32();
                let lat = smp.half_width + 0.7 + u * u * 16.0;
                let p2 = smp.pos + fr * side * lat + along * rng.range(-1.0, 1.0);
                let (y, nrm) = hf.sample(p2.x, p2.z);
                if nrm.y < 0.82 {
                    continue;
                }
                if let Some(w) = track.water_level {
                    if y < w + 0.25 {
                        continue;
                    }
                }
                let q = track.query(Vec3::new(p2.x, y, p2.z), hint);
                hint = Some(q.index);
                let hw = track.samples[q.index].half_width;
                if q.dist < hw + 0.5 {
                    continue;
                }
                // rice terraces: no grass growing out of the paddy water
                if biome == Biome::RiceTerraces && nrm.y > 0.985 && q.dist > 14.0 {
                    continue;
                }
                if track.is_circuit() {
                    // circuits: tidy verges, nothing growing through kerbs, gravel or tarmac run-off
                    let e = track.edge(q.index);
                    let ro = if q.lateral < 0.0 { e.runoff_left } else { e.runoff_right };
                    let clear = if ro.kind == rally_core::track::RunoffKind::Grass { 0.0 } else { ro.width };
                    if q.dist < hw + SHOULDER + clear + 0.4 {
                        continue;
                    }
                }
                let p = Vec3::new(p2.x, y - 0.02, p2.z);
                let key = ((p.x / 32.0).floor() as i32, (p.z / 32.0).floor() as i32);
                let mut d = Detail { m: tiles.entry(key).or_default(), rng: Rng::new(rng.next_u64()) };
                let g = painter.color(p.x, y, p.z, nrm.y, false);
                let r = rng.f32();
                let near_shoulder = q.dist < hw + SHOULDER + 0.8;
                match biome {
                    Biome::Meadow | Biome::Coast | Biome::Poland | Biome::Philippines | Biome::RiceTerraces => {
                        if r < 0.13 && !near_shoulder {
                            let c = flowers[rng.range_i(0, if biome == Biome::Coast { 3 } else { 5 }) as usize];
                            for _ in 0..rng.range_i(2, 5) {
                                let o = Vec3::new(rng.range(-0.35, 0.35), 0.0, rng.range(-0.35, 0.35));
                                d.flower(p + o, c, [0.32, 0.55, 0.26]);
                            }
                        } else if r < 0.16 {
                            d.pebble(p, rng.range(0.07, 0.16), shade(st.cliff, rng.range(0.95, 1.15)));
                        } else {
                            let base = shade(g, 0.72);
                            let tip = mix(shade(g, 1.15), [0.85, 0.92, 0.5], 0.25);
                            d.tuft(p, rng.range(0.35, 0.7), rng.range_i(4, 7) as usize, base, tip);
                        }
                    }
                    Biome::Autumn => {
                        if r < 0.35 {
                            for _ in 0..rng.range_i(2, 5) {
                                let o = Vec3::new(rng.range(-0.6, 0.6), 0.0, rng.range(-0.6, 0.6));
                                let c = st.leaves[rng.range_i(0, 3) as usize];
                                d.leaf(p + o, shade(c, rng.range(0.85, 1.1)));
                            }
                        } else if r < 0.42 {
                            d.pebble(p, rng.range(0.07, 0.15), shade(st.cliff, rng.range(0.95, 1.15)));
                        } else if r < 0.47 && !near_shoulder {
                            d.flower(p, [0.98, 0.86, 0.35], [0.45, 0.5, 0.25]);
                        } else {
                            let base = shade(g, 0.7);
                            let tip = mix(shade(g, 1.2), [0.95, 0.8, 0.45], 0.35);
                            d.tuft(p, rng.range(0.35, 0.7), rng.range_i(4, 7) as usize, base, tip);
                        }
                    }
                    Biome::Snow | Biome::Taiga => {
                        if r < 0.35 {
                            d.pebble(p, rng.range(0.08, 0.2), shade(st.cliff, rng.range(0.95, 1.2)));
                        } else if r < 0.55 {
                            // little snow lump
                            let s = rng.range(0.15, 0.35);
                            d.m.blob(Mat4::from_translation(p), Vec3::new(s * 1.4, s * 0.55, s), 2, 6, rgb([0.95, 0.97, 1.0]));
                        } else {
                            d.tuft(p, rng.range(0.25, 0.45), rng.range_i(3, 6) as usize, [0.35, 0.42, 0.36], [0.62, 0.70, 0.58]);
                        }
                    }
                    Biome::BirchForest => {
                        if r < 0.3 {
                            // little lumps of snow
                            let s = rng.range(0.15, 0.35);
                            d.m.blob(Mat4::from_translation(p), Vec3::new(s * 1.4, s * 0.55, s), 2, 6, rgb([0.96, 0.97, 1.0]));
                        } else if r < 0.4 {
                            // a birch twig fallen on the snow
                            d.pebble(p, rng.range(0.1, 0.2), shade([0.40, 0.30, 0.28], rng.range(0.9, 1.15)));
                        } else {
                            // dry grass and seed heads sticking out of the drift
                            d.tuft(p, rng.range(0.25, 0.5), rng.range_i(3, 6) as usize, [0.52, 0.42, 0.30], [0.80, 0.68, 0.46]);
                        }
                    }
                    Biome::Forest => {
                        if r < 0.3 {
                            // old beech leaves
                            for _ in 0..rng.range_i(2, 4) {
                                let o = Vec3::new(rng.range(-0.6, 0.6), 0.0, rng.range(-0.6, 0.6));
                                d.leaf(p + o, shade([0.55, 0.38, 0.22], rng.range(0.85, 1.15)));
                            }
                        } else if r < 0.4 {
                            d.pebble(p, rng.range(0.07, 0.18), shade(st.cliff, rng.range(0.9, 1.15)));
                        } else if r < 0.6 && !near_shoulder {
                            // ferns
                            d.tuft(p, rng.range(0.5, 0.85), rng.range_i(5, 8) as usize, [0.22, 0.38, 0.16], [0.45, 0.62, 0.28]);
                        } else {
                            let base = shade(g, 0.7);
                            let tip = mix(shade(g, 1.15), [0.7, 0.8, 0.4], 0.2);
                            d.tuft(p, rng.range(0.3, 0.6), rng.range_i(4, 7) as usize, base, tip);
                        }
                    }
                    Biome::Croatia => {
                        // white limestone stones, sage and dry grass, lavender and yellow broom
                        if r < 0.3 {
                            d.pebble(p, rng.range(0.07, 0.22), shade(st.cliff, rng.range(0.92, 1.12)));
                        } else if r < 0.4 && !near_shoulder {
                            let c = if rng.chance(0.6) { [0.66, 0.52, 0.88] } else { [0.98, 0.86, 0.30] };
                            for _ in 0..rng.range_i(2, 5) {
                                let o = Vec3::new(rng.range(-0.35, 0.35), 0.0, rng.range(-0.35, 0.35));
                                d.flower(p + o, c, [0.44, 0.52, 0.36]);
                            }
                        } else {
                            let base = shade(g, 0.7);
                            let tip = mix(shade(g, 1.15), [0.86, 0.82, 0.56], 0.35);
                            d.tuft(p, rng.range(0.3, 0.6), rng.range_i(4, 7) as usize, base, tip);
                        }
                    }
                    Biome::CottonSavanna => {
                        // tall dry grass, red laterite pebbles, the odd yellow flower
                        if r < 0.25 {
                            d.pebble(p, rng.range(0.07, 0.18), shade([0.70, 0.38, 0.24], rng.range(0.85, 1.15)));
                        } else if r < 0.3 && !near_shoulder {
                            d.flower(p, [0.98, 0.84, 0.30], [0.50, 0.52, 0.28]);
                        } else {
                            d.tuft(p, rng.range(0.4, 0.8), rng.range_i(4, 8) as usize, shade(g, 0.72), [0.92, 0.82, 0.50]);
                        }
                    }
                    Biome::Desert => {
                        if r < 0.5 {
                            d.pebble(p, rng.range(0.07, 0.22), shade(st.cliff, rng.range(0.9, 1.15)));
                        } else if r < 0.58 && !near_shoulder {
                            d.flower(p, [0.98, 0.55, 0.62], [0.45, 0.6, 0.35]);
                        } else {
                            d.tuft(p, rng.range(0.3, 0.55), rng.range_i(4, 8) as usize, [0.62, 0.58, 0.36], [0.88, 0.80, 0.5]);
                        }
                    }
                }
            }
        }
    }
    let mut m = MeshBuilder::new();
    let mut keys: Vec<_> = tiles.keys().cloned().collect();
    keys.sort();
    for k in keys {
        m.begin_chunk();
        m.append(&tiles[&k]);
    }
    m
}

// ---------------------------------------------------------------------------------- sky

fn sky_dome() -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let rings = 12;
    let segs = 24;
    let r = 1000.0;
    for i in 0..rings {
        let p0 = -0.35 + i as f32 / rings as f32 * (std::f32::consts::FRAC_PI_2 + 0.35);
        let p1 = -0.35 + (i + 1) as f32 / rings as f32 * (std::f32::consts::FRAC_PI_2 + 0.35);
        for j in 0..segs {
            let t0 = j as f32 / segs as f32 * std::f32::consts::TAU;
            let t1 = (j + 1) as f32 / segs as f32 * std::f32::consts::TAU;
            let pt = |p: f32, t: f32| Vec3::new(p.cos() * t.cos(), p.sin(), p.cos() * t.sin()) * r;
            let v = [pt(p0, t0), pt(p0, t1), pt(p1, t1), pt(p1, t0)];
            let c = [255u8; 4];
            m.tri_smooth([(v[0], Vec3::Y, c), (v[1], Vec3::Y, c), (v[2], Vec3::Y, c)]);
            m.tri_smooth([(v[0], Vec3::Y, c), (v[2], Vec3::Y, c), (v[3], Vec3::Y, c)]);
        }
    }
    // bottom cap so nothing shows through below the horizon
    let cap = Vec3::new(0.0, -r, 0.0);
    for j in 0..segs {
        let t0 = j as f32 / segs as f32 * std::f32::consts::TAU;
        let t1 = (j + 1) as f32 / segs as f32 * std::f32::consts::TAU;
        let p = -0.35f32;
        let a = Vec3::new(p.cos() * t0.cos(), p.sin(), p.cos() * t0.sin()) * r;
        let b = Vec3::new(p.cos() * t1.cos(), p.sin(), p.cos() * t1.sin()) * r;
        m.tri_smooth([(a, Vec3::Y, [255; 4]), (cap, Vec3::Y, [255; 4]), (b, Vec3::Y, [255; 4])]);
    }
    m
}

/// Smooth-shaded puff (sphere with radial normals) for fluffy clouds
fn puff(m: &mut MeshBuilder, c: Vec3, s: Vec3, col: impl Fn(Vec3) -> [u8; 4], flat_bottom: f32) {
    let rings = 5;
    let segs = 9;
    let mut pts = Vec::new();
    for r in 0..=rings {
        let phi = r as f32 / rings as f32 * std::f32::consts::PI;
        let mut row = Vec::new();
        for k in 0..segs {
            let th = k as f32 / segs as f32 * std::f32::consts::TAU;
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
            m.tri_smooth([cv(0), cv(2), cv(1)]);
            m.tri_smooth([cv(0), cv(3), cv(2)]);
        }
    }
}

fn clouds_mesh(track: &Track, st: &BiomeStyle) -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let mut rng = Rng::new(track.params.seed ^ 0xC10D);
    let r = 800.0;
    let count = match track.biome {
        Biome::Desert => 9,
        Biome::Autumn => 18,
        _ => 15,
    };
    for _ in 0..count {
        let a = rng.range(0.0, 6.28);
        let el: f32 = rng.range(0.07, 0.4);
        let dist = r * rng.range(0.75, 1.0);
        let c = Vec3::new(el.cos() * a.cos(), el.sin(), el.cos() * a.sin()) * dist;
        let size = rng.range(0.6, 1.25) * (0.6 + el);
        let tangent = Vec3::new(-a.sin(), 0.0, a.cos());
        // haze: low clouds melt into the horizon colour
        let haze = smoothstep(0.35, 0.05, el) * 0.45;
        let white = mix([1.0, 0.99, 0.97], st.sky_horizon, haze);
        let belly = mix([0.84, 0.86, 0.95], st.sky_horizon, haze * 0.6);
        let base_y = c.y;
        let puffs = rng.range_i(4, 8);
        for k in 0..puffs {
            let t = (k as f32 / (puffs - 1) as f32 - 0.5) * 2.0;
            let off = tangent * t * 70.0 * size + Vec3::new(rng.range(-12.0, 12.0), 0.0, rng.range(-12.0, 12.0));
            let rad = (1.0 - t.abs() * 0.45) * rng.range(28.0, 42.0) * size;
            let sc = Vec3::new(rad * 1.2, rad * 0.75, rad);
            let center = c + off + Vec3::Y * (sc.y * 0.35);
            let ext = sc.y * 1.1;
            puff(&mut m, center, sc, |p| rgb(mix(belly, white, smoothstep(base_y - ext * 0.3, base_y + ext, p.y))), 0.35);
        }
    }
    m
}

/// Layered distant hills/mountains with baked aerial perspective (farther = paler).
fn hills_mesh(track: &Track, st: &BiomeStyle) -> MeshBuilder {
    let hf = &track.terrain;
    let size = hf.size();
    let center = Vec3::new(hf.origin.x + size.x * 0.5, 0.0, hf.origin.y + size.y * 0.5);
    // The hills follow the terrain's rectangular outline (distance to the rectangle edge in
    // each direction + a layer offset). A circle sized from the longer side left the corners
    // of long point-to-point stages OUTSIDE the ring: a stage starting near a corner then
    // looked straight at the inner wall of the hills, which fog turned into a flat plane.
    let (hx, hz) = (size.x * 0.5 * 1.02, size.y * 0.5 * 1.02);
    let rect_dist = |a: f32| -> f32 {
        let (c, s) = (a.cos().abs().max(1e-4), a.sin().abs().max(1e-4));
        (hx / c).min(hz / s)
    };
    let segs = 120;
    let mut m = MeshBuilder::new();
    let seed = track.params.seed as u32 + 11;
    let haze = mix(st.fog, st.sky_horizon, 0.5);
    let layers: [(f32, f32, f32, f32); 3] = [
        // (distance, height scale, haze amount, noise freq)
        (420.0, 5.5, 0.42, 2.5),
        (230.0, 3.4, 0.22, 3.4),
        (70.0, 1.6, 0.06, 5.0),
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
        _ => [0.42, 0.55, 0.62],
    };
    // Croatian Coast: where the terrain's edge lies under the sea the hills become a chain of
    // islands rising from the water; where it is mountain they carry the mountain on.
    // Per ring vertex: how much it is land (0 sea .. 1 land) and the terrain edge height.
    let croatia = track.biome == Biome::Croatia;
    let water = track.water_level.unwrap_or(0.0);
    let (landness, edge_h): (Vec<f32>, Vec<f32>) = if croatia {
        let raw: Vec<(f32, f32)> = (0..segs)
            .map(|i| {
                let a = i as f32 / segs as f32 * std::f32::consts::TAU;
                let d = Vec3::new(a.cos(), 0.0, a.sin());
                let mut h = f32::MIN;
                for k in [0.9f32, 0.95, 0.99] {
                    let p = center + d * rect_dist(a) / 1.02 * k;
                    h = h.max(hf.height(p.x, p.z));
                }
                (smoothstep(water + 1.0, water + 10.0, h), h.max(water))
            })
            .collect();
        // smoothed round the ring so coast and mountain fade into each other
        (0..segs)
            .map(|i| {
                let (mut l, mut e) = (0.0, 0.0);
                for k in -5i32..=5 {
                    let r = raw[(i as i32 + k).rem_euclid(segs as i32) as usize];
                    l += r.0;
                    e += r.1;
                }
                (l / 11.0, e / 11.0)
            })
            .unzip()
    } else {
        (Vec::new(), Vec::new())
    };
    for (li, &(dist, hs, hz, freq)) in layers.iter().enumerate() {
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
        let coast_h = |i: usize, a: f32| -> (f32, f32) {
            let i = i % segs;
            let land = landness[i];
            // islands: long humps with open sea between them; none on the nearest layer
            let n = noise::fbm(a.cos() * freq * 0.9 + 50.0, a.sin() * freq * 0.9, 3, lseed + 77);
            let (thr, tall) = [(-0.1, 0.22), (0.0, 0.26), (9.0, 0.0)][li];
            let isl = smoothstep(thr, thr + 0.3, n);
            let island = isl * (0.35 + 0.65 * (1.0 - (noise::fbm(a.cos() * freq * 3.0, a.sin() * freq * 3.0, 2, lseed + 9)).abs())) * st.hill_amp * hs * tall;
            let h_sea = water - 3.0 + (island + 3.0) * isl;
            let h_land = edge_h[i] + (h_at(a) - 8.0) * 0.9 + 6.0;
            let top = h_sea + (h_land - h_sea) * land;
            let bottom = (water - 3.0) + (edge_h[i] - 8.0 - (water - 3.0)) * land;
            (top, bottom)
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
        let col_low = mix(shade(base, 0.85), haze, hz + 0.08);
        let col_high = mix(base, haze, hz);
        let snow = track.biome == Biome::Snow || (li == 0 && !matches!(track.biome, Biome::Desert | Biome::Coast | Biome::CottonSavanna | Biome::Croatia));
        for i in 0..segs {
            let a0 = i as f32 / segs as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / segs as f32 * std::f32::consts::TAU;
            let d0 = Vec3::new(a0.cos(), 0.0, a0.sin());
            let d1 = Vec3::new(a1.cos(), 0.0, a1.sin());
            let (h0, h1) = (h_at(a0), h_at(a1));
            // `dist` is the layer's offset beyond the terrain edge in this direction
            let (r0a, r1a) = (rect_dist(a0) + dist, rect_dist(a1) + dist);
            let ((h0, b0), (h1, b1)) = if croatia { (coast_h(i, a0), coast_h(i + 1, a1)) } else { ((h0, -30.0), (h1, -30.0)) };
            let top0 = center + d0 * r0a + Vec3::Y * h0;
            let top1 = center + d1 * r1a + Vec3::Y * h1;
            // halfway up the slope (islands and coast mountains: from their own foot)
            let mid_y = |h: f32, b: f32| if croatia { b + (h - b) * 0.55 } else { h * 0.45 };
            let mid0 = center + d0 * (r0a - 25.0) + Vec3::Y * mid_y(h0, b0);
            let mid1 = center + d1 * (r1a - 25.0) + Vec3::Y * mid_y(h1, b1);
            let bot0 = center + d0 * (r0a - 50.0) + Vec3::Y * b0;
            let bot1 = center + d1 * (r1a - 50.0) + Vec3::Y * b1;
            let peak = |h: f32| -> [f32; 3] {
                let t = smoothstep(st.hill_amp * hs * 0.55, st.hill_amp * hs * 0.85, h);
                if snow && li == 0 { mix(col_high, mix([0.97, 0.97, 1.0], haze, hz * 0.6), t) } else { col_high }
            };
            let n = Vec3::Y;
            let (cl, cm0, cm1) = (rgb(col_low), rgb(mix(col_low, col_high, 0.6)), rgb(mix(col_low, col_high, 0.6)));
            m.tri_smooth([(bot0, n, cl), (mid1, n, cm1), (bot1, n, cl)]);
            m.tri_smooth([(bot0, n, cl), (mid0, n, cm0), (mid1, n, cm1)]);
            m.tri_smooth([(mid0, n, cm0), (top1, n, rgb(peak(h1))), (mid1, n, cm1)]);
            m.tri_smooth([(mid0, n, cm0), (top0, n, rgb(peak(h0))), (top1, n, rgb(peak(h1)))]);
        }
    }
    m
}

/// Flat fogged ground beyond the terrain edge (dry biomes have no sea there), so the far
/// hills sit on land instead of floating over the sky dome's haze.
fn apron_mesh(track: &Track) -> MeshBuilder {
    let hf = &track.terrain;
    let size = hf.size();
    let center = Vec3::new(hf.origin.x + size.x * 0.5, 0.0, hf.origin.y + size.y * 0.5);
    let mut edge_min = f32::MAX;
    for ix in 0..hf.nx {
        edge_min = edge_min.min(hf.get(ix, 0)).min(hf.get(ix, hf.nz - 1));
    }
    for iz in 0..hf.nz {
        edge_min = edge_min.min(hf.get(0, iz)).min(hf.get(hf.nx - 1, iz));
    }
    let y = edge_min - 1.5;
    let r_in = size.x.min(size.y) * 0.45;
    let r_out = size.x.max(size.y) * 0.5 + 900.0;
    let st = &track.style;
    let c_in = rgb(mix(st.ground_a, st.ground_b, 0.5));
    let c_out = rgb(mix(mix(st.ground_a, st.ground_b, 0.5), st.fog, 0.5));
    let mut m = MeshBuilder::new();
    let segs = 48;
    for i in 0..segs {
        let a0 = i as f32 / segs as f32 * std::f32::consts::TAU;
        let a1 = (i + 1) as f32 / segs as f32 * std::f32::consts::TAU;
        let d0 = Vec3::new(a0.cos(), 0.0, a0.sin());
        let d1 = Vec3::new(a1.cos(), 0.0, a1.sin());
        let (i0, i1) = (center + d0 * r_in + Vec3::Y * y, center + d1 * r_in + Vec3::Y * y);
        let (o0, o1) = (center + d0 * r_out + Vec3::Y * y, center + d1 * r_out + Vec3::Y * y);
        tri_up(&mut m, [(i0, c_in), (o1, c_out), (o0, c_out)]);
        tri_up(&mut m, [(i0, c_in), (i1, c_in), (o1, c_out)]);
    }
    m
}

// ---------------------------------------------------------------------------------- water

/// Water surface over the terrain grid (5 m cells, only where it can be seen) plus a coarse
/// outer apron. Vertex alpha = depth below the water level (0..4 m) for colour and foam.
fn water_mesh(track: &Track, level: f32) -> MeshBuilder {
    let hf = &track.terrain;
    let st = &track.style;
    let mut m = MeshBuilder::new();
    let step = 2usize;
    let tile = 16usize; // cells (of `step` terrain cells) per tile
    let deep = shade(st.water, 0.85);
    let enc = |depth: f32| -> [u8; 4] { rgba(deep, (depth / 4.0).clamp(0.0, 1.0)) };
    let gx = (hf.nx - 1) / step;
    let gz = (hf.nz - 1) / step;
    let vpos = |ix: usize, iz: usize| -> (Vec3, f32) {
        let x = hf.origin.x + (ix * step) as f32 * hf.cell;
        let z = hf.origin.y + (iz * step) as f32 * hf.cell;
        let h = hf.get(ix * step, iz * step);
        (Vec3::new(x, level, z), level - h)
    };
    for tz in (0..gz).step_by(tile) {
        for tx in (0..gx).step_by(tile) {
            let mut ch = MeshChunk { min: Vec3::splat(f32::MAX), max: Vec3::splat(f32::MIN), ..Default::default() };
            let w = (tx + tile).min(gx) - tx + 1;
            let h = (tz + tile).min(gz) - tz + 1;
            for iz in 0..h {
                for ix in 0..w {
                    let (p, d) = vpos(tx + ix, tz + iz);
                    ch.vertices.push(Vertex { pos: p.to_array(), normal: [0.0, 1.0, 0.0], color: enc(d) });
                }
            }
            for iz in 0..h - 1 {
                for ix in 0..w - 1 {
                    // visible if any terrain vertex in the cell is below the surface
                    let mut wet = false;
                    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (_, d) = vpos(tx + ix + dx, tz + iz + dz);
                        wet |= d > -0.3;
                    }
                    if !wet {
                        continue;
                    }
                    let i0 = (iz * w + ix) as u16;
                    let i1 = i0 + 1;
                    let i2 = i0 + w as u16;
                    let i3 = i2 + 1;
                    ch.indices.extend_from_slice(&[i0, i2, i3, i0, i3, i1]);
                    for i in [i0, i1, i2, i3] {
                        let p = Vec3::from(ch.vertices[i as usize].pos);
                        ch.min = ch.min.min(p);
                        ch.max = ch.max.max(p);
                    }
                }
            }
            if !ch.indices.is_empty() {
                m.chunks.push(ch);
            }
        }
    }
    // outer apron (deep water beyond the terrain)
    m.begin_chunk();
    let size = hf.size();
    let (x0, z0) = (hf.origin.x, hf.origin.y);
    let (x1, z1) = (x0 + (gx * step) as f32 * hf.cell, z0 + (gz * step) as f32 * hf.cell);
    let e = 900.0;
    let _ = size;
    let col = enc(4.0);
    let quad = |m: &mut MeshBuilder, ax: f32, az: f32, bx: f32, bz: f32| {
        let n = Vec3::Y;
        let (a, b, c, d) = (Vec3::new(ax, level, az), Vec3::new(bx, level, az), Vec3::new(bx, level, bz), Vec3::new(ax, level, bz));
        m.tri_smooth([(a, n, col), (d, n, col), (c, n, col)]);
        m.tri_smooth([(a, n, col), (c, n, col), (b, n, col)]);
    };
    quad(&mut m, x0 - e, z0 - e, x1 + e, z0);
    quad(&mut m, x0 - e, z1, x1 + e, z1 + e);
    quad(&mut m, x0 - e, z0, x0, z1);
    quad(&mut m, x1, z0, x1 + e, z1);
    m
}

// ---------------------------------------------------------------------------------- scene

/// Debug/screenshot helper: a low camera on the road (`spec` = "crest", "bank" or a 0..1
/// fraction of the lap) looking along it, for checking the road/terrain seam.
pub fn road_viewpoint(track: &Track, spec: &str) -> (Vec3, Vec3) {
    let n = track.samples.len();
    let idx = match spec {
        "crest" => (0..n)
            .max_by(|&a, &b| {
                let c = |i: usize| track.samples[(i + n - 6) % n].pos.y + track.samples[(i + 6) % n].pos.y - 2.0 * track.samples[i].pos.y;
                c(b).partial_cmp(&c(a)).unwrap()
            })
            .unwrap_or(0),
        "bank" => (0..n).max_by(|&a, &b| track.samples[a].bank.abs().partial_cmp(&track.samples[b].bank.abs()).unwrap()).unwrap_or(0),
        f => ((f.parse::<f32>().unwrap_or(0.3).fract() * n as f32) as usize).min(n - 1),
    };
    let i0 = (idx + n - 12) % n;
    let s0 = &track.samples[i0];
    let fr = Vec3::new(s0.right.x, 0.0, s0.right.z).normalize();
    let eye = s0.pos + fr * (s0.half_width * 0.55) + Vec3::Y * 0.45;
    let t = &track.samples[(idx + 6) % n];
    (eye, t.pos + Vec3::Y * 0.2)
}

/// Debug/screenshot helper: a viewpoint on the road looking out over nearby water.
pub fn water_viewpoint(track: &Track) -> Option<(Vec3, Vec3)> {
    let level = track.water_level?;
    let hf = &track.terrain;
    let n = track.samples.len();
    for i in (0..n).step_by(5) {
        let smp = &track.samples[i];
        let fr = Vec3::new(smp.right.x, 0.0, smp.right.z).normalize();
        for side in [-1.0f32, 1.0] {
            for k in 2..14 {
                let p = smp.pos + fr * side * (k as f32 * 5.0);
                if hf.contains(p.x, p.z) && hf.height(p.x, p.z) < level - 0.8 {
                    let eye = smp.pos - fr * side * 4.0 + Vec3::Y * 3.5;
                    return Some((eye, Vec3::new(p.x, level, p.z) + smp.tangent * 6.0));
                }
            }
        }
    }
    None
}

impl Scene {
    pub fn build(track: &Track, gpu: &mut Gpu) -> Scene {
        let tod = time_of_day(track);
        let look = look_for(track, tod);
        let st = &look;
        let painter = GroundPainter::new(track);
        let terrain = terrain_tiles(track, &painter, gpu);
        let road = gpu.upload(&road_mesh(track, &painter));
        let structures = gpu.upload(&structures_mesh(track));
        let props = prop_tiles(track, gpu);
        let detail = gpu.upload(&detail_mesh(track, &painter));
        let sky = gpu.upload(&sky_dome());
        let clouds = gpu.upload(&clouds_mesh(track, st));
        let hills = gpu.upload(&hills_mesh(track, st));
        let water = track.water_level.map(|w| gpu.upload(&water_mesh(track, w)));
        let apron = if track.water_level.is_none() { Some(gpu.upload(&apron_mesh(track))) } else { None };
        let water_shallow = match track.biome {
            Biome::Snow | Biome::Taiga | Biome::BirchForest => [0.62, 0.86, 0.92],
            Biome::Autumn => [0.48, 0.72, 0.68],
            // the famously clear Adriatic: turquoise over the white pebbles
            Biome::Croatia => [0.36, 0.86, 0.86],
            _ => [0.45, 0.85, 0.82],
        };
        Scene {
            terrain,
            road,
            structures,
            props,
            detail,
            water,
            sky,
            clouds,
            hills,
            apron,
            env: Environment { sun_dir: n3(st.sun_dir), sun_color: st.sun_color, ambient: st.ambient, fog_color: st.fog, fog_density: st.fog_density, time: 0.0, night: if tod == TimeOfDay::Night { 1.0 } else { 0.0 }, aurora: if tod == TimeOfDay::Night && track.biome == Biome::Taiga { 1.0 } else { 0.0 } },
            sky_top: st.sky_top,
            sky_horizon: st.sky_horizon,
            water_level: track.water_level,
            water_shallow,
            // the deep Adriatic blue mirrors more of the sky's zenith
            water_sky: if track.biome == Biome::Croatia { 0.65 } else { 0.35 },
            grade: {
                let mut g = grade_for(track.biome);
                if tod == TimeOfDay::Night {
                    // moonlit blue grade, stronger glow on lamps, darker corners
                    g.warmth = 0.0;
                    g.saturation *= 0.9;
                    g.lift = [0.93, 0.97, 1.10];
                    g.gain = [1.02, 1.0, 1.0];
                    g.bloom *= 1.8;
                    g.softness += 0.25;
                    g.threshold = (g.threshold * 0.8).min(0.75);
                    g.vignette += 0.25;
                }
                if tod == TimeOfDay::Sunset {
                    g.warmth += 0.55;
                    g.bloom *= 1.35;
                    g.softness += 0.15;
                    g.lift = [g.lift[0] * 1.0, g.lift[1] * 0.96, g.lift[2] * 1.05];
                }
                if tod == TimeOfDay::Golden {
                    g.warmth += 0.4;
                    g.bloom *= 1.15;
                    g.softness += 0.1;
                    g.lift = [g.lift[0] * 0.99, g.lift[1] * 0.97, g.lift[2] * 1.03];
                }
                g
            },
            time_of_day: tod,
            biome: track.biome,
            key: SCENE_KEY.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// Fair-weather cloud cover of the sky Max draws (the puffs of `clouds_mesh` otherwise)
    fn cloud_cover(&self) -> f32 {
        match self.biome {
            Biome::Desert => 0.22,
            Biome::CottonSavanna => 0.42,
            Biome::Croatia => 0.38,
            Biome::Philippines | Biome::RiceTerraces | Biome::Coast => 0.60,
            Biome::Taiga | Biome::BirchForest => 0.40,
            _ => 0.52,
        }
    }

    /// Water level if any of the water can be seen in `view` (worth a mirror image)
    pub fn mirror_level(&self, view: &View) -> Option<f32> {
        let level = self.water_level?;
        let near = |c: &super::gpu::GpuChunk| view.eye.clamp(c.min, c.max).distance(view.eye) < 700.0;
        self.water.as_ref()?.chunks.iter().any(|c| near(c) && view.aabb_visible(c.min, c.max)).then_some(level)
    }

    /// What the water mirrors: everything but the ground right at the camera's feet
    /// (`view` = the mirrored view, `cam_eye` = the real camera for the LOD choice)
    pub fn draw_mirrored(&self, gpu: &mut Gpu, view: &View, cam_eye: Vec3) {
        let env = self.env;
        gpu.set_cloud_cover(self.cloud_cover());
        gpu.draw_sky(&self.sky, view, &env, self.sky_top, self.sky_horizon);
        self.draw_hills(gpu, view);
        self.draw_terrain(gpu, view, cam_eye, 1);
        gpu.draw(&self.road, view, &env, Mat4::IDENTITY, &DrawParams { vertex_gloss: true, cast_shadow: false, ..Default::default() }, false);
        gpu.draw(&self.structures, view, &env, Mat4::IDENTITY, &DrawParams { rim: 0.3, ..Default::default() }, false);
        self.draw_props(gpu, view, cam_eye, &DrawParams { rim: 0.35, ..Default::default() });
    }

    /// Casters of the far shadow cascade: hills and scenery, no cars
    pub fn draw_far_casters(&self, gpu: &mut Gpu, light: &View, cam_eye: Vec3) {
        self.draw_terrain(gpu, light, cam_eye, 1);
        self.draw_shadow_casters(gpu, light, cam_eye);
    }

    fn draw_hills(&self, gpu: &mut Gpu, view: &View) {
        // the far hills always show through normal haze, but not through thick fog
        let env = &self.env;
        let fog_max = 0.62 + 0.38 * gpu.weather().murk();
        gpu.draw(&self.hills, view, env, Mat4::IDENTITY, &DrawParams { unlit: 0.6 * (1.0 - 0.85 * env.night), fog: true, fog_max, cast_shadow: false, receive_shadow: false, ..Default::default() }, false);
    }

    /// Terrain tiles around `lod_eye`; `min_lod` > 0 skips the finest meshes (mirror, shadows)
    fn draw_terrain(&self, gpu: &mut Gpu, view: &View, lod_eye: Vec3, min_lod: usize) {
        let env = self.env;
        // rice terraces: the terrain carries per-triangle gloss in vertex alpha (flooded paddies)
        let terrain_p = DrawParams { vertex_gloss: self.biome == Biome::RiceTerraces, material: Material::Ground, ..Default::default() };
        // nothing beyond the (weather-adjusted) fog wall
        let fog = gpu.weather().apply(&env).fog_density;
        let fog_out = if fog > 0.0 { 2.7 / fog } else { 1.0e5 };
        let mut vis: Vec<(f32, usize)> = Vec::with_capacity(96);
        for st in &self.terrain.supers {
            if !view.aabb_visible(st.min, st.max) {
                continue;
            }
            let d = lod_eye.clamp(st.min, st.max).distance(lod_eye);
            if d > fog_out && !super::perf_legacy() {
                continue;
            }
            if d > SUPER_DIST && !super::perf_legacy() {
                gpu.draw(&st.far, view, &env, Mat4::IDENTITY, &terrain_p, false);
                continue;
            }
            for &i in &st.tiles {
                let t = &self.terrain.tiles[i];
                if view.aabb_visible(t.min, t.max) {
                    vis.push((lod_eye.clamp(t.min, t.max).distance(lod_eye), i));
                }
            }
        }
        vis.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        for (d, i) in vis {
            if d > fog_out && !super::perf_legacy() {
                continue;
            }
            let t = &self.terrain.tiles[i];
            let want = if super::perf_legacy() || d < TERRAIN_LOD_DIST[0] { 0 } else if d < TERRAIN_LOD_DIST[1] { 1 } else { 2 };
            let want = want.max(min_lod);
            // finest available LOD at or above the wanted one
            if let Some(m) = (want..3).chain((0..want).rev()).find_map(|l| t.lods[l].as_ref()) {
                gpu.draw(m, view, &env, Mat4::IDENTITY, &terrain_p, false);
            }
        }
    }

    /// Opaque shadow casters (call between `gpu.begin_shadow` / `end_shadow` with the light view)
    /// `cam_eye` = the viewing camera (props LOD must match what the camera sees)
    pub fn draw_shadow_casters(&self, gpu: &mut Gpu, light: &View, cam_eye: Vec3) {
        let env = self.env;
        let p = DrawParams::default();
        gpu.draw(&self.structures, light, &env, Mat4::IDENTITY, &p, false);
        self.draw_props(gpu, light, cam_eye, &p);
    }

    pub fn draw_opaque(&self, gpu: &mut Gpu, view: &View) {
        let env = self.env;
        let skip = super::debug_skip;
        gpu.set_cloud_cover(self.cloud_cover());
        if !skip("sky") {
            gpu.draw_sky(&self.sky, view, &env, self.sky_top, self.sky_horizon);
        }
        if !skip("clouds") && !gpu.sky_has_clouds() {
            // fair-weather puffs melt into the overcast deck (pale, flat) and vanish under it
            let drift = Mat4::from_translation(Vec3::new(view.eye.x, 0.0, view.eye.z)) * Mat4::from_rotation_y(env.time * 0.004);
            let oc = gpu.weather().overcast;
            if oc < 0.55 {
                let t = oc / 0.55;
                // moonlit puffs at night: dark blue-grey shapes against the stars
                let g = (1.0 - 0.12 * t) * (1.0 - 0.86 * env.night);
                gpu.draw(&self.clouds, view, &env, drift, &DrawParams { unlit: 0.55 + 0.45 * t, tint: [g, g * 1.02, g * (1.0 + 0.3 * env.night), 1.0], fog: false, cast_shadow: false, receive_shadow: false, ..Default::default() }, false);
            }
        }
        if !skip("hills") {
            self.draw_hills(gpu, view);
        }
        let ground = DrawParams { cast_shadow: false, ..Default::default() };
        if let Some(a) = &self.apron {
            gpu.draw(a, view, &env, Mat4::IDENTITY, &DrawParams { receive_shadow: false, ..ground }, false);
        }
        if !skip("terrain") {
            self.draw_terrain(gpu, view, view.eye, 0);
        }
        if !skip("water") {
            if let Some(w) = &self.water {
                gpu.draw_water(w, view, &env, mix(self.sky_horizon, self.sky_top, self.water_sky), self.water_shallow);
            }
        }
        if !skip("road") {
            gpu.draw(&self.road, view, &env, Mat4::IDENTITY, &DrawParams { depth_bias: ROAD_BIAS, vertex_gloss: true, material: Material::Road, ..ground }, false);
        }
        if !skip("structures") {
            gpu.draw(&self.structures, view, &env, Mat4::IDENTITY, &DrawParams { rim: 0.3, ..Default::default() }, false);
        }
        if !skip("props") {
            self.draw_props(gpu, view, view.eye, &DrawParams { rim: 0.35, material: Material::Props, ..Default::default() });
        }
        if !skip("detail") {
            gpu.draw(&self.detail, view, &env, Mat4::IDENTITY, &DrawParams { cull_dist: DETAIL_DIST, material: Material::Props, ..ground }, false);
        }
    }

    /// Props: per tile, full detail within `PROP_LOD_DIST` of `lod_eye`, far stand-ins beyond,
    /// nothing past the distance where fog has swallowed them.
    pub fn draw_props(&self, gpu: &mut Gpu, view: &View, lod_eye: Vec3, p: &DrawParams) {
        let env = self.env;
        let fog = gpu.weather().apply(&env).fog_density;
        let fog_out = if fog > 0.0 { 2.7 / fog } else { 5000.0 };
        // front-to-back so early depth testing rejects hidden canopy fragments (dense forests
        // seen across a valley otherwise shade many layers of trees)
        let mut vis: Vec<(f32, usize)> = Vec::with_capacity(64);
        for (i, t) in self.props.iter().enumerate() {
            if !view.aabb_visible(t.min, t.max) {
                continue;
            }
            vis.push((lod_eye.clamp(t.min, t.max).distance(lod_eye), i));
        }
        vis.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        for (d, i) in vis {
            let t = &self.props[i];
            if d < PROP_LOD_DIST || super::perf_legacy() {
                gpu.draw(&t.near, view, &env, Mat4::IDENTITY, p, false);
            } else if d < fog_out {
                if let Some(f) = &t.far {
                    gpu.draw(f, view, &env, Mat4::IDENTITY, p, false);
                }
            }
        }
    }

    pub fn draw_transparent(&self, _gpu: &mut Gpu, _view: &View) {}

    pub fn free(self, gpu: &mut Gpu) {
        for t in self.terrain.tiles {
            for m in t.lods.into_iter().flatten() {
                gpu.free(m);
            }
        }
        for st in self.terrain.supers {
            gpu.free(st.far);
        }
        gpu.free(self.road);
        gpu.free(self.structures);
        for t in self.props {
            gpu.free(t.near);
            if let Some(f) = t.far {
                gpu.free(f);
            }
        }
        gpu.free(self.detail);
        gpu.free(self.sky);
        gpu.free(self.clouds);
        gpu.free(self.hills);
        if let Some(a) = self.apron {
            gpu.free(a);
        }
        if let Some(w) = self.water {
            gpu.free(w);
        }
    }
}

/// Circuits: red/white kerbs, run-off areas (tarmac / gravel traps) and grid boxes.
/// Isolated so the rendering side can restyle it freely.
fn circuit_dressing(m: &mut MeshBuilder, track: &Track) {
    use rally_core::track::RunoffKind;
    let n = track.samples.len();
    let hf = &track.terrain;
    let seed = track.params.seed as u32;
    let ground = |p: Vec3, lift: f32| Vec3::new(p.x, hf.height(p.x, p.z) + lift, p.z);
    let fr = |i: usize| {
        let s = &track.samples[i % n];
        Vec3::new(s.right.x, 0.0, s.right.z).normalize()
    };
    // gravel traps: warm beige, but grey pebbles in the desert so they stand out from the sand
    let (gravel_a, gravel_b) = if track.biome == Biome::Desert { ([0.74, 0.71, 0.66], [0.60, 0.57, 0.53]) } else { ([0.86, 0.78, 0.62], [0.74, 0.66, 0.52]) };
    let (kerb_red, kerb_white) = match track.biome {
        Biome::Desert => ([0.84, 0.22, 0.17], [0.97, 0.94, 0.88]),
        Biome::Autumn => ([0.80, 0.20, 0.17], [0.96, 0.93, 0.86]),
        _ => ([0.86, 0.19, 0.17], [0.96, 0.96, 0.94]),
    };
    for i in 0..n {
        if i % 16 == 0 {
            m.begin_chunk();
        }
        let j = (i + 1) % n;
        let (a, b) = (&track.samples[i], &track.samples[j]);
        let (ea, eb) = (track.edge(i), track.edge(j));
        let (fa, fb) = (fr(i), fr(j));
        // point at fraction t along the segment, lateral l (scaled with the width), lift h
        let at = |t: f32, side: f32, l_from_edge: f32, h: f32| {
            let pos = a.pos.lerp(b.pos, t);
            let f = fa.lerp(fb, t).normalize_or_zero();
            let hw = a.half_width + (b.half_width - a.half_width) * t;
            ground(pos + f * side * (hw + l_from_edge), h)
        };
        for side in [-1.0f32, 1.0] {
            let (ka, kb) = if side < 0.0 { (ea.kerb_left, eb.kerb_left) } else { (ea.kerb_right, eb.kerb_right) };
            if ka > 0.0 && kb > 0.0 {
                // raised rumble kerb: angled red/white blocks (1 m), sloping up to a lip
                let kw = (ka + kb) * 0.5;
                for blk in 0..2 {
                    let (t0, t1) = (blk as f32 * 0.5, blk as f32 * 0.5 + 0.5);
                    let skew = 0.18;
                    let col = rgb(if (i * 2 + blk) % 2 == 0 { kerb_red } else { kerb_white });
                    let side_col = rgb(shade(if (i * 2 + blk) % 2 == 0 { kerb_red } else { kerb_white }, 0.78));
                    let in0 = at(t0, side, -0.02, 0.05);
                    let in1 = at(t1, side, -0.02, 0.05);
                    let out0 = at((t0 + skew).min(1.0), side, kw, 0.13);
                    let out1 = at((t1 + skew).min(1.0), side, kw, 0.13);
                    tri_up(m, [(in0, col), (out1, col), (out0, col)]);
                    tri_up(m, [(in0, col), (in1, col), (out1, col)]);
                    // outer lip face down to the ground
                    let g0 = at((t0 + skew).min(1.0), side, kw, 0.0);
                    let g1 = at((t1 + skew).min(1.0), side, kw, 0.0);
                    m.quad(out0, out1, g1, g0, side_col);
                }
            }
            let (ra, rb) = if side < 0.0 { (ea.runoff_left, eb.runoff_left) } else { (ea.runoff_right, eb.runoff_right) };
            if ra.width > 0.5 && rb.width > 0.5 && ra.kind != RunoffKind::Grass {
                let w = (ra.width + rb.width) * 0.5;
                let pieces = ((w / 1.6).ceil() as usize).max(1);
                for k in 0..pieces {
                    for half in 0..2 {
                        let (t0, t1) = (half as f32 * 0.5, half as f32 * 0.5 + 0.5);
                        let (l0, l1) = (SHOULDER + w * k as f32 / pieces as f32, SHOULDER + w * (k + 1) as f32 / pieces as f32);
                        let pts = [at(t0, side, l0, 0.05), at(t0, side, l1, 0.05), at(t1, side, l1, 0.05), at(t1, side, l0, 0.05)];
                        // per-vertex speckle: gravel reads as coarse texture, tarmac as patchy asphalt
                        let c = |p: Vec3| -> [u8; 4] {
                            let h = hash2((p.x * 1.7).round() as i32, (p.z * 1.7).round() as i32, seed + 7);
                            match ra.kind {
                                RunoffKind::Gravel => {
                                    let edge = 1.0 - 0.1 * (1.0 - smoothstep(0.0, 1.0, (p - pts[0]).length().min(1.0)));
                                    rgb(shade(mix(gravel_a, gravel_b, h), edge * (0.95 + 0.1 * hash2((p.x * 3.1) as i32, (p.z * 3.1) as i32, seed))))
                                }
                                _ => rgb(shade(CIRCUIT_RUNOFF_TARMAC, 0.95 + h * 0.07)),
                            }
                        };
                        let cs = [c(pts[0]), c(pts[1]), c(pts[2]), c(pts[3])];
                        tri_up(m, [(pts[0], cs[0]), (pts[1], cs[1]), (pts[2], cs[2])]);
                        tri_up(m, [(pts[0], cs[0]), (pts[2], cs[2]), (pts[3], cs[3])]);
                    }
                }
            }
        }
    }
    // grid boxes behind the start line, numbered
    m.begin_chunk();
    let white = rgb([0.96, 0.96, 0.94]);
    for (slot, (pos, rot)) in track.grid_slots(8).into_iter().enumerate() {
        let fwd = rot * Vec3::NEG_Z;
        let right = rot * Vec3::X;
        let (fw, rt) = (Vec3::new(fwd.x, 0.0, fwd.z).normalize(), Vec3::new(right.x, 0.0, right.z).normalize());
        let c = pos + fw * 2.4;
        let q = |x: f32, z: f32| ground(c + rt * x + fw * z, 0.07);
        for (o, w, l) in [(-1.3f32, 0.14f32, 1.2f32), (1.3, 0.14, 1.2)] {
            tri_up(m, [(q(o - w, -l), white), (q(o + w, -l), white), (q(o + w, 0.0), white)]);
            tri_up(m, [(q(o - w, -l), white), (q(o + w, 0.0), white), (q(o - w, 0.0), white)]);
        }
        tri_up(m, [(q(-1.44, -0.14), white), (q(1.44, -0.14), white), (q(1.44, 0.14), white)]);
        tri_up(m, [(q(-1.44, -0.14), white), (q(1.44, 0.14), white), (q(-1.44, 0.14), white)]);
        // grid position number painted in the box (7-segment, readable from the car behind)
        seven_seg(m, slot + 1, |x, z| q(x, z - 0.75), white);
    }
}

/// Paint digit(s) of `n` as 7-segment bars; `at(x, z)` maps digit-local coords (x right,
/// z forward/up, metres) to the ground.
fn seven_seg(m: &mut MeshBuilder, n: usize, at: impl Fn(f32, f32) -> Vec3, col: [u8; 4]) {
    const SEGS: [u8; 10] = [0b0111111, 0b0000110, 0b1011011, 0b1001111, 0b1100110, 0b1101101, 0b1111101, 0b0000111, 0b1111111, 0b1101111];
    let digits: Vec<usize> = n.to_string().bytes().map(|b| (b - b'0') as usize).collect();
    let (w, h, t) = (0.32f32, 0.56f32, 0.07f32);
    let total = digits.len() as f32 * (w + 0.16) - 0.16;
    for (di, &d) in digits.iter().enumerate() {
        let x0 = -total * 0.5 + di as f32 * (w + 0.16);
        let bits = SEGS[d];
        // segments a..g: (x, z) centre, horizontal?
        let segs = [(w * 0.5, h, true), (w, h * 0.75, false), (w, h * 0.25, false), (w * 0.5, 0.0, true), (0.0, h * 0.25, false), (0.0, h * 0.75, false), (w * 0.5, h * 0.5, true)];
        for (k, &(cx, cz, horiz)) in segs.iter().enumerate() {
            if bits & (1 << k) == 0 {
                continue;
            }
            let (hx, hz) = if horiz { (w * 0.5, t * 0.5) } else { (t * 0.5, h * 0.25) };
            let (x, z) = (x0 + cx, cz - h * 0.5);
            let p = [at(x - hx, z - hz), at(x + hx, z - hz), at(x + hx, z + hz), at(x - hx, z + hz)];
            tri_up(m, [(p[0], col), (p[1], col), (p[2], col)]);
            tri_up(m, [(p[0], col), (p[2], col), (p[3], col)]);
        }
    }
}
