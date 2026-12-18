# Plan: a VR "time moves when you move" shooter

Goal: one polished level with a few guns, solid enough to iterate on. Quality bar: the time-scale
feel, the hands and the guns should feel finished, even if there is only one room.

## Pillars

1. **Time moves when you move.** World time runs at a rate set by how fast your head and hands
   move. Standing still, bullets hang in the air. This mechanic is the game; everything else serves it.
2. **Every bullet is readable.** Bullets are slow, visible objects with trails. You die because
   you didn't look, never because something hit you that you couldn't see.
3. **One hit kills, both ways.** Enemies die from one bullet, punch or thrown object. You die from
   one bullet to the head or torso. A restart is instant.
4. **Improvise.** Guns run dry fast. You throw the empty gun, catch an enemy's gun out of the air,
   punch, and block bullets with what you hold.
5. **Stand in place.** No locomotion. Enemies come to you. Fits a 2×2 m play space and avoids
   motion sickness.
6. **120 Hz, no dropped frames.** A hard requirement, not a polish item. It holds in the worst
   moment of the level (most enemies, bullets and shatters at once), is measured on the headset
   from milestone 0 on, and gates every milestone. See *Frame rate*.

The mechanics are genre-standard and fine to borrow. The name, look and audio should be our own:
pick our own palette, enemy look and win/lose presentation, not white rooms with red glass men
and a chanted title.

## Platform

Decided: **Meta Quest standalone.** The Mac has no OpenXR runtime, so the headset build can't run here.

- **Target: Meta Quest standalone (Android arm64).** Godot's OpenXR plus the
  `godot_openxr_vendors` plugin, and the Rust extension cross-built for `aarch64-linux-android`
  with the NDK. Built on the Mac, installed with `adb`.
- **PCVR for free:** the same OpenXR code runs on Windows via Quest Link or SteamVR (`make windows`).
- **Desktop flat mode on the Mac:** when no XR interface starts, a "flat rig" drives the same
  player rig from mouse and keyboard (mouse looks, keys move the hands, click fires and grabs). It
  is how `make run`, the smoke test and quick iteration work without a headset.

The project starts on the `gl_compatibility` renderer, as pfp does; milestone 0 measures it against the Mobile (Vulkan) renderer before we commit (see *Milestones*).

**Reuse the pipeline from `~/programming/pfp/main` (Neon Rally), which already ships to a Quest 3
from this Mac.** Don't rebuild it from scratch. Port a trimmed-down version of:

- `tools/native_godot.sh --android`: builds the Rust extension for `aarch64-linux-android` with the
  NDK's `aarch64-linux-android29-clang` as linker and adds `android.arm64` to the `.gdextension`.
- `make android-template` / `make openxr-vendors` (vendors plugin pinned to 5.1.0-stable with a
  checksum) and the "Quest" export preset (Gradle build, arm64 only).
- `tools/quest_export.sh` and `make quest-apk` / `quest-install` / `quest-log`.
- `tools/with_headset_lock.sh`, so this project and pfp never talk to the headset over `adb` at once.
- `openxr_action_map.tres` as a starting point for the controller bindings.

Machine setup already in place: JDK 17 at `/opt/homebrew/opt/openjdk@17` (keg-only, so not on
`PATH`; pfp passes it as `QUEST_JDK`, and Godot's editor settings already point at it), the Android
SDK and NDK 28.1 in `~/Library/Android/sdk`, `adb` in its `platform-tools`, the Godot debug
keystore and the Rust `aarch64-linux-android` target.

## Architecture

Per CLAUDE.md: rules in `native/core`, Godot-facing code in `native/godot`, GDScript only for
presentation and glue.

### Core idea: the core owns world time and everything that lives in it

Don't use `Engine.time_scale`: it also slows physics ticks, timers and UI, and the player's hands
must stay at real time. Instead:

- Godot runs at real time, and the game ticks exactly once per displayed frame at 120 Hz, in
  `GameRoot`'s Rust `_process`, not in Godot's physics ticks (`physics_ticks_per_second=120` only to
  match). A tick's length follows the display's predicted time, not the wall clock (see *Frame
  rate*).
- A level restart (death, a new run) happens in place, `World::restart()` on the same `GameRoot`
  and `PlayerRig`: never a scene reload or a new rig. The rig learns the XR session's focus from its
  signals; one made into an already focused session takes the state from
  `OpenXRInterface.get_session_state()` at start, but that path is checked only on the headset.
- Each tick, Godot hands the core the player's tracked poses (head, both hands) and button states.
- The core computes the time scale, advances **world time** by `tick × scale`, and steps everything
  in the world (enemies, bullets, thrown props, effects timers) by that scaled time.
- The core returns events (shot fired, enemy killed, player hit, prop hit) and state for Godot to draw.

That makes everything that matters (bullets, enemy timing, hits, deaths) deterministic and
unit-testable, and gives us replays almost free later.

### Units and determinism

CLAUDE.md asks for integer state. Use fixed point in the core: positions in **millimetres**
(`i32`), velocities in mm per second, world time in **microseconds** (`i64`), angles as
quaternions in fixed point or derived from positions. Poses from the headset are floats and get
quantized at the bridge. A small `fixed` math module (Vec3 of i32, dot, length via integer sqrt,
lerp) keeps this cheap.

### Collision

The arena is small, so the core does its own collision rather than asking Godot:

- Level geometry: a list of boxes (walls, cover, tables), exported from the level scene at load.
- Enemies: a capsule per body part (head, torso), plus a hitbox for their gun.
- Player: head sphere and torso capsule (hung below the head) can be hit; hands can't.
- Bullets: swept segments per step against boxes and capsules, so nothing tunnels at any speed.
- Held props and hands: spheres/capsules, for punches, blocking and catching.

### `native/core` modules

| Module | Holds |
| --- | --- |
| `fixed` | Fixed-point vectors and maths. |
| `clock` | `TimeModel`: time scale from motion, smoothing, action bursts. World time. |
| `level` | `LevelDesc` (boxes, spawn points, paths, waves) and the wave/win/lose rules. |
| `weapon` | Gun kinds (pistol, shotgun, SMG), ammo, fire cooldown in world time, spread pattern. |
| `bullet` | Ballistics, swept collision, who it can hurt. |
| `prop` | Grabbable things: held, thrown (ballistic arc + spin + one bounce), resting. |
| `enemy` | AI state machine (enter, walk to standoff, aim, fire, flinch, die), body hitboxes. |
| `world` | `World::step(input) -> Vec<Event>`: ties it all together. |

### `native/godot` classes

| Class | Job |
| --- | --- |
| `GameRoot` (rework) | Root of the level scene. Builds the `LevelDesc` from marker nodes, owns the `World`, steps it once per displayed frame (in `_process`), routes events. |
| `PlayerRig` | Wraps `XROrigin3D`, camera and controllers; falls back to the flat rig. Produces the per-tick input. |
| `PlayerHand` | Grab/release, trigger, haptics, hand pose; shows the held object. |
| `EnemyView`, `PropView` | Sync a scene instance to core state by id; play animations. |
| `BulletField` | Draws all bullets with one `MultiMeshInstance3D` plus trails. |

Avoid Godot class names (`XRHand`, `XRController`, etc.), as CLAUDE.md warns.

### GDScript

Shatter effects, tweens, audio bus control, the start/end screens, and the test suites.

## The time model (the part to tune most)

```
motion  = max(head_speed × W_HEAD, left_hand_speed × W_HAND, right_hand_speed × W_HAND)
target  = clamp(MIN + motion / FULL_SPEED, MIN, 1)
scale   = approach(scale, target, fast when rising, slow when falling)
```

- Head *translation* counts and head *rotation* barely does, so you can look around to plan.
- A small deadzone ignores tracking jitter.
- `MIN` around 0.02 to 0.05: the world almost stops but you can still see things are alive.
- Rising fast (about 50 ms) and falling slower (about 200 ms) makes it feel responsive without
  strobing.
- **Action bursts:** firing, throwing or punching gives a short burst of time (for example 80 ms
  of world time), so actions have consequences even when you stand still.
- All constants live in one tunables resource (`.tres`) that the bridge passes to the core, so
  they can be tuned in the editor and on the headset without a rebuild. Add a debug gauge on the
  wrist that shows the current scale, drawn as a bar scaled by a shader uniform, not a `Label3D`
  (see *Frame rate*).

## Content for the one level

**Arena:** one small room, for example a stairwell landing, a parking garage level or a bar,
with 3 or 4 doorways or ledges for enemies to enter from, and some waist-high cover and tables
holding throwable props.

**Guns:**

- **Pistol:** 5 rounds, single shot.
- **Shotgun:** 2 rounds, 6-pellet cone, kills at close range.
- **SMG:** 3-round bursts, 3 bursts.
- Empty guns don't reload: throw them. A thrown gun kills or disarms on contact.
- Enemies drop their gun on death; it tumbles in slow motion and can be caught.

**Props:** a bottle, an ashtray, a mug and a pipe or bat (melee that can deflect bullets).

**Enemies:** one kind, in three variants: pistol, shotgun (has to get close) and fists (runs at
you). They tell you before they fire (raise arm, a brief glint), so a good player always has a
moment to react.

**Flow:** you stand on a marker and grab a floating start object. Waves of enemies: 2, then 3,
then 4 at once (9 total). Kill them all to win. A hit kills you: flash, a quick "you died", and
grabbing the start object again restarts the level.

## Feel and polish (where "really high quality" comes from)

- **Hands:** physical-feeling grip with an offset per object, guns that snap to a proper grip pose,
  and a throw that uses the average hand velocity over the last few frames (not the last frame).
- **Haptics:** on grab, fire, empty click, hit, throw release, and a faint pulse as bullets pass close.
- **Recoil:** visual kick on the gun model (not the hand tracking), plus muzzle flash.
- **Audio:** an audio bus with low-pass and pitch tied to the time scale, so the world sounds
  slowed down; a bullet whizz when one passes your head; a distinct shatter sound per kill.
- **Kills:** the enemy breaks into precomputed fragments animated by a shader that reads world
  time, so the shatter plays in slow motion for free and costs no physics.
- **Bullets:** bright, emissive, with trails long enough to read their path from across the room.
- **Visual identity:** flat shading, strong silhouettes, a two- or three-colour palette in which
  enemies and threats stand out at once. It's cheap to render and makes threats readable.
- **Comfort:** no camera motion the player didn't make; a seated-mode height offset.

## Frame rate: 120 Hz, no dropped frames

The target is the Quest 3 at 120 Hz with no late frames in play. The game asks for 120 Hz through
OpenXR (`OpenXRInterface.display_refresh_rate`) and checks that it got it. Done means: **a full
scripted run of the level on the headset, worst wave included, with zero late frames**, repeated
several times. The OS can still cause a hitch now and then (system overlays, Guardian), so we count
late frames over a soak, attribute every one, and treat any frame the game caused as a bug.

### The real budget

pfp's measurements (`~/programming/pfp/main/docs/FRAME_DROPS.md`, read it before writing anything
that runs per frame) put the usable budget at **about 6 ms of CPU** a frame (scene plus render
thread), not 8.33. At 5 ms almost no frames are late; at 7 ms 7–14% are. Aim for **4 ms
CPU in the worst wave**, which leaves headroom. A late frame can make the next one late, so
spikes matter more than averages.

### Design rules that follow

- **Nothing is created during play.** Enemies, guns, props, bullets, fragments, muzzle flashes,
  audio players: all pooled and instanced at level load. No `instantiate()`, no `queue_free()`, no
  allocation on a hit or a kill. Counts are fixed caps in the core (max bullets alive, max shattering
  enemies), and the core enforces them.
- **Warm everything before the start object appears.** Every shader, material and particle system
  gets drawn once during loading, off-screen. The first kill, the first shot and the first shatter
  are the classic hitches.
- **No `Label3D` changes in play.** Changing one rebuilds its mesh (0.4–1.2 ms on the Quest, pfp's
  most repeated cause of drops). Debug readouts and the HUD use shader-driven meshes; text only
  on the start and end screens, changed between rounds.
- **No mesh rebuilds.** Move things by transform; animate with shaders (shatter fragments, trails,
  muzzle flashes read world time from a uniform).
- **Hot paths in Rust.** The per-tick step, collision, AI and syncing of views run in Rust. One
  bridge call a tick returns everything; views update from packed arrays, not one call per object.
  **No GDScript runs per frame during play**: no `_process` or `_physics_process` in GDScript
  during play, and no per-frame loops. GDScript only reacts to rare events (a kill, a death, a
  menu) and wires scenes. pfp's drops include GDScript loops that native code later fixed
  (message encoding about 1 µs a field, per-tick ball flight about 6 µs a tick).
- **One tick a frame, by display time.** Step by the display's predicted time, so every frame runs
  exactly one tick (pfp FR53: wall-clock stepping gave frames with 0 or 2 ticks and caused drops).
  Decided in M0b: `GameRoot` steps in its Rust `_process`, exactly once per frame, never in
  `_physics_process` (Godot's physics ticks follow the wall clock). A late frame is not caught up
  with a second tick; instead the one tick's real length is the step the predicted display time
  actually took, in whole display periods (1/refresh rate, cached from the session's signals: 8333
  µs at 120 Hz): one period on time, two after a late frame, at most four after a long stall (so
  nothing is flung), and 0 when the display time did not move (`game_core::display::tick_length_us`).
  A contract M1b must keep: a tick of 0 advances nothing, and the hand and head movement sampled in
  it is not read as one period's movement (the next tick's pose delta covers it over that tick's
  real length, or speeds are measured over real time across ticks). Why: speeds come from pose deltas over a tick, and a
  one-period tick over a two-period step would read a hand at twice its speed (a 1.1 m/s push as a
  2.2 m/s killing punch, and a jump in the time scale). The first tick, and the first after a hold, lasts one display
  period (no step to measure); the desktop ticks a fixed 1/120 s. The player's input is sampled once per tick. While the XR session has no focus (a
  system menu, Guardian) no tick runs, and those frames are counted apart. `GameRoot` counts frames
  by Godot's frame number and the display time's steps (`game_core::display::DisplaySteps`) and logs
  a one-off summary after 10 s of ticks.
- **No file or JSON work in play.** Logging and replay recording go to a worker thread.
- **AI is cheap.** Enemies decide on a fixed cadence spread across ticks, with no pathfinding at
  runtime: authored paths only.

### GPU

- Renderer: decided by measurement in milestone 0 (see below). Baked lighting, no real-time shadows (a blob shadow under enemies at most).
- Fixed foveated rendering, dynamic on; MSAA 2× or 4× (measure both); render scale 1.0 to start.
- Little transparency and overdraw: bullet trails are thin, additive and short; no full-screen
  effects. The death flash is a vertex-coloured sphere around the head, not a post-process.
- Instanced bullets and fragments (`MultiMesh`), few materials, a draw-call budget around 60 in the
  busiest view and about 100k triangles.
- Port pfp's `native/xr_layer`: Godot's mutable-format swapchain loses eye-buffer compression and kept
  the memory bus 91% busy with nothing drawn (pfp `MR_GPU_PLAN.md`).
- Set the CPU and GPU performance levels deliberately and check thermals over a 20-minute soak.

### Measuring (port from pfp)

- **Per-frame stream:** stage timings and late frames counted by predicted-display steps (Godot's XR
  delta is not display time), written on a worker thread.
- **Self-play soak:** a scripted player drives the deterministic core through the whole level on the
  headset, unattended, including the worst wave. `make quest-soak` reports late frames a minute by
  cause, as pfp's does.
- **Perf gate:** `make perf-gate` compares a branch's soak against `main`'s on the headset. Run
  before merging anything that touches per-frame code or content.
- **Stress scene:** a debug level that spawns the caps all at once (max enemies, bullets and
  shatters), to find the ceiling before content reaches it.

## Testing

- **Rust unit tests** (`native/core`): time model curves and bursts; bullets hit, miss and don't
  tunnel at high speed; swept collision against boxes and capsules; weapon ammo and cooldown in
  world time; enemy AI transitions; wave progression, win and lose; a full scripted fight.
- **GDScript suites:** the level scene builds a correct `LevelDesc` from its markers; the flat rig
  drives the world; scripted poses fire a gun and kill an enemy; restart resets state.
- **Smoke:** the main scene runs 120 headless frames in flat mode.
- **On headset:** a short manual checklist per milestone (feel can't be unit-tested), plus a
  self-play soak with zero late frames caused by the game.

## Milestones

Each ends with `make validate` green, something playable and a headset soak with no late frames
caused by the game.

0. **Pipeline.** Port pfp's Quest pipeline (see *Platform*): `make quest-install` puts an APK with
   the Rust extension on the headset at 120 Hz. OpenXR rig with hands visible. Flat rig on the Mac.
   The frame stream, soak and `xr_layer` ported too, so every later milestone is measured.
   **Renderer A/B:** build a throwaway stress scene (the content caps: about 10 enemies, 300 bullets
   and 3 shatters at once, with level-like geometry and materials) and soak it under the Compatibility
   renderer (OpenGL ES, what pfp uses) and the Mobile renderer (Vulkan). Compare CPU stage time
   (scene and render thread), GPU busy and late frames, with fixed foveation on both sides. Keep
   Compatibility unless Mobile is clearly better and stable on device. Record the result in this plan.
1. **Find the fun.** Fixed-point maths, time model, bullets, and one turret that fires slow bullets
   at your head. Dodge them. Tune the time model on the headset until it feels great.
2. **Hands and guns.** Grab, fire, ammo, throw, catch. Pistol first. Bullets hit the turret.
3. **Enemies.** Enemy AI, walking in from doorways, telegraphed shots, death shatter, dropped guns.
4. **The level.** The arena, props, waves, start, win, death and instant restart.
5. **Polish.** Audio, haptics, recoil, trails, visual identity. The stress scene at the caps holds
   120 Hz with headroom.
6. **More weapons.** Shotgun, SMG, melee props and bullet deflection.

Stretch: a real-time replay of your run after a win (the deterministic core makes this a matter
of recording inputs), more levels, hand tracking, a level-select hub.

## Decisions taken as defaults (2026-12-17, overnight run; the user may change them)

- **Setting:** a plain, neutral room (concrete-grey walls, a few doorways, waist-high cover and
  tables), a placeholder for a real setting later.
- **Death:** restarts the whole level.
- **Punching:** a fist or held prop kills only above a minimum hand speed (a tunable, starting at
  2 m/s); slower contact just pushes.
- **Scope of the overnight run:** milestones 0–4 and 6. Milestone 5 (polish) waits for the user's
  judgement in the headset. Everything judged by feel ships with sensible defaults and is listed as
  untried in the headset.

## Progress

| Task | Branch | Commit | Notes |
| --- | --- | --- | --- |
| M0a Quest pipeline | `m0a-quest-pipeline` | aef16cf | Ported from pfp, trimmed: `make native-lib ANDROID=1` (NDK clang; `libgame_godot.so` and the `android.arm64` entry, `reloadable = false` kept), `native/xr_layer` (crate `game_xr_layer`, pfp's mutable-format-bit layer renamed; its manifest is `openxr/1/api_layers/implicit.d/game_xr_layer.json`, shipped as a `.gdextension` dependency), `make android-template`, `make openxr-vendors` (5.1.0-stable, pfp's sha256), the "Quest" preset (`com.bangbang.superhot`, Gradle, arm64, OpenXR, Meta plugin), `[xr]` settings (OpenXR on for Android only, Local Floor, foveation 2 dynamic), `tools/quest_export.sh` (fails an APK without the extension or the layer; checked by exporting with the layer removed), `make quest-apk` / `quest-install` / `quest-log`, `tools/with_headset_lock.sh` on pfp's own lock dir (`HEADSET_LOCK_DIR`), `make check-headset-lock` and `make check-quest-export` in validate. `GameRoot` switches the viewport to XR when OpenXR initialized and asks for 120 Hz (`game_core::display`). `make validate` passes, also in a clean copy without `addons/`/`android/`. On the Quest 3 (`make quest-install`): installs and launches; logcat shows `game_godot 0.1.0 loaded (android aarch64)`, the layer loaded and stripping the bit, the session reaching FOCUSED, `display refresh rate now 120 Hz` and VrApi `FPS=120/120, Stale=0`. After review: Godot's editor runs (`--import`, exports) ran `adb kill-server` at exit outside the lock (measured: the adb server died on every `--import`), now stopped per project by `[editor_overrides] export/android/shutdown_adb_on_exit=false` (measured: the server survives; the user's editor settings untouched; pfp's own editor runs still kill it); the editor still polls adb read-only. The lock self-test now checks that the default lock is pfp's, catches bare `adb` and an unlocked export or vendors import (tested on a fixture), and checks the override; `check-quest-export` runs `tools/quest_export.sh` with a stub Godot (a full APK passes; a missing layer, an empty or non-ELF extension library, a missing manifest or `extension_list.cfg` entry, a log ERROR or a failing Godot each fail and leave no APK); `xr_layer` has tests for a usage without the bit, a failed swapchain and a failed instance (each kills a mutant); `quest-apk` fails clearly without the templates' `version.txt`. Remaining: Godot warns foveation was force-disabled (an engine limitation on Compatibility, harmless: see M1b+M2b); `GameRoot::ready` connects the XR signals again on every ready (fix in M0b's rig); an unworn headset may hold the launch behind a Guardian dialog (quest-install reports it; pausing the guardian as pfp's soaks do was not permitted here); the post-review log-format change is not yet reinstalled on the headset. |
| M0b Player rig and 3D main scene | `m0b-player-rig` | 197bd89 | `main.tscn` is now a 3D room placeholder (8 × 8 m floor, four walls, two cover blocks and a table, vertex-lit `StandardMaterial3D`s, a `DirectionalLight3D` without shadows, a flat-colour `WorldEnvironment`, `PlayerStart` at the origin) under `GameRoot` (now a `Node3D`); the 2D sample (`game_core::game`, the 2D drawing) is gone. **`PlayerRig`** (`native/godot/src/player_rig.rs`, base `XROrigin3D`) builds an `XRCamera3D` and two placeholder gloves (vertex-lit boxes, blue left, orange right, hidden while untracked) and produces one `InputSnapshot` a tick (`input.rs`: head transform, and per hand grip-pose transform, tracked, trigger and grip values and buttons) from one of three sources: XR (`XRServer`'s HMD transform; the `left_hand`/`right_hand` trackers' `grip_pose` pose and the `trigger`, `trigger_click`, `grip`, `grip_click` actions of `openxr_action_map.tres`; `StringName`s made once, no allocation per tick), the **flat rig** when OpenXR did not initialize (`flat.rs`; bindings in README *Flat rig*: click captures the mouse, Esc releases, mouse looks and the hands follow the view, WASD moves the head within the 2 × 2 m play space, C crouches, Space raises both hands, Z/X punch left/right at 4 m/s, arrows move both hands, LMB/RMB = right/left trigger, Q/E = left/right grip; the desktop window runs vsync off, capped at 120 fps, since a tick is 1/120 s), or a **scripted source** (`script_poses(Array[Dictionary])`, one per tick, last held; `script_demo()`, a deterministic sway that `make smoke` plays via `-- --demo-poses`; `drive_flat(Dictionary)` replaces the devices with a test's controls). An untracked hand reports its trigger and grip at 0 and released and keeps its last transform, whatever the source (`InputSnapshot::released_when_untracked`), so a controller dropping out with the trigger held fires nothing. **Ticking:** see *Frame rate* (decided here): `GameRoot._process` (Rust) ticks exactly once per frame; the tick's length is the predicted display time's step in whole periods (1 on time, 2 after a late frame, at most 4, 0 when stalled; 1/120 s on the desktop) so speeds stay true on late frames; the refresh rate is cached from `session_begun`/`refresh_rate_changed`; no tick runs while the session lacks focus (initialized from `OpenXRInterface.get_session_state()` when OpenXR starts, then `session_visible`, `_synchronized`, `_stopping`, `_loss_pending` hold, `session_focussed` releases), those frames counted apart; the rig is sampled once per tick; frames are counted against Godot's frame numbers and display steps (`game_core::display::{tick_us, tick_length_us, refreshes_between, DisplaySteps}`, unit-tested) and summarised after 10 s; `physics_ticks_per_second=120`. No GDScript runs per frame; no `Label3D`. **M0a leftovers:** the XR signals are connected in `PlayerRig::enter_tree` and disconnected in `exit_tree` (tested: each of the seven session signals has one connection across remove/re-add, none when freed). Tests: `tests/suites/game_root_tests.gd` (scene loads with a rig, flat path headless, one tick per frame over 30 frames, 8333 µs ticks, frames without a tick counted when processing pauses, no ticks and separately counted frames while unfocused, each holding signal, the cached refresh rate (from `refresh_rate_changed` and `session_begun`), which session states hold ticks, and, through a test seam that injects the predicted display time (`PlayerRig.inject_display_time()`), ticks of 1, 2, 0, 3 and (clamped) 4 periods and one period after a hold; signal connections) and `tests/suites/player_rig_tests.gd` (scripted poses drive the snapshot, gloves and camera tick by tick; untracked hand hides and stays put; an untracked hand's buttons released and its last transform kept; scripted defaults (`head_tracked`, press thresholds at 0.4/0.49/0.5/0.6); flat walk speed, play-space clamp, punch speed and reach, triggers and grips by hand, look turns view and hands, and from the start pose (`reset_flat()`): C crouch speed and depth, Space raise speed and height, arrow nudge speed and limit, pitch direction and limit, hand orientation following the view, W along the view after turning, diagonals not faster; demo moves); the test runner now awaits suites (they can wait for frames) and waits one frame first so added scenes get `ready`. Rust: `tick_us`, `tick_length_us`, `refreshes_between` and `DisplaySteps` tests. Mutations (APFS clone, 22 mutants): all caught (two ticks a frame, ticking in `_physics_process`, no disconnect, script off by one, hands/camera not moved, untracked not hidden, wrong punch hand, no clamp, hands ignoring view, look reversed, slow hands, press threshold, desktop tick, floor rounding, rate range, late-as-on-time, truncated refreshes, unrecorded extra ticks, frame-gap counter (caught after adding the paused-processing test), static demo); after review, 18 more, all caught: hand basis identity, forward yaw sign, crouch/raise/nudge ignored, pitch reversed, pitch unclamped, diagonal not normalized, untracked hand keeping buttons or taking the new transform, focus ignored, unfocused frames counted as gaps, `session_visible` not holding, refresh not cached, tick not clamped, stalled tick one period, strict press threshold, `head_tracked` default. Third round, through the display-time seam, 5 more, all caught: the baseline never updated, no step ever passed, the baseline kept across a hold, `session_begun` not caching the rate, the focused state holding. Not reachable headless: whether `enter_tree` applies the session state on OpenXR start (headset only). `make validate` passes (177 GDScript checks, 10 Rust core tests). Headset, round 1 only (the build before the review rounds; Quest 3, `make quest-install`): the first launch was held by a Guardian dialog (headset not worn); relaunched under the lock with `prox_close`, logcat shows `game_godot: OpenXR initialized, viewport switched to XR`, `player rig ready (XR)`, `XR session begun at 90 Hz; asked for 120 Hz`, `display refresh rate now 120 Hz`, `head tracked at (0, 1.22, 0)`, and no foveation warning (but see M1b+M2b: the warning is Godot 4.7.2's on Compatibility and prints once at the first XR frame drawn, so this run most likely drew none before the Guardian dialog; M0a's "force-disabled on the 2D scene" was the same engine warning); then a Guardian dialog (tracking lost, room too dark) covered the app within a second, the app's frames throttled to ~1 FPS, so the controllers were never seen, the 10 s frame summary never printed and no clean VrApi Stale=0 line is attributable to the app (the system's line reached FPS=120/120 Stale=0). The guardian was not paused (not permitted). Remaining: the review rounds' behaviour has not run on the headset yet (the focus lines, ticks running only with focus, the 10 s summary with its unfocused count, tick lengths by display step); rerun on a worn (or lit) headset and record the controllers' first-pose lines, the frame summary (expect 0 frames with 0 or 2 ticks) and VrApi Stale=0; confirm the tracker's pose is named `grip_pose` (the first-pose line names it; without it the hands never track); the hands are placeholder boxes; level restart must stay in place (`World::restart()`, never a scene reload or a new rig: see *Architecture*). |
| M1a: core for "find the fun" | `m1a-time-core` | fac5947 | `native/core` only (no Godot changes; the sample `game.rs` is untouched). New modules: `fixed` (mm/mm·s⁻¹/µs units, `Vec3`, rounded mul-div, isqrt, `with_length`, `lerp`), `shape` (`Aabb`, sphere and capsule, exact integer swept tests), `clock` (`TimeTunables`, `TimeModel`, `WorldClock`: scale in parts per million (floor clamped to at least 1 ppm, burst rate to at least 0.1), speed over a 50 ms real-time window with a deadzone, head and hand weights, linear rise 50 ms / fall 200 ms by real time, 80 ms action bursts delivered at real-time speed, fractional-µs carry), `level` (`LevelDesc`: boxes and the turret point), `bullet` (pool of 512 slots that refuses when full, flight computed from origin and age, swept against boxes and grown targets in pieces of at most 16 m, team filter), `world` (`World::step` into a caller-owned event buffer that never grows, one turret firing at the head every 2 s of world time at 4 m/s, head sphere and torso capsule, FNV digest for tests and replay checks, not per tick). 45 new unit tests (fixed 5, shape 5, clock 13, bullet 11, world 11), including rise/fall timing at 72/90/120 Hz, tunnelling, dodging only because time is slow, the turret's per-tick shot cap and backlog drop, digest coverage and bit-identical replays. Mutations caught: no deadzone, flipped smoothing asymmetry, endpoint-only collision, skipped burst, per-tick speed with no window, head weighted like a hand, no µs carry, no sub-tick turret flight, own-team hits, capsule side ignored, long steps not split, pool overfilling; after review also: no shot cap, backlog miscounted or not dropped, capsule axial-span check removed, ties won by targets, left hand ignored, each part of the digest dropped, zero floor or burst rate allowed. Remaining (M1b): the Godot bridge (quantizing poses, tunables `.tres`, bullet drawing, the scale gauge), the turret on the headset and tuning by feel. Note for M1b: `Poses.head` is used both for time-scale motion (which wants a neck point, since the eyes swing ~10 cm when the head turns) and as the head hitbox, torso anchor and turret aim (which want the eyes); the bridge must pass both, or the core must take an offset. |
| M2a: hands, guns, props and throwing (core) | `m2a-guns-core` | acc1946 | `native/core` only (no Godot changes). **Poses:** the M1a note is resolved by passing two head points: `Poses.eyes` (head hitbox, torso anchor, turret aim) and `Poses.neck` (time-scale motion; the clock ignores the eyes). A fixed offset can't work, since the neck sits behind the eyes in whatever direction the head faces; the bridge computes both from the headset pose. `TickInput` gains `hands: [HandInput; 2]` (forward and up directions, any length, rescaled to `DIR_ONE` = 2^14; grip and trigger). New: `fixed::Frame` (hand frame, local x right / y up / z forward), `Shape::core_distance`, public `Aabb::grown`. **`weapon`:** pistol (5 rounds), shotgun (2 shells, 6 pellets: one centred plus a fixed 72° ring at tan 0.09 ≈ 5.1°), SMG (3 bursts of 3, 70 ms apart); ammo counts trigger pulls; cooldowns and burst gaps in world time; a pull during cooldown is ignored (not queued); empty pulls click; per-gun muzzle and snap grip in the hand frame; player bullets 10–12 m/s (turret 4 m/s). **`prop`:** 7 kinds (3 guns, bottle, ashtray, mug, bat), each a sphere or capsule; states Resting / Held(hand, grip) / Thrown / Falling; flight is closed-form ballistic in world time (`origin + v·t + ½gt²`), at most one bounce (restitution 0.3, friction 0.6), then a floor stops it and a wall drops it straight down; hands pass through tables and floors, so a prop let go inside a level box is first pushed out along the shortest axis (one pass over the boxes, to 1 mm past the face), a box contact counts only while moving into the face it is on, and a bounce never reflects a velocity already moving away; collision doesn't rotate (spin axis + rate are for drawing only). Props are a fixed array from the level (at most 32). Hands: a 16-sample real-time tracker per hand; throws use the velocity averaged over 60 ms (capped at 25 m/s); releases ≥ 1.5 m/s are lethal throws and an action, slower ones drop. Grab: a grip press takes the nearest free prop whose surface is within 100 mm (guns snap to their grip, other props keep their offset). Catch: a flying prop that passes within reach of an empty hand holding its grip. **World:** three phases a tick (real-time hands at the tick's starting world time; the clock, with this tick's actions as the burst; world-time bullets, props, late SMG rounds, turret). SMG rounds that come due mid-tick fly from their due time, and each buys a burst on the next tick. Bullets now also hit held props (`BulletBlocked`) and foes; the turret is a generic `Foe` with a capsule (r 150 mm, 500 mm tall below the muzzle) that a player bullet, a thrown prop (`TargetHitByProp`, swept with the prop's bounding radius) or a punch (`TargetPunched`: fist (r 50) or a held prop's tip swept since last tick, hand speed over 30 ms ≥ 2 m/s) destroys (`TargetDestroyed`, once), and it stops firing. `MAX_EVENTS_PER_TICK` recounted to 607 (bullets 512 + turret 16 + 2 × 23 per hand + 32 props + 1 foe). The test room gets a 1.6 × 0.5 m table 40 cm in front with a pistol, shotgun, SMG, bottle and bat. Digest covers props, hands (trackers, buttons), foes, real time, eyes, targets and the carried action. Per-tick cost of the new loops: props scanned once (flight) plus once per grip press, each flying prop swept against 7 boxes, 2 hands and the foes; punches sweep 2 probes per hand against the foes; hand velocity walks ≤ 16 samples. 48 new tests (fixed 1, shape 1, weapon 6, prop 4, world 36; one clock test extended to swing the eyes): grab nearest within reach only, press edge; throw with the averaged velocity from the release point (12 mm last-frame jitter moves it ≤ 200 mm/s); slow release drops with no burst; exact ballistic arc in world time, slow time flies under half as far; catching a falling gun, an open hand doesn't (it bounces once and lands on the floor); held trigger fires once; pistol 5 then clicks; cooldown in world time (5 shots at real time vs 2 in slow time for the same pulls); SMG burst 3 rounds exactly 70 ms of world time apart within 20 ticks; shotgun pellets from the muzzle in the fixed pattern; fire, throw and punch each buy a burst; pistol shot and thrown gun destroy the turret, which then never fires; held bat blocks a turret bullet; punch at 3 m/s hits at first contact, 1 m/s goes in without effect; bat tip hits; worst-case tick (full pool, both shotguns firing into it, 512 hits) never grows the buffer; bit-identical replays with hands; digest coverage. After review: props let go inside the table (near its edge, deep inside, and thrown up from 5 mm inside its top) come out, bounce at most once and rest outside every box; a flight starting inside a box and leaving touches nothing; throws capped at 25 m/s; a held gun blocks too; letting go mid-burst ends the burst; falling props drop through the turret, thrown ones kill it; a thrown bat hits with its length; catch reach counts the prop's radius; a punch is swept through a tick longer than the contact zone; the hand's up places the muzzle; a held prop keeps its offset and turns with the hand; a bounce uses the velocity at contact; the punch window is short enough that a quick jab lands on first contact; flight ends after its lifetime; a destroyed foe can't be punched again. Mutations caught (28): grab farthest, reach ignored, last-frame throw, slow release throws, throw/fire/punch not an action, release before placing held props, props flying in real time, no gravity, catch without grip, no trigger edge, no cooldown, burst rounds with no action or not flown late, shotgun ring changed, no empty click, turret firing when dead, thrown props not lethal, held props not targets, blocked reported as a hit, punch at any speed, no bat tip, events undercounted, digest skipping props or hands, bouncing more than once, clock reading the eyes; after review (19 more): the old stuck-in-box behaviour, no push-out, no moving-away filter, bounce reflecting an outward velocity, no throw cap, held guns not blocking, no `stop_burst` on release, falling props lethal, foe hits by radius instead of bounding radius, catch reach without the prop's radius, punch at the end point only, `HandInput.up` ignored, grabbed props losing their offset, held axis not following the hand, bounce at end-of-tick velocity, punch window 60 ms, flight lifetime never ending, punching a dead foe. Remaining (M2b): the Godot bridge (head eyes/neck points and hand frames quantized, grip/trigger, `PropView`s and guns drawn, events to haptics), tuning on the headset (all new numbers are untried defaults). Known simplifications: walls and floors see a capsule prop as a sphere of its radius (a thrown bat's tip can poke through a wall; foes and held-prop blocking use the full shape); the push-out is one pass in box order, so overlapping boxes could leave a prop inside an earlier one; `Frame::new` needs a perpendicular forward and up (the bridge passes an orthonormal basis); a bat swing's tip speed isn't measured (the hand's is), a held prop's middle doesn't punch (only the fist and the tip), and an empty hand holding its grip next to a throwing hand can catch the throw at once. |
| M3a: enemies, waves and the level's flow (core) | `m3a-enemy-core` | 8a89bd3 | `native/core` only (no Godot changes). **`enemy`:** one body (head sphere r 120 at 1.65 m, torso capsule 0.9–1.4 m r 180, from the feet) in three kinds: pistol (aims at the eyes), shotgun (aims at the chest, 500 mm lower; nearer standoffs are authored), fists. State machine Waiting → Entering (doorway → first waypoint) → Advancing (the rest of the authored path) → at the standoff: a loaded gunman goes Aiming (the telegraph: fires exactly `telegraph_us` = 700 ms of world time later) → Firing (recovers 600 ms, at least every gun's cooldown) → Aiming again; an empty gun is dropped (`EnemyDisarmed`) and the enemy charges like a brawler; brawlers go Charging (run at 3 m/s to 650 mm from the eyes) → WindingUp (400 ms, committed: re-plans don't turn it, so leaning away dodges) → strike (fist 550 mm ahead of the shoulder, r 120, against the head and torso) → Charging. No flinch. Movement is closed-form per leg (`from + (to − from) × elapsed × speed / length`, arrival rounded up), so it neither drifts nor stalls in slow time; `Enemy::predict` gives the exact future position along the path (for aim-bots). Transitions are reported as `Act`s at their exact world time, at most `MAX_ENEMY_STEPS` = 8 per enemy per tick (a backlog waits, nothing drops); re-plans (face the player, re-aim a charge) run every 100 ms of world time, staggered by slot. Caps: `MAX_ENEMIES` 12 per level (the rest of a level's list is ignored), `MAX_ACTIVE_ENEMIES` 4 alive at once (a due spawn waits for a place). **Weapons:** an enemy's gun is a real prop (`PropState::Carried`, not grabbable, following the enemy), fired through `Gun::pull` with the gun's stats (ammo, pellets, cooldown) at the enemies' 4 m/s, aimed along an `aim_frame` from the muzzle (shoulder + 550 mm) at the eyes or chest as they are at the moment it fires, the bullets flown from that moment (late within the tick). The world reserves a prop slot per armed enemy, so the level's props get `MAX_PROPS` minus those. **Deaths:** a player bullet, a thrown prop or a punch (M2a's rules, now swept against each enemy's head and torso) kills at once: `TargetShot`/`TargetHitByProp`/`TargetPunched` then `EnemyKilled(Kill { enemy, cause, pos, facing, at, impulse, gun })` (the impulse is the bullet's, prop's or hand's velocity, for the shatter); its gun pops up towards the player as a Falling prop (2.5 m/s up, 1 m/s towards), catchable and fireable with what ammo it has left. An enemy bullet or strike on the head or torso is `PlayerKilled { cause }` and `Phase::Dead`. **Flow (`world`):** `Phase` Start (the room runs, no enemies; the start object is a sphere of 100 mm, a grip press within reach starts the level: `LevelStarted`) → Playing (wave 0 a second later; each next wave 1.5 s of world time after the last of the previous dies; enemies also have a per-spawn delay; `EnemySpawned`, `WaveCleared`) → Won (`LevelWon`) or Dead. Won and Dead freeze the world (a step does nothing but note the grips); a grip press on the start object then restarts and starts the level in the same tick (`Restarted`, `LevelStarted`), exactly as a fresh world's first tick would. `World::restart` resets every pool in place (clock, bullets, props, enemies, hands, targets) and allocates nothing. A level without a start object is a sandbox: it plays at once and hits on the player are reported but don't kill (the M1a/M2a tests use one). **Level:** `LevelDesc` gains `box_kinds` (floor/ceiling/wall/cover/table, parallel to `boxes`, for M4b to build the room from), `player_spot`, `start`, `doorways` and `enemies: Vec<EnemySpawn { kind, wave, delay_us, doorway, path }>`; `turret` is now an `Option` (the test room keeps it as a fixture; `Foe` is `Turret` or `Enemy(slot)`). `LevelDesc::arena()` is the one level, documented in a comment: an 8 × 8 × 3 m grey room (x ±4 m, z −5.5..2.5 m, the player at the origin facing −z), four doorways (two front, one each side), two 1 m cover blocks and a 0.9 m low wall, the M2a table 40 cm in front with pistol, shotgun, SMG, bottle, mug, ashtray and bat, the start object floating over it at 1.3 m, and 9 enemies: wave 0 two pistols behind the cover; wave 1 a shotgun from the left (standoff 2 m away), a pistol behind the low wall and a brawler from the right; wave 2 a pistol, a shotgun, a brawler (+0.6 s) and a pistol (+1.2 s). Brawlers' paths end beside the table so they charge from the side, clear of it (enemies don't collide with boxes). **`bot`:** `Bot::input(&World) -> TickInput`, `scripted_run(level, tunables, max_ticks) -> RunReport` and `scripted_loop(level, tunables, runs, max_ticks) -> Vec<RunReport>` (one world, restarted by grabbing the start object after each win or death, as soaks will run it): a superhuman scripted player for tests and headset soaks (stands still, waves its left hand to keep time near real speed, presses start, takes the nearest gun with ammo, shoots gunmen soonest-to-fire first with exact lead from `predict` and a line-of-sight check, one shot per enemy in flight, drops empty guns for the next, punches brawlers that come within 1.3 m). Outside play it forgets everything about the last run but whether its grip is down (and presses the start object on its first tick, opening the hand first if needed), so every restarted run is bit-identical to a fresh world's run. It wins the arena in about 10 s, 9 kills, the same digest every run, looped or fresh. **Events:** `MAX_EVENTS_PER_TICK` recounted to 860: M2a's terms with punches per live foe (1 + 4) and kills per foe (13), plus per active enemy its spawn and 8 transitions × (a shot + a hit or refusal per pellet), the player's death and 4 flow events. **Digest** adds the enemies, the turret, the phase and the wave. **Tests:** 39 new (enemy 12, level 1, allocation counter 1, world flow 25) plus an ignored bench; the first 34 written first and seen failing against stubs (32 red; the 2 layout/counter tests and all 95 M1a/M2a ones green after the refactor), the rest added after review: legs exact in world time; walking the path (and `predict` agreeing); barely moving in slow time; the telegraph's full length before every shot, the bullet flown from the fire moment; still player shot in the head → `PlayerKilled`, world frozen (digest unchanged while moving); dodging after the shot survives; brawler reaches and kills a still player, misses one who leans away, dies to a 3 m/s punch (1 m/s does nothing and it kills you); a charge re-aims on the cadence, a windup doesn't; each cause kills at once (bullet, thrown bottle, punch), the dead enemy never fires again; its gun pops up, is caught and fires with its remaining ammo; pistol 5 and shotgun 2 × 6 then disarmed and charging; waves 2/3/4 in order after their delays, then Won and frozen; at most 4 alive, 12 enemies, 32 props, the next comes in when one dies; restart from Dead and from Won `==` a fresh world with equal digests, the same storage and zero allocations (a test-only counting global allocator, the core's one `unsafe`, `#![allow]`ed in `alloc_count.rs`), and the same run afterwards; grabbing the start object when dead restarts and starts in one allocation-free tick; zero allocations over 3000 ticks of a four-enemy fight; the worst event tick (full pool, four shotgunners firing 4 times each, two player shotguns, falling props) stays under the bound and needs the enemies' share; digest coverage; the bot wins deterministically; after review: the bot loops 4 restarts and wins each with a report (digest included) equal to a fresh run's; the bot holds fire when a wall blocks every line (and fires without it); dying with a gun held (grip down), letting go and pressing the start object restarts with the table guns full again (moving to it with the grip still down does nothing); restart clears a carried SMG action; the dropped gun's toss points at the player at the toss speed; a late SMG round in the killing tick passes through the corpse; spawns walk from their exact due time (or, held back by the cap, from the start of the tick they come in); the worst event tick now includes the four spawns, and the per-enemy budget is checked term by term. **Mutations (30, all caught):** no telegraph, enemies never placed, `predict` stopping at the current leg, double walk speed, bullets not killing the player, Dead not frozen, dead enemy keeping its gun, enemy pulls not using ammo, no active cap, no wave delay, no per-spawn delay, restart keeping the clock / hands / stale targets, enemy events not counted, digest skipping enemies / the phase, strikes at any distance, punches / thrown props ignoring enemies, the start object at any distance, charges never re-aimed, never won, wrong wave counted as cleared, enemy shots not flown late, shotgunners aiming at the eyes, re-plans not staggered, recovery shorter than the cooldown, windups re-aimed, the dropped gun not tossed (the last three after adding tests for them). After review (10 more, all caught): the bot not resetting between runs, the Dead world not noting grips, restart keeping used ammo or a carried action, the gun tossed away from the player, the bot ignoring line of sight, `kill` not rebuilding targets, spawns walking from the tick's end or from a long-past due time, the spawn term dropped from the enemy budget (caught by the term-by-term check, since no reachable tick fills the whole budget). **Bench** (release, this Mac, `worst_case_tick`, ignored by default): four enemies walking and firing, 512 bullets, every prop thrown, the player firing an SMG: mean 50–55 µs, max 60–99 µs a tick across runs (the bullets dominate: each of 512 sweeps against 13 targets; enemies themselves are a few timer compares and an interpolation each). Known simplifications and quirks: a trade in one step (the player's bullet kills the last enemy while an enemy bullet hits the player) ends Dead, not Won (the bullets are resolved before the flow check, and death freezes the world); in the tick that restarts from Won or Dead, the world resets the hands (grips up) and then reads this tick's grips as presses, so a second hand with its grip already down over a prop grabs it in that same tick (a phantom grab); enemies don't collide with boxes or each other (paths are authored clear; overlapping enemies can share a spot); no flinch, no reposition after a shot, no gun hitbox (a thrown gun kills, it doesn't disarm); bullets in flight are swept against where enemies stood at the end of the last tick (one tick's walk, ~12 mm); a Waiting enemy's gun sits Carried at its doorway (the view hides it); Won freezes at once (a shatter must animate on presentation time); the start object counts only grip presses, and a Dead/Won world notes grip changes (so its digest changes if the grips do). Remaining (M3b/M4b): the Godot side: `EnemyView`s and the gun props drawn from `World::enemies`/`props`, the telegraph glint and raised arm, the shatter from `Kill`, the start object, the room built from `box_kinds`, win/death presentation, and `Bot` driving a headset soak. All the new numbers are untried defaults. |
| M1b+M2b: the world in the game (bridge, room, bullets, props, haptics, tunables) | `m1b-bridge` | 3aaa1b1 | **Bridge** (`native/godot/src/game_world.rs`, class `GameWorld`, the `World` node under `GameRoot`; `GameRoot` only finds it, hands it the rig and calls `tick(snapshot, tick_us)` after sampling the rig): owns `World::new(LevelDesc::arena(), tunables)`, steps it once per tick into an event buffer made once, routes the events, syncs the views; one bridge call a tick, no GDScript, no node made or freed after load. **Input** (`game_core::pose`, new, the core's one float boundary, unit-tested): positions rounded to mm; eyes = the HMD origin, neck pivot = 80 mm down and 90 mm back *in the head's frame*; a hand's position is its controller's `grip_pose`, its forward/up the `aim_pose`'s -z/y made orthonormal (Gram-Schmidt, fallbacks for degenerate bases) and scaled to `DIR_ONE` (the guns' muzzle/grip offsets are in this frame, so the barrel is where the controller points); the rig now reads `aim_pose` too (`HandInput.aim`, `None` off the headset and in scripts = the grip basis; scripts may pass `"aim"`); a hand whose aim pose has no data this frame, or that is untracked, keeps its last aim, so a held gun doesn't snap. **Zero-length tick:** a tick of 0 doesn't call `World::step` at all; the next tick's poses are measured over its real length, which covers the skipped frame (tested with the display-time seam). Cosmetic effects of skipping the views too: a flash stays up one frame longer, and on a stall a held prop lags its glove by a frame. **Room** (`room.rs`): one `ArrayMesh` surface from `LevelDesc::boxes`/`box_kinds` plus a dark panel per doorway on its nearest wall, vertex-coloured, one per-vertex-lit material whose albedo is the end-of-level tint (pale green won, dull red dead); `main.tscn`'s placeholder room is gone; the M0b light and environment stay, no shadows anywhere. **Palette** (`look.rs`): desaturated cool greys for the room; enemies magenta (the only saturated warm colour); enemy bullets hot yellow-white fading to orange, player bullets cyan (unshaded); guns near black with a grey slide; props muted naturals; start object mint; flashes pale yellow. **Bullets** (`bullet_field.rs`): one `MultiMeshInstance3D`, instance per pool slot (dead = zero transform), one `set_buffer` a tick only when something changed, fixed custom AABB, `visible_instance_count` = the highest live slot + 1 (the pool fills the lowest free slot; in GLES3 setting it is just a number while the server keeps no data cache, which transform-only `set_buffer` never makes), set only when it changes; each bullet one pointed streak stretched back along its velocity (the distance covered in 60 ms of world time, 120–700 mm, never past the muzzle); no per-instance colours (in Compatibility they make the server repack and copy the buffer each upload): a player's bullet has its x column mirrored and the shader colours mirrored instances cyan (`determinant(MODEL_MATRIX)`); the buffer is checked for copy-on-write moves each upload (0 seen, windowed GL and headless). **Props** (`prop_views.rs`): one node per prop slot (level props and enemies' guns), mesh per kind (pistol, shotgun, SMG built from their stats so the barrel ends at the core's muzzle and the handle at the hand; bottle, ashtray, mug, bat), held props drawn in the hand frame, flying ones with the core's spin, carried guns hidden until their enemy comes in; unchanged resting props skipped. The glove stays visible while holding (the simple option). **Flashes** (`effects.rs`): a pool of 8, shown 3 frames at the muzzle on `GunFired`/`EnemyFired`. Empty click: a haptic only (no audio yet). **Haptics** (`haptics.rs`): grab/catch, fire, click, throw, block, punch, start, death, and a near miss (an enemy bullet within 300 mm of the eyes, found in the bullet buffer's own walk, once per bullet) on both hands; at most one pulse a hand a tick (the strongest), a faint one 100 ms after the hand's last; through `XRInterface.trigger_haptic_pulse("haptic", "/user/hand/left" | "/user/hand/right")` on the headset (the top-level paths, `StringName`s made once: 4.7.2 builds a String a call to map a tracker name like `left_hand`), and always into a 64-entry log the tests read. **Gauge:** a bar on the left wrist (a child of the rig's left hand) whose fill is a shader uniform set when the scale moves by 1/256; shown by the tunables' `show_scale_gauge` (on). **Tunables** (`tunables.rs`, class `GameTunables`, `res://tunables.tres`, empty = the core's defaults): all 98 leaves of `WorldTunables` as grouped `int`/`Vector3i` properties, generated with the conversions from one table, clamped into each field's range; `GameWorld.tunables` in `main.tscn`. **Enemies (minimal):** a placeholder body per slot (legs, torso capsule and head sphere at the hitboxes' sizes, a black visor for facing), shown while active. **Flow:** the start object (mint sphere of the start radius) shows outside play; Won/Dead tint the room and bring it back; grabbing it restarts in place (`Restarted`, routed in order: it clears the flashes and the haptics asked for so far, so the new run's start pulse, later in the same tick, goes out); `restart_level()` calls `World::restart()`. **Warming:** the first 3 frames draw every view (props, enemies, a bullet, the flashes, the start object) at 1/1000 scale just ahead of the camera, without stepping. **Bot:** `--bot` (or `set_bot(true)`) feeds `game_core::bot` input to the world (the real tick length kept) and shows its eyes and hands on the rig (the desktop camera follows the eyes); `make smoke` now runs `--demo-poses --bot`; `make run ARGS=--bot` shows a looping playthrough (`make run -- --bot` would hand `--bot` to make). New core API: `World::eyes()`. **Tests** (`tests/suites/world_tests.gd`, 128 checks; `player_rig_tests.gd`: an untracked hand keeps its aim): the room is one surface of 36 vertices per box and doorway with the arena's bounds; the tunables resource and a new one equal the core's defaults, spot values, each of the 98 properties reaches the core and its own field, a changed value reaches the world; warming draws every view without stepping; a stalled display time steps nothing, the next tick does; scripted poses start the level with the left hand, grab the table pistol (drawn at its grip; the barrel follows the aim pose; the snapshot carries `aim`), fire (one bullet in the world and in the multimesh buffer, a flash that goes after a few frames, a fire pulse on the right only), shoot the first enemy dead when it aims, then lean 20 cm from the second's shot (a near-miss pulse on both hands, no hit); the haptic rate limit (three asked in a tick, the strongest sent; a faint one waits 100 ms); the held pistol is not mirrored, a player's bullet is (determinant < 0) and an enemy's isn't, only the live slot is drawn, the gauge's fill follows the time scale through its changes, an enemy bullet far from the head gives no near-miss pulse, the enemy's flash points at the player; the bot plays to Won in exactly the core's own `scripted_run` ticks with an equal digest, 9 kills, 3 waves, no death, a green room, the start object back, no tick with two pulses on a hand, no buffer copy; its grab restarts in place and plays on, the start pulse on both hands (a stronger pulse asked for that tick is dropped); `restart_level()` returns to Start with world time 0, no bullets drawn, the table's props and their views back; the scene's node count is the same throughout (play, restart, after). Rust: 6 `pose` tests (rounding, NaN and saturation; the neck in the head's frame, turned, looking down, scaled; turning moves the eyes, not the neck; orthonormal hand directions with fallbacks; a tick input's positions from the grip and directions from the aim). **Mutations** (APFS clone, 30, all caught): zero-length tick stepping, neck offset sign, neck offset in world space, forward +z (Rust and through the bridge), truncating to mm, up not orthogonalized, hand position from the wrong pose, no buffer upload, dead slots left drawn, near misses never counted, grab pulse on the wrong hand, strongest pulse not kept, two pulses a hand a tick, the faint gap ignored, a tunable mapped to the wrong field, tunables not loaded, held props hidden, no doorways, no won tint, the start object never shown again, two world ticks a frame, `restart_level` not restarting, enemies never drawn, flashes never hidden, flash timer stuck, no warm-up, bot input ignored, gauge never set, aim pose ignored; after review, 8 more, all caught: the near-miss radius ignored, the gauge set only once, player bullets not mirrored, held props mirrored, the enemy flash pointing backwards, `Restarted` ignored, an untracked hand's aim dropped, every bullet slot drawn (the faint gap, hidden flashes and the aim pose survived the first round and are caught by tests added after it; the two pulse-limit mutants were rewritten, the first try at one being unrealistic); one equivalent mutant removed (invalidating prop views on restart: the change check already redraws every prop that moved). **Cost at the caps** (the reviewer's stress bench, release, this Mac: 512 bullets and every enemy active): the bridge 244–257 µs mean a tick, p99 ~390 µs, max up to 1.15 ms, of which `World::step` ~189 µs; estimated 0.5–1 ms on the Quest 3 (inside the 8.33 ms frame, not measured there). Not in that headless figure: the per-tick `glBufferData` of the 24 KB bullet buffer whenever a bullet is live (render thread, GPU driver). **Cost in play** (release, this Mac, `bridge_cost()`, the bot's whole run, input + step + events + views, wall clock): mean 18–20 µs a tick, p50 15–20, p99 50–70, max 67–134 µs over five runs (headless and windowed) (the run's busiest moment has at most 9 bullets; the core's own worst-case bench is 50–99 µs with 512). **Headset** (Quest 3, `make quest-install` once, room dark): installs and runs; logcat: the extension and layer loaded, `OpenXR initialized`, `player rig ready (XR)`, focused, head tracked, 120 Hz, the 10 s summary `1196 ticks in 1196 frames, frames with 0 ticks 0, with 2+ ticks 0; 1194 on time, 1 late`, VrApi `FPS=120/120, Stale=0, App≈1.85 ms, GPU%≈0.61` (in the Start phase: nobody played); no ERROR; then the Guardian took focus at ~13 s (ticks held, as designed). Godot logged `Foveation with subsampled images was enabled, but rendering features are in use that have forced it to be disabled` once, at the first XR frame drawn. That is the engine, not the scene: in Godot 4.7.2 `OpenXRAPI::pre_draw_viewport` asks for subsampled images by default and GLES3's `render_target_is_subsampled_allowed()` always says no (`texture_storage.h`), so on Compatibility it prints once whatever the scene; harmless (it is about Meta's subsampled layout; the FB fixed foveation profile still applies); fixed on Godot master. M0b's run ("warning gone") most likely never drew an XR frame before the Guardian covered it. **Untried in the headset (all feel values are defaults):** the neck offset, the aim-pose hand frame and gun meshes' fit in the hand, bullet streak width/trail, flash size and length, every haptic strength and length and the 100 ms faint gap, the 300 mm near-miss radius, the gauge's place on the wrist, the palette and tints. **Remaining:** enemies' telegraph, shatter and arm (M3b); audio (click, whizz); recoil; the glove/held-prop look; a stress-scene cost measurement at the caps; the soak with the bot on the headset. |
