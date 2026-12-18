#!/usr/bin/env bash
# tools/quest_soak.sh: one unattended soak on the headset (make quest-soak, which runs it under the
# headset lock and then `make drops` on the stream it pulled). Trimmed from pfp's tools/quest_soak.sh.
#
# It pretends the headset is worn (the virtual proximity sensor closed, so the runtime keeps the
# app awake), pushes the soak flag file (files/soak.json, the app's user://soak.json:
# {"seconds": N[, "schedule": NAME]}, game_core::soak), launches the app, waits for the end line in
# the stream the launch writes (files/device_logs/stream_<launch time>.jsonl), copies that stream
# into DEVICE_LOGS and writes its path to SOAK_STREAM_FILE. The app reads and deletes the flag at
# start, plays the schedule for N seconds of display time with the frame stream on, writes the end
# line and quits.
#
# It does not pause the guardian. A headset lying in a dark room (or not worn) may show a Guardian
# dialog that takes the app's focus: the app then stops processing frames altogether (on the Quest 3
# the stream shows a few held rows, then nothing), its soak clock stops with them, it writes no end
# line, and this tool times out, stops the app and restores the headset. The dialog can also hold
# the launch before the app reads the flag. Soak in a lit room or with the headset worn.
#
# On every exit, failure, Ctrl-C and TERM included, it puts the proximity sensor back as it found
# it (a restore counts only when adb reads the old state back; otherwise it fails and prints the
# command that restores it), removes the flag file if the app never read it, and stops the app if
# the run did not finish. It overwrites nothing in DEVICE_LOGS.
#
# Environment: ADB, PACKAGE, DEVICE_LOGS, SOAK_STREAM_FILE (required); SOAK_SECONDS (the soak's
# length, 1 to 86400, default 60); SOAK_SCHEDULE (a schedule's name, default the app's own);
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
flag_json="{\"seconds\": $seconds${schedule:+, \"schedule\": \"$schedule\"}}"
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

prox_was=""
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
	if [ -n "$prox_was" ]; then
		if dev am broadcast -a "$prox_broadcast.$(prox_action "$prox_was")" > /dev/null && now=$(prox_state) &&
			[ "$now" = "$prox_was" ]; then
			say "proximity sensor back as it was ($now)"
		else
			say "could not put the proximity sensor back to $prox_was"
			restore_failed=1
		fi
	fi
	if [ -n "$restore_failed" ]; then
		say "the headset is not as it was; restore it with:"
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

# Worn, as far as the runtime can tell: an unworn headset sleeps and pauses the app.
prox_was=$(prox_state)
[ -n "$prox_was" ] || fail "cannot read the headset's virtual proximity state"
dev am broadcast -a "$prox_broadcast.prox_close" > /dev/null
[ "$(prox_state)" = CLOSE ] || fail "the proximity sensor did not switch off"
say "proximity sensor off (it was $prox_was); headset $(dev dumpsys power | sed -n 's/^ *mWakefulness=//p')"

dev am force-stop "$PACKAGE"
start=$(dev date +%s)
[ -n "$start" ] || fail "cannot read the headset's clock"
printf '%s\n' "$flag_json" | "$ADB" shell "run-as $PACKAGE sh -c 'cat > $flag'"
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
has() { [ "$(app grep -c "$1" "$logs/$stream")" != 0 ]; }
stream=""
seen_running=""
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
		has 'kind.:.soak' || ! has "'.f.:[0-9]'" ||
			fail "the launch streams frames but started no soak: did it refuse the flag? (make quest-log)"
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
mv "$dest.part" "$dest" || fail "cannot move $dest.part"
echo "$dest" > "$SOAK_STREAM_FILE"
say "soak over: stream $dest"
