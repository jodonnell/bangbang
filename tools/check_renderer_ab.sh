#!/usr/bin/env bash
# Self-test for tools/renderer_ab.sh (make check-renderer-ab, part of make validate), with a stub
# adb, a stub soak and a stub report: no headset, Godot or cargo. Checks that the runs alternate
# A, B, A, B, each installing its own APK before its soak, with the stress schedule and fixed
# foveation; that the comparison gets every finished soak by its side's label; that a stream on
# the wrong renderer or a failed soak is left out, the rest still compared, and the tool fails; that
# side A's APK is installed again at the end; that bad arguments and missing APKs stop it before any
# adb call; that INT, TERM or the loss of its parent stops it at once, the running soak cleaning up,
# with no more installs, no comparison and the installed build named; and that make renderer-ab takes
# SOAK_SECONDS from the environment as from its own command line.
set -uo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
root=$(mktemp -d "${TMPDIR:-/tmp}/renderer-ab-check-XXXXXX") || {
	echo "check-renderer-ab: could not create a temporary directory"
	exit 1
}
trap 'rm -rf "${root:?}"' EXIT
fail() {
	echo "check-renderer-ab: $1"
	exit 1
}
unset RUNS SOAK_SECONDS SOAK_SCHEDULE FOVEATION FOVEATION_DYNAMIC MSAA RES LABEL_A LABEL_B RENDERER_A RENDERER_B
export FAKE="$root/fake" AB_POLL=0.05

# adb logs its calls and remembers the APK installed last.
cat > "$root/adb" << 'EOF'
#!/usr/bin/env bash
if [ "$*" = "shell dumpsys vrpowermanager" ]; then
	echo "Virtual proximity state: $(cat "$FAKE/prox" 2> /dev/null || echo DISABLED)"
	exit
fi
echo "adb $*" >> "$FAKE/calls"
[ "$1" = install ] && echo "$3" > "$FAKE/installed"
exit 0
EOF
# The soak writes a stream whose renderer follows the installed APK's name (WRONG names an APK
# whose streams claim OpenGL; FAIL_RUN fails that soak), and logs its settings.
cat > "$root/soak" << 'EOF'
#!/usr/bin/env bash
n=$(($(cat "$FAKE/n" 2> /dev/null || echo 0) + 1))
echo "$n" > "$FAKE/n"
apk=$(cat "$FAKE/installed")
echo "soak $n $apk $SOAK_SCHEDULE $SOAK_SECONDS fov=$FOVEATION" >> "$FAKE/calls"
[ "${FAIL_RUN:-}" = "$n" ] && exit 1
# HANG_RUN plays on until it is told to stop, and then puts the sensor back (STUCK: can't), as
# quest_soak.sh does: on TERM or INT, with its own exit status.
if [ "${HANG_RUN:-}" = "$n" ]; then
	echo CLOSE > "$FAKE/prox"
	trap '[ -n "${STUCK:-}" ] || echo DISABLED > "$FAKE/prox"; echo "soak $n cleaned up" >> "$FAKE/calls"; exit 130' INT TERM
	touch "$FAKE/hanging"
	for _ in $(seq 200); do sleep 0.1; done
	echo "soak $n ran out" >> "$FAKE/calls"
	exit 0
fi
case "$apk" in
*"${WRONG:-none}"*) r="gl_compatibility (opengl3)" ;;
*mobile*) r="mobile (vulkan)" ;;
*) r="gl_compatibility (opengl3)" ;;
esac
s="$DEVICE_LOGS/stream_$n.jsonl"
echo "{\"kind\":\"setup\",\"renderer\":\"$r\"}" > "$s"
echo "$s" > "$SOAK_STREAM_FILE"
EOF
cat > "$root/drops" << 'EOF'
#!/usr/bin/env bash
if [ "$1" = --comparable ]; then
	echo "$2" > "$FAKE/min"
	case "$3" in *"stream_${BAD_STREAM:-none}.jsonl") echo "drops: $3: no end line"; exit 1 ;; esac
	exit 0
fi
echo "drops $*" >> "$FAKE/calls"
EOF
chmod +x "$root/adb" "$root/soak" "$root/drops"

echo apk > "$root/a.apk"
echo apk > "$root/mobile.apk"

# Runs the tool with the stubs and the extra environment in "$@"; sets status and out.
run_ab() {
	rm -rf "$FAKE" && mkdir -p "$FAKE/logs"
	out=$(cd "$here" && env ADB="$root/adb" PACKAGE=com.example DEVICE_LOGS="$FAKE/logs" \
		APK_A="$root/a.apk" APK_B="$root/mobile.apk" SOAK_TOOL="$root/soak" DROPS_TOOL="$root/drops" \
		RENDERER_AB_RUNS_FILE="$FAKE/runs" "$@" bash tools/renderer_ab.sh 2>&1)
	status=$?
}

# 1. Two runs a side, interleaved, each soak on its own APK; the comparison gets all four.
run_ab RUNS=2 SOAK_SECONDS=30
[ "$status" = 0 ] || fail "ok: exited $status: $out"
expected="adb install -r $root/a.apk
soak 1 $root/a.apk stress 30 fov=2
adb install -r $root/mobile.apk
soak 2 $root/mobile.apk stress 30 fov=2
adb install -r $root/a.apk
soak 3 $root/a.apk stress 30 fov=2
adb install -r $root/mobile.apk
soak 4 $root/mobile.apk stress 30 fov=2
adb install -r $root/a.apk
drops --compare --min-frames=450 compatibility=$FAKE/logs/stream_1.jsonl mobile=$FAKE/logs/stream_2.jsonl compatibility=$FAKE/logs/stream_3.jsonl mobile=$FAKE/logs/stream_4.jsonl"
[ "$(cat "$FAKE/calls")" = "$expected" ] || fail "ok: the calls were:
$(cat "$FAKE/calls")"
[ "$(cat "$FAKE/min")" = --min-frames=450 ] || fail "ok: the streams were checked with $(cat "$FAKE/min")"
grep -q "installed now: compatibility" <<< "$out" || fail "ok: does not say which build is installed: $out"
[ "$(wc -l < "$FAKE/runs" | tr -d ' ')" = 4 ] || fail "ok: the runs file: $(cat "$FAKE/runs")"

# 2. Another schedule and foveation reach the soak.
run_ab RUNS=1 SOAK_SCHEDULE=bot FOVEATION=3
[ "$status" = 0 ] || fail "settings: exited $status: $out"
grep -q "soak 1 $root/a.apk bot 120 fov=3" "$FAKE/calls" || fail "settings: $(cat "$FAKE/calls")"

# 3. A Mobile APK whose stream says OpenGL is left out; the rest compared; the tool fails.
run_ab RUNS=2 WRONG=mobile
[ "$status" = 1 ] || fail "wrong renderer: exited $status: $out"
grep -q "not mobile: left out" <<< "$out" || fail "wrong renderer: not reported: $out"
grep -qx "drops --compare --min-frames=1800 compatibility=$FAKE/logs/stream_1.jsonl compatibility=$FAKE/logs/stream_3.jsonl" "$FAKE/calls" ||
	fail "wrong renderer: $(cat "$FAKE/calls")"
grep -q "2 of 4 soaks failed" <<< "$out" || fail "wrong renderer: no count: $out"

# 3b. So is a stream drops does not accept (unfinished, too few frames, no foveation).
run_ab RUNS=1 BAD_STREAM=2
[ "$status" = 1 ] || fail "bad stream: exited $status: $out"
grep -q "stream_2.jsonl: no end line" <<< "$out" || fail "bad stream: no reason: $out"
grep -qx "drops --compare --min-frames=1800 compatibility=$FAKE/logs/stream_1.jsonl" "$FAKE/calls" ||
	fail "bad stream: $(cat "$FAKE/calls")"

# 4. A failed soak: the runs go on, the rest compared, the tool fails, side A put back.
run_ab RUNS=2 FAIL_RUN=2
[ "$status" = 1 ] || fail "failed soak: exited $status: $out"
grep -c "^soak" "$FAKE/calls" | grep -qx 4 || fail "failed soak: the runs stopped: $(cat "$FAKE/calls")"
grep -qx "drops --compare --min-frames=1800 compatibility=$FAKE/logs/stream_1.jsonl compatibility=$FAKE/logs/stream_3.jsonl mobile=$FAKE/logs/stream_4.jsonl" "$FAKE/calls" ||
	fail "failed soak: $(cat "$FAKE/calls")"
[ "$(tail -2 "$FAKE/calls" | head -1)" = "adb install -r $root/a.apk" ] || fail "failed soak: side A not put back"

# 5. Every soak failing: nothing to compare.
run_ab RUNS=1 WRONG=mobile RENDERER_A=forward_plus
[ "$status" = 1 ] || fail "none: exited $status"
grep -q "no soak finished that can be compared" <<< "$out" || fail "none: $out"
grep -q "^drops" "$FAKE/calls" && fail "none: compared nothing"

# 6. Bad arguments and missing APKs stop it before any adb call.
for bad in RUNS=0 RUNS=21 RUNS=x SOAK_SECONDS=0 SOAK_SECONDS=9 SOAK_SECONDS=1.5 LABEL_A=mobile 'LABEL_B=a b' APK_A="$root/none.apk" APK_B=""; do
	if [ "$bad" = APK_B= ]; then
		run_ab APK_B="$root/empty.apk"
	else
		run_ab "$bad"
	fi
	[ "$status" = 1 ] || fail "$bad: exited $status: $out"
	[ -e "$FAKE/calls" ] && fail "$bad: adb ran: $(cat "$FAKE/calls")"
done

# 7. Stopped during run 2 of 3 (the Mobile soak): as Ctrl-C does, INT to the whole process group,
# make's lock wrapper included; as kill does, TERM to the tool alone; and by its parent's death.
cat > "$root/parent.sh" << 'EOF'
#!/usr/bin/env bash
bash "$@"
EOF
interrupt() {
	local how=$1 stuck=$2
	rm -rf "$FAKE" && mkdir -p "$FAKE/logs"
	out=$(cd "$here" && env HANG_RUN=2 STUCK="$stuck" ADB="$root/adb" PACKAGE=com.example DEVICE_LOGS="$FAKE/logs" \
		APK_A="$root/a.apk" APK_B="$root/mobile.apk" SOAK_TOOL="$root/soak" DROPS_TOOL="$root/drops" \
		RENDERER_AB_RUNS_FILE="$FAKE/runs" python3 - "$how" "$root/parent.sh" << 'EOF' 2>&1
import os, signal, subprocess, sys, time
how, parent = sys.argv[1:]
tool = "tools/renderer_ab.sh"
log = open(os.environ["FAKE"] + "/out", "w")
p = subprocess.Popen(["bash", tool] if how == "TERM" else ["bash", parent, tool],
    start_new_session=True, stdout=log, stderr=log)
def wait_for(done, what):
    for _ in range(200):
        if done(): return
        time.sleep(0.05)
    os.killpg(p.pid, signal.SIGKILL)
    sys.exit("timed out: " + what)
wait_for(lambda: os.path.exists(os.environ["FAKE"] + "/hanging"), "the soak never started")
if how == "INT": os.killpg(p.pid, signal.SIGINT)
elif how == "TERM": p.terminate()
else: p.kill()
wait_for(lambda: p.poll() is not None, "still running after " + how)
wait_for(lambda: "stopped: no comparison" in open(log.name).read(), "no last word after " + how)
print("rc", p.returncode)
EOF
	) || fail "stopped by $how: $out: $(cat "$FAKE/out")"
	local said
	said=$(cat "$FAKE/out")
	[ "$how" != INT ] || [ "$out" = "rc 130" ] || fail "stopped by INT: $out"
	[ "$how" != TERM ] || [ "$out" = "rc 143" ] || fail "stopped by TERM: $out"
	[ "$(tail -1 "$FAKE/calls")" = "soak 2 cleaned up" ] ||
		fail "stopped by $how: the soak did not clean up, or something ran after it: $(cat "$FAKE/calls")"
	[ "$(grep -c install "$FAKE/calls")" = 2 ] || fail "stopped by $how: went on installing: $(cat "$FAKE/calls")"
	grep -q "installed now: mobile ($root/mobile.apk)" <<< "$said" || fail "stopped by $how: does not name the build: $said"
	if [ -n "$stuck" ]; then
		grep -q "the proximity sensor is still off" <<< "$said" || fail "stopped by $how: no word on the sensor: $said"
	else
		[ "$(cat "$FAKE/prox")" = DISABLED ] || fail "stopped by $how: the sensor is $(cat "$FAKE/prox")"
		grep -q "still off" <<< "$said" && fail "stopped by $how: a false warning: $said"
	fi
	return 0
}
interrupt INT ""
interrupt TERM ""
interrupt orphan ""
interrupt INT 1

# 8. The Makefile's soak length: 120 s unless given, on the command line or in the environment.
asked() { (cd "$here" && env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL "$@" 2> /dev/null | sed -n 's/.*SOAK_SECONDS="\([0-9]*\)" SOAK_SCHEDULE="stress".*/\1/p'); }
[ "$(asked make -n renderer-ab)" = 120 ] || fail "make renderer-ab asks for '$(asked make -n renderer-ab)' s, not 120"
[ "$(asked make -n renderer-ab SOAK_SECONDS=60)" = 60 ] || fail "make renderer-ab SOAK_SECONDS=60 does not ask for 60 s"
[ "$(asked SOAK_SECONDS=60 make -n renderer-ab)" = 60 ] || fail "SOAK_SECONDS=60 make renderer-ab does not ask for 60 s"

echo "check-renderer-ab: passed"
