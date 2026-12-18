# godot-template

A 3D VR Godot game with its rules in Rust. Targets: the Meta Quest 3 (standalone), plus macOS and Windows desktop in flat mode.

## Rust first

Prefer Rust, within reason. Rust is the default home for the game, and GDScript is for the places where it's clearly the better fit.

- Game logic, state and rules go in Rust: the simulation, the world, saving.
- Keep `native/core` free of Godot types, so the rules stay unit-testable and portable. Godot-facing code lives in `native/godot`.
- Node behavior with real logic goes in Rust too, as godot-rust classes (`#[derive(GodotClass)]` with `INode3D`, `IXrOrigin3D`, `IControl` and so on).
- GDScript is fine where Rust would be awkward and buy little: thin scene glue, UI wiring, editor-tweakable presentation (animation, tweens, effects), quick experiments, the test harness (`tests/`), and tools that run inside Godot.
- Use judgment. If logic starts growing in a GDScript file, move it into Rust.

## Layout

- `native/core` (`game_core`): the game's rules and state in plain Rust, with no Godot types. Game rules live here and get unit tests here.
- `native/godot` (`game_godot`): the GDExtension (godot-rust 0.5.5, Godot 4.7 API). It holds the Godot-facing Rust: wrappers over the core and the node classes. Classes: `GameRoot`, the main scene's root, which ticks once per displayed frame; `PlayerRig`, the `XROrigin3D` with the camera and hands, which samples the player's input each tick from the headset, the flat rig (mouse and keyboard) or a scripted pose source; `GameWorld` (the `World` child), the bridge to `game_core::world::World`: it steps the world each tick from the rig's input (or the bot's, `--bot`) and syncs the views it built at load (room, bullets, props, enemies, flashes, haptics); `GameTunables`, the resource (`tunables.tres`) holding the core's tunables; `PresentationTunables`, the resource (`presentation.tres`) holding the presentation's feel values (telegraph, burst, death flash, sound). Don't reuse a Godot class name, editor classes included (`GameView` is one): the extension then fails to register in the editor and on `--import`.
- `scripts/`: for what little GDScript the game needs (see *Rust first*); create it when there is some. `main.tscn` is the main scene.
- `tests/`: headless GDScript suites that exercise the extension from Godot.
- `tools/`: build, Godot wrapper and warning gate scripts.
- `docs/backlog.md`: the backlog of ideas, planned work and open design questions. The project name lives in `project.godot`, `export_presets.cfg` and the titles of `README.md` and this file; `make rename NAME=...` changes them all. Crate and library names stay `game_core` and `game_godot`.

## Commands

- `make validate`: the gate for every change. It runs `native-lint` (rustfmt and clippy, with `clippy::all` denied), `native-test` (cargo tests), `check-format` (gdformat at line length 120), `lint` (gdlint, rules in `.gdlintrc`), `check-warnings` (compiles every script; `project.godot`'s `[debug]` block raises GDScript warnings to errors, so code must be fully typed), `test` (the headless suites), `smoke` (the main scene, 120 headless frames) and the tool self-tests (`check-headset-lock`, `check-quest-export`, `check-drops`: the drops report on `tests/fixtures/drops_stream.jsonl` against its `.expected` text; `check-quest-soak`: `tools/quest_soak.sh` with a stub adb; `check-renderer-ab`: `tools/renderer_ab.sh` with stubs; `check-sounds`: the sound generator's output against the committed WAVs).
- `make run`: builds the extension, then runs the game (`ARGS=--bot`: the bot plays the level).
- `make sounds`: writes the game's sounds into `assets/audio/` from `tools/gen_sounds.py`. Change the generator, not the WAVs, and commit both.
- `make format` and `make native-format`: fix formatting.
- `make native-lib`: builds the extension into `native/bin/` (gitignored) and writes `game.gdextension`.
- Every headless Godot run goes through `tools/run_godot.sh NAME ...`. It writes `build/logs/NAME.{log,out}` and fails on any `ERROR:`, `SCRIPT ERROR:`, parse error or leak at exit.
- Toolchain: Rust 1.99.1 through rustup (`native/rust-toolchain.toml`; on the Mac, `RUSTUP_BIN` defaults to Homebrew's rustup), Godot 4.7.2 at `godot` on the PATH (`GODOT=` overrides it), and gdtoolkit 4.5.0 (`pip install gdtoolkit==4.5.0`).
- A new worktree: run `make native-lib` there before any other Cargo command. It first clones the main checkout's `build/cargo` (`tools/seed_cargo.sh`): godot-rust takes 4 minutes to compile from scratch. Keep the main checkout built.
- Keep `reloadable = false` in the `.gdextension` file (written by `tools/native_godot.sh`): with `true`, headless `--import` crashes with signal 11 on Godot 4.7.2.

## Tests

- Every behavioral change needs a test. Pure rules get a Rust unit test in `native/core`. Anything that crosses the bridge or touches scenes gets a GDScript suite.
- A suite is a file in `tests/suites/` that `extends TestSuite` (`tests/test_suite.gd`) and implements `run()`. Register it in `SUITES` in `tests/run_tests.gd`. Assert with `_check(cond, message)` and `_check_near(actual, expected, tolerance, message)`.
- Tests stay headless and deterministic: no display, input, randomness or wall-clock time. Keep the simulation deterministic too: integer state, one step per physics tick.

## Platforms

- macOS: built here (`make native-lib`).
- Windows, from the Mac: `make windows` cross-compiles the extension and exports a zip (setup in `README.md`).
- Windows, on Windows: run `make native-lib` from Git Bash on a Windows machine with rustup. `tools/native_godot.sh` installs `game_godot.windows.x86_64.dll`, and the `.gdextension` file already lists it.
- Meta Quest 3 (standalone, Android arm64), from the Mac: `make quest-apk`, `make quest-install` and `make quest-log` (README *Quest build*). `make native-lib ANDROID=1` cross-builds the extension and the OpenXR layer (`native/xr_layer`, crate `game_xr_layer`). The Makefile's adb commands run under `tools/with_headset_lock.sh`, the lock pfp shares, except `make quest-log` (a read-only stream). Run any adb command of your own through it too, and never take or remove a lock another process holds. Godot's editor (`--import`, exports) polls adb for devices on its own, read-only and outside the lock; `project.godot`'s `[editor_overrides]` stops it from running `adb kill-server` at exit.
- Frame rate on the headset (README *Frame stream and soak*): every headset launch writes a per-frame stream (`files/device_logs/stream_<unix time>.jsonl`; rows built in Rust on the main thread without allocation, written by a Rust thread). `make quest-soak [SOAK_SECONDS=N] [SOAK_MAX_LATE=N]` runs an unattended soak of the installed build and reports it (`SOAK_SCHEDULE=bot|stress|demo`; display switches `MSAA=`, `RES=`, `FOVEATION=`, `FOVEATION_DYNAMIC=` for that launch only), `make quest-reports` pulls every stream into `build/device_logs/` (gitignored), `make drops [DROPS_STREAM=path] [DROPS_GATE=--max-late=N]` reports one: late frames counted by predicted-display steps, stage medians, p97 and maxima, each late frame with its stages. A row's stages are the previous frame's. Anything new that runs per frame: keep it off the stream's main-thread path (no allocation, no file I/O, no lock waits), and measure before and after with a soak.
- Renderers: `RENDERER=mobile` on `make quest-apk` or `make quest-install` builds for Mobile (Vulkan) instead of Compatibility, the default; both install as the same app. `make renderer-ab [SOAK_SECONDS=N] [RUNS=N]` builds both and compares them over interleaved stress soaks, leaving Compatibility installed. Check first that foveation reaches Mobile (README *Renderer A/B*). Soaks need a lit room and the headset on its charger, plugged in over USB, level and not moved. A soak pauses the guardian and puts it back: nobody wears the headset meanwhile.
- Exports need Godot 4.7.2's export templates.

## Browser

godot-rust can target the web (`experimental-wasm` feature), but it needs nightly Rust, Emscripten, `-Zbuild-std` and Godot's web export templates. Threaded web builds also need cross-origin isolation headers. None of this is set up. Keeping the game rules in `game_core`, with no Godot types and no threads, keeps that door open.
