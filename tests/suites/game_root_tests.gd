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
	root.remove_child(game)
	game.free()
