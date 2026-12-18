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

- Godot runs at real time, one physics tick per displayed frame at 120 Hz
  (`physics_ticks_per_second=120`). Ticks follow the display's predicted time, not the wall clock
  (see *Frame rate*).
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
| `shape` | Boxes, spheres and capsules; exact integer swept tests against them. |
| `broad` | `BoxGrid`: a grid over the level's boxes, built at load, so a bullet sweeps only the boxes near it. |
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
| `GameRoot` (rework) | Root of the level scene. Builds the `LevelDesc` from marker nodes, owns the `World`, steps it each physics tick, routes events. |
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
| M1a: core for "find the fun" | `m1a-time-core` | fac5947 | `native/core` only (no Godot changes; the sample `game.rs` is untouched). New modules: `fixed` (mm/mm·s⁻¹/µs units, `Vec3`, rounded mul-div, isqrt, `with_length`, `lerp`), `shape` (`Aabb`, sphere and capsule, exact integer swept tests), `clock` (`TimeTunables`, `TimeModel`, `WorldClock`: scale in parts per million (floor clamped to at least 1 ppm, burst rate to at least 0.1), speed over a 50 ms real-time window with a deadzone, head and hand weights, linear rise 50 ms / fall 200 ms by real time, 80 ms action bursts delivered at real-time speed, fractional-µs carry), `level` (`LevelDesc`: boxes and the turret point), `bullet` (pool of 512 slots that refuses when full, flight computed from origin and age, swept against boxes and grown targets in pieces of at most 16 m, team filter), `world` (`World::step` into a caller-owned event buffer that never grows, one turret firing at the head every 2 s of world time at 4 m/s, head sphere and torso capsule, FNV digest for tests and replay checks, not per tick). 45 new unit tests (fixed 5, shape 5, clock 13, bullet 11, world 11), including rise/fall timing at 72/90/120 Hz, tunnelling, dodging only because time is slow, the turret's per-tick shot cap and backlog drop, digest coverage and bit-identical replays. Mutations caught: no deadzone, flipped smoothing asymmetry, endpoint-only collision, skipped burst, per-tick speed with no window, head weighted like a hand, no µs carry, no sub-tick turret flight, own-team hits, capsule side ignored, long steps not split, pool overfilling; after review also: no shot cap, backlog miscounted or not dropped, capsule axial-span check removed, ties won by targets, left hand ignored, each part of the digest dropped, zero floor or burst rate allowed. Remaining (M1b): the Godot bridge (quantizing poses, tunables `.tres`, bullet drawing, the scale gauge), the turret on the headset and tuning by feel. Note for M1b: `Poses.head` is used both for time-scale motion (which wants a neck point, since the eyes swing ~10 cm when the head turns) and as the head hitbox, torso anchor and turret aim (which want the eyes); the bridge must pass both, or the core must take an offset. |
| M2a: hands, guns, props and throwing (core) | `m2a-guns-core` | acc1946 | `native/core` only (no Godot changes). **Poses:** the M1a note is resolved by passing two head points: `Poses.eyes` (head hitbox, torso anchor, turret aim) and `Poses.neck` (time-scale motion; the clock ignores the eyes). A fixed offset can't work, since the neck sits behind the eyes in whatever direction the head faces; the bridge computes both from the headset pose. `TickInput` gains `hands: [HandInput; 2]` (forward and up directions, any length, rescaled to `DIR_ONE` = 2^14; grip and trigger). New: `fixed::Frame` (hand frame, local x right / y up / z forward), `Shape::core_distance`, public `Aabb::grown`. **`weapon`:** pistol (5 rounds), shotgun (2 shells, 6 pellets: one centred plus a fixed 72° ring at tan 0.09 ≈ 5.1°), SMG (3 bursts of 3, 70 ms apart); ammo counts trigger pulls; cooldowns and burst gaps in world time; a pull during cooldown is ignored (not queued); empty pulls click; per-gun muzzle and snap grip in the hand frame; player bullets 10–12 m/s (turret 4 m/s). **`prop`:** 7 kinds (3 guns, bottle, ashtray, mug, bat), each a sphere or capsule; states Resting / Held(hand, grip) / Thrown / Falling; flight is closed-form ballistic in world time (`origin + v·t + ½gt²`), at most one bounce (restitution 0.3, friction 0.6), then a floor stops it and a wall drops it straight down; hands pass through tables and floors, so a prop let go inside a level box is first pushed out along the shortest axis (one pass over the boxes, to 1 mm past the face), a box contact counts only while moving into the face it is on, and a bounce never reflects a velocity already moving away; collision doesn't rotate (spin axis + rate are for drawing only). Props are a fixed array from the level (at most 32). Hands: a 16-sample real-time tracker per hand; throws use the velocity averaged over 60 ms (capped at 25 m/s); releases ≥ 1.5 m/s are lethal throws and an action, slower ones drop. Grab: a grip press takes the nearest free prop whose surface is within 100 mm (guns snap to their grip, other props keep their offset). Catch: a flying prop that passes within reach of an empty hand holding its grip. **World:** three phases a tick (real-time hands at the tick's starting world time; the clock, with this tick's actions as the burst; world-time bullets, props, late SMG rounds, turret). SMG rounds that come due mid-tick fly from their due time, and each buys a burst on the next tick. Bullets now also hit held props (`BulletBlocked`) and foes; the turret is a generic `Foe` with a capsule (r 150 mm, 500 mm tall below the muzzle) that a player bullet, a thrown prop (`TargetHitByProp`, swept with the prop's bounding radius) or a punch (`TargetPunched`: fist (r 50) or a held prop's tip swept since last tick, hand speed over 30 ms ≥ 2 m/s) destroys (`TargetDestroyed`, once), and it stops firing. `MAX_EVENTS_PER_TICK` recounted to 607 (bullets 512 + turret 16 + 2 × 23 per hand + 32 props + 1 foe). The test room gets a 1.6 × 0.5 m table 40 cm in front with a pistol, shotgun, SMG, bottle and bat. Digest covers props, hands (trackers, buttons), foes, real time, eyes, targets and the carried action. Per-tick cost of the new loops: props scanned once (flight) plus once per grip press, each flying prop swept against 7 boxes, 2 hands and the foes; punches sweep 2 probes per hand against the foes; hand velocity walks ≤ 16 samples. 48 new tests (fixed 1, shape 1, weapon 6, prop 4, world 36; one clock test extended to swing the eyes): grab nearest within reach only, press edge; throw with the averaged velocity from the release point (12 mm last-frame jitter moves it ≤ 200 mm/s); slow release drops with no burst; exact ballistic arc in world time, slow time flies under half as far; catching a falling gun, an open hand doesn't (it bounces once and lands on the floor); held trigger fires once; pistol 5 then clicks; cooldown in world time (5 shots at real time vs 2 in slow time for the same pulls); SMG burst 3 rounds exactly 70 ms of world time apart within 20 ticks; shotgun pellets from the muzzle in the fixed pattern; fire, throw and punch each buy a burst; pistol shot and thrown gun destroy the turret, which then never fires; held bat blocks a turret bullet; punch at 3 m/s hits at first contact, 1 m/s goes in without effect; bat tip hits; worst-case tick (full pool, both shotguns firing into it, 512 hits) never grows the buffer; bit-identical replays with hands; digest coverage. After review: props let go inside the table (near its edge, deep inside, and thrown up from 5 mm inside its top) come out, bounce at most once and rest outside every box; a flight starting inside a box and leaving touches nothing; throws capped at 25 m/s; a held gun blocks too; letting go mid-burst ends the burst; falling props drop through the turret, thrown ones kill it; a thrown bat hits with its length; catch reach counts the prop's radius; a punch is swept through a tick longer than the contact zone; the hand's up places the muzzle; a held prop keeps its offset and turns with the hand; a bounce uses the velocity at contact; the punch window is short enough that a quick jab lands on first contact; flight ends after its lifetime; a destroyed foe can't be punched again. Mutations caught (28): grab farthest, reach ignored, last-frame throw, slow release throws, throw/fire/punch not an action, release before placing held props, props flying in real time, no gravity, catch without grip, no trigger edge, no cooldown, burst rounds with no action or not flown late, shotgun ring changed, no empty click, turret firing when dead, thrown props not lethal, held props not targets, blocked reported as a hit, punch at any speed, no bat tip, events undercounted, digest skipping props or hands, bouncing more than once, clock reading the eyes; after review (19 more): the old stuck-in-box behaviour, no push-out, no moving-away filter, bounce reflecting an outward velocity, no throw cap, held guns not blocking, no `stop_burst` on release, falling props lethal, foe hits by radius instead of bounding radius, catch reach without the prop's radius, punch at the end point only, `HandInput.up` ignored, grabbed props losing their offset, held axis not following the hand, bounce at end-of-tick velocity, punch window 60 ms, flight lifetime never ending, punching a dead foe. Remaining (M2b): the Godot bridge (head eyes/neck points and hand frames quantized, grip/trigger, `PropView`s and guns drawn, events to haptics), tuning on the headset (all new numbers are untried defaults). Known simplifications: walls and floors see a capsule prop as a sphere of its radius (a thrown bat's tip can poke through a wall; foes and held-prop blocking use the full shape); the push-out is one pass in box order, so overlapping boxes could leave a prop inside an earlier one; `Frame::new` needs a perpendicular forward and up (the bridge passes an orthonormal basis); a bat swing's tip speed isn't measured (the hand's is), a held prop's middle doesn't punch (only the fist and the tip), and an empty hand holding its grip next to a throwing hand can catch the throw at once. |
| M3a: enemies, waves and the level's flow (core) | `m3a-enemy-core` | 8a89bd3 | `native/core` only (no Godot changes). **`enemy`:** one body (head sphere r 120 at 1.65 m, torso capsule 0.9–1.4 m r 180, from the feet) in three kinds: pistol (aims at the eyes), shotgun (aims at the chest, 500 mm lower; nearer standoffs are authored), fists. State machine Waiting → Entering (doorway → first waypoint) → Advancing (the rest of the authored path) → at the standoff: a loaded gunman goes Aiming (the telegraph: fires exactly `telegraph_us` = 700 ms of world time later) → Firing (recovers 600 ms, at least every gun's cooldown) → Aiming again; an empty gun is dropped (`EnemyDisarmed`) and the enemy charges like a brawler; brawlers go Charging (run at 3 m/s to 650 mm from the eyes) → WindingUp (400 ms, committed: re-plans don't turn it, so leaning away dodges) → strike (fist 550 mm ahead of the shoulder, r 120, against the head and torso) → Charging. No flinch. Movement is closed-form per leg (`from + (to − from) × elapsed × speed / length`, arrival rounded up), so it neither drifts nor stalls in slow time; `Enemy::predict` gives the exact future position along the path (for aim-bots). Transitions are reported as `Act`s at their exact world time, at most `MAX_ENEMY_STEPS` = 8 per enemy per tick (a backlog waits, nothing drops); re-plans (face the player, re-aim a charge) run every 100 ms of world time, staggered by slot. Caps: `MAX_ENEMIES` 12 per level (the rest of a level's list is ignored), `MAX_ACTIVE_ENEMIES` 4 alive at once (a due spawn waits for a place). **Weapons:** an enemy's gun is a real prop (`PropState::Carried`, not grabbable, following the enemy), fired through `Gun::pull` with the gun's stats (ammo, pellets, cooldown) at the enemies' 4 m/s, aimed along an `aim_frame` from the muzzle (shoulder + 550 mm) at the eyes or chest as they are at the moment it fires, the bullets flown from that moment (late within the tick). The world reserves a prop slot per armed enemy, so the level's props get `MAX_PROPS` minus those. **Deaths:** a player bullet, a thrown prop or a punch (M2a's rules, now swept against each enemy's head and torso) kills at once: `TargetShot`/`TargetHitByProp`/`TargetPunched` then `EnemyKilled(Kill { enemy, cause, pos, facing, at, impulse, gun })` (the impulse is the bullet's, prop's or hand's velocity, for the shatter); its gun pops up towards the player as a Falling prop (2.5 m/s up, 1 m/s towards), catchable and fireable with what ammo it has left. An enemy bullet or strike on the head or torso is `PlayerKilled { cause }` and `Phase::Dead`. **Flow (`world`):** `Phase` Start (the room runs, no enemies; the start object is a sphere of 100 mm, a grip press within reach starts the level: `LevelStarted`) → Playing (wave 0 a second later; each next wave 1.5 s of world time after the last of the previous dies; enemies also have a per-spawn delay; `EnemySpawned`, `WaveCleared`) → Won (`LevelWon`) or Dead. Won and Dead freeze the world (a step does nothing but note the grips); a grip press on the start object then restarts and starts the level in the same tick (`Restarted`, `LevelStarted`), exactly as a fresh world's first tick would. `World::restart` resets every pool in place (clock, bullets, props, enemies, hands, targets) and allocates nothing. A level without a start object is a sandbox: it plays at once and hits on the player are reported but don't kill (the M1a/M2a tests use one). **Level:** `LevelDesc` gains `box_kinds` (floor/ceiling/wall/cover/table, parallel to `boxes`, for M4b to build the room from), `player_spot`, `start`, `doorways` and `enemies: Vec<EnemySpawn { kind, wave, delay_us, doorway, path }>`; `turret` is now an `Option` (the test room keeps it as a fixture; `Foe` is `Turret` or `Enemy(slot)`). `LevelDesc::arena()` is the one level, documented in a comment: an 8 × 8 × 3 m grey room (x ±4 m, z −5.5..2.5 m, the player at the origin facing −z), four doorways (two front, one each side), two 1 m cover blocks and a 0.9 m low wall, the M2a table 40 cm in front with pistol, shotgun, SMG, bottle, mug, ashtray and bat, the start object floating over it at 1.3 m, and 9 enemies: wave 0 two pistols behind the cover; wave 1 a shotgun from the left (standoff 2 m away), a pistol behind the low wall and a brawler from the right; wave 2 a pistol, a shotgun, a brawler (+0.6 s) and a pistol (+1.2 s). Brawlers' paths end beside the table so they charge from the side, clear of it (enemies don't collide with boxes). **`bot`:** `Bot::input(&World) -> TickInput`, `scripted_run(level, tunables, max_ticks) -> RunReport` and `scripted_loop(level, tunables, runs, max_ticks) -> Vec<RunReport>` (one world, restarted by grabbing the start object after each win or death, as soaks will run it): a superhuman scripted player for tests and headset soaks (stands still, waves its left hand to keep time near real speed, presses start, takes the nearest gun with ammo, shoots gunmen soonest-to-fire first with exact lead from `predict` and a line-of-sight check, one shot per enemy in flight, drops empty guns for the next, punches brawlers that come within 1.3 m). Outside play it forgets everything about the last run but whether its grip is down (and presses the start object on its first tick, opening the hand first if needed), so every restarted run is bit-identical to a fresh world's run. It wins the arena in about 10 s, 9 kills, the same digest every run, looped or fresh. **Events:** `MAX_EVENTS_PER_TICK` recounted to 860: M2a's terms with punches per live foe (1 + 4) and kills per foe (13), plus per active enemy its spawn and 8 transitions × (a shot + a hit or refusal per pellet), the player's death and 4 flow events. **Digest** adds the enemies, the turret, the phase and the wave. **Tests:** 39 new (enemy 12, level 1, allocation counter 1, world flow 25) plus an ignored bench; the first 34 written first and seen failing against stubs (32 red; the 2 layout/counter tests and all 95 M1a/M2a ones green after the refactor), the rest added after review: legs exact in world time; walking the path (and `predict` agreeing); barely moving in slow time; the telegraph's full length before every shot, the bullet flown from the fire moment; still player shot in the head → `PlayerKilled`, world frozen (digest unchanged while moving); dodging after the shot survives; brawler reaches and kills a still player, misses one who leans away, dies to a 3 m/s punch (1 m/s does nothing and it kills you); a charge re-aims on the cadence, a windup doesn't; each cause kills at once (bullet, thrown bottle, punch), the dead enemy never fires again; its gun pops up, is caught and fires with its remaining ammo; pistol 5 and shotgun 2 × 6 then disarmed and charging; waves 2/3/4 in order after their delays, then Won and frozen; at most 4 alive, 12 enemies, 32 props, the next comes in when one dies; restart from Dead and from Won `==` a fresh world with equal digests, the same storage and zero allocations (a test-only counting global allocator, the core's one `unsafe`, `#![allow]`ed in `alloc_count.rs`), and the same run afterwards; grabbing the start object when dead restarts and starts in one allocation-free tick; zero allocations over 3000 ticks of a four-enemy fight; the worst event tick (full pool, four shotgunners firing 4 times each, two player shotguns, falling props) stays under the bound and needs the enemies' share; digest coverage; the bot wins deterministically; after review: the bot loops 4 restarts and wins each with a report (digest included) equal to a fresh run's; the bot holds fire when a wall blocks every line (and fires without it); dying with a gun held (grip down), letting go and pressing the start object restarts with the table guns full again (moving to it with the grip still down does nothing); restart clears a carried SMG action; the dropped gun's toss points at the player at the toss speed; a late SMG round in the killing tick passes through the corpse; spawns walk from their exact due time (or, held back by the cap, from the start of the tick they come in); the worst event tick now includes the four spawns, and the per-enemy budget is checked term by term. **Mutations (30, all caught):** no telegraph, enemies never placed, `predict` stopping at the current leg, double walk speed, bullets not killing the player, Dead not frozen, dead enemy keeping its gun, enemy pulls not using ammo, no active cap, no wave delay, no per-spawn delay, restart keeping the clock / hands / stale targets, enemy events not counted, digest skipping enemies / the phase, strikes at any distance, punches / thrown props ignoring enemies, the start object at any distance, charges never re-aimed, never won, wrong wave counted as cleared, enemy shots not flown late, shotgunners aiming at the eyes, re-plans not staggered, recovery shorter than the cooldown, windups re-aimed, the dropped gun not tossed (the last three after adding tests for them). After review (10 more, all caught): the bot not resetting between runs, the Dead world not noting grips, restart keeping used ammo or a carried action, the gun tossed away from the player, the bot ignoring line of sight, `kill` not rebuilding targets, spawns walking from the tick's end or from a long-past due time, the spawn term dropped from the enemy budget (caught by the term-by-term check, since no reachable tick fills the whole budget). **Bench** (release, this Mac, `worst_case_tick`, ignored by default): four enemies walking and firing, 512 bullets, every prop thrown, the player firing an SMG: mean 50–55 µs, max 60–99 µs a tick across runs (the bullets dominate: each of 512 sweeps against 13 targets; enemies themselves are a few timer compares and an interpolation each). Known simplifications and quirks: a trade in one step (the player's bullet kills the last enemy while an enemy bullet hits the player) ends Dead, not Won (the bullets are resolved before the flow check, and death freezes the world); in the tick that restarts from Won or Dead, the world resets the hands (grips up) and then reads this tick's grips as presses, so a second hand with its grip already down over a prop grabs it in that same tick (a phantom grab); enemies don't collide with boxes or each other (paths are authored clear; overlapping enemies can share a spot); no flinch, no reposition after a shot, no gun hitbox (a thrown gun kills, it doesn't disarm); bullets in flight are swept against where enemies stood at the end of the last tick (one tick's walk, ~12 mm); a Waiting enemy's gun sits Carried at its doorway (the view hides it); Won freezes at once (a shatter must animate on presentation time); the start object counts only grip presses, and a Dead/Won world notes grip changes (so its digest changes if the grips do). Remaining (M3b/M4b): the Godot side: `EnemyView`s and the gun props drawn from `World::enemies`/`props`, the telegraph glint and raised arm, the shatter from `Kill`, the start object, the room built from `box_kinds`, win/death presentation, and `Bot` driving a headset soak. All the new numbers are untried defaults. |
| M3c: core performance at the content caps | `m3c-core-perf` | 5167324 | `native/core` only, no Godot changes and no change in behaviour. **Bench:** a new ignored `arena_at_caps_tick` (release: `cargo test --release -p game_core arena_at_caps_tick -- --ignored --nocapture`) runs 5000 ticks of `LevelDesc::arena()`'s boxes and props with four gunmen (two pistols at the cover, two shotgunners close) standing and firing with deep magazines (128 enemy shots), the pool topped up to 512 every tick (outside the timing) with bullets of both teams flying every way at 4 and 10–12 m/s, every free prop thrown each tick, and a pistol and an SMG held and fired in the two hands. An enemy killed by a stray bullet is put back as it was before that tick, so four stay active. It prints the mean, p50, p99 and max of `World::step` and the final digest. **Before** (this Mac, Apple M3, release, 3 runs): mean 85 µs, p50 84.5 µs, p99 91–103 µs, max 102–125 µs (`worst_case_tick`: mean 50–52 µs, max 62–74 µs). The review's ~189 µs mean was not reproduced: the same scene measures 85–96 µs here whether the extra bullets are half player-team or all player-team; it was probably a loaded machine or another build. **Profile** (timed sections on clones of the bullet pool, no profiler installed): the bullet step was ~83 of the 87 µs, of it ~51 µs boxes (each of 512 bullets slab-tested in 128-bit arithmetic against all 10 boxes, no cheap reject), ~23 µs the per-bullet base (128-bit divisions in `travel` and the `lerp`s that cut the path, a square root), ~11 µs targets; the rest of the world (hands, props, enemies, flow) ~4 µs. Spikes in an earlier bench variant came from enemies catching up a backlog of shots after being restored from a stale snapshot, not from the core's normal ticks. **Changes:** (1) `fixed::div_round` does the same sums in `i64` when both operands are within ±2^62 (no overflow is possible there), else the old 128-bit code (`div_round_wide`): every `scale`, `travel` and `lerp` gets faster, identically. (2) `shape::sweep_box` rejects a segment whose bounding box misses the box before the slab test (`sweep_box_slab`, the old function, unchanged); exact, since a slab hit is a point in both. (3) `bullet::first_contact`: a path shorter than one piece (`length_sq < 16384²`, i.e. the old `length / 16384 == 0`) is swept as is, with no square root and no lerps (the old lerps at 0/1 and 1/1 return the ends exactly). (4) New `broad::BoxGrid`: a uniform grid over the level's boxes (512 mm cells, doubled until no axis has more than 32; the arena has 17×7×17, 16 KB), each cell a bit set of the boxes overlapping it (any number of 64-bit words), built once in `World::new` (no allocation per tick; restart untouched). A query ORs the cells the segment's bounding box overlaps and sweeps those boxes in index order, so the earliest hit and its lowest-index tie-break are exactly the list's. `BulletPool::step_grid`/`advance_grid` use it (the world's three bullet paths); `step`/`advance` keep taking a slice of boxes. (5) `BulletPool::step` computes each target's grown bounds (`Shape::bounds`) once a step (up to 16 targets, in a fixed array) and skips a target whose bounds miss the segment: the sweep's own first reject, hoisted. **After** (3 runs): arena at caps mean 21.0 µs, p50 20.9 µs, p99 23.6–27.2 µs, max 32–51 µs across runs, with other builds running on the machine (4× on the mean; `worst_case_tick` mean 14.3–14.5 µs, max 21–46 µs). Left: ~7 µs base, ~6 µs boxes, ~7 µs targets, ~2 µs the rest. On the grid alone: 10 boxes is a small win (the reject alone took 87→31 µs, the grid 31→29.5, the hoisted bounds 29.5→25, the fair bench 21); its value is that box cost stays flat as a real level gains boxes. **Identical behaviour:** all 134 existing tests pass unchanged; the bot's `scripted_run` on the arena reports `Won`, 1286 ticks, 9 kills, 13 shots, world 10 099 494 µs, digest 16515102700251478648 before and after (debug and release; the 4-run loop too), and the at-caps bench ends on digest 12481401371375829051 before and after. **Tests (9 new):** differential, seeded (`test_rng::Lcg`, test-only): `div_round` vs `div_round_wide` at ±2^62 and either side, `i64` limits, 2^100 and 20 000 random sizes, and `scale` against its 128-bit definition; `sweep_box` vs `sweep_box_slab` on 200 000 segments (grazing, face- and corner-snapped, axis-aligned, points); a segment missing `Shape::bounds` misses the shape (100 000 cases) and an axis-aligned path to each pole touches both; the grid vs every box on the arena (200 000 segments) and on 300 random levels (1–130 boxes, so 1–3 words; flat, tiny, huge and far-out boxes so cells grow; segments inside, across and outside the grid); an empty grid; ties to the lowest index; and the whole pool: `step` (list), `step_grid` and per-slot `advance_grid` vs a test-only copy of the pre-M3c step (128-bit divisions, a square root and lerps always, every box slab-tested, no bounds) over 200 random rooms with 0–24 targets of both teams (beyond the 16 bounds slots too), bullets at 0–400 m/s on steps of 1 µs to 1 s (long ones cut in pieces), hits, slots and pools equal; plus 4000 steps exactly one piece long and either side. **Mutations** (disposable copy, 13): reject too tight, grid query missing the last x cell, grid build missing it, the low cell clamped wrong, all boxes in one word, grid ties to the later box, capsule bounds 1 mm too tight (caught after adding the pole cases), the hoisted bounds without the bullet's radius, bounds read for the wrong target, the 64-bit range too wide, the fast division rounding down, the one-piece shortcut for steps up to 32 m: all caught. Survived at first: the one-piece shortcut at exactly 16 384 mm (`<=` for `<`), which I wrongly took to be equivalent. The review found it is not: one piece resolves 4 sweep units per mm and two half-pieces 8, so two contacts in the same ¼ mm but different ⅛ mm tie differently (a bullet at (16 384, 0, 0) mm/s for 1 s against r 100 spheres at (1000, 5, 0) and (1000, 0, 0): the old code hits target 1, the mutant target 0). That case is now a test, `a_step_exactly_one_piece_long_is_cut_in_two`, and catches it; the bullet differential also runs bullet radii up to 400 mm, so it catches the hoisted bounds dropping the radius too. Remaining: measure on the Quest's cores (M3b/M4b soak); at the caps the core now takes ~21 µs (max ≤ 51 µs) of the ~4 ms budget on this Mac; 2–4× that on the Quest is still under 0.15 ms. |
| M6a: melee that matters (core) | `m6a-melee-core` | 2b01c3f | `native/core` only, no Godot changes. **Swings are judged by the tip.** Each hand now tracks its held prop's tip in real time (`HandState.tip_tracker`, the same 16-sample tracker as the hand's, restarted whenever the hand takes another prop) and reads its speed over `punch_window_us` into `HandState::swing_mm_s` (public, for a whoosh). A wrist flick with a still hand swings fast; a hand moving fast round a still tip doesn't; pure translation reads the hand's speed. **Melee kills:** a fist still needs the hand's speed (≥ `punch_min_speed_mm_s`); a held prop needs its tip's (the M2a note "a bat swing's tip speed isn't measured" is resolved). A melee prop (`PropKind::is_melee`: the bat only; the plan's "pipe or bat" is the one kind) hits with its whole length: 5 points from tip to butt (`SWING_POINTS`, one every 190 mm), each swept from last tick's pose to this one's as a sphere of the bat's radius (so a foe slips between two only by grazing the bat's side within ~33 mm); other props still hit with the tip. The push is the tip's velocity. Cost: up to 6 probes a hand instead of 2. **Deflection:** an enemy bullet hitting a held melee prop whose `swing_mm_s` ≥ `deflect_min_speed_mm_s` (new `PropTunables` field, default 3 m/s) is reflected about the contact normal (contact point minus the nearest point of the prop's axis; a bullet not moving into the surface, because the bat was swung onto it from behind, leaves along the normal; one on the axis goes straight back), at `deflect_speed_permille` (default 1000) of its speed, and becomes a player bullet that flies on from the contact point for the rest of the step: swept as before (no tunnelling, tested at 1000 m/s, 8 m a tick, deflected and back to the turret in one step), and as a player bullet it can't hit that prop, any held prop or the player again. Below the speed, or any other prop (bottle, mug, guns), it blocks as before. **Bullets are swept against a held prop as seen from it** (blocking and deflecting alike): the prop's move this tick (`fixed::Motion`: the slide plus the smallest turn taking the old axis to the new, integer Rodrigues; parallel axes turn nothing, and axes over ~170° apart are the same capsule flipped, so only slide) carries the bullet's start, and the path from there to its end is swept against the prop where it is now. So however fast the swing, it doesn't jump a bullet or meet it from the wrong side; the contact on the prop as it stands (`BulletHit::touched`) gives the normal, while the bullet itself (`at`) stays on its own path and goes on from there in world space. A prop just taken or caught has no motion yet, and rounds fired mid-tick meet props where they are. Event `BulletDeflected { bullet, at, by_hand }` (the bullet keeps its slot); it then ends as any player bullet does (`TargetShot` kills with `KillCause::Shot`). A deflection is an action: it is late in the tick (world time), so like an SMG round it sets `carried_action` and buys the next tick's burst. Blocking is still not an action (unchanged; it is passive). **Pool:** `BulletPool::step_grid_turning` / `advance_grid_turning` take an `on_hit` that may answer `Some(Redirect { velocity, owner })`: the bullet is revived at the contact point as a new flight (age and lifetime restart there) for the rest of the step, whose length comes from the contact's exact fraction of the whole path (numerator over denominator, not a 1/65 536 fraction of a long path, which lost ~6 mm at 400 m/s). A bullet turns at most once a step (a second request stops it). `step`, `step_grid`, `advance` and `advance_grid` are unchanged in behaviour (they never turn) and still match M3c's reference; the world's three bullet paths (the pool step, spawned rounds, turret shots) all use the turning forms. New `Shape::nearest_core_point`. **Throwables:** confirmed, unchanged: every kind kills when thrown (all seven tested), and a thrown bat is swept against foes with its bounding radius (it spins, so any orientation), tested against an enemy's head 400 mm off its centre. **Events:** `MAX_EVENTS_PER_TICK` recounted to 1572: M3a's 860 plus `DEFLECT_EVENTS` = 712, one more event per bullet that can be deflected in a tick (the pool's 512, 8 turret shots, 4 enemies × 8 transitions × 6 pellets). **Tests (32 new: 25 world, 5 pool, 2 maths; the first 14 world ones written first and 12 seen failing against stubs, the two throwable confirmations passing as expected):** a fast bat (wrist flick, still hand) deflects a turret bullet straight back from its near face at its speed and the bullet destroys the turret; a pistol enemy's bullet deflected by a bat flicked round its line of fire comes back and kills it (`TargetShot` by the same bullet, `KillCause::Shot`, Won, the player unhurt); a slow bat (1 m/s at the tip) blocks; a bottle, pistol, mug and SMG swung past 1.5× the speed only block; a hand swung fast round a still tip blocks (hand ≥ 5 m/s, swing ≤ 0.1 m/s), and axial translation reads the hand's speed (3 m/s ± 30 mm/s); at 1000 m/s the deflection and the turret hit happen in one step, the bullet stopping on the turret's surface (± 2 mm), one deflection, no block; a deflection's next tick runs > 2× longer in world time in slow time; the reflection's geometry (45° off the top, straight back off the end cap, inside → along the normal, on the axis → back, half speed at 500 permille); a wrist chop with a still hand at 6 m/s kills the turret, at 1.5 m/s ends lying through it and does nothing; the bat's middle kills where its tip never comes within 390 mm; every kind thrown kills; a thrown upright bat kills an enemy 400 mm to the side; the whole pool deflected in one tick (1025 events, more than the bound without the deflection share) never grows the buffer; bit-identical replays of a session crossing the deflection speed back and forth (deflections and blocks both happen), the digest covering the tip's track, the swing and the last pose; a fresh grab starts its swing from rest. Pool (3): a turned bullet flies the rest of the step (110 of 200 ms, ± 1 µs and 1 mm), passes back through what turned it, ends on a wall behind within the step, and the single-bullet advance agrees; at most one turn a step; differential: 200 seeded rooms (the arena or 5–70 random boxes), enemy bullets at 0.2–400 m/s turned straight on (same velocity, player team) when they hit a target vs player bullets that ignore the targets all along, steps of 8 ms to 1 s: 3844 turns, 4865 ends, the same ends and positions within 2 mm, 9 differ (8 hit the same wall 3–16 mm apart, on a shallow path where a millimetre sideways moves the contact that far; 1 touches an edge the other misses), allowed up to 1 in 200. Swings (written first, seen failing: 10 of 64 centred swings at 10 m/s didn't come back): a bat swung face on by the wrist or the whole arm, tip at 5, 10, 15 and 20 m/s, 16 phases of a tick, bullets at 40 mm/s and 4 m/s: centred ones are always deflected once and go back towards the shooter, ones 40 mm above or below the middle are never missed; a bottle, mug and pistol moved at 5, 10 and 20 m/s stop a hanging bullet in every phase; a prop let go and taken again elsewhere sweeps nothing in between; a turret round fired behind a bat that crossed the muzzle in the same tick flies free. Also: a bat crossing an enemy in one tick kills it; the butt half hits; a fast hand round a still tip touching the turret doesn't kill; either hand deflects, and of two bats only the swung one (the other blocks), `by_hand` checked; an enemy round deflected in the tick it is fired is still in the pool and on its way back. Pool and maths: a slid target against the same target standing still (20 000 random paths, one piece and many, with and without the bounds), a turned flight goes on in world space, `Motion` against known turns, and its quick reject never rejects a hit (100 000 random cases). The M3c differential (`the_fast_step_is_exactly_the_old_one`) passes unchanged. The bot's arena run is unchanged event for event (1286 ticks, 9 kills, 13 shots, world 10 099 494 µs, the same bullets, props and enemies); its digest is now 13662162276667607887 (was 16515102700251478648) only because `HandState` hashes the new fields; the at-caps bench ends differently (digest 13892379173263559391, was 12481401371375829051), as its two guns jump about every tick and now stop the bullets they cross. **Mutations** (disposable copy). The first 18, all caught (run before the swept props were added, not repeated since): no deflection, any held prop deflecting, deflection judged by the hand's speed, the owner staying Enemy, no time left after the turn, the whole step after the turn, the coarse contact time, turning more than once a step (the test hangs, caught by its timeout), deflection not an action, no reflection, the speed permille ignored, the normal from the bat's centre, melee judged by the hand's speed, melee with the tip only, no tip-track reset on a new prop, the event bound without the deflections, the swing over the 60 ms throw window, and a bullet already inside keeping its velocity (survived at first: the test moved it exactly along the normal; it now leaves at a slant). Then 28 on the swept props and the added tests (no motion, the turn dropped or reversed, the world point's normal, motion kept after a turn or for mid-tick rounds, hands swapped, a stale pose, the quick reject too eager, the mapped pieces wrong, tunnelling, tip half only, one hand only, either bat's swing, and so on): 27 caught; the survivor, using another prop's last pose, can't happen (changing props takes a tick with an empty hand). **Bench** (release, this Mac, base and branch run alternately, 3 runs each): `arena_at_caps_tick` before mean 20.8–21.0 µs (p99 22.7–23.3), after 27.2–27.9 µs (p99 29.3–34.4, max 39–55); `worst_case_tick` mean 14.1–14.2 µs before, 17.3–18.0 after. So about 6.5 µs a tick more at the caps, of which 5.5 are the swept props (both hands' props moving past some 500 bullets; a quick reject skips nearly all of them): under 0.1% of a 120 Hz frame on this Mac, not measured on the headset. No allocation in the tick that deflects the whole pool (checked in its test). **Remaining:** the bridge: `GameTunables` and its table in `native/godot/src/tunables.rs` need `props.deflect_min_speed_mm_s` and `props.deflect_speed_permille` (that file isn't on this core-only branch); views and sounds for `BulletDeflected` (a spark and a clang at `at`, haptics on `by_hand`) and a whoosh from `swing_mm_s`; tuning on the headset (3 m/s, full speed back, the bat only). Known simplifications: deflection is judged by the tip's speed wherever along the bat the bullet lands (the handle deflects as well as the tip); the reflection ignores the bat's own velocity (a pure mirror, not a bat-frame bounce, since bullets fly in world time and the bat in real time), so the player aims a deflection by the bat's angle, and a sideways swing across the body almost never sends a bullet back to the shooter (it glances off or goes on past; whether that feels right is a question for the headset); swing points are straight segments between ticks (a flick's arc is cut by its chord, so the swing reads ~1% low at 7.5° a tick); seen from a turning bat a bullet's path is a curve, swept as a straight line (about 9 mm off at 20 m/s at the tip), so a bullet just grazing it may go either way; a tick whose world time rounds to 0 µs steps no bullets, so a swing in it meets none (not reachable at the default slowest time scale). Second review: no blocking findings. It measured that the exit direction uses the bat's end-of-tick angle, so a turning bat sends a centred bullet off by a mean of about 3 degrees at 5 m/s, 6 at 10 and 12 at 20 (wrist swings; about half that for arm swings). A bat swung sideways and square to the bullet's path sits on the edge between glancing off and carrying on, so it may look random: judge both in the headset. |
