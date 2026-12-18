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
make screenshots  # a frame of the main scene into build/screens/ (needs a display)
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

Grab the floating mint sphere over the table (Q or E with a hand on it) to start the level; grab it again after a win or a death to restart. The table holds the guns and props; the tunables (time model, guns, props, enemies) are in `tunables.tres`, editable in the editor.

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

`make quest-apk` unpacks Godot's Gradle template into `android/` (`make android-template`) and the OpenXR vendors plugin, pinned and checksummed, into `addons/godotopenxrvendors/` (`make openxr-vendors`) when they are missing; both are gitignored. `tools/quest_export.sh` fails an APK that lacks the Rust extension or the OpenXR layer (`native/xr_layer`, which keeps the eye buffer's framebuffer compression). OpenXR is on for Android only, so `make run` and the tests stay on the window.

The Makefile's adb commands run under the headset lock (`tools/with_headset_lock.sh`), the same lock directory pfp (Neon Rally) takes, `~/programming/pfp/main/.git/headset.lock` (`HEADSET_LOCK_DIR` moves it), so the two projects don't talk to the headset at once. The exceptions: `make quest-log`, a read-only stream, and Godot's editor, which polls adb for devices (read-only) during any editor run (`--import`, exports) in either project. At exit the editor would also run `adb kill-server` and cut off whatever adb command was running; this project turns that off for its own runs in `project.godot` (`[editor_overrides]`), leaving the shared editor settings alone (pfp's editor runs still do it). A held lock is refused; a stale one (its process gone) is reported with the command that removes it, never removed.

One-time setup (pfp's, already done on this Mac): Android Studio's SDK in `~/Library/Android/sdk` with NDK 28.1.13356709 and platform-tools; JDK 17 (`brew install openjdk@17`, keg-only, passed to Gradle as `QUEST_JDK`); `rustup target add aarch64-linux-android --toolchain 1.99.1`; Godot 4.7.2's Android export templates in `~/Library/Application Support/Godot/export_templates/4.7.2.stable/`; and in Godot's editor settings (Export > Android) the SDK path, the JDK path and the debug keystore. The headset needs developer mode and the Mac's USB debugging allowed.

## Code

- `native/core`: the game's rules in plain Rust, with unit tests.
- `native/godot`: the GDExtension, with the Godot node classes.
- `tests/`: headless GDScript suites. `tools/`: build, Godot wrapper, warning gate, screenshot and rename scripts.
- `docs/backlog.md`: ideas and open questions. `CLAUDE.md`: rules for contributors (and Claude).
