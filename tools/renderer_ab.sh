#!/usr/bin/env bash
# tools/renderer_ab.sh (make renderer-ab, under the headset lock): the renderer A/B on the headset.
# Side A is the Compatibility build (OpenGL ES, preset "Quest"), side B the Mobile build (Vulkan,
# preset "Quest Mobile"); both APKs are built first. Each run installs one side's APK and plays one
# soak of it (tools/quest_soak.sh: the stress schedule by default, the same fixed foveation level
# asked of both sides), interleaved A, B, A, B so the headset's warmth and the room's light fall on
# both alike. A soak takes part only if its stream ran on that side's renderer (a Mobile APK that
# fell back to OpenGL would compare a build with itself) and `drops --comparable` accepts it: an end
# line, enough timed frames (an eighth of the soak's at 120 Hz) and, on Mobile, the viewport in the
# XR VRS mode, without which Godot's Mobile renderer applies no foveation at all. Then the drops
# report's comparison (`drops --compare`): late frames a minute over the timed frames, the stages,
# and the runtime's GPU%, GPU level and clock, App ms and stale frames side by side.
#
# A failed soak (a Guardian dialog in a dark room or an unworn headset, a crash) is reported and the
# runs go on; the comparison covers the soaks that took part, and the tool exits 1 if any did not.
# INT, TERM or HUP (or losing the process that started it, the headset lock's wrapper) stops it at
# once: the running soak is told to stop and cleans up after itself (the app stopped, the proximity
# sensor back), nothing more is installed and nothing is compared. The last lines always say which
# build is installed, and warn if the proximity sensor is still off. The streams stay in
# DEVICE_LOGS; RENDERER_AB_RUNS_FILE gets the label=stream list. A full run ends with side A's APK
# installed (the default build).
#
# Environment: ADB, PACKAGE, DEVICE_LOGS (required); APK_A, APK_B (the two APKs); LABEL_A, LABEL_B
# (compatibility, mobile); RENDERER_A, RENDERER_B (what each stream's renderer starts with:
# gl_compatibility, mobile); RUNS (soaks a side, 1 to 20, default 3); SOAK_SECONDS (10 or more, default 120);
# SOAK_SCHEDULE (stress); FOVEATION (fixed foveation level for both, default 2; FOVEATION_DYNAMIC
# stays off unless set), MSAA, RES (passed through); SOAK_TOOL and DROPS_TOOL (the soak and the
# report, for the self-test; tools/quest_soak.sh and tools/drops.sh); AB_POLL (s between checks on
# the running step, default 0.5).
set -uo pipefail

say() { echo "renderer-ab: $*"; }
fail() {
	say "$*"
	exit 1
}

here="$(cd "$(dirname "$0")/.." && pwd)"
: "${ADB:?renderer-ab: ADB is required}" "${PACKAGE:?renderer-ab: PACKAGE is required}"
: "${DEVICE_LOGS:?renderer-ab: DEVICE_LOGS is required}"
apk_a=${APK_A:-build/quest/game-quest-debug.apk}
apk_b=${APK_B:-build/quest/game-quest-mobile-debug.apk}
label_a=${LABEL_A:-compatibility}
label_b=${LABEL_B:-mobile}
renderer_a=${RENDERER_A:-gl_compatibility}
renderer_b=${RENDERER_B:-mobile}
runs=${RUNS:-3}
seconds=${SOAK_SECONDS:-120}
schedule=${SOAK_SCHEDULE:-stress}
foveation=${FOVEATION-2}
soak_tool=${SOAK_TOOL:-$here/tools/quest_soak.sh}
drops_tool=${DROPS_TOOL:-$here/tools/drops.sh}

[[ "$runs" =~ ^[0-9]+$ ]] && [ "$runs" -ge 1 ] && [ "$runs" -le 20 ] || fail "RUNS must be a whole number from 1 to 20, not '$runs'"
[[ "$seconds" =~ ^[0-9]+$ ]] && [ "$seconds" -ge 10 ] || fail "SOAK_SECONDS must be a whole number of seconds from 10, not '$seconds'"
[[ "$label_a" =~ ^[a-z0-9_-]{1,24}$ ]] && [[ "$label_b" =~ ^[a-z0-9_-]{1,24}$ ]] && [ "$label_a" != "$label_b" ] ||
	fail "LABEL_A and LABEL_B must be two different short names (a-z, 0-9, _ and -)"
for apk in "$apk_a" "$apk_b"; do
	[ -s "$apk" ] || fail "no APK at $apk (make quest-apk and make quest-apk RENDERER=mobile build them)"
done
runs_file=${RENDERER_AB_RUNS_FILE:-build/logs/renderer-ab.runs}
stream_file="${runs_file%.runs}.stream"
mkdir -p "$DEVICE_LOGS" "$(dirname "$runs_file")" || exit 1
: > "$runs_file" || fail "cannot write $runs_file"

compare=()
failed=0
# The build on the headset as far as this run knows: "" untouched.
installed=""
child=""
started_by=$PPID

# The last word on the headset's state, on every exit after the first install.
headset_state() {
	[ -n "$installed" ] || return 0
	say "installed now: $installed"
	if [ "$("$ADB" shell dumpsys vrpowermanager 2> /dev/null | tr -d '\r' | sed -n 's/^Virtual proximity state: //p')" = CLOSE ]; then
		say "the proximity sensor is still off (the headset won't sleep); put it back with:"
		echo "  $ADB shell am broadcast -a com.oculus.vrpowermanager.automation_disable"
	fi
}
# Stops everything: the running step first, which gets to clean up.
stop() {
	trap '' INT TERM HUP
	say "stopping ($2)"
	if [ -n "$child" ]; then
		kill -TERM "$child" 2> /dev/null
		while kill -0 "$child" 2> /dev/null; do sleep "${AB_POLL:-0.5}"; done
		wait "$child" 2> /dev/null
	fi
	headset_state
	say "stopped: no comparison"
	exit "$1"
}
trap 'stop 130 interrupted' INT
trap 'stop 143 terminated' TERM
trap 'stop 129 "the terminal closed"' HUP
# Runs a step in the background and watches it, so a signal is handled at once: bash would put it
# off until a foreground step ended, and a soak that answers Ctrl-C itself would hide it from here.
# Background steps ignore Ctrl-C; stop() tells them.
run() {
	local status
	"$@" &
	child=$!
	while kill -0 "$child" 2> /dev/null; do
		sleep "${AB_POLL:-0.5}"
		[ "$(ps -o ppid= -p $$ | tr -d ' ')" = "$started_by" ] || stop 143 "the process that started it is gone"
	done
	wait "$child"
	status=$?
	child=""
	return "$status"
}
install() {
	installed="not certain: the install of $2 did not finish (make quest-install puts the default build back)"
	run "$ADB" install -r "$1" || return 1
	installed="$2 ($1)"
}
# Leaves a run out of the comparison, saying why.
leave_out() {
	say "run $i, $label: $1"
	failed=$((failed + 1))
}

# An eighth of the frames a soak at 120 Hz has: a soak that ran at a steady 30 fps, every frame late,
# still counts (the startup grace takes 2 s off it); fewer were not a soak.
min_frames=$((seconds * 15))
for ((i = 1; i <= runs; i++)); do
	for side in a b; do
		if [ "$side" = a ]; then
			apk=$apk_a label=$label_a renderer=$renderer_a
		else
			apk=$apk_b label=$label_b renderer=$renderer_b
		fi
		say "run $i of $runs, $label: installing $apk"
		install "$apk" "$label" || {
			leave_out "the install failed; skipping the soak"
			continue
		}
		rm -f "$stream_file"
		run env SOAK_SECONDS="$seconds" SOAK_SCHEDULE="$schedule" FOVEATION="$foveation" \
			SOAK_STREAM_FILE="$stream_file" "$soak_tool" || {
			leave_out "the soak failed (a Guardian dialog? see above); going on"
			continue
		}
		stream=$(cat "$stream_file" 2> /dev/null)
		[ -s "$stream" ] || {
			leave_out "the soak named no stream; going on"
			continue
		}
		ran=$(grep -m1 '"kind":"setup"' "$stream" | sed -n 's/.*"renderer":"\([^"]*\)".*/\1/p')
		case "$ran" in
		"$renderer"*) ;;
		*)
			leave_out "the stream ran on '${ran:-no renderer}', not $renderer: left out of the comparison"
			continue
			;;
		esac
		run "$drops_tool" --comparable "--min-frames=$min_frames" "$stream" || {
			leave_out "its stream can't be compared (above): left out of the comparison"
			continue
		}
		say "run $i, $label: ran on $ran: $stream"
		compare+=("$label=$stream")
		echo "$label=$stream" >> "$runs_file"
	done
done

# Side A's build stays installed: the default one.
install "$apk_a" "$label_a" || say "could not put $label_a's APK back"

if [ "${#compare[@]}" -eq 0 ]; then
	headset_state
	fail "no soak finished that can be compared"
fi
say "comparing ${#compare[@]} soaks (${schedule}, ${seconds} s, foveation ${foveation:-as the project sets it})"
run "$drops_tool" --compare "--min-frames=$min_frames" "${compare[@]}"
status=$?
headset_state
[ "$status" = 0 ] || exit "$status"
[ "$failed" = 0 ] || fail "$failed of $((2 * runs)) soaks failed or were left out (above)"
say "done"
