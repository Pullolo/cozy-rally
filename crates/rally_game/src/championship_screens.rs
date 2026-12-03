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

fn biome_tint(b: Biome) -> Color {
    match b {
        Biome::Meadow | Biome::Forest | Biome::Philippines | Biome::RiceTerraces => MINT,
        Biome::Autumn | Biome::CottonSavanna => PEACH,
        Biome::Coast | Biome::Taiga | Biome::Croatia => SKY,
        Biome::Desert | Biome::Poland => BUTTER,
        Biome::Snow => LAVENDER,
    }
}

fn surname(name: &str) -> &str {
    name.split(' ').next_back().unwrap_or(name)
}

fn gap(t: f32) -> String {
    if t < 60.0 { format!("+{:.1}", t) } else { format!("+{}", format_time(t)) }
}

/// One table row: place, name (+ nation), right-hand value(s). `me` highlights it.
#[allow(clippy::too_many_arguments)]
fn table_row(x: f32, y: f32, w: f32, h: f32, place: &str, name: &str, nation: &str, right: &str, right2: &str, me: bool, dim: bool) {
    let s = scale();
    if me {
        rounded_rect(x, y, w, h, h * 0.5, with_alpha(BUTTER, 0.75));
    }
    let ink = if dim { INK_SOFT } else { INK };
    let size = (h * 0.5).min(18.0 * s);
    text_right(place, x + 34.0 * s, mid_baseline(y + h * 0.5, size), size, INK_SOFT);
    text(name, x + 46.0 * s, mid_baseline(y + h * 0.5, size), size, ink);
    if !nation.is_empty() {
        let nx = x + 52.0 * s + text_size(name, size).x;
        text(nation, nx, mid_baseline(y + h * 0.5, size * 0.75), size * 0.75, INK_SOFT);
    }
    let r2w = if right2.is_empty() { 0.0 } else { 70.0 * s };
    text_right(right, x + w - 14.0 * s - r2w, mid_baseline(y + h * 0.5, size), size, ink);
    if !right2.is_empty() {
        text_right(right2, x + w - 14.0 * s, mid_baseline(y + h * 0.5, size), size, INK_SOFT);
    }
}

/// Rows to show of a list of `n` where `me` sits: the top `top`, plus `me` if below
fn rows_with_me(order: &[usize], me: usize, top: usize) -> Vec<(usize, usize)> {
    let mut v: Vec<(usize, usize)> = order.iter().copied().enumerate().take(top).collect();
    if let Some(p) = order.iter().position(|i| *i == me) {
        if p >= top {
            v.push((p, me));
        }
    }
    v
}

fn damage_bar(x: f32, y: f32, w: f32, d: f32) {
    let s = scale();
    let h = 14.0 * s;
    rounded_rect(x, y, w, h, h * 0.5, with_alpha(INK, 0.12));
    rounded_rect(x, y, (w * d.min(1.0)).max(h), h, h * 0.5, cm::damage_color(d));
}

fn plural(n: impl Into<u64>, one: &str, many: &str) -> String {
    let n = n.into();
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Standings table (championship points), up to `rows` lines
fn standings_table(c: &Championship, x: f32, y: f32, w: f32, rh: f32, rows: usize, before: Option<&[u32]>) {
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
    for (place, i) in rows_with_me(&order, PLAYER, rows) {
        let d = &c.drivers[i];
        let pts = st[place].1;
        let w2 = if wins[i] > 0 { format!("{}W", wins[i]) } else { String::new() };
        table_row(x, yy, w, rh, &format!("{}", place + 1), &d.name, &d.nation, &plural(pts, "pt", "pts"), &w2, i == PLAYER, false);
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

/// Championship points per driver before rally `r` counted
fn points_before(c: &Championship, r: usize) -> Vec<u32> {
    let mut p = c.points();
    if let Some(res) = c.results.get(r).filter(|res| res.done) {
        for (i, v) in res.points.iter().enumerate() {
            p[i] -= v;
        }
    }
    p
}

fn stage_chips(c: &Championship, def: &rally_core::campaign::StageDef, x: f32, cy: f32) -> f32 {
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
    if c.rallies.get(c.rally).is_some_and(|r| r.stages.last().map(|l| l.id == def.id).unwrap_or(false)) {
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

    /// Test hook for COZY_SCREEN=championship: COZY_CHAMP_SIM=<n> settles n stages first,
    /// COZY_CHAMP_VIEW=new|confirm|intro|rally|season picks the screen; stage drives the next
    /// stage now, stage_result fast-forwards it, pause/retire open the pause menu in it
    pub(crate) fn champ_test_hook(&mut self) -> Screen {
        if let Some(n) = std::env::var("COZY_CHAMP_SIM").ok().and_then(|v| v.parse().ok()) {
            cm::test_simulate(n);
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
        let rally = cm::season().and_then(|c| c.current_rally().map(|r| r.name.clone())).unwrap_or_default();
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
            standings_table(&c, rx + 10.0 * s, top + 48.0 * s, rw - 20.0 * s, srh, 10, None);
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
                table_row(px - 10.0 * s, y, rw + 10.0 * s, rh, &format!("{}", place + 1), &c.drivers[i].name, &c.drivers[i].nation, &right, "", i == PLAYER, tot.is_none());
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
        let stage = &c.rallies[r].stages[k];
        let res = &c.results[r].stages[k];
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let t = self.screen_t;
        let fade = ease_out((t / 0.5).min(1.0));
        rounded_rect_gradient(0.0, 0.0, sw, sh, 0.0, Color::new(0.24, 0.18, 0.3, 0.08 * fade), Color::new(0.24, 0.18, 0.3, 0.38 * fade));
        let order = c.stage_order(r, k);
        let my_place = order.iter().position(|(i, _)| *i == PLAYER).map(|p| p + 1);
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
        let my_time = res.times[PLAYER];
        let tp = pop((t - 0.2) * 1.2);
        match (my_time, my_place) {
            (Some(tm), Some(p)) => {
                text_mid(&format_time(tm), cx, m + 104.0 * s, 46.0 * s * tp.max(0.01), INK);
                let pen = if res.penalty > 0.0 { format!("  (incl. +{:.0}s penalty)", res.penalty) } else { String::new() };
                let what = if p == 1 { "Fastest on the stage!".to_string() } else { format!("{} fastest of {}{pen}", ordinal(p), order.len()) };
                text_mid(&what, cx, m + 138.0 * s, 18.0 * s, if p == 1 { shade(MINT, 0.7) } else { INK });
            }
            _ => text_mid("Retired", cx, m + 110.0 * s, 40.0 * s, BERRY),
        }
        let rh = ((ph - 190.0 * s) / 10.5).min(30.0 * s);
        let mut y = m + 160.0 * s;
        let best = order.first().map(|(_, t)| *t).unwrap_or(0.0);
        let ids: Vec<usize> = order.iter().map(|(i, _)| *i).collect();
        for (place, i) in rows_with_me(&ids, PLAYER, 10) {
            let tm = order[place].1;
            let right = if place == 0 { format_time(tm) } else { gap(tm - best) };
            table_row(lx + 10.0 * s, y, lw - 20.0 * s, rh, &format!("{}", place + 1), &c.drivers[i].name, &c.drivers[i].nation, &right, "", i == PLAYER, false);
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
            for (place, i) in rows_with_me(&rids, PLAYER, 5) {
                let right = match (ro[place].1, lead) {
                    (Some(tm), Some(_)) if place == 0 => format_time(tm),
                    (Some(tm), Some(l)) => gap(tm - l),
                    _ => "out".into(),
                };
                table_row(rx + 10.0 * s, y, rw - 20.0 * s, rrh, &format!("{}", place + 1), &c.drivers[i].name, &c.drivers[i].nation, &right, "", i == PLAYER, ro[place].1.is_none());
                y += rrh;
            }
            y += 16.0 * s;
            // damage report
            let dmg_now = c.damage;
            text("Your car", px, y + 4.0 * s, 16.0 * s, INK_SOFT);
            let took = if res.damage > 0.005 { format!("+{:.0}% on this stage  -  now {:.0}%", res.damage * 100.0, dmg_now * 100.0) } else { format!("no new damage  -  {:.0}%", dmg_now * 100.0) };
            text_right(&took, rx + rw - 22.0 * s, y + 4.0 * s, 15.0 * s, INK);
            damage_bar(px, y + 14.0 * s, rw - 44.0 * s, dmg_now);
            y += 50.0 * s;
            if let Some(why) = &c.results[r].retired[PLAYER] {
                for l in wrap_lines(&format!("Out of the rally: {why}."), 16.0 * s, rw - 44.0 * s).iter().take(2) {
                    text(l, px, y, 16.0 * s, BERRY);
                    y += 22.0 * s;
                }
            } else if c.service_due(r, k) {
                text(&format!("Service! The mechanics fixed {:.0}% of the damage.", SERVICE_REPAIR * 100.0), px, y, 16.0 * s, shade(MINT, 0.7));
                y += 22.0 * s;
            } else if !c.results[r].done && res.damage + c.damage > 0.005 {
                text(&format!("The crew patched up {:.0}% of the damage.", STAGE_REPAIR * 100.0), px, y, 16.0 * s, shade(MINT, 0.7));
                y += 22.0 * s;
            } else {
                text(cm::damage_note(dmg_now), px, y, 16.0 * s, INK);
                y += 22.0 * s;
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
        let label = if c.results[r].done { "Rally results" } else { "Next stage" };
        let bw = 320.0 * s;
        if button(&mut self.focus, label, sw - m - bw, sh - m - bh, bw, bh, PEACH) || self.focus.back {
            self.champ_after_stage();
        }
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
        let r = c.rally;
        let res = &c.results[r];
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let t = self.screen_t;
        let order = c.rally_order(r);
        let my_place = order.iter().position(|(i, _)| *i == PLAYER).unwrap_or(0) + 1;
        let finished = res.retired[PLAYER].is_none();
        if finished && my_place <= 3 {
            crate::confetti(t);
        }
        let title = if !finished {
            format!("{}: retired", c.rallies[r].name)
        } else if my_place == 1 {
            format!("You won {}!", c.rallies[r].name)
        } else {
            format!("{}: {}", c.rallies[r].name, ordinal(my_place))
        };
        text_outlined(&title, m + 6.0 * s, m + 46.0 * s, 40.0 * s, CREAM);
        let pts = res.points[PLAYER];
        let sub = if res.power_points[PLAYER] > 0 { format!("+{pts} points ({} from the Power Stage)", res.power_points[PLAYER]) } else { format!("+{pts} points") };
        text(&sub, m + 8.0 * s, m + 76.0 * s, 18.0 * s, INK);
        let top = m + 92.0 * s;
        let bh = 52.0 * s;
        let ph = sh - top - bh - 2.0 * m;
        let appear = ease_back((t / 0.4).min(1.0));
        let lw = ((sw - 3.0 * m) * 0.5).max(420.0 * s).min(sw - 2.0 * m);
        let lx = m - (1.0 - appear) * 40.0 * s;
        panel(lx, top, lw, ph);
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
            table_row(lx + 10.0 * s, y, lw - 20.0 * s, rh, &if tot.is_some() { format!("{}", place + 1) } else { "-".into() }, &c.drivers[*i].name, &c.drivers[*i].nation, &right, &p2, *i == PLAYER, tot.is_none());
            y += rh;
        }
        let rx = lx + lw + m;
        let rw = sw - rx - m;
        if rw > 260.0 * s {
            let rx = rx + (1.0 - appear) * 60.0 * s;
            panel(rx, top, rw, ph);
            text("Championship", rx + 22.0 * s, top + 32.0 * s, 18.0 * s, INK_SOFT);
            let before = points_before(&c, r);
            let srh = ((ph - 90.0 * s) / 11.0).min(32.0 * s);
            standings_table(&c, rx + 10.0 * s, top + 42.0 * s, rw - 20.0 * s, srh, 10, Some(&before));
            let left = RALLIES - (r + 1);
            let note = if left == 0 {
                "That was the last rally of the season.".to_string()
            } else if c.standings()[0].0 == PLAYER {
                format!("You lead the championship with {left} to go!")
            } else if c.title_alive() {
                format!("{left} rallies to go: the title is still possible.")
            } else {
                format!("{left} rallies to go: fight for the podium.")
            };
            text(&note, rx + 22.0 * s, top + ph - 20.0 * s, 16.0 * s, INK);
        }
        self.focus.begin(1);
        let bw = 320.0 * s;
        let label = if r + 1 >= RALLIES { "Season finale" } else { "Continue" };
        if button(&mut self.focus, label, sw - m - bw, sh - m - bh, bw, bh, PEACH) || self.focus.back {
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
        standings_table(&c, x + 20.0 * s, y, w - 40.0 * s, rh, 10, None);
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
