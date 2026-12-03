//! Event races ("specials"; the UI calls them *Event races*): hand-made races on a fixed,
//! hand-picked road with a goal, a look and set pieces (a church at the finish, Polish
//! wedding gates across the road, ...), plus the *Event of the day*.
//!
//! A special is a campaign-style `StageDef` (so medals, ghosts, splits and the stage screens
//! are shared with the campaign, `CampaignKind::Event`) whose `TrackParams::special` names it.
//! `Track::generate` calls `dress_track` for such params, so the game, the setup map, headless
//! reference runs and every online client build exactly the same track.
//!
//! Ids are STABLE (progress, medals and ghosts key on them). The event of the day is
//! `daily-<day>`: the same road as its base event with the day's look and weather.
use crate::biome::Biome;
use crate::campaign::{class_cars, Chapter, EventKind, StageDef};
use crate::surfacemap::SurfaceMode;
use crate::track::{Discipline, LayoutKind, Prop, PropKind, Track, TrackParams, SHOULDER};
use crate::vehicle::CarClass;
use crate::weather::{ConditionsSpec, WeatherPreset};
use glam::{Vec2, Vec3};

/// Id prefix of the event of the day (`daily-<day>`)
pub const DAILY_PREFIX: &str = "daily-";
/// Day 0 of the event of the day: 2026-01-01 00:00 UTC. The day changes at midnight UTC
/// (01:00 in Poland in winter, 08:00 in the Philippines) so friends in different time zones
/// always share the same event.
pub const DAY_EPOCH_UNIX: u64 = 1_767_225_600;
/// Seconds a wedding gate stop is worth in the medal times (the reference AI drives through;
/// a brisk stop and go costs ~5-7 s)
pub const GATE_ALLOWANCE: f32 = 6.0;
/// Time added for driving through a wedding gate without stopping: more than a stop costs,
/// so stopping is always the fast line too
pub const GATE_PENALTY: f32 = 10.0;
/// Below this speed (m/s) inside a gate's zone the villagers lower the ribbon
pub const GATE_STOP_SPEED: f32 = 2.5;
/// The stop zone: from this far before the ribbon (m) ...
pub const GATE_ZONE_BEFORE: f32 = 14.0;

/// Time of day an event is driven in (night events set `TrackParams::night`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Day,
    /// Golden hour: low warm sun, long shadows
    Golden,
    /// Sunset: the sun touching the horizon, a pink-violet sky
    Sunset,
}

/// Decoration on the player's car (any car)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dressing {
    None,
    /// White ribbons and a bow on the bonnet, tin cans rattling behind, a JUST MARRIED plate
    Wedding,
}

/// What waits past the finish line
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishScene {
    /// The normal stage finish
    Plain,
    /// A village church with wedding guests and bunting along the run-off (a white Polish
    /// church, or the baroque stone church in the Philippines)
    Church,
    /// Midsummer bonfires beside the road with people round them (Noc Kupały)
    Bonfires,
    /// A viewpoint past the finish: a picnic on the grass, flowers, blossom trees
    Viewpoint,
}

/// When a checkpoint moment plays
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MomentAt {
    /// The local player passes this fraction of the stage (0 = start, 1 = finish)
    Progress(f32),
    /// The local player crosses the finish line
    Finish,
}

/// What a moment shows
#[derive(Clone, Debug, PartialEq)]
pub enum MomentShow {
    /// A look at a set piece (first prop of that kind) with a caption. Mid-race this is a
    /// postcard: a small framed view while you keep driving.
    Landmark { kind: PropKind, caption: String },
    /// Fireworks writing words in the sky (one after another) over the finish set piece.
    /// The player's own message (Event races screen) replaces the first word.
    Fireworks { words: Vec<String> },
    /// The camera leaves the road for a few seconds to look at the sky (the sunset): untimed
    /// events only, solo (the world holds still meanwhile); a caption on letterbox bars
    Sky { caption: String },
}

/// Two cars this close (m) count as driving together
pub const TOGETHER_RADIUS: f32 = 30.0;

/// Drive-together events: the AI partner's input, given its own (`inp`) and how far it is
/// ahead of the player along the road (`gap`, m): it eases off and waits, staying ~7 m ahead
pub fn partner_input(mut inp: crate::input::CarInput, gap: f32) -> crate::input::CarInput {
    if gap > 7.0 {
        let k = ((gap - 7.0) / 16.0).clamp(0.0, 1.0);
        inp.throttle *= 1.0 - k;
        if gap > 20.0 {
            inp.brake = inp.brake.max(((gap - 20.0) / 15.0).clamp(0.15, 0.8));
        }
    }
    inp
}

/// Medal for driving together `share` (0..1) of the way
pub fn together_medal(share: f32) -> crate::campaign::Medal {
    use crate::campaign::Medal;
    match share {
        s if s >= 0.9 => Medal::Platinum,
        s if s >= 0.75 => Medal::Gold,
        s if s >= 0.55 => Medal::Silver,
        s if s >= 0.35 => Medal::Bronze,
        _ => Medal::None,
    }
}

/// What each medal needs in a drive-together event, (medal, share)
pub const TOGETHER_TARGETS: [(crate::campaign::Medal, f32); 4] = [(crate::campaign::Medal::Platinum, 0.9), (crate::campaign::Medal::Gold, 0.75), (crate::campaign::Medal::Silver, 0.55), (crate::campaign::Medal::Bronze, 0.35)];

#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    pub at: MomentAt,
    pub show: MomentShow,
}

#[derive(Clone, Debug)]
pub struct SpecialDef {
    /// The race itself (id, name, blurb, params with `special` set, cars, kind)
    pub stage: StageDef,
    /// The longer story on the Event races screen (the stage blurb is the one-liner)
    pub story: String,
    pub look: Look,
    pub dressing: Dressing,
    pub finish: FinishScene,
    /// Wedding gates, as fractions of the stage (0 = start line, 1 = finish line)
    pub gates: Vec<f32>,
    /// Stretches lined with tall oaks on both sides (fractions of the stage, from..to)
    pub avenues: Vec<(f32, f32)>,
    /// Stretches with banderitas (fiesta flags) strung across the road (fractions, from..to)
    pub banderitas: Vec<(f32, f32)>,
    /// Checkpoint moments: postcards of landmarks, fireworks at the finish
    pub moments: Vec<Moment>,
    /// Can be the event of the day
    pub daily: bool,
    /// The event of the day picks one of these (look, weather) for its day
    pub variations: Vec<(Look, ConditionsSpec)>,
    /// Base event id (the daily's own id is `daily-<day>`)
    pub base_id: String,
    /// Day number when this is the event of the day
    pub day: Option<u32>,
}

impl SpecialDef {
    pub fn id(&self) -> &str {
        &self.stage.id
    }
    pub fn name(&self) -> &str {
        &self.stage.name
    }
}

#[allow(clippy::too_many_arguments)]
fn stage(id: &str, name: &str, blurb: &str, seed: u64, biome: Biome, km: f32, difficulty: u8, surface: SurfaceMode, conditions: ConditionsSpec, kind: EventKind) -> StageDef {
    StageDef {
        id: id.into(),
        name: name.into(),
        blurb: blurb.into(),
        params: TrackParams {
            seed,
            biome: Some(biome),
            length_class: 2,
            difficulty,
            surface,
            layout: LayoutKind::PointToPoint { length_m: km * 1000.0 },
            conditions,
            discipline: Discipline::Rally,
            night: false,
            special: Some(id.into()),
        },
        cars: class_cars(CarClass::Rally),
        kind,
        laps: 1,
    }
}

/// All event races (stable ids, see module docs)
pub fn specials() -> Vec<SpecialDef> {
    use ConditionsSpec::{Fixed, Storm};
    use WeatherPreset::{Clear, Drizzle, Overcast};
    let base = |stage: StageDef, story: &str| SpecialDef {
        story: story.into(),
        look: Look::Day,
        dressing: Dressing::None,
        finish: FinishScene::Plain,
        gates: Vec::new(),
        avenues: Vec::new(),
        banderitas: Vec::new(),
        moments: Vec::new(),
        daily: true,
        variations: Vec::new(),
        base_id: stage.id.clone(),
        day: None,
        stage,
    };
    let fireworks = |words: &[&str]| Moment { at: MomentAt::Finish, show: MomentShow::Fireworks { words: words.iter().map(|w| w.to_string()).collect() } };
    let postcard = |at: f32, kind: PropKind, caption: &str| Moment { at: MomentAt::Progress(at), show: MomentShow::Landmark { kind, caption: caption.into() } };
    vec![
        SpecialDef {
            look: Look::Day,
            dressing: Dressing::Wedding,
            finish: FinishScene::Church,
            gates: vec![0.36, 0.72],
            avenues: vec![(0.04, 0.3), (0.45, 0.62), (0.8, 0.98)],
            moments: vec![postcard(0.55, PropKind::Church, "The guests are waiting at the church"), fireworks(&["TAK!", "♥"])],
            variations: vec![(Look::Day, Fixed(Clear)), (Look::Golden, Fixed(Clear)), (Look::Day, Fixed(Overcast)), (Look::Golden, Fixed(Drizzle))],
            ..base(
                stage("sp-church-run", "Race to the Church", "Get the wedding car to the church on time. Stop at the gates!", 2311, Biome::Poland, 4.0, 0, SurfaceMode::Tarmac, Fixed(Clear), EventKind::TimeTrial),
                "The wedding starts at three and you're driving the wedding car: ribbons on the bonnet, tin cans rattling behind. Sunny Polish country lanes under tall old oaks, past golden wheat and storks on their nests, all the way to the village church. On the way the villagers stop you at their wedding gates, as is tradition: stop and they lower the ribbon with a cheer, or drive through and it snaps (+10 s).",
            )
        },
        SpecialDef {
            finish: FinishScene::Bonfires,
            avenues: vec![(0.1, 0.25), (0.6, 0.75)],
            moments: vec![fireworks(&["KOCHAM CIĘ", "♥"])],
            variations: vec![(Look::Day, Fixed(Clear))],
            ..base(
                {
                    let mut st = stage("sp-wianki", "Wianki Night", "Midsummer night: drive to the bonfires by the river.", 2417, Biome::Poland, 3.5, 0, SurfaceMode::Tarmac, Fixed(Clear), EventKind::TimeTrial);
                    st.params.night = true;
                    st
                },
                "Noc Kupały, the shortest night of the year. Fireflies over the fields, headlights on the oaks, and at the end of the road the village has lit its midsummer bonfires by the river, where the girls float their flower wreaths. Get there in time for the fireworks.",
            )
        },
        SpecialDef {
            finish: FinishScene::Church,
            banderitas: vec![(0.05, 0.18), (0.82, 0.98)],
            moments: vec![postcard(0.5, PropKind::Church, "The whole town is at the fiesta"), fireworks(&["MABUHAY!", "♥"])],
            variations: vec![(Look::Day, Fixed(Clear)), (Look::Golden, Fixed(Clear))],
            ..base(
                stage("sp-fiesta", "Fiesta Run", "Race three rivals through town under the banderitas.", 9103, Biome::Philippines, 4.0, 1, SurfaceMode::Tarmac, Fixed(Clear), EventKind::Race { rivals: 3, skill: 0.7 }),
                "It's the town fiesta! Banderitas over every street, jeepneys parked by the sari-sari stores, carabao watching from the paddies. Race three rivals from the barrio to the old stone church on the plaza, and win for the fireworks.",
            )
        },
        SpecialDef {
            look: Look::Golden,
            dressing: Dressing::Wedding,
            finish: FinishScene::Church,
            banderitas: vec![(0.88, 0.98)],
            avenues: Vec::new(),
            moments: vec![postcard(0.6, PropKind::Church, "Simbahan: the church on the hill"), fireworks(&["MAHAL KITA", "♥"])],
            variations: vec![(Look::Golden, Fixed(Clear)), (Look::Day, Fixed(Clear))],
            ..base(
                stage("sp-simbahan", "Simbahan Run", "The wedding car to the old stone church, at golden hour.", 9211, Biome::Philippines, 3.5, 0, SurfaceMode::Tarmac, Fixed(Clear), EventKind::TimeTrial),
                "A Filipino wedding at sunset: drive the wedding car through the palms and the rice terraces to the old baroque simbahan, where the guests wait on the steps with the sampaguita garlands.",
            )
        },
        SpecialDef {
            look: Look::Sunset,
            finish: FinishScene::Viewpoint,
            avenues: Vec::new(),
            moments: vec![Moment { at: MomentAt::Progress(0.5), show: MomentShow::Sky { caption: "The sun is going down".into() } }],
            variations: vec![(Look::Sunset, Fixed(Clear)), (Look::Golden, Fixed(Clear))],
            ..base(
                stage("sp-sunset", "Into the Sunset", "Drive off into the sunset, side by side.", 3417, Biome::Coast, 4.0, 0, SurfaceMode::Tarmac, Fixed(Clear), EventKind::Together),
                "No clock tonight. The sun is setting over the sea and the clifftop road is all yours: drive it together. The longer you stay close, the more hearts float between your cars, and the brighter your medal. Alone? A friend drives beside you and keeps your pace. At the end of the road, a picnic at the viewpoint.",
            )
        },
        SpecialDef {
            look: Look::Golden,
            finish: FinishScene::Viewpoint,
            avenues: Vec::new(),
            moments: vec![postcard(0.45, PropKind::BahayKubo, "Huts above the paddies"), fireworks(&["SALAMAT!", "♥"])],
            variations: vec![(Look::Golden, Fixed(Clear)), (Look::Day, Fixed(Clear)), (Look::Day, Fixed(Overcast))],
            ..base(
                stage("sp-stairway", "Stairway to Heaven", "Climb the old mountain road through the rice terraces.", 9419, Biome::RiceTerraces, 3.5, 0, SurfaceMode::BiomeDefault, Fixed(Clear), EventKind::TimeTrial),
                "Whole mountainsides carved into steps of paddies, two thousand years old, the water in them mirroring the sky. Take the red dirt road up through the terraces at golden hour, past the huts on their stilts and the carabao in the fields, to the viewpoint at the top.",
            )
        },
        SpecialDef {
            look: Look::Golden,
            finish: FinishScene::Bonfires,
            avenues: Vec::new(),
            moments: vec![postcard(0.5, PropKind::Baobab, "The great baobab"), fireworks(&["HARVEST", "♥"])],
            variations: vec![(Look::Golden, Fixed(Clear)), (Look::Day, Fixed(Clear)), (Look::Sunset, Fixed(Clear))],
            ..base(
                stage("sp-baobab", "Baobab Road", "Race the sunset down the red road to the harvest feast.", 5521, Biome::CottonSavanna, 4.0, 0, SurfaceMode::BiomeDefault, Fixed(Clear), EventKind::TimeTrial),
                "Cotton harvest in the savanna: the fields are white, the picked cotton is heaped by the rows and tonight the village celebrates. Drive the red laterite road past the baobabs and the zebu herds, and get to the feast fires before the sun goes down.",
            )
        },
        SpecialDef {
            look: Look::Golden,
            finish: FinishScene::Viewpoint,
            avenues: Vec::new(),
            moments: vec![postcard(0.07, PropKind::StoneHouse, "A stone village above the cove"), postcard(0.58, PropKind::Lighthouse, "The lighthouse on the point"), fireworks(&["HVALA!", "♥"])],
            variations: vec![(Look::Golden, Fixed(Clear)), (Look::Day, Fixed(Clear)), (Look::Sunset, Fixed(Clear))],
            ..base(
                stage("sp-adriatic", "Adriatic Coast Road", "The coast road above the sea, from cove to lighthouse.", 4807, Biome::Croatia, 4.0, 0, SurfaceMode::Tarmac, Fixed(Clear), EventKind::TimeTrial),
                "The rally road along the Adriatic: smooth tarmac clinging to the karst hillside, the guardrail and then nothing but a long fall of black pines and white rock down to the turquoise sea. Past the stone villages with their terracotta roofs, the olive groves and the lavender, with sailboats in the coves and islands on the horizon, all the way to the viewpoint by the lighthouse.",
            )
        },
        SpecialDef {
            variations: vec![(Look::Day, Storm)],
            ..base(
                stage("sp-monsoon", "Monsoon Dash", "Get home before the monsoon breaks.", 9307, Biome::Philippines, 5.0, 1, SurfaceMode::BiomeDefault, Storm, EventKind::TimeTrial),
                "Dark clouds over the hills: the monsoon is coming. Race home along the provincial road before the downpour turns it into a river. The rain catches you halfway, so keep it gentle on the wet concrete.",
            )
        },
    ]
}

/// Day number of a unix time (days since `DAY_EPOCH_UNIX`, UTC)
pub fn day_index(unix_secs: u64) -> u32 {
    (unix_secs.saturating_sub(DAY_EPOCH_UNIX) / 86_400) as u32
}

/// Today's day number (test hook: `COZY_DAY=<n>`)
pub fn today() -> u32 {
    if let Some(d) = std::env::var("COZY_DAY").ok().and_then(|v| v.parse().ok()) {
        return d;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(DAY_EPOCH_UNIX);
    day_index(now)
}

/// Seconds until the next event of the day
pub fn secs_to_next_day(unix_secs: u64) -> u64 {
    86_400 - (unix_secs.saturating_sub(DAY_EPOCH_UNIX) % 86_400)
}

fn mix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The event of the day `day`: a daily-capable event with that day's look and weather.
/// Same road as the base event; its own id (`daily-<day>`), so medals are per day.
pub fn daily(day: u32) -> SpecialDef {
    let pool: Vec<SpecialDef> = specials().into_iter().filter(|s| s.daily).collect();
    let h = mix64(day as u64 ^ 0xC0_5E_7A11);
    let mut d = pool[(h % pool.len() as u64) as usize].clone();
    if !d.variations.is_empty() {
        let (look, cond) = d.variations[((h >> 20) % d.variations.len() as u64) as usize];
        d.look = look;
        d.stage.params.conditions = cond;
    }
    let id = format!("{DAILY_PREFIX}{day}");
    d.stage.id = id.clone();
    d.stage.params.special = Some(id);
    d.day = Some(day);
    d
}

/// An event by id: a base event or `daily-<day>`
pub fn resolve(id: &str) -> Option<SpecialDef> {
    if let Some(n) = id.strip_prefix(DAILY_PREFIX) {
        return n.parse().ok().map(daily);
    }
    specials().into_iter().find(|s| s.stage.id == id)
}

pub fn is_special(id: &str) -> bool {
    resolve(id).is_some()
}

/// The Event races "campaign": today's event, then every event
pub fn chapters() -> Vec<Chapter> {
    chapters_for(today())
}

pub fn chapters_for(day: u32) -> Vec<Chapter> {
    let d = daily(day);
    vec![
        Chapter { name: "Event of the day".into(), biome: d.stage.params.biome.unwrap_or(Biome::Meadow), stages: vec![d.stage], unlock_golds: 0 },
        Chapter { name: "Event races".into(), biome: Biome::Meadow, stages: specials().into_iter().map(|s| s.stage).collect(), unlock_golds: 0 },
    ]
}

/// The event a track belongs to (None for normal tracks)
pub fn of_params(p: &TrackParams) -> Option<SpecialDef> {
    p.special.as_deref().and_then(resolve)
}

/// Seconds the medal times allow for the event's mandatory stops
pub fn reference_allowance(p: &TrackParams) -> f32 {
    of_params(p).map(|d| d.gates.len() as f32 * GATE_ALLOWANCE).unwrap_or(0.0)
}

// ------------------------------------------------------------------ set pieces

fn flat_right(t: &Track, i: usize) -> Vec3 {
    let r = t.samples[i].right;
    Vec3::new(r.x, 0.0, r.z).normalize_or_zero()
}

fn flat_fwd(t: &Track, i: usize) -> Vec3 {
    let f = t.samples[i].tangent;
    Vec3::new(f.x, 0.0, f.z).normalize_or_zero()
}

/// Yaw that lays a prop's local +X along `d` (matches track.rs `yaw_along`)
fn yaw_along(d: Vec3) -> f32 {
    (-d.z).atan2(d.x)
}

/// Yaw that turns a prop's local -Z front toward `-d`, i.e. its back toward `d`
/// (matches track.rs `yaw_facing`)
fn yaw_facing(d: Vec3) -> f32 {
    d.x.atan2(d.z)
}

fn ground(t: &Track, x: f32, z: f32) -> f32 {
    t.terrain.height(x, z)
}

/// Sample index for a gate near `frac` of the stage: the straightest, flattest spot within
/// ~120 m, away from jumps, splits and the start/finish areas
fn gate_index(t: &Track, frac: f32) -> usize {
    let n = t.samples.len();
    let target = t.start_s + (t.finish_s - t.start_s) * frac;
    let ti = (target / crate::track::SAMPLE_SPACING).round() as isize;
    let lo_ok = t.start_index() + 60;
    let hi_ok = t.finish_index().saturating_sub(60);
    let mut best = (f32::MAX, ti.clamp(0, n as isize - 1) as usize);
    for d in -60isize..=60 {
        let i = ti + d;
        if i < lo_ok as isize || i > hi_ok as isize {
            continue;
        }
        let i = i as usize;
        let near_jump = t.jumps.iter().any(|&j| (j as isize - i as isize).abs() < 50);
        let near_split = t.splits.iter().any(|&s| (s - t.samples[i].s).abs() < 40.0);
        if near_jump || near_split {
            continue;
        }
        // straight before the gate too (you see it coming), gentle slope
        let mut curv = 0.0f32;
        for k in i.saturating_sub(25)..(i + 6).min(n) {
            curv = curv.max(t.samples[k].curvature.abs());
        }
        let slope = (t.samples[(i + 3).min(n - 1)].pos.y - t.samples[i.saturating_sub(3)].pos.y).abs() / 12.0;
        let cost = curv * 400.0 + slope * 10.0 + d.abs() as f32 * 0.01;
        if cost < best.0 {
            best = (cost, i);
        }
    }
    best.1
}

/// Arc lengths of the wedding gates on a track (from its props, in stage order)
pub fn gate_positions(t: &Track) -> Vec<(f32, Prop)> {
    let mut v: Vec<(f32, Prop)> = t.props.iter().filter(|p| p.kind == PropKind::WeddingGate).map(|p| (t.query(p.pos, None).s, *p)).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

/// Level a round pad of terrain at `c` (radius `r`, blended over `blend` metres), never
/// touching the road and its verge
fn flatten_pad(t: &mut Track, c: Vec3, r: f32, blend: f32) {
    let hf = &t.terrain;
    let (cell, origin, nx, nz) = (hf.cell, hf.origin, hf.nx, hf.nz);
    let ix0 = (((c.x - r - blend) - origin.x) / cell).floor().max(0.0) as usize;
    let iz0 = (((c.z - r - blend) - origin.y) / cell).floor().max(0.0) as usize;
    let ix1 = ((((c.x + r + blend) - origin.x) / cell).ceil() as usize).min(nx - 1);
    let iz1 = ((((c.z + r + blend) - origin.y) / cell).ceil() as usize).min(nz - 1);
    let mut edits = Vec::new();
    for iz in iz0..=iz1 {
        for ix in ix0..=ix1 {
            let x = origin.x + ix as f32 * cell;
            let z = origin.y + iz as f32 * cell;
            let d = Vec2::new(x - c.x, z - c.z).length();
            let w = 1.0 - ((d - r) / blend).clamp(0.0, 1.0);
            if w <= 0.0 {
                continue;
            }
            let q = t.query(Vec3::new(x, c.y, z), None);
            let edge = t.samples[q.index].half_width + SHOULDER;
            let keep_road = ((q.dist - edge - 1.0) / 5.0).clamp(0.0, 1.0);
            let w = w * w * (3.0 - 2.0 * w) * keep_road;
            if w > 0.0 {
                edits.push((t.terrain.idx(ix, iz), w));
            }
        }
    }
    for (k, w) in edits {
        let h = &mut t.terrain.heights[k];
        *h += (c.y - *h) * w;
    }
}

fn prop(kind: PropKind, pos: Vec3, rot_y: f32, scale: f32, radius: f32, variant: u8) -> Prop {
    Prop { kind, pos, rot_y, scale, radius, variant }
}

/// Place an event's set pieces on its freshly generated track (called by `Track::generate`)
pub(crate) fn dress_track(t: &mut Track, id: &str) {
    let Some(def) = resolve(id) else { return };
    if t.is_loop() {
        return; // set pieces are designed for A-to-B stages
    }
    let mut added: Vec<Prop> = Vec::new();
    // circles to clear of procedural props (trees, crowds, signs)
    let mut clear: Vec<(Vec2, f32)> = Vec::new();
    let mut rng = mix64(t.params.seed ^ 0x5EED_CAFE);
    let mut rnd = move || {
        rng = mix64(rng);
        (rng >> 40) as f32 / (1u64 << 24) as f32
    };

    for &f in &def.gates {
        let i = gate_index(t, f);
        let s = t.samples[i];
        let half = s.half_width + 1.6;
        let left = -flat_right(t, i);
        let p = Vec3::new(s.pos.x, s.pos.y, s.pos.z);
        added.push(prop(PropKind::WeddingGate, p, yaw_along(left), half / 5.0, 0.0, (rnd() * 4.0) as u8));
        for side in [-1.0f32, 1.0] {
            let post = p + left * side * half;
            clear.push((Vec2::new(post.x, post.z), 4.5));
        }
    }

    // oak avenues: big old oaks every ~16 m on both sides, a little irregular
    for &(a, b) in &def.avenues {
        let (s0, s1) = (t.start_s + (t.finish_s - t.start_s) * a, t.start_s + (t.finish_s - t.start_s) * b);
        let mut s = s0;
        while s < s1 {
            let i = ((s / crate::track::SAMPLE_SPACING).round() as usize).min(t.samples.len() - 1);
            let smp = t.samples[i];
            // tight corners stay open (the oaks would hide the apex)
            if smp.curvature.abs() < 1.0 / 70.0 {
                for side in [-1.0f32, 1.0] {
                    let lat = smp.half_width + SHOULDER + 4.0 + rnd() * 2.0;
                    let q = smp.pos + flat_right(t, i) * side * lat + flat_fwd(t, i) * (rnd() - 0.5) * 3.0;
                    let q = Vec3::new(q.x, ground(t, q.x, q.z), q.z);
                    if t.water_level.is_some_and(|w| q.y < w + 0.3) || (q.y - smp.pos.y).abs() > 3.5 {
                        continue;
                    }
                    let near_road = t.query(q, Some(i));
                    if near_road.dist < t.samples[near_road.index].half_width + SHOULDER + 3.0 {
                        continue; // another stretch of road passes close by
                    }
                    clear.push((Vec2::new(q.x, q.z), 3.0));
                    added.push(prop(PropKind::Oak, q, rnd() * 6.28, 0.85 + rnd() * 0.35, 0.9, (rnd() * 4.0) as u8));
                }
            }
            s += 15.0 + rnd() * 3.0;
        }
    }

    // banderitas: strings of little flags across the road every ~25 m
    for &(a, b) in &def.banderitas {
        let (s0, s1) = (t.start_s + (t.finish_s - t.start_s) * a, t.start_s + (t.finish_s - t.start_s) * b);
        let mut s = s0;
        while s < s1 {
            let i = ((s / crate::track::SAMPLE_SPACING).round() as usize).min(t.samples.len() - 1);
            let smp = t.samples[i];
            let e = smp.half_width + SHOULDER + 1.0;
            let r = flat_right(t, i);
            let pa = smp.pos - r * e;
            let pb = smp.pos + r * e;
            let pa = Vec3::new(pa.x, ground(t, pa.x, pa.z), pa.z);
            let pb = Vec3::new(pb.x, ground(t, pb.x, pb.z), pb.z);
            if (pa.y - pb.y).abs() < 1.2 {
                added.push(prop(PropKind::Bunting, pa, yaw_along(r), (2.0 * e) / 10.0, 0.0, (rnd() * 6.0) as u8));
                // a zig-zag second string for the fiesta look
                let pc = pa + flat_fwd(t, i) * 4.0;
                let pd = pb - flat_fwd(t, i) * 4.0;
                let d = (pd - pc) * Vec3::new(1.0, 0.0, 1.0);
                added.push(prop(PropKind::Bunting, Vec3::new(pc.x, ground(t, pc.x, pc.z), pc.z), yaw_along(d.normalize_or_zero()), d.length() / 10.0, 0.0, (rnd() * 6.0) as u8));
            }
            s += 24.0 + rnd() * 6.0;
        }
    }

    if def.finish == FinishScene::Viewpoint {
        // a picnic on the grass past the finish, flowers and blossom trees round it
        let fi = t.finish_index();
        let n = t.samples.len();
        let ci = (fi + 30).min(n - 8);
        let s = t.samples[ci];
        let r = flat_right(t, ci) * -1.0;
        let c = s.pos + r * (s.half_width + SHOULDER + 8.0);
        let c = Vec3::new(c.x, ground(t, c.x, c.z), c.z);
        flatten_pad(t, c, 6.0, 6.0);
        clear.push((Vec2::new(c.x, c.z), 8.0));
        added.push(prop(PropKind::Picnic, c, yaw_facing(r), 1.0, 0.0, 1));
        for k in 0..6 {
            let a = k as f32 / 6.0 * std::f32::consts::TAU + 0.4;
            let q = c + Vec3::new(a.cos(), 0.0, a.sin()) * (5.0 + rnd() * 2.0);
            let q = Vec3::new(q.x, ground(t, q.x, q.z), q.z);
            if k % 3 == 0 {
                added.push(prop(PropKind::Blossom, q, rnd() * 6.28, 0.9 + rnd() * 0.3, 0.5, k as u8));
            } else {
                added.push(prop(PropKind::Flowers, q, rnd() * 6.28, 1.0 + rnd() * 0.4, 0.0, k as u8));
            }
        }
    }

    if def.finish == FinishScene::Bonfires {
        // midsummer bonfires on the left of the run-off, people round them, bunting
        let fi = t.finish_index();
        let n = t.samples.len();
        for (k, off) in [(0usize, 18usize), (1, 34), (2, 50)] {
            let ci = (fi + off).min(n - 6);
            let s = t.samples[ci];
            let side = if k % 2 == 0 { -1.0 } else { 1.0 };
            let r = flat_right(t, ci) * side;
            let c = s.pos + r * (s.half_width + SHOULDER + 9.0 + rnd() * 3.0);
            let c = Vec3::new(c.x, ground(t, c.x, c.z), c.z);
            clear.push((Vec2::new(c.x, c.z), 6.0));
            added.push(prop(PropKind::Campfire, c, rnd() * 6.28, 1.5, 1.0, 3));
        }
    }

    if def.finish == FinishScene::Church {
        let fi = t.finish_index();
        let n = t.samples.len();
        let ci = (fi + 42).min(n - 14);
        let s = t.samples[ci];
        let edge = s.half_width + SHOULDER;
        let side = -1.0f32; // left: the stop-control hut stands on the right
        let r = flat_right(t, ci) * side;
        let lat = edge + 16.0;
        let mut c = s.pos + r * lat;
        c.y = ground(t, c.x, c.z).max(s.pos.y - 1.0).min(s.pos.y + 2.5);
        flatten_pad(t, c, 11.0, 9.0);
        clear.push((Vec2::new(c.x, c.z), 12.0));
        let variant = if t.biome == Biome::Philippines { 1 } else { 0 };
        added.push(prop(PropKind::Church, c, yaw_facing(r), 1.0, 7.0, variant));
        // a path of blossom trees from the road to the church door
        for (k, along) in [(-1.0f32, 0.0f32), (1.0, 0.0)].iter().enumerate() {
            let fw = flat_fwd(t, ci);
            let q = s.pos + r * (edge + 6.0) + fw * (along.0 * 6.5 + along.1);
            let q = Vec3::new(q.x, ground(t, q.x, q.z), q.z);
            clear.push((Vec2::new(q.x, q.z), 2.0));
            added.push(prop(PropKind::Blossom, q, rnd() * 6.28, 0.9 + rnd() * 0.2, 0.5, k as u8));
        }
        // wedding guests on both sides of the run-off, facing the road
        let mut i = fi + 6;
        while i + 3 < ci + 6 && i < n - 2 {
            for sd in [-1.0f32, 1.0] {
                let si = t.samples[i];
                let rr = flat_right(t, i) * sd;
                let e = si.half_width + SHOULDER;
                let count = 2 + (rnd() * 2.0) as usize;
                for k in 0..count {
                    let along = (k as f32 - count as f32 * 0.5) * 1.3 + rnd() * 0.5;
                    let q = si.pos + rr * (e + 2.5 + rnd() * 1.8) + flat_fwd(t, i) * along;
                    let q = Vec3::new(q.x, ground(t, q.x, q.z), q.z);
                    // keep the church pad and the path free
                    if Vec2::new(q.x - c.x, q.z - c.z).length() < 13.0 {
                        continue;
                    }
                    let rot = yaw_facing(rr) + (rnd() - 0.5) * 0.6;
                    added.push(prop(PropKind::Spectator, q, rot, 0.92 + rnd() * 0.16, 0.3, (rnd() * 6.0) as u8));
                }
            }
            i += 4;
        }
        // bunting along the run-off on both sides
        for sd in [-1.0f32, 1.0] {
            let mut k = fi + 4;
            while k + 5 < (ci + 14).min(n - 1) {
                let (a, b) = (t.samples[k], t.samples[k + 5]);
                let lat = sd * (a.half_width + SHOULDER + 6.5);
                let pa = a.pos + flat_right(t, k) * lat;
                let pb = b.pos + flat_right(t, k + 5) * lat;
                let pa = Vec3::new(pa.x, ground(t, pa.x, pa.z), pa.z);
                let pb = Vec3::new(pb.x, ground(t, pb.x, pb.z), pb.z);
                let d = (pb - pa) * Vec3::new(1.0, 0.0, 1.0);
                let far_from_church = Vec2::new(pa.x - c.x, pa.z - c.z).length() > 12.0 && Vec2::new(pb.x - c.x, pb.z - c.z).length() > 12.0;
                if far_from_church && (pa.y - pb.y).abs() < 1.5 && d.length() > 1.0 {
                    added.push(prop(PropKind::Bunting, pa, yaw_along(d.normalize()), d.length() / 10.0, 0.0, (rnd() * 6.0) as u8));
                }
                k += 5;
            }
        }
    }

    t.props.retain(|p| {
        let q = Vec2::new(p.pos.x, p.pos.z);
        // field strips and paddies are wide: clear them by their footprint
        let reach = if matches!(p.kind, PropKind::CottonField | PropKind::RicePaddy) { 4.5 } else { p.radius.max(0.4) };
        !clear.iter().any(|(c, r)| c.distance(q) < *r + reach)
    });
    // props standing on a levelled pad follow the new ground
    t.props.extend(added);
    t.rebuild_prop_grid();
}

// ------------------------------------------------------------------ wedding gates at run time

/// What happened at a wedding gate
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateEvent {
    /// You stopped: the ribbon drops, the villagers cheer
    Opened(usize),
    /// You drove through: the ribbon snaps (+`GATE_PENALTY` s)
    Rude(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GateState {
    #[default]
    Closed,
    Open,
    Snapped,
}

/// Per-car wedding gate progress (pure: drive it with the car's arc length and speed)
#[derive(Clone, Debug, Default)]
pub struct GateRun {
    /// Gate arc lengths, in stage order
    pub gates: Vec<f32>,
    pub state: Vec<GateState>,
    /// Seconds added to the finish time
    pub penalty: f32,
    /// Arc length at the previous update (gates crossed between updates still count)
    last_s: Option<f32>,
}

impl GateRun {
    pub fn new(t: &Track) -> GateRun {
        let gates: Vec<f32> = gate_positions(t).into_iter().map(|(s, _)| s).collect();
        GateRun { state: vec![GateState::Closed; gates.len()], gates, penalty: 0.0, last_s: None }
    }

    pub fn reset(&mut self) {
        self.state.iter_mut().for_each(|s| *s = GateState::Closed);
        self.penalty = 0.0;
        self.last_s = None;
    }

    /// Next closed gate ahead of `s` and its distance (HUD hint)
    pub fn next_closed(&self, s: f32) -> Option<(usize, f32)> {
        self.gates.iter().enumerate().find(|(k, g)| self.state[*k] == GateState::Closed && **g + 1.0 >= s).map(|(k, g)| (k, *g - s))
    }

    /// Advance with the car at arc length `s` driving at `speed` m/s. Returns every gate
    /// resolved since the last update (a frame hitch can cross more than one).
    pub fn update(&mut self, s: f32, speed: f32) -> Vec<GateEvent> {
        let prev = self.last_s.unwrap_or(s);
        self.last_s = Some(s);
        let mut out = Vec::new();
        for (k, &g) in self.gates.iter().enumerate() {
            if self.state[k] != GateState::Closed {
                continue;
            }
            let line = g + 0.5;
            if s > g - GATE_ZONE_BEFORE && s < line && speed < GATE_STOP_SPEED {
                self.state[k] = GateState::Open;
                out.push(GateEvent::Opened(k));
            } else if prev <= line && s > line {
                // crossed the ribbon without stopping (resets only ever move back)
                self.state[k] = GateState::Snapped;
                self.penalty += GATE_PENALTY;
                out.push(GateEvent::Rude(k));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_daily_ids() {
        assert_eq!(day_index(DAY_EPOCH_UNIX), 0);
        assert_eq!(day_index(DAY_EPOCH_UNIX + 86_399), 0);
        assert_eq!(day_index(DAY_EPOCH_UNIX + 86_400), 1);
        assert_eq!(secs_to_next_day(DAY_EPOCH_UNIX + 86_000), 400);
        let d = daily(333);
        assert_eq!(d.id(), "daily-333");
        assert_eq!(d.stage.params.special.as_deref(), Some("daily-333"));
        assert_eq!(resolve("daily-333").unwrap().stage.params, d.stage.params);
        // same day, same event; the road is the base event's
        let base = resolve(&d.base_id).unwrap();
        assert_eq!(base.stage.params.seed, d.stage.params.seed);
        assert!(resolve("daily-x").is_none());
        assert!(resolve("nope").is_none());
    }

    #[test]
    fn ids_unique_and_self_named() {
        let all = specials();
        for (i, a) in all.iter().enumerate() {
            assert_eq!(a.stage.params.special.as_deref(), Some(a.id()));
            assert!(!a.id().starts_with(DAILY_PREFIX));
            assert!(all.iter().skip(i + 1).all(|b| b.id() != a.id()));
        }
    }

    #[test]
    fn gate_run_stop_or_snap() {
        let mut g = GateRun { gates: vec![100.0, 300.0], state: vec![GateState::Closed; 2], penalty: 0.0, last_s: None };
        assert!(g.update(50.0, 1.0).is_empty()); // stopped, but not at a gate
        assert!(g.update(90.0, 20.0).is_empty());
        assert_eq!(g.update(95.0, 1.5), vec![GateEvent::Opened(0)]);
        assert!(g.update(101.0, 20.0).is_empty()); // already open
        assert!(g.update(299.0, 25.0).is_empty());
        assert_eq!(g.update(301.0, 25.0), vec![GateEvent::Rude(1)]);
        assert_eq!(g.penalty, GATE_PENALTY);
        assert!(g.update(320.0, 0.0).is_empty());
        g.reset();
        assert_eq!(g.state, vec![GateState::Closed; 2]);
        assert_eq!(g.penalty, 0.0);
        // a frame hitch over both gates resolves both
        assert!(g.update(10.0, 30.0).is_empty());
        assert_eq!(g.update(350.0, 30.0), vec![GateEvent::Rude(0), GateEvent::Rude(1)]);
        assert_eq!(g.penalty, 2.0 * GATE_PENALTY);
        // a reset back behind a snapped gate does not snap it again
        assert!(g.update(80.0, 0.0).is_empty());
        assert!(g.update(120.0, 20.0).is_empty());
    }

    #[test]
    fn church_run_has_its_set_pieces() {
        let d = resolve("sp-church-run").unwrap();
        let t = Track::generate(&d.stage.params);
        let gates = gate_positions(&t);
        assert_eq!(gates.len(), d.gates.len());
        for (s, p) in &gates {
            assert!(*s > t.start_s + 100.0 && *s < t.finish_s - 100.0, "gate at {s}");
            assert!(t.query(p.pos, None).dist < 0.5, "gate not on the road");
        }
        let church: Vec<&Prop> = t.props.iter().filter(|p| p.kind == PropKind::Church).collect();
        assert_eq!(church.len(), 1);
        let q = t.query(church[0].pos, None);
        assert!(q.s > t.finish_s, "church after the finish");
        assert!(q.dist > t.samples[q.index].half_width + SHOULDER + 8.0, "church off the road: {}", q.dist);
        // nothing else stands inside the church
        assert!(t.props.iter().filter(|p| p.kind != PropKind::Church).all(|p| p.pos.distance(church[0].pos) > 7.0));
        // a plain track has none of it
        let mut plain = d.stage.params.clone();
        plain.special = None;
        let t2 = Track::generate(&plain);
        assert!(!t2.props.iter().any(|p| matches!(p.kind, PropKind::Church | PropKind::WeddingGate)));
    }
}
