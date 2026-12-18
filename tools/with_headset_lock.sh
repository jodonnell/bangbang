#!/usr/bin/env bash
# tools/with_headset_lock.sh CMD... (or --lock-path, which prints the lock directory): runs CMD
# while holding the headset lock, so this repo and pfp (Neon Rally, which shares the Quest on this
# Mac) never talk to the headset over adb at once. The
# lock is pfp's own: the directory headset.lock in pfp's git common dir, which pfp's
# tools/with_headset_lock.sh takes too. HEADSET_LOCK_DIR overrides it (the self-test,
# tools/check_headset_lock.sh, uses a temporary one). It holds one file each for the pid, the
# worktree and the command, as pfp's does, so each repo's refusal names the other's holder.
# A lock another run holds is never taken over, and a stale one (its pid gone) is never removed:
# the wrapper refuses, names the holder and, if that process is gone, prints the command that
# removes it. It releases only its own lock, on every exit, and exits with CMD's status.
set -uo pipefail

. "$(dirname "$0")/lock_lib.sh"
[ $# -gt 0 ] || {
	echo "headset: usage: tools/with_headset_lock.sh CMD..."
	exit 2
}
lock=${HEADSET_LOCK_DIR:-$HOME/programming/pfp/main/.git/headset.lock}
# --lock-path prints the lock directory and takes nothing (the self-test checks it against pfp's).
if [ "$1" = --lock-path ] && [ $# -eq 1 ]; then
	printf '%s\n' "$lock"
	exit 0
fi
[ -d "$(dirname "$lock")" ] || {
	echo "headset: no folder $(dirname "$lock") for the shared headset lock (pfp's git dir); set HEADSET_LOCK_DIR"
	exit 1
}
caller=$(git -C "$(dirname "$0")" rev-parse --show-toplevel) || {
	echo "headset: run it from a checkout of the repo"
	exit 1
}
mine=""
trap '[ -n "$mine" ] && release_lock "$lock" pid worktree command' EXIT
take_lock headset "headset command" "$lock" pid=$$ worktree="$caller" command="$*" || exit 1
mine=1
"$@"
