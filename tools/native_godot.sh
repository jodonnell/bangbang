#!/usr/bin/env bash
# tools/native_godot.sh (make native-lib): builds the GDExtension crate (native/godot) for this
# machine, copies the library into native/bin/ and writes native/bin/game.gdextension.
# The .gdextension lists every desktop platform, so the file is the same on every machine; Godot
# loads only the running platform's library. native/bin/ is build output (gitignored).
# Environment: RUSTUP_BIN (where rustup's cargo is; default Homebrew's, off the shell PATH on the Mac).
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="${RUSTUP_BIN:-/opt/homebrew/opt/rustup/bin}:$PATH"
workspace=$here/native
bin=$workspace/bin
lib=game_godot
toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$workspace/rust-toolchain.toml")

case "$(uname -s)-$(uname -m)" in
Darwin-arm64 | Darwin-x86_64)
	built=lib$lib.dylib
	installed=lib$lib.macos.dylib
	;;
MINGW*-x86_64 | MSYS*-x86_64 | CYGWIN*-x86_64)
	built=$lib.dll
	installed=$lib.windows.x86_64.dll
	;;
Linux-x86_64)
	built=lib$lib.so
	installed=lib$lib.linux.x86_64.so
	;;
*)
	echo "native-godot: no native build for $(uname -s) $(uname -m)"
	exit 1
	;;
esac

command -v cargo > /dev/null || {
	echo "native-godot: cargo not found. Install rustup (macOS: brew install rustup; Windows/Linux:"
	echo "  https://rustup.rs). On the Mac, RUSTUP_BIN names the folder holding rustup's cargo."
	exit 1
}
# A cargo that is not rustup's ignores rust-toolchain.toml, so the version is checked, not assumed.
version=$(cd "$workspace" && rustc --version 2> /dev/null) || version=""
case "$version" in
"rustc $toolchain "*) ;;
*)
	echo "native-godot: need rustc $toolchain (native/rust-toolchain.toml), found '${version:-no rustc}'."
	exit 1
	;;
esac

(cd "$workspace" && cargo build --release --locked -p $lib)
mkdir -p "$bin"
# Remove before copying: overwriting a library in place keeps its inode, and macOS then
# SIGKILLs the next process that loads it (stale code-signature cache), which hits whenever a
# game is still running with the old copy.
rm -f "$bin/$installed"
# CARGO_TARGET_DIR (if set) overrides native/.cargo/config.toml's build/cargo, so a second
# checkout of the work (an agent, say) can build without waiting on the lock of a game build.
target=${CARGO_TARGET_DIR:-$here/build/cargo}
cp "$target/release/$built" "$bin/$installed"
cat > "$bin/game.gdextension" <<'GDEXT'
; Written by tools/native_godot.sh (make native-lib); build output, not committed.
[configuration]
entry_symbol = "gdext_rust_init"
compatibility_minimum = 4.7
reloadable = false

[libraries]
macos = "res://native/bin/libgame_godot.macos.dylib"
windows.x86_64 = "res://native/bin/game_godot.windows.x86_64.dll"
linux.x86_64 = "res://native/bin/libgame_godot.linux.x86_64.so"
GDEXT
