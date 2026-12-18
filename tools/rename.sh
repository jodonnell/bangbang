#!/usr/bin/env bash
# tools/rename.sh NAME (make rename NAME=my-game): names a project made from the template.
# The name lives only in project.godot, export_presets.cfg and the titles of README.md and
# CLAUDE.md. Crates and the extension are always game_core, game_godot and game.gdextension.
# Changing the name also moves user:// (saves and logs), so do it before the game has saves.
set -euo pipefail

cd "$(dirname "$0")/.."
new=${1:-}
[[ "$new" =~ ^[A-Za-z0-9][A-Za-z0-9_-]*$ ]] || {
	echo "usage: make rename NAME=my-game (letters, digits, - and _)"
	exit 1
}
old=$(sed -n 's/^config\/name="\(.*\)"$/\1/p' project.godot)

# edit FILE SED_SCRIPT, the same on BSD and GNU sed.
edit() {
	sed "$2" "$1" > "$1.tmp"
	mv "$1.tmp" "$1"
}
edit project.godot "s/^config\/name=.*/config\/name=\"$new\"/"
edit export_presets.cfg "s/^export_path=.*/export_path=\"build\/windows\/$new.exe\"/
s/^application\/product_name=.*/application\/product_name=\"$new\"/"
edit README.md "1s/.*/# $new/"
edit CLAUDE.md "1s/.*/# $new/"
echo "rename: $old -> $new"
