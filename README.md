# godot-template

A 3D VR Godot 4.7 game with its rules in Rust: the Meta Quest 3 standalone, with a flat mouse-and-keyboard mode on the desktop.

## Start a project from the template

On GitHub press "Use this template", clone the new repository, then:

```sh
make rename NAME=my-game   # project name, Windows export name and the titles of README.md and CLAUDE.md
make validate              # builds the extension and runs every check
```

The main scene is now a 3D room with the player rig (`docs/plan.md`); the template's 2D sample is gone. Delete this section, and describe the game here and at the top of `CLAUDE.md`.

## Run

```sh
make run          # build the Rust extension and start the game
make run ARGS=--bot  # the same, the scripted bot playing the level (the camera at its eyes), looping
make validate     # every check: Rust lint and tests, GDScript format, lint and warnings, suites, smoke
make screenshots  # the room, the hands and the enemies into build/screens/ (needs a display)
make windows      # a Windows build, from the Mac
```

### Flat rig

Without a headset (`make run` on the Mac) the player rig takes mouse and keyboard and moves a head and two hands as a headset would (`native/godot/src/flat.rs`):

| Input | Does |
| --- | --- |
| Click in the window | Captures the mouse (that click fires nothing); Esc releases it |
| Mouse (captured) | Looks around; the hands follow the view, so they aim where you look |
| W A S D | Moves the head within the 2 × 2 m play space (no locomotion in the game: this is for dodging) |
| C (hold) | Crouches |
| Space (hold) | Raises both hands to the face (a guard) |
| Z / X (hold) | Punches with the left / right hand (4 m/s) |
| Arrow keys (hold) | Moves both hands left, right, up and down |
| Left / right mouse button (captured) | Right / left trigger |
| Q / E (hold) | Left / right grip |
| R | Reloads the pistol you hold: the free hand does it |

Grab the floating mint winding key over the table (Q or E with a hand on it) to start the level; grab it again after a win or a death to restart. The table holds the guns and props; the tunables (time model, guns, props, enemies) are in `tunables.tres`, and the presentation's feel values (telegraph, burst, death flash, sound) in `presentation.tres`, both editable in the editor. `make sounds` writes the sounds in `assets/audio/` from `tools/gen_sounds.py`.

The flat rig ticks 1/120 s a frame, as the headset does, so the window runs with vsync off, capped at 120 frames a second.

Needs Godot 4.7.2 on the PATH, Rust 1.99.1 through rustup, and gdtoolkit 4.5.0 (`pip install gdtoolkit==4.5.0`). Saves and logs go to `user://` (on macOS, `~/Library/Application Support/Godot/app_userdata/<project name>/`).

### Windows build

`make windows` builds `build/<project name>-windows.zip` from the Mac: unzip it on a 64-bit Windows 10 or 11 PC and run the `.exe` (keep the DLL next to it). It cross-compiles the extension with MinGW-w64 and exports the `Windows Desktop` preset in `export_presets.cfg`. One-time setup:

```sh
brew install mingw-w64
rustup target add x86_64-pc-windows-gnu --toolchain 1.99.1
```

plus Godot 4.7.2's Windows export templates (`windows_*_x86_64*.exe` from the release's `.tpz`) in `~/Library/Application Support/Godot/export_templates/4.7.2.stable/`. The build isn't code-signed, so Windows SmartScreen warns on first run ("More info", then "Run anyway").

### Quest build

The game's target is the Meta Quest 3, standalone (`docs/plan.md` *Platform*). From the Mac, with the headset on USB:

```sh
make quest-apk       # build/quest/game-quest-debug.apk: the extension and OpenXR layer for Android, then the export
make quest-install   # builds, installs over adb and launches it on the headset
make quest-log       # the running app's logcat (Ctrl-C ends it)
```

`make quest-apk` unpacks Godot's Gradle template into `android/` (`make android-template`) and the OpenXR vendors plugin, pinned and checksummed, into `addons/godotopenxrvendors/` (`make openxr-vendors`) when they are missing; both are gitignored. `tools/quest_export.sh` fails an APK that lacks the Rust extension or the OpenXR layer (`native/xr_layer`, which keeps the eye buffer's framebuffer compression). It installs as Clockjam (`com.bangbang.clockjam`; builds from before M0d were `com.bangbang.superhot`, a separate app on the headset). OpenXR is on for Android only, so `make run` and the tests stay on the window.

The Makefile's adb commands run under the headset lock (`tools/with_headset_lock.sh`), the same lock directory pfp (Neon Rally) takes, `~/programming/pfp/main/.git/headset.lock` (`HEADSET_LOCK_DIR` moves it), so the two projects don't talk to the headset at once. The exceptions: `make quest-log`, a read-only stream, and Godot's editor, which polls adb for devices (read-only) during any editor run (`--import`, exports) in either project. At exit the editor would also run `adb kill-server` and cut off whatever adb command was running; this project turns that off for its own runs in `project.godot` (`[editor_overrides]`), leaving the shared editor settings alone (pfp's editor runs still do it). A held lock is refused; a stale one (its process gone) is reported with the command that removes it, never removed.

### Frame stream and soak

The game must hold 120 Hz with no late frames (`docs/plan.md` *Frame rate*). Every headset launch writes a **frame stream**: one JSON line per frame to the app's `files/device_logs/stream_<unix time>.jsonl`, built from plain integers on the main thread and written by a Rust thread (`native/godot/src/recorder.rs`, `frame_stream.rs`; format in `native/core/src/frame_stream.rs`). On the desktop it is off unless asked for (`godot --path . -- --frame-stream`); the headless tests turn it on only where they test it. A row costs about 1.3 µs of main-thread time on the Mac (the stream counts it and the soak's end line reports it); turning the stream on also has Godot time the viewport's rendering (`viewport_set_measure_render_time`), whose own cost inside Godot that figure leaves out. The headset keeps the newest 10 streams (about 40 MB an hour each); the writer deletes older ones when a stream starts.

```sh
make quest-soak                  # a 60 s unattended bot soak on the headset, then the drops report
make quest-soak SOAK_SECONDS=600 SOAK_MAX_LATE=0   # longer, and failing on any late frame
make quest-soak SOAK_SCHEDULE=stress MSAA=4 FOVEATION=2   # the content caps, with display switches
make quest-reports               # copies every stream on the headset to build/device_logs/
make drops                       # the report for the newest stream there (DROPS_STREAM=path for another)
make renderer-ab SOAK_SECONDS=120 RUNS=3   # Compatibility against Mobile (Vulkan), A,B,A,B
```

`make quest-soak` (`tools/quest_soak.sh`, under the headset lock) closes the virtual proximity sensor so the headset stays awake, pushes the soak flag (`files/soak.json`: `{"seconds": N}`), launches the app, waits for the stream's end line, pulls the stream into `build/device_logs/` (gitignored) and puts the sensor back. The app plays a scripted schedule for N seconds of display time, then quits (`game_core::soak`; `SOAK_SCHEDULE` picks one):

- `bot` (the default): `game_core::bot` plays the arena through, grabs the start object again and plays on, in a loop; the view follows the bot's eyes (on the headset the rig itself is moved so the headset, wherever it lies, sees from them).
- `stress`: a debug level (`LevelDesc::stress()`) held at the content caps for the whole soak by `game_core::stress`: twelve enemies (the level lifts the active cap of 4 to 12; three of them always dying, each an `EnemyKilled` event, which the kill-effect (burst) view plays, nine standing), about 300 live bullets flying past the eyes, guns flying from the killed, the arena's geometry and materials. The player can't die. Deterministic.
- `demo`: the rig's sway, the world left at its start.

Display switches apply to that launch only and are written into the stream (the soak line, then a setup line with the display's settings, the viewport's actual `vrs_mode` among them): `MSAA=off|2|4`, `RES=0.5..2.0` (the render scale: OpenXR's render target multiplier on the headset, for which Godot makes new swapchains; the setup line only repeats what was asked, so it can't confirm it: GPU% and App ms should move), `FOVEATION=0..3` (a fixed level: dynamic foveation goes off with it unless `FOVEATION_DYNAMIC=on`; the level in the setup line reads as set whether or not the renderer applies it, see *Renderer A/B*) and `FOVEATION_DYNAMIC=on|off`. The flag file carries them as `msaa`, `render_scale`, `foveation` and `foveation_dynamic`; on the desktop, `-- --soak=10,stress,msaa=4,render_scale=1.2`.

After the soak the tool saves the runtime's `VrApi` lines since the launch (one a second: FPS, stale frames, CPU and GPU levels and use, App ms) beside the stream as `stream_<launch>.vrapi.log`; `make drops` finds it there and summarises it. It covers the whole launch, the 2 s startup grace included, so its first second or two (a low FPS, a wild App ms, many stale frames) are the launch, not the game. A capture that fails or comes up empty never fails the soak. It pauses the guardian for the run (`debug.oculus.guardian_pause`) and puts it back on every exit, or prints the command that does: **nobody wears the headset during a soak**, as there is no boundary warning. Ordinary launches keep the guardian. If a dialog takes the app's focus all the same, the app stops processing frames and writes no end line, and the tool times out, stopping the app and restoring the headset. The soak's end line counts every frame of the soak, the startup grace included; the drops report's counts leave the grace out. On the desktop, `godot --path . -- --soak=10` runs the same soak into `user://device_logs/`.

**Reading a drops report** (`make drops`, `native/core/src/drops.rs`; no Godot needed):

- Frames are counted by the step of the runtime's predicted display time between rows: **on time** (1 refresh), **late** (2 or more: the frame before missed its refresh), **stalled** (0). Godot's frame delta is not display time, so it is not used. Rows in the first 2 s are startup and not gated; rows whose XR session lacked focus are **held**; rows without a display time (the desktop) or right after a held row are **untimed**. Late frames a minute are over the timed frames' own time, so a hold doesn't thin them out; the held time is reported apart.
- Stage times are the previous frame's (a row's own totals close after it is written), so a late row's stages are the late frame's: `gt` the game's tick, `pr` the rest of the frame's processing, `dr` drawing on the main thread, `rc`/`rg` Godot's measured render CPU and GPU times, (`rg` is n/a on Compatibility, where Godot measures none: go by the VrApi lines), and `out` the rest of the frame's interval (physics, the frame wait, the OS). Medians, p97 and maxima are over the counted frames that were not held (a held row's stages are the last focused frame's; the row right after a hold carries the held frame's, which are left out).
- Each late frame is listed with its stages and the biggest of `gt`, `pr` and `dr`. That stage need not be what got dearer: compare it with its median.
- **By phase**: every row carries the level's phase (`ph`: start, wave 1 to 3, won, dead), so the report splits the counted frames and late frames by where the level was (the frame's tick decides), and lists each late frame's phase.
- **VrApi**: with the soak's capture beside the stream (or `--vrapi=LOG`), the runtime's view: its stale frames over the soak, and the median, p95 and range of GPU% and CPU% busy, the CPU and GPU levels and App ms.
- **Comparing**: `drops --compare LABEL=STREAM...` (`tools/drops.sh` runs it) prints a row a stream and the median over each label's runs: late frames a minute, the share of time held, the stages' medians and p97, and GPU% beside the GPU level, GPU MHz and App ms (a lower GPU% at a higher clock is not less work) and stale frames. A stream without an end line, with fewer than `--min-frames=N` timed frames (600 by default), or from Mobile without its foveation is left out, with the reason and exit status 1; a run held for over 10% of its time gets a warning.
- `DROPS_GATE=--max-late=N` (or `make quest-soak SOAK_MAX_LATE=N`) fails the report over N late frames after the grace; `--max-stalled=N` likewise for stalled frames. Any gate also fails a stream with fewer than `--min-frames=N` timed frames after the grace (600 by default), so a soak that never really ran can't pass.

**Renderer A/B**: the project renders with Compatibility (OpenGL ES 3). `make quest-apk RENDERER=mobile` builds the same project for the Mobile renderer (Vulkan): the export preset "Quest Mobile" launches it with `--rendering-method mobile --rendering-driver vulkan` (the APK's command line, which the export checks), into `build/quest/game-quest-mobile-debug.apk`; both install as the same app. `make renderer-ab [SOAK_SECONDS=120] [RUNS=3]` builds both, then under the headset lock installs and soaks them in turn (A, B, A, B; the stress schedule, foveation level 2 with dynamic off asked of both sides; `AB_SCHEDULE` and `AB_FOVEATION` change them), leaves out any soak that did not finish, has too few timed frames (under an eighth of a full soak's), ran on the wrong renderer or (on Mobile) without foveation, and prints the comparison. It leaves the Compatibility build installed. Ctrl-C stops it within a few seconds: the running soak puts the proximity sensor back, nothing is compared, and the last lines say which build is installed.

- **Setting up:** a lit room, the headset on its charger and on USB, standing level and facing forward (the rig takes its heading from the headset, but its pitch and roll stay in the view, so a tilted headset draws another picture). Don't move it between runs.
- **Time:** the defaults take about 17 minutes: the two builds (1 to 2 minutes, more the first time) and six soaks of about 2.5 minutes each. A soak a Guardian dialog blocks runs to its time limit, about 5 minutes, before the next one starts; with every soak blocked the whole run takes about 35.
- **Foveation on Mobile:** Godot's Mobile renderer applies OpenXR's foveation only while the viewport's `vrs_mode` is XR, which the game sets when it starts in XR on Mobile. Before the first comparison, check on the headset that it works (about 5 minutes): the GPU% or App ms in the two reports should differ, at a similar GPU level; if they don't, foveation isn't reaching Mobile and the comparison isn't fair.

```sh
make quest-install RENDERER=mobile
make quest-soak SOAK_SCHEDULE=stress FOVEATION=0
make quest-soak SOAK_SCHEDULE=stress FOVEATION=3
```

The OpenXR layer (`native/xr_layer`) works on OpenGL ES swapchains only; under Vulkan it passes them through unchanged and says so in the log.

One-time setup (pfp's, already done on this Mac): Android Studio's SDK in `~/Library/Android/sdk` with NDK 28.1.13356709 and platform-tools; JDK 17 (`brew install openjdk@17`, keg-only, passed to Gradle as `QUEST_JDK`); `rustup target add aarch64-linux-android --toolchain 1.99.1`; Godot 4.7.2's Android export templates in `~/Library/Application Support/Godot/export_templates/4.7.2.stable/`; and in Godot's editor settings (Export > Android) the SDK path, the JDK path and the debug keystore. The headset needs developer mode and the Mac's USB debugging allowed.

## Code

- `native/core`: the game's rules in plain Rust, with unit tests.
- `native/godot`: the GDExtension, with the Godot node classes.
- `tests/`: headless GDScript suites. `tools/`: build, Godot wrapper, warning gate, screenshot and rename scripts.
- `docs/backlog.md`: ideas and open questions. `CLAUDE.md`: rules for contributors (and Claude).
