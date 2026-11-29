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
}

impl SpecialRun {
    pub fn new(track: &Track, cars: usize) -> Option<SpecialRun> {
        let def = special::of_params(&track.params)?;
        let gates = special::gate_positions(track);
        let runs = (0..cars).map(|_| GateRun::new(track)).collect();
        let anims = (0..cars).map(|_| vec![RibbonAnim::default(); gates.len()]).collect();
        Some(SpecialRun { def, gates, runs, anims, toast: None })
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

/// Seconds added to a car's finish time by the event (0 on normal tracks)
pub fn penalty(sess: &RaceSession, car: usize) -> f32 {
    sess.special.as_ref().map_or(0.0, |s| s.penalty(car))
}

/// Per-frame event logic (gameplay::frame, before campaign_mode records a finish)
pub fn frame(sess: &mut RaceSession) {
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

/// Local +X of a gate prop (across the road), unit
fn gate_axis(p: &Prop) -> Vec3 {
    Quat::from_rotation_y(p.rot_y) * Vec3::X
}

/// Ribbons across the road, from the viewer's point of view (gameplay overlays)
pub fn draw_world(sess: &RaceSession, gpu: &mut Gpu, view: &View, player: usize) {
    let Some(sp) = sess.special.as_ref() else { return };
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
                let y = vp.y + vp.h * 0.2;
                rounded_rect(cx - w * 0.5, y, w, 40.0 * k, 20.0 * k, with_alpha(BUTTER, 0.92));
                text_centered(&txt, cx, y + 27.0 * k, 22.0 * k, INK);
            }
        }
    }
    if let Some((txt, good, until)) = &sp.toast {
        if get_time() < *until && player == 0 {
            text_outlined_centered(txt, cx, vp.y + vp.h * 0.3, 32.0 * k, if *good { MINT } else { PEACH });
        }
    }
}

/// Screenshot hook `COZY_SPECIAL_CAM=church|gate0|gate1|...`: look at an event's set piece
pub fn debug_view(track: &Track) -> Option<(Vec3, Vec3)> {
    let spec = std::env::var("COZY_SPECIAL_CAM").ok()?;
    if spec == "church" {
        let c = track.props.iter().find(|p| p.kind == PropKind::Church)?;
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
