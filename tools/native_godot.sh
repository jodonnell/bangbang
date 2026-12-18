#!/usr/bin/env bash
# tools/native_godot.sh [--android] (make native-lib, make native-lib ANDROID=1): builds the
# GDExtension crate (native/godot) for this machine, copies the library into native/bin/ and writes
# native/bin/game.gdextension. With --android (the Mac only) it also builds the extension and the
# OpenXR API layer (native/xr_layer) for Android arm64, with the NDK's clang as linker, for the
# Quest export. The .gdextension lists every platform, so the file is the same on every machine;
# Godot loads only the running platform's library. An Android export whose library is missing still
# packs an empty entry, so make quest-apk builds with --android first and tools/quest_export.sh
# checks the APK. native/bin/ is build output (gitignored).
# Environment: RUSTUP_BIN (where rustup's cargo is; default Homebrew's, off the shell PATH on the
# Mac), NDK (the Android NDK; default the SDK's NDK 28.1).
set -euo pipefail

android=""
case "${1:-}" in
'') ;;
--android) android=1 ;;
*)
	echo "native-godot: usage: tools/native_godot.sh [--android]"
	exit 2
	;;
esac
here="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="${RUSTUP_BIN:-/opt/homebrew/opt/rustup/bin}:$PATH"
workspace=$here/native
bin=$workspace/bin
lib=game_godot
layer=game_xr_layer
ndk=${NDK:-$HOME/Library/Android/sdk/ndk/28.1.13356709}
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

# CARGO_TARGET_DIR (if set) overrides native/.cargo/config.toml's build/cargo, so a second
# checkout of the work (an agent, say) can build without waiting on the lock of a game build.
target=${CARGO_TARGET_DIR:-$here/build/cargo}
# A new worktree starts from the main checkout's build of the dependencies.
[ -n "${CARGO_TARGET_DIR:-}" ] || "$here/tools/seed_cargo.sh" "$target"
(cd "$workspace" && cargo build --release --locked -p $lib)
if [ -n "$android" ]; then
	linker=$ndk/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android29-clang
	[ -x "$linker" ] || {
		echo "native-godot: no NDK linker at $linker (set NDK; README *Quest build*)"
		exit 1
	}
	(cd "$workspace" && CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$linker" \
		cargo build --release --locked -p $lib -p $layer --target aarch64-linux-android)
fi
mkdir -p "$bin"
# Remove before copying: overwriting a library in place keeps its inode, and macOS then
# SIGKILLs the next process that loads it (stale code-signature cache), which hits whenever a
# game is still running with the old copy.
rm -f "$bin/$installed"
cp "$target/release/$built" "$bin/$installed"
if [ -n "$android" ]; then
	rm -f "$bin/lib$lib.so" "$bin/lib$layer.so"
	cp "$target/aarch64-linux-android/release/lib$lib.so" "$bin/lib$lib.so"
	# The OpenXR layer that keeps the eye buffer's compression (native/xr_layer): the loader finds it
	# through openxr/1/api_layers/implicit.d/game_xr_layer.json, which names it by this file name,
	# and the export ships it beside the extension as the dependency listed below.
	cp "$target/aarch64-linux-android/release/lib$layer.so" "$bin/lib$layer.so"
fi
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
android.arm64 = "res://native/bin/libgame_godot.so"

[dependencies]
android.arm64 = {"res://native/bin/libgame_xr_layer.so": ""}
GDEXT
