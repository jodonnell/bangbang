//! The game's look: the palette and the few shared materials every view draws with.
//!
//! **Setting:** a clock workshop at night. Brass wind-up automatons come out of the dark at you.
//!
//! **Palette:** deep indigo, warm amber lamplight, and brass with teal enamel for the threats:
//!
//! - **Room:** indigo walls, floor and ceiling, lit by pools of amber lamplight baked into the
//!   vertex colours at load (`room.rs`); dark wood benches and cover; near-black doorways in dim
//!   brass frames. Big slow gears and clocks on the walls (`scenery.rs`), kept dim.
//! - **Enemies: aged brass with teal enamel panels**, an ivory clock face for a head, far brighter
//!   than anything behind them. While one aims, its clock face fills with **amber light**.
//! - **Enemy bullets: hot yellow**, unshaded, white at the head fading to orange along the trail:
//!   the brightest thing in view.
//! - **Player bullets: cyan**, unshaded (the bullet shader, `bullet_field.rs`), so your own shots
//!   never read as threats.
//! - **Guns: pale steel**, the one cold light grey, so they read against wood, brass and dark.
//!   The pistol (`pistol.rs`) adds a blued frame, brass, walnut and cyan dots on its sights.
//!   Plain props in light naturals (green bottle, cream mug, pewter ashtray, pale wooden bat).
//! - **The start object: a mint winding key**, half its own light. Muzzle flashes pale yellow-white.
//! - **Bursts** are brass cogs, steel springs, teal panels and the clock face.
//! - **Death:** a dark red flash around the head, and the lamps burn low and red; on a **win** they
//!   burn up bright and warm (the room's tint).
//!
//! - **Gloves: tan leather** with dark fingertips, the cuff's band blue on the left, orange on the
//!   right (`gloves.rs`).
//!
//! **Materials**, none with real-time light: the room is unshaded with its light and shadows in its
//! vertex colours, under a texture of planks, wallpaper and panelling made at load (`surfaces.rs`)
//! whose relief and varnish catch the lamps ([`baked`]); everything that is metal, wood or leather
//! is lit by [`light`]: warm from the nearest lamps, indigo away from them, with a lamp's highlight
//! and a made-up reflection of the room, as strong as the colour's gloss ([`glossy`]).
//! Most share [`clockwork`], whose marked parts (an enemy's key and clock hands, the gears on the
//! walls) turn on effects time. Bullets and flashes are plain unshaded colours; the wrist gauge has
//! a small shader. Two things blend: the enemies' shadows ([`shadow`]), and the lamps' halos,
//! their shafts of light and the dust in them ([`air`]).

use std::fmt::Write;

use godot::classes::base_material_3d::{Flags, ShadingMode, Transparency};
use godot::classes::{Shader, ShaderMaterial, StandardMaterial3D};
use godot::prelude::*;

use crate::room::LAMPS;
use crate::surfaces;

/// A colour with `gloss` (0 matte, 1 polished metal), which [`light`]'s `finish` reads from its
/// alpha: a plain colour's alpha of 1 is matte. Nothing drawn with it blends.
const fn glossy(r: f32, g: f32, b: f32, gloss: f32) -> Color {
    Color::from_rgba(r, g, b, 1.0 - gloss)
}

pub(crate) const FLOOR: Color = Color::from_rgb(0.088, 0.054, 0.076);
pub(crate) const WALL: Color = Color::from_rgb(0.085, 0.080, 0.21);
/// The walls below the dado rail.
pub(crate) const WAINSCOT: Color = Color::from_rgb(0.085, 0.050, 0.075);
pub(crate) const CEILING: Color = Color::from_rgb(0.05, 0.05, 0.14);
pub(crate) const COVER: Color = Color::from_rgb(0.20, 0.09, 0.045);
pub(crate) const TABLE: Color = Color::from_rgb(0.19, 0.085, 0.04);
pub(crate) const DOORWAY: Color = Color::from_rgb(0.002, 0.002, 0.005);
/// The scenery on the walls: dim, so it never competes with an enemy in front of it.
pub(crate) const FRAME: Color = glossy(0.40, 0.24, 0.09, 0.6);
/// The rail and skirting, the ceiling's beams, and the brass edging of the bench and the cover.
pub(crate) const TRIM: Color = glossy(0.24, 0.125, 0.085, 0.4);
pub(crate) const BEAM: Color = glossy(0.21, 0.12, 0.10, 0.1);
pub(crate) const EDGE: Color = glossy(0.42, 0.25, 0.08, 0.7);
pub(crate) const GEAR: Color = glossy(0.30, 0.18, 0.09, 0.6);
pub(crate) const GEAR_HUB: Color = glossy(0.12, 0.08, 0.07, 0.5);
pub(crate) const WALL_DIAL: Color = glossy(0.045, 0.065, 0.12, 0.25);
pub(crate) const WALL_MARK: Color = Color::from_rgb(0.46, 0.31, 0.13);
pub(crate) const LAMP_SHADE: Color = glossy(0.03, 0.26, 0.24, 0.6);
pub(crate) const LAMP_BULB: Color = Color::from_rgb(1.0, 0.72, 0.34);

pub(crate) const BRASS: Color = glossy(0.78, 0.47, 0.13, 0.75);
pub(crate) const BRASS_DARK: Color = glossy(0.30, 0.16, 0.05, 0.6);
pub(crate) const ENAMEL: Color = glossy(0.01, 0.42, 0.40, 0.5);
pub(crate) const DIAL: Color = glossy(0.80, 0.74, 0.55, 0.15);
pub(crate) const DIAL_HAND: Color = Color::from_rgb(0.03, 0.025, 0.05);
pub(crate) const SPRING: Color = glossy(0.62, 0.66, 0.74, 0.85);
/// The gauge's backing.
pub(crate) const BACKING: Color = Color::from_rgb(0.03, 0.03, 0.05);

/// An enemy's bullet: its tip, its widest part and the end of its trail.
pub(crate) const ENEMY_BULLET: [Color; 3] = [
    Color::from_rgb(1.0, 1.0, 0.92),
    Color::from_rgb(1.0, 0.86, 0.38),
    Color::from_rgb(0.95, 0.22, 0.02),
];

pub(crate) const GUN: Color = glossy(0.42, 0.48, 0.58, 0.6);
pub(crate) const GUN_SLIDE: Color = glossy(0.72, 0.78, 0.86, 0.8);
pub(crate) const BOTTLE: Color = glossy(0.10, 0.50, 0.22, 0.9);
pub(crate) const MUG: Color = glossy(0.80, 0.74, 0.62, 0.4);
pub(crate) const ASHTRAY: Color = glossy(0.36, 0.38, 0.44, 0.7);
pub(crate) const BAT: Color = glossy(0.70, 0.46, 0.22, 0.3);

pub(crate) const BAT_GRIP: Color = Color::from_rgb(0.10, 0.06, 0.05);
pub(crate) const GUN_GRIP: Color = glossy(0.22, 0.10, 0.045, 0.3);
pub(crate) const GUN_DARK: Color = glossy(0.10, 0.11, 0.14, 0.5);
/// The pistol's frame, its handle, the inside of its barrel, its wheels' bearings, and the lit dots on
/// its sights (the cyan of the player's own bullets).
pub(crate) const GUN_BLUE: Color = glossy(0.30, 0.38, 0.56, 0.8);
pub(crate) const WALNUT: Color = glossy(0.46, 0.21, 0.09, 0.45);
pub(crate) const BORE: Color = Color::from_rgb(0.012, 0.012, 0.018);
pub(crate) const RUBY: Color = glossy(0.85, 0.04, 0.12, 0.8);
/// A bullet in its case.
pub(crate) const COPPER: Color = glossy(0.72, 0.30, 0.14, 0.7);
/// A shotgun shell's hull.
pub(crate) const SHELL: Color = glossy(0.62, 0.05, 0.04, 0.45);
pub(crate) const SIGHT: Color = Color::from_rgb(0.35, 0.95, 1.0);
pub(crate) const LABEL: Color = Color::from_rgb(0.72, 0.64, 0.44);
pub(crate) const CORK: Color = Color::from_rgb(0.42, 0.26, 0.13);
pub(crate) const COFFEE: Color = glossy(0.05, 0.022, 0.01, 0.6);
pub(crate) const ASH: Color = Color::from_rgb(0.08, 0.08, 0.09);

pub(crate) const LEATHER: Color = glossy(0.52, 0.33, 0.17, 0.22);
pub(crate) const LEATHER_TIP: Color = glossy(0.17, 0.09, 0.05, 0.35);
pub(crate) const CUFF_INSIDE: Color = Color::from_rgb(0.02, 0.012, 0.015);
/// The gloves' cuff bands, left and right.
pub(crate) const CUFFS: [Color; 2] = [glossy(0.06, 0.28, 0.75, 0.5), glossy(0.80, 0.22, 0.04, 0.5)];

pub(crate) const START: Color = glossy(0.10, 0.80, 0.46, 0.6);
pub(crate) const FLASH: Color = Color::from_rgb(1.0, 0.95, 0.70);
/// The telegraph's light: the aiming enemy's clock face, and the glint at its muzzle.
pub(crate) const AMBER: Color = Color::from_rgb(1.0, 0.42, 0.02);
pub(crate) const GLINT: Color = Color::from_rgb(1.0, 0.85, 0.45);
/// The death flash around the head, and the end messages.
pub(crate) const DEATH_FLASH: Color = Color::from_rgb(0.85, 0.05, 0.08);
pub(crate) const MESSAGE_DEAD: Color = Color::from_rgb(1.0, 0.45, 0.32);
pub(crate) const MESSAGE_WON: Color = Color::from_rgb(1.0, 0.86, 0.50);

/// The room's tint (its material's albedo, multiplied into the baked light) by the level's state:
/// none in play, the lamps bright when won, low and red when dead.
pub(crate) const TINT_NONE: Color = Color::from_rgb(1.0, 1.0, 1.0);
pub(crate) const TINT_WON: Color = Color::from_rgb(1.5, 1.15, 0.75);
pub(crate) const TINT_DEAD: Color = Color::from_rgb(0.75, 0.34, 0.36);

/// The gauge's colours: slow time (cold blue) to real time (white).
const GAUGE_SHADER: &str = r"
shader_type spatial;
render_mode unshaded, cull_disabled;

// The world's time scale, 0 to 1: the bar's fill. Set from Rust when it changes.
uniform float fill : hint_range(0.0, 1.0) = 1.0;

void vertex() {
	// The bar runs along x from -0.5 to 0.5 (scaled by the node); its right end follows the fill.
	if (VERTEX.x > 0.0) {
		VERTEX.x = -0.5 + fill;
	}
}

void fragment() {
	ALBEDO = mix(vec3(0.15, 0.45, 1.0), vec3(1.0), fill);
}
";

/// The light on everything that isn't the room: `finish` gives a colour (its alpha 1 minus its
/// gloss, [`glossy`]) the light of a world-space normal `n` seen along `view` (from the surface to
/// the eye) under `lamp` (from `lamps`, worked out per vertex: the way to the lamps, the near ones
/// first, and how strong they are there): warm on the lamps' side, indigo away from them, and for a
/// gloss the lamp's highlight, the room's reflection (a lit floor, dark walls, a warm band
/// overhead) and a cool rim. It never gets dark: an enemy stands out wherever it is. Shared by
/// [`clockwork`], the bursts, the start object and the gloves ([`light`]). Worked out per pixel: a
/// few dot products in half precision, no texture.
const FINISH: &str = r"
mediump vec3 finish(mediump vec4 color, mediump vec3 n, mediump vec3 view, mediump vec4 lamp) {
	mediump vec3 to_lamp = normalize(lamp.xyz);
	mediump float l = dot(n, to_lamp) * 0.5 + 0.5;
	mediump vec3 light = mix(vec3(0.13, 0.13, 0.33), vec3(1.2, 1.0, 0.78) * lamp.w, l * l);
	mediump float gloss = 1.0 - color.a;
	mediump vec3 r = reflect(-view, n);
	mediump float c = max(dot(r, to_lamp), 0.0);
	mediump float c4 = c * c * c * c;
	mediump float c16 = c4 * c4 * c4 * c4;
	mediump vec3 room = mix(vec3(0.42, 0.24, 0.15), vec3(0.10, 0.10, 0.24), smoothstep(-0.55, -0.02, r.y));
	room = mix(room, vec3(1.05, 0.82, 0.52), smoothstep(0.02, 0.6, r.y));
	room += vec3(2.1, 1.65, 1.05) * (c16 * lamp.w);
	mediump float edge = 1.0 - max(dot(n, view), 0.0);
	mediump float rim = edge * edge * edge;
	// Metal reflects in its own colour; the highlight's core and the rim are the light's.
	mediump vec3 shine = color.rgb * room * 1.5 + vec3(1.0, 0.86, 0.62) * (c16 * c16 * c16 * 0.8 * lamp.w);
	return mix(color.rgb * light, shine, gloss * 0.65) + vec3(0.10, 0.12, 0.26) * (rim * (0.25 + gloss * 0.5));
}

vec3 turn(vec3 v, vec3 axis, float a) {
	return v * cos(a) + cross(axis, v) * sin(a) + axis * dot(axis, v) * (1.0 - cos(a));
}
";

/// What a shader lit by the lamps starts with: [`FINISH`], and `lamps`, written out lamp by lamp.
pub(crate) fn light() -> String {
    // From straight above and in front where no lamp is near.
    let mut code = String::from(
        "vec4 lamps(vec3 p) {\n\tvec3 way = vec3(0.04, 0.09, 0.06);\n\tfloat sum = 0.0;\n\tvec3 d;\n\tfloat a;\n",
    );
    for lamp in LAMPS {
        let _ = write!(
            code,
            "\td = vec3({:?}, {:?}, {:?}) - p;\n\ta = 1.0 / (0.35 + dot(d, d));\n\
             \tway += d * (a * a);\n\tsum += a;\n",
            lamp.x, lamp.y, lamp.z
        );
    }
    code.push_str("\treturn vec4(normalize(way), min(0.72 + 0.42 * sum, 1.35));\n}\n");
    code.push_str(FINISH);
    code
}

const CLOCKWORK_SHADER: &str = r"
// The effects time (s): world time in play (game_world.rs).
global uniform float fx_time;

varying mediump vec3 world_normal;
varying vec3 to_eye;
varying mediump vec4 lamp;
varying float own_light;

void vertex() {
	vec3 n = NORMAL;
	own_light = 0.0;
	#ifdef TURNING
	// CUSTOM0: a pivot and a rate (rad/s); CUSTOM1: the axis (mesh.rs, MeshBuilder::spin).
	if (CUSTOM0.w != 0.0) {
		float a = mod(fx_time * CUSTOM0.w, 6.2831853);
		VERTEX = CUSTOM0.xyz + turn(VERTEX - CUSTOM0.xyz, CUSTOM1.xyz, a);
		n = turn(n, CUSTOM1.xyz, a);
	}
	// CUSTOM1.w: gives its own light (mesh.rs, MeshBuilder::glow).
	own_light = CUSTOM1.w;
	#endif
	world_normal = mat3(MODEL_MATRIX) * n;
	vec3 world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	to_eye = CAMERA_POSITION_WORLD - world;
	lamp = lamps(world);
}

void fragment() {
	vec3 lit = finish(COLOR, normalize(world_normal), normalize(to_eye), lamp);
	ALBEDO = mix(lit, COLOR.rgb, own_light);
}
";

/// Vertex-coloured metal and wood under the fixed light: props, enemies, scenery. With `turning`,
/// for meshes made by `MeshBuilder::commit_custom`, the parts marked by `MeshBuilder::spin` turn.
pub(crate) fn clockwork(turning: bool) -> Gd<ShaderMaterial> {
    let define = if turning { "#define TURNING\n" } else { "" };
    shader_material(&format!(
        "shader_type spatial;\nrender_mode unshaded;\n{define}{}{CLOCKWORK_SHADER}",
        light()
    ))
}

/// What hangs in the air, added to what is behind it, all in one draw (`scenery::air`): the lamps'
/// halos and the dust, discs that turn to the eye, and the shafts of light under the lamps.
const AIR_SHADER: &str = r"
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never;

// The effects time (s): the dust hangs still when the world does.
global uniform float fx_time;

varying float bright;

void vertex() {
	bright = COLOR.r;
	if (CUSTOM1.w < 0.0) {
		// A shaft's side: brightest where the eye looks through the most of it, gone near the eye.
		vec3 to_eye = CAMERA_POSITION_WORLD - VERTEX;
		float far = length(to_eye);
		vec3 side = vec3(to_eye.x, 0.0, to_eye.z) / max(length(to_eye.xz), 0.001);
		bright *= abs(dot(NORMAL, side)) * smoothstep(0.5, 1.6, far);
		POSITION = PROJECTION_MATRIX * (VIEW_MATRIX * vec4(VERTEX, 1.0));
	} else {
		// CUSTOM0: the disc's middle (drawn about the origin) and how far a mote drifts (m, 0 for a
		// halo). CUSTOM1: how fast it drifts each way (rad a second), and where it starts.
		vec3 middle = CUSTOM0.xyz + sin(CUSTOM1.xyz * fx_time + CUSTOM1.w * vec3(1.0, 2.3, 3.7)) * CUSTOM0.w;
		vec3 seen = (VIEW_MATRIX * vec4(middle, 1.0)).xyz;
		vec3 disc = VERTEX;
		if (CUSTOM0.w > 0.0) {
			// Never smaller than about a pixel, only dimmer; gone near the eye.
			float far = length(seen);
			float size = max(1.0, far * 0.45);
			disc *= size;
			bright *= 1.7 * smoothstep(0.25, 0.7, far) / size;
		}
		POSITION = PROJECTION_MATRIX * vec4(seen + disc, 1.0);
	}
}

void fragment() {
	// From a disc's middle (1) to its rim (0).
	ALBEDO = vec3(1.0, 0.58, 0.24) * (bright * bright * 0.42);
}
";

/// The halos', the dust's and the shafts' material ([`AIR_SHADER`]).
pub(crate) fn air() -> Gd<ShaderMaterial> {
    shader_material(AIR_SHADER)
}

/// The dark under an enemy: vertex colours whose alpha blends over the floor.
pub(crate) fn shadow() -> Gd<StandardMaterial3D> {
    let mut m = glow();
    m.set_transparency(Transparency::ALPHA);
    m
}

/// A material of its own for shader `code`.
pub(crate) fn shader_material(code: &str) -> Gd<ShaderMaterial> {
    let mut shader = Shader::new_gd();
    shader.set_code(code);
    let mut m = ShaderMaterial::new_gd();
    m.set_shader(&shader);
    m
}

/// The room: its light is baked into its vertex colours (sRGB, so dark colours keep more of their 8
/// bits) and the [`surfaces`] texture laid over them. The texture's relief is lit from where most of
/// the baked light comes from, and its gloss mirrors each lamp, so the varnish shines where the eye
/// moves. The lamps' mirror images are worked out per pixel, and only here.
const ROOM_SHADER: &str = r"
uniform sampler2DArray surfaces : filter_linear_mipmap_anisotropic, repeat_enable;
// The level's state: multiplied into everything (TINT_*).
uniform vec3 tint = vec3(1.0);

// Half precision wherever it will do, and nothing interpolated that is the same over a face: this
// shader covers nearly every pixel, and on the Quest its cost is the frame's.
varying vec3 at;
varying flat mediump vec3 normal;
varying flat mediump vec3 along;
varying flat mediump vec3 across;
varying flat mediump float layer;
varying mediump vec3 toward;
varying mediump vec4 baked;

void vertex() {
	// CUSTOM0: the way the texture's x runs, and its layer. CUSTOM1: the way to the light, and how
	// glossy the surface is, less where the lamps don't reach (room.rs). The room isn't moved.
	at = VERTEX;
	normal = NORMAL;
	along = CUSTOM0.xyz;
	across = abs(cross(NORMAL, CUSTOM0.xyz));
	toward = CUSTOM1.xyz;
	layer = CUSTOM0.w;
	baked = vec4(COLOR.rgb * COLOR.rgb, CUSTOM1.w);
}

void fragment() {
	mediump vec4 s = texture(surfaces, vec3(UV, layer));
	mediump vec2 slope = (s.rg * 2.0 - 1.0) * STEEPEST;
	mediump vec3 n = normalize(normal - along * slope.x - across * slope.y);
	mediump vec3 light = normalize(toward);
	// How much more or less light the relief catches than the flat surface.
	mediump float relief = clamp(dot(n, light) / max(dot(normal, light), 0.3), 0.0, 1.7);
	mediump vec3 color = baked.rgb * (s.b * s.b * mix(0.25, 1.0, relief));
	mediump vec3 view = normalize(CAMERA_POSITION_WORLD - at);
	mediump vec3 r = reflect(-view, n);
	mediump float edge = 1.0 - max(dot(n, view), 0.0);
	mediump float gloss = s.a * baked.a * (0.2 + 0.8 * edge * edge * edge);
	color += (vec3(1.0, 0.56, 0.22) * mirrored(at, r) + vec3(0.02, 0.022, 0.06)) * gloss;
	// Compatibility shows an unshaded colour as it is, so it is encoded here; Mobile encodes it.
	color = sqrt(color);
	// A little noise, about a step of the display's 8 bits: no bands in the dark.
	float grain = fract(52.9829189 * fract(dot(FRAGCOORD.xy, vec2(0.06711056, 0.00583715))));
	color = (color + (grain - 0.5) * 0.006) * tint;
	ALBEDO = OUTPUT_IS_SRGB ? color : color * color;
}
";

/// The shader function `mirrored`: how bright the lamps look from `p` along `r` (unit), a sharp
/// image in a soft one. Written out lamp by lamp: indexing a constant array in a loop went wrong in
/// one eye on the Quest (`gloves.rs`).
pub(crate) fn mirrored() -> String {
    let mut code = String::from(
        "mediump float mirrored(vec3 p, mediump vec3 r) {\n\tmediump float sum = 0.0;\n\tmediump vec3 d;\n\t\
         mediump float a;\n\tmediump float c;\n",
    );
    for lamp in LAMPS {
        let _ = write!(
            code,
            "\td = vec3({:?}, {:?}, {:?}) - p;\n\ta = inversesqrt(dot(d, d));\n\
             \tc = max(dot(r, d) * a, 0.0);\n\tc *= c; c *= c; c *= c; c *= c;\n\
             \ta = min(a, 1.0) * c;\n\tc *= c; c *= c; c *= c;\n\tsum += a * (0.9 + 7.0 * c);\n",
            lamp.x, lamp.y, lamp.z
        );
    }
    code.push_str("\treturn sum;\n}\n");
    code
}

/// The room's material ([`ROOM_SHADER`]).
pub(crate) fn baked() -> Gd<ShaderMaterial> {
    let mut m = shader_material(&format!(
        "shader_type spatial;\nrender_mode unshaded;\nconst float STEEPEST = {:?};\n{}{ROOM_SHADER}",
        surfaces::STEEPEST,
        mirrored()
    ));
    // After everything else that is opaque: what stands in front of it spares its pixels.
    m.set_render_priority(1);
    if let Some(texture) = surfaces::texture() {
        m.set_shader_parameter("surfaces", &texture.to_variant());
    }
    m
}

/// Vertex-coloured (and instance-coloured), unshaded: bullets, flashes, the telegraph's lights.
pub(crate) fn glow() -> Gd<StandardMaterial3D> {
    let mut m = StandardMaterial3D::new_gd();
    m.set_shading_mode(ShadingMode::UNSHADED);
    m.set_flag(Flags::ALBEDO_FROM_VERTEX_COLOR, true);
    m.set_albedo(TINT_NONE);
    m
}

/// The wrist gauge's bar: its fill follows the `fill` uniform.
pub(crate) fn gauge() -> Gd<ShaderMaterial> {
    shader_material(GAUGE_SHADER)
}
