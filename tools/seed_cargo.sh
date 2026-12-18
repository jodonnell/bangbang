#!/usr/bin/env bash
# tools/seed_cargo.sh TARGET (run by tools/native_godot.sh before it builds): gives a new worktree the
# main checkout's Cargo output, so it doesn't compile godot-rust again (4 minutes; 20 s with this).
# Copies <main checkout>/build/cargo to TARGET when TARGET doesn't exist yet and the main checkout
# (the first entry of git worktree list) is another tree that has one. The copy is an APFS clone: it
# is instant and takes no space until a file changes, and the trees share nothing after it. A shared
# target folder would not do: Cargo can then hand one worktree another's library (pfp's NC04a). For
# the same reason the workspace's own crates are always built again here: their records are dropped
# from the copy, whatever the files' times say. Where files can't be cloned (not macOS, another
# volume), or anything else fails, it copies nothing and the build starts from scratch.
set -uo pipefail

target=${1:?usage: tools/seed_cargo.sh TARGET}
[ -e "$target" ] && exit 0
[ "$(uname -s)" = Darwin ] || exit 0
here="$(cd "$(dirname "$0")/.." && pwd -P)"
main=$(git -C "$here" worktree list --porcelain 2> /dev/null | awk 'NR == 1 { print substr($0, 10); exit }')
[ -n "$main" ] && [ "$main" != "$here" ] && [ -d "$main/build/cargo" ] || exit 0

mkdir -p "$(dirname "$target")" || exit 0
# Under another name until it is whole: an interrupted copy must not pass for a target folder.
part=$(mktemp -d "$target.seed-XXXXXX") || exit 0
trap 'rm -rf "${part:?}"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
# -p keeps the times, which Cargo judges freshness by. /bin/cp: a GNU cp has no -c.
if /bin/cp -cpR "$main/build/cargo" "$part/cargo" 2> /dev/null &&
	find "$part/cargo" -type d -path '*/.fingerprint/game_*' -prune -exec rm -rf {} + &&
	[ ! -e "$target" ] && mv "$part/cargo" "$target"; then
	echo "seed-cargo: started from $main/build/cargo"
else
	echo "seed-cargo: could not copy $main/build/cargo; building from scratch"
fi
exit 0
