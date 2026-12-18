#!/usr/bin/env bash
# tools/drops.sh ARGS...: builds the drops report (native/core/src/bin/drops.rs) and runs it with
# ARGS from the caller's folder, so paths stay as given. The binary is found where cargo puts it:
# its target directory as `cargo metadata` reports it, which honours CARGO_TARGET_DIR and
# native/.cargo/config.toml alike. RUSTUP_BIN is where rustup's cargo is (Homebrew's by default).
set -uo pipefail

native="$(cd "$(dirname "$0")/../native" && pwd)"
export PATH="${RUSTUP_BIN:-/opt/homebrew/opt/rustup/bin}:$PATH"
(cd "$native" && cargo build --release --locked --quiet -p game_core --bin drops) || {
	echo "drops: cannot build the report"
	exit 2
}
target=$(cd "$native" && cargo metadata --format-version 1 --no-deps --locked |
	sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
[ -x "$target/release/drops" ] || {
	echo "drops: no report binary in ${target:-the target directory}"
	exit 2
}
exec "$target/release/drops" "$@"
