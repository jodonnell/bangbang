extends TestSuite
## The game world in the main scene (GameWorld, native/godot/src/game_world.rs): the room built from
## the level's data, the tunables resource reaching the core, scripted poses grabbing the table's
## pistol, firing (a live bullet in the multimesh, a flash, haptics) and killing the first enemy,
## a near miss, the zero-length tick, and the bot playing the level through to Won in step with the
## core's own bot run, restarting in place without creating a node.

const BOT_MAX_FRAMES := 2000
## The level's arena: 10 boxes, 4 doorways, its bounds (m) with the walls' thickness.
const ROOM_MIN := Vector3(-4.2, -0.2, -5.7)
const ROOM_SIZE := Vector3(8.4, 3.4, 8.4)
const VERTICES_PER_BLOCK := 36
const ROOM_MAX_VERTICES := 30000
const HEAD := Vector3(0, 1.6, 0)
const AIM_HAND := Vector3(0.25, 1.3, -0.35)
## The pistol's muzzle sits this far above the hand (the core's default, m).
const MUZZLE_UP := 0.06

var _game: GameRoot
var _world: GameWorld
var _rig: PlayerRig
var _wave := 0


func run() -> void:
	_tunables()
	await _tunables_reach_the_world()
	await _load()
	_room()
	await _zero_length_tick()
	await _grab_fire_and_kill()
	_unload()
	await _load()
	await _bot_playthrough()
	_unload()
	await _load()
	await _deflect()
	_unload()


func _load() -> void:
	var scene: PackedScene = load("res://main.tscn")
	_game = scene.instantiate()
	root.add_child(_game)
	await _frames(1)
	_world = _game.world()
	_rig = _game.rig()
	_check(_world.warming(), "the world warms its views first")
	_check(_world.prop_view(0).visible and _world.enemies_shown() > 0, "drawing every view once while warming")
	_check(_world.step_count() == 0, "without stepping")
	while _world.warming():
		await _frames(1)


func _unload() -> void:
	root.remove_child(_game)
	_game.free()


func _tunables() -> void:
	var t: Resource = load("res://tunables.tres")
	_check(t is GameTunables, "tunables.tres is a GameTunables")
	var tunables := t as GameTunables
	_check(tunables.is_core_default(), "the tunables resource holds the core's defaults")
	var fresh := GameTunables.new()
	_check(fresh.is_core_default(), "a new resource holds the core's defaults")
	_check(fresh.time_min_scale == 30000 and fresh.pistol_shots == 8, "spot checks: min scale, pistol rounds")
	_check(fresh.pistol_muzzle_mm == Vector3i(0, 60, 160), "spot check: the pistol's muzzle")
	_check(fresh.enemy_telegraph_us == 700000 and fresh.flow_start_radius_mm == 100, "spot checks: telegraph, start")
	var base := fresh.core_hash()
	var names := GameTunables.core_property_names()
	# WorldTunables' leaves: time 11, world and body 10, props 35, guns 3 x 9, enemies 22,
	# reload 6, flow 3.
	_check(names.size() == 114, "every core field has a property (%d)" % names.size())
	var hashes := {}
	var reaching := 0
	for name: String in names:
		var probe := GameTunables.new()
		var value: Variant = probe.get(name)
		if value is Vector3i:
			probe.set(name, (value as Vector3i) + Vector3i(1, 0, 0))
		else:
			probe.set(name, int(value) + 1)
		var h := probe.core_hash()
		if h != base:
			reaching += 1
		hashes[h] = true
	_check(reaching == names.size(), "each property reaches the core (%d of %d)" % [reaching, names.size()])
	_check(hashes.size() == names.size(), "each reaches its own field (%d distinct)" % hashes.size())


func _tunables_reach_the_world() -> void:
	var scene: PackedScene = load("res://main.tscn")
	var game: GameRoot = scene.instantiate()
	var world: GameWorld = game.get_node("World")
	var t := GameTunables.new()
	t.time_min_scale = 12345
	world.tunables = t
	root.add_child(game)
	await _frames(1)
	_check(world.core_min_scale() == 12345, "the world is built with the resource's values")
	root.remove_child(game)
	game.free()


func _room() -> void:
	var room := _world.room()
	_check(room != null, "the world has a room")
	var mesh := room.mesh
	var counts := _world.level_counts()
	_check(counts["boxes"] == 10 and counts["doorways"] == 4, "the arena's boxes and doorways")
	_check(mesh.get_surface_count() == 1, "the room is one surface (one draw call)")
	var arrays := mesh.surface_get_arrays(0)
	var vertices: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
	var blocks: int = VERTICES_PER_BLOCK * (int(counts["boxes"]) + int(counts["doorways"]))
	_check(
		vertices.size() > blocks and vertices.size() <= ROOM_MAX_VERTICES,
		"faces cut into cells for the baked light, within the budget (%d vertices)" % vertices.size()
	)
	var colors: PackedColorArray = arrays[Mesh.ARRAY_COLOR]
	_check(colors.size() == vertices.size(), "vertex-coloured by box kind and light")
	var under_lamp := 0.0
	var in_corner := 1.0
	var shaded := 1.0
	var clear := 0.0
	for i in vertices.size():
		if absf(vertices[i].y) < 0.001 and vertices[i].distance_to(Vector3(-2.1, 0, -2.4)) < 0.3:
			under_lamp = maxf(under_lamp, colors[i].get_luminance())
		if absf(vertices[i].y) < 0.001 and vertices[i].distance_to(Vector3(-4, 0, 2.5)) < 0.3:
			in_corner = minf(in_corner, colors[i].get_luminance())
		# The floor either side of the lamp over C0 (x -2.1), as far from it: C0 hides it from one.
		if vertices[i].distance_to(Vector3(-1.0, 0, -2.875)) < 0.05:
			shaded = minf(shaded, colors[i].get_luminance())
		if vertices[i].distance_to(Vector3(-3.25, 0, -2.875)) < 0.05:
			clear = maxf(clear, colors[i].get_luminance())
	_check(under_lamp > in_corner * 1.5, "a pool of light under a lamp (%.2f, %.2f)" % [under_lamp, in_corner])
	_check(shaded < clear * 0.85, "the cover's shadow beside it (%.2f, %.2f)" % [shaded, clear])
	var uvs: PackedVector2Array = arrays[Mesh.ARRAY_TEX_UV]
	_check(uvs.size() == vertices.size(), "with a texture laid on it")
	var custom: PackedFloat32Array = arrays[Mesh.ARRAY_CUSTOM0]
	var layers := {}
	for i in vertices.size():
		layers[roundi(custom[i * 4 + 3])] = true
	_check(layers.size() == 3, "planks, wallpaper and panelling (%s)" % [layers.keys()])
	var material := room.material_override as ShaderMaterial
	var surfaces := material.get_shader_parameter("surfaces") as Texture2DArray
	_check(surfaces != null and surfaces.get_layers() == 3, "a texture layer for each, made at load")
	_check("unshaded" in material.shader.code, "the light is baked, not real-time")
	var air := _world.find_children("Air", "MeshInstance3D", true, false)
	_check(air.size() == 1, "the halos, shafts and dust are one mesh")
	var air_mesh: MeshInstance3D = air[0]
	_check(air_mesh.mesh.get_surface_count() == 1, "drawn in one call")
	var air_material := air_mesh.material_override as ShaderMaterial
	_check("fx_time" in air_material.shader.code, "the dust drifts on effects time, so it stops with the world")
	var aabb := mesh.get_aabb()
	_check(aabb.position.is_equal_approx(ROOM_MIN), "the room starts at the walls' outside (%s)" % aabb.position)
	_check(aabb.size.is_equal_approx(ROOM_SIZE), "and spans the arena (%s)" % aabb.size)
	_check(_world.phase() == "start", "the level waits for its start object")
	_check(_world.start_object_view().visible, "the start object shows")
	_check(_world.enemies_shown() == 0, "no enemy before the level starts")
	var gauge := _world.gauge_state()
	_check(gauge["visible"] and float(gauge["fill"]) >= 0.0, "the wrist gauge shows the time scale")


## A tick whose display time didn't move steps nothing; the next one does.
func _zero_length_tick() -> void:
	var steps := _world.step_count()
	_rig.inject_display_time(1_000_000_000)
	await _frames(1)
	var after_first := _world.step_count()
	await _frames(1)
	_check(_game.tick_usec() == 0, "a stalled display gives a tick of 0")
	_check(_world.step_count() == after_first, "a tick of 0 doesn't step the world")
	_rig.inject_display_time(1_000_000_000 + 8_333_333)
	await _frames(1)
	_check(_world.step_count() == after_first + 1, "the next tick steps it")
	_check(after_first == steps + 1, "the first injected tick stepped once")
	_rig.clear_display_time()


func _pose(right: Vector3, right_basis: Basis, grip: bool, trigger: bool, left: Vector3, left_grip: bool) -> void:
	(
		_rig
		. script_poses(
			[
				{
					"head": Transform3D(Basis.IDENTITY, HEAD),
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


## The left hand waving at 3 m/s keeps world time near real speed (as the core's bot does).
func _waving() -> Vector3:
	_wave += 1
	var phase := _wave % 24
	var x := (phase if phase < 12 else 24 - phase) * 0.025 - 0.15
	return Vector3(-0.3 + x, 1.1, -0.3)


func _hapt(kind: String, hand: String) -> int:
	var n := 0
	for p: Dictionary in _world.haptic_log():
		if p["kind"] == kind and p["hand"] == hand:
			n += 1
	return n


## The determinant of each drawn bullet's basis (a player's bullet is drawn mirrored: < 0).
func _bullet_dets() -> Array[float]:
	var buffer := _world.bullet_field().multimesh.buffer
	var dets: Array[float] = []
	for i in range(0, buffer.size(), 12):
		if buffer[i] == 0.0 and buffer[i + 1] == 0.0 and buffer[i + 2] == 0.0:
			continue
		var rows := Basis(
			Vector3(buffer[i], buffer[i + 1], buffer[i + 2]),
			Vector3(buffer[i + 4], buffer[i + 5], buffer[i + 6]),
			Vector3(buffer[i + 8], buffer[i + 9], buffer[i + 10])
		)
		dets.append(rows.determinant())
	return dets


## Where the player's bullets (drawn mirrored: see `_bullet_dets`) or the enemies' are drawn.
func _bullets_of(player: bool) -> Array[Vector3]:
	var buffer := _world.bullet_field().multimesh.buffer
	var found: Array[Vector3] = []
	for i in range(0, buffer.size(), 12):
		var rows := Basis(
			Vector3(buffer[i], buffer[i + 1], buffer[i + 2]),
			Vector3(buffer[i + 4], buffer[i + 5], buffer[i + 6]),
			Vector3(buffer[i + 8], buffer[i + 9], buffer[i + 10])
		)
		var det := rows.determinant()
		if (det < 0.0) if player else (det > 0.0):
			found.append(Vector3(buffer[i + 3], buffer[i + 7], buffer[i + 11]))
	return found


## The flash nodes shown now.
func _flashes_up() -> Array[MeshInstance3D]:
	var up: Array[MeshInstance3D] = []
	for node: Node in _world.find_children("Flash*", "MeshInstance3D", true, false):
		var flash := node as MeshInstance3D
		if flash.visible:
			up.append(flash)
	return up


## Whether the wrist gauge shows the world's time scale now (to its 1/256 step); records its fill.
func _gauge_follows(fills: Dictionary) -> bool:
	var fill := float(_world.gauge_state()["fill"])
	fills[snappedf(fill, 1.0 / 256.0)] = true
	return absf(fill - _world.time_scale()) <= 0.5 / 256.0 + 0.0001


## The kind of the last pulse sent to `hand`, or "".
func _last_pulse(hand: String) -> String:
	var kind := ""
	for p: Dictionary in _world.haptic_log():
		if p["hand"] == hand:
			kind = p["kind"]
	return kind


func _drawn_bullets() -> int:
	var buffer := _world.bullet_field().multimesh.buffer
	var n := 0
	for i in range(0, buffer.size(), 12):
		if buffer[i] != 0.0 or buffer[i + 1] != 0.0 or buffer[i + 2] != 0.0:
			n += 1
	return n


func _grab_fire_and_kill() -> void:
	var pistol := -1
	for i in _world.prop_count():
		if _world.prop_info(i)["kind"] == "pistol" and _world.prop_info(i)["state"] == "resting":
			pistol = i
			break
	_check(pistol >= 0, "the table has a pistol")
	var at: Vector3 = _world.prop_info(pistol)["position"]
	var nodes := root.get_tree().get_node_count()

	# Start the level with the left hand (the start object over the table), the right hand idle.
	var start := _world.start_object_view().position
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, false)
	await _frames(1)
	_pose(AIM_HAND, Basis.IDENTITY, false, false, start, true)
	await _frames(1)
	_check(_world.phase() == "playing", "the left hand's grip on the start object starts the level")
	_check(not _world.start_object_view().visible, "the start object hides in play")
	_check(_hapt("start", "left") == 1, "a pulse on starting")

	# Grab the pistol: open hand on it, then the grip.
	_pose(at, Basis.IDENTITY, false, false, _waving(), false)
	await _frames(1)
	_pose(at, Basis.IDENTITY, true, false, _waving(), false)
	await _frames(1)
	_check(_world.prop_info(pistol)["state"] == "held_right", "the right hand holds the pistol")
	_check(_world.event_count("Grabbed") == 1, "one grab")
	_check(_hapt("grab", "right") == 1, "a grab pulse on the right hand")
	_check(_hapt("grab", "left") == 0, "none on the left")
	var view := _world.prop_view(pistol)
	_check(view.visible, "the held pistol is drawn")
	_check(view.position.distance_to(at + Vector3(0, 0.03, -0.04)) < 0.003, "at its grip in the hand")
	_check(view.basis.determinant() > 0.0, "not mirrored")
	# The hand points by its aim pose, not its grip pose: turned 90° left, the barrel follows.
	var turned := Basis(Vector3.UP, PI / 2)
	(
		_rig
		. script_poses(
			[
				{
					"head": Transform3D(Basis.IDENTITY, HEAD),
					"left": {"transform": Transform3D(Basis.IDENTITY, _waving())},
					"right": {"transform": Transform3D(Basis.IDENTITY, at), "aim": turned, "grip": 1.0},
				}
			]
		)
	)
	await _frames(1)
	_check((-view.basis.z).normalized().distance_to(Vector3.LEFT) < 0.01, "the barrel follows the aim pose")
	_check(_game.snapshot()["right"]["aim"] == turned, "the snapshot carries the aim pose")

	# Fire ahead, into the front wall.
	_pose(AIM_HAND, Basis.IDENTITY, true, false, _waving(), false)
	await _frames(1)
	var action := _world.prop_action(pistol)
	_check(action["slide"] == 0.0 and action["trigger"] == 0.0, "a ready pistol is closed (%s)" % action)
	for i in _world.prop_count():
		var gun: bool = _world.prop_info(i)["kind"] in ["pistol", "shotgun", "smg"]
		_check(_world.prop_action(i).is_empty() != gun, "only guns have parts that move (prop %d)" % i)
	_check(_drawn_bullets() == 0, "no bullet drawn before the shot")
	_pose(AIM_HAND, Basis.IDENTITY, true, true, _waving(), false)
	await _frames(1)
	_check(_world.event_count("GunFired") == 1, "the trigger fires the pistol")
	_check(_world.live_bullets() == 1, "one bullet in the world")
	_check(_drawn_bullets() == 1, "the multimesh draws it")
	var dets := _bullet_dets()
	_check(dets.size() == 1 and dets[0] < 0.0, "mirrored, as a player's bullet (%s)" % [dets])
	_check(_world.bullet_field().multimesh.visible_instance_count == 1, "only the live slot is drawn")
	_check(_world.flash_counts()["up"] == 1, "a muzzle flash")
	_check(_hapt("fire", "right") == 1, "a fire pulse on the right hand")
	var cases := _world.casings()
	_check(cases.size() == 1 and cases[0]["flying"], "a case flies out of it (%s)" % [cases])
	_check(_world.prop_action(pistol)["trigger"] == 1.0, "its trigger follows the finger")
	var opened := 0.0
	for i in 4:
		_pose(AIM_HAND, Basis.IDENTITY, true, false, _waving(), false)
		await _frames(1)
		opened = maxf(opened, _world.prop_action(pistol)["slide"])
	_check(opened > 0.3, "the shot throws its slide back (%.2f)" % opened)
	_check(_world.flash_counts()["up"] == 0, "the flash is gone a few frames later")

	# The first enemy walks to its standoff behind the left cover and aims: shoot its head.
	var frames := 0
	var fills := {}
	var gauge_off := 0
	while _world.enemy_info(0)["state"] != "aiming" and frames < 2000:
		# The left hand waves 4 frames and rests 4, so the time scale moves.
		var left := _waving() if frames % 8 < 4 else Vector3(-0.3, 1.1, -0.3)
		_pose(AIM_HAND, Basis.IDENTITY, true, false, left, false)
		await _frames(1)
		frames += 1
		if not _gauge_follows(fills):
			gauge_off += 1
	_check(_world.prop_action(pistol)["slide"] == 0.0, "the slide is closed again once it is ready")
	cases = _world.casings()
	_check(cases.size() == 1 and not cases[0]["flying"], "its case has come to rest (%s)" % [cases])
	if cases.size() == 1:
		var case_at: Vector3 = cases[0]["at"]
		_check(case_at.x > AIM_HAND.x, "to the right of the gun")
		_check(case_at.y > 0.0 and case_at.y < AIM_HAND.y - 0.2, "on something below it")
	_check(gauge_off == 0, "the gauge follows the time scale (%d frames off)" % gauge_off)
	_check(fills.size() >= 3, "through its changes (%d fills seen)" % fills.size())
	_check(_world.enemy_info(0)["state"] == "aiming", "the first enemy comes in and aims (%d frames)" % frames)
	_check(_world.enemies_shown() >= 1, "it is drawn")
	var head: Vector3 = _world.enemy_info(0)["head"]
	var aim := Basis.looking_at(head - Vector3(0, MUZZLE_UP, 0) - AIM_HAND)
	_pose(AIM_HAND, aim, true, false, _waving(), false)
	await _frames(1)
	_pose(AIM_HAND, aim, true, true, _waving(), false)
	await _frames(1)
	frames = 0
	while _world.event_count("EnemyKilled") == 0 and frames < 600:
		_pose(AIM_HAND, aim, true, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_world.event_count("EnemyKilled") == 1, "the shot kills the first enemy")
	_check(_world.enemy_info(0)["state"] == "dead", "it is dead")
	_check(_world.event_count("PlayerKilled") == 0, "before anyone shot the player")

	# The second enemy fires at the eyes; leaning 20 cm aside lets the bullet pass close: a faint
	# pulse, no hit.
	var fired := _world.event_count("EnemyFired")
	frames = 0
	while _world.event_count("EnemyFired") == fired and frames < 2000:
		_pose(AIM_HAND, aim, true, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_world.event_count("EnemyFired") > fired, "the second enemy fires")
	_check(_hapt("near_miss", "left") == 0, "its bullet, still far from the head, gives no near-miss pulse")
	dets = _bullet_dets()
	_check(dets.size() >= 1 and dets.all(func(d: float) -> bool: return d > 0.0), "drawn unmirrored (%s)" % [dets])
	var flashes := _flashes_up()
	_check(flashes.size() == 1, "one flash, at its muzzle")
	if flashes.size() == 1:
		var flash := flashes[0]
		var toward := (HEAD - flash.position).normalized()
		var along := (-flash.basis.z).normalized()
		_check(along.dot(toward) > 0.95, "pointing at the player (%s toward %s)" % [along, toward])
	frames = 0
	var lean := Transform3D(Basis.IDENTITY, HEAD + Vector3(0.2, 0, 0))
	while _hapt("near_miss", "left") == 0 and frames < 1200:
		(
			_rig
			. script_poses(
				[
					{
						"head": lean,
						"left": {"transform": Transform3D(Basis.IDENTITY, _waving())},
						"right": {"transform": Transform3D(aim, AIM_HAND), "grip": 1.0},
					}
				]
			)
		)
		await _frames(1)
		frames += 1
	_check(_hapt("near_miss", "left") == 1 and _hapt("near_miss", "right") == 1, "a near-miss pulse on both hands")
	# Long enough for that bullet to pass the head, not for the next shot to arrive.
	for i in 30:
		(
			_rig
			. script_poses(
				[
					{
						"head": lean,
						"left": {"transform": Transform3D(Basis.IDENTITY, _waving())},
						"right": {"transform": Transform3D(aim, AIM_HAND), "grip": 1.0},
					}
				]
			)
		)
		await _frames(1)
	_check(_world.event_count("PlayerKilled") == 0, "the leaning player isn't hit")
	_check(_hapt("near_miss", "left") == 1, "one near miss, one pulse")
	await _rate_limit()
	_check(root.get_tree().get_node_count() == nodes, "no node made in play")
	_rig.script_poses([])


## At most one pulse a hand a tick, the strongest; a faint one waits 100 ms after the last.
func _rate_limit() -> void:
	var total := _world.haptic_total()
	var fires := _hapt("fire", "right")
	_world.want_pulse(1, "click")
	_world.want_pulse(1, "fire")
	_world.want_pulse(1, "grab")
	await _frames(1)
	_check(_world.haptic_total() == total + 1, "three asked in a tick, one sent")
	_check(_hapt("fire", "right") == fires + 1, "the strongest (fire) goes")
	_world.want_pulse(1, "near_miss")
	await _frames(1)
	_check(_world.haptic_total() == total + 1, "a faint pulse right after another waits")
	await _frames(12)
	_world.want_pulse(1, "near_miss")
	await _frames(1)
	_check(_world.haptic_total() == total + 2, "and goes 100 ms later")


## A bat swung back and forth ahead of the head, on the nearest bullet's line, sends it back: the event, the knock on the Player bus where they met, the swinging hand's pulse, once
## each, and the bullet, now drawn as the player's, flying away from the player.
func _deflect() -> void:
	var bat := -1
	for i in _world.prop_count():
		if _world.prop_info(i)["kind"] == "bat":
			bat = i
	_check(bat >= 0, "the table has a bat")
	var at: Vector3 = _world.prop_info(bat)["position"]
	_pose(AIM_HAND, Basis.IDENTITY, false, false, _world.start_object_view().position, false)
	await _frames(1)
	_pose(AIM_HAND, Basis.IDENTITY, false, false, _world.start_object_view().position, true)
	await _frames(1)
	_pose(at, Basis.IDENTITY, false, false, _waving(), false)
	await _frames(1)
	_pose(at, Basis.IDENTITY, true, false, _waving(), false)
	await _frames(1)
	_check(_world.prop_info(bat)["state"] == "held_right", "the right hand holds the bat")
	var sounds: Dictionary = _world.sound_info()["counts"]
	_check(_hapt("deflect", "right") == 0 and int(sounds["deflect"]) == 0, "nothing deflected yet")
	# Held upright by its middle at eye height, 6 m/s between 35 and 75 cm ahead.
	# The bat lies along the fist, which is GRIP_TILT (gloves.rs) up from the aim.
	var upright := Basis(Vector3.RIGHT, PI / 2 - 1.05)
	var frames := 0
	var toward := Vector3.FORWARD
	var hand := Vector3.ZERO
	_check(_bullets_of(true).is_empty(), "no bullet of the player's yet")
	while _world.event_count("BulletDeflected") == 0 and _world.phase() == "playing" and frames < 3000:
		var nearest: Vector3 = _world.enemy_info(0)["head"]
		for b in _bullets_of(false):
			if b.distance_to(HEAD) < nearest.distance_to(HEAD):
				nearest = b
		toward = Vector3(nearest.x - HEAD.x, 0, nearest.z - HEAD.z).normalized()
		var ahead := 0.35 + 0.05 * absf(float(frames % 16) - 8.0)
		hand = HEAD + toward * ahead
		_pose(hand, upright, true, false, _waving(), false)
		await _frames(1)
		frames += 1
	_check(_world.event_count("BulletDeflected") == 1, "the swung bat deflects a bullet (%d frames)" % frames)
	_check(_world.event_count("PlayerKilled") == 0, "before any hits the player")
	_check(_hapt("deflect", "right") == 1 and _hapt("deflect", "left") == 0, "a pulse in the hand that swung")
	var sound := _world.sound_info()
	_check(int((sound["counts"] as Dictionary)["deflect"]) == 1, "one knock")
	_check(sound["last"] == "deflect" and sound["last_bus"] == "Player", "on the Player bus (%s)" % sound)
	# On the bat's side, not at the hand in its middle.
	var off: Vector3 = (sound["last_at"] as Vector3) - hand
	off.y = 0.0
	_check(
		off.length() > 0.02 and off.length() < 0.12, "where the bullet met the bat (%.3f m off its axis)" % off.length()
	)
	var before := _bullets_of(true)
	_check(before.size() == 1, "the bullet is drawn as the player's (%d)" % before.size())
	_pose(hand, upright, true, false, _waving(), false)
	await _frames(1)
	var after := _bullets_of(true)
	_check(after.size() == 1, "and still flies")
	if before.size() == 1 and after.size() == 1:
		var way := (after[0] - before[0]).normalized()
		_check(way.dot(toward) > 0.5, "back, away from the player (%s, the enemy %s)" % [way, toward])
	_rig.script_poses([])


func _bot_playthrough() -> void:
	var core := GameWorld.core_bot_run(BOT_MAX_FRAMES)
	_check(core["phase"] == "won", "the core's bot wins the arena")
	var nodes := root.get_tree().get_node_count()
	_world.set_bot(true)
	var frames := 0
	var most_drawn := 0
	while _world.phase() != "won" and _world.phase() != "dead" and frames < BOT_MAX_FRAMES:
		await _frames(1)
		frames += 1
		if frames % 50 == 0:
			most_drawn = maxi(most_drawn, _drawn_bullets())
			_check(root.get_tree().get_node_count() == nodes, "no node made in play (frame %d)" % frames)
	_check(_world.phase() == "won", "the bot plays the level to Won (%d frames)" % frames)
	_check(_world.step_count() == int(core["ticks"]), "in as many steps as the core's run (%d)" % _world.step_count())
	_check(_world.digest() == int(core["digest"]), "ending in the same state as the core's run")
	_check(_world.event_count("EnemyKilled") == 9, "nine kills")
	_check(_world.event_count("WaveCleared") == 3 and _world.event_count("LevelWon") == 1, "three waves, one win")
	_check(_world.event_count("PlayerKilled") == 0, "never killed")
	_check(_world.enemies_shown() == 0, "no enemy shown after the last kill")
	_check(most_drawn >= 1, "bullets were drawn")
	var tint := _world.room_tint()
	_check(tint.r > 1.2 and tint.r > tint.b, "the lamps burn up warm when won (%s)" % tint)
	_check(_world.start_object_view().visible, "the start object comes back")
	_check(_world.haptic_total() >= 9, "haptics fired (%d)" % _world.haptic_total())
	var seen := {}
	var spammed := false
	for p: Dictionary in _world.haptic_log():
		var key := "%s %d" % [p["hand"], p["at_usec"]]
		spammed = spammed or seen.has(key)
		seen[key] = true
	_check(not spammed, "at most one pulse a hand a tick")
	var cost := _world.bridge_cost()
	_check(int(cost["ticks"]) == _world.step_count(), "every step is timed")
	_check(int(cost["buffer_moves"]) == 0, "the bullet buffer is never copied on write")

	# Grabbing the start object again restarts in place and plays on.
	# A strong pulse asked for each frame on the left: the restart drops it, and the new run's start
	# pulse goes on both hands.
	var restarted := _world.event_count("Restarted")
	frames = 0
	while _world.event_count("Restarted") == restarted and frames < 10:
		_world.want_pulse(0, "punch")
		await _frames(1)
		frames += 1
	_check(_world.event_count("Restarted") == restarted + 1, "the bot's grab restarts the level")
	_check(
		_last_pulse("left") == "start", "a start pulse on the left, the old run's dropped (%s)" % _last_pulse("left")
	)
	_check(_last_pulse("right") == "start", "and on the right (%s)" % _last_pulse("right"))
	_check(_world.phase() == "playing", "and starts it at once")
	var room_tint := _world.room_tint()
	_check(room_tint.is_equal_approx(Color.WHITE), "the tint is cleared")
	await _frames(300)
	_check(root.get_tree().get_node_count() == nodes, "still no node made")

	# restart_level() goes back to Start, in place.
	_world.set_bot(false)
	_world.restart_level()
	_check(_world.phase() == "start", "restart_level returns to Start")
	_check(_world.world_usec() == 0, "with world time back at 0")
	_check(_world.live_bullets() == 0 and _drawn_bullets() == 0, "no bullet left or drawn")
	_check(_world.enemies_shown() == 0, "no enemy shown")
	_check(_world.casings().is_empty(), "no spent case left")
	_check(_world.start_object_view().visible, "the start object shows")
	var resting := 0
	for i in _world.prop_count():
		if _world.prop_info(i)["state"] == "resting":
			resting += 1
	_check(resting == 7, "the table's props are back (%d resting)" % resting)
	var placed := 0
	for i in _world.prop_count():
		var p: Vector3 = _world.prop_info(i)["position"]
		var off := _world.prop_view(i).position - p
		if _world.prop_info(i)["state"] != "resting":
			continue
		if Vector2(off.x, off.z).length() < 0.002:
			placed += 1
		# Drawn lying on the table's top (0.75 m): not through it, not over it.
		var view := _world.prop_view(i)
		var box := view.transform * view.mesh.get_aabb()
		var kind: String = _world.prop_info(i)["kind"]
		_check_near(box.position.y, 0.75, 1e-3, "the %s rests on the table" % kind)
		if kind in ["pistol", "shotgun", "smg"]:
			_check(box.size.y < 0.06, "the %s lies on its side (%.3f m high)" % [kind, box.size.y])
	_check(placed == 7, "their views with them (%d)" % placed)
	_check(root.get_tree().get_node_count() == nodes, "the same nodes after restarting")
	_check(_game.rig() == _rig, "the same rig")
