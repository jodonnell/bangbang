#!/usr/bin/env bash
# tools/quest_export.sh PRESET APK LOG (make quest-apk), from the project folder: exports the
# Quest debug APK with Godot (--export-debug, the Gradle build in android/build), Godot's log in
# LOG, then checks the APK, since an export can pass and still ship a build that cannot work. It
# fails, naming what is missing, when Godot's log has an error, or when the APK lacks the Rust
# extension (the Android library as an ELF file, the .gdextension, and the extension in the APK's
# extension_list.cfg: an export whose library is missing from native/bin/ still packs an empty
# entry) or the OpenXR layer (native/xr_layer: its library and its manifest; without it the game
# runs, but its frames cost the GPU about a third more). make native-lib ANDROID=1 builds both
# libraries first. Trimmed from pfp's tools/quest_export.sh (no Meta toolkit, baked servers or
# release builds). GODOT names Godot (default godot); JAVA_HOME reaches Gradle. QUEST_ARGS, when
# set, is the command line the preset must pass the app (its command_line/extra_args, which the
# export packs into assets/_cl_): the Quest Mobile preset's renderer switch, whose loss would
# otherwise ship a Compatibility build under the Mobile name.
set -uo pipefail

if [ $# -ne 3 ]; then
	echo "quest-export: usage: tools/quest_export.sh PRESET APK LOG"
	exit 2
fi
preset=$1 apk=$2 log=$3
mkdir -p "$(dirname "$apk")" "$(dirname "$log")" || exit 1
rm -f "$apk"

# Godot runs in the background so an INT or TERM reaches this script's traps at once (bash runs a
# trap only once its foreground command ends); they stop Godot too.
child=""
stop() {
	[ -n "$child" ] && kill "$child" 2> /dev/null && wait "$child" 2> /dev/null
	exit "$1"
}
trap 'stop 130' INT
trap 'stop 143' TERM
"${GODOT:-godot}" --headless --path . --export-debug "$preset" "$apk" --log-file "$log" &
child=$!
wait "$child"
status=$?
child=""
# A failed export's APK is removed, so make quest-install can never install it.
[ "$status" = 0 ] || {
	echo "quest-export: Godot's export exited $status (log: $log)"
	rm -f "$apk"
	exit "$status"
}
if grep -nE "ERROR:|SCRIPT ERROR:|Parse Error:" "$log"; then
	echo "quest-export: Godot reported an export error ($log)"
	rm -f "$apk"
	exit 1
fi

listing=$(unzip -Z1 "$apk" 2> /dev/null) || {
	echo "quest-export: $apk is not a readable APK"
	exit 1
}
# Whether the APK's entry $1 is an ELF library.
elf() {
	[ "$(unzip -p "$apk" "$1" 2> /dev/null | head -c 4 | od -An -c | tr -d ' \n')" = 177ELF ]
}
extension=native/bin/game.gdextension
library=lib/arm64-v8a/libgame_godot.so
layer=lib/arm64-v8a/libgame_xr_layer.so
layer_manifest=assets/openxr/1/api_layers/implicit.d/game_xr_layer.json
missing=""
grep -qxF "assets/$extension" <<< "$listing" || missing="$missing assets/$extension,"
elf "$library" || missing="$missing $library (an ELF library),"
unzip -p "$apk" assets/.godot/extension_list.cfg 2> /dev/null | grep -qxF "res://$extension" ||
	missing="$missing res://$extension in assets/.godot/extension_list.cfg,"
elf "$layer" || missing="$missing $layer (an ELF library),"
grep -qxF "$layer_manifest" <<< "$listing" || missing="$missing $layer_manifest,"
if [ -n "${QUEST_ARGS:-}" ]; then
	# Each argument length-prefixed: the prefixes (unprintable for these lengths) read as spaces.
	unzip -p "$apk" assets/_cl_ 2> /dev/null | LC_ALL=C tr -c '[:print:]' ' ' | tr -s ' ' | grep -qF -- "$QUEST_ARGS" ||
		missing="$missing the command line '$QUEST_ARGS' in assets/_cl_,"
fi
if [ -n "$missing" ]; then
	echo "quest-export: $apk lacks:${missing%,} (make native-lib ANDROID=1 builds the libraries; the preset must not exclude native/bin/ or openxr/)"
	rm -f "$apk"
	exit 1
fi
echo "quest-export: $apk carries the Rust extension and the OpenXR layer"
