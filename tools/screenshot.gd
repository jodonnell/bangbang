extends SceneTree
## Renders the main scene in a window and saves shots to build/screens/ (`make screenshots`), for
## checking the look without playing: the room from the player's spot, the hands (open, closed,
## holding things), the guns close up and the stress level's enemies. Needs a display, so it is not part of
## `make validate`.

const OUT_DIR := "res://build/screens"
const HEAD := Vector3(0, 1.6, 0)
## Ticks a pose is held before its shot: the fingers have closed by then.
const SETTLE := 40

var _game: GameRoot


func _initialize() -> void:
	DirAccess.make_dir_recursive_absolute(ProjectSettings.globalize_path(OUT_DIR))
	await process_frame
	await _open()
	var low := Transform3D(Basis.from_euler(Vector3(-0.25, 0, 0)), HEAD)
	await _shot("room", low, Vector3(-0.3, 1.0, -0.5), Vector3(0.3, 1.0, -0.5), 0.0, 0.0)
	var back := Transform3D(Basis.from_euler(Vector3(-0.15, PI * 0.8, 0)), Vector3(1.5, 1.7, -4.5))
	await _shot("room_back", back, Vector3(-0.3, 1.0, -0.5), Vector3(0.3, 1.0, -0.5), 0.0, 0.0)
	var close := Transform3D(Basis.from_euler(Vector3(-0.6, 0, 0)), HEAD)
	var left := Vector3(-0.11, 1.38, -0.32)
	var right := Vector3(0.11, 1.38, -0.32)
	await _shot("hands_open", close, left, right, 0.0, 0.0)
	await _shot("hands_point", close, left, right, 1.0, 0.0)
	await _shot("hands_fist", close, left, right, 1.0, 1.0)
	for i in 7:
		await _hold(i, close, left, right)
	_close()
	await _open()
	await _reload(right)
	_close()
	await _open()
	for kind: String in ["pistol", "smg", "shotgun"]:
		await _gun(_prop(kind), kind, close, left, right)
		_close()
		await _open()
	_close()
	await _open()
	_game.world().set_stress(true)
	await _frames(260)
	_save("enemies")
	_close()
	quit(0)


func _open() -> void:
	var scene: PackedScene = load("res://main.tscn")
	_game = scene.instantiate()
	root.add_child(_game)
	await _frames(2)
	while _game.world().warming():
		await _frames(1)


func _close() -> void:
	root.remove_child(_game)
	_game.free()


func _hand(at: Vector3, trigger: float, grip: float) -> Dictionary:
	return {"transform": Transform3D(Basis.IDENTITY, at), "trigger": trigger, "grip": grip}


func _pose(head: Transform3D, left: Dictionary, right: Dictionary) -> void:
	_game.rig().script_poses([{"head": head, "left": left, "right": right}])


func _shot(name: String, head: Transform3D, left: Vector3, right: Vector3, trigger: float, grip: float) -> void:
	_pose(head, _hand(left, trigger, grip), _hand(right, trigger, grip))
	await _frames(SETTLE)
	_save(name)


## Takes prop `i` in the right hand, shows it in front of the camera, and lets it go.
func _hold(i: int, head: Transform3D, left: Vector3, right: Vector3) -> void:
	var at := _game.world().prop_view(i).global_position
	_pose(head, _hand(left, 0.0, 0.0), _hand(at, 0.0, 0.0))
	await _frames(4)
	_pose(head, _hand(left, 0.0, 0.0), _hand(at, 0.0, 1.0))
	await _frames(4)
	_pose(head, _hand(left, 0.0, 0.0), _hand(right, 0.0, 1.0))
	await _frames(SETTLE)
	_save("hold_%d" % i)
	_pose(head, _hand(left, 0.0, 0.0), _hand(right, 0.0, 0.0))
	await _frames(4)


## The belt, looking down at it, and a reload with the pistol fired empty, every few ticks.
func _reload(right: Vector3) -> void:
	var down := Transform3D(Basis.from_euler(Vector3(-1.15, 0.2, 0)), HEAD)
	await _shot("belt", down, Vector3(-0.35, 1.2, -0.3), Vector3(0.3, 1.2, -0.3), 0.0, 0.0)
	var pistol := _prop("pistol")
	var at := _game.world().prop_view(pistol).global_position
	var away := Vector3(-0.3, 1.25, -0.35)
	right += Vector3(0.0, 0.0, -0.08)
	_pose(down, _hand(away, 0.0, 0.0), _hand(at, 0.0, 0.0))
	await _frames(4)
	_pose(down, _hand(away, 0.0, 0.0), _hand(at, 0.0, 1.0))
	await _frames(4)
	var ahead := Transform3D(Basis.from_euler(Vector3(-0.75, 0.1, 0)), HEAD)
	for i in 800:
		var wave := away + Vector3(0, 0.15 * sin(i * 0.3), 0)
		_pose(ahead, _hand(wave, 0.0, 0.0), _hand(right, 1.0 if i % 60 < 30 else 0.0, 1.0))
		await _frames(1)
	_pose(ahead, _hand(away, 0.0, 0.0), _hand(right, 0.0, 1.0))
	await _frames(10)
	_game.world().reload()
	var ticks := 0
	while _game.world().reloading() and ticks < 240:
		await _frames(1)
		ticks += 1
		if ticks % 8 == 2:
			_save("reload_%03d" % ticks)


## The first prop of `kind`.
func _prop(kind: String) -> int:
	for i in _game.world().prop_count():
		if _game.world().prop_info(i)["kind"] == kind:
			return i
	return -1


## Gun `prop` from close by, without the glove: each side, along the sights, and fired empty.
func _gun(prop: int, name: String, head: Transform3D, left: Vector3, right: Vector3) -> void:
	var at := _game.world().prop_view(prop).global_position
	_pose(head, _hand(left, 0.0, 0.0), _hand(at, 0.0, 0.0))
	await _frames(4)
	_pose(head, _hand(left, 0.0, 0.0), _hand(at, 0.0, 1.0))
	await _frames(4)
	_pose(head, _hand(left, 0.0, 0.0), _hand(right, 0.0, 1.0))
	await _frames(SETTLE)
	var camera := Camera3D.new()
	camera.near = 0.01
	camera.fov = 40
	root.add_child(camera)
	camera.make_current()
	var gloves: Array[Node3D] = [_game.rig().get_node("LeftHand/Glove"), _game.rig().get_node("RightHand/Glove")]
	var gun := _game.world().prop_view(prop)
	# Further off for a longer gun.
	var off := gun.mesh.get_aabb().size.z / 0.2
	var from := {
		"left": Vector3(-0.30, 0.06, 0.04),
		"right": Vector3(0.30, 0.08, -0.04),
		"front": Vector3(-0.13, 0.08, -0.30),
		"sights": Vector3(-0.03, 0.10, 0.30),
	}
	for glove in gloves:
		glove.visible = false
	_game.world().start_object_view().visible = false
	for side: String in from:
		camera.global_position = gun.global_transform * ((from[side] as Vector3) * off)
		camera.look_at(gun.global_transform * Vector3(0, -0.015, -0.01))
		await _frames(3)
		_save(name + "_" + side)
	# The hand on it, from the thumb's side and from above.
	gloves[1].visible = true
	var hand := gloves[1].global_position
	for view: Array in [["thumb", Vector3(-0.25, 0.08, -0.02)], ["above", Vector3(-0.08, 0.25, 0.08)]]:
		camera.global_position = hand + (view[1] as Vector3)
		camera.look_at(hand + Vector3(0, 0.02, -0.02))
		await _frames(3)
		_save("%s_%s" % [name, view[0]])
	# The same in the left hand, from its thumb's side.
	_pose(head, _hand(left, 0.0, 0.0), _hand(right, 0.0, 0.0))
	await _frames(2)
	_pose(head, _hand(gun.global_position, 0.0, 0.0), _hand(left, 0.0, 0.0))
	await _frames(1)
	_pose(head, _hand(gun.global_position, 0.0, 1.0), _hand(left, 0.0, 0.0))
	await _frames(2)
	_pose(head, _hand(right, 0.0, 1.0), _hand(left, 0.0, 0.0))
	if _game.world().prop_info(prop)["state"] == "held_left":
		await _frames(SETTLE)
		gloves[0].visible = true
		gloves[1].visible = false
		hand = gloves[0].global_position
		camera.global_position = hand + Vector3(0.25, 0.08, -0.02)
		camera.look_at(hand + Vector3(0, 0.02, -0.02))
		await _frames(3)
		_save(name + "_thumb_left")
	gloves[0].visible = false
	_pose(head, _hand(left, 0.0, 0.0), _hand(right, 0.0, 0.0))
	await _frames(4)
	_pose(head, _hand(left, 0.0, 0.0), _hand(gun.global_position, 0.0, 0.0))
	await _frames(4)
	_pose(head, _hand(left, 0.0, 0.0), _hand(gun.global_position, 0.0, 1.0))
	await _frames(4)
	_pose(head, _hand(left, 0.0, 0.0), _hand(right, 0.0, 1.0))
	await _frames(SETTLE)
	# A shot, a moment after: the case in the air beside the open slide.
	camera.global_position = gun.global_transform * (Vector3(0.12, 0.16, 0.34) * off)
	camera.look_at(gun.global_transform * Vector3(0.03, 0.02, -0.02))
	gloves[1].visible = true
	for i in 12:
		_pose(head, _hand(left + Vector3(0, 0.02 * i, 0), 0.0, 0.0), _hand(right, 1.0, 1.0))
		await _frames(1)
		if i % 3 == 2:
			_save("%s_shot_%d" % [name, i])
	# The left hand waves, so that world time passes and the gun gets ready again.
	for i in 600:
		var wave := left + Vector3(0, 0.15 * sin(i * 0.3), 0)
		_pose(head, _hand(wave, 0.0, 0.0), _hand(right, 1.0 if i % 60 < 30 else 0.0, 1.0))
		await _frames(1)
	print("The slide, empty: ", _game.world().prop_action(prop)["slide"])
	camera.global_position = gun.global_transform * (Vector3(0.22, 0.13, 0.17) * off)
	camera.look_at(gun.global_transform * Vector3(0, 0.0, 0.0))
	gloves[1].visible = true
	await _frames(3)
	_save(name + "_empty")
	gloves[1].visible = false
	camera.global_position = gun.global_transform * ((from["left"] as Vector3) * off)
	camera.look_at(gun.global_transform * Vector3(0, -0.015, -0.01))
	await _frames(3)
	_save(name + "_empty_left")
	camera.free()


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _save(name: String) -> void:
	var image := root.get_texture().get_image()
	var path := ProjectSettings.globalize_path(OUT_DIR.path_join(name + ".png"))
	image.save_png(path)
	print("Saved ", path)
