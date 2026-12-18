#!/usr/bin/env bash
# Self-test for tools/with_headset_lock.sh (make check-headset-lock, part of make validate), on a
# temporary lock directory (HEADSET_LOCK_DIR): never touches the real lock or a headset. Checks
# that a run takes the lock in pfp's format (pid, worktree and command files) while its command
# runs, releases it and passes the command's status through; that a lock held by a live process,
# or left by a dead one, is refused and left as it is, without running the command; that a missing
# lock folder is refused; that the default lock is pfp's; that every adb call in the Makefile but
# quest-log's (a read-only stream), and the export and vendors import, run through the wrapper; and
# that project.godot keeps Godot's editor from running adb kill-server.
set -uo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
wrap="$here/tools/with_headset_lock.sh"
root=$(mktemp -d "${TMPDIR:-/tmp}/headset-check-XXXXXX") || {
	echo "check-headset-lock: could not create a temporary directory"
	exit 1
}
trap 'rm -rf "${root:?}"' EXIT
fail() {
	echo "check-headset-lock: $1"
	exit 1
}
export HEADSET_LOCK_DIR="$root/headset.lock"
lock=$HEADSET_LOCK_DIR

# 1. The command runs under this run's lock, which names the run, its worktree and the command.
probe="$root/probe.sh"
cat > "$probe" << 'PROBE'
#!/usr/bin/env bash
{ cat "$HEADSET_LOCK_DIR/pid"; echo "$PPID"; cat "$HEADSET_LOCK_DIR/worktree" "$HEADSET_LOCK_DIR/command"; } > "$1"
exit "$2"
PROBE
chmod +x "$probe"
out=$(bash "$wrap" "$probe" "$root/seen" 0 2>&1) || fail "a free lock: the run failed: $out"
seen=()
while IFS= read -r line; do seen+=("$line"); done < "$root/seen"
[ "${seen[0]:-}" = "${seen[1]:-}" ] || fail "a free lock: the command ran without the run's own lock (lock pid ${seen[0]:-none}, run pid ${seen[1]:-none})"
[ "${seen[2]:-}" = "$(git -C "$here" rev-parse --show-toplevel)" ] || fail "a free lock: the lock names the worktree '${seen[2]:-}'"
[ "${seen[3]:-}" = "$probe $root/seen 0" ] || fail "a free lock: the lock names the command '${seen[3]:-}'"
[ -e "$lock" ] && fail "a free lock: the lock is still there after the run"

# 2. The command's status comes back, and the lock is released after a failure too.
bash "$wrap" "$probe" "$root/seen" 3 > /dev/null 2>&1
status=$?
[ "$status" = 3 ] || fail "a failing command: the wrapper exited $status, not 3"
[ -e "$lock" ] && fail "a failing command: the lock is still there"

# 3. A lock a live process holds (this one, as pfp's wrapper would write it) is refused and kept.
mkdir "$lock" && echo $$ > "$lock/pid" && echo /elsewhere/pfp > "$lock/worktree" && echo "adb install x.apk" > "$lock/command"
out=$(bash "$wrap" touch "$root/ran" 2>&1) && fail "a held lock: the run went ahead: $out"
[ -e "$root/ran" ] && fail "a held lock: the command ran"
grep -qF "pid $$, worktree /elsewhere/pfp, command adb install x.apk" <<< "$out" || fail "a held lock: the refusal does not name the holder: $out"
[ "$(cat "$lock/pid")" = $$ ] || fail "a held lock: the holder's lock changed"

# 4. A stale lock (its pid gone) is reported with the command that removes it, and kept.
sh -c 'exit 0' &
dead=$!
wait "$dead"
echo "$dead" > "$lock/pid"
out=$(bash "$wrap" touch "$root/ran" 2>&1) && fail "a stale lock: the run went ahead: $out"
[ -e "$root/ran" ] && fail "a stale lock: the command ran"
grep -qF "pid $dead is no longer running" <<< "$out" || fail "a stale lock: the refusal does not say the holder is gone: $out"
[ "$(cat "$lock/pid" 2> /dev/null)" = "$dead" ] || fail "a stale lock: the lock was removed or changed"
rm -r "$lock"

# 5. No folder for the lock (no pfp checkout there): refused.
out=$(HEADSET_LOCK_DIR="$root/missing/headset.lock" bash "$wrap" touch "$root/ran" 2>&1) && fail "a missing lock folder: the run went ahead: $out"
[ -e "$root/ran" ] && fail "a missing lock folder: the command ran"

# 6. The default lock is the one pfp's own wrapper takes: headset.lock in pfp's git common dir,
# found the way pfp finds it. PFP_DIR moves pfp's checkout; without one the check is skipped.
pfp=${PFP_DIR:-$HOME/programming/pfp/main}
if git -C "$pfp" rev-parse --git-common-dir > /dev/null 2>&1; then
	pfp_common=$(cd "$pfp" && cd "$(git rev-parse --git-common-dir)" && pwd -P) || fail "cannot resolve pfp's git dir"
	default=$(env -u HEADSET_LOCK_DIR bash "$wrap" --lock-path) || fail "--lock-path failed"
	default_parent=$(cd "$(dirname "$default")" 2> /dev/null && pwd -P) || fail "the default lock's folder $(dirname "$default") is missing"
	[ "$default_parent/$(basename "$default")" = "$pfp_common/headset.lock" ] ||
		fail "the default lock $default is not pfp's $pfp_common/headset.lock"
else
	echo "check-headset-lock: no pfp checkout at $pfp; skipping the check that the default lock is pfp's"
fi

# 7. Every Makefile recipe line that calls adb (as $(ADB) or a bare adb word; comment lines aside)
# runs through the wrapper, but quest-log's; and so do the Godot editor runs that poll adb for
# devices themselves, the export (quest_export.sh) and the vendors import.
unlocked() {
	awk '
		/^[A-Za-z0-9_.-]+:/ { target = $1; sub(/:.*/, "", target) }
		# A recipe line continued with a backslash is one shell command: the lock covers all of it.
		/^\t/ {
			if (!continued) locked = /\$\(HEADSET_LOCK\)/
			adb = /\$\(ADB\)/ || /(^|[^A-Za-z0-9_-])adb([^A-Za-z0-9_-]|$)/
			if (/^\t+@?#/) adb = 0
			if (adb && target != "quest-log" && !locked) print target ": " $0
			if ((/(^|[^A-Za-z0-9_])quest_export\.sh/ || /vendors-import/) && !locked) print target ": " $0
			continued = /\\$/
			next
		}
		{ continued = 0 }
	' "$1"
}
bad=$(unlocked "$here/Makefile")
[ -z "$bad" ] || fail "adb outside the headset lock in the Makefile: $bad"
grep -q '^quest-install:' "$here/Makefile" || fail "the Makefile has no quest-install"
# The check itself: a fixture with one unlocked call of each kind, and locked or exempt ones.
printf '%s\n' \
	'a:' '	$(ADB) install x.apk' \
	'b:' '	~/sdk/platform-tools/adb shell true' \
	'c:' '	echo hi && \' '		adb devices' \
	'd:' '	GODOT=godot tools/quest_export.sh Quest x.apk log' \
	'e:' '	tools/run_godot.sh vendors-import --import' \
	'ok:' '	$(HEADSET_LOCK) sh -c "$(ADB) install x && \' '		$(ADB) shell am start"' \
	'	@# a comment about adb' '	$(HEADSET_LOCK) env tools/quest_export.sh Quest x.apk log' \
	'quest-log:' '	$(ADB) logcat' 'check:' '	@tools/check_quest_export.sh' > "$root/Makefile.bad"
caught=$(unlocked "$root/Makefile.bad" | cut -d: -f1 | tr '\n' ' ')
[ "$caught" = "a b c d e " ] || fail "the Makefile check flagged '$caught' in its fixture, not 'a b c d e '"

# 8. Editor runs here must not end with adb kill-server (project.godot [editor_overrides]).
awk '/^\[/ { section = $0 } section == "[editor_overrides]" && $0 == "export/android/shutdown_adb_on_exit=false" { found = 1 } END { exit !found }' \
	"$here/project.godot" || fail "project.godot's [editor_overrides] lacks export/android/shutdown_adb_on_exit=false"

echo "check-headset-lock: passed"
