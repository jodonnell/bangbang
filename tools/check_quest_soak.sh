#!/usr/bin/env bash
# Self-test for tools/quest_soak.sh (make check-quest-soak, part of make validate), trimmed from
# pfp's: a stub adb and a fake headset in a temporary folder (the app's files, the virtual
# proximity state, a process flag). Each MODE plays one launch: ok (the soak ends), early (the app
# quits without the end line), hang (it never ends), noflag (it ignores the flag file), nosoak (it
# streams frames but refused the flag), short (a copy comes up short). Checks that the flag carries
# the seconds and schedule, that the soak copies only its own launch's stream, exactly, and
# overwrites nothing, that bad arguments stop it before any adb call, that it never touches the
# guardian, and that every exit puts the proximity sensor back, removes an unread flag file and
# stops an unfinished app. Never touches a real headset.
set -uo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
root=$(mktemp -d "${TMPDIR:-/tmp}/quest-soak-check-XXXXXX") || {
	echo "check-quest-soak: could not create a temporary directory"
	exit 1
}
trap 'rm -rf "${root:?}"' EXIT
fail() {
	echo "check-quest-soak: $1"
	exit 1
}
limit=()
command -v timeout > /dev/null && limit=(timeout 60)
unset SOAK_SECONDS SOAK_SCHEDULE SOAK_TIMEOUT

# The stub: one line per call in $FAKE/calls; the app's files under $FAKE/app/files. The app
# writes its launch's stream on the second pidof poll after the launch, as a real launch takes a
# while, so a soak that took the newest stream without the launch-time filter would find the
# finished stale launch 900 first. FAIL_RESTORE makes the proximity sensor's restore fail;
# STUCK_PROX makes it succeed without changing the state, which only the read-back catches.
stub="$root/adb"
cat > "$stub" << 'EOF'
#!/usr/bin/env bash
echo "$*" >> "$FAKE/calls"
[ "$1" = get-state ] && { echo device; exit 0; }
how=$1
[ "$how" = shell ] || [ "$how" = exec-out ] || exit 1
shift
files="$FAKE/app/files"
# The launch's stream, as MODE has the app write it; ok, short and early then quit.
write_launch() {
	stream="$files/device_logs/stream_1005.jsonl"
	echo '{"kind":"setup","format":1,"stages":["gt","pr","dr","rc","rg"]}' > "$stream"
	[ "$MODE" = nosoak ] || echo '{"kind":"soak","schedule":"demo","seconds":2}' >> "$stream"
	printf '{"f":1,"rd":0,"tk":8333,"fo":1}\n{"f":2,"rd":8333,"pd":8333,"st":1,"tk":8333,"fo":1,"gt":3,"pr":4,"dr":5,"rc":6,"rg":0}\n' >> "$stream"
	case "$MODE" in
	ok | short)
		echo '{"kind":"end","frames":2,"late":0}' >> "$stream"
		rm "$FAKE/running"
		;;
	early) rm "$FAKE/running" ;;
	esac
}
case "$*" in
"run-as $PKG sh -c 'cat > files/soak.json'") cat > "$files/soak.json"; exit ;;
"dumpsys vrpowermanager") echo "Virtual proximity state: $(cat "$FAKE/prox")"; echo "State: x"; exit ;;
"dumpsys power") echo "  mWakefulness=Awake"; exit ;;
"dumpsys vrfocus") printf ' = Window Focus =\n  Process: %s\n' "$PKG"; exit ;;
"am broadcast -a com.oculus.vrpowermanager.prox_close") echo CLOSE > "$FAKE/prox"; exit ;;
"am broadcast -a com.oculus.vrpowermanager.prox_open")
	[ -n "${STUCK_PROX:-}" ] || echo OPEN > "$FAKE/prox"
	exit ;;
"am broadcast -a com.oculus.vrpowermanager.automation_disable")
	[ -n "${FAIL_RESTORE:-}" ] && exit 1
	[ -n "${STUCK_PROX:-}" ] || echo DISABLED > "$FAKE/prox"
	exit ;;
"am force-stop $PKG") rm -f "$FAKE/running"; exit ;;
"date +%s") echo 1000; exit ;;
"pidof $PKG")
	[ -e "$FAKE/running" ] || exit 1
	echo 4242
	polls=$(($(cat "$FAKE/polls") + 1))
	echo "$polls" > "$FAKE/polls"
	[ "$polls" = 2 ] && write_launch
	exit 0 ;;
"am start -n $PKG/com.godot.game.GodotAppLauncher")
	cp "$files/soak.json" "$FAKE/flag_seen"
	[ "$MODE" = noflag ] || rm "$files/soak.json"
	echo 0 > "$FAKE/polls"
	touch "$FAKE/running"
	exit 0 ;;
esac
if [ "$1" = run-as ] && [ "$2" = "$PKG" ]; then
	shift 2
	cd "$FAKE/app" || exit 1
	# adb joins the arguments and the headset's shell parses them again.
	if [ "$how" = exec-out ] && [ "$MODE" = short ]; then
		eval "$*" | head -c 5
		exit
	fi
	eval "exec $*"
fi
echo "stub adb: unknown call: $*" >&2
exit 1
EOF
chmod +x "$stub"
export PKG=com.example.soak

# A fresh fake headset with proximity state $1 and the stale stream of an earlier launch beside a
# file the soak must leave alone; runs the soak in MODE $2 and records its output and status.
runs=0
run_soak() {
	runs=$((runs + 1))
	export FAKE="$root/fake-$2-$runs"
	mkdir -p "$FAKE/app/files/device_logs" "$FAKE/logs"
	echo "$1" > "$FAKE/prox"
	printf '{"kind":"soak"}\n{"kind":"end"}\n' > "$FAKE/app/files/device_logs/stream_900.jsonl"
	echo mine > "$FAKE/logs/user_file.txt"
	out=$(MODE=$2 FAIL_RESTORE=${FAIL_RESTORE:-} STUCK_PROX=${STUCK_PROX:-} SOAK_SECONDS=${SOAK_SECONDS:-} SOAK_SCHEDULE=${SOAK_SCHEDULE:-} \
		ADB="$stub" PACKAGE="$PKG" DEVICE_LOGS="$FAKE/logs" SOAK_STREAM_FILE="$FAKE/stream.txt" \
		SOAK_POLL=0.2 SOAK_STALL=1 SOAK_TIMEOUT=${SOAK_TIMEOUT:-20} ${limit[@]+"${limit[@]}"} bash "$here/tools/quest_soak.sh" 2>&1)
	status=$?
}
# Common to every exit: the proximity state back to $1, no flag file, the user's file unchanged,
# the guardian never touched.
check_restored() {
	[ "$(cat "$FAKE/prox")" = "$1" ] || fail "$2: proximity left at $(cat "$FAKE/prox"), not $1: $out"
	[ -e "$FAKE/app/files/soak.json" ] && fail "$2: the flag file was left on the headset: $out"
	[ "$(cat "$FAKE/logs/user_file.txt")" = mine ] || fail "$2: changed a file in DEVICE_LOGS it did not make"
	grep -qi -e setprop -e guardian "$FAKE/calls" && fail "$2: touched the guardian: $(grep -i -e setprop -e guardian "$FAKE/calls")"
	return 0
}
force_stops() { grep -c "^shell am force-stop $PKG$" "$FAKE/calls"; }

# 1. A soak that ends: the flag carries the seconds (60 by default), only launch 1005's stream is
# copied, exactly, its path is handed on, and the sensor goes back to its old state.
run_soak DISABLED ok
[ "$status" -eq 0 ] || fail "ok: exited $status: $out"
check_restored DISABLED ok
[ "$(cat "$FAKE/flag_seen")" = '{"seconds": 60}' ] || fail "ok: the flag file held $(cat "$FAKE/flag_seen")"
cmp -s "$FAKE/app/files/device_logs/stream_1005.jsonl" "$FAKE/logs/stream_1005.jsonl" || fail "ok: the stream was not copied exactly: $out"
ls "$FAKE/logs" | grep -q -e _900 -e '\.part$' && fail "ok: copied another launch's stream, or left a part: $(ls "$FAKE/logs")"
[ "$(cat "$FAKE/stream.txt")" = "$FAKE/logs/stream_1005.jsonl" ] || fail "ok: the stream file names $(cat "$FAKE/stream.txt")"
[ "$(force_stops)" = 1 ] || fail "ok: stopped the app $(force_stops) times, not once before the launch"
grep -q "prox_close" "$FAKE/calls" || fail "ok: the proximity sensor was never switched off"

# 2. SOAK_SECONDS and SOAK_SCHEDULE reach the flag.
SOAK_SECONDS=2 SOAK_SCHEDULE=demo run_soak DISABLED ok
[ "$status" -eq 0 ] || fail "seconds: exited $status: $out"
[ "$(cat "$FAKE/flag_seen")" = '{"seconds": 2, "schedule": "demo"}' ] || fail "seconds: the flag file held $(cat "$FAKE/flag_seen")"

# 3. A file of the same name already in DEVICE_LOGS is not overwritten.
run_soak DISABLED ok
first=$FAKE
echo theirs > "$FAKE/logs/stream_1005.jsonl"
rm "$FAKE/stream.txt"
out=$(MODE=ok ADB="$stub" PACKAGE="$PKG" DEVICE_LOGS="$FAKE/logs" SOAK_STREAM_FILE="$FAKE/stream.txt" SOAK_POLL=0.2 \
	${limit[@]+"${limit[@]}"} bash "$here/tools/quest_soak.sh" 2>&1)
status=$?
[ "$status" -ne 0 ] || fail "existing file: exited 0: $out"
[ "$(cat "$first/logs/stream_1005.jsonl")" = theirs ] || fail "existing file: overwrote it: $out"
[ -e "$first/stream.txt" ] && fail "existing file: handed on a stream"
check_restored DISABLED "existing file"

# 4. The app quits without the end line: a failure, the sensor back (to OPEN here), nothing copied.
run_soak OPEN early
[ "$status" -ne 0 ] || fail "early: exited 0: $out"
echo "$out" | grep -q "no end line" || fail "early: does not say why: $out"
check_restored OPEN early
[ -e "$FAKE/stream.txt" ] && fail "early: handed on a stream"
[ "$(ls "$FAKE/logs")" = user_file.txt ] || fail "early: copied files: $(ls "$FAKE/logs")"

# 5. A soak that never ends (what a Guardian dialog does): the timeout fails it, stops the app and
# puts the sensor back, from either state it was in.
for was in DISABLED OPEN; do
	SOAK_TIMEOUT=2 run_soak "$was" hang
	[ "$status" -ne 0 ] || fail "hang from $was: exited 0: $out"
	echo "$out" | grep -q "no end line after 2 s" || fail "hang from $was: does not name the timeout: $out"
	echo "$out" | grep -q "no new line" || fail "hang from $was: no stall warning: $out"
	[ "$(force_stops)" = 2 ] || fail "hang from $was: did not stop the unfinished app: $out"
	[ -e "$FAKE/running" ] && fail "hang from $was: the app is still running"
	check_restored "$was" "hang from $was"
done

# 6. The app ignores the flag file: a failure, and the flag file is removed.
run_soak DISABLED noflag
[ "$status" -ne 0 ] || fail "noflag: exited 0: $out"
echo "$out" | grep -q "without reading the flag" || fail "noflag: does not say why: $out"
check_restored DISABLED noflag

# 7. The app read the flag but streams frames without a soak line (it refused the flag).
run_soak DISABLED nosoak
[ "$status" -ne 0 ] || fail "nosoak: exited 0: $out"
echo "$out" | grep -q "started no soak" || fail "nosoak: does not say why: $out"
[ "$(force_stops)" = 2 ] || fail "nosoak: did not stop the app: $out"
check_restored DISABLED nosoak

# 8. A copy that comes up short fails and leaves its part, handing on nothing.
run_soak DISABLED short
[ "$status" -ne 0 ] || fail "short: exited 0: $out"
echo "$out" | grep -q "copied 5 of" || fail "short: does not say the copy was short: $out"
[ -e "$FAKE/logs/stream_1005.jsonl" ] && fail "short: kept a short copy as the stream"
[ -e "$FAKE/stream.txt" ] && fail "short: handed on a stream"
check_restored DISABLED short

# 9. A restore that fails fails the run and prints the command that restores the sensor.
FAIL_RESTORE=1 run_soak DISABLED ok
[ "$status" -ne 0 ] || fail "failed restore: exited 0: $out"
echo "$out" | grep -qF "am broadcast -a com.oculus.vrpowermanager.automation_disable" ||
	fail "failed restore: does not print the restore command: $out"

# 10. A restore that adb accepts but that does not take (read back as CLOSE) fails the same way.
STUCK_PROX=1 run_soak DISABLED ok
[ "$status" -ne 0 ] || fail "restore not read back: exited 0: $out"
[ "$(cat "$FAKE/prox")" = CLOSE ] || fail "restore not read back: the stub changed the state"
echo "$out" | grep -qF "am broadcast -a com.oculus.vrpowermanager.automation_disable" ||
	fail "restore not read back: does not print the restore command: $out"

# 11. Bad arguments stop it before any adb call.
for bad in SOAK_SECONDS=0 SOAK_SECONDS=x SOAK_SECONDS=86401 SOAK_SECONDS=1.5 SOAK_SCHEDULE=Bad! 'SOAK_SCHEDULE=a b'; do
	export FAKE="$root/bad-$((runs += 1))"
	mkdir -p "$FAKE"
	out=$(env "$bad" MODE=ok ADB="$stub" PACKAGE="$PKG" DEVICE_LOGS="$FAKE/logs" SOAK_STREAM_FILE="$FAKE/stream.txt" \
		${limit[@]+"${limit[@]}"} bash "$here/tools/quest_soak.sh" 2>&1)
	status=$?
	[ "$status" -ne 0 ] || fail "$bad: exited 0: $out"
	[ -e "$FAKE/calls" ] && fail "$bad: called adb: $(cat "$FAKE/calls")"
	echo "$out" | grep -q "${bad%%=*} must be" || fail "$bad: does not say what is wrong: $out"
done

echo "check-quest-soak: passed"
