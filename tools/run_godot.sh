#!/bin/sh
# Runs Godot headless and fails on errors it reports, including the exit-time leak reports
# that Godot prints after the log file is closed.
#
# Usage: tools/run_godot.sh NAME [godot args...], from the project root.
# Writes build/logs/NAME.log (Godot's log) and build/logs/NAME.out (stdout and stderr) under
# the project root, so runs in different worktrees never share a log, and exits nonzero if
# Godot fails, the log has an error, or either file reports leaked instances or resources
# still in use at exit. The committed build/.gdignore keeps Godot from scanning build/.
# GODOT selects the binary.

set -u
name=$1
shift
logs="$(pwd -P)/build/logs"
mkdir -p "$logs" || exit 1
log=$logs/$name.log
out=$logs/$name.out
"${GODOT:-godot}" --headless --path . --log-file "$log" "$@" > "$out" 2>&1
status=$?
cat "$out"
if [ "$status" -ne 0 ]; then
	echo "Godot exited with status $status ($name)"
	exit "$status"
fi
if grep -nE "ERROR:|SCRIPT ERROR:|Parse Error:" "$log"; then
	echo "Godot reported an error ($name, $log)"
	exit 1
fi
if grep -nE "leaked at exit|still in use at exit" "$log" "$out"; then
	echo "Godot reported leaked objects at exit ($name)"
	exit 1
fi
