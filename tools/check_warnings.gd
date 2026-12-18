extends SceneTree

## Compiles every script in the project so the GDScript warnings that project.godot raises to
## errors (the [debug] block) fail `make validate`. The tests and the smoke run load only the
## scripts they reach, and headless Godot prints no warnings, only parse errors, so a rule at
## level 2 is the only way to see one. Without arguments it loads every .gd file outside the
## build folder, and outside any folder with a .gdignore, which Godot never
## imports either.
## Each argument is a res:// path to load instead. Run with
##   godot --headless --path . --script res://tools/check_warnings.gd
## Godot logs each parse error itself, which tools/run_godot.sh turns into a failure; load()
## still returns a script for one that failed to compile, so the exit code covers only a path
## that does not load at all.

const SKIPPED_DIRS: PackedStringArray = ["res://build"]


func _initialize() -> void:
	var paths: PackedStringArray = OS.get_cmdline_user_args()
	if paths.is_empty():
		paths = _scripts_under("res://")
	var failed := 0
	for path: String in paths:
		if load(path) == null:
			printerr("Could not compile ", path)
			failed += 1
	print("Loaded %d scripts, %d missing" % [paths.size(), failed])
	quit(1 if failed > 0 else 0)


func _scripts_under(dir_path: String) -> PackedStringArray:
	var found := PackedStringArray()
	var dir := DirAccess.open(dir_path)
	if dir == null or dir.file_exists(".gdignore"):
		return found
	for sub: String in dir.get_directories():
		var sub_path := dir_path.path_join(sub)
		if not sub.begins_with(".") and not SKIPPED_DIRS.has(sub_path):
			found.append_array(_scripts_under(sub_path))
	for file: String in dir.get_files():
		if file.ends_with(".gd"):
			found.append(dir_path.path_join(file))
	return found
