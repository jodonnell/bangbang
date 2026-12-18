#!/usr/bin/env bash
# tools/quest_soak.sh: one unattended soak on the headset (make quest-soak, which runs it under the
# headset lock and then `make drops` on the stream it pulled). Trimmed from pfp's tools/quest_soak.sh.
#
# It pretends the headset is worn (the virtual proximity sensor closed, so the runtime keeps the
# app awake), pushes the soak flag file (files/soak.json, the app's user://soak.json:
# {"seconds": N[, "schedule": NAME][, display switches]}, game_core::soak), launches the app, waits
# for the end line in the stream the launch writes (files/device_logs/stream_<launch time>.jsonl),
# copies that stream into DEVICE_LOGS and writes its path to SOAK_STREAM_FILE. The app reads and
# deletes the flag at start, plays the schedule for N seconds of display time with the frame stream
# on, writes the end line and quits. Then it saves the runtime's VrApi lines since the launch
# (`logcat -d -v epoch -s VrApi -T <launch>`: FPS, Stale, GPU%, the CPU and GPU levels, App ms)
# beside the stream as stream_<launch time>.vrapi.log, which `make drops` summarises; a failed or
# empty capture is reported and never fails the soak (the log buffer may have rolled over on a
# long one).
#
# It pauses the guardian for the run (debug.oculus.guardian_pause 1, as pfp's does): an unworn headset
# loses tracking, and the guardian's dialog (create a playspace, the room is too dark) then takes the
# focus and stops the app's frames. There is no boundary warning meanwhile: NOBODY WEARS THE HEADSET
# DURING A SOAK. Only the soak does this; ordinary launches keep the guardian. If a dialog does take
# the focus, the app writes no end line, and this tool times out, stops it and restores the headset.
#
# On every exit, failure, Ctrl-C and TERM included, it puts the guardian and the proximity sensor
# back as it found them, or to on and DISABLED if it found them paused and CLOSE, the state a failed
# restore leaves (a restore counts only when adb reads the old state back; otherwise it fails and prints the
# command that restores it), removes the flag file if the app never read it, and stops the app if
# the run did not finish. It overwrites nothing in DEVICE_LOGS.
#
# Environment: ADB, PACKAGE, DEVICE_LOGS, SOAK_STREAM_FILE (required); SOAK_SECONDS (the soak's
# length, 1 to 86400, default 60); SOAK_SCHEDULE (a schedule's name: bot, stress or demo; default
# the app's own, the bot); the display switches, for this launch only (pfp's MSAA/RES and its
# fovea/fovoff), each left at the project's setting when empty: MSAA (off, 2 or 4), RES (the render
# scale, 0.5 to 2.0, e.g. 1.0 or 1.2), FOVEATION (the fixed foveation level, 0 to 3; dynamic
# foveation goes off with it unless FOVEATION_DYNAMIC says on) and FOVEATION_DYNAMIC (on or off);
# ACTIVITY; SOAK_TIMEOUT (s, default 1.5 × the soak plus 2 min), SOAK_POLL (s between polls, 5) and
# SOAK_STALL (s without a new line before it warns, 30).
set -uo pipefail

say() { echo "quest-soak: $*"; }
fail() {
	say "$*"
	exit 1
}
: "${ADB:?}" "${PACKAGE:?}" "${DEVICE_LOGS:?}" "${SOAK_STREAM_FILE:?}"
activity=${ACTIVITY:-com.godot.game.GodotAppLauncher}
seconds=${SOAK_SECONDS:-60}
schedule=${SOAK_SCHEDULE:-}
poll=${SOAK_POLL:-5}
stall=${SOAK_STALL:-30}
flag=files/soak.json
logs=files/device_logs
prox_broadcast=com.oculus.vrpowermanager

[[ "$seconds" =~ ^[1-9][0-9]{0,4}$ ]] && [ "$seconds" -le 86400 ] ||
	fail "SOAK_SECONDS must be a whole number of seconds from 1 to 86400, not '$seconds'"
[ -z "$schedule" ] || [[ "$schedule" =~ ^[a-z_]{1,32}$ ]] ||
	fail "SOAK_SCHEDULE must be a schedule's name (lower-case letters and _), not '$schedule'"
# The display switches, by the flag's keys (game_core::soak::DISPLAY_KEYS).
switches=""
case "${MSAA:-}" in
off) switches="$switches, \"msaa\": 0" ;;
2 | 4) switches="$switches, \"msaa\": $MSAA" ;;
"") ;;
*) fail "MSAA must be off, 2, 4 or empty, not '$MSAA'" ;;
esac
if [ -n "${RES:-}" ]; then
	[[ "$RES" =~ ^[0-9](\.[0-9]{1,3})?$ ]] && awk -v r="$RES" 'BEGIN { exit !(r >= 0.5 && r <= 2.0) }' ||
		fail "RES must be a render scale from 0.5 to 2.0 (e.g. 1.0 or 1.2), not '$RES'"
	switches="$switches, \"render_scale\": $RES"
fi
case "${FOVEATION:-}" in
0 | 1 | 2 | 3) switches="$switches, \"foveation\": $FOVEATION" ;;
"") ;;
*) fail "FOVEATION must be a level from 0 to 3 or empty, not '$FOVEATION'" ;;
esac
case "${FOVEATION_DYNAMIC:-}" in
on) switches="$switches, \"foveation_dynamic\": true" ;;
off) switches="$switches, \"foveation_dynamic\": false" ;;
"") [ -n "${FOVEATION:-}" ] && switches="$switches, \"foveation_dynamic\": false" ;;
*) fail "FOVEATION_DYNAMIC must be on, off or empty, not '$FOVEATION_DYNAMIC'" ;;
esac
flag_json="{\"seconds\": $seconds${schedule:+, \"schedule\": \"$schedule\"}$switches}"
timeout=${SOAK_TIMEOUT:-$((seconds * 3 / 2 + 120))}

dev() { "$ADB" shell "$@" | tr -d '\r'; }
app() { dev run-as "$PACKAGE" "$@"; }
prox_state() { dev dumpsys vrpowermanager | sed -n 's/^Virtual proximity state: //p'; }
# The broadcast that puts the virtual proximity sensor back to state $1.
prox_action() {
	case "$1" in
	CLOSE) echo prox_close ;;
	OPEN) echo prox_open ;;
	*) echo automation_disable ;;
	esac
}

guardian=debug.oculus.guardian_pause
guardian_was=unset
prox_was=""
prox_left=""
flag_pushed=""
launched=""
finished=""
cleanup() {
	local status=$? now restore_failed="" flag_left=""
	# A second Ctrl-C must not cut the restore short.
	trap '' INT TERM
	if [ -n "$launched" ] && [ -z "$finished" ]; then
		say "stopping the app: the run did not finish"
		dev am force-stop "$PACKAGE"
	fi
	if [ -n "$flag_pushed" ]; then
		if app ls "$flag" > /dev/null 2>&1; then
			say "removing the flag file the app never read"
			app rm "$flag"
		fi
		# Gone only if adb still answers and no longer lists it: a flag left behind makes the next
		# ordinary launch soak.
		if app ls "$flag" > /dev/null 2>&1 || [ "$("$ADB" get-state 2> /dev/null | tr -d '\r')" != device ]; then
			say "the flag file $flag may still be on the headset: the next launch would soak"
			flag_left=1
			restore_failed=1
		fi
	fi
	# Restored only when the read after it worked and shows the old value: an empty answer from a dead
	# adb must not pass for an unset property.
	if [ "$guardian_was" != unset ]; then
		if dev setprop "$guardian" "'$guardian_was'" && now=$(dev getprop "$guardian") && [ "$now" = "$guardian_was" ]; then
			say "guardian back on ($guardian '$now')"
		else
			say "could not put $guardian back to '$guardian_was'"
			restore_failed=1
		fi
	fi
	if [ -n "$prox_was" ]; then
		if dev am broadcast -a "$prox_broadcast.$(prox_action "$prox_was")" > /dev/null && now=$(prox_state) &&
			[ "$now" = "$prox_was" ]; then
			if [ -n "$prox_left" ]; then
				say "proximity sensor back on ($now): it was already off (CLOSE) before this run, probably left so by an earlier one"
			else
				say "proximity sensor back as it was ($now)"
			fi
		else
			say "could not put the proximity sensor back to $prox_was"
			restore_failed=1
		fi
	fi
	if [ -n "$restore_failed" ]; then
		say "the headset is not as it was; restore it with:"
		[ "$guardian_was" != unset ] && echo "  $ADB shell \"setprop $guardian '$guardian_was'\""
		[ -n "$prox_was" ] && echo "  $ADB shell am broadcast -a $prox_broadcast.$(prox_action "$prox_was")"
		[ -n "$flag_left" ] && echo "  $ADB shell run-as $PACKAGE rm -f $flag"
		status=1
	fi
	exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

[ "$("$ADB" get-state 2> /dev/null | tr -d '\r')" = device ] || fail "no headset on adb"
mkdir -p "$DEVICE_LOGS" || fail "cannot make $DEVICE_LOGS"
rm -f "$SOAK_STREAM_FILE"

# Before the sensor, which wakes the headset and with it the guardian's dialog.
now=$(dev getprop "$guardian") || fail "cannot read $guardian"
if [ "$now" = 1 ]; then
	say "the guardian was already paused, probably left so by an earlier run; it goes back on after this one"
	now=""
fi
guardian_was=$now
dev setprop "$guardian" 1
[ "$(dev getprop "$guardian")" = 1 ] || fail "could not pause the guardian"
say "guardian paused: nobody should wear the headset until this is over"

# Worn, as far as the runtime can tell: an unworn headset sleeps and pauses the app.
prox_was=$(prox_state)
[ -n "$prox_was" ] || fail "cannot read the headset's virtual proximity state"
# Already off: most likely what a failed restore left behind, so not the state to go back to.
if [ "$prox_was" = CLOSE ]; then
	prox_left=1
	prox_was=DISABLED
	say "the proximity sensor was already off (CLOSE), probably left so by an earlier run; it goes back to DISABLED after this one"
fi
dev am broadcast -a "$prox_broadcast.prox_close" > /dev/null
[ "$(prox_state)" = CLOSE ] || fail "the proximity sensor did not switch off"
say "proximity sensor off (it was $prox_was); headset $(dev dumpsys power | sed -n 's/^ *mWakefulness=//p')"

dev am force-stop "$PACKAGE"
start=$(dev date +%s)
[ -n "$start" ] || fail "cannot read the headset's clock"
printf '%s\n' "$flag_json" | "$ADB" shell "run-as $PACKAGE sh -c 'mkdir -p files && cat > $flag'"
flag_pushed=1
[ "$(app cat "$flag")" = "$flag_json" ] || fail "the flag file did not reach the app's files"
dev am start -n "$PACKAGE/$activity" > /dev/null || fail "cannot launch $PACKAGE"
launched=$(date +%s)
say "launched with $flag_json: $timeout s allowed"

# The stream this launch writes: the newest stream_<launch time>[_n].jsonl since the start.
newest_stream() {
	app ls "$logs" 2> /dev/null | sed -n 's/^\(stream_\([0-9][0-9]*\)\(_[0-9][0-9]*\)\{0,1\}\.jsonl\)$/\2 \1/p' |
		awk -v s="$start" '$1 >= s { print $2 }' | sort -t_ -k2n | tail -1
}
# Whether the stream has a line matching $1 (a grep pattern without quotes: adb's shell parses it
# again).
# Only a positive count is a match: a failed adb call answers nothing, which says nothing.
has() { [[ "$(app grep -c "$1" "$logs/$stream")" =~ ^[1-9][0-9]*$ ]]; }
stream=""
seen_running=""
soak_seen=""
last_lines=-1
last_change=$launched
last_line=""
warned=""
while :; do
	now=$(date +%s)
	[ $((now - launched)) -le "$timeout" ] ||
		fail "no end line after $timeout s (stream ${stream:-none}, last: ${last_line:-nothing})"
	running=$(dev pidof "$PACKAGE")
	[ -n "$running" ] && seen_running=1
	[ -n "$stream" ] || stream=$(newest_stream)
	if [ -n "$stream" ]; then
		app ls "$flag" > /dev/null 2>&1 && fail "the app started without reading the flag file"
		flag_pushed=""
		lines=$(app wc -l "$logs/$stream" | awk '{ print $1 }')
		lines=${lines:-0}
		# The soak line comes before the first frame row: rows without it mean the app refused the
		# flag (its reason is in make quest-log).
		# Only an answered count of 0 says so: a failed adb call answers nothing.
		if [ -z "$soak_seen" ] && has "'.f.:[0-9]'"; then
			case "$(app grep -c 'kind.:.soak' "$logs/$stream")" in
			0) fail "the launch streams frames but started no soak: did it refuse the flag? (make quest-log)" ;;
			[1-9]*) soak_seen=1 ;;
			esac
		fi
		if [ "$lines" != "$last_lines" ]; then
			last_lines=$lines
			last_change=$now
			warned=""
		elif [ -z "$warned" ] && [ $((now - last_change)) -ge "$stall" ]; then
			say "no new line for $((now - last_change)) s: paused? focus: $(dev dumpsys vrfocus | sed -n '/= Window Focus =/{n;p;}' | sed 's/^ *//'); headset $(dev dumpsys power | sed -n 's/^ *mWakefulness=//p')"
			warned=1
		fi
		line="$stream: $last_lines lines"
		[ "$line" = "$last_line" ] || say "$((now - launched)) s: $line"
		last_line=$line
		has 'kind.:.end' && break
	fi
	if [ -z "$running" ] && { [ -n "$seen_running" ] || [ $((now - launched)) -ge 30 ]; }; then
		fail "the app is not running and its stream has no end line (${last_line:-no stream})"
	fi
	sleep "$poll"
done

# The end line comes just before the app quits; give it a moment, then stop it if it lingers.
for _ in 1 2 3 4 5 6 7 8 9 10; do
	[ -z "$(dev pidof "$PACKAGE")" ] && break
	sleep 2
done
if [ -n "$(dev pidof "$PACKAGE")" ]; then
	say "the app was still running 20 s after the end line; stopping it"
	dev am force-stop "$PACKAGE"
fi
finished=1

size=$(app wc -c "$logs/$stream" | awk '{ print $1 }')
[ -n "$size" ] || fail "cannot read the size of $stream"
dest="$DEVICE_LOGS/$stream"
[ -e "$dest" ] && fail "$dest is already there; not overwriting it"
[ -e "$dest.part" ] && fail "$dest.part is already there (an earlier copy?); not overwriting it"
"$ADB" exec-out run-as "$PACKAGE" cat "$logs/$stream" > "$dest.part" || fail "cannot copy $stream"
got=$(wc -c < "$dest.part" | tr -d ' ')
[ "$got" = "$size" ] || fail "copied $got of $size bytes of $stream (left in $dest.part)"
grep -q '"kind":"end"' "$dest.part" || fail "the copy of $stream has no end line (left in $dest.part)"
mv "$dest.part" "$dest" || fail "cannot move $dest.part"

# The runtime's VrApi lines since the launch (by the headset's clock), beside the stream.
vrapi="${dest%.jsonl}.vrapi.log"
if [ -e "$vrapi" ]; then
	say "$vrapi is already there; not overwriting it (no VrApi capture)"
elif "$ADB" logcat -d -v epoch -s VrApi -T "$start.000" > "$vrapi.part" 2> /dev/null &&
	lines=$(grep -c 'VrApi.*FPS=' "$vrapi.part") && [ "$lines" -gt 0 ]; then
	mv "$vrapi.part" "$vrapi"
	say "VrApi: $lines lines in $vrapi"
else
	rm -f "$vrapi.part"
	say "VrApi: no lines captured (the log buffer may have rolled over); the soak stands"
fi
echo "$dest" > "$SOAK_STREAM_FILE"
say "soak over: stream $dest"
