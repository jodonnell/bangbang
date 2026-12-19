extends TestSuite
## The gloves (gloves.rs): Meta's hand meshes loaded for both hands, the fingers closing with the
## trigger and the grip, the pose each kind of thing is held in, and the gauge on the left cuff.

const HEAD := Vector3(0, 1.6, 0)
const LEFT_AT := Vector3(-0.3, 1.3, -0.3)
const RIGHT_AT := Vector3(0.3, 1.3, -0.3)
## The thumb, the index finger and the others, in `glove_info`'s curl.
const THUMB := 0
const INDEX := 1
const OTHERS := 2
## Ticks for a glove to take its pose.
const SETTLE := 60
## The Touch Plus controller's grip pose, up from its aim (degrees).
const GRIP_TILT := 60.2
const HOLDS := {
	"pistol": "gun",
	"shotgun": "gun",
	"smg": "smg",
	"bottle": "bottle",
	"bat": "bat",
	"mug": "mug",
	"ashtray": "ashtray",
}

var _game: GameRoot
var _world: GameWorld
var _rig: PlayerRig


func run() -> void:
	var scene: PackedScene = load("res://main.tscn")
	_game = scene.instantiate()
	root.add_child(_game)
	await _frames(1)
	_world = _game.world()
	_rig = _game.rig()
	while _world.warming():
		await _frames(1)
	_meshes()
	await _fingers_close()
	await _grip_pose_is_not_turned()
	await _holds()
	root.remove_child(_game)
	_game.free()


func _meshes() -> void:
	for hand: String in ["LeftHand", "RightHand"]:
		var glove: MeshInstance3D = _rig.get_node(hand + "/Glove")
		_check(glove.mesh.get_surface_count() == 1, "%s's glove is one surface" % hand)
		var arrays := glove.mesh.surface_get_arrays(0)
		var index: PackedInt32Array = arrays[Mesh.ARRAY_INDEX]
		var triangles := index.size() / 3.0
		_check(triangles > 2000.0 and triangles < 4000.0, "Meta's hand and a cuff (%d triangles)" % triangles)
		var box := glove.mesh.get_aabb()
		_check(box.get_longest_axis_size() > 0.15 and box.get_longest_axis_size() < 0.3, "a hand's size (%s)" % box)
		_check(box.grow(0.01).has_point(Vector3.ZERO), "round the grip pose's origin")
	_check(_rig.has_node("LeftHand/Glove/Wrist/ScaleGauge"), "the gauge is on the left cuff")
	_check(not _rig.has_node("RightHand/Glove/Wrist/ScaleGauge"), "and only there")


func _fingers_close() -> void:
	await _pose(RIGHT_AT, 0.0, 0.0)
	var open := _curl()
	await _pose(RIGHT_AT, 1.0, 0.0)
	var pointed := _curl()
	_check(pointed[INDEX] > open[INDEX] + 0.5, "the trigger closes the index finger")
	_check_near(pointed[OTHERS], open[OTHERS], 1e-3, "and not the others")
	await _pose(RIGHT_AT, 0.0, 1.0)
	var gripped := _curl()
	_check(gripped[OTHERS] > open[OTHERS] + 0.5 and gripped[THUMB] > open[THUMB] + 0.5, "the grip closes the rest")
	_check_near(gripped[INDEX], open[INDEX], 1e-3, "and not the index finger")


## Without an aim of its own a hand's basis is its aim's, and the glove is turned up from it to the
## grip pose; a controller's hand is in its grip pose already.
func _grip_pose_is_not_turned() -> void:
	var glove: MeshInstance3D = _rig.get_node("RightHand/Glove")
	await _pose(RIGHT_AT, 0.0, 0.0)
	_check_near(rad_to_deg(glove.basis.get_euler().x), GRIP_TILT, 0.5, "turned up from the aim")
	_rig.script_poses([{"right": {"transform": Transform3D(Basis.IDENTITY, RIGHT_AT), "aim": Basis.IDENTITY}}])
	await _frames(SETTLE)
	_check(glove.basis.is_equal_approx(Basis.IDENTITY), "as it is in the grip pose")


func _holds() -> void:
	for i in _world.prop_count():
		var info := _world.prop_info(i)
		var kind: String = info["kind"]
		if info["state"] != "resting" or not HOLDS.has(kind):
			continue
		var at := _world.prop_view(i).global_position
		await _pose(at, 0.0, 0.0)
		await _pose(at, 0.0, 1.0)
		_check(_rig.glove_info(1)["hold"] == HOLDS[kind], "the %s is held as a %s" % [kind, HOLDS[kind]])
		_check(_rig.glove_info(0)["hold"] == "nothing", "the other hand holds nothing")
		var fist: Vector3 = -(_rig.get_node("RightHand/Glove") as Node3D).global_basis.z
		if kind in ["bat", "bottle"]:
			_check((-_world.prop_view(i).global_basis.z).dot(fist) > 0.999, "the %s lies along the fist" % kind)
		elif kind == "mug":
			_check(_world.prop_view(i).global_basis.y.dot(fist) > 0.999, "the mug stands in it")
		if kind == "pistol":
			var ready := _curl()
			await _pose(at, 1.0, 1.0)
			_check(_curl()[INDEX] > ready[INDEX] + 0.1, "the finger pulls the trigger")
		if kind in ["smg", "shotgun"]:
			_check(_world.prop_action(i)["fired"] == 0.0, "a full %s" % kind)
			await _pose(at, 1.0, 1.0)
			var action := _world.prop_action(i)
			_check(
				action["trigger"] == 1.0 and action["fired"] > 0.0,
				"the %s's parts move as it fires (%s)" % [kind, action]
			)
		await _pose(RIGHT_AT, 0.0, 0.0)
		_check(_rig.glove_info(1)["hold"] == "nothing", "let go of the %s" % kind)


func _curl() -> Vector3:
	return _rig.glove_info(1)["curl"]


func _pose(right: Vector3, trigger: float, grip: float) -> void:
	(
		_rig
		. script_poses(
			[
				{
					"head": Transform3D(Basis.IDENTITY, HEAD),
					"left": {"transform": Transform3D(Basis.IDENTITY, LEFT_AT)},
					"right": {"transform": Transform3D(Basis.IDENTITY, right), "trigger": trigger, "grip": grip},
				}
			]
		)
	)
	await _frames(SETTLE)
