extends SceneTree
## Headless test runner (`make test`). Runs every suite in SUITES, prints the check counts and
## exits 1 if any check failed. Suites are loaded at run time, not preloaded, so a broken suite
## can't stop this script from compiling. `-- --suite=res://path.gd` (repeatable) runs only those.
## Tests stay headless and deterministic: no display, input, randomness or wall-clock time.

const SUITES: Array = [
	["game root", "res://tests/suites/game_root_tests.gd"],
]


func _initialize() -> void:
	var paths := PackedStringArray()
	for arg: String in OS.get_cmdline_user_args():
		if arg.begins_with("--suite="):
			paths.append(arg.trim_prefix("--suite="))
	if paths.is_empty():
		for entry: Array in SUITES:
			paths.append(entry[1])
	var passed := 0
	var failed := 0
	for path: String in paths:
		var script: GDScript = load(path)
		if script == null:
			printerr("Could not load suite ", path)
			quit(1)
			return
		var suite: TestSuite = script.new()
		suite.root = root
		print("== ", path)
		suite.run()
		passed += suite.passed_count()
		failed += suite.failed_count()
	print("%d passed, %d failed" % [passed, failed])
	quit(1 if failed > 0 or passed == 0 else 0)
