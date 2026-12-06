//! World Championship at run time: the saved season, the stage under way and its HUD.
//!
//! The season itself is `rally_core::championship::Championship` (rules, rivals, points). This
//! module keeps it on disk and drives a stage:
//! * `start_stage(reference)` marks the stage as started and saves *before* the car moves
//!   (no restarts: leaving the stage, or the game closing during it, is retiring);
//! * `session_ready` gives the car its damage (less engine torque);
//! * `frame` counts damage (hits, hard landings, resets) and reset penalties, and records the
//!   finish (`Championship::finish_stage`, saved at once);
//! * `hud_chips` draws the damage meter and the next rival time to beat under the timer.
//!
//! Online championship stages (`start_online_stage`) run through the same code: the season
//! is the server's (rally_net `OnlineChamp`), so the finish isn't scored here but reported to
//! the server (`online_report`: penalties and damage, sent with the finish by online.rs).
//!
//! Files (user data dir, `championship/`): `season.json` (the season under way) and
//! `career.json` (the trophy cabinet: every finished season, kept across new championships).
use crate::game::{PlayerSlot, RaceSession, SessionConfig};
use crate::gameplay::GameMode;
use crate::input::Scheme;
use crate::ui::*;
use macroquad::prelude::*;
use rally_core::championship::{impact_damage, landing_damage, power_left, Career, Championship, Tier, DAMAGE_LIMIT, RESET_DAMAGE, RESET_PENALTY};
use rally_core::race::{format_time, RaceEvent};
use rally_core::world::WorldEvent;
use std::cell::RefCell;
use std::path::PathBuf;

/// The stage being driven
struct Active {
    seed: u64,
    name: String,
    /// The car's engine torque undamaged
    base_torque: f32,
    /// Damage when the stage started / taken on it so far
    damage_start: f32,
    damage: f32,
    resets: u32,
    /// Rivals' times on this stage, fastest first
    targets: Vec<(usize, f32)>,
    /// (time, amount) of the last damage toast
    toast: (f64, f32),
    done: bool,
    /// Driver names of the season (HUD)
    names: Vec<String>,
    /// An online championship stage (the server scores it)
    online: bool,
    /// The run counts: false online for a person already out of the rally (driving for fun)
    counts: bool,
}

#[derive(Default)]
struct State {
    loaded: bool,
    champ: Option<Championship>,
    career: Career,
    active: Option<Active>,
    pending: Option<SessionConfig>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn dir() -> Option<PathBuf> {
    crate::gameplay::data_dir().map(|d| d.join("championship"))
}

fn write_atomic(path: &PathBuf, text: &str) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn ensure_loaded(st: &mut State) {
    if st.loaded {
        return;
    }
    st.loaded = true;
    if let Some(d) = dir() {
        st.champ = std::fs::read_to_string(d.join("season.json")).ok().and_then(|t| Championship::from_json(&t));
        st.career = std::fs::read_to_string(d.join("career.json")).map(|t| Career::from_json(&t)).unwrap_or_default();
    }
}

fn save(st: &State) {
    let Some(d) = dir() else { return };
    match &st.champ {
        Some(c) => write_atomic(&d.join("season.json"), &c.to_json()),
        None => {
            let _ = std::fs::remove_file(d.join("season.json"));
        }
    }
    write_atomic(&d.join("career.json"), &st.career.to_json());
}

/// Read the season (a copy)
pub fn season() -> Option<Championship> {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        ensure_loaded(&mut st);
        st.champ.clone()
    })
}

/// Change the season and save it
pub fn update<R>(f: impl FnOnce(&mut Championship) -> R) -> Option<R> {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        ensure_loaded(&mut st);
        let r = st.champ.as_mut().map(f);
        save(&st);
        r
    })
}

pub fn career() -> Career {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        ensure_loaded(&mut st);
        st.career.clone()
    })
}

/// A season still being driven (starting a new one would end it)
pub fn has_unfinished() -> bool {
    season().is_some_and(|c| !c.season_over())
}

/// The best tier you may start a new championship in (the highest you've raced in, or earned)
pub fn best_tier() -> Tier {
    let c = career();
    let mut best = Tier::Junior;
    for s in &c.seasons {
        best = best.max(s.tier).max(s.tier.next(s.place));
    }
    if let Some(ch) = season() {
        best = best.max(ch.tier);
    }
    best
}

/// Start a new championship (ends the one under way)
pub fn new_championship(tier: Tier, car: u8, paint: u8, assists: u8) {
    let seed = (get_time() * 1e6) as u64 ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7);
    let season = career().seasons.iter().map(|s| s.season).max().unwrap_or(0) + 1;
    let c = Championship::new(seed % 1_000_000_007, season, tier, car, paint, assists);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        ensure_loaded(&mut st);
        st.champ = Some(c);
        st.active = None;
        save(&st);
    });
}

/// Test hook (COZY_CHAMP_SIM=<n>, or r<k>: until k rallies are done): start a season if there is none (COZY_CHAMP_TIER=0..2) and
/// settle the next `n` stages with made-up times, so every screen can be shown without driving.
pub fn test_simulate(n: usize, rallies: Option<usize>) {
    if season().is_none() {
        let tier = Tier::ALL[std::env::var("COZY_CHAMP_TIER").ok().and_then(|v| v.parse().ok()).unwrap_or(0usize).min(2)];
        new_championship(tier, 2, 0, 1);
    }
    update(|c| {
        for i in 0..n {
            if c.season_over() || rallies.is_some_and(|k| c.results.iter().filter(|r| r.done).count() >= k) {
                break;
            }
            if c.rally_done() {
                c.next_rally();
            }
            let Some(def) = c.current_stage() else { break };
            let reference = def.distance_km() * 42.0;
            c.begin_stage(reference);
            let h = (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
            let x = (h % 1000) as f32 / 1000.0;
            let pen = if i % 5 == 3 { RESET_PENALTY } else { 0.0 };
            // COZY_CHAMP_SIM_FAST=1: you fly (wins, to see the winner's screens)
            let pace = if std::env::var("COZY_CHAMP_SIM_FAST").is_ok() { 0.8 } else { 1.0 + x * 0.09 };
            c.finish_stage(Some(reference * pace + pen), pen, 0.05 + x * 0.14);
        }
    });
    STATE.with(|s| save(&s.borrow()));
}

/// The season is over: put it in the cabinet (once)
pub fn record_season() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        ensure_loaded(&mut st);
        let Some(c) = st.champ.as_ref().filter(|c| c.season_over()) else { return };
        let rec = c.record();
        if !st.career.seasons.iter().any(|s| s.season == rec.season) {
            st.career.seasons.push(rec);
            save(&st);
        }
    });
}

/// Set up the next stage. `reference`: the reference run of your car on it. Saves the stage
/// as started (no restarts) and queues the session for main.rs.
pub fn start_stage(reference: f32, assist_level: f32) -> Option<SessionConfig> {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        ensure_loaded(&mut st);
        let c = st.champ.as_mut()?;
        let def = c.current_stage()?.clone();
        c.begin_stage(reference);
        let targets = c.stage_targets(reference);
        let damage_start = c.damage;
        let cfg = SessionConfig {
            track: def.params.clone(),
            laps: 1,
            players: vec![PlayerSlot { car: c.car as usize, paint: c.paint as usize, scheme: Scheme::Both, name: "Player 1".into() }],
            ai_count: 0,
            ai_skill: 0.7,
            assist_level,
            mode: GameMode::Championship,
            online: None,
        };
        let names = c.drivers.iter().map(|d| d.name.clone()).collect();
        save(&st);
        st.active = Some(Active { seed: def.params.seed, name: def.name.clone(), base_torque: 0.0, damage_start, damage: 0.0, resets: 0, targets, toast: (0.0, 0.0), done: false, names, online: false, counts: true });
        st.pending = Some(cfg.clone());
        Some(cfg)
    })
}

/// An online championship stage is about to load (online.rs `take_config`): `seat` is my
/// season driver index (None = a guest driving along). The car starts with my damage, the HUD
/// races the rivals' times for the server's course car time.
pub fn start_online_stage(ch: &rally_net::OnlineChamp, link: &rally_net::ChampLink, seat: Option<usize>) {
    let season = &ch.season;
    let (r, k) = (link.rally as usize, link.stage as usize);
    let Some(def) = season.rallies.get(r).and_then(|ra| ra.stages.get(k)) else { return };
    let counts = seat.is_some_and(|h| season.results.get(r).is_some_and(|res| res.retired.get(h).is_some_and(|x| x.is_none())));
    let damage_start = match seat {
        Some(h) if counts => season.damage_of(h),
        _ => 0.0,
    };
    let targets = season.stage_targets_at(r, k, link.reference);
    let names = season.drivers.iter().map(|d| d.name.clone()).collect();
    STATE.with(|s| {
        s.borrow_mut().active = Some(Active { seed: def.params.seed, name: def.name.clone(), base_torque: 0.0, damage_start, damage: 0.0, resets: 0, targets, toast: (0.0, 0.0), done: false, names, online: true, counts });
    });
}

/// Online championship stage: (penalty seconds, damage taken) to send with my finish; None
/// when this race isn't one (or my run doesn't count)
pub fn online_report() -> Option<(f32, f32)> {
    STATE.with(|s| s.borrow().active.as_ref().filter(|a| a.online && a.counts).map(|a| (a.resets as f32 * RESET_PENALTY, a.damage)))
}

/// Forget an online stage (back in the lobby)
pub fn clear_online() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.active.as_ref().is_some_and(|a| a.online) {
            st.active = None;
        }
    });
}

/// A stage config queued by `start_stage` (main.rs builds it instead of the setup screen's)
pub fn take_pending_config() -> Option<SessionConfig> {
    STATE.with(|s| s.borrow_mut().pending.take())
}

/// A (local) championship stage is being driven
pub fn running() -> bool {
    STATE.with(|s| s.borrow().active.as_ref().is_some_and(|a| !a.done && !a.online))
}

/// The (local) stage just finished (its result is in the season)
pub fn finished() -> bool {
    STATE.with(|s| s.borrow().active.as_ref().is_some_and(|a| a.done && !a.online))
}

/// Forget the stage (back in the menus)
pub fn clear_active() {
    STATE.with(|s| s.borrow_mut().active = None);
}

/// Name of the stage being driven (for titles), if `seed` is it
pub fn stage_name(seed: u64) -> Option<String> {
    STATE.with(|s| s.borrow().active.as_ref().filter(|a| a.seed == seed).map(|a| a.name.clone()))
}

/// The session is built: the car starts with the damage it carries
pub fn session_ready(sess: &mut RaceSession) {
    if sess.config.mode != GameMode::Championship || sess.players.is_empty() {
        return;
    }
    let car = sess.players[0].car;
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let Some(a) = st.active.as_mut() else { return };
        a.base_torque = sess.world.cars[car].spec.peak_torque;
        sess.world.cars[car].spec.peak_torque = a.base_torque * power_left(a.damage_start);
    });
}

/// Leave the stage under way: retired from the rally (saved)
pub fn retire() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        ensure_loaded(&mut st);
        if let Some(c) = st.champ.as_mut() {
            c.retire();
        }
        if let Some(a) = st.active.as_mut() {
            a.done = true;
        }
        save(&st);
    });
}

/// Per frame in a championship stage: damage, penalties, the finish
pub fn frame(sess: &mut RaceSession) {
    if sess.config.mode != GameMode::Championship || sess.players.is_empty() {
        return;
    }
    let car = sess.players[0].car;
    let mut finish = None;
    let mut hit = 0.0;
    let mut resets = 0;
    for e in &sess.frame_events {
        match *e {
            WorldEvent::Collision { car: c, other: None, strength, .. } if c == car => hit += impact_damage(strength),
            WorldEvent::Landing { car: c, strength } if c == car => hit += landing_damage(strength),
            WorldEvent::Race(RaceEvent::Reset { car: c }) if c == car && sess.world.race.is_racing() => {
                resets += 1;
                hit += RESET_DAMAGE;
            }
            WorldEvent::Race(RaceEvent::Finish { car: c, time, .. }) if c == car => finish = Some(time),
            _ => {}
        }
    }
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let Some(a) = st.active.as_mut().filter(|a| !a.done && a.counts) else { return };
        if hit > 0.0 || resets > 0 {
            a.damage = (a.damage + hit).min(DAMAGE_LIMIT);
            a.resets += resets;
            if hit >= 0.02 {
                let (t, amt) = a.toast;
                let stack = get_time() - t < 1.5;
                a.toast = (get_time(), if stack { amt + hit } else { hit });
                crate::audio::split_chime(false);
            }
            let total = (a.damage_start + a.damage).min(DAMAGE_LIMIT);
            if a.base_torque > 0.0 {
                sess.world.cars[car].spec.peak_torque = a.base_torque * power_left(total);
            }
        }
        if let Some(time) = finish {
            a.done = true;
            if a.online {
                // the server scores it (online.rs sends `online_report` with the finish)
                return;
            }
            let pen = a.resets as f32 * RESET_PENALTY;
            let dmg = a.damage;
            if let Some(c) = st.champ.as_mut() {
                c.finish_stage(Some(time + pen), pen, dmg);
            }
            save(&st);
        }
    });
}

/// Stage HUD (hud.rs, in the column under the timer card): the next rival time to beat, your
/// penalties and the damage meter. Advances `y`.
pub fn hud_chips(sess: &RaceSession, x: f32, y: &mut f32, w: f32, k: f32) {
    if sess.config.mode != GameMode::Championship || sess.players.is_empty() {
        return;
    }
    let car = sess.players[0].car;
    let r = &sess.world.race.racers[car];
    let clock = r.finish_time.unwrap_or(sess.world.race.clock);
    STATE.with(|s| {
        let st = s.borrow();
        let Some(a) = st.active.as_ref() else { return };
        let names = &a.names;
        let pen = a.resets as f32 * RESET_PENALTY;
        let hh = 32.0 * k;
        if !a.counts {
            // online, already out of this rally: the run is just for fun
            rounded_rect(x, *y, w, hh, hh * 0.5, with_alpha(mix(CREAM, LAVENDER, 0.5), 0.95));
            text("Out of the rally: for fun", x + 14.0 * k, mid_baseline(*y + hh * 0.5, 15.0 * k), 15.0 * k, INK);
            *y += hh + 8.0 * k;
            return;
        }
        // the next rival you can still beat (fastest first)
        let now = clock + pen;
        let beaten = a.targets.iter().filter(|(_, t)| *t < now).count();
        if let Some(&(i, t)) = a.targets.iter().find(|(_, t)| *t >= now) {
            let place = beaten + 1;
            let col = match place {
                1 => BUTTER,
                2..=3 => SKY,
                _ => CREAM_DEEP,
            };
            rounded_rect(x, *y + 2.0 * k, w, hh, hh * 0.5, Color::new(0.2, 0.12, 0.25, 0.14));
            rounded_rect(x, *y, w, hh, hh * 0.5, with_alpha(mix(CREAM, col, 0.45), 0.95));
            let who = names.get(i).map(|n| n.split(' ').next_back().unwrap_or(n).to_string()).unwrap_or_default();
            text(&format!("P{place} {who}"), x + 14.0 * k, mid_baseline(*y + hh * 0.5, 16.0 * k), 16.0 * k, INK);
            text_right(&format_time(t), x + w - 14.0 * k, mid_baseline(*y + hh * 0.5, 16.0 * k), 16.0 * k, INK);
            *y += hh + 8.0 * k;
        }
        if a.resets > 0 {
            rounded_rect(x, *y, w, hh, hh * 0.5, with_alpha(mix(CREAM, PEACH, 0.5), 0.95));
            text(&format!("Penalty +{:.0}s", pen), x + 14.0 * k, mid_baseline(*y + hh * 0.5, 16.0 * k), 16.0 * k, INK);
            *y += hh + 8.0 * k;
        }
        // damage meter
        let total = (a.damage_start + a.damage).min(DAMAGE_LIMIT);
        if total > 0.005 {
            rounded_rect(x, *y + 2.0 * k, w, hh, hh * 0.5, Color::new(0.2, 0.12, 0.25, 0.14));
            rounded_rect(x, *y, w, hh, hh * 0.5, with_alpha(CREAM, 0.95));
            text("Damage", x + 14.0 * k, mid_baseline(*y + hh * 0.5, 15.0 * k), 15.0 * k, INK_SOFT);
            let bx = x + 84.0 * k;
            let bw = w - 84.0 * k - 52.0 * k;
            let bh = 10.0 * k;
            let by = *y + hh * 0.5 - bh * 0.5;
            rounded_rect(bx, by, bw, bh, bh * 0.5, with_alpha(INK, 0.12));
            let col = damage_color(total);
            rounded_rect(bx, by, (bw * total).max(bh), bh, bh * 0.5, col);
            text_right(&format!("{:.0}%", total * 100.0), x + w - 14.0 * k, mid_baseline(*y + hh * 0.5, 16.0 * k), 16.0 * k, INK);
            *y += hh + 8.0 * k;
        }
        // a fresh hit: a short toast in the middle of the screen
        let (t, amt) = a.toast;
        let age = (get_time() - t) as f32;
        if t > 0.0 && age < 1.6 {
            let al = (1.0 - (age - 1.1) / 0.5).clamp(0.0, 1.0);
            let msg = if total >= DAMAGE_LIMIT { "Car badly damaged!".to_string() } else { format!("Damage +{:.0}%", amt * 100.0) };
            text_outlined_centered(&msg, screen_width() * 0.5, screen_height() * 0.36, 30.0 * k, with_alpha(if total > 0.6 { BERRY } else { PEACH }, al));
        }
    });
}

/// Meter colour: mint when fine, butter, then berry near the limit
pub fn damage_color(d: f32) -> Color {
    if d < 0.35 {
        MINT
    } else if d < 0.7 {
        BUTTER
    } else {
        BERRY
    }
}

/// A short verdict on the car for the menus
pub fn damage_note(d: f32) -> &'static str {
    match d {
        d if d < 0.05 => "The car is like new.",
        d if d < 0.35 => "A few scratches and dents.",
        d if d < 0.7 => "Battered: the engine is down on power.",
        d if d < DAMAGE_LIMIT => "Hanging together: one more big hit and you're out.",
        _ => "Wrecked: it can't start another stage.",
    }
}
