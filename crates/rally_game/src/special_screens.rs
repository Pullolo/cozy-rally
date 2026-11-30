//! The Event races screen: today's event (the same for everyone, it changes at 00:00 UTC) in
//! a big card, every event race in a list on the right. Picking one opens the shared stage
//! intro (car, paint, assists, medal targets) as `CampaignKind::Event`.
use crate::campaign_data::*;
use crate::campaign_screens::{chip, draw_medal, km};
use crate::ui::*;
use crate::{audio, App, Screen};
use macroquad::prelude::*;
use rally_core::campaign::Medal;
use rally_core::race::format_time;
use rally_core::special::{self, Dressing, Look, SpecialDef};

thread_local! {
    /// The fireworks message being edited on this screen (loaded on first use) and whether
    /// its text field is active
    static MESSAGE: std::cell::RefCell<Option<(String, Option<u8>)>> = const { std::cell::RefCell::new(None) };
}

/// Longest fireworks message: two lines of 14
pub const MESSAGE_MAX: usize = 28;

/// "5 h 12 min" until the next event of the day
fn countdown(secs: u64) -> String {
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    if h > 0 { format!("{h} h {m:02} min") } else { format!("{m} min") }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Chips describing an event: length, look, weather, car
fn chips_for(d: &SpecialDef) -> Vec<(String, Color, Option<WxKind>)> {
    let mut v = vec![(km(&d.stage), with_alpha(BUTTER, 0.6), None)];
    v.push((
        match (d.stage.params.night, d.look) {
            (true, _) => "Night".to_string(),
            (_, Look::Golden) => "Golden hour".to_string(),
            (_, Look::Sunset) => "Sunset".to_string(),
            (_, Look::Day) => "Daytime".to_string(),
        },
        with_alpha(PEACH, 0.5),
        None,
    ));
    let (wx, hint) = forecast(&d.stage);
    v.push((hint, with_alpha(SKY, 0.45), Some(wx)));
    if d.dressing == Dressing::Wedding {
        v.push(("Wedding car".to_string(), with_alpha(LAVENDER, 0.55), None));
    }
    v
}

impl App {
    pub(crate) fn specials_screen(&mut self) {
        self.menu_backdrop();
        screen_wash(Color::new(1.0, 0.96, 0.9, 0.35), Color::new(1.0, 0.94, 0.88, 0.5));
        let s = scale();
        let sw = screen_width();
        let sh = screen_height();
        let t = self.screen_t;
        let m = 24.0 * s;
        let day = special::today();
        let daily = special::daily(day);
        let events = special::specials();
        let vs = views();
        // header
        text_outlined("Event races", m + 6.0 * s, m + 46.0 * s, 46.0 * s, CREAM);
        text("A new event every day, the same one for everyone, wherever they are.", m + 8.0 * s, m + 76.0 * s, 18.0 * s, INK);
        let next = format!("Next event in {}", countdown(special::secs_to_next_day(now_unix())));
        let nw = text_size(&next, 18.0 * s).x + 36.0 * s;
        rounded_rect(sw - m - nw, m + 12.0 * s, nw, 42.0 * s, 21.0 * s, with_alpha(CREAM, 0.95));
        text_mid(&next, sw - m - nw * 0.5, m + 33.0 * s, 18.0 * s, INK_SOFT);

        self.focus.begin(1 + events.len() + 2 + 1);
        let top = m + 104.0 * s;
        let back_h = 50.0 * s;
        // the event list on the right keeps at least ~300 px
        let lw = (sw * 0.5).clamp(380.0 * s, 640.0 * s).min(sw - 3.0 * m - 300.0 * s);
        let lh = sh - top - back_h - 2.0 * m;
        let mut pick: Option<(usize, usize)> = None;

        // ---- event of the day (left)
        {
            let k = ease_back((t / 0.35).clamp(0.0, 1.0));
            let x = m - (1.0 - k) * 40.0 * s;
            let y = top;
            let (hl, act) = focus_item(&mut self.focus, x, y, lw, lh);
            if act {
                pick = Some((0, 0));
            }
            soft_shadow(x, y, lw, lh, 22.0 * s, 0.8);
            rounded_rect_gradient(x, y, lw, lh, 22.0 * s, Color::new(1.0, 0.99, 0.96, 0.98), with_alpha(CREAM, 0.98));
            let band = 54.0 * s;
            rounded_rect_gradient(x, y, lw, band + 22.0 * s, 22.0 * s, mix(PEACH, BERRY, 0.25), mix(PEACH, BUTTER, 0.35));
            draw_rectangle(x, y + band, lw, 22.0 * s, Color::new(1.0, 0.99, 0.96, 0.98));
            if hl > 0.01 {
                rounded_rect_outline(x - 3.0 * s, y - 3.0 * s, lw + 6.0 * s, lh + 6.0 * s, 25.0 * s, 3.0 * s, Color::new(1.0, 1.0, 1.0, hl));
            }
            let px = x + 26.0 * s;
            text("EVENT OF THE DAY", px, mid_baseline(y + band * 0.5 + 2.0 * s, 20.0 * s), 20.0 * s, CREAM);
            text_right(&format!("Day {}", day + 1), x + lw - 26.0 * s, mid_baseline(y + band * 0.5 + 2.0 * s, 18.0 * s), 18.0 * s, CREAM);
            let mut cy = y + band + 46.0 * s;
            text(daily.name(), px, cy, 38.0 * s, INK);
            cy += 30.0 * s;
            let max_lines = ((lh - 330.0 * s) / (24.0 * s)).clamp(2.0, 7.0) as usize;
            for line in wrap_lines(&daily.story, 18.0 * s, lw - 52.0 * s).iter().take(max_lines) {
                text(line, px, cy, 18.0 * s, INK_SOFT);
                cy += 24.0 * s;
            }
            cy += 18.0 * s;
            let mut cx = px;
            for (label, col, icon) in chips_for(&daily) {
                let w = text_size(&label, 16.0 * s).x + if icon.is_some() { 21.0 * s } else { 0.0 } + 22.0 * s;
                if cx + w > x + lw - 26.0 * s {
                    cx = px;
                    cy += 34.0 * s;
                }
                cx += chip(cx, cy, &label, 16.0 * s, col, icon) + 8.0 * s;
            }
            // medal, best and the gold target at the bottom
            let v = stage_view(&vs, daily.id());
            let medal = v.map(|v| v.medal).unwrap_or(Medal::None);
            let by = y + lh - 70.0 * s;
            draw_medal(px + 26.0 * s, by + 18.0 * s, 24.0 * s, medal, 1.0);
            let best = v.and_then(|v| v.best).map(format_time).unwrap_or_else(|| "not driven yet".into());
            text(&format!("Your best today:  {best}"), px + 64.0 * s, by + 12.0 * s, 18.0 * s, INK);
            let gold = v.and_then(|v| v.medal_times).map(|m| format!("Gold  {}", format_time(m.gold))).unwrap_or_else(|| "Medal times on the next screen".into());
            text(&gold, px + 64.0 * s, by + 36.0 * s, 16.0 * s, shade(BUTTER, 0.7));
            let go_w = 150.0 * s;
            let gx = x + lw - 26.0 * s - go_w;
            rounded_rect(gx, by - 4.0 * s, go_w, 48.0 * s, 24.0 * s, mix(PEACH, CREAM, 0.1 - 0.1 * hl));
            text_mid("Drive!", gx + go_w * 0.5, by + 20.0 * s, 24.0 * s, INK);
        }

        // ---- every event (right)
        let rx = m + lw + 24.0 * s;
        let rw = sw - rx - m;
        text_outlined("All events", rx + 4.0 * s, top + 26.0 * s, 30.0 * s, CREAM);
        let ly = top + 44.0 * s;
        // the list fits above the fireworks card: full cards when there's room, else compact rows
        let list_bottom = sh - m - 176.0 * s - 14.0 * s;
        let n_ev = events.len().max(1) as f32;
        let card_h = ((list_bottom - ly) / n_ev - 10.0 * s).min(150.0 * s);
        let compact = card_h < 120.0 * s;
        for (j, d) in events.iter().enumerate() {
            let k = ease_out(((t - 0.12 - 0.07 * j as f32) / 0.35).clamp(0.0, 1.0));
            let y = ly + j as f32 * (card_h + 10.0 * s) + (1.0 - k) * 30.0 * s;
            let (hl, act) = focus_item(&mut self.focus, rx, y, rw, card_h);
            if act {
                pick = Some((1, j));
            }
            soft_shadow(rx, y, rw, card_h, 14.0 * s, 0.8);
            rounded_rect_gradient(rx, y, rw, card_h, 14.0 * s, Color::new(1.0, 0.99, 0.96, 0.97), with_alpha(CREAM, 0.97));
            let accent = match d.stage.params.biome {
                Some(rally_core::biome::Biome::Philippines) => MINT,
                Some(rally_core::biome::Biome::Poland) => mix(PEACH, BERRY, 0.3),
                _ => SKY,
            };
            rounded_rect(rx, y, 9.0 * s, card_h, 4.5 * s, accent);
            if hl > 0.01 {
                rounded_rect_outline(rx - 3.0 * s, y - 3.0 * s, rw + 6.0 * s, card_h + 6.0 * s, 17.0 * s, 3.0 * s, Color::new(1.0, 1.0, 1.0, hl));
            }
            let px = rx + 24.0 * s;
            let v = stage_view(&vs, d.id());
            let medal = v.map(|v| v.medal).unwrap_or(Medal::None);
            let best = v.and_then(|v| v.best).map(format_time).unwrap_or_else(|| "--:--".into());
            if compact {
                // one row: name, where/what, medal and best
                let fs = (card_h * 0.36).min(22.0 * s);
                text(d.name(), px, y + card_h * 0.46, fs, INK);
                let what = format!("{}  -  {}", d.stage.params.biome.map_or("", |b| b.style().name), chips_for(d)[0].0);
                text(&what, px, y + card_h * 0.46 + fs * 0.95, fs * 0.7, INK_SOFT);
                draw_medal(rx + rw - 30.0 * s, y + card_h * 0.5, (card_h * 0.28).min(16.0 * s), medal, 1.0);
                text_right(&best, rx + rw - 54.0 * s, y + card_h * 0.5 + fs * 0.3, fs * 0.75, INK);
            } else {
                text(d.name(), px, y + 38.0 * s, 26.0 * s, INK);
                for (li, line) in wrap_lines(&d.stage.blurb, 16.0 * s, rw - 110.0 * s).iter().take(2).enumerate() {
                    text(line, px, y + 64.0 * s + li as f32 * 20.0 * s, 16.0 * s, INK_SOFT);
                }
                let mut cx = px;
                for (label, col, icon) in chips_for(d).into_iter().take(2) {
                    cx += chip(cx, y + card_h - 28.0 * s, &label, 15.0 * s, col, icon) + 8.0 * s;
                }
                draw_medal(rx + rw - 46.0 * s, y + card_h * 0.42, 20.0 * s, medal, 1.0);
                text_right(&best, rx + rw - 22.0 * s, y + card_h - 20.0 * s, 16.0 * s, INK);
            }
        }
        // ---- your fireworks message + checkpoint moments (bottom right)
        let typing_now;
        {
            let ch = 176.0 * s;
            let y = sh - m - ch;
            soft_shadow(rx, y, rw, ch, 18.0 * s, 0.7);
            rounded_rect(rx, y, rw, ch, 18.0 * s, with_alpha(CREAM, 0.96));
            text("Your fireworks message", rx + 22.0 * s, y + 34.0 * s, 22.0 * s, INK);
            text("Written in the sky at the finish, instead of the event's own word", rx + 22.0 * s, y + 58.0 * s, 15.0 * s, INK_SOFT);
            let (mut msg, mut editing) = MESSAGE.with(|m| m.borrow_mut().get_or_insert_with(|| (crate::settings::load_message(), None)).clone());
            let was_editing = editing.is_some();
            text_field(&mut self.focus, &mut editing, 0, "Message", &mut msg, MESSAGE_MAX, TextKind::Plain, rx + 16.0 * s, y + 72.0 * s, rw - 32.0 * s, 44.0 * s);
            if was_editing && editing.is_none() {
                msg = crate::dotfont::sanitize(&msg, MESSAGE_MAX);
                crate::settings::save_message(&msg);
            }
            typing_now = editing.is_some();
            MESSAGE.with(|m| *m.borrow_mut() = Some((msg, editing)));
            let mut st = crate::settings::get();
            let d = selector(&mut self.focus, "Moments", crate::settings::MOMENT_NAMES[st.moments.min(2)], rx + 16.0 * s, y + 124.0 * s, rw - 32.0 * s, 42.0 * s, BUTTER);
            if d != 0 {
                st.moments = ((st.moments as i32 + d).rem_euclid(crate::settings::MOMENT_NAMES.len() as i32)) as usize;
                crate::settings::set(st);
                crate::settings::save();
            }
        }
        let back = button_back(&mut self.focus, "Back", m, sh - m - back_h, lw.min(380.0 * s), back_h, CREAM);
        if let Some((ch, st)) = pick {
            self.camp.enter_events();
            self.camp.chapter = ch;
            self.camp.stage = st;
            self.goto(Screen::StageIntro);
        } else if back || (self.focus.back && !typing_now) {
            if self.focus.back {
                audio::ui_sound(audio::UiSound::Back);
            }
            self.goto(Screen::Title);
        }
    }
}
