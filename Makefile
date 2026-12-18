GODOT ?= godot
GDFORMAT ?= gdformat
GDLINT ?= gdlint
GDFORMAT_ARGS = --line-length 120
RUSTUP_BIN ?= /opt/homebrew/opt/rustup/bin
NATIVE_CARGO = cd native && export PATH="$(RUSTUP_BIN):$$PATH" && cargo
## Our scripts only: not Godot's Gradle template (android/) or downloaded addons (addons/).
GD_FILES = $$(find . -name '*.gd' -not -path './build/*' -not -path './.godot/*' -not -path './android/*' -not -path './addons/*')

.PHONY: run native-lib native-test native-lint native-format format check-format lint \
	import check-warnings test smoke screenshots validate windows rename \
	android-template openxr-vendors quest-apk quest-install quest-log check-headset-lock \
	check-quest-export quest-reports quest-soak drops check-drops check-quest-soak renderer-ab \
	check-renderer-ab sounds check-sounds

## Names a project made from the template: make rename NAME=my-game
rename:
	@tools/rename.sh "$(NAME)"

## The game on the desktop. ARGS go to the game: make run ARGS=--bot (the bot plays the level).
ARGS ?=
run: native-lib
	$(GODOT) --path . $(if $(ARGS),-- $(ARGS))

## A Windows x86_64 build from the Mac: build/NAME-windows.zip (tools/export_windows.sh).
windows: native-lib
	@RUSTUP_BIN="$(RUSTUP_BIN)" GODOT="$(GODOT)" tools/export_windows.sh

## Builds the Rust GDExtension into native/bin/ and imports the project once. The extension is listed
## before that import (Godot 4.7.2 crashes, signal 11, at the end of an import that discovers it). It
## imports again when a committed asset hasn't been (one pulled since).
## ANDROID=1 also builds it and the OpenXR layer (native/xr_layer) for the Quest (Android arm64).
ANDROID ?=
native-lib:
	@RUSTUP_BIN="$(RUSTUP_BIN)" tools/native_godot.sh $(if $(filter 1,$(ANDROID)),--android)
	@grep -qs "res://native/bin/game.gdextension" .godot/extension_list.cfg || { \
		mkdir -p .godot \
		&& echo "res://native/bin/game.gdextension" >> .godot/extension_list.cfg \
		&& GODOT="$(GODOT)" tools/run_godot.sh native-import --import; }
	@for file in $$(sed -n 's|^path="res://\(.*\)"$$|\1|p' $$(git ls-files 'assets/*.import')); do \
		[ -e "$$file" ] || { GODOT="$(GODOT)" tools/run_godot.sh native-import --import; break; }; \
	done

## Self-test for the copy of the main checkout's Cargo output a new worktree starts from
## (tools/seed_cargo.sh, run by native-lib).
.PHONY: check-seed-cargo
check-seed-cargo:
	@tools/check_seed_cargo.sh
validate: check-seed-cargo

native-test:
	$(NATIVE_CARGO) test --locked --quiet -p game_core -p game_xr_layer -p game_godot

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

## Runs the main scene headless for 120 frames, the player rig playing its built-in sway and the bot
## playing the level (the world steps with the bot's input).
smoke: native-lib
	GODOT="$(GODOT)" tools/run_godot.sh smoke --quit-after 120 -- --demo-poses --bot

## Writes the game's sounds into assets/audio/ (tools/gen_sounds.py: synthesized, deterministic, stdlib
## only). Commit the WAVs; Godot imports them (their .import files are committed too).
sounds:
	python3 tools/gen_sounds.py assets/audio

## Self-test for the sound generator (tools/check_sounds.sh): two runs write the same bytes, and they
## are the committed assets/audio/*.wav.
check-sounds:
	@tools/check_sounds.sh

## Saves a screenshot of the main scene to build/screens/ (needs a display).
screenshots: native-lib
	$(GODOT) --path . --script res://tools/screenshot.gd

## The gate for every change.
validate: native-lint native-test check-format lint check-warnings test smoke check-headset-lock \
	check-quest-export check-drops check-quest-soak check-renderer-ab check-sounds
	@echo "validate: all checks passed"

## The Quest build (README *Quest build*; not part of validate, needs the Android SDK and NDK).
ADB ?= $(HOME)/Library/Android/sdk/platform-tools/adb
GODOT_TEMPLATES ?= $(HOME)/Library/Application Support/Godot/export_templates/4.7.2.stable
## JDK 17 for Godot's Gradle build: keg-only in Homebrew, so off the PATH; passed as JAVA_HOME.
QUEST_JDK ?= /opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home
QUEST_PACKAGE := com.bangbang.clockjam
## The Quest build's renderer: compatibility (OpenGL ES, preset "Quest", the default) or mobile
## (Vulkan, preset "Quest Mobile": the same project, launched with `--rendering-method mobile
## --rendering-driver vulkan` from the preset's command line, which quest-apk checks the APK
## carries). Both install as the same app; make renderer-ab compares them.
RENDERER ?= compatibility
MOBILE_ARGS := --rendering-method mobile --rendering-driver vulkan
QUEST_APK_compatibility := build/quest/game-quest-debug.apk
QUEST_APK_mobile := build/quest/game-quest-mobile-debug.apk
QUEST_PRESET := $(if $(filter mobile,$(RENDERER)),Quest Mobile,Quest)
QUEST_APK := $(QUEST_APK_$(RENDERER))
ifeq ($(QUEST_APK),)
$(error RENDERER must be compatibility or mobile, not '$(RENDERER)')
endif
## Every adb command here but quest-log's runs under the headset lock that pfp's checkouts take too
## (tools/with_headset_lock.sh; HEADSET_LOCK_DIR moves it). Godot's editor polls adb on its own
## (README *Quest build*).
HEADSET_LOCK := tools/with_headset_lock.sh

## The OpenXR vendors plugin (the Meta loader and export plugin), pinned and checksummed as in pfp,
## unpacked into addons/ (gitignored). Desktop runs load it too (its macOS library), harmlessly.
OPENXR_VENDORS_VERSION := 5.1.0-stable
OPENXR_VENDORS_SHA256 := 6a838dbdf4115549e4511ebee0da9a5dcc8f9f6258d4cc2f2ee57a907a3e2911
OPENXR_VENDORS_ZIP := build/godotopenxrvendorsaddon-$(OPENXR_VENDORS_VERSION).zip
OPENXR_VENDORS_DIR := addons/godotopenxrvendors

## Unpacks Godot's Gradle build template into android/build (gitignored).
android-template:
	rm -rf android
	mkdir -p android/build
	unzip -q "$(GODOT_TEMPLATES)/android_source.zip" -d android/build
	printf "%s" "$$(cat "$(GODOT_TEMPLATES)/version.txt")" > android/.build_version
	touch android/build/.gdignore

openxr-vendors: native-lib
	mkdir -p build addons
	@# A download is kept only once its checksum passes, so an interrupted one is retried.
	test -f $(OPENXR_VENDORS_ZIP) || { curl -fsSL -o $(OPENXR_VENDORS_ZIP).part https://github.com/GodotVR/godot_openxr_vendors/releases/download/$(OPENXR_VENDORS_VERSION)/godotopenxrvendorsaddon.zip && \
		echo "$(OPENXR_VENDORS_SHA256)  $(OPENXR_VENDORS_ZIP).part" | shasum -a 256 -c - && mv $(OPENXR_VENDORS_ZIP).part $(OPENXR_VENDORS_ZIP); }
	echo "$(OPENXR_VENDORS_SHA256)  $(OPENXR_VENDORS_ZIP)" | shasum -a 256 -c -
	rm -rf $(OPENXR_VENDORS_DIR) build/openxr-vendors
	unzip -q $(OPENXR_VENDORS_ZIP) "asset/addons/godotopenxrvendors/*" -d build/openxr-vendors
	mv build/openxr-vendors/asset/addons/godotopenxrvendors $(OPENXR_VENDORS_DIR)
	rm -rf build/openxr-vendors
	@# Listed before the import, as native-lib does: Godot 4.7.2 crashes at the end of an import
	@# that discovers an extension.
	@grep -qs "res://$(OPENXR_VENDORS_DIR)/plugin.gdextension" .godot/extension_list.cfg \
		|| echo "res://$(OPENXR_VENDORS_DIR)/plugin.gdextension" >> .godot/extension_list.cfg
	@# Under the headset lock, as quest-apk's export: the editor's Android plugin runs adb.
	$(HEADSET_LOCK) env GODOT="$(GODOT)" tools/run_godot.sh vendors-import --import
	printf "%s" "$(OPENXR_VENDORS_VERSION)" > $(OPENXR_VENDORS_DIR)/.version

## The Quest debug APK ($(QUEST_APK); RENDERER=mobile: the Vulkan one): the extension and the
## OpenXR layer for Android, the Gradle template and the vendors plugin when missing, then the
## export, which tools/quest_export.sh checks.
## JAVA_HOME reaches Gradle; the Android SDK path and the debug keystore come from Godot's editor
## settings.
quest-apk:
	@test -s "$(GODOT_TEMPLATES)/version.txt" || { echo "quest-apk: no Godot export templates in $(GODOT_TEMPLATES) (version.txt missing; README *Quest build*)"; exit 1; }
	$(MAKE) --no-print-directory native-lib ANDROID=1 GODOT="$(GODOT)"
	@test "$$(cat android/.build_version 2>/dev/null)" = "$$(cat "$(GODOT_TEMPLATES)/version.txt")" \
		|| $(MAKE) --no-print-directory android-template GODOT_TEMPLATES="$(GODOT_TEMPLATES)"
	@test "$$(cat $(OPENXR_VENDORS_DIR)/.version 2>/dev/null)" = "$(OPENXR_VENDORS_VERSION)" \
		|| $(MAKE) --no-print-directory openxr-vendors GODOT="$(GODOT)"
	@# Under the headset lock: Godot's Android export plugin runs adb itself (it polls for devices;
	@# project.godot's [editor_overrides] keeps it from running adb kill-server at exit).
	$(HEADSET_LOCK) env JAVA_HOME="$(QUEST_JDK)" GODOT="$(GODOT)" QUEST_ARGS="$(if $(filter mobile,$(RENDERER)),$(MOBILE_ARGS))" \
		tools/quest_export.sh "$(QUEST_PRESET)" $(QUEST_APK) build/logs/quest-export-$(RENDERER).log

## Builds, installs and launches the APK (RENDERER's) on the headset (USB), under the headset lock, then waits up
## to 15 s for the app's process. An unworn headset can hold the launch (a Guardian dialog), which is
## reported, not failed: the install stands.
quest-install: quest-apk
	$(HEADSET_LOCK) sh -c '$(ADB) install -r $(QUEST_APK) && \
		$(ADB) shell am start -n $(QUEST_PACKAGE)/com.godot.game.GodotAppLauncher && \
		for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do sleep 1; \
			pid=$$($(ADB) shell pidof -s $(QUEST_PACKAGE) | tr -d "\r"); \
			[ -n "$$pid" ] && { echo "quest-install: $(QUEST_PACKAGE) is running, pid $$pid"; exit 0; }; done; \
		echo "quest-install: installed, but not running after 15 s: the headset may be holding the launch (a Guardian dialog while it is not worn)"'

## The running app's log (its process: Godot, the OpenXR layer, the runtime's VrApi line) for as long
## as it runs; with the app not running, the godot and game_xr_layer tags. A read-only stream, so it
## does not take the headset lock (as pfp's quest-log).
quest-log:
	@pid=$$($(ADB) shell pidof -s $(QUEST_PACKAGE) | tr -d '\r'); \
	if [ -n "$$pid" ]; then echo "quest-log: $(QUEST_PACKAGE) is pid $$pid"; $(ADB) logcat --pid="$$pid"; \
	else echo "quest-log: $(QUEST_PACKAGE) is not running; showing the godot and game_xr_layer tags"; \
		$(ADB) logcat -s godot:V game_xr_layer:V; fi

## Self-test for the headset lock (tools/check_headset_lock.sh), on a temporary lock; no headset.
check-headset-lock:
	@tools/check_headset_lock.sh

## Self-test for tools/quest_export.sh's APK checks, with a stub Godot; no Godot, Gradle or headset.
check-quest-export:
	@tools/check_quest_export.sh

## The headset's measurements (README *Frame stream and soak*). Streams pulled from the headset land
## here (build/ is gitignored).
DEVICE_LOGS ?= build/device_logs

## Copies every file in the app's files/device_logs/ (the frame streams) into $(DEVICE_LOGS), under
## the headset lock. A file already here is replaced by the headset's copy: a stream only grows.
quest-reports:
	mkdir -p "$(DEVICE_LOGS)"
	$(HEADSET_LOCK) sh -c 'files=$$($(ADB) shell run-as $(QUEST_PACKAGE) ls files/device_logs | tr -d "\r") || exit 1; \
		for f in $$files; do $(ADB) exec-out run-as $(QUEST_PACKAGE) cat files/device_logs/$$f > "$(DEVICE_LOGS)/$$f.part" \
			&& mv "$(DEVICE_LOGS)/$$f.part" "$(DEVICE_LOGS)/$$f" || exit 1; done'
	ls -l "$(DEVICE_LOGS)"

## One unattended soak of the installed build (tools/quest_soak.sh, under the headset lock): the
## guardian paused, the proximity sensor closed, the soak flag pushed, the app launched; it plays its schedule for
## SOAK_SECONDS of display time with the frame stream on, writes the end line and quits; the stream
## and the runtime's VrApi lines are pulled into $(DEVICE_LOGS) and the sensor put back. Then
## `make drops` on it. SOAK_SCHEDULE: bot (the app's default: the bot plays the arena in a loop),
## stress (the stress level at the content caps) or demo. Display switches for that launch only:
## MSAA=off|2|4, RES=0.5..2.0 (render scale), FOVEATION=0..3 (fixed: dynamic off unless
## FOVEATION_DYNAMIC=on), FOVEATION_DYNAMIC=on|off. SOAK_MAX_LATE=N gates the soak on at most N
## late frames after the startup grace and at least 600 timed frames (no gate by default). The
## guardian is paused for the run and put back: nobody wears the headset meanwhile.
SOAK_SECONDS ?= 60
SOAK_SCHEDULE ?=
SOAK_MAX_LATE ?=
MSAA ?=
RES ?=
FOVEATION ?=
FOVEATION_DYNAMIC ?=
SOAK_SWITCHES = MSAA="$(MSAA)" RES="$(RES)" FOVEATION="$(FOVEATION)" FOVEATION_DYNAMIC="$(FOVEATION_DYNAMIC)"
quest-soak:
	mkdir -p build/logs
	$(HEADSET_LOCK) env ADB="$(ADB)" PACKAGE="$(QUEST_PACKAGE)" DEVICE_LOGS="$(DEVICE_LOGS)" SOAK_SECONDS="$(SOAK_SECONDS)" SOAK_SCHEDULE="$(SOAK_SCHEDULE)" $(SOAK_SWITCHES) SOAK_STREAM_FILE=build/logs/quest-soak.stream tools/quest_soak.sh
	$(MAKE) --no-print-directory drops DROPS_STREAM="$$(cat build/logs/quest-soak.stream)" $(if $(SOAK_MAX_LATE),DROPS_GATE=--max-late=$(SOAK_MAX_LATE))

## The drops report over a frame stream (game_core::drops; no Godot): DROPS_STREAM=<path>, by
## default the newest stream_*.jsonl in $(DEVICE_LOGS) (tools/drops.sh). DROPS_GATE gates it:
## --max-late=N and --max-stalled=N fail it over N late (stalled) frames after the startup grace,
## and any gate fails a stream with fewer than --min-frames=N timed frames (600 by default).
DROPS_STREAM ?=
DROPS_GATE ?=
drops:
	@stream="$${DROPS_STREAM:-$$(ls -t "$(DEVICE_LOGS)"/stream_*.jsonl 2> /dev/null | head -1)}"; \
	[ -n "$$stream" ] || { echo "drops: no stream in $(DEVICE_LOGS) (make quest-reports, or DROPS_STREAM=path)"; exit 1; }; \
	RUSTUP_BIN="$(RUSTUP_BIN)" tools/drops.sh "$$stream" $(DROPS_GATE)

## Self-test for the drops report's runner on the fixture stream (tools/check_drops.sh).
check-drops:
	@RUSTUP_BIN="$(RUSTUP_BIN)" tools/check_drops.sh

## Self-test for tools/quest_soak.sh with a stub adb (tools/check_quest_soak.sh); no headset.
check-quest-soak:
	@tools/check_quest_soak.sh

## The renderer A/B on the headset (tools/renderer_ab.sh, under the headset lock): builds both APKs
## (Compatibility and Mobile), then RUNS soaks a side (default 3) of SOAK_SECONDS each (default
## 120), interleaved A, B, A, B, each installing its APK first: the stress schedule
## (AB_SCHEDULE=bot for the bot), foveation level AB_FOVEATION (default 2, dynamic off) asked of
## both sides (a Mobile run whose viewport doesn't apply it is left out), MSAA and RES passed
## through. Prints `drops --compare` over them: late frames a minute, the stages' medians and p97
## (render CPU among them), the runtime's GPU%, GPU level and clock, App ms and stale frames. A lit
## room and a headset on its charger, level, facing forward and not moved, plugged in over USB: a
## Guardian dialog stops a soak (reported; the rest compared). Ctrl-C stops it all. Leaves the
## Compatibility build installed. README *Frame stream and soak* has the times.
RUNS ?= 3
AB_SCHEDULE ?= stress
AB_FOVEATION ?= 2
renderer-ab:
	$(MAKE) --no-print-directory quest-apk RENDERER=compatibility
	$(MAKE) --no-print-directory quest-apk RENDERER=mobile
	$(HEADSET_LOCK) env ADB="$(ADB)" PACKAGE="$(QUEST_PACKAGE)" DEVICE_LOGS="$(DEVICE_LOGS)" RUNS="$(RUNS)" \
		SOAK_SECONDS="$(if $(filter file,$(origin SOAK_SECONDS)),120,$(SOAK_SECONDS))" SOAK_SCHEDULE="$(AB_SCHEDULE)" \
		FOVEATION="$(AB_FOVEATION)" FOVEATION_DYNAMIC="$(FOVEATION_DYNAMIC)" MSAA="$(MSAA)" RES="$(RES)" RUSTUP_BIN="$(RUSTUP_BIN)" \
		APK_A=$(QUEST_APK_compatibility) APK_B=$(QUEST_APK_mobile) tools/renderer_ab.sh

## Self-test for tools/renderer_ab.sh with stubs (tools/check_renderer_ab.sh); no headset.
check-renderer-ab:
	@tools/check_renderer_ab.sh
