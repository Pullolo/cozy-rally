//! End-to-end online championship on a real server: the leader sets it up, the lobby's
//! players get seats, the server's course car times every stage, each stage is a race whose
//! finishes / penalties / damage the server scores. A friend drops out mid-stage (retired from
//! that rally) and rejoins with the same name (their seat again), a late joiner drives along as
//! a guest, and the season ends with points that add up.
use rally_core::championship::{POINTS, POWER_POINTS};
use rally_net::server::Server;
use rally_net::*;
use std::time::{Duration, Instant};

struct Rig {
    server: Server,
    clients: Vec<NetClient>,
    events: Vec<Vec<NetEvent>>,
}

impl Rig {
    fn pump(&mut self) {
        self.server.poll();
        for (c, ev) in self.clients.iter_mut().zip(self.events.iter_mut()) {
            ev.extend(c.poll());
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    fn until(&mut self, what: &str, secs: u64, mut ok: impl FnMut(&Rig) -> bool) {
        let t0 = Instant::now();
        while !ok(self) {
            assert!(t0.elapsed() < Duration::from_secs(secs), "timed out waiting for {what}");
            self.pump();
        }
    }

    fn champ(&self, k: usize) -> &OnlineChamp {
        self.clients[k].champ.as_ref().expect("championship")
    }

    /// The `RaceStart` client k got last
    fn start(&self, k: usize) -> Option<RaceStart> {
        self.events[k].iter().rev().find_map(|e| if let NetEvent::Start(s) = e { Some(s.clone()) } else { None })
    }
}

#[test]
fn online_championship_season() {
    let mut server = Server::bind("127.0.0.1:0", "test").unwrap();
    // the real course car drives every stage (slow in debug builds: generous waits below)
    server.quick_reference = false;
    let addr = server.local_addr().unwrap().to_string();
    let mut rig = Rig { server, events: Vec::new(), clients: Vec::new() };
    // one after another: seats follow the order players joined
    for (k, name) in ["Alice", "Bob", "Cleo"].iter().enumerate() {
        rig.clients.push(NetClient::connect(&addr, name, 2, k as u8));
        rig.events.push(Vec::new());
        rig.until("join", 10, |r| r.clients[k].status == Status::Connected);
    }
    rig.until("lobby of 3", 10, |r| r.clients.iter().all(|c| c.status == Status::Connected && c.players.len() == 3));
    let lead = rig.clients.iter().position(|c| c.is_leader()).unwrap();
    let other = (lead + 1) % 3;
    // the leader picks a two-rally championship, everyone in car 3 on Sport assists
    let track = rally_core::track::TrackParams::default();
    let settings = RaceSettings { track, laps: 1, contact: false, assists: Some(2), same_car: Some(3), message: None, champ: Some(ChampSetup { tier: 1, rallies: 2 }) };
    rig.clients[lead].send(&ClientMsg::SetSettings(settings.clone()));
    rig.until("settings", 10, |r| r.clients.iter().all(|c| c.settings.as_ref() == Some(&settings)));
    // only the leader starts it
    rig.clients[other].send(&ClientMsg::StartRace);
    for _ in 0..30 {
        rig.pump();
    }
    assert!(rig.clients.iter().all(|c| c.champ.is_none()));
    rig.clients[lead].send(&ClientMsg::StartRace);
    rig.until("championship", 10, |r| r.clients.iter().all(|c| c.champ.is_some()));
    {
        let ch = rig.champ(0);
        assert_eq!(ch.seats.len(), 3);
        assert_eq!(ch.season.humans, 3);
        assert_eq!(ch.season.drivers.len(), 10, "rivals fill the field");
        assert_eq!(ch.season.rallies.len(), 2);
        assert_eq!(ch.season.car, 3);
        assert_eq!(ch.assists, Some(2));
        assert!(ch.seats.iter().all(|s| s.player.is_some()));
        assert_eq!(ch.seats.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["Alice", "Bob", "Cleo"]);
        // the whole season fits a frame with room to spare
        let size = bincode::serialize(&ServerMsg::Champ(Some(Box::new(ch.clone())))).unwrap().len();
        assert!(size < MAX_FRAME / 4, "championship message is {size} bytes");
    }
    // a new paint shows in the tables; one another seat has shifts to a free colour
    let bob = rig.clients.iter().position(|c| c.me().is_some_and(|m| m.name == "Bob")).unwrap();
    rig.clients[bob].send(&ClientMsg::SetCar { car: 3, paint: 2 });
    rig.until("bob's paint", 10, |r| r.clients.iter().all(|c| c.champ.as_ref().is_some_and(|ch| ch.seats[1].paint == 3 && ch.season.drivers[1].paint == 3)));
    // not while a championship runs: new race settings
    rig.clients[lead].send(&ClientMsg::SetSettings(RaceSettings { champ: None, ..settings.clone() }));
    let ids: Vec<PlayerId> = rig.clients.iter().map(|c| c.my_id).collect();
    let stages: usize = rig.champ(0).season.rallies.iter().map(|r| r.stages.len()).sum();
    let mut late_joined = false;
    let mut cleo_back = false;
    for n in 0..stages {
        rig.until("course car", 120, |r| r.clients.iter().all(|c| c.champ.as_ref().is_some_and(|ch| ch.next_reference.is_some())));
        let (rally, stage) = { let s = &rig.champ(0).season; (s.rally, s.stage) };
        let serial = rig.champ(0).serial;
        for e in rig.events.iter_mut() {
            e.clear();
        }
        rig.clients[lead].send(&ClientMsg::StartRace);
        let nc = rig.clients.len();
        rig.until("stage start", 10, |r| (0..nc).all(|k| r.start(k).is_some()));
        let start = rig.start(0).unwrap();
        let link = start.champ.clone().expect("a championship stage");
        assert_eq!((link.rally as usize, link.stage as usize), (rally, stage));
        assert_eq!(start.settings.same_car, Some(3));
        assert_eq!(start.settings.laps, 1);
        assert_eq!(start.settings.track, rig.champ(0).season.rallies[rally].stages[stage].params);
        let race_id = start.race_id;
        for c in rig.clients.iter_mut() {
            c.send(&ClientMsg::Loaded { race_id });
        }
        rig.until("go", 10, |r| r.events.iter().all(|e| e.iter().any(|x| matches!(x, NetEvent::Go { .. }))));
        let reference = link.reference;
        // Cleo drops out during the opening stage of rally 2: retired from that rally
        let cleo_drops = rally == 1 && stage == 0;
        for c in rig.clients.iter_mut() {
            let seat = link.seats[start.grid.iter().position(|g| g.id == c.my_id).unwrap()];
            if seat == Some(2) && cleo_drops {
                c.disconnect();
                continue;
            }
            let (pace, pen, dmg) = match seat {
                Some(0) => (0.9, 0.0, 0.01),
                Some(1) => (1.0, 10.0, 0.04),
                Some(_) => (1.1, 0.0, 0.08),
                None => (0.8, 0.0, 0.0), // the guest is quick, and doesn't count
            };
            let time = reference * pace + pen;
            c.send(&ClientMsg::ChampReport { race_id, penalty: pen, damage: dmg });
            c.send(&ClientMsg::Finished { race_id, time });
        }
        if cleo_drops {
            // her client is gone: keep pumping the others
            let k = rig.clients.iter().position(|c| c.status != Status::Connected).unwrap();
            rig.clients.remove(k);
            rig.events.remove(k);
        }
        rig.until("stage scored", 10, |r| r.clients.iter().all(|c| c.champ.as_ref().is_some_and(|ch| ch.serial == serial + 1)));
        let ch = rig.champ(0).clone();
        assert_eq!(ch.last, Some((rally as u8, stage as u8)));
        let sr = &ch.season.results[rally].stages[stage];
        assert_eq!(sr.times[0], Some(reference * 0.9));
        assert_eq!(sr.times[1], Some(reference * 1.0 + 10.0));
        assert_eq!(sr.penalties[1], 10.0);
        // (once out of a rally, Cleo's runs in it don't count)
        let cleo_out = ch.season.results[rally].retired[2].is_some();
        assert!((sr.damages[2] - if cleo_out { 0.0 } else { 0.08 }).abs() < 1e-6, "{:?}", sr.damages);
        assert_eq!(sr.times[2].is_some(), !cleo_out);
        if cleo_drops {
            assert!(ch.season.results[rally].retired[2].is_some(), "leaving a stage is retiring");
            assert!(ch.seats[2].player.is_none(), "her seat waits for her");
            // she comes back with the same name and gets her seat again
            rig.clients.push(NetClient::connect(&addr, "cleo", 2, 2));
            rig.events.push(Vec::new());
            let k = rig.clients.len() - 1;
            rig.until("cleo back", 10, |r| r.clients[k].champ.as_ref().is_some_and(|ch| ch.seats[2].player == Some(r.clients[k].my_id)));
            cleo_back = true;
        } else if n == 0 {
            // a friend arrives after the start: a guest who drives along
            rig.clients.push(NetClient::connect(&addr, "Dana", 2, 3));
            rig.events.push(Vec::new());
            rig.until("dana in", 10, |r| r.clients[3].status == Status::Connected && r.clients[3].champ.is_some());
            assert_eq!(rig.champ(3).seat_of(rig.clients[3].my_id), None, "not one of the season's people");
            late_joined = true;
        }
    }
    assert!(late_joined && cleo_back);
    let ch = rig.champ(0).clone();
    assert!(ch.season.season_over());
    assert!(ch.next_reference.is_none(), "no stage left to drive");
    let points = ch.season.points();
    // Alice won both rallies (the guest's quick times never counted) and both Power Stages
    assert_eq!(ch.season.place_of(0), 1, "{:?}", ch.season.standings());
    assert_eq!(points[0], 2 * (POINTS[0] + POWER_POINTS[0]));
    assert_eq!(ch.season.results[1].points[2], 0, "Cleo retired from rally 2");
    assert!(points.iter().sum::<u32>() <= 2 * (POINTS.iter().sum::<u32>() + POWER_POINTS.iter().sum::<u32>()));
    assert_eq!(ids[0], rig.clients[0].my_id);
    // closing it: leader only
    let lead = rig.clients.iter().position(|c| c.is_leader()).unwrap();
    let other = (lead + 1) % rig.clients.len();
    rig.clients[other].send(&ClientMsg::EndChamp);
    for _ in 0..30 {
        rig.pump();
    }
    assert!(rig.clients.iter().all(|c| c.champ.is_some()));
    rig.clients[lead].send(&ClientMsg::EndChamp);
    rig.until("closed", 10, |r| r.clients.iter().all(|c| c.champ.is_none()));
}
