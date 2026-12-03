//! Event races at run time (see rally_core::special): wedding gates (stop, or the ribbon
//! snaps), the car dressing (ribbons, sign, tin cans) and screenshot hooks. Specials run
//! through the campaign machinery (`GameMode::Campaign`, `campaign_mode`); this module only
//! adds what is special about them.
use crate::game::{interp, RaceSession, Viewport};
use crate::render::gpu::{DrawParams, Gpu, View};
use crate::render::mesh::{rgb, MeshBuilder};
use crate::models::parts::MeshExt;
use crate::ui::*;
use macroquad::math::{Mat4, Quat, Vec3};
use macroquad::prelude::get_time;
use rally_core::special::{self, Dressing, GateEvent, GateRun, GateState, SpecialDef};
use rally_core::track::{Prop, PropKind, Track};
use rally_core::world::Controller;

/// A gate's ribbon animation: state change time (session clock)
#[derive(Clone, Copy, Default)]
struct RibbonAnim {
    state: GateState,
    since: f32,
}

/// Event race state owned by the RaceSession (None on normal tracks)
pub struct SpecialRun {
    pub def: SpecialDef,
    /// Wedding gates: (arc length, prop) in stage order
    gates: Vec<(f32, Prop)>,
    /// Gate progress per car (index = car)
    runs: Vec<GateRun>,
    /// Ribbon state per car per gate (each local viewer sees their own ribbons)
    anims: Vec<Vec<RibbonAnim>>,
    /// HUD toast: (text, good?, until wall time)
    toast: Option<(String, bool, f64)>,
    /// Checkpoint moments already played (index into def.moments)
    moments_done: Vec<bool>,
    /// A landmark postcard on screen
    postcard: Option<Postcard>,
    /// Fireworks writing words over the finish
    pub show: Option<crate::fireworks::Show>,
    /// Camera for the finish show (eye, target, fov): the results screen uses it
    pub finish_cam: Option<(Vec3, Vec3, f32)>,
    /// Drive-together events: (seconds close to someone, seconds driven) per car
    together: Vec<(f32, f32)>,
    /// Hearts floating up between cars driving together: (position, birth time)
    hearts: Vec<(Vec3, f32)>,
    next_heart: f32,
    /// Race clock at the last frame (time steps for the together meter)
    last_clock: f32,
    /// A sky cutaway playing (solo, untimed events): the world holds still meanwhile
    cutaway: Option<Cutaway>,
}

/// The camera leaves the road to look at the sky for a few seconds
struct Cutaway {
    eye: Vec3,
    look0: Vec3,
    look1: Vec3,
    caption: String,
    start: f32,
}

const CUTAWAY_TIME: f32 = 4.2;

/// A small framed view of a landmark while you keep driving
struct Postcard {
    eye: Vec3,
    target: Vec3,
    caption: String,
    /// Arc length of the landmark (its weather)
    s: f32,
    /// Session time it appeared
    start: f32,
}

const POSTCARD_TIME: f32 = 4.8;

impl SpecialRun {
    pub fn new(track: &Track, cars: usize) -> Option<SpecialRun> {
        let def = special::of_params(&track.params)?;
        let gates = special::gate_positions(track);
        let runs = (0..cars).map(|_| GateRun::new(track)).collect();
        let anims = (0..cars).map(|_| vec![RibbonAnim::default(); gates.len()]).collect();
        let moments_done = vec![false; def.moments.len()];
        Some(SpecialRun { def, gates, runs, anims, toast: None, moments_done, postcard: None, show: None, finish_cam: None, together: vec![(0.0, 0.0); cars], hearts: Vec::new(), next_heart: 0.0, last_clock: 0.0, cutaway: None })
    }

    /// Seconds added to `car`'s time (gates driven through)
    pub fn penalty(&self, car: usize) -> f32 {
        self.runs.get(car).map_or(0.0, |r| r.penalty)
    }
}

/// Results line about the wedding gates ("Stopped at both gates" / "1 ribbon snapped (+3 s)")
pub fn gate_summary(sess: &RaceSession, car: usize) -> Option<String> {
    let run = sess.special.as_ref()?.runs.get(car)?;
    let n = run.gates.len();
    if n == 0 {
        return None;
    }
    let snapped = run.state.iter().filter(|s| **s == GateState::Snapped).count();
    Some(match snapped {
        0 if n == 2 => "Stopped at both wedding gates".to_string(),
        0 => format!("Stopped at all {n} wedding gates"),
        1 => format!("1 ribbon snapped  (+{:.0} s)", run.penalty),
        k => format!("{k} ribbons snapped  (+{:.0} s)", run.penalty),
    })
}

/// Drive-together events: the share (0..1) of the drive `car` spent close to another car
pub fn together_share(sess: &RaceSession, car: usize) -> Option<f32> {
    let sp = sess.special.as_ref()?;
    if !sp.def.stage.is_together() {
        return None;
    }
    let (close, total) = sp.together.get(car).copied()?;
    Some(if total < 0.5 { 1.0 } else { (close / total).clamp(0.0, 1.0) })
}

/// The nearest other car to `car` and its distance
fn nearest_other(sess: &RaceSession, car: usize) -> Option<(usize, f32)> {
    let p = sess.world.cars[car].pos;
    (0..sess.world.cars.len()).filter(|&o| o != car).map(|o| (o, sess.world.cars[o].pos.distance(p))).min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Drive-together events: the AI partner keeps the player's pace, a few metres ahead (called
/// after the AI drove, before the world steps)
pub fn pace_partner(sess: &mut RaceSession) {
    let Some(sp) = sess.special.as_ref() else { return };
    if !sp.def.stage.is_together() {
        return;
    }
    let Some(p0) = sess.players.first().map(|p| p.car) else { return };
    let me = sess.world.race.racers[p0].total;
    for i in 0..sess.world.cars.len() {
        if !matches!(sess.world.controllers[i], Controller::Ai) || i == p0 {
            continue;
        }
        if sess.world.race.racers[p0].finished {
            continue;
        }
        let gap = sess.world.race.racers[i].total - me;
        let inp = special::partner_input(sess.world.inputs[i], gap);
        sess.world.set_input(i, inp);
    }
}

/// Seconds added to a car's finish time by the event (0 on normal tracks)
pub fn penalty(sess: &RaceSession, car: usize) -> f32 {
    sess.special.as_ref().map_or(0.0, |s| s.penalty(car))
}

/// Per-frame event logic (gameplay::frame, before campaign_mode records a finish)
pub fn frame(sess: &mut RaceSession) {
    if sess.special.is_none() {
        return;
    }
    moments(sess);
    together(sess);
    cutaway_frame(sess);
    let Some(sp) = sess.special.as_mut() else { return };
    if sess.world.race.clock <= 0.0 {
        return;
    }
    let now = sess.time;
    let local: Vec<usize> = sess.players.iter().map(|p| p.car).collect();
    for (ci, car) in sess.world.cars.iter().enumerate() {
        if matches!(sess.world.controllers.get(ci), Some(Controller::Ai)) || ci >= sp.runs.len() {
            continue;
        }
        let racer = &sess.world.race.racers[ci];
        if racer.finished {
            continue;
        }
        let evs = sp.runs[ci].update(racer.s, car.vel.length());
        for ev in evs {
            let (k, state) = match ev {
                GateEvent::Opened(k) => (k, GateState::Open),
                GateEvent::Rude(k) => (k, GateState::Snapped),
            };
            sp.anims[ci][k] = RibbonAnim { state, since: now };
            if !local.contains(&ci) {
                continue;
            }
            let gate = sp.gates[k].1;
            let right = gate_axis(&gate);
            match ev {
                GateEvent::Opened(_) => {
                    sess.fx.gate_cheer(gate.pos, right, 5.0 * gate.scale);
                    crate::audio::split_chime(true);
                    sp.toast = Some(("The villagers cheer! Drive on".into(), true, get_time() + 2.4));
                }
                GateEvent::Rude(_) => {
                    crate::audio::split_chime(false);
                    sp.toast = Some((format!("Rude! The ribbon snapped  +{:.0} s", special::GATE_PENALTY), false, get_time() + 2.6));
                }
            }
        }
    }
}

/// The together meter (every human car) and the hearts between cars driving together
fn together(sess: &mut RaceSession) {
    let clock = sess.world.race.clock;
    let now = sess.time;
    let Some(sp) = sess.special.as_ref() else { return };
    let dt = (clock - sp.last_clock).clamp(0.0, 0.5);
    let on = sp.def.stage.is_together();
    let mut updates = Vec::new();
    let mut heart_at = None;
    if on && clock > 0.0 && !sess.hold {
        for c in 0..sess.world.cars.len() {
            if matches!(sess.world.controllers[c], Controller::Ai) || sess.world.race.racers[c].finished {
                continue;
            }
            let close = nearest_other(sess, c).map(|(o, d)| (o, d < special::TOGETHER_RADIUS));
            updates.push((c, close.is_some_and(|x| x.1)));
            if Some(c) == sess.players.first().map(|p| p.car) {
                if let Some((o, true)) = close {
                    heart_at = Some((sess.world.cars[c].pos + sess.world.cars[o].pos) * 0.5);
                }
            }
        }
    }
    let Some(sp) = sess.special.as_mut() else { return };
    sp.last_clock = clock;
    for (c, close) in updates {
        if let Some(t) = sp.together.get_mut(c) {
            t.1 += dt;
            if close {
                t.0 += dt;
            }
        }
    }
    if let Some(mid) = heart_at {
        if now >= sp.next_heart {
            let j = (now * 12.9898).sin() * 43_758.547;
            let j = j - j.floor();
            sp.hearts.push((mid + Vec3::new((j - 0.5) * 2.0, 1.4, (j * 7.0).fract() - 0.5), now));
            sp.next_heart = now + 0.45;
        }
    }
    sp.hearts.retain(|h| now - h.1 < 2.2);
}

/// A sky cutaway: the camera turns from the road to the sun, then hands back (solo)
fn cutaway_frame(sess: &mut RaceSession) {
    let now = sess.time;
    let Some(sp) = sess.special.as_mut() else { return };
    let Some(c) = &sp.cutaway else { return };
    let t = now - c.start;
    if t >= CUTAWAY_TIME {
        sp.cutaway = None;
        sess.hold = false;
        sess.cam_override = None;
        return;
    }
    let k = ((t - 0.4) / 2.4).clamp(0.0, 1.0);
    let k = k * k * (3.0 - 2.0 * k);
    sess.cam_override = Some((c.eye, c.look0.lerp(c.look1, k), 55f32.to_radians()));
}

/// Checkpoint moments of player 1: postcards mid-race, the fireworks show at the finish
fn moments(sess: &mut RaceSession) {
    let mode = crate::settings::get().moments;
    let Some(p0) = sess.players.first().map(|p| p.car) else { return };
    let split = sess.players.len() > 1;
    let now = sess.time;
    let racer = sess.world.race.racers[p0].clone();
    let track = sess.world.track.clone();
    let online = sess.config.online.is_some();
    let sess_clock = sess.world.race.clock;
    let (cpos, crot) = (sess.world.cars[p0].pos, sess.world.cars[p0].rot);
    let sun = sess.scene.env.sun_dir;
    let mut start_cut = false;
    let Some(sp) = sess.special.as_mut() else { return };
    for k in 0..sp.def.moments.len() {
        if sp.moments_done[k] {
            continue;
        }
        let m = sp.def.moments[k].clone();
        // test hook COZY_MOMENT=<k>: moment k plays 2 s into the race
        let forced = std::env::var("COZY_MOMENT").ok().and_then(|v| v.parse::<usize>().ok()) == Some(k) && racer.progress > 0.0 && sess_clock > 2.0;
        let due = forced
            || match m.at {
                special::MomentAt::Progress(f) => racer.progress >= f && !racer.finished,
                special::MomentAt::Finish => racer.finished,
            };
        if !due {
            continue;
        }
        sp.moments_done[k] = true;
        if mode == 2 {
            continue; // Off
        }
        match m.show {
            special::MomentShow::Landmark { kind, caption } => {
                if split {
                    continue;
                }
                if let Some((eye, target, s)) = landmark_view(&track, kind) {
                    sp.postcard = Some(Postcard { eye, target, caption, s, start: now });
                    crate::audio::split_chime(true);
                }
            }
            special::MomentShow::Sky { caption } => {
                // untimed solo events only: the world holds still while the camera looks up
                if mode != 0 || split || online || sp.def.stage.is_timed() {
                    continue;
                }
                let fwd = crot * Vec3::NEG_Z;
                let fwd = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
                let eye = cpos + Vec3::Y * 2.2 - fwd * 5.5;
                let sun_flat = Vec3::new(sun.x, 0.0, sun.z).normalize_or_zero();
                // look along the road first, then up into the sunset
                let look0 = cpos + fwd * 40.0 + Vec3::Y * 1.0;
                let look1 = eye + sun_flat * 100.0 + Vec3::Y * (sun.y.max(0.08) * 100.0 + 6.0);
                sp.cutaway = Some(Cutaway { eye, look0, look1, caption, start: now });
                start_cut = true;
            }
            special::MomentShow::Fireworks { words } => {
                if mode != 0 {
                    continue; // postcards only
                }
                let mut words = words.clone();
                // online: the leader's message for everyone; solo: your own
                let msg = match sess.config.online.as_ref() {
                    Some(o) => o.message.clone().unwrap_or_default(),
                    None => crate::settings::load_message(),
                };
                let msg = crate::dotfont::sanitize(&msg, 28);
                if !msg.is_empty() {
                    if words.is_empty() {
                        words.push(msg);
                    } else {
                        words[0] = msg;
                    }
                }
                if let Some((cam, centre, right)) = finish_show_place(&track) {
                    sp.show = Some(crate::fireworks::Show::new(&words, centre, right, 36.0, 28.0, now + 0.6));
                    sp.finish_cam = Some(cam);
                }
            }
        }
    }
    if start_cut {
        sess.hold = true;
        crate::audio::split_chime(true);
    }
    let Some(sp) = sess.special.as_mut() else { return };
    if let Some(show) = sp.show.as_mut() {
        for _ in 0..show.take_booms(now).min(3) {
            // a soft, distant thump for each burst
            crate::audio::world_event(&rally_core::world::WorldEvent::Landing { car: p0, strength: 9.0 }, 70.0);
        }
    }
    if sp.postcard.as_ref().is_some_and(|p| now - p.start > POSTCARD_TIME) {
        sp.postcard = None;
    }
}

/// A view of the first prop of `kind`, from the road ~26 m before it: (eye, target, its s)
fn landmark_view(track: &Track, kind: PropKind) -> Option<(Vec3, Vec3, f32)> {
    let c = track.props.iter().find(|p| p.kind == kind)?;
    let q = track.query(c.pos, None);
    let s = track.samples[q.index];
    let fw = Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize_or_zero();
    let flat = (c.pos - s.pos) * Vec3::new(1.0, 0.0, 1.0);
    let to = flat.normalize_or_zero();
    let eye = if flat.length() < 60.0 {
        s.pos - fw * 24.0 - to * 5.0 + Vec3::Y * 3.0
    } else {
        // far below the road (a lighthouse on the shore): out in the air over the slope,
        // looking down at it with the sea behind
        let l = flat.length();
        let drop = (s.pos.y - c.pos.y).max(0.0);
        c.pos - to * (l * 0.55).min(60.0) - fw * 18.0 + Vec3::Y * (drop * 0.4 + 10.0)
    };
    Some((eye, c.pos + Vec3::Y * 6.0 + fw * 3.0, q.s))
}

/// Where the finish fireworks go: above the church (or the finish line), with the camera
/// that watches them from the road. Returns ((eye, target, fov), show centre, text right axis).
fn finish_show_place(track: &Track) -> Option<((Vec3, Vec3, f32), Vec3, Vec3)> {
    let (anchor, fi) = match track.props.iter().find(|p| p.kind == PropKind::Church) {
        Some(c) => (c.pos, track.query(c.pos, None).index),
        None => {
            let fi = track.finish_index();
            (track.samples[fi].pos, fi)
        }
    };
    let ei = fi.saturating_sub(24);
    let se = track.samples[ei];
    let side = ((anchor - track.samples[fi].pos) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero();
    let eye = se.pos + Vec3::Y * 2.6 - side * 3.5;
    let centre = anchor + Vec3::Y * 27.0 - side * 4.0;
    let d = ((centre - eye) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero();
    let right = d.cross(Vec3::Y).normalize_or_zero();
    // the results screen covers the left and the top right: aim so the show sits right of
    // centre, a little low (the camera looks a bit left of the show and above it)
    let dist = (centre - eye).length();
    let target = centre - right * (dist * 0.4) + Vec3::Y * (dist * 0.12);
    // write the words parallel to the camera's image plane, so they don't look skewed
    let look = ((target - eye) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero();
    let cam_right = look.cross(Vec3::Y).normalize_or_zero();
    Some(((eye, target, 64f32.to_radians()), centre, cam_right))
}

/// The postcard's inset viewport and camera (player 1's view), and the weather position
pub fn postcard_view(sess: &RaceSession, sw: f32, sh: f32) -> Option<(Viewport, View, f32)> {
    let sp = sess.special.as_ref()?;
    let pc = sp.postcard.as_ref()?;
    if sess.cam_override.is_some() {
        return None;
    }
    let r = postcard_rect(sess.time - pc.start, sw, sh)?;
    let v = Mat4::look_at_rh(pc.eye, pc.target, Vec3::Y);
    let p = Mat4::perspective_rh_gl(48f32.to_radians(), r.w / r.h.max(1.0), 0.25, 2200.0);
    Some((r, View::new(v, p, pc.eye), pc.s))
}

/// Inset rectangle at age `t` (slides in from the left, out again); None when hidden
fn postcard_rect(t: f32, sw: f32, _sh: f32) -> Option<Viewport> {
    if !(0.0..POSTCARD_TIME).contains(&t) {
        return None;
    }
    let s = scale();
    let w = (sw * 0.3).clamp(220.0 * s, 400.0 * s);
    let h = w * 0.6;
    let k_in = ease_back((t / 0.45).min(1.0));
    let k_out = ((POSTCARD_TIME - t) / 0.4).clamp(0.0, 1.0);
    let k = k_in.min(k_out);
    let x = 22.0 * s - (1.0 - k) * (w + 60.0 * s);
    Some(Viewport { x, y: 158.0 * s, w, h })
}

/// Local +X of a gate prop (across the road), unit
fn gate_axis(p: &Prop) -> Vec3 {
    Quat::from_rotation_y(p.rot_y) * Vec3::X
}

/// Ribbons across the road, from the viewer's point of view (gameplay overlays)
pub fn draw_world(sess: &RaceSession, gpu: &mut Gpu, view: &View, player: usize) {
    let Some(sp) = sess.special.as_ref() else { return };
    if let Some(show) = &sp.show {
        show.draw(gpu, view, &sess.scene.env, sess.time);
    }
    if !sp.hearts.is_empty() {
        draw_hearts(&sp.hearts, sess, gpu, view);
    }
    if sp.gates.is_empty() {
        return;
    }
    let car = sess.players.get(player).map_or(0, |p| p.car);
    let anims = sp.anims.get(car).cloned().unwrap_or_else(|| vec![RibbonAnim::default(); sp.gates.len()]);
    let mut m = MeshBuilder::new();
    for (k, (_, g)) in sp.gates.iter().enumerate() {
        if !view.sphere_visible(g.pos, 12.0) || g.pos.distance(view.eye) > 400.0 {
            continue;
        }
        let a = anims[k];
        let t = (sess.time - a.since).max(0.0);
        ribbon(&mut m, sess.track(), g, a.state, t, sess.time);
    }
    if let Some(ch) = m.chunks.first() {
        gpu.draw_dynamic(&ch.vertices, &ch.indices, view, &sess.scene.env, Mat4::IDENTITY, &DrawParams { cast_shadow: false, receive_shadow: false, unlit: 0.3, rim: 0.4, ..Default::default() }, 1);
    }
}

/// Pink hearts rising and fading between cars driving together (camera-facing)
fn draw_hearts(hearts: &[(Vec3, f32)], sess: &RaceSession, gpu: &mut Gpu, view: &View) {
    use crate::render::mesh::{rgba, Vertex};
    let fwd = view.forward();
    let cr = fwd.cross(Vec3::Y).normalize_or_zero();
    let cu = cr.cross(fwd).normalize_or_zero();
    let mut v: Vec<Vertex> = Vec::new();
    let mut idx: Vec<u16> = Vec::new();
    for (p, t0) in hearts {
        let age = sess.time - t0;
        let pos = *p + Vec3::Y * (age * 0.9) + cr * (age * 2.4 + t0).sin() * 0.25;
        if pos.distance(view.eye) > 120.0 {
            continue;
        }
        let a = (1.0 - age / 2.2).clamp(0.0, 1.0) * (age / 0.2).min(1.0);
        let r = 0.32 + age * 0.08;
        let base = v.len() as u16;
        v.push(Vertex { pos: pos.to_array(), normal: [0.0, 1.0, 0.0], color: rgba([1.0, 0.55, 0.68], a) });
        let n = 16;
        for k in 0..n {
            let t = k as f32 / n as f32 * std::f32::consts::TAU;
            let x = 16.0 * t.sin().powi(3) / 17.0;
            let y = (13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos()) / 17.0;
            let q = pos + (cr * x + cu * y) * r;
            v.push(Vertex { pos: q.to_array(), normal: [0.0, 1.0, 0.0], color: rgba([0.98, 0.36, 0.52], a) });
        }
        for k in 0..n as u16 {
            idx.extend_from_slice(&[base, base + 1 + k, base + 1 + (k + 1) % n as u16]);
        }
    }
    if !idx.is_empty() {
        gpu.draw_dynamic(&v, &idx, view, &sess.scene.env, Mat4::IDENTITY, &DrawParams { unlit: 1.0, tint: [1.4, 1.3, 1.35, 1.0], cast_shadow: false, receive_shadow: false, ..Default::default() }, 1);
    }
}

/// One gate's ribbon: taut and swaying (closed), lowered to the road (open) or two torn
/// halves hanging from the posts (snapped)
fn ribbon(m: &mut MeshBuilder, track: &Track, g: &Prop, state: GateState, t: f32, clock: f32) {
    let x = gate_axis(g);
    let half = 5.0 * g.scale + 0.7;
    let base = g.pos;
    let white = rgb([0.98, 0.97, 0.95]);
    let bow = rgb([0.92, 0.3, 0.38]);
    let pink = rgb([0.98, 0.7, 0.8]);
    let red = rgb([0.86, 0.16, 0.24]);
    let ground = |p: Vec3| track.terrain.height(p.x, p.z).max(base.y - 0.3);
    match state {
        GateState::Closed | GateState::Open => {
            // closed: 1.1 m up with a gentle sway; open: lowered to the road over 0.7 s
            let lower = if state == GateState::Open { (t / 0.7).min(1.0) } else { 0.0 };
            let lower = lower * lower * (3.0 - 2.0 * lower);
            let n = 14;
            let mut prev: Option<Vec3> = None;
            for i in 0..=n {
                let u = i as f32 / n as f32 * 2.0 - 1.0;
                let p = base + x * (u * half);
                let sag = (1.0 - u * u) * 0.22 + (clock * 2.2 + u * 3.0).sin() * 0.03 * (1.0 - u * u);
                let up = 1.12 - sag;
                let y = up + (ground(p) + 0.03 - (base.y + up)) * lower;
                let p = Vec3::new(p.x, base.y + y, p.z);
                if let Some(q) = prev {
                    // white ribbon with a pink stripe along it
                    // red and white ribbon (the Polish colours), broad side to the driver
                    let face = (q - p).cross(Vec3::Y).normalize_or_zero();
                    m.plank(q + Vec3::Y * 0.065, p + Vec3::Y * 0.065, 0.13, 0.03, face, white);
                    m.plank(q - Vec3::Y * 0.065, p - Vec3::Y * 0.065, 0.13, 0.03, face, red);
                }
                if i % 2 == 1 && i != n {
                    m.blob(Mat4::from_translation(p + Vec3::Y * 0.02), Vec3::new(0.22, 0.17, 0.09), 1, 6, pink);
                    m.blob(Mat4::from_translation(p + Vec3::Y * 0.02), Vec3::new(0.08, 0.08, 0.12), 1, 6, bow);
                }
                prev = Some(p);
            }
        }
        GateState::Snapped => {
            // each half swings down from its villager's hands
            let fall = (t / 0.5).min(1.0);
            for sx in [-1.0f32, 1.0] {
                let anchor = base + x * (sx * half) + Vec3::Y * 1.12;
                let n = 7;
                let mut prev = anchor;
                for i in 1..=n {
                    let u = i as f32 / n as f32;
                    let reach = half * u * (1.0 - fall * 0.65);
                    let drop = fall * u * 1.0;
                    let p = anchor - x * (sx * reach) - Vec3::Y * drop;
                    let face = (prev - p).cross(Vec3::Y).normalize_or_zero();
                    let face = if face == Vec3::ZERO { Vec3::Z } else { face };
                    m.plank(prev, p, 0.13, 0.03, face, white);
                    m.plank(prev - Vec3::Y * 0.1, p - Vec3::Y * 0.1, 0.13, 0.03, face, red);
                    prev = p;
                }
            }
        }
    }
}

/// Wedding dressing for the human cars (static mesh + can mounts); None if the event has none
pub fn dressing_for(track: &Track, body: &MeshBuilder) -> Option<crate::models::dressing::DressingModel> {
    match special::of_params(&track.params)?.dressing {
        Dressing::Wedding => Some(crate::models::dressing::wedding(body)),
        Dressing::None => None,
    }
}

/// Tin cans rattling behind a dressed car (world-space, rebuilt every frame)
pub fn draw_cans(sess: &RaceSession, gpu: &mut Gpu, view: &View, car: usize, mounts: &[Vec3]) {
    let c = &sess.world.cars[car];
    let (pos, rot) = interp(c, sess.alpha);
    if pos.distance(view.eye) > 90.0 || !view.sphere_visible(pos, 5.0) {
        return;
    }
    let back = rot * Vec3::Z;
    let back = Vec3::new(back.x, 0.0, back.z).normalize_or_zero();
    let side = Vec3::new(-back.z, 0.0, back.x);
    let speed = c.vel.length();
    let mut m = MeshBuilder::new();
    for (k, mt) in mounts.iter().enumerate() {
        let a = pos + rot * *mt;
        let ph = sess.time * (6.0 + k as f32 * 1.7) + k as f32 * 2.1;
        let wob = (speed / 20.0).min(1.0);
        let lat = ph.sin() * 0.18 * wob + (k as f32 - 1.5) * 0.08;
        let mut p = a + back * (1.05 + k as f32 % 2.0 * 0.25) + side * lat;
        let tr = sess.track();
        let q = tr.query(p, None);
        let g = if q.dist < tr.samples[q.index].half_width + 0.5 { tr.frame_at(q.s).0.y } else { tr.terrain.height(p.x, p.z) };
        let hop = ((ph * 1.3).sin().abs() * 0.12 * wob).max(0.0);
        p.y = (g + hop).min(a.y);
        crate::models::dressing::tin_can(&mut m, a, p, k);
    }
    if let Some(ch) = m.chunks.first() {
        gpu.draw_dynamic(&ch.vertices, &ch.indices, view, &sess.scene.env, Mat4::IDENTITY, &DrawParams { gloss: 0.5, rim: 0.4, cast_shadow: false, receive_shadow: false, unlit: 0.2, ..Default::default() }, 1);
    }
}

/// HUD: the next wedding gate and the gate toasts (player 1)
pub fn draw_hud(sess: &RaceSession, player: usize, vp: &Viewport) {
    let Some(sp) = sess.special.as_ref() else { return };
    let car = sess.players.get(player).map_or(0, |p| p.car);
    let k = scale() * (vp.h / macroquad::prelude::screen_height()).max(0.6);
    let cx = vp.x + vp.w * 0.5;
    if let Some(run) = sp.runs.get(car) {
        let s = sess.world.race.racers[car].s;
        if let Some((_, d)) = run.next_closed(s) {
            if d < 160.0 && d > -1.0 {
                let txt = if d > 40.0 { format!("Wedding gate in {:.0} m: stop for the ribbon", d) } else { "Stop! The villagers want sweets".to_string() };
                let w = macroquad::prelude::measure_text(&txt, None, (22.0 * k) as u16, 1.0).width.max(300.0 * k) + 60.0 * k;
                let y = vp.y + vp.h * 0.29;
                rounded_rect(cx - w * 0.5, y, w, 40.0 * k, 20.0 * k, with_alpha(BUTTER, 0.92));
                text_centered(&txt, cx, y + 27.0 * k, 22.0 * k, INK);
            }
        }
    }
    if player == 0 {
        if let Some(pc) = &sp.postcard {
            if let Some(r) = postcard_rect(sess.time - pc.start, macroquad::prelude::screen_width(), macroquad::prelude::screen_height()) {
                let b = 7.0 * k;
                // cream postcard border with a soft shadow, a stamp and the caption
                soft_shadow(r.x - b, r.y - b, r.w + 2.0 * b, r.h + 2.0 * b + 34.0 * k, 10.0 * k, 0.8);
                let edge = with_alpha(CREAM, 0.98);
                rounded_rect(r.x - b, r.y - b, r.w + 2.0 * b, b, 4.0 * k, edge);
                rounded_rect(r.x - b, r.y, b, r.h, 0.0, edge);
                rounded_rect(r.x + r.w, r.y, b, r.h, 0.0, edge);
                rounded_rect(r.x - b, r.y + r.h, r.w + 2.0 * b, b + 34.0 * k, 4.0 * k, edge);
                text_centered(&pc.caption, r.x + r.w * 0.5, r.y + r.h + 25.0 * k, 17.0 * k, INK);
                let (sx, sy, sz) = (r.x + r.w - 40.0 * k, r.y + 8.0 * k, 32.0 * k);
                rounded_rect(sx, sy, sz, sz * 1.15, 3.0 * k, with_alpha(PEACH, 0.95));
                rounded_rect_outline(sx + 3.0 * k, sy + 3.0 * k, sz - 6.0 * k, sz * 1.15 - 6.0 * k, 2.0 * k, 1.5 * k, CREAM);
                heart(sx + sz * 0.5, sy + sz * 0.6, 7.0 * k, CREAM);
            }
        }
    }
    if sp.def.stage.is_together() {
        if let Some(share) = together_share(sess, car) {
            // the together meter: a heart, the share and the medal it is worth
            let medal = special::together_medal(share);
            let col = crate::campaign_screens::medal_color(medal);
            let txt = format!("Together {:.0}%", share * 100.0);
            let next = special::TOGETHER_TARGETS.iter().rev().find(|(m, _)| *m > medal).map(|(m, t)| format!("  {:?} at {:.0}%", m, t * 100.0)).unwrap_or_default();
            let full = format!("{txt}{next}");
            let w = macroquad::prelude::measure_text(&full, None, (20.0 * k) as u16, 1.0).width + 76.0 * k;
            let y = vp.y + vp.h * 0.29;
            rounded_rect(cx - w * 0.5, y, w, 40.0 * k, 20.0 * k, with_alpha(CREAM, 0.92));
            rounded_rect(cx - w * 0.5, y, 44.0 * k, 40.0 * k, 20.0 * k, if medal == rally_core::campaign::Medal::None { with_alpha(PEACH, 0.6) } else { with_alpha(col, 0.95) });
            heart(cx - w * 0.5 + 22.0 * k, y + 20.0 * k, 9.0 * k, BERRY);
            text_centered(&full, cx + 20.0 * k, y + 27.0 * k, 20.0 * k, INK);
        }
    }
    if let Some((txt, good, until)) = &sp.toast {
        if get_time() < *until && player == 0 {
            text_outlined_centered(txt, cx, vp.y + vp.h * 0.3, 32.0 * k, if *good { MINT } else { PEACH });
        }
    }
}

/// A sky cutaway is playing (the race HUD steps aside)
pub fn cutaway_active(sess: &RaceSession) -> bool {
    sess.special.as_ref().is_some_and(|s| s.cutaway.is_some())
}

/// Letterbox bars and the caption while the camera looks at the sky (instead of the HUD)
pub fn draw_cutaway(sess: &RaceSession) {
    let Some(c) = sess.special.as_ref().and_then(|s| s.cutaway.as_ref()) else { return };
    let k = scale();
    let t = sess.time - c.start;
    let a = (t / 0.4).min(1.0).min((CUTAWAY_TIME - t) / 0.4).clamp(0.0, 1.0);
    let sw = macroquad::prelude::screen_width();
    let sh = macroquad::prelude::screen_height();
    let bar = sh * 0.12 * a;
    macroquad::prelude::draw_rectangle(0.0, 0.0, sw, bar, macroquad::prelude::Color::new(0.08, 0.06, 0.1, 1.0));
    macroquad::prelude::draw_rectangle(0.0, sh - bar, sw, bar, macroquad::prelude::Color::new(0.08, 0.06, 0.1, 1.0));
    text_outlined_centered(&c.caption, sw * 0.5, sh - bar * 0.45, 30.0 * k, with_alpha(CREAM, a));
}

/// A little heart (two circles and a triangle), centred at (cx, cy)
fn heart(cx: f32, cy: f32, r: f32, c: macroquad::prelude::Color) {
    use macroquad::prelude::{draw_circle, draw_triangle, vec2};
    draw_circle(cx - r * 0.5, cy - r * 0.25, r * 0.55, c);
    draw_circle(cx + r * 0.5, cy - r * 0.25, r * 0.55, c);
    draw_triangle(vec2(cx - r * 1.03, cy - r * 0.05), vec2(cx + r * 1.03, cy - r * 0.05), vec2(cx, cy + r), c);
}

/// Camera for the results screen while the finish show plays (None: the usual orbit)
pub fn results_camera(sess: &RaceSession) -> Option<(Vec3, Vec3, f32)> {
    let sp = sess.special.as_ref()?;
    if sp.def.stage.is_together() && sp.show.is_none() {
        // the two of you at the end of the road: a slow orbit round both cars, low, so the
        // sunset sky fills the frame behind them
        let me = sess.players.first()?.car;
        let (o, _) = nearest_other(sess, me)?;
        let (a, _) = interp(&sess.world.cars[me], sess.alpha);
        let (b, _) = interp(&sess.world.cars[o], sess.alpha);
        // a partner still far away: just your car
        let (mid, r) = if a.distance(b) < 40.0 { ((a + b) * 0.5, 9.0 + a.distance(b) * 0.6) } else { (a, 9.0) };
        let ang = sess.time * 0.18;
        let eye = mid + Vec3::new(ang.cos() * r, 2.6, ang.sin() * r);
        // the results panel covers the left: look a little left of the cars so they sit right
        let look = (mid - eye).normalize_or_zero();
        let right = look.cross(Vec3::Y).normalize_or_zero();
        return Some((eye, mid + Vec3::Y * 1.2 - right * (r * 0.38), 50f32.to_radians()));
    }
    let show = sp.show.as_ref()?;
    (sess.time < show.start + show.duration() + 1.0).then_some(sp.finish_cam?)
}

/// Screenshot hook `COZY_SPECIAL_CAM=church|gate0|gate1|...`: look at an event's set piece
pub fn debug_view(track: &Track) -> Option<(Vec3, Vec3)> {
    let spec = std::env::var("COZY_SPECIAL_CAM").ok()?;
    // high<metres>: a bird's-eye look across the landscape beside the road at that point
    if let Some(m) = spec.strip_prefix("high").and_then(|v| v.parse::<f32>().ok()) {
        let (p, t, r, _) = track.frame_at(track.start_s + m);
        let fl = Vec3::new(r.x, 0.0, r.z).normalize_or_zero();
        let eye = p + Vec3::Y * 28.0 - t * 12.0 - fl * 10.0;
        return Some((eye, p + fl * 70.0 + t * 30.0 - Vec3::Y * 4.0));
    }
    if spec == "church" || spec == "fire" {
        let kind = if spec == "fire" { PropKind::Campfire } else { PropKind::Church };
        let c = track.props.iter().find(|p| p.kind == kind)?;
        let q = track.query(c.pos, None);
        let s = track.samples[q.index];
        let fw = Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize();
        let to_church = (c.pos - s.pos) * Vec3::new(1.0, 0.0, 1.0);
        let eye = s.pos - fw * 26.0 - to_church.normalize() * 6.0 + Vec3::Y * 3.2;
        return Some((eye, c.pos + Vec3::Y * 5.0 + fw * 4.0));
    }
    let k: usize = spec.strip_prefix("gate")?.parse().ok()?;
    let (gs, _) = *special::gate_positions(track).get(k)?;
    let (p, t, _, _) = track.frame_at(gs - 16.0);
    let (g, _, _, _) = track.frame_at(gs);
    Some((p + Vec3::Y * 1.7 - t * 2.0, g + Vec3::Y * 1.2))
}
