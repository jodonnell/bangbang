#!/usr/bin/env bash
# tools/export_windows.sh (make windows): a Windows x86_64 build from the Mac.
# Cross-compiles the GDExtension with MinGW-w64 into native/bin/, exports the
# "Windows Desktop" preset (export_presets.cfg) to build/windows/, and zips that folder as
# build/NAME-windows.zip, NAME being config/name in project.godot.
# Needs: rustup's x86_64-pc-windows-gnu target, MinGW-w64 (brew install mingw-w64), and
# Godot 4.7.2's export templates (Editor > Manage Export Templates, or the .tpz from the
# Godot release page).
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="${RUSTUP_BIN:-/opt/homebrew/opt/rustup/bin}:$PATH"
target=x86_64-pc-windows-gnu
name=$(sed -n 's/^config\/name="\(.*\)"$/\1/p' "$here/project.godot")
cargo_dir=${CARGO_TARGET_DIR:-$here/build/cargo}

command -v x86_64-w64-mingw32-gcc > /dev/null || {
	echo "export-windows: x86_64-w64-mingw32-gcc not found (brew install mingw-w64)"
	exit 1
}
(cd "$here/native" && cargo build --release --locked --target $target -p game_godot)
mkdir -p "$here/native/bin"
rm -f "$here/native/bin/game_godot.windows.x86_64.dll"
cp "$cargo_dir/$target/release/game_godot.dll" "$here/native/bin/game_godot.windows.x86_64.dll"
# Symbols only: halves the DLL (about 25 MB to 12 MB).
x86_64-w64-mingw32-strip "$here/native/bin/game_godot.windows.x86_64.dll"

out=$here/build/windows
rm -rf "$out"
mkdir -p "$out"
cd "$here"
GODOT="${GODOT:-godot}" tools/run_godot.sh export-windows --export-release "Windows Desktop" "$out/$name.exe"
[ -f "$out/$name.exe" ] && [ -f "$out/game_godot.windows.x86_64.dll" ] || {
	echo "export-windows: the export is missing $name.exe or the extension DLL"
	ls -la "$out"
	exit 1
}
rm -f "$here/build/$name-windows.zip"
(cd "$here/build" && zip -qr "$name-windows.zip" windows)
echo "export-windows: build/$name-windows.zip"
ls -la "$out"
