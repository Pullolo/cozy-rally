# Event races, checkpoint moments, Poland + Philippines biomes, paste in text fields

**Status (2026-11-30):** all phases (0-6) are built and released as 0.7.0. Phase 4: Into the
Sunset (Coast, sunset look, EventKind::Together with medals by share of the drive within 30 m,
AI partner on your car at full skill, sky cutaway, finish orbit). Phase 5/6: Poland and
Philippines biomes (plus a circuit each), Race to the Church moved to Poland, Wianki Night,
Fiesta Run, Simbahan Run, Monsoon Dash; campfires light the night. Earlier: Phases 0-3 are built on branch `ccr-a68fb0da-ohte1v` (paste, Event races
+ Race to the Church, postcards + fireworks words, online event races; PROTOCOL_VERSION 10).
Changes from the plan while building: the gate penalty is +10 s and the medal allowance 6 s per
gate (a stop costs ~6 s, so stopping must be the fast line too); oak avenues were added along the
church run; mid-race cutaways wait for an untimed event (Phase 4), timed events use postcards; the
UI font (Fredoka) lacks ą ć ę ń ś ź ż and ♥ (the fireworks' own dot font has them), a follow-up.
Not yet checked: the APK build and the phone (needs the Windows/WSL setup).

Implementation plan, written 2026-11-29 against `main` at v0.6.0 (e49e1a8). Nothing here is
built yet. Phases are ordered so each one ships on its own and leaves `main` releasable.

## Goals

1. **Event races**: a new single-player menu with an *Event of the day* plus a list of all
   events. Events are hand-made specials: a fixed, hand-picked road, a goal, a look and set pieces
   (Race to the Church, Into the Sunset, ...).
2. **Online**: the leader picks **Rally / Circuit / Event** when setting the race.
3. **Checkpoint moments**: at chosen checkpoints the game shows something: a camera cut to a
   landmark, or fireworks in the sky that write a word ("TAK!", "KOCHAM CIĘ", "MAHAL KITA", or
   a custom message).
4. **Two new biomes**, Poland and the Philippines, usable everywhere (quick race, online,
   circuits, events), not just in events.
5. **Paste** into text fields (server address, name, event message): Ctrl+V on PC and a Paste
   button that works on phones.

Non-goals: open world or road networks, online leaderboards, new physics.

## What already exists (and gets reused)

| Need | Already in the code |
|---|---|
| Named, fixed tracks | `rally_core::circuits::CircuitDef` (id, name, blurb, `TrackParams` with a fixed seed) |
| A to B stages | `LayoutKind` stage routes, `COZY_ROUTE=stage` |
| Medals, best times, ghosts | `campaign.rs` `EventKind::{TimeTrial, Race}`, `campaign_mode.rs` `record_finish` / `medal_times` / leaderboard, `ghost.rs` |
| Sunset light | `scene.rs` `TimeOfDay::Golden` (now picked by seed hash on 33% of tracks; `COZY_TOD=golden`) |
| Cinematic cameras | `cinematic.rs` (orbit, trackside, drone, dip-to-cream), `RaceSession::cam_override` |
| Checkpoint events | `RaceEvent::Checkpoint { car }` in the `WorldEvent` stream |
| Glowing particles | `fx` `Shape::Glow / Spark / Star / Twinkle` (unlit), `MAX_PARTICLES = 4000` |
| Second 3D view | split-screen viewports |
| Clipboard | miniquad 0.4 `window::clipboard_get()`: Windows, X11/Wayland, and Android (calls `getClipboardText`, which `android/java/MainActivity.java.in` already has) |
| Online race setup | `RaceSettings { track, laps, contact, assists, same_car }` sent to every client |

## Naming

The campaign already uses "event" in code (`EventKind`, `COZY_CAMPAIGN_STAGE=<event id>`). To
avoid confusion, the new things are called **specials** in code (`special.rs`, `SpecialDef`)
and **Event races** in the UI. Players only ever see "Event races".

---

## Phase 0: Paste in text fields (small, ships first)

**Why first:** independent, tiny, and useful right away for typing the server IP on the phone.

Changes:
- Move `text_field` from `online.rs` into `ui.rs` as a shared widget (the event message field in
  Phase 3 needs it too). Keep the signature; `online.rs` calls `ui::text_field`.
- While a field is being edited:
  - **Ctrl+V / Cmd+V / Shift+Insert** pastes `macroquad::miniquad::window::clipboard_get()`.
  - A small **Paste** pill sits at the right end of the field while it's active. It's needed on
    phones: tapping it pastes, with the same code on every platform.
- `fn sanitize_paste(raw: &str, max: usize) -> String` (pure, unit-tested): keep the first
  line, trim, drop control characters, cut to `max` characters.
- Server field only: also strip `http://` / `https://` and a trailing `/`. A link like
  `http://192.168.1.20:27420/` pasted from a chat app becomes `192.168.1.20:27420`.
- Small extra: in the lobby, a **Copy address** button for the host (`clipboard_set`) so it
  can be sent to friends.

Android notes: Android 10+ only lets the app read the clipboard while it has focus (it does
when you tap Paste). Android 12+ shows a system "pasted" toast, which is expected. Also check
that pasting from the keyboard's own clipboard strip (Gboard) reaches the game through the
custom InputConnection.

Tests: unit tests for `sanitize_paste`. PC: copy an IP, Ctrl+V. Phone: copy an IP in a
messenger, tap Paste, connect.

---

## Phase 1: Specials framework + Event races screen + first event

### 1.1 Core data: `crates/rally_core/src/special.rs` (new)

```rust
pub struct SpecialDef {
    pub id: &'static str,            // stable: saves and online key on it, e.g. "sp-church-run"
    pub name: &'static str,          // "Race to the Church"
    pub blurb: &'static str,
    pub params: TrackParams,         // hand-picked seed, biome, stage/loop, weather
    pub goal: SpecialGoal,
    pub look: SpecialLook,           // time of day override, palette tweaks
    pub car: CarRule,                // Free | Fixed(car id) | Dressing(Dressing::Wedding)
    pub set_pieces: Vec<SetPiece>,   // church at the finish, gates, landmarks
    pub moments: Vec<Moment>,        // Phase 2
    pub daily: bool,                 // can be the event of the day
}

pub enum SpecialGoal {
    TimeTrial { medals: MedalTimes },             // speedrun with bronze..platinum
    Race { rivals: u8, skill: f32 },              // like campaign races
    Together { radius_m: f32, gold_share: f32 },  // co-op: time spent near your partner (Phase 4)
    Ceremony { bells_at: f32 },                   // soft clock: arrive before the bells; late = funny ending, never a fail
}

pub struct SetPiece { pub kind: PropKind, pub s: f32 /* metres along the road */, pub side: f32 /* m from centre, signed */, pub yaw: f32, pub scale: f32, pub clear_radius: f32 }
```

- `pub fn specials() -> Vec<SpecialDef>`, `find_special(id)`, like `circuits.rs`.
- `pub fn apply(track: &mut Track, def: &SpecialDef)` places the set pieces as normal
  `Track::props` and **removes procedural props inside each `clear_radius`** (no tree inside
  the church). This runs right after `Track::generate` **everywhere** a special's track is
  built: game, `track_preview.rs`, the headless examples, and every online client. That keeps
  physics, rendering and all clients identical.
- **Brama gates** (Polish wedding gate: villagers hold a ribbon across the road; the couple
  stops and "pays" with sweets to pass): `SetPiece` of kind `WeddingGate` on the road, plus a
  small pure runtime, `SpecialRun`:
  - Your car must drop below ~2 m/s inside the gate zone. Then the ribbon drops, villagers cheer,
    and sweets fly as confetti.
  - Driving through without stopping: the ribbon snaps, a cute "Rude!" toast, **+3 s** to the
    time. That keeps speedruns honest.
  - `SpecialRun` is pure Rust in rally_core, so `examples/specials.rs` can test it headless. The
    adjusted time is used for medals offline and in `ClientMsg::Finished` online.

### 1.2 Event of the day

- `pub fn daily(day: u32) -> (SpecialId, variation)`. `day` = whole days since 2026-01-01
  **at 00:00 UTC** (01:00 in Poland in winter, 08:00 in the Philippines), so players in both
  countries always see the same daily event. (Open question: confirm the boundary.)
- The variation is a deterministic hash of the day. It changes the weather, the time of day
  where the event allows it, and the paint. The road stays the hand-picked one, so medals stay
  fair.
- Saves: best time and medal per special id (reuse the campaign progress format and files under
  `data_dir()/specials`), plus "daily done" per day number for a small streak counter
  ("3 days in a row").

### 1.3 Event races screen (`crates/rally_game/src/special_screens.rs`, new)

- Title menu: a new **Event races** button between Quick race and Split-screen. The title column
  already shrinks to fit; check it on the phone (1600x720 with `COZY_TOUCH=1`).
- `Screen::Specials`:
  - A big **Event of the day** card at the top: name, blurb, small track map (reuse the
    `track_preview` map card), medal targets, your best, and a countdown to the next one.
  - Below it, a scrollable list of every event with its medal.
  - Pick → car screen if `CarRule::Free`, otherwise straight to `Loading`.
- `GameMode::Special(id)` in `gameplay.rs`, handled like `GameMode::Campaign`: HUD shows the
  medal targets (reuse `campaign_mode::draw_hud`), results show the medal and the ghost.
- Test hooks: `COZY_SCREEN=specials`, `COZY_SPECIAL=<id>` (start that event),
  `COZY_DAY=<n>` (pretend it's day n).

### 1.4 Wedding dressing (instead of a whole new car)

A **dressing** is decoration on any existing car, with no new physics or car id:
- White ribbons on the bonnet and a bow.
- Tin cans on strings behind the car. They swing with a cheap pendulum per can, render only,
  and rattle in the audio.
- A "JUST MARRIED" plate, using the dot font from Phase 2.

Lives in `models/car.rs` (an extra mesh layer) plus `CarRule::Dressing`. A real wedding-car
model can come later if wanted.

### 1.5 New props (models in `models/props.rs`, kinds in `track.rs` `PropKind`)

- `Church`: white stone church with a bell tower. Variant 0 = Polish brick and white, variant 1
  = Philippine baroque (Phase 6).
- `WeddingGate`: two villagers, a ribbon, a basket of sweets.
- `Guests`: a crowd of spectators in their Sunday best, holding flowers. Reuse the `Spectator`
  model with new colours.

Append new `PropKind` variants **at the end** so existing prop ids stay stable.

### 1.6 First event: **Race to the Church**

- On Meadow (oaks, flowers, cottages) until the Poland biome exists (Phase 5), then it moves
  there.
- Stage A to B, ~3–5 km, relaxed difficulty, sunny. Wedding dressing. 1–2 brama gates. The
  church with guests and bunting at the finish.
- Finish: church bells, petal confetti, and the results orbit camera framing the car in front of
  the church.
- **Picking the road:** a small tool (`examples/special_scout.rs`) renders N seeds via the
  screenshot hooks. I put the best 5 in front of the user, who picks one. That seed is then
  fixed in the def.
- Medal times from AI runs, the same way the campaign sets references.

### Phase 1 checks

- `examples/specials.rs` (new, like `circuit_season.rs`): AI drives every special.
  - Must finish, with `DNF 0 NaN 0`.
  - Asserts every set piece stays off the road (distance from the centre line > half width + 1
    m), except gates, which must be on it.
  - Checks `SpecialRun` gate penalties.
- The usual CLAUDE.md checklist: build, tests, `sim`, APK build, phone fps, touch layout PNGs.

---

## Phase 2: Checkpoint moments (landmark cut, fireworks words)

### 2.1 Data

```rust
pub struct Moment {
    pub at: MomentAt,          // Checkpoint(k) | Distance(s) | Finish
    pub show: MomentShow,
    pub style: MomentStyle,
    pub once: bool,
}
pub enum MomentShow {
    Landmark { piece: usize, caption: &'static str },     // camera goes to set piece #piece
    Fireworks { text: MomentText, colours: Palette },      // words in the sky
    Sky { caption: &'static str },                         // camera tilts up: sunset, aurora, stars
}
pub enum MomentText { Fixed(&'static str), Custom }        // Custom = the player's own message
pub enum MomentStyle { Postcard, Cutaway }
```

Checkpoints are evenly spaced along the track (`Track::checkpoints`). `Distance(s)` lets a moment
sit exactly where the landmark is.

### 2.2 How it looks without making you crash

Driving continues during a moment, so there are two styles:
- **Postcard:** a framed inset view (a second 3D viewport, the same path split-screen uses) for
  ~4 s with a caption ("Wawel Hill", "Paoay Church"). Your own view keeps running.
  - Placed top centre-left, **not** in the top-right row (pause, speedo, timer) or the bottom
    corners (touch controls).
  - Safe in timed events and online. On phones it renders at half resolution.
- **Cutaway:** a full-screen camera cut, with letterbox bars, to the landmark or the sky for
  ~3 s, then a soft dip back to the chase camera.
  - Single-player: the race **pauses** during the cutaway (the clock too), so it never costs
    time.
  - Online (the clock can't pause): your car is put on **autopilot** for those seconds. The
    local controller switches to AI temporarily (`Controller::Ai`, gentle skill) and gives the
    wheel back with a "your car" chime. Only allowed in untimed or co-op events. Timed events
    always use Postcard.
- Setting: **Checkpoint moments: Full / Postcard only / Off**, saved in settings. It's a
  single-viewport feature: in split-screen it falls back to Postcard per viewport, or Off.

### 2.3 Fireworks that write words (`crates/rally_game/src/fx/fireworks.rs`, new)

- **Dot font** (`crates/rally_game/src/dotfont.rs`, new): a 5x7 dot-matrix font in code for
  A–Z, 0–9, `! ? . , ' ♥ ★`.
  - Plus the letters needed for Polish (`Ą Ć Ę Ł Ń Ó Ś Ź Ż`) and Filipino (`Ñ`). Lower case
    maps to upper case.
  - `fn layout(text) -> Vec<Vec2>` returns dot positions, centred. Up to 2 lines of 14
    characters.
  - Also used for the "JUST MARRIED" plate and finish banners (dots as little 3D boxes).
- **Show:**
  1. 3–6 shells rise with spark trails and burst.
  2. Each burst's glow particles **fly to the letter dots**, eased over ~0.8 s.
  3. The word holds for ~1.5 s with a twinkle.
  4. Then the dots fall with gravity, fade and leave a little smoke.
  - A final ring of plain bursts closes the show.
- **Placement:** a vertical plane ~120 m ahead along the road and ~45 m up, facing the
  approaching car, ~40 m wide. The cutaway camera frames it exactly. In postcard style the plane
  faces the inset camera.
- **Budget:** about 35 dots per letter on average, so ~400 particles for 12 letters plus trails,
  well under `MAX_PARTICLES`. Uses `Prio::Burst`.
- **Daylight:** unlit glow is weak in full sun. Fireworks are brightest in Golden and Night,
  so events with fireworks set those looks. A daytime alternative (a small biplane skywriting in
  smoke `Puff`s along the dot path) is a later extra.
- **Sound:** a launch whistle, booms with distance delay and crackle, synthesised like the other
  sounds in `audio/synth`.
- Test hooks: `COZY_MOMENT=<k>` triggers moment k 2 s after the start;
  `COZY_FIREWORKS="KOCHAM CIĘ"` shows a word over any race. **Look at the PNGs.**

---

## Phase 3: Online event races

- `rally_net/src/protocol.rs`: `RaceSettings` gets
  `special: Option<SpecialSettings { id: String, day: Option<u32>, message: Option<String> }>`.
  **Bump `PROTOCOL_VERSION`.** bincode has no field defaults, so old and new builds must not
  talk; game and server ship together.
- The server stays generic: it only stores and relays settings. Clients rebuild the def from
  the id via `find_special` and run `special::apply`. A client that doesn't know the id is
  refused with "Update the game".
- `setup_for_online`: the Discipline selector becomes **Rally / Circuit / Event**.
  - Event shows the event list (with "Event of the day" on top), and rules where they make
    sense (contact on/off).
  - Plus a **Message** text field (with Paste) for events whose fireworks show a custom word.
  - Sanitised: 2 x 14 characters, dot-font glyphs only, the leader's text only.
- Co-op events (`Together`):
  - The results screen shows **one team result**: arrival of the last car, and how much of the
    drive you spent together.
  - Each client works out "together" from its own car and the snapshots it receives. Close
    enough for a cozy meter; no new server logic.
- `Finished` reports the gate-adjusted time.
- Test: `rally_net/tests/lobby_race.rs` gets a case with an event race. Then the CLAUDE.md
  PC + phone online test, running Race to the Church online.

---

## Phase 4: Into the Sunset (sunset look, togetherness, AI partner)

- **Look:** `TrackParams` gets `tod: Option<TimeOfDayOverride>` (`#[serde(default)]`), so specials
  can force Golden. Plus a new **Sunset** grade: lower sun, pinker sky, longer shadows, warm fog.
  - Optional for stages: the sun sinks as you progress, keyed by position like
    `StageConditions`. At the finish it touches the horizon and fireflies start.
  - Changes `TrackParams`, so it's part of the Phase 3 protocol bump if they ship together.
    Otherwise bump again.
- **Togetherness meter:** when your car is within `radius_m` of your partner, small hearts float
  between the cars (fx `Glow` + a heart shape) and a meter fills on the HUD. The result is the
  share of the drive spent together. It's a soft goal: gold at, say, 70%.
- **Solo version:** an **AI partner** drives beside you. `ai.rs` gets a "pace to car" mode: its
  speed is adjusted by the gap to the player (eases off when ahead, catches up when behind). It
  never competes and isn't shown as a rival in the results.
- **Finish:** a viewpoint pull-off. Both cars stop, and the camera orbits them against the sunset
  (cinematic orbit around the midpoint of the two cars). Optional fireworks message.
- Event: **Into the Sunset**, on the coast or the meadow, untimed, Cutaway moments allowed.

---

## Phase 5: Poland biome (`Biome::Poland`, index 8)

Adding a biome follows how Taiga was added. Append at the end of `ALL_BIOMES` so saved
indices stay valid; `COZY_BIOME=8`.

- **Palette** (`biome.rs` `BiomeStyle`): summer, golden wheat, deep green linden and oak, blue
  sky with big white clouds.
- **Roads:** narrow tarmac country lanes, with gravel farm tracks for rally.
- **Terrain:** gently rolling fields with tree-lined avenues. Distant mountains on the horizon in
  the Tatra mood (the existing far-hills mesh with snow caps).
- **Props:**
  - Tall oak and linden avenues (a taller `Tree` variant).
  - Golden wheat fields with poppies and cornflowers (`Flowers` colour variants).
  - Storks on a nest atop a pole, sometimes flying (an ambient bird like `Gull`).
  - *Kapliczka* wayside shrines.
  - Zalipie-style white cottages painted with flowers (a `Cottage` variant with painted vertex
    colours).
  - Wooden highlander houses in the Zakopane style, haystacks, wooden fences, a stone well.
  - Sunflowers by the houses.
- **Weather default:** sunny summer, sometimes a short warm rain.
- **Ambient:** butterflies, a cuckoo or storks clattering in the audio.
- **Events:**
  - Move **Race to the Church** here (brick-and-white church variant).
  - New **Wianki Night**: a midsummer night drive (Noc Kupały) along a river with flower wreaths
    and candles floating on the water, plus fireflies.
- Circuits: one Poland circuit in `circuits()` with a new stable id.

## Phase 6: Philippines biome (`Biome::Philippines`, index 9)

- **Palette:** tropical, saturated greens, turquoise sea in the distance, warm humid haze.
- **Roads:** provincial concrete or tarmac roads, red-dirt tracks for rally.
- **Props:**
  - Coconut palms (`Palm` exists), banana plants, mango trees.
  - *Bahay kubo* nipa huts on stilts, carabao in the fields.
  - Parked jeepneys in bright colours, tricycles, a sari-sari store.
  - *Banderitas* (fiesta bunting: a `Bunting` variant with many colours), sampaguita bushes.
  - Rice paddies: flat green fields with water shine, reusing standing-water rendering.
- **Set piece:** baroque church, the `Church` variant 1, in white-grey coral-stone style with
  buttresses.
- **Weather default:** sunny with tropical showers; `Downpour` works for monsoon.
- **Events:**
  - **Fiesta Run**: a race through a town under banderitas.
  - **Monsoon Dash**: get home before the timed downpour.
  - A Philippine version of the church run.
- **Rice terraces (last, hardest):** terraces change the terrain shape. Off-road terrain heights
  are snapped into steps with flat water-filled tops and green walls, in zones away from the
  road. Do it after everything else works.
  - Placeholder until then: stepped hills in the far-hills mesh only.

Cultural accuracy: the user is the reference. Phase 5 and 6 screenshots go to them for "does
this feel like home?" before release.

---

## Event list (first set)

| Id | Name | Biome | Goal | Moments |
|---|---|---|---|---|
| `sp-church-run` | Race to the Church | Meadow, then Poland | TimeTrial with brama gates | Landmark postcard of the church at CP 2, fireworks "TAK!" at the finish |
| `sp-sunset` | Into the Sunset | Coast | Together (AI partner solo) | Sky cutaway at the halfway point, custom-message fireworks at the finish |
| `sp-wianki` | Wianki Night | Poland | Ceremony (reach the river before midnight) | Wreaths on the river, fireworks "KOCHAM CIĘ" |
| `sp-fiesta` | Fiesta Run | Philippines | Race (3 rivals) | Banderitas street postcard, fireworks "MABUHAY!" |
| `sp-monsoon` | Monsoon Dash | Philippines | TimeTrial vs incoming downpour | Sky cutaway as the clouds arrive |
| `sp-simbahan` | Simbahan Run | Philippines | TimeTrial | Baroque church postcard, fireworks "MAHAL KITA" |

Words: *Tak* = yes (Polish), *Kocham cię* = I love you (Polish), *Mahal kita* = I love you
(Tagalog), *Mabuhay* = long live / welcome (Filipino), *simbahan* = church (Tagalog). The user
should check these.

---

## Files touched (summary)

New:
- `rally_core/src/special.rs`, `rally_core/examples/specials.rs`, `rally_core/examples/special_scout.rs`
- `rally_game/src/special_screens.rs`, `rally_game/src/dotfont.rs`, `rally_game/src/fx/fireworks.rs`, `rally_game/src/moments.rs`

Changed:
- `rally_core`:
  - `track.rs`: new `PropKind`s, prop clearing helper, biome prop tables.
  - `biome.rs`: two biomes.
  - `ai.rs`: pace-to-car mode.
  - `lib.rs`.
- `rally_game`:
  - `main.rs`: `Screen::Specials`, title button, online Event discipline. A shared file, so keep
    the change minimal.
  - `gameplay.rs`: `GameMode::Special`.
  - `ui.rs`: shared `text_field` with paste.
  - `online.rs`: uses `ui::text_field`, message field, Copy address button.
  - `game.rs`: moment hooks, second viewport for postcards.
  - `cinematic.rs`: shots for landmark, sky and two cars.
  - `models/props.rs`, `models/car.rs` (dressing), `render/scene.rs` (Sunset grade, biome
    looks), `hud.rs` (togetherness meter, gate toasts), `audio/` (bells, fireworks, cans),
    `settings.rs` (moments setting), `track_preview.rs` (`special::apply`).
- `rally_net`: `protocol.rs` (`RaceSettings.special`, `PROTOCOL_VERSION` bump), `tests/lobby_race.rs`.
- Docs: `ARCHITECTURE.md` (new modules and hooks), `CLAUDE.md` (new checks: `specials`
  example), release notes.

## Releases

- **0.6.1:** Phase 0 (paste). Small, safe, useful now.
- **0.7.0:** Phases 1–3. Event races, the church run, moments with fireworks, online events.
  Protocol bump, so ship game and server together.
- **0.8.0:** Phase 4 + Phase 5 (sunset, Poland).
- **0.9.0:** Phase 6 (Philippines), rice terraces when ready.

## Risks

- **Phone performance:** the postcard inset is a second 3D render. Mitigate with half
  resolution, fewer props, and Off on Low if it costs more than ~10% fps (check the `perf:`
  line).
- **Fireworks in daylight** look weak. Events with fireworks use Golden or Night, and the
  biplane skywriting is the daytime option later.
- **Set pieces vs procedural terrain:** a church needs flat ground. `apply` can flatten a
  small pad on the heightfield (both physics and mesh read the same heightfield). Hand-picking
  seeds avoids the worst cases.
- **Protocol bumps** split players on old builds. Batch protocol changes per release.

## Open questions for the user

1. Menu: **Event races** as its own title-menu button (planned), or a third option next to Rally
   / Circuit inside Quick race?
2. Daily event boundary at **00:00 UTC** (= 01:00 Poland, 08:00 Philippines in winter): OK?
3. **Wedding dressing on any car** (planned) or a dedicated wedding-car model?
4. Should the custom fireworks message be settable in single player too, e.g. a Message field on
   the event card? (Planned: yes.)
5. Postcard placement: top centre-left OK on the phone, given the camera cutout on the left
   edge?
6. Check the Polish and Tagalog words and the landmark list for the two biomes.
