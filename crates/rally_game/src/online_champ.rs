//! Online championship screens: the Online screen while the server runs a championship
//! (rally_net `OnlineChamp`, protocol in rally_net/src/protocol.rs).
//!
//! * the hub: calendar, the next stage and the course car, your car, the people (seats) and
//!   the standings; the leader starts each stage, the others say they're ready;
//! * after a stage (the server's `serial` moved on): the stage result, then the rally result
//!   when it closed a rally, then the season finale. They reuse the World Championship's
//!   views (`championship_screens`), drawn for your seat (guests see the hub only).
//!
//! The season itself never runs here: the server scores every stage and sends it back.
use crate::campaign_screens::chip;
use crate::championship_mode as cm;
use crate::championship_screens::{biome_tint, damage_bar, dot_of, gap, plural, rows_with_me, stage_chips, standings_table, surname, table_row};
use crate::models::PAINTS;
use crate::ui::*;
use crate::{App, Screen, ASSISTS};
use macroquad::prelude::*;
use rally_core::championship::{ordinal, Championship, Tier, SERVICE_REPAIR, STAGE_REPAIR};
use rally_core::race::format_time;
use rally_core::vehicle::car_specs;
use rally_net::{ClientMsg, OnlineChamp, Status};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OcView {
    #[default]
    Hub,
    StageResult,
    RallyResult,
    SeasonEnd,
}

#[derive(Default)]
pub struct OcState {
    pub view: OcView,
    /// The stage the result views show (rally, stage)
    shown: (usize, usize),
    /// Leader: asked to confirm ending the championship
    confirm_end: bool,
    /// Test hook (COZY_ONLINE_AUTO): the stage last started automatically
    auto_started: Option<(u64, u32)>,
}

/// "No driver" for the shared views: a guest sees the tables without a highlighted row
const NOBODY: usize = usize::MAX;

/// The setup screen's right panel for an online championship: how it works
pub fn setup_panel(x: f32, y: f32, w: f32, h: f32, rallies: usize, tier: usize) {
    let s = scale();
    panel(x, y, w, h);
    let px = x + 24.0 * s;
    let tw = w - 48.0 * s;
    text("Online championship", px, y + 36.0 * s, 22.0 * s, INK);
    let stages = 2 + 3 * rallies.saturating_sub(1);
    let tier = Tier::ALL[tier.min(2)];
    let mut yy = y + 64.0 * s;
    let lines = [
        format!("A short season to race together: {rallies} rallies, {stages} stages."),
        "Up to 4 of you get a seat. Invented rivals fill the field to 10, like the World Championship.".to_string(),
        "Rally points 25-18-15-12-10-8-6-4-2-1, plus 5-4-3-2-1 on each Power Stage.".to_string(),
        "The server's course car drives each stage first: its time sets the rivals' pace.".to_string(),
        "Damage carries on through a rally (service helps). No restarts: a DNF or a wrecked car retires you from that rally.".to_string(),
        "Dropped out? Rejoin with the same name to take your seat back. Late arrivals drive along as guests.".to_string(),
    ];
    for l in &lines {
        let wrapped = wrap_lines(l, 17.0 * s, tw - 22.0 * s);
        for (i, part) in wrapped.iter().enumerate() {
            if yy > y + h - 70.0 * s {
                break;
            }
            if i == 0 {
                circle(px + 6.0 * s, yy - 6.0 * s, 4.0 * s, PEACH);
            }
            text(part, px + 22.0 * s, yy, 17.0 * s, INK);
            yy += 23.0 * s;
        }
        yy += 9.0 * s;
    }
    let tl = format!("{} tier: {}", tier.name(), tier.blurb());
    let mut ty = y + h - 48.0 * s;
    for part in wrap_lines(&tl, 16.0 * s, tw).iter().take(2).rev() {
        text(part, px, ty, 16.0 * s, INK_SOFT);
        ty -= 21.0 * s;
    }
}

fn paint_color(p: u8) -> Color {
    rgb3(PAINTS[p as usize % PAINTS.len()])
}

impl App {
    /// Switch the online championship view (restarts its animations)
    fn oc_view(&mut self, v: OcView) {
        self.oc.view = v;
        self.oc.confirm_end = false;
        self.screen_t = 0.0;
        self.focus = Focus::default();
    }

    /// The Online screen while the server runs a championship
    pub(crate) fn online_champ_screen(&mut self) {
        let Some(ch) = self.online.champ().cloned() else { return };
        let (my_id, leader) = match self.online.client.as_ref() {
            Some(c) if c.status == Status::Connected => (c.my_id, c.is_leader()),
            _ => return,
        };
        let me = ch.seat_of(my_id);
        // fresh results: the stage just scored (once per stage; nothing old on first sight)
        let key = (ch.season.seed, ch.serial);
        match self.online.champ_seen {
            Some((seed, seen)) if seed == key.0 && seen < key.1 => {
                self.online.champ_seen = Some(key);
                if let Some((r, k)) = ch.last {
                    self.oc.shown = (r as usize, k as usize);
                    self.oc_view(OcView::StageResult);
                    let first = me.is_some_and(|m| ch.season.stage_order(r as usize, k as usize).first().is_some_and(|(i, _)| *i == m));
                    crate::audio::medal_jingle(if first { rally_core::campaign::Medal::Gold } else { rally_core::campaign::Medal::Bronze });
                }
            }
            Some((seed, _)) if seed == key.0 => {}
            _ => {
                self.online.champ_seen = Some(key);
                self.oc_view(OcView::Hub);
            }
        }
        screen_wash(Color::new(1.0, 0.96, 0.9, 0.35), Color::new(1.0, 0.94, 0.88, 0.5));
        let auto = self.hooks.online_auto && self.screen_t > 3.0;
        let c = &ch.season;
        match self.oc.view {
            OcView::StageResult => {
                let (r, k) = self.oc.shown;
                if r >= c.results.len() || k >= c.results[r].stages.len() {
                    self.oc_view(OcView::Hub);
                    return;
                }
                let rally_over = c.results[r].done;
                let next = match me {
                    Some(_) if rally_over => OcView::RallyResult,
                    _ if c.season_over() => OcView::SeasonEnd,
                    _ => OcView::Hub,
                };
                let label = match next {
                    OcView::RallyResult => "Rally results",
                    OcView::SeasonEnd => "Final standings",
                    _ => "Back to the championship",
                };
                let damage_now = me.filter(|_| c.rally == r).map(|m| c.damage_of(m));
                if self.stage_result_view(c, r, k, me.unwrap_or(NOBODY), damage_now, label) || auto {
                    self.oc_view(next);
                }
            }
            OcView::RallyResult => {
                let r = self.oc.shown.0;
                let Some(m) = me.filter(|_| c.results.get(r).is_some_and(|x| x.done)) else {
                    self.oc_view(OcView::Hub);
                    return;
                };
                let label = if c.season_over() { "Final standings" } else { "Continue" };
                if self.rally_result_view(c, r, m, label) || self.hooks.online_auto && self.screen_t > 8.0 {
                    self.oc_view(if c.season_over() { OcView::SeasonEnd } else { OcView::Hub });
                }
            }
            OcView::SeasonEnd => {
                if self.oc_season_end(&ch, me) || auto {
                    self.oc_view(OcView::Hub);
                }
            }
            OcView::Hub => self.oc_hub(&ch, me, leader),
        }
    }

    // ------------------------------------------------------------ hub

    fn oc_hub(&mut self, ch: &OnlineChamp, me: Option<usize>, leader: bool) {
        let c = &ch.season;
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let t = self.screen_t;
        let Some(client) = self.online.client.as_ref() else { return };
        let race_running = client.race_running;
        let players = client.players.clone();
        let my_id = client.my_id;
        let lead_id = client.leader;
        let server = client.server_name.clone();
        let my_ready = client.me().is_some_and(|p| p.ready);
        let car_name = car_specs().get(c.car as usize).map_or("?", |x| x.name);
        text_outlined("Online Championship", m + 6.0 * s, m + 46.0 * s, 44.0 * s, CREAM);
        let assists = ch.assists.and_then(|a| ASSISTS.get(a as usize)).map_or("own assists".to_string(), |a| format!("{} assists", a.0));
        let sub = format!("{server}  -  {} tier  -  everyone in the {car_name}  -  {assists}  -  {}", c.tier.name(), if ch.contact { "contact" } else { "ghost cars" });
        let fs = (18.0 * s).min((sw - 2.0 * m - 16.0 * s) / text_size(&sub, 18.0 * s).x.max(1.0) * 18.0 * s);
        text(&sub, m + 8.0 * s, m + 76.0 * s, fs, INK);
        let top = m + 92.0 * s;
        let bh = 52.0 * s;
        let ph = sh - top - bh - 2.0 * m;
        let appear = ease_back((t / 0.4).min(1.0));

        // ---- left: calendar, the next stage, your car
        let lw = ((sw - 3.0 * m) * 0.5).max(420.0 * s).min(sw - 2.0 * m);
        let lx = m - (1.0 - appear) * 40.0 * s;
        panel(lx, top, lw, ph);
        let px = lx + 22.0 * s;
        let iw = lw - 44.0 * s;
        text("Calendar", px, top + 32.0 * s, 18.0 * s, INK_SOFT);
        let done = c.results.iter().filter(|r| r.done).count();
        text_right(&format!("{done} of {} rallies", c.rallies.len()), px + iw, top + 32.0 * s, 16.0 * s, INK_SOFT);
        let crh = 32.0 * s;
        let mut y = top + 42.0 * s;
        for (r, rally) in c.rallies.iter().enumerate() {
            let res = &c.results[r];
            let current = r == c.rally && !c.season_over();
            if current {
                rounded_rect(px - 10.0 * s, y + 2.0 * s, iw + 20.0 * s, crh - 4.0 * s, (crh - 4.0 * s) * 0.5, with_alpha(BUTTER, 0.7));
            }
            circle(px + 12.0 * s, y + crh * 0.5, 9.0 * s, biome_tint(rally.biome));
            text_mid(&format!("{}", r + 1), px + 12.0 * s, y + crh * 0.5, 13.0 * s, INK);
            let size = 17.0 * s;
            text(&rally.name, px + 32.0 * s, mid_baseline(y + crh * 0.5, size), size, if res.done || current { INK } else { INK_SOFT });
            let (info, col) = if res.done {
                let winner = c.rally_order(r).first().map(|(i, _)| *i);
                match me {
                    Some(h) if res.retired[h].is_some() => ("You retired".to_string(), BERRY),
                    Some(h) => {
                        let p = c.rally_order(r).iter().position(|(i, _)| *i == h).unwrap_or(0) + 1;
                        (format!("You {}  -  {}", ordinal(p), plural(res.points[h], "pt", "pts")), INK_SOFT)
                    }
                    None => (format!("won by {}", winner.map_or("?", |w| surname(&c.drivers[w].name))), INK_SOFT),
                }
            } else if current {
                (format!("Stage {} of {}", c.stage + 1, rally.stages.len()), INK)
            } else {
                (format!("{} stages  -  {:.0} km", rally.stages.len(), rally.km()), INK_SOFT)
            };
            text_right(&info, px + iw, mid_baseline(y + crh * 0.5, 15.0 * s), 15.0 * s, col);
            y += crh;
        }
        y += 12.0 * s;
        draw_line(px, y, px + iw, y, 1.5 * s, with_alpha(INK, 0.12));
        y += 30.0 * s;
        if let (Some(def), Some(rally)) = (c.current_stage().cloned(), c.current_rally()) {
            let what = if c.is_power_stage() { "Power Stage" } else { "Next stage" };
            text(&format!("{what}  -  {}  -  Stage {} of {}", rally.name, c.stage + 1, rally.stages.len()), px, y, 16.0 * s, INK_SOFT);
            y += 34.0 * s;
            let nfs = (30.0 * s).min(iw / text_size(&def.name, 30.0 * s).x.max(1.0) * 30.0 * s);
            text(&def.name, px, y, nfs, INK);
            y += 28.0 * s;
            stage_chips(c, &def, px, y);
            y += 34.0 * s;
            let (wx, hint) = crate::campaign_data::forecast(&def);
            chip(px, y, &format!("Forecast: {hint}"), 16.0 * s, with_alpha(SKY, 0.45), Some(wx));
            y += 34.0 * s;
            // the course car sets the rivals' pace before the stage can start
            match ch.next_reference {
                Some(rt) => text(&format!("Course car back in {}: the rivals' times are set.", format_time(rt)), px, y, 16.0 * s, shade(MINT, 0.7)),
                None => {
                    let a = get_time() as f32 * 5.0;
                    arc(px + 8.0 * s, y - 5.0 * s, 6.0 * s, 9.0 * s, a, a + 4.0, with_alpha(INK, 0.5));
                    text("The course car is driving the stage...", px + 24.0 * s, y, 16.0 * s, INK_SOFT);
                }
            }
            y += 30.0 * s;
            // your car
            match me {
                Some(h) if c.retired_now(h) => {
                    let why = c.results[c.rally].retired[h].clone().unwrap_or_default();
                    for l in wrap_lines(&format!("Out of {}: {why}. Drive the stages for fun; you're back for the next rally.", rally.name), 16.0 * s, iw).iter().take(3) {
                        text(l, px, y, 16.0 * s, BERRY);
                        y += 21.0 * s;
                    }
                }
                Some(h) => {
                    let d = c.damage_of(h);
                    text("Your car", px, y, 16.0 * s, INK_SOFT);
                    text_right(&format!("damage {:.0}%", d * 100.0), px + iw, y, 16.0 * s, INK);
                    damage_bar(px, y + 10.0 * s, iw, d);
                    y += 46.0 * s;
                    let note = if c.service_due(c.rally, c.stage) {
                        format!("Service after this stage: {:.0}% of the damage fixed.", SERVICE_REPAIR * 100.0)
                    } else if d > 0.6 && c.stage < rally.power_stage() {
                        "Finish a stage at 100% and you can't start the next one.".to_string()
                    } else if c.stage < rally.power_stage() {
                        format!("{}  After it the crew patches up {:.0}%.", cm::damage_note(d), STAGE_REPAIR * 100.0)
                    } else {
                        cm::damage_note(d).to_string()
                    };
                    for l in wrap_lines(&note, 15.0 * s, iw).iter().take(2) {
                        text(l, px, y, 15.0 * s, INK_SOFT);
                        y += 20.0 * s;
                    }
                }
                None => {
                    for l in wrap_lines("You joined after the start: you drive the stages as a guest (not scored). Rejoin with your seat's name to take it back.", 16.0 * s, iw).iter().take(3) {
                        text(l, px, y, 16.0 * s, INK_SOFT);
                        y += 21.0 * s;
                    }
                }
            }
        } else {
            // the season is over
            let st = c.standings();
            let champion = st.first().map(|(i, _)| *i).unwrap_or(0);
            let msg = if Some(champion) == me { "You are the champion!".to_string() } else { format!("{} is the champion!", c.drivers[champion].name) };
            crate::crown(px + 16.0 * s, y - 6.0 * s, 14.0 * s);
            text(&msg, px + 40.0 * s, y, 26.0 * s, INK);
            y += 34.0 * s;
            if let Some(h) = me {
                text(&format!("You finished {} with {}.", ordinal(c.place_of(h)), plural(c.points()[h], "point", "points")), px, y, 17.0 * s, INK);
                y += 26.0 * s;
            }
            let close = if leader { "Close the championship to go back to single races." } else { "The leader can close it to go back to single races." };
            text(close, px, y, 16.0 * s, INK_SOFT);
        }
        let _ = y;

        // ---- right: the people, the standings
        let rx0 = lx + lw + m;
        let rw = sw - rx0 - m;
        if rw > 260.0 * s {
            let rx = rx0 + (1.0 - appear) * 60.0 * s;
            panel(rx, top, rw, ph);
            let qx = rx + 22.0 * s;
            let qw = rw - 44.0 * s;
            text("Drivers", qx, top + 32.0 * s, 18.0 * s, INK_SOFT);
            let prh = 30.0 * s;
            let mut y = top + 40.0 * s;
            for (i, seat) in ch.seats.iter().enumerate() {
                let p = seat.player.and_then(|id| players.iter().find(|p| p.id == id));
                let mine = Some(i) == me;
                if mine {
                    rounded_rect(qx - 10.0 * s, y + 1.0 * s, qw + 20.0 * s, prh - 2.0 * s, (prh - 2.0 * s) * 0.5, with_alpha(BUTTER, 0.7));
                }
                circle(qx + 6.0 * s, y + prh * 0.5, 7.0 * s, paint_color(seat.paint));
                let name = if mine { format!("{} (you)", seat.name) } else { seat.name.clone() };
                let name = if seat.player.is_some() && seat.player == Some(lead_id) { format!("{name}  - leader") } else { name };
                text(&name, qx + 22.0 * s, mid_baseline(y + prh * 0.5, 17.0 * s), 17.0 * s, if p.is_some() { INK } else { INK_SOFT });
                let (tag, col) = match p {
                    None => ("away".to_string(), BERRY),
                    Some(p) if p.racing => ("racing".to_string(), INK_SOFT),
                    Some(_) if c.retired_now(i) && !c.season_over() => ("out of this rally".to_string(), INK_SOFT),
                    Some(p) if p.id == lead_id => (String::new(), INK_SOFT),
                    Some(p) if p.ready => ("ready!".to_string(), shade(MINT, 0.75)),
                    Some(_) => ("not ready".to_string(), INK_SOFT),
                };
                text_right(&tag, qx + qw, mid_baseline(y + prh * 0.5, 16.0 * s), 16.0 * s, col);
                y += prh;
            }
            let guests: Vec<&str> = players.iter().filter(|p| ch.seat_of(p.id).is_none()).map(|p| p.name.as_str()).collect();
            if !guests.is_empty() {
                let g = format!("Guests (not scored): {}", guests.join(", "));
                let gfs = (15.0 * s).min(qw / text_size(&g, 15.0 * s).x.max(1.0) * 15.0 * s);
                text(&g, qx, y + 16.0 * s, gfs, INK_SOFT);
                y += 24.0 * s;
            }
            y += 30.0 * s;
            text("Standings", qx, y, 18.0 * s, INK_SOFT);
            // during a rally: everyone's gap in it next to the points
            let rally_live = !c.season_over() && c.stage > 0;
            if rally_live {
                text_right("this rally", qx + qw - 4.0 * s, y, 14.0 * s, INK_SOFT);
            }
            y += 8.0 * s;
            let note_h = 28.0 * s;
            let srh = ((top + ph - y - note_h - 10.0 * s) / 10.0).min(30.0 * s);
            {
                let mut st = c.standings();
                let wins = c.wins();
                let ro = if rally_live { c.rally_order(c.rally) } else { Vec::new() };
                let lead = ro.first().and_then(|(_, t)| *t);
                // level on points: the better placed in this rally first
                if rally_live {
                    let rank = |i: usize| ro.iter().position(|(j, _)| *j == i).unwrap_or(usize::MAX);
                    st.sort_by(|a, b| b.1.cmp(&a.1).then(rank(a.0).cmp(&rank(b.0))));
                }
                let order: Vec<usize> = st.iter().map(|(i, _)| *i).collect();
                let mut yy = y;
                for (place, i) in rows_with_me(&order, me.unwrap_or(NOBODY), 10) {
                    let d = &c.drivers[i];
                    let right2 = if rally_live {
                        match (ro.iter().find(|(j, _)| *j == i).and_then(|(_, t)| *t), lead) {
                            (Some(tm), Some(l)) if tm <= l => "lead".to_string(),
                            (Some(tm), Some(l)) => gap(tm - l),
                            _ => "out".to_string(),
                        }
                    } else if wins[i] > 0 {
                        format!("{}W", wins[i])
                    } else {
                        String::new()
                    };
                    table_row(rx + 10.0 * s, yy, rw - 20.0 * s, srh, &format!("{}", place + 1), &d.name, &d.nation, &plural(st[place].1, "pt", "pts"), &right2, Some(i) == me, false, dot_of(c, i));
                    yy += srh;
                }
            }
            if let Some(h) = me {
                let st = c.standings();
                let mine = c.points()[h];
                let note = if c.season_over() {
                    format!("Final: {}", ordinal(c.place_of(h)))
                } else if st[0].1 == 0 {
                    "Points at the end of each rally: 25 for a win, bonus on the Power Stage".to_string()
                } else if st[0].0 == h {
                    format!("You lead by {}", plural(mine - st.get(1).map_or(0, |x| x.1), "pt", "pts"))
                } else if c.title_alive_for(h) {
                    format!("{} pts behind {}  -  {} still to win", st[0].1 - mine, surname(&c.drivers[st[0].0].name), c.points_left())
                } else {
                    "The title is out of reach: go for the podium".to_string()
                };
                text(&note, qx, top + ph - 16.0 * s, 16.0 * s, INK);
            }
        }

        // ---- buttons
        let by = sh - m - bh;
        let bw_all = sw - 2.0 * m;
        let over = c.season_over();
        let n = if leader { 4 } else { 3 };
        let gap = 12.0 * s;
        let bw = (bw_all - gap * (n as f32 - 1.0)) / n as f32;
        let mut bx = m;
        self.focus.begin(if self.oc.confirm_end { 0 } else { n });
        let leave = button_back(&mut self.focus, "Leave", bx, by, bw, bh, CREAM);
        bx += bw + gap;
        // paint is free (the car is the season's); it also colours you in the tables, where
        // each friend has their own colour (the server keeps seats apart)
        let mut paint = me.and_then(|h| ch.seats.get(h)).map_or(self.setup.paints[0], |seat| seat.paint as usize) % PAINTS.len();
        let d = selector_swatch(&mut self.focus, "Paint", "", Some(paint_color(paint as u8)), bx, by, bw, bh, PEACH);
        if d != 0 {
            let taken = |p: usize| ch.seats.iter().enumerate().any(|(j, seat)| Some(j) != me && seat.paint as usize == p);
            for _ in 0..PAINTS.len() {
                paint = (paint as i32 + d).rem_euclid(PAINTS.len() as i32) as usize;
                if !taken(paint) {
                    break;
                }
            }
        }
        self.setup.paints[0] = paint;
        bx += bw + gap;
        let mut end = false;
        if leader {
            end = button(&mut self.focus, if over { "Close championship" } else { "End championship" }, bx, by, bw, bh, LAVENDER);
            bx += bw + gap;
        }
        let racing_now = race_running && players.iter().any(|p| p.racing);
        let all_ready = players.iter().all(|p| p.ready || p.id == lead_id);
        let mut start = false;
        if over {
            if button(&mut self.focus, "Final standings", bx, by, bw, bh, PEACH) {
                self.oc_view(OcView::SeasonEnd);
                return;
            }
        } else if racing_now {
            button_disabled(&mut self.focus, "Stage running...", bx, by, bw, bh, PEACH);
            text_outlined("A stage is running: you'll drive the next one", m + 8.0 * s, by - 12.0 * s, 16.0 * s, CREAM);
        } else if leader {
            if ch.next_reference.is_none() {
                button_disabled(&mut self.focus, "Course car out...", bx, by, bw, bh, PEACH);
            } else {
                start = button(&mut self.focus, if all_ready { "Start stage!" } else { "Start (not all ready)" }, bx, by, bw, bh, PEACH);
            }
        } else if button(&mut self.focus, if my_ready { "Ready! (undo)" } else { "I'm ready" }, bx, by, bw, bh, MINT) {
            self.online.send(&ClientMsg::SetReady(!my_ready));
        }
        // test hook COZY_ONLINE_AUTO=1 (+ COZY_ONLINE_LEAD=<n>): the leader starts each stage
        // once the course car is back and n players are here; the others are ready
        if self.hooks.online_auto && !racing_now && !over && t > 2.0 {
            let want = std::env::var("COZY_ONLINE_LEAD").ok().and_then(|v| v.parse().ok()).unwrap_or(1usize);
            let key = (c.seed, (c.rally * 100 + c.stage) as u32);
            if leader && ch.next_reference.is_some() && players.len() >= want && players.iter().all(|p| !p.racing) && self.oc.auto_started != Some(key) {
                self.oc.auto_started = Some(key);
                start = true;
            } else if !leader && !my_ready {
                self.online.send(&ClientMsg::SetReady(true));
            }
        }
        if start {
            self.online.send(&ClientMsg::StartRace);
        }
        self.online.sync_car(c.car as usize, paint);
        if end {
            self.oc.confirm_end = true;
            self.focus = Focus::default();
        }
        if self.oc.confirm_end {
            self.oc_confirm_end(over);
            return;
        }
        let _ = my_id;
        if leave || self.focus.back {
            crate::audio::ui_sound(crate::audio::UiSound::Back);
            self.online.disconnect();
            self.oc_view(OcView::Hub);
            self.goto(Screen::Title);
        }
    }

    /// Leader: "End the championship for everyone?"
    fn oc_confirm_end(&mut self, over: bool) {
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        rounded_rect_gradient(0.0, 0.0, sw, sh, 0.0, Color::new(0.24, 0.18, 0.3, 0.35), Color::new(0.24, 0.18, 0.3, 0.5));
        let w = (560.0 * s).min(sw - 40.0 * s);
        let h = 250.0 * s;
        let x = (sw - w) * 0.5;
        let y = (sh - h) * 0.5;
        panel(x, y, w, h);
        text_mid(if over { "Close the championship?" } else { "End the championship?" }, x + w * 0.5, y + 46.0 * s, 28.0 * s, INK);
        let l1 = if over { "Its final standings stay on screen until then." } else { "It ends for everyone, now: the season isn't finished." };
        text_mid(l1, x + w * 0.5, y + 92.0 * s, 18.0 * s, INK);
        text_mid("The lobby goes back to single races.", x + w * 0.5, y + 120.0 * s, 18.0 * s, INK_SOFT);
        let mut f = Focus::default();
        std::mem::swap(&mut f, &mut self.pause_focus);
        f.begin(2);
        let bh = 52.0 * s;
        let bw = (w - 48.0 * s - 12.0 * s) / 2.0;
        let by = y + h - bh - 24.0 * s;
        let keep = button_back(&mut f, "Keep racing", x + 24.0 * s, by, bw, bh, MINT);
        let end = button(&mut f, if over { "Close it" } else { "End it" }, x + 36.0 * s + bw, by, bw, bh, BERRY);
        let back = f.back;
        self.pause_focus = f;
        if keep || back {
            self.oc.confirm_end = false;
            self.pause_focus = Focus::default();
            self.focus = Focus::default();
        } else if end {
            self.online.send(&ClientMsg::EndChamp);
            self.oc.confirm_end = false;
            self.pause_focus = Focus::default();
            self.focus = Focus::default();
        }
    }

    // ------------------------------------------------------------ season end

    /// The final standings; returns true when "Back" is pressed
    fn oc_season_end(&mut self, ch: &OnlineChamp, me: Option<usize>) -> bool {
        let c: &Championship = &ch.season;
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let m = 24.0 * s;
        let t = self.screen_t;
        let st = c.standings();
        let champion = st.first().map(|(i, _)| *i).unwrap_or(0);
        let mine = me.map(|h| c.place_of(h));
        if mine == Some(1) || me.is_none() {
            crate::confetti(t);
        }
        let w = (640.0 * s).min(sw - 2.0 * m);
        let x = (sw - w) * 0.5;
        let k = ease_back((t / 0.5).min(1.0));
        let h = sh - 2.0 * m;
        panel(x, m + (1.0 - k) * 40.0 * s, w, h);
        let cx = x + w * 0.5;
        let mut y = m + 46.0 * s;
        crate::crown(cx, y - 6.0 * s, 26.0 * s);
        y += 30.0 * s;
        let title = if mine == Some(1) { "You are the champion!".to_string() } else { format!("{} is the champion!", c.drivers[champion].name) };
        let tfs = (36.0 * s).min((w - 40.0 * s) / text_size(&title, 36.0 * s).x.max(1.0) * 36.0 * s);
        text_mid(&title, cx, y, tfs, INK);
        y += 34.0 * s;
        let line = match me {
            Some(hm) => {
                let wins = c.wins()[hm];
                let pods = c.podiums()[hm];
                format!("You: {}  -  {}  -  {}  -  {}", ordinal(c.place_of(hm)), plural(c.points()[hm], "point", "points"), plural(wins, "win", "wins"), plural(pods, "podium", "podiums"))
            }
            None => format!("{} rallies  -  {} tier", c.rallies.len(), c.tier.name()),
        };
        text_mid(&line, cx, y, 18.0 * s, INK_SOFT);
        y += 20.0 * s;
        let rh = ((h - (y - m) - 100.0 * s) / 10.5).min(30.0 * s);
        standings_table(c, x + 20.0 * s, y, w - 40.0 * s, rh, 10, None, me.unwrap_or(NOBODY));
        // the friends' head-to-head
        let people: Vec<usize> = st.iter().map(|(i, _)| *i).filter(|i| c.is_human(*i)).collect();
        if people.len() > 1 {
            let names: Vec<String> = people.iter().map(|&i| format!("{} {}", ordinal(c.place_of(i)), ch.seats.get(i).map_or(c.drivers[i].name.as_str(), |s| s.name.as_str()))).collect();
            let l = format!("Among friends: {}", names.join(",  "));
            let lfs = (17.0 * s).min((w - 40.0 * s) / text_size(&l, 17.0 * s).x.max(1.0) * 17.0 * s);
            text_mid(&l, cx, y + rh * 10.0 + 22.0 * s, lfs, INK);
        }
        let bh = 52.0 * s;
        self.focus.begin(1);
        button(&mut self.focus, "Back to the championship", x + 24.0 * s, m + h - bh - 20.0 * s, w - 48.0 * s, bh, PEACH) || self.focus.back
    }
}
