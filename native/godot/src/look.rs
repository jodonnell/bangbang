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
//!   Plain props in light naturals (green bottle, cream mug, pewter ashtray, pale wooden bat).
//! - **The start object: a mint winding key**, unshaded. Muzzle flashes pale yellow-white.
//! - **Bursts** are brass cogs, steel springs, teal panels and the clock face.
//! - **Death:** a dark red flash around the head, and the lamps burn low and red; on a **win** they
//!   burn up bright and warm (the room's tint).
//!
//! **Materials**, all opaque and without real-time light: the room is unshaded with its light in
//! its vertex colours; everything that is metal or wood shares [`clockwork`], an unshaded shader
//! with a fixed warm-above, indigo-below light worked out per vertex, whose marked parts (an
//! enemy's key and clock hands, the gears on the walls) turn on effects time; bullets and flashes
//! are plain unshaded colours; the wrist gauge has a small shader. Only the gloves (`player_rig.rs`)
//! use the scene's one light. No textures, no shadows.

use godot::classes::base_material_3d::{Flags, ShadingMode};
use godot::classes::{Shader, ShaderMaterial, StandardMaterial3D};
use godot::prelude::*;

pub(crate) const FLOOR: Color = Color::from_rgb(0.085, 0.066, 0.15);
pub(crate) const WALL: Color = Color::from_rgb(0.085, 0.080, 0.23);
/// The walls below the dado rail.
pub(crate) const WAINSCOT: Color = Color::from_rgb(0.055, 0.045, 0.13);
pub(crate) const CEILING: Color = Color::from_rgb(0.05, 0.05, 0.14);
pub(crate) const COVER: Color = Color::from_rgb(0.20, 0.09, 0.045);
pub(crate) const TABLE: Color = Color::from_rgb(0.19, 0.085, 0.04);
pub(crate) const DOORWAY: Color = Color::from_rgb(0.002, 0.002, 0.005);
/// The scenery on the walls: dim, so it never competes with an enemy in front of it.
pub(crate) const FRAME: Color = Color::from_rgb(0.20, 0.12, 0.045);
pub(crate) const GEAR: Color = Color::from_rgb(0.15, 0.09, 0.06);
pub(crate) const GEAR_HUB: Color = Color::from_rgb(0.05, 0.035, 0.04);
pub(crate) const WALL_DIAL: Color = Color::from_rgb(0.03, 0.035, 0.09);
pub(crate) const WALL_MARK: Color = Color::from_rgb(0.30, 0.19, 0.07);
pub(crate) const LAMP_SHADE: Color = Color::from_rgb(0.02, 0.16, 0.15);
pub(crate) const LAMP_BULB: Color = Color::from_rgb(1.0, 0.72, 0.34);

pub(crate) const BRASS: Color = Color::from_rgb(0.78, 0.47, 0.13);
pub(crate) const BRASS_DARK: Color = Color::from_rgb(0.30, 0.16, 0.05);
pub(crate) const ENAMEL: Color = Color::from_rgb(0.01, 0.42, 0.40);
pub(crate) const DIAL: Color = Color::from_rgb(0.80, 0.74, 0.55);
pub(crate) const DIAL_HAND: Color = Color::from_rgb(0.03, 0.025, 0.05);
pub(crate) const SPRING: Color = Color::from_rgb(0.62, 0.66, 0.74);
/// The gauge's backing.
pub(crate) const BACKING: Color = Color::from_rgb(0.03, 0.03, 0.05);

pub(crate) const ENEMY_BULLET_HEAD: Color = Color::from_rgb(1.0, 0.98, 0.85);
pub(crate) const ENEMY_BULLET_TAIL: Color = Color::from_rgb(1.0, 0.55, 0.08);

pub(crate) const GUN: Color = Color::from_rgb(0.42, 0.48, 0.58);
pub(crate) const GUN_SLIDE: Color = Color::from_rgb(0.72, 0.78, 0.86);
pub(crate) const BOTTLE: Color = Color::from_rgb(0.10, 0.50, 0.22);
pub(crate) const MUG: Color = Color::from_rgb(0.80, 0.74, 0.62);
pub(crate) const ASHTRAY: Color = Color::from_rgb(0.36, 0.38, 0.44);
pub(crate) const BAT: Color = Color::from_rgb(0.70, 0.46, 0.22);

pub(crate) const START: Color = Color::from_rgb(0.12, 0.95, 0.55);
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

/// The fixed light on everything that isn't the room, for a world-space normal: warm lamplight
/// from above and in front, indigo from below. Shared by [`clockwork`] and the bursts.
pub(crate) const LIGHT: &str = r"
vec3 lamplight(vec3 n) {
	float l = dot(n, normalize(vec3(0.35, 0.75, 0.55))) * 0.5 + 0.5;
	return mix(vec3(0.20, 0.20, 0.42), vec3(1.15, 1.0, 0.82), l * l);
}

vec3 turn(vec3 v, vec3 axis, float a) {
	return v * cos(a) + cross(axis, v) * sin(a) + axis * dot(axis, v) * (1.0 - cos(a));
}
";

const CLOCKWORK_SHADER: &str = r"
// The effects time (s): world time in play (game_world.rs).
global uniform float fx_time;

varying vec3 shade;

void vertex() {
	vec3 n = NORMAL;
	#ifdef TURNING
	// CUSTOM0: a pivot and a rate (rad/s); CUSTOM1: the axis (mesh.rs, MeshBuilder::spin).
	if (CUSTOM0.w != 0.0) {
		float a = mod(fx_time * CUSTOM0.w, 6.2831853);
		VERTEX = CUSTOM0.xyz + turn(VERTEX - CUSTOM0.xyz, CUSTOM1.xyz, a);
		n = turn(n, CUSTOM1.xyz, a);
	}
	#endif
	shade = COLOR.rgb * lamplight(normalize(mat3(MODEL_MATRIX) * n));
	#ifdef TURNING
	// CUSTOM1.w: gives its own light (mesh.rs, MeshBuilder::glow).
	shade = mix(shade, COLOR.rgb, CUSTOM1.w);
	#endif
}

void fragment() {
	ALBEDO = shade;
}
";

/// Vertex-coloured metal and wood under the fixed light: props, enemies, scenery. With `turning`,
/// for meshes made by `MeshBuilder::commit_custom`, the parts marked by `MeshBuilder::spin` turn.
pub(crate) fn clockwork(turning: bool) -> Gd<ShaderMaterial> {
    let define = if turning { "#define TURNING\n" } else { "" };
    shader_material(&format!(
        "shader_type spatial;\nrender_mode unshaded;\n{define}{LIGHT}{CLOCKWORK_SHADER}"
    ))
}

/// A material of its own for shader `code`.
pub(crate) fn shader_material(code: &str) -> Gd<ShaderMaterial> {
    let mut shader = Shader::new_gd();
    shader.set_code(code);
    let mut m = ShaderMaterial::new_gd();
    m.set_shader(&shader);
    m
}

/// The room's: unshaded, its light already in its vertex colours, which are sRGB (dark colours
/// keep more of their 8 bits that way). Its albedo is the tint.
pub(crate) fn baked() -> Gd<StandardMaterial3D> {
    let mut m = glow();
    m.set_flag(Flags::SRGB_VERTEX_COLOR, true);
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
