//! Self-hostable race server: lobby, leader, synchronised start, snapshot relay, results,
//! and the online championship (the season, its people, the course car, scoring each stage).
//! Single-threaded and non-blocking; call `poll` in a loop (the `rally_server` binary does).
//! The course car's reference runs are the only work done off-thread.
use crate::conn::Conn;
use crate::protocol::*;
use rally_core::championship::{Championship, HumanRun, Tier, MAX_HUMANS, RALLIES};
use std::io;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Wait this long for slow loaders before starting anyway
const LOAD_TIMEOUT: Duration = Duration::from_secs(25);
/// After the first finisher the others get this long
const FINISH_GRACE: Duration = Duration::from_secs(60);
/// Championship stages: not finishing is retiring from the rally, so the slower friends get
/// longer (a stage takes 2-5 minutes)
const FINISH_GRACE_CHAMP: Duration = Duration::from_secs(180);
/// Drop clients that sent nothing for this long
const IDLE_TIMEOUT: Duration = Duration::from_secs(15);
/// Hard cap on a race (someone parked forever)
const RACE_MAX: Duration = Duration::from_secs(60 * 45);
/// Number of paints in the game (rally_game::models::PAINTS)
const PAINT_COUNT: u8 = 9;

/// Forget a client's UDP address after this long without a datagram (it falls back to TCP)
const UDP_TIMEOUT: Duration = Duration::from_secs(15);

struct Client {
    id: PlayerId,
    conn: Conn,
    /// Secret the client quotes in its UDP datagrams
    token: u64,
    /// Where this client's datagrams come from (None = TCP only)
    udp_addr: Option<SocketAddr>,
    udp_seen: Instant,
    /// None until Hello
    info: Option<PlayerInfo>,
    last_seen: Instant,
}

struct RaceRun {
    start: RaceStart,
    /// players (ids) still in the race
    racers: Vec<PlayerId>,
    loaded: Vec<PlayerId>,
    started_at: Instant,
    go_sent: bool,
    finished: Vec<(PlayerId, f32)>,
    first_finish: Option<Instant>,
}

/// The online championship under way
struct ChampRun {
    state: OnlineChamp,
    /// The course car on the next stage, off-thread: (stage id, time)
    reference_rx: Option<mpsc::Receiver<(String, f32)>>,
    /// Championship stage under way: (player, penalty, damage) reported at the finish
    reports: Vec<(PlayerId, f32, f32)>,
}

pub struct Server {
    listener: TcpListener,
    /// Snapshots, same port number as the listener
    udp: Option<UdpSocket>,
    pub name: String,
    clients: Vec<Client>,
    next_id: PlayerId,
    leader: Option<PlayerId>,
    settings: Option<RaceSettings>,
    race: Option<RaceRun>,
    next_race: u32,
    lobby_dirty: bool,
    champ: Option<ChampRun>,
    champ_dirty: bool,
    /// Tests: skip the course car's drive (its time is estimated from the stage's length)
    pub quick_reference: bool,
}

impl Server {
    pub fn bind(addr: &str, name: &str) -> io::Result<Server> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        // UDP on the same port; without it everything still works over TCP
        let udp = UdpSocket::bind(listener.local_addr()?).and_then(|u| u.set_nonblocking(true).map(|_| u)).ok();
        Ok(Server { listener, udp, name: name.to_string(), clients: Vec::new(), next_id: 1, leader: None, settings: None, race: None, next_race: 1, lobby_dirty: false, champ: None, champ_dirty: false, quick_reference: false })
    }

    /// The online championship under way, if any
    pub fn champ(&self) -> Option<&OnlineChamp> {
        self.champ.as_ref().map(|c| &c.state)
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub fn udp_enabled(&self) -> bool {
        self.udp.is_some()
    }

    pub fn player_count(&self) -> usize {
        self.clients.iter().filter(|c| c.info.is_some()).count()
    }

    /// Accept, read, process and flush. Returns log lines for the console.
    pub fn poll(&mut self) -> Vec<String> {
        let now = Instant::now();
        let mut log = Vec::new();
        while let Ok((stream, addr)) = self.listener.accept() {
            if let Ok(conn) = Conn::new(stream) {
                let id = self.alloc_id();
                self.clients.push(Client { id, conn, token: make_token(id), udp_addr: None, udp_seen: now, info: None, last_seen: now });
                log.push(format!("connection from {addr}"));
            }
        }
        for ci in 0..self.clients.len() {
            let msgs: Vec<ClientMsg> = self.clients[ci].conn.recv_all();
            if !msgs.is_empty() {
                self.clients[ci].last_seen = now;
            }
            for m in msgs {
                self.handle(ci, m, now, &mut log);
            }
        }
        self.poll_udp(now, &mut log);
        // drop dead / idle clients
        let mut gone = Vec::new();
        self.clients.retain(|c| {
            let dead = c.conn.is_closed() || now.duration_since(c.last_seen) > IDLE_TIMEOUT;
            if dead {
                if let Some(i) = &c.info {
                    gone.push((c.id, i.name.clone()));
                }
            }
            !dead
        });
        for (id, name) in gone {
            log.push(format!("{name} left"));
            self.remove_from_race(id);
            // their seat in the championship waits for them (same name to take it back)
            if let Some(ch) = self.champ.as_mut() {
                for seat in ch.state.seats.iter_mut().filter(|s| s.player == Some(id)) {
                    seat.player = None;
                    self.champ_dirty = true;
                }
            }
            self.broadcast(&ServerMsg::Left { id }, None);
            if self.leader == Some(id) {
                self.leader = self.clients.iter().find(|c| c.info.is_some()).map(|c| c.id);
            }
            self.lobby_dirty = true;
        }
        self.update_race(now, &mut log);
        self.poll_reference(&mut log);
        if self.lobby_dirty {
            self.lobby_dirty = false;
            self.send_lobby();
        }
        if self.champ_dirty {
            self.champ_dirty = false;
            let msg = ServerMsg::Champ(self.champ.as_ref().map(|c| Box::new(c.state.clone())));
            self.broadcast(&msg, None);
        }
        for c in self.clients.iter_mut() {
            c.conn.flush();
        }
        log
    }

    fn alloc_id(&mut self) -> PlayerId {
        loop {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            if !self.clients.iter().any(|c| c.id == id) {
                return id;
            }
        }
    }

    fn handle(&mut self, ci: usize, m: ClientMsg, now: Instant, log: &mut Vec<String>) {
        let id = self.clients[ci].id;
        let joined = self.clients[ci].info.is_some();
        match m {
            ClientMsg::Hello { version, name, car, paint } => {
                if joined {
                    return;
                }
                let refuse = if version != PROTOCOL_VERSION {
                    Some(format!("Version mismatch (server {PROTOCOL_VERSION}, you {version}) - update the game"))
                } else if self.player_count() >= MAX_PLAYERS {
                    Some(format!("Server is full ({MAX_PLAYERS} players)"))
                } else {
                    None
                };
                if let Some(reason) = refuse {
                    let c = &mut self.clients[ci];
                    c.conn.send(&ServerMsg::Refused { reason });
                    c.conn.flush();
                    c.conn.close();
                    return;
                }
                let name = clean_name(&name, id);
                log.push(format!("{name} joined (id {id})"));
                // back in the championship: a free seat with this name is theirs again
                if let Some(ch) = self.champ.as_mut() {
                    if let Some(seat) = ch.state.seats.iter_mut().find(|s| s.player.is_none() && s.name.trim().eq_ignore_ascii_case(name.trim())) {
                        seat.player = Some(id);
                        log.push(format!("{name} is back in the championship"));
                        self.champ_dirty = true;
                    }
                }
                self.clients[ci].info = Some(PlayerInfo { id, name, car, paint, ready: false, ping_ms: 0, racing: false, udp: false });
                let udp_token = if self.udp.is_some() { self.clients[ci].token } else { 0 };
                let welcome = ServerMsg::Welcome { id, server_name: self.name.clone(), udp_token };
                self.clients[ci].conn.send(&welcome);
                if let Some(ch) = &self.champ {
                    let msg = ServerMsg::Champ(Some(Box::new(ch.state.clone())));
                    self.clients[ci].conn.send(&msg);
                }
                if self.leader.is_none() {
                    self.leader = Some(id);
                }
                self.lobby_dirty = true;
            }
            _ if !joined => {}
            ClientMsg::SetCar { car, paint } => {
                if let Some(i) = self.clients[ci].info.as_mut() {
                    i.car = car;
                    i.paint = paint;
                }
                // a person's new paint shows in the championship tables too (a colour another
                // seat has shifts to a free one, like on the grid)
                if let Some(ch) = self.champ.as_mut() {
                    if let Some(seat) = ch.state.seat_of(id) {
                        let mut p = paint % PAINT_COUNT;
                        let mut guard = 0;
                        while ch.state.seats.iter().enumerate().any(|(j, s)| j != seat && s.paint == p) && guard < PAINT_COUNT {
                            p = (p + 1) % PAINT_COUNT;
                            guard += 1;
                        }
                        if ch.state.seats[seat].paint != p {
                            ch.state.seats[seat].paint = p;
                            if let Some(d) = ch.state.season.drivers.get_mut(seat) {
                                d.paint = p;
                            }
                            self.champ_dirty = true;
                        }
                    }
                }
                self.lobby_dirty = true;
            }
            ClientMsg::SetReady(r) => {
                if let Some(i) = self.clients[ci].info.as_mut() {
                    i.ready = r;
                }
                self.lobby_dirty = true;
            }
            ClientMsg::SetSettings(s) => {
                if self.leader == Some(id) && self.race.is_none() && self.champ.is_none() {
                    // switching rally <-> circuit changes everyone's car: ask them to ready up again
                    if self.settings.as_ref().is_some_and(|o| o.track.discipline != s.track.discipline) {
                        for i in self.clients.iter_mut().filter_map(|c| c.info.as_mut()) {
                            i.ready = false;
                        }
                    }
                    self.settings = Some(s);
                    self.lobby_dirty = true;
                }
            }
            ClientMsg::StartRace => {
                if self.leader == Some(id) && self.race.is_none() {
                    if self.champ.is_some() {
                        self.start_champ_stage(now, log);
                    } else if self.settings.as_ref().is_some_and(|s| s.champ.is_some()) {
                        self.create_champ(log);
                    } else {
                        self.start_race(now, log);
                    }
                }
            }
            ClientMsg::ChampReport { race_id, penalty, damage } => {
                let in_stage = self.race.as_ref().is_some_and(|r| r.start.race_id == race_id && r.start.champ.is_some() && r.racers.contains(&id));
                if let (true, Some(ch)) = (in_stage, self.champ.as_mut()) {
                    ch.reports.retain(|(p, _, _)| *p != id);
                    let ok = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
                    ch.reports.push((id, ok(penalty), ok(damage)));
                }
            }
            ClientMsg::EndChamp => {
                if self.leader == Some(id) && self.race.is_none() && self.champ.take().is_some() {
                    log.push("championship closed".into());
                    for i in self.clients.iter_mut().filter_map(|c| c.info.as_mut()) {
                        i.ready = false;
                    }
                    self.champ_dirty = true;
                    self.lobby_dirty = true;
                }
            }
            ClientMsg::Loaded { race_id } => {
                if let Some(r) = self.race.as_mut().filter(|r| r.start.race_id == race_id) {
                    if r.racers.contains(&id) && !r.loaded.contains(&id) {
                        r.loaded.push(id);
                    }
                }
            }
            ClientMsg::State { race_id, snap } => self.relay_state(id, race_id, snap),
            ClientMsg::Finished { race_id, time } => {
                let mut announce = false;
                if let Some(r) = self.race.as_mut().filter(|r| r.start.race_id == race_id && r.go_sent) {
                    if r.racers.contains(&id) && !r.finished.iter().any(|(p, _)| *p == id) && time.is_finite() && time > 0.0 {
                        r.finished.push((id, time));
                        r.first_finish.get_or_insert(now);
                        announce = true;
                    }
                }
                if announce {
                    log.push(format!("player {id} finished in {time:.2}s"));
                    self.broadcast(&ServerMsg::Finished { id, time }, None);
                }
            }
            ClientMsg::LeaveRace { race_id } => {
                if self.race.as_ref().is_some_and(|r| r.start.race_id == race_id) {
                    self.remove_from_race(id);
                    self.broadcast(&ServerMsg::Left { id }, None);
                    self.lobby_dirty = true;
                }
            }
            ClientMsg::Ping { t, rtt_ms } => {
                self.clients[ci].conn.send(&ServerMsg::Pong { t });
                if let Some(i) = self.clients[ci].info.as_mut() {
                    if i.ping_ms.abs_diff(rtt_ms) > 4 {
                        self.lobby_dirty = true;
                    }
                    i.ping_ms = rtt_ms;
                }
            }
        }
    }

    /// Forward a car snapshot to the other racers: UDP where it works, TCP otherwise
    fn relay_state(&mut self, id: PlayerId, race_id: u32, snap: CarSnapshot) {
        let Some(r) = self.race.as_ref().filter(|r| r.start.race_id == race_id && r.racers.contains(&id)) else { return };
        let ids = r.racers.clone();
        let datagram = bincode::serialize(&UdpMsg::Relay { id, snap }).ok();
        for c in self.clients.iter_mut().filter(|c| c.id != id && ids.contains(&c.id)) {
            match (c.udp_addr, &self.udp, &datagram) {
                (Some(a), Some(u), Some(d)) => {
                    let _ = u.send_to(d, a);
                }
                _ => c.conn.send(&ServerMsg::State { id, snap }),
            }
        }
    }

    fn poll_udp(&mut self, now: Instant, log: &mut Vec<String>) {
        let mut buf = [0u8; MAX_DATAGRAM];
        let mut got = Vec::new();
        if let Some(u) = &self.udp {
            while let Ok((n, from)) = u.recv_from(&mut buf) {
                if let Ok(m) = bincode::deserialize::<UdpMsg>(&buf[..n]) {
                    got.push((m, from));
                }
            }
        }
        for (m, from) in got {
            let (id, token) = match &m {
                UdpMsg::Hello { id, token } | UdpMsg::State { id, token, .. } => (*id, *token),
                _ => continue,
            };
            // the token proves the datagram comes from the player on that TCP connection
            let Some(c) = self.clients.iter_mut().find(|c| c.id == id && c.token == token && c.info.is_some()) else { continue };
            c.udp_seen = now;
            if c.udp_addr != Some(from) {
                c.udp_addr = Some(from);
                if let Some(i) = c.info.as_mut() {
                    if !i.udp {
                        log.push(format!("{}: snapshots over UDP ({from})", i.name));
                    }
                    i.udp = true;
                }
                self.lobby_dirty = true;
            }
            match m {
                UdpMsg::Hello { .. } => {
                    if let (Some(u), Ok(d)) = (&self.udp, bincode::serialize(&UdpMsg::Ack)) {
                        let _ = u.send_to(&d, from);
                    }
                }
                UdpMsg::State { race_id, snap, .. } => self.relay_state(id, race_id, snap),
                _ => {}
            }
        }
        // clients whose UDP went quiet (NAT mapping expired, firewall) fall back to TCP
        for c in self.clients.iter_mut() {
            if c.udp_addr.is_some() && now.duration_since(c.udp_seen) > UDP_TIMEOUT {
                c.udp_addr = None;
                if let Some(i) = c.info.as_mut() {
                    i.udp = false;
                    log.push(format!("{}: UDP went quiet, using TCP", i.name));
                }
                self.lobby_dirty = true;
            }
        }
    }

    fn start_race(&mut self, now: Instant, log: &mut Vec<String>) {
        let Some(settings) = self.settings.clone() else { return };
        let grid = self.make_grid();
        if grid.is_empty() {
            return;
        }
        let race_id = self.next_race;
        self.next_race += 1;
        self.launch(RaceStart { race_id, settings, grid, champ: None }, now, log);
    }

    /// Everyone in the lobby, in join order, with told-apart paints
    fn make_grid(&self) -> Vec<GridEntry> {
        let mut grid: Vec<GridEntry> = self.clients.iter().filter_map(|c| c.info.as_ref()).map(|i| GridEntry { id: i.id, name: i.name.clone(), car: i.car, paint: i.paint }).collect();
        // friends who picked the same paint get told apart: later joiners shift to a free colour
        for k in 1..grid.len() {
            let mut p = grid[k].paint;
            let mut guard = 0;
            while grid[..k].iter().any(|g| g.paint == p) && guard < PAINT_COUNT {
                p = (p + 1) % PAINT_COUNT;
                guard += 1;
            }
            grid[k].paint = p;
        }
        grid
    }

    /// Send a race to everyone and run it
    fn launch(&mut self, start: RaceStart, now: Instant, log: &mut Vec<String>) {
        let race_id = start.race_id;
        log.push(format!("race {race_id} starting with {} players", start.grid.len()));
        self.broadcast(&ServerMsg::Start(start.clone()), None);
        let racers = start.grid.iter().map(|g| g.id).collect();
        for c in self.clients.iter_mut() {
            if let Some(i) = c.info.as_mut() {
                i.ready = false;
                i.racing = true;
            }
        }
        self.race = Some(RaceRun { start, racers, loaded: Vec::new(), started_at: now, go_sent: false, finished: Vec::new(), first_finish: None });
        self.lobby_dirty = true;
    }

    fn remove_from_race(&mut self, id: PlayerId) {
        if let Some(r) = self.race.as_mut() {
            r.racers.retain(|p| *p != id);
            r.loaded.retain(|p| *p != id);
        }
        if let Some(i) = self.clients.iter_mut().find(|c| c.id == id).and_then(|c| c.info.as_mut()) {
            i.racing = false;
        }
    }

    fn update_race(&mut self, now: Instant, log: &mut Vec<String>) {
        let Some(r) = self.race.as_mut() else { return };
        if !r.go_sent && (r.racers.iter().all(|p| r.loaded.contains(p)) || now.duration_since(r.started_at) > LOAD_TIMEOUT) {
            r.go_sent = true;
            let msg = ServerMsg::Go { race_id: r.start.race_id, countdown: COUNTDOWN };
            log.push(format!("race {} go", r.start.race_id));
            self.broadcast(&msg, None);
            return;
        }
        let r = self.race.as_ref().unwrap();
        let all_done = r.racers.iter().all(|p| r.finished.iter().any(|(f, _)| f == p));
        let grace = if r.start.champ.is_some() { FINISH_GRACE_CHAMP } else { FINISH_GRACE };
        let grace_over = r.first_finish.is_some_and(|t| now.duration_since(t) > grace);
        let too_long = now.duration_since(r.started_at) > RACE_MAX;
        if (r.go_sent && all_done) || grace_over || too_long || r.racers.is_empty() {
            let mut finished = r.finished.clone();
            finished.sort_by(|a, b| a.1.total_cmp(&b.1));
            let mut results: Vec<(PlayerId, Option<f32>)> = finished.iter().map(|(p, t)| (*p, Some(*t))).collect();
            for g in &r.start.grid {
                if !results.iter().any(|(p, _)| *p == g.id) {
                    results.push((g.id, None));
                }
            }
            let race_id = r.start.race_id;
            log.push(format!("race {race_id} over"));
            if let Some(link) = r.start.champ.clone() {
                let grid: Vec<PlayerId> = r.start.grid.iter().map(|g| g.id).collect();
                self.score_champ_stage(&link, &grid, &finished, log);
            }
            self.race = None;
            for c in self.clients.iter_mut() {
                if let Some(i) = c.info.as_mut() {
                    i.racing = false;
                }
            }
            self.broadcast(&ServerMsg::RaceOver { race_id, results }, None);
            self.lobby_dirty = true;
        }
    }

    // ------------------------------------------------------------ online championship

    /// The leader started the championship the lobby's settings describe: everyone in the
    /// lobby gets a seat (up to MAX_HUMANS), the course car heads out on the first stage
    fn create_champ(&mut self, log: &mut Vec<String>) {
        let Some(settings) = self.settings.clone() else { return };
        let Some(setup) = settings.champ else { return };
        // (the grid's paints: friends who picked the same colour are told apart in the tables)
        let people: Vec<(PlayerId, String, u8)> = self.make_grid().into_iter().take(MAX_HUMANS).map(|g| (g.id, g.name, g.paint)).collect();
        if people.is_empty() {
            return;
        }
        let tier = Tier::ALL[(setup.tier as usize).min(Tier::ALL.len() - 1)];
        let rallies = (setup.rallies as usize).clamp(1, RALLIES);
        let specs = rally_core::vehicle::car_specs();
        let rally_car = |c: u8| specs.get(c as usize).is_some_and(|s| s.class == rally_core::vehicle::CarClass::Rally);
        let car = settings.same_car.filter(|c| rally_car(*c)).unwrap_or(rally_core::campaign_run::REFERENCE_CAR);
        let seed = make_token(people[0].0) % 1_000_000_007;
        let names: Vec<(String, u8)> = people.iter().map(|(_, n, p)| (n.clone(), *p)).collect();
        let season = Championship::new_online(seed, tier, car, &names, rallies, settings.assists.unwrap_or(1));
        let seats = people.iter().map(|(id, name, paint)| ChampSeat { name: name.clone(), paint: *paint, player: Some(*id) }).collect();
        log.push(format!("championship: {} rallies, {} tier, {} people", rallies, tier.name(), people.len()));
        self.champ = Some(ChampRun {
            state: OnlineChamp { season, seats, contact: settings.contact, assists: settings.assists, next_reference: None, last: None, serial: 0 },
            reference_rx: None,
            reports: Vec::new(),
        });
        for i in self.clients.iter_mut().filter_map(|c| c.info.as_mut()) {
            i.ready = false;
        }
        self.start_reference();
        self.champ_dirty = true;
        self.lobby_dirty = true;
    }

    /// Send the course car down the next stage (off-thread); its time sets the rivals' pace
    fn start_reference(&mut self) {
        let quick = self.quick_reference;
        let Some(ch) = self.champ.as_mut() else { return };
        ch.state.next_reference = None;
        ch.reference_rx = None;
        let Some(def) = ch.state.season.current_stage().cloned() else { return };
        let car = ch.state.season.car;
        let (tx, rx) = mpsc::channel();
        if quick {
            let _ = tx.send((def.id.clone(), def.distance_km() * 42.0));
        } else {
            std::thread::spawn(move || {
                let km = def.distance_km();
                let track = std::sync::Arc::new(rally_core::track::Track::generate(&def.params));
                let t = rally_core::campaign_run::reference_run_on(track, car).map(|r| r.time).filter(|t| t.is_finite() && *t > 0.0).unwrap_or(km * 45.0);
                let _ = tx.send((def.id, t));
            });
        }
        ch.reference_rx = Some(rx);
    }

    fn poll_reference(&mut self, log: &mut Vec<String>) {
        let Some(ch) = self.champ.as_mut() else { return };
        let Some(rx) = &ch.reference_rx else { return };
        if let Ok((id, t)) = rx.try_recv() {
            ch.reference_rx = None;
            if let Some(def) = ch.state.season.current_stage().filter(|d| d.id == id) {
                log.push(format!("course car: {} in {:.1}s", def.name, t));
                ch.state.next_reference = Some(t);
                self.champ_dirty = true;
            }
        }
    }

    /// The leader starts the next stage (once the course car is back): an ordinary race on
    /// it, in the season's car, everyone in the lobby on the grid (guests aren't scored)
    fn start_champ_stage(&mut self, now: Instant, log: &mut Vec<String>) {
        let grid = self.make_grid();
        let Some(ch) = self.champ.as_mut() else { return };
        let Some(reference) = ch.state.next_reference else { return };
        let season = &mut ch.state.season;
        let Some(def) = season.current_stage().cloned() else { return };
        if grid.is_empty() {
            return;
        }
        let (rally, stage) = (season.rally as u8, season.stage as u8);
        season.begin_stage(reference);
        ch.reports.clear();
        let seats = grid.iter().map(|g| ch.state.seat_of(g.id).map(|s| s as u8)).collect();
        let settings = RaceSettings { track: def.params.clone(), laps: 1, contact: ch.state.contact, assists: ch.state.assists, same_car: Some(ch.state.season.car), message: None, champ: None };
        log.push(format!("championship: rally {} stage {} - {}", rally + 1, stage + 1, def.name));
        let race_id = self.next_race;
        self.next_race += 1;
        self.champ_dirty = true;
        self.launch(RaceStart { race_id, settings, grid, champ: Some(ChampLink { rally, stage, seats, reference }) }, now, log);
    }

    /// A championship stage is over: score it for everyone (a seat nobody drove, or a DNF,
    /// is retiring from the rally), then on to the next stage (or rally) and its course car
    fn score_champ_stage(&mut self, link: &ChampLink, grid: &[PlayerId], finished: &[(PlayerId, f32)], log: &mut Vec<String>) {
        let Some(ch) = self.champ.as_mut() else { return };
        let season = &mut ch.state.season;
        if season.rally != link.rally as usize || season.stage != link.stage as usize || !season.in_stage {
            return;
        }
        let runs: Vec<HumanRun> = (0..season.humans)
            .map(|h| {
                let Some(id) = link.seats.iter().position(|s| *s == Some(h as u8)).and_then(|gi| grid.get(gi).copied()) else { return HumanRun::DNF };
                let Some(&(_, time)) = finished.iter().find(|(p, _)| *p == id) else { return HumanRun::DNF };
                let (penalty, damage) = ch.reports.iter().find(|(p, _, _)| *p == id).map_or((0.0, 0.0), |r| (r.1, r.2));
                HumanRun { time: Some(time), penalty, damage }
            })
            .collect();
        season.finish_stage_online(&runs);
        ch.state.last = Some((link.rally, link.stage));
        ch.state.serial += 1;
        let r = link.rally as usize;
        if season.rally_done() {
            let winner = season.rally_order(r).first().map(|(i, _)| season.drivers[*i].name.clone()).unwrap_or_default();
            log.push(format!("championship: {} won by {winner}", season.rallies[r].name));
            season.next_rally();
        }
        if season.season_over() {
            let champion = season.standings().first().map(|(i, _)| season.drivers[*i].name.clone()).unwrap_or_default();
            log.push(format!("championship over: {champion} is the champion"));
        }
        ch.reports.clear();
        self.start_reference();
        self.champ_dirty = true;
    }

    fn send_lobby(&mut self) {
        let players: Vec<PlayerInfo> = self.clients.iter().filter_map(|c| c.info.clone()).collect();
        let msg = ServerMsg::Lobby { players, leader: self.leader.unwrap_or(0), settings: self.settings.clone(), race_running: self.race.is_some() };
        self.broadcast(&msg, None);
    }

    fn broadcast(&mut self, msg: &ServerMsg, except: Option<PlayerId>) {
        for c in self.clients.iter_mut().filter(|c| c.info.is_some() && Some(c.id) != except) {
            c.conn.send(msg);
        }
    }
}

fn clean_name(name: &str, id: PlayerId) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(16).collect();
    let n = n.trim().to_string();
    if n.is_empty() { format!("Racer {id}") } else { n }
}

/// Unguessable-enough per-connection token (std only: RandomState is seeded from the OS)
fn make_token(id: PlayerId) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u8(id);
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish() | 1
}
