extends TestSuite
## The main scene: it loads with a player rig on the flat path (no OpenXR off Android), ticks
## exactly once per frame at 1/120 s, and connects the XR session's signals once however often the
## rig enters the tree.

const FRAMES := 30
const DESKTOP_TICK_USEC := 8333
## The OpenXR session's signals the rig listens to, each connected once while it is in the tree.
const SESSION_SIGNALS: Array[String] = [
	"session_begun",
	"refresh_rate_changed",
	"session_focussed",
	"session_visible",
	"session_synchronized",
	"session_stopping",
	"session_loss_pending",
]


func run() -> void:
	var scene: PackedScene = load("res://main.tscn")
	var game: GameRoot = scene.instantiate()
	var openxr := XRServer.find_interface("OpenXR")
	var connections_before := _session_connections(openxr)
	root.add_child(game)

	var rig := game.rig()
	_check(rig != null, "the main scene has a player rig")
	_check(rig is XROrigin3D, "the rig is an XR origin")
	_check(rig.get_node_or_null("Camera") is XRCamera3D, "the rig has an XR camera")
	_check(rig.get_node_or_null("LeftHand") is Node3D, "the rig has a left hand")
	_check(rig.get_node_or_null("RightHand") is Node3D, "the rig has a right hand")
	# OpenXR is on for Android only (project.godot [xr]), so here the scene stays on the window.
	_check(openxr == null or not openxr.is_initialized(), "OpenXR does not start off Android")
	_check(not game.uses_xr(), "the viewport stays off the headset without OpenXR")
	_check(not rig.uses_xr(), "the rig does not read a headset without OpenXR")
	_check(rig.source_name() == "flat", "the rig falls back to the flat rig")
	_check(ProjectSettings.get_setting("physics/common/physics_ticks_per_second") == 120, "physics ticks at 120 Hz")

	var ticks := game.tick_count()
	var frame := Engine.get_process_frames()
	await _frames(FRAMES)
	_check(game.tick_count() - ticks == FRAMES, "one tick per frame (%d ticks)" % (game.tick_count() - ticks))
	_check(Engine.get_process_frames() - frame == FRAMES, "the frames passed")
	_check(game.tick_usec() == DESKTOP_TICK_USEC, "a desktop tick is 1/120 s")
	var counts := game.frame_counts()
	_check(int(counts["frames"]) >= FRAMES - 1, "the frames are counted (%d)" % counts["frames"])
	_check(counts["ticks"] == counts["frames"], "as many ticks as frames counted")
	_check(counts["frames_without_tick"] == 0, "no frame without a tick")
	_check(counts["frames_with_extra_ticks"] == 0, "no frame with two ticks")

	# The counter goes by Godot's frame numbers, not by its own calls: frames in which the root did
	# not tick (here, with processing paused) are counted as frames without a tick.
	game.set_process(false)
	await _frames(3)
	game.set_process(true)
	await _frames(2)
	counts = game.frame_counts()
	_check(counts["frames_without_tick"] == 3, "frames without a tick are counted (%d)" % counts["frames_without_tick"])
	_check(counts["frames_with_extra_ticks"] == 0, "and none with two")

	if openxr != null:
		# The session's signals reach the rig (emitted here by hand: OpenXR never starts off
		# Android). Without focus no tick runs and the frames are counted apart, not as frames
		# without a tick; with focus again ticks go on.
		var unfocused_before: int = counts["unfocused_frames"]
		var without_before: int = counts["frames_without_tick"]
		openxr.emit_signal("session_visible")
		_check(rig.holds_ticks(), "a session without focus holds the ticks")
		ticks = game.tick_count()
		await _frames(4)
		_check(game.tick_count() == ticks, "no tick while the session has no focus")
		openxr.emit_signal("session_focussed")
		_check(not rig.holds_ticks(), "a focused session lets the ticks run")
		await _frames(3)
		_check(game.tick_count() - ticks == 3, "ticks go on with focus")
		counts = game.frame_counts()
		_check(int(counts["unfocused_frames"]) - unfocused_before == 4, "the frames without focus are counted")
		_check(counts["frames_without_tick"] == without_before, "and not as frames without a tick")
		_check(counts["frames_with_extra_ticks"] == 0, "nor as frames with two")
		for signal_name: String in ["session_synchronized", "session_stopping", "session_loss_pending"]:
			openxr.emit_signal("session_focussed")
			openxr.emit_signal(signal_name)
			_check(rig.holds_ticks(), signal_name + " holds the ticks")
		openxr.emit_signal("session_focussed")
		# The refresh rate is cached from the session's signal, not read every tick.
		openxr.emit_signal("refresh_rate_changed", 90.0)
		_check_near(rig.refresh_rate(), 90.0, 0.001, "the rig caches the refresh rate")
		openxr.emit_signal("refresh_rate_changed", 120.0)
		_check_near(rig.refresh_rate(), 120.0, 0.001, "and follows its changes")
		_check(game.tick_usec() == DESKTOP_TICK_USEC, "the desktop tick stays 1/120 s")
		# session_begun caches the rate the interface reports then (0 here: never initialized).
		openxr.emit_signal("session_begun")
		_check_near(
			rig.refresh_rate(),
			(openxr as OpenXRInterface).get_display_refresh_rate(),
			0.001,
			"session_begun caches the rate"
		)
		openxr.emit_signal("refresh_rate_changed", 120.0)
		_check(
			not PlayerRig.holds_ticks_in_state(OpenXRInterface.SESSION_STATE_FOCUSED), "a focused session runs ticks"
		)
		for state: int in [
			OpenXRInterface.SESSION_STATE_SYNCHRONIZED,
			OpenXRInterface.SESSION_STATE_VISIBLE,
			OpenXRInterface.SESSION_STATE_STOPPING,
			OpenXRInterface.SESSION_STATE_UNKNOWN,
		]:
			_check(PlayerRig.holds_ticks_in_state(state), "session state %d holds ticks" % state)

		await _display_steps(game, rig, openxr)

		_check(
			_session_connections(openxr) == connections_before + SESSION_SIGNALS.size(),
			"the rig connects each session signal once"
		)
		root.remove_child(game)
		_check(_session_connections(openxr) == connections_before, "leaving the tree disconnects it")
		root.add_child(game)
		_check(
			_session_connections(openxr) == connections_before + SESSION_SIGNALS.size(),
			"entering again connects it once"
		)
		ticks = game.tick_count()
		await _frames(2)
		_check(game.tick_count() - ticks == 2, "ticks go on after re-entering")

	root.remove_child(game)
	game.free()
	_check(_session_connections(openxr) == connections_before, "a freed rig leaves no connection")


## A tick covers the display time's step: one period on time, two after a late frame, at most
## four, none when stalled; after a hold the first tick is one period again. The display time is
## injected (the headset's otherwise); the period is the desktop's 1/120 s.
func _display_steps(game: GameRoot, rig: PlayerRig, openxr: XRInterface) -> void:
	var period := DESKTOP_TICK_USEC * 1000
	var t := 1_000_000_000
	var steps := [[1, DESKTOP_TICK_USEC], [1, DESKTOP_TICK_USEC], [2, 2 * DESKTOP_TICK_USEC], [0, 0]]
	steps.append_array([[1, DESKTOP_TICK_USEC], [3, 3 * DESKTOP_TICK_USEC], [9, 4 * DESKTOP_TICK_USEC]])
	rig.inject_display_time(t)
	await _frames(1)
	_check(game.tick_usec() == DESKTOP_TICK_USEC, "the first timed tick is one period")
	for step: Array in steps:
		t += int(step[0]) * period
		rig.inject_display_time(t)
		await _frames(1)
		_check(
			game.tick_usec() == step[1],
			"a display step of %d periods ticks %d µs (got %d)" % [step[0], step[1], game.tick_usec()]
		)
	openxr.emit_signal("session_visible")
	await _frames(2)
	openxr.emit_signal("session_focussed")
	t += 30 * period
	rig.inject_display_time(t)
	await _frames(1)
	_check(game.tick_usec() == DESKTOP_TICK_USEC, "after a hold the first tick is one period")
	t += period
	rig.inject_display_time(t)
	await _frames(1)
	_check(game.tick_usec() == DESKTOP_TICK_USEC, "and the next follows the display again")
	rig.clear_display_time()
	await _frames(1)
	_check(game.tick_usec() == DESKTOP_TICK_USEC, "without a display time a tick is one period")


func _session_connections(openxr: XRInterface) -> int:
	if openxr == null:
		return 0
	var total := 0
	for signal_name in SESSION_SIGNALS:
		total += openxr.get_signal_connection_list(signal_name).size()
	return total
