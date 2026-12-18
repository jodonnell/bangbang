//! The level's flow, shown (docs/plan.md *Content*: you grab a floating start object; a hit kills
//! you: flash, a quick "you died", and grabbing the start object again restarts the level).
//!
//! - **The start object:** a mint winding key the size of the start's grab radius (grab it to wind
//!   the clocks up) that turns, bobs and
//!   pulses in its shader (Godot's `TIME`: presentation, real time; no per-frame call). Shown only
//!   outside play (Start, Won, Dead); on a win its `celebrate` uniform makes it bigger and
//!   brighter.
//! - **The death flash:** a red sphere around the head (a child of the camera), drawn inside out,
//!   over everything, its opacity a uniform that fades over [`Feel::flash_seconds`] of real time
//!   from [`Feel::flash_alpha`]: not a post-process (docs/plan.md *GPU*). Set each tick only while
//!   it fades.
//! - **The end messages:** two `Label3D`s [`MESSAGE_AHEAD`] m ahead of the player's spot, past the
//!   start object, at eye height ("You died" and "Level cleared"), their
//!   text set once at load; play only shows or hides them (docs/plan.md *Frame rate*: no `Label3D`
//!   changes in play).
//!
//! The room's tint (`room.rs`) changes with the phase too (`game_world.rs`).

use godot::classes::base_material_3d::BillboardMode;
use godot::classes::{Label3D, MeshInstance3D, Node3D, ShaderMaterial};
use godot::prelude::*;

use crate::look::{self, shader_material};
use crate::mesh::MeshBuilder;
use crate::presentation::Feel;

/// After `look::light`.
const START_SHADER: &str = r"
// 1 after a win: bigger and brighter.
uniform float celebrate = 0.0;

varying mediump vec3 world_normal;
varying vec3 to_eye;
varying mediump vec4 lamp;

void vertex() {
	float a = TIME * 1.3;
	mat2 about = mat2(vec2(cos(a), sin(a)), vec2(-sin(a), cos(a)));
	VERTEX.xz = about * VERTEX.xz;
	vec3 n = NORMAL;
	n.xz = about * n.xz;
	VERTEX *= 1.0 + 0.06 * sin(TIME * 3.0) + 0.3 * celebrate;
	VERTEX.y += 0.02 * sin(TIME * 2.0);
	world_normal = mat3(MODEL_MATRIX) * n;
	vec3 world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	to_eye = CAMERA_POSITION_WORLD - world;
	lamp = lamps(world);
}

void fragment() {
	float pulse = 0.8 + 0.2 * sin(TIME * 3.0);
	// Half its own light, so it shows in the dark, half the lamps'.
	vec3 lit = finish(COLOR, normalize(world_normal), normalize(to_eye), lamp);
	ALBEDO = (COLOR.rgb * 0.45 + lit * 0.75) * pulse + vec3(0.35) * celebrate;
}
";

const FLASH_SHADER: &str = r"
shader_type spatial;
render_mode unshaded, cull_front, depth_test_disabled, depth_draw_never, blend_mix;

// The flash's opacity, set from Rust while it fades.
uniform float fade = 0.0;

void fragment() {
	ALBEDO = COLOR.rgb;
	ALPHA = fade;
}
";

/// The flash sphere's radius (m): around the eyes, past the camera's near plane.
const FLASH_RADIUS: f32 = 0.25;
/// The messages' distance from the player's spot, towards the start object, their height (m), and
/// the size of a font pixel there (m): about 32° wide, comfortable to read without turning.
const MESSAGE_AHEAD: f32 = 1.5;
const MESSAGE_HEIGHT: f32 = 1.62;
const MESSAGE_PIXEL: f32 = 0.0015;

/// What the end messages show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Message {
    None,
    Dead,
    Won,
}

/// The start object, the death flash and the end messages.
#[derive(Debug)]
pub(crate) struct FlowViews {
    pub(crate) start: Gd<MeshInstance3D>,
    start_material: Gd<ShaderMaterial>,
    flash: Gd<MeshInstance3D>,
    flash_material: Gd<ShaderMaterial>,
    dead: Gd<Label3D>,
    won: Gd<Label3D>,
    /// Where the messages are.
    message_at: Transform3D,
    /// Real µs the flash has faded, while it shows.
    flash_us: Option<i64>,
    flash_fade: f32,
    celebrating: bool,
    message: Message,
    feel: Feel,
    fade_name: StringName,
}

impl FlowViews {
    /// The start object (of the start's grab `radius`, m, at `at`) and the messages under
    /// `parent`; the flash is added to the camera by [`FlowViews::attach_camera`].
    pub(crate) fn new(
        parent: &mut Gd<Node3D>,
        radius: f32,
        at: Vector3,
        player_spot: Vector3,
        feel: &Feel,
    ) -> Self {
        let mut b = MeshBuilder::new();
        winding_key(&mut b, radius);
        let start_material = shader_material(&format!(
            "shader_type spatial;\nrender_mode unshaded;\n{}{START_SHADER}",
            look::light()
        ));
        let mut start = MeshInstance3D::new_alloc();
        start.set_name("StartObject");
        start.set_mesh(&b.commit());
        start.set_material_override(&start_material);
        start.set_cast_shadows_setting(
            godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
        );
        start.set_position(at);
        start.set_visible(false);
        parent.add_child(&start);

        let mut sphere = MeshBuilder::new();
        sphere.sphere(Vector3::ZERO, FLASH_RADIUS, 6, 10, look::DEATH_FLASH);
        let flash_material = shader_material(FLASH_SHADER);
        let mut flash = MeshInstance3D::new_alloc();
        flash.set_name("DeathFlash");
        flash.set_mesh(&sphere.commit());
        flash.set_material_override(&flash_material);
        flash.set_cast_shadows_setting(
            godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
        );
        flash.set_visible(false);
        // Here until the rig's camera takes it (attach_camera), so it is always in the tree.
        parent.add_child(&flash);

        let toward = Vector3::new(at.x - player_spot.x, 0.0, at.z - player_spot.z);
        let toward = if toward.length() > 0.01 {
            toward.normalized()
        } else {
            Vector3::FORWARD
        };
        // A label's front is its +z: turned back to the player.
        let message_at = Transform3D::new(
            Basis::looking_at(toward),
            player_spot + toward * MESSAGE_AHEAD + Vector3::UP * MESSAGE_HEIGHT,
        );
        let label = |name: &str, text: &str, color: Color| {
            let mut l = Label3D::new_alloc();
            l.set_name(name);
            // Set once, here: in play the labels are only shown and hidden.
            l.set_text(text);
            l.set_modulate(color);
            l.set_font_size(48);
            l.set_outline_size(0);
            l.set_pixel_size(MESSAGE_PIXEL);
            l.set_billboard_mode(BillboardMode::DISABLED);
            l.set_draw_flag(godot::classes::label_3d::DrawFlags::SHADED, false);
            l.set_transform(message_at);
            l.set_visible(false);
            l
        };
        let dead = label(
            "DeadMessage",
            "You died\nGrab the key to try again",
            look::MESSAGE_DEAD,
        );
        let won = label(
            "WonMessage",
            "Level cleared\nGrab the key to play again",
            look::MESSAGE_WON,
        );
        parent.add_child(&dead);
        parent.add_child(&won);
        Self {
            start,
            start_material,
            flash,
            flash_material,
            dead,
            won,
            message_at,
            flash_us: None,
            flash_fade: 0.0,
            celebrating: false,
            message: Message::None,
            feel: *feel,
            fade_name: StringName::from("fade"),
        }
    }

    /// Puts the flash around the head: a child of `camera`, at its origin. Load time.
    pub(crate) fn attach_camera(&mut self, camera: &Gd<Node3D>) {
        self.flash
            .reparent_ex(camera)
            .keep_global_transform(false)
            .done();
        self.flash.set_transform(Transform3D::IDENTITY);
    }

    /// Frees the flash, which the camera may hold: before the other views are freed (a new level).
    pub(crate) fn free_flash(&mut self) {
        self.flash.clone().free();
    }

    /// Starts the death flash.
    pub(crate) fn flash(&mut self) {
        self.flash_us = Some(0);
        self.set_fade(self.feel.flash_alpha);
        self.flash.set_visible(true);
    }

    /// `tick_us` of real time passes: the flash fades, and hides when done.
    pub(crate) fn tick(&mut self, tick_us: u32) {
        let Some(t) = self.flash_us.as_mut() else {
            return;
        };
        *t += i64::from(tick_us);
        #[allow(clippy::cast_precision_loss)] // Under a few seconds.
        let p = *t as f32 / (self.feel.flash_seconds.max(1e-3) * 1e6);
        if p >= 1.0 {
            self.flash_us = None;
            self.set_fade(0.0);
            self.flash.set_visible(false);
        } else {
            self.set_fade(self.feel.flash_alpha * (1.0 - p) * (1.0 - p));
        }
    }

    fn set_fade(&mut self, fade: f32) {
        self.flash_fade = fade;
        self.flash_material
            .set_shader_parameter(&self.fade_name, &fade.to_variant());
    }

    /// Hides the flash (a restart).
    pub(crate) fn clear_flash(&mut self) {
        if self.flash_us.take().is_some() {
            self.set_fade(0.0);
            self.flash.set_visible(false);
        }
    }

    /// Shows the start object or not, celebrating or not, and the end message.
    pub(crate) fn show(&mut self, start: bool, celebrate: bool, message: Message) {
        self.start.set_visible(start);
        if self.celebrating != celebrate {
            self.celebrating = celebrate;
            self.start_material
                .set_shader_parameter("celebrate", &f32::from(u8::from(celebrate)).to_variant());
        }
        if self.message != message {
            self.message = message;
            self.dead.set_visible(message == Message::Dead);
            self.won.set_visible(message == Message::Won);
        }
    }

    /// Everything drawn at `at` (warming: the shaders and the labels' glyphs), or hidden.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>, home: Vector3) {
        let on = at.is_some();
        if let Some(t) = at {
            self.start.set_transform(t);
            self.dead.set_transform(t);
            self.won.set_transform(t);
            self.set_fade(0.0);
        } else {
            self.start
                .set_transform(Transform3D::new(Basis::IDENTITY, home));
            self.dead.set_transform(self.message_at);
            self.won.set_transform(self.message_at);
        }
        self.start.set_visible(on);
        self.flash.set_visible(on);
        self.dead.set_visible(on);
        self.won.set_visible(on);
        self.message = if on { Message::Dead } else { Message::None };
        self.flash_us = None;
    }

    /// {flash_shown, flash_fade, message ("", "dead", "won"), celebrating, start_shown}.
    /// Allocates: for tests.
    pub(crate) fn info(&self) -> VarDictionary {
        let message = match (self.dead.is_visible(), self.won.is_visible()) {
            (true, false) => "dead",
            (false, true) => "won",
            (false, false) => "",
            (true, true) => "both",
        };
        vdict! {
            "flash_shown" => self.flash.is_visible(),
            "flash_fade" => &self.flash_material.get_shader_parameter(&self.fade_name),
            "flash_parent" => self.flash.get_parent().map_or(String::new(), |p| p.get_name().to_string()),
            "message" => message,
            "celebrating" => &self.start_material.get_shader_parameter("celebrate"),
            "start_shown" => self.start.is_visible(),
            "message_at" => self.dead.get_position(),
            "dead_width" => self.dead.get_aabb().size.x,
            "won_width" => self.won.get_aabb().size.x,
            "dead_text" => self.dead.get_text().to_string(),
        }
    }
}

/// A winding key standing upright in a sphere of `radius`: two round lobes, a stem and its bit.
fn winding_key(b: &mut MeshBuilder, radius: f32) {
    for side in [-1.0, 1.0] {
        let bow = Vector3::new(side * radius * 0.42, radius * 0.45, 0.0);
        b.hoop(
            (radius * 0.34, radius * 0.11),
            (0.0, std::f32::consts::TAU),
            28,
            Transform3D::new(Basis::IDENTITY, bow),
            look::START,
        );
    }
    // A tube runs along its local -z: here, up.
    let up = Basis::from_cols(Vector3::RIGHT, Vector3::BACK, Vector3::DOWN);
    let stem = Transform3D::new(up, Vector3::ZERO);
    b.tube(
        (radius, -radius * 0.45),
        (radius * 0.13, radius * 0.13),
        14,
        stem,
        look::START,
    );
    for (low, high) in [(-0.02, 0.10), (0.16, 0.22), (0.94, 1.02)] {
        let collar = (radius * 0.19, radius * 0.19);
        b.tube((radius * high, radius * low), collar, 14, stem, look::START);
    }
    b.block(
        Vector3::new(radius * 0.22, -radius * 0.72, 0.0),
        Vector3::new(radius * 0.36, radius * 0.1, 0.016),
        Basis::IDENTITY,
        look::START,
    );
    b.block(
        Vector3::new(radius * 0.18, -radius * 0.88, 0.0),
        Vector3::new(radius * 0.28, radius * 0.1, 0.016),
        Basis::IDENTITY,
        look::START,
    );
}
