//! World Championship screens (one `Screen::Championship`, several views): the season hub
//! (calendar + standings), a new season (car, paint, assists, tier), the stage intro (map,
//! forecast, rally standings, damage), the stage and rally results and the season finale.
//! Rules and data: `rally_core::championship`; saving and the stage at run time:
//! `championship_mode`.
use crate::campaign_screens::{chip, draw_profile, draw_stage_map};
use crate::championship_mode as cm;
use crate::ui::*;
use crate::{settings, App, Screen, ASSISTS};
use macroquad::prelude::*;
use rally_core::biome::Biome;
use rally_core::campaign::Medal;
use rally_core::championship::{ground_of, ordinal, Championship, Tier, PLAYER, RALLIES, SERVICE_REPAIR, STAGE_REPAIR};
use rally_core::race::format_time;
use rally_core::track::Track;
use rally_core::vehicle::{car_specs, CarClass};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChampView {
    /// Calendar + standings (or the welcome when there's no season)
    Hub,
    /// Pick car, paint, assists and tier for a new season
    NewSeason,
    /// "You have an unfinished championship" warning
    ConfirmNew,
    StageIntro,
    /// After a stage (the session is still alive behind it)
    StageResult,
    RallyResult,
    SeasonEnd,
}

enum Msg {
    Track(String, Arc<Track>),
    Reference(String, f32),
}

pub struct ChampState {
    pub view: ChampView,
    car: usize,
    paint: usize,
    assists: usize,
    tier: Tier,
    /// Stage the intro is preparing (track for the map, reference run for the rivals)
    intro_id: String,
    intro_track: Option<Arc<Track>>,
    reference: Option<f32>,
    rx: Option<Receiver<Msg>>,
    /// Shown once on the hub (e.g. the game closed during a stage)
    notice: Option<String>,
    /// Pause menu: asked to confirm retiring
    pub confirm_retire: bool,
    /// The stage last started (rally, stage): what the stage result shows
    driven: (usize, usize),
    /// Rally result animation: which rally it plays for, its clock, skipped, and the sounds
    /// already played (last tally value, events bitmask, your place on the rolling table)
    rr_for: Option<(u64, usize)>,
    rr_t: f32,
    rr_skip: bool,
    rr_shown: u32,
    rr_events: u32,
    rr_place: usize,
}

impl ChampState {
    pub fn new() -> ChampState {
        let rally = car_specs().iter().filter(|c| c.class == CarClass::Rally).map(|c| c.id as usize).collect::<Vec<_>>();
        ChampState {
            view: ChampView::Hub,
            car: rally.get(2).copied().unwrap_or(0),
            paint: 0,
            assists: settings::get().assists,
            tier: Tier::Junior,
            intro_id: String::new(),
            intro_track: None,
            reference: None,
            rx: None,
            notice: None,
            confirm_retire: false,
            driven: (0, 0),
            rr_for: None,
            rr_t: 0.0,
            rr_skip: false,
            rr_shown: 0,
            rr_events: 0,
            rr_place: 0,
        }
    }

    /// Entering the championship from the menus: settle a stage left half-driven, pick the view
    pub fn open(&mut self) {
        if !cm::running() {
            if let Some(c) = cm::season().filter(|c| c.in_stage) {
                let name = c.current_stage().map(|s| s.name.clone()).unwrap_or_default();
                cm::update(|c| c.retire());
                self.notice = Some(format!("You left {name} during the run: retired from the rally (no restarts)."));
            }
        }
        cm::clear_active();
        self.view = match cm::season() {
            None => ChampView::NewSeason,
            Some(_) => ChampView::Hub,
        };
    }

    /// Generate the stage's track and time the reference run off-thread
    fn prepare(&mut self, c: &Championship) {
        let Some(def) = c.current_stage() else { return };
        if self.intro_id == def.id {
            return;
        }
        self.intro_id = def.id.clone();
        self.intro_track = None;
        self.reference = None;
        let (tx, rx) = channel();
        let params = def.params.clone();
        let id = def.id.clone();
        let car = c.car;
        let km = def.distance_km();
        std::thread::spawn(move || {
            let t = Arc::new(Track::generate(&params));
            let _ = tx.send(Msg::Track(id.clone(), t.clone()));
            // the course car: your car driven by the reference autopilot sets the yardstick
            let r = rally_core::campaign_run::reference_run_on(t, car).map(|r| r.time).filter(|t| t.is_finite()).unwrap_or(km * 45.0);
            let _ = tx.send(Msg::Reference(id, r));
        });
        self.rx = Some(rx);
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Track(id, t) if id == self.intro_id => self.intro_track = Some(t),
                Msg::Reference(id, r) if id == self.intro_id => self.reference = Some(r),
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------- drawing helpers

pub(crate) fn biome_tint(b: Biome) -> Color {
    match b {
        Biome::Meadow | Biome::Forest | Biome::Philippines | Biome::RiceTerraces => MINT,
        Biome::Autumn | Biome::CottonSavanna => PEACH,
        Biome::Coast | Biome::Taiga | Biome::Croatia => SKY,
        Biome::Desert | Biome::Poland => BUTTER,
        Biome::Snow | Biome::BirchForest => LAVENDER,
    }
}

pub(crate) fn surname(name: &str) -> &str {
    name.split(' ').next_back().unwrap_or(name)
}

pub(crate) fn gap(t: f32) -> String {
    if t < 60.0 { format!("+{:.1}", t) } else { format!("+{}", format_time(t)) }
}

/// One table row: place, name (+ nation), right-hand value(s). `me` highlights it; `dot`
/// marks a friend (online: their paint)
#[allow(clippy::too_many_arguments)]
pub(crate) fn table_row(x: f32, y: f32, w: f32, h: f32, place: &str, name: &str, nation: &str, right: &str, right2: &str, me: bool, dim: bool, dot: Option<Color>) {
    let s = scale();
    if me {
        rounded_rect(x, y, w, h, h * 0.5, with_alpha(BUTTER, 0.75));
    } else if dot.is_some() {
        rounded_rect(x, y, w, h, h * 0.5, with_alpha(mix(CREAM, SKY, 0.45), 0.55));
    }
    let ink = if dim { INK_SOFT } else { INK };
    let size = (h * 0.5).min(18.0 * s);
    text_right(place, x + 34.0 * s, mid_baseline(y + h * 0.5, size), size, INK_SOFT);
    let name_x = if let Some(col) = dot {
        circle(x + 44.0 * s, y + h * 0.5, 4.5 * s, col);
        x + 54.0 * s
    } else {
        x + 46.0 * s
    };
    text(name, name_x, mid_baseline(y + h * 0.5, size), size, ink);
    if !nation.is_empty() {
        let nx = name_x + 6.0 * s + text_size(name, size).x;
        text(nation, nx, mid_baseline(y + h * 0.5, size * 0.75), size * 0.75, INK_SOFT);
    }
    let r2w = if right2.is_empty() { 0.0 } else { 70.0 * s };
    text_right(right, x + w - 14.0 * s - r2w, mid_baseline(y + h * 0.5, size), size, ink);
    if !right2.is_empty() {
        text_right(right2, x + w - 14.0 * s, mid_baseline(y + h * 0.5, size), size, INK_SOFT);
    }
}

/// The friend dot of driver `i` (online seasons: people in their paint)
pub(crate) fn dot_of(c: &Championship, i: usize) -> Option<Color> {
    (c.humans > 1 && c.is_human(i)).then(|| rgb3(crate::models::PAINTS[c.drivers[i].paint as usize % crate::models::PAINTS.len()]))
}

/// Rows to show of a list of `n` where `me` sits: the top `top`, plus `me` if below
pub(crate) fn rows_with_me(order: &[usize], me: usize, top: usize) -> Vec<(usize, usize)> {
    let mut v: Vec<(usize, usize)> = order.iter().copied().enumerate().take(top).collect();
    if let Some(p) = order.iter().position(|i| *i == me) {
        if p >= top {
            v.push((p, me));
        }
    }
    v
}

pub(crate) fn damage_bar(x: f32, y: f32, w: f32, d: f32) {
    let s = scale();
    let h = 14.0 * s;
    rounded_rect(x, y, w, h, h * 0.5, with_alpha(INK, 0.12));
    rounded_rect(x, y, (w * d.min(1.0)).max(h), h, h * 0.5, cm::damage_color(d));
}

pub(crate) fn plural(n: impl Into<u64>, one: &str, many: &str) -> String {
    let n = n.into();
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Standings table (championship points), up to `rows` lines; `me` (driver) highlighted
#[allow(clippy::too_many_arguments)]
pub(crate) fn standings_table(c: &Championship, x: f32, y: f32, w: f32, rh: f32, rows: usize, before: Option<&[u32]>, me: usize) {
    let st = c.standings();
    let wins = c.wins();
    let order: Vec<usize> = st.iter().map(|(i, _)| *i).collect();
    // (no arrows after the first rally: everyone was level before it)
    let prev_rank = before.filter(|b| b.iter().any(|p| *p > 0)).map(|b| {
        let mut v: Vec<(usize, u32)> = b.iter().copied().enumerate().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.iter().map(|(i, _)| *i).collect::<Vec<_>>()
    });
    let mut yy = y;
    for (place, i) in rows_with_me(&order, me, rows) {
        let d = &c.drivers[i];
        let pts = st[place].1;
        let w2 = if wins[i] > 0 { format!("{}W", wins[i]) } else { String::new() };
        table_row(x, yy, w, rh, &format!("{}", place + 1), &d.name, &d.nation, &plural(pts, "pt", "pts"), &w2, i == me, false, dot_of(c, i));
        // movement since the last rally
        if let Some(prev) = &prev_rank {
            if let Some(p0) = prev.iter().position(|j| *j == i) {
                let s = scale();
                let ax = x + 8.0 * s;
                let ay = yy + rh * 0.5;
                if p0 > place {
                    arrow_tri(ax, ay, 9.0 * s, 1.0, shade(MINT, 0.8));
                } else if p0 < place {
                    arrow_tri(ax, ay, 9.0 * s, -1.0, BERRY);
                }
            }
        }
        yy += rh;
    }
}

/// Seconds the championship table takes to roll to its new order
pub(crate) const ROLL_TIME: f32 = 1.6;

/// When each part of the rally result animation happens (seconds since it opened)
struct RallyTimeline {
    /// card pops in / the rally points start counting / the Power Stage bonus pops in /
    /// the count is complete / the card leaves and the total flies / it lands /
    /// the table starts rolling / everything is done
    card: f32,
    main: f32,
    power: f32,
    tallied: f32,
    fly: f32,
    land: f32,
    roll: f32,
    done: f32,
    rally_pts: u32,
    power_pts: u32,
    main_dur: f32,
}

impl RallyTimeline {
    fn new(rally_pts: u32, power_pts: u32, won: bool) -> RallyTimeline {
        let card = 0.35;
        let main = card + 0.55;
        let main_dur = if rally_pts == 0 { 0.0 } else { (0.35 + rally_pts as f32 * 0.03).min(1.1) };
        let power = main + main_dur + 0.3;
        let tallied = if power_pts > 0 { power + 0.2 + 0.45 } else { main + main_dur };
        let hold = if rally_pts + power_pts == 0 { 1.4 } else if won { 1.5 } else { 1.0 };
        let fly = tallied + hold;
        let land = fly + 0.6;
        let roll = land + 0.1;
        RallyTimeline { card, main, power, tallied, fly, land, roll, done: roll + ROLL_TIME + 0.5, rally_pts, power_pts, main_dur }
    }

    /// The points shown by the counter at time `at`
    fn tally(&self, at: f32) -> u32 {
        let m = if self.main_dur <= 0.0 { if at >= self.main { 1.0 } else { 0.0 } } else { ((at - self.main) / self.main_dur).clamp(0.0, 1.0) };
        let mut v = (self.rally_pts as f32 * ease_out(m)).round() as u32;
        if self.power_pts > 0 {
            let p = ((at - self.power - 0.2) / 0.45).clamp(0.0, 1.0);
            v += (self.power_pts as f32 * p).round() as u32;
        }
        v
    }

    /// 1 right as the counter goes up a point, fading to 0 (the number's bounce)
    fn tick_pop(&self, at: f32) -> f32 {
        let dt = 1.0 / 60.0;
        let mut back = 0.0;
        let now = self.tally(at);
        while back < 0.12 {
            if self.tally(at - back - dt) < now {
                return 1.0 - back / 0.12;
            }
            back += dt;
        }
        0.0
    }
}

/// Place (0-based) of driver `i` in a points list (ties: lower index first)
pub(crate) fn rank_of(points: &[u32], i: usize) -> usize {
    (0..points.len()).filter(|&j| points[j] > points[i] || (points[j] == points[i] && j < i)).count()
}

/// The championship table rolling from the points before this rally (`before`) to now:
/// counters tick up, rows slide to their new places, "+n" beside everyone who scored, arrows at
/// the end. `roll` 0..1, `flash` lights your row (your points just landed). Returns your place
/// (0-based) as shown right now.
#[allow(clippy::too_many_arguments)]
fn standings_roll(c: &Championship, x: f32, y: f32, w: f32, rh: f32, before: &[u32], roll: f32, flash: f32, me: usize) -> usize {
    let s = scale();
    let after = c.points();
    let wins = c.wins();
    let new_order: Vec<usize> = c.standings().iter().map(|(i, _)| *i).collect();
    let first = before.iter().all(|p| *p == 0);
    let count = ease_out((roll / 0.55).clamp(0.0, 1.0));
    let slide = {
        let t = ((roll - 0.3) / 0.7).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let mut my_place = 0;
    let place_after = |i: usize| new_order.iter().position(|j| *j == i).unwrap_or(0);
    let moving = |i: usize| rank_of(before, i) != place_after(i) && slide > 0.0 && slide < 1.0;
    // rows that stay first, then the ones changing places (each on its own strip, so they
    // pass cleanly), you last
    let mut draw: Vec<usize> = (0..after.len()).filter(|i| *i != me && !moving(*i)).collect();
    draw.extend((0..after.len()).filter(|i| *i != me && moving(*i)));
    draw.push(me);
    for i in draw {
        let p0 = rank_of(before, i) as f32;
        let p1 = place_after(i) as f32;
        let pf = p0 + (p1 - p0) * slide;
        if moving(i) {
            let yy = y + pf * rh;
            soft_shadow(x, yy, w, rh, rh * 0.5, 0.5);
            rounded_rect(x, yy, w, rh, rh * 0.5, CREAM);
        }
        if i == me {
            my_place = pf.round() as usize;
        }
        let yy = y + pf * rh;
        let gained = after[i] - before[i];
        let shown = before[i] + (gained as f32 * count).round() as u32;
        let d = &c.drivers[i];
        let w2 = if wins[i] > 0 { format!("{}W", wins[i]) } else { " ".to_string() };
        if i == me && flash > 0.0 {
            rounded_rect(x - 4.0 * s * flash, yy - 3.0 * s * flash, w + 8.0 * s * flash, rh + 6.0 * s * flash, rh * 0.5, with_alpha(BUTTER, 0.9 * flash));
        }
        table_row(x, yy, w, rh, &format!("{}", pf.round() as usize + 1), &d.name, &d.nation, &plural(shown, "pt", "pts"), &w2, i == me, false, dot_of(c, i));
        if gained > 0 {
            let a = ((roll - 0.02) / 0.15).clamp(0.0, 1.0);
            if a > 0.0 {
                pill(&format!("+{gained}"), x + w - 175.0 * s, yy + rh * 0.5, 14.0 * s, with_alpha(if i == me { BUTTER } else { mix(CREAM, MINT, 0.6) }, a), with_alpha(INK, a));
            }
        }
        // movement since the last rally, once the table has settled
        if roll >= 1.0 && !first {
            let ax = x + 8.0 * s;
            let ay = yy + rh * 0.5;
            if p1 < p0 {
                arrow_tri(ax, ay, 9.0 * s, 1.0, shade(MINT, 0.8));
            } else if p1 > p0 {
                arrow_tri(ax, ay, 9.0 * s, -1.0, BERRY);
            }
        }
    }
    my_place
}

/// Championship points per driver before rally `r` counted
pub(crate) fn points_before(c: &Championship, r: usize) -> Vec<u32> {
    let mut p = c.points();
    if let Some(res) = c.results.get(r).filter(|res| res.done) {
        for (i, v) in res.points.iter().enumerate() {
            p[i] -= v;
        }
    }
    p
}

pub(crate) fn stage_chips(c: &Championship, def: &rally_core::campaign::StageDef, x: f32, cy: f32) -> f32 {
    let s = scale();
    let mut cx = x;
    cx += chip(cx, cy, &format!("{:.1} km", def.distance_km()), 16.0 * s, with_alpha(BUTTER, 0.6), None) + 8.0 * s;
    let surf = match def.params.surface {
        rally_core::surfacemap::SurfaceMode::Mixed => "Mixed".to_string(),
        _ => {
            let g = ground_of(&def.params).name();
            let mut n = g.to_string();
            n[..1].make_ascii_uppercase();
            n
        }
    };
    cx += chip(cx, cy, &surf, 16.0 * s, with_alpha(PEACH, 0.5), None) + 8.0 * s;
    if def.params.night {
        cx += chip(cx, cy, "Night", 16.0 * s, with_alpha(LAVENDER, 0.6), None) + 8.0 * s;
    }
    if c.rallies.iter().any(|r| r.stages.last().is_some_and(|l| l.id == def.id)) {
        cx += chip(cx, cy, "Power Stage: bonus points", 16.0 * s, with_alpha(BERRY, 0.45), None) + 8.0 * s;
    }
    cx
}

impl App {
    fn champ_buttons(&mut self, labels: &[(&str, Color)], x: f32, y: f32, w: f32, h: f32) -> Option<usize> {
        let s = scale();
        let n = labels.len() as f32;
        let bw = (w - (n - 1.0) * 12.0 * s) / n;
        let mut hit = None;
        for (k, (l, col)) in labels.iter().enumerate() {
            let bx = x + k as f32 * (bw + 12.0 * s);
            let pressed = if k == 0 { button_back(&mut self.focus, l, bx, y, bw, h, *col) } else { button(&mut self.focus, l, bx, y, bw, h, *col) };
            if pressed {
                hit = Some(k);
            }
        }
        hit
    }

    /// Leave a finished stage's results: free the session, pick the next view
    fn champ_after_stage(&mut self) {
        self.end_session();
        cm::clear_active();
        self.set_music(crate::audio::Music::Menu);
        let c = cm::season();
        self.champ.view = match c {
            Some(c) if c.rally_done() => ChampView::RallyResult,
            Some(_) => ChampView::StageIntro,
            None => ChampView::Hub,
        };
        self.goto(Screen::Championship);
    }

    /// A championship stage is over (from `race`): show its result over the orbiting car
    pub(crate) fn champ_stage_over(&mut self) {
        let Some(sess) = self.session.as_ref() else { return };
        let car = sess.players[0].car;
        self.results_cine = crate::cinematic::Cinematic::orbit(car);
        self.results_cine.frame = vec2(0.42, -0.30);
        self.champ.view = ChampView::StageResult;
        self.switch_now(Screen::Championship);
        self.set_music(crate::audio::Music::Results);
        let (r, k) = self.champ.driven;
        let me_first = cm::season().is_some_and(|c| c.stage_order(r, k).first().is_some_and(|(i, _)| *i == PLAYER));
        crate::audio::medal_jingle(if me_first { rally_core::campaign::Medal::Gold } else { rally_core::campaign::Medal::Bronze });
    }

    /// Test hook for COZY_SCREEN=championship: COZY_CHAMP_SIM=<n> settles n stages first (r<k>: k rallies),
    /// COZY_CHAMP_VIEW=new|confirm|intro|rally|season picks the screen; stage drives the next
    /// stage now, stage_result fast-forwards it, pause/retire open the pause menu in it
    pub(crate) fn champ_test_hook(&mut self) -> Screen {
        if let Ok(v) = std::env::var("COZY_CHAMP_SIM") {
            match v.strip_prefix('r').and_then(|k| k.parse().ok()) {
                Some(k) => cm::test_simulate(1000, Some(k)),
                None => cm::test_simulate(v.parse().unwrap_or(0), None),
            }
        }
        self.champ.open();
        let view = std::env::var("COZY_CHAMP_VIEW").unwrap_or_default();
        self.champ.view = match view.as_str() {
            "new" => ChampView::NewSeason,
            "confirm" => ChampView::ConfirmNew,
            "intro" => ChampView::StageIntro,
            "rally" => ChampView::RallyResult,
            "season" => ChampView::SeasonEnd,
            "stage" | "stage_result" | "pause" | "retire" => {
                let Some(c) = cm::season() else { return Screen::Championship };
                let Some(def) = c.current_stage().cloned() else { return Screen::Championship };
                self.champ.driven = (c.rally, c.stage);
                if cm::start_stage(def.distance_km() * 42.0, 0.5).is_some() {
                    match view.as_str() {
                        "stage_result" => self.hooks.after_load = Some("results".into()),
                        "pause" => self.hooks.after_load = Some("pause".into()),
                        "retire" => {
                            self.hooks.after_load = Some("pause".into());
                            self.champ.confirm_retire = true;
                        }
                        _ => {}
                    }
                    return Screen::Loading;
                }
                ChampView::Hub
            }
            _ => self.champ.view,
        };
        Screen::Championship
    }

    /// Pause menu: "Retire from the rally?"
    pub(crate) fn champ_retire_confirm(&mut self) {
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let w = (520.0 * s).min(sw - 40.0 * s);
        let h = 270.0 * s;
        let x = (sw - w) * 0.5;
        let y = (sh - h) * 0.5;
        panel(x, y, w, h);
        text_mid("Retire from the rally?", x + w * 0.5, y + 46.0 * s, 28.0 * s, INK);
        // an online championship stage: the server's season (leaving the race retires you)
        let online = self.online.in_race();
        let rally = if online { self.online.champ().and_then(|ch| ch.season.current_rally().map(|r| r.name.clone())) } else { cm::season().and_then(|c| c.current_rally().map(|r| r.name.clone())) }.unwrap_or_default();
        text_mid(&format!("You score no points in {rally}."), x + w * 0.5, y + 92.0 * s, 18.0 * s, INK);
        text_mid("The season goes on at the next rally.", x + w * 0.5, y + 120.0 * s, 18.0 * s, INK_SOFT);
        let mut f = std::mem::take(&mut self.pause_focus);
        f.begin(2);
        let bh = 52.0 * s;
        let bw = (w - 48.0 * s - 12.0 * s) / 2.0;
        let by = y + h - bh - 24.0 * s;
        let keep = button_back(&mut f, "Keep driving", x + 24.0 * s, by, bw, bh, MINT);
        let retire = button(&mut f, "Retire", x + 36.0 * s + bw, by, bw, bh, BERRY);
        let back = f.back;
        self.pause_focus = f;
        if keep || back {
            self.champ.confirm_retire = false;
            self.pause_focus = Focus::default();
        } else if retire && online {
            self.champ.confirm_retire = false;
            self.pause_focus = Focus::default();
            self.goto(Screen::Online);
        } else if retire {
            self.champ_retire();
        }
    }

    /// Pause menu "Retire from rally" (confirmed)
    pub(crate) fn champ_retire(&mut self) {
        cm::retire();
        self.champ.confirm_retire = false;
        self.end_session();
        cm::clear_active();
        self.champ.view = ChampView::RallyResult;
        self.goto(Screen::Championship);
    }

    pub(crate) fn championship_screen(&mut self) {
        if self.champ.view == ChampView::StageResult {
            self.champ_stage_result();
            return;
        }
        self.menu_backdrop();
        screen_wash(Color::new(1.0, 0.96, 0.9, 0.35), Color::new(1.0, 0.94, 0.88, 0.5));
        match self.champ.view {
            ChampView::Hub => self.champ_hub(),
            ChampView::NewSeason => self.champ_new_season(),
            ChampView::ConfirmNew => {
                self.champ_hub_draw(false);
                self.champ_confirm_new();
            }
            ChampView::StageIntro => self.champ_stage_intro(),
            ChampView::RallyResult => self.champ_rally_result(),
            ChampView::SeasonEnd => self.champ_season_end(),
            ChampView::StageResult => {}
        }
    }

    // ------------------------------------------------------------ hub

    fn champ_hub(&mut self) {
        let Some(c) = cm::season() else {
            self.champ.view = ChampView::NewSeason;
            return;
        };
        let clicked = self.champ_hub_draw(true);
        match clicked {
            Some(0) => self.goto(Screen::Title),
            Some(1) => {
                if cm::has_unfinished() {
                    self.champ.view = ChampView::ConfirmNew;
                    self.focus = Focus::default();
                } else {
                    self.champ.view = ChampView::NewSeason;
                    self.focus = Focus::default();
                }
            }
            Some(2) => {
                self.champ.notice = None;
                self.champ.view = if c.season_over() {
                    ChampView::SeasonEnd
                } else if c.rally_done() {
                    ChampView::RallyResult
                } else {
                    ChampView::StageIntro
                };
                self.goto(Screen::Championship);
            }
            _ => {
                if self.focus.back {
                    self.goto(Screen::Title);
                }
            }
        }
    }

    /// The hub: header, calendar, standings, buttons (when `interactive`). Returns the button hit.
    fn champ_hub_draw(&mut self, interactive: bool) -> Option<usize> {
        let c = cm::season()?;
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let t = self.screen_t;
        text_outlined("World Championship", m + 6.0 * s, m + 46.0 * s, 44.0 * s, CREAM);
        let car = car_specs().get(c.car as usize).map(|c| c.name).unwrap_or("?");
        let sub = format!("Season {}  -  {} tier  -  driving the {car}", c.season, c.tier.name());
        text(&sub, m + 8.0 * s, m + 76.0 * s, 18.0 * s, INK);
        let top = m + 92.0 * s;
        let bh = 52.0 * s;
        let ph = sh - top - bh - 2.0 * m;
        let appear = ease_back((t / 0.4).min(1.0));
        // calendar
        let lw = ((sw - 3.0 * m) * 0.5).max(420.0 * s).min(sw - 2.0 * m);
        let lx = m - (1.0 - appear) * 40.0 * s;
        panel(lx, top, lw, ph);
        text("Calendar", lx + 22.0 * s, top + 34.0 * s, 20.0 * s, INK_SOFT);
        text_right(&format!("{} of {RALLIES} rallies", c.results.iter().filter(|r| r.done).count()), lx + lw - 22.0 * s, top + 34.0 * s, 16.0 * s, INK_SOFT);
        let rh = ((ph - 60.0 * s) / RALLIES as f32).min(46.0 * s);
        let mut y = top + 48.0 * s;
        for (r, rally) in c.rallies.iter().enumerate() {
            let res = &c.results[r];
            let current = r == c.rally && !c.season_over();
            if current {
                rounded_rect(lx + 12.0 * s, y + 2.0 * s, lw - 24.0 * s, rh - 4.0 * s, (rh - 4.0 * s) * 0.5, with_alpha(BUTTER, 0.7));
            }
            circle(lx + 34.0 * s, y + rh * 0.5, 9.0 * s, biome_tint(rally.biome));
            text_mid(&format!("{}", r + 1), lx + 34.0 * s, y + rh * 0.5, 13.0 * s, INK);
            let size = (rh * 0.4).min(18.0 * s);
            text(&rally.name, lx + 54.0 * s, mid_baseline(y + rh * 0.5, size), size, if res.done || current { INK } else { INK_SOFT });
            let info = if res.done {
                match &res.retired[PLAYER] {
                    Some(_) => "Retired".to_string(),
                    None => {
                        let p = c.rally_order(r).iter().position(|(i, _)| *i == PLAYER).unwrap_or(0) + 1;
                        format!("{}  -  {}", ordinal(p), plural(res.points[PLAYER], "pt", "pts"))
                    }
                }
            } else if current {
                format!("Stage {} of {}", c.stage + 1, rally.stages.len())
            } else {
                format!("{} stages  -  {:.0} km", rally.stages.len(), rally.km())
            };
            text_right(&info, lx + lw - 24.0 * s, mid_baseline(y + rh * 0.5, size * 0.9), size * 0.9, if res.done && res.retired[PLAYER].is_some() { BERRY } else { INK_SOFT });
            y += rh;
        }
        // standings
        let rx = lx + lw + m;
        let rw = sw - rx - m;
        if rw > 260.0 * s {
            let rx = rx + (1.0 - appear) * 60.0 * s;
            panel(rx, top, rw, ph);
            text("Standings", rx + 22.0 * s, top + 34.0 * s, 20.0 * s, INK_SOFT);
            let srh = ((ph - 110.0 * s) / 11.0).min(34.0 * s);
            standings_table(&c, rx + 10.0 * s, top + 48.0 * s, rw - 20.0 * s, srh, 10, None, PLAYER);
            // the title fight
            let st = c.standings();
            let lead = st[0].1;
            let mine = c.points()[PLAYER];
            let note = if c.season_over() {
                if st[0].0 == PLAYER { "You are the champion!".to_string() } else { format!("{} won the title", c.drivers[st[0].0].name) }
            } else if st[0].0 == PLAYER {
                let second = st.get(1).map(|x| x.1).unwrap_or(0);
                format!("You lead by {} pts", mine - second)
            } else if c.title_alive() {
                format!("{} pts behind {}  -  {} still to win", lead - mine, surname(&c.drivers[st[0].0].name), c.points_left())
            } else {
                "The title is out of reach: go for the podium".to_string()
            };
            text(&note, rx + 22.0 * s, top + ph - 20.0 * s, 16.0 * s, INK);
        }
        if let Some(n) = self.champ.notice.clone() {
            let w = text_size(&n, 16.0 * s).x + 30.0 * s;
            rounded_rect(sw - w - m, m + 22.0 * s, w, 34.0 * s, 17.0 * s, with_alpha(PEACH, 0.9));
            text_mid(&n, sw - w * 0.5 - m, m + 39.0 * s, 16.0 * s, INK);
        }
        if !interactive {
            return None;
        }
        self.focus.begin(3);
        let label = if c.season_over() {
            "Season results"
        } else if c.rally_done() {
            "Rally results"
        } else if c.stage == 0 {
            "Start the rally"
        } else {
            "Next stage"
        };
        self.champ_buttons(&[("Back", CREAM), ("New championship", LAVENDER), (label, PEACH)], m, sh - m - bh, sw - 2.0 * m, bh)
    }

    fn champ_confirm_new(&mut self) {
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        rounded_rect_gradient(0.0, 0.0, sw, sh, 0.0, Color::new(0.24, 0.18, 0.3, 0.35), Color::new(0.24, 0.18, 0.3, 0.5));
        let w = (560.0 * s).min(sw - 40.0 * s);
        let h = 280.0 * s;
        let x = (sw - w) * 0.5;
        let y = (sh - h) * 0.5;
        panel(x, y, w, h);
        text_mid("Start a new championship?", x + w * 0.5, y + 46.0 * s, 28.0 * s, INK);
        let sum = cm::season().map(|c| c.summary()).unwrap_or_default();
        text_mid("You have an unfinished season:", x + w * 0.5, y + 92.0 * s, 18.0 * s, INK_SOFT);
        text_mid(&sum, x + w * 0.5, y + 120.0 * s, 18.0 * s, INK);
        text_mid("A new championship ends it for good.", x + w * 0.5, y + 156.0 * s, 18.0 * s, BERRY);
        self.focus.begin(2);
        let bh = 52.0 * s;
        match self.champ_buttons(&[("Keep my season", MINT), ("Start new", PEACH)], x + 24.0 * s, y + h - bh - 24.0 * s, w - 48.0 * s, bh) {
            Some(0) => {
                self.champ.view = ChampView::Hub;
                self.focus = Focus::default();
            }
            Some(1) => {
                self.champ.view = ChampView::NewSeason;
                self.focus = Focus::default();
            }
            _ => {
                if self.focus.back {
                    self.champ.view = ChampView::Hub;
                    self.focus = Focus::default();
                }
            }
        }
    }

    // ------------------------------------------------------------ new season

    fn champ_new_season(&mut self) {
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let t = self.screen_t;
        let appear = ease_back((t / 0.4).min(1.0));
        text_outlined("World Championship", m + 6.0 * s, m + 46.0 * s, 44.0 * s, CREAM);
        text("A new season: eight rallies around the world against nine rivals.", m + 8.0 * s, m + 76.0 * s, 18.0 * s, INK);
        let top = m + 92.0 * s;
        let ph = sh - top - m;
        let lw = ((sw - 3.0 * m) * 0.52).max(460.0 * s).min(sw - 2.0 * m);
        let lx = m - (1.0 - appear) * 40.0 * s;
        panel(lx, top, lw, ph);
        let px = lx + 24.0 * s;
        let rules = [
            "8 rallies, 3 to 5 stages each: new roads and weather every season",
            "One car for the whole season",
            "No restarts: a stage counts the moment it starts",
            "Going off costs 10 s; the crew fixes only part of the damage",
            "Wreck the car and it can't start the next stage: out of the rally",
            "Points for the top ten, bonus points on the Power Stage",
        ];
        let mut y = top + 36.0 * s;
        for r in rules {
            circle(px + 6.0 * s, y - 5.0 * s, 4.0 * s, PEACH);
            text(r, px + 20.0 * s, y, 16.0 * s, INK);
            y += 26.0 * s;
        }
        // choices
        let rally_cars: Vec<usize> = car_specs().iter().filter(|c| c.class == CarClass::Rally).map(|c| c.id as usize).collect();
        if !rally_cars.contains(&self.champ.car) {
            self.champ.car = rally_cars[0];
        }
        let best = cm::best_tier();
        if self.champ.tier > best {
            self.champ.tier = best;
        }
        self.focus.begin(6);
        let rh = 44.0 * s;
        let step = rh + 8.0 * s;
        let rw = lw - 48.0 * s;
        let mut ry = y + 6.0 * s;
        let specs = car_specs();
        let pos = rally_cars.iter().position(|c| *c == self.champ.car).unwrap_or(0);
        let d = selector(&mut self.focus, "Car", specs[self.champ.car].name, px, ry, rw, rh, PEACH);
        self.champ.car = rally_cars[((pos as i32 + d).rem_euclid(rally_cars.len() as i32)) as usize];
        ry += step;
        let np = crate::models::PAINTS.len();
        let paint = self.champ.paint % np;
        let d = selector_swatch(&mut self.focus, "Paint", crate::paint_name(paint), Some(rgb3(crate::models::PAINTS[paint])), px, ry, rw, rh, PEACH);
        self.champ.paint = ((paint as i32 + d).rem_euclid(np as i32)) as usize;
        ry += step;
        let d = selector(&mut self.focus, "Assists", ASSISTS[self.champ.assists].0, px, ry, rw, rh, LAVENDER);
        self.champ.assists = ((self.champ.assists as i32 + d).rem_euclid(ASSISTS.len() as i32)) as usize;
        ry += step;
        let tiers: Vec<Tier> = Tier::ALL.iter().copied().filter(|t| *t <= best).collect();
        if tiers.len() > 1 {
            let tp = tiers.iter().position(|t| *t == self.champ.tier).unwrap_or(0);
            let d = selector(&mut self.focus, "Tier", self.champ.tier.name(), px, ry, rw, rh, SKY);
            self.champ.tier = tiers[((tp as i32 + d).rem_euclid(tiers.len() as i32)) as usize];
        } else {
            selector_locked(&mut self.focus, "Tier", self.champ.tier.name(), "win a title to move up", px, ry, rw, rh, SKY);
        }
        text(self.champ.tier.blurb(), px + 4.0 * s, ry + rh + 24.0 * s, 15.0 * s, INK_SOFT);
        let bh = 52.0 * s;
        let by = top + ph - bh - 20.0 * s;
        let go = self.champ_buttons(&[("Back", CREAM), ("Start the season!", PEACH)], px, by, rw, bh);
        // right: the car + your career
        let rx = lx + lw + m;
        let rwid = sw - rx - m;
        if rwid > 240.0 * s {
            let rx = rx + (1.0 - appear) * 60.0 * s;
            panel(rx, top, rwid, ph);
            let ch = (ph * 0.5).min(rwid * 0.7);
            self.draw_car_preview(self.champ.car, self.champ.paint % np, rx + 10.0 * s, top + 10.0 * s, rwid - 20.0 * s, ch);
            let spec = &specs[self.champ.car];
            text(spec.name, rx + 24.0 * s, top + ch + 30.0 * s, 24.0 * s, INK);
            for (k, l) in wrap_lines(spec.blurb, 15.0 * s, rwid - 48.0 * s).iter().take(2).enumerate() {
                text(l, rx + 24.0 * s, top + ch + 54.0 * s + k as f32 * 20.0 * s, 15.0 * s, INK_SOFT);
            }
            let career = cm::career();
            let mut cy = top + ch + 110.0 * s;
            text("Trophy cabinet", rx + 24.0 * s, cy, 18.0 * s, INK_SOFT);
            cy += 8.0 * s;
            if career.seasons.is_empty() {
                text("No seasons yet: your first title awaits.", rx + 24.0 * s, cy + 22.0 * s, 16.0 * s, INK);
            } else {
                let titles = career.titles();
                text(&format!("{} {}  -  {}", titles, if titles == 1 { "title" } else { "titles" }, plural(career.wins(), "rally win", "rally wins")), rx + 24.0 * s, cy + 22.0 * s, 16.0 * s, INK);
                cy += 30.0 * s;
                for rec in career.seasons.iter().rev().take(((top + ph - cy - 10.0 * s) / (26.0 * s)).max(0.0) as usize) {
                    if rec.place == 1 {
                        crate::crown(rx + 34.0 * s, cy + 6.0 * s, 14.0 * s);
                    }
                    let carn = specs.get(rec.car as usize).map(|c| c.name).unwrap_or("?");
                    text(&format!("Season {}  -  {}  -  {}, {} pts, {} ({carn})", rec.season, rec.tier.name(), ordinal(rec.place), rec.points, plural(rec.wins, "win", "wins")), rx + 50.0 * s, cy + 12.0 * s, 15.0 * s, INK);
                    cy += 26.0 * s;
                }
            }
        }
        match go {
            Some(1) => {
                cm::new_championship(self.champ.tier, self.champ.car as u8, (self.champ.paint % np) as u8, self.champ.assists as u8);
                settings::update(|st| st.assists = self.champ.assists);
                self.champ.notice = None;
                self.champ.view = ChampView::Hub;
                self.goto(Screen::Championship);
            }
            Some(0) => self.champ_back_from_new(),
            _ => {
                if self.focus.back {
                    self.champ_back_from_new();
                }
            }
        }
    }

    fn champ_back_from_new(&mut self) {
        if cm::season().is_some() {
            self.champ.view = ChampView::Hub;
            self.focus = Focus::default();
        } else {
            self.goto(Screen::Title);
        }
    }

    // ------------------------------------------------------------ stage intro

    fn champ_stage_intro(&mut self) {
        let Some(c) = cm::season() else {
            self.champ.view = ChampView::Hub;
            return;
        };
        let Some(def) = c.current_stage().cloned() else {
            self.champ.view = ChampView::Hub;
            return;
        };
        self.champ.prepare(&c);
        self.champ.poll();
        let rally = &c.rallies[c.rally];
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let appear = ease_back((self.screen_t / 0.4).min(1.0));
        let lw = (sw * 0.46).max(500.0 * s).min(sw - 2.0 * m);
        let lx = m - (1.0 - appear) * 40.0 * s;
        let h = sh - 2.0 * m;
        panel(lx, m, lw, h);
        let px = lx + 26.0 * s;
        text(&format!("{}  -  Rally {} of {}  -  Stage {} of {}", rally.name, c.rally + 1, RALLIES, c.stage + 1, rally.stages.len()), px, m + 34.0 * s, 17.0 * s, INK_SOFT);
        text(&def.name, px, m + 74.0 * s, 38.0 * s, INK);
        let cy = m + 106.0 * s;
        stage_chips(&c, &def, px, cy);
        let (wx, hint) = crate::campaign_data::forecast(&def);
        chip(px, cy + 36.0 * s, &format!("Forecast: {hint}"), 16.0 * s, with_alpha(SKY, 0.45), Some(wx));
        // the rally so far
        let mut y = cy + 70.0 * s;
        let rw = lw - 52.0 * s;
        if c.stage == 0 {
            text("Everyone starts level. Set the pace!", px, y + 10.0 * s, 18.0 * s, INK);
            y += 30.0 * s;
        } else {
            text("Rally standings", px, y + 8.0 * s, 16.0 * s, INK_SOFT);
            y += 16.0 * s;
            let order = c.rally_order(c.rally);
            let ids: Vec<usize> = order.iter().map(|(i, _)| *i).collect();
            let lead = order.first().and_then(|(_, t)| *t);
            let rh = 28.0 * s;
            for (place, i) in rows_with_me(&ids, PLAYER, 5) {
                let tot = order[place].1;
                let right = match (tot, lead) {
                    (Some(t), Some(l)) if place == 0 => {
                        let _ = l;
                        format_time(t)
                    }
                    (Some(t), Some(l)) => gap(t - l),
                    _ => "out".into(),
                };
                table_row(px - 10.0 * s, y, rw + 10.0 * s, rh, &format!("{}", place + 1), &c.drivers[i].name, &c.drivers[i].nation, &right, "", i == PLAYER, tot.is_none(), None);
                y += rh;
            }
        }
        // the car
        y += 14.0 * s;
        text("Your car", px, y + 4.0 * s, 16.0 * s, INK_SOFT);
        text_right(&format!("damage {:.0}%", c.damage * 100.0), px + rw, y + 4.0 * s, 16.0 * s, INK);
        damage_bar(px, y + 14.0 * s, rw, c.damage);
        text(cm::damage_note(c.damage), px, y + 50.0 * s, 16.0 * s, INK);
        if c.service_due(c.rally, c.stage) {
            text(&format!("Service after this stage: the mechanics fix {:.0}% of the damage.", SERVICE_REPAIR * 100.0), px, y + 74.0 * s, 15.0 * s, INK_SOFT);
        } else if c.damage > 0.6 && c.stage < rally.power_stage() {
            text("Finish a stage at 100% and you can't start the next one.", px, y + 74.0 * s, 15.0 * s, BERRY);
        } else if c.stage < rally.power_stage() {
            text(&format!("After this stage the crew patches up {:.0}% of the damage.", STAGE_REPAIR * 100.0), px, y + 74.0 * s, 15.0 * s, INK_SOFT);
        }
        // buttons
        let bh = 52.0 * s;
        let byb = m + h - bh - 22.0 * s;
        let ready = self.champ.reference.is_some();
        self.focus.begin(2);
        let bw = (rw - 12.0 * s) / 2.0;
        let back = button_back(&mut self.focus, "Back", px, byb, bw, bh, CREAM);
        let go = if ready {
            button(&mut self.focus, "Start stage!", px + bw + 12.0 * s, byb, bw, bh, PEACH)
        } else {
            button_disabled(&mut self.focus, "", px + bw + 12.0 * s, byb, bw, bh, PEACH);
            let a = get_time() as f32 * 5.0;
            let cx = px + bw + 12.0 * s + 26.0 * s;
            arc(cx, byb + bh * 0.5, 7.0 * s, 10.0 * s, a, a + 4.0, with_alpha(INK, 0.5));
            text("Course car on the stage...", cx + 20.0 * s, mid_baseline(byb + bh * 0.5, 16.0 * s), 16.0 * s, INK_SOFT);
            false
        };
        text("No restarts: once you start, this stage counts.", px, byb - 12.0 * s, 15.0 * s, INK_SOFT);
        // map
        let mx = lx + lw + m;
        let mw = sw - mx - m;
        if mw > 200.0 * s {
            let mx = mx + (1.0 - appear) * 60.0 * s;
            panel(mx, m, mw, h);
            text("Stage map", mx + 22.0 * s, m + 34.0 * s, 18.0 * s, INK_SOFT);
            let prof_h = 70.0 * s;
            let map_h = h - prof_h - 110.0 * s;
            rounded_rect(mx + 16.0 * s, m + 48.0 * s, mw - 32.0 * s, map_h, 16.0 * s, with_alpha(lighten(biome_tint(rally.biome), 0.55), 0.8));
            match &self.champ.intro_track {
                Some(tr) => {
                    let reveal = ((self.screen_t - 0.2) / 1.2).clamp(0.0, 1.0);
                    draw_stage_map(tr, mx + 16.0 * s, m + 48.0 * s, mw - 32.0 * s, map_h, ease_out(reveal));
                    draw_profile(tr, mx + 30.0 * s, m + 48.0 * s + map_h + 30.0 * s, mw - 60.0 * s, prof_h);
                }
                None => {
                    let cc = vec2(mx + mw * 0.5, m + 48.0 * s + map_h * 0.5);
                    let a = get_time() as f32 * 4.0;
                    arc(cc.x, cc.y, 16.0 * s, 22.0 * s, a, a + 4.2, with_alpha(INK, 0.4));
                    text_mid("Surveying the stage...", cc.x, cc.y + 44.0 * s, 18.0 * s, INK_SOFT);
                }
            }
        }
        if go {
            let r = self.champ.reference.unwrap_or(def.distance_km() * 45.0);
            let assists = ASSISTS[(c.assists as usize).min(ASSISTS.len() - 1)].1;
            if cm::start_stage(r, assists).is_some() {
                self.champ.driven = (c.rally, c.stage);
                self.champ.intro_id.clear();
                self.start_race();
            }
        } else if back || self.focus.back {
            self.champ.view = ChampView::Hub;
            self.goto(Screen::Championship);
        }
    }

    // ------------------------------------------------------------ stage result

    fn champ_stage_result(&mut self) {
        let Some(sess) = self.session.as_mut() else {
            self.champ_after_stage();
            return;
        };
        let dt = get_frame_time().min(0.05);
        sess.update(dt, None);
        self.results_cine.update(sess, dt);
        let horizon = sess.scene.sky_horizon;
        clear_background(Color::new(horizon[0], horizon[1], horizon[2], 1.0));
        sess.draw_3d(&mut self.gpu, |_, _, _| {});
        let Some(c) = cm::season() else { return };
        // the stage just driven (its rally may be over already)
        let (r, k) = self.champ.driven;
        if r >= c.rallies.len() || k >= c.results[r].stages.len() {
            return;
        }
        let label = if c.results[r].done { "Rally results" } else { "Next stage" };
        if self.stage_result_view(&c, r, k, PLAYER, Some(c.damage), label) {
            self.champ_after_stage();
        }
    }

    /// The result of stage `k` of rally `r` for driver `me` (a person; a guest sees the
    /// tables only): your time and place, the stage times, the rally standings, the car
    /// (`damage_now`: None = the rally is over and the car is being rebuilt), the rivals'
    /// mishaps. Returns true when the button (`label`) is pressed.
    pub(crate) fn stage_result_view(&mut self, c: &Championship, r: usize, k: usize, me: usize, damage_now: Option<f32>, label: &str) -> bool {
        let stage = &c.rallies[r].stages[k];
        let res = &c.results[r].stages[k];
        let person = c.is_human(me);
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let t = self.screen_t;
        let fade = ease_out((t / 0.5).min(1.0));
        rounded_rect_gradient(0.0, 0.0, sw, sh, 0.0, Color::new(0.24, 0.18, 0.3, 0.08 * fade), Color::new(0.24, 0.18, 0.3, 0.38 * fade));
        let order = c.stage_order(r, k);
        let my_place = order.iter().position(|(i, _)| *i == me).map(|p| p + 1);
        if my_place == Some(1) {
            crate::confetti(t);
        }
        let m = 24.0 * s;
        let bh = 52.0 * s;
        let ph = sh - 2.0 * m - bh - 14.0 * s;
        // left: your time and the stage times
        let lw = ((sw - 3.0 * m) * 0.5).min(560.0 * s);
        let kk = ease_back((t / 0.4).min(1.0));
        let lx = m - (1.0 - kk) * 40.0 * s;
        panel(lx, m, lw, ph);
        let cx = lx + lw * 0.5;
        text_mid(&format!("{}  -  Stage {} of {}", c.rallies[r].name, k + 1, c.rallies[r].stages.len()), cx, m + 30.0 * s, 16.0 * s, INK_SOFT);
        text_mid(&stage.name, cx, m + 58.0 * s, 24.0 * s, INK);
        let my_time = if person { res.times[me] } else { None };
        // out of the rally before this stage: these runs didn't count
        let out_before = person && (0..k).any(|kk| c.results[r].stages.get(kk).is_some_and(|p| p.times[me].is_none()));
        let tp = pop((t - 0.2) * 1.2);
        match (my_time, my_place) {
            (Some(tm), Some(p)) => {
                text_mid(&format_time(tm), cx, m + 104.0 * s, 46.0 * s * tp.max(0.01), INK);
                let pen = res.penalty_of(me);
                let pen = if pen > 0.0 { format!("  (incl. +{:.0}s penalty)", pen) } else { String::new() };
                let what = if p == 1 { "Fastest on the stage!".to_string() } else { format!("{} fastest of {}{pen}", ordinal(p), order.len()) };
                text_mid(&what, cx, m + 138.0 * s, 18.0 * s, if p == 1 { shade(MINT, 0.7) } else { INK });
            }
            _ if !person => text_mid("Stage times", cx, m + 110.0 * s, 34.0 * s, INK),
            _ if out_before => text_mid("Out of the rally", cx, m + 110.0 * s, 34.0 * s, INK_SOFT),
            _ => text_mid("Retired", cx, m + 110.0 * s, 40.0 * s, BERRY),
        }
        let rh = ((ph - 190.0 * s) / 10.5).min(30.0 * s);
        let mut y = m + 160.0 * s;
        let best = order.first().map(|(_, t)| *t).unwrap_or(0.0);
        let ids: Vec<usize> = order.iter().map(|(i, _)| *i).collect();
        for (place, i) in rows_with_me(&ids, me, 10) {
            let tm = order[place].1;
            let right = if place == 0 { format_time(tm) } else { gap(tm - best) };
            table_row(lx + 10.0 * s, y, lw - 20.0 * s, rh, &format!("{}", place + 1), &c.drivers[i].name, &c.drivers[i].nation, &right, "", i == me, false, dot_of(c, i));
            y += rh;
        }
        // right: the rally after this stage, the car, what happened
        let rx = lx + lw + m;
        let rw = sw - rx - m;
        if rw > 260.0 * s {
            let rx = rx + (1.0 - kk) * 60.0 * s;
            panel(rx, m, rw, ph);
            let px = rx + 22.0 * s;
            text(if c.results[r].done { "Rally final" } else { "Rally standings" }, px, m + 32.0 * s, 18.0 * s, INK_SOFT);
            let ro = c.rally_order(r);
            let rids: Vec<usize> = ro.iter().map(|(i, _)| *i).collect();
            let lead = ro.first().and_then(|(_, t)| *t);
            let rrh = ((ph * 0.5 - 50.0 * s) / 6.0).min(28.0 * s);
            let mut y = m + 42.0 * s;
            for (place, i) in rows_with_me(&rids, me, 5) {
                let right = match (ro[place].1, lead) {
                    (Some(tm), Some(_)) if place == 0 => format_time(tm),
                    (Some(tm), Some(l)) => gap(tm - l),
                    _ => "out".into(),
                };
                table_row(rx + 10.0 * s, y, rw - 20.0 * s, rrh, &format!("{}", place + 1), &c.drivers[i].name, &c.drivers[i].nation, &right, "", i == me, ro[place].1.is_none(), dot_of(c, i));
                y += rrh;
            }
            y += 16.0 * s;
            if person {
                // damage report
                let took_now = res.damage_of(me);
                text("Your car", px, y + 4.0 * s, 16.0 * s, INK_SOFT);
                let dmg_now = damage_now.unwrap_or(0.0);
                let took = match (took_now > 0.005, damage_now) {
                    (true, Some(d)) => format!("+{:.0}% on this stage  -  now {:.0}%", took_now * 100.0, d * 100.0),
                    (false, Some(d)) => format!("no new damage  -  {:.0}%", d * 100.0),
                    (true, None) => format!("+{:.0}% on this stage", took_now * 100.0),
                    (false, None) => "no new damage".to_string(),
                };
                text_right(&took, rx + rw - 22.0 * s, y + 4.0 * s, 15.0 * s, INK);
                damage_bar(px, y + 14.0 * s, rw - 44.0 * s, dmg_now);
                y += 50.0 * s;
                if let Some(why) = &c.results[r].retired[me] {
                    for l in wrap_lines(&format!("Out of the rally: {why}."), 16.0 * s, rw - 44.0 * s).iter().take(2) {
                        text(l, px, y, 16.0 * s, BERRY);
                        y += 22.0 * s;
                    }
                } else if damage_now.is_none() {
                    text("Rally over: the crew rebuilds the car for the next one.", px, y, 16.0 * s, shade(MINT, 0.7));
                    y += 22.0 * s;
                } else if c.service_due(r, k) {
                    text(&format!("Service! The mechanics fixed {:.0}% of the damage.", SERVICE_REPAIR * 100.0), px, y, 16.0 * s, shade(MINT, 0.7));
                    y += 22.0 * s;
                } else if !c.results[r].done && took_now + dmg_now > 0.005 {
                    text(&format!("The crew patched up {:.0}% of the damage.", STAGE_REPAIR * 100.0), px, y, 16.0 * s, shade(MINT, 0.7));
                    y += 22.0 * s;
                } else {
                    text(cm::damage_note(dmg_now), px, y, 16.0 * s, INK);
                    y += 22.0 * s;
                }
            }
            // the rivals' stage
            y += 6.0 * s;
            for (i, note) in res.incidents.iter().take(3) {
                for l in wrap_lines(&format!("{} {note}", c.drivers[*i].name), 15.0 * s, rw - 44.0 * s).iter().take(1) {
                    text(l, px, y, 15.0 * s, INK_SOFT);
                    y += 20.0 * s;
                }
            }
        }
        self.focus.begin(1);
        let bw = 320.0 * s;
        button(&mut self.focus, label, sw - m - bw, sh - m - bh, bw, bh, PEACH) || self.focus.back
    }

    // ------------------------------------------------------------ rally result

    fn champ_rally_result(&mut self) {
        let Some(c) = cm::season() else {
            self.champ.view = ChampView::Hub;
            return;
        };
        if !c.rally_done() {
            self.champ.view = ChampView::Hub;
            return;
        }
        let label = if c.rally + 1 >= c.rallies.len() { "Season finale" } else { "Continue" };
        if self.rally_result_view(&c, c.rally, PLAYER, label) {
            self.champ.rr_for = None;
            cm::update(|c| c.next_rally());
            if cm::season().is_some_and(|c| c.season_over()) {
                cm::record_season();
                self.champ.view = ChampView::SeasonEnd;
            } else {
                self.champ.view = ChampView::Hub;
            }
            self.goto(Screen::Championship);
        }
    }

    /// Rally `r`'s result for person `me`: the reward card (place, points counting up, the
    /// Power Stage bonus) flies into the championship table, which rolls to its new order.
    /// Any input skips the animation; returns true when the button (`label`) is pressed.
    pub(crate) fn rally_result_view(&mut self, c: &Championship, r: usize, me: usize, label: &str) -> bool {
        let res = &c.results[r];
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let order = c.rally_order(r);
        let my_place = order.iter().position(|(i, _)| *i == me).unwrap_or(0) + 1;
        let finished = res.retired[me].is_none();
        let won = finished && my_place == 1;
        let before = points_before(c, r);

        // ---- the animation's clock (restarts for each rally; any input skips to the end)
        if self.champ.rr_for != Some((c.seed, r)) {
            self.champ.rr_for = Some((c.seed, r));
            self.champ.rr_t = 0.0;
            self.champ.rr_skip = false;
            self.champ.rr_shown = 0;
            self.champ.rr_events = 0;
            self.champ.rr_place = rank_of(&before, me);
        }
        self.champ.rr_t += get_frame_time().min(0.05);
        // test hook: COZY_CHAMP_ANIM_T=<s> holds the animation at that moment (screenshots)
        if let Some(v) = std::env::var("COZY_CHAMP_ANIM_T").ok().and_then(|v| v.parse().ok()) {
            self.champ.rr_t = v;
        }
        let tl = RallyTimeline::new(res.points[me] - res.power_points[me], res.power_points[me], won);
        let skipped = self.champ.rr_skip;
        let at = if skipped { tl.done + 10.0 } else { self.champ.rr_t };
        let playing = at < tl.done;

        // title (straight away)
        let title = if !finished {
            format!("{}: retired", c.rallies[r].name)
        } else if won {
            format!("You won {}!", c.rallies[r].name)
        } else {
            format!("{}: {}", c.rallies[r].name, ordinal(my_place))
        };
        let tpop = ease_back((at / 0.35).clamp(0.0, 1.0));
        text_outlined(&title, m + 6.0 * s - (1.0 - tpop) * 30.0 * s, m + 46.0 * s, 40.0 * s, with_alpha(CREAM, tpop.min(1.0)));
        let pts = res.points[me];
        let sub = if res.power_points[me] > 0 { format!("+{pts} points ({} from the Power Stage)", res.power_points[me]) } else { format!("+{pts} points") };
        text(&sub, m + 8.0 * s, m + 76.0 * s, 18.0 * s, with_alpha(INK, ((at - tl.fly) / 0.4).clamp(0.0, 1.0)));
        if finished && my_place <= 3 && at > tl.card {
            crate::confetti(at - tl.card);
        }

        // ---- the tables (slide in as the card leaves)
        let top = m + 92.0 * s;
        let bh = 52.0 * s;
        let ph = sh - top - bh - 2.0 * m;
        let appear = ease_back(((at - tl.fly) / 0.45).clamp(0.0, 1.0));
        let lw = ((sw - 3.0 * m) * 0.5).max(420.0 * s).min(sw - 2.0 * m);
        let rx0 = m + lw + m;
        let rw = sw - rx0 - m;
        let has_champ = rw > 260.0 * s;
        let srh = ((ph - 90.0 * s) / 11.0).min(32.0 * s);
        // where your points land: your row's points in the championship table (before the roll)
        let land = if has_champ {
            vec2(rx0 + rw - 120.0 * s, top + 42.0 * s + rank_of(&before, me) as f32 * srh + srh * 0.5)
        } else {
            vec2(sw - m - 80.0 * s, top + 60.0 * s)
        };
        if at > tl.fly {
            let lx = m - (1.0 - appear) * 40.0 * s;
            panel_tinted(lx, top, lw, ph, CREAM, appear.min(1.0));
            text("Final classification", lx + 22.0 * s, top + 32.0 * s, 18.0 * s, INK_SOFT);
            let lead = order.first().and_then(|(_, t)| *t);
            let rh = ((ph - 50.0 * s) / order.len() as f32).min(32.0 * s);
            let mut y = top + 42.0 * s;
            for (place, (i, tot)) in order.iter().enumerate() {
                let right = match (tot, lead) {
                    (Some(tm), Some(_)) if place == 0 => format_time(*tm),
                    (Some(tm), Some(l)) => gap(tm - l),
                    _ => "retired".into(),
                };
                let p = res.points[*i];
                let p2 = if p > 0 { plural(p, "pt", "pts") } else { String::new() };
                table_row(lx + 10.0 * s, y, lw - 20.0 * s, rh, &if tot.is_some() { format!("{}", place + 1) } else { "-".into() }, &c.drivers[*i].name, &c.drivers[*i].nation, &right, &p2, *i == me, tot.is_none(), dot_of(c, *i));
                y += rh;
            }
            if has_champ {
                let rx = rx0 + (1.0 - appear) * 60.0 * s;
                panel_tinted(rx, top, rw, ph, CREAM, appear.min(1.0));
                text("Championship", rx + 22.0 * s, top + 32.0 * s, 18.0 * s, INK_SOFT);
                let roll = ((at - tl.roll) / ROLL_TIME).clamp(0.0, 1.0);
                // your points arriving make your row glow
                let flash = (1.0 - (at - tl.land) / 0.8).clamp(0.0, 1.0) * if at >= tl.land { 1.0 } else { 0.0 };
                let place_now = standings_roll(c, rx + 10.0 * s, top + 42.0 * s, rw - 20.0 * s, srh, &before, roll, flash, me);
                if playing && place_now < self.champ.rr_place {
                    crate::audio::split_chime(true);
                }
                self.champ.rr_place = place_now;
                let left = c.rallies.len() - (r + 1);
                let lead_now = c.standings()[0].0 == me;
                let note = if left == 0 {
                    "That was the last rally of the season.".to_string()
                } else if lead_now {
                    format!("You lead the championship with {left} to go!")
                } else if c.title_alive_for(me) {
                    format!("{left} rallies to go: the title is still possible.")
                } else {
                    format!("{left} rallies to go: fight for the podium.")
                };
                text(&note, rx + 22.0 * s, top + ph - 20.0 * s, 16.0 * s, with_alpha(INK, ((at - tl.roll - ROLL_TIME) / 0.4).clamp(0.0, 1.0)));
                // took the lead: a banner on the table
                let was_leading = rank_of(&before, me) == 0 && before.iter().any(|p| *p > 0);
                if lead_now && !was_leading && at > tl.roll + ROLL_TIME {
                    let k = ease_back(((at - tl.roll - ROLL_TIME) / 0.35).clamp(0.0, 1.0));
                    let label = "Championship leader!";
                    let w = text_size(label, 20.0 * s).x + 40.0 * s;
                    let bx = rx + rw - w - 18.0 * s;
                    let by = top + 12.0 * s;
                    rounded_rect(bx, by + 3.0 * s, w * k, 34.0 * s, 17.0 * s, with_alpha(shade(BUTTER, 0.7), k.min(1.0)));
                    rounded_rect(bx, by, w * k, 34.0 * s, 17.0 * s, with_alpha(BUTTER, k.min(1.0)));
                    if k > 0.6 {
                        text_mid(label, bx + w * 0.5, by + 17.0 * s, 20.0 * s, INK);
                    }
                    if playing && self.champ.rr_events & 16 == 0 {
                        self.champ.rr_events |= 16;
                        crate::audio::new_record();
                    }
                }
            }
        }

        // ---- the reward card: place, then the points counting up, then they fly to the table
        if at < tl.land {
            self.rally_card(c, r, my_place, finished, at, &tl, land, me);
        }
        if at < tl.done && at >= tl.card && self.champ.rr_events & 1 == 0 {
            self.champ.rr_events |= 1;
            crate::audio::ui_sound(crate::audio::UiSound::Select);
        }
        if playing {
            if at >= tl.power && res.power_points[me] > 0 && self.champ.rr_events & 2 == 0 {
                self.champ.rr_events |= 2;
                crate::audio::split_chime(true);
            }
            if at >= tl.tallied && self.champ.rr_events & 4 == 0 {
                self.champ.rr_events |= 4;
                if pts > 0 {
                    crate::audio::medal_jingle(if won {
                        Medal::Gold
                    } else if my_place <= 3 {
                        Medal::Silver
                    } else {
                        Medal::Bronze
                    });
                }
            }
            if at >= tl.land && self.champ.rr_events & 8 == 0 {
                self.champ.rr_events |= 8;
                crate::audio::split_chime(true);
            }
            let shown = tl.tally(at);
            if shown > self.champ.rr_shown {
                self.champ.rr_shown = shown;
                crate::audio::ui_sound(crate::audio::UiSound::Move);
            }
        }

        // ---- skip / continue
        self.focus.begin(1);
        let bw = 320.0 * s;
        if playing {
            let tapped = is_mouse_button_pressed(MouseButton::Left) || !touches().is_empty() && touches().iter().any(|t| t.phase == TouchPhase::Started);
            if self.focus.activated || self.focus.back || tapped {
                self.champ.rr_skip = true;
            }
            let hint = if crate::platform::MOBILE { "Tap to skip" } else { "Any key to skip" };
            text_right(hint, sw - m - 8.0 * s, sh - m - 18.0 * s, 16.0 * s, with_alpha(INK_SOFT, 0.8));
            return false;
        }
        button(&mut self.focus, label, sw - m - bw, sh - m - bh, bw, bh, PEACH) || self.focus.back
    }

    /// The reward card in the middle of the rally result: your place (crown / medal), the
    /// rally points counting up, the Power Stage bonus, then the total flies to `land`
    #[allow(clippy::too_many_arguments)]
    fn rally_card(&self, c: &Championship, r: usize, place: usize, finished: bool, at: f32, tl: &RallyTimeline, land: Vec2, me: usize) {
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let res = &c.results[r];
        let pts = res.points[me];
        let pp = res.power_points[me];
        // in: pop; out: shrink and fade while the number flies
        let pop = ease_back(((at - tl.card) / 0.4).clamp(0.0, 1.0));
        let out = ((at - tl.fly) / (tl.land - tl.fly)).clamp(0.0, 1.0);
        let card_a = (1.0 - out * 1.6).clamp(0.0, 1.0) * pop.min(1.0);
        if pop <= 0.0 {
            return;
        }
        // dim the backdrop behind the card
        rounded_rect_gradient(0.0, 0.0, sw, sh, 0.0, Color::new(0.24, 0.18, 0.3, 0.18 * card_a), Color::new(0.24, 0.18, 0.3, 0.32 * card_a));
        let w = (540.0 * s).min(sw - 40.0 * s);
        let h = 350.0 * s;
        let cx = sw * 0.5;
        let cy = sh * 0.5 + 10.0 * s;
        let k = pop * (1.0 - out * 0.3);
        let (cw, ch) = (w * k, h * k);
        if card_a > 0.01 {
            panel_tinted(cx - cw * 0.5, cy - ch * 0.5, cw, ch, CREAM, card_a);
        }
        let top = cy - ch * 0.5;
        let a = card_a;
        // the badge: crown (win), medal (podium), your place otherwise
        let by = top + 80.0 * s * k;
        let bob = (at * 3.0).sin() * 3.0 * s;
        if a > 0.01 {
            if !finished {
                circle(cx, by, 34.0 * s * k, with_alpha(mix(CREAM, INK_SOFT, 0.3), a));
                text_mid("-", cx, by, 40.0 * s * k, with_alpha(INK, a));
            } else if place == 1 {
                // sunburst behind the crown
                for i in 0..12 {
                    let ang = i as f32 / 12.0 * std::f32::consts::TAU + at * 0.6;
                    let r0 = 34.0 * s * k;
                    let r1 = 66.0 * s * k;
                    let d = vec2(ang.cos(), ang.sin());
                    let n = vec2(-d.y, d.x) * 9.0 * s * k;
                    draw_triangle(vec2(cx, by) + d * r0 + n, vec2(cx, by) + d * r0 - n, vec2(cx, by) + d * r1, with_alpha(BUTTER, 0.45 * a));
                }
                if a > 0.5 {
                    crate::crown(cx, by + bob, 58.0 * s * k);
                }
            } else if place <= 3 {
                crate::campaign_screens::draw_medal(cx, by + bob, 40.0 * s * k, if place == 2 { Medal::Silver } else { Medal::Bronze }, a);
            } else {
                circle(cx, by, 34.0 * s * k, with_alpha(SKY, a));
                text_mid(&ordinal(place), cx, by, 28.0 * s * k, with_alpha(INK, a));
            }
            let line = if !finished {
                format!("Out of {}", c.rallies[r].name)
            } else if place == 1 {
                "Rally winner!".to_string()
            } else {
                format!("{} in {}", ordinal(place), c.rallies[r].name)
            };
            text_mid(&line, cx, top + 142.0 * s * k, 26.0 * s * k, with_alpha(INK, a));
        }
        // the counter
        let shown = tl.tally(at);
        let tick_pop = tl.tick_pop(at);
        let num_c = vec2(cx, top + 222.0 * s * k);
        if out <= 0.0 {
            if pts == 0 && at > tl.main {
                let msg = if finished { "No points this time" } else { "No points: back stronger next rally" };
                text_mid(msg, cx, num_c.y, 30.0 * s, with_alpha(INK_SOFT, a * ((at - tl.main) / 0.3).clamp(0.0, 1.0)));
            } else if at > tl.main {
                let size = 108.0 * s * (1.0 + 0.16 * tick_pop);
                text_sticker_centered(&format!("+{shown}"), num_c.x, num_c.y + size * 0.32, size, if place == 1 { BUTTER } else { MINT }, a);
                // sparkles when the tally is complete
                let since = at - tl.tallied;
                if since > 0.0 && since < 0.9 {
                    for i in 0..14 {
                        let ang = i as f32 / 14.0 * std::f32::consts::TAU + i as f32 * 0.37;
                        let d = vec2(ang.cos(), ang.sin()) * (40.0 + since * 220.0) * s;
                        let rr = (6.0 - since * 6.0).max(0.0) * s;
                        circle(num_c.x + d.x, num_c.y + d.y * 0.6, rr, with_alpha([BUTTER, PEACH, MINT, SKY][i % 4], 1.0 - since / 0.9));
                    }
                }
            }
            // what the points are for
            let ly = top + 298.0 * s;
            if pts > 0 && at > tl.main {
                let rp = pts - pp;
                let label = format!("Rally  {}", plural(rp, "pt", "pts"));
                let lw = pill(&label, -1000.0, -1000.0, 17.0 * s, CREAM, INK);
                let pw = if pp > 0 { pill(&format!("Power Stage  +{pp}"), -1000.0, -1000.0, 17.0 * s, CREAM, INK) } else { 0.0 };
                let gapx = 12.0 * s;
                let total = lw + if pp > 0 { gapx + pw } else { 0.0 };
                let x0 = cx - total * 0.5;
                pill(&label, x0 + lw * 0.5, ly, 17.0 * s, with_alpha(mix(CREAM, MINT, 0.5), a), with_alpha(INK, a));
                if pp > 0 && at > tl.power {
                    let kk = ease_back(((at - tl.power) / 0.3).clamp(0.0, 1.0));
                    pill(&format!("Power Stage  +{pp}"), x0 + lw + gapx + pw * 0.5, ly - (1.0 - kk) * 14.0 * s, 17.0 * s * kk.max(0.01), with_alpha(mix(CREAM, LAVENDER, 0.7), a * kk.min(1.0)), with_alpha(INK, a * kk.min(1.0)));
                }
            }
        } else if pts > 0 {
            // the total flies to your row in the championship table
            let e = ease_out(out);
            let arc = (out * std::f32::consts::PI).sin() * 80.0 * s;
            let p = num_c.lerp(land, e) - vec2(0.0, arc);
            let size = (108.0 + (24.0 - 108.0) * e) * s;
            text_sticker_centered(&format!("+{pts}"), p.x, p.y + size * 0.32, size, if place == 1 { BUTTER } else { MINT }, 1.0);
            // a little trail of stars
            for j in 1..6 {
                let o = (out - j as f32 * 0.05).max(0.0);
                let e2 = ease_out(o);
                let q = num_c.lerp(land, e2) - vec2(0.0, (o * std::f32::consts::PI).sin() * 80.0 * s);
                circle(q.x, q.y, (5.0 - j as f32 * 0.7) * s, with_alpha(BUTTER, 0.8 - j as f32 * 0.13));
            }
        }
    }

    // ------------------------------------------------------------ season end

    fn champ_season_end(&mut self) {
        let Some(c) = cm::season() else {
            self.champ.view = ChampView::NewSeason;
            return;
        };
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let t = self.screen_t;
        let place = c.player_place();
        let champion = place == 1;
        if champion {
            crate::confetti(t);
        }
        let w = (640.0 * s).min(sw - 2.0 * m);
        let x = (sw - w) * 0.5;
        let k = ease_back((t / 0.5).min(1.0));
        let h = sh - 2.0 * m;
        panel(x, m + (1.0 - k) * 40.0 * s, w, h);
        let cx = x + w * 0.5;
        let mut y = m + 46.0 * s;
        if champion {
            crate::crown(cx, y - 6.0 * s, 26.0 * s);
            y += 30.0 * s;
            text_mid("World Champion!", cx, y, 40.0 * s, INK);
        } else {
            text_mid(&format!("Season {} over: {}", c.season, ordinal(place)), cx, y, 34.0 * s, INK);
        }
        y += 34.0 * s;
        let rec = c.record();
        text_mid(&format!("{} points  -  {}  -  {}  -  {} tier", rec.points, plural(rec.wins, "win", "wins"), plural(rec.podiums, "podium", "podiums"), c.tier.name()), cx, y, 18.0 * s, INK_SOFT);
        y += 20.0 * s;
        let rh = 28.0 * s;
        standings_table(&c, x + 20.0 * s, y, w - 40.0 * s, rh, 10, None, PLAYER);
        y += rh * 10.5 + 8.0 * s;
        let next = c.tier.next(place);
        let msg = if next > c.tier {
            format!("You've earned a {} drive next season!", next.name())
        } else if next < c.tier {
            format!("A tough year: next season is back in {}.", next.name())
        } else {
            format!("Next season: {} again. Go for the title!", next.name())
        };
        text_mid(&msg, cx, y + 10.0 * s, 18.0 * s, INK);
        let bh = 52.0 * s;
        self.focus.begin(2);
        match self.champ_buttons(&[("Main menu", CREAM), ("Next season", PEACH)], x + 24.0 * s, m + h - bh - 20.0 * s, w - 48.0 * s, bh) {
            Some(1) => {
                // the same car and paint, the tier the season earned (both can be changed)
                self.champ.tier = next;
                self.champ.car = c.car as usize;
                self.champ.paint = c.paint as usize;
                self.champ.view = ChampView::NewSeason;
                self.focus = Focus::default();
            }
            Some(0) => self.goto(Screen::Title),
            _ => {
                if self.focus.back {
                    self.goto(Screen::Title);
                }
            }
        }
    }
}
