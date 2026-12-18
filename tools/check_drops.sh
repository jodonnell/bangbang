#!/usr/bin/env bash
# Self-test for the drops report's runner (make check-drops, part of make validate): runs it
# (native/core/src/bin/drops.rs, through tools/drops.sh, which builds it and finds it where cargo
# put it) on the fixture stream tests/fixtures/drops_stream.jsonl, whose counts game_core::drops's
# tests check. Its whole report, with the VrApi summary of the capture beside it
# (tests/fixtures/drops_stream.vrapi.log, found by its name), must equal
# tests/fixtures/drops_stream.expected; --vrapi= names another capture (a missing one fails);
# --compare puts streams side by side (the renderer A/B's table); the gate passes at
# the fixture's 3 late frames and fails below, fails the stalled frame with --max-stalled=0 and fails
# the fixture's 9 timed frames under the default --min-frames; bad arguments exit 2; an unreadable
# file or one without frame rows exits 1.
# Refresh the expected text after a deliberate change to the report with:
#   tools/drops.sh tests/fixtures/drops_stream.jsonl > tests/fixtures/drops_stream.expected
set -uo pipefail

cd "$(dirname "$0")/.." || exit 1
fail() {
	echo "check-drops: $1"
	exit 1
}
drops=tools/drops.sh
fixture=tests/fixtures/drops_stream.jsonl
root=$(mktemp -d "${TMPDIR:-/tmp}/drops-check-XXXXXX") || fail "could not create a temporary directory"
trap 'rm -rf "${root:?}"' EXIT

out=$("$drops" "$fixture") || fail "the fixture's report failed: $out"
diff <(printf '%s\n' "$out") tests/fixtures/drops_stream.expected > "$root/diff" ||
	fail "the fixture's report differs from tests/fixtures/drops_stream.expected:
$(cat "$root/diff")"

# The fixture has 9 timed frames after the grace: 3 late, 1 stalled.
out=$("$drops" "$fixture" --max-late=3 --min-frames=9) || fail "--max-late=3 failed the fixture's 3 late frames: $out"
echo "$out" | grep -qx "gate passed: 3 late frames after the grace, at most 3 allowed (--max-late)" ||
	fail "--max-late=3: no pass line: $out"
out=$("$drops" "$fixture" --max-late=2 --min-frames=9)
[ $? = 1 ] || fail "--max-late=2 did not fail the fixture's 3 late frames: $out"
echo "$out" | grep -qx "gate FAILED: 3 late frames after the grace, at most 2 allowed (--max-late)" ||
	fail "--max-late=2: no failure line: $out"
out=$("$drops" "$fixture" --max-late=3)
[ $? = 1 ] && echo "$out" | grep -qx "gate FAILED: 9 timed frames after the grace, at least 600 needed (--min-frames)" ||
	fail "the default --min-frames did not fail 9 timed frames: $out"
out=$("$drops" "$fixture" --max-stalled=0 --min-frames=1)
[ $? = 1 ] && echo "$out" | grep -qx "gate FAILED: 1 stalled frames after the grace, at most 0 allowed (--max-stalled)" ||
	fail "--max-stalled=0 did not fail the fixture's stalled frame: $out"

# The VrApi capture: found beside the stream, named with --vrapi=, or absent.
cp "$fixture" "$root/alone.jsonl"
out=$("$drops" "$root/alone.jsonl") || fail "a stream without a capture failed: $out"
echo "$out" | grep -q "VrApi" && fail "a stream without a capture printed a VrApi summary: $out"
out=$("$drops" "$root/alone.jsonl" --vrapi=tests/fixtures/drops_stream.vrapi.log) || fail "--vrapi= failed: $out"
echo "$out" | grep -qx "VrApi (the runtime's line a second): 3 lines, 2 stale frames in 1 s" || fail "--vrapi=: no summary: $out"
out=$("$drops" "$fixture" --vrapi="$root/missing.log")
[ $? = 1 ] && echo "$out" | grep -q "cannot read $root/missing.log" || fail "a missing --vrapi= capture did not fail: $out"

# --compare: a row a run and a line a label.
out=$("$drops" --compare --min-frames=9 "compatibility=$fixture" "mobile=$root/alone.jsonl") || fail "--compare failed: $out"
echo "$out" | grep -q "^1    compatibility  gl_compatibility (opengl3)        9     3  1661.59   13% .*    0.70     5.0     690    2.10       2\$" ||
	fail "--compare: no row for the first run: $out"
echo "$out" | grep -q "^2    mobile .*       -       -\$" || fail "--compare: the second run's row: $out"
echo "$out" | grep -q "^  mobile: 1 runs; late/min 1661.59 \[1661.59-1661.59\];" || fail "--compare: no line for a label: $out"
out=$("$drops" --compare "a=$root/missing.jsonl")
[ $? = 1 ] || fail "--compare with a missing stream did not exit 1: $out"
# Unfinished and short streams are left out, the rest compared, with status 1.
grep -v '"kind":"end"' "$fixture" > "$root/cut.jsonl"
out=$("$drops" --compare --min-frames=9 "a=$fixture" "b=$root/cut.jsonl")
[ $? = 1 ] || fail "--compare took a stream without an end line: $out"
echo "$out" | grep -q "left out b = $root/cut.jsonl: no end line" || fail "--compare: no reason for the cut stream: $out"
echo "$out" | grep -q "^  a: 1 runs" && ! echo "$out" | grep -q "^  b:" || fail "--compare: the rest was not compared: $out"
out=$("$drops" --compare "a=$fixture")
[ $? = 1 ] && echo "$out" | grep -q "9 timed frames after the grace, at least 600 needed" ||
	fail "--compare took a stream of 9 timed frames: $out"
"$drops" --comparable --min-frames=9 "$fixture" > /dev/null || fail "--comparable refused the fixture"
out=$("$drops" --comparable --min-frames=9 "$root/cut.jsonl")
[ $? = 1 ] && echo "$out" | grep -q "no end line" || fail "--comparable took a stream without an end line: $out"
for args in "--compare" "--compare --min-frames=9" "--compare --min-frames=x a=$fixture" "--comparable" \
	"--comparable $fixture $fixture" "--compare $fixture" "--compare =$fixture" "--compare a="; do
	# shellcheck disable=SC2086 # The arguments split on purpose.
	out=$("$drops" $args)
	[ $? = 2 ] || fail "'$args' did not exit 2: $out"
done

for args in "" "--max-late=x $fixture" "--max-late=-1 $fixture" "--min-frames= $fixture" \
	"--max-stalled=1.5 $fixture" "$fixture $fixture" "--bogus $fixture" "--vrapi= $fixture" \
	"--vrapi=a --vrapi=b $fixture"; do
	# shellcheck disable=SC2086 # The arguments split on purpose.
	out=$("$drops" $args)
	[ $? = 2 ] || fail "'$args' did not exit 2: $out"
done
out=$("$drops" "$root/missing.jsonl")
[ $? = 1 ] || fail "a missing file did not exit 1: $out"
printf '{"kind":"setup"}\n' > "$root/empty.jsonl"
out=$("$drops" "$root/empty.jsonl")
[ $? = 1 ] && echo "$out" | grep -q "no frame rows" || fail "a stream without rows did not fail: $out"
out=$("$drops" --compare "a=$root/empty.jsonl")
[ $? = 1 ] && echo "$out" | grep -q "left out a" || fail "--compare: a stream without rows did not fail: $out"
echo "check-drops: passed"
