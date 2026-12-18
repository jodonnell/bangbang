extends TestSuite
## The frame stream and the soak hook (native/godot/src/recorder.rs, frame_stream.rs, game_root.rs):
## off unless started; once started, a setup line, then one row a frame whose display steps, tick
## lengths and focus follow the frames played (display times injected, focus by the session's
## signals); the file is complete once the stream stops. A soak plays the rig's sway for its
## display time (by the display's steps where it has display times), writes its start and end lines
## and finishes on the frame its time is up; a flag file starts one and is deleted. A change of the
## display's refresh rate writes a new setup line. Files go to a folder of this run's own under user:// (other
## checkouts share it), removed afterwards.

const PERIOD_USEC := 8333
const STAGE_KEYS: Array[String] = ["gt", "pr", "dr", "rc", "rg"]
## [display step in refreshes, focused]: a step of 0 is stalled, 2 and 3 late.
const PLAN: Array = [[1, true], [1, true], [2, true], [0, true], [3, true], [1, false], [1, false], [1, true]]

var _dir := "user://test_frame_stream_%d" % OS.get_process_id()


func run() -> void:
	_empty_dir()
	var scene: PackedScene = load("res://main.tscn")
	var game: GameRoot = scene.instantiate()
	root.add_child(game)
	await _frames(1)
	_check(game.frame_stream_path() == "", "no stream in a headless run unless started")
	_check(game.frame_stream_stats().is_empty(), "no stream, no stats")

	await _stream(game)
	await _soak(game)
	await _soak_steps(game)
	_soak_flag(game)
	await _setup_change(game)

	root.remove_child(game)
	game.free()
	_empty_dir()
	DirAccess.remove_absolute(_dir)


## One row a frame, its display step, tick and focus as played.
func _stream(game: GameRoot) -> void:
	var rig := game.rig()
	var openxr := XRServer.find_interface("OpenXR")
	var path := game.start_frame_stream(_dir)
	_check(
		path.begins_with(ProjectSettings.globalize_path(_dir) + "/stream_"), "the stream goes to its folder: " + path
	)
	_check(path.ends_with(".jsonl"), "as JSON Lines")
	_check(game.start_frame_stream(_dir) == path, "starting it again keeps the running stream")
	_check(game.frame_stream_path() == path, "the running stream's path")
	var period := PERIOD_USEC * 1000
	var t := 2_000_000_000
	rig.inject_display_time(t)
	# The suite runs at the start of a frame, before the nodes process: the stream's first row is
	# this frame's.
	var first_frame := Engine.get_process_frames()
	await _frames(1)
	for step: Array in PLAN:
		if openxr != null:
			openxr.emit_signal("session_focussed" if step[1] else "session_visible")
		t += int(step[0]) * period
		rig.inject_display_time(t)
		await _frames(1)
	rig.clear_display_time()
	await _frames(1)
	var stats := game.frame_stream_stats()
	_check(stats["rows"] == PLAN.size() + 2, "a row a frame (%d)" % stats["rows"])
	_check(stats["dropped"] == 0, "none dropped")
	_check(int(stats["cost_mean_ns"]) > 0 and int(stats["cost_max_ns"]) >= int(stats["cost_mean_ns"]), "its cost kept")
	_check(game.stop_frame_stream() == path, "stopping returns the file")
	_check(game.frame_stream_path() == "", "and the stream is off")
	_check(game.stop_frame_stream() == "", "stopping twice does nothing")

	var lines := _lines(path)
	_check(lines.size() == PLAN.size() + 3, "a setup line and a row a frame (%d lines)" % lines.size())
	if lines.size() != PLAN.size() + 3:
		return
	var setup: Dictionary = lines[0]
	_check(setup.get("kind") == "setup" and setup.get("format") == 1.0, "the setup line comes first")
	_check(setup.get("stages") == STAGE_KEYS, "it names the stages")
	_check(setup.get("xr") == false and setup.get("refresh_hz") == 120.0, "the display: no XR, 120 Hz")
	for key: String in ["build", "engine", "renderer", "device"]:
		_check(str(setup.get(key, "")) != "", "it names the " + key)
	_check(str(setup.get("build")).begins_with("game_godot "), "the build is the extension's")
	var rows := lines.slice(1)
	var first: Dictionary = rows[0]
	_check(first.get("f") == float(first_frame), "the first row is this frame (%s)" % first.get("f"))
	_check(not first.has("st") and first.get("pd") == 0.0, "it has a display time but no step")
	_check(not first.has("gt"), "nor stages: they are the frame before's")
	for i in range(1, rows.size()):
		var row: Dictionary = rows[i]
		_check(row.get("f") == float(first_frame + i), "rows follow the frames (row %d)" % i)
		_check(float(row.get("rd")) >= float((rows[i - 1] as Dictionary).get("rd")), "rd does not go back (row %d)" % i)
		for key: String in STAGE_KEYS:
			_check(row.has(key) and float(row[key]) >= 0.0, "row %d has stage %s" % [i, key])
	var held_before := false
	for i in range(PLAN.size()):
		var row: Dictionary = rows[i + 1]
		var steps: int = PLAN[i][0]
		var focused: bool = PLAN[i][1]
		_check(row.get("st") == float(steps), "row %d steps %d refreshes (got %s)" % [i + 1, steps, row.get("st")])
		if openxr == null:
			continue
		_check(row.get("fo") == (1.0 if focused else 2.0), "row %d's focus" % [i + 1])
		var tick := 0
		if focused:
			tick = PERIOD_USEC if held_before else mini(steps, 4) * PERIOD_USEC
		_check(row.get("tk") == float(tick), "row %d ticks %d µs (got %s)" % [i + 1, tick, row.get("tk")])
		held_before = not focused
	var last: Dictionary = rows[rows.size() - 1]
	_check(not last.has("st") and not last.has("pd"), "without a display time, no step")
	_check(last.get("tk") == float(PERIOD_USEC), "and a tick of one period")


## A soak of 1 s plays the sway for 121 frames of 1/120 s, then writes its end line.
func _soak(game: GameRoot) -> void:
	var rig := game.rig()
	game.set_soak_quits(false)
	var path := game.start_frame_stream(_dir)
	_check(game.start_soak(1, "demo"), "a soak starts")
	_check(game.soak_running() and not game.soak_finished(), "and runs")
	_check(rig.source_name() == "demo", "the rig plays the sway")
	_check(not game.start_soak(1, ""), "not two at once")
	await _frames(120)
	_check(game.soak_running(), "1 s is not up after 120 frames")
	await _frames(1)
	_check(game.soak_finished() and not game.soak_running(), "and is on the 121st")
	_check(game.frame_stream_path() == path, "a soak that does not quit leaves the stream running")
	game.stop_frame_stream()
	var lines := _lines(path)
	var soak := lines.filter(func(line: Dictionary) -> bool: return line.get("kind") == "soak")
	var ends := lines.filter(func(line: Dictionary) -> bool: return line.get("kind") == "end")
	var started: Dictionary = soak[0] if soak.size() == 1 else {}
	_check(started.get("schedule") == "demo" and started.get("seconds") == 1.0, "a soak line")
	_check(ends.size() == 1, "one end line")
	if ends.size() == 1:
		var end: Dictionary = ends[0]
		_check(end.get("frames") == 121.0 and end.get("ticks") == 121.0, "the end line counts the soak's frames")
		_check(end.get("untimed") == 121.0 and end.get("late") == 0.0, "untimed without a display time")
		_check(end.get("elapsed_us") == 121.0 * PERIOD_USEC, "its display time")
		_check(end.get("dropped_rows") == 0.0, "no rows dropped")
	var rows := lines.filter(func(line: Dictionary) -> bool: return not line.has("kind"))
	_check(rows.size() >= 121, "the soak's frames streamed")
	_check(not game.start_soak(0, ""), "a soak of 0 s is refused")
	_check(not game.start_soak(5, "nonesuch"), "an unknown schedule is refused")


## With display times, a soak's clock counts the display's refreshes, not frames: 1 s at two
## refreshes a frame is up on the 61st frame (122 periods).
func _soak_steps(game: GameRoot) -> void:
	var rig := game.rig()
	var path := game.start_frame_stream(_dir)
	var period := PERIOD_USEC * 1000
	var t := 9_000_000_000
	rig.inject_display_time(t)
	await _frames(1)
	_check(game.start_soak(1, "demo"), "a soak with display times starts")
	for i in range(60):
		t += 2 * period
		rig.inject_display_time(t)
		await _frames(1)
	_check(game.soak_running(), "1 s is not up after 60 frames of two refreshes")
	t += 2 * period
	rig.inject_display_time(t)
	await _frames(1)
	_check(game.soak_finished(), "and is on the 61st")
	rig.clear_display_time()
	game.stop_frame_stream()
	var ends := _lines(path).filter(func(line: Dictionary) -> bool: return line.get("kind") == "end")
	_check(ends.size() == 1, "one end line")
	if ends.size() == 1:
		var end: Dictionary = ends[0]
		_check(end.get("frames") == 61.0, "61 frames (%s)" % end.get("frames"))
		_check(end.get("late") == 61.0 and end.get("missed_refreshes") == 61.0, "each one refresh late")
		_check(end.get("elapsed_us") == 122.0 * PERIOD_USEC, "its display time: 122 periods")


## The session's refresh_rate_changed writes a new setup line with the new rate (not every frame).
func _setup_change(game: GameRoot) -> void:
	var openxr := XRServer.find_interface("OpenXR")
	if openxr == null:
		return
	var path := game.start_frame_stream(_dir)
	await _frames(2)
	openxr.emit_signal("refresh_rate_changed", 90.0)
	await _frames(3)
	openxr.emit_signal("refresh_rate_changed", 120.0)
	await _frames(1)
	game.stop_frame_stream()
	var setups := _lines(path).filter(func(line: Dictionary) -> bool: return line.get("kind") == "setup")
	var rates := setups.map(func(line: Dictionary) -> float: return float(line.get("refresh_hz")))
	_check(rates == [120.0, 90.0, 120.0], "a setup line at the start and at each change: %s" % [rates])


## A flag file starts a soak and is deleted; a bad one starts nothing and is deleted too.
func _soak_flag(game: GameRoot) -> void:
	var flag := _dir + "/soak.json"
	# Into the test folder: a soak starts the stream into user://device_logs when none runs.
	game.start_frame_stream(_dir)
	_check(not game.read_soak_flag(flag), "no flag file, no soak")
	_write(flag, '{"seconds": 2}')
	_check(game.read_soak_flag(flag), "a flag file starts a soak")
	_check(not FileAccess.file_exists(flag), "and is deleted")
	_check(game.soak_running(), "the soak runs")
	var path := game.frame_stream_path()
	game.stop_frame_stream()
	var soak := _lines(path).filter(func(line: Dictionary) -> bool: return line.get("kind") == "soak")
	var started: Dictionary = soak[0] if soak.size() == 1 else {}
	_check(started.get("seconds") == 2.0, "for the flag's seconds")
	_write(flag, '{"seconds": "x"}')
	var running := game.soak_running()
	_check(not game.read_soak_flag(flag) and game.soak_running() == running, "a bad flag starts nothing")
	_check(not FileAccess.file_exists(flag), "and is deleted")


## The JSON lines of `path`, each a Dictionary (a line that is not one fails the suite).
func _lines(path: String) -> Array:
	var lines := []
	var text := FileAccess.get_file_as_string(path)
	_check(text.ends_with("\n"), "the file ends with a whole line")
	for line in text.split("\n", false):
		var parsed: Variant = JSON.parse_string(line)
		_check(parsed is Dictionary, "a line is a JSON object: " + line)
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
