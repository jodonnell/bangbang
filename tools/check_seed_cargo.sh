#!/usr/bin/env bash
# Self-test for tools/seed_cargo.sh (make check-seed-cargo, part of make validate), on a throwaway repo
# with a worktree and a made-up build/cargo. Runs no Cargo. Passes without checking off macOS, where
# the script does nothing.
set -uo pipefail

[ "$(uname -s)" = Darwin ] || { echo "check-seed-cargo: skipped (macOS only)"; exit 0; }
here="$(cd "$(dirname "$0")/.." && pwd)"
root=$(mktemp -d "${TMPDIR:-/tmp}/seed-cargo-check-XXXXXX") || exit 1
trap 'rm -rf "${root:?}"' EXIT
fail() { echo "check-seed-cargo: $1"; exit 1; }

main=$root/main
mkdir -p "$main/tools"
cp "$here/tools/seed_cargo.sh" "$main/tools/"
git -C "$main" init -q -b main && git -C "$main" add -A &&
	git -C "$main" -c user.name=check -c user.email=check@example.com -c commit.gpgsign=false commit -qm one &&
	git -C "$main" worktree add -q -b task "$root/task" 2> /dev/null || fail "could not make the repo"
tree=$root/task

# 1. Nothing to copy from: no target folder, no failure.
"$tree/tools/seed_cargo.sh" "$tree/build/cargo" || fail "no main build: failed"
[ -e "$tree/build/cargo" ] && fail "no main build: made a target folder"

for profile in release aarch64-linux-android/release; do
	mkdir -p "$main/build/cargo/$profile/.fingerprint/"{godot-core-1,game_core-2,game_godot-3} "$main/build/cargo/$profile/deps"
	echo built > "$main/build/cargo/$profile/deps/libgodot_core.rlib"
done
touch -t 202001010000 "$main/build/cargo/release/deps/libgodot_core.rlib"

# 2. A new worktree gets the dependencies, times kept, without the records of the game's own crates.
out=$("$tree/tools/seed_cargo.sh" "$tree/build/cargo") || fail "seed: failed: $out"
for profile in release aarch64-linux-android/release; do
	[ "$(cat "$tree/build/cargo/$profile/deps/libgodot_core.rlib" 2> /dev/null)" = built ] || fail "seed: $profile not copied: $out"
	[ "$(ls "$tree/build/cargo/$profile/.fingerprint")" = godot-core-1 ] || fail "seed: $profile kept the game's records"
	[ -d "$main/build/cargo/$profile/.fingerprint/game_godot-3" ] || fail "seed: changed the main checkout"
done
[ "$(stat -f %m "$tree/build/cargo/release/deps/libgodot_core.rlib")" = "$(stat -f %m "$main/build/cargo/release/deps/libgodot_core.rlib")" ] ||
	fail "seed: the times changed"
[ "$(ls "$tree/build")" = cargo ] || fail "seed: left a part: $(ls "$tree/build")"

# 3. The copy is the worktree's own, and a target folder already there is left alone.
echo mine > "$tree/build/cargo/release/deps/libgodot_core.rlib"
[ "$(cat "$main/build/cargo/release/deps/libgodot_core.rlib")" = built ] || fail "own copy: wrote through to the main checkout"
"$tree/tools/seed_cargo.sh" "$tree/build/cargo" || fail "existing: failed"
[ "$(cat "$tree/build/cargo/release/deps/libgodot_core.rlib")" = mine ] || fail "existing: overwrote the target folder"

# 4. The main checkout never seeds itself.
"$main/tools/seed_cargo.sh" "$main/build/other" || fail "main: failed"
[ -e "$main/build/other" ] && fail "main: seeded itself"

echo "check-seed-cargo: passed"
