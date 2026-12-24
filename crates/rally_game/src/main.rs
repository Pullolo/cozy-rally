#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Cozy Rally — a cosy procedural rally racer.
mod audio;
mod camera;
mod cinematic;
mod fx;
mod game;
mod campaign_mode;
mod gameplay;
mod line_assist;
mod campaign_data;
mod car_perf;
mod campaign_screens;
mod championship_mode;
mod championship_screens;
mod hud;
mod input;
mod models;
mod night;
mod online;
mod online_champ;
mod pacenotes_hud;
mod platform;
mod touch;
mod track_preview;
mod weather_view;
mod render;
mod settings;
mod special_mode;
mod special_screens;
mod display;
mod dotfont;
mod fireworks;
mod spectate;
mod ui;

/// Android entry point: the Java activity (android/java) loads librally_game.so and miniquad
/// calls `quad_main` on its render thread.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "C" fn quad_main() {
    main();
}

use cinematic::Cinematic;
use game::{PlayerSlot, RaceSession, SessionConfig};
use hud::HudState;
use input::Scheme;
use macroquad::prelude::*;
use rally_core::biome::{Biome, ALL_BIOMES};
use rally_core::race::format_time;
use rally_core::track::{LayoutKind, TrackParams};
use rally_core::vehicle::car_specs;
use rally_core::weather::{ConditionsSpec, WeatherPreset};
use render::gpu::{DrawParams, Environment, Gpu, View};
use ui::*;

fn window_conf() -> Conf {
    let s = settings::load();
    // COZY_WINDOW=1920x1080 for resolution testing
    let (ww, wh) = std::env::var("COZY_WINDOW").ok().and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).unwrap_or((1280, 720));
    Conf {
        window_title: "Cozy Rally".to_owned(),
        window_width: ww,
        window_height: wh,
        high_dpi: true,
        // phones: always immersive (no system bars, drawn under the camera cutout)
        // (windowed fullscreen starts as a window and goes borderless on the first frames)
        fullscreen: s.display == display::FULLSCREEN || platform::MOBILE,
        sample_count: std::env::var("COZY_MSAA").ok().and_then(|v| v.parse().ok()).unwrap_or(4),
        window_resizable: true,
        ..Default::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Title,
    Setup,
    Loading,
    Race,
    Results,
    Help,
    Settings,
    Campaign,
    StageIntro,
    StageResults,
    Leaderboard,
    Online,
    /// Event races: the event of the day + the specials (special_screens.rs)
    Specials,
    /// World Championship (championship_screens.rs: hub, new season, stage intro, results)
    Championship,
}

impl Screen {
    fn is_menu(self) -> bool {
        matches!(self, Screen::Title | Screen::Setup | Screen::Help | Screen::Settings | Screen::Campaign | Screen::StageIntro | Screen::Leaderboard | Screen::Online | Screen::Specials | Screen::Championship)
    }
}

struct Setup {
    split: bool,
    cars: [usize; 2],
    paints: [usize; 2],
    biome: usize, // 0 = random
    length: u8,
    seed: u64,
    laps: u32,
    opponents: usize,
    difficulty: usize,
    assists: usize,
    /// Track surface preset (index into SURFACES == rally_core::surfacemap::SURFACE_MODES order)
    surface_mode: usize,
    /// Track difficulty (index into TRACK_DIFFICULTY)
    track_difficulty: usize,
    /// [gameplay] index into gameplay::GameMode::ALL
    mode: usize,
    /// 0 = Rally, 1 = Circuit
    discipline: usize,
    /// Circuit picker: 0 = Random, i = circuits()[i - 1]
    circuit: usize,
    /// Random circuit size: 0 Sprint, 1 Grand Prix, 2 Ring, 3 Nordring
    circuit_size: usize,
    /// Night race (headlights)
    night: bool,
    /// Rally route: 0 = loop raced over laps, 1 = stage from A to B
    route: usize,
    /// Stage length (index into STAGE_KM)
    stage_len: usize,
    /// Weather (index into WEATHERS)
    weather: usize,
    /// Online race: assist preset everyone uses (0 = each player's own, i = ASSISTS[i - 1])
    online_assists: usize,
    /// Online race: everyone drives this car (None = free choice)
    online_car: Option<usize>,
    /// Online event race (discipline 2): 0 = today's event, i = specials()[i - 1]
    event: usize,
    /// Online event race: the leader's fireworks message for everyone (and its field state)
    event_msg: String,
    event_msg_edit: Option<u8>,
    /// Online championship (discipline 3): tier index and season length (ONLINE_RALLIES index)
    champ_tier: usize,
    champ_len: usize,
    /// The season's car everyone drives
    champ_car: usize,
}

const DIFFICULTY: [(&str, f32); 3] = [("Chill", 0.35), ("Normal", 0.7), ("Spicy", 1.0)];
const ASSISTS: [(&str, f32); 4] = [("Cozy", 1.3), ("Normal", 1.0), ("Sport", 0.55), ("Sim", 0.0)];
const LENGTHS: [&str; 3] = ["Short", "Medium", "Long"];
const CIRCUIT_SIZES: [&str; 4] = ["Sprint", "Grand Prix", "Ring", "Nordring"];
const DISCIPLINES: [&str; 4] = ["Rally", "Circuit", "Event", "Championship"];
/// Sensible lap counts per circuit size
const CIRCUIT_LAPS: [u32; 4] = [5, 3, 1, 1];
const SURFACES: [&str; 5] = ["Biome default", "Gravel", "Tarmac", "Snow", "Mixed"];
const TRACK_DIFFICULTY: [&str; 3] = ["Relaxed", "Rally", "Expert"];
const ROUTES: [&str; 2] = ["Loop (laps)", "Stage A to B"];
/// Quick-race stage lengths (the campaign's stages run 3..8 km)
const STAGE_KM: [(&str, f32); 3] = [("Short", 3.0), ("Medium", 5.0), ("Long", 8.0)];
/// Race weather choices
const WEATHERS: [(&str, ConditionsSpec); 13] = [
    ("Biome default", ConditionsSpec::BiomeDefault),
    ("Sunny", ConditionsSpec::Fixed(WeatherPreset::Clear)),
    ("Overcast", ConditionsSpec::Fixed(WeatherPreset::Overcast)),
    ("Drizzle", ConditionsSpec::Fixed(WeatherPreset::Drizzle)),
    ("Rain", ConditionsSpec::Fixed(WeatherPreset::Rain)),
    ("Storm", ConditionsSpec::Fixed(WeatherPreset::Storm)),
    ("Fog", ConditionsSpec::Fixed(WeatherPreset::Fog)),
    ("Snowfall", ConditionsSpec::Fixed(WeatherPreset::Snowfall)),
    ("Downpour", ConditionsSpec::Fixed(WeatherPreset::Downpour)),
    ("Thick fog", ConditionsSpec::Fixed(WeatherPreset::ThickFog)),
    ("Black ice", ConditionsSpec::Fixed(WeatherPreset::BlackIce)),
    ("Changing", ConditionsSpec::Dynamic),
    ("Storm brewing", ConditionsSpec::Storm),
];
const PAINT_NAMES: [&str; 9] = ["Strawberry", "Blueberry", "Honey", "Pistachio", "Lilac", "Tangerine", "Coconut", "Lagoon", "Sakura"];
const TIPS: [&str; 8] = [
    "Lift off and flick the handbrake into hairpins!",
    "Circuits: slicks love tarmac - brake in a straight line, stay inside the white lines.",
    "Gravel and snow are slippery - be gentle.",
    "Stuck? Press R to hop back onto the road.",
    "Press C to try the other cameras.",
    "Big jumps: ease off the throttle before landing.",
    "The grip widget turns peach when a tyre slides.",
    "Gamepad: RT/LT drive, A handbrake, Y respawn, X camera, Start pause.",
];

impl Setup {
    /// [gameplay] selected game mode
    fn mode(&self) -> gameplay::GameMode {
        gameplay::GameMode::ALL[self.mode % gameplay::GameMode::ALL.len()]
    }

    fn is_circuit(&self) -> bool {
        self.discipline == 1
    }

    /// Online event race (the leader's third discipline)
    fn is_event(&self) -> bool {
        self.discipline == 2
    }

    /// Online championship (the leader's fourth discipline)
    fn is_champ(&self) -> bool {
        self.discipline == 3
    }

    /// Rallies in the online championship being set up
    fn champ_rallies(&self) -> usize {
        rally_core::championship::ONLINE_RALLIES[self.champ_len.min(rally_core::championship::ONLINE_RALLIES.len() - 1)]
    }

    /// Event races the online leader can pick: today's event first, then every special
    fn event_choices() -> Vec<rally_core::special::SpecialDef> {
        let mut v = vec![rally_core::special::daily(rally_core::special::today())];
        v.extend(rally_core::special::specials());
        v
    }

    fn event_def(&self) -> rally_core::special::SpecialDef {
        let all = Self::event_choices();
        all[self.event.min(all.len() - 1)].clone()
    }

    /// Named circuit selected in the picker (None = random)
    fn named_circuit(&self) -> Option<rally_core::circuits::CircuitDef> {
        if self.circuit == 0 {
            return None;
        }
        rally_core::circuits::circuits().into_iter().nth(self.circuit - 1)
    }

    fn circuit_size_now(&self) -> usize {
        self.named_circuit().map(|c| c.params.length_class as usize).unwrap_or(self.circuit_size).min(3)
    }

    /// Cars offered for the discipline (rally cars for rally, circuit cars for circuits)
    fn allowed_cars(&self) -> Vec<usize> {
        let want = if self.is_circuit() { rally_core::vehicle::CarClass::Circuit } else { rally_core::vehicle::CarClass::Rally };
        let v: Vec<usize> = car_specs().iter().enumerate().filter(|(_, c)| c.class == want).map(|(i, _)| i).collect();
        if v.is_empty() { (0..car_specs().len()).collect() } else { v }
    }

    /// Keep car choices valid for the discipline (remembered per discipline in settings)
    fn fix_cars(&mut self) {
        let allowed = self.allowed_cars();
        let st = settings::get();
        let pref = if self.is_circuit() { st.car_circuit } else { st.car_rally };
        for c in self.cars.iter_mut() {
            if !allowed.contains(c) {
                *c = if allowed.contains(&pref) { pref } else { allowed[0] };
            }
        }
    }

    /// Rally stage from A to B (instead of a loop raced over laps)
    fn is_stage(&self) -> bool {
        self.is_event() || self.is_champ() || !self.is_circuit() && self.route == 1
    }

    /// Laps actually raced: a stage is one run from A to B
    fn laps_now(&self) -> u32 {
        if self.is_stage() { 1 } else { self.laps }
    }

    fn stage_km(&self) -> f32 {
        STAGE_KM[self.stage_len.min(STAGE_KM.len() - 1)].1
    }

    fn track_params(&self) -> TrackParams {
        let mut p = self.track_params_base();
        p.night |= self.night && !self.is_event();
        p
    }

    fn track_params_base(&self) -> TrackParams {
        if self.is_event() {
            // the event decides its road, weather and light
            return self.event_def().stage.params;
        }
        let weather = WEATHERS[self.weather.min(WEATHERS.len() - 1)].1;
        if self.is_circuit() {
            let mut p = match self.named_circuit() {
                Some(c) => c.params,
                None => rally_core::circuits::circuit_params(self.seed, if self.biome == 0 { None } else { Some(ALL_BIOMES[self.biome - 1]) }, self.circuit_size.min(3) as u8, self.track_difficulty.min(2) as u8),
            };
            // "Biome default" keeps a named circuit's own weather
            if self.weather != 0 {
                p.conditions = weather;
            }
            return p.with_env_overrides();
        }
        // stages use the long-stage generator setting, like the campaign's stages
        let (layout, length_class) = if self.is_stage() { (LayoutKind::PointToPoint { length_m: self.stage_km() * 1000.0 }, 2) } else { (LayoutKind::Loop, self.length) };
        TrackParams {
            seed: self.seed,
            biome: if self.biome == 0 { None } else { Some(ALL_BIOMES[self.biome - 1]) },
            length_class,
            difficulty: self.track_difficulty.min(2) as u8,
            surface: rally_core::surfacemap::SURFACE_MODES[self.surface_mode.min(4)],
            layout,
            conditions: weather,
            ..TrackParams::default()
        }
        .with_env_overrides()
    }

    /// What the online race will be (leader's choice in the setup screen)
    fn online_settings(&self, contact: bool) -> rally_net::RaceSettings {
        if self.is_champ() {
            // a championship: its stages come from the season (track and laps unused)
            let car = if self.allowed_cars().contains(&self.champ_car) { self.champ_car } else { rally_core::campaign_run::REFERENCE_CAR as usize };
            return rally_net::RaceSettings {
                track: TrackParams::default(),
                laps: 1,
                contact,
                assists: self.online_assists.checked_sub(1).map(|i| i as u8),
                same_car: Some(car as u8),
                message: None,
                champ: Some(rally_net::ChampSetup { tier: self.champ_tier.min(2) as u8, rallies: self.champ_rallies() as u8 }),
            };
        }
        // online races are always races (the Mode row is hidden there)
        rally_net::RaceSettings {
            track: self.track_params(),
            laps: self.laps_now(),
            contact,
            assists: self.online_assists.checked_sub(1).map(|i| i as u8),
            same_car: self.online_car.filter(|c| self.allowed_cars().contains(c)).map(|c| c as u8),
            message: if self.is_event() { Some(crate::dotfont::sanitize(&self.event_msg, crate::special_screens::MESSAGE_MAX)).filter(|m| !m.is_empty()) } else { None },
            champ: None,
        }
    }

    fn config(&self) -> SessionConfig {
        let mut players = vec![PlayerSlot { car: self.cars[0], paint: self.paints[0], scheme: if self.split { Scheme::Wasd } else { Scheme::Both }, name: "Player 1".into() }];
        if self.split {
            players.push(PlayerSlot { car: self.cars[1], paint: self.paints[1], scheme: Scheme::Arrows, name: "Player 2".into() });
        }
        SessionConfig {
            track: self.track_params(),
            laps: self.laps_now(),
            players,
            ai_count: if self.mode() == gameplay::GameMode::TimeTrial { 0 } else { self.opponents },
            ai_skill: DIFFICULTY[self.difficulty].1,
            assist_level: ASSISTS[self.assists].1,
            mode: self.mode(),
            online: None,
        }
    }
}

/// The on-screen pause button (bottom centre) is showing (the HUD keeps clear of it)
static PAUSE_BUTTON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn pause_button_visible() -> bool {
    PAUSE_BUTTON.load(std::sync::atomic::Ordering::Relaxed)
}

fn random_seed() -> u64 {
    (macroquad::miniquad::date::now() * 1000.0) as u64 % 1_000_000
}

fn biome_name(i: usize, seed: u64) -> String {
    if i == 0 {
        let _ = seed;
        "Surprise!".to_string()
    } else {
        ALL_BIOMES[i - 1].style().name.to_string()
    }
}

/// Short name of the track these params build: a named circuit, "<biome> <size>" for a
/// random circuit, the biome for a rally route ("Surprise!" resolved the way the track does)
fn track_label(p: &TrackParams) -> String {
    let biome = p.biome.unwrap_or_else(|| Biome::from_index((rally_core::rng::Rng::new(p.seed).next_u64() % 5) as usize)).style().name.to_string();
    if p.discipline == rally_core::track::Discipline::Circuit {
        let named = rally_core::circuits::circuits().into_iter().find(|c| c.params.seed == p.seed && c.params.length_class == p.length_class && c.params.biome == p.biome);
        return match named {
            Some(c) => c.name,
            None => format!("{} {}", biome, CIRCUIT_SIZES[(p.length_class as usize).min(3)]),
        };
    }
    biome
}

fn paint_name(i: usize) -> &'static str {
    PAINT_NAMES.get(i).copied().unwrap_or("Custom")
}

fn cam_mode(i: usize) -> camera::CamMode {
    match i {
        1 => camera::CamMode::Far,
        2 => camera::CamMode::Hood,
        _ => camera::CamMode::Chase,
    }
}

/// Pages of the title menu
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TitlePage {
    Main,
    Single,
    Multi,
}

/// Test hooks driven by environment variables (used for automated playtesting)
struct TestHooks {
    autoplay: bool,
    shots: Vec<f32>,
    shot_dir: String,
    exit_after: Option<f32>,
    split: bool,
    /// COZY_NO_HUD=1: clean frames for screenshots (no HUD, touch widgets or racing line)
    no_hud: bool,
    /// Extra state to enter once a race has loaded: "pause" or "results" (fast-forwarded)
    after_load: Option<String>,
    /// COZY_SPECTATE=1: online results start watching the race by themselves (once)
    spectate: bool,
    /// COZY_ONLINE_AUTO=1: online results go back to the lobby once official, championship
    /// views continue by themselves and the leader starts each stage
    online_auto: bool,
    /// COZY_TURBO=<k>: k simulation steps per frame while the autopilot drives
    turbo: u32,
}

impl TestHooks {
    fn from_env() -> TestHooks {
        let get = |k: &str| std::env::var(k).ok();
        TestHooks {
            autoplay: get("COZY_AUTOPLAY").is_some(),
            shots: get("COZY_SHOTS").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default(),
            shot_dir: get("COZY_SHOT_DIR").unwrap_or_else(|| ".".into()),
            exit_after: get("COZY_EXIT_AFTER").and_then(|v| v.parse().ok()),
            split: get("COZY_SPLIT").is_some(),
            no_hud: get("COZY_NO_HUD").is_some(),
            after_load: None,
            spectate: get("COZY_SPECTATE").is_some(),
            online_auto: get("COZY_ONLINE_AUTO").is_some(),
            turbo: get("COZY_TURBO").and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 20),
        }
    }
}

/// Fade-through-cream between screens. Input is blocked while it runs.
struct Transition {
    target: Option<Screen>,
    /// 1 = fading out to cream, -1 = fading in, 0 = idle
    phase: i8,
    alpha: f32,
}

const FADE_OUT: f32 = 0.22;
const FADE_IN: f32 = 0.38;

struct App {
    gpu: Gpu,
    screen: Screen,
    setup: Setup,
    session: Option<RaceSession>,
    hud: Option<HudState>,
    focus: Focus,
    preview_angle: f32,
    preview_models: Vec<(render::gpu::GpuMesh, render::gpu::GpuMesh, usize, usize)>,
    pause_focus: Focus,
    hooks: TestHooks,
    autopilots: Vec<rally_core::ai::AiDriver>,
    loading_frames: u32,
    // --- presentation
    trans: Transition,
    /// Seconds since the current screen was entered (for pop-in animations)
    screen_t: f32,
    music: audio::Music,
    /// Title attract mode: AI race on a random track filmed by a cinematic camera
    attract: Option<RaceSession>,
    attract_wait: u32,
    attract_fade: f32,
    cine: Cinematic,
    results_cine: Cinematic,
    /// Where Settings / Help return to
    settings_from: Screen,
    help_from: Screen,
    tip: usize,
    fps: f32,
    pointer_seen: f32,
    /// Campaign screens state (chapter/stage selection, local progress, active stage)
    camp: campaign_screens::CampState,
    /// World Championship screens state (view, new-season choices, the stage intro)
    champ: championship_screens::ChampState,
    /// Title menu page (kept, so leaving a mode lands back on its page) and when it opened
    title_page: TitlePage,
    title_page_t: f32,
    /// Online races (connection, lobby, the running online race)
    online: online::Online,
    /// Online championship screens (the Online screen while the server runs one)
    oc: online_champ::OcState,
    /// Map of the track the setup screen's options will build
    preview: track_preview::TrackPreview,
    /// The next race is a rerun of the last one, exactly as it was set up (Restart / Race again)
    rerun: Option<SessionConfig>,
    /// Online results: watching the friends still racing (spectate.rs)
    spectate: Option<spectate::Spectate>,
}

impl App {
    // ------------------------------------------------------------ flow

    /// Fade out, switch screen, fade in
    fn goto(&mut self, s: Screen) {
        if self.trans.phase == 0 {
            self.trans = Transition { target: Some(s), phase: 1, alpha: 0.0 };
            set_input_blocked(true);
        }
    }

    /// Switch immediately (overlays such as pause <-> settings)
    fn switch_now(&mut self, s: Screen) {
        self.enter(s);
    }

    fn enter(&mut self, s: Screen) {
        let prev = self.screen;
        if s == Screen::Race && prev == Screen::Loading {
            // the screen is fully cream now: build the track behind it, then fade in
            self.finish_loading();
            return;
        }
        self.screen = s;
        self.focus = Focus::default();
        self.screen_t = 0.0;
        self.title_page_t = 0.0;
        if prev == Screen::Settings {
            settings::save();
        }
        // Settings/Help can be opened over a paused race: only the title/setup end a race
        if matches!(s, Screen::Title | Screen::Setup | Screen::Campaign | Screen::StageIntro | Screen::Leaderboard | Screen::Online | Screen::Specials) {
            // leaving an online race for a menu: tell the server
            self.online.leave_race();
            self.end_session();
            championship_mode::clear_online();
        }
        if matches!(s, Screen::Title | Screen::Setup) {
            self.camp.active = None;
        }
        if s.is_menu() {
            self.rerun = None;
            self.spectate = None;
        }
        if s.is_menu() && self.session.is_none() {
            self.set_music(audio::Music::Menu);
        }
    }

    fn set_music(&mut self, m: audio::Music) {
        if self.music != m {
            self.music = m;
            audio::set_music(m);
        }
    }

    fn end_session(&mut self) {
        if let Some(sess) = self.session.take() {
            sess.free(&mut self.gpu);
        }
        self.hud = None;
        audio::stop_cars();
    }

    fn update_transition(&mut self) {
        let dt = get_frame_time().min(0.05);
        match self.trans.phase {
            1 => {
                self.trans.alpha += dt / FADE_OUT;
                if self.trans.alpha >= 1.0 {
                    self.trans.alpha = 1.0;
                    if let Some(t) = self.trans.target.take() {
                        self.enter(t);
                    }
                    self.trans.phase = -1;
                }
            }
            -1 => {
                self.trans.alpha -= dt / FADE_IN;
                if self.trans.alpha <= 0.0 {
                    self.trans.alpha = 0.0;
                    self.trans.phase = 0;
                    set_input_blocked(false);
                }
            }
            _ => {}
        }
        if self.trans.alpha > 0.0 {
            let a = ease_out(self.trans.alpha);
            screen_wash(Color::new(1.0, 0.97, 0.92, a), Color::new(0.99, 0.92, 0.86, a));
        }
    }

    fn start_race(&mut self) {
        self.goto(Screen::Loading);
        self.loading_frames = 0;
        self.tip = (self.tip + 1 + (random_seed() % 3) as usize) % TIPS.len();
    }

    /// Run the race on screen again exactly as it was set up: the same track, cars, rules and
    /// assists (pause menu Restart, results Race again, T in a campaign stage). A campaign run
    /// re-arms its stage; anything else is queued for `finish_loading`, which would otherwise
    /// build the Quick Race setup screen's race.
    fn restart_race(&mut self) {
        let Some(sess) = self.session.as_ref() else { return };
        let cfg = sess.config.clone();
        if cfg.mode == gameplay::GameMode::Campaign {
            campaign_mode::request_restart();
            campaign_mode::take_restart(&cfg);
            self.camp.refresh_best();
        } else {
            self.rerun = Some(cfg);
        }
        self.start_race();
    }

    fn finish_loading(&mut self) {
        self.end_session();
        self.spectate = None;
        if let Some(a) = self.attract.take() {
            a.free(&mut self.gpu);
        }
        // [gameplay] a campaign stage queued by campaign_mode::start_stage wins
        let assist = ASSISTS[self.setup.assists].1;
        let rerun = self.rerun.take();
        let mut cfg = match self.online.take_config(assist) {
            Some(c) => c,
            None => rerun.or_else(campaign_mode::take_pending_config).or_else(championship_mode::take_pending_config).unwrap_or_else(|| self.setup.config()),
        };
        if self.hooks.after_load.as_deref() == Some("results") {
            cfg.laps = 1;
        }
        let mut s = RaceSession::new(cfg, &mut self.gpu);
        self.online.session_ready(&mut s);
        championship_mode::session_ready(&mut s);
        let cam = cam_mode(settings::get().camera);
        for p in s.players.iter_mut() {
            p.cam.mode = cam;
        }
        self.autopilots = (0..s.players.len()).map(|i| rally_core::ai::AiDriver::new(0.85, i as f32 * 1.5 - 0.7)).collect();
        let mut hud = HudState::new(&s);
        if s.config.mode == gameplay::GameMode::Campaign {
            let (best, splits, medals) = self.camp.hud_reference();
            hud.set_reference(best, splits);
            hud.medals = medals;
        } else {
            self.camp.active = None;
        }
        self.hud = Some(hud);
        self.session = Some(s);
        self.screen = Screen::Race;
        self.screen_t = 0.0;
        self.focus = Focus::default();
        self.set_music(audio::Music::Race);
        if self.hooks.after_load.as_deref() == Some("results") {
            self.hooks.after_load = None;
            self.fast_forward_results();
        }
    }

    /// Test hook: let AI drive everyone until the race is over, then show results
    fn fast_forward_results(&mut self) {
        let Some(s) = self.session.as_mut() else { return };
        for i in 0..s.players.len() {
            let car = s.players[i].car;
            let skill = std::env::var("COZY_FF_SKILL").ok().and_then(|v| v.parse().ok()).unwrap_or(0.95);
            s.ais[car] = Some(rally_core::ai::AiDriver::new(skill, 0.0));
        }
        s.world.race.finish_grace = 20.0;
        let mut guard = 0;
        while !s.is_over() && guard < 20000 {
            s.update(0.1, None);
            championship_mode::frame(s);
            if let Some(h) = self.hud.as_mut() {
                h.update(s, 0.1);
            }
            guard += 1;
        }
        if self.camp.active.is_some() {
            self.stage_over();
            return;
        }
        if championship_mode::finished() {
            self.champ_stage_over();
            return;
        }
        self.screen = Screen::Results;
        self.results_cine = Cinematic::orbit(s.players[0].car);
        self.results_cine.frame = vec2(-0.45, 0.42);
        self.set_music(audio::Music::Results);
    }

    // ------------------------------------------------------------ backdrops

    /// Live 3D attract-mode backdrop for menus (2D fallback while it builds)
    fn menu_backdrop(&mut self) {
        let dt = get_frame_time().min(0.05);
        if self.attract.is_none() && self.session.is_none() {
            self.attract_wait += 1;
            if self.attract_wait > 2 && std::env::var("COZY_NO_ATTRACT").is_err() {
                let seed = random_seed();
                let cfg = SessionConfig {
                    track: TrackParams { seed, biome: None, length_class: 1, ..Default::default() },
                    laps: 99,
                    players: vec![],
                    ai_count: 6,
                    ai_skill: 0.65,
                    assist_level: 1.0,
                    mode: gameplay::GameMode::Race,
                    online: None,
                };
                let mut s = RaceSession::new(cfg, &mut self.gpu);
                if let rally_core::race::RacePhase::Countdown(_) = s.world.race.phase {
                    s.world.race.phase = rally_core::race::RacePhase::Countdown(1.5);
                }
                self.cine = Cinematic::new(seed);
                // keep the action to the right of the menu column
                self.cine.frame = vec2(0.30, 0.0);
                self.attract = Some(s);
                self.attract_fade = 1.0;
            }
        }
        match self.attract.as_mut() {
            Some(a) if self.session.is_none() => {
                a.update(dt, None);
                self.cine.update(a, dt);
                let horizon = a.scene.sky_horizon;
                clear_background(Color::new(horizon[0], horizon[1], horizon[2], 1.0));
                a.draw_3d(&mut self.gpu, |_, _, _| {});
                self.attract_fade = (self.attract_fade - dt / 0.9).max(0.0);
                let dip = (self.cine.dip * 0.9).max(self.attract_fade);
                if dip > 0.0 {
                    let a = ease_out(dip);
                    screen_wash(Color::new(1.0, 0.97, 0.92, a), Color::new(0.99, 0.92, 0.86, a));
                }
            }
            _ => cozy_background(get_time() as f32),
        }
    }

    // ------------------------------------------------------------ car preview

    fn preview_model(&mut self, car: usize, paint: usize) -> usize {
        if let Some(i) = self.preview_models.iter().position(|m| m.2 == car && m.3 == paint) {
            return i;
        }
        let spec = car_specs()[car].clone();
        let m = models::car_model(&spec, models::PAINTS[paint]);
        let b = self.gpu.upload(&m.body);
        let w = self.gpu.upload(&m.wheel);
        self.preview_models.push((b, w, car, paint));
        self.preview_models.len() - 1
    }

    /// Turntable preview: car framed ~60% of the panel width, 3/4 elevated view,
    /// on a soft pastel plinth with a blurred contact shadow.
    fn draw_car_preview(&mut self, car: usize, paint: usize, x: f32, y: f32, w: f32, h: f32) {
        use render::mesh::{rgba, Vertex};
        let idx = self.preview_model(car, paint);
        let spec = car_specs()[car].clone();
        let dpi = screen_dpi_scale();
        self.gpu.begin_3d((x * dpi) as i32, (y * dpi) as i32, (w * dpi) as i32, (h * dpi) as i32, true);
        let aspect = w / h.max(1.0);
        let fov = 34f32.to_radians();
        let he = spec.half_extents;
        // apparent width of the car seen from 3/4 is about its footprint diagonal
        let span = 2.0 * (he.x * he.x + he.z * he.z).sqrt();
        // projected width at this 3/4 angle is ~75% of the footprint diagonal
        let apparent = span * 0.75;
        let tan = (fov * 0.5).tan();
        let dist_w = apparent / 0.60 * 0.5 / (tan * aspect);
        let dist_h = (he.y * 2.0 + 1.0) / 0.55 * 0.5 / tan;
        let dist = dist_w.max(dist_h);
        let ground = -0.62;
        let target = vec3(0.0, ground + he.y * 0.9, 0.0);
        let eye = target + vec3(0.62, 0.42, 0.66).normalize() * dist;
        let view = Mat4::look_at_rh(eye, target, Vec3::Y);
        let proj = Mat4::perspective_rh_gl(fov, aspect, 0.1, 100.0);
        let v = View::new(view, proj, eye);
        let env = Environment { sun_dir: vec3(-0.4, 0.8, 0.5).normalize(), sun_color: [1.0, 0.95, 0.88], ambient: [0.48, 0.5, 0.56], fog_color: [1.0, 1.0, 1.0], fog_density: 0.0, time: 0.0, night: 0.0, aurora: 0.0 };
        let rot = Mat4::from_rotation_y(self.preview_angle);
        let ride = -spec.mount_height + spec.susp_rest * 0.8 + spec.wheel_radius - 0.6;
        let m = rot * Mat4::from_translation(vec3(0.0, ride, 0.0));
        // plinth: soft peach-cream top with a slightly deeper rim (unlit so it never blows out)
        let r = span * 0.52;
        let unlit = DrawParams { unlit: 1.0, ..Default::default() };
        let mut disc = render::mesh::MeshBuilder::new();
        let rim = render::mesh::rgb([0.88, 0.79, 0.72]);
        let top = render::mesh::rgb([0.95, 0.88, 0.80]);
        disc.cylinder(Mat4::from_translation(vec3(0.0, ground - 0.12, 0.0)), r * 1.04, 0.12, 48, rim, rim);
        disc.cylinder(Mat4::from_translation(vec3(0.0, ground - 0.02, 0.0)), r, 0.03, 48, top, top);
        self.gpu.draw_builder(&disc, &v, &env, Mat4::IDENTITY, &unlit, 0);
        // blurred contact shadow (rotates with the car)
        let mut verts: Vec<Vertex> = Vec::new();
        let mut ids: Vec<u16> = Vec::new();
        let ring = 24u16;
        let sy = ground + 0.02;
        verts.push(Vertex { pos: [0.0, sy, 0.0], normal: [0.0, 1.0, 0.0], color: rgba([0.25, 0.15, 0.2], 0.38) });
        for k in 0..ring {
            let a = k as f32 / ring as f32 * std::f32::consts::TAU;
            let p = rot.transform_point3(vec3(a.cos() * (he.x + 0.35), 0.0, a.sin() * (he.z + 0.3)));
            verts.push(Vertex { pos: [p.x, sy, p.z], normal: [0.0, 1.0, 0.0], color: rgba([0.25, 0.15, 0.2], 0.0) });
        }
        for k in 0..ring {
            ids.extend_from_slice(&[0, 1 + k, 1 + (k + 1) % ring]);
        }
        self.gpu.draw_dynamic(&verts, &ids, &v, &env, Mat4::IDENTITY, &unlit, 1);
        let (body, wheel, _, _) = &self.preview_models[idx];
        self.gpu.draw(body, &v, &env, m, &DrawParams { rim: 0.5, ..Default::default() }, false);
        let mounts = [
            vec3(-spec.half_track, spec.mount_height, -spec.cg_to_front),
            vec3(spec.half_track, spec.mount_height, -spec.cg_to_front),
            vec3(-spec.half_track, spec.mount_height, spec.cg_to_rear),
            vec3(spec.half_track, spec.mount_height, spec.cg_to_rear),
        ];
        for mt in mounts {
            let wm = m * Mat4::from_translation(mt - Vec3::Y * spec.susp_rest * 0.8);
            self.gpu.draw(wheel, &v, &env, wm, &DrawParams::default(), false);
        }
        // headlights (unlit, glowing like in the race) + translucent glass last, cached per car/paint
        thread_local! {
            static PREVIEW_EXTRAS: std::cell::RefCell<Vec<(usize, usize, render::mesh::MeshBuilder, render::mesh::MeshBuilder)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        PREVIEW_EXTRAS.with(|cache| {
            let mut cache = cache.borrow_mut();
            let i = match cache.iter().position(|e| e.0 == car && e.1 == paint) {
                Some(i) => i,
                None => {
                    let cm = models::car_model(&spec, models::PAINTS[paint]);
                    cache.push((car, paint, cm.head_lights, cm.glass));
                    cache.len() - 1
                }
            };
            let (_, _, head, glass) = &cache[i];
            self.gpu.draw_builder(head, &v, &env, m, &DrawParams { unlit: 1.0, tint: [1.35, 1.3, 1.15, 1.0], ..Default::default() }, 0);
            self.gpu.draw_builder(glass, &v, &env, m, &DrawParams { rim: 0.8, ..Default::default() }, 1);
        });
        self.gpu.end_3d();
    }

    // ------------------------------------------------------------ screens

    fn title(&mut self) {
        self.menu_backdrop();
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let t = get_time() as f32;
        left_wash(sw * 0.55, Color::new(1.0, 0.96, 0.9, 0.55));
        let x = 64.0 * s;
        // logo: each letter bounces in, then bobs gently
        let logo_y = sh * 0.24;
        let tag = "cosy rally stages & circuit racing with friends";
        let tag_a = ((self.screen_t - 0.5) / 0.4).clamp(0.0, 1.0);
        let tw = text_size(tag, 22.0 * s).x;
        rounded_rect(x + 4.0 * s, logo_y + 26.0 * s, tw + 32.0 * s, 38.0 * s, 19.0 * s, with_alpha(CREAM, 0.9 * tag_a));
        text(tag, x + 20.0 * s, mid_baseline(logo_y + 45.0 * s, 22.0 * s), 22.0 * s, with_alpha(INK_SOFT, tag_a));
        draw_logo(x, logo_y, 100.0 * s, t, self.screen_t);
        
        let bw = 330.0 * s;
        // (id, label, colour) in menu order; ids are what `chosen` matches on. The main page
        // splits into Singleplayer / Multiplayer pages. Phones: no split-screen (one screen,
        // one touch layout), so Multiplayer goes straight to Online, and no Quit (Android apps
        // are left with Home / Back).
        const SINGLE: usize = 10;
        const MULTI: usize = 11;
        const BACK: usize = 12;
        let page = self.title_page;
        let items: Vec<(usize, &str, Color)> = match page {
            TitlePage::Main => {
                let mut v = vec![(SINGLE, "Singleplayer", mix(BUTTER, PEACH, 0.45)), (MULTI, "Multiplayer", SKY), (4, "Settings", LAVENDER), (5, "How to play", MINT)];
                if !platform::MOBILE {
                    v.push((6, "Quit", CREAM));
                }
                v
            }
            TitlePage::Single => vec![(8, "Championship", mix(BUTTER, PEACH, 0.45)), (0, "Campaign", BUTTER), (7, "Event races", mix(PEACH, BERRY, 0.35)), (1, "Quick race", PEACH), (BACK, "Back", CREAM)],
            TitlePage::Multi => vec![(3, "Online", BERRY), (2, "Split-screen", SKY), (BACK, "Back", CREAM)],
        };
        let items_n = items.len() as f32;
        let mut y = (sh * 0.38).max(logo_y + 84.0 * s);
        // fit the column between the tagline and the footer hint (short / tall windows):
        // shrink buttons and gaps together, and start higher when even that isn't enough
        // sub pages sit on a card with a header (badge, title, one line about the page)
        let header = if page == TitlePage::Main { 0.0 } else { 74.0 * s };
        let pad = if page == TitlePage::Main { 0.0 } else { 16.0 * s };
        let bottom = sh - 54.0 * s - pad * 1.5;
        let (mut bh, mut gap) = (56.0 * s, 13.0 * s);
        let need = header + items_n * bh + (items_n - 1.0) * gap;
        if y + need > bottom {
            let k = ((bottom - y) / need).max(0.72);
            bh *= k;
            gap *= k;
            let need = header + items_n * bh + (items_n - 1.0) * gap;
            y = (bottom - need).max(logo_y + 70.0 * s + pad);
        }
        // the page's buttons slide in each time it opens
        let since = (self.screen_t - self.title_page_t).max(0.0);
        if page != TitlePage::Main {
            let a = ease_out((since / 0.3).clamp(0.0, 1.0));
            let (title, about, col) = match page {
                TitlePage::Single => ("Singleplayer", "Race on your own", mix(BUTTER, PEACH, 0.45)),
                _ => ("Multiplayer", "Race with friends", SKY),
            };
            let need = header + items_n * bh + (items_n - 1.0) * gap;
            let cx = x - pad - (1.0 - a) * 30.0 * s;
            panel_tinted(cx, y - pad, bw + 2.0 * pad, need + 2.0 * pad, CREAM, 0.94 * a);
            // badge: one helmet, or two side by side
            let br = 27.0 * s;
            let (bx, by) = (cx + pad + br, y + br + 2.0 * s);
            circle(bx, by + 2.5 * s, br, with_alpha(shade(col, 0.75), a));
            circle(bx, by, br, with_alpha(col, a));
            circle(bx, by, br - 3.0 * s, with_alpha(lighten(col, 0.25), a));
            let helmet = |hx: f32, hy: f32, r: f32, fill: Color| {
                circle(hx, hy, r, with_alpha(INK, 0.85 * a));
                circle(hx, hy, r - 2.0 * s, with_alpha(fill, a));
                rounded_rect(hx - r * 0.15, hy - r * 0.45, r * 1.0, r * 0.5, r * 0.25, with_alpha(INK, 0.85 * a));
                rounded_rect(hx - r * 0.05, hy - r * 0.35, r * 0.75, r * 0.28, r * 0.14, with_alpha(SKY, a));
                rounded_rect(hx - r * 1.05, hy - r * 0.08, r * 1.0, r * 0.22, r * 0.11, with_alpha(BERRY, a));
            };
            if page == TitlePage::Single {
                helmet(bx + 1.0 * s, by + 1.0 * s, 17.0 * s, CREAM);
            } else {
                helmet(bx - 6.0 * s, by + 5.0 * s, 13.0 * s, mix(CREAM, PEACH, 0.45));
                helmet(bx + 9.0 * s, by - 3.0 * s, 13.0 * s, CREAM);
            }
            let tx = bx + br + 14.0 * s;
            text_outlined(title, tx, by + 3.0 * s, 34.0 * s, with_alpha(CREAM, a));
            text(about, tx + 2.0 * s, by + 25.0 * s, 16.0 * s, with_alpha(INK_SOFT, a));
            rounded_rect(cx + pad, y + header - 12.0 * s, bw, 2.0 * s, 1.0 * s, with_alpha(INK, 0.1 * a));
            y += header;
        }
        self.focus.begin(items.len());
        let mut chosen = None;
        for (i, (id, label, col)) in items.iter().enumerate() {
            // staggered slide-in
            let k = ease_back(((since - if page == TitlePage::Main { 0.15 } else { 0.0 } - i as f32 * 0.06) / 0.4).clamp(0.0, 1.0));
            let bx = x - (1.0 - k) * 60.0 * s;
            if button(&mut self.focus, label, bx, y, bw, bh, *col) {
                chosen = Some(*id);
            }
            y += bh + gap;
        }
        if chosen.is_none() && self.focus.back && page != TitlePage::Main {
            chosen = Some(BACK);
        }
        let open = |app: &mut App, p: TitlePage| {
            app.title_page = p;
            app.title_page_t = app.screen_t;
            app.focus = Focus::default();
        };
        match chosen {
            Some(SINGLE) => open(self, TitlePage::Single),
            Some(MULTI) if platform::MOBILE => {
                self.setup.split = false;
                self.goto(Screen::Online);
            }
            Some(MULTI) => open(self, TitlePage::Multi),
            Some(BACK) => open(self, TitlePage::Main),
            _ => {}
        }
        match chosen {
            Some(8) => {
                self.champ.open();
                self.goto(Screen::Championship);
            }
            Some(0) => {
                self.camp.leave_events();
                self.goto(Screen::Campaign);
            }
            Some(7) => {
                self.camp.enter_events();
                self.goto(Screen::Specials);
            }
            Some(1) => {
                self.setup.split = false;
                self.goto(Screen::Setup);
            }
            Some(2) => {
                self.setup.split = true;
                self.goto(Screen::Setup);
            }
            Some(3) => {
                self.setup.split = false;
                self.goto(Screen::Online);
            }
            Some(4) => {
                self.settings_from = Screen::Title;
                self.goto(Screen::Settings);
            }
            Some(5) => {
                self.help_from = Screen::Title;
                self.goto(Screen::Help);
            }
            Some(6) => std::process::exit(0),
            _ => {}
        }
        // footer: now showing + hint
        if let Some(a) = &self.attract {
            let label = format!("Now showing: {}", a.track().style.name);
            let w = text_size(&label, 18.0 * s).x + 30.0 * s;
            rounded_rect(sw - w - 20.0 * s, sh - 50.0 * s, w, 32.0 * s, 16.0 * s, with_alpha(CREAM, 0.85));
            text_mid(&label, sw - w * 0.5 - 20.0 * s, sh - 34.0 * s, 18.0 * s, INK_SOFT);
        }
        let hint = if platform::MOBILE { "Tap to choose" } else { "Arrows / mouse to choose  -  Enter to go" };
        text(hint, x, sh - 26.0 * s, 17.0 * s, with_alpha(INK_SOFT, 0.9));
    }

    fn help(&mut self) {
        let over_race = self.session.is_some();
        if over_race {
            self.draw_race_frozen();
            draw_rectangle(0.0, 0.0, screen_width(), screen_height(), Color::new(0.24, 0.18, 0.3, 0.35));
        } else {
            self.menu_backdrop();
            screen_wash(Color::new(1.0, 0.96, 0.9, 0.35), Color::new(1.0, 0.94, 0.88, 0.5));
        }
        let s = scale();
        let w = 820.0 * s;
        let h = 580.0 * s;
        let pop_k = ease_back((self.screen_t / 0.35).min(1.0));
        let x = (screen_width() - w) * 0.5;
        let y = (screen_height() - h) * 0.5 + (1.0 - pop_k) * 40.0 * s;
        panel(x, y, w, h);
        text_mid("How to play", x + w * 0.5, y + 44.0 * s, 40.0 * s, INK);
        text_mid("Rally stages on gravel, mud & snow  -  circuit races on tarmac with slicks", x + w * 0.5, y + 76.0 * s, 17.0 * s, INK_SOFT);
        let rows: [(&str, &[&str], &[&str]); 8] = [
            ("Drive", &["W", "A", "S", "D"], &["Up", "Left", "Down", "Right"]),
            ("Handbrake", &["Space"], &["R-Shift"]),
            ("Respawn on track", &["R"], &["Backspace"]),
            ("Change camera", &["C"], &["R-Ctrl"]),
            ("Pace notes on/off", &["N"], &[]),
            ("Racing line", &["L"], &["LB"]),
            ("Pause", &["Esc"], &["P"]),
            ("Menus", &["Enter"], &["Esc"]),
        ];
        let col1 = x + 44.0 * s;
        let col2 = x + 300.0 * s;
        let col3 = x + 560.0 * s;
        text("Solo  /  Player 1", col2, y + 104.0 * s, 18.0 * s, INK_SOFT);
        text("Also solo  /  Player 2", col3, y + 104.0 * s, 18.0 * s, INK_SOFT);
        let ks = 32.0 * s;
        for (i, (label, a, b)) in rows.iter().enumerate() {
            let ry = y + 140.0 * s + i as f32 * 41.0 * s;
            if i % 2 == 0 {
                rounded_rect(x + 24.0 * s, ry - 19.0 * s, w - 48.0 * s, 38.0 * s, 12.0 * s, with_alpha(CREAM_DEEP, 0.6));
            }
            text(label, col1, mid_baseline(ry, 22.0 * s), 22.0 * s, INK);
            let mut kx = col2;
            for k in a.iter() {
                kx += keycap(k, kx, ry, ks) + 6.0 * s;
            }
            let mut kx = col3;
            for k in b.iter() {
                kx += keycap(k, kx, ry, ks) + 6.0 * s;
            }
        }
        let ty = y + h - 128.0 * s;
        rounded_rect(x + 24.0 * s, ty, w - 48.0 * s, 44.0 * s, 14.0 * s, with_alpha(BUTTER, 0.55));
        text_mid(&format!("Tip: {}", TIPS[(get_time() / 5.0) as usize % TIPS.len()]), x + w * 0.5, ty + 22.0 * s, 20.0 * s, INK);
        self.focus.begin(1);
        let back = button_back(&mut self.focus, "Back", x + w * 0.5 - 110.0 * s, y + h - 70.0 * s, 220.0 * s, 50.0 * s, PEACH);
        if back || self.focus.back {
            if self.focus.back {
                audio::ui_sound(audio::UiSound::Back);
            }
            let to = self.help_from;
            if over_race {
                self.switch_now(to);
            } else {
                self.goto(to);
            }
        }
    }

    fn setup_screen(&mut self) {
        self.menu_backdrop();
        screen_wash(Color::new(1.0, 0.96, 0.9, 0.30), Color::new(1.0, 0.94, 0.88, 0.45));
        self.preview_angle += get_frame_time() * 0.6;
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let appear = ease_back((self.screen_t / 0.4).min(1.0));
        let specs = car_specs();
        // the online leader picks the race here: no own car rows (cars are picked in the
        // lobby), no AI rows, online rules instead, and the map on the right
        let online = self.online.setup_for_online;
        let players = if self.setup.split { 2 } else { 1 };
        let car_rows = if online { 0 } else { players };
        // left: options panel with two columns (car + race | track); right: car preview(s) or map
        let margin = 24.0 * s;
        let w = ((sw - 3.0 * margin) * 0.62).max(560.0 * s).min(sw - 2.0 * margin);
        let x = margin - (1.0 - appear) * 50.0 * s;
        let y = margin;
        let h = sh - 2.0 * margin;
        panel(x, y, w, h);
        let tt = !online && self.setup.mode() == gameplay::GameMode::TimeTrial; // [gameplay] no opponents in time trial
        let champ = online && self.setup.is_champ();
        let title = if champ {
            "Online championship"
        } else if online {
            "Online race setup"
        } else if tt {
            if self.setup.split { "Split-screen time trial" } else { "Time trial" }
        } else if self.setup.split {
            "Split-screen race"
        } else {
            "Solo race"
        };
        text(title, x + 26.0 * s, y + 50.0 * s, 38.0 * s, INK);
        if !online && (self.setup.is_event() || self.setup.is_champ()) {
            // event races and championships have their own screens in solo play
            self.setup.discipline = 0;
        }
        let circuit = self.setup.is_circuit();
        let event = self.setup.is_event();
        let champ = self.setup.is_champ();
        let named = self.setup.named_circuit();
        let stage = self.setup.is_stage();
        // track column: Discipline + (rally: 6 rows | random circuit: 5 rows | named circuit: 1 row | event / championship: 2 rows)
        let track_rows = 1 + if event || champ { 2 } else if circuit { if named.is_some() { 1 } else { 5 } } else { 6 };
        // race column: [Mode] [Laps] (online: Collisions, Assists, Car | solo: [Opponents, AI mood], Assists) Time, Weather
        let laps_row = if stage { 0 } else { 1 };
        // (events and championships set their own time and weather)
        let race_rows = if online { laps_row + 3 + if event || champ { 0 } else { 2 } } else { 1 + laps_row + if tt { 0 } else { 2 } + 1 + 2 };
        let rows = car_rows * 2 + race_rows + track_rows + 2;
        self.focus.begin(rows);
        let gap = 22.0 * s;
        let cw = (w - 2.0 * 26.0 * s - gap) * 0.5;
        let ax = x + 26.0 * s;
        let bx = ax + cw + gap;
        let head_h = 30.0 * s;
        let top = y + 72.0 * s;
        let button_h = 54.0 * s;
        // tallest column, plus two section headers
        let col_rows = (car_rows * 2 + race_rows).max(track_rows) as f32;
        let avail = h - (top - y) - 2.0 * head_h - button_h - 34.0 * s;
        let rh = (avail / col_rows - 8.0 * s).clamp(30.0 * s, 48.0 * s);
        let step = rh + 8.0 * s;
        let lfs = (rh * 0.44).min(27.0 * s);
        let label_w = ["Opponents", "Difficulty", "Discipline", "P1 paint", "Scenery", "Collisions", "Weather"].iter().map(|l| text_size(l, lfs).x).fold(0.0, f32::max);
        self.focus.label_w = Some(label_w + 4.0 * s);
        let wrap = |v: usize, d: i32, n: usize| ((v as i32 + d).rem_euclid(n as i32)) as usize;
        let section = |label: &str, sx: f32, sy: f32| {
            text(label, sx + 4.0 * s, sy + 18.0 * s, 19.0 * s, INK_SOFT);
            let tw = text_size(label, 19.0 * s).x;
            rounded_rect(sx + tw + 16.0 * s, sy + 11.0 * s, cw - tw - 20.0 * s, 2.0 * s, 1.0, with_alpha(INK, 0.12));
        };
        // --- column A: cars, then race options
        let mut ay = top;
        if !online {
            section(if players == 2 { "Drivers" } else { "Your car" }, ax, ay);
            ay += head_h;
            for p in 0..players {
                let label = if players == 2 { format!("P{} car", p + 1) } else { "Car".into() };
                let allowed = self.setup.allowed_cars();
                let pos = allowed.iter().position(|c| *c == self.setup.cars[p]).unwrap_or(0);
                if allowed.len() > 1 {
                    let d = selector(&mut self.focus, &label, specs[self.setup.cars[p]].name, ax, ay, cw, rh, [PEACH, SKY][p]);
                    self.setup.cars[p] = allowed[wrap(pos, d, allowed.len())];
                } else {
                    selector_locked(&mut self.focus, &label, specs[self.setup.cars[p]].name, "only car", ax, ay, cw, rh, [PEACH, SKY][p]);
                }
                ay += step;
                let paint = self.setup.paints[p];
                let d = selector_swatch(&mut self.focus, if players == 2 { &["P1 paint", "P2 paint"][p] } else { "Paint" }, paint_name(paint), Some(rgb3(models::PAINTS[paint])), ax, ay, cw, rh, [PEACH, SKY][p]);
                self.setup.paints[p] = wrap(self.setup.paints[p], d, models::PAINTS.len());
                ay += step;
            }
            ay += 6.0 * s;
        }
        section(if online { "Rules" } else { "Race" }, ax, ay);
        ay += head_h;
        if !online {
            let d = selector(&mut self.focus, "Mode", self.setup.mode().name(), ax, ay, cw, rh, LAVENDER); // [gameplay]
            self.setup.mode = wrap(self.setup.mode, d, gameplay::GameMode::ALL.len());
            ay += step;
        }
        if !stage {
            let d = selector(&mut self.focus, "Laps", &format!("{}", self.setup.laps), ax, ay, cw, rh, BUTTER);
            let max_laps = if circuit { 12 } else { 6 };
            self.setup.laps = ((self.setup.laps as i32 + d - 1).rem_euclid(max_laps) + 1) as u32;
            ay += step;
        }
        if online {
            let d = selector(&mut self.focus, "Collisions", if self.online.contact { "Contact" } else { "Ghost cars" }, ax, ay, cw, rh, BUTTER);
            if d != 0 {
                self.online.contact = !self.online.contact;
            }
            ay += step;
            let an = if self.setup.online_assists == 0 { "Own choice" } else { ASSISTS[self.setup.online_assists - 1].0 };
            let d = selector(&mut self.focus, "Assists", an, ax, ay, cw, rh, LAVENDER);
            self.setup.online_assists = wrap(self.setup.online_assists, d, ASSISTS.len() + 1);
            ay += step;
            let allowed = self.setup.allowed_cars();
            if champ {
                // a championship: one car for everyone all season (the rivals' times are set
                // by the course car in it)
                if !allowed.contains(&self.setup.champ_car) {
                    self.setup.champ_car = allowed[0];
                }
                let pos = allowed.iter().position(|c| *c == self.setup.champ_car).unwrap_or(0);
                let d = selector(&mut self.focus, "Car", specs[self.setup.champ_car].name, ax, ay, cw, rh, PEACH);
                self.setup.champ_car = allowed[wrap(pos, d, allowed.len())];
            } else {
                // Car: free choice, or everyone in the same car (a spec race)
                let cur = self.setup.online_car.filter(|c| allowed.contains(c));
                let d = selector(&mut self.focus, "Car", cur.map_or("Free choice", |c| specs[c].name), ax, ay, cw, rh, PEACH);
                if d != 0 {
                    let i = cur.and_then(|c| allowed.iter().position(|a| *a == c)).map_or(0, |i| i + 1);
                    let n = wrap(i, d, allowed.len() + 1);
                    self.setup.online_car = if n == 0 { None } else { Some(allowed[n - 1]) };
                }
            }
            ay += step;
        } else {
            if !tt {
                let d = selector(&mut self.focus, "Opponents", &format!("{}", self.setup.opponents), ax, ay, cw, rh, BUTTER);
                self.setup.opponents = wrap(self.setup.opponents, d, 8 - players + 1);
                ay += step;
                let d = selector(&mut self.focus, "AI mood", DIFFICULTY[self.setup.difficulty].0, ax, ay, cw, rh, BUTTER);
                self.setup.difficulty = wrap(self.setup.difficulty, d, DIFFICULTY.len());
                ay += step;
            }
            let d = selector(&mut self.focus, "Assists", ASSISTS[self.setup.assists].0, ax, ay, cw, rh, LAVENDER);
            self.setup.assists = wrap(self.setup.assists, d, ASSISTS.len());
            if d != 0 {
                // keep the Settings screen's Assists in sync with the setup choice
                let a = self.setup.assists;
                settings::update(|s| s.assists = a);
                settings::save();
            }
            ay += step;
        }
        if !event && !champ {
            let d = selector(&mut self.focus, "Time", if self.setup.night { "Night" } else { "Day" }, ax, ay, cw, rh, LAVENDER);
            if d != 0 {
                self.setup.night = !self.setup.night;
            }
            ay += step;
            let d = selector(&mut self.focus, "Weather", WEATHERS[self.setup.weather.min(WEATHERS.len() - 1)].0, ax, ay, cw, rh, SKY);
            self.setup.weather = wrap(self.setup.weather.min(WEATHERS.len() - 1), d, WEATHERS.len());
        } else {
            ay -= step;
        }
        if online {
            // how the online flow goes on from here
            let hints = if champ {
                ["Everyone drives the car set above; paint is free.", "\"Set championship\" shows it to everyone in the lobby.", "Everyone in the lobby when it starts gets a seat."]
            } else {
                [
                    if self.setup.online_car.is_some() { "Everyone drives the car set above; paint is free." } else { "Everyone picks their own car in the lobby." },
                    "\"Set race\" shows it to everyone in the lobby.",
                    "You start the race from the lobby once all are ready.",
                ]
            };
            for (i, l) in hints.iter().enumerate() {
                let fs = (16.0 * s).min((cw - 8.0 * s) / text_size(l, 16.0 * s).x.max(1.0) * 16.0 * s);
                text(l, ax + 4.0 * s, ay + step + 24.0 * s + i as f32 * 24.0 * s, fs, INK_SOFT);
            }
        }
        // --- column B: track options
        let mut by = top;
        section("Track", bx, by);
        by += head_h;
        // online: Rally / Circuit / Event / Championship; solo: Rally / Circuit (events and the
        // championship have their own screens)
        let n_disc = if online { 4 } else { 2 };
        let d = selector(&mut self.focus, "Discipline", DISCIPLINES[self.setup.discipline.min(n_disc - 1)], bx, by, cw, rh, SKY);
        if d != 0 {
            self.setup.discipline = wrap(self.setup.discipline.min(n_disc - 1), d, n_disc);
            self.setup.fix_cars();
            self.setup.laps = if self.setup.is_circuit() { CIRCUIT_LAPS[self.setup.circuit_size_now()] } else { 3 };
            return;
        }
        by += step;
        if champ {
            let tiers = rally_core::championship::Tier::ALL;
            let d = selector(&mut self.focus, "Tier", tiers[self.setup.champ_tier.min(2)].name(), bx, by, cw, rh, PEACH);
            self.setup.champ_tier = wrap(self.setup.champ_tier.min(2), d, tiers.len());
            by += step;
            let lens = rally_core::championship::ONLINE_RALLIES;
            let n = self.setup.champ_rallies();
            let d = selector(&mut self.focus, "Length", &format!("{} ({n} rallies)", ["Short", "Medium", "Long"][self.setup.champ_len.min(2)]), bx, by, cw, rh, MINT);
            self.setup.champ_len = wrap(self.setup.champ_len.min(lens.len() - 1), d, lens.len());
            by += step;
        } else if event {
            let all = Setup::event_choices();
            let cur = self.setup.event.min(all.len() - 1);
            let label = if cur == 0 { format!("Today: {}", all[0].name()) } else { all[cur].name().to_string() };
            let d = selector(&mut self.focus, "Event", &label, bx, by, cw, rh, PEACH);
            if d != 0 {
                self.setup.event = wrap(cur, d, all.len());
                return;
            }
            by += step;
            let mut ed = self.setup.event_msg_edit;
            text_field(&mut self.focus, &mut ed, 0, "Fireworks", &mut self.setup.event_msg, crate::special_screens::MESSAGE_MAX, TextKind::Plain, bx, by, cw, rh);
            if self.setup.event_msg_edit.is_some() && ed.is_none() {
                self.setup.event_msg = crate::dotfont::sanitize(&self.setup.event_msg, crate::special_screens::MESSAGE_MAX);
            }
            self.setup.event_msg_edit = ed;
            by += step;
        } else if circuit {
            let circuits = rally_core::circuits::circuits();
            let name = named.as_ref().map(|c| c.name.replace("Grand Prix", "GP").replace("International", "Int'l")).unwrap_or_else(|| "Random".into());
            let d = selector(&mut self.focus, "Circuit", &name, bx, by, cw, rh, SKY);
            if d != 0 {
                self.setup.circuit = wrap(self.setup.circuit, d, circuits.len() + 1);
                self.setup.laps = CIRCUIT_LAPS[self.setup.circuit_size_now()];
                return;
            }
            by += step;
            if named.is_none() {
                let d = selector(&mut self.focus, "Size", CIRCUIT_SIZES[self.setup.circuit_size.min(3)], bx, by, cw, rh, MINT);
                if d != 0 {
                    self.setup.circuit_size = wrap(self.setup.circuit_size, d, 4);
                    self.setup.laps = CIRCUIT_LAPS[self.setup.circuit_size];
                }
                by += step;
                let d = selector(&mut self.focus, "Scenery", &biome_name(self.setup.biome, self.setup.seed), bx, by, cw, rh, MINT);
                self.setup.biome = wrap(self.setup.biome, d, ALL_BIOMES.len() + 1);
                by += step;
                let d = selector(&mut self.focus, "Difficulty", ["Flowing", "Technical", "Tricky"][self.setup.track_difficulty.min(2)], bx, by, cw, rh, MINT);
                self.setup.track_difficulty = wrap(self.setup.track_difficulty, d, 3);
                by += step;
                let d = selector(&mut self.focus, "Seed", &format!("{}", self.setup.seed), bx, by, cw, rh, MINT);
                if d != 0 {
                    self.setup.seed = random_seed();
                }
                by += step;
            }
        } else {
            // rally: a loop raced over laps, or a stage from A to B
            let d = selector(&mut self.focus, "Route", ROUTES[self.setup.route.min(1)], bx, by, cw, rh, SKY);
            if d != 0 {
                self.setup.route = 1 - self.setup.route.min(1);
                return;
            }
            by += step;
            let d = selector(&mut self.focus, "Scenery", &biome_name(self.setup.biome, self.setup.seed), bx, by, cw, rh, MINT);
            self.setup.biome = wrap(self.setup.biome, d, ALL_BIOMES.len() + 1);
            by += step;
            let d = selector(&mut self.focus, "Surface", SURFACES[self.setup.surface_mode], bx, by, cw, rh, MINT);
            self.setup.surface_mode = wrap(self.setup.surface_mode, d, SURFACES.len());
            by += step;
            let d = selector(&mut self.focus, "Difficulty", TRACK_DIFFICULTY[self.setup.track_difficulty], bx, by, cw, rh, MINT);
            self.setup.track_difficulty = wrap(self.setup.track_difficulty, d, TRACK_DIFFICULTY.len());
            by += step;
            if stage {
                let (n, km) = STAGE_KM[self.setup.stage_len.min(STAGE_KM.len() - 1)];
                let d = selector(&mut self.focus, "Length", &format!("{n} ({km:.0} km)"), bx, by, cw, rh, MINT);
                self.setup.stage_len = wrap(self.setup.stage_len.min(STAGE_KM.len() - 1), d, STAGE_KM.len());
            } else {
                let d = selector(&mut self.focus, "Length", LENGTHS[self.setup.length as usize], bx, by, cw, rh, MINT);
                self.setup.length = wrap(self.setup.length as usize, d, 3) as u8;
            }
            by += step;
            let d = selector(&mut self.focus, "Seed", &format!("{}", self.setup.seed), bx, by, cw, rh, MINT);
            if d != 0 {
                self.setup.seed = random_seed();
            }
            by += step;
        }
        // the track the options build (background preview: map in the card / on the right;
        // a championship's stages come from its season)
        let params = self.setup.track_params();
        let preview = if champ { None } else { self.preview.get(&params) };
        // a little track card under the track options: what you'll get
        let card_h = (ay + step - by).min(if named.is_some() { 190.0 } else { 130.0 } * s);
        if card_h > 60.0 * s {
            let card_y = by + 4.0 * s;
            let ch = card_h - 8.0 * s;
            rounded_rect(bx, card_y, cw, ch, 14.0 * s, with_alpha(CREAM_DEEP, 0.7));
            // mini map on the card's right (solo; online shows the big map on the right)
            let map_w = if !online && ch > 64.0 * s { (ch * 1.35).min(cw * 0.4) } else { 0.0 };
            if map_w > 0.0 {
                let (mx, my) = (bx + cw - map_w - 6.0 * s, card_y + 6.0 * s);
                rounded_rect(mx, my, map_w, ch - 12.0 * s, 10.0 * s, with_alpha(CREAM, 0.8));
                match &preview {
                    Some((t, fresh)) => campaign_screens::draw_mini_map(t, mx, my, map_w, ch - 12.0 * s, if *fresh { 1.0 } else { 0.35 }),
                    None => {
                        let a = get_time() as f32 * 4.0;
                        arc(mx + map_w * 0.5, my + (ch - 12.0 * s) * 0.5, 9.0 * s, 13.0 * s, a, a + 4.2, with_alpha(INK, 0.4));
                    }
                }
            }
            let tw = cw - 32.0 * s - if map_w > 0.0 { map_w + 6.0 * s } else { 0.0 };
            let opp = if online {
                if self.online.contact { "online, contact".to_string() } else { "online, ghost cars".to_string() }
            } else if tt {
                "time trial".to_string()
            } else {
                format!("{} opponents", self.setup.opponents)
            };
            let laps = self.setup.laps_now();
            let (title, line, blurb) = match (circuit, &named) {
                _ if champ => {
                    let n = self.setup.champ_rallies();
                    let tier = rally_core::championship::Tier::ALL[self.setup.champ_tier.min(2)];
                    (format!("{n} rallies, {} stages", 2 + 3 * (n - 1)), format!("{} tier  -  rivals fill the field  -  {}", tier.name(), opp), Some(tier.blurb().to_string()))
                }
                _ if event => {
                    let d = self.setup.event_def();
                    (d.name().to_string(), format!("Event race  -  {:.1} km  -  {}", d.stage.distance_km(), opp), Some(d.stage.blurb.clone()))
                }
                (true, Some(c)) => (c.name.clone(), format!("{} - {} laps - {}", CIRCUIT_SIZES[c.params.length_class.min(3) as usize], laps, opp), Some(c.blurb.clone())),
                (true, None) => ("A brand-new circuit".to_string(), format!("{} - {} laps - {}", CIRCUIT_SIZES[self.setup.circuit_size.min(3)], laps, opp), None),
                _ => {
                    let title = if self.setup.biome == 0 { "A surprise biome".to_string() } else { ALL_BIOMES[self.setup.biome - 1].style().name.to_string() };
                    let line = if stage { format!("Stage A to B  -  {:.0} km  -  {}", self.setup.stage_km(), opp) } else { format!("{} laps  -  {} track  -  {}", laps, LENGTHS[self.setup.length as usize].to_lowercase(), opp) };
                    (title, line, None)
                }
            };
            let tfs = (21.0 * s).min(tw / text_size(&title, 21.0 * s).x.max(1.0) * 21.0 * s);
            text(&title, bx + 16.0 * s, by + 36.0 * s, tfs, INK);
            let fs = (16.0 * s).min(tw / text_size(&line, 16.0 * s).x.max(1.0) * 16.0 * s);
            text(&line, bx + 16.0 * s, by + 62.0 * s, fs, INK_SOFT);
            if let Some(b) = blurb {
                // simple word wrap for the circuit blurb
                let mut lines = vec![String::new()];
                for word in b.split_whitespace() {
                    let cand = if lines.last().unwrap().is_empty() { word.to_string() } else { format!("{} {}", lines.last().unwrap(), word) };
                    if text_size(&cand, 16.0 * s).x > tw && !lines.last().unwrap().is_empty() {
                        lines.push(word.to_string());
                    } else {
                        *lines.last_mut().unwrap() = cand;
                    }
                }
                for (i, l) in lines.iter().enumerate().take(((card_h - 90.0 * s) / (22.0 * s)).max(0.0) as usize) {
                    text(l, bx + 16.0 * s, by + 92.0 * s + i as f32 * 22.0 * s, 16.0 * s, INK);
                }
            }
        }
        self.focus.label_w = None;
        // --- buttons (online: the leader only sets the race; the lobby starts it)
        let btn_y = y + h - button_h - 22.0 * s;
        let back = button_back(&mut self.focus, "Back", ax, btn_y, cw, button_h, CREAM);
        let go = button(&mut self.focus, if online && champ { "Set championship" } else if online { "Set race" } else { "Start!" }, bx, btn_y, cw, button_h, PEACH);
        if back || (self.focus.back && self.setup.event_msg_edit.is_none()) {
            if self.focus.back {
                audio::ui_sound(audio::UiSound::Back);
            }
            self.goto(if online { Screen::Online } else { Screen::Title });
            self.online.setup_for_online = false;
            return;
        }
        if go {
            let su = &self.setup;
            let (a, dsc, c, cs, car, circ, route, slen, wx) = (su.assists, su.discipline, su.circuit, su.circuit_size, su.cars[0], su.is_circuit(), su.route, su.stage_len, su.weather);
            let champ_car = su.champ_car;
            settings::update(|st| {
                st.discipline = dsc.min(1);
                if dsc == 3 {
                    st.car_rally = champ_car;
                }
                st.circuit = c;
                st.circuit_size = cs;
                st.rally_route = route;
                st.stage_len = slen;
                st.weather = wx;
                if !online {
                    st.assists = a;
                    if circ {
                        st.car_circuit = car;
                    } else {
                        st.car_rally = car;
                    }
                }
            });
            settings::save();
            if online {
                // leader picked the online race: send it to the lobby instead of starting
                self.online.setup_for_online = false;
                let rs = self.setup.online_settings(self.online.contact);
                self.online.send(&rally_net::ClientMsg::SetSettings(rs));
                self.goto(Screen::Online);
            } else {
                self.start_race();
            }
            return;
        }

        // --- online: the big map of the chosen track on the right
        let px0 = x + w + margin;
        let pw = sw - px0 - margin;
        if online && champ {
            if pw >= 180.0 * s {
                let px = px0 + (1.0 - appear) * 60.0 * s;
                online_champ::setup_panel(px, y, pw, h, self.setup.champ_rallies(), self.setup.champ_tier);
            }
            return;
        }
        if online {
            if pw >= 180.0 * s {
                let px = px0 + (1.0 - appear) * 60.0 * s;
                panel(px, y, pw, h);
                let what = if event { "Event map" } else if circuit { "Circuit map" } else if stage { "Stage map" } else { "Track map" };
                text(what, px + 22.0 * s, y + 34.0 * s, 18.0 * s, INK_SOFT);
                let prof_h = 60.0 * s;
                let map_h = h - prof_h - 110.0 * s;
                let (mx, my, mw) = (px + 16.0 * s, y + 48.0 * s, pw - 32.0 * s);
                rounded_rect(mx, my, mw, map_h, 16.0 * s, with_alpha(CREAM_DEEP, 0.7));
                match &preview {
                    Some((t, fresh)) => {
                        campaign_screens::draw_stage_map(t, mx, my, mw, map_h, 1.0);
                        campaign_screens::draw_profile(t, px + 30.0 * s, my + map_h + 30.0 * s, pw - 60.0 * s, prof_h);
                        if !fresh {
                            let a = get_time() as f32 * 4.0;
                            arc(mx + mw - 28.0 * s, my + 28.0 * s, 9.0 * s, 13.0 * s, a, a + 4.2, with_alpha(INK, 0.5));
                        }
                    }
                    None => {
                        let a = get_time() as f32 * 4.0;
                        arc(mx + mw * 0.5, my + map_h * 0.5, 16.0 * s, 22.0 * s, a, a + 4.2, with_alpha(INK, 0.4));
                        text_mid("Surveying the track...", mx + mw * 0.5, my + map_h * 0.5 + 44.0 * s, 18.0 * s, INK_SOFT);
                    }
                }
            }
            return;
        }
        // --- car previews + stats on the right
        if pw < 180.0 * s {
            return;
        }
        let ph = if players == 2 { (h - margin) * 0.5 } else { h };
        for p in 0..players {
            let py = y + p as f32 * (ph + margin);
            let px = px0 + (1.0 - appear) * 60.0 * s;
            panel(px, py, pw, ph);
            let spec = &specs[self.setup.cars[p]];
            let compact = players == 2;
            let name_size = if compact { 32.0 } else { 42.0 } * s;
            text(spec.name, px + 22.0 * s, py + if compact { 42.0 } else { 54.0 } * s, name_size, INK);
            if compact {
                pill(&format!("P{}", p + 1), px + pw - 34.0 * s, py + 30.0 * s, 17.0 * s, [PEACH, SKY][p], INK);
            }
            let drive = match spec.drivetrain {
                rally_core::vehicle::Drivetrain::Fwd => "FWD",
                rally_core::vehicle::Drivetrain::Rwd => "RWD",
                rally_core::vehicle::Drivetrain::Awd => "AWD",
            };
            let dy = py + if compact { 64.0 } else { 80.0 } * s;
            // badges: class, tyres, drivetrain
            let mut bx2 = px + 22.0 * s;
            for (label, col) in [(hud::class_label(spec), hud::class_color(spec)), (hud::tyre_label(spec), with_alpha(BUTTER, 0.7)), (drive, with_alpha([PEACH, SKY][p], 0.55))] {
                let tw = text_size(label, 15.0 * s).x;
                pill(label, bx2 + tw * 0.5 + 8.0 * s, dy, 15.0 * s, col, INK);
                bx2 += tw + 26.0 * s;
            }
            // slicks on a loose rally road: say so clearly
            if !self.setup.is_circuit() && spec.tyre == rally_core::vehicle::TyreType::Slick {
                let warn = "Slicks: tarmac only!";
                let tw = text_size(warn, 15.0 * s).x;
                pill(warn, bx2 + tw * 0.5 + 8.0 * s, dy, 15.0 * s, BERRY, CREAM);
            }
            // stat bars scaled across every class (rally hatch .. formula)
            let cols = [PEACH, SKY, MINT, LAVENDER];
            let stats: Vec<(&str, f32, Color, String)> = hud::car_stats(spec).into_iter().zip(cols).map(|((n, v, val), c)| (n, v, c, val)).collect();
            let stat_top = dy + 22.0 * s;
            // solo: 2x2 stat grid above a big turntable; split: stacked stats left, car right
            let colw = if compact { pw * 0.42 } else { (pw - 44.0 * s - 16.0 * s) * 0.5 };
            for (i, (name, v, col, val)) in stats.iter().enumerate() {
                let (cx_i, cy_i) = if compact { (0, i) } else { (i % 2, i / 2) };
                let sx = px + 22.0 * s + cx_i as f32 * (colw + 16.0 * s);
                let sy = stat_top + cy_i as f32 * if compact { 34.0 } else { 40.0 } * s;
                text(name, sx, sy + 14.0 * s, 15.0 * s, INK_SOFT);
                text_right(val, sx + colw, sy + 14.0 * s, 14.0 * s, INK);
                let byy = sy + 21.0 * s;
                rounded_rect(sx, byy, colw, 11.0 * s, 5.5 * s, with_alpha(INK, 0.08));
                let f = v.clamp(0.08, 1.0);
                rounded_rect_gradient(sx, byy, colw * f, 11.0 * s, 5.5 * s, lighten(*col, 0.3), *col);
            }
            let car = self.setup.cars[p];
            let paint = self.setup.paints[p];
            if compact {
                let vx = px + 22.0 * s + colw + 10.0 * s;
                let vy = py + 50.0 * s;
                self.draw_car_preview(car, paint, vx, vy, px + pw - 8.0 * s - vx, py + ph - 10.0 * s - vy);
            } else {
                let top = stat_top + 84.0 * s;
                let hh = (py + ph - 52.0 * s - top).max(60.0);
                self.draw_car_preview(car, paint, px + 8.0 * s, top, pw - 16.0 * s, hh);
            }
            if !compact {
                let bl = spec.blurb;
                let fs = (17.0 * s).min((pw - 40.0 * s) / text_size(bl, 17.0 * s).x * 17.0 * s);
                text_mid(bl, px + pw * 0.5, py + ph - 52.0 * s * 0.55, fs, INK_SOFT);
            }
        }
    }

    /// Settings opened over a race whose assist level can't change: (level name, reason)
    fn race_assists_lock(&self) -> Option<(&'static str, &'static str)> {
        if self.settings_from != Screen::Race {
            return None;
        }
        let sess = self.session.as_ref()?;
        let why = if sess.config.online.as_ref().is_some_and(|g| g.assists_fixed) {
            "race rules"
        } else if matches!(sess.config.mode, gameplay::GameMode::Campaign | gameplay::GameMode::Championship) {
            "kept for this run"
        } else {
            return None;
        };
        let name = ASSISTS.iter().min_by(|a, b| (a.1 - sess.config.assist_level).abs().total_cmp(&(b.1 - sess.config.assist_level).abs())).map_or("Normal", |a| a.0);
        Some((name, why))
    }

    fn settings_screen(&mut self) {
        let over_race = self.settings_from == Screen::Race && self.session.is_some();
        if over_race {
            self.draw_race_frozen();
            draw_rectangle(0.0, 0.0, screen_width(), screen_height(), Color::new(0.24, 0.18, 0.3, 0.35));
        } else {
            self.menu_backdrop();
            screen_wash(Color::new(1.0, 0.96, 0.9, 0.35), Color::new(1.0, 0.94, 0.88, 0.5));
        }
        let s = scale();
        let w = 960.0 * s;
        let h = 600.0 * s;
        let k = ease_back((self.screen_t / 0.35).min(1.0));
        let x = (screen_width() - w) * 0.5;
        let y = (screen_height() - h) * 0.5 + (1.0 - k) * 40.0 * s;
        panel(x, y, w, h);
        text_mid("Settings", x + w * 0.5, y + 46.0 * s, 42.0 * s, INK);
        let mut st = settings::get();
        let before = st;
        self.focus.begin(14);
        let cw = (w - 3.0 * 32.0 * s) * 0.5;
        let lx = x + 32.0 * s;
        let rx = lx + cw + 32.0 * s;
        let rh = 44.0 * s;
        let step = rh + 9.0 * s;
        let header = |label: &str, hx: f32, hy: f32| {
            text(label, hx + 4.0 * s, hy, 20.0 * s, INK_SOFT);
            rounded_rect(hx + text_size(label, 20.0 * s).x + 16.0 * s, hy - 7.0 * s, cw - text_size(label, 20.0 * s).x - 20.0 * s, 2.0 * s, 1.0, with_alpha(INK, 0.12));
        };
        // left column: sound + display
        let mut ly = y + 96.0 * s;
        header("Sound", lx, ly);
        ly += 14.0 * s;
        slider(&mut self.focus, "Master", &mut st.master, lx, ly, cw, rh, PEACH);
        ly += step;
        slider(&mut self.focus, "Music", &mut st.music, lx, ly, cw, rh, PEACH);
        ly += step;
        slider(&mut self.focus, "Effects", &mut st.sfx, lx, ly, cw, rh, PEACH);
        ly += step + 30.0 * s;
        header("Display", lx, ly);
        ly += 14.0 * s;
        if touch::enabled() {
            // phones are always fullscreen: this row picks the touch steering style instead
            let d = selector(&mut self.focus, "Touch steering", touch::STEER_NAMES[st.touch_steer], lx, ly, cw, rh, SKY);
            st.touch_steer = ((st.touch_steer as i32 + d).rem_euclid(touch::STEER_NAMES.len() as i32)) as usize;
        } else {
            let d = selector(&mut self.focus, "Window", display::NAMES[st.display], lx, ly, cw, rh, SKY);
            if d != 0 {
                st.display = (st.display as i32 + d).rem_euclid(display::NAMES.len() as i32) as usize;
                display::request(st.display);
            }
        }
        ly += step;
        let d = selector(&mut self.focus, "Graphics", st.quality.name(), lx, ly, cw, rh, SKY);
        if d != 0 {
            st.quality = st.quality.step(d);
        }
        ly += step;
        toggle(&mut self.focus, "Show FPS", &mut st.show_fps, lx, ly, cw, rh, SKY);
        // right column: gameplay
        let mut ry = y + 96.0 * s;
        header("Driving", rx, ry);
        ry += 14.0 * s;
        // over a race whose assists can't change (campaign runs keep the level they started
        // with, online rules can fix one level for everyone): show that level, locked
        match self.race_assists_lock() {
            Some((name, why)) => selector_locked(&mut self.focus, "Assists", name, why, rx, ry, cw, rh, MINT),
            None => {
                let d = selector(&mut self.focus, "Assists", settings::ASSIST_NAMES[st.assists], rx, ry, cw, rh, MINT);
                st.assists = ((st.assists as i32 + d).rem_euclid(settings::ASSIST_NAMES.len() as i32)) as usize;
            }
        }
        ry += step;
        let d = selector(&mut self.focus, "Camera", settings::CAMERA_NAMES[st.camera], rx, ry, cw, rh, MINT);
        st.camera = ((st.camera as i32 + d).rem_euclid(settings::CAMERA_NAMES.len() as i32)) as usize;
        ry += step;
        toggle(&mut self.focus, "Grip widget", &mut st.show_traction, rx, ry, cw, rh, BUTTER);
        ry += step;
        toggle(&mut self.focus, "Pace notes", &mut st.pace_notes, rx, ry, cw, rh, BUTTER);
        ry += step;
        toggle(&mut self.focus, "Notes on circuits", &mut st.pace_notes_circuit, rx, ry, cw, rh, BUTTER);
        ry += step;
        // [gameplay] racing-line assist (key L in race)
        let d = selector(&mut self.focus, "Racing line", settings::RACING_LINE_NAMES[st.racing_line], rx, ry, cw, rh, BUTTER);
        st.racing_line = ((st.racing_line as i32 + d).rem_euclid(settings::RACING_LINE_NAMES.len() as i32)) as usize;
        ry += step + 30.0 * s;
        header("Help", rx, ry);
        ry += 14.0 * s;
        let controls = button(&mut self.focus, "Controls", rx, ry, cw, rh, LAVENDER);
        let back = button_back(&mut self.focus, "Back", x + w * 0.5 - 120.0 * s, y + h - 72.0 * s, 240.0 * s, 50.0 * s, PEACH);
        if st != before {
            if st.assists != before.assists {
                self.setup.assists = st.assists;
            }
            settings::set(st);
        }
        if controls {
            settings::save();
            self.help_from = Screen::Settings;
            if over_race {
                self.switch_now(Screen::Help);
            } else {
                self.goto(Screen::Help);
            }
        } else if back || self.focus.back {
            if self.focus.back {
                audio::ui_sound(audio::UiSound::Back);
            }
            let to = self.settings_from;
            if over_race {
                settings::save();
                // apply changes made from the pause menu to the race in progress
                if let Some(sess) = self.session.as_mut() {
                    let st = settings::get();
                    let cam = cam_mode(st.camera);
                    for p in sess.players.iter_mut() {
                        p.cam.mode = cam;
                    }
                    // campaign runs keep the assists they started with (times are tagged with
                    // them), and online rules may fix one level for everyone
                    let fixed = matches!(sess.config.mode, gameplay::GameMode::Campaign | gameplay::GameMode::Championship) || sess.config.online.as_ref().is_some_and(|g| g.assists_fixed);
                    if !fixed {
                        let lvl = ASSISTS[st.assists].1;
                        sess.config.assist_level = lvl;
                        for p in sess.players.iter() {
                            sess.world.cars[p.car].assist_level = lvl;
                        }
                    }
                }
                self.screen = Screen::Race;
                self.pause_focus = Focus::default();
                // back on the Settings button (online menus have no Restart above it)
                self.pause_focus.index = if self.online.in_race() { 1 } else { 2 };
            } else {
                self.goto(to);
            }
        }
    }

    /// The paused race drawn without advancing it (backdrop for pause overlays)
    fn draw_race_frozen(&mut self) {
        let Some(sess) = self.session.as_ref() else { return };
        let horizon = sess.scene.sky_horizon;
        clear_background(Color::new(horizon[0], horizon[1], horizon[2], 1.0));
        sess.draw_3d(&mut self.gpu, |_, _, _| {});
        if let Some(h) = &self.hud {
            let vps = sess.viewports(screen_width(), screen_height());
            for (i, vp) in vps.iter().enumerate() {
                hud::draw_hud(sess, h, i, vp);
                gameplay::draw_hud(sess, i, vp); // [gameplay] time-trial delta
            }
        }
    }

    fn race(&mut self) {
        let dt = get_frame_time().min(0.05);
        let Some(sess) = self.session.as_mut() else {
            self.switch_now(Screen::Title);
            return;
        };
        // app sent to the background (Android): pause the race
        if platform::suspended() && !sess.paused {
            sess.paused = true;
            self.pause_focus = Focus::default();
        }
        if !input_blocked() && (is_key_pressed(KeyCode::Escape) || is_key_pressed(KeyCode::P) || input::pause_pressed() || input::system_back()) {
            sess.paused = !sess.paused;
            self.pause_focus = Focus::default();
            audio::ui_sound(if sess.paused { audio::UiSound::Select } else { audio::UiSound::Back });
        }
        // test hook: open the pause menu once the race is showing
        if matches!(self.hooks.after_load.as_deref(), Some("pause") | Some("pause_settings")) && self.screen_t > 2.0 {
            let to_settings = self.hooks.after_load.as_deref() == Some("pause_settings");
            self.hooks.after_load = None;
            sess.paused = true;
            if to_settings {
                self.settings_from = Screen::Race;
                self.switch_now(Screen::Settings);
                return;
            }
        }
        // [gameplay] test hook: COZY_WARP=<seconds> fast-forwards the race once (autopilot drives)
        if self.hooks.autoplay {
            if let Some(w) = std::env::var("COZY_WARP").ok().and_then(|v| v.parse::<f32>().ok()).filter(|_| sess.time < 0.5) {
                let step = 1.0 / 60.0;
                for _ in 0..(w / step) as usize {
                    let i = sess.players[0].car;
                    let t = self.autopilots[0].drive(&sess.world.cars[i], &sess.world.track, step);
                    let n_ap = self.autopilots.len();
                    for k in 1..sess.players.len() {
                        let c = sess.players[k].car;
                        let inp = self.autopilots[k.min(n_ap - 1)].drive(&sess.world.cars[c], &sess.world.track, step);
                        sess.world.set_input(c, inp);
                    }
                    sess.update(step, Some(t));
                    // (player inputs are re-sampled inside update: re-apply P2's autopilot)
                    for k in 1..sess.players.len() {
                        let c = sess.players[k].car;
                        let inp = self.autopilots[k.min(n_ap - 1)].drive(&sess.world.cars[c], &sess.world.track, step);
                        sess.world.set_input(c, inp);
                    }
                }
            }
        }
        // autopilot for automated playtests
        let mut touch = None;
        if sess.paused {
            touch::release();
        } else if !self.hooks.autoplay {
            // on-screen controls (phones; COZY_TOUCH=1 on PC)
            touch = touch::sample(dt, settings::get().touch_steer);
        }
        if self.hooks.autoplay && !sess.paused {
            let i = sess.players[0].car;
            touch = Some(self.autopilots[0].drive(&sess.world.cars[i], &sess.world.track, dt));
            if sess.players.len() > 1 {
                let j = sess.players[1].car;
                let inp = self.autopilots[1].drive(&sess.world.cars[j], &sess.world.track, dt);
                sess.world.set_input(j, inp);
            }
        }
        // test hook COZY_TURBO=<k>: the autopilot drives k steps per frame (long online playtests)
        if self.hooks.autoplay && self.hooks.turbo > 1 && !sess.paused && !sess.hold {
            for _ in 1..self.hooks.turbo {
                let i = sess.players[0].car;
                let t = self.autopilots[0].drive(&sess.world.cars[i], &sess.world.track, dt);
                sess.update(dt, Some(t));
            }
        }
        self.online.pre_update(sess, dt);
        sess.update(dt, touch);
        self.online.post_update(sess, dt);
        // [gameplay] campaign instant restart (T)
        if campaign_mode::take_restart(&sess.config) {
            self.camp.refresh_best();
            self.start_race();
            return;
        }
        if self.hooks.autoplay && sess.players.len() > 1 {
            let j = sess.players[1].car;
            let inp = self.autopilots[1].drive(&sess.world.cars[j], &sess.world.track, dt);
            sess.world.set_input(j, inp);
        }
        if let Some(h) = self.hud.as_mut() {
            h.update(sess, if sess.paused { 0.0 } else { dt });
        }
        let horizon = sess.scene.sky_horizon;
        clear_background(Color::new(horizon[0], horizon[1], horizon[2], 1.0));
        sess.draw_3d(&mut self.gpu, |_, _, _| {});
        let vps = sess.viewports(screen_width(), screen_height());
        // event races: during a sky cutaway only the letterbox and its caption show
        let cutaway = special_mode::cutaway_active(sess);
        if cutaway {
            special_mode::draw_cutaway(sess);
        } else if let Some(h) = self.hud.as_ref().filter(|_| !self.hooks.no_hud) {
            for (i, vp) in vps.iter().enumerate() {
                hud::draw_hud(sess, h, i, vp);
                gameplay::draw_hud(sess, i, vp); // [gameplay] time-trial delta
            }
        }
        if vps.len() == 2 {
            if vps[0].w < screen_width() * 0.9 {
                draw_rectangle(screen_width() * 0.5 - 2.0, 0.0, 4.0, screen_height(), CREAM);
            } else {
                draw_rectangle(0.0, screen_height() * 0.5 - 2.0, screen_width(), 4.0, CREAM);
            }
        }
        if !sess.paused && vps.len() == 1 && !self.hooks.no_hud && !cutaway {
            touch::draw(settings::get().touch_steer);
        }
        // (beam pill and lamp message are HUD too: clean screenshot frames leave them out)
        if let Some(n) = sess.night.as_ref().filter(|_| !self.hooks.no_hud) {
            let s = scale();
            for (i, vp) in vps.iter().enumerate() {
                let Some(p) = sess.players.get(i) else { continue };
                let cx = vp.x + vp.w * 0.5;
                // stages: above the progress bar along the bottom
                let y = vp.y + vp.h - 34.0 * s - if sess.track().is_loop() { 0.0 } else { 48.0 * s };
                if n.lamp_msg[p.car] < 3.0 {
                    pill("Headlight smashed! It'll flicker back...", cx, vp.y + vp.h * 0.36, 20.0 * s, with_alpha(BERRY, 0.92), CREAM);
                }
                let on_touch = touch::visible() && vps.len() == 1;
                let beam = match (n.high_beam(p.car), on_touch) {
                    (true, false) => "High beam (H)",
                    (false, false) => "Low beam (H)",
                    (true, true) => "High beam (tap)",
                    (false, true) => "Low beam (tap)",
                };
                let size = if on_touch { 20.0 * s } else { 16.0 * s };
                let bx = cx - vp.w * 0.17;
                let w = pill(beam, bx, y, size, with_alpha(if n.high_beam(p.car) { SKY } else { CREAM }, 0.85), INK);
                // phones: the pill is the beam switch (generous hit box)
                if on_touch && !sess.paused && touch::tapped(Rect::new(bx - w * 0.5 - 12.0 * s, y - size * 1.6, w + 24.0 * s, size * 3.2)) {
                    touch::request_beam();
                }
            }
        }
        if let Some(line) = self.online.status_line(sess) {
            let s = scale();
            pill(&line, screen_width() * 0.5, screen_height() * 0.30, 22.0 * s, with_alpha(CREAM, 0.92), INK);
        }
        // small on-screen pause button: always there with touch controls (top row, next to the
        // speedo), else bottom centre while a mouse / touch was used recently
        let touch_row = (touch::visible() && vps.len() == 1).then(|| hud::touch_top_row(&vps[0]));
        let show_pause = !sess.paused && (touch_row.is_some() || self.pointer_seen > 0.0);
        // (bottom-centre widgets only need to dodge the bottom-centre button)
        PAUSE_BUTTON.store(show_pause && touch_row.is_none(), std::sync::atomic::Ordering::Relaxed);
        if show_pause {
            let s = scale();
            let (r, bx, by, a) = match &touch_row {
                Some(l) => (l.pause_r, l.pause.x, l.pause.y, 0.9),
                None => {
                    let r = 22.0 * s;
                    (r, screen_width() * 0.5, screen_height() - r - 14.0 * s, self.pointer_seen.min(1.0) * 0.85)
                }
            };
            let s = r / 22.0; // icon scales with the button
            circle(bx, by + 2.0 * s, r, with_alpha(SHADOW, a * 0.5));
            circle(bx, by, r, with_alpha(CREAM, a));
            rounded_rect(bx - 7.0 * s, by - 8.0 * s, 5.0 * s, 16.0 * s, 2.0 * s, with_alpha(INK, a));
            rounded_rect(bx + 2.0 * s, by - 8.0 * s, 5.0 * s, 16.0 * s, 2.0 * s, with_alpha(INK, a));
            let hit = Rect::new(bx - r, by - r, r * 2.0, r * 2.0);
            let clicked = (is_mouse_button_pressed(MouseButton::Left) && hit.contains(mouse_position().into())) || touches().iter().any(|t| t.phase == TouchPhase::Started && hit.contains(t.position));
            if clicked && !input_blocked() {
                sess.paused = true;
                self.pause_focus = Focus::default();
                audio::ui_sound(audio::UiSound::Select);
            }
        }
        // online: a few seconds after you cross the line, the results (live standings, and the
        // friends still racing can be watched from there) instead of your car on autopilot
        let home = self.online.in_race() && sess.players.first().is_some_and(|p| {
            let r = &sess.world.race;
            r.racers[p.car].finished && r.racers[p.car].finish_time.is_some_and(|t| r.clock - t > 3.0)
        });
        let paused = sess.paused;
        if paused {
            self.pause_menu();
        } else if sess.is_over() && championship_mode::finished() {
            self.champ_stage_over();
        } else if sess.is_over() && self.camp.active.is_some() {
            self.stage_over();
        } else if sess.is_over() || home {
            let car = sess.players.first().map(|p| p.car).unwrap_or(0);
            self.results_cine = Cinematic::orbit(car);
            self.results_cine.frame = vec2(-0.45, 0.42);
            self.switch_now(Screen::Results);
            self.set_music(audio::Music::Results);
        }
    }

    fn online_screen(&mut self) {
        self.menu_backdrop();
        // the server runs a championship: its hub and result screens instead of the lobby
        if self.online.champ().is_some() {
            self.online_champ_screen();
            return;
        }
        self.oc.view = online_champ::OcView::Hub;
        // the lobby offers the cars of the race's discipline (rally cars until a race is picked)
        let circuit = self.online.client.as_ref().and_then(|c| c.settings.as_ref()).map(|st| st.track.discipline == rally_core::track::Discipline::Circuit).unwrap_or(self.setup.is_circuit());
        let want = if circuit { rally_core::vehicle::CarClass::Circuit } else { rally_core::vehicle::CarClass::Rally };
        let allowed: Vec<usize> = car_specs().iter().enumerate().filter(|(_, c)| c.class == want).map(|(i, _)| i).collect();
        let (mut car, mut paint) = (self.setup.cars[0], self.setup.paints[0]);
        if !allowed.contains(&car) && !allowed.is_empty() {
            car = allowed[0];
        }
        let mut f = std::mem::take(&mut self.focus);
        let action = self.online.screen(&mut f, &mut car, &mut paint, &allowed);
        self.focus = f;
        self.setup.cars[0] = car;
        self.setup.paints[0] = paint;
        match action {
            online::LobbyAction::Back => {
                audio::ui_sound(audio::UiSound::Back);
                self.goto(Screen::Title);
            }
            online::LobbyAction::PickRace => {
                self.online.setup_for_online = true;
                self.setup.split = false;
                self.goto(Screen::Setup);
            }
            online::LobbyAction::None => {}
        }
    }

    fn pause_menu(&mut self) {
        let sw = screen_width();
        let sh = screen_height();
        rounded_rect_gradient(0.0, 0.0, sw, sh, 0.0, Color::new(0.24, 0.18, 0.3, 0.30), Color::new(0.24, 0.18, 0.3, 0.45));
        if self.champ.confirm_retire {
            self.champ_retire_confirm();
            return;
        }
        let s = scale();
        // online races can't be restarted (everyone races the same one) and don't stop while
        // this menu is open: no Restart button, a note instead. Championship stages can't be
        // restarted either: leaving one is retiring from the rally.
        let champ = self.session.as_ref().is_some_and(|ss| ss.config.mode == gameplay::GameMode::Championship);
        let online = self.online.in_race() || champ;
        let w = 380.0 * s;
        let h = if online { 380.0 } else { 410.0 } * s;
        let x = (sw - w) * 0.5;
        let y = (sh - h) * 0.5;
        panel(x, y, w, h);
        text_mid("Paused", x + w * 0.5, y + 46.0 * s, 44.0 * s, INK);
        if let Some(sess) = &self.session {
            let r = &sess.world.race;
            let me = sess.players.first().map(|p| &r.racers[p.car]);
            let sub = match me {
                Some(m) => format!("{}  -  Lap {}/{}  -  {}", hud::race_title(sess.track()), m.lap.min(r.laps), r.laps, hud::ordinal(m.place)),
                None => hud::race_title(sess.track()),
            };
            text_mid(&sub, x + w * 0.5, y + 82.0 * s, 18.0 * s, INK_SOFT);
        }
        let mut f = std::mem::take(&mut self.pause_focus);
        let fresh = f.is_fresh();
        f.begin(if online { 3 } else { 4 });
        if fresh {
            // the press that opened the menu must not also act on it: Start is "accept" on pads
            // (it activated the focused Resume, so the menu closed at once) and Esc is "back"
            f.activated = false;
            f.back = false;
        }
        // B on a pad (menu "back") resumes, like Esc / Start
        let back = f.back;
        let bw = w - 60.0 * s;
        let bh = 54.0 * s;
        let bx = x + 30.0 * s;
        let mut by = y + 112.0 * s;
        let resume = button_back(&mut f, "Resume", bx, by, bw, bh, MINT);
        by += 68.0 * s;
        let restart = !online && button(&mut f, "Restart", bx, by, bw, bh, BUTTER);
        if !online {
            by += 68.0 * s;
        }
        let sett = button(&mut f, "Settings", bx, by, bw, bh, SKY);
        by += 68.0 * s;
        let quit = button_back(&mut f, if champ { "Retire from rally" } else if online { "Leave race" } else { "Quit to menu" }, bx, by, bw, bh, PEACH);
        if champ {
            text_mid("No restarts in the championship", x + w * 0.5, by + bh + 26.0 * s, 16.0 * s, INK_SOFT);
        } else if online {
            text_mid("Online races keep going - your car brakes", x + w * 0.5, by + bh + 26.0 * s, 16.0 * s, INK_SOFT);
        }
        self.pause_focus = f;
        if back && !resume {
            audio::ui_sound(audio::UiSound::Back);
        }
        if resume || back {
            if let Some(sess) = self.session.as_mut() {
                sess.paused = false;
            }
        }
        if restart {
            self.restart_race();
        }
        if sett {
            self.settings_from = Screen::Race;
            self.switch_now(Screen::Settings);
        }
        if quit && champ {
            self.champ.confirm_retire = true;
            self.pause_focus = Focus::default();
        } else if quit {
            self.goto(if online { Screen::Online } else if self.camp.active.is_some() { self.camp.home() } else { Screen::Title });
        }
    }

    fn results(&mut self) {
        let Some(sess) = self.session.as_mut() else {
            self.switch_now(Screen::Title);
            return;
        };
        // keep the world alive in the background (cars coast on autopilot), orbit the player
        let dt = get_frame_time().min(0.05);
        self.online.pre_update(sess, dt);
        sess.update(dt, None);
        self.online.post_update(sess, dt);
        if self.spectate.is_some() {
            // spectating: player 1's chase camera on the watched car
            sess.cam_override = None;
        } else {
            self.results_cine.update(sess, dt);
            // event races: watch the fireworks over the church while they last
            if let Some(cam) = crate::special_mode::results_camera(sess) {
                sess.cam_override = Some(cam);
            }
        }
        let horizon = sess.scene.sky_horizon;
        clear_background(Color::new(horizon[0], horizon[1], horizon[2], 1.0));
        sess.draw_3d(&mut self.gpu, |_, _, _| {});
        if let Some(mut sp) = self.spectate.take() {
            match sp.frame(sess, &mut self.focus, self.online.official()) {
                spectate::Action::Results => {
                    spectate::Spectate::stop(sess);
                    self.focus = Focus::default();
                }
                spectate::Action::None => self.spectate = Some(sp),
            }
            return;
        }
        let sess = self.session.as_ref().unwrap();
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let t = self.screen_t;
        let fade = ease_out((t / 0.5).min(1.0));
        rounded_rect_gradient(0.0, 0.0, sw, sh, 0.0, Color::new(0.24, 0.18, 0.3, 0.05 * fade), Color::new(0.24, 0.18, 0.3, 0.35 * fade));
        let order = sess.world.race.standings();
        let local: Vec<usize> = sess.players.iter().map(|p| p.car).collect();
        // a podium needs a finish (online, a DNF can still be "2nd of 2")
        let local_podium = order.iter().take(3).any(|c| local.contains(c) && sess.world.race.racers[*c].finish_time.is_some());
        let local_dnf = local.iter().all(|&c| sess.world.race.racers[c].finish_time.is_none());
        if local_podium {
            confetti(t);
        }
        // title
        let ty = 56.0 * s;
        let title_k = pop(t * 1.2);
        // online championship stages: the places among friends aren't the stage result (the
        // rivals' times are on the next screen)
        let champ_stage = sess.config.online.as_ref().is_some_and(|g| g.champ.is_some());
        let headline = match order.iter().position(|c| local.contains(c)) {
            _ if local_dnf => "Did not finish",
            _ if champ_stage => "Stage complete",
            Some(0) => "You win!",
            Some(1) | Some(2) => "On the podium!",
            _ => "Race complete",
        };
        text_outlined_centered(headline, sw * 0.5, ty + 22.0 * s, (58.0 * s * title_k).max(1.0), BUTTER);
        text_outlined_centered(&format!("{}  -  {} lap{}", hud::race_title(sess.track()), sess.world.race.laps, if sess.world.race.laps == 1 { "" } else { "s" }), sw * 0.5, ty + 54.0 * s, 22.0 * s, with_alpha(CREAM, fade));

        // podium (left)
        let total_w = (1100.0 * s).min(sw - 40.0 * s);
        let left = (sw - total_w) * 0.5;
        let pod_w = total_w * 0.42;
        let base_y = sh - 150.0 * s;
        let col_w = pod_w / 3.0;
        let heights = [150.0 * s, 110.0 * s, 80.0 * s];
        let slots = [(1usize, 0usize), (0, 1), (2, 2)]; // (column, place index)
        for (col, place) in slots {
            let Some(&c) = order.get(place) else { continue };
            let delay = 0.3 + [0.4, 0.2, 0.0][place];
            let k = ease_back(((t - delay) / 0.45).clamp(0.0, 1.0));
            if k <= 0.0 {
                continue;
            }
            let bh = heights[place] * k;
            let bx = left + col as f32 * col_w + 6.0 * s;
            let bw = col_w - 12.0 * s;
            let col_c = [BUTTER, Color::new(0.86, 0.88, 0.95, 1.0), PEACH][place];
            soft_shadow(bx, base_y - bh, bw, bh, 14.0 * s, 1.0);
            rounded_rect_gradient(bx, base_y - bh, bw, bh + 20.0 * s, 14.0 * s, lighten(col_c, 0.3), col_c);
            text_mid(&format!("{}", place + 1), bx + bw * 0.5, base_y - bh + 40.0 * s, 46.0 * s * k.min(1.0), with_alpha(INK, 0.75));
            // racer badge on top
            let by = base_y - bh - 46.0 * s;
            let carc = hud::car_color(sess, c);
            let is_local = local.contains(&c);
            let bob = if place == 0 { (get_time() as f32 * 3.0).sin() * 3.0 * s } else { 0.0 };
            circle(bx + bw * 0.5, by + 3.0 * s + bob, 30.0 * s, with_alpha(SHADOW, 0.6));
            circle(bx + bw * 0.5, by + bob, 30.0 * s, if is_local { BUTTER } else { CREAM });
            circle(bx + bw * 0.5, by + bob, 23.0 * s, carc);
            let initial: String = sess.names[c].chars().next().map(|ch| ch.to_string()).unwrap_or_default();
            text_mid(&initial, bx + bw * 0.5, by + bob, 26.0 * s, INK);
            if place == 0 {
                crown(bx + bw * 0.5, by - 38.0 * s + bob, 20.0 * s);
            }
            let name_y = base_y + 40.0 * s;
            text_outlined_centered(&sess.names[c], bx + bw * 0.5, name_y, 24.0 * s, if is_local { BUTTER } else { CREAM });
            text_outlined_centered(sess.world.cars[c].spec.name, bx + bw * 0.5, name_y + 24.0 * s, 17.0 * s, with_alpha(CREAM, 0.9));
        }

        // standings table (right)
        let tx = left + pod_w + 24.0 * s;
        let tw = total_w - pod_w - 24.0 * s;
        let n = order.len();
        let row_h = (34.0 * s).min((sh - 330.0 * s) / n.max(1) as f32);
        let th = 56.0 * s + n as f32 * row_h + 16.0 * s;
        let ty0 = 120.0 * s;
        let slide = ease_out(((t - 0.2) / 0.5).clamp(0.0, 1.0));
        let tx = tx + (1.0 - slide) * 80.0 * s;
        panel(tx, ty0, tw, th);
        let cols = [tx + 20.0 * s, tx + 64.0 * s, tx + tw * 0.40, tx + tw * 0.66, tx + tw - 20.0 * s];
        let hy = ty0 + 34.0 * s;
        for (i, h) in ["#", "Driver", "Car", "Time", "Best lap"].iter().enumerate() {
            if i == 4 {
                text_right(h, cols[4], hy, 16.0 * s, INK_SOFT);
            } else {
                text(h, cols[i], hy, 16.0 * s, INK_SOFT);
            }
        }
        let winner_time = order.first().and_then(|&c| sess.world.race.racers[c].finish_time);
        let live = self.online.in_race() && !self.online.official();
        let fastest = sess.world.race.racers.iter().filter_map(|r| r.best_lap).fold(f32::MAX, f32::min);
        for (row, &i) in order.iter().enumerate() {
            let r = &sess.world.race.racers[i];
            let ry = ty0 + 50.0 * s + row as f32 * row_h;
            let ra = ((t - 0.35 - row as f32 * 0.05) / 0.3).clamp(0.0, 1.0);
            if ra <= 0.0 {
                continue;
            }
            let mid = ry + row_h * 0.5;
            if local.contains(&i) {
                rounded_rect(tx + 10.0 * s, ry + 2.0 * s, tw - 20.0 * s, row_h - 4.0 * s, 10.0 * s, with_alpha(BUTTER, 0.55 * ra));
            } else if row % 2 == 1 {
                rounded_rect(tx + 10.0 * s, ry + 2.0 * s, tw - 20.0 * s, row_h - 4.0 * s, 10.0 * s, with_alpha(CREAM_DEEP, 0.5 * ra));
            }
            let fs = (row_h * 0.52).min(20.0 * s);
            let ink = with_alpha(INK, ra);
            circle(cols[0] + 10.0 * s, mid, row_h * 0.33, with_alpha(hud::car_color(sess, i), ra));
            text_mid(&format!("{}", row + 1), cols[0] + 10.0 * s, mid, fs * 0.85, ink);
            text(&sess.names[i], cols[1], mid_baseline(mid, fs), fs, ink);
            text(sess.world.cars[i].spec.name, cols[2], mid_baseline(mid, fs * 0.9), fs * 0.9, with_alpha(INK_SOFT, ra));
            let time = match (r.finish_time, winner_time) {
                (Some(ft), Some(wt)) if row > 0 => format!("+{:.2}", ft - wt),
                (Some(ft), _) => format_time(ft),
                // online: friends still out on track until the server calls the race
                _ if live => "racing".into(),
                _ => "DNF".into(),
            };
            text(&time, cols[3], mid_baseline(mid, fs), fs, ink);
            if let Some(b) = r.best_lap {
                let is_fastest = (b - fastest).abs() < 1e-4;
                let txt = format_time(b);
                if is_fastest {
                    let w = text_size(&txt, fs * 0.9).x;
                    rounded_rect(cols[4] - w - 10.0 * s, mid - fs * 0.62, w + 14.0 * s, fs * 1.24, fs * 0.62, with_alpha(LAVENDER, 0.8 * ra));
                    text_right(&txt, cols[4] - 3.0 * s, mid_baseline(mid, fs * 0.9), fs * 0.9, ink);
                } else {
                    text_right(&txt, cols[4], mid_baseline(mid, fs * 0.9), fs * 0.9, with_alpha(INK_SOFT, ra));
                }
            }
        }
        // buttons under the table
        let by = (ty0 + th + 20.0 * s).min(sh - 76.0 * s);
        let bw = (tw - 32.0 * s) / 3.0;
        let bh = 52.0 * s;
        if self.online.in_race() || self.online.connected() {
            let official = self.online.official();
            // friends still out on track can be watched (spectate.rs)
            let racing = if live { spectate::still_racing(sess) } else { Vec::new() };
            let status = if official || !self.online.in_race() {
                "Official times from the server".to_string()
            } else if racing.is_empty() {
                "Waiting for the official times...".to_string()
            } else {
                format!("Still racing: {}", racing.iter().map(|&c| sess.names[c].as_str()).collect::<Vec<_>>().join(", "))
            };
            let fs = (16.0 * s).min(tw / text_size(&status, 16.0 * s).x.max(1.0) * 16.0 * s);
            text_outlined(&status, tx, by - 10.0 * s, fs, CREAM);
            let (mut watch, mut lobby);
            let back_label = if champ_stage { "Stage results" } else { "Back to lobby" };
            if racing.is_empty() {
                self.focus.begin(1);
                watch = false;
                lobby = button(&mut self.focus, back_label, tx, by, tw, bh, MINT);
            } else {
                let half = (tw - 16.0 * s) * 0.5;
                self.focus.begin(2);
                watch = button(&mut self.focus, "Watch the race", tx, by, half, bh, SKY);
                lobby = button(&mut self.focus, back_label, tx + half + 16.0 * s, by, half, bh, MINT);
            }
            // test hook COZY_ONLINE_AUTO: back to the lobby once the times are official
            if self.hooks.online_auto && official && t > 3.0 {
                lobby = true;
            }
            if !racing.is_empty() && self.hooks.spectate {
                self.hooks.spectate = false;
                watch = true;
            }
            if lobby || self.focus.back {
                watch = false;
                self.goto(Screen::Online);
            }
            if watch {
                if let Some(sess) = self.session.as_mut() {
                    self.spectate = spectate::Spectate::start(sess, &mut self.focus);
                }
            }
            return;
        }
        self.focus.begin(3);
        let again = button(&mut self.focus, "Race again", tx, by, bw, bh, MINT);
        let new_track = button(&mut self.focus, "New track", tx + bw + 16.0 * s, by, bw, bh, BUTTER);
        let menu = button_back(&mut self.focus, "Menu", tx + 2.0 * (bw + 16.0 * s), by, bw, bh, PEACH);
        if again {
            self.restart_race();
        }
        if new_track {
            self.setup.seed = random_seed();
            self.start_race();
        }
        if menu || self.focus.back {
            if self.focus.back {
                audio::ui_sound(audio::UiSound::Back);
            }
            self.goto(Screen::Title);
        }
    }

    /// What the loading screen is building: the race `finish_loading` will pick up (online
    /// start, campaign event, rerun, else the setup screen's)
    fn upcoming_label(&self) -> String {
        if let Some(st) = &self.online.pending_start {
            return track_label(&st.settings.track);
        }
        if let Some(def) = &self.camp.active {
            return def.name.clone();
        }
        match &self.rerun {
            Some(cfg) => track_label(&cfg.track),
            None => track_label(&self.setup.track_params()),
        }
    }

    fn loading(&mut self) {
        cozy_background(get_time() as f32);
        let s = scale();
        let cx = screen_width() * 0.5;
        let cy = screen_height() * 0.45;
        wheel_icon(cx, cy - 70.0 * s, 34.0 * s, get_time() as f32 * 4.0);
        text_outlined_centered("Building your track...", cx, cy + 10.0 * s, 46.0 * s, CREAM);
        let what = self.upcoming_label();
        text_mid(&what, cx, cy + 46.0 * s, 26.0 * s, INK);
        let tip = format!("Tip: {}", TIPS[self.tip % TIPS.len()]);
        let w = text_size(&tip, 20.0 * s).x + 40.0 * s;
        rounded_rect(cx - w * 0.5, cy + 86.0 * s, w, 40.0 * s, 20.0 * s, with_alpha(CREAM, 0.9));
        text_mid(&tip, cx, cy + 106.0 * s, 20.0 * s, INK_SOFT);
        // show this screen briefly, then fade out and build the track behind the cream
        if self.trans.phase == 0 {
            self.loading_frames += 1;
            if self.loading_frames >= 2 && self.screen_t > 0.5 {
                self.goto(Screen::Race);
            }
        }
    }

    fn draw_overlays(&mut self) {
        let st = settings::get();
        render::perf::overlay(&format!("{:?}", render::quality())); // [visuals] F3 perf overlay
        if get_frame_time() > 0.0 {
            self.fps = approach(self.fps, 1.0 / get_frame_time().max(1e-4), 3.0, get_frame_time().min(0.1));
        }
        if st.show_fps {
            let s = scale();
            let label = format!("{:.0} fps", self.fps);
            pill(&label, screen_width() * 0.5, screen_height() - 66.0 * s, 15.0 * s, with_alpha(CREAM, 0.85), INK);
        }
        // pointer presence (for the on-screen pause button): fades out when idle
        if mouse_delta_position().length() > 0.0 || !touches().is_empty() {
            self.pointer_seen = 3.0;
        } else {
            self.pointer_seen = (self.pointer_seen - get_frame_time()).max(0.0);
        }
    }
}

/// The bouncy "Cozy Rally" logo: each letter pops in, then bobs on a wave
fn draw_logo(x: f32, baseline: f32, size: f32, t: f32, age: f32) {
    let word = "Cozy Rally";
    let cols = [PEACH, BUTTER, MINT, SKY, CREAM, LAVENDER, PEACH, BUTTER, MINT, SKY];
    let mut cx = x;
    for (i, ch) in word.chars().enumerate() {
        let st = ch.to_string();
        let adv = text_size(&st, size).x + size * 0.02;
        if ch == ' ' {
            cx += size * 0.28;
            continue;
        }
        let k = pop((age - 0.05 * i as f32) * 1.3);
        let bob = (t * 2.2 - i as f32 * 0.55).sin() * size * 0.04;
        let sz = (size * k).max(1.0);
        let w = text_size(&st, sz).x;
        let lx = cx + (adv - w) * 0.5;
        // chunky ink outline + sticker-like cream border
        let o = size * 0.07;
        let y = baseline + bob;
        text(&st, lx, y + o * 0.9, sz, Color::new(0.2, 0.12, 0.25, 0.35));
        for a in 0..12 {
            let ang = a as f32 / 12.0 * std::f32::consts::TAU;
            text(&st, lx + ang.cos() * o, y + ang.sin() * o, sz, INK);
        }
        for a in 0..8 {
            let ang = a as f32 / 8.0 * std::f32::consts::TAU;
            text(&st, lx + ang.cos() * o * 0.45, y + ang.sin() * o * 0.45, sz, CREAM);
        }
        text(&st, lx, y, sz, cols[i % cols.len()]);
        cx += adv;
    }
}

fn wheel_icon(cx: f32, cy: f32, r: f32, ang: f32) {
    circle(cx, cy + 4.0, r, with_alpha(SHADOW, 0.6));
    circle(cx, cy, r, INK);
    circle(cx, cy, r * 0.62, CREAM_DEEP);
    for k in 0..5 {
        let a = ang + k as f32 / 5.0 * std::f32::consts::TAU;
        draw_line(cx, cy, cx + a.cos() * r * 0.6, cy + a.sin() * r * 0.6, r * 0.14, shade(CREAM_DEEP, 0.8));
    }
    circle(cx, cy, r * 0.2, PEACH);
}

fn crown(cx: f32, cy: f32, size: f32) {
    let w = size * 1.6;
    let h = size;
    let base = cy + h * 0.5;
    let pts = [vec2(cx - w * 0.5, base), vec2(cx - w * 0.5, cy - h * 0.2), vec2(cx - w * 0.25, cy + h * 0.15), vec2(cx, cy - h * 0.5), vec2(cx + w * 0.25, cy + h * 0.15), vec2(cx + w * 0.5, cy - h * 0.2), vec2(cx + w * 0.5, base)];
    for i in 1..pts.len() - 1 {
        draw_triangle(vec2(cx, base), pts[i], pts[i + 1], BUTTER);
    }
    draw_triangle(pts[0], pts[1], vec2(cx, base), BUTTER);
    rounded_rect(cx - w * 0.5, base - h * 0.18, w, h * 0.28, h * 0.1, shade(BUTTER, 0.85));
    for p in [pts[1], pts[3], pts[5]] {
        circle(p.x, p.y, size * 0.12, PEACH);
    }
}

/// Stateless confetti shower (deterministic per particle index)
fn confetti(t: f32) {
    let sw = screen_width();
    let sh = screen_height();
    let s = scale();
    let cols = [PEACH, MINT, SKY, BUTTER, LAVENDER, CREAM];
    for i in 0..90 {
        let h = (i as f32 * 12.9898).sin() * 43758.547;
        let r1 = h.fract().abs();
        let r2 = (h * 1.37).fract().abs();
        let r3 = (h * 2.71).fract().abs();
        let speed = 70.0 + r2 * 90.0;
        let start = r3 * 2.0;
        let tt = t - start;
        if tt < 0.0 {
            continue;
        }
        let y = (tt * speed * s) % (sh + 40.0 * s) - 20.0 * s;
        let x = r1 * sw + (tt * (1.0 + r2) + r3 * 6.0).sin() * 30.0 * s;
        let rot = tt * (2.0 + r1 * 3.0);
        let w = (6.0 + r2 * 5.0) * s;
        let flip = (tt * (3.0 + r3 * 4.0)).cos().abs().max(0.25);
        let a = (t / 0.6).min(1.0) * 0.95;
        draw_rectangle_ex(x, y, w, w * 0.6 * flip, DrawRectangleParams { offset: vec2(0.5, 0.5), rotation: rot, color: with_alpha(cols[i % cols.len()], a) });
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    ui::init_font();
    car_perf::start();
    audio::init();
    settings::apply_audio();
    let hooks = TestHooks::from_env();
    let st = settings::get();
    let mut app = App {
        gpu: Gpu::new(),
        screen: Screen::Title,
        setup: Setup { split: hooks.split, cars: [2, 1], paints: [0, 1], biome: 0, length: 1, seed: random_seed(), laps: 3, opponents: 3, difficulty: 1, assists: st.assists.min(ASSISTS.len() - 1), surface_mode: 0, track_difficulty: 1, mode: 0, discipline: st.discipline.min(1), circuit: st.circuit.min(rally_core::circuits::circuits().len()), circuit_size: st.circuit_size.min(3), night: false, route: st.rally_route.min(1), stage_len: st.stage_len.min(STAGE_KM.len() - 1), weather: st.weather.min(WEATHERS.len() - 1), online_assists: 0, online_car: None, event: 0, event_msg: settings::load_message(), event_msg_edit: None, champ_tier: 0, champ_len: 1, champ_car: st.car_rally },
        session: None,
        hud: None,
        focus: Focus::default(),
        preview_angle: 0.6,
        preview_models: Vec::new(),
        pause_focus: Focus::default(),
        autopilots: Vec::new(),
        loading_frames: 0,
        trans: Transition { target: None, phase: -1, alpha: 1.0 },
        screen_t: 0.0,
        music: audio::Music::None,
        attract: None,
        attract_wait: 0,
        attract_fade: 0.0,
        cine: Cinematic::new(1),
        results_cine: Cinematic::orbit(0),
        settings_from: Screen::Title,
        help_from: Screen::Title,
        tip: (random_seed() % TIPS.len() as u64) as usize,
        fps: 60.0,
        pointer_seen: 0.0,
        camp: campaign_screens::CampState::new(),
        champ: championship_screens::ChampState::new(),
        oc: online_champ::OcState::default(),
        title_page: TitlePage::Main,
        title_page_t: 0.0,
        online: online::Online::new(),
        preview: Default::default(),
        rerun: None,
        spectate: None,
        hooks,
    };
    app.set_music(audio::Music::Menu);
    set_input_blocked(true);
    if let Ok(seed) = std::env::var("COZY_SEED") {
        app.setup.seed = seed.parse().unwrap_or(1);
    }
    // circuits test hooks also pick the Circuit discipline in the setup screen
    if std::env::var("COZY_DISCIPLINE").is_ok_and(|v| v.eq_ignore_ascii_case("circuit")) {
        app.setup.discipline = 1;
        app.setup.circuit = 0;
    }
    // COZY_DISCIPLINE=event: the online leader's setup on an event race (with COZY_SCREEN=online_setup)
    if std::env::var("COZY_DISCIPLINE").is_ok_and(|v| v.eq_ignore_ascii_case("event")) {
        app.setup.discipline = 2;
    }
    // COZY_DISCIPLINE=championship: the online leader's setup on an online championship
    if std::env::var("COZY_DISCIPLINE").is_ok_and(|v| v.eq_ignore_ascii_case("championship")) {
        app.setup.discipline = 3;
    }
    if let Ok(id) = std::env::var("COZY_CIRCUIT") {
        if let Some(i) = rally_core::circuits::circuits().iter().position(|c| c.id == id) {
            app.setup.discipline = 1;
            app.setup.circuit = i + 1;
        }
    }
    if app.setup.is_circuit() {
        app.setup.laps = CIRCUIT_LAPS[app.setup.circuit_size_now()];
    }
    app.setup.fix_cars();
    // test hook: COZY_CAR=<car id> picks player 1's car
    if let Some(c) = std::env::var("COZY_CAR").ok().and_then(|v| v.parse::<usize>().ok()) {
        if c < rally_core::vehicle::car_specs().len() {
            app.setup.cars[0] = c;
        }
    }
    // [gameplay] test hook: COZY_STAGE=<stage id> starts a campaign stage directly
    if let Ok(id) = std::env::var("COZY_STAGE") {
        if campaign_mode::start_stage(&id, app.setup.cars[0], app.setup.paints[0], (ASSISTS[app.setup.assists].0, ASSISTS[app.setup.assists].1)).is_some() {
            app.screen = Screen::Loading;
        }
    }
    if std::env::var("COZY_MODE").is_ok_and(|m| m == "tt" || m == "timetrial") {
        app.setup.mode = 1; // [gameplay] time trial test hook
    }
    if let Ok(b) = std::env::var("COZY_BIOME") {
        app.setup.biome = b.parse().unwrap_or(0);
    }
    // COZY_NIGHT=1: race setup set to night
    app.setup.night = std::env::var("COZY_NIGHT").is_ok_and(|v| v == "1");
    // COZY_ROUTE=stage|loop picks the rally route (COZY_STAGE_LEN=0..2 the stage length)
    if let Ok(r) = std::env::var("COZY_ROUTE") {
        app.setup.route = if r.eq_ignore_ascii_case("stage") { 1 } else { 0 };
    }
    if let Some(l) = std::env::var("COZY_STAGE_LEN").ok().and_then(|v| v.parse::<usize>().ok()) {
        app.setup.stage_len = l.min(STAGE_KM.len() - 1);
    }
    // COZY_CAMPAIGN_STAGE=<stage id> preselects a campaign stage (for stage_intro / stage / stage_results)
    if let Ok(id) = std::env::var("COZY_CAMPAIGN_STAGE") {
        if let Some(k) = rally_core::campaign::campaign_kind_of(&id) {
            app.camp.set_kind(k);
        }
        for (ci, c) in campaign_data::chapters().iter().enumerate() {
            if let Some(si) = c.stages.iter().position(|st| st.id == id) {
                app.camp.chapter = ci;
                app.camp.stage = si;
            }
        }
    }
    // COZY_CAMPAIGN=circuit opens the circuit season on the campaign screen
    if std::env::var("COZY_CAMPAIGN").is_ok_and(|v| v.eq_ignore_ascii_case("circuit")) {
        app.camp.set_kind(rally_core::campaign::CampaignKind::Circuit);
    }
    // COZY_TITLE_PAGE=single|multi: open the title menu on that page
    match std::env::var("COZY_TITLE_PAGE").as_deref() {
        Ok("single") => app.title_page = TitlePage::Single,
        Ok("multi") => app.title_page = TitlePage::Multi,
        _ => {}
    }
    if let Ok(scr) = std::env::var("COZY_SCREEN") {
        app.screen = match scr.as_str() {
            "setup" => Screen::Setup,
            "help" => Screen::Help,
            "online" => Screen::Online,
            // the online leader's race setup (no server needed: Set race just goes back)
            "online_setup" => {
                app.online.setup_for_online = true;
                Screen::Setup
            }
            "settings" => Screen::Settings,
            "race" | "loading" => Screen::Loading,
            "campaign" => Screen::Campaign,
            "championship" => app.champ_test_hook(),
            "specials" | "events" => {
                app.camp.enter_events();
                Screen::Specials
            }
            "stage_intro" => Screen::StageIntro,
            "leaderboard" => Screen::Leaderboard,
            "stage" | "stage_results" => {
                app.camp.begin();
                if scr == "stage_results" {
                    app.hooks.after_load = Some("results".into());
                }
                Screen::Loading
            }
            "pause" | "pause_settings" | "results" => {
                app.hooks.after_load = Some(scr.clone());
                Screen::Loading
            }
            _ => Screen::Title,
        };
    } else if app.hooks.autoplay {
        app.screen = Screen::Loading;
    }
    let start = get_time();
    // test hooks: COZY_ONLINE=<address> joins a server at startup (COZY_NAME sets the name);
    // COZY_ONLINE_LEAD=<n> makes this client pick a 1-lap race and start once n players are in
    let online_lead: Option<usize> = std::env::var("COZY_ONLINE_LEAD").ok().and_then(|v| v.parse().ok());
    let mut online_lead_done = false;
    if let Ok(addr) = std::env::var("COZY_ONLINE") {
        let name = std::env::var("COZY_NAME").unwrap_or_else(|_| "Tester".into());
        app.online.client = Some(rally_net::NetClient::connect(&addr, &name, app.setup.cars[0] as u8, app.setup.paints[0] as u8));
        app.screen = Screen::Online;
    }
    let mut shot_idx = 0;
    display::start(settings::get().display);
    loop {
        // window mode changes (they take a few frames) and F11 / Alt+Enter
        display::frame();
        if let (Some(n), false) = (online_lead, online_lead_done) {
            if app.online.client.as_ref().is_some_and(|c| c.is_leader() && c.players.len() >= n) {
                online_lead_done = true;
                // COZY_ONLINE_RULES=1: everyone on Sim assists in the leader's car
                if std::env::var("COZY_ONLINE_RULES").is_ok() {
                    app.setup.online_assists = 4;
                    app.setup.online_car = Some(app.setup.cars[0]);
                }
                // COZY_ONLINE_EVENT=<n>: an event race (0 = today's event, i = specials()[i - 1]),
                // COZY_ONLINE_MSG=<text>: the leader's fireworks message
                if let Some(e) = std::env::var("COZY_ONLINE_EVENT").ok().and_then(|v| v.parse().ok()) {
                    app.setup.discipline = 2;
                    app.setup.event = e;
                    app.setup.event_msg = std::env::var("COZY_ONLINE_MSG").unwrap_or_default();
                }
                // COZY_ONLINE_CHAMP=<rallies>: an online championship instead (2, 3 or 4 rallies;
                // COZY_CHAMP_TIER=<0..2>); COZY_ONLINE_AUTO=1 then starts every stage
                if let Some(n) = std::env::var("COZY_ONLINE_CHAMP").ok().and_then(|v| v.parse::<usize>().ok()) {
                    app.setup.discipline = 3;
                    app.setup.champ_len = rally_core::championship::ONLINE_RALLIES.iter().position(|&r| r == n).unwrap_or(0);
                    app.setup.champ_tier = std::env::var("COZY_CHAMP_TIER").ok().and_then(|v| v.parse().ok()).unwrap_or(0usize).min(2);
                }
                let mut rs = app.setup.online_settings(false);
                rs.laps = 1;
                app.online.send(&rally_net::ClientMsg::SetSettings(rs));
                // COZY_ONLINE_PICK=1: only pick the race (lobby screenshots), don't start it
                if std::env::var("COZY_ONLINE_PICK").is_err() {
                    app.online.send(&rally_net::ClientMsg::StartRace);
                }
            }
        }
        input::poll(); // [gameplay] gamepads
        app.screen_t += get_frame_time().min(0.05);
        app.online.poll();
        // the leader started a race: everyone in the lobby (or on results) goes to the line.
        // Retried every frame: `goto` is ignored while a fade is still playing.
        if app.online.pending_start.is_some() && app.screen != Screen::Loading && app.trans.target != Some(Screen::Loading) && app.trans.phase == 0 {
            app.start_race();
        }
        match app.screen {
            Screen::Title => app.title(),
            Screen::Help => app.help(),
            Screen::Setup => app.setup_screen(),
            Screen::Settings => app.settings_screen(),
            Screen::Loading => app.loading(),
            Screen::Race => app.race(),
            Screen::Results => app.results(),
            Screen::Campaign => app.campaign_screen(),
            Screen::Specials => app.specials_screen(),
            Screen::Championship => app.championship_screen(),
            Screen::StageIntro => app.stage_intro(),
            Screen::StageResults => app.stage_results(),
            Screen::Leaderboard => app.leaderboard_screen(),
            Screen::Online => app.online_screen(),
        }
        app.draw_overlays();
        app.update_transition();
        let elapsed = (get_time() - start) as f32;
        if shot_idx < app.hooks.shots.len() && elapsed >= app.hooks.shots[shot_idx] {
            // flush 2D so the HUD is in the capture
            unsafe { get_internal_gl().flush() };
            let img = get_screen_data();
            let path = format!("{}/shot_{:02}_{:.0}s.png", app.hooks.shot_dir, shot_idx, elapsed);
            img.export_png(&path);
            println!("saved {path}");
            shot_idx += 1;
        }
        if let Some(e) = app.hooks.exit_after {
            if elapsed > e {
                if let Some(s) = &app.session {
                    let r = &s.world.race;
                    for i in r.standings() {
                        let rr = &r.racers[i];
                        println!("P{} {} lap {} finished {:?} best {:?}", rr.place, s.names[i], rr.lap, rr.finish_time, rr.best_lap);
                    }
                }
                std::process::exit(0);
            }
        }
        next_frame().await;
    }
}
