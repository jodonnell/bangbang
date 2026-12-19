extends TestSuite
## Reloading the pistol in the game: the magazine button, the belt's view and what hangs on it, the
## magazine in the handle, the gloves, the sounds and pulses, and the desktop's reload key. The
## rules themselves are tested in the core (native/core/src/world/reload_tests.rs).

const HEAD := Vector3(0, 1.6, 0)
const LEFT_AT := Vector3(-0.35, 1.2, -0.45)
const RIGHT_AT := Vector3(0.2, 1.25, -0.4)
## The most ticks a reload takes.
const RELOAD := 240

var _game: GameRoot
var _world: GameWorld
var _rig: PlayerRig
var _pistol := -1


func run() -> void:
	await _open()
	_at_start()
	await _take_pistol()
	await _drop_the_magazine()
	await _reload_by_hand()
	await _reload_by_key()
	_close()
	await _open()
	await _flat_key()
	_close()


func _open() -> void:
	var scene: PackedScene = load("res://main.tscn")
	_game = scene.instantiate()
	root.add_child(_game)
	await _frames(1)
	_world = _game.world()
	_rig = _game.rig()
	while _world.warming():
		await _frames(1)
	_pistol = _first("pistol", "resting")


func _close() -> void:
	root.remove_child(_game)
	_game.free()


func _at_start() -> void:
	_check(_world.belt_view().visible, "the belt shows")
	_check(_count("belted") == 3, "three magazines on it (%d)" % _count("belted"))
	for i in _world.prop_count():
		var state: String = _world.prop_info(i)["state"]
		if state == "belted":
			_check(_world.prop_view(i).visible, "a magazine on the belt shows")
		elif state == "loaded":
			_check(not _world.prop_view(i).visible, "one in a pistol is drawn by the pistol")
	_check(_world.prop_info(_pistol)["shots_left"] == 8, "eight rounds")


func _take_pistol() -> void:
	var at := _world.prop_view(_pistol).global_position
	await _pose(_hand(LEFT_AT, 0.0), _hand(at, 0.0), 2)
	await _pose(_hand(LEFT_AT, 0.0), _hand(at, 1.0), 2)
	await _pose(_hand(LEFT_AT, 0.0), _hand(RIGHT_AT, 1.0), 30)
	_check(_world.prop_info(_pistol)["state"] == "held_right", "the pistol in the right hand")
	var belt := _world.belt_view()
	_check_near(belt.global_position.y, 0.96, 0.02, "the belt at the waist")
	var spare := _world.prop_view(_first("magazine", "belted"))
	_check(spare.global_position.x < -0.05, "the magazines on the left")
	_check((-spare.global_basis.z).y > 0.99, "upright in their pouches")


func _drop_the_magazine() -> void:
	var pressed := _hand(RIGHT_AT, 1.0)
	pressed["eject"] = true
	await _pose(_hand(LEFT_AT, 0.0), pressed, 1)
	_check(_world.event_count("MagazineDropped") == 1, "the button drops the magazine")
	_check(_world.prop_info(_pistol)["shots_left"] == 1, "one round stays in the chamber")
	_check(_out() == 1.0, "and the handle is empty")
	_check(_sounds("magazine_out") == 1, "with its sound")
	var dropped := _first("magazine", "falling")
	_check(dropped >= 0 and _world.prop_info(dropped)["shots_left"] == 7, "seven fall with it")
	_check(_world.prop_view(dropped).visible, "in sight")
	await _pose(_hand(LEFT_AT, 0.0), pressed, 5)
	_check(_world.event_count("MagazineDropped") == 1, "once a press")


func _reload_by_hand() -> void:
	var spare := _first("magazine", "belted")
	var at := _world.prop_view(spare).global_position
	await _pose(_hand(at, 0.0), _hand(RIGHT_AT, 1.0), 2)
	await _pose(_hand(at, 1.0), _hand(RIGHT_AT, 1.0), 60)
	_check(_world.prop_info(spare)["state"] == "held_left", "the left hand takes one off the belt")
	_check(_rig.glove_info(0)["hold"] == "magazine", "and is closed round it")
	# The fist leans up 60 degrees from the aim: aimed up 15 more, it stands as the handle does.
	var up := Transform3D(Basis.from_euler(Vector3(deg_to_rad(44.9), 0, 0)), Vector3.ZERO)
	up.origin = RIGHT_AT + Vector3(0, -0.063, 0.015) - Vector3(0, 0.0773, -0.0206)
	await _pose({"transform": up, "trigger": 0.0, "grip": 1.0}, _hand(RIGHT_AT, 1.0), 1)
	_check(_world.event_count("MagazineInserted") == 1, "held to the handle, it goes in")
	_check(_world.prop_info(spare)["state"] == "loaded", "it is the pistol's now")
	_check(_world.prop_info(_pistol)["shots_left"] == 9, "eight and the one in the chamber")
	_check(_sounds("magazine_in") == 1, "with its sound")
	var sliding := _out()
	_check(sliding > 0.0 and sliding < 1.0, "it slides in (%f)" % sliding)
	await _pose(_hand(LEFT_AT, 0.0), _hand(RIGHT_AT, 1.0), 10)
	_check(_out() == 0.0, "all the way")
	_check(not _world.prop_view(spare).visible, "drawn by the pistol alone")


## Fired empty, the slide stays back through the reload until it is drawn.
func _reload_by_key() -> void:
	for i in 1200:
		var wave := LEFT_AT + Vector3(0, 0.15 * sin(i * 0.3), 0)
		var right := _hand(RIGHT_AT, 1.0)
		right["trigger"] = 1.0 if i % 60 < 30 else 0.0
		await _pose(_hand(wave, 0.0), right, 1)
	_check(_world.prop_info(_pistol)["shots_left"] == 0, "fired empty")
	_check(_world.prop_action(_pistol)["slide"] == 1.0, "the slide stays back")
	_rig.script_poses([{"head": _head(), "left": _hand(LEFT_AT, 0.0), "right": _hand(RIGHT_AT, 1.0)}])
	_world.reload()
	_check(_world.reloading(), "the reload starts")
	var open_after_insert := false
	var ticks := 0
	while _world.reloading() and ticks < RELOAD:
		await _frames(1)
		ticks += 1
		if _world.event_count("MagazineInserted") == 2 and _world.event_count("SlideDrawn") == 0:
			open_after_insert = _world.prop_action(_pistol)["slide"] == 1.0
	_check(ticks < RELOAD, "and ends (%d ticks)" % ticks)
	_check(open_after_insert, "the new magazine doesn't close the slide")
	_check(_world.event_count("SlideTaken") == 1 and _world.event_count("SlideDrawn") == 1, "a hand draws it")
	var info := _world.prop_info(_pistol)
	_check(info["ready"] and info["shots_left"] == 8, "ready with eight (%s)" % info)
	_check(_world.prop_action(_pistol)["slide"] == 0.0, "the slide is home")
	_check(_sounds("slide") == 1, "with its sound")
	_world.restart_level()
	await _frames(2)
	_check(_count("belted") == 3, "a restart fills the belt")
	_check(_world.prop_info(_pistol)["shots_left"] == 8 and _out() == 0.0, "and the pistol")


## The desktop's key, through the flat rig.
func _flat_key() -> void:
	_world.reload()
	_check(not _world.reloading(), "nothing to reload without a pistol in hand")
	await _take_pistol()
	_rig.drive_flat({"grip_right": true, "reload": true})
	await _frames(3)
	_check(not _world.reloading(), "nor with a full one")
	_rig.drive_flat({"grip_right": true, "trigger_right": true})
	await _frames(3)
	_check(_world.prop_info(_pistol)["shots_left"] == 7, "a round fired")
	_rig.drive_flat({"grip_right": true, "reload": true})
	await _frames(2)
	_check(_world.reloading(), "the key starts a reload")
	_rig.drive_flat({"grip_right": true})
	var rest := (_rig.get_node("LeftHand") as Node3D).position
	var moved := 0.0
	var ticks := 0
	while _world.reloading() and ticks < RELOAD:
		await _frames(1)
		ticks += 1
		moved = maxf(moved, (_rig.get_node("LeftHand") as Node3D).position.distance_to(rest))
	_check(ticks < RELOAD and moved > 0.15, "the free hand does it (%d ticks, %f m)" % [ticks, moved])
	_check(_world.prop_info(_pistol)["shots_left"] == 9, "and leaves a round in the chamber")


func _first(kind: String, state: String) -> int:
	for i in _world.prop_count():
		var info := _world.prop_info(i)
		if info["kind"] == kind and info["state"] == state:
			return i
	return -1


func _count(state: String) -> int:
	var n := 0
	for i in _world.prop_count():
		n += 1 if _world.prop_info(i)["state"] == state else 0
	return n


## How far out of the pistol's handle its magazine is drawn.
func _out() -> float:
	var material: ShaderMaterial = _world.prop_view(_pistol).material_override
	var out: Variant = material.get_shader_parameter("magazine_out")
	return 0.0 if out == null else float(out)


func _sounds(name: String) -> int:
	var counts: Dictionary = _world.sound_info()["counts"]
	return counts.get(name, 0)


func _head() -> Transform3D:
	return Transform3D(Basis.IDENTITY, HEAD)


func _hand(at: Vector3, grip: float) -> Dictionary:
	return {"transform": Transform3D(Basis.IDENTITY, at), "trigger": 0.0, "grip": grip}


func _pose(left: Dictionary, right: Dictionary, ticks: int) -> void:
	_rig.script_poses([{"head": _head(), "left": left, "right": right}])
	await _frames(ticks)
