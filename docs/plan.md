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
| M0a Quest pipeline | `m0a-quest-pipeline` | aef16cf | Ported from pfp, trimmed: `make native-lib ANDROID=1` (NDK clang; `libgame_godot.so` and the `android.arm64` entry, `reloadable = false` kept), `native/xr_layer` (crate `game_xr_layer`, pfp's mutable-format-bit layer renamed; its manifest is `openxr/1/api_layers/implicit.d/game_xr_layer.json`, shipped as a `.gdextension` dependency), `make android-template`, `make openxr-vendors` (5.1.0-stable, pfp's sha256), the "Quest" preset (`com.bangbang.superhot`, Gradle, arm64, OpenXR, Meta plugin), `[xr]` settings (OpenXR on for Android only, Local Floor, foveation 2 dynamic), `tools/quest_export.sh` (fails an APK without the extension or the layer; checked by exporting with the layer removed), `make quest-apk` / `quest-install` / `quest-log`, `tools/with_headset_lock.sh` on pfp's own lock dir (`HEADSET_LOCK_DIR`), `make check-headset-lock` and `make check-quest-export` in validate. `GameRoot` switches the viewport to XR when OpenXR initialized and asks for 120 Hz (`game_core::display`). `make validate` passes, also in a clean copy without `addons/`/`android/`. On the Quest 3 (`make quest-install`): installs and launches; logcat shows `game_godot 0.1.0 loaded (android aarch64)`, the layer loaded and stripping the bit, the session reaching FOCUSED, `display refresh rate now 120 Hz` and VrApi `FPS=120/120, Stale=0`. After review: Godot's editor runs (`--import`, exports) ran `adb kill-server` at exit outside the lock (measured: the adb server died on every `--import`), now stopped per project by `[editor_overrides] export/android/shutdown_adb_on_exit=false` (measured: the server survives; the user's editor settings untouched; pfp's own editor runs still kill it); the editor still polls adb read-only. The lock self-test now checks that the default lock is pfp's, catches bare `adb` and an unlocked export or vendors import (tested on a fixture), and checks the override; `check-quest-export` runs `tools/quest_export.sh` with a stub Godot (a full APK passes; a missing layer, an empty or non-ELF extension library, a missing manifest or `extension_list.cfg` entry, a log ERROR or a failing Godot each fail and leave no APK); `xr_layer` has tests for a usage without the bit, a failed swapchain and a failed instance (each kills a mutant); `quest-apk` fails clearly without the templates' `version.txt`. Remaining: Godot warns foveation was force-disabled on the 2D sample scene (recheck with M0b's 3D rig); `GameRoot::ready` connects the XR signals again on every ready (fix in M0b's rig); an unworn headset may hold the launch behind a Guardian dialog (quest-install reports it; pausing the guardian as pfp's soaks do was not permitted here); the post-review log-format change is not yet reinstalled on the headset. |
| M0b Player rig and 3D main scene | `m0b-player-rig` | 197bd89 | `main.tscn` is now a 3D room placeholder (8 × 8 m floor, four walls, two cover blocks and a table, vertex-lit `StandardMaterial3D`s, a `DirectionalLight3D` without shadows, a flat-colour `WorldEnvironment`, `PlayerStart` at the origin) under `GameRoot` (now a `Node3D`); the 2D sample (`game_core::game`, the 2D drawing) is gone. **`PlayerRig`** (`native/godot/src/player_rig.rs`, base `XROrigin3D`) builds an `XRCamera3D` and two placeholder gloves (vertex-lit boxes, blue left, orange right, hidden while untracked) and produces one `InputSnapshot` a tick (`input.rs`: head transform, and per hand grip-pose transform, tracked, trigger and grip values and buttons) from one of three sources: XR (`XRServer`'s HMD transform; the `left_hand`/`right_hand` trackers' `grip_pose` pose and the `trigger`, `trigger_click`, `grip`, `grip_click` actions of `openxr_action_map.tres`; `StringName`s made once, no allocation per tick), the **flat rig** when OpenXR did not initialize (`flat.rs`; bindings in README *Flat rig*: click captures the mouse, Esc releases, mouse looks and the hands follow the view, WASD moves the head within the 2 × 2 m play space, C crouches, Space raises both hands, Z/X punch left/right at 4 m/s, arrows move both hands, LMB/RMB = right/left trigger, Q/E = left/right grip; the desktop window runs vsync off, capped at 120 fps, since a tick is 1/120 s), or a **scripted source** (`script_poses(Array[Dictionary])`, one per tick, last held; `script_demo()`, a deterministic sway that `make smoke` plays via `-- --demo-poses`; `drive_flat(Dictionary)` replaces the devices with a test's controls). An untracked hand reports its trigger and grip at 0 and released and keeps its last transform, whatever the source (`InputSnapshot::released_when_untracked`), so a controller dropping out with the trigger held fires nothing. **Ticking:** see *Frame rate* (decided here): `GameRoot._process` (Rust) ticks exactly once per frame; the tick's length is the predicted display time's step in whole periods (1 on time, 2 after a late frame, at most 4, 0 when stalled; 1/120 s on the desktop) so speeds stay true on late frames; the refresh rate is cached from `session_begun`/`refresh_rate_changed`; no tick runs while the session lacks focus (initialized from `OpenXRInterface.get_session_state()` when OpenXR starts, then `session_visible`, `_synchronized`, `_stopping`, `_loss_pending` hold, `session_focussed` releases), those frames counted apart; the rig is sampled once per tick; frames are counted against Godot's frame numbers and display steps (`game_core::display::{tick_us, tick_length_us, refreshes_between, DisplaySteps}`, unit-tested) and summarised after 10 s; `physics_ticks_per_second=120`. No GDScript runs per frame; no `Label3D`. **M0a leftovers:** the XR signals are connected in `PlayerRig::enter_tree` and disconnected in `exit_tree` (tested: each of the seven session signals has one connection across remove/re-add, none when freed). Tests: `tests/suites/game_root_tests.gd` (scene loads with a rig, flat path headless, one tick per frame over 30 frames, 8333 µs ticks, frames without a tick counted when processing pauses, no ticks and separately counted frames while unfocused, each holding signal, the cached refresh rate (from `refresh_rate_changed` and `session_begun`), which session states hold ticks, and, through a test seam that injects the predicted display time (`PlayerRig.inject_display_time()`), ticks of 1, 2, 0, 3 and (clamped) 4 periods and one period after a hold; signal connections) and `tests/suites/player_rig_tests.gd` (scripted poses drive the snapshot, gloves and camera tick by tick; untracked hand hides and stays put; an untracked hand's buttons released and its last transform kept; scripted defaults (`head_tracked`, press thresholds at 0.4/0.49/0.5/0.6); flat walk speed, play-space clamp, punch speed and reach, triggers and grips by hand, look turns view and hands, and from the start pose (`reset_flat()`): C crouch speed and depth, Space raise speed and height, arrow nudge speed and limit, pitch direction and limit, hand orientation following the view, W along the view after turning, diagonals not faster; demo moves); the test runner now awaits suites (they can wait for frames) and waits one frame first so added scenes get `ready`. Rust: `tick_us`, `tick_length_us`, `refreshes_between` and `DisplaySteps` tests. Mutations (APFS clone, 22 mutants): all caught (two ticks a frame, ticking in `_physics_process`, no disconnect, script off by one, hands/camera not moved, untracked not hidden, wrong punch hand, no clamp, hands ignoring view, look reversed, slow hands, press threshold, desktop tick, floor rounding, rate range, late-as-on-time, truncated refreshes, unrecorded extra ticks, frame-gap counter (caught after adding the paused-processing test), static demo); after review, 18 more, all caught: hand basis identity, forward yaw sign, crouch/raise/nudge ignored, pitch reversed, pitch unclamped, diagonal not normalized, untracked hand keeping buttons or taking the new transform, focus ignored, unfocused frames counted as gaps, `session_visible` not holding, refresh not cached, tick not clamped, stalled tick one period, strict press threshold, `head_tracked` default. Third round, through the display-time seam, 5 more, all caught: the baseline never updated, no step ever passed, the baseline kept across a hold, `session_begun` not caching the rate, the focused state holding. Not reachable headless: whether `enter_tree` applies the session state on OpenXR start (headset only). `make validate` passes (177 GDScript checks, 10 Rust core tests). Headset, round 1 only (the build before the review rounds; Quest 3, `make quest-install`): the first launch was held by a Guardian dialog (headset not worn); relaunched under the lock with `prox_close`, logcat shows `game_godot: OpenXR initialized, viewport switched to XR`, `player rig ready (XR)`, `XR session begun at 90 Hz; asked for 120 Hz`, `display refresh rate now 120 Hz`, `head tracked at (0, 1.22, 0)`, and no foveation warning on the 3D scene (M0a's force-disabled warning is gone); then a Guardian dialog (tracking lost, room too dark) covered the app within a second, the app's frames throttled to ~1 FPS, so the controllers were never seen, the 10 s frame summary never printed and no clean VrApi Stale=0 line is attributable to the app (the system's line reached FPS=120/120 Stale=0). The guardian was not paused (not permitted). Remaining: the review rounds' behaviour has not run on the headset yet (the focus lines, ticks running only with focus, the 10 s summary with its unfocused count, tick lengths by display step); rerun on a worn (or lit) headset and record the controllers' first-pose lines, the frame summary (expect 0 frames with 0 or 2 ticks) and VrApi Stale=0; confirm the tracker's pose is named `grip_pose` (the first-pose line names it; without it the hands never track); the hands are placeholder boxes; level restart must stay in place (`World::restart()`, never a scene reload or a new rig: see *Architecture*). |
