//! Wire protocol shared by the game client and `rally_server`.
//!
//! Transport: one TCP connection per player (TCP_NODELAY) for lobby/control messages, every
//! message a length-prefixed bincode frame (`u32` little-endian length, then the payload).
//! The ~30 Hz car snapshots go over UDP on the same port number (one bincode `UdpMsg` per
//! datagram): a lost snapshot is simply replaced by the next one instead of stalling the stream
//! like TCP would. The client proves who it is with the `udp_token` from `Welcome`; until the
//! server acknowledges its UDP hello (or if UDP is blocked by a firewall) snapshots fall back to
//! the TCP connection, so a race always works.
//!
//! Model: every client simulates its OWN car authoritatively and streams snapshots (state +
//! inputs). Other clients simulate remote cars locally with the received inputs and softly pull
//! them toward the received state (see `sync.rs`). The server is a relay with lobby and race
//! bookkeeping: grid, synchronised start, official finish times.
//!
//! Online championships: the leader sets one up (`RaceSettings::champ`) and starts it; the
//! server then owns the season (`OnlineChamp`, sent to everyone whenever it changes): the
//! lobby's players become its people (`ChampSeat`), rivals fill the field, the server's course
//! car times each stage (the rivals' yardstick) and every stage is an ordinary race
//! (`RaceStart::champ`) whose finish times, penalties and damage (`ClientMsg::ChampReport`)
//! the server scores with `Championship::finish_stage_online`.
use rally_core::championship::Championship;
use rally_core::track::TrackParams;
use serde::{Deserialize, Serialize};

/// Bump whenever a message layout changes; mismatching clients are refused with a clear reason.
/// 9: TrackParams::special (event races); 10: RaceSettings::message; 12: Biome::Croatia;
/// 13: Biome::BirchForest; 14: online championships; 15: more scenery in the Philippine biomes
/// (same track, new solid props)
pub const PROTOCOL_VERSION: u32 = 15;
pub const DEFAULT_PORT: u16 = 27420;
pub const MAX_PLAYERS: usize = 4;
/// Snapshot send rate per client
pub const SNAPSHOT_HZ: f32 = 30.0;
/// Largest accepted frame (bytes; a whole online championship is ~10-20 KB)
pub const MAX_FRAME: usize = 256 * 1024;
/// Countdown length sent with `Go` (seconds)
pub const COUNTDOWN: f32 = 4.0;

pub type PlayerId = u8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerInfo {
    pub id: PlayerId,
    pub name: String,
    pub car: u8,
    pub paint: u8,
    pub ready: bool,
    pub ping_ms: u16,
    /// Still driving the current race (joined the lobby mid-race = false)
    pub racing: bool,
    /// Snapshots reach this player over UDP (false = TCP fallback)
    pub udp: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaceSettings {
    pub track: TrackParams,
    pub laps: u32,
    /// Cars collide with each other (false = ghosts: never unfair with lag)
    pub contact: bool,
    /// Assist preset everyone races with (index: Cozy, Normal, Sport, Sim); None = each
    /// player's own setting
    pub assists: Option<u8>,
    /// Everyone drives this car id (paint stays free); None = free choice
    pub same_car: Option<u8>,
    /// Event races: the leader's fireworks message, written in the sky at the finish for
    /// everyone (None = each player's own, else the event's word)
    pub message: Option<String>,
    /// An online championship instead of one race (`track` and `laps` unused; `same_car` is
    /// the season's car)
    pub champ: Option<ChampSetup>,
}

/// The online championship the leader sets up: the lobby's players become its people, the
/// invented rivals fill the rest of the field
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChampSetup {
    /// rally_core::championship::Tier index (0 Junior, 1 Pro, 2 Legend)
    pub tier: u8,
    /// Rallies in the season (rally_core::championship::ONLINE_RALLIES)
    pub rallies: u8,
}

/// A person's place in the online championship (season driver index = seat index)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChampSeat {
    pub name: String,
    pub paint: u8,
    /// Who drives it now (None = away: rejoining with the same name takes it back)
    pub player: Option<PlayerId>,
}

/// The online championship as the server runs it (sent whenever it changes)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OnlineChamp {
    /// Rules, calendar, rivals, results, each person's damage (`season.damages`)
    pub season: Championship,
    pub seats: Vec<ChampSeat>,
    pub contact: bool,
    /// Assist preset everyone drives with (None = each player's own)
    pub assists: Option<u8>,
    /// The course car's time on the next stage (None = still driving it: the stage can start
    /// once it is in)
    pub next_reference: Option<f32>,
    /// The stage last driven (rally, stage), for the result screens
    pub last: Option<(u8, u8)>,
    /// Counts the stages scored (clients notice fresh results)
    pub serial: u32,
}

impl OnlineChamp {
    /// The seat (= season driver index) player `id` drives, if any
    pub fn seat_of(&self, id: PlayerId) -> Option<usize> {
        self.seats.iter().position(|s| s.player == Some(id))
    }
}

/// `RaceStart::champ`: this race is a stage of the online championship
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChampLink {
    pub rally: u8,
    pub stage: u8,
    /// Season driver index per grid entry (None = a guest driving along, not scored)
    pub seats: Vec<Option<u8>>,
    /// The course car's time (the rivals' yardstick)
    pub reference: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridEntry {
    pub id: PlayerId,
    pub name: String,
    pub car: u8,
    pub paint: u8,
}

/// Sent to everyone when the leader starts a race. `grid` order == car slot order in `World`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaceStart {
    pub race_id: u32,
    pub settings: RaceSettings,
    pub grid: Vec<GridEntry>,
    /// A stage of the online championship
    pub champ: Option<ChampLink>,
}

/// A car's state at the sender's race clock. Positions are world metres.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CarSnapshot {
    /// Sender's local race session time (seconds, monotonic; not the race clock)
    pub t: f32,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub vel: [f32; 3],
    pub ang_vel: [f32; 3],
    pub throttle: f32,
    pub brake: f32,
    pub steer: f32,
    pub handbrake: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello { version: u32, name: String, car: u8, paint: u8 },
    SetCar { car: u8, paint: u8 },
    SetReady(bool),
    /// Leader only: race settings shown in the lobby
    SetSettings(RaceSettings),
    /// Leader only: start the race (or the championship the settings describe, or its next
    /// stage once the course car has driven it)
    StartRace,
    /// Track built, waiting at the line
    Loaded { race_id: u32 },
    State { race_id: u32, snap: CarSnapshot },
    Finished { race_id: u32, time: f32 },
    /// Quit the current race (stay in the lobby)
    LeaveRace { race_id: u32 },
    Ping { t: f64, rtt_ms: u16 },
    /// Championship stage: my penalty seconds (already in the `Finished` time) and the damage
    /// I took; sent just before `Finished`
    ChampReport { race_id: u32, penalty: f32, damage: f32 },
    /// Leader only: close the online championship (back to single races)
    EndChamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome { id: PlayerId, server_name: String, udp_token: u64 },
    Refused { reason: String },
    Lobby { players: Vec<PlayerInfo>, leader: PlayerId, settings: Option<RaceSettings>, race_running: bool },
    Start(RaceStart),
    /// Everyone is loaded (or the load timeout passed): begin the countdown now
    Go { race_id: u32, countdown: f32 },
    State { id: PlayerId, snap: CarSnapshot },
    /// Official finish time of a player
    Finished { id: PlayerId, time: f32 },
    /// A player disconnected or quit the race
    Left { id: PlayerId },
    /// Final official results: (id, finish time or None = did not finish), finish order first
    RaceOver { race_id: u32, results: Vec<(PlayerId, Option<f32>)> },
    Pong { t: f64 },
    /// The online championship changed (None = there is none)
    Champ(Option<Box<OnlineChamp>>),
}

/// One UDP datagram (bincode, no framing). Snapshots only; everything else stays on TCP.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UdpMsg {
    /// client -> server: register / keep the NAT mapping open (sent every few seconds)
    Hello { id: PlayerId, token: u64 },
    /// server -> client: hello accepted, snapshots may use UDP
    Ack,
    /// client -> server: my car
    State { id: PlayerId, token: u64, race_id: u32, snap: CarSnapshot },
    /// server -> client: another player's car
    Relay { id: PlayerId, snap: CarSnapshot },
}

/// Largest datagram we send or accept (snapshots are ~90 bytes)
pub const MAX_DATAGRAM: usize = 1200;
