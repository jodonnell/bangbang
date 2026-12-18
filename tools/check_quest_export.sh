#!/usr/bin/env bash
# Self-test for tools/quest_export.sh (make check-quest-export, part of make validate), with a stub
# Godot that "exports" an APK zipped from a staged folder: no Godot, Gradle or headset. A full APK
# passes and is kept; an APK lacking the layer library, with an empty or non-ELF extension library,
# lacking the layer manifest or the extension_list.cfg entry fails, as does an export whose log has
# an ERROR or whose Godot fails, and each failure leaves no APK behind. With QUEST_ARGS (the Quest
# Mobile preset's renderer switch) the APK must carry that command line in assets/_cl_.
set -uo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
root=$(mktemp -d "${TMPDIR:-/tmp}/quest-export-check-XXXXXX") || {
	echo "check-quest-export: could not create a temporary directory"
	exit 1
}
trap 'rm -rf "${root:?}"' EXIT
fail() {
	echo "check-quest-export: $1"
	exit 1
}
command -v zip > /dev/null || fail "zip not found"

# The stub takes Godot's export arguments (... --export-debug PRESET APK --log-file LOG), zips
# STUB_STAGE into APK, writes STUB_LOG_LINE to LOG and exits STUB_STATUS.
stub="$root/godot"
cat > "$stub" << 'STUB'
#!/usr/bin/env bash
while [ $# -gt 0 ]; do
	case "$1" in
	--export-debug) apk=$3; shift 3 ;;
	--log-file) log=$2; shift 2 ;;
	*) shift ;;
	esac
done
echo "${STUB_LOG_LINE:-Godot export log}" > "$log"
(cd "$STUB_STAGE" && zip -qr - .) > "$apk"
exit "${STUB_STATUS:-0}"
STUB
chmod +x "$stub"

# Stages the full APK in $root/stage-$1.
stage_full() {
	local s="$root/stage-$1"
	mkdir -p "$s/lib/arm64-v8a" "$s/assets/native/bin" "$s/assets/.godot" "$s/assets/openxr/1/api_layers/implicit.d"
	printf '\177ELF fake library' > "$s/lib/arm64-v8a/libgame_godot.so"
	printf '\177ELF fake layer' > "$s/lib/arm64-v8a/libgame_xr_layer.so"
	echo "[configuration]" > "$s/assets/native/bin/game.gdextension"
	printf 'res://addons/godotopenxrvendors/plugin.gdextension\nres://native/bin/game.gdextension\n' > "$s/assets/.godot/extension_list.cfg"
	echo "{}" > "$s/assets/openxr/1/api_layers/implicit.d/game_xr_layer.json"
	echo "$s"
}

# Runs the export of case $1 with the stage $2; sets status and out.
export_case() {
	out=$(cd "$here" && STUB_STAGE="$2" GODOT="$stub" bash tools/quest_export.sh Quest "$root/$1.apk" "$root/$1.log" 2>&1)
	status=$?
}
# Case $1 must fail, saying $3, and leave no APK.
must_fail() {
	export_case "$1" "$2"
	[ "$status" -ne 0 ] || fail "$1: the export passed: $out"
	grep -qF "$3" <<< "$out" || fail "$1: the failure does not mention '$3': $out"
	[ -e "$root/$1.apk" ] && fail "$1: the failed APK was left behind"
	return 0
}

s=$(stage_full full)
export_case full "$s"
[ "$status" = 0 ] || fail "full: a full APK failed: $out"
[ -f "$root/full.apk" ] || fail "full: no APK"

s=$(stage_full no-layer) && rm "$s/lib/arm64-v8a/libgame_xr_layer.so"
must_fail no-layer "$s" "lib/arm64-v8a/libgame_xr_layer.so"
s=$(stage_full empty-lib) && : > "$s/lib/arm64-v8a/libgame_godot.so"
must_fail empty-lib "$s" "lib/arm64-v8a/libgame_godot.so"
s=$(stage_full text-lib) && echo "not a library" > "$s/lib/arm64-v8a/libgame_godot.so"
must_fail text-lib "$s" "lib/arm64-v8a/libgame_godot.so"
s=$(stage_full no-manifest) && rm "$s/assets/openxr/1/api_layers/implicit.d/game_xr_layer.json"
must_fail no-manifest "$s" "game_xr_layer.json"
s=$(stage_full no-list-entry) && echo "res://addons/godotopenxrvendors/plugin.gdextension" > "$s/assets/.godot/extension_list.cfg"
must_fail no-list-entry "$s" "extension_list.cfg"
s=$(stage_full log-error)
STUB_LOG_LINE="ERROR: Can't open file from path 'res://native/bin/libgame_xr_layer.so'." must_fail log-error "$s" "export error"
s=$(stage_full godot-fails)
STUB_STATUS=1 must_fail godot-fails "$s" "exited 1"

# The renderer switch: packed as Godot packs it (a count, then length-prefixed arguments).
switch="--rendering-method mobile --rendering-driver vulkan"
s=$(stage_full mobile) && printf '\004\000\000\000\022\000\000\000--rendering-method\006\000\000\000mobile\022\000\000\000--rendering-driver\006\000\000\000vulkan' > "$s/assets/_cl_"
QUEST_ARGS="$switch" export_case mobile "$s"
[ "$status" = 0 ] || fail "mobile: an APK with the switch failed: $out"
s=$(stage_full no-switch)
QUEST_ARGS="$switch" must_fail no-switch "$s" "assets/_cl_"
s=$(stage_full other-switch) && printf 'x--rendering-method gl_compatibility' > "$s/assets/_cl_"
QUEST_ARGS="--rendering-method mobile" must_fail other-switch "$s" "assets/_cl_"

echo "check-quest-export: passed"
