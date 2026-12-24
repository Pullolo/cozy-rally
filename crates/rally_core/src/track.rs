//! Procedural closed-loop rally track generation.
//!
//! Pipeline: random control loop -> Catmull-Rom spline -> arc-length resample -> smoothing
//! until the minimum corner radius is drivable -> self-clearance check -> elevation profile
//! (smoothed terrain + crests + jumps, slope-limited) -> banking -> heightfield that is
//! flattened under the road and blended into natural hills -> props.
use crate::layout::FeatureKind;
use crate::biome::{Biome, BiomeStyle};
use crate::noise;
use crate::rng::Rng;
use crate::surface::{Surface, SurfaceProps};
use crate::surfacemap::{SurfaceMap, SurfaceMix, SurfaceMode};
use crate::terrain::Heightfield;
use glam::{Mat3, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

pub const SAMPLE_SPACING: f32 = 2.0;
pub const SHOULDER: f32 = 2.5;
pub const BLEND: f32 = 26.0;
pub const TERRAIN_CELL: f32 = 2.5;

/// Terrain grid spacing for a biome: the rice terraces need a finer grid, or their ~2.6 m
/// steps break up into jagged blocks instead of following the contours
pub fn terrain_cell(biome: Biome) -> f32 {
    if biome == Biome::RiceTerraces { 1.25 } else { TERRAIN_CELL }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TrackParams {
    pub seed: u64,
    pub biome: Option<Biome>,
    /// 0 = short (~1.3km), 1 = medium (~1.8km), 2 = long (~2.5km)
    pub length_class: u8,
    /// Track style / technicality: 0 = Relaxed (flowing, wide), 1 = Rally (default),
    /// 2 = Expert (more hairpins, narrower, more surface patches, kinks after jumps)
    #[serde(default = "default_difficulty")]
    pub difficulty: u8,
    /// Road surface layout (biome default, forced single surface, or mixed stage)
    #[serde(default)]
    pub surface: SurfaceMode,
    /// Closed loop (laps) or point-to-point stage (A→B)
    #[serde(default)]
    pub layout: LayoutKind,
    /// Weather / conditions along the track
    #[serde(default)]
    pub conditions: crate::weather::ConditionsSpec,
    /// Rally stage/loop (default) or a tarmac racing circuit for the circuit car class
    #[serde(default)]
    pub discipline: Discipline,
    /// Night race: moonlight + headlights (visual; the same road and conditions as by day)
    #[serde(default)]
    pub night: bool,
    /// Event race ("special", see `special.rs`) this track belongs to: its set pieces (church,
    /// wedding gates) are placed by `Track::generate`, so every client builds the same track
    #[serde(default)]
    pub special: Option<String>,
}

/// Track discipline (shared interface).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Discipline {
    /// Rally roads (gravel/dirt/snow/mixed), current behaviour
    #[default]
    Rally,
    /// Tarmac racing circuit: wide, fast, kerbs, run-off, grandstands (closed loop, laps)
    Circuit,
}

/// Track topology.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum LayoutKind {
    /// Closed loop raced over laps (current behaviour)
    #[default]
    Loop,
    /// Open rally stage from start to finish (campaign time trials), length in metres
    PointToPoint { length_m: f32 },
}

fn default_difficulty() -> u8 {
    1
}

pub const DIFFICULTY_NAMES: [&str; 3] = ["Relaxed", "Rally", "Expert"];

impl TrackParams {
    /// Test hook: `COZY_TRACK_STYLE=0..2` (Relaxed/Rally/Expert) and
    /// `COZY_SURFACE=biome|gravel|tarmac|snow|mixed` (or 0..4) override the params.
    pub fn with_env_overrides(self) -> Self {
        let mut p = self.env_overrides_inner();
        // COZY_NIGHT=1: night race (visual testing; also for named circuits / stages)
        if std::env::var("COZY_NIGHT").is_ok_and(|v| v == "1") {
            p.night = true;
        }
        p
    }

    fn env_overrides_inner(mut self) -> Self {
        // COZY_STAGE=<campaign stage id> plays that point-to-point stage instead
        if let Some(st) = std::env::var("COZY_STAGE").ok().and_then(|id| crate::campaign::find_stage(&id)) {
            return st.params;
        }
        // COZY_CIRCUIT=<circuit id> plays a named circuit; COZY_DISCIPLINE=circuit a random one
        if let Some(c) = std::env::var("COZY_CIRCUIT").ok().and_then(|id| crate::circuits::find_circuit(&id)) {
            return c.params;
        }
        if std::env::var("COZY_DISCIPLINE").is_ok_and(|v| v.eq_ignore_ascii_case("circuit")) {
            self.discipline = Discipline::Circuit;
            self.surface = SurfaceMode::Tarmac;
        }
        // COZY_WEATHER=<preset>|dynamic|stormy: fixed weather for loop races (visual testing)
        if let Ok(v) = std::env::var("COZY_WEATHER") {
            use crate::weather::{ConditionsSpec as C, WeatherPreset as P};
            self.conditions = match v.to_lowercase().as_str() {
                "overcast" => C::Fixed(P::Overcast),
                "drizzle" => C::Fixed(P::Drizzle),
                "rain" => C::Fixed(P::Rain),
                "storm" => C::Fixed(P::Storm),
                "fog" => C::Fixed(P::Fog),
                "snow" | "snowfall" => C::Fixed(P::Snowfall),
                "downpour" => C::Fixed(P::Downpour),
                "thickfog" => C::Fixed(P::ThickFog),
                "blackice" | "ice" => C::Fixed(P::BlackIce),
                "dynamic" => C::Dynamic,
                "stormy" => C::Storm,
                _ => self.conditions,
            };
        }
        if let Some(d) = std::env::var("COZY_TRACK_STYLE").ok().and_then(|v| v.parse::<u8>().ok()) {
            self.difficulty = d.min(2);
        }
        if let Ok(v) = std::env::var("COZY_SURFACE") {
            let v = v.to_lowercase();
            let modes = crate::surfacemap::SURFACE_MODES;
            if let Some(m) = v.parse::<usize>().ok().and_then(|i| modes.get(i).copied()).or_else(|| modes.iter().copied().find(|m| m.name().to_lowercase() == v)) {
                self.surface = m;
            }
        }
        self
    }
}

impl Default for TrackParams {
    fn default() -> Self {
        TrackParams { seed: 1, biome: None, length_class: 1, difficulty: default_difficulty(), surface: SurfaceMode::BiomeDefault, layout: LayoutKind::Loop, conditions: crate::weather::ConditionsSpec::BiomeDefault, discipline: Discipline::Rally, night: false, special: None }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TrackSample {
    pub pos: Vec3,
    /// Unit 3D direction of travel
    pub tangent: Vec3,
    /// Unit vector pointing to the right of travel, tilted by banking
    pub right: Vec3,
    /// Road surface normal
    pub up: Vec3,
    pub s: f32,
    pub half_width: f32,
    /// Bank angle (rad), positive = right side higher (left turn)
    pub bank: f32,
    /// Signed curvature (1/m), positive = left turn
    pub curvature: f32,
    /// Dominant road surface on the centre line here (sections, patches...)
    pub surface: Surface,
    /// The other surface blended in on the centre line (== `surface` when pure)
    pub surface_next: Surface,
    /// Weight of `surface_next` on the centre line (0 ..= 0.5); colour/grip = lerp(surface,
    /// surface_next, surface_blend). Use `Track::surface_mix_at` for exact values off-centre.
    pub surface_blend: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropKind {
    Tree,
    Pine,
    Bush,
    Rock,
    Cactus,
    Palm,
    Flowers,
    Spectator,
    HayBale,
    Tent,
    Cone,
    // --- added scenery kinds (models in rally_game::models::props)
    Birch,
    Blossom,
    Mushroom,
    Grass,
    Fence,
    /// Corner warning board; variant 0 = arrows point right, 1 = left (from the approaching driver)
    Chevron,
    /// Wooden direction arrow; variant 0 = right, 1 = left
    ArrowSign,
    Cottage,
    Barn,
    Windmill,
    Picnic,
    Camper,
    Sheep,
    Cow,
    Deer,
    /// Pennant line between two poles along local X; length = 10 m * scale (poles unscaled)
    Bunting,
    FlagPole,
    Lighthouse,
    BeachUmbrella,
    Boat,
    Mesa,
    Tumbleweed,
    Adobe,
    Snowman,
    SkiCabin,
    FrozenPond,
    Pumpkin,
    Scarecrow,
    HayWagon,
    Beehive,
    FlowerField,
    // --- open-stage (point-to-point) furniture
    /// Gantry spanning the road (legs at local x = ±5 m * scale); variant 0 = START (countdown
    /// lights), 1 = FINISH (chequered)
    Gantry,
    /// Roadside board; variant & 7: 0 = flying FINISH, 1 = STOP control, 2 = SPLIT (number in
    /// variant >> 3), 3 = START/time control
    StageBoard,
    /// Timing hut with timekeepers
    TimingHut,
    /// Marshal with flag, radio sign and chair
    MarshalPost,
    /// Red/white safety tape on posts along local X; length = 10 m * scale
    SafetyTape,
    /// Triangular warning sign; variant 0 hairpin left, 1 hairpin right, 2 jump, 3 ford, 4 caution
    WarningSign,
    /// Bridge parapet segment along local X (4 m * scale)
    BridgeRail,
    // --- circuit furniture (Discipline::Circuit). Segments run along local X, fronts (-Z) face the track.
    /// Pit garage block, 12 m along X, with a tarmac apron in front (-Z)
    PitBuilding,
    /// Pit wall + debris fence, 4 m along X
    PitWall,
    /// Grandstand with crowd, 12 m along X
    Grandstand,
    /// Armco barrier, 4 m along X
    Armco,
    /// Tyre wall, 4 m along X
    TyreWall,
    /// Brake marker board; variant = hundreds of metres (1..3)
    BrakeBoard,
    /// Sponsor banner (made-up cozy brands), 6 m along X; variant picks the brand
    AdBanner,
    /// Footbridge over the track; legs at local x = ±5 m * scale
    TrackBridge,
    /// Striped gravel-trap marker post
    MarkerPost,
    /// Floodlight mast (circuits, lit zones only): ~10 m pole, lamp head hanging toward -Z
    /// (the track) at local (0, LAMP_HEAD_Y, LAMP_HEAD_Z) * scale. Lit at night.
    LampPost,
    // --- Mountain Forest
    /// Tall beech: long bare trunk, crown high up (~16 m at scale 1)
    TallTree,
    /// Tall narrow spruce (~17 m at scale 1)
    Spruce,
    /// Stack of felled logs by the forest road
    LogPile,
    // --- Snowy Taiga
    /// Snow-laden spruce (~13 m at scale 1): dense dark tiers, each with a heavy snow cap
    SnowSpruce,
    /// Tall Scots pine with a snowy crown: long bare orange trunk (~14 m at scale 1)
    SnowPine,
    /// Reindeer
    Reindeer,
    /// Spectators' campfire with a lean-to and benches (variant: crowd size)
    Campfire,
    // --- event races (special.rs set pieces)
    /// Village church with a bell tower; the door (-Z) faces the road. Variant 0: white walls
    /// with brick trim and a green onion spire (Polish countryside)
    Church,
    /// Polish wedding gate (brama weselna): villagers hold a ribbon across the road. Posts at
    /// local x = +-5 m * scale (like Gantry); the ribbon itself is drawn by the game (it drops
    /// when you stop for it)
    WeddingGate,
    /// Big old oak (~14 m at scale 1): thick trunk, broad crown; lines event-race avenues
    Oak,
    // --- Polish Countryside
    /// White stork standing on its big stick nest atop a wooden pole (variant: 2 storks)
    StorkNest,
    /// Kapliczka: a small wayside shrine with a little roof, a cross and flowers
    Shrine,
    /// Golden wheat with red poppies and blue cornflowers (patch ~8 m * scale)
    WheatField,
    // --- Philippine Province
    /// Bahay kubo: bamboo hut on stilts with a steep nipa roof; variant 1 = sari-sari store
    BahayKubo,
    /// Carabao (water buffalo)
    Carabao,
    /// Jeepney: long colourful jeep, parked (variant picks the paint)
    Jeepney,
    /// Banana plant
    Banana,
    // --- Rice Terraces
    /// A paddy on a terrace: water mirroring the sky between rows of rice (~7 x 4 m * scale,
    /// long side along local X = along the contour). Variant 0 young green rice, 1 tall,
    /// 2 golden and ripe
    RicePaddy,
    // --- Cotton Savanna
    /// A strip of a cotton field (~8 x 6 m * scale, rows along local X): four rows of bushes
    /// with open white bolls. Variant 0 in full bloom, 1 still greener, 2 with picked cotton
    /// heaped at the end of the rows
    CottonField,
    /// Baobab: a huge bottle-shaped grey trunk with short stubby branches (~11 m at scale 1)
    Baobab,
    /// Flat-topped umbrella acacia (~7 m at scale 1)
    Acacia,
    /// Round mud hut with a conical thatched roof; variant 1 is a small granary on stones
    RoundHut,
    /// Zebu: humped cattle with long horns (variant 1 lying down chewing, 2 darker)
    Zebu,
    // --- Croatian Coast
    /// Mediterranean black pine (~12 m at scale 1): a tall leaning trunk under flat,
    /// cloud-like layers of dark needles
    BlackPine,
    /// Cypress: a slim dark-green column (~9 m at scale 1)
    Cypress,
    /// Olive tree: a gnarled, twisting trunk under a silvery-green crown (~5 m at scale 1)
    Olive,
    /// Dry stone wall (suhozid), 4 m along local X * scale, knee-to-waist high
    StoneWall,
    /// Stone house with a terracotta roof and green shutters, the door (-Z) facing the road.
    /// Variant 0 a cottage, 1 a two-storey house with a balcony, 2 a little chapel with a
    /// bell gable
    StoneHouse,
    /// Sailboat on the sea (stands on the water level; variant picks the trim)
    Sailboat,
    /// Rows of lavender in bloom (~6 x 4 m * scale, rows along local X)
    Lavender,
    // --- Snowy Birch Forest
    /// Tall winter birch (~17 m at scale 1): a slender white trunk with dark marks, bare
    /// purple-brown twigs high up, snow lying on the branches. Variants 0 / 1 lean either
    /// way, 2 is a twin-trunked clump, 3 has a red ribbon bow tied round the trunk (on the
    /// -Z side, which faces the road)
    WinterBirch,
    /// Decorated young spruce (~4.5 m at scale 1): warm fairy lights, red and gold baubles,
    /// a gold star on top. Variant 1 has wrapped presents at its foot (on the -Z side)
    ChristmasTree,
    /// A lantern with a candle hanging from a little wooden post, a sprig of spruce and a red
    /// bow on the post
    Lantern,
    /// Red wooden sleigh; variant 1 is loaded with presents. Runners along local X
    Sleigh,
    // --- more of the Philippine Province
    /// Clump of tall bamboo: arching culms with feathery tips (~9 m at scale 1)
    Bamboo,
    /// Mango tree: a broad, dense, dark-green dome hung with golden fruit (~8 m at scale 1)
    MangoTree,
    /// Bougainvillea bush spilling over in magenta, orange or white (variant)
    Bougainvillea,
    /// Tricycle: a motorbike with a painted, roofed sidecar, parked (variant picks the paint)
    Tricycle,
    /// Banderitas strung across the road between bamboo poles at local x = ±5 m * scale
    /// (like Gantry; the strings hang ~5 m over the road)
    Banderitas,
    /// Star-shaped paper lantern (parol) on a bamboo pole; glows at night
    Parol,
    /// Barangay basketball hoop: backboard on a coconut-wood post, the court in front (-Z)
    BasketHoop,
    /// Concrete waiting shed by the road, open towards it (-Z)
    WaitingShed,
    /// Bangka: outrigger boat afloat (stands on the water level; variant picks the trim)
    Bangka,
}

/// Lamp head position on a `PropKind::LampPost` in prop-local metres (before scale)
pub const LAMP_HEAD_Y: f32 = 9.6;
pub const LAMP_HEAD_Z: f32 = -2.1;

impl Prop {
    /// World position of a lamp post's light (LampPost only)
    pub fn lamp_head(&self) -> Vec3 {
        let (s, c) = self.rot_y.sin_cos();
        // local -> world for a yaw rotation about Y (matches Mat4::from_rotation_y)
        let lz = LAMP_HEAD_Z * self.scale;
        self.pos + Vec3::new(s * lz, LAMP_HEAD_Y * self.scale, c * lz)
    }
}

impl PropKind {
    /// Height of the collision cylinder above the prop base (only used when radius > 0).
    pub fn collision_height(self, scale: f32) -> f32 {
        match self {
            PropKind::Rock => 1.2 * scale,
            PropKind::HayBale => 1.0,
            PropKind::Sheep | PropKind::Pumpkin | PropKind::Beehive => 1.0 * scale,
            PropKind::Cow | PropKind::Deer | PropKind::Snowman => 1.6 * scale,
            PropKind::Camper | PropKind::HayWagon | PropKind::Boat => 2.4 * scale,
            PropKind::StoneWall => 1.0 * scale,
            PropKind::Sleigh => 1.2 * scale,
            PropKind::Tricycle => 1.9 * scale,
            _ => 6.0 * scale.max(1.0),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub kind: PropKind,
    pub pos: Vec3,
    pub rot_y: f32,
    pub scale: f32,
    /// Collision cylinder radius in XZ (0 = no collision)
    pub radius: f32,
    /// Variation index for colours etc.
    pub variant: u8,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TrackQuery {
    /// Index of the sample at the start of the closest segment
    pub index: usize,
    /// Arc length position along the loop [0, length)
    pub s: f32,
    /// Signed lateral offset (positive = right)
    pub lateral: f32,
    /// Distance in XZ to the centre line
    pub dist: f32,
}

/// Blended ground under a point (see `Track::ground_at`).
#[derive(Clone, Copy, Debug)]
pub struct GroundInfo {
    /// Dominant surface
    pub primary: Surface,
    /// Second surface in the blend (== primary when pure)
    pub secondary: Surface,
    /// Weight of `secondary` (0 ..= 0.5)
    pub blend: f32,
    /// Blended tyre/handling properties (continuous across every surface change)
    pub props: SurfaceProps,
    pub query: TrackQuery,
    /// Which part of the road cross-section this is (kerbs / run-off exist on circuits)
    pub zone: GroundZone,
    /// Circuits: outside the white line (track limits); always false on rally tracks
    pub beyond_limits: bool,
}

/// Cross-section zone under a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroundZone {
    Road,
    Kerb,
    /// Shoulder / paved verge
    Shoulder,
    /// Prepared run-off (tarmac or gravel trap)
    Runoff,
    Offroad,
}

struct SpatialGrid {
    origin: Vec2,
    cell: f32,
    nx: i32,
    nz: i32,
    cells: Vec<Vec<u32>>,
}

impl SpatialGrid {
    fn new(points: &[Vec2], cell: f32, margin: f32) -> Self {
        let mut min = Vec2::splat(f32::MAX);
        let mut max = Vec2::splat(f32::MIN);
        for p in points {
            min = min.min(*p);
            max = max.max(*p);
        }
        min -= Vec2::splat(margin);
        max += Vec2::splat(margin);
        let nx = ((max.x - min.x) / cell).ceil() as i32 + 1;
        let nz = ((max.y - min.y) / cell).ceil() as i32 + 1;
        let mut cells = vec![Vec::new(); (nx * nz) as usize];
        for (i, p) in points.iter().enumerate() {
            let cx = ((p.x - min.x) / cell) as i32;
            let cz = ((p.y - min.y) / cell) as i32;
            cells[(cz * nx + cx) as usize].push(i as u32);
        }
        SpatialGrid { origin: min, cell, nx, nz, cells }
    }

    fn for_each_near(&self, p: Vec2, radius: f32, mut f: impl FnMut(u32)) {
        let r = (radius / self.cell).ceil() as i32;
        let cx = ((p.x - self.origin.x) / self.cell).floor() as i32;
        let cz = ((p.y - self.origin.y) / self.cell).floor() as i32;
        for z in (cz - r).max(0)..=(cz + r).min(self.nz - 1) {
            for x in (cx - r).max(0)..=(cx + r).min(self.nx - 1) {
                for &i in &self.cells[(z * self.nx + x) as usize] {
                    f(i);
                }
            }
        }
    }
}

pub struct Track {
    pub params: TrackParams,
    pub biome: Biome,
    pub style: BiomeStyle,
    pub samples: Vec<TrackSample>,
    pub length: f32,
    pub terrain: Heightfield,
    pub props: Vec<Prop>,
    /// Sample indices of checkpoints; checkpoint 0 is the start/finish line (index 0)
    pub checkpoints: Vec<usize>,
    pub water_level: Option<f32>,
    /// Sample indices where jumps take off (for UI/FX hints)
    pub jumps: Vec<usize>,
    /// Designed layout pieces (corners/straights) in arc length, for stats and hints
    pub features: Vec<crate::layout::Feature>,
    /// Surface sections / transitions / patches
    pub surface_map: SurfaceMap,
    /// Weather timeline along the track (StageConditions::at(s)); default = clear
    pub conditions: crate::weather::StageConditions,
    /// Weather events (start s, end s, kind) behind the timeline, for UI / stats
    pub weather_events: Vec<(f32, f32, crate::conditions::WeatherEvent)>,
    /// false for point-to-point stages (samples do not wrap around)
    pub closed: bool,
    /// Start / finish line arc lengths (loops: 0 and `length`)
    pub start_s: f32,
    pub finish_s: f32,
    /// Split points (arc lengths) between start and finish; empty for loops
    pub splits: Vec<f32>,
    /// Coarse distance-to-road field (corridor terrain, prop budgets, render LOD / culling)
    pub road_dist: crate::corridor::RoadDistanceField,
    /// Circuits: kerbs and run-off per sample (empty on rally tracks; use `edge(i)`)
    pub circuit_edges: Vec<CircuitEdge>,
    grid: SpatialGrid,
    prop_grid: SpatialGrid,
}

fn wrap(i: isize, n: usize) -> usize {
    i.rem_euclid(n as isize) as usize
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn signed_curvature_2d(pts: &[Vec2]) -> Vec<f32> {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let a = pts[wrap(i as isize - 1, n)];
            let b = pts[i];
            let c = pts[(i + 1) % n];
            let t0 = (b - a).normalize_or_zero();
            let t1 = (c - b).normalize_or_zero();
            // In XZ with Y up: cross(t0,t1).y = t0.z*t1.x - t0.x*t1.z ; positive = left turn
            let cross_y = t0.y * t1.x - t0.x * t1.y;
            let ang = cross_y.atan2(t0.dot(t1));
            let ds = 0.5 * (a.distance(b) + b.distance(c));
            ang / ds.max(1e-3)
        })
        .collect()
}

fn smooth_closed_f32(v: &mut [f32], radius: usize, passes: usize) {
    let n = v.len();
    let mut tmp = v.to_vec();
    for _ in 0..passes {
        for i in 0..n {
            let mut s = 0.0;
            for k in -(radius as isize)..=(radius as isize) {
                s += v[wrap(i as isize + k, n)];
            }
            tmp[i] = s / (2 * radius + 1) as f32;
        }
        v.copy_from_slice(&tmp);
    }
}

fn natural_height(style: &BiomeStyle, biome: Biome, seed: u32, x: f32, z: f32) -> f32 {
    let f = style.hill_freq;
    let base = noise::fbm(x * f, z * f, 4, seed) * style.hill_amp;
    let detail = noise::fbm(x * f * 6.0, z * f * 6.0, 2, seed + 77) * style.hill_amp * 0.06;
    match biome {
        Biome::Snow => {
            let m = noise::ridged(x * f * 0.7, z * f * 0.7, 4, seed + 5) * style.hill_amp * 1.4;
            base * 0.5 + m + detail
        }
        Biome::Desert => {
            // mesas: terrace the hills
            let h = base + style.hill_amp * 0.3;
            let step = 9.0;
            let terr = (h / step).floor() * step + smoothstep(0.75, 1.0, (h / step).fract()) * step;
            terr * 0.8 + h * 0.2 + detail
        }
        Biome::Coast => {
            // land slopes down toward the sea on one side
            base + (x * 0.6 + z * 0.4) * 0.05 + detail
        }
        Biome::Forest => {
            // steep wooded ridges and valleys
            let m = noise::ridged(x * f * 0.8, z * f * 0.8, 3, seed + 11) * style.hill_amp * 0.9;
            base * 0.7 + m + detail
        }
        Biome::Taiga => {
            // rolling northern woodland: long low swells, rounded glacial hummocks
            let swell = noise::fbm(x * f * 0.45, z * f * 0.45, 2, seed + 23) * style.hill_amp * 0.8;
            let hummock = noise::fbm(x * f * 3.0, z * f * 3.0, 2, seed + 31) * style.hill_amp * 0.12;
            base * 0.6 + swell + hummock + detail
        }
        Biome::Poland => {
            // the great plain: long gentle swells, a stream valley here and there
            let swell = noise::fbm(x * f * 0.5, z * f * 0.5, 2, seed + 41) * style.hill_amp * 0.7;
            base * 0.55 + swell + detail * 0.6
        }
        Biome::Philippines => {
            // green hills; on some slopes rice terraces climb in steps of ~2 m
            let m = noise::ridged(x * f * 0.9, z * f * 0.9, 3, seed + 53) * style.hill_amp * 0.55;
            let h = base * 0.8 + m;
            let zone = smoothstep(0.1, 0.35, noise::fbm(x * f * 0.6, z * f * 0.6, 2, seed + 61));
            let step = 2.2;
            let terr = (h / step).floor() * step + smoothstep(0.82, 1.0, (h / step).fract()) * step;
            h + (terr - h) * zone * 0.92 + detail * (1.0 - zone)
        }
        Biome::RiceTerraces => {
            // steep green mountains cut into terraces almost everywhere: ~2.4 m steps with
            // flat paddies and short steep walls (a few wild slopes are left uncut)
            let m = noise::ridged(x * f * 0.8, z * f * 0.8, 3, seed + 71) * style.hill_amp * 0.75;
            let h = base * 0.7 + m;
            let cut = smoothstep(-0.35, -0.1, noise::fbm(x * f * 0.5, z * f * 0.5, 2, seed + 79));
            h + (terrace_steps(h) - h) * cut + detail * 0.3 * (1.0 - cut)
        }
        Biome::CottonSavanna => {
            // a wide flat plain with long low swells; now and then a smooth granite dome
            // (inselberg) rises out of it
            let swell = noise::fbm(x * f * 0.5, z * f * 0.5, 2, seed + 83) * style.hill_amp * 0.6;
            let dome = smoothstep(0.36, 0.72, noise::fbm(x * f * 1.3, z * f * 1.3, 2, seed + 89));
            base * 0.5 + swell + dome * dome * style.hill_amp * 1.8 + detail * 0.5
        }
        Biome::BirchForest => {
            // gentle lowland woods: long soft swells, the odd hollow (the drift on top of it
            // all is added once the road is known: `snowdrift`)
            let swell = noise::fbm(x * f * 0.5, z * f * 0.5, 2, seed + 107) * style.hill_amp * 0.7;
            base * 0.6 + swell + detail * 0.5
        }
        Biome::Croatia => {
            // karst: rough limestone hills, sharp ridges and rocky knolls (the coast itself,
            // hills falling to the sea, comes from `coast::CoastField` once the road is known)
            let m = noise::ridged(x * f * 0.9, z * f * 0.9, 3, seed + 97) * style.hill_amp * 0.6;
            let knoll = noise::fbm(x * f * 4.0, z * f * 4.0, 2, seed + 101) * style.hill_amp * 0.1;
            base * 0.7 + m + knoll + detail * 1.4
        }
        _ => base + detail,
    }
}

/// Philippine Province: 0..1 how much the flat ground at (x, z) belongs to flooded rice
/// fields. Shared by the prop placement (here) and the ground painter (scene.rs), so the water
/// lies exactly where the rice grows.
pub fn province_paddies(seed: u32, x: f32, z: f32) -> f32 {
    smoothstep(-0.02, 0.10, noise::fbm(x * 0.0085, z * 0.0085, 2, seed ^ 0x9ADD))
}

/// Cotton Savanna fields: the land is cut into rectangular parcels (~44 x 32 m) on a grid
/// turned by a per-track angle; about half are cotton, with ~2.5 m paths between them.
/// Returns the row direction and the distance to the parcel's path edge (> 0 inside a field).
/// Shared by the prop placement (track.rs) and the ground painter (scene.rs).
pub fn cotton_parcel(seed: u32, x: f32, z: f32) -> Option<(Vec2, f32)> {
    let (dir, (cw, ch)) = cotton_grid(seed);
    let u = x * dir.x + z * dir.y;
    let v = -x * dir.y + z * dir.x;
    let (iu, iv) = ((u / cw).floor(), (v / ch).floor());
    let h = noise::value2(iu * 1.37 + 0.5, iv * 2.11 + 0.5, seed ^ 0xc0770);
    if h < -0.05 {
        return None;
    }
    let (lu, lv) = (u - iu * cw, v - iv * ch);
    let edge = (lu.min(cw - lu) - 2.0).min(lv.min(ch - lv) - 1.0);
    if edge <= 0.0 {
        return None;
    }
    Some((dir, edge))
}

/// The parcel grid of `cotton_parcel`: row direction (unit, XZ) and parcel size (along, across)
pub fn cotton_grid(seed: u32) -> (Vec2, (f32, f32)) {
    let a = (seed % 628) as f32 * 0.005;
    (Vec2::new(a.cos(), a.sin()), (44.0, 32.0))
}

/// Rice terraces: heights snapped into ~2.4 m steps with flat tops and short steep walls
fn terrace_steps(h: f32) -> f32 {
    // walls take half of each step: on the 2.5 m terrain grid narrower walls break up into
    // jagged blocks, wider ones follow the contour in smooth bands
    let step = 2.6;
    (h / step).floor() * step + smoothstep(0.5, 1.0, (h / step).fract()) * step
}

fn min_of(v: &[f32]) -> f32 {
    v.iter().cloned().fold(f32::MAX, f32::min)
}

/// How far the water lies below the lowest point of the road
fn sea_below(biome: Biome) -> f32 {
    if biome == Biome::Croatia { crate::coast::SEA_BELOW_ROAD } else { 2.2 }
}

/// Plowed snowbank beside a taiga road: extra height `d` metres beyond the paved verge
/// (`half_width + SHOULDER`). A soft berm ~0.5-1.1 m high peaking ~2 m out, varying along the
/// road with the odd gap (farm tracks, plough turnouts) so it reads as piled snow, not a wall.
fn snowbank(seed: u32, x: f32, z: f32, d: f32) -> f32 {
    if d <= 0.0 || d >= 5.0 {
        return 0.0;
    }
    let bell = smoothstep(0.0, 2.0, d) * (1.0 - smoothstep(2.0, 5.0, d));
    let n = noise::fbm(x * 0.035, z * 0.035, 2, seed ^ 0x5b0a) * 0.5 + 0.5;
    let gap = smoothstep(0.18, 0.3, n);
    bell * (0.5 + 0.6 * n) * gap
}

/// Variant of a Christmas tree prop: bit 0 = presents underneath (chance `presents`), bit 1 =
/// the coloured string of fairy lights (two trees in five; the rest are warm white)
fn xmas_variant(rng: &mut Rng, presents: f32) -> u8 {
    rng.chance(presents) as u8 | (rng.chance(0.4) as u8) << 1
}

/// Snowy Birch Forest: the drift that buries the land beyond the road. `d` is the distance
/// beyond the paved verge (`half_width + SHOULDER`; `f32::MAX` far from any road). The road
/// is cut into it: the snow climbs from the verge over ~2 m to 0.8-1 m deep, a little higher
/// on the plough's lip, then lies in soft wind-shaped waves over the whole forest floor.
pub fn snowdrift(seed: u32, x: f32, z: f32, d: f32) -> f32 {
    snowdrift_shaped(seed, x, z, d, 2.2)
}

/// `snowdrift` with the climb from the verge spread over `rise` metres (the renderer draws
/// the plough's cut crisper than the 2.5 m terrain grid can hold)
pub fn snowdrift_shaped(seed: u32, x: f32, z: f32, d: f32, rise: f32) -> f32 {
    if d <= 0.0 {
        return 0.0;
    }
    let rise = smoothstep(0.0, rise, d);
    let depth = 0.8 + 0.2 * (noise::fbm(x * 0.045, z * 0.045, 2, seed ^ 0xb12c) * 0.5 + 0.5).clamp(0.0, 1.0);
    let waves = noise::fbm(x * 0.16, z * 0.16, 2, seed ^ 0xd21f) * 0.08;
    let lip = smoothstep(0.6, 2.2, d) * (1.0 - smoothstep(2.2, 5.5, d)) * 0.12;
    rise * (depth + waves + lip)
}

impl Track {
    pub fn generate(params: &TrackParams) -> Track {
        let mut attempt = 0u64;
        loop {
            let t = match params.layout {
                LayoutKind::Loop if params.discipline == Discipline::Circuit => Self::try_generate_circuit(params, attempt),
                LayoutKind::Loop => Self::try_generate(params, attempt),
                LayoutKind::PointToPoint { length_m } => Self::try_generate_stage(params, attempt, length_m),
            };
            if let Some(mut t) = t {
                if let Some(id) = params.special.clone() {
                    crate::special::dress_track(&mut t, &id);
                }
                return t;
            }
            attempt += 1;
            assert!(attempt < 200, "track generation failed");
        }
    }

    fn try_generate(params: &TrackParams, attempt: u64) -> Option<Track> {
        let mut rng = Rng::new(params.seed.wrapping_mul(31).wrapping_add(attempt * 7919));
        let biome = params.biome.unwrap_or_else(|| Biome::from_index((Rng::new(params.seed).next_u64() % 5) as usize));
        let mut style = biome.style();
        let noise_seed = (params.seed as u32).wrapping_mul(2654435761);

        // ---- 1-3. designed layout (corner complexes + straights, closed exactly)
        let diff = params.difficulty.min(2);
        let (hw_narrow, hw_wide) = [(3.75, 5.6), (3.5, 5.3), (3.3, 5.0)][diff as usize];
        let half_w_base = hw_wide + 0.6;
        let mut layout = None;
        for _ in 0..120 {
            if let Some(l) = crate::layout::design(&mut rng, diff, params.length_class, SAMPLE_SPACING, half_w_base, SHOULDER) {
                layout = Some(l);
                break;
            }
        }
        let layout = layout?;
        let pts = layout.pts;
        let n = pts.len();
        let raw_curv = signed_curvature_2d(&pts);
        if raw_curv.iter().any(|c| c.abs() > 1.0 / 10.5) {
            return None;
        }
        let length = n as f32 * SAMPLE_SPACING;
        let grid = SpatialGrid::new(&pts, 16.0, 60.0);
        let mut curv = raw_curv;
        smooth_closed_f32(&mut curv, 2, 2);

        // ---- 6. elevation: natural terrain, slope limited, then designed crests / dips / jumps
        let mut elev: Vec<f32> = pts.iter().map(|p| natural_height(&style, biome, noise_seed, p.x, p.y)).collect();
        smooth_closed_f32(&mut elev, 12, 3);
        slope_limit(&mut elev, 0.11 * SAMPLE_SPACING);
        smooth_closed_f32(&mut elev, 3, 2);
        let jumps = crate::layout::shape_elevation(&mut elev, &layout.features, &curv, &mut rng, diff, SAMPLE_SPACING);
        // flatten the start area
        let start_flat = 22;
        let e0 = elev[0];
        for k in -(start_flat as isize)..=(start_flat as isize) {
            let i = wrap(k, n);
            let t = smoothstep(start_flat as f32, start_flat as f32 * 0.5, k.unsigned_abs() as f32);
            elev[i] = elev[i] + (e0 - elev[i]) * t;
        }

        // ---- 7. width, surface, banking, samples
        let mut tech = layout.tech.clone();
        smooth_closed_f32(&mut tech, 6, 2);
        let mut width_noise: Vec<f32> = (0..n).map(|i| noise::value2(i as f32 * 0.03, 3.3, noise_seed) * 0.25).collect();
        smooth_closed_f32(&mut width_noise, 4, 1);
        let hws: Vec<f32> = (0..n)
            .map(|i| {
                let start_wide = smoothstep(40.0, 10.0, (i.min(n - i)) as f32);
                (hw_wide + (hw_narrow - hw_wide) * tech[i].clamp(0.0, 1.0) + width_noise[i]).max(3.25) + start_wide
            })
            .collect();
        let splan = crate::surfacemap::plan(biome, params.surface, diff, &layout.features, &jumps, &hws, SAMPLE_SPACING, &mut rng);
        if splan.main != style.road_surface {
            // keep (road_surface, road, road_edge) a consistent palette for renderers
            style.road = crate::surfacemap::road_color(biome, splan.main);
            style.road_edge = [style.road[0] * 0.85, style.road[1] * 0.85, style.road[2] * 0.85];
            style.road_surface = splan.main;
        }
        let surface_map = splan.map;
        let mut bank: Vec<f32> = (0..n)
            .map(|i| {
                let b = (curv[i] * 24.0).clamp(-0.14, 0.14);
                let cam = layout.camber[i];
                if cam >= 0.0 { b * cam } else { -b * 0.45 }
            })
            .collect();
        smooth_closed_f32(&mut bank, 5, 2);
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let p = Vec3::new(pts[i].x, elev[i], pts[i].y);
            let pn = Vec3::new(pts[(i + 1) % n].x, elev[(i + 1) % n], pts[(i + 1) % n].y);
            let pp = {
                let j = wrap(i as isize - 1, n);
                Vec3::new(pts[j].x, elev[j], pts[j].y)
            };
            let tangent = (pn - pp).normalize();
            let flat_right = tangent.cross(Vec3::Y).normalize();
            // tilt the right vector: positive bank lifts the right side
            let right = (flat_right * bank[i].cos() + Vec3::Y * bank[i].sin()).normalize();
            let up = right.cross(tangent).normalize();
            let (sf, sf_next, sf_blend) = surface_map.mix_at(i as f32 * SAMPLE_SPACING, 0.0).dominant();
            samples.push(TrackSample {
                pos: p,
                tangent,
                right,
                up,
                s: i as f32 * SAMPLE_SPACING,
                half_width: hws[i],
                bank: bank[i],
                curvature: curv[i],
                surface: sf,
                surface_next: sf_next,
                surface_blend: sf_blend,
            });
        }

        // ---- 8. terrain heightfield
        let mut min = Vec2::splat(f32::MAX);
        let mut max = Vec2::splat(f32::MIN);
        for p in &pts {
            min = min.min(*p);
            max = max.max(*p);
        }
        let margin = 170.0;
        min -= Vec2::splat(margin);
        max += Vec2::splat(margin);
        let cell = terrain_cell(biome);
        let nx = ((max.x - min.x) / cell).ceil() as usize + 1;
        let nz = ((max.y - min.y) / cell).ceil() as usize + 1;
        let mut hf = Heightfield::new(min, cell, nx, nz);
        // Croatian Coast: the land falls to the sea outside the loop
        let coast = (biome == Biome::Croatia).then(|| crate::coast::CoastField::build(&pts, &elev, true, min, max, min_of(&elev) - sea_below(biome), noise_seed));
        let road_zone = BLEND + half_w_base + 1.5 + SHOULDER;
        let mut candidates: Vec<(usize, f32)> = Vec::with_capacity(64);
        for iz in 0..nz {
            for ix in 0..nx {
                let x = min.x + ix as f32 * cell;
                let z = min.y + iz as f32 * cell;
                let nat = natural_height(&style, biome, noise_seed, x, z);
                let nat = coast.as_ref().map_or(nat, |c| c.shape(nat, x, z));
                let q = Vec2::new(x, z);
                candidates.clear();
                grid.for_each_near(q, road_zone, |j| {
                    let d = pts[j as usize].distance_squared(q);
                    if d < road_zone * road_zone {
                        candidates.push((j as usize, d));
                    }
                });
                let mut h = nat;
                // birch forest: the drift lies everywhere the road isn't
                let mut drift_d = f32::MAX;
                if !candidates.is_empty() {
                    // keep the closest sample per track section
                    candidates.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
                    let mut sections: Vec<usize> = Vec::new();
                    for &(j, _) in candidates.iter() {
                        // same stretch of road only if close along the loop *relative* to the
                        // spatial gap (hairpin legs are separate sections and blend smoothly)
                        let near_existing = sections.iter().any(|&k| {
                            let d = (k as isize - j as isize).unsigned_abs();
                            let ds = d.min(n - d) as f32 * SAMPLE_SPACING;
                            ds < 1.4 * pts[k].distance(pts[j]) + 8.0
                        });
                        if !near_existing {
                            sections.push(j);
                        }
                    }
                    let mut wsum = 1.0;
                    let mut hsum = nat;
                    let mut exact = None;
                    let mut beyond = f32::MAX;
                    for &j in &sections {
                        let (lat, along_h, hw) = road_profile_at(&samples, j, q);
                        let core = hw + SHOULDER;
                        let d = lat.abs();
                        beyond = beyond.min(d - core);
                        let t = smoothstep(core, core + BLEND, d);
                        if t <= 1e-4 {
                            exact = Some(along_h);
                            break;
                        }
                        let w = ((1.0 - t) / t).powi(2);
                        wsum += w;
                        hsum += w * along_h;
                    }
                    h = exact.unwrap_or(hsum / wsum);
                    if biome == Biome::Taiga && exact.is_none() {
                        h += snowbank(noise_seed, x, z, beyond);
                    }
                    drift_d = if exact.is_some() { 0.0 } else { beyond };
                }
                if biome == Biome::BirchForest {
                    h += snowdrift(noise_seed, x, z, drift_d);
                }
                let id = hf.idx(ix, iz);
                hf.heights[id] = h;
            }
        }

        // water
        let water_level = if style.has_water {
            Some(min_of(&elev) - sea_below(biome))
        } else {
            None
        };

        let mut checkpoints = Vec::new();
        let n_cp = 8;
        for k in 0..n_cp {
            checkpoints.push(k * n / n_cp);
        }

        let mut track = Track {
            params: params.clone(),
            biome,
            style,
            samples,
            length,
            terrain: hf,
            props: Vec::new(),
            checkpoints,
            water_level,
            jumps,
            conditions: crate::weather::StageConditions::default(),
            weather_events: Vec::new(),
            closed: true,
            start_s: 0.0,
            finish_s: length,
            splits: Vec::new(),
            road_dist: crate::corridor::RoadDistanceField::build(&pts, min, max, 10.0, 400.0),
            circuit_edges: Vec::new(),
            features: layout.features,
            surface_map,
            grid,
            prop_grid: SpatialGrid::new(&[Vec2::ZERO], 32.0, 1.0),
        };
        let heights: Vec<f32> = track.samples.iter().map(|s| s.pos.y).collect();
        (track.conditions, track.weather_events) = build_conditions(params, biome, &heights, 0.0, length, true);
        track.place_props(&mut rng, noise_seed);
        Some(track)
    }

    /// Seed of the track's terrain noise (shared by the generators and `snowdrift`)
    pub fn noise_seed(&self) -> u32 {
        (self.params.seed as u32).wrapping_mul(2654435761)
    }

    /// Rebuild the prop lookup after `props` changed (event set pieces)
    pub(crate) fn rebuild_prop_grid(&mut self) {
        let pts: Vec<Vec2> = self.props.iter().map(|p| Vec2::new(p.pos.x, p.pos.z)).collect();
        self.prop_grid = if pts.is_empty() { SpatialGrid::new(&[Vec2::ZERO], 32.0, 1.0) } else { SpatialGrid::new(&pts, 12.0, 10.0) };
    }

    fn place_props(&mut self, rng: &mut Rng, noise_seed: u32) {
        let props = PropPlacer::run(self, rng, noise_seed);
        let pts: Vec<Vec2> = props.iter().map(|p| Vec2::new(p.pos.x, p.pos.z)).collect();
        if !pts.is_empty() {
            self.prop_grid = SpatialGrid::new(&pts, 12.0, 10.0);
        }
        self.props = props;
    }

    /// Closest point on the centre line. `hint` = previous index for fast local search.
    pub fn query(&self, p: Vec3, hint: Option<usize>) -> TrackQuery {
        let n = self.samples.len();
        let q = Vec2::new(p.x, p.z);
        let mut best = (f32::MAX, 0usize);
        if let Some(h) = hint {
            for k in -30isize..=30 {
                let i = self.sample_index(h as isize + k);
                let s = self.samples[i].pos;
                let d = Vec2::new(s.x, s.z).distance_squared(q);
                if d < best.0 {
                    best = (d, i);
                }
            }
            if best.0 > 25.0 * 25.0 {
                best = (f32::MAX, 0);
            }
        }
        if best.0 == f32::MAX {
            let mut radius = 24.0;
            while best.0 == f32::MAX && radius < 200.0 {
                self.grid.for_each_near(q, radius, |i| {
                    let s = self.samples[i as usize].pos;
                    let d = Vec2::new(s.x, s.z).distance_squared(q);
                    if d < best.0 {
                        best = (d, i as usize);
                    }
                });
                radius *= 2.0;
            }
            if best.0 == f32::MAX {
                for (i, s) in self.samples.iter().enumerate() {
                    let d = Vec2::new(s.pos.x, s.pos.z).distance_squared(q);
                    if d < best.0 {
                        best = (d, i);
                    }
                }
            }
        }
        // refine on the two adjacent segments
        let i = best.1;
        let mut res = TrackQuery { index: i, s: 0.0, lateral: 0.0, dist: f32::MAX };
        for (a, b) in [(wrap(i as isize - 1, n), i), (i, (i + 1) % n)] {
            if !self.closed && (b == 0 || a + 1 != b) {
                continue; // open road: no segment from the last sample back to the first
            }
            let pa = self.samples[a].pos;
            let pb = self.samples[b].pos;
            let a2 = Vec2::new(pa.x, pa.z);
            let b2 = Vec2::new(pb.x, pb.z);
            let ab = b2 - a2;
            let t = ((q - a2).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
            let c = a2 + ab * t;
            let d = c.distance(q);
            if d < res.dist {
                let r = self.samples[a].right;
                let r2 = Vec2::new(r.x, r.z).normalize_or_zero();
                let s = self.samples[a].s + t * SAMPLE_SPACING;
                let s = if self.closed { s.rem_euclid(self.length) } else { s };
                res = TrackQuery { index: a, s, lateral: (q - c).dot(r2), dist: d };
            }
        }
        res
    }

    /// Dominant surface under a point (see `ground_at` for the smooth blend).
    pub fn surface_at(&self, p: Vec3, hint: Option<usize>) -> (Surface, TrackQuery) {
        let g = self.ground_at(p, hint);
        (g.primary, g.query)
    }

    /// Road surface blend at arc length `s` and lateral offset `lat` (+ = right), ignoring the
    /// road edge. Renderers use this to colour the road continuously.
    pub fn surface_mix_at(&self, s: f32, lat: f32) -> SurfaceMix {
        self.surface_map.mix_at(s, lat)
    }

    /// Blended ground (surface pair + continuous tyre properties) under a point: section
    /// transitions and patches are smooth along and across the road, and the road edge blends
    /// into the shoulder and then the off-road surface over ~0.6-0.8 m.
    pub fn ground_at(&self, p: Vec3, hint: Option<usize>) -> GroundInfo {
        use crate::surfacemap::{shoulder_of, smoothstep as ss};
        let q = self.query(p, hint);
        if self.is_circuit() {
            return self.circuit_ground(q);
        }
        let hw = self.samples[q.index].half_width;
        let off = self.style.offroad_surface;
        let e2 = ss(hw + SHOULDER - 0.4, hw + SHOULDER + 0.4, q.dist);
        if e2 >= 1.0 {
            return GroundInfo { primary: off, secondary: off, blend: 0.0, props: self.offroad_props(), query: q, zone: GroundZone::Offroad, beyond_limits: false };
        }
        let m = self.surface_map.mix_at(q.s, q.lateral.clamp(-(hw + SHOULDER), hw + SHOULDER));
        let e1 = ss(hw + 0.1, hw + 0.7, q.dist);
        let road = SurfaceProps::lerp(m.a.props(), m.b.props(), m.t);
        let (sa, sb) = (shoulder_of(m.a), shoulder_of(m.b));
        let shoulder = SurfaceProps::lerp(sa.props(), sb.props(), m.t);
        let mut props = SurfaceProps::lerp(SurfaceProps::lerp(road, shoulder, e1), self.offroad_props(), e2);
        if !self.conditions.keys.is_empty() {
            // weather: wet roads lose grip (per surface), puddles in the ruts a bit more
            let mut w = self.conditions.at(q.s);
            w.ice *= self.ice_patch(q.s, q.lateral);
            if w.wetness > 0.0 || w.ice > 0.0 || w.water > 0.0 {
                let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
                let f_road = l(w.grip_factor(m.a), w.grip_factor(m.b), m.t);
                let f_sh = l(w.grip_factor(sa), w.grip_factor(sb), m.t);
                let mut f = l(l(f_road, f_sh, e1), w.grip_factor(off), e2);
                let puddle = self.puddle_at(q.s, q.lateral) * (1.0 - e1);
                f *= 1.0 - 0.16 * puddle;
                props.grip *= f;
                props.slide_grip *= 1.0 - 0.08 * puddle;
            }
        }
        // dominant two surfaces by weight
        let parts = [
            (m.a, (1.0 - m.t) * (1.0 - e1) * (1.0 - e2)),
            (m.b, m.t * (1.0 - e1) * (1.0 - e2)),
            (sa, (1.0 - m.t) * e1 * (1.0 - e2)),
            (sb, m.t * e1 * (1.0 - e2)),
            (off, e2),
        ];
        let mut acc: [(Surface, f32); 5] = [(off, 0.0); 5];
        let mut k = 0;
        for (sf, w) in parts {
            if let Some(e) = acc[..k].iter_mut().find(|e| e.0 == sf) {
                e.1 += w;
            } else {
                acc[k] = (sf, w);
                k += 1;
            }
        }
        let acc = &mut acc[..k];
        acc.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        let (primary, w1) = acc[0];
        let (secondary, w2) = if acc.len() > 1 { acc[1] } else { (primary, 0.0) };
        let zone = if q.dist <= hw + 0.4 { GroundZone::Road } else { GroundZone::Shoulder };
        GroundInfo { primary, secondary, blend: w2 / (w1 + w2).max(1e-6), props, query: q, zone, beyond_limits: false }
    }

    /// Tyre properties off the road. Snowy Birch Forest: the drift is deep, soft snow that
    /// drags at the wheels (the road itself is packed)
    fn offroad_props(&self) -> SurfaceProps {
        let mut p = self.style.offroad_surface.props();
        if self.biome == Biome::BirchForest {
            p.rolling = 0.10;
            p.grip *= 0.9;
        }
        p
    }

    /// Interpolated centre-line frame at arc length s: (position, tangent, right, up)
    pub fn frame_at(&self, s: f32) -> (Vec3, Vec3, Vec3, Vec3) {
        let n = self.samples.len();
        let (i, j, t) = if self.closed {
            let f = s.rem_euclid(self.length) / SAMPLE_SPACING;
            let i = (f.floor() as usize) % n;
            (i, (i + 1) % n, f.fract())
        } else {
            let f = (s / SAMPLE_SPACING).clamp(0.0, (n - 1) as f32);
            let i = (f.floor() as usize).min(n - 2);
            (i, i + 1, (f - i as f32).clamp(0.0, 1.0))
        };
        let a = &self.samples[i];
        let b = &self.samples[j];
        (
            a.pos.lerp(b.pos, t),
            a.tangent.lerp(b.tangent, t).normalize(),
            a.right.lerp(b.right, t).normalize(),
            a.up.lerp(b.up, t).normalize(),
        )
    }

    /// Orientation for a car facing along the track at s (car forward = -Z local).
    pub fn rotation_at(&self, s: f32) -> Quat {
        let (_, t, r, u) = self.frame_at(s);
        Quat::from_mat3(&Mat3::from_cols(r, u, -t)).normalize()
    }

    /// Starting grid slots behind the start line. Returns (position, rotation).
    pub fn grid_slots(&self, count: usize) -> Vec<(Vec3, Quat)> {
        (0..count)
            .map(|k| {
                let row = k / 2;
                // a lone stage car starts centred right at the line
                let side = if count == 1 && !self.closed { 0.0 } else if k % 2 == 0 { -1.0 } else { 1.0 };
                let circuit = self.is_circuit();
                // circuits: staggered grid boxes, one car every 7 m alternating sides
                let back = if count == 1 && !self.closed { 3.0 } else if circuit { 6.0 + k as f32 * 7.0 } else { 8.0 + row as f32 * 8.0 + (k % 2) as f32 * 3.0 };
                let s = self.start_s - back;
                let (p, _, r, _) = self.frame_at(s);
                let lat = if circuit { self.samples[self.sample_index((s / SAMPLE_SPACING) as isize)].half_width * 0.42 } else { 2.6 };
                let mut pos = p + r * side * lat;
                pos.y = self.terrain.height(pos.x, pos.z) + 0.6;
                (pos, self.rotation_at(s))
            })
            .collect()
    }

    pub fn for_each_prop_near(&self, p: Vec3, radius: f32, mut f: impl FnMut(&Prop)) {
        if self.props.is_empty() {
            return;
        }
        self.prop_grid.for_each_near(Vec2::new(p.x, p.z), radius, |i| f(&self.props[i as usize]));
    }

    /// Ground height including water surface (for cameras / particles)
    pub fn visual_height(&self, x: f32, z: f32) -> f32 {
        let h = self.terrain.height(x, z);
        match self.water_level {
            Some(w) => h.max(w),
            None => h,
        }
    }

    /// Closed loop (laps) or open point-to-point stage
    pub fn is_loop(&self) -> bool {
        self.closed
    }

    /// Distance between start and finish line (loops: one lap)
    pub fn stage_length(&self) -> f32 {
        self.finish_s - self.start_s
    }

    /// Sample index of the start line (0 on loops)
    pub fn start_index(&self) -> usize {
        ((self.start_s / SAMPLE_SPACING).round() as usize).min(self.samples.len() - 1)
    }

    /// Sample index of the finish line (0 on loops = the start line)
    pub fn finish_index(&self) -> usize {
        if self.closed {
            0
        } else {
            ((self.finish_s / SAMPLE_SPACING).round() as usize).min(self.samples.len() - 1)
        }
    }

    /// Sample index for a possibly out-of-range index: wraps on loops, clamps on stages.
    /// Use this instead of `% n` for neighbour lookups.
    pub fn sample_index(&self, i: isize) -> usize {
        let n = self.samples.len() as isize;
        if self.closed { i.rem_euclid(n) as usize } else { i.clamp(0, n - 1) as usize }
    }

    /// Arc length moved forward by `d` (wraps on loops, clamps to the road on stages)
    pub fn s_ahead(&self, s: f32, d: f32) -> f32 {
        if self.closed { (s + d).rem_euclid(self.length) } else { (s + d).clamp(0.0, self.length) }
    }

    /// Fraction of the stage covered at arc length `s` (0 at the start line, 1 at the finish)
    pub fn stage_progress(&self, s: f32) -> f32 {
        ((s - self.start_s) / self.stage_length().max(1.0)).clamp(0.0, 1.0)
    }

    /// Approximate XZ distance to the road centre line (coarse field, cheap)
    pub fn road_distance(&self, x: f32, z: f32) -> f32 {
        self.road_dist.at(x, z)
    }

    /// Weather at arc length s
    pub fn weather_at(&self, s: f32) -> crate::weather::Weather {
        self.conditions.at(s)
    }

    /// Standing water 0..1 at (s, lateral): puddles collect in the wheel ruts when the road is
    /// wet (0 when dry). Physics and rendering share it.
    pub fn puddle_at(&self, s: f32, lat: f32) -> f32 {
        if self.conditions.keys.is_empty() {
            return 0.0;
        }
        let w = self.conditions.at(s);
        let (wet, flood) = (w.wetness, w.water.clamp(0.0, 1.0));
        if wet < 0.25 {
            return 0.0;
        }
        let i = ((s / SAMPLE_SPACING) as isize).clamp(0, self.samples.len() as isize - 1) as usize;
        let hw = self.samples[i].half_width;
        let rut = (lat.abs() - hw * 0.42).abs();
        // a flooded road: wider, joined-up rivers across the ruts
        let in_rut = (1.0 - smoothstep(0.5 + 1.6 * flood, 1.4 + 2.6 * flood, rut)).max(0.0);
        let n = noise::value2(s * 0.09, lat * 0.6, self.params.seed as u32 ^ 0x9D11) * 0.5 + 0.5;
        let blob = smoothstep(0.55 - 0.3 * flood, 0.7 - 0.25 * flood, n);
        (blob * in_rut * smoothstep(0.25, 0.7, wet)).clamp(0.0, 1.0)
    }

    /// Black ice lies in patches (shaded stretches, dips): 0.25..1 of the weather's ice
    /// along the road, ~40-120 m long, a little worse towards the verges
    pub fn ice_patch(&self, s: f32, lat: f32) -> f32 {
        let n = noise::fbm(s / 70.0, 0.37, 2, self.params.seed as u32 ^ 0x1CE5) * 0.5 + 0.5;
        let edge = (lat.abs() / 6.0).min(1.0) * 0.15;
        (0.25 + 0.75 * smoothstep(0.35, 0.65, n) + edge).min(1.0)
    }

    /// Grip multiplier of the road surface at (s, lateral) including weather and puddles
    /// (what the racing line / AI should plan with).
    pub fn road_grip_at(&self, s: f32, lat: f32) -> f32 {
        let m = self.surface_map.mix_at(s, lat);
        let g = m.a.props().grip + (m.b.props().grip - m.a.props().grip) * m.t;
        if self.conditions.keys.is_empty() {
            return g;
        }
        let mut w = self.conditions.at(s);
        w.ice *= self.ice_patch(s, lat);
        let f = w.grip_factor(m.a) + (w.grip_factor(m.b) - w.grip_factor(m.a)) * m.t;
        g * f * (1.0 - 0.16 * self.puddle_at(s, lat))
    }
}

/// Conditions timeline for a track from its params.
fn build_conditions(params: &TrackParams, biome: Biome, heights: &[f32], start_s: f32, finish_s: f32, closed: bool) -> (crate::weather::StageConditions, Vec<(f32, f32, crate::conditions::WeatherEvent)>) {
    use crate::weather::{ConditionsSpec, StageConditions};
    match params.conditions {
        ConditionsSpec::BiomeDefault => (StageConditions::default(), Vec::new()),
        ConditionsSpec::Fixed(p) => (StageConditions::uniform(p.weather()), Vec::new()),
        ConditionsSpec::Timeline(turn) => (StageConditions::timeline(turn), Vec::new()),
        ConditionsSpec::Dynamic | ConditionsSpec::Storm => crate::conditions::generate(&crate::conditions::ConditionsInput {
            seed: params.seed,
            biome,
            difficulty: params.difficulty,
            storm: params.conditions == ConditionsSpec::Storm,
            heights,
            spacing: SAMPLE_SPACING,
            start_s,
            finish_s,
            closed,
        }),
    }
}

fn slope_limit(elev: &mut [f32], max_step: f32) {
    let n = elev.len();
    for _ in 0..4 {
        for i in 0..n {
            let prev = elev[wrap(i as isize - 1, n)];
            elev[i] = elev[i].clamp(prev - max_step, prev + max_step);
        }
        for i in (0..n).rev() {
            let next = elev[(i + 1) % n];
            elev[i] = elev[i].clamp(next - max_step, next + max_step);
        }
    }
}

/// Road height at q using the cross-section at sample j; returns (lateral, height, half_width)
fn road_profile_at(samples: &[TrackSample], j: usize, q: Vec2) -> (f32, f32, f32) {
    let n = samples.len();
    // refine onto the nearer adjacent segment
    let mut best = (f32::MAX, 0.0f32, 0.0f32, 0.0f32);
    for (a, b) in [(wrap(j as isize - 1, n), j), (j, (j + 1) % n)] {
        let sa = &samples[a];
        let sb = &samples[b];
        let a2 = Vec2::new(sa.pos.x, sa.pos.z);
        let b2 = Vec2::new(sb.pos.x, sb.pos.z);
        let ab = b2 - a2;
        let t = ((q - a2).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
        let c = a2 + ab * t;
        let d = c.distance(q);
        if d < best.0 {
            let r = sa.right.lerp(sb.right, t);
            let r2 = Vec2::new(r.x, r.z).normalize_or_zero();
            let lat = (q - c).dot(r2);
            let hw = sa.half_width + (sb.half_width - sa.half_width) * t;
            let lat_c = lat.clamp(-(hw + SHOULDER), hw + SHOULDER);
            let rise = if r.y.abs() > 1e-5 { r.y / Vec2::new(r.x, r.z).length().max(1e-3) } else { 0.0 };
            let base = sa.pos.y + (sb.pos.y - sa.pos.y) * t;
            // slight crown so water would run off — and it looks nicer
            let crown = -0.012 * lat_c.abs();
            best = (d, lat, base + lat_c * rise + crown, hw);
        }
    }
    (best.1, best.2, best.3)
}

impl Track {
    /// A generated track whose terrain is perfectly flat and whose every surface is `surface`.
    /// Used by physics tests.
    pub fn flat_for_tests(surface: Surface) -> Track {
        let mut t = Track::generate(&TrackParams { seed: 7, biome: Some(Biome::Meadow), length_class: 2, ..Default::default() });
        t.terrain.heights.iter_mut().for_each(|h| *h = 0.0);
        t.style.road_surface = surface;
        t.samples.iter_mut().for_each(|s| {
            s.surface = surface;
            s.surface_next = surface;
            s.surface_blend = 0.0;
        });
        t.surface_map = SurfaceMap::uniform(surface, t.length);
        t.style.offroad_surface = surface;
        t.water_level = None;
        t.props.clear();
        t
    }
}

// ======================================================================== prop placement

/// Yaw that turns a prop's local +Z towards direction `d` (XZ)
// =============================================================================================
// Tarmac racing circuits (Discipline::Circuit)
// =============================================================================================

/// What lies beyond the paved verge on one side of a circuit sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunoffKind {
    /// Grass verge (no prepared run-off)
    #[default]
    Grass,
    /// Paved run-off area
    Tarmac,
    /// Gravel trap: deep loose gravel that slows cars down hard (terrible for slicks)
    Gravel,
}

/// Run-off area on one side: kind and width (m) beyond the paved verge (`half_width + SHOULDER`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Runoff {
    pub kind: RunoffKind,
    pub width: f32,
}

/// Extra circuit data per sample (all zero / grass on rally tracks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CircuitEdge {
    /// Kerb width (m) just outside the white line on the left / right (0 = no kerb).
    /// Kerbs span `half_width .. half_width + kerb` laterally.
    pub kerb_left: f32,
    pub kerb_right: f32,
    pub runoff_left: Runoff,
    pub runoff_right: Runoff,
}

/// Surface properties of zones that have no own `Surface` variant.
pub fn kerb_props() -> SurfaceProps {
    // paved (inherits asphalt): the rumble is ride texture, slicks keep their grip
    SurfaceProps { bumpiness: 0.012, rolling: 0.014, ..Surface::Asphalt.props() }
}

pub fn gravel_trap_props() -> SurfaceProps {
    SurfaceProps { grip: 0.5, slide_grip: 0.72, rolling: 0.17, bumpiness: 0.035, ..Surface::Gravel.props() }
}

/// Reference circuit car for grading / budgets: slick grip and downforce per mass
/// (v^2 = mu g R / (1 - mu c R), c = k/m with downforce F = k v^2).
pub const CIRCUIT_REF_MU: f32 = 1.5;
pub const CIRCUIT_REF_AERO: f32 = 0.0009;

/// Max cornering speed (m/s) of the reference circuit car on radius `r` (m), friction `mu`.
pub fn circuit_corner_speed(r: f32, mu: f32) -> f32 {
    let denom = 1.0 - mu * CIRCUIT_REF_AERO * r;
    if denom <= 0.08 {
        return 95.0;
    }
    (mu * 9.81 * r / denom).sqrt().min(95.0)
}

impl Track {
    /// Tarmac racing circuit (kerbs, run-off, pit straight, track limits)
    pub fn is_circuit(&self) -> bool {
        self.params.discipline == Discipline::Circuit
    }

    /// Circuit data at a sample (kerbs / run-off); default (none) on rally tracks
    pub fn edge(&self, i: usize) -> CircuitEdge {
        self.circuit_edges.get(i).copied().unwrap_or_default()
    }

    fn try_generate_circuit(params: &TrackParams, attempt: u64) -> Option<Track> {
        let mut rng = Rng::new(params.seed.wrapping_mul(31).wrapping_add(attempt * 7919) ^ 0xC1C0_17);
        let biome = params.biome.unwrap_or_else(|| Biome::from_index((Rng::new(params.seed).next_u64() % 5) as usize));
        let mut style = biome.style();
        let style0 = biome.style();
        let noise_seed = (params.seed as u32).wrapping_mul(2654435761);
        let diff = params.difficulty.min(2);
        let size = params.length_class.min(3);
        let ring = size >= 2;
        // the Nordring: narrower still, hillier, more blind brows, barriers close to the road
        let nord = size == 3;
        // 12-16 m wide (the Ring is narrower and rougher), pit straight wider still
        let (hw_lo, hw_hi) = [(6.2, 7.2), (6.5, 7.8), (5.0, 6.3), (4.5, 5.6)][size as usize];
        let half_w_base = hw_hi + 1.6;
        let nat = |x: f32, z: f32| natural_height(&style0, biome, noise_seed, x, z);

        let mut lay = None;
        for _ in 0..200 {
            if let Some(l) = crate::layout::design_circuit(&mut rng, size, diff, SAMPLE_SPACING, hw_hi, SHOULDER) {
                lay = Some(l);
                break;
            }
        }
        let lay = lay?;
        let pts = lay.pts;
        let n = pts.len();
        let length = n as f32 * SAMPLE_SPACING;
        let raw = signed_curvature_2d(&pts);
        if raw.iter().any(|c| c.abs() > 1.0 / 12.0) {
            return None;
        }
        let mut curv = raw;
        smooth_closed_f32(&mut curv, 2, 2);
        let grid = SpatialGrid::new(&pts, 16.0, 60.0);

        // ---- elevation: gentle parkland circuits, a hilly "Ring"
        let amp = if nord { 3.0 } else if ring { 2.2 } else { 0.4 };
        let mut elev: Vec<f32> = pts.iter().map(|p| nat(p.x, p.y) * amp).collect();
        smooth_closed_f32(&mut elev, if ring { 10 } else { 22 }, 3);
        slope_limit(&mut elev, if nord { 0.13 } else if ring { 0.11 } else { 0.05 } * SAMPLE_SPACING);
        smooth_closed_f32(&mut elev, 4, 2);
        // the Ring: wide crests (some go light at speed), compressions, blind brows before bends
        let mut jumps = Vec::new();
        if ring {
            let feats = &lay.features;
            let mut bumps: Vec<(f32, f32, f32)> = Vec::new();
            let count = (length / if nord { 430.0 } else { 650.0 }) as usize;
            let mut tries = 0;
            while bumps.len() < count && tries < 400 {
                tries += 1;
                let f = &feats[rng.range_i(0, feats.len() as i32) as usize];
                let crest = rng.chance(0.62);
                let c = if f.kind.is_corner() && crest { f.s0 - rng.range(10.0, 40.0) } else { f.s0 + rng.range(0.0, f.len(length).max(1.0)) }.rem_euclid(length);
                let w = rng.range(45.0, 85.0);
                if c.min(length - c) < 350.0 || bumps.iter().any(|b| { let d = (b.0 - c).rem_euclid(length); d.min(length - d) < b.2 + w + 30.0 }) {
                    continue;
                }
                // speed there: reference car on the local curvature (straights ~ 75 m/s)
                let i = (c / SAMPLE_SPACING) as usize % n;
                let k = (-15..=15).map(|o: isize| curv[(i as isize + o).rem_euclid(n as isize) as usize].abs()).fold(1e-4, f32::max);
                let v = circuit_corner_speed(1.0 / k, CIRCUIT_REF_MU).min(78.0);
                // a few "flying" brows (many more on the Nordring)
                let g = if crest && rng.chance(if nord { 0.5 } else { 0.35 }) { if nord { 1.25 } else { 1.15 } } else { 0.8 };
                let a_max = g * 9.81 * 2.0 * w * w / (std::f32::consts::PI.powi(2) * v * v);
                let a = rng.range(1.2, 3.2).min(a_max);
                if a < 0.4 {
                    continue;
                }
                bumps.push((c, if crest { a } else { -a.min(2.2) }, w));
            }
            for &(c, a, w) in &bumps {
                let r = (w / SAMPLE_SPACING).ceil() as isize;
                let ci = (c / SAMPLE_SPACING).round() as isize;
                for k in -r..=r {
                    let x = (k as f32 * SAMPLE_SPACING / w).clamp(-1.0, 1.0);
                    elev[(ci + k).rem_euclid(n as isize) as usize] += a * 0.5 * (1.0 + (x * std::f32::consts::PI).cos());
                }
                if a > 1.5 {
                    jumps.push(((c / SAMPLE_SPACING) as usize) % n);
                }
            }
            slope_limit(&mut elev, 0.14 * SAMPLE_SPACING);
        }
        // level pit straight around the start/finish line
        let e0 = elev[0];
        for k in -170isize..=170 {
            let i = k.rem_euclid(n as isize) as usize;
            let t = smoothstep(170.0, 110.0, k.unsigned_abs() as f32);
            elev[i] += (e0 - elev[i]) * t;
        }

        // ---- width, banking, samples (all tarmac)
        let mut wn: Vec<f32> = (0..n).map(|i| noise::value2(i as f32 * 0.012, 7.7, noise_seed) * 0.5 + 0.5).collect();
        smooth_closed_f32(&mut wn, 10, 2);
        let hws: Vec<f32> = (0..n)
            .map(|i| {
                let pit = smoothstep(320.0, 220.0, (i.min(n - i)) as f32 * SAMPLE_SPACING);
                hw_lo + (hw_hi - hw_lo) * wn[i] + pit * 1.5
            })
            .collect();
        let mut bank: Vec<f32> = (0..n)
            .map(|i| {
                let cam = lay.camber[i];
                if cam > 1.5 { (curv[i] * 30.0).clamp(-0.26, 0.26) } else { (curv[i] * 18.0).clamp(-0.05, 0.05) }
            })
            .collect();
        smooth_closed_f32(&mut bank, 6, 2);
        style.road_surface = Surface::Asphalt;
        style.road = crate::surfacemap::road_color(biome, Surface::Asphalt);
        style.road_edge = [0.95, 0.95, 0.92];
        style.shoulder = [0.46, 0.46, 0.5];
        let surface_map = crate::surfacemap::SurfaceMap::uniform(Surface::Asphalt, length);
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let p = Vec3::new(pts[i].x, elev[i], pts[i].y);
            let j1 = (i + 1) % n;
            let j0 = (i + n - 1) % n;
            let tangent = (Vec3::new(pts[j1].x, elev[j1], pts[j1].y) - Vec3::new(pts[j0].x, elev[j0], pts[j0].y)).normalize();
            let flat_right = tangent.cross(Vec3::Y).normalize();
            let right = (flat_right * bank[i].cos() + Vec3::Y * bank[i].sin()).normalize();
            let up = right.cross(tangent).normalize();
            samples.push(TrackSample {
                pos: p,
                tangent,
                right,
                up,
                s: i as f32 * SAMPLE_SPACING,
                half_width: hws[i],
                bank: bank[i],
                curvature: curv[i],
                surface: Surface::Asphalt,
                surface_next: Surface::Asphalt,
                surface_blend: 0.0,
            });
        }

        // ---- kerbs and run-off from the corners
        let mut edges = circuit_edges(&samples, &pts, &grid, &mut rng);
        if nord {
            // old-school ring road: hedges and armco right behind a thin verge, few gravel traps
            for e in edges.iter_mut() {
                for r in [&mut e.runoff_left, &mut e.runoff_right] {
                    r.width = (r.width * 0.4).min(9.0);
                    if r.width < 3.0 {
                        r.kind = RunoffKind::Grass;
                    }
                }
            }
        }

        // ---- terrain: corridor detail (run-off kept flat), coarse far away
        let mut min = Vec2::splat(f32::MAX);
        let mut max = Vec2::splat(f32::MIN);
        for p in &pts {
            min = min.min(*p);
            max = max.max(*p);
        }
        let margin = 170.0;
        min -= Vec2::splat(margin);
        max += Vec2::splat(margin);
        let road_dist = crate::corridor::RoadDistanceField::build(&pts, min, max, 10.0, 600.0);
        let cell = terrain_cell(biome);
        let nx = ((max.x - min.x) / cell).ceil() as usize + 1;
        let nz = ((max.y - min.y) / cell).ceil() as usize + 1;
        let mut hf = Heightfield::new(min, cell, nx, nz);
        let cs = 4usize;
        let (cnx, cnz) = (nx / cs + 2, nz / cs + 2);
        let coarse: Vec<f32> = (0..cnx * cnz).map(|k| nat(min.x + ((k % cnx) * cs) as f32 * cell, min.y + ((k / cnx) * cs) as f32 * cell) * amp).collect();
        let max_runoff = 34.0;
        let road_zone = BLEND + half_w_base + SHOULDER + max_runoff;
        let mut candidates: Vec<(usize, f32)> = Vec::with_capacity(96);
        for iz in 0..nz {
            for ix in 0..nx {
                let x = min.x + ix as f32 * cell;
                let z = min.y + iz as f32 * cell;
                let dist = road_dist.at(x, z);
                let id = hf.idx(ix, iz);
                if dist > STAGE_TERRAIN_CORRIDOR {
                    let (cx, cz) = (ix / cs, iz / cs);
                    let (fx, fz) = ((ix % cs) as f32 / cs as f32, (iz % cs) as f32 / cs as f32);
                    let c = |a: usize, b: usize| coarse[b.min(cnz - 1) * cnx + a.min(cnx - 1)];
                    let h0 = c(cx, cz) + (c(cx + 1, cz) - c(cx, cz)) * fx;
                    let h1 = c(cx, cz + 1) + (c(cx + 1, cz + 1) - c(cx, cz + 1)) * fx;
                    // rice terraces: the coarse far terrain is stepped again (else the 10 m
                    // grid would smooth the terraces into plain slopes)
                    hf.heights[id] = if biome == Biome::RiceTerraces { terrace_steps(h0 + (h1 - h0) * fz) } else { h0 + (h1 - h0) * fz };
                    continue;
                }
                let nat_h = nat(x, z) * amp;
                let mut h = nat_h;
                if dist < road_zone + 12.0 {
                    let q = Vec2::new(x, z);
                    candidates.clear();
                    grid.for_each_near(q, road_zone, |j| {
                        let d = pts[j as usize].distance_squared(q);
                        if d < road_zone * road_zone {
                            candidates.push((j as usize, d));
                        }
                    });
                    if !candidates.is_empty() {
                        candidates.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
                        let mut sections: Vec<usize> = Vec::new();
                        for &(j, _) in candidates.iter() {
                            let near_existing = sections.iter().any(|&k| {
                                let d = (k as isize - j as isize).unsigned_abs();
                                let ds = d.min(n - d) as f32 * SAMPLE_SPACING;
                                ds < 1.4 * pts[k].distance(pts[j]) + 8.0
                            });
                            if !near_existing {
                                sections.push(j);
                            }
                        }
                        let mut wsum = 1.0;
                        let mut hsum = nat_h;
                        let mut exact = None;
                        for &j in &sections {
                            let (lat, along_h, hw) = road_profile_at(&samples, j, q);
                            let e = edges[j];
                            let ro = if lat < 0.0 { e.runoff_left.width } else { e.runoff_right.width };
                            let core = hw + SHOULDER + ro;
                            let t = smoothstep(core, core + BLEND, lat.abs());
                            if t <= 1e-4 {
                                exact = Some(along_h);
                                break;
                            }
                            let w = ((1.0 - t) / t).powi(2);
                            wsum += w;
                            hsum += w * along_h;
                        }
                        h = exact.unwrap_or(hsum / wsum);
                    }
                }
                hf.heights[id] = h;
            }
        }
        let water_level = if style.has_water {
            let min_road = elev.iter().cloned().fold(f32::MAX, f32::min);
            Some(min_road - 3.5)
        } else {
            None
        };
        let n_cp = if nord { 32 } else if ring { 16 } else { 8 };
        let checkpoints = (0..n_cp).map(|k| k * n / n_cp).collect();
        let mut track = Track {
            params: params.clone(),
            biome,
            style,
            samples,
            length,
            terrain: hf,
            props: Vec::new(),
            checkpoints,
            water_level,
            jumps,
            conditions: crate::weather::StageConditions::default(),
            weather_events: Vec::new(),
            closed: true,
            start_s: 0.0,
            finish_s: length,
            splits: Vec::new(),
            road_dist,
            circuit_edges: edges,
            features: lay.features,
            surface_map,
            grid,
            prop_grid: SpatialGrid::new(&[Vec2::ZERO], 32.0, 1.0),
        };
        let heights: Vec<f32> = track.samples.iter().map(|s| s.pos.y).collect();
        (track.conditions, track.weather_events) = build_conditions(params, biome, &heights, 0.0, length, true);
        track.place_props(&mut rng, noise_seed);
        // circuit hygiene: no rally furniture, nothing solid on the track side of the run-off
        let mut props = std::mem::take(&mut track.props);
        let landmark = |k: PropKind| matches!(k, PropKind::Windmill | PropKind::Lighthouse | PropKind::Mesa | PropKind::Barn | PropKind::Cottage | PropKind::SkiCabin);
        props.retain(|p| {
            if matches!(p.kind, PropKind::Chevron | PropKind::ArrowSign | PropKind::HayBale | PropKind::Cone) {
                return false;
            }
            // floodlight masts are placed deliberately just behind the barriers
            if p.kind == PropKind::LampPost {
                return true;
            }
            let q = track.query(p.pos, None);
            let e = track.edge(q.index);
            let ro = if q.lateral < 0.0 { e.runoff_left.width } else { e.runoff_right.width };
            let clear = track.samples[q.index].half_width + SHOULDER + ro + if p.radius > 0.0 || p.kind == PropKind::Spectator { 4.0 } else { 1.0 };
            q.dist > clear && (q.dist < STAGE_PROP_CORRIDOR || (landmark(p.kind) && q.dist < 420.0))
        });
        let pp: Vec<Vec2> = props.iter().map(|p| Vec2::new(p.pos.x, p.pos.z)).collect();
        if !pp.is_empty() {
            track.prop_grid = SpatialGrid::new(&pp, 12.0, 10.0);
        }
        track.props = props;
        Some(track)
    }

    /// Circuit ground zones: track (inside the white line), kerb, paved verge, run-off
    /// (tarmac or gravel trap), grass. Smooth 0.3-0.6 m blends between zones.
    fn circuit_ground(&self, q: TrackQuery) -> GroundInfo {
        use crate::surfacemap::smoothstep as ss;
        let smp = &self.samples[q.index];
        let hw = smp.half_width;
        let e = self.edge(q.index);
        let left = q.lateral < 0.0;
        let kerb = if left { e.kerb_left } else { e.kerb_right };
        let ro = if left { e.runoff_left } else { e.runoff_right };
        let d = q.dist;
        let road = Surface::Asphalt.props();
        let verge = SurfaceProps { grip: road.grip * 0.97, bumpiness: 0.006, ..road };
        let ro_props = match ro.kind {
            RunoffKind::Tarmac => road,
            RunoffKind::Gravel => gravel_trap_props(),
            RunoffKind::Grass => Surface::Grass.props(),
        };
        let grass = self.style.offroad_surface;
        let mut props = road;
        let mut zone = GroundZone::Road;
        let mut primary = Surface::Asphalt;
        let mut secondary = Surface::Asphalt;
        let mut blend = 0.0;
        if kerb > 0.0 {
            let t = ss(hw - 0.05, hw + 0.25, d) * (1.0 - ss(hw + kerb - 0.1, hw + kerb + 0.3, d));
            props = SurfaceProps::lerp(props, kerb_props(), t);
            if t > 0.5 {
                zone = GroundZone::Kerb;
            }
        }
        let t_v = ss(hw + kerb.max(0.2) - 0.1, hw + kerb.max(0.2) + 0.3, d);
        props = SurfaceProps::lerp(props, verge, t_v);
        if t_v > 0.5 {
            zone = GroundZone::Shoulder;
        }
        let edge = hw + SHOULDER;
        let t_r = ss(edge - 0.3, edge + 0.3, d);
        props = SurfaceProps::lerp(props, ro_props, t_r);
        if t_r > 0.0 && ro.kind != RunoffKind::Tarmac {
            secondary = if ro.kind == RunoffKind::Gravel { Surface::Gravel } else { grass };
            blend = t_r.min(0.5);
        }
        if t_r > 0.5 {
            zone = if ro.width > 0.5 { GroundZone::Runoff } else { GroundZone::Offroad };
            if ro.kind != RunoffKind::Tarmac {
                std::mem::swap(&mut primary, &mut secondary);
                blend = 1.0 - t_r.max(0.5);
            }
        }
        let t_g = ss(edge + ro.width - 0.3, edge + ro.width + 0.3, d);
        if ro.width > 0.5 && t_g > 0.0 {
            props = SurfaceProps::lerp(props, grass.props(), t_g);
            if t_g > 0.5 {
                zone = GroundZone::Offroad;
                primary = grass;
                secondary = grass;
                blend = 0.0;
            }
        }
        if !self.conditions.keys.is_empty() {
            let w = self.conditions.at(q.s);
            if w.wetness > 0.0 {
                props.grip *= w.grip_factor(primary);
            }
        }
        GroundInfo { primary, secondary, blend, props, query: q, zone, beyond_limits: d > hw + 0.25 }
    }
}

/// Kerbs at turn-in / apex / exit and run-off on the outside of corners. Run-off width is
/// limited so it never reaches another part of the circuit.
fn circuit_edges(samples: &[TrackSample], pts: &[Vec2], grid: &SpatialGrid, rng: &mut Rng) -> Vec<CircuitEdge> {
    let n = samples.len();
    let mut edges = vec![CircuitEdge::default(); n];
    let k_on = 1.0 / 260.0;
    let idx = |i: isize| i.rem_euclid(n as isize) as usize;
    // corner runs
    let start = (0..n).find(|&i| samples[i].curvature.abs() < k_on).unwrap_or(0);
    let mut runs: Vec<(usize, usize, f32)> = Vec::new();
    let mut cur: Option<(usize, usize, f32)> = None;
    for o in 0..=n {
        let i = start + o;
        let k = samples[i % n].curvature;
        let on = k.abs() >= k_on && o < n;
        match cur.as_mut() {
            Some(r) if on && k.signum() == r.2 => r.1 = i,
            _ => {
                if let Some(r) = cur.take() {
                    runs.push(r);
                }
                if on {
                    cur = Some((i, i, k.signum()));
                }
            }
        }
    }
    let mut want_ro = vec![(Runoff::default(), Runoff::default()); n];
    for &(a, b, sign) in &runs {
        let len = (b - a + 1) as f32;
        let peak = (a..=b).map(|i| samples[i % n].curvature.abs()).fold(0.0, f32::max);
        let r = 1.0 / peak.max(1e-4);
        if r > 420.0 || len < 4.0 {
            continue; // flat kink: no kerbs
        }
        let apex = (a..=b).max_by(|&x, &y| samples[x % n].curvature.abs().partial_cmp(&samples[y % n].curvature.abs()).unwrap()).unwrap();
        // inside = left for left turns (curvature > 0)
        let inside_left = sign > 0.0;
        let set = |e: &mut CircuitEdge, left: bool, w: f32| {
            if left {
                e.kerb_left = e.kerb_left.max(w);
            } else {
                e.kerb_right = e.kerb_right.max(w);
            }
        };
        let kw = if r < 30.0 { 1.2 } else { 1.6 };
        let span = ((len * 0.3) as isize).max(5);
        for k in -span..=span {
            set(&mut edges[idx(apex as isize + k)], inside_left, kw);
        }
        // turn-in (outside) and exit (outside, longer)
        for k in -4..=((len * 0.15) as isize).max(3) {
            set(&mut edges[idx(a as isize + k)], !inside_left, 1.2);
        }
        let exit_len = ((len * 0.3) as isize + 10).min(30);
        for k in -((len * 0.25) as isize)..=exit_len {
            set(&mut edges[idx(b as isize + k)], !inside_left, kw + 0.2);
        }
        // run-off outside, sized by the reference speed
        let v = circuit_corner_speed(r, CIRCUIT_REF_MU) * 3.6;
        let kind = if v > 150.0 { if rng.chance(0.6) { RunoffKind::Gravel } else { RunoffKind::Tarmac } } else if rng.chance(0.7) { RunoffKind::Tarmac } else { RunoffKind::Gravel };
        let width = (v * 0.13).clamp(12.0, 32.0);
        for k in -12..=((len as isize) + 25) {
            let i = idx(a as isize + k);
            let ro = Runoff { kind, width };
            if inside_left {
                if want_ro[i].1.width < width {
                    want_ro[i].1 = ro;
                }
            } else if want_ro[i].0.width < width {
                want_ro[i].0 = ro;
            }
        }
        // a little paved inside run-off at slow corners
        if v < 110.0 {
            for k in 0..=(len as isize) {
                let i = idx(a as isize + k);
                let ro = Runoff { kind: RunoffKind::Tarmac, width: 6.0 };
                if inside_left {
                    if want_ro[i].0.width < 6.0 {
                        want_ro[i].0 = ro;
                    }
                } else if want_ro[i].1.width < 6.0 {
                    want_ro[i].1 = ro;
                }
            }
        }
    }
    // limit by the space to other parts of the circuit; feather the wanted widths along s
    let mut lim = vec![[60.0f32; 2]; n];
    for i in 0..n {
        let smp = &samples[i];
        let mut space = [60.0f32, 60.0f32]; // left, right
        grid.for_each_near(pts[i], 80.0, |j| {
            let j = j as usize;
            let d = (i as isize - j as isize).unsigned_abs();
            if d.min(n - d) < 40 {
                return;
            }
            let off = pts[j] - pts[i];
            let r2 = Vec2::new(smp.right.x, smp.right.z).normalize_or_zero();
            let side = if off.dot(r2) < 0.0 { 0 } else { 1 };
            space[side] = space[side].min(off.length() * 0.5);
        });
        for s in 0..2 {
            lim[i][s] = (space[s] - smp.half_width - SHOULDER - 3.0).max(0.0);
        }
    }
    for side in 0..2 {
        let mut w: Vec<f32> = want_ro.iter().map(|r| if side == 0 { r.0.width } else { r.1.width }).collect();
        smooth_closed_f32(&mut w, 5, 2);
        for i in 0..n {
            let mut ro = if side == 0 { want_ro[i].0 } else { want_ro[i].1 };
            if ro.width == 0.0 && w[i] > 0.5 {
                // feathered edge of a neighbouring run-off: take its kind
                let k = (1..=12).find_map(|o| {
                    let a = if side == 0 { want_ro[idx(i as isize - o)].0 } else { want_ro[idx(i as isize - o)].1 };
                    let b = if side == 0 { want_ro[idx(i as isize + o)].0 } else { want_ro[idx(i as isize + o)].1 };
                    if a.width > 0.0 { Some(a.kind) } else if b.width > 0.0 { Some(b.kind) } else { None }
                });
                ro.kind = k.unwrap_or_default();
            }
            ro.width = w[i].min(lim[i][side]);
            if side == 0 {
                edges[i].runoff_left = ro;
            } else {
                edges[i].runoff_right = ro;
            }
        }
    }
    edges
}

// =============================================================================================
// Point-to-point stages
// =============================================================================================

fn smooth_open_f32(v: &mut [f32], radius: usize, passes: usize) {
    let n = v.len() as isize;
    let mut tmp = v.to_vec();
    for _ in 0..passes {
        for i in 0..n {
            let mut s = 0.0;
            for k in -(radius as isize)..=(radius as isize) {
                s += v[(i + k).clamp(0, n - 1) as usize];
            }
            tmp[i as usize] = s / (2 * radius + 1) as f32;
        }
        v.copy_from_slice(&tmp);
    }
}

fn slope_limit_open(elev: &mut [f32], max_step: f32) {
    let n = elev.len();
    for _ in 0..4 {
        for i in 1..n {
            let prev = elev[i - 1];
            elev[i] = elev[i].clamp(prev - max_step, prev + max_step);
        }
        for i in (0..n - 1).rev() {
            let next = elev[i + 1];
            elev[i] = elev[i].clamp(next - max_step, next + max_step);
        }
    }
}

/// Props further than this from the road are dropped on stages (fog hides them anyway)
pub const STAGE_PROP_CORRIDOR: f32 = 170.0;
/// Terrain further than this from the road is built from a coarse 10 m height grid
pub const STAGE_TERRAIN_CORRIDOR: f32 = 170.0;

impl Track {
    fn try_generate_stage(params: &TrackParams, attempt: u64, stage_len: f32) -> Option<Track> {
        let mut rng = Rng::new(params.seed.wrapping_mul(31).wrapping_add(attempt * 7919) ^ 0x5A6E_0001);
        let biome = params.biome.unwrap_or_else(|| Biome::from_index((Rng::new(params.seed).next_u64() % 5) as usize));
        let mut style = biome.style();
        let style0 = biome.style();
        let noise_seed = (params.seed as u32).wrapping_mul(2654435761);
        let diff = params.difficulty.min(2);
        let (hw_narrow, hw_wide) = [(3.75, 5.6), (3.5, 5.3), (3.3, 5.0)][diff as usize];
        let half_w_base = hw_wide + 0.6;
        let stage_len = stage_len.clamp(800.0, 12000.0);
        let nat = |x: f32, z: f32| natural_height(&style0, biome, noise_seed, x, z);

        // ---- layout
        let mut lay = None;
        for _ in 0..30 {
            if let Some(l) = crate::layout::design_stage(&mut rng, diff, stage_len, SAMPLE_SPACING, half_w_base, SHOULDER, &nat) {
                lay = Some(l);
                break;
            }
        }
        let lay = lay?;
        let pts = lay.pts;
        let n = pts.len();
        let length = (n - 1) as f32 * SAMPLE_SPACING;
        let (start_s, finish_s) = (lay.start_s, lay.finish_s);
        let mut curv = signed_curvature_2d(&pts);
        curv[0] = curv[1];
        curv[n - 1] = curv[n - 2];
        if curv.iter().any(|c| c.abs() > 1.0 / 10.5) {
            return None;
        }
        smooth_open_f32(&mut curv, 2, 2);
        let grid = SpatialGrid::new(&pts, 16.0, 60.0);

        // ---- elevation: real terrain, designed climbs (switchbacks), crests, dips, jumps
        let mut elev: Vec<f32> = pts.iter().map(|p| nat(p.x, p.y)).collect();
        smooth_open_f32(&mut elev, 12, 3);
        slope_limit_open(&mut elev, 0.11 * SAMPLE_SPACING);
        smooth_open_f32(&mut elev, 3, 2);
        for &(a, b, rise) in &lay.climbs {
            // ramp up through the hairpins, then ease back to the natural ground (5% grade)
            let relax = rise.abs() / 0.05;
            for (i, e) in elev.iter_mut().enumerate() {
                let s = i as f32 * SAMPLE_SPACING;
                *e += rise * smoothstep(a, b, s) * (1.0 - smoothstep(b + 60.0, b + 60.0 + relax, s));
            }
        }
        let jumps = crate::layout::shape_elevation_ex(&mut elev, &lay.features, &curv, &mut rng, diff, SAMPLE_SPACING, Some((start_s, finish_s)));
        // flat start area and a level finish line
        for (zone_c, half) in [(start_s, 45.0f32), (finish_s, 30.0)] {
            let i0 = ((zone_c / SAMPLE_SPACING) as usize).min(n - 1);
            let e0 = elev[i0];
            for (i, e) in elev.iter_mut().enumerate() {
                let d = (i as f32 * SAMPLE_SPACING - zone_c).abs();
                let t = smoothstep(half * 1.6, half, d);
                *e += (e0 - *e) * t;
            }
        }
        {
            // the start area before the line is level with the line
            let i0 = ((start_s / SAMPLE_SPACING) as usize).min(n - 1);
            let e0 = elev[i0];
            for e in elev.iter_mut().take(i0) {
                *e = e0;
            }
            // the run-off rolls out gently
            let fi = ((finish_s / SAMPLE_SPACING) as usize).min(n - 1);
            for i in fi + 1..n {
                elev[i] = elev[i].clamp(elev[i - 1] - 0.06 * SAMPLE_SPACING, elev[i - 1] + 0.06 * SAMPLE_SPACING);
            }
        }

        // ---- width, surfaces, banking, samples
        let mut tech = lay.tech.clone();
        smooth_open_f32(&mut tech, 6, 2);
        let mut width_noise: Vec<f32> = (0..n).map(|i| noise::value2(i as f32 * 0.03, 3.3, noise_seed) * 0.25).collect();
        smooth_open_f32(&mut width_noise, 4, 1);
        let hws: Vec<f32> = (0..n)
            .map(|i| {
                let s = i as f32 * SAMPLE_SPACING;
                let area = smoothstep(45.0, 15.0, (s - start_s).abs()).max(smoothstep(finish_s - 20.0, finish_s + 10.0, s));
                (hw_wide + (hw_narrow - hw_wide) * tech[i].clamp(0.0, 1.0) + width_noise[i]).max(3.25) + area
            })
            .collect();
        let splan = crate::surfacemap::plan_ex(biome, params.surface, diff, &lay.features, &jumps, &hws, SAMPLE_SPACING, &mut rng, Some((start_s, finish_s)));
        if splan.main != style.road_surface {
            style.road = crate::surfacemap::road_color(biome, splan.main);
            style.road_edge = [style.road[0] * 0.85, style.road[1] * 0.85, style.road[2] * 0.85];
            style.road_surface = splan.main;
        }
        let surface_map = splan.map;
        let mut bank: Vec<f32> = (0..n)
            .map(|i| {
                let b = (curv[i] * 24.0).clamp(-0.14, 0.14);
                let cam = lay.camber[i];
                if cam >= 0.0 { b * cam } else { -b * 0.45 }
            })
            .collect();
        smooth_open_f32(&mut bank, 5, 2);
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let p = Vec3::new(pts[i].x, elev[i], pts[i].y);
            let j1 = (i + 1).min(n - 1);
            let j0 = i.saturating_sub(1);
            let pn = Vec3::new(pts[j1].x, elev[j1], pts[j1].y);
            let pp = Vec3::new(pts[j0].x, elev[j0], pts[j0].y);
            let tangent = (pn - pp).normalize();
            let flat_right = tangent.cross(Vec3::Y).normalize();
            let right = (flat_right * bank[i].cos() + Vec3::Y * bank[i].sin()).normalize();
            let up = right.cross(tangent).normalize();
            let (sf, sf_next, sf_blend) = surface_map.mix_at(i as f32 * SAMPLE_SPACING, 0.0).dominant();
            samples.push(TrackSample {
                pos: p,
                tangent,
                right,
                up,
                s: i as f32 * SAMPLE_SPACING,
                half_width: hws[i],
                bank: bank[i],
                curvature: curv[i],
                surface: sf,
                surface_next: sf_next,
                surface_blend: sf_blend,
            });
        }

        // ---- terrain: full detail in a corridor around the road, coarse further out
        let mut min = Vec2::splat(f32::MAX);
        let mut max = Vec2::splat(f32::MIN);
        for p in &pts {
            min = min.min(*p);
            max = max.max(*p);
        }
        let margin = 170.0;
        min -= Vec2::splat(margin);
        max += Vec2::splat(margin);
        let road_dist = crate::corridor::RoadDistanceField::build(&pts, min, max, 10.0, 600.0);
        let cell = terrain_cell(biome);
        let nx = ((max.x - min.x) / cell).ceil() as usize + 1;
        let nz = ((max.y - min.y) / cell).ceil() as usize + 1;
        let mut hf = Heightfield::new(min, cell, nx, nz);
        // Croatian Coast: hills falling to the sea on the outer side of the stage
        let coast = (biome == Biome::Croatia).then(|| crate::coast::CoastField::build(&pts, &elev, false, min, max, min_of(&elev) - sea_below(biome), noise_seed));
        let nat = |x: f32, z: f32| {
            let h = nat(x, z);
            coast.as_ref().map_or(h, |c| c.shape(h, x, z))
        };
        // coarse natural heights every 4 cells (10 m)
        let cs = 4usize;
        let cnx = nx / cs + 2;
        let cnz = nz / cs + 2;
        let coarse: Vec<f32> = (0..cnx * cnz)
            .map(|k| {
                let (cx, cz) = (k % cnx, k / cnx);
                nat(min.x + (cx * cs) as f32 * cell, min.y + (cz * cs) as f32 * cell)
            })
            .collect();
        let road_zone = BLEND + half_w_base + 1.5 + SHOULDER;
        let mut candidates: Vec<(usize, f32)> = Vec::with_capacity(64);
        for iz in 0..nz {
            for ix in 0..nx {
                let x = min.x + ix as f32 * cell;
                let z = min.y + iz as f32 * cell;
                let dist = road_dist.at(x, z);
                let id = hf.idx(ix, iz);
                if dist > STAGE_TERRAIN_CORRIDOR {
                    let (cx, cz) = (ix / cs, iz / cs);
                    let (fx, fz) = ((ix % cs) as f32 / cs as f32, (iz % cs) as f32 / cs as f32);
                    let c = |a: usize, b: usize| coarse[b.min(cnz - 1) * cnx + a.min(cnx - 1)];
                    let h0 = c(cx, cz) + (c(cx + 1, cz) - c(cx, cz)) * fx;
                    let h1 = c(cx, cz + 1) + (c(cx + 1, cz + 1) - c(cx, cz + 1)) * fx;
                    // rice terraces: the coarse far terrain is stepped again (else the 10 m
                    // grid would smooth the terraces into plain slopes)
                    hf.heights[id] = if biome == Biome::RiceTerraces { terrace_steps(h0 + (h1 - h0) * fz) } else { h0 + (h1 - h0) * fz };
                    if biome == Biome::BirchForest {
                        hf.heights[id] += snowdrift(noise_seed, x, z, f32::MAX);
                    }
                    continue;
                }
                let nat_h = nat(x, z);
                let mut h = nat_h;
                let mut drift_d = f32::MAX;
                if dist < road_zone + 12.0 {
                    let q = Vec2::new(x, z);
                    candidates.clear();
                    grid.for_each_near(q, road_zone, |j| {
                        let d = pts[j as usize].distance_squared(q);
                        if d < road_zone * road_zone {
                            candidates.push((j as usize, d));
                        }
                    });
                    if !candidates.is_empty() {
                        candidates.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
                        let mut sections: Vec<usize> = Vec::new();
                        for &(j, _) in candidates.iter() {
                            let near_existing = sections.iter().any(|&k| {
                                let ds = (k as isize - j as isize).unsigned_abs() as f32 * SAMPLE_SPACING;
                                ds < 1.4 * pts[k].distance(pts[j]) + 8.0
                            });
                            if !near_existing {
                                sections.push(j);
                            }
                        }
                        let mut wsum = 1.0;
                        let mut hsum = nat_h;
                        let mut exact = None;
                        let mut beyond = f32::MAX;
                        for &j in &sections {
                            let (lat, along_h, hw) = road_profile_at_open(&samples, j, q);
                            let core = hw + SHOULDER;
                            beyond = beyond.min(lat.abs() - core);
                            let t = smoothstep(core, core + BLEND, lat.abs());
                            if t <= 1e-4 {
                                exact = Some(along_h);
                                break;
                            }
                            let w = ((1.0 - t) / t).powi(2);
                            wsum += w;
                            hsum += w * along_h;
                        }
                        h = exact.unwrap_or(hsum / wsum);
                        if biome == Biome::Taiga && exact.is_none() {
                            h += snowbank(noise_seed, x, z, beyond);
                        }
                        drift_d = if exact.is_some() { 0.0 } else { beyond };
                    }
                }
                if biome == Biome::BirchForest {
                    h += snowdrift(noise_seed, x, z, drift_d);
                }
                hf.heights[id] = h;
            }
        }
        let water_level = if style.has_water {
            Some(min_of(&elev) - sea_below(biome))
        } else {
            None
        };

        // ---- splits at 20 / 40 / 60 / 80 % and the checkpoint indices (start, splits, finish)
        let splits: Vec<f32> = (1..=4).map(|k| start_s + (finish_s - start_s) * k as f32 / 5.0).collect();
        let mut checkpoints = vec![((start_s / SAMPLE_SPACING).round() as usize).min(n - 1)];
        checkpoints.extend(splits.iter().map(|s| ((s / SAMPLE_SPACING).round() as usize).min(n - 1)));
        checkpoints.push(((finish_s / SAMPLE_SPACING).round() as usize).min(n - 1));

        let mut track = Track {
            params: params.clone(),
            biome,
            style,
            samples,
            length,
            terrain: hf,
            props: Vec::new(),
            checkpoints,
            water_level,
            jumps,
            conditions: crate::weather::StageConditions::default(),
            weather_events: Vec::new(),
            closed: false,
            start_s,
            finish_s,
            splits,
            road_dist,
            circuit_edges: Vec::new(),
            features: lay.features,
            surface_map,
            grid,
            prop_grid: SpatialGrid::new(&[Vec2::ZERO], 32.0, 1.0),
        };
        (track.conditions, track.weather_events) = build_conditions(params, biome, &elev, start_s, finish_s, false);
        track.place_props(&mut rng, noise_seed);
        // budget: only what can be seen from the road
        let landmark = |k: PropKind| matches!(k, PropKind::Windmill | PropKind::Lighthouse | PropKind::Mesa | PropKind::Barn | PropKind::Cottage | PropKind::SkiCabin);
        let rd = &track.road_dist;
        let mut props = std::mem::take(&mut track.props);
        props.retain(|p| {
            let d = rd.at(p.pos.x, p.pos.z);
            d < STAGE_PROP_CORRIDOR || (landmark(p.kind) && d < 420.0)
        });
        let pp: Vec<Vec2> = props.iter().map(|p| Vec2::new(p.pos.x, p.pos.z)).collect();
        if !pp.is_empty() {
            track.prop_grid = SpatialGrid::new(&pp, 12.0, 10.0);
        }
        track.props = props;
        Some(track)
    }
}

/// `road_profile_at` without wrap-around (open stages)
fn road_profile_at_open(samples: &[TrackSample], j: usize, q: Vec2) -> (f32, f32, f32) {
    let n = samples.len();
    let mut best = (f32::MAX, 0.0f32, 0.0f32, 0.0f32);
    for (a, b) in [(j.saturating_sub(1), j), (j, (j + 1).min(n - 1))] {
        if a == b {
            continue;
        }
        let sa = &samples[a];
        let sb = &samples[b];
        let a2 = Vec2::new(sa.pos.x, sa.pos.z);
        let b2 = Vec2::new(sb.pos.x, sb.pos.z);
        let ab = b2 - a2;
        let t = ((q - a2).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
        let c = a2 + ab * t;
        let d = c.distance(q);
        if d < best.0 {
            let r = sa.right.lerp(sb.right, t);
            let r2 = Vec2::new(r.x, r.z).normalize_or_zero();
            let lat = (q - c).dot(r2);
            let hw = sa.half_width + (sb.half_width - sa.half_width) * t;
            let lat_c = lat.clamp(-(hw + SHOULDER), hw + SHOULDER);
            let rise = if r.y.abs() > 1e-5 { r.y / Vec2::new(r.x, r.z).length().max(1e-3) } else { 0.0 };
            let base = sa.pos.y + (sb.pos.y - sa.pos.y) * t;
            let crown = -0.012 * lat_c.abs();
            best = (d, lat, base + lat_c * rise + crown, hw);
        }
    }
    (best.1, best.2, best.3)
}

fn yaw_facing(d: Vec3) -> f32 {
    d.x.atan2(d.z)
}

/// Yaw that lays a prop's local +X along direction `d` (XZ)
fn yaw_along(d: Vec3) -> f32 {
    (-d.z).atan2(d.x)
}

struct PropPlacer<'a> {
    t: &'a Track,
    props: Vec<Prop>,
    /// circles (centre, radius) the vegetation scatter must avoid
    keep_out: Vec<(Vec2, f32)>,
}

impl<'a> PropPlacer<'a> {
    fn run(t: &'a Track, rng: &mut Rng, noise_seed: u32) -> Vec<Prop> {
        let mut pp = PropPlacer { t, props: Vec::new(), keep_out: Vec::new() };
        if pp.circuit() {
            pp.circuit_furniture(rng);
            pp.set_pieces(rng);
            pp.scatter(rng, noise_seed);
            pp.province_greenery();
            return pp.props;
        }
        if pp.open() {
            pp.stage_start(rng);
            pp.stage_finish(rng);
            pp.stage_splits(rng);
            pp.marshal_posts(rng);
            pp.villages(rng);
        } else {
            pp.start_area(rng);
        }
        pp.corners(rng);
        pp.warnings();
        pp.water_crossings();
        pp.set_pieces(rng);
        pp.festive(rng);
        pp.fences(noise_seed);
        pp.roadside(rng);
        pp.paddies(rng);
        pp.cotton_fields(rng);
        pp.coast_rails();
        pp.lighthouses(rng);
        pp.sailboats(rng);
        pp.scatter(rng, noise_seed);
        if pp.open() {
            pp.jump_crowds(rng);
        }
        pp.jump_cones();
        pp.province_paddies();
        pp.province_greenery();
        pp.barangay();
        pp.bangkas();
        pp.props
    }

    // The four `province_*` / `barangay` steps dress the two Philippine biomes. They run last
    // and draw from their own generators: everything placed before them stays where it was.

    fn province_rng(&self, salt: u64) -> Rng {
        Rng::new(self.t.params.seed ^ salt)
    }

    /// Anything solid or built within `r` of `p` (roadside grass and flowers don't count)
    fn crowded(&self, p: Vec3, r: f32) -> bool {
        self.props.iter().any(|q| {
            let small = q.radius <= 0.0 && matches!(q.kind, PropKind::Grass | PropKind::Flowers | PropKind::Mushroom | PropKind::Rock | PropKind::Cone);
            let own = match q.kind {
                PropKind::RicePaddy => 3.4,
                PropKind::Tent | PropKind::Camper | PropKind::Picnic | PropKind::MarshalPost | PropKind::TimingHut => 2.5,
                _ => q.radius,
            };
            !small && (q.pos.x - p.x).abs() < r + own && (q.pos.z - p.z).abs() < r + own && Vec2::new(q.pos.x - p.x, q.pos.z - p.z).length() < r + own
        })
    }

    /// `p` is dry, `gap` metres clear of the verge and at least `room` from everything solid
    fn free_spot(&self, p: Vec3, gap: f32, room: f32) -> bool {
        self.t.terrain.contains(p.x, p.z) && self.clearance(p) > gap && !self.under_water(p.y, 0.35) && !self.blocked(p, room * 0.5) && !self.crowded(p, room)
    }

    /// Philippine Province: flooded rice fields on the level ground near the road
    fn province_paddies(&mut self) {
        if self.t.biome != Biome::Philippines {
            return;
        }
        let mut rng = self.province_rng(0x9ADD);
        let t = self.t;
        let seed = t.params.seed as u32;
        let hf = &t.terrain;
        let size = hf.size();
        let (sx, sz) = (7.4, 4.4);
        let mut found: Vec<(Vec3, f32, u8)> = Vec::new();
        for iz in 0..(size.y / sz) as i32 {
            for ix in 0..(size.x / sx) as i32 {
                let (x, z) = (hf.origin.x + (ix as f32 + 0.5) * sx, hf.origin.y + (iz as f32 + 0.5) * sz);
                if t.road_distance(x, z) > 95.0 || province_paddies(seed, x, z) < 0.9 {
                    continue;
                }
                let (y, n) = hf.sample(x, z);
                // the whole field sits on level ground
                let level = [(-3.4f32, -1.9f32), (3.4, -1.9), (-3.4, 1.9), (3.4, 1.9)].iter().all(|(a, b)| (hf.height(x + a, z + b) - y).abs() < 0.28);
                let p = Vec3::new(x, y, z);
                if n.y < 0.99 || !level || !self.free_spot(p, 5.5, 2.6) {
                    continue;
                }
                let ripe = noise::value2(x * 0.012, z * 0.012, seed ^ 0x71FE) > 0.4;
                found.push((p + Vec3::Y * 0.04, if rng.chance(0.5) { 0.0 } else { std::f32::consts::PI }, if ripe { 2 } else { rng.chance(0.45) as u8 }));
            }
        }
        for (p, yaw, variant) in found {
            self.push(PropKind::RicePaddy, p, yaw, 1.0, 0.0, variant);
        }
    }

    /// Coconut palms lining the road, bamboo leaning over it, mango trees, bougainvillea
    fn province_greenery(&mut self) {
        let biome = self.t.biome;
        if !matches!(biome, Biome::Philippines | Biome::RiceTerraces) {
            return;
        }
        let lowland = biome == Biome::Philippines;
        let mut rng = self.province_rng(0xC0C0);
        let seed = self.t.params.seed as u32;
        // circuits: everything stands well behind the barriers
        let back = if self.circuit() { 20.0 } else { 0.0 };
        let n = self.n() as isize;
        let mut i = 12;
        while lowland && i < n - 12 {
            // avenues of palms, in stretches
            if noise::value2(i as f32 * 0.011, 3.3, seed ^ 0xC0C0) < 0.05 {
                i += 5;
                continue;
            }
            for side in [-1.0f32, 1.0] {
                let p = self.beside(i, side * (self.edge(i) + back + rng.range(6.4, 9.0)), rng.range(-2.5, 2.5));
                if rng.chance(0.8) && self.free_spot(p, 6.0 + back, 3.0) {
                    let scale = rng.range(0.95, 1.4);
                    self.push(PropKind::Palm, p, rng.range(0.0, 6.28), scale, 0.45, rng.range_i(0, 6) as u8);
                }
            }
            i += rng.range_i(6, 10) as isize;
        }
        // (kind, mean spacing in samples, distance from the verge, room, radius, scale)
        let mut row = |kind: PropKind, step: i32, near: f32, far: f32, room: f32, radius: f32, (s0, s1): (f32, f32)| {
            let mut i = 10 + rng.range_i(0, step) as isize;
            while i < n - 10 {
                let side = if rng.chance(0.5) { 1.0 } else { -1.0 };
                let p = self.beside(i, side * (self.edge(i) + back + rng.range(near, far)), 0.0);
                let scale = rng.range(s0, s1);
                if self.free_spot(p, near * 0.85 + back, room) {
                    self.push(kind, p, rng.range(0.0, 6.28), scale, radius * scale, rng.range_i(0, 6) as u8);
                }
                i += rng.range_i(step / 2, step * 3 / 2) as isize;
            }
        };
        if lowland {
            row(PropKind::Bamboo, 34, 5.5, 11.0, 2.6, 0.9, (0.8, 1.15));
            row(PropKind::MangoTree, 60, 9.0, 18.0, 4.5, 0.6, (0.85, 1.2));
            row(PropKind::Bougainvillea, 22, 2.4, 7.0, 1.4, 0.0, (0.7, 1.15));
            row(PropKind::Banana, 20, 3.5, 11.0, 1.6, 0.0, (0.9, 1.35));
        } else {
            row(PropKind::Bamboo, 46, 5.5, 12.0, 2.6, 0.9, (0.75, 1.05));
            row(PropKind::Bougainvillea, 50, 2.4, 6.0, 1.4, 0.0, (0.6, 0.95));
        }
    }

    /// Village life round the huts: banderitas over the road, tricycles, parols, a basketball
    /// hoop, bougainvillea at the door, and now and then a waiting shed on the way
    fn barangay(&mut self) {
        let biome = self.t.biome;
        if !matches!(biome, Biome::Philippines | Biome::RiceTerraces) {
            return;
        }
        let lowland = biome == Biome::Philippines;
        let mut rng = self.province_rng(0xBA9A);
        let huts: Vec<Prop> = self.props.iter().filter(|p| p.kind == PropKind::BahayKubo).copied().collect();
        let mut hoops: Vec<Vec3> = Vec::new();
        for h in &huts {
            let q = self.t.query(h.pos, None);
            let i = q.index as isize;
            // `front` = out of the door (local -Z), `right` = along the house front
            let (sn, cs) = h.rot_y.sin_cos();
            let (front, right) = (Vec3::new(-sn, 0.0, -cs), Vec3::new(cs, 0.0, -sn));
            let on_ground = |pp: &Self, d: Vec3| Vec3::new(h.pos.x + d.x, pp.ground(h.pos.x + d.x, h.pos.z + d.z), h.pos.z + d.z);
            for k in [-1.0f32, 1.0] {
                let p = on_ground(self, right * k * rng.range(3.4, 4.4) + front * rng.range(0.5, 2.6));
                if rng.chance(0.75) && self.free_spot(p, 1.5, 0.8) {
                    self.push(PropKind::Bougainvillea, p, rng.range(0.0, 6.28), rng.range(0.7, 1.0), 0.0, rng.range_i(0, 3) as u8);
                }
            }
            if lowland && rng.chance(0.7) {
                let p = on_ground(self, front * 4.2 + right * if rng.chance(0.5) { 2.2 } else { -2.2 });
                if self.free_spot(p, 1.2, 0.7) {
                    self.push(PropKind::Parol, p, h.rot_y, 1.0, 0.0, rng.range_i(0, 4) as u8);
                }
            }
            if lowland && q.dist < 45.0 && rng.chance(0.5) {
                // parked along the road in front of the house
                let p = on_ground(self, front * rng.range(4.8, 6.0) + right * rng.range(-5.0, 5.0));
                if self.free_spot(p, 3.4, 1.6) {
                    let dir = if rng.chance(0.5) { 1.0 } else { -1.0 };
                    self.push(PropKind::Tricycle, p, yaw_facing(-self.fwd(i) * dir), 1.0, 1.0, rng.range_i(0, 5) as u8);
                }
            }
            if lowland && hoops.iter().all(|o| o.distance(h.pos) > 90.0) {
                for k in [-1.0f32, 1.0] {
                    let p = on_ground(self, right * k * 8.5);
                    let court = p + front * 3.5;
                    let court = Vec3::new(court.x, self.ground(court.x, court.z), court.z);
                    if (court.y - p.y).abs() < 0.35 && self.free_spot(p, 7.0, 1.5) && self.free_spot(court, 3.2, 3.2) {
                        self.push(PropKind::BasketHoop, p, h.rot_y, 1.0, 0.25, rng.range_i(0, 3) as u8);
                        self.keep_out.push((Vec2::new(court.x, court.z), 3.5));
                        hoops.push(h.pos);
                        break;
                    }
                }
            }
        }
        if !lowland {
            return;
        }
        let n = self.n() as isize;
        // banderitas wherever the road runs between a few houses, and after the start
        let mut last = -100isize;
        for i in 8..n - 12 {
            let s = self.smp(i);
            let homes = huts.iter().filter(|h| h.pos.distance(s.pos) < 42.0).count();
            let start = !self.open() && matches!(i, 14 | 24 | 34);
            if (homes >= 3 || start) && i - last >= 10 && s.curvature.abs() < 1.0 / 60.0 {
                let half = self.edge(i) + 1.4;
                let r = Self::flat_right(&s);
                // both poles have to find ground near road level
                let foot = |k: f32| self.ground(s.pos.x + r.x * half * k, s.pos.z + r.z * half * k) - s.pos.y;
                let roomy = [-1.0f32, 1.0].iter().all(|&k| foot(k).abs() < 1.6 && !self.crowded(s.pos + r * half * k, 0.8));
                if roomy {
                    let p = Vec3::new(s.pos.x, self.ground(s.pos.x, s.pos.z), s.pos.z);
                    self.push(PropKind::Banderitas, p, yaw_along(-r), half / 5.0, 0.0, rng.range_i(0, 4) as u8);
                    last = i;
                }
            }
        }
        // waiting sheds, a few minutes' walk apart
        let mut i = 90 + rng.range_i(0, 120) as isize;
        while i < n - 40 {
            let side = if rng.chance(0.5) { 1.0 } else { -1.0 };
            let p = self.beside(i, side * (self.edge(i) + 5.6), 0.0);
            if self.smp(i).curvature.abs() < 1.0 / 80.0 && self.free_spot(p, 4.6, 2.8) {
                let to_road = Self::flat_right(&self.smp(i)) * -side;
                self.push(PropKind::WaitingShed, p, yaw_facing(-to_road), 1.0, 2.0, rng.range_i(0, 3) as u8);
                i += 420;
            } else {
                i += 12;
            }
        }
    }

    /// Outrigger boats on the bays and rivers of the Philippine Province
    fn bangkas(&mut self) {
        if self.t.biome != Biome::Philippines {
            return;
        }
        let Some(w) = self.t.water_level else { return };
        let mut rng = self.province_rng(0xB04A);
        let hf = &self.t.terrain;
        let want = ((self.t.length / 160.0) as usize).clamp(6, 40);
        let mut placed: Vec<Vec3> = Vec::new();
        for _ in 0..3000 {
            if placed.len() >= want {
                break;
            }
            let x = hf.origin.x + rng.range(0.04, 0.96) * hf.size().x;
            let z = hf.origin.y + rng.range(0.04, 0.96) * hf.size().y;
            if !(14.0..220.0).contains(&self.t.road_distance(x, z)) {
                continue;
            }
            let p = Vec3::new(x, w, z);
            let afloat = (0..6).all(|k| {
                let a = k as f32 * 1.047;
                self.ground(x + a.cos() * 4.0, z + a.sin() * 4.0) < w - 0.45
            });
            if !afloat || placed.iter().any(|q| q.distance(p) < 16.0) {
                continue;
            }
            self.push(PropKind::Bangka, p, rng.range(0.0, 6.28), rng.range(0.9, 1.15), 0.0, rng.range_i(0, 5) as u8);
            placed.push(p);
        }
    }

    fn n(&self) -> usize {
        self.t.samples.len()
    }

    /// Sample i; wraps on loops, clamps on point-to-point stages.
    fn smp(&self, i: isize) -> TrackSample {
        self.t.samples[self.t.sample_index(i)]
    }

    fn open(&self) -> bool {
        matches!(self.t.params.layout, LayoutKind::PointToPoint { .. })
    }

    fn circuit(&self) -> bool {
        self.t.params.discipline == Discipline::Circuit
    }

    /// Run-off width (road edge -> barrier) on `side` at sample i. Wider on the outside of
    /// fast/tight corners. Hook for the circuit generator's real run-off data.
    fn runoff(&self, i: isize, side: f32) -> f32 {
        if !self.t.circuit_edges.is_empty() {
            // real run-off from the circuit generator (starts at the shoulder edge); barrier
            // sits just beyond it
            let n = self.t.circuit_edges.len() as isize;
            let e = self.t.circuit_edges[i.rem_euclid(n) as usize];
            let ro = if side < 0.0 { e.runoff_left.width } else { e.runoff_right.width };
            return ro + 1.0;
        }
        let c = self.smp(i).curvature;
        let outside = (side > 0.0 && c > 0.0) || (side < 0.0 && c < 0.0);
        if outside {
            6.0 + 10.0 * smoothstep(1.0 / 90.0, 1.0 / 30.0, c.abs())
        } else {
            6.0
        }
    }

    /// Segment prop along the road at sample i (local X along travel), scaled to the chord.
    fn along(&mut self, kind: PropKind, i: isize, lat: f32, variant: u8, seg: f32) -> bool {
        let a = self.beside(i, lat, 0.0);
        let b = self.beside(i + (seg / SAMPLE_SPACING) as isize, lat, 0.0);
        let d = (b - a) * Vec3::new(1.0, 0.0, 1.0);
        let len = d.length();
        if len < 0.5 || self.under_water(a.y, 0.2) {
            return false;
        }
        let mid = (a + b) * 0.5;
        let mid = Vec3::new(mid.x, self.ground(mid.x, mid.z), mid.z);
        if self.clearance(mid) < lat.abs() - self.edge(i) - 1.0 {
            return false;
        }
        // fronts (-Z) must face the road: local X runs with travel on the left, against it on the right
        let dir = if lat < 0.0 { -d / len } else { d / len };
        self.push(kind, mid, yaw_along(dir), len / seg, 0.0, variant);
        true
    }

    fn circuit_furniture(&mut self, rng: &mut Rng) {
        let n = self.n() as isize;
        let calm = |pp: &Self, i: isize| pp.smp(i).curvature.abs() < 1.0 / 200.0;
        let mut back = 0;
        while back < 120 && calm(self, -back) {
            back += 1;
        }
        let mut fwd = 0;
        while fwd < 120 && calm(self, fwd) {
            fwd += 1;
        }
        let (a, b) = (-back.max(20), fwd.max(20));
        let pit = -1.0f32;
        // start/finish gantry with start lights over the grid
        {
            let s = self.smp(0);
            let half = self.edge(0) + 1.5;
            let p = Vec3::new(s.pos.x, self.ground(s.pos.x, s.pos.z), s.pos.z);
            self.push(PropKind::Gantry, p, yaw_along(-Self::flat_right(&s)), half / 5.0, 0.0, 2);
        }
        // pit wall + garages on the pit side, grandstands opposite
        let mut i = a + 2;
        while i < b - 2 {
            if i.abs() > 2 {
                self.along(PropKind::PitWall, i, pit * (self.edge(i) + 1.8), ((i / 2).rem_euclid(3)) as u8, 4.0);
            }
            i += 2;
        }
        let mut i = a + 6;
        let mut k = 0u8;
        while i < b - 6 {
            if self.along(PropKind::PitBuilding, i, pit * (self.edge(i) + 16.0), k, 12.0) {
                let p = self.beside(i + 3, pit * (self.edge(i) + 16.0), 0.0);
                self.keep_out.push((Vec2::new(p.x, p.z), 10.0));
            }
            k = k.wrapping_add(1);
            i += 6;
        }
        let mut i = a / 2;
        let mut k = 0u8;
        while i < b / 2 {
            if self.along(PropKind::Grandstand, i, -pit * (self.edge(i) + 8.0), k % 4, 12.0) {
                let p = self.beside(i + 3, -pit * (self.edge(i) + 10.0), 0.0);
                self.keep_out.push((Vec2::new(p.x, p.z), 9.0));
            }
            k += 1;
            i += 6;
        }
        let on_main = |i: isize| i >= a && i <= b;
        // barriers all the way round: tyre walls on the outside of tight corners, armco elsewhere
        let mut i = 0;
        while i < n {
            for side in [-1.0f32, 1.0] {
                if on_main(i) || on_main(i - n) {
                    continue;
                }
                let c = self.smp(i).curvature;
                let outside = (side > 0.0 && c > 0.0) || (side < 0.0 && c < 0.0);
                let ro = self.runoff(i, side);
                let kind = if outside && c.abs() > 1.0 / 45.0 { PropKind::TyreWall } else { PropKind::Armco };
                self.along(kind, i, side * (self.edge(i) + ro), (i / 2 % 4) as u8, 4.0);
                if outside && c.abs() > 1.0 / 60.0 && i % 6 == 0 {
                    let p = self.beside(i, side * (self.edge(i) + 1.5), 0.0);
                    if self.clearance(p) > 1.0 {
                        self.push(PropKind::MarkerPost, p, 0.0, 1.0, 0.0, 0);
                    }
                }
                // sponsor banners just behind the barrier on calm stretches
                if c.abs() < 1.0 / 150.0 && i % 14 == if side > 0.0 { 0 } else { 7 } {
                    let brand = (rng.range_i(0, 8)) as u8;
                    self.along(PropKind::AdBanner, i, side * (self.edge(i) + ro + 1.0), brand, 6.0);
                }
            }
            i += 2;
        }
        // brake marker boards before corners that follow a long straight
        let mut run = 0;
        for i in 0..n {
            let c = self.smp(i).curvature.abs();
            if c < 1.0 / 110.0 {
                run += 1;
                continue;
            }
            if c > 1.0 / 80.0 && run >= 35 {
                let side = if self.smp(i + 10).curvature > 0.0 { 1.0 } else { -1.0 };
                // boards at 300/200/100 m when the straight allows, else compressed
                let scale = ((run as f32 - 5.0) / 150.0).min(1.0);
                for (k, back) in [(3u8, 150.0f32), (2, 100.0), (1, 50.0)] {
                    let back = (back * scale) as isize;
                    if back > 8 {
                        self.board(PropKind::BrakeBoard, i - back, side, 2.2, k);
                    }
                }
            }
            run = 0;
        }
        // marshal posts every ~250 m behind the barriers
        let mut i = 40isize;
        let mut side = 1.0f32;
        while i < n - 20 {
            let ro = self.runoff(i, side);
            self.beside_facing(PropKind::MarshalPost, i, side * (self.edge(i) + ro + 2.0), 0.0, 0.0, rng.range_i(0, 3) as u8);
            side = -side;
            i += 125;
        }
        // grandstands + crowds at hairpins, behind the run-off
        for i in 30..n - 30 {
            let c = self.smp(i).curvature;
            if c.abs() > 1.0 / 30.0 && (-10..=10).all(|k| self.smp(i + k).curvature.abs() <= c.abs()) {
                let outside = if c > 0.0 { 1.0 } else { -1.0 };
                let ro = self.runoff(i, outside);
                for j in [i - 8, i + 2] {
                    self.along(PropKind::Grandstand, j, outside * (self.edge(j) + ro + 4.0), (j % 4) as u8, 12.0);
                }
                let cnt = rng.range_i(4, 8);
                self.crowd(rng, i + 12, outside, ro + 3.0, cnt, 1.4);
            }
        }
        // a footbridge over a long straight on bigger circuits
        if self.t.length > 2000.0 {
            let mut best = (0isize, 0isize);
            let mut run = 0isize;
            for i in 0..n {
                if self.smp(i).curvature.abs() < 1.0 / 200.0 {
                    run += 1;
                    if run > best.1 && (i - run / 2) > b + 60 && (i - run / 2) < n + a - 60 {
                        best = (i - run / 2, run);
                    }
                } else {
                    run = 0;
                }
            }
            if best.1 > 40 {
                let i = best.0;
                let s = self.smp(i);
                let half = self.edge(i) + 7.0;
                let p = Vec3::new(s.pos.x, self.ground(s.pos.x, s.pos.z), s.pos.z);
                self.push(PropKind::TrackBridge, p, yaw_along(-Self::flat_right(&s)), half / 5.0, 0.0, rng.range_i(0, 4) as u8);
            }
        }
        self.lamp_zones(rng, a, b);
        let s0 = self.smp(0).pos;
        self.keep_out.push((Vec2::new(s0.x, s0.z), 30.0));
    }

    /// Floodlit zones for night racing: the pit straight plus a few slow corners (more on the
    /// long rings). Everything between them stays dark on purpose.
    fn lamp_zones(&mut self, rng: &mut Rng, a: isize, b: isize) {
        let n = self.n() as isize;
        let len = self.t.length;
        let extra = if len < 3500.0 { 1 } else if len < 6500.0 { 2 } else if len < 14000.0 { 3 } else { 6 };
        let mut zones: Vec<(isize, isize, bool)> = vec![(a - 30, b + 30, true)];
        // slow corners first (that is where a lit marshal area makes sense), random tie-breaks
        let mut cands: Vec<(f32, isize, isize)> = self
            .t
            .features
            .iter()
            .filter_map(|f| {
                let pri = match f.kind {
                    FeatureKind::Hairpin => 3.0,
                    FeatureKind::Chicane => 2.4,
                    FeatureKind::Square => 2.0,
                    FeatureKind::Tightening => 1.2,
                    _ => return None,
                };
                let i0 = (f.s0 / SAMPLE_SPACING) as isize;
                let l = (f.len(len) / SAMPLE_SPACING) as isize;
                Some((pri + rng.range(0.0, 1.5), i0 - 55, i0 + l + 30))
            })
            .collect();
        cands.sort_by(|x, y| y.0.total_cmp(&x.0));
        let gap = |p: isize, q: isize| {
            let d = (p - q).rem_euclid(n);
            d.min(n - d) as f32 * SAMPLE_SPACING
        };
        for (_, z0, z1) in cands {
            if zones.len() > extra {
                break;
            }
            let mid = (z0 + z1) / 2;
            if zones.iter().all(|z| gap(mid, (z.0 + z.1) / 2) > 450.0) {
                zones.push((z0, z1, false));
            }
        }
        for (z0, z1, main) in zones {
            let mut i = z0;
            let mut k = 0;
            while i <= z1 {
                // main straight: both sides, staggered; corners: the outside of the bend
                let side = if main {
                    if k % 2 == 0 { 1.0 } else { -1.0 }
                } else {
                    let c = (-10..=10).map(|o| self.smp(i + o).curvature).sum::<f32>();
                    if c.abs() < 1e-4 { 1.0 } else if c > 0.0 { 1.0 } else { -1.0 }
                };
                let ro = if main { 1.2 } else { self.runoff(i, side) + 1.5 };
                let lat = side * (self.edge(i) + ro);
                let p = self.beside(i, lat, 0.0);
                if !self.under_water(p.y, 0.2) && self.clearance(p) > lat.abs() - self.edge(i) - 1.5 {
                    let t = self.smp(i).tangent;
                    let flat = Vec3::new(t.x, 0.0, t.z).normalize_or_zero();
                    // fronts (-Z) face the road (see `along`)
                    let yaw = yaw_along(if side > 0.0 { -flat } else { flat });
                    self.push(PropKind::LampPost, p, yaw, 1.0, 0.0, 0);
                }
                i += if main { 13 } else { 15 };
                k += 1;
            }
        }
    }

    /// Finish line sample on a stage: at `length_m` when the road runs on past it (the run-out
    /// to the stop control), otherwise just before the end of the road.
    fn finish_idx(&self) -> isize {
        let n = self.n() as isize;
        let s = match self.t.params.layout {
            LayoutKind::PointToPoint { length_m } if length_m > 100.0 && length_m < self.t.length - 60.0 => length_m,
            _ => self.t.length - 24.0,
        };
        ((s / SAMPLE_SPACING) as isize).clamp(10, n - 2)
    }

    fn edge(&self, i: isize) -> f32 {
        self.smp(i).half_width + SHOULDER
    }

    fn fwd(&self, i: isize) -> Vec3 {
        let t = self.smp(i).tangent;
        Vec3::new(t.x, 0.0, t.z).normalize()
    }

    /// Board on the `side` of the road at sample i, front facing the approaching driver.
    fn board(&mut self, kind: PropKind, i: isize, side: f32, extra: f32, variant: u8) {
        let p = self.beside(i, side * (self.edge(i) + extra), 0.0);
        if self.clearance(p) < extra - 0.6 || self.under_water(p.y, 0.2) {
            return;
        }
        let s = self.smp(i);
        let face = (-self.fwd(i) - Self::flat_right(&s) * side * 0.3).normalize();
        // board fronts are local -Z
        self.push(kind, p, yaw_facing(-face), 1.0, 0.0, variant);
    }

    /// A small hut/tent-like solid placed beside the road facing it
    fn beside_facing(&mut self, kind: PropKind, i: isize, lat: f32, along: f32, radius: f32, variant: u8) -> bool {
        let p = self.beside(i, lat, along);
        if self.clearance(p) < radius + 1.5 || self.under_water(p.y, 0.4) || self.blocked(p, radius) {
            return false;
        }
        // Croatian Coast: no houses hanging on the cliffs
        let p = if self.t.biome == Biome::Croatia {
            match self.footprint(p, radius * 0.7, 2.2) {
                Some(y) => Vec3::new(p.x, y, p.z),
                None => return false,
            }
        } else {
            p
        };
        let s = self.smp(i);
        let to_road = ((s.pos - p) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero();
        // fronts (local -Z) look at the road
        self.push(kind, p, yaw_facing(-to_road), 1.0, radius, variant);
        self.keep_out.push((Vec2::new(p.x, p.z), radius + 2.0));
        true
    }

    fn gantry(&mut self, i: isize, variant: u8) {
        let s = self.smp(i);
        let half = self.edge(i) + 1.2;
        let p = Vec3::new(s.pos.x, self.ground(s.pos.x, s.pos.z), s.pos.z);
        // local X runs to the driver's left so the gantry's -Z face greets them
        self.push(PropKind::Gantry, p, yaw_along(-Self::flat_right(&s)), half / 5.0, 0.0, variant);
        self.keep_out.push((Vec2::new(p.x, p.z), half + 4.0));
    }

    fn tape_line(&mut self, i0: isize, i1: isize, lat: f32) {
        let mut i = i0;
        while i + 5 <= i1 {
            let a = self.beside(i, lat, 0.0);
            let b = self.beside(i + 5, lat, 0.0);
            let d = (b - a) * Vec3::new(1.0, 0.0, 1.0);
            let len = d.length();
            if len > 1.0 && self.clearance(a) > lat.abs() - self.edge(i) - 0.8 && self.clearance(b) > 0.8 && (a.y - b.y).abs() < 1.5 {
                self.push(PropKind::SafetyTape, a, yaw_along(d / len), len / 10.0, 0.0, 0);
            }
            i += 5;
        }
    }

    fn stage_start(&mut self, rng: &mut Rng) {
        let s0 = self.smp(0);
        self.beside_facing(PropKind::TimingHut, 2, -(self.edge(2) + 4.5), 0.0, 1.8, 0);
        self.keep_out.push((Vec2::new(s0.pos.x, s0.pos.z), 36.0));
        self.gantry(3, 0);
        self.board(PropKind::StageBoard, 0, 1.0, 1.4, 3);
        for (i, side) in [(6isize, 1.0f32), (12, -1.0)] {
            self.beside_facing(PropKind::MarshalPost, i, side * (self.edge(i) + 3.0), 0.0, 0.0, rng.range_i(0, 3) as u8);
        }
        for side in [-1.0f32, 1.0] {
            let e = self.edge(10);
            self.tape_line(6, 36, side * (e + 2.2));
            for k in 0..4 {
                let c = rng.range_i(3, 6);
                self.crowd(rng, 9 + k * 7, side, 4.0, c, 1.3);
            }
            self.bunting_line(rng, 4, 34, side * (e + 7.5));
            let p = self.beside(20, side * (e + rng.range(13.0, 17.0)), 0.0);
            if self.clearance(p) > 11.0 && !self.under_water(p.y, 0.5) {
                let kind = if side > 0.0 { PropKind::Camper } else { PropKind::Tent };
                self.push(kind, p, rng.range(0.0, 6.28), 1.0, if kind == PropKind::Camper { 2.4 } else { 1.6 }, rng.range_i(0, 6) as u8);
            }
        }
    }

    fn stage_finish(&mut self, rng: &mut Rng) {
        let fi = self.finish_idx();
        let n = self.n() as isize;
        // flying-finish warning board ~100 m before, the finish gantry, timing hut + crowd
        self.board(PropKind::StageBoard, fi - 50, 1.0, 1.4, 0);
        self.board(PropKind::StageBoard, fi - 50, -1.0, 1.4, 0);
        self.beside_facing(PropKind::TimingHut, fi + 1, -(self.edge(fi) + 4.5), 0.0, 1.8, 1);
        self.gantry(fi, 1);
        self.beside_facing(PropKind::MarshalPost, fi - 4, self.edge(fi) + 3.0, 0.0, 0.0, 1);
        for side in [-1.0f32, 1.0] {
            let e = self.edge(fi);
            self.tape_line(fi - 30, fi - 3, side * (e + 2.2));
            for k in 0..3 {
                let c = rng.range_i(3, 6);
                self.crowd(rng, fi - 24 + k * 8, side, 4.0, c, 1.3);
            }
            self.bunting_line(rng, fi - 25, fi + 5, side * (e + 7.0));
        }
        // stop control ~150 m after the flying finish (or at the end of the road)
        let si = (fi + 75).min(n - 3);
        if si > fi + 15 {
            self.board(PropKind::StageBoard, si, 1.0, 1.4, 1);
            self.beside_facing(PropKind::TimingHut, si + 2, self.edge(si) + 4.5, 0.0, 1.8, 0);
            self.beside_facing(PropKind::MarshalPost, si - 3, -(self.edge(si) + 3.0), 0.0, 0.0, 2);
            self.board(PropKind::StageBoard, si - 25, -1.0, 1.4, 1);
        }
        let f = self.smp(fi).pos;
        self.keep_out.push((Vec2::new(f.x, f.z), 30.0));
    }

    fn stage_splits(&mut self, rng: &mut Rng) {
        let fi = self.finish_idx();
        let mut k = 0u8;
        let cps = self.t.checkpoints.clone();
        for &c in cps.iter().skip(1) {
            let c = c as isize;
            if c < 100 || c > fi - 100 {
                continue;
            }
            k += 1;
            self.board(PropKind::StageBoard, c, 1.0, 1.4, 2 | (k.min(31) << 3));
            self.beside_facing(PropKind::MarshalPost, c + 2, -(self.edge(c) + 3.0), 0.0, 0.0, rng.range_i(0, 3) as u8);
            let p = self.smp(c).pos;
            self.keep_out.push((Vec2::new(p.x, p.z), 8.0));
        }
    }

    /// Marshal posts every ~450 m along long stages (alternating sides).
    fn marshal_posts(&mut self, rng: &mut Rng) {
        let fi = self.finish_idx();
        let step = 225isize;
        let mut i = 160isize;
        let mut side = 1.0f32;
        while i < fi - 120 {
            let j = i + rng.range_i(-20, 20) as isize;
            if self.smp(j).curvature.abs() < 1.0 / 60.0 {
                let e = self.edge(j);
                self.beside_facing(PropKind::MarshalPost, j, side * (e + 3.2), 0.0, 0.0, rng.range_i(0, 3) as u8);
                if rng.chance(0.5) {
                    let p = self.beside(j, side * (e + rng.range(7.0, 10.0)), rng.range(-3.0, 3.0));
                    if self.clearance(p) > 6.0 && !self.under_water(p.y, 0.4) {
                        self.push(PropKind::Picnic, p, rng.range(0.0, 6.28), 1.0, 0.0, rng.range_i(0, 6) as u8);
                    }
                }
            }
            side = -side;
            i += step;
        }
    }

    /// Small villages the stage runs through, on calm straights away from start/finish.
    fn villages(&mut self, rng: &mut Rng) {
        let fi = self.finish_idx();
        let want = (self.t.length / 2500.0) as usize + 1;
        let mut spots: Vec<isize> = Vec::new();
        for f in &self.t.features {
            if f.kind.is_corner() || f.s1 < f.s0 {
                continue;
            }
            let (a, b) = ((f.s0 / SAMPLE_SPACING) as isize, (f.s1 / SAMPLE_SPACING) as isize);
            if b - a > 70 {
                let c = (a + b) / 2;
                if c > 150 && c < fi - 150 && spots.iter().all(|&x| (x - c).abs() > 400) {
                    spots.push(c);
                }
            }
        }
        if spots.is_empty() {
            // no layout features: use the calmest stretches
            let mut i = 300;
            while i < fi - 300 {
                if (-30..=30).all(|k| self.smp(i + k).curvature.abs() < 1.0 / 90.0) {
                    spots.push(i);
                    i += 500;
                }
                i += 20;
            }
        }
        for &c in spots.iter().take(want) {
            let mut village_tree = false;
            for side in [-1.0f32, 1.0] {
                for k in -3..=3 {
                    if !rng.chance(0.75) {
                        continue;
                    }
                    let j = c + k * 10;
                    let lat = side * (self.edge(j) + rng.range(11.0, 15.0));
                    let tropical = matches!(self.t.biome, Biome::Philippines | Biome::RiceTerraces);
                    let savanna = self.t.biome == Biome::CottonSavanna;
                    let croatia = self.t.biome == Biome::Croatia;
                    let birch = self.t.biome == Biome::BirchForest;
                    let kind = if tropical {
                        PropKind::BahayKubo
                    } else if savanna {
                        PropKind::RoundHut
                    } else if croatia {
                        PropKind::StoneHouse
                    } else if birch {
                        PropKind::SkiCabin
                    } else if rng.chance(0.85) {
                        PropKind::Cottage
                    } else {
                        PropKind::Barn
                    };
                    // Philippine villages: huts and the odd sari-sari store; savanna villages:
                    // round huts and granaries
                    let variant = if self.t.biome == Biome::RiceTerraces {
                        2
                    } else if tropical {
                        rng.chance(0.3) as u8
                    } else if savanna {
                        rng.chance(0.3) as u8
                    } else if croatia {
                        // stone houses, the village chapel by the road
                        if k == 0 && side > 0.0 { 2 } else { rng.chance(0.45) as u8 }
                    } else {
                        rng.range_i(0, 3) as u8
                    };
                    let r = match kind {
                        PropKind::Cottage => 3.6,
                        PropKind::BahayKubo => 3.2,
                        PropKind::RoundHut => 2.8,
                        PropKind::StoneHouse => 3.6,
                        PropKind::SkiCabin => 3.8,
                        _ => 4.6,
                    };
                    if self.beside_facing(kind, j, lat, rng.range(-2.0, 2.0), r, variant) {
                        if tropical {
                            // palms and banana plants instead of a garden fence; a jeepney at the store
                            let q = self.beside(j, side * (self.edge(j) + 7.5), rng.range(-6.0, 6.0));
                            if self.clearance(q) > 5.0 {
                                self.push(PropKind::Palm, q, rng.range(0.0, 6.28), rng.range(0.9, 1.3), 0.45, 0);
                            }
                            let q = self.beside(j, side * (self.edge(j) + 6.0), rng.range(-4.0, 4.0));
                            self.push(PropKind::Banana, q, rng.range(0.0, 6.28), rng.range(0.7, 1.0), 0.0, 0);
                            if variant == 1 {
                                let q = self.beside(j + 3, side * (self.edge(j) + 5.0), 0.0);
                                if self.clearance(q) > 3.5 {
                                    self.push(PropKind::Jeepney, q, yaw_facing(self.fwd(j)), 1.0, 1.6, rng.range_i(0, 4) as u8);
                                }
                            }
                            continue;
                        }
                        if savanna {
                            // shade trees in the yard, a zebu resting by the hut
                            let q = self.beside(j, side * (self.edge(j) + 8.0), rng.range(-6.0, 6.0));
                            if self.clearance(q) > 5.5 {
                                self.push(PropKind::Acacia, q, rng.range(0.0, 6.28), rng.range(0.8, 1.1), 0.3, 0);
                            }
                            if rng.chance(0.4) {
                                let q = self.beside(j, side * (self.edge(j) + 5.5), rng.range(-5.0, 5.0));
                                self.push(PropKind::Zebu, q, rng.range(0.0, 6.28), rng.range(0.9, 1.05), 0.0, rng.range_i(0, 3) as u8);
                            }
                            continue;
                        }
                        if birch {
                            // a lantern by the gate; one yard in the village has its tree up
                            let q = self.beside(j, side * (self.edge(j) + 2.2), rng.range(-3.0, 3.0));
                            if rng.chance(0.5) && self.clearance(q) > 1.5 {
                                self.push(PropKind::Lantern, q, yaw_facing(-self.flat_toward_road(j, q)), 1.0, 0.0, 0);
                            }
                            if !village_tree && rng.chance(0.6) {
                                let q = self.beside(j, side * (self.edge(j) + 7.0), rng.range(4.0, 6.0) * if rng.chance(0.5) { 1.0 } else { -1.0 });
                                if self.clearance(q) > 5.0 && !self.blocked(q, 1.0) {
                                    self.push(PropKind::ChristmasTree, q, yaw_facing(-self.flat_toward_road(j, q)), rng.range(0.85, 1.05), 0.6, xmas_variant(rng, 0.6));
                                    village_tree = true;
                                }
                            }
                            continue;
                        }
                        if croatia {
                            // a cypress by the gate, an olive tree, a dry stone garden wall
                            let q = self.beside(j, side * (self.edge(j) + 6.5), rng.range(3.5, 5.5) * if rng.chance(0.5) { 1.0 } else { -1.0 });
                            if self.clearance(q) > 5.0 {
                                self.push(PropKind::Cypress, q, rng.range(0.0, 6.28), rng.range(0.8, 1.1), 0.35, 0);
                            }
                            let q = self.beside(j, side * (self.edge(j) + 17.0), rng.range(-6.0, 6.0));
                            if self.clearance(q) > 12.0 && !self.under_water(q.y, 0.4) {
                                self.push(PropKind::Olive, q, rng.range(0.0, 6.28), rng.range(0.8, 1.1), 0.4, rng.range_i(0, 3) as u8);
                            }
                            self.along(PropKind::StoneWall, j - 2, side * (self.edge(j) + 5.5), 0, 4.0);
                            continue;
                        }
                        // garden fence + flowers in front
                        let fp = self.beside(j, side * (self.edge(j) + 5.5), 0.0);
                        if self.clearance(fp) > 4.0 {
                            self.push(PropKind::Fence, fp, yaw_along(self.fwd(j)), 1.0, 0.0, 1);
                        }
                        let q = self.beside(j, side * (self.edge(j) + 7.0), rng.range(-3.0, 3.0));
                        self.push(PropKind::Flowers, q, rng.range(0.0, 6.28), 1.0, 0.0, 0);
                    }
                }
                let cnt = rng.range_i(2, 5);
                let at = c + rng.range_i(-15, 15) as isize;
                self.crowd(rng, at, side, 3.5, cnt, 1.5);
                if self.t.biome == Biome::Poland {
                    // a wayside shrine at the village edge, storks nesting on a pole
                    let (kind, k) = if side > 0.0 { (PropKind::Shrine, -40) } else { (PropKind::StorkNest, 40) };
                    let q = self.beside(c + k, side * (self.edge(c + k) + 4.5), 0.0);
                    if self.clearance(q) > 2.5 && !self.under_water(q.y, 0.3) {
                        let s = self.smp(c + k);
                        let face = yaw_facing(-((s.pos - q) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero());
                        self.push(kind, q, face, 1.0, 0.4, rng.range_i(0, 3) as u8);
                    }
                }
            }
            // bunting strung across the road at both ends of the village
            for j in [c - 35, c + 35] {
                let e = self.edge(j) + 1.5;
                let a = self.beside(j, -e, 0.0);
                let b = self.beside(j, e, 0.0);
                let d = (b - a) * Vec3::new(1.0, 0.0, 1.0);
                if (a.y - b.y).abs() < 1.0 && self.clearance(a) > 1.0 && self.clearance(b) > 1.0 {
                    self.push(PropKind::Bunting, a, yaw_along(d.normalize()), d.length() / 10.0, 0.0, rng.range_i(0, 6) as u8);
                }
            }
            let p = self.smp(c).pos;
            self.keep_out.push((Vec2::new(p.x, p.z), 45.0));
        }
    }

    /// Warning signs ~70 m before hairpins, nasty corners, jumps (both layouts).
    fn warnings(&mut self) {
        let n = self.n() as isize;
        let mut hazards: Vec<(isize, u8)> = Vec::new();
        for f in &self.t.features {
            let a = (f.s0 / SAMPLE_SPACING) as isize;
            let b = if f.s1 >= f.s0 { (f.s1 / SAMPLE_SPACING) as isize } else { a + 20 };
            let mid = (a + b) / 2;
            let left = self.smp(mid).curvature > 0.0;
            match f.kind {
                crate::layout::FeatureKind::Hairpin => hazards.push((a, if left { 0 } else { 1 })),
                crate::layout::FeatureKind::Tightening | crate::layout::FeatureKind::Chicane | crate::layout::FeatureKind::Square => hazards.push((a, 4)),
                _ => {}
            }
        }
        if self.t.features.is_empty() {
            for i in 0..n {
                let c = self.smp(i).curvature;
                if c.abs() > 1.0 / 22.0 && (-8..=8).all(|k| self.smp(i + k).curvature.abs() <= c.abs()) {
                    hazards.push((i - 10, if c > 0.0 { 0 } else { 1 }));
                }
            }
        }
        for &j in &self.t.jumps.clone() {
            hazards.push((j as isize, 2));
        }
        hazards.sort();
        let mut last = -1000isize;
        for (a, v) in hazards {
            let i = a - 35;
            if (!self.open() && (i < 40 || i > n - 40)) || (self.open() && (i < 25 || i > self.finish_idx() - 10)) || i - last < 30 {
                continue;
            }
            self.board(PropKind::WarningSign, i, 1.0, 1.6, v);
            last = i;
        }
    }

    /// Bridge parapets where the road crosses water; ford warnings where it runs through it.
    fn water_crossings(&mut self) {
        let Some(w) = self.t.water_level else { return };
        let n = self.n() as isize;
        let (lo, hi) = if self.open() { (0, n - 1) } else { (0, n) };
        let mut in_ford = false;
        let mut i = lo;
        while i < hi {
            let s = self.smp(i);
            let e = self.edge(i);
            let road_y = s.pos.y;
            let wet_l = self.beside(i, -(e + 8.0), 0.0).y < w - 0.3;
            let wet_r = self.beside(i, e + 8.0, 0.0).y < w - 0.3;
            if road_y < w + 0.6 {
                if !in_ford {
                    self.board(PropKind::WarningSign, i - 30, 1.0, 1.6, 3);
                }
                in_ford = true;
            } else {
                in_ford = false;
                if wet_l && wet_r && i % 2 == 0 {
                    for side in [-1.0f32, 1.0] {
                        let p = self.beside(i, side * (e + 0.4), 0.0);
                        self.push(PropKind::BridgeRail, Vec3::new(p.x, road_y, p.z), yaw_along(self.fwd(i)), 1.0, 0.0, 0);
                    }
                }
            }
            i += 1;
        }
    }


    fn flat_right(s: &TrackSample) -> Vec3 {
        Vec3::new(s.right.x, 0.0, s.right.z).normalize()
    }

    /// Unit XZ direction from `p` toward the centre line at sample i
    fn flat_toward_road(&self, i: isize, p: Vec3) -> Vec3 {
        ((self.smp(i).pos - p) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero()
    }

    /// Distance from p to the road edge (shoulder included) of the nearest track section.
    fn clearance(&self, p: Vec3) -> f32 {
        let q = self.t.query(p, None);
        q.dist - self.t.samples[q.index].half_width - SHOULDER
    }

    fn ground(&self, x: f32, z: f32) -> f32 {
        self.t.terrain.height(x, z)
    }

    fn under_water(&self, y: f32, margin: f32) -> bool {
        self.t.water_level.map_or(false, |w| y < w + margin)
    }

    fn blocked(&self, p: Vec3, r: f32) -> bool {
        let q = Vec2::new(p.x, p.z);
        self.keep_out.iter().any(|(c, cr)| c.distance(q) < cr + r)
    }

    fn push(&mut self, kind: PropKind, p: Vec3, rot_y: f32, scale: f32, radius: f32, variant: u8) {
        self.props.push(Prop { kind, pos: p, rot_y, scale, radius, variant });
    }

    /// Ground point at lateral offset `lat` (signed, right positive) from sample i
    fn beside(&self, i: isize, lat: f32, along: f32) -> Vec3 {
        let s = self.smp(i);
        let p = s.pos + Self::flat_right(&s) * lat + Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize() * along;
        Vec3::new(p.x, self.ground(p.x, p.z), p.z)
    }

    /// Small crowd facing the road around sample i on `side` at lateral distance `lat`.
    fn crowd(&mut self, rng: &mut Rng, i: isize, side: f32, lat: f32, count: i32, spread: f32) {
        let s = self.smp(i);
        for k in 0..count {
            let along = (k as f32 - count as f32 * 0.5) * spread + rng.range(-0.4, 0.4);
            let p = self.beside(i, side * (s.half_width + SHOULDER + lat + rng.range(0.0, 1.6)), along);
            if self.clearance(p) < lat - 0.5 || self.under_water(p.y, 0.3) {
                continue;
            }
            let to_track = (s.pos - p) * Vec3::new(1.0, 0.0, 1.0);
            let rot = yaw_facing(-to_track.normalize_or_zero()) + rng.range(-0.3, 0.3);
            self.push(PropKind::Spectator, p, rot, rng.range(0.92, 1.08), 0.3, rng.range_i(0, 6) as u8);
        }
    }

    fn bunting_line(&mut self, rng: &mut Rng, i0: isize, i1: isize, lat: f32) {
        // poles every ~5 samples (10 m) following the track
        let mut i = i0;
        while i + 5 <= i1 {
            let a = self.beside(i, lat, 0.0);
            let b = self.beside(i + 5, lat, 0.0);
            let d = (b - a) * Vec3::new(1.0, 0.0, 1.0);
            let len = d.length();
            if self.clearance(a) > lat.abs() - self.smp(i).half_width - SHOULDER - 1.0 && self.clearance(b) > 1.0 && (a.y - b.y).abs() < 1.5 {
                self.push(PropKind::Bunting, a, yaw_along(d / len), len / 10.0, 0.0, rng.range_i(0, 6) as u8);
            }
            i += 5;
        }
    }

    fn start_area(&mut self, rng: &mut Rng) {
        // stages: the start line is not at sample 0
        let o = self.t.start_index() as isize;
        let s0 = self.smp(o);
        self.keep_out.push((Vec2::new(s0.pos.x, s0.pos.z), 42.0));
        for side in [-1.0f32, 1.0] {
            let edge = s0.half_width + SHOULDER;
            // hay bale barrier both sides of the grid
            for k in 0..14 {
                let i = o - 26 + k * 3;
                let p = self.beside(i, side * (self.smp(i).half_width + SHOULDER + 2.2), 0.0);
                let t = self.smp(i).tangent;
                if self.clearance(p) > 1.2 {
                    self.push(PropKind::HayBale, p, yaw_along(Vec3::new(t.x, 0.0, t.z).normalize()), 1.0, 0.8, (k % 2) as u8);
                }
            }
            // crowds along the straight
            for k in 0..6 {
                let i = o - 22 + k * 7;
                let c = rng.range_i(3, 6);
                self.crowd(rng, i, side, 4.2, c, 1.3);
            }
            self.bunting_line(rng, o - 25, o + 20, side * (edge + 7.5));
            // flag poles
            for k in 0..4 {
                let i = o - 20 + k * 12;
                let p = self.beside(i, side * (edge + 9.5), 0.0);
                if self.clearance(p) > 8.0 {
                    self.push(PropKind::FlagPole, p, yaw_along(Self::flat_right(&self.smp(i)) * side), 1.0, 0.0, rng.range_i(0, 6) as u8);
                }
            }
            // campers, tents and picnics behind the crowd
            for k in 0..3 {
                let i = o - 18 + k * 14;
                let p = self.beside(i, side * (edge + rng.range(14.0, 18.0)), rng.range(-3.0, 3.0));
                if self.clearance(p) < 12.0 || self.under_water(p.y, 0.5) {
                    continue;
                }
                let kind = [PropKind::Camper, PropKind::Tent, PropKind::Picnic][(k + (side > 0.0) as isize) as usize % 3];
                let face = yaw_facing((s0.pos - p).normalize_or_zero()) + rng.range(-0.4, 0.4);
                let r = match kind {
                    PropKind::Camper => 2.4,
                    PropKind::Tent => 1.6,
                    _ => 0.0,
                };
                self.push(kind, p, face, 1.0, r, rng.range_i(0, 6) as u8);
            }
        }
    }

    /// Corners: chevron boards on the outside of sharp bends, arrow signs before them,
    /// and spectator clusters (with hay barriers, bunting and camps) at the tightest ones.
    fn corners(&mut self, rng: &mut Rng) {
        let n = self.n() as isize;
        // corner apexes = local curvature maxima
        let mut apexes: Vec<(isize, f32)> = Vec::new();
        for i in 0..n {
            let c = self.smp(i).curvature.abs();
            if c < 1.0 / 60.0 {
                continue;
            }
            let is_max = (-6..=6).all(|k| self.smp(i + k).curvature.abs() <= c);
            if is_max && apexes.iter().all(|&(j, _)| (i - j).abs().min(n - (i - j).abs()) > 20) {
                apexes.push((i, c));
            }
        }
        let mut spectator_spots = 0;
        for &(i, c) in &apexes {
            if i < 30 || i > n - 30 {
                continue;
            }
            let s = self.smp(i);
            let outside = if s.curvature > 0.0 { 1.0 } else { -1.0 };
            let variant = if s.curvature > 0.0 { 1 } else { 0 };
            if c > 1.0 / 52.0 {
                // chevrons around the apex, facing the approaching driver
                let span = if c > 1.0 / 25.0 { 3 } else if c > 1.0 / 38.0 { 2 } else { 1 };
                for k in -span..=span {
                    let j = i + k * 3;
                    let sj = self.smp(j);
                    let p = self.beside(j, outside * (sj.half_width + SHOULDER + 1.3), 0.0);
                    if self.clearance(p) < 0.9 || self.under_water(p.y, 0.2) {
                        continue;
                    }
                    let t = Vec3::new(sj.tangent.x, 0.0, sj.tangent.z).normalize();
                    let face = (-t - Self::flat_right(&sj) * outside * 0.35).normalize();
                    // board front is local -Z
                    self.push(PropKind::Chevron, p, yaw_facing(-face), 1.3, 0.0, variant);
                }
                // wooden arrow before the bend
                let j = i - 20;
                let sj = self.smp(j);
                let p = self.beside(j, outside * (sj.half_width + SHOULDER + 1.6), 0.0);
                if self.clearance(p) > 1.0 && !self.under_water(p.y, 0.2) {
                    let t = Vec3::new(sj.tangent.x, 0.0, sj.tangent.z).normalize();
                    self.push(PropKind::ArrowSign, p, yaw_facing(t), 1.0, 0.0, variant);
                }
            }
            if self.open() && c > 1.0 / 30.0 {
                // stages: safety tape behind the chevrons on the outside of tight bends
                let e = self.edge(i);
                self.tape_line(i - 12, i + 12, outside * (e + 3.2));
            }
            if matches!(self.t.biome, Biome::Forest | Biome::Taiga | Biome::BirchForest) && c > 1.0 / 42.0 {
                // banners on the outside of the bend, like a real event
                let e = self.edge(i);
                {
                    for k in [-6isize, 0, 6] {
                        let j = i + k;
                        let sj = self.smp(j);
                        let p = self.beside(j, outside * (e + 4.4), 0.0);
                        if self.clearance(p) > 3.6 && !self.under_water(p.y, 0.3) {
                            let t = Vec3::new(sj.tangent.x, 0.0, sj.tangent.z).normalize();
                            // front (-Z) faces the road
                            let yaw = yaw_along(t) + if outside < 0.0 { std::f32::consts::PI } else { 0.0 };
                            self.push(PropKind::AdBanner, p, yaw, 1.0, 0.0, rng.range_i(0, 8) as u8);
                        }
                    }
                }
            }
            let max_spots = if self.open() { (self.t.length / 450.0) as usize + 3 } else { 7 };
            if c > 1.0 / 48.0 && spectator_spots < max_spots {
                spectator_spots += 1;
                let j = i + 6;
                let sj = self.smp(j);
                let edge = sj.half_width + SHOULDER;
                let cnt = rng.range_i(4, 9);
                self.crowd(rng, j, outside, 5.0, cnt, 1.4);
                if matches!(self.t.biome, Biome::Taiga | Biome::BirchForest) {
                    // fans up on the snowbank around a campfire: the bank is the barrier
                    let p = self.beside(j, outside * (edge + 7.5), rng.range(-2.0, 2.0));
                    if self.clearance(p) > 5.0 && !self.under_water(p.y, 0.3) {
                        self.push(PropKind::Campfire, p, yaw_facing((sj.pos - p).normalize_or_zero()), 1.0, 0.7, rng.range_i(0, 4) as u8);
                    }
                }
                for k in 0..if matches!(self.t.biome, Biome::Taiga | Biome::BirchForest) { 0 } else { 3 } {
                    let p = self.beside(j, outside * (edge + 2.2), (k as f32 - 1.0) * 2.4);
                    if self.clearance(p) > 1.4 {
                        let t = Vec3::new(sj.tangent.x, 0.0, sj.tangent.z).normalize();
                        self.push(PropKind::HayBale, p, yaw_along(t), 1.0, 0.8, (k % 2) as u8);
                    }
                }
                let a = self.beside(j - 4, outside * (edge + 9.0), 0.0);
                self.keep_out.push((Vec2::new(a.x, a.z), 10.0));
                self.bunting_line(rng, j - 5, j + 5, outside * (edge + 9.0));
                if rng.chance(0.7) {
                    let p = self.beside(j, outside * (edge + rng.range(13.0, 16.0)), rng.range(-4.0, 4.0));
                    if self.clearance(p) > 11.0 && !self.under_water(p.y, 0.5) {
                        let kind = if rng.chance(0.5) { PropKind::Tent } else { PropKind::Camper };
                        let face = yaw_facing((sj.pos - p).normalize_or_zero());
                        self.push(kind, p, face + rng.range(-0.5, 0.5), 1.0, if kind == PropKind::Camper { 2.4 } else { 1.6 }, rng.range_i(0, 6) as u8);
                        let q = p + Vec3::new(rng.range(-4.0, 4.0), 0.0, rng.range(-4.0, 4.0));
                        let q = Vec3::new(q.x, self.ground(q.x, q.z), q.z);
                        if self.clearance(q) > 9.0 {
                            self.push(PropKind::Picnic, q, rng.range(0.0, 6.28), 1.0, 0.0, rng.range_i(0, 6) as u8);
                        }
                    }
                }
            }
        }
    }

    /// Is the ground around p flat enough for a building of half-size r? Returns base height.
    fn footprint(&self, p: Vec3, r: f32, max_drop: f32) -> Option<f32> {
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for (dx, dz) in [(0.0, 0.0), (-r, -r), (r, -r), (r, r), (-r, r), (0.0, r), (0.0, -r), (r, 0.0), (-r, 0.0)] {
            let h = self.ground(p.x + dx, p.z + dz);
            lo = lo.min(h);
            hi = hi.max(h);
        }
        if hi - lo > max_drop {
            None
        } else {
            Some(lo + (hi - lo) * 0.25)
        }
    }

    /// Scatter a few things around a centre (offsets random within ring r0..r1)
    fn around(&mut self, rng: &mut Rng, c: Vec3, kind: PropKind, count: i32, r0: f32, r1: f32, radius: f32, scale: (f32, f32), min_clear: f32) {
        for _ in 0..count {
            let a = rng.range(0.0, std::f32::consts::TAU);
            let d = rng.range(r0, r1);
            let x = c.x + a.cos() * d;
            let z = c.z + a.sin() * d;
            let p = Vec3::new(x, self.ground(x, z), z);
            if self.clearance(p) < min_clear || self.under_water(p.y, 0.4) {
                continue;
            }
            self.push(kind, p, rng.range(0.0, 6.28), rng.range(scale.0, scale.1), radius, rng.range_i(0, 6) as u8);
        }
    }

    fn set_pieces(&mut self, rng: &mut Rng) {
        let n = self.n() as i32;
        let biome = self.t.biome;
        let target = ((self.t.length / 260.0).round() as usize + 2).min(if self.open() { 18 } else { 99 });
        let mut placed: Vec<Vec3> = Vec::new();
        let start = self.t.samples[0].pos;
        let mut kit = rng.range_i(0, 4) as usize;
        for _attempt in 0..400 {
            if placed.len() >= target {
                break;
            }
            let i = rng.range_i(0, n) as isize;
            let side = if rng.chance(0.5) { 1.0 } else { -1.0 };
            let s = self.smp(i);
            let mesa = biome == Biome::Desert && kit % 3 == 1;
            let lat = s.half_width + SHOULDER + if mesa { rng.range(60.0, 110.0) } else { rng.range(24.0, 45.0) };
            let p = self.beside(i, side * lat, 0.0);
            let min_clear = if mesa { 45.0 } else { 20.0 };
            if self.clearance(p) < min_clear || placed.iter().any(|q| q.distance(p) < 45.0) || p.distance(start) < 70.0 || self.blocked(p, 6.0) {
                continue;
            }
            let hf = &self.t.terrain;
            let o = hf.origin;
            let size = hf.size();
            if p.x < o.x + 20.0 || p.z < o.y + 20.0 || p.x > o.x + size.x - 20.0 || p.z > o.y + size.y - 20.0 {
                continue;
            }
            let Some(base_y) = self.footprint(p, if mesa { 4.0 } else { 4.5 }, if mesa { 6.0 } else { 2.2 }) else { continue };
            if self.under_water(base_y, 1.2) {
                continue;
            }
            let c = Vec3::new(p.x, base_y, p.z);
            // the building's front (local -Z) looks at the road
            let face = yaw_facing(-((s.pos - c) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero());
            let face = face + rng.range(-0.25, 0.25);
            let v = rng.range_i(0, 3) as u8;
            use PropKind::*;
            match (biome, kit % 3) {
                (Biome::Meadow, 0) => {
                    self.push(Cottage, c, face, 1.0, 3.6, v);
                    self.around(rng, c, Beehive, 2, 7.0, 9.0, 0.5, (1.0, 1.0), 12.0);
                    self.around(rng, c, Sheep, 5, 9.0, 16.0, 0.0, (0.9, 1.1), 12.0);
                    self.around(rng, c, Flowers, 4, 4.5, 7.0, 0.0, (0.8, 1.2), 10.0);
                }
                (Biome::Meadow, 1) => {
                    self.push(Barn, c, face, 1.0, 4.6, v);
                    self.around(rng, c, Cow, 4, 9.0, 16.0, 0.0, (0.9, 1.1), 12.0);
                    self.around(rng, c, HayBale, 3, 6.0, 8.0, 0.8, (1.0, 1.0), 12.0);
                }
                (Biome::Meadow, _) => {
                    self.push(Windmill, c, face, 1.0, 2.4, v);
                    self.around(rng, c, FlowerField, 2, 9.0, 13.0, 0.0, (1.0, 1.0), 12.0);
                    self.around(rng, c, Beehive, 1, 6.0, 8.0, 0.5, (1.0, 1.0), 12.0);
                }
                (Biome::Autumn, 0) => {
                    self.push(Barn, c, face, 1.0, 4.6, v);
                    self.around(rng, c, Pumpkin, 5, 6.0, 12.0, 0.0, (0.9, 1.3), 10.0);
                    self.around(rng, c, Scarecrow, 1, 8.0, 11.0, 0.0, (1.0, 1.0), 12.0);
                    self.around(rng, c, HayWagon, 1, 7.0, 9.0, 1.6, (1.0, 1.0), 14.0);
                }
                (Biome::Autumn, 1) => {
                    self.push(Cottage, c, face, 1.0, 3.6, v);
                    self.around(rng, c, Pumpkin, 4, 5.0, 9.0, 0.0, (0.8, 1.2), 10.0);
                    self.around(rng, c, Deer, 2, 12.0, 18.0, 0.0, (0.9, 1.1), 12.0);
                    self.around(rng, c, HayBale, 2, 6.0, 8.0, 0.8, (1.0, 1.0), 12.0);
                }
                (Biome::Autumn, _) => {
                    self.push(Windmill, c, face, 1.0, 2.4, v);
                    self.around(rng, c, FlowerField, 2, 9.0, 13.0, 0.0, (1.0, 1.0), 12.0);
                    self.around(rng, c, Scarecrow, 1, 8.0, 11.0, 0.0, (1.0, 1.0), 12.0);
                }
                (Biome::Snow, 0) | (Biome::Snow, 2) => {
                    self.push(SkiCabin, c, face, 1.0, 3.8, v);
                    self.around(rng, c, Snowman, 2, 5.0, 8.0, 0.5, (0.9, 1.1), 10.0);
                    self.around(rng, c, Deer, 2, 10.0, 16.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Snow, _) => {
                    if let Some(y) = self.footprint(c, 5.0, 1.1) {
                        self.push(FrozenPond, Vec3::new(c.x, y, c.z), rng.range(0.0, 6.28), 1.0, 0.0, v);
                        self.around(rng, c, Snowman, 1, 7.0, 9.0, 0.5, (0.9, 1.1), 10.0);
                    } else {
                        self.around(rng, c, Snowman, 2, 0.0, 4.0, 0.5, (0.9, 1.1), 10.0);
                    }
                    self.around(rng, c, Deer, 3, 8.0, 14.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Desert, 1) => {
                    let sc = rng.range(1.6, 2.6);
                    self.push(Mesa, Vec3::new(c.x, c.y - 0.5, c.z), rng.range(0.0, 6.28), sc, 4.0 * sc, v);
                }
                (Biome::Desert, _) => {
                    self.push(Adobe, c, face, 1.0, 3.4, v);
                    self.around(rng, c, Cactus, 3, 6.0, 10.0, 0.35, (0.8, 1.2), 12.0);
                    self.around(rng, c, Tumbleweed, 2, 5.0, 10.0, 0.0, (0.8, 1.2), 8.0);
                    self.around(rng, c, Cow, 2, 9.0, 14.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Coast, 0) => {
                    self.push(Lighthouse, c, face, 1.0, 2.4, 0);
                    self.around(rng, c, Flowers, 3, 4.0, 7.0, 0.0, (0.8, 1.2), 10.0);
                }
                (Biome::Coast, _) => {
                    self.push(Cottage, c, face, 1.0, 3.6, 2);
                    self.around(rng, c, Sheep, 3, 9.0, 14.0, 0.0, (0.9, 1.1), 12.0);
                    self.around(rng, c, Palm, 2, 6.0, 9.0, 0.45, (0.9, 1.2), 12.0);
                }
                (Biome::Croatia, 0) => {
                    // a stone farmhouse in its olive grove, lavender rows, Pag sheep
                    self.push(StoneHouse, c, face, 1.0, 3.6, (v % 2) as u8);
                    self.around(rng, c, Olive, 5, 7.0, 15.0, 0.4, (0.8, 1.15), 12.0);
                    self.around(rng, c, Lavender, 2, 7.0, 10.0, 0.0, (0.9, 1.1), 10.0);
                    self.around(rng, c, Sheep, 3, 10.0, 16.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Croatia, 1) => {
                    // a little chapel on the hill between cypresses, the village come to watch
                    self.push(StoneHouse, c, face, 1.0, 3.4, 2);
                    self.around(rng, c, Cypress, 3, 5.5, 8.0, 0.35, (0.9, 1.2), 10.0);
                    self.around(rng, c, BlackPine, 1, 10.0, 14.0, 0.4, (0.9, 1.2), 14.0);
                    self.around(rng, c, Olive, 2, 8.0, 12.0, 0.4, (0.8, 1.0), 12.0);
                }
                (Biome::Croatia, _) => {
                    // below the road a villa looking out to sea under its pines; up in the
                    // karst, a lavender farm (the lighthouses stand on the shore: `lighthouses`)
                    if base_y < s.pos.y - 2.0 {
                        self.push(StoneHouse, c, face, 1.0, 3.6, 1);
                        self.around(rng, c, BlackPine, 2, 8.0, 13.0, 0.4, (0.9, 1.2), 12.0);
                        self.around(rng, c, Olive, 2, 7.0, 11.0, 0.4, (0.8, 1.0), 12.0);
                    } else {
                        self.push(StoneHouse, c, face, 1.0, 3.6, 0);
                        self.around(rng, c, Lavender, 4, 6.0, 12.0, 0.0, (0.9, 1.1), 10.0);
                        self.around(rng, c, Cypress, 1, 5.0, 7.0, 0.35, (0.9, 1.1), 10.0);
                    }
                }
                (Biome::Forest, 0) => {
                    // forester's hut with a woodpile
                    self.push(SkiCabin, c, face, 1.0, 3.8, v);
                    self.around(rng, c, LogPile, 2, 6.0, 9.0, 1.2, (0.9, 1.2), 10.0);
                    self.around(rng, c, Deer, 2, 10.0, 16.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Taiga, 0) => {
                    // red log cabin (sauna smoke optional) with firewood and reindeer
                    self.push(SkiCabin, c, face, 1.0, 3.8, v);
                    self.around(rng, c, LogPile, 2, 6.0, 9.0, 1.2, (0.9, 1.2), 10.0);
                    self.around(rng, c, Reindeer, 3, 9.0, 15.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Taiga, 1) => {
                    // frozen forest lake: fans on the ice round a campfire
                    if let Some(y) = self.footprint(c, 5.0, 1.1) {
                        self.push(FrozenPond, Vec3::new(c.x, y, c.z), rng.range(0.0, 6.28), 1.0, 0.0, v);
                        self.around(rng, c, Campfire, 1, 8.0, 10.0, 0.7, (1.0, 1.0), 10.0);
                    } else {
                        self.push(Campfire, c, face, 1.0, 0.7, v);
                    }
                    self.around(rng, c, Reindeer, 4, 10.0, 16.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Taiga, _) => {
                    // logging camp: stacked timber under tall pines
                    self.push(LogPile, c, face, 1.4, 2.4, v);
                    self.around(rng, c, LogPile, 2, 5.0, 9.0, 1.4, (0.8, 1.2), 10.0);
                    self.around(rng, c, Reindeer, 2, 9.0, 15.0, 0.0, (0.9, 1.1), 12.0);
                    self.around(rng, c, SnowPine, 3, 10.0, 16.0, 0.45, (0.8, 1.1), 12.0);
                }
                (Biome::BirchForest, 0) => {
                    // a log cabin with its Christmas tree up in the yard, firewood stacked
                    self.push(SkiCabin, c, face, 1.0, 3.8, v);
                    self.around(rng, c, ChristmasTree, 1, 6.5, 8.5, 0.6, (0.9, 1.1), 14.0);
                    self.around(rng, c, LogPile, 1, 6.0, 9.0, 1.2, (0.9, 1.2), 10.0);
                    self.around(rng, c, Snowman, 1, 6.0, 9.0, 0.5, (0.9, 1.1), 12.0);
                }
                (Biome::BirchForest, 1) => {
                    // woodcutters' clearing: stacked birch logs, the horse sleigh, deer at the edge
                    self.push(LogPile, c, face, 1.3, 2.2, v);
                    self.around(rng, c, LogPile, 1, 5.0, 8.0, 1.3, (0.8, 1.1), 10.0);
                    self.around(rng, c, Sleigh, 1, 5.0, 8.0, 1.0, (1.0, 1.0), 12.0);
                    self.around(rng, c, Deer, 2, 9.0, 15.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::BirchForest, _) => {
                    // a frozen forest pond with a snowman keeping watch
                    if let Some(y) = self.footprint(c, 5.0, 1.1) {
                        self.push(FrozenPond, Vec3::new(c.x, y, c.z), rng.range(0.0, 6.28), 1.0, 0.0, v);
                        self.around(rng, c, Snowman, 1, 7.0, 9.0, 0.5, (0.9, 1.1), 10.0);
                    } else {
                        self.push(Snowman, c, face, 1.0, 0.5, v);
                    }
                    self.around(rng, c, Deer, 2, 9.0, 15.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Poland, 0) => {
                    // Zalipie cottage with flowers painted on its white walls, a shrine at the gate
                    self.push(Cottage, c, face, 1.0, 3.6, v);
                    self.around(rng, c, Shrine, 1, 6.0, 8.0, 0.4, (1.0, 1.0), 12.0);
                    self.around(rng, c, Flowers, 4, 4.5, 7.0, 0.0, (0.8, 1.2), 10.0);
                    self.around(rng, c, Oak, 1, 10.0, 14.0, 0.9, (0.8, 1.0), 14.0);
                }
                (Biome::Poland, 1) => {
                    // farm: barn, storks nesting on the pole, haybales and cows
                    self.push(Barn, c, face, 1.0, 4.6, v);
                    self.around(rng, c, StorkNest, 1, 7.0, 10.0, 0.4, (1.0, 1.0), 12.0);
                    self.around(rng, c, HayBale, 3, 6.0, 9.0, 0.8, (1.0, 1.0), 12.0);
                    self.around(rng, c, Cow, 3, 10.0, 16.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Poland, _) => {
                    // golden wheat with poppies, a wooden windmill and a shrine at the crossroads
                    self.push(Windmill, c, face, 1.0, 2.4, v);
                    self.around(rng, c, WheatField, 3, 9.0, 15.0, 0.0, (1.0, 1.3), 12.0);
                    self.around(rng, c, Shrine, 1, 6.0, 8.0, 0.4, (1.0, 1.0), 12.0);
                }
                (Biome::Philippines, 0) => {
                    // bahay kubo under coconut palms, a carabao grazing, banana plants
                    self.push(BahayKubo, c, face, 1.0, 3.2, 0);
                    self.around(rng, c, Palm, 3, 6.0, 10.0, 0.45, (0.9, 1.3), 12.0);
                    self.around(rng, c, Banana, 3, 4.5, 8.0, 0.3, (0.8, 1.2), 10.0);
                    self.around(rng, c, Carabao, 2, 9.0, 15.0, 0.0, (0.9, 1.1), 12.0);
                }
                (Biome::Philippines, 1) => {
                    // sari-sari store with a jeepney parked in front and banderitas
                    self.push(BahayKubo, c, face, 1.0, 3.2, 1);
                    self.around(rng, c, Jeepney, 1, 6.5, 8.0, 1.6, (1.0, 1.0), 12.0);
                    self.around(rng, c, Palm, 2, 6.0, 10.0, 0.45, (0.9, 1.3), 12.0);
                    self.around(rng, c, Flowers, 3, 4.0, 7.0, 0.0, (0.8, 1.2), 10.0);
                }
                (Biome::Philippines, _) => {
                    // paddies: carabao working the field, a hut, banana plants
                    self.push(BahayKubo, c, face, 0.9, 3.0, 0);
                    self.around(rng, c, Carabao, 3, 8.0, 14.0, 0.0, (0.9, 1.1), 12.0);
                    self.around(rng, c, Banana, 2, 5.0, 8.0, 0.3, (0.8, 1.2), 10.0);
                    self.around(rng, c, Palm, 2, 9.0, 14.0, 0.45, (0.9, 1.3), 12.0);
                }
                (Biome::RiceTerraces, 0) | (Biome::RiceTerraces, 2) => {
                    // an Ifugao hut above the paddies, a carabao, banana plants
                    self.push(BahayKubo, c, face, 1.0, 3.0, 2);
                    self.around(rng, c, Carabao, 2, 7.0, 12.0, 0.0, (0.9, 1.1), 10.0);
                    self.around(rng, c, Banana, 2, 4.5, 7.0, 0.3, (0.8, 1.1), 10.0);
                }
                (Biome::RiceTerraces, _) => {
                    // two huts and a granary together on a terrace
                    self.push(BahayKubo, c, face, 1.0, 3.0, 2);
                    self.around(rng, c, BahayKubo, 1, 7.0, 9.0, 2.8, (0.8, 0.9), 12.0);
                    self.around(rng, c, Carabao, 1, 8.0, 12.0, 0.0, (0.9, 1.1), 10.0);
                }
                (Biome::CottonSavanna, 0) => {
                    // a family compound: round huts, a granary, zebu under an acacia
                    self.push(RoundHut, c, face, 1.1, 3.0, 0);
                    self.around(rng, c, RoundHut, 2, 6.5, 9.0, 2.6, (0.8, 1.0), 12.0);
                    self.around(rng, c, RoundHut, 1, 5.0, 7.0, 1.4, (1.0, 1.0), 12.0);
                    self.around(rng, c, Acacia, 1, 9.0, 13.0, 0.3, (0.9, 1.2), 12.0);
                    self.around(rng, c, Zebu, 2, 9.0, 14.0, 0.0, (0.9, 1.05), 12.0);
                }
                (Biome::CottonSavanna, 1) => {
                    // a giant old baobab, the herd resting in its shade
                    self.push(Baobab, c, face, 1.35, 2.4, v);
                    self.around(rng, c, Zebu, 4, 6.0, 12.0, 0.0, (0.9, 1.05), 12.0);
                    self.around(rng, c, Acacia, 1, 12.0, 16.0, 0.3, (0.8, 1.1), 14.0);
                }
                (Biome::CottonSavanna, _) => {
                    // harvest time: picked cotton heaped by the field, a granary, a baobab
                    self.push(CottonField, c, face, 1.0, 0.0, 2);
                    self.around(rng, c, CottonField, 2, 7.0, 9.0, 0.0, (1.0, 1.0), 10.0);
                    self.around(rng, c, RoundHut, 1, 8.0, 11.0, 1.4, (1.0, 1.0), 12.0);
                    self.around(rng, c, Baobab, 1, 12.0, 16.0, 1.6, (0.9, 1.1), 14.0);
                }
                (Biome::Forest, _) => {
                    // timber yard in a clearing
                    self.push(LogPile, c, face, 1.4, 2.4, v);
                    self.around(rng, c, LogPile, 2, 5.0, 9.0, 1.4, (0.8, 1.2), 10.0);
                    self.around(rng, c, Deer, 3, 9.0, 15.0, 0.0, (0.9, 1.1), 12.0);
                    self.around(rng, c, Spruce, 3, 10.0, 16.0, 0.5, (0.8, 1.1), 12.0);
                }
            }
            self.keep_out.push((Vec2::new(c.x, c.z), if mesa { 14.0 } else { 9.0 }));
            placed.push(c);
            kit += 1;
        }
        // coast: boats bobbing on the water + umbrellas on the beach
        if let Some(w) = self.t.water_level {
            let mut boats = 0;
            let mut umbrellas = 0;
            let hf = &self.t.terrain;
            for _ in 0..1500 {
                if boats >= 6 && umbrellas >= 10 {
                    break;
                }
                let x = hf.origin.x + rng.range(0.1, 0.9) * hf.size().x;
                let z = hf.origin.y + rng.range(0.1, 0.9) * hf.size().y;
                let y = self.ground(x, z);
                let p = Vec3::new(x, y, z);
                if y < w - 1.5 && y > w - 6.0 && boats < 6 && self.clearance(p) > 15.0 {
                    self.push(PropKind::Boat, Vec3::new(x, w, z), rng.range(0.0, 6.28), rng.range(0.9, 1.2), 0.0, rng.range_i(0, 6) as u8);
                    boats += 1;
                } else if matches!(biome, Biome::Coast | Biome::Croatia) && y > w + 0.3 && y < w + 1.4 && umbrellas < 10 && self.clearance(p) > 8.0 {
                    self.push(PropKind::BeachUmbrella, p, rng.range(0.0, 6.28), 1.0, 0.0, rng.range_i(0, 6) as u8);
                    umbrellas += 1;
                }
            }
        }
    }

    /// Croatian Coast: steel guardrails along the verge wherever the hillside drops away
    /// toward the sea, the way the real coast roads are lined
    fn coast_rails(&mut self) {
        if self.t.biome != Biome::Croatia {
            return;
        }
        let n = self.n() as isize;
        let (lo, hi) = if self.open() {
            let f = self.finish_idx();
            (((self.t.start_s / SAMPLE_SPACING) as isize - 20).max(0), (f + 20).min(n - 3))
        } else {
            (0, n)
        };
        let mut i = lo;
        while i < hi {
            let s = self.smp(i);
            for side in [-1.0f32, 1.0] {
                // the ground 2.5 m lower 14 m out from the verge, here or just before / after
                let drop = |k: isize| self.beside(i + k, side * (self.edge(i + k) + 14.0), 0.0).y < self.smp(i + k).pos.y - 2.5;
                if !(drop(0) || drop(-3) && drop(3)) {
                    continue;
                }
                let lat = side * (self.edge(i) + 0.45);
                let p = self.beside(i, lat, 0.0);
                if self.blocked(p, 0.5) || (p.y - s.pos.y).abs() > 0.8 {
                    continue;
                }
                self.along(PropKind::Armco, i, lat, 0, 4.0);
            }
            i += 2;
        }
    }

    /// Croatian Coast: sailboats out on the bay, between the shore and the islands
    /// Croatian Coast: a lighthouse or two on low points of the shore, white towers with the
    /// sea on three sides, seen from the road above
    fn lighthouses(&mut self, rng: &mut Rng) {
        if self.t.biome != Biome::Croatia {
            return;
        }
        let Some(w) = self.t.water_level else { return };
        let hf = &self.t.terrain;
        let (o, size) = (hf.origin, hf.size());
        let want = 1 + ((self.t.length / 2500.0) as usize).min(2);
        let mut placed: Vec<Vec3> = Vec::new();
        for _ in 0..6000 {
            if placed.len() >= want {
                break;
            }
            let x = o.x + rng.range(0.05, 0.95) * size.x;
            let z = o.y + rng.range(0.05, 0.95) * size.y;
            let g = self.ground(x, z);
            if !(w + 0.8..w + 14.0).contains(&g) {
                continue;
            }
            // a point: water close by on at least two sides
            let wet = (0..8).filter(|k| {
                let a = *k as f32 * std::f32::consts::FRAC_PI_4;
                self.ground(x + a.cos() * 24.0, z + a.sin() * 24.0) < w - 0.3
            });
            if wet.count() < 2 {
                continue;
            }
            let d = self.t.road_distance(x, z);
            if !(45.0..280.0).contains(&d) {
                continue;
            }
            let p = Vec3::new(x, g, z);
            if placed.iter().any(|q| q.distance(p) < 500.0) || self.blocked(p, 6.0) {
                continue;
            }
            let Some(base_y) = self.footprint(p, 2.0, 6.0) else { continue };
            let c = Vec3::new(x, base_y, z);
            self.push(PropKind::Lighthouse, c, rng.range(0.0, 6.28), 1.0, 2.4, 0);
            self.around(rng, c, PropKind::Rock, 3, 4.0, 8.0, 0.6, (0.8, 1.4), 10.0);
            placed.push(c);
        }
    }

    fn sailboats(&mut self, rng: &mut Rng) {
        if self.t.biome != Biome::Croatia {
            return;
        }
        let Some(w) = self.t.water_level else { return };
        let hf = &self.t.terrain;
        let want = ((self.t.length / 110.0) as usize).clamp(10, 60);
        let mut placed: Vec<Vec3> = Vec::new();
        for _ in 0..5000 {
            if placed.len() >= want {
                break;
            }
            let x = hf.origin.x + rng.range(0.04, 0.96) * hf.size().x;
            let z = hf.origin.y + rng.range(0.04, 0.96) * hf.size().y;
            if self.ground(x, z) > w - 4.0 {
                continue;
            }
            let d = self.t.road_distance(x, z);
            if !(40.0..360.0).contains(&d) {
                continue;
            }
            let p = Vec3::new(x, w, z);
            if placed.iter().any(|q| q.distance(p) < 40.0) {
                continue;
            }
            self.push(PropKind::Sailboat, p, rng.range(0.0, 6.28), rng.range(0.85, 1.3), 0.0, rng.range_i(0, 6) as u8);
            placed.push(p);
        }
    }

    /// Snowy Birch Forest: now and then a festive touch by the road, never crowded: a
    /// decorated spruce in a little clearing (lanterns either side, sometimes a smaller tree
    /// beside it), a lantern or a pair of them on posts, a red bow tied round a birch at the
    /// verge, a snowman. One "moment" every ~350-550 m at most; the Christmas trees at least
    /// ~350 m apart. Christmas tree variants: bit 0 = presents underneath, bit 1 = the coloured
    /// string of fairy lights (else warm white).
    fn festive(&mut self, rng: &mut Rng) {
        if self.t.biome != Biome::BirchForest {
            return;
        }
        let n = self.n() as isize;
        let (i0, i1) = if self.open() { (self.t.start_index() as isize + 70, self.finish_idx() - 40) } else { (45, n - 45) };
        let mut i = i0 + rng.range_i(0, 90) as isize;
        let mut since_tree = 400.0f32;
        while i < i1 {
            let step = rng.range_i(150, 230) as isize;
            since_tree += step as f32 * SAMPLE_SPACING;
            let side = if rng.chance(0.5) { 1.0 } else { -1.0 };
            let roll = rng.f32();
            // nothing in the middle of a tight bend: decorations want to be seen. A tree looks
            // a little further along the road for a calm stretch.
            let calm = |j: isize| self.smp(j).curvature.abs() < 1.0 / 35.0;
            let tree_at = if since_tree > 330.0 && roll < 0.62 { (0..48).step_by(4).map(|k| i + k).find(|&j| j < i1 && calm(j)) } else { None };
            let e = self.edge(i);
            if let Some(ti) = tree_at {
                let i = ti;
                let e = self.edge(i);
                let p = self.beside(i, side * (e + rng.range(6.5, 9.0)), 0.0);
                if self.clearance(p) > 5.5 && !self.blocked(p, 2.5) {
                    self.push(PropKind::ChristmasTree, p, yaw_facing(-self.flat_toward_road(i, p)), rng.range(0.9, 1.15), 0.6, xmas_variant(rng, 0.55));
                    // a little clearing round it so the birches don't crowd it
                    self.keep_out.push((Vec2::new(p.x, p.z), 4.0));
                    if rng.chance(0.4) {
                        // a smaller tree keeping it company
                        let along = if rng.chance(0.5) { 1.0 } else { -1.0 } * rng.range(3.6, 4.6);
                        let q = self.beside(i, side * (e + rng.range(8.5, 10.5)), along);
                        if self.clearance(q) > 3.5 && !self.blocked(q, 1.5) {
                            self.push(PropKind::ChristmasTree, q, yaw_facing(-self.flat_toward_road(i, q)), rng.range(0.6, 0.75), 0.45, xmas_variant(rng, 0.3));
                            self.keep_out.push((Vec2::new(q.x, q.z), 2.8));
                        }
                    }
                    if rng.chance(0.6) {
                        for k in [-1.0f32, 1.0] {
                            let q = self.beside(i, side * (e + 2.4), k * 3.2);
                            if self.clearance(q) > 1.8 {
                                self.push(PropKind::Lantern, q, yaw_facing(-self.flat_toward_road(i, q)), 1.0, 0.0, 0);
                            }
                        }
                    }
                    since_tree = 0.0;
                }
            } else if roll < 0.8 {
                // a lantern on a post, sometimes a pair across the road like a gateway
                let pair = rng.chance(0.35);
                for sd in [side, -side] {
                    let q = self.beside(i, sd * (e + rng.range(1.8, 2.6)), 0.0);
                    if self.clearance(q) > 1.4 {
                        self.push(PropKind::Lantern, q, yaw_facing(-self.flat_toward_road(i, q)), 1.0, 0.0, 0);
                    }
                    if !pair {
                        break;
                    }
                }
            } else if roll < 0.92 {
                // a birch at the verge with a red bow round its trunk
                let q = self.beside(i, side * (e + rng.range(4.5, 5.5)), 0.0);
                if self.clearance(q) > 4.2 && !self.blocked(q, 1.0) {
                    self.push(PropKind::WinterBirch, q, yaw_facing(-self.flat_toward_road(i, q)), rng.range(0.9, 1.1), 0.3, 3);
                    self.keep_out.push((Vec2::new(q.x, q.z), 1.5));
                }
            } else {
                let q = self.beside(i, side * (e + rng.range(3.0, 4.5)), 0.0);
                if self.clearance(q) > 2.8 && !self.blocked(q, 1.0) {
                    self.push(PropKind::Snowman, q, yaw_facing(-self.flat_toward_road(i, q)) + rng.range(-0.4, 0.4), 1.0, 0.5, rng.range_i(0, 6) as u8);
                }
            }
            i += step;
        }
    }

    /// Fences along calm stretches, a few metres beyond the shoulder.
    fn fences(&mut self, noise_seed: u32) {
        let biome = self.t.biome;
        // no ranch fences in the desert or the deep forest
        if matches!(biome, Biome::Desert | Biome::Forest | Biome::Taiga | Biome::RiceTerraces | Biome::CottonSavanna | Biome::BirchForest) {
            return;
        }
        let n = self.n() as isize;
        let mut i = 30;
        while i < n - 30 {
            let v = noise::value2(i as f32 * 0.012, 7.7, noise_seed ^ 0x5eed);
            let s = self.smp(i);
            if v > 0.25 && s.curvature.abs() < 1.0 / 70.0 {
                let side = if noise::value2(i as f32 * 0.004, 1.3, noise_seed) > 0.0 { 1.0 } else { -1.0 };
                let a = self.beside(i, side * (s.half_width + SHOULDER + 4.0), 0.0);
                let b = self.beside(i + 2, side * (self.smp(i + 2).half_width + SHOULDER + 4.0), 0.0);
                let mid = (a + b) * 0.5;
                let d = (b - a) * Vec3::new(1.0, 0.0, 1.0);
                if self.clearance(mid) > 3.0 && !self.blocked(mid, 1.0) && !self.under_water(mid.y, 0.3) {
                    let y = self.ground(mid.x, mid.z);
                    // Croatia: dry stone walls (suhozid) instead of wooden fences
                    let kind = if biome == Biome::Croatia { PropKind::StoneWall } else { PropKind::Fence };
                    self.push(kind, Vec3::new(mid.x, y, mid.z), yaw_along(d.normalize_or_zero()), d.length() / 4.0, 0.0, (i / 40) as u8);
                }
            }
            i += 2;
        }
    }

    /// Rice terraces: paddies on the flat terrace steps, laid along the contour. They come
    /// first so the trees and grass scatter keeps off them.
    fn paddies(&mut self, rng: &mut Rng) {
        if self.t.biome != Biome::RiceTerraces {
            return;
        }
        let t = self.t;
        let hf = &t.terrain;
        let size = hf.size();
        let spacing = 7.0;
        let (gx, gz) = ((size.x / spacing) as i32, (size.y / spacing) as i32);
        let band = if self.open() { 110.0 } else { 160.0 };
        for iz in 0..gz {
            for ix in 0..gx {
                let x = hf.origin.x + (ix as f32 + rng.range(0.3, 0.7)) * spacing;
                let z = hf.origin.y + (iz as f32 + rng.range(0.3, 0.7)) * spacing;
                if t.road_distance(x, z) > band {
                    continue;
                }
                let (y, n) = hf.sample(x, z);
                if n.y < 0.995 {
                    continue;
                }
                let q = t.query(Vec3::new(x, y, z), None);
                if q.dist < t.samples[q.index].half_width + SHOULDER + 3.0 {
                    continue;
                }
                // the contour: across the slope of the surrounding hillside
                let d = 6.0;
                let gx_ = hf.height(x + d, z) - hf.height(x - d, z);
                let gz_ = hf.height(x, z + d) - hf.height(x, z - d);
                let grad = Vec3::new(gx_, 0.0, gz_);
                let along = if grad.length() > 0.05 { Vec3::new(-grad.z, 0.0, grad.x).normalize() } else { Vec3::X };
                // the whole paddy has to sit on this one flat step
                let ok = [-3.0f32, 3.0].iter().all(|k| {
                    let p = Vec3::new(x, 0.0, z) + along * *k;
                    (hf.height(p.x, p.z) - y).abs() < 0.12
                });
                if !ok || self.blocked(Vec3::new(x, y, z), 3.0) || !rng.chance(0.85) {
                    continue;
                }
                // mostly young green rice; ripe golden patches together, from a slow noise
                let ripe = noise::value2(x * 0.01, z * 0.01, 4242) > 0.35;
                let variant = if ripe { 2 } else if rng.chance(0.4) { 1 } else { 0 };
                self.push(PropKind::RicePaddy, Vec3::new(x, y + 0.04, z), yaw_along(along), rng.range(0.85, 1.05), 0.0, variant);
            }
        }
    }

    /// Cotton Savanna: cotton fields filling the parcels near the road (`cotton_parcel`), laid
    /// in strips along the parcel grid so the rows run on from strip to strip. Like the
    /// paddies they come before the scatter, which keeps off the fields.
    fn cotton_fields(&mut self, rng: &mut Rng) {
        if self.t.biome != Biome::CottonSavanna {
            return;
        }
        let t = self.t;
        let seed = t.params.seed as u32;
        let hf = &t.terrain;
        let size = hf.size();
        let band = if self.open() { 52.0 } else { 70.0 };
        let (du, (cw, ch)) = cotton_grid(seed);
        let dv = Vec2::new(-du.y, du.x);
        // the heightfield's corners in parcel coordinates bound the parcels
        let corners = [hf.origin, hf.origin + Vec2::new(size.x, 0.0), hf.origin + Vec2::new(0.0, size.y), hf.origin + size];
        let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for c in corners {
            let (u, v) = (c.dot(du), c.dot(dv));
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(v);
            v1 = v1.max(v);
        }
        // each parcel holds 5 x 5 strips of 8 x 6 m, with paths round the edge
        let (su, sv) = (8.0, 6.0);
        let yaw = yaw_along(Vec3::new(du.x, 0.0, du.y));
        for iv in (v0 / ch).floor() as i32..=(v1 / ch).ceil() as i32 {
            for iu in (u0 / cw).floor() as i32..=(u1 / cw).ceil() as i32 {
                let centre = du * ((iu as f32 + 0.5) * cw) + dv * ((iv as f32 + 0.5) * ch);
                if cotton_parcel(seed, centre.x, centre.y).is_none() || t.road_distance(centre.x, centre.y) > band + 30.0 {
                    continue;
                }
                // whole fields bloom together (slow noise)
                let green = noise::value2(centre.x * 0.006, centre.y * 0.006, seed ^ 0x9a1) > 0.45;
                for j in 0..5 {
                    for k in 0..5 {
                        let p2 = du * (iu as f32 * cw + (cw - 5.0 * su) * 0.5 + su * (k as f32 + 0.5)) + dv * (iv as f32 * ch + (ch - 5.0 * sv) * 0.5 + sv * (j as f32 + 0.5));
                        let (x, z) = (p2.x, p2.y);
                        if x < hf.origin.x + 4.0 || z < hf.origin.y + 4.0 || x > hf.origin.x + size.x - 4.0 || z > hf.origin.y + size.y - 4.0 {
                            continue;
                        }
                        if t.road_distance(x, z) > band {
                            continue;
                        }
                        let y = hf.height(x, z);
                        let p = Vec3::new(x, y, z);
                        if self.clearance(p) < 4.5 || self.blocked(p, 4.0) {
                            continue;
                        }
                        // fairly flat under the whole strip
                        let flat = [(-3.8f32, -2.6f32), (3.8, -2.6), (-3.8, 2.6), (3.8, 2.6)].iter().all(|(a, b)| {
                            let q = p2 + du * *a + dv * *b;
                            (hf.height(q.x, q.y) - y).abs() < 0.8
                        });
                        if !flat {
                            continue;
                        }
                        // now and then a heap of picked cotton at the end of the rows
                        let variant = if k == 4 && rng.chance(0.12) { 2 } else if green { 1 } else { 0 };
                        self.push(PropKind::CottonField, p, yaw, 1.0, 0.0, variant);
                    }
                }
            }
        }
    }

    /// Little life right beside the road: grass tufts, flowers, mushrooms, tumbleweeds.
    fn roadside(&mut self, rng: &mut Rng) {
        let biome = self.t.biome;
        let n = self.n() as isize;
        let mut i = 0;
        while i < n {
            for side in [-1.0f32, 1.0] {
                if !rng.chance(0.45) {
                    continue;
                }
                let s = self.smp(i);
                let p = self.beside(i, side * (s.half_width + SHOULDER + rng.range(1.2, 7.0)), rng.range(-1.0, 1.0));
                if self.clearance(p) < 1.0 || self.under_water(p.y, 0.3) || self.blocked(p, 0.5) {
                    continue;
                }
                let r = rng.f32();
                let kind = match biome {
                    Biome::Meadow => {
                        if r < 0.5 { PropKind::Grass } else if r < 0.85 { PropKind::Flowers } else { PropKind::Mushroom }
                    }
                    Biome::Autumn => {
                        if r < 0.55 { PropKind::Grass } else if r < 0.75 { PropKind::Mushroom } else if r < 0.88 { PropKind::Pumpkin } else { PropKind::Flowers }
                    }
                    Biome::Snow => {
                        if r < 0.7 { PropKind::Grass } else if r < 0.97 { PropKind::Bush } else { PropKind::Snowman }
                    }
                    Biome::Desert => {
                        if r < 0.6 { PropKind::Grass } else if r < 0.85 { PropKind::Tumbleweed } else { PropKind::Rock }
                    }
                    Biome::Coast => {
                        if r < 0.55 { PropKind::Grass } else { PropKind::Flowers }
                    }
                    Biome::Forest => {
                        if r < 0.6 { PropKind::Grass } else if r < 0.78 { PropKind::Mushroom } else if r < 0.96 { PropKind::Bush } else { PropKind::Rock }
                    }
                    // poppies and cornflowers in the verge, now and then a wayside shrine
                    Biome::Poland => {
                        if r < 0.45 { PropKind::Grass } else if r < 0.92 { PropKind::Flowers } else if r < 0.985 { PropKind::Bush } else { PropKind::Shrine }
                    }
                    Biome::Philippines => {
                        if r < 0.45 { PropKind::Grass } else if r < 0.7 { PropKind::Flowers } else if r < 0.9 { PropKind::Bush } else { PropKind::Banana }
                    }
                    Biome::RiceTerraces => {
                        if r < 0.6 { PropKind::Grass } else if r < 0.8 { PropKind::Flowers } else if r < 0.95 { PropKind::Bush } else { PropKind::Banana }
                    }
                    // dry grass, white karst stones, lavender, sage and broom
                    Biome::Croatia => {
                        if r < 0.4 { PropKind::Grass } else if r < 0.58 { PropKind::Rock } else if r < 0.74 { PropKind::Flowers } else if r < 0.92 { PropKind::Bush } else { PropKind::Lavender }
                    }
                    // dry golden grass, thorny scrub, laterite stones
                    Biome::CottonSavanna => {
                        if r < 0.65 { PropKind::Grass } else if r < 0.8 { PropKind::Bush } else if r < 0.92 { PropKind::Rock } else { PropKind::Flowers }
                    }
                    // dry stalks and seed heads poking out of the drift, buried bushes, spruce
                    // saplings
                    Biome::BirchForest => {
                        if r < 0.5 { PropKind::Grass } else if r < 0.78 { PropKind::Bush } else { PropKind::SnowSpruce }
                    }
                    // dry stalks through the snow, snow-capped juniper, spruce saplings
                    Biome::Taiga => {
                        if r < 0.5 { PropKind::Grass } else if r < 0.8 { PropKind::Bush } else if r < 0.92 { PropKind::SnowSpruce } else { PropKind::Rock }
                    }
                };
                let (scale, radius) = match kind {
                    PropKind::Rock => (rng.range(0.4, 0.7), 0.0),
                    PropKind::Snowman => (1.0, 0.0),
                    PropKind::Bush => (rng.range(0.5, 0.8), 0.0),
                    // knee-to-head-high saplings: nothing to crash into
                    PropKind::SnowSpruce => (rng.range(0.12, 0.22), 0.0),
                    PropKind::Shrine => (1.0, 0.0),
                    PropKind::Banana => (rng.range(0.6, 0.9), 0.0),
                    PropKind::Lavender => (rng.range(0.35, 0.55), 0.0),
                    _ => (rng.range(0.8, 1.3), 0.0),
                };
                self.push(kind, p, rng.range(0.0, 6.28), scale, radius, rng.range_i(0, 3) as u8);
            }
            i += 3;
        }
    }

    fn scatter(&mut self, rng: &mut Rng, noise_seed: u32) {
        let t = self.t;
        let style = &t.style;
        let biome = t.biome;
        let hf = &t.terrain;
        let size = hf.size();
        let spacing = 6.5;
        let gx = (size.x / spacing) as i32;
        let gz = (size.y / spacing) as i32;
        for iz in 0..gz {
            for ix in 0..gx {
                let x = hf.origin.x + (ix as f32 + rng.range(0.1, 0.9)) * spacing;
                let z = hf.origin.y + (iz as f32 + rng.range(0.1, 0.9)) * spacing;
                // stages: nothing far from the road corridor (cheap distance field check)
                if (!t.closed || t.is_circuit()) && t.road_distance(x, z) > STAGE_PROP_CORRIDOR {
                    continue;
                }
                let forest = noise::fbm(x * 0.012, z * 0.012, 3, noise_seed + 999) * 0.5 + 0.5;
                let mut density = style.tree_density * smoothstep(0.35, 0.75, forest) + 0.04;
                let q = t.query(Vec3::new(x, 0.0, z), None);
                let hw = t.samples[q.index].half_width;
                // thinner far from the road, where only fog sees it; long open stages keep a band
                if self.circuit() {
                    density *= 0.55;
                }
                // taiga / birch wood: the forest goes on as far as the fog lets you see
                let band = if matches!(biome, Biome::Taiga | Biome::BirchForest) { 72.0 } else { 60.0 };
                if self.open() {
                    if q.dist > band {
                        continue;
                    }
                    density *= 0.6 - 0.4 * smoothstep(18.0, band, q.dist);
                } else {
                    density *= 1.0 - 0.72 * smoothstep(50.0, 140.0, q.dist);
                }
                if biome == Biome::Forest {
                    // closed woods: the forest stands right behind the verge
                    density = (density * 1.3 + 0.22).min(0.95);
                }
                if biome == Biome::Croatia {
                    // pines, olives and maquis crowd the karst slopes above and below the road
                    density = (density * 1.4 + 0.16).min(0.8);
                }
                if biome == Biome::Taiga {
                    // endless spruce: dense everywhere, a wall of trees behind the snowbanks
                    density = (density * 1.35 + 0.28).min(0.95);
                }
                if biome == Biome::BirchForest {
                    // a tall birch wood: white trunks standing close together right behind the drift
                    density = (density * 1.4 + 0.32).min(0.96);
                }
                if !rng.chance(density) {
                    continue;
                }
                if q.dist < hw + SHOULDER + if self.circuit() { 20.0 } else { 3.5 } {
                    continue;
                }
                let p = Vec3::new(x, 0.0, z);
                if self.blocked(p, 1.0) {
                    continue;
                }
                let (y, nrm) = hf.sample(x, z);
                if self.under_water(y, 0.4) {
                    continue;
                }
                // rice terraces: the flat steps belong to the paddies
                if biome == Biome::RiceTerraces && nrm.y > 0.99 {
                    continue;
                }
                // cotton savanna: nothing grows in the cotton fields but cotton
                if biome == Biome::CottonSavanna && cotton_parcel(t.params.seed as u32, x, z).is_some() && q.dist < 75.0 {
                    continue;
                }
                let steep = nrm.y < 0.8;
                let r = rng.f32();
                use PropKind::*;
                let kind = if steep {
                    // Croatian Coast: pines and maquis clinging to the limestone cliffs
                    if biome == Biome::Croatia && nrm.y > 0.5 {
                        if r < 0.35 { Rock } else if r < 0.75 { Bush } else { BlackPine }
                    } else {
                        Rock
                    }
                } else {
                    match biome {
                        Biome::Meadow => {
                            if r < 0.08 { Rock } else if r < 0.42 { Tree } else if r < 0.52 { Birch } else if r < 0.58 { Blossom } else if r < 0.66 { Pine } else if r < 0.78 { Bush } else if r < 0.9 { Flowers } else { Grass }
                        }
                        Biome::Autumn => {
                            if r < 0.06 { Rock } else if r < 0.5 { Tree } else if r < 0.62 { Birch } else if r < 0.72 { Pine } else if r < 0.84 { Bush } else if r < 0.9 { Mushroom } else { Grass }
                        }
                        Biome::Snow => {
                            if r < 0.15 { Rock } else if r < 0.82 { Pine } else if r < 0.9 { Birch } else if r < 0.995 { Bush } else { Snowman }
                        }
                        Biome::Desert => {
                            if r < 0.33 { Rock } else if r < 0.63 { Cactus } else if r < 0.73 { Bush } else if r < 0.8 { Palm } else if r < 0.9 { Tumbleweed } else { Grass }
                        }
                        Biome::Coast => {
                            if r < 0.12 { Rock } else if r < 0.42 { Palm } else if r < 0.58 { Tree } else if r < 0.7 { Bush } else if r < 0.82 { Flowers } else { Grass }
                        }
                        Biome::Forest => {
                            if r < 0.04 { Rock } else if r < 0.42 { TallTree } else if r < 0.74 { Spruce } else if r < 0.8 { Birch } else if r < 0.88 { Bush } else if r < 0.92 { Mushroom } else { Grass }
                        }
                        Biome::Poland => {
                            if r < 0.03 { Rock } else if r < 0.2 { Oak } else if r < 0.36 { Tree } else if r < 0.5 { Birch } else if r < 0.58 { Pine } else if r < 0.68 { Bush } else if r < 0.8 { WheatField } else if r < 0.9 { Flowers } else { Grass }
                        }
                        Biome::Philippines => {
                            if r < 0.03 { Rock } else if r < 0.48 { Palm } else if r < 0.62 { Banana } else if r < 0.72 { Tree } else if r < 0.84 { Bush } else if r < 0.9 { Flowers } else { Grass }
                        }
                        Biome::RiceTerraces => {
                            // the terraces themselves: paddies on the flats, a few trees
                            if r < 0.03 { Rock } else if r < 0.12 { Tree } else if r < 0.18 { Palm } else if r < 0.26 { Banana } else if r < 0.36 { Bush } else { Grass }
                        }
                        Biome::Croatia => {
                            // karst garrigue: black pines, olives, a cypress here and there,
                            // maquis scrub and pale limestone everywhere
                            if r < 0.14 { Rock } else if r < 0.42 { BlackPine } else if r < 0.47 { Cypress } else if r < 0.58 { Olive } else if r < 0.76 { Bush } else if r < 0.79 { Lavender } else if r < 0.84 { Flowers } else { Grass }
                        }
                        Biome::CottonSavanna => {
                            // open grassland: lone acacias and baobabs, thorn bushes
                            if r < 0.05 { Rock } else if r < 0.2 { Acacia } else if r < 0.26 { Baobab } else if r < 0.46 { Bush } else if r < 0.5 { Flowers } else { Grass }
                        }
                        Biome::Taiga => {
                            if r < 0.03 { Rock } else if r < 0.6 { SnowSpruce } else if r < 0.82 { SnowPine } else if r < 0.88 { Birch } else if r < 0.96 { Bush } else { Grass }
                        }
                        Biome::BirchForest => {
                            // birches, birches, a young spruce here and there, bushes buried in the drift
                            if r < 0.82 { WinterBirch } else if r < 0.9 { SnowSpruce } else if r < 0.96 { Bush } else { Grass }
                        }
                    }
                };
                // lavender rows only on level ground
                let kind = if kind == Lavender && nrm.y < 0.96 { Bush } else { kind };
                let tall = matches!(kind, Tree | Pine | Palm | Birch | Blossom | TallTree | Spruce | SnowSpruce | SnowPine | Oak | Baobab | Acacia | BlackPine | Cypress | Olive | WinterBirch);
                // forest / taiga: the big trunks stand close to the road (like a real forest
                // stage); in the taiga right behind the snowbank
                let tall_gap = match biome {
                    Biome::Forest => 3.5,
                    Biome::Taiga | Biome::BirchForest => 4.0,
                    _ => 6.0,
                };
                if tall && q.dist < hw + SHOULDER + tall_gap {
                    continue;
                }
                let scale = match kind {
                    Rock => rng.range(0.6, 2.2),
                    Flowers | Bush | Grass | Mushroom | Tumbleweed | Banana => rng.range(0.7, 1.3),
                    WheatField => rng.range(0.9, 1.4),
                    Oak => rng.range(0.75, 1.1),
                    Baobab => rng.range(0.75, 1.15),
                    BlackPine => rng.range(0.75, 1.25),
                    Cypress => rng.range(0.8, 1.3),
                    Olive => rng.range(0.8, 1.2),
                    Lavender => rng.range(0.7, 1.0),
                    Snowman => 1.0,
                    WinterBirch => rng.range(0.8, 1.2),
                    // young spruces growing up under the birches
                    SnowSpruce if biome == Biome::BirchForest => rng.range(0.3, 0.55),
                    _ => rng.range(0.8, 1.45),
                };
                let radius = match kind {
                    Tree | Pine | Palm | Blossom => 0.45 * scale,
                    TallTree => 0.55 * scale,
                    Oak => 0.9 * scale,
                    Baobab => 1.5 * scale,
                    Acacia => 0.3 * scale,
                    BlackPine => 0.4 * scale,
                    Cypress => 0.35 * scale,
                    Olive => 0.4 * scale,
                    Spruce => 0.45 * scale,
                    SnowSpruce => 0.45 * scale,
                    SnowPine => 0.4 * scale,
                    LogPile => 1.2 * scale,
                    Birch => 0.3 * scale,
                    WinterBirch => 0.3 * scale,
                    Cactus => 0.35 * scale,
                    Rock => 0.9 * scale,
                    Snowman => 0.5,
                    _ => 0.0,
                };
                // never anything solid within reach of the road edge
                if radius > 0.0 && q.dist < hw + SHOULDER + radius + 1.5 {
                    continue;
                }
                self.push(kind, Vec3::new(x, y, z), rng.range(0.0, 6.283), scale, radius, rng.range_i(0, 3) as u8);
            }
        }
    }

    fn jump_crowds(&mut self, rng: &mut Rng) {
        for &j in &self.t.jumps.clone() {
            let j = j as isize + 8;
            for side in [-1.0f32, 1.0] {
                let e = self.edge(j);
                let cnt = rng.range_i(3, 6);
                self.crowd(rng, j, side, 5.0, cnt, 1.4);
                self.tape_line(j - 6, j + 6, side * (e + 2.6));
            }
        }
    }

    fn jump_cones(&mut self) {
        let n = self.n() as isize;
        for &j in &self.t.jumps {
            let smp = self.smp(j as isize - 10);
            for side in [-1.0f32, 1.0] {
                let p = smp.pos + smp.right * side * (smp.half_width + 0.6);
                let y = self.ground(p.x, p.z);
                self.props.push(Prop { kind: PropKind::Cone, pos: Vec3::new(p.x, y, p.z), rot_y: 0.0, scale: 1.0, radius: 0.0, variant: 0 });
            }
        }
        let _ = n;
    }
}
