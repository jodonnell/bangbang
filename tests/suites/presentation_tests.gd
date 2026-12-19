extends TestSuite
## The presentation of enemies, the level's flow and sound (M3b, M4b): an aiming enemy's arm and
## glint over the telegraph in world time (and slowed in slow time), the burst a kill starts and
## how it ends, the death flash and messages, the start object, restart resetting them, the bot's
## win with its last burst still playing on effects time, and the sounds (files, buses, pools,
## plays by event, the World bus following the time scale).

const BOT_MAX_FRAMES := 2000
const HEAD := Vector3(0, 1.6, 0)
const AIM_HAND := Vector3(0.25, 1.3, -0.35)
const MUZZLE_UP := 0.06
## presentation.rs's Feel defaults.
const GLINT_START := 0.012
const GLINT_END := 0.07
## enemy_views.rs: the glint is this far past the end of the barrel.
const GLINT_PAST := 0.02
const LIFETIME_USEC := 2_000_000
const FROZEN_RATE := 0.35
const FLASH_ALPHA := 0.35
const CUTOFF_MIN := 500.0
const CUTOFF_MAX := 20000.0
const PITCH_MIN := 0.6
## The core's slowest time scale (time.min_scale, ppm).
const MIN_SCALE := 0.03
## tools/gen_sounds.py's sounds and their lengths (s), at 22050 Hz mono.
const SOUNDS := {
	"gun_pistol": 0.35,
	"gun_shotgun": 0.6,
	"gun_smg": 0.22,
	"click": 0.06,
	"magazine_out": 0.18,
	"magazine_in": 0.2,
	"slide": 0.26,
	"throw": 0.3,
	"tick": 0.09,
	"ratchet": 0.5,
	"burst": 0.9,
	"whizz": 0.5,
	"start": 1.2,
	"death": 1.4,
	"win": 2.0,
}

var _game: GameRoot
var _world: GameWorld
var _rig: PlayerRig
var _wave := 0


func run() -> void:
	_sound_files()
	_bus_layout()
	var p: Resource = load("res://presentation.tres")
	_check(p is PresentationTunables, "presentation.tres is a PresentationTunables")
	_check((p as PresentationTunables).is_default(), "holding the defaults")
	await _load()
	await _sound_limits()
	_unload()
	await _load()
	_at_start()
	_automaton()
	_audio_follows_scale()
	await _telegraph_kill_and_death()
	await _restart_resets()
	await _held_flash()
	await _restart_mid_flash()
	_unload()
	await _load()
	await _shotgun_telegraph()
	_unload()
	await _load()
	await _bot_win()
	_unload()
	await _load()
	await _brawler_windup()
	_unload()


func _load() -> void:
	var scene: PackedScene = load("res://main.tscn")
	_game = scene.instantiate()
	root.add_child(_game)
	await _frames(1)
	_world = _game.world()
	_rig = _game.rig()
	_check(_world.warming(), "warming")
	_check(_world.burst_counts()["shown"] == _world.burst_count(), "every burst drawn while warming")
	var first := _world.enemy_view_info(0)
	_check(first["glint_shown"] and first["light_shown"], "and the telegraph's lights")
	_check(_world.flow_info()["flash_shown"] and _world.flow_info()["message"] != "", "the flash and messages")
	while _world.warming():
		await _frames(1)


func _unload() -> void:
	root.remove_child(_game)
	_game.free()


func _sound_files() -> void:
	for sound_name: String in SOUNDS:
		var path := "res://assets/audio/%s.wav" % sound_name
		var stream: Resource = load(path)
		_check(stream is AudioStreamWAV, "%s is a WAV stream" % path)
		if stream is AudioStreamWAV:
			var wav := stream as AudioStreamWAV
			_check_near(wav.get_length(), float(SOUNDS[sound_name]), 0.001, "%s's length" % sound_name)
			_check(wav.mix_rate == 22050 and not wav.stereo, "%s is 22050 Hz mono" % sound_name)
			_check(wav.format == AudioStreamWAV.FORMAT_16_BITS, "%s is plain 16-bit PCM" % sound_name)


func _bus_layout() -> void:
	var world := AudioServer.get_bus_index("World")
	var player := AudioServer.get_bus_index("Player")
	_check(world > 0 and player > 0, "the World and Player buses exist (%d, %d)" % [world, player])
	_check(AudioServer.get_bus_effect_count(world) == 2, "World has two effects")
	_check(AudioServer.get_bus_effect(world, 0) is AudioEffectLowPassFilter, "a low-pass first")
	_check(AudioServer.get_bus_effect(world, 1) is AudioEffectPitchShift, "then a pitch shift")
	_check(AudioServer.get_bus_effect_count(player) == 0, "Player has none: real time")
	_check(
		AudioServer.get_bus_send(world) == &"Master" and AudioServer.get_bus_send(player) == &"Master", "both to Master"
	)


func _cutoff() -> float:
	var e := AudioServer.get_bus_effect(AudioServer.get_bus_index("World"), 0) as AudioEffectLowPassFilter
	return e.cutoff_hz


func _pitch() -> float:
	var e := AudioServer.get_bus_effect(AudioServer.get_bus_index("World"), 1) as AudioEffectPitchShift
	return e.pitch_scale


func _pitch_on() -> bool:
	return AudioServer.is_bus_effect_enabled(AudioServer.get_bus_index("World"), 1)


func _audio_follows_scale() -> void:
	_world.follow_audio_scale(1.0)
	_check_near(_cutoff(), CUTOFF_MAX, 1.0, "real time: the World bus is open")
	_check(not _pitch_on(), "and its pitch shift bypassed")
	_world.follow_audio_scale(MIN_SCALE)
	_check_near(_cutoff(), CUTOFF_MIN, 0.5, "the slowest time: the cutoff at its lowest")
	_check_near(_pitch(), PITCH_MIN, 0.001, "and the pitch")
	_check(_pitch_on(), "the pitch shift on")
	_world.follow_audio_scale((1.0 + MIN_SCALE) / 2.0)
	_check_near(_cutoff(), CUTOFF_MIN * sqrt(CUTOFF_MAX / CUTOFF_MIN), 1.0, "half way: exponentially between")
	_check_near(_pitch(), (1.0 + PITCH_MIN) / 2.0, 0.001, "the pitch linearly")
	var step: int = _world.sound_info()["step"]
	_world.follow_audio_scale((1.0 + MIN_SCALE) / 2.0 + 0.001)
	_check(_world.sound_info()["step"] == step, "a small change sets nothing (the same step)")
	_world.follow_audio_scale(1.0)


func _at_start() -> void:
	_check(_world.phase() == "start", "the level waits")
	var flow := _world.flow_info()
	_check(flow["start_shown"], "the start object shows outside play")
	_check(flow["message"] == "" and not flow["flash_shown"], "no message, no flash")
	_check(flow["flash_parent"] == "Camera", "the flash is on the camera (round the head)")
	_check(str(flow["dead_text"]).begins_with("You died"), "the death message's text, set at load")
	var away: Vector3 = flow["message_at"]
	_check_near(Vector2(away.x, away.z).length(), 1.5, 0.05, "the messages 1.5 m away")
	_check_near(away.y, HEAD.y, 0.1, "at eye height")
	for width: float in [flow["dead_width"], flow["won_width"]]:
		var degrees := rad_to_deg(2.0 * atan2(width / 2.0, absf(away.z)))
		_check(degrees > 24.0 and degrees <= 35.0, "big enough to read, small enough to take in (%.1f°)" % degrees)
	_check(_world.burst_counts()["shown"] == 0, "no burst")
	_check(_world.burst_count() == 12, "a burst for every enemy slot the core allows")
	for i in _world.enemy_count():
		_check(not _world.enemy_view_info(i)["glint_shown"], "no glint (%d)" % i)
	var sound := _world.sound_info()
	_check(sound["warmed"] == 18 and sound["played"] == 0, "every sound played once, silently, while warming")
	_check(sound["world_voices"] == 16 and sound["player_voices"] == 6, "the voice pools")


## The model against the core's hit volumes (enemy.rs: a head of 0.12 m at 1.65 m, a torso capsule of
## 0.18 m from 0.9 to 1.4 m), and the parts that turn.
func _automaton() -> void:
	var node: MeshInstance3D = _world.get_node("Views/Enemies/Enemy0")
	var arrays := node.mesh.surface_get_arrays(0)
	_check(node.mesh.get_surface_count() == 1, "the body is one surface")
	var vertices: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
	var turning: PackedFloat32Array = arrays[Mesh.ARRAY_CUSTOM0]
	var top := 0.0
	var head_width := 0.0
	var torso_width := 0.0
	var head_stays := true
	var key := 0
	var hands := 0
	for i in vertices.size():
		var v := vertices[i]
		top = maxf(top, v.y)
		if turning[i * 4 + 3] != 0.0:
			if v.z > 0.18:
				key += 1
			elif v.z < -0.05 and v.y > 1.5:
				hands += 1
		elif v.y > 1.6:
			head_width = maxf(head_width, absf(v.x))
			head_stays = head_stays and v.distance_to(Vector3(0, 1.65, 0)) < 0.135
		elif v.y > 0.95 and v.y < 1.35 and absf(v.x) < 0.15:
			# Short of the arm.
			torso_width = maxf(torso_width, Vector2(v.x, v.z).length())
	_check_near(top, 1.77, 0.005, "the head's top is the hit sphere's")
	_check_near(head_width, 0.12, 0.01, "as wide as it")
	_check(head_stays, "nothing of the head stands clear of it")
	_check_near(torso_width, 0.184, 0.006, "the torso's casing is the hit capsule's")
	_check(key > 0 and hands > 0, "the key on its back and the clock's hands turn (%d, %d)" % [key, hands])
	_check(_world.has_node("Views/Scenery"), "the workshop's scenery is on the walls")


func _pose(right: Vector3, right_basis: Basis, grip: bool, trigger: bool, left: Vector3, left_grip: bool) -> void:
	_pose_head(HEAD, right, right_basis, grip, trigger, left, left_grip)


func _pose_head(
	head: Vector3, right: Vector3, right_basis: Basis, grip: bool, trigger: bool, left: Vector3, left_grip: bool
) -> void:
	(
		_rig
		. script_poses(
			[
				{
					"head": Transform3D(Basis.IDENTITY, head),
					"left": {"transform": Transform3D(Basis.IDENTITY, left), "grip": 1.0 if left_grip else 0.0},
					"right":
					{
						"transform": Transform3D(right_basis, right),
						"grip": 1.0 if grip else 0.0,
						"trigger": 1.0 if trigger else 0.0,
					},
				}
			]
		)
	)


## The left hand waving at 3 m/s keeps world time near real speed.
func _waving() -> Vector3:
	_wave += 1
	var phase := _wave % 24
	var x := (phase if phase < 12 else 24 - phase) * 0.025 - 0.15
	return Vector3(-0.3 + x, 1.1, -0.3)


func _count(sound_name: String) -> int:
	return int(_world.sound_info()["counts"][sound_name])


## Enemy 0's telegraph progress (0 to 1) now, or -1 when it isn't aiming.
func _progress() -> float:
	var t := _world.enemy_telegraph(0)
	if t.is_empty():
		return -1.0
	return float(_world.world_usec() - int(t["start"])) / float(t["length"])


## The glint's size for telegraph progress `p`.
func _glint_for(p: float) -> float:
	return GLINT_START + (GLINT_END - GLINT_START) * clampf(p, 0.0, 1.0)


## Checks enemy 0's glint against the telegraph's progress; returns the progress.
func _glint_follows(label: String) -> float:
	var p := _progress()
	var v := _world.enemy_view_info(0)
	_check(v["glint_shown"] and v["light_shown"], "%s: the glint and the clock face's light show" % label)
	_check_near(
		float(v["light_fill"]), 0.25 + 0.75 * clampf(p, 0.0, 1.0), 0.005, "%s: the light fills the face" % label
	)
	_check_near(
		float(v["glint_size"]), _glint_for(p), 0.0005, "%s: its size follows the telegraph (p %.3f)" % [label, p]
	)
	return p


func _telegraph_kill_and_death() -> void:
	var pistol := -1
	for i in _world.prop_count():
		if _world.prop_info(i)["kind"] == "pistol" and _world.prop_info(i)["state"] == "resting":
			pistol = i
			break
	var at: Vector3 = _world.prop_info(pistol)["position"]
	var start := _world.start_object_view().position
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, false)
	await _frames(1)
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, true)
	await _frames(1)
	_check(_world.phase() == "playing", "started")
	_check(not _world.flow_info()["start_shown"], "the start object hides in play")
	_check(_count("start") == 1, "the start chime")
	_pose(at, Basis.IDENTITY, false, false, _waving(), false)
	await _frames(1)
	_pose(at, Basis.IDENTITY, true, false, _waving(), false)
	await _frames(1)
	_check(_world.prop_info(pistol)["state"] == "held_right", "holding the pistol")

	# Enemy 0 walks in; its arm hangs while it walks, without a glint.
	var frames := 0
	var hanging := true
	while _progress() < 0.0 and frames < 2000:
		_pose(AIM_HAND, Basis.IDENTITY, true, false, _waving(), false)
		await _frames(1)
		frames += 1
		var seen := _world.enemy_view_info(0)
		if seen["shown"] and _progress() < 0.0:
			hanging = hanging and float((seen["arm_dir"] as Vector3).y) < -0.9 and not seen["glint_shown"]
	_check(_progress() >= 0.0, "enemy 0 aims (%d frames)" % frames)
	_check(hanging, "walking in, its arm hangs and there is no glint")

	# The start of the telegraph: the glint small, the arm still down.
	var p0 := _glint_follows("start")
	_check(p0 < 0.05, "sampled at the telegraph's start (%.3f)" % p0)
	_check(float((_world.enemy_view_info(0)["arm_dir"] as Vector3).y) < -0.85, "the arm still down")
	var gun := -1
	for i in _world.prop_count():
		if _world.prop_info(i)["state"] == "carried":
			gun = i
			break
	_check(gun >= 0, "the enemy carries a gun")
	if gun >= 0:
		_glint_at_muzzle(0, gun, "pistol", "hanging")
		_check(_world.prop_view(gun).position.y < 1.1, "its gun in its hanging hand")

	# Wave on to the middle: the arm is up, at the core's muzzle, the gun in its hand.
	var p := p0
	frames = 0
	var raising := true
	var last_y := -1.0
	while p < 0.45 and frames < 200:
		_pose(AIM_HAND, Basis.IDENTITY, true, false, _waving(), false)
		await _frames(1)
		frames += 1
		p = _glint_follows("raising") if frames % 10 == 0 else _progress()
		var y := float((_world.enemy_view_info(0)["arm_dir"] as Vector3).y)
		raising = raising and y >= last_y - 0.0001
		last_y = y
	_check(raising, "the arm only rises")
	p = _glint_follows("middle")
	var v := _world.enemy_view_info(0)
	var e := _world.enemy_info(0)
	var feet: Vector3 = e["feet"]
	var toward := Vector3(HEAD.x - feet.x, 0, HEAD.z - feet.z).normalized()
	var muzzle := feet + Vector3(0, 1.45, 0) + toward * 0.55
	_check(absf(float((v["arm_dir"] as Vector3).y)) < 0.05, "by the middle the arm is level (%s)" % v["arm_dir"])
	var head_at: Vector3 = e["head"]
	_check((v["light_at"] as Vector3).distance_to(head_at + toward * 0.085) < 0.02, "the light on the clock face")
	_check(_count("ratchet") >= 1, "the telegraph's ratchet sounds")
	_check(_count("tick") >= 2, "the workshop's clock ticks (%d)" % _count("tick"))
	if gun >= 0:
		var gun_at := _world.prop_view(gun).position
		_check(gun_at.distance_to(muzzle) < 0.03, "the enemy's gun in its raised hand (%s)" % gun_at)
		var barrel := -_world.prop_view(gun).transform.basis.z
		_check(barrel.dot(toward) > 0.995, "pointing where it faces (%s)" % barrel)
		_glint_at_muzzle(0, gun, "pistol", "raised")
	_fx_reaches_the_shaders("in play")

	# Slow time: hands still, the world nearly stops, and so does the telegraph.
	var still := Vector3(-0.3, 1.1, -0.3)
	var real_frames := 48
	var ticks := _count("tick")
	var before := p
	var slow_cutoff := CUTOFF_MAX
	for i in real_frames:
		_pose(AIM_HAND, Basis.IDENTITY, true, false, still, false)
		await _frames(1)
		slow_cutoff = minf(slow_cutoff, _cutoff())
	p = _glint_follows("slow time")
	_fx_reaches_the_shaders("in slow time")
	_check(_count("tick") - ticks <= 1, "the ticking nearly stops with time")
	var real_part := real_frames * 8333.0 / 700000.0
	_check(
		p - before < real_part * 0.35, "in slow time the glint grows slowly (%.3f of %.3f)" % [p - before, real_part]
	)
	_check(_world.time_scale() < 0.1, "the world is slow (%.3f)" % _world.time_scale())
	_check(slow_cutoff < 1500.0, "the World bus muffles in slow time (%.0f Hz)" % slow_cutoff)

	# Wave on to near the end, then shoot it in the head.
	frames = 0
	while p < 0.85 and p >= 0.0 and frames < 200:
		_pose(AIM_HAND, Basis.IDENTITY, true, false, _waving(), false)
		await _frames(1)
		frames += 1
		p = _progress()
	p = _glint_follows("end")
	_check(p >= 0.85, "near the telegraph's end (%.3f)" % p)
	var u := clampf((_world.time_scale() - MIN_SCALE) / (1.0 - MIN_SCALE), 0.0, 1.0)
	var expected := CUTOFF_MIN * pow(CUTOFF_MAX / CUTOFF_MIN, u)
	# Within a step (1/64 of the exponent) of the curve at the world's time scale.
	_check(
		absf(log(_cutoff() / expected)) <= log(CUTOFF_MAX / CUTOFF_MIN) / 64.0 + 0.0001,
		"waving, the World bus follows the time scale (%.0f Hz for %.0f)" % [_cutoff(), expected]
	)
	_check(_cutoff() > 5000.0, "and opens up (%.0f Hz)" % _cutoff())
	var head: Vector3 = _world.enemy_info(0)["head"]
	var aim := Basis.looking_at(head - Vector3(0, MUZZLE_UP, 0) - AIM_HAND)
	var shots := _count("gun_pistol")
	_pose(AIM_HAND, aim, true, true, _waving(), false)
	await _frames(1)
	_check(_count("gun_pistol") == shots + 1, "the shot plays the pistol's sound")
	var info := _world.sound_info()
	_check(info["last"] == "gun_pistol" and info["last_bus"] == "Player", "on the Player bus (%s)" % info["last_bus"])
	_check((info["last_at"] as Vector3).distance_to(AIM_HAND) < 0.3, "at the gun (%s)" % info["last_at"])

	# The kill starts a burst.
	frames = 0
	var lean := HEAD + Vector3(0.2, 0, 0)
	while _world.event_count("EnemyKilled") == 0 and frames < 300:
		_pose_head(lean, AIM_HAND, aim, true, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_world.event_count("EnemyKilled") == 1, "the shot kills enemy 0")
	var burst := -1
	for i in _world.burst_count():
		if _world.burst_info(i)["shown"]:
			burst = i
	_check(burst >= 0 and _world.burst_counts()["shown"] == 1, "one burst shows")
	if burst >= 0:
		var s := _world.burst_info(burst)
		_check(s["enemy"] == 0, "for enemy 0")
		_check_near(float(s["kill_time"]), _world.fx_usec() / 1e6, 0.0001, "starting now, in effects time")
		_check(int(s["started_usec"]) == _world.fx_usec(), "kept in µs")
		_check((s["position"] as Vector3).distance_to(feet) < 0.01, "at its feet (%s)" % s["position"])
		_check((s["facing"] as Vector3).dot(toward) > 0.95, "facing as it did")
		var push: Vector3 = s["push"]
		# The pistol's bullet (10-12 m/s) away from the player: +z in the body's frame.
		_check(push.length() > 1.0 and push.length() < 1.6, "pushed by the bullet (%s)" % push)
		_check(push.z > 0.9 * push.length(), "away from the shooter (%s)" % push)
		_check(float((s["hit"] as Vector3).y) > 1.3, "hit in the head (%s)" % s["hit"])
		_culling_box_holds(burst)
	_check(not _world.enemy_view_info(0)["shown"], "the body is gone")
	_check(not _world.enemy_view_info(0)["glint_shown"], "and its glint")
	_check(not _world.enemy_view_info(0)["light_shown"], "and its light")
	_check(_count("burst") == 1, "the burst sound")
	info = _world.sound_info()
	_check(info["last_bus"] == "World", "on the World bus")
	_check((info["last_at"] as Vector3).distance_to(head) < 0.4, "where it was hit (%s)" % info["last_at"])

	# Enemy 0 fired just before dying: its shot sounds, and leaning lets the bullet whizz past.
	frames = 0
	while _count("whizz") == 0 and frames < 600:
		_pose_head(lean, AIM_HAND, aim, true, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_count("enemy_pistol") >= 1, "an enemy's shot sounds (%d)" % _count("enemy_pistol"))
	_check(_count("whizz") == 1, "a bullet passing the head whizzes")
	info = _world.sound_info()
	_check(info["last"] == "whizz" and info["last_bus"] == "World", "a world sound")
	_check((info["last_at"] as Vector3).distance_to(lean) < 0.35, "at the bullet, by the head (%s)" % info["last_at"])
	_check(_world.event_count("PlayerKilled") == 0, "not hit")

	# Stand in the line of the next shot: dead.
	frames = 0
	while _world.phase() != "dead" and frames < 3000:
		_pose(AIM_HAND, aim, true, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_world.phase() == "dead", "a later shot kills the player (%d frames)" % frames)
	var flow := _world.flow_info()
	_check(flow["flash_shown"], "the death flash shows")
	_check_near(float(flow["flash_fade"]), FLASH_ALPHA, 0.1, "bright at first")
	_check(flow["message"] == "dead", "the death message")
	_check(flow["start_shown"], "the start object is back")
	var tint := _world.room_tint()
	_check(tint.r > tint.g, "the room turns red (%s)" % tint)
	_check(_count("death") == 1, "the death sting")
	var fade := float(flow["flash_fade"])
	var world_at := _world.world_usec()
	var fx_at := _world.fx_usec()
	await _frames(20)
	_check(_world.world_usec() == world_at, "dead, the world is frozen")
	_check_near(
		float(_world.fx_usec() - fx_at), 20 * 8333 * FROZEN_RATE, 20.0 * 8333.0 * 0.02, "effects time runs on, slowed"
	)
	_fx_reaches_the_shaders("dead")
	_check(float(_world.flow_info()["flash_fade"]) < fade, "the flash fades")
	_check(_world.flow_info()["flash_shown"], "over more than 20 frames")
	await _frames(20)
	_check(not _world.flow_info()["flash_shown"], "and is gone in a third of a second")
	_check(_world.flow_info()["message"] == "dead", "the message stays")
	_rig.script_poses([])


func _restart_resets() -> void:
	var glints := 0
	for i in _world.enemy_count():
		if _world.enemy_view_info(i)["glint_shown"]:
			glints += 1
	var nodes := root.get_tree().get_node_count()
	var start := _world.start_object_view().position
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, false)
	await _frames(1)
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, true)
	await _frames(1)
	_check(_world.event_count("Restarted") == 1, "grabbing the start object restarts")
	_check(_world.fx_usec() == _world.world_usec(), "effects time back with world time")
	_fx_reaches_the_shaders("after a restart")
	_check(_world.burst_counts()["shown"] == 0, "no burst after a restart")
	for i in _world.enemy_count():
		var v := _world.enemy_view_info(i)
		_check(not v["glint_shown"] and not v["shown"], "no glint, no enemy (%d; %d glints before)" % [i, glints])
	var flow := _world.flow_info()
	_check(flow["message"] == "" and not flow["flash_shown"] and not flow["start_shown"], "the flow is back to play")
	_check(_count("start") == 2, "the chime again")
	_check(root.get_tree().get_node_count() == nodes, "no node made")
	_rig.script_poses([])


func _bot_win() -> void:
	var nodes := root.get_tree().get_node_count()
	_world.set_bot(true)
	var frames := 0
	var first_kill := -1
	var first_burst := -1
	var ended := false
	var lifetime_ok := true
	while _world.phase() != "won" and _world.phase() != "dead" and frames < BOT_MAX_FRAMES:
		await _frames(1)
		frames += 1
		if first_kill < 0 and _world.event_count("EnemyKilled") == 1:
			first_kill = _world.fx_usec()
			for i in _world.burst_count():
				if _world.burst_info(i)["shown"]:
					first_burst = i
		elif first_burst >= 0 and not ended:
			var s := _world.burst_info(first_burst)
			var age := _world.fx_usec() - first_kill
			if not s["shown"]:
				ended = true
				lifetime_ok = age >= LIFETIME_USEC and age < LIFETIME_USEC + 20_000
			elif age >= LIFETIME_USEC:
				lifetime_ok = false
		_check(_world.burst_counts()["shown"] <= _world.burst_count(), "never more than the pool")
		if frames % 100 == 0:
			_check(root.get_tree().get_node_count() == nodes, "no node made in play (frame %d)" % frames)
	_check(_world.phase() == "won", "the bot wins (%d frames)" % frames)
	_check(first_burst >= 0 and ended and lifetime_ok, "the first burst hides at its lifetime of effects time")
	_check(_world.burst_counts()["started"] == 9, "nine bursts")
	_check(_count("burst") == 9, "nine burst sounds")
	_check(_count("win") == 1, "the win sting")
	var flow := _world.flow_info()
	_check(flow["message"] == "won", "the win message")
	_check(flow["start_shown"] and float(flow["celebrating"]) == 1.0, "the start object back, celebrating")
	_check(not flow["flash_shown"], "no death flash")
	_check(_world.burst_counts()["shown"] >= 1, "the last kill's burst still shows")

	# Won freezes world time; effects time runs on, slower, so the last burst plays out.
	_world.set_bot(false)
	_rig.script_poses([{"head": Transform3D(Basis.IDENTITY, HEAD)}])
	var world_at := _world.world_usec()
	var fx_at := _world.fx_usec()
	await _frames(30)
	_check(_world.world_usec() == world_at, "the world is frozen")
	_check_near(
		float(_world.fx_usec() - fx_at), 30 * 8333 * FROZEN_RATE, 30.0 * 8333.0 * 0.02, "effects time runs on, slowed"
	)
	frames = 0
	while _world.burst_counts()["shown"] > 0 and frames < 1200:
		await _frames(1)
		frames += 1
	_check(_world.burst_counts()["shown"] == 0, "and the last burst ends (%d frames)" % frames)
	var info := _world.sound_info()
	_check(info["world_voices"] == 16 and info["player_voices"] == 6, "the pools never grew")
	_check(int(info["dropped"]) == 0, "no sound dropped by the per-tick limit")

	# Restart from Won: back in play, nothing left over.
	_world.set_bot(true)
	frames = 0
	while _world.event_count("Restarted") == 0 and frames < 10:
		await _frames(1)
		frames += 1
	_check(_world.phase() == "playing", "the bot restarts")
	_check(_world.flow_info()["message"] == "" and float(_world.flow_info()["celebrating"]) == 0.0, "no message")

	# It wins again and grabs the key at once: the last kill's burst is cut short by the restart.
	frames = 0
	while _world.phase() != "won" and frames < BOT_MAX_FRAMES:
		await _frames(1)
		frames += 1
	_check(_world.burst_counts()["shown"] >= 1, "a burst still plays as the bot wins again")
	frames = 0
	while _world.event_count("Restarted") == 1 and frames < 10:
		await _frames(1)
		frames += 1
	_check(_world.event_count("Restarted") == 2, "the bot restarts at once")
	_check(_world.burst_counts()["shown"] == 0, "and no burst is left over")
	_check(root.get_tree().get_node_count() == nodes, "still no node made")
	_world.set_bot(false)
	_rig.script_poses([])


## A brawler pulls its arm back as it winds up, with a ratchet: the bot clears the way until one
## charges, then the player waits for the punch.
func _brawler_windup() -> void:
	_world.set_bot(true)
	var who := -1
	var frames := 0
	while who < 0 and frames < BOT_MAX_FRAMES:
		await _frames(1)
		frames += 1
		for i in _world.enemy_count():
			if _world.enemy_info(i)["state"] == "charging":
				who = i
	_check(who >= 0, "a brawler charges")
	if who < 0:
		return
	_world.set_bot(false)
	frames = 0
	while _world.enemy_info(who)["state"] != "winding_up" and _world.phase() == "playing" and frames < 1500:
		_pose(AIM_HAND, Basis.IDENTITY, false, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_world.enemy_info(who)["state"] == "winding_up", "it winds up (%d frames)" % frames)
	var info := _world.sound_info()
	_check(info["last"] == "ratchet" and info["last_bus"] == "World", "with a ratchet (%s)" % info["last"])
	var feet: Vector3 = _world.enemy_info(who)["feet"]
	var toward := Vector3(HEAD.x - feet.x, 0, HEAD.z - feet.z).normalized()
	var ahead := (_world.enemy_view_info(who)["arm_dir"] as Vector3).dot(toward)
	_check(ahead > 0.0, "its arm hanging at first (%.2f)" % ahead)
	var pulling := true
	var last := ahead
	while _world.enemy_info(who)["state"] == "winding_up":
		ahead = (_world.enemy_view_info(who)["arm_dir"] as Vector3).dot(toward)
		pulling = pulling and ahead <= last + 0.0001
		last = ahead
		_pose(AIM_HAND, Basis.IDENTITY, false, false, _waving(), false)
		await _frames(1)
	_check(pulling and last < -0.7, "the arm pulled back behind it before the punch (%.2f)" % last)
	_check(not _world.enemy_view_info(who)["light_shown"], "a punch has no light: only a shot does")
	_rig.script_poses([])


## The effects time the shaders get is the bridge's (the global uniform can't be read back outside
## the editor, so this is what the call that sends it was given).
func _fx_reaches_the_shaders(label: String) -> void:
	_check_near(_world.fx_sent(), _world.fx_usec() / 1e6, 0.0001, "%s: the shaders get the effects time" % label)


## Enemy `i`'s glint against the core's weapon data: just past the muzzle of the gun it holds (prop
## `gun`, as drawn), on its barrel's line, clear of its mesh.
func _glint_at_muzzle(i: int, gun: int, kind: String, label: String) -> void:
	_check(_world.prop_info(gun)["kind"] == kind, "%s: a %s" % [label, kind])
	var geometry := _world.gun_geometry(kind)
	var from_centre := Vector3((geometry["muzzle"] as Vector3i) - (geometry["grip"] as Vector3i)) / 1000.0
	var view := _world.prop_view(gun)
	var glint := view.transform.affine_inverse() * (_world.enemy_view_info(i)["glint_at"] as Vector3)
	# A prop's forward is -z, the hand frame's +z.
	var off := glint - Vector3(from_centre.x, from_centre.y, -from_centre.z)
	_check(Vector2(off.x, off.y).length() < 0.003, "%s %s: the glint on the barrel's line (%s)" % [label, kind, off])
	_check_near(-off.z, GLINT_PAST, 0.003, "%s %s: just past its muzzle" % [label, kind])
	_check(glint.z < view.mesh.get_aabb().position.z, "%s %s: clear of the gun" % [label, kind])


## Burst `i`'s culling box against its flight, worked out here from the mesh's own data as the
## shader does, for every vertex.
func _culling_box_holds(i: int) -> void:
	var info := _world.burst_info(i)
	var box: AABB = info["culling"]
	var push: Vector3 = info["push"]
	var hit: Vector3 = info["hit"]
	var node: MeshInstance3D = _world.get_node("Views/Bursts/Burst%d" % i)
	_check(node.custom_aabb == box, "the view is culled by it")
	var arrays := node.mesh.surface_get_arrays(0)
	var vertices: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
	var flight: PackedFloat32Array = arrays[Mesh.ARRAY_CUSTOM0]
	var centres: PackedFloat32Array = arrays[Mesh.ARRAY_CUSTOM1]
	var held := true
	var farthest := 0.0
	for v in range(0, vertices.size(), 3):
		var centre := Vector3(centres[v * 4], centres[v * 4 + 1], centres[v * 4 + 2])
		var out := Vector3(flight[v * 4], flight[v * 4 + 1], flight[v * 4 + 2])
		var part := 0.35 + 1.0 - clampf(centre.distance_to(hit) / 1.2, 0.0, 1.0)
		var reach := vertices[v].distance_to(centre)
		for t: float in [0.0, 0.2, 0.5, 1.0, 2.0]:
			var at := centre + (out * 1.4 + push * part) * t
			at.y = maxf(at.y - 3.0 * t * t, 0.03)
			farthest = maxf(farthest, Vector2(at.x, at.z).length())
			# At its far end, at the size it has shrunk to.
			var left := reach * (1.0 - smoothstep(1.1, 2.0, t))
			held = held and box.grow(0.001).encloses(AABB(at - Vector3.ONE * left, Vector3.ONE * left * 2.0))
	_check(held, "the culling box holds every piece all the way (%s, %.1f m out)" % [box, farthest])
	_check(farthest > 3.0, "which is further than a few metres (%.1f)" % farthest)


## The sounds' own limits, asked for within one tick, outside play.
func _sound_limits() -> void:
	await _frames(1)
	for i in 10:
		_world.want_sound("click", Vector3(i, 0, 0))
	_check(_count("click") == 6 and _world.sound_info()["dropped"] == 4, "at most six sounds start a tick")
	_world.want_sound("death", Vector3.ZERO)
	_world.want_sound("win", Vector3.ZERO)
	_check(_count("death") == 1 and _count("win") == 1, "but the stings always play")
	_check(_world.sound_info()["dropped"] == 4, "and are not counted as dropped")
	await _frames(1)
	_world.want_sound("win", Vector3.ZERO)
	for i in 6:
		_world.want_sound("click", Vector3(i, 0, 0))
	_check(_count("click") == 12, "a new tick starts afresh, and a sting takes no place in it")
	await _frames(1)
	for sound_name: String in ["enemy_pistol", "enemy_shotgun"]:
		_world.want_sound(sound_name, Vector3(0, 1, -7))
		var info := _world.sound_info()
		_check(info["last"] == sound_name and info["last_bus"] == "World", "%s is on the World bus" % sound_name)
	await _frames(1)
	_world.want_sound("whizz", Vector3.UP)
	_world.want_sound("whizz", Vector3.UP)
	_check(_count("whizz") == 1, "two bullets at once whizz once")
	await _frames(13)
	_world.want_sound("whizz", Vector3.UP)
	_check(_count("whizz") == 1, "nor again within the gap")
	await _frames(3)
	_world.want_sound("whizz", Vector3.UP)
	_check(_count("whizz") == 2, "but after it")


## Waves one hand where it stands until a shot (or a fist) kills the player.
func _die() -> void:
	var frames := 0
	while _world.phase() == "playing" and frames < 3000:
		_pose(AIM_HAND, Basis.IDENTITY, false, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_world.phase() == "dead", "dead again (%d frames)" % frames)
	_check(_world.flow_info()["flash_shown"], "the flash is up")


## Losing the headset's focus while the flash is up: it fades on and goes, and the world stands.
func _held_flash() -> void:
	await _die()
	var openxr := XRServer.find_interface("OpenXR")
	_check(openxr != null, "the OpenXR interface is here to send the session's signals")
	if openxr == null:
		return
	openxr.emit_signal("session_visible")
	_check(_rig.holds_ticks(), "the ticks are held")
	var fade := float(_world.flow_info()["flash_fade"])
	var steps := _world.step_count()
	var digest := _world.digest()
	await _frames(10)
	var flow := _world.flow_info()
	_check(flow["flash_shown"] and float(flow["flash_fade"]) < fade, "the flash fades on")
	await _frames(40)
	_check(not _world.flow_info()["flash_shown"], "and clears the view")
	_check(_world.step_count() == steps and _world.digest() == digest, "without a step of the world")
	openxr.emit_signal("session_focussed")
	await _frames(1)
	_check(_world.step_count() == steps + 1, "with focus the ticks go on")


## Dying, then grabbing the key while the flash is up and the shot still sounds.
func _restart_mid_flash() -> void:
	var start := _world.start_object_view().position
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, false)
	await _frames(1)
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, true)
	await _frames(1)
	await _die()
	var restarts := _world.event_count("Restarted")
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, false)
	await _frames(1)
	_check(_world.flow_info()["flash_shown"], "the flash is still up")
	_check(int(_world.sound_info()["playing"]) >= 1, "and the world still sounds")
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, true)
	await _frames(1)
	_check(_world.event_count("Restarted") == restarts + 1, "restarted by the grab")
	var flow := _world.flow_info()
	_check(not flow["flash_shown"] and float(flow["flash_fade"]) == 0.0, "the flash is gone at once")
	_check(int(_world.sound_info()["playing"]) == 0, "and the old run's sounds are silent")
	_rig.script_poses([])


## A shotgun enemy's telegraph: its glint at its own, longer gun's muzzle. The bot clears the first
## wave, then the player only waits.
func _shotgun_telegraph() -> void:
	const WHO := 2
	_world.set_bot(true)
	var frames := 0
	while _world.enemy_info(WHO)["state"] == "waiting" and frames < BOT_MAX_FRAMES:
		await _frames(1)
		frames += 1
	_world.set_bot(false)
	var gun := -1
	frames = 0
	while _world.phase() == "playing" and frames < 1500:
		_pose(AIM_HAND, Basis.IDENTITY, false, false, _waving(), false)
		await _frames(1)
		frames += 1
		var t := _world.enemy_telegraph(WHO)
		if not t.is_empty() and float(_world.world_usec() - int(t["start"])) / float(t["length"]) > 0.6:
			break
	_check(_world.enemy_info(WHO)["state"] == "aiming", "the shotgun enemy aims (%d frames)" % frames)
	for i in _world.prop_count():
		if _world.prop_info(i)["state"] == "carried" and _world.prop_info(i)["kind"] == "shotgun":
			if gun < 0 or _world.prop_view(i).visible:
				gun = i
	_check(gun >= 0 and _world.prop_view(gun).visible, "with its shotgun in its hand")
	if gun >= 0:
		_glint_at_muzzle(WHO, gun, "shotgun", "raised")
		_check(_world.enemy_view_info(WHO)["glint_shown"], "and the glint shows")
	_rig.script_poses([])
