extends TestSuite
## The player rig's input: scripted poses come out as the tick's snapshot one per tick and move the
## hands; the flat rig, driven by a test's controls (no real input), moves the head and hands as its
## bindings say; the built-in sway moves; controllers are read by the names Godot gives them.

const DT := 8333.0 / 1e6
const TOLERANCE := 1e-4

var _game: GameRoot
var _rig: PlayerRig


func run() -> void:
	var scene: PackedScene = load("res://main.tscn")
	_game = scene.instantiate()
	root.add_child(_game)
	_rig = _game.rig()
	await _scripted()
	await _hands_hide_untracked()
	await _untracked_releases()
	await _scripted_defaults()
	await _flat()
	await _flat_bindings()
	await _demo()
	_controllers()
	root.remove_child(_game)
	_game.free()


func _scripted() -> void:
	var frames: Array[Dictionary] = []
	for i in 3:
		(
			frames
			. append(
				{
					"head": Transform3D(Basis.from_euler(Vector3(0.1 * i, 0.2, 0)), Vector3(0.1 * i, 1.5, -0.2)),
					"left":
					{
						"transform":
						Transform3D(Basis.from_euler(Vector3(0, 0.3 * i, 0)), Vector3(-0.3, 1.0 + 0.1 * i, -0.5)),
						"trigger": 0.25 * i,
						"grip": 1,
					},
					"right":
					{"transform": Transform3D(Basis.IDENTITY, Vector3(0.3, 1.2, -0.4 - 0.1 * i)), "trigger": 1.0},
				}
			)
		)
	_rig.script_poses(frames)
	_check(_rig.source_name() == "scripted", "the rig plays the script")
	var start := _game.tick_count()
	for step in 5:
		await _frames(1)
		var played := mini(_game.tick_count() - start - 1, frames.size() - 1)
		if played < 0:
			continue
		var expected: Dictionary = frames[played]
		var got := _game.snapshot()
		var left: Dictionary = got["left"]
		var right: Dictionary = got["right"]
		var left_expected: Dictionary = expected["left"]
		var right_expected: Dictionary = expected["right"]
		var tag := "tick %d (frame %d of the script)" % [step, played]
		var got_head: Transform3D = got["head"]
		var got_left: Transform3D = left["transform"]
		var got_right: Transform3D = right["transform"]
		_check(got_head.is_equal_approx(expected["head"]), "the head follows the script, " + tag)
		_check(got_left.is_equal_approx(left_expected["transform"]), "the left hand follows, " + tag)
		_check(got_right.is_equal_approx(right_expected["transform"]), "the right hand follows, " + tag)
		_check_near(left["trigger"], left_expected["trigger"], TOLERANCE, "the left trigger, " + tag)
		_check(left["trigger_pressed"] == (left_expected["trigger"] >= 0.5), "the left trigger's button, " + tag)
		_check(left["grip_pressed"] and right["trigger_pressed"], "the pressed buttons, " + tag)
		_check(not right["grip_pressed"], "a missing grip is released, " + tag)
		_check(left["tracked"] and right["tracked"], "scripted hands are tracked, " + tag)
		var left_hand: Node3D = _rig.get_node("LeftHand")
		var right_hand: Node3D = _rig.get_node("RightHand")
		_check(left_hand.transform.is_equal_approx(got_left), "the left glove is on the left hand, " + tag)
		_check(right_hand.transform.is_equal_approx(got_right), "the right glove is on the right hand, " + tag)
		_check(left_hand.visible and right_hand.visible, "tracked gloves show, " + tag)
		var camera: Node3D = _rig.get_node("Camera")
		_check(camera.transform.is_equal_approx(got_head), "the camera is on the head, " + tag)
	_check(_game.tick_count() - start == 5, "five ticks in five frames")


func _hands_hide_untracked() -> void:
	var hand_at := Transform3D(Basis.IDENTITY, Vector3(0.2, 1.1, -0.3))
	var aim := Basis(Vector3.UP, 0.5)
	_rig.script_poses([{"left": {"transform": hand_at, "aim": aim}}])
	await _frames(2)
	_rig.script_poses([{"left": {"tracked": false, "transform": Transform3D.IDENTITY}}])
	await _frames(2)
	var left_hand: Node3D = _rig.get_node("LeftHand")
	_check(not left_hand.visible, "an untracked hand hides")
	_check(left_hand.transform.is_equal_approx(hand_at), "an untracked hand stays where it was last seen")
	_check(not _game.snapshot()["left"]["tracked"], "the snapshot says the hand is untracked")
	var kept: Transform3D = _game.snapshot()["left"]["transform"]
	_check(kept.is_equal_approx(hand_at), "the snapshot keeps the untracked hand's last transform")
	var kept_left: Dictionary = _game.snapshot()["left"]
	_check(kept_left.get("aim") == aim, "and its last aim, so a held gun doesn't snap")
	_rig.script_poses([{"left": {"transform": hand_at}}])
	await _frames(2)
	_check(left_hand.visible, "a hand tracked again shows")


func _untracked_releases() -> void:
	var held := {"trigger": 1.0, "trigger_pressed": true, "grip": 1.0, "grip_pressed": true}
	var dropped := held.duplicate()
	dropped["tracked"] = false
	_rig.script_poses([{"left": held, "right": held}, {"left": dropped, "right": held}])
	await _frames(3)
	var left: Dictionary = _game.snapshot()["left"]
	var right: Dictionary = _game.snapshot()["right"]
	_check(not left["tracked"], "the dropped hand is untracked")
	_check(not left["trigger_pressed"] and not left["grip_pressed"], "an untracked hand's buttons are released")
	_check_near(left["trigger"], 0.0, TOLERANCE, "an untracked hand's trigger reads 0")
	_check_near(left["grip"], 0.0, TOLERANCE, "an untracked hand's grip reads 0")
	_check(right["trigger_pressed"] and right["grip_pressed"], "the tracked hand still holds")


func _scripted_defaults() -> void:
	_rig.script_poses([{}])
	await _frames(2)
	_check(_game.snapshot()["head_tracked"], "a scripted head is tracked by default")
	var cases := [[0.4, false], [0.5, true], [0.6, true], [0.49, false]]
	for case: Array in cases:
		var value: float = case[0]
		_rig.script_poses([{"head_tracked": false, "left": {"grip": value, "trigger": value}}])
		await _frames(2)
		var got := _game.snapshot()
		_check(not got["head_tracked"], "a scripted head can be untracked")
		var tag := "at %s" % value
		_check(got["left"]["grip_pressed"] == case[1], "the grip's button follows the threshold " + tag)
		_check(got["left"]["trigger_pressed"] == case[1], "the trigger's button follows the threshold " + tag)
		_check_near(got["left"]["grip"], value, TOLERANCE, "the grip's value " + tag)


func _flat() -> void:
	_rig.script_poses([])
	_check(_rig.source_name() == "flat", "an empty script goes back to the flat rig")
	_rig.drive_flat({})
	await _frames(2)
	var rest := _game.snapshot()
	var head: Transform3D = rest["head"]
	_check_near(head.origin.y, 1.7, TOLERANCE, "the flat head stands at 1.7 m")
	var right_rest: Vector3 = head.affine_inverse() * (rest["right"]["transform"] as Transform3D).origin
	_check(right_rest.z < -0.3 and right_rest.x > 0.1, "the right hand rests ahead and to the right")

	# W walks forward (-Z at the start) at 1.2 m/s.
	_rig.drive_flat({"walk": Vector2(0, 1)})
	var ticks := _game.tick_count()
	await _frames(10)
	var walked := _game.tick_count() - ticks
	var moved: Vector3 = (_game.snapshot()["head"] as Transform3D).origin - head.origin
	_check_near(moved.z, -1.2 * DT * walked, 1e-3, "W walks forward")
	_check_near(moved.x, 0.0, TOLERANCE, "W does not walk sideways")
	# The play space holds the head within a metre of the start.
	await _frames(120)
	_check_near((_game.snapshot()["head"] as Transform3D).origin.z, -1.0, TOLERANCE, "the play space stops the head")

	# A punch moves the right hand ahead at 4 m/s, and not the left.
	_rig.drive_flat({"punch_right": true, "trigger_right": true, "grip_left": true})
	await _frames(2)
	var before := _game.snapshot()
	ticks = _game.tick_count()
	await _frames(3)
	var after := _game.snapshot()
	var punched := _game.tick_count() - ticks
	var right_moved := _hand_in_head(after, "right") - _hand_in_head(before, "right")
	var left_moved := _hand_in_head(after, "left") - _hand_in_head(before, "left")
	_check_near(right_moved.z, -4.0 * DT * punched, 1e-3, "Z/X punches the hand ahead at 4 m/s")
	_check_near(left_moved.length(), 0.0, TOLERANCE, "the other hand stays")
	_check(after["right"]["trigger_pressed"] and not after["left"]["trigger_pressed"], "the right trigger alone")
	_check(after["left"]["grip_pressed"] and not after["right"]["grip_pressed"], "the left grip alone")
	await _frames(30)
	var reach := _hand_in_head(_game.snapshot(), "right").z - right_rest.z
	_check_near(reach, -0.3, 1e-3, "a punch reaches 0.3 m")

	# Looking turns the head, and the hands with it.
	_rig.drive_flat({"look": Vector2(0.01, 0)})
	await _frames(20)
	var turned: Transform3D = _game.snapshot()["head"]
	_check((turned.basis * Vector3.FORWARD).x > 0.0, "looking right turns the view right")
	var right_turned := _hand_in_head(_game.snapshot(), "right")
	_check(right_turned.is_equal_approx(right_rest), "the hands turn with the view")
	_rig.drive_flat({})


## Each flat binding, from the start pose (reset_flat()).
func _flat_bindings() -> void:
	# C crouches at 2.5 m/s to 1.15 m, and back up on release.
	var ticks := await _drive_from_start({"crouch": true}, 4)
	_check_near(_head().origin.y, 1.7 - 2.5 * DT * ticks, 1e-3, "C crouches at 2.5 m/s")
	await _frames(60)
	_check_near(_head().origin.y, 1.15, TOLERANCE, "a crouch goes down to 1.15 m")
	_rig.drive_flat({"walk": Vector2.ZERO})
	await _frames(60)
	_check_near(_head().origin.y, 1.7, TOLERANCE, "standing up again")

	# Space raises both hands 0.2 m, at 4 m/s.
	ticks = await _drive_from_start({"raise": true}, 3)
	for side: String in ["left", "right"]:
		_check_near(_hand(side).y, REST_Y + 4.0 * DT * ticks, 1e-3, "Space raises the %s hand at 4 m/s" % side)
	await _frames(30)
	for side: String in ["left", "right"]:
		_check_near(_hand(side).y, REST_Y + 0.2, 1e-3, "Space raises the %s hand 0.2 m" % side)

	# The arrows move both hands at 0.5 m/s, at most 0.3 m.
	ticks = await _drive_from_start({"nudge": Vector2(1, 1)}, 5)
	for side: String in ["left", "right"]:
		var rest_x := -REST_X if side == "left" else REST_X
		_check_near(_hand(side).x, rest_x + 0.5 * DT * ticks, 1e-3, "→ moves the %s hand right at 0.5 m/s" % side)
		_check_near(_hand(side).y, REST_Y + 0.5 * DT * ticks, 1e-3, "↑ moves the %s hand up at 0.5 m/s" % side)
	await _frames(120)
	_check_near(_hand("right").x, REST_X + 0.3, 1e-3, "the arrows move the hands 0.3 m at most")

	# Mouse y tilts the view down; the tilt stops short of straight down; the hands point with it.
	await _drive_from_start({"look": Vector2(0, 0.1)}, 1)
	_check((_head().basis * Vector3.FORWARD).y < -0.05, "moving the mouse down tilts the view down")
	await _frames(40)
	_check_near((_head().basis * Vector3.FORWARD).y, -sin(1.45), 1e-3, "the tilt stops at 1.45 rad")
	_rig.drive_flat({"look": Vector2(0.3, -0.05)})
	await _frames(3)
	var view := _head().basis
	for side: String in ["left", "right"]:
		var hand: Transform3D = _game.snapshot()[side]["transform"]
		_check(hand.basis.is_equal_approx(view), "the %s hand points where the view does" % side)

	# W walks the way the view faces, after turning too; diagonals are not faster.
	await _drive_from_start({"look": Vector2(0.7, 0)}, 1)
	var start := _head().origin
	var facing := _head().basis * Vector3.FORWARD
	_rig.drive_flat({"walk": Vector2(0, 1)})
	ticks = _game.tick_count()
	await _frames(10)
	ticks = _game.tick_count() - ticks
	var moved := _head().origin - start
	var expected := Vector3(facing.x, 0, facing.z).normalized() * 1.2 * DT * ticks
	_check(moved.is_equal_approx(expected), "W walks the way the view faces (%s, expected %s)" % [moved, expected])
	ticks = await _drive_from_start({"walk": Vector2(1, 1)}, 10)
	moved = _head().origin - Vector3(0, 1.7, 0)
	_check_near(moved.length(), 1.2 * DT * ticks, 1e-3, "a diagonal walks at 1.2 m/s, not faster")
	_check_near(moved.x, -moved.z, 1e-3, "W+D walks forward and right alike")
	_rig.drive_flat({})


const REST_X := 0.18
const REST_Y := -0.25


## Resets the flat rig, drives it with `controls` for `frames` frames and returns the ticks run.
func _drive_from_start(controls: Dictionary, frames: int) -> int:
	_rig.reset_flat()
	_rig.drive_flat(controls)
	var ticks := _game.tick_count()
	await _frames(frames)
	return _game.tick_count() - ticks


func _head() -> Transform3D:
	return _game.snapshot()["head"]


## Where `side`'s hand is in the head's space now.
func _hand(side: String) -> Vector3:
	return _hand_in_head(_game.snapshot(), side)


func _demo() -> void:
	_rig.script_demo()
	_check(_rig.source_name() == "demo", "the rig plays the sway")
	await _frames(1)
	var first: Transform3D = _game.snapshot()["right"]["transform"]
	await _frames(10)
	var later: Transform3D = _game.snapshot()["right"]["transform"]
	_check(not first.is_equal_approx(later), "the sway moves the hands")
	_rig.script_poses([])


## Where `side`'s hand is in `snapshot`, in the head's space.
func _hand_in_head(snapshot: Dictionary, side: String) -> Vector3:
	var head: Transform3D = snapshot["head"]
	var hand: Transform3D = snapshot[side]["transform"]
	return head.affine_inverse() * hand.origin


## Trackers as Godot's OpenXR module makes them: it renames the action map's `grip_pose` and
## `aim_pose` to `grip` and `aim` on the tracker (openxr_interface.cpp, create_action), and keeps the
## other actions' names.
func _controllers() -> void:
	var sides := {"left": &"left_hand", "right": &"right_hand"}
	for side: String in sides:
		var tracker := XRControllerTracker.new()
		tracker.name = sides[side]
		XRServer.add_tracker(tracker)
		_check(not _rig.read_trackers()[side]["tracked"], "the %s controller is untracked without a pose" % side)
		var grip := Transform3D(Basis(Vector3.RIGHT, 0.3), Vector3(0.2, 1.1, -0.4))
		var aim := Transform3D(Basis(Vector3.RIGHT, -0.7), Vector3(0.2, 1.1, -0.5))
		var sure := XRPose.XR_TRACKING_CONFIDENCE_HIGH
		tracker.set_pose(&"grip", grip, Vector3.ZERO, Vector3.ZERO, sure)
		tracker.set_pose(&"aim", aim, Vector3.ZERO, Vector3.ZERO, sure)
		tracker.set_input(&"trigger", 0.75)
		tracker.set_input(&"trigger_click", true)
		tracker.set_input(&"grip", 0.5)
		tracker.set_input(&"grip_click", true)
		tracker.set_input(&"ax_button", true)
		var hand: Dictionary = _rig.read_trackers()[side]
		_check(hand["tracked"], "the %s controller is tracked" % side)
		var at: Transform3D = hand["transform"]
		_check(at.is_equal_approx(grip), "the %s hand is at the grip pose" % side)
		var points: Basis = hand.get("aim", Basis.IDENTITY)
		_check(points.is_equal_approx(aim.basis), "the %s hand points by the aim pose" % side)
		_check_near(hand["trigger"], 0.75, TOLERANCE, "the %s controller's trigger" % side)
		_check_near(hand["grip"], 0.5, TOLERANCE, "the %s controller's grip" % side)
		_check(hand["trigger_pressed"] and hand["grip_pressed"], "the %s controller's buttons" % side)
		_check(hand["eject"], "the %s controller's A or X drops the magazine" % side)
		XRServer.remove_tracker(tracker)
