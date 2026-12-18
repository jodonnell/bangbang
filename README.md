# godot-template

A 2D Godot 4.7 game with its rules in Rust.

## Start a project from the template

On GitHub press "Use this template", clone the new repository, then:

```sh
make rename NAME=my-game   # project name, Windows export name and the titles of README.md and CLAUDE.md
make validate              # builds the extension and runs every check
```

Then replace the sample (a square you walk around with WASD or the arrow keys): the rules in `native/core/src/game.rs`, the node in `native/godot/src/game_root.rs` and its tests in `tests/suites/game_root_tests.gd`. Delete this section, and describe the game here and at the top of `CLAUDE.md`.

## Run

```sh
make run          # build the Rust extension and start the game
make validate     # every check: Rust lint and tests, GDScript format, lint and warnings, suites, smoke
make screenshots  # a frame of the main scene into build/screens/ (needs a display)
make windows      # a Windows build, from the Mac
```

Needs Godot 4.7.2 on the PATH, Rust 1.99.1 through rustup, and gdtoolkit 4.5.0 (`pip install gdtoolkit==4.5.0`). Saves and logs go to `user://` (on macOS, `~/Library/Application Support/Godot/app_userdata/<project name>/`).

### Windows build

`make windows` builds `build/<project name>-windows.zip` from the Mac: unzip it on a 64-bit Windows 10 or 11 PC and run the `.exe` (keep the DLL next to it). It cross-compiles the extension with MinGW-w64 and exports the `Windows Desktop` preset in `export_presets.cfg`. One-time setup:

```sh
brew install mingw-w64
rustup target add x86_64-pc-windows-gnu --toolchain 1.99.1
```

plus Godot 4.7.2's Windows export templates (`windows_*_x86_64*.exe` from the release's `.tpz`) in `~/Library/Application Support/Godot/export_templates/4.7.2.stable/`. The build isn't code-signed, so Windows SmartScreen warns on first run ("More info", then "Run anyway").

## Code

- `native/core`: the game's rules in plain Rust, with unit tests.
- `native/godot`: the GDExtension, with the Godot node classes.
- `tests/`: headless GDScript suites. `tools/`: build, Godot wrapper, warning gate, screenshot and rename scripts.
- `docs/backlog.md`: ideas and open questions. `CLAUDE.md`: rules for contributors (and Claude).
