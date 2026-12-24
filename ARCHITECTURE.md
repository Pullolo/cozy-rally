# Cozy Rally — architecture & contributor guide

Cozy, pretty, procedural rally racing in Rust. Targets: **Windows PC** (native build, or
cross-compiled from Linux with `x86_64-pc-windows-gnu`) and **Android** (sideload APK, see
`android/README.md`), built from one code base on `main`. PC and phones play online together
through `rally_server` (Windows or Linux). Workflow, phone testing and releases: `CLAUDE.md`.
Keep code portable (no Windows-only
APIs, GLSL `#version 100`, u16 index buffers); anything platform-specific goes in
`rally_game/src/platform/` behind `cfg(target_os = ...)`.

**Art direction: cozy and super pretty.** Soft pastel palettes, warm sun, gentle fog, low-poly
flat-shaded shapes with rounded silhouettes, lots of small life (flowers, critters, bunting,
spectators cheering). Nothing harsh, nothing grimy. Everything (models, sounds, music) is
generated **in code** — no asset files unless absolutely necessary.

## Workspace

```
crates/rally_core/   headless simulation (no graphics). glam 0.27 shared with macroquad.
  vehicle.rs   raycast car physics (suspension, tyres, drivetrain, assists). Local frame: +X right, +Y up, -Z forward
  track.rs     procedural closed-loop track + heightfield terrain + props placement;
               TrackParams { difficulty 0..2, surface: SurfaceMode }, Track::ground_at (blended surface)
  layout.rs    rally layout planner (corner complexes, exact loop closure), crests/jumps
  surfacemap.rs surface sections + organic patches with smooth transitions, road_color
  pacenotes.rs rally pace notes from the centre line (UI-agnostic, serialisable)
  biome.rs     13 biomes: palette + surfaces + terrain character; `Biome::is_snowy()` (Snow, Taiga,
               BirchForest);
               Poland (wheat, oaks, storks, shrines, Zalipie cottages) and Philippines (palms,
               bahay kubo, carabao, jeepneys, rice terraces stepped into hillsides in track.rs).
               The Philippines also have flooded paddies along the road (track.rs `province_paddies`)
               and barangay scenes (`PropPlacer::province_greenery`, `barangay`, `bangkas`): banderitas over the road, parols,
               tricycles, waiting sheds, basketball hoops, bamboo, mango trees, bougainvillea,
               bangkas. They are placed last with their own `Rng`s, so older props stay put; their
               models are in models/province.rs.
               RiceTerraces: whole mountainsides in ~2.6 m steps (track.rs `terrace_steps`) on a
               finer 1.25 m terrain grid (`terrain_cell`); paddies are RicePaddy props on the flats
               and glossy terrain (scene.rs `GroundPainter::gloss`, `DrawParams::vertex_gloss`).
               CottonSavanna: red laterite roads, a rotated grid of field parcels
               (track.rs `cotton_parcel`, shared by the prop placement and the ground painter)
               filled with CottonField strips, baobabs, acacias, round huts, zebu, granite domes.
               Croatia: the road hangs on a hillside above the sea (coast.rs), white limestone
               cliffs, black pines, olives, cypresses, stone villages, guardrails on the drops
               (track.rs `coast_rails`), shore lighthouses and sailboats; islands on the horizon
               in the hills ring (horizon.rs `hills_mesh`).
               BirchForest (Snowy Birch Forest): a snow-covered road through a ~1 m drift that
               buries the rest of the terrain (track.rs `snowdrift`, added to the heightfield of
               loops and stages, not circuits), with a drift-wall ribbon along the verge drawn by
               scene.rs `snow_banks`; dense tall WinterBirch props; a few festive touches spaced
               hundreds of metres apart (track.rs `PropPlacer::festive`: ChristmasTree, Lantern,
               a red bow on a birch, Sleigh / Snowman set pieces). Every fairy light on a
               Christmas tree glows on its own, day and night (night.rs `FairyLights`, bulb
               positions shared with the mesh through models::props `christmas_lights`);
               lanterns and the trees' light pools glow at night (night.rs `Glow::Festive`)
               shares snow caps / snowfall / bright snowy nights. Taiga: plowed snowbanks are
               terrain berms beside the verge (track.rs `snowbank`), aurora on night stages
  coast.rs     CoastField (Croatia): per 10 m cell the side of the nearest road stretch (sea /
               mountain, smoothed across hairpins) and its height; `shape` turns the natural
               height into a steep cut above the road and a steep fall to the sea below it
  race.rs      countdown, checkpoints, laps, placings, respawns
  world.rs     fixed 120 Hz tick (2 physics substeps), collisions, WorldEvent stream
  ai.rs        AI driver (follows the grip there is now under time-based weather / standing water)
  weather.rs   Weather (+ standing `water`, black `ice`), presets (Downpour / ThickFog / BlackIce),
               StageConditions: position keys (rally stages) or a race-TIME timeline
               (ConditionsSpec::Timeline, circuits; World sets the clock each tick), aquaplane_grip
  campaign.rs  CampaignKind Rally / Circuit / Event, EventKind TimeTrial / Race (medals by place),
               rally stages (rally cars only) + circuit_campaign() (circuit cars)
  championship.rs World Championship (rally only, local): a season of 8 generated rallies
               (3-5 stages each, random biome / surface / weather / night, a Power Stage) against
               9 invented rivals (skill, consistency, risk, a favourite surface). Rival times are
               drawn deterministically per stage from the reference run of your car, so they
               don't depend on how you drive. Rules: no restarts, +RESET_PENALTY s per reset,
               damage (impact_damage / landing_damage / resets) carries between stages (the crew
               repairs STAGE_REPAIR of it after each stage, the service more) and costs
               engine power (power_left); at DAMAGE_LIMIT you retire from the rally (0 points),
               service after the mid-rally stage repairs part, the car is fixed between rallies.
               Points 25-18-15-...-1 + Power Stage 5-4-3-2-1; tiers Junior / Pro / Legend
               (Tier::next: promotion / relegation). Saved as JSON (Championship / Career).
               Online championships (`Championship::new_online`, `Shape::Online`): 2-4 shorter
               rallies (2 stages in the first, 3 after; ONLINE_RALLIES), drivers 0..`humans`
               are people (MAX_HUMANS 4, each with their own damage in `damages`), invented
               rivals fill the field to 10; `finish_stage_online(&[HumanRun])` scores a stage
               for everyone (a DNF or a wrecked car retires that person from the rally; if all
               are out the rest of the rally is simulated). Local seasons are unchanged and old
               saves load (serde defaults)
  special.rs   event races ("specials", UI: Event races): SpecialDef = a campaign StageDef +
               look, car dressing, set pieces (church, wedding gates, oak avenues) and
               checkpoint moments (landmark postcards, finish fireworks). TrackParams::special
               names the event; Track::generate calls `dress_track`, so every client builds the
               same track. Event of the day `daily-<n>` (day changes 00:00 UTC). GateRun: stop at
               a wedding gate or +GATE_PENALTY s. Ids are stable (progress/medals key on them).
  examples/    sim.rs (AI races, stats), dyno.rs (physics characterisation), trace.rs,
               stagesim.rs (stats per track difficulty), pacenotes.rs, surfaces.rs, trackstats.rs,
               drifttest.rs (initiate / hold / exit a drift per car and assist level),
               circuit_season.rs (drives every circuit campaign event headless),
               championship.rs (a whole season headless: reference run + careful AI on every
               stage with the championship's damage and penalties; must end `0 failed`),
               specials.rs (every event race + today's: set pieces, a careful AI that stops at
               the gates, DNF/NaN, reference run)

Drift model (vehicle.rs): human drivers get the same slide physics at every assist level. The
released wheel points straight ahead (no automatic countersteer: the player dials in opposite
lock, whose range always reaches the front axle's direction of travel); no ESC, spin protection
or TC in a slide (> ~13 deg); a fixed drift-angle-*rate* damping (tyre relaxation). Assist
levels only change the steering range, TC on wheelspin before a slide and ABS. The steering
limiter (Cozy/Normal/Sport) keeps normal steering within the fronts' grip: the input never turns
the wheels past peak slip relative to the front axle's travel, also when turning against it
(direction changes); only once the front axle already slides past the peak with straight wheels
does the input get its full range back (steertest "chicane" checks this). The handbrake locks the
rears and cuts rear drive. AI inputs (`CarInput::ai`) keep caster self-alignment and the early
ESC / spin protection.
crates/rally_net/    online multiplayer (no graphics; depends on rally_core)
  protocol.rs  ClientMsg / ServerMsg, PROTOCOL_VERSION (bump on any layout change), DEFAULT_PORT 27420
  conn.rs      non-blocking framed TCP (u32 LE length + bincode); UdpMsg datagrams carry the
               30 Hz snapshots on the same port (token-authenticated, TCP fallback)
  server.rs    lobby, leader, synchronised start (Loaded -> Go), snapshot relay, official results;
               online championships (protocol 14): the leader's RaceSettings::champ starts one,
               the server owns the season (OnlineChamp: seats, standings, `serial` per scored
               stage, sent to all as ServerMsg::Champ), times the next stage with its course car
               off-thread (the rivals' yardstick; `quick_reference` in tests), runs each stage as
               an ordinary race (RaceStart::champ = ChampLink: seat per grid entry) and scores it
               from Finished times + ClientMsg::ChampReport (penalty, damage). A dropped person's
               seat waits (rejoin with the same name), late joiners drive as guests, EndChamp
               (leader) closes it
  client.rs    NetClient used by the game (background connect, poll per frame)
  sync.rs      remote cars: simulated locally with the owner's inputs, softly corrected toward
               the owner's snapshot extrapolated by latency (snap beyond 8 m)
  bin/rally_server.rs  the self-hostable server
  tests/       lobby_race.rs (real sockets, full flow), remote_sync.rs (correction error vs latency),
               championship.rs (a whole online season: real course car, drop + rejoin, a guest)
crates/rally_game/   macroquad app
  render/gpu.rs    miniquad pipelines (opaque / alpha / overlay), lit+fogged vertex-colour shader,
                   static GpuMesh with frustum culling, stream buffer for dynamic geometry
  render/mesh.rs   MeshBuilder: flat-shaded low-poly primitives (box, frustum, blob, ...)
  render/scene.rs  builds terrain/road/props/water meshes for a Track; props beyond
                   `PROP_LOD_DIST` are drawn as far stand-ins (`add_far_prop`: give a new tall prop
                   a shape of its own there, or it turns into a box in the distance)
  render/horizon.rs the ring of hills (lit facets, ridge trees, the Philippines' volcano) and the
                   Low/High clouds
  render/quality.rs Low / High / Max. Max is PC only (phones: Low / High)
  render/maxfx.rs  the Max passes: far shadow cascade, water mirror, ambient occlusion, sun shafts,
                   cloud sky, noise texture (see "The Max setting")
  render/shaders.rs all GLSL; `WORLD_FS_MAX` is `WORLD_FS` compiled with `MAXQ`
  models/          procedural models: car.rs (cars, wheels, `h_details` shared by all closed cars),
                   hull.rs (the lofted body, smooth panels with creases), props.rs, province.rs
                   (Philippines), parts.rs (lathe, tube, dome, ... helpers), dressing.rs
  game.rs          RaceSession: World + players + AI + cameras + viewports + 3D drawing
  camera.rs        chase camera
  input.rs         keyboard + gamepads (gilrs on PC, platform::android on phones) -> CarInput
  display.rs       PC window modes: Window / Windowed fullscreen (borderless over the window's
                   monitor via winapi on Windows; macroquad fullscreen elsewhere) / Fullscreen,
                   applied over a few frames; F11 / Alt+Enter
  touch.rs         on-screen touch controls (phones; COZY_TOUCH=1 on PC)
  platform/        platform layer: Android JNI glue (lifecycle, Back, pads, saves, logcat)
  hud.rs           in-race HUD
  pacenotes_hud.rs pace-notes strip (top centre), N toggles, PACE_NOTES_ENABLED / settings.pace_notes
  ui.rs            immediate-mode cozy UI widgets
  audio.rs         audio facade (API used by the game)
  fx.rs            particle/effects system (owned by RaceSession)
  online.rs        Online screen (connect form + lobby), OnlineRace: feeds NetEvents into the
                   RaceSession (pre_update / post_update around RaceSession::update). The leader
                   picks the race in the Setup screen in its online mode (`setup_for_online`:
                   rules column, big map, "Set race"); RaceSettings carries the rules (contact,
                   forced assists, same car) that `take_config` applies on every client
  special_screens.rs Event races screen: event of the day card, all events, your fireworks
                   message (event_message.txt) and the Moments option; picks open the stage intro
                   as CampaignKind::Event (campaign_mode runs specials like campaign stages)
  championship_mode.rs World Championship at run time: the season on disk
                   (<data>/championship/season.json + career.json, the trophy cabinet), the stage
                   under way (saved as started before the car moves: quitting or the game closing
                   mid-stage is retiring), damage -> engine torque, HUD chips under the timer
                   (next rival time to beat, penalties, damage meter)
  championship_screens.rs its screens: hub (calendar + standings), new season (car, paint,
                   assists, tier; warns about an unfinished season), stage intro (reference run
                   timed off-thread), stage result over the orbiting car, rally result (points,
                   movement), season end (promotion). Pause menu: "Retire from rally" (confirmed)
  online_champ.rs  the Online screen while the server runs a championship: hub (calendar, next
                   stage + course car, your car, seats, standings with the rally gaps; the
                   leader starts stages, the others say ready, paint is free), then after each
                   stage (`serial` > `Online::champ_seen`) the stage result, rally result and
                   season end, reusing championship_screens' `stage_result_view` /
                   `rally_result_view` for your seat. In the race, championship_mode runs the
                   stage with `start_online_stage` (your damage, rival targets from the server's
                   course car time) and online.rs sends `online_report` before Finished; the
                   pause menu's "Retire from rally" leaves the race (= a DNF)
  special_mode.rs  event races at run time: wedding gates (ribbon drawn live, penalty in the
                   time, also online), car dressing (models/dressing.rs: ribbons, JUST MARRIED
                   sign, tin cans), landmark postcards (an inset viewport in draw_3d) and the
                   finish show (fireworks.rs words written by fireworks, dotfont.rs 5x7 dot font
                   with Polish letters); the results screens watch the show over the church.
                   Drive-together events (EventKind::Together): the together meter, hearts
                   between cars, an AI partner that keeps your pace (special::partner_input,
                   same car as yours), a sky cutaway in untimed solo events (world on `hold`,
                   letterbox instead of the HUD), and the finish orbit round both cars
  spectate.rs      online, after you finish: results show live standings and "Watch the race" puts
                   player 1's chase camera on a friend still racing (RaceSession::spectate /
                   view_car: camera, weather, lamps and engine sound follow the watched car)
  track_preview.rs background Track::generate of the setup screen's options (setup map/card)
  (circuits)       floodlit zones: PropKind::LampPost placed by track.rs `lamp_zones` (pit straight +
                   slow corners), lit by night.rs (nearest masts become spot lights, faded by rank)
  night.rs         night races: per-car headlamps -> gpu.set_lights (MAX_LIGHTS spot lights,
                   viewer gets both lamps), beams, lamp damage, fireflies. TrackParams::night,
                   scene.rs TimeOfDay::Night palette + grade, Environment::night (sky stars,
                   darker weather/clouds/fx). COZY_NIGHT=1 / COZY_HIGHBEAM=1 test hooks
  main.rs          app state machine: Title / Setup / Loading / Race / Results / Help
```

### Frame flow
`main loop` -> `RaceSession::update(dt)` (input, AI, `World::update`, events -> camera shake,
`fx.update`, `audio::race_frame`) -> `RaceSession::draw_3d` per viewport (sky, hills, terrain,
road, props, cars, shadows, `fx.draw`, water) -> HUD (macroquad 2D) on top.

Render interpolation: cars have `prev_pos/prev_rot`; use `game::interp(car, session.alpha)`.

### The Max setting
Settings -> Graphics -> Max (`Quality::Max`, never offered on phones). On top of High it has a
4096 shadow map with contact-hardening edges (`shadow_soft`) plus a far cascade, reflections on
paint, glass, wet roads and paddies, mirrored water, ambient occlusion, sun shafts and lens
ghosts, a ray-marched cumulus sky with cloud shadows drifting over the land, surface grain and
denser, farther grass. `begin_3d` picks the program set by `frame_quality`; materials
(`Material::Paint`, `Glass`, ...) only matter on Max. High and Low must look the same without it:
put Max-only shader code inside `#ifdef MAXQ`.

### GPU gotchas (important)
* Call `gpu.begin_3d(..)` / `gpu.end_3d()` around raw drawing; it flushes macroquad's 2D batch.
* miniquad 0.4 only enables the depth test for pipelines with depth_write; `gpu.rs` re-enables it
  for the alpha pipeline (`force_depth_test`). Keep that if you add pipelines.
* glClear ignores depth while depth writes are masked -> `begin_3d` binds the opaque pipeline first.
* Shader uniforms are packed sequentially as floats; the Rust struct must match the order exactly.
* Shaders are GLSL ES 1.00 (`#version 100`), for Android too.
* `sampler2D` is `lowp` unless you say otherwise, and some drivers mean it: depth read through such
  a sampler comes in steps and draws stripes on the road. Declare every sampler that carries
  packed depth `uniform highp sampler2D` (Max shaders do).
* Wind triangles counter-clockwise seen from outside. The shadow lookup is pushed along the
  normal, so an inside-out shape sits in its own shadow and looks dirty. `closed_shapes_face_outward`
  and `car_normals_are_sound` test this: add new closed shapes there.

## Building & testing
```
cargo build --release -p rally_game
cargo run --release -p rally_core --example sim -- 6 2      # AI races on 6 seeds: must finish, 0 NaN
cargo run --release -p rally_core --example dyno            # physics numbers
cargo build --release --target x86_64-pc-windows-gnu -p rally_game   # Windows exe
```
Visual playtest (headless, virtual display, autopilot drives player 1):
```
COZY_AUTOPLAY=1 COZY_SEED=3 COZY_SHOTS=5,12,20 COZY_SHOT_DIR=/some/dir COZY_EXIT_AFTER=21 \
  xvfb-run -a -s "-screen 0 1280x720x24" ./target/release/rally_game
```
Online test: run `rally_server --port 27999`, then two game instances with
`COZY_ONLINE=127.0.0.1:27999 COZY_NAME=Alice COZY_ONLINE_LEAD=2` (leader: picks a 1-lap race and
starts once 2 are in) and `COZY_ONLINE=127.0.0.1:27999 COZY_NAME=Bob`, plus `COZY_AUTOPLAY=1`
and separate `COZY_SETTINGS` files.
Other env hooks: `COZY_SPLIT=1` (2 players), `COZY_NO_HUD=1` (clean frames for screenshots: no HUD, touch widgets or racing line), `COZY_BIOME=0..13` (0 random, 1 Meadow, 2 Autumn,
3 Snow, 4 Desert, 5 Coast, 6 Mountain Forest, 7 Snowy Taiga, 8 Polish Countryside, 9 Philippine Province,
10 Rice Terraces, 11 Cotton Savanna, 12 Croatian Coast, 13 Snowy Birch Forest;
`SIM_BIOME` likewise for the sim example), `COZY_SCREEN=title|setup|online_setup|help|race|campaign|stage_intro|stage`, `COZY_MSAA=1`,
`COZY_ROUTE=stage|loop` + `COZY_STAGE_LEN=0..2` (quick-race rally route), `COZY_ONLINE_PICK=1` (the
`COZY_ONLINE_LEAD` leader only sets the race), `COZY_ONLINE_RULES=1` (that race: Sim assists, same car),
`COZY_SPECTATE=1` (online results start watching the friends still racing),
`COZY_ONLINE_CHAMP=<2|3|4>` (+ `COZY_CHAMP_TIER=0..2`: the `COZY_ONLINE_LEAD` leader starts an online
championship of that many rallies), `COZY_ONLINE_AUTO=1` (online results go back once official,
championship views continue by themselves, the leader starts every stage once the course car is back and
`COZY_ONLINE_LEAD` players are in, the others are ready), `COZY_TURBO=<k>` (with `COZY_AUTOPLAY`: k
simulation steps per frame), `COZY_DISCIPLINE=championship` (with `COZY_SCREEN=online_setup`),
`COZY_TITLE_PAGE=single|multi` (title menu page), `COZY_SCREEN=championship` (+ `COZY_CHAMP_SIM=<n>` settles the next n stages with made-up times (`r<k>`: until k rallies are done; `COZY_CHAMP_SIM_FAST=1`: you win them),
`COZY_CHAMP_TIER=0..2` for a new season, `COZY_CHAMP_VIEW=new|confirm|intro|rally|season|stage|stage_result|pause|retire`, `COZY_CHAMP_ANIM_T=<s>` holds the rally result animation at that moment),
`COZY_SCREEN=specials` (Event races), `COZY_CAMPAIGN_STAGE=sp-church-run` (+ `COZY_SCREEN=stage`) runs
an event, `COZY_DAY=<n>` (pretend it's day n), `COZY_SPECIAL_CAM=church|fire|gate<k>|high<m>` (frame a set piece; `high<m>` looks down from m metres up),
`COZY_DISCIPLINE=event` (with `COZY_SCREEN=online_setup`), `COZY_MOMENT=<k>` (an event's moment k plays 2 s
into the race), `COZY_TOD=sunset`, `COZY_ONLINE_EVENT=<n>` + `COZY_ONLINE_MSG=<text>`
(the `COZY_ONLINE_LEAD` leader sets an event race; 0 = today's),
`COZY_CAMPAIGN=circuit` (campaign screen on the circuit season), `COZY_CAMPAIGN_STAGE=<event id>`,
`COZY_QUALITY=low|high|max`, `COZY_DYNRES=0` (no dynamic resolution: needed for sharp screenshots
under llvmpipe), `COZY_CAM_S=<m,m,...>` (chase camera at these metres of the stage, 6 s each),
`COZY_SKIP=<layer,...>` (leave out sky, clouds, hills, terrain, water, road, structures, props,
detail, pcf, far_shadow, mirror or fx: finds the layer behind a glitch), `COZY_TOD=day|golden`,
`COZY_UNLOCK_ALL=1`, `COZY_WEATHER_CLOCK=<s>` (start time-based weather that far in, e.g. a mid-race
downpour), `COZY_WEATHER=...|downpour|thickfog|blackice`.
Models on their own: `cargo run --release -p rally_game --example showroom` with
`SHOW=closeup CAR=<id> [ANG=<deg>] [DIST=<m>]` (0 = from the front, the second view from behind),
`SHOW=props BIOME=<1-13> KINDS=Tricycle,Parol COLS=3 GAP=7 ZOOM=2`, `SHOW=stats` (vertex counts) and
`OUT=<file.png>`.
Software GL (llvmpipe) is slow — a few FPS is normal under Xvfb. **Look at your screenshots**
(open the PNGs) to judge visual work; it's the only way to know it looks good.

## Rules for parallel work
* Work only inside your own git worktree/branch. Commit early and often with clear messages.
* Stay inside the files you own; if you must touch a shared file (game.rs, main.rs, gpu.rs,
  Cargo.toml), keep the change minimal and mention it in your final report.
* Keep `cargo build` warning-light and the `sim` example passing.
* Performance matters: target 60 FPS on a mid laptop at 1080p, split-screen included.
