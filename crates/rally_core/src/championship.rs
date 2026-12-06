//! World Championship (rally): a career mode of random seasons.
//!
//! A season is `RALLIES` rallies, each in one biome, each made of 3-5 stages generated from the
//! season seed (length, surface, weather and night drives all vary). You drive every stage
//! alone against the clock with the one car you picked for the season; a field of rival drivers
//! sets times too. Their times are simulated from a reference run of your car on that stage
//! (`campaign_run::reference_run_on`), their pace, the conditions and luck, seeded per stage so
//! they don't depend on how you drive (and quitting the game can't re-roll them).
//!
//! Real stakes:
//! * no restarts: a stage counts the moment it starts (`begin_stage` is saved first), and
//!   leaving it is retiring from the rally;
//! * going off the road costs `RESET_PENALTY` seconds and damage;
//! * damage carries from stage to stage, but the crew patches the car up after every stage
//!   (`STAGE_REPAIR` of it), the mid-rally service fixes more (`SERVICE_REPAIR`), and the
//!   next rally starts with a repaired car. Finish a stage at `DAMAGE_LIMIT` and the car can't
//!   start the next one: you're out of the rally (no points);
//! * points by WRC rules (`POINTS` for the rally's top ten, `POWER_POINTS` for the fastest five
//!   on its last stage, the Power Stage), the title on the last rally, and your result moves
//!   you between tiers (Junior, Pro, Legend) for the next season.
//!
//! Online championships (`Championship::new_online`, run by rally_net's server): up to
//! `MAX_HUMANS` friends drive every stage together, the rest of the ten-car field are the same
//! invented rivals. The season is shorter (`Shape::Online`: 2-4 rallies of 2-3 stages), each
//! person carries their own damage (`damages`), and `finish_stage_online` scores a stage for
//! everyone at once. The first `humans` drivers are people.
//!
//! The whole season is plain data (serde, saved as JSON by the game after every change).
use crate::biome::Biome;
use crate::campaign::{EventKind, StageDef};
use crate::rng::Rng;
use crate::surfacemap::SurfaceMode;
use crate::track::{Discipline, LayoutKind, TrackParams};
use crate::weather::{ConditionsSpec, WeatherPreset};
use serde::{Deserialize, Serialize};

/// Save format version (a save of another version is not loaded)
pub const SAVE_VERSION: u32 = 1;
/// Rallies in a season
pub const RALLIES: usize = 8;
/// Rally points for places 1..10
pub const POINTS: [u32; 10] = [25, 18, 15, 12, 10, 8, 6, 4, 2, 1];
/// Power Stage bonus points for the fastest five on a rally's last stage
pub const POWER_POINTS: [u32; 5] = [5, 4, 3, 2, 1];
/// Seconds added to your stage time each time the car is put back on the road
pub const RESET_PENALTY: f32 = 10.0;
/// Damage each reset adds (rolled, in the sea, lost in the scenery)
pub const RESET_DAMAGE: f32 = 0.08;
/// Damage at which the car can't start another stage
pub const DAMAGE_LIMIT: f32 = 1.0;
/// Share of the damage the mid-rally service repairs
pub const SERVICE_REPAIR: f32 = 0.6;
/// Share of the damage the crew patches up after every other stage
pub const STAGE_REPAIR: f32 = 0.1;
/// Index of the player in `Championship::drivers`
pub const PLAYER: usize = 0;
/// People in an online championship at most (rally_net's MAX_PLAYERS)
pub const MAX_HUMANS: usize = 4;
/// Season lengths offered online (rallies)
pub const ONLINE_RALLIES: [usize; 3] = [2, 3, 4];

/// How a season is laid out
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// The local World Championship: `RALLIES` rallies of 3-5 stages
    World,
    /// With friends online: fewer, shorter rallies (two stages in the first, three after)
    Online { rallies: usize },
}

/// Damage from hitting scenery at `strength` m/s (normal speed into the obstacle)
pub fn impact_damage(strength: f32) -> f32 {
    let s = (strength - 3.0).max(0.0);
    0.0011 * s * s
}

/// Damage from a landing at `speed` m/s downward (big jumps hurt the suspension)
pub fn landing_damage(speed: f32) -> f32 {
    ((speed - 7.0).max(0.0) * 0.02).min(0.25)
}

/// How a damaged car drives: share of its engine torque left (0.7 at the limit)
pub fn power_left(damage: f32) -> f32 {
    1.0 - 0.3 * damage.clamp(0.0, 1.0)
}

/// The field's level. Your season result moves you between tiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Tier {
    #[default]
    Junior,
    Pro,
    Legend,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Junior, Tier::Pro, Tier::Legend];
    pub fn name(self) -> &'static str {
        match self {
            Tier::Junior => "Junior",
            Tier::Pro => "Pro",
            Tier::Legend => "Legend",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Tier::Junior => "Shorter stages, a field you can beat with clean driving.",
            Tier::Pro => "Longer stages, rougher weather, rivals who rarely make mistakes.",
            Tier::Legend => "The best in the world: every second counts, every stage.",
        }
    }
    /// The field's pace: (fastest rival, spread to the slowest) as a share over the reference
    fn pace(self) -> (f32, f32) {
        match self {
            Tier::Junior => (0.04, 0.16),
            Tier::Pro => (0.0, 0.10),
            Tier::Legend => (-0.03, 0.07),
        }
    }
    /// The next season's tier for a final championship place (1-based)
    pub fn next(self, place: usize) -> Tier {
        match (self, place) {
            (Tier::Junior, 1..=2) => Tier::Pro,
            (Tier::Pro, 1) => Tier::Legend,
            (Tier::Legend, p) if p > 6 => Tier::Pro,
            (Tier::Pro, p) if p > 8 => Tier::Junior,
            (t, _) => t,
        }
    }
}

/// Surface family (rivals have a favourite)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ground {
    Gravel,
    Tarmac,
    Snow,
}

impl Ground {
    pub fn name(self) -> &'static str {
        match self {
            Ground::Gravel => "gravel",
            Ground::Tarmac => "tarmac",
            Ground::Snow => "snow",
        }
    }
}

/// The main surface of a stage
pub fn ground_of(p: &TrackParams) -> Ground {
    let biome = p.biome.unwrap_or(Biome::Meadow);
    match p.surface {
        SurfaceMode::Tarmac => Ground::Tarmac,
        SurfaceMode::Snow => Ground::Snow,
        SurfaceMode::Gravel | SurfaceMode::Mixed => Ground::Gravel,
        SurfaceMode::BiomeDefault => {
            if biome.is_snowy() {
                Ground::Snow
            } else if matches!(biome, Biome::Coast | Biome::Poland | Biome::Croatia | Biome::Philippines) {
                Ground::Tarmac
            } else {
                Ground::Gravel
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Driver {
    pub name: String,
    /// Three-letter nation code
    pub nation: String,
    /// 0 = the fastest in the field .. 1 = the slowest (rivals; unused for the player)
    pub skill: f32,
    /// 0 = metronome .. 1 = erratic
    pub consistency: f32,
    /// 0 = careful .. 1 = flat out everywhere (more incidents)
    pub risk: f32,
    pub likes: Ground,
    /// Car paint index (render hint for the standings)
    pub paint: u8,
}

/// The pool rivals are drawn from (invented names)
const RIVALS: [(&str, &str); 22] = [
    ("Aino Lahtinen", "FIN"),
    ("Marek Zielinski", "POL"),
    ("Lucie Moreau", "FRA"),
    ("Tomas Lindqvist", "SWE"),
    ("Ivo Maric", "CRO"),
    ("Rosa Delgado", "ESP"),
    ("Kenji Arakawa", "JPN"),
    ("Ella Brennan", "IRL"),
    ("Jonas Weber", "GER"),
    ("Paolo Ferri", "ITA"),
    ("Mia Santos", "PHI"),
    ("Kofi Mensah", "GHA"),
    ("Sanna Koivu", "FIN"),
    ("Nils Haugen", "NOR"),
    ("Ana Ribeiro", "POR"),
    ("Dan Okafor", "NGR"),
    ("Hana Novak", "CZE"),
    ("Oliver Grant", "GBR"),
    ("Tane Walker", "NZL"),
    ("Lea Hofer", "AUT"),
    ("Mateo Rossi", "ARG"),
    ("Yuki Mori", "JPN"),
];

/// Rivals in a season
pub const FIELD: usize = 9;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rally {
    pub name: String,
    pub biome: Biome,
    /// The stages in order; the last one is the Power Stage
    pub stages: Vec<StageDef>,
    /// Mid-rally service after this stage (index), if any
    pub service_after: Option<usize>,
}

impl Rally {
    pub fn power_stage(&self) -> usize {
        self.stages.len() - 1
    }
    pub fn km(&self) -> f32 {
        self.stages.iter().map(|s| s.distance_km()).sum()
    }
}

/// One stage's result for the whole field
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StageResult {
    /// Time per driver (penalties included); None = didn't set one (retired)
    pub times: Vec<Option<f32>>,
    /// Your penalty seconds (already in your time)
    pub penalty: f32,
    /// Damage you took on this stage
    pub damage: f32,
    /// What happened to the rivals on this stage (driver, note), e.g. a spin or retirement
    pub incidents: Vec<(usize, String)>,
    /// The reference time the field was measured against
    pub reference: f32,
    /// Online: penalty seconds per person (index = driver; the local season uses `penalty`)
    #[serde(default)]
    pub penalties: Vec<f32>,
    /// Online: damage each person took on this stage
    #[serde(default)]
    pub damages: Vec<f32>,
}

impl StageResult {
    /// Driver `i`'s penalty seconds (a person; online seasons keep one per person)
    pub fn penalty_of(&self, i: usize) -> f32 {
        if self.penalties.is_empty() { if i == PLAYER { self.penalty } else { 0.0 } } else { self.penalties.get(i).copied().unwrap_or(0.0) }
    }
    /// Damage driver `i` (a person) took on this stage
    pub fn damage_of(&self, i: usize) -> f32 {
        if self.damages.is_empty() { if i == PLAYER { self.damage } else { 0.0 } } else { self.damages.get(i).copied().unwrap_or(0.0) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RallyResult {
    pub stages: Vec<StageResult>,
    /// Out of the rally per driver (cause)
    pub retired: Vec<Option<String>>,
    /// Points awarded per driver (rally + power stage) once the rally is over
    pub points: Vec<u32>,
    /// Power Stage points per driver
    pub power_points: Vec<u32>,
    pub done: bool,
}

/// Where the season stands
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Next up: stage `stage` of rally `rally`
    Stage { rally: usize, stage: usize },
    /// A stage was started and not finished (the game closed during it)
    InStage { rally: usize, stage: usize },
    /// All rallies driven
    SeasonOver,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Championship {
    pub version: u32,
    pub seed: u64,
    pub season: u32,
    pub tier: Tier,
    pub car: u8,
    pub paint: u8,
    /// Assist level index (the game's ASSISTS table)
    pub assists: u8,
    pub drivers: Vec<Driver>,
    pub rallies: Vec<Rally>,
    pub results: Vec<RallyResult>,
    /// Rally being driven
    pub rally: usize,
    /// Next stage in that rally
    pub stage: usize,
    /// A stage is under way (saved when it starts: no restarts)
    pub in_stage: bool,
    /// Reference time of the stage under way
    pub reference: Option<f32>,
    /// Your car's damage 0..DAMAGE_LIMIT
    pub damage: f32,
    /// The first `humans` drivers are people: 1 in a local season, one per seat online
    #[serde(default = "one_human")]
    pub humans: usize,
    /// Online: each person's damage (index = driver); the local season uses `damage`
    #[serde(default)]
    pub damages: Vec<f32>,
}

fn one_human() -> usize {
    1
}

/// One person's run on an online stage
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HumanRun {
    /// Time with penalties; None = didn't finish (left, disconnected, gave up)
    pub time: Option<f32>,
    pub penalty: f32,
    /// Damage taken on the stage
    pub damage: f32,
}

impl HumanRun {
    pub const DNF: HumanRun = HumanRun { time: None, penalty: 0.0, damage: 0.0 };
}

/// One finished season, for the trophy cabinet
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeasonRecord {
    pub season: u32,
    pub tier: Tier,
    pub car: u8,
    pub place: usize,
    pub points: u32,
    pub wins: u32,
    pub podiums: u32,
    /// Champion's name (you, or who beat you)
    pub champion: String,
}

/// The cabinet: every season you finished (kept across new championships)
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Career {
    pub seasons: Vec<SeasonRecord>,
}

impl Career {
    pub fn titles(&self) -> usize {
        self.seasons.iter().filter(|s| s.place == 1).count()
    }
    pub fn wins(&self) -> u32 {
        self.seasons.iter().map(|s| s.wins).sum()
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    pub fn from_json(text: &str) -> Career {
        serde_json::from_str(text).unwrap_or_default()
    }
}

fn mix_seed(a: u64, b: u64) -> u64 {
    let mut x = a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^ (x >> 29)
}

/// A normal-ish random number (mean 0, sd 1)
fn gauss(rng: &mut Rng) -> f32 {
    let u = rng.f32().max(1e-6);
    let v = rng.f32();
    (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
}

fn rally_name(b: Biome) -> &'static str {
    match b {
        Biome::Meadow => "Meadowlands Rally",
        Biome::Autumn => "Maple Woods Rally",
        Biome::Snow => "Frosty Peaks Rally",
        Biome::Desert => "Canyon Dunes Rally",
        Biome::Coast => "Seaside Cliffs Rally",
        Biome::Forest => "Mountain Forest Rally",
        Biome::Taiga => "Arctic Taiga Rally",
        Biome::Poland => "Rally Poland",
        Biome::Philippines => "Rally Philippines",
        Biome::RiceTerraces => "Terraces Rally",
        Biome::CottonSavanna => "Savanna Safari",
        Biome::Croatia => "Rally Croatia",
        Biome::BirchForest => "Winter Birch Rally",
    }
}

fn stage_names(b: Biome) -> &'static [&'static str] {
    match b {
        Biome::Meadow => &["Buttercup Hill", "Hazel Lane", "Clover Run", "Bramble Bends", "Daisy Down", "Willow Ford", "Honeybee Pass"],
        Biome::Autumn => &["Maple Hollow", "Acorn Ridge", "Amber Wood", "Chestnut Climb", "Rustleaf Lane", "Harvest Bends"],
        Biome::Snow => &["Glacier Pass", "Snowdrift Col", "Icicle Ridge", "Frost Hollow", "Avalanche Bends", "Summit Run"],
        Biome::Desert => &["Red Mesa", "Dust Devil", "Canyon Rim", "Cactus Flats", "Sandstone Arch", "Mirage Run"],
        Biome::Coast => &["Lighthouse Road", "Gull Point", "Cliff Top", "Saltspray Bends", "Harbour Hill", "Tidewater"],
        Biome::Forest => &["Pinewood Climb", "Mossy Ridge", "Fern Gully", "Old Spruce", "Timber Run", "Owl Hollow"],
        Biome::Taiga => &["Aurora Run", "Frozen Lake", "Reindeer Pass", "Birch Hollow", "Polar Night", "Snowbank Alley"],
        Biome::Poland => &["Mazury Lakes", "Stork Lane", "Wheatfield Run", "Oak Avenue", "Orlen Bends", "Chapel Hill"],
        Biome::Philippines => &["Jeepney Run", "Palm Coast", "Barrio Bends", "Carabao Lane", "Mango Ridge", "Fiesta Road"],
        Biome::RiceTerraces => &["Stairway Climb", "Paddy Rim", "Cloud Terraces", "Hut Ridge", "Waterfall Pass", "Mist Valley"],
        Biome::CottonSavanna => &["Baobab Road", "Red Dust", "Cotton Fields", "Zebu Crossing", "Granite Domes", "Harmattan Run"],
        Biome::Croatia => &["Ucka Climb", "Kastav Bends", "Vrbnik Coast", "Platak", "Opatija Riviera", "Senj Gate", "Lighthouse Point"],
        Biome::BirchForest => &["Silver Birches", "Snowdrift Lane", "Lantern Road", "Mistletoe Bends", "Hollyberry Run", "Star of the North", "Sleigh Bell Hill"],
    }
}

/// Weather that suits a biome (fixed-weather stages)
fn weather_for(b: Biome, rng: &mut Rng) -> WeatherPreset {
    use WeatherPreset::*;
    let pool: &[WeatherPreset] = match b {
        Biome::Snow | Biome::Taiga => &[Clear, Overcast, Snowfall, Snowfall, Fog, BlackIce],
        Biome::BirchForest => &[Clear, Overcast, Snowfall, Snowfall, Fog],
        Biome::Desert | Biome::CottonSavanna => &[Clear, Clear, Overcast, Fog],
        Biome::Philippines | Biome::RiceTerraces => &[Clear, Overcast, Drizzle, Rain, Rain, Fog],
        Biome::Croatia => &[Clear, Clear, Overcast, Drizzle],
        _ => &[Clear, Overcast, Drizzle, Rain, Fog],
    };
    *rng.pick(pool)
}

/// Does a stage's weather make it treacherous? (rivals slip up more)
fn rough_conditions(p: &TrackParams) -> f32 {
    use WeatherPreset::*;
    let wx = match p.conditions {
        ConditionsSpec::Storm => 1.0,
        ConditionsSpec::Dynamic => 0.4,
        ConditionsSpec::Fixed(Rain | Snowfall | Fog | BlackIce | Downpour | ThickFog | Storm) => 0.8,
        ConditionsSpec::Fixed(Drizzle) => 0.4,
        _ => 0.0,
    };
    wx + if p.night { 0.5 } else { 0.0 }
}

/// Generate a season's rallies (the local World Championship)
pub fn generate_season(seed: u64, tier: Tier, car: u8) -> Vec<Rally> {
    generate_season_shaped(seed, tier, car, Shape::World)
}

/// Generate a season's rallies laid out as `shape`
pub fn generate_season_shaped(seed: u64, tier: Tier, car: u8, shape: Shape) -> Vec<Rally> {
    let mut rng = Rng::new(mix_seed(seed, 1));
    // eight different biomes, in a shuffled order
    let mut biomes = crate::biome::ALL_BIOMES.to_vec();
    for i in (1..biomes.len()).rev() {
        let j = rng.range_i(0, i as i32 + 1) as usize;
        biomes.swap(i, j);
    }
    let (count, (km_lo, km_hi)) = match shape {
        Shape::World => (
            RALLIES,
            match tier {
                Tier::Junior => (3.0, 5.0),
                Tier::Pro => (4.0, 6.5),
                Tier::Legend => (5.0, 8.0),
            },
        ),
        // online: everyone waits for the slowest friend, so the stages are a bit shorter
        Shape::Online { rallies } => (
            rallies.clamp(1, RALLIES),
            match tier {
                Tier::Junior => (3.0, 4.5),
                Tier::Pro => (3.5, 5.5),
                Tier::Legend => (4.5, 6.5),
            },
        ),
    };
    biomes
        .into_iter()
        .take(count)
        .enumerate()
        .map(|(r0, biome)| {
            // where this rally sits on the eight-rally season's curve (difficulty, length)
            let r = if count == RALLIES { r0 } else { r0 * RALLIES / count };
            // the season builds: short rallies first, the longest ones at the end
            let n = match (shape, tier, r) {
                (Shape::Online { .. }, _, _) => {
                    if r0 == 0 { 2 } else { 3 }
                }
                (_, _, 0..=1) => 3,
                (_, Tier::Junior, _) => 4,
                (_, _, 2..=5) => 4,
                _ => 5,
            };
            let mut names: Vec<&str> = stage_names(biome).to_vec();
            let wet_rally = rng.chance(0.3);
            let stages = (0..n)
                .map(|k| {
                    let power = k == n - 1;
                    let name = names.remove(rng.range_i(0, names.len() as i32) as usize);
                    let km = if power { rng.range(2.5, 4.0) } else { rng.range(km_lo, km_hi) };
                    let difficulty = match tier {
                        Tier::Junior => (r >= 4 && rng.chance(0.4)) as u8,
                        Tier::Pro => 1 + (r >= 3 && rng.chance(0.4)) as u8,
                        Tier::Legend => 2,
                    };
                    let snowy = biome.is_snowy();
                    let surface = match rng.f32() {
                        x if x < 0.72 || snowy => SurfaceMode::BiomeDefault,
                        x if x < 0.86 => SurfaceMode::Mixed,
                        x if x < 0.93 => SurfaceMode::Gravel,
                        _ => SurfaceMode::Tarmac,
                    };
                    let conditions = match rng.f32() {
                        x if x < 0.3 => ConditionsSpec::Dynamic,
                        x if x < (if wet_rally { 0.38 } else { 0.68 }) => ConditionsSpec::Fixed(WeatherPreset::Clear),
                        x if x < 0.97 || tier == Tier::Junior => ConditionsSpec::Fixed(weather_for(biome, &mut rng)),
                        _ => ConditionsSpec::Storm,
                    };
                    let night = !power && rng.chance(match tier {
                        Tier::Junior => 0.08,
                        Tier::Pro => 0.14,
                        Tier::Legend => 0.2,
                    });
                    let seed = mix_seed(seed, (r0 * 16 + k) as u64 + 100) % 1_000_000;
                    StageDef {
                        id: format!("wc-{:x}-r{}-s{}", seed, r0 + 1, k + 1),
                        name: if power { format!("{name} (Power Stage)") } else { name.to_string() },
                        blurb: String::new(),
                        params: TrackParams {
                            seed,
                            biome: Some(biome),
                            length_class: 2,
                            difficulty,
                            surface,
                            layout: LayoutKind::PointToPoint { length_m: km * 1000.0 },
                            conditions,
                            discipline: Discipline::Rally,
                            night,
                            special: None,
                        },
                        cars: vec![car],
                        kind: EventKind::TimeTrial,
                        laps: 1,
                    }
                })
                .collect();
            let service_after = (n >= 4).then_some(n / 2 - 1);
            Rally { name: rally_name(biome).to_string(), biome, stages, service_after }
        })
        .collect()
}

/// Pick the season's `n` rivals
fn pick_rivals(seed: u64, n: usize) -> Vec<Driver> {
    let mut rng = Rng::new(mix_seed(seed, 2));
    let mut pool: Vec<usize> = (0..RIVALS.len()).collect();
    let grounds = [Ground::Gravel, Ground::Tarmac, Ground::Snow];
    (0..n)
        .map(|k| {
            let (name, nation) = RIVALS[pool.remove(rng.range_i(0, pool.len() as i32) as usize)];
            // a clear favourite, then a close pack, then the tail
            let skill = (k as f32 / (n.max(2) - 1) as f32 + rng.range(-0.05, 0.05)).clamp(0.0, 1.0);
            Driver {
                name: name.into(),
                nation: nation.into(),
                skill,
                consistency: rng.range(0.1, 0.9),
                risk: rng.range(0.1, 0.9),
                likes: *rng.pick(&grounds),
                paint: rng.range_i(0, 12) as u8,
            }
        })
        .collect()
}

impl Championship {
    pub fn new(seed: u64, season: u32, tier: Tier, car: u8, paint: u8, assists: u8) -> Championship {
        let mut drivers = vec![Driver { name: "You".into(), nation: String::new(), skill: 0.0, consistency: 0.0, risk: 0.0, likes: Ground::Gravel, paint }];
        drivers.extend(pick_rivals(seed, FIELD));
        let rallies = generate_season(seed, tier, car);
        Championship::assemble(seed, season, tier, car, paint, assists, drivers, rallies, 1)
    }

    /// An online season: `people` (name, paint; at most `MAX_HUMANS`) drive every stage
    /// together in `car`, rivals fill the rest of the ten-car field, `rallies` rallies
    /// (`Shape::Online`)
    pub fn new_online(seed: u64, tier: Tier, car: u8, people: &[(String, u8)], rallies: usize, assists: u8) -> Championship {
        let humans = people.len().clamp(1, MAX_HUMANS);
        let mut drivers: Vec<Driver> = people
            .iter()
            .take(humans)
            .map(|(name, paint)| Driver { name: name.clone(), nation: String::new(), skill: 0.0, consistency: 0.0, risk: 0.0, likes: Ground::Gravel, paint: *paint })
            .collect();
        while drivers.len() < humans {
            drivers.push(Driver { name: format!("Racer {}", drivers.len() + 1), nation: String::new(), skill: 0.0, consistency: 0.0, risk: 0.0, likes: Ground::Gravel, paint: drivers.len() as u8 });
        }
        drivers.extend(pick_rivals(seed, FIELD + 1 - humans));
        let rallies = generate_season_shaped(seed, tier, car, Shape::Online { rallies });
        let paint = people.first().map_or(0, |p| p.1);
        Championship::assemble(seed, 1, tier, car, paint, assists, drivers, rallies, humans)
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(seed: u64, season: u32, tier: Tier, car: u8, paint: u8, assists: u8, drivers: Vec<Driver>, rallies: Vec<Rally>, humans: usize) -> Championship {
        let n = drivers.len();
        let results = rallies.iter().map(|_| RallyResult { retired: vec![None; n], points: vec![0; n], power_points: vec![0; n], ..Default::default() }).collect();
        let damages = if humans > 1 { vec![0.0; humans] } else { Vec::new() };
        Championship { version: SAVE_VERSION, seed, season, tier, car, paint, assists, drivers, rallies, results, rally: 0, stage: 0, in_stage: false, reference: None, damage: 0.0, humans, damages }
    }

    /// Driver `i` is a person (online: a seat), not one of the invented rivals
    pub fn is_human(&self, i: usize) -> bool {
        i < self.humans
    }

    /// A person's damage (driver `i` < `humans`)
    pub fn damage_of(&self, i: usize) -> f32 {
        if self.damages.is_empty() { if i == PLAYER { self.damage } else { 0.0 } } else { self.damages.get(i).copied().unwrap_or(0.0) }
    }

    /// Driver `i` is out of the current rally
    pub fn retired_now(&self, i: usize) -> bool {
        self.results.get(self.rally).is_some_and(|r| r.retired.get(i).is_some_and(|x| x.is_some()))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// A saved season, if it is one this version can continue
    pub fn from_json(text: &str) -> Option<Championship> {
        let c: Championship = serde_json::from_str(text).ok()?;
        (c.version == SAVE_VERSION && c.rallies.len() == c.results.len() && !c.rallies.is_empty()).then_some(c)
    }

    pub fn phase(&self) -> Phase {
        if self.rally >= self.rallies.len() {
            Phase::SeasonOver
        } else if self.in_stage {
            Phase::InStage { rally: self.rally, stage: self.stage }
        } else {
            Phase::Stage { rally: self.rally, stage: self.stage }
        }
    }

    pub fn season_over(&self) -> bool {
        self.rally >= self.rallies.len()
    }

    pub fn current_rally(&self) -> Option<&Rally> {
        self.rallies.get(self.rally)
    }

    pub fn current_stage(&self) -> Option<&StageDef> {
        self.current_rally().and_then(|r| r.stages.get(self.stage))
    }

    pub fn is_power_stage(&self) -> bool {
        self.current_rally().is_some_and(|r| self.stage == r.power_stage())
    }

    /// The mid-rally service comes after the stage just driven
    pub fn service_due(&self, rally: usize, stage_done: usize) -> bool {
        self.rallies.get(rally).and_then(|r| r.service_after) == Some(stage_done)
    }

    /// Share of the damage repaired after stage `stage_done` of `rally`: the service, or the
    /// crew's quick fixes after any other stage
    pub fn repair_after(&self, rally: usize, stage_done: usize) -> f32 {
        if self.service_due(rally, stage_done) {
            SERVICE_REPAIR
        } else {
            STAGE_REPAIR
        }
    }

    pub fn player_retired(&self) -> bool {
        self.results.get(self.rally).is_some_and(|r| r.retired[PLAYER].is_some())
    }

    /// A stage starts (call, then save, before the car moves): from now on it counts
    pub fn begin_stage(&mut self, reference: f32) {
        self.in_stage = true;
        self.reference = Some(reference);
    }

    /// Simulate the rivals' times on stage `k` of rally `r` (deterministic per stage)
    fn rival_times(&self, r: usize, k: usize, reference: f32) -> (Vec<Option<f32>>, Vec<(usize, String)>) {
        let def = &self.rallies[r].stages[k];
        let rough = rough_conditions(&def.params);
        let ground = ground_of(&def.params);
        let (base, spread) = self.tier.pace();
        let mut rng = Rng::new(mix_seed(self.seed, 1000 + (r * 16 + k) as u64));
        let mut incidents = Vec::new();
        let mut times = vec![None; self.drivers.len()];
        for (i, d) in self.drivers.iter().enumerate() {
            // draw for everyone (also the player and retired drivers) so a rival's luck never
            // depends on who else is still running
            let noise = gauss(&mut rng);
            let roll = rng.f32();
            let lost = rng.range(3.0, 22.0);
            let out = rng.f32();
            if i < self.humans || self.results[r].retired[i].is_some() {
                continue;
            }
            let mut pace = base + d.skill * spread;
            if d.likes == ground {
                pace -= 0.012;
            }
            // rough conditions shake up the order a little
            pace += noise * (0.008 + 0.012 * d.consistency) * (1.0 + rough * 0.6);
            let mut t = reference * (1.0 + pace);
            let p_incident = (0.04 + 0.05 * rough) * (0.5 + d.risk);
            if roll < p_incident {
                t += lost;
                let what = match lost {
                    l if l < 8.0 => "a spin",
                    l if l < 15.0 => "a trip into the ditch",
                    _ => "a puncture",
                };
                incidents.push((i, format!("lost {:.0}s with {what}", lost)));
            }
            let p_out = (0.01 + 0.02 * rough) * (0.4 + d.risk);
            if out < p_out {
                incidents.push((i, "retired: went off and couldn't rejoin".into()));
                times[i] = None;
                continue;
            }
            times[i] = Some(t);
        }
        (times, incidents)
    }

    /// The rivals' times on the stage under way, fastest first (they're decided by the seed
    /// and the reference, so the HUD can show who you're racing while you drive)
    pub fn stage_targets(&self, reference: f32) -> Vec<(usize, f32)> {
        if self.season_over() {
            return Vec::new();
        }
        self.stage_targets_at(self.rally, self.stage, reference)
    }

    /// The rivals' times on stage `k` of rally `r` for `reference`, fastest first
    pub fn stage_targets_at(&self, r: usize, k: usize, reference: f32) -> Vec<(usize, f32)> {
        if r >= self.rallies.len() || k >= self.rallies[r].stages.len() {
            return Vec::new();
        }
        let (times, _) = self.rival_times(r, k, reference);
        let mut v: Vec<(usize, f32)> = times.iter().enumerate().filter_map(|(i, t)| t.map(|t| (i, t))).collect();
        v.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        v
    }

    /// Record stage `k` of rally `r`: the people's times (`people[i]` for driver i), the rivals
    /// simulated. Rivals without a time retire from the rally.
    fn record_stage(&mut self, r: usize, k: usize, people: &[Option<f32>], reference: f32) -> &mut StageResult {
        let (mut times, incidents) = self.rival_times(r, k, reference);
        for (i, t) in people.iter().enumerate().take(self.humans) {
            times[i] = *t;
        }
        for (i, t) in times.iter().enumerate() {
            if t.is_none() && i >= self.humans && self.results[r].retired[i].is_none() {
                self.results[r].retired[i] = Some(format!("retired on {}", self.rallies[r].stages[k].name));
            }
        }
        let res = &mut self.results[r];
        while res.stages.len() < k {
            res.stages.push(StageResult::default());
        }
        let sr = StageResult { times, incidents, reference, ..Default::default() };
        if res.stages.len() == k {
            res.stages.push(sr);
        } else {
            res.stages[k] = sr;
        }
        &mut res.stages[k]
    }

    /// The stage under way is over. `time`: your time with penalties (None = you retired from
    /// the rally). Applies damage, service and the rally's end (points).
    pub fn finish_stage(&mut self, time: Option<f32>, penalty: f32, damage_taken: f32) {
        let (r, k) = (self.rally, self.stage);
        if r >= self.rallies.len() {
            return;
        }
        let reference = self.reference.unwrap_or_else(|| time.unwrap_or(180.0));
        self.damage = (self.damage + damage_taken).min(DAMAGE_LIMIT);
        let sr = self.record_stage(r, k, &[time], reference);
        sr.penalty = penalty;
        sr.damage = damage_taken;
        self.in_stage = false;
        self.reference = None;
        let last = k == self.rallies[r].power_stage();
        if time.is_none() {
            self.results[r].retired[PLAYER] = Some(format!("retired on {}", self.rallies[r].stages[k].name));
        } else if self.damage >= DAMAGE_LIMIT && !last {
            self.results[r].retired[PLAYER] = Some("the car was too badly damaged to start the next stage".into());
        }
        if self.results[r].retired[PLAYER].is_none() && !last {
            self.damage *= 1.0 - self.repair_after(r, k);
        }
        if self.results[r].retired[PLAYER].is_some() || last {
            // out (or done): the rest of the rally runs without you
            self.run_rest_of_rally(r, k);
        } else {
            self.stage = k + 1;
        }
    }

    /// Stages after `k` of rally `r` run without the people (all out, or `k` was the last),
    /// then the rally is scored
    fn run_rest_of_rally(&mut self, r: usize, k: usize) {
        let nobody = vec![None; self.humans];
        for kk in k + 1..self.rallies[r].stages.len() {
            let reference = self.estimate_reference(r, kk);
            self.record_stage(r, kk, &nobody, reference);
        }
        self.close_rally(r);
    }

    /// Online: the stage under way is over for everyone. `runs[i]`: person i's run (missing =
    /// didn't finish). People already out of the rally drive along for fun: their runs don't
    /// count. Applies each person's damage, the crew's repairs, retirements and the rally's end.
    pub fn finish_stage_online(&mut self, runs: &[HumanRun]) {
        let (r, k) = (self.rally, self.stage);
        if r >= self.rallies.len() {
            return;
        }
        let reference = self.reference.unwrap_or_else(|| self.estimate_reference(r, k));
        let last = k == self.rallies[r].power_stage();
        if self.damages.len() < self.humans {
            self.damages.resize(self.humans, 0.0);
        }
        let stage_name = self.rallies[r].stages[k].name.clone();
        let mut times = vec![None; self.humans];
        let mut penalties = vec![0.0; self.humans];
        let mut taken = vec![0.0; self.humans];
        for h in 0..self.humans {
            if self.results[r].retired[h].is_some() {
                continue;
            }
            let run = runs.get(h).copied().unwrap_or(HumanRun::DNF);
            let dmg = if run.damage.is_finite() { run.damage.max(0.0) } else { 0.0 };
            self.damages[h] = (self.damages[h] + dmg).min(DAMAGE_LIMIT);
            taken[h] = dmg;
            times[h] = run.time.filter(|t| t.is_finite() && *t > 0.0);
            penalties[h] = if times[h].is_some() { run.penalty.max(0.0) } else { 0.0 };
            if times[h].is_none() {
                self.results[r].retired[h] = Some(format!("retired on {stage_name}"));
            } else if self.damages[h] >= DAMAGE_LIMIT && !last {
                self.results[r].retired[h] = Some("the car was too badly damaged to start the next stage".into());
            }
            if self.results[r].retired[h].is_none() && !last {
                self.damages[h] *= 1.0 - self.repair_after(r, k);
            }
        }
        let sr = self.record_stage(r, k, &times, reference);
        sr.penalties = penalties;
        sr.damages = taken;
        self.in_stage = false;
        self.reference = None;
        let everyone_out = (0..self.humans).all(|h| self.results[r].retired[h].is_some());
        if last || everyone_out {
            self.run_rest_of_rally(r, k);
        } else {
            self.stage = k + 1;
        }
    }

    /// Leaving a stage under way (quit, or the game closed during it): retired from the rally
    pub fn retire(&mut self) {
        if self.in_stage {
            self.finish_stage(None, 0.0, 0.0);
        }
    }

    /// A reference time for a stage you won't drive: from its length and your other stages
    fn estimate_reference(&self, r: usize, k: usize) -> f32 {
        let km = self.rallies[r].stages[k].distance_km().max(0.5);
        let mut per_km = Vec::new();
        for (rr, res) in self.results.iter().enumerate() {
            for (kk, s) in res.stages.iter().enumerate() {
                if s.reference > 0.0 {
                    per_km.push(s.reference / self.rallies[rr].stages[kk].distance_km().max(0.5));
                }
            }
        }
        let pk = if per_km.is_empty() { 42.0 } else { per_km.iter().sum::<f32>() / per_km.len() as f32 };
        pk * km
    }

    /// Total time per driver over the stages run so far (None = retired)
    pub fn rally_totals(&self, r: usize) -> Vec<Option<f32>> {
        let res = &self.results[r];
        (0..self.drivers.len())
            .map(|i| {
                if res.retired[i].is_some() {
                    return None;
                }
                res.stages.iter().map(|s| s.times[i]).sum::<Option<f32>>()
            })
            .collect()
    }

    /// Rally classification so far: (driver, total), fastest first; retired drivers last
    pub fn rally_order(&self, r: usize) -> Vec<(usize, Option<f32>)> {
        let totals = self.rally_totals(r);
        let mut order: Vec<(usize, Option<f32>)> = totals.into_iter().enumerate().collect();
        order.sort_by(|a, b| match (a.1, b.1) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => a.0.cmp(&b.0),
        });
        order
    }

    /// Stage classification: (driver, time), fastest first
    pub fn stage_order(&self, r: usize, k: usize) -> Vec<(usize, f32)> {
        let Some(s) = self.results[r].stages.get(k) else { return Vec::new() };
        let mut v: Vec<(usize, f32)> = s.times.iter().enumerate().filter_map(|(i, t)| t.map(|t| (i, t))).collect();
        v.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        v
    }

    fn close_rally(&mut self, r: usize) {
        let order = self.rally_order(r);
        let n = self.drivers.len();
        let mut points = vec![0u32; n];
        let mut power = vec![0u32; n];
        for (place, (i, t)) in order.iter().enumerate() {
            if t.is_some() && place < POINTS.len() {
                points[*i] += POINTS[place];
            }
        }
        let ps = self.rallies[r].power_stage();
        for (place, (i, _)) in self.stage_order(r, ps).iter().enumerate().take(POWER_POINTS.len()) {
            // the Power Stage counts for those who reach the end of the rally
            if self.results[r].retired[*i].is_none() {
                power[*i] = POWER_POINTS[place];
                points[*i] += POWER_POINTS[place];
            }
        }
        let res = &mut self.results[r];
        res.points = points;
        res.power_points = power;
        res.done = true;
    }

    /// After a rally's results: on to the next one (car repaired)
    pub fn next_rally(&mut self) {
        if self.results.get(self.rally).is_some_and(|r| r.done) {
            self.rally += 1;
            self.stage = 0;
            self.damage = 0.0;
            self.damages.iter_mut().for_each(|d| *d = 0.0);
        }
    }

    /// Is the current rally over (results to show before `next_rally`)?
    pub fn rally_done(&self) -> bool {
        self.results.get(self.rally).is_some_and(|r| r.done)
    }

    /// Championship points per driver
    pub fn points(&self) -> Vec<u32> {
        let mut p = vec![0u32; self.drivers.len()];
        for res in self.results.iter().filter(|r| r.done) {
            for (i, v) in res.points.iter().enumerate() {
                p[i] += v;
            }
        }
        p
    }

    /// Wins per driver
    pub fn wins(&self) -> Vec<u32> {
        let mut w = vec![0u32; self.drivers.len()];
        for (r, res) in self.results.iter().enumerate() {
            if res.done {
                if let Some((i, Some(_))) = self.rally_order(r).first() {
                    w[*i] += 1;
                }
            }
        }
        w
    }

    /// Podiums per driver
    pub fn podiums(&self) -> Vec<u32> {
        let mut w = vec![0u32; self.drivers.len()];
        for (r, res) in self.results.iter().enumerate() {
            if res.done {
                for (i, t) in self.rally_order(r).iter().take(3) {
                    if t.is_some() {
                        w[*i] += 1;
                    }
                }
            }
        }
        w
    }

    /// Championship standings: (driver, points), leader first (ties: more wins first)
    pub fn standings(&self) -> Vec<(usize, u32)> {
        let p = self.points();
        let w = self.wins();
        let mut v: Vec<(usize, u32)> = p.iter().copied().enumerate().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(w[b.0].cmp(&w[a.0])).then(a.0.cmp(&b.0)));
        v
    }

    /// Your place in the championship (1-based)
    pub fn player_place(&self) -> usize {
        self.place_of(PLAYER)
    }

    /// Driver `i`'s place in the championship (1-based)
    pub fn place_of(&self, i: usize) -> usize {
        self.standings().iter().position(|(d, _)| *d == i).unwrap_or(0) + 1
    }

    /// Points still on offer in the rallies not finished yet
    pub fn points_left(&self) -> u32 {
        let left = self.results.iter().filter(|r| !r.done).count() as u32;
        left * (POINTS[0] + POWER_POINTS[0])
    }

    /// Can you still win the title?
    pub fn title_alive(&self) -> bool {
        self.title_alive_for(PLAYER)
    }

    /// Can driver `i` still win the title?
    pub fn title_alive_for(&self, i: usize) -> bool {
        let st = self.standings();
        let mine = self.points().get(i).copied().unwrap_or(0);
        let leader = st.first().map(|s| s.1).unwrap_or(0);
        mine + self.points_left() >= leader
    }

    /// The season's record for the cabinet (once it's over)
    pub fn record(&self) -> SeasonRecord {
        let st = self.standings();
        let champion = st.first().map(|(i, _)| self.drivers[*i].name.clone()).unwrap_or_default();
        SeasonRecord {
            season: self.season,
            tier: self.tier,
            car: self.car,
            place: self.player_place(),
            points: self.points()[PLAYER],
            wins: self.wins()[PLAYER],
            podiums: self.podiums()[PLAYER],
            champion,
        }
    }

    /// The next season: a new seed, the tier your result earned, the same car unless changed
    pub fn next_season(&self, seed: u64, car: u8, paint: u8) -> Championship {
        let tier = self.tier.next(self.player_place());
        Championship::new(seed, self.season + 1, tier, car, paint, self.assists)
    }

    /// Progress line for menus, e.g. "Rally 3 of 8 - Rally Poland - 2nd"
    pub fn summary(&self) -> String {
        if self.season_over() {
            return format!("Season {} over - {}", self.season, ordinal(self.player_place()));
        }
        let r = &self.rallies[self.rally];
        format!("Rally {} of {} - {} - {} in the championship", self.rally + 1, self.rallies.len(), r.name, ordinal(self.player_place()))
    }
}

pub fn ordinal(n: usize) -> String {
    let suf = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suf}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive a whole season with fixed player pace; returns the championship
    fn play(seed: u64, tier: Tier, pace: f32, crash_every: usize) -> Championship {
        let mut c = Championship::new(seed, 1, tier, 2, 0, 1);
        let mut n = 0;
        while !c.season_over() {
            if c.rally_done() {
                c.next_rally();
                continue;
            }
            let km = c.current_stage().unwrap().distance_km();
            let reference = 40.0 * km;
            c.begin_stage(reference);
            n += 1;
            let crash = crash_every > 0 && n % crash_every == 0;
            let dmg = if crash { 0.6 } else { 0.05 };
            c.finish_stage(Some(reference * (1.0 + pace) + if crash { 20.0 } else { 0.0 }), 0.0, dmg);
        }
        c
    }

    #[test]
    fn season_shape() {
        let c = Championship::new(42, 1, Tier::Junior, 2, 0, 1);
        assert_eq!(c.rallies.len(), RALLIES);
        assert_eq!(c.drivers.len(), FIELD + 1);
        let biomes: std::collections::HashSet<_> = c.rallies.iter().map(|r| r.biome).collect();
        assert_eq!(biomes.len(), RALLIES, "every rally in a different biome");
        for r in &c.rallies {
            assert!((3..=5).contains(&r.stages.len()));
            assert!(r.stages.last().unwrap().name.contains("Power Stage"));
            for s in &r.stages {
                assert_eq!(s.cars, vec![2]);
            }
        }
        // same seed, same season
        let d = Championship::new(42, 1, Tier::Junior, 2, 0, 1);
        assert_eq!(c.to_json(), d.to_json());
    }

    #[test]
    fn fast_player_wins_slow_player_loses() {
        let fast = play(7, Tier::Junior, -0.03, 0);
        assert_eq!(fast.player_place(), 1, "{:?}", fast.standings());
        let slow = play(7, Tier::Junior, 0.25, 0);
        assert!(slow.player_place() >= 8, "{:?}", slow.standings());
        // points add up: each rally gives out at most 101 + 15
        let total: u32 = fast.points().iter().sum();
        assert!(total <= RALLIES as u32 * 116);
    }

    #[test]
    fn damage_retires_and_service_repairs() {
        let mut c = Championship::new(3, 1, Tier::Pro, 2, 0, 1);
        // rally 1 has 3 stages, no service: two big crashes finish it
        c.begin_stage(200.0);
        c.finish_stage(Some(210.0), 10.0, 0.6);
        assert!(!c.player_retired());
        assert_eq!(c.stage, 1);
        c.begin_stage(200.0);
        c.finish_stage(Some(230.0), 20.0, 0.6);
        assert!(c.player_retired(), "too damaged to start the next stage");
        assert!(c.rally_done());
        assert_eq!(c.results[0].points[PLAYER], 0);
        assert_eq!(c.results[0].stages.len(), 3, "the rivals drove the rest");
        c.next_rally();
        assert_eq!(c.damage, 0.0, "repaired between rallies");
        // a rally with a service halves the damage after it
        while c.rallies[c.rally].service_after.is_none() {
            let r = c.rally;
            c.begin_stage(200.0);
            c.retire();
            assert!(c.results[r].done);
            c.next_rally();
        }
        let sa = c.rallies[c.rally].service_after.unwrap();
        let mut expect = 0.0;
        for k in 0..=sa {
            c.begin_stage(200.0);
            c.finish_stage(Some(200.0), 0.0, 0.25);
            expect = (expect + 0.25) * (1.0 - if k == sa { SERVICE_REPAIR } else { STAGE_REPAIR });
        }
        assert!((c.damage - expect).abs() < 1e-4, "{} vs {}", c.damage, expect);
    }

    #[test]
    fn rivals_do_not_depend_on_the_player() {
        // the same stage, driven fast or crashed out of: the rivals set the same times
        let mut a = Championship::new(11, 1, Tier::Pro, 2, 0, 1);
        let mut b = a.clone();
        a.begin_stage(200.0);
        a.finish_stage(Some(190.0), 0.0, 0.0);
        b.begin_stage(200.0);
        b.retire();
        for i in 1..a.drivers.len() {
            assert_eq!(a.results[0].stages[0].times[i], b.results[0].stages[0].times[i]);
        }
    }

    #[test]
    fn save_roundtrip_and_in_stage() {
        let mut c = Championship::new(5, 2, Tier::Legend, 4, 3, 2);
        c.begin_stage(150.0);
        let text = c.to_json();
        let mut back = Championship::from_json(&text).expect("loads");
        assert_eq!(back.phase(), Phase::InStage { rally: 0, stage: 0 });
        // the game closed during the stage: that's retiring
        back.retire();
        assert!(back.player_retired());
        assert!(Championship::from_json("{nonsense").is_none());
        let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
        old["version"] = serde_json::json!(0);
        assert!(Championship::from_json(&old.to_string()).is_none());
    }

    fn people(n: usize) -> Vec<(String, u8)> {
        (0..n).map(|i| (format!("Friend {i}"), i as u8)).collect()
    }

    #[test]
    fn online_season_shape() {
        for n in 1..=MAX_HUMANS {
            for &rallies in &ONLINE_RALLIES {
                let c = Championship::new_online(9, Tier::Pro, 3, &people(n), rallies, 1);
                assert_eq!(c.humans, n);
                assert_eq!(c.drivers.len(), FIELD + 1, "people + rivals make the usual field");
                assert_eq!(c.drivers[0].name, "Friend 0");
                assert!(c.drivers[n..].iter().all(|d| !d.name.starts_with("Friend")));
                assert_eq!(c.rallies.len(), rallies);
                for (r, rally) in c.rallies.iter().enumerate() {
                    assert_eq!(rally.stages.len(), if r == 0 { 2 } else { 3 }, "short rallies online");
                    assert!(rally.stages.last().unwrap().name.contains("Power Stage"));
                    assert!(rally.stages.iter().all(|s| s.cars == vec![3] && s.distance_km() < 7.0));
                }
                let ids: std::collections::HashSet<_> = c.rallies.iter().flat_map(|r| r.stages.iter().map(|s| s.id.clone())).collect();
                assert_eq!(ids.len(), c.rallies.iter().map(|r| r.stages.len()).sum::<usize>(), "stage ids are unique");
            }
        }
        // more people than seats: the field stays ten strong
        let c = Championship::new_online(9, Tier::Pro, 3, &people(6), 2, 1);
        assert_eq!((c.humans, c.drivers.len()), (MAX_HUMANS, FIELD + 1));
    }

    #[test]
    fn online_stages_score_everyone() {
        let mut c = Championship::new_online(21, Tier::Junior, 2, &people(3), 3, 1);
        let mut stages = 0;
        while !c.season_over() {
            if c.rally_done() {
                c.next_rally();
                assert!(c.damages.iter().all(|d| *d == 0.0), "the cars are fixed between rallies");
                continue;
            }
            let reference = 40.0 * c.current_stage().unwrap().distance_km();
            c.begin_stage(reference);
            let (r, k) = (c.rally, c.stage);
            stages += 1;
            // friend 0 flies, friend 1 is steady but bins it on the first stage of rally 2,
            // friend 2 never makes it to the finish of rally 3's opening stage
            let crash = r == 1 && k == 0;
            let runs = [
                HumanRun { time: Some(reference * 0.85), penalty: 0.0, damage: 0.02 },
                HumanRun { time: Some(reference * 1.02 + if crash { 20.0 } else { 0.0 }), penalty: if crash { 20.0 } else { 0.0 }, damage: if crash { 1.2 } else { 0.05 } },
                if r == 2 && k == 0 { HumanRun::DNF } else { HumanRun { time: Some(reference * 1.2), penalty: 10.0, damage: 0.1 } },
            ];
            c.finish_stage_online(&runs);
            let sr = &c.results[r].stages[k];
            assert_eq!(sr.penalties.len(), 3);
            if crash {
                assert!(c.results[r].retired[1].is_some(), "wrecked: out of the rally");
                assert!(c.results[r].retired[0].is_none() && c.results[r].retired[2].is_none(), "the others go on");
                assert_eq!(c.stage, 1);
            }
            if c.rally == r && !c.rally_done() && !c.retired_now(2) {
                // damage is per person, patched up by the crew
                assert!(c.damages[0] < c.damages[2], "{:?}", c.damages);
                assert!(c.damage_of(2) < 0.1 * (k + 1) as f32);
            }
        }
        assert_eq!(stages, 2 + 3 + 3);
        // friend 0 wins everything they enter; friend 1 scores nothing in rally 2
        assert_eq!(c.place_of(0), 1, "{:?}", c.standings());
        assert_eq!(c.results[1].points[1], 0);
        assert_eq!(c.results[2].points[2], 0);
        assert!(c.results[2].retired[2].as_deref().unwrap().contains("retired on"));
        // the rivals' times don't depend on what the people did
        let mut d = Championship::new_online(21, Tier::Junior, 2, &people(3), 3, 1);
        let reference = 40.0 * d.current_stage().unwrap().distance_km();
        d.begin_stage(reference);
        d.finish_stage_online(&[HumanRun::DNF, HumanRun::DNF, HumanRun::DNF]);
        for i in 3..d.drivers.len() {
            assert_eq!(d.results[0].stages[0].times[i], c.results[0].stages[0].times[i]);
        }
        // everyone out on the first stage: the rest of the rally runs without them
        assert!(d.rally_done());
        assert_eq!(d.results[0].stages.len(), 2);
        assert!(d.results[0].points[..3].iter().all(|p| *p == 0));
    }

    #[test]
    fn local_saves_without_online_fields_still_load() {
        let c = Championship::new(5, 1, Tier::Junior, 2, 0, 1);
        assert_eq!(c.humans, 1);
        let mut v: serde_json::Value = serde_json::from_str(&c.to_json()).unwrap();
        v.as_object_mut().unwrap().remove("humans");
        v.as_object_mut().unwrap().remove("damages");
        let back = Championship::from_json(&v.to_string()).expect("an older save loads");
        assert_eq!(back.humans, 1);
        assert_eq!(back.damage_of(PLAYER), 0.0);
        // and the local season's rivals are still nine
        assert_eq!(back.drivers.len(), FIELD + 1);
    }

    #[test]
    fn tiers_move() {
        assert_eq!(Tier::Junior.next(1), Tier::Pro);
        assert_eq!(Tier::Junior.next(5), Tier::Junior);
        assert_eq!(Tier::Pro.next(1), Tier::Legend);
        assert_eq!(Tier::Legend.next(9), Tier::Pro);
    }
}
