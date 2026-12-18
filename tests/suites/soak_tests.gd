extends TestSuite
## The soak's schedules and display switches (native/godot/src/game_root.rs, game_world.rs,
## game_core::soak, game_core::stress): the bot soak plays the arena through and restarts it in
## place, the camera at the bot's eyes, every row carrying the level's phase (`ph`); the stress soak
## swaps in the stress level (twelve enemies, the bullets topped up to 300, a kill every half second)
## and makes no node once it plays; a soak's display switches reach the viewport, the soak line and
## a setup line after it; a flag file carries them too; and the headset's rig placement turns and
## shifts the rig so the headset sees from the scripted eyes. Files go to a folder of this run's own
## under user://, removed afterwards.

const EYES := Vector3(0, 1.6, 0)

var _dir := "user://test_soak_%d" % OS.get_process_id()


func run() -> void:
	_empty_dir()
	await _bot_soak()
	await _stress_soak()
	await _flag_switches()
	_rig_placement()
	_empty_dir()
	DirAccess.remove_absolute(_dir)


func _load() -> GameRoot:
	var scene: PackedScene = load("res://main.tscn")
	var game: GameRoot = scene.instantiate()
	root.add_child(game)
	await _frames(1)
	game.set_soak_quits(false)
	return game


func _unload(game: GameRoot) -> void:
	game.stop_frame_stream()
	root.remove_child(game)
	game.free()


## The bot soak: the bot plays the level to Won, grabs the start object and plays on; the rows'
## phases run start, wave 1, 2, 3, won, then wave 1 again.
func _bot_soak() -> void:
	var game := await _load()
	var world := game.world()
	var path := game.start_frame_stream(_dir)
	_check(game.start_soak(30, "bot"), "a bot soak starts")
	_check(world.uses_bot() and not world.uses_stress(), "the bot plays")
	var frames := 0
	var won := false
	while frames < 3000:
		await _frames(1)
		frames += 1
		won = won or world.phase() == "won"
		if won and world.phase() == "playing":
			break
	_check(won and world.phase() == "playing", "it won and played on after %d frames" % frames)
	_check(world.event_count("Restarted") == 1, "restarted in place once")
	var camera: Node3D = game.rig().get_node("Camera")
	_check(camera.position.is_equal_approx(EYES), "the camera at the bot's eyes: %s" % camera.position)
	game.stop_frame_stream()
	var phases: Array[int] = []
	for line: Dictionary in _lines(path):
		if line.has("kind"):
			continue
		_check(line.has("ph"), "every row has its phase")
		var ph := int(line.get("ph", -1))
		if phases.is_empty() or phases[-1] != ph:
			phases.append(ph)
	_check(phases == [0, 1, 2, 3, 10, 1], "the phases in order: %s" % [phases])
	_unload(game)


## The stress soak: the stress level at the caps, its display switches applied, no node made once
## it plays.
func _stress_soak() -> void:
	var game := await _load()
	var world := game.world()
	var viewport := game.get_viewport()
	var path := game.start_frame_stream(_dir)
	# What Mobile needs to foveate; a headless run only records it.
	viewport.vrs_mode = Viewport.VRS_XR
	var switches := "stress,msaa=4,render_scale=1.5,foveation=2,foveation_dynamic=0"
	_check(game.start_soak(4, switches), "a stress soak starts")
	_check(world.uses_stress() and not world.uses_bot(), "the stress schedule plays")
	_check(world.enemy_count() == 12, "the stress level's twelve enemies")
	_check(viewport.msaa_3d == Viewport.MSAA_4X, "MSAA 4x on the viewport")
	_check(is_equal_approx(viewport.scaling_3d_scale, 1.5), "the render scale on the viewport")
	while world.warming():
		await _frames(1)
	# The stress level's views replaced the arena's, the flash on the camera included. Counted by
	# kind: Godot renames a leftover's twin, so its name wouldn't show it.
	var camera := game.rig().get_node("Camera")
	var on_camera := camera.get_children().filter(func(n: Node) -> bool: return n is MeshInstance3D)
	_check(on_camera.size() == 1, "one death flash on the camera after the level changed (%d)" % on_camera.size())
	_check(world.get_child_count() == 1, "one set of views (%d)" % world.get_child_count())
	var nodes := root.get_tree().get_node_count()
	await _frames(3 * 120)
	_check(world.phase() == "playing", "it plays on")
	_check(world.live_bullets() >= 294, "the bullets kept near 300 (%d)" % world.live_bullets())
	_check(world.enemies_shown() >= 9, "nine or more enemies shown (%d)" % world.enemies_shown())
	_check(world.event_count("EnemyKilled") >= 2, "kills from 2 s on (%d)" % world.event_count("EnemyKilled"))
	_check(world.event_count("PlayerKilled") == 0, "the player can't die")
	_check(root.get_tree().get_node_count() == nodes, "no node made in play")
	while not game.soak_finished():
		await _frames(1)
	game.stop_frame_stream()
	var lines := _lines(path)
	var soak_at := lines.find_custom(func(line: Dictionary) -> bool: return line.get("kind") == "soak")
	_check(soak_at >= 0, "a soak line")
	if soak_at >= 0:
		var soak: Dictionary = lines[soak_at]
		_check(soak.get("schedule") == "stress", "for the stress schedule")
		_check(
			soak.get("msaa") == 4.0 and soak.get("render_scale") == 1.5 and soak.get("foveation") == 2.0,
			"with its switches: %s" % soak
		)
		_check(soak.get("foveation_dynamic") == false, "dynamic foveation off")
		var setup: Dictionary = lines[soak_at + 1] if lines.size() > soak_at + 1 else {}
		_check(setup.get("kind") == "setup", "a setup line after it")
		_check(setup.get("msaa") == 4.0 and setup.get("render_scale") == 1.5, "saying what the display has: %s" % setup)
	var first: Dictionary = lines[0]
	_check(first.get("vrs_mode") == "disabled", "the first setup line has the vrs mode it started in: %s" % first)
	if soak_at >= 0:
		var after: Dictionary = lines[soak_at + 1]
		_check(after.get("vrs_mode") == "xr", "the one after the soak line the viewport's own: %s" % after)
	var playing := lines.filter(func(line: Dictionary) -> bool: return not line.has("kind") and line.get("ph") == 1.0)
	_check(playing.size() >= 3 * 120, "its rows in wave 1 (%d)" % playing.size())
	viewport.msaa_3d = Viewport.MSAA_DISABLED
	viewport.scaling_3d_scale = 1.0
	viewport.vrs_mode = Viewport.VRS_DISABLED
	_unload(game)


## A flag file carries the display switches; the schedule defaults to the bot's.
func _flag_switches() -> void:
	var game := await _load()
	var flag := _dir + "/soak.json"
	game.start_frame_stream(_dir)
	_write(flag, '{"seconds": 2, "msaa": 2, "foveation": 1}')
	_check(game.read_soak_flag(flag), "a flag with switches starts a soak")
	_check(game.world().uses_bot(), "the bot's, by default")
	_check(game.get_viewport().msaa_3d == Viewport.MSAA_2X, "its MSAA applied")
	var path := game.frame_stream_path()
	game.stop_frame_stream()
	var soak := _lines(path).filter(func(line: Dictionary) -> bool: return line.get("kind") == "soak")
	var started: Dictionary = soak[0] if soak.size() == 1 else {}
	_check(started.get("schedule") == "bot" and started.get("msaa") == 2.0, "the soak line: %s" % started)
	_check(started.get("foveation") == 1.0 and not started.has("render_scale"), "only the switches given")
	_write(flag, '{"seconds": 2, "msaa": 3}')
	_check(not game.read_soak_flag(flag), "a bad switch starts nothing")
	game.get_viewport().msaa_3d = Viewport.MSAA_DISABLED
	_unload(game)


## On the headset the rig moves so the headset, wherever it lies, sees from the scripted eyes
## looking along -z, keeping its own pitch.
func _rig_placement() -> void:
	var pitch := Basis(Vector3.RIGHT, -0.3)
	for yaw: float in [0.0, 1.2, -2.5, PI]:
		var hmd := Transform3D(Basis(Vector3.UP, yaw) * pitch, Vector3(0.4, 1.1, -0.7))
		var head := Transform3D(Basis.IDENTITY, EYES)
		var origin := PlayerRig.xr_origin_for(hmd, head)
		var seen := origin * hmd
		_check(seen.origin.is_equal_approx(EYES), "yaw %s: the headset at the eyes: %s" % [yaw, seen.origin])
		var forward := -seen.basis.z
		_check(absf(forward.x) < 1e-4 and forward.z < 0.0, "yaw %s: looking along -z: %s" % [yaw, forward])
		_check(is_equal_approx(forward.y, (-(pitch.z)).y), "yaw %s: its own pitch kept" % yaw)
	var turned := Transform3D(Basis(Vector3.UP, 0.5), EYES)
	var placed := PlayerRig.xr_origin_for(Transform3D.IDENTITY, turned)
	_check(placed.basis.is_equal_approx(turned.basis), "looking along the head's own heading")


## The JSON lines of `path`, each a Dictionary.
func _lines(path: String) -> Array:
	var lines := []
	for line in FileAccess.get_file_as_string(path).split("\n", false):
		var parsed: Variant = JSON.parse_string(line)
		if parsed is Dictionary:
			lines.append(parsed)
	return lines


func _write(path: String, text: String) -> void:
	var file := FileAccess.open(path, FileAccess.WRITE)
	file.store_string(text)
	file.close()


func _empty_dir() -> void:
	var dir := DirAccess.open("user://")
	if not dir.dir_exists(_dir.trim_prefix("user://")):
		dir.make_dir(_dir.trim_prefix("user://"))
		return
	for file in DirAccess.get_files_at(_dir):
		DirAccess.remove_absolute(_dir + "/" + file)
