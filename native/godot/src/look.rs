//! The game's look: the palette and the few shared materials every view draws with.
//!
//! **Palette** (the default decision: a plain, neutral room; docs/plan.md *Feel and polish*: a two-
//! or three-colour palette in which threats stand out at once). The room is desaturated greys, a
//! little cool, so anything saturated reads against it:
//!
//! - **Room:** floor dark grey, walls light grey, ceiling and cover mid greys, the table a warmer
//!   grey, doorways near black (where enemies come from).
//! - **Enemies: magenta**, the one saturated warm-pink in the scene, with darker legs and a black
//!   visor that shows their facing. Not red, and not glass men.
//! - **Enemy bullets: hot yellow**, unshaded, white at the head fading to orange along the trail:
//!   the brightest thing in view, against grey and against magenta alike.
//! - **Player bullets: cyan**, unshaded (the bullet shader, `bullet_field.rs`), so your own shots
//!   never read as threats.
//! - **Guns: near black** with a grey slide: a hard silhouette against the light walls and the
//!   table. Plain props in muted naturals (green bottle, cream mug, grey ashtray, wooden bat), so
//!   they read as things to pick up without competing with the threats.
//! - **The start object: mint**, unshaded. Muzzle flashes pale yellow-white, unshaded.
//! - **Room tint** on the level's end: a pale green wash when won, a dull red one when dead.
//!
//! **Materials:** the room, props and enemies are vertex-coloured and lit per vertex (flat faces,
//! one material each kind, no textures); bullets, flashes and the start object share one unshaded
//! vertex-coloured material; the wrist gauge has a small shader. No transparency, no shadows.

use godot::classes::base_material_3d::{Flags, ShadingMode};
use godot::classes::{Shader, ShaderMaterial, StandardMaterial3D};
use godot::prelude::*;

pub(crate) const FLOOR: Color = Color::from_rgb(0.30, 0.31, 0.33);
pub(crate) const WALL: Color = Color::from_rgb(0.62, 0.63, 0.65);
pub(crate) const CEILING: Color = Color::from_rgb(0.46, 0.47, 0.49);
pub(crate) const COVER: Color = Color::from_rgb(0.50, 0.51, 0.53);
pub(crate) const TABLE: Color = Color::from_rgb(0.56, 0.53, 0.49);
pub(crate) const DOORWAY: Color = Color::from_rgb(0.07, 0.07, 0.08);

pub(crate) const ENEMY: Color = Color::from_rgb(0.93, 0.13, 0.55);
pub(crate) const ENEMY_LEGS: Color = Color::from_rgb(0.55, 0.07, 0.33);
pub(crate) const ENEMY_VISOR: Color = Color::from_rgb(0.06, 0.06, 0.07);

pub(crate) const ENEMY_BULLET_HEAD: Color = Color::from_rgb(1.0, 0.98, 0.85);
pub(crate) const ENEMY_BULLET_TAIL: Color = Color::from_rgb(1.0, 0.55, 0.08);

pub(crate) const GUN: Color = Color::from_rgb(0.08, 0.08, 0.09);
pub(crate) const GUN_SLIDE: Color = Color::from_rgb(0.30, 0.31, 0.33);
pub(crate) const BOTTLE: Color = Color::from_rgb(0.20, 0.45, 0.30);
pub(crate) const MUG: Color = Color::from_rgb(0.86, 0.83, 0.76);
pub(crate) const ASHTRAY: Color = Color::from_rgb(0.24, 0.24, 0.26);
pub(crate) const BAT: Color = Color::from_rgb(0.70, 0.55, 0.35);

pub(crate) const START: Color = Color::from_rgb(0.25, 1.0, 0.65);
pub(crate) const FLASH: Color = Color::from_rgb(1.0, 0.95, 0.70);

/// The room's tint (its material's albedo, multiplied into the vertex colours) by the level's
/// state: none in play, green when won, red when dead.
pub(crate) const TINT_NONE: Color = Color::from_rgb(1.0, 1.0, 1.0);
pub(crate) const TINT_WON: Color = Color::from_rgb(0.72, 1.0, 0.78);
pub(crate) const TINT_DEAD: Color = Color::from_rgb(1.0, 0.42, 0.40);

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

/// Vertex-coloured, lit per vertex (flat faces): the room, props, enemies.
pub(crate) fn lit() -> Gd<StandardMaterial3D> {
    let mut m = StandardMaterial3D::new_gd();
    m.set_shading_mode(ShadingMode::PER_VERTEX);
    m.set_flag(Flags::ALBEDO_FROM_VERTEX_COLOR, true);
    m.set_albedo(TINT_NONE);
    m
}

/// Vertex-coloured (and instance-coloured), unshaded: bullets, flashes, the start object.
pub(crate) fn glow() -> Gd<StandardMaterial3D> {
    let mut m = StandardMaterial3D::new_gd();
    m.set_shading_mode(ShadingMode::UNSHADED);
    m.set_flag(Flags::ALBEDO_FROM_VERTEX_COLOR, true);
    m.set_albedo(TINT_NONE);
    m
}

/// The wrist gauge's bar: its fill follows the `fill` uniform.
pub(crate) fn gauge() -> Gd<ShaderMaterial> {
    let mut shader = Shader::new_gd();
    shader.set_code(GAUGE_SHADER);
    let mut m = ShaderMaterial::new_gd();
    m.set_shader(&shader);
    m
}
