//! Drive a whole World Championship season headless.
//!
//! Every stage of a generated season is built and driven by the reference autopilot (the
//! rivals' yardstick) and by a careful AI "player", counting resets and the damage the
//! championship rules would give. Then the season is scored with the player's times.
//!
//! `cargo run --release -p rally_core --example championship -- [seed] [tier 0..2] [car]`
//! Must end with `0 failed` (every stage built and finished, no NaN).
use rally_core::ai::{AiDriver, Personality, RubberBand};
use rally_core::championship::{impact_damage, landing_damage, ordinal, Championship, Tier, RESET_DAMAGE, RESET_PENALTY};
use rally_core::race::{format_time, RaceEvent};
use rally_core::track::Track;

use rally_core::world::{Controller, RacerSetup, World, WorldEvent, TICK};
use std::sync::Arc;

/// (time incl. penalties, penalty, damage, resets) for an AI of `skill` on a track
fn drive(track: Arc<Track>, car: u8, skill: f32) -> Option<(f32, f32, f32, u32)> {
    let mut world = World::new(track, &[RacerSetup { car_spec: car as usize, controller: Controller::Local(0) }], 1);
    world.cars[0].assist_level = 0.5;
    let mut ai = AiDriver::with_personality(Personality { skill, aggression: 0.7, consistency: 0.8 }, RubberBand::default(), 3);
    let (mut damage, mut resets) = (0.0f32, 0u32);
    let max_ticks = (26.0 * 60.0 / TICK) as u64;
    for _ in 0..max_ticks {
        let inp = ai.drive(&world.cars[0], &world.track, TICK);
        world.set_input(0, inp);
        world.tick();
        for e in world.drain_events() {
            match e {
                WorldEvent::Collision { car: 0, other: None, strength, .. } => damage += impact_damage(strength),
                WorldEvent::Landing { car: 0, strength } => damage += landing_damage(strength),
                WorldEvent::Race(RaceEvent::Reset { car: 0 }) => {
                    resets += 1;
                    damage += RESET_DAMAGE;
                }
                _ => {}
            }
        }
        if !world.cars[0].pos.is_finite() {
            return None;
        }
        if world.race.racers[0].finished {
            break;
        }
    }
    let t = world.race.racers[0].finish_time?;
    let pen = resets as f32 * RESET_PENALTY;
    Some((t + pen, pen, damage, resets))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seed: u64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(2026);
    let tier = Tier::ALL[args.get(2).and_then(|v| v.parse().ok()).unwrap_or(0usize).min(2)];
    let car: u8 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(2);
    let mut c = Championship::new(seed, 1, tier, car, 0, 1);
    println!("Season seed {seed}, {} tier, car {car}", tier.name());
    for (i, d) in c.drivers.iter().enumerate().skip(1) {
        println!("  rival {i}: {:<16} {} skill {:.2} risk {:.2} likes {}", d.name, d.nation, d.skill, d.risk, d.likes.name());
    }
    let mut failed = 0;
    while !c.season_over() {
        if c.rally_done() {
            let r = c.rally;
            let order = c.rally_order(r);
            let me = order.iter().position(|(i, _)| *i == 0).unwrap() + 1;
            println!(
                "  -> {}: you {} ({} pts){}  winner {}",
                c.rallies[r].name,
                ordinal(me),
                c.results[r].points[0],
                c.results[r].retired[0].as_ref().map(|w| format!(" [{w}]")).unwrap_or_default(),
                c.drivers[order[0].0].name
            );
            c.next_rally();
            continue;
        }
        let def = c.current_stage().unwrap().clone();
        let t0 = std::time::Instant::now();
        let track = Arc::new(Track::generate(&def.params));
        let built = t0.elapsed();
        let reference = rally_core::campaign_run::reference_run_on(track.clone(), car);
        let mine = drive(track, car, 0.92);
        let (Some(rf), Some((t, pen, dmg, resets))) = (reference, mine) else {
            println!("  FAIL {} ({:?})", def.name, def.params);
            failed += 1;
            c.begin_stage(200.0);
            c.retire();
            continue;
        };
        if !t.is_finite() || !rf.time.is_finite() {
            failed += 1;
        }
        println!(
            "  {:<22} {:<30} {:>4.1} km {:<8?} {:<22?} night {:<5} gen {:>4}ms  ref {}  you {} (+{:.0}s, {} resets, damage {:.0}%)",
            c.rallies[c.rally].name,
            def.name,
            def.distance_km(),
            def.params.surface,
            def.params.conditions,
            def.params.night,
            built.as_millis(),
            format_time(rf.time),
            format_time(t),
            pen,
            resets,
            dmg * 100.0
        );
        c.begin_stage(rf.time);
        c.finish_stage(Some(t), pen, dmg);
        if c.damage > 0.0 {
            println!("      car damage now {:.0}%", c.damage * 100.0);
        }
    }
    println!("Final standings:");
    for (place, (i, p)) in c.standings().iter().enumerate() {
        println!("  {:>2}. {:<16} {:>3} pts  wins {}", place + 1, c.drivers[*i].name, p, c.wins()[*i]);
    }
    let rec = c.record();
    println!("You: {} with {} points, {} wins, {} podiums. Next season: {}", ordinal(rec.place), rec.points, rec.wins, rec.podiums, tier.next(rec.place).name());
    println!("{} stages, {failed} failed", c.rallies.iter().map(|r| r.stages.len()).sum::<usize>());
}
