extends TestSuite
## The main scene driven from Godot: steps reach the Rust core and come back.


func run() -> void:
	var scene: PackedScene = load("res://main.tscn")
	var game: GameRoot = scene.instantiate()
	game.set_keyboard(false)
	root.add_child(game)
	var start := game.player_position()
	_check(start == Vector2i(640, 360), "the player starts in the middle")
	game.step(1, 0)
	_check(game.player_position().x > start.x, "a step right moves the player right")
	_check(game.player_position().y == start.y, "a step right keeps the height")
	# OpenXR is on for Android only (project.godot [xr]), so here the scene stays on the window.
	var openxr := XRServer.find_interface("OpenXR")
	_check(openxr == null or not openxr.is_initialized(), "OpenXR does not start off Android")
	_check(not game.uses_xr(), "the viewport stays off the headset without OpenXR")
	root.remove_child(game)
	game.free()
