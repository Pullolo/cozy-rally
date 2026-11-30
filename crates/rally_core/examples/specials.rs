//! Headless run of every event race (special) and today's event of the day:
//! * the set pieces are where they belong (gates on the road, the church off it, past the finish);
//! * a careful driver (the AI, braking to a stop at each wedding gate) opens every ribbon,
//!   finishes, never NaNs, and gets no penalty;
//! * the reference run (medal times, allowing for the stops) finishes.
//! cargo run --release -p rally_core --example specials -- [id filter]
use rally_core::ai::{AiDriver, Personality, RubberBand};
use rally_core::campaign_run::{medal_times, reference_run};
use rally_core::race::{format_time, RaceEvent, RacePhase};
use rally_core::special::{self, GateEvent, GateRun, SpecialDef};
use rally_core::track::{PropKind, Track, SHOULDER};
use rally_core::world::{Controller, RacerSetup, World, WorldEvent, TICK};
use std::sync::Arc;

fn check(d: &SpecialDef) -> Vec<String> {
    let mut bad = Vec::new();
    let t0 = std::time::Instant::now();
    let track = Arc::new(Track::generate(&d.stage.params));
    // ---- set pieces
    let gates = special::gate_positions(&track);
    if gates.len() != d.gates.len() {
        bad.push(format!("{} gates placed, {} wanted", gates.len(), d.gates.len()));
    }
    for (s, p) in &gates {
        if track.query(p.pos, None).dist > 0.5 {
            bad.push(format!("gate at {s:.0} m is off the road"));
        }
    }
    for c in track.props.iter().filter(|p| p.kind == PropKind::Church) {
        let q = track.query(c.pos, None);
        if q.dist < track.samples[q.index].half_width + SHOULDER + 8.0 || q.s < track.finish_s {
            bad.push(format!("church badly placed (dist {:.1}, s {:.0}, finish {:.0})", q.dist, q.s, track.finish_s));
        }
    }
    let oaks = track.props.iter().filter(|p| p.kind == PropKind::Oak).count();
    let fires = track.props.iter().filter(|p| p.kind == PropKind::Campfire).count();
    if d.finish == special::FinishScene::Bonfires && fires == 0 {
        bad.push("no bonfires".into());
    }
    if d.finish == special::FinishScene::Church && !track.props.iter().any(|p| p.kind == PropKind::Church) {
        bad.push("no church".into());
    }
    // ---- a careful drive: stop at every gate
    let mut world = World::new(track.clone(), &[RacerSetup { car_spec: 2, controller: Controller::Local(0) }], 1);
    let mut ai = AiDriver::with_personality(Personality { skill: 0.85, aggression: 0.6, consistency: 1.0 }, RubberBand::default(), 11);
    let mut run = GateRun::new(&track);
    let (mut opened, mut snapped, mut resets, mut nan) = (0, 0, 0, false);
    let max_ticks = (400.0 / TICK) as u64;
    for _ in 0..max_ticks {
        let mut inp = ai.drive(&world.cars[0], &world.track, TICK);
        let s = world.race.racers[0].s;
        if let Some((_, dist)) = run.next_closed(s) {
            let v = world.cars[0].vel.length();
            // brake to a stop ~4 m before the ribbon (decelerating at ~5 m/s^2)
            let want = ((dist - 4.0).max(0.0) * 2.0 * 5.0).sqrt();
            if dist < 250.0 && v > want.max(0.8) {
                inp.throttle = 0.0;
                inp.brake = if dist < 8.0 { 1.0 } else { ((v - want) / 3.0).clamp(0.3, 1.0) };
            }
        }
        world.set_input(0, inp);
        world.tick();
        for ev in run.update(world.race.racers[0].s, world.cars[0].vel.length()) {
            match ev {
                GateEvent::Opened(_) => opened += 1,
                GateEvent::Rude(_) => snapped += 1,
            }
        }
        for e in world.drain_events() {
            if let WorldEvent::Race(RaceEvent::Reset { car: 0 }) = e {
                resets += 1;
            }
        }
        if !world.cars[0].pos.is_finite() {
            nan = true;
            break;
        }
        if world.race.racers[0].finished || world.race.phase == RacePhase::Finished {
            break;
        }
    }
    let fin = world.race.racers[0].finish_time;
    if nan {
        bad.push("NaN".into());
    }
    if fin.is_none() {
        bad.push("DNF".into());
    }
    if opened != gates.len() || snapped != 0 || run.penalty != 0.0 {
        bad.push(format!("gates: {opened} opened, {snapped} snapped, penalty {}", run.penalty));
    }
    // drive-together: a slower "player" and the AI partner pacing it must stay together
    if d.stage.is_together() {
        // a gentle player and a fast one: the partner (as the game sets it up) stays close
        for player_skill in [0.55f32, 0.95] {
            let share = together_drive(&track, player_skill);
            println!("    together with a {player_skill:.2} driver: {:.0}% of the way ({:?})", share * 100.0, special::together_medal(share));
            if share < 0.75 {
                bad.push(format!("partner kept only {:.0}% together with a {player_skill} driver", share * 100.0));
            }
        }
    }
    let r = reference_run(&d.stage);
    if r.is_none() {
        bad.push("reference run failed".into());
    }
    println!(
        "  {:16} {:22} gates {}/{}  oaks {:3}  careful {}  resets {}  ref {}  gold {}  ({:.1}s)",
        d.id(),
        d.name(),
        opened,
        gates.len(),
        oaks,
        fin.map(format_time).unwrap_or_else(|| "DNF".into()),
        resets,
        r.as_ref().map(|r| format_time(r.time)).unwrap_or_else(|| "-".into()),
        r.as_ref().map(|r| format_time(medal_times(r.time).gold)).unwrap_or_else(|| "-".into()),
        t0.elapsed().as_secs_f32()
    );
    bad
}

/// A modest "player" (AI skill 0.55) and an eager partner (0.9) paced by `partner_input`:
/// the share of the drive they spend within TOGETHER_RADIUS
fn together_drive(track: &Arc<Track>, player_skill: f32) -> f32 {
    // the partner exactly as the game makes it (campaign_mode: one AI racer at skill 1.0)
    let mut world = World::new(track.clone(), &[RacerSetup { car_spec: 2, controller: Controller::Ai }, RacerSetup { car_spec: 2, controller: Controller::Local(0) }], 1);
    let mut partner = AiDriver::racer(0, 1.0, track.params.seed);
    let mut me = AiDriver::with_personality(Personality { skill: player_skill, aggression: 0.5, consistency: 0.95 }, RubberBand::default(), 3);
    let (mut close, mut total) = (0.0f32, 0.0f32);
    for _ in 0..(400.0 / TICK) as u64 {
        let a = me.drive(&world.cars[1], &world.track, TICK);
        let b = partner.drive(&world.cars[0], &world.track, TICK);
        world.set_input(1, a);
        let gap = world.race.racers[0].total - world.race.racers[1].total;
        world.set_input(0, special::partner_input(b, gap));
        world.tick();
        world.drain_events();
        if world.race.clock > 0.0 && !world.race.racers[1].finished {
            total += TICK;
            if world.cars[0].pos.distance(world.cars[1].pos) < special::TOGETHER_RADIUS {
                close += TICK;
            }
        }
        if world.race.racers[1].finished {
            break;
        }
    }
    if total > 0.0 { close / total } else { 0.0 }
}

fn main() {
    let filter = std::env::args().nth(1).unwrap_or_default();
    let mut all: Vec<SpecialDef> = special::specials();
    all.push(special::daily(special::today()));
    let mut failed = 0;
    for d in all.iter().filter(|d| d.id().contains(&filter)) {
        let bad = check(d);
        for b in &bad {
            println!("    FAIL {}: {b}", d.id());
        }
        failed += !bad.is_empty() as usize;
    }
    println!("{} events, {} failed", all.len(), failed);
    if failed > 0 {
        std::process::exit(1);
    }
}
