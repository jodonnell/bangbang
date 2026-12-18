extends SceneTree
## Renders the main scene in a window and saves build/screens/main.png (`make screenshots`), for
## checking the look without playing. Call _save again for more
## shots. The player rig plays its built-in sway. Needs a display, so it is not part of
## `make validate`.

const OUT_DIR := "res://build/screens"


func _initialize() -> void:
	DirAccess.make_dir_recursive_absolute(ProjectSettings.globalize_path(OUT_DIR))
	var scene: PackedScene = load("res://main.tscn")
	var game: GameRoot = scene.instantiate()
	root.add_child(game)
	game.rig().script_demo()
	await _frames(30)
	_save("main")
	root.remove_child(game)
	game.free()
	quit(0)


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _save(name: String) -> void:
	var image := root.get_texture().get_image()
	var path := ProjectSettings.globalize_path(OUT_DIR.path_join(name + ".png"))
	image.save_png(path)
	print("Saved ", path)
