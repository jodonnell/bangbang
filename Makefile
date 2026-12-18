GODOT ?= godot
GDFORMAT ?= gdformat
GDLINT ?= gdlint
GDFORMAT_ARGS = --line-length 120
RUSTUP_BIN ?= /opt/homebrew/opt/rustup/bin
NATIVE_CARGO = cd native && export PATH="$(RUSTUP_BIN):$$PATH" && cargo
GD_FILES = $$(find . -name '*.gd' -not -path './build/*' -not -path './.godot/*')

.PHONY: run native-lib native-test native-lint native-format format check-format lint \
	import check-warnings test smoke screenshots validate windows rename

## Names a project made from the template: make rename NAME=my-game
rename:
	@tools/rename.sh "$(NAME)"

## The game on the desktop.
run: native-lib
	$(GODOT) --path .

## A Windows x86_64 build from the Mac: build/NAME-windows.zip (tools/export_windows.sh).
windows: native-lib
	@RUSTUP_BIN="$(RUSTUP_BIN)" GODOT="$(GODOT)" tools/export_windows.sh

## Builds the Rust GDExtension into native/bin/ and imports the project once. The extension is listed
## before that import: Godot 4.7.2 crashes (signal 11) at the end of an import that discovers it.
native-lib:
	@RUSTUP_BIN="$(RUSTUP_BIN)" tools/native_godot.sh
	@grep -qs "res://native/bin/game.gdextension" .godot/extension_list.cfg || { \
		mkdir -p .godot \
		&& echo "res://native/bin/game.gdextension" >> .godot/extension_list.cfg \
		&& GODOT="$(GODOT)" tools/run_godot.sh native-import --import; }

native-test:
	$(NATIVE_CARGO) test --locked --quiet -p game_core

native-lint:
	$(NATIVE_CARGO) fmt --all --check \
		&& cargo clippy --workspace --all-targets --locked --quiet -- -D warnings

native-format:
	$(NATIVE_CARGO) fmt --all

format:
	$(GDFORMAT) $(GDFORMAT_ARGS) $(GD_FILES)

check-format:
	@command -v "$(GDFORMAT)" > /dev/null || { echo "gdformat not found: pip install gdtoolkit==4.5.0"; exit 1; }
	$(GDFORMAT) $(GDFORMAT_ARGS) --check $(GD_FILES)

lint:
	@command -v "$(GDLINT)" > /dev/null || { echo "gdlint not found: pip install gdtoolkit==4.5.0"; exit 1; }
	$(GDLINT) $(GD_FILES)

import: native-lib
	GODOT="$(GODOT)" tools/run_godot.sh import --import

## Compiles every script, so project.godot's warnings-as-errors fail the gate.
check-warnings: import
	GODOT="$(GODOT)" tools/run_godot.sh warnings --script res://tools/check_warnings.gd

## The headless GDScript suites (tests/run_tests.gd), against the built extension.
test: native-lib
	GODOT="$(GODOT)" tools/run_godot.sh tests --script res://tests/run_tests.gd

## Runs the main scene headless for 120 frames.
smoke: native-lib
	GODOT="$(GODOT)" tools/run_godot.sh smoke --quit-after 120

## Saves a screenshot of the main scene to build/screens/ (needs a display).
screenshots: native-lib
	$(GODOT) --path . --script res://tools/screenshot.gd

## The gate for every change.
validate: native-lint native-test check-format lint check-warnings test smoke
	@echo "validate: all checks passed"
