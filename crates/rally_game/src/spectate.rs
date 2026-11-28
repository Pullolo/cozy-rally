//! Online spectating: once you have crossed the line, watch the friends still out on track.
//!
//! Opened from the online results screen ("Watch the race"). Player 1's chase camera follows
//! another car (`RaceSession::set_spectate`; your own car keeps coasting on autopilot), with a
//! live standings list and Previous / Results / Next buttons (Left / Right, pad D-pad or
//! bumpers, taps). When the watched car finishes the camera moves on to someone still racing;
//! once everyone is home it goes back to the results.
use crate::game::RaceSession;
use crate::hud;
use crate::ui::*;
use macroquad::prelude::*;

/// Keep watching a car that just finished this long before moving on (s)
const FINISH_LINGER: f64 = 4.0;
/// Back to the results this long after the last car got home (s)
const ALL_HOME_LINGER: f64 = 3.0;

pub enum Action {
    None,
    /// Back to the results screen
    Results,
}

pub struct Spectate {
    /// Wall-clock time the watched car was first seen finished
    watched_done: Option<f64>,
    /// Wall-clock time nobody was racing any more
    all_home: Option<f64>,
}

/// The other cars, in race order (the local players' own cars left out)
fn others(sess: &RaceSession) -> Vec<usize> {
    let mine: Vec<usize> = sess.players.iter().map(|p| p.car).collect();
    sess.world.race.standings().into_iter().filter(|c| !mine.contains(c)).collect()
}

/// Other cars still out on track, in race order
pub fn still_racing(sess: &RaceSession) -> Vec<usize> {
    others(sess).into_iter().filter(|&c| !sess.world.race.racers[c].finished).collect()
}

impl Spectate {
    /// Start watching: the best-placed car still racing (else the leader). None if there is
    /// nobody else to watch.
    pub fn start(sess: &mut RaceSession, focus: &mut Focus) -> Option<Spectate> {
        let car = still_racing(sess).first().copied().or_else(|| others(sess).first().copied())?;
        sess.cam_override = None;
        sess.set_spectate(Some(car));
        *focus = Focus::default();
        focus.index = 1; // "Results" in the middle (clamped when it is the only button)
        Some(Spectate { watched_done: None, all_home: None })
    }

    pub fn stop(sess: &mut RaceSession) {
        sess.set_spectate(None);
    }

    fn switch(&mut self, sess: &mut RaceSession, dir: i32) {
        let list = others(sess);
        if list.len() < 2 {
            return;
        }
        let cur = sess.spectate.and_then(|c| list.iter().position(|&x| x == c)).unwrap_or(0);
        let next = list[(cur as i32 + dir).rem_euclid(list.len() as i32) as usize];
        sess.set_spectate(Some(next));
        self.watched_done = None;
        crate::audio::ui_sound(crate::audio::UiSound::Move);
    }

    /// Input, auto-follow and the overlay (call after the 3D frame is drawn).
    /// `official`: the server's results are in.
    pub fn frame(&mut self, sess: &mut RaceSession, focus: &mut Focus, official: bool) -> Action {
        let now = get_time();
        // follow someone still racing once the watched car is home
        let racing = still_racing(sess);
        let watched = sess.spectate.unwrap_or(0);
        if sess.world.race.racers.get(watched).is_some_and(|r| r.finished) {
            let since = *self.watched_done.get_or_insert(now);
            if now - since > FINISH_LINGER {
                if let Some(&c) = racing.first() {
                    sess.set_spectate(Some(c));
                    self.watched_done = None;
                }
            }
        } else {
            self.watched_done = None;
        }
        if racing.is_empty() || official {
            if now - *self.all_home.get_or_insert(now) > ALL_HOME_LINGER {
                return Action::Results;
            }
        } else {
            self.all_home = None;
        }

        self.draw_info(sess, racing.is_empty() || official);
        // buttons: Previous / Results / Next (Left / Right switch from anywhere)
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let n = others(sess).len();
        let can_switch = n > 1;
        let bh = 52.0 * s;
        let bw = 170.0 * s;
        let mid_w = 220.0 * s;
        let gap = 14.0 * s;
        let by = sh - bh - 24.0 * s;
        // just one friend to watch: no Previous / Next, only the way back
        let (prev, back, next);
        if can_switch {
            focus.begin(3);
            let x0 = (sw - (bw * 2.0 + mid_w + gap * 2.0)) * 0.5;
            prev = button(focus, "<  Previous", x0, by, bw, bh, SKY);
            back = button_back(focus, "Results", x0 + bw + gap, by, mid_w, bh, BUTTER);
            next = button(focus, "Next  >", x0 + bw + mid_w + 2.0 * gap, by, bw, bh, SKY);
        } else {
            focus.begin(1);
            prev = false;
            next = false;
            back = button_back(focus, "Results", (sw - mid_w) * 0.5, by, mid_w, bh, BUTTER);
        }
        if !crate::platform::MOBILE {
            let hint = if can_switch { "Left / Right: switch driver   -   Esc: results" } else { "Esc: results" };
            text_outlined_centered(hint, sw * 0.5, by - 14.0 * s, 16.0 * s, CREAM);
        }
        if prev || (focus.left && can_switch) {
            self.switch(sess, -1);
        }
        if next || (focus.right && can_switch) {
            self.switch(sess, 1);
        }
        if back || focus.back {
            if focus.back {
                crate::audio::ui_sound(crate::audio::UiSound::Back);
            }
            return Action::Results;
        }
        Action::None
    }

    /// "Watching" card (top centre) and the live standings (top left)
    fn draw_info(&self, sess: &RaceSession, all_home: bool) {
        let s = scale();
        let sw = screen_width();
        let race = &sess.world.race;
        let Some(c) = sess.spectate.filter(|&c| c < race.racers.len()) else { return };
        let r = &race.racers[c];
        // --- watching card
        let status = if r.finished {
            match r.finish_time {
                Some(t) => format!("Finished {}  -  {}", hud::ordinal(r.place), rally_core::race::format_time(t)),
                None => format!("Finished {}", hud::ordinal(r.place)),
            }
        } else if sess.track().is_loop() {
            format!("{}  -  Lap {}/{}", hud::ordinal(r.place), r.lap.min(race.laps), race.laps)
        } else {
            format!("{}  -  {:.0}% of the stage", hud::ordinal(r.place), r.progress * 100.0)
        };
        let car = &sess.world.cars[c];
        let speed = format!("{:.0} km/h", car.vel.length() * 3.6);
        let name = &sess.names[c];
        let w = (text_size(name, 30.0 * s).x.max(text_size(&status, 18.0 * s).x) + 110.0 * s).max(300.0 * s);
        let h = 92.0 * s;
        let x = (sw - w) * 0.5;
        let y = 16.0 * s;
        panel(x, y, w, h);
        text_mid("WATCHING", x + w * 0.5, y + 16.0 * s, 13.0 * s, INK_SOFT);
        let nw = text_size(name, 30.0 * s).x;
        let dot_r = 10.0 * s;
        let nx = x + (w - nw - dot_r * 2.0 - 10.0 * s) * 0.5;
        circle(nx + dot_r, y + 42.0 * s, dot_r + 2.0 * s, CREAM);
        circle(nx + dot_r, y + 42.0 * s, dot_r, hud::car_color(sess, c));
        text(name, nx + dot_r * 2.0 + 10.0 * s, mid_baseline(y + 42.0 * s, 30.0 * s), 30.0 * s, INK);
        text_mid(&format!("{}  -  {}  -  {}", car.spec.name, status, speed), x + w * 0.5, y + 72.0 * s, 16.0 * s, INK_SOFT);
        if all_home {
            pill("Everyone's home!", sw * 0.5, y + h + 26.0 * s, 20.0 * s, with_alpha(MINT, 0.95), INK);
        }
        // --- live standings
        let order = race.standings();
        let lx = 16.0 * s;
        let mut ly = 16.0 * s;
        let row = 30.0 * s;
        let lw = 230.0 * s;
        let mine: Vec<usize> = sess.players.iter().map(|p| p.car).collect();
        for &i in order.iter().take(8) {
            let ri = &race.racers[i];
            let bg = if i == c {
                with_alpha(BUTTER, 0.92)
            } else if mine.contains(&i) {
                with_alpha(mix(CREAM, PEACH, 0.35), 0.88)
            } else {
                with_alpha(CREAM, 0.82)
            };
            rounded_rect(lx, ly, lw, row - 4.0 * s, 10.0 * s, bg);
            let cy = ly + (row - 4.0 * s) * 0.5;
            circle(lx + 14.0 * s, cy, 9.0 * s, hud::car_color(sess, i));
            text_mid(&format!("{}", ri.place), lx + 14.0 * s, cy, 13.0 * s, INK);
            let nm = &sess.names[i];
            let fs = (16.0 * s).min((lw * 0.55) / text_size(nm, 16.0 * s).x.max(1.0) * 16.0 * s);
            text(nm, lx + 32.0 * s, mid_baseline(cy, fs), fs, INK);
            let tag = if ri.finished {
                "home".to_string()
            } else if sess.track().is_loop() {
                format!("lap {}/{}", ri.lap.min(race.laps), race.laps)
            } else {
                format!("{:.0}%", ri.progress * 100.0)
            };
            text_right(&tag, lx + lw - 10.0 * s, mid_baseline(cy, 14.0 * s), 14.0 * s, INK_SOFT);
            ly += row;
        }
    }
}
