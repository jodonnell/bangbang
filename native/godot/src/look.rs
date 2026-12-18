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
//! - **The start object: a mint winding key**, half its own light. Muzzle flashes pale yellow-white.
//! - **Bursts** are brass cogs, steel springs, teal panels and the clock face.
//! - **Death:** a dark red flash around the head, and the lamps burn low and red; on a **win** they
//!   burn up bright and warm (the room's tint).
//!
//! - **Gloves: tan leather** with dark fingertips, the cuff's band blue on the left, orange on the
//!   right (`gloves.rs`).
//!
//! **Materials**, none with real-time light: the room is unshaded with its light and shadows in its
//! vertex colours, times one wood-grain texture made at load ([`wood`]); everything that is metal,
//! wood or leather is lit by [`LIGHT`]: a fixed warm-above, indigo-below light with a lamp's
//! highlight and a made-up reflection of the room, as strong as the colour's gloss ([`glossy`]).
//! Most share [`clockwork`], whose marked parts (an enemy's key and clock hands, the gears on the
//! walls) turn on effects time. Bullets and flashes are plain unshaded colours; the wrist gauge has
//! a small shader. Two things blend, both small: the enemies' shadows ([`shadow`]) and the lamps'
//! halos ([`halo`]).

use godot::classes::base_material_3d::{
    Flags, ShadingMode, TextureFilter, TextureParam, Transparency,
};
use godot::classes::image::Format;
use godot::classes::{Image, ImageTexture, Shader, ShaderMaterial, StandardMaterial3D};
use godot::prelude::*;

/// A colour with `gloss` (0 matte, 1 polished metal), which [`LIGHT`]'s `finish` reads from its
/// alpha: a plain colour's alpha of 1 is matte. Nothing drawn with it blends.
const fn glossy(r: f32, g: f32, b: f32, gloss: f32) -> Color {
    Color::from_rgba(r, g, b, 1.0 - gloss)
}

pub(crate) const FLOOR: Color = Color::from_rgb(0.085, 0.066, 0.15);
pub(crate) const WALL: Color = Color::from_rgb(0.085, 0.080, 0.23);
/// The walls below the dado rail.
pub(crate) const WAINSCOT: Color = Color::from_rgb(0.055, 0.045, 0.13);
pub(crate) const CEILING: Color = Color::from_rgb(0.05, 0.05, 0.14);
pub(crate) const COVER: Color = Color::from_rgb(0.20, 0.09, 0.045);
pub(crate) const TABLE: Color = Color::from_rgb(0.19, 0.085, 0.04);
pub(crate) const DOORWAY: Color = Color::from_rgb(0.002, 0.002, 0.005);
/// The scenery on the walls: dim, so it never competes with an enemy in front of it.
pub(crate) const FRAME: Color = glossy(0.24, 0.14, 0.05, 0.5);
/// The rail and skirting, the ceiling's beams, and the brass edging of the bench and the cover.
pub(crate) const TRIM: Color = glossy(0.13, 0.065, 0.05, 0.3);
pub(crate) const BEAM: Color = Color::from_rgb(0.13, 0.075, 0.075);
pub(crate) const EDGE: Color = glossy(0.42, 0.25, 0.08, 0.7);
pub(crate) const GEAR: Color = glossy(0.15, 0.09, 0.06, 0.5);
pub(crate) const GEAR_HUB: Color = glossy(0.05, 0.035, 0.04, 0.4);
pub(crate) const WALL_DIAL: Color = Color::from_rgb(0.03, 0.035, 0.09);
pub(crate) const WALL_MARK: Color = Color::from_rgb(0.30, 0.19, 0.07);
pub(crate) const LAMP_SHADE: Color = glossy(0.02, 0.16, 0.15, 0.5);
pub(crate) const LAMP_BULB: Color = Color::from_rgb(1.0, 0.72, 0.34);

pub(crate) const BRASS: Color = glossy(0.78, 0.47, 0.13, 0.75);
pub(crate) const BRASS_DARK: Color = glossy(0.30, 0.16, 0.05, 0.6);
pub(crate) const ENAMEL: Color = glossy(0.01, 0.42, 0.40, 0.5);
pub(crate) const DIAL: Color = glossy(0.80, 0.74, 0.55, 0.15);
pub(crate) const DIAL_HAND: Color = Color::from_rgb(0.03, 0.025, 0.05);
pub(crate) const SPRING: Color = glossy(0.62, 0.66, 0.74, 0.85);
/// The gauge's backing.
pub(crate) const BACKING: Color = Color::from_rgb(0.03, 0.03, 0.05);

pub(crate) const ENEMY_BULLET_HEAD: Color = Color::from_rgb(1.0, 0.98, 0.85);
pub(crate) const ENEMY_BULLET_TAIL: Color = Color::from_rgb(1.0, 0.55, 0.08);

pub(crate) const GUN: Color = glossy(0.42, 0.48, 0.58, 0.6);
pub(crate) const GUN_SLIDE: Color = glossy(0.72, 0.78, 0.86, 0.8);
pub(crate) const BOTTLE: Color = glossy(0.10, 0.50, 0.22, 0.9);
pub(crate) const MUG: Color = glossy(0.80, 0.74, 0.62, 0.4);
pub(crate) const ASHTRAY: Color = glossy(0.36, 0.38, 0.44, 0.7);
pub(crate) const BAT: Color = glossy(0.70, 0.46, 0.22, 0.3);

pub(crate) const BAT_GRIP: Color = Color::from_rgb(0.10, 0.06, 0.05);
pub(crate) const GUN_GRIP: Color = glossy(0.22, 0.10, 0.045, 0.3);
pub(crate) const GUN_DARK: Color = glossy(0.10, 0.11, 0.14, 0.5);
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

/// The fixed light on everything that isn't the room: `finish` gives a colour (its alpha 1 minus
/// its gloss, [`glossy`]) the light of a world-space normal `n` seen along `view` (from the surface
/// to the eye): warm lamplight from above and in front, indigo from below, and for a gloss the
/// lamp's highlight, the room's reflection (a warm band over a dark floor) and a cool rim. Shared
/// by [`clockwork`], the bursts and the gloves. Worked out per pixel: a few dot products, no
/// texture.
pub(crate) const LIGHT: &str = r"
const vec3 LAMP = vec3(0.3526, 0.7555, 0.5541);

vec3 finish(vec4 color, vec3 n, vec3 view) {
	float l = dot(n, LAMP) * 0.5 + 0.5;
	vec3 light = mix(vec3(0.16, 0.16, 0.38), vec3(1.15, 1.0, 0.82), l * l);
	float gloss = 1.0 - color.a;
	vec3 r = reflect(-view, n);
	float lamp = max(dot(r, LAMP), 0.0);
	float lamp4 = lamp * lamp * lamp * lamp;
	float lamp16 = lamp4 * lamp4 * lamp4 * lamp4;
	vec3 room = mix(vec3(0.10, 0.10, 0.26), vec3(1.0, 0.80, 0.52), smoothstep(-0.25, 0.75, r.y));
	room += vec3(1.9, 1.55, 1.05) * lamp16;
	float edge = 1.0 - max(dot(n, view), 0.0);
	float rim = edge * edge * edge;
	// Metal reflects in its own colour; the highlight's core and the rim are the light's.
	vec3 shine = color.rgb * room * 1.5 + vec3(1.0, 0.86, 0.62) * (lamp16 * lamp16 * 0.45);
	return mix(color.rgb * light, shine, gloss * 0.6) + vec3(0.10, 0.12, 0.26) * (rim * (0.25 + gloss * 0.5));
}

vec3 turn(vec3 v, vec3 axis, float a) {
	return v * cos(a) + cross(axis, v) * sin(a) + axis * dot(axis, v) * (1.0 - cos(a));
}
";

const CLOCKWORK_SHADER: &str = r"
// The effects time (s): world time in play (game_world.rs).
global uniform float fx_time;

varying vec3 world_normal;
varying vec3 to_eye;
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
	to_eye = CAMERA_POSITION_WORLD - (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
}

void fragment() {
	vec3 lit = finish(COLOR, normalize(world_normal), normalize(to_eye));
	ALBEDO = mix(lit, COLOR.rgb, own_light);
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

/// The lamps' halos: discs that turn to the eye, added to what is behind them.
const HALO_SHADER: &str = r"
shader_type spatial;
render_mode unshaded, blend_add, cull_disabled, depth_draw_never;

void vertex() {
	// CUSTOM0: the halo's middle, which its disc (drawn about the origin) turns to the eye about.
	vec3 at = (MODELVIEW_MATRIX * vec4(CUSTOM0.xyz, 1.0)).xyz;
	POSITION = PROJECTION_MATRIX * vec4(at + VERTEX, 1.0);
}

void fragment() {
	// From the middle (1) to the rim (0).
	ALBEDO = vec3(1.0, 0.55, 0.20) * (COLOR.r * COLOR.r * 0.42);
}
";

/// The lamps' glow on the air (`scenery.rs`).
pub(crate) fn halo() -> Gd<ShaderMaterial> {
    shader_material(HALO_SHADER)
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

/// The room's: unshaded, its light already in its vertex colours, which are sRGB (dark colours
/// keep more of their 8 bits that way), times the [`wood`] texture. Its albedo is the tint.
pub(crate) fn baked() -> Gd<StandardMaterial3D> {
    let mut m = glow();
    m.set_flag(Flags::SRGB_VERTEX_COLOR, true);
    if let Some(wood) = wood() {
        m.set_texture(TextureParam::ALBEDO, &wood);
    }
    m.set_texture_filter(TextureFilter::LINEAR_WITH_MIPMAPS_ANISOTROPIC);
    m
}

/// The wood texture's side (px) and the planks across it.
const WOOD_SIZE: usize = 512;
pub(crate) const WOOD_PLANKS: usize = 8;

/// A repeatable pseudo-random value, 0 to 1, for a lattice point.
fn noise(x: usize, y: usize, seed: u32) -> f32 {
    #[allow(clippy::cast_possible_truncation)] // A texture's pixels.
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    #[allow(clippy::cast_precision_loss)] // 16 bits.
    let v = ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65_535.0;
    v
}

/// Noise over the texture (repeating), `cell` pixels between its values along and across.
fn smooth_noise(x: usize, y: usize, cell: (usize, usize), seed: u32) -> f32 {
    let along = |v: usize, cell: usize| {
        #[allow(clippy::cast_precision_loss)] // A texture's pixels.
        let t = (v % cell) as f32 / cell as f32;
        let n = WOOD_SIZE / cell;
        (v / cell % n, (v / cell + 1) % n, t * t * (3.0 - 2.0 * t))
    };
    let ((x0, x1, tx), (y0, y1, ty)) = (along(x, cell.0), along(y, cell.1));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(noise(x0, y0, seed), noise(x1, y0, seed), tx),
        mix(noise(x0, y1, seed), noise(x1, y1, seed), tx),
        ty,
    )
}

/// The wood's brightness (sRGB, 0 to 1) at a pixel: planks along x, [`WOOD_PLANKS`] across y, each
/// of its own shade with its grain along it, a dark seam between them and one joint along each.
fn wood_shade(x: usize, y: usize) -> f32 {
    let width = WOOD_SIZE / WOOD_PLANKS;
    let (plank, across) = (y / width, y % width);
    #[allow(clippy::cast_possible_truncation)] // A few planks.
    let seed = plank as u32;
    let mut shade = 0.80 + 0.16 * noise(plank, 7, 1);
    shade += 0.10 * (smooth_noise(x, y, (128, 4), 11 + seed) - 0.5);
    shade += 0.07 * (smooth_noise(x, y, (64, 2), 31 + seed) - 0.5);
    shade += 0.06 * (smooth_noise(x, y, (128, 32), 51 + seed) - 0.5);
    let joint = (plank * 197 + 61) % WOOD_SIZE;
    let seam = across.min(width - 1 - across).min(x.abs_diff(joint));
    shade * [0.45, 0.72, 0.93].get(seam).copied().unwrap_or(1.0)
}

/// The wood texture: grey, multiplied into the room's colours. Made at load, with mipmaps.
fn wood() -> Option<Gd<ImageTexture>> {
    let mut data = Vec::with_capacity(WOOD_SIZE * WOOD_SIZE);
    for y in 0..WOOD_SIZE {
        for x in 0..WOOD_SIZE {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 255.
            data.push((wood_shade(x, y).clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    let side = i32::try_from(WOOD_SIZE).ok()?;
    let bytes = PackedByteArray::from(data);
    let mut image = Image::create_from_data(side, side, false, Format::L8, &bytes)?;
    image.generate_mipmaps();
    ImageTexture::create_from_image(&image)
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
