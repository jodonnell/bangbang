//! What the guns are built with: their surfaces, the parts that move, and the tools to shape them
//! (`pistol.rs`, `smg.rs`, `shotgun.rs`). Each is one mesh and one draw, made at load from the gun's stats, so
//! its barrel ends at the core's muzzle and its handle is at the hand. Outlines are in a plane of
//! their own: x forward and y up from the bore's height at the prop's centre, in metres.
//!
//! **They work** ([`Action`]), all read from the core's gun state, nothing remembered: the slide
//! (the SMG's bolt, the shotgun's barrels on their hinge) runs with each round in **world** time, so after a shot it hangs open while
//! time is slow, and a closed one is a gun ready to fire; an empty gun's stays back. The trigger
//! follows the finger, and the wheels step round with each round. The vertex shader moves the
//! parts; a gun that is still sends nothing.
//!
//! **Surfaces:** a small texture array of their own ([`Finish`]: brushed steel, engraving,
//! chequered walnut), slope, shade and gloss a texel as the room's (`surfaces.rs`), under the same
//! light as everything else (`look::light`), with the lamps mirrored per pixel.

use game_core::weapon::{Gun, GunKind, GunStats};
use godot::classes::{Shader, ShaderMaterial, Texture2DArray};
use godot::prelude::*;

use crate::look;
use crate::mesh::{rounded, MeshBuilder};
use crate::surfaces::{self, smooth_noise, step, Texel};

/// The texture's side (px).
const SIZE: usize = 512;
/// The steepest slope its texels hold.
const STEEPEST: f32 = 0.9;
/// How far the slide runs back (m).
const PISTOL_TRAVEL: f32 = 0.028;
const SMG_TRAVEL: f32 = 0.042;
/// How far the shotgun's barrels drop (radians).
const SHOTGUN_BREAK: f32 = 0.42;
/// How soon after a round the slide is right back (world µs).
const OPENS_US: i64 = 15_000;
/// How far the trigger and the hammer turn (radians).
const TRIGGER_TURN: f32 = 0.30;
const HAMMER_TURN: f32 = 0.62;
/// How far a shot turns the wheels (radians): one tooth of the larger.
const WHEEL_STEP: f32 = std::f32::consts::TAU / 12.0;
/// Changes smaller than this aren't sent.
const STILL: f32 = 0.002;

/// A layer of the texture.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Finish {
    /// Brushed along the gun.
    Steel,
    /// A running scroll between two lines, cut into steel.
    Engraved,
    /// A handle's panel: chequered, with a plain border.
    Walnut,
}

impl Finish {
    const ALL: [Self; 3] = [Self::Steel, Self::Engraved, Self::Walnut];

    pub(crate) fn layer(self) -> f32 {
        match self {
            Self::Steel => 0.0,
            Self::Engraved => 1.0,
            Self::Walnut => 2.0,
        }
    }

    /// The metres it spans along and across.
    pub(crate) fn span(self) -> (f32, f32) {
        match self {
            Self::Steel => (0.08, 0.04),
            Self::Engraved => (0.036, 0.018),
            Self::Walnut => (0.030, 0.082),
        }
    }

    fn texel(self, x: usize, y: usize) -> Texel {
        #[allow(clippy::cast_precision_loss)] // A texture's pixels.
        let part = |v: usize| (v as f32 + 0.5) / SIZE as f32 - 0.5;
        let (along, across) = self.span();
        let (u, v) = (part(x) * along, part(y) * across);
        match self {
            Self::Steel => steel(x, y),
            Self::Engraved => engraved(x, y, u, v),
            Self::Walnut => walnut(x, y, u, v),
        }
    }
}

/// The room's noise at this texture's size, still repeating.
fn blur(x: usize, y: usize, cell: (usize, usize), seed: u32) -> f32 {
    let scale = surfaces::SIZE / SIZE;
    smooth_noise(x * scale, y * scale, cell, seed)
}

/// Satin steel: fine lines along x, and a few handling marks.
fn steel(x: usize, y: usize) -> Texel {
    let line = blur(x, y, (256, 2), 201) * 0.6 + blur(x, y, (128, 4), 202) * 0.4 - 0.5;
    let worn = blur(x, y, (128, 128), 203) * 0.6 + blur(x, y, (32, 32), 204) * 0.4;
    Texel {
        height: 0.000_010 * line,
        shade: 0.93 + 0.10 * line,
        gloss: 0.95 - 0.35 * worn + 0.12 * line,
    }
}

/// How deep the running scroll is cut at (u, v) m: two spirals a repeat, one curling up, the next
/// down, joined by a wave, between two border lines.
fn scroll(u: f32, v: f32) -> f32 {
    const HALF: f32 = 0.018;
    const WIDE: f32 = 0.000_42;
    let cut = |off: f32, wide: f32| 1.0 - step(wide * 0.55, wide, off.abs());
    let border = cut(v.abs() - 0.0061, WIDE * 0.7);
    let tau = std::f32::consts::TAU;
    let mut deep = border;
    // The wave the spirals grow from.
    let wave = 0.0049 * (u / HALF * std::f32::consts::PI).sin();
    deep = deep.max(cut((v - wave) * 0.78, WIDE));
    for (middle, way) in [(-HALF / 2.0, 1.0_f32), (HALF / 2.0, -1.0)] {
        // The spiral sits in the wave's hollow.
        let (x, y) = (u - middle, (v - 0.0004 * way) * way);
        let r = x.hypot(y);
        if r < 0.0050 {
            let turn = y.atan2(x) / tau;
            let ring = r / 0.0015 - turn;
            let off = (ring - ring.round()) * 0.0015;
            deep = deep.max(cut(off, WIDE * (0.5 + r / 0.0075)));
        }
        deep = deep.max(1.0 - step(0.0005, 0.0009, r));
    }
    deep
}

fn engraved(x: usize, y: usize, u: f32, v: f32) -> Texel {
    let plain = steel(x, y);
    let deep = scroll(u, v);
    Texel {
        height: plain.height - 0.000_16 * deep,
        shade: plain.shade * (1.0 - 0.62 * deep),
        gloss: plain.gloss * (1.0 - 0.6 * deep),
    }
}

/// Oiled walnut, its figure up the handle (y); points cut in its middle, a groove round them.
fn walnut(x: usize, y: usize, u: f32, v: f32) -> Texel {
    const PITCH: f32 = 0.0021;
    let figure = blur(y, x, (256, 32), 211) * 0.6 + blur(y, x, (128, 8), 212) * 0.4 - 0.5;
    let pore = blur(y, x, (64, 2), 213) - 0.5;
    // How far inside the chequering's edge, whose ends are points.
    let inside = (0.0098 - u.abs()).min((0.0330 - v.abs()) * 0.8 - u.abs() * 0.35);
    let ridge = |a: f32| ((a / PITCH).rem_euclid(1.0) - 0.5).abs() * 2.0;
    let point = ridge(u + v * 0.5).min(ridge(u - v * 0.5));
    let cut = step(0.0, 0.0003, inside);
    let groove = 1.0 - step(0.0002, 0.0007, inside.abs());
    Texel {
        height: 0.000_5 * cut * (point - 1.0) - 0.000_35 * groove + 0.000_02 * pore,
        shade: (0.84 + 0.42 * figure + 0.16 * pore)
            * (1.0 - cut * 0.45 * (1.0 - point))
            * (1.0 - 0.5 * groove),
        gloss: (0.9 - 0.45 * cut + 0.3 * pore) * (1.0 - groove),
    }
}

/// The moving parts (`CUSTOM1.w`), each about or along its own line.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Part {
    Still,
    Slide,
    Trigger,
    Hammer,
    Wheel,
    WheelBack,
    /// On the slide, and gives its own light.
    Glow,
    /// Gives its own light, and stands still.
    StillGlow,
    /// A winding key, about the gun's length: unwinds as rounds are fired.
    Key,
    /// The shotgun's barrels, which drop open on their hinge.
    Break,
    /// On them, and gives its own light.
    BreakGlow,
    /// A shell in one of them, gone once so many rounds are fired.
    Shell(u8),
    /// The magazine in a pistol's handle: the pivot is how far it moves to be out of it.
    Magazine,
}

impl Part {
    fn code(self) -> f32 {
        match self {
            Self::Still => 0.0,
            Self::Slide => 1.0,
            Self::Trigger => 2.0,
            Self::Hammer => 3.0,
            Self::Wheel => 4.0,
            Self::WheelBack => 5.0,
            Self::Glow => 6.0,
            Self::StillGlow => 7.0,
            Self::Key => 8.0,
            Self::Break => 9.0,
            Self::BreakGlow => 10.0,
            Self::Shell(_) => 11.0,
            Self::Magazine => 12.0,
        }
    }
}

const SHADER: &str = r"
uniform sampler2DArray finishes : filter_linear_mipmap, repeat_enable;
// How far the slide is back (m; the shotgun's barrels, how far open, rad), and the trigger, the hammer and the wheels are turned (rad).
uniform vec4 action = vec4(0.0);
// How far the magazine is out: 0 in, 1 gone.
uniform float magazine_out = 0.0;

varying vec3 at;
varying mediump vec3 world_normal;
varying mediump vec3 world_along;
varying mediump vec4 lamp;
varying flat mediump float layer;
varying flat mediump float own_light;

void vertex() {
	// CUSTOM0: the way the texture's x runs, and its layer. CUSTOM1: what the part turns about (x is
	// its axis), and which part it is (gunsmith.rs, Part).
	float part = CUSTOM1.w;
	vec3 v = VERTEX;
	vec3 n = NORMAL;
	vec3 along = CUSTOM0.xyz;
	own_light = 0.0;
	if (part > 11.5) {
		v = magazine_out > 0.99 ? vec3(0.0) : v + CUSTOM1.xyz * magazine_out;
	} else if (part > 8.5) {
		if (part > 10.5) {
			// A spent shell: into the barrel, out of sight.
			v.z -= action.w > CUSTOM1.x - 0.01 ? 0.07 : 0.0;
		} else if (part > 9.5) {
			own_light = 1.0;
		}
		vec3 pivot = vec3(0.0, CUSTOM1.yz);
		vec3 axis = vec3(1.0, 0.0, 0.0);
		v = pivot + turn(v - pivot, axis, -action.x);
		n = turn(n, axis, -action.x);
		along = turn(along, axis, -action.x);
	} else if (part > 7.5) {
		vec3 axis = vec3(0.0, 0.0, 1.0);
		float a = action.w * 1.5;
		v = CUSTOM1.xyz + turn(v - CUSTOM1.xyz, axis, a);
		n = turn(n, axis, a);
		along = turn(along, axis, a);
	} else if (part > 5.5) {
		v.z += part < 6.5 ? action.x : 0.0;
		own_light = 1.0;
	} else if (part > 1.5) {
		float a = action.w;
		if (part < 2.5) {
			a = action.y;
		} else if (part < 3.5) {
			a = action.z;
		} else if (part > 4.5) {
			a = action.w * -1.2;
		}
		vec3 axis = vec3(1.0, 0.0, 0.0);
		v = CUSTOM1.xyz + turn(v - CUSTOM1.xyz, axis, a);
		n = turn(n, axis, a);
		along = turn(along, axis, a);
	} else if (part > 0.5) {
		v.z += action.x;
	}
	VERTEX = v;
	world_normal = mat3(MODEL_MATRIX) * n;
	world_along = mat3(MODEL_MATRIX) * along;
	at = (MODEL_MATRIX * vec4(v, 1.0)).xyz;
	lamp = lamps(at);
	layer = CUSTOM0.w;
}

void fragment() {
	mediump vec4 s = texture(finishes, vec3(UV, layer));
	mediump vec2 slope = (s.rg * 2.0 - 1.0) * STEEPEST;
	mediump vec3 flat_normal = normalize(world_normal);
	mediump vec3 along = normalize(world_along);
	mediump vec3 n = normalize(flat_normal - along * slope.x - cross(flat_normal, along) * slope.y);
	mediump vec3 view = normalize(CAMERA_POSITION_WORLD - at);
	mediump float gloss = (1.0 - COLOR.a) * s.a;
	mediump vec3 color = COLOR.rgb * s.b;
	mediump vec3 lit = finish(vec4(color, 1.0 - gloss), n, view, lamp);
	lit += (color * 0.7 + vec3(0.10, 0.07, 0.04)) * (mirrored(at, reflect(-view, n)) * gloss * 0.45);
	ALBEDO = mix(lit, COLOR.rgb, own_light);
}
";

/// What every gun's material shares.
#[derive(Debug)]
pub(crate) struct Style {
    shader: Gd<Shader>,
    texture: Option<Gd<Texture2DArray>>,
}

impl Style {
    /// Load time only.
    pub(crate) fn new() -> Self {
        let layers = std::thread::scope(|s| {
            let jobs = Finish::ALL.map(|finish| {
                s.spawn(move || {
                    surfaces::pixels(SIZE, finish.span(), STEEPEST, |x, y| finish.texel(x, y))
                })
            });
            jobs.into_iter().filter_map(|job| job.join().ok()).collect()
        });
        let mut shader = Shader::new_gd();
        shader.set_code(&format!(
            "shader_type spatial;\nrender_mode unshaded;\nconst float STEEPEST = {STEEPEST:?};\n{}{}{SHADER}",
            look::light(),
            look::mirrored()
        ));
        Self {
            shader,
            texture: surfaces::array(SIZE, layers),
        }
    }

    /// One gun's own material: its parts move by themselves.
    pub(crate) fn material(&self) -> Gd<ShaderMaterial> {
        let mut m = ShaderMaterial::new_gd();
        m.set_shader(&self.shader);
        if let Some(texture) = &self.texture {
            m.set_shader_parameter("finishes", &texture.to_variant());
        }
        m
    }
}

/// How a gun's parts stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Action {
    /// How far back the slide (or the bolt) is, 0 (closed) to 1.
    pub(crate) slide: f32,
    /// How far the trigger is pulled, 0 to 1.
    pub(crate) trigger: f32,
    /// Rounds fired so far.
    pub(crate) fired: f32,
    /// How far the slide runs (m).
    travel: f32,
}

impl Action {
    /// `gun` of `kind` at world time `now_us`, its trigger pulled so far (0 to 1).
    pub(crate) fn of(
        kind: GunKind,
        gun: &Gun,
        stats: &GunStats,
        now_us: i64,
        trigger: f32,
    ) -> Self {
        let interval = i64::from(stats.burst_interval_us);
        let pulled_us = gun.ready_at_us - i64::from(stats.cooldown_us);
        // The last round's time, and how long the slide has to come home: until the next round of a
        // burst, or until the gun is ready.
        let (last_us, next_us) = if gun.burst_left > 0 {
            (gun.next_round_us - interval, gun.next_round_us)
        } else {
            let whole = interval * i64::from(stats.burst.saturating_sub(1));
            (pulled_us + whole, gun.ready_at_us)
        };
        let window = (next_us - last_us).max(1);
        // How much of that has passed, 0 to 1.
        #[allow(clippy::cast_precision_loss)] // Under a second, in µs.
        let passed = (now_us - last_us).clamp(0, window) as f32 / window as f32;
        #[allow(clippy::cast_precision_loss)] // A few ms.
        let opened = (now_us - last_us).clamp(0, OPENS_US) as f32 / OPENS_US as f32;
        let back = step(-0.6, 1.0, opened);
        // Empty, or reloaded and not drawn yet: it stays back.
        let empty = !gun.chambered && gun.burst_left == 0;
        let slide = if empty {
            back
        } else {
            back * (1.0 - step(0.40, 1.0, passed))
        };
        // The wheels turn as the slide goes back.
        let rounds = gun.pulls.saturating_mul(stats.burst.into());
        let rounds = rounds.saturating_sub(gun.burst_left.into());
        let fired = if rounds > 0 {
            f32::from(rounds) - 1.0 + back
        } else {
            0.0
        };
        Self {
            slide: if rounds > 0 { slide } else { 0.0 },
            trigger: trigger.clamp(0.0, 1.0),
            fired,
            travel: match kind {
                GunKind::Smg => SMG_TRAVEL,
                GunKind::Pistol => PISTOL_TRAVEL,
                GunKind::Shotgun => SHOTGUN_BREAK,
            },
        }
    }

    /// The shader's `action`.
    pub(crate) fn uniform(&self) -> Vector4 {
        // The slide pushes the hammer down as it comes back over it; the trigger draws it a little.
        let hammer = step(0.0, 0.5, self.slide).max(self.trigger * 0.3);
        Vector4::new(
            self.slide * self.travel,
            self.trigger * -TRIGGER_TURN,
            hammer * HAMMER_TURN,
            self.fired * WHEEL_STEP,
        )
    }

    /// Whether it looks the same as `other`.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        (self.slide - other.slide).abs() < STILL
            && (self.trigger - other.trigger).abs() < STILL
            && (self.fired - other.fired).abs() < STILL
    }
}

/// The parts so far, and where the outlines' plane is.
pub(crate) struct Maker {
    pub(crate) b: MeshBuilder,
    /// The bore's height in the prop's frame.
    pub(crate) bore: f32,
    part: Part,
    pivot: (f32, f32),
}

impl Maker {
    /// Nothing yet, for a gun whose bore is at height `bore` in the prop's frame.
    pub(crate) fn new(bore: f32) -> Self {
        Self {
            b: MeshBuilder::new(),
            bore,
            part: Part::Still,
            pivot: (0.0, 0.0),
        }
    }

    /// A lit dot on a sight, facing back, at `x` and `y` from the bore. It goes with the part being
    /// made: the slide, or what stands still.
    pub(crate) fn dot(&mut self, x: f32, y: f32, z: f32) {
        let (part, frame) = (self.part, self.along());
        self.part = match part {
            Part::Slide => Part::Glow,
            Part::Break => Part::BreakGlow,
            _ => Part::StillGlow,
        };
        let t = Transform3D::new(
            Basis::from_axis_angle(Vector3::UP, std::f32::consts::PI),
            Vector3::new(x, self.bore + y, z),
        );
        self.add(Finish::Steel, frame, |b| b.disc(0.0009, 10, t, look::SIGHT));
        self.part = part;
    }

    /// A train of wheels let into the gun's right (`way` 1) or left (-1) side, `x` out: a dark well
    /// with a brass rim from corner `well.0` to `well.1`, `wheels` (where, their radius and teeth)
    /// meshing in it, every other one turning back, and a ruby for each to turn in.
    pub(crate) fn train(
        &mut self,
        way: f32,
        x: f32,
        well: ((f32, f32), (f32, f32)),
        wheels: &[((f32, f32), f32, u32)],
    ) {
        let ((x0, y0), (x1, y1)) = well;
        self.part(Part::Still, (0.0, 0.0));
        let outline = |grow: f32| {
            [
                (x0 - grow, y0 - grow, 0.0060),
                (x1 + grow, y0 - grow, 0.0060),
                (x1 + grow, y1 + grow * 0.2, 0.0060),
                (x0 - grow, y1 + grow * 0.2, 0.0060),
            ]
        };
        let ends = |a: f32, b: f32| if way > 0.0 { (b, a) } else { (-a, -b) };
        self.plate(&outline(0.0012), ends(x - 0.0018, x), 0.0003, look::BRASS);
        self.plate(
            &outline(0.0),
            ends(x - 0.0018, x + 0.0002),
            0.0001,
            look::GUN_DARK,
        );
        for (i, &(at, radius, teeth)) in wheels.iter().enumerate() {
            let turning = if i % 2 == 0 {
                Part::Wheel
            } else {
                Part::WheelBack
            };
            self.part(turning, at);
            let t = self.side(way * (x + 0.0009))
                * Transform3D::new(Basis::IDENTITY, Vector3::new(at.0, at.1, 0.0));
            let along = self.along();
            self.add(Finish::Steel, along, |b| wheel(b, radius, teeth, t));
            self.part(Part::Still, (0.0, 0.0));
            let cup = [
                (0.0007, 0.0021),
                (0.0021, 0.0021),
                (0.0024, 0.0017),
                (0.0024, 0.0012),
            ];
            self.turned(at, way, &cup.map(|(out, r)| (x + out, r)), 12, look::BRASS);
            let jewel = [
                (0.0020, 0.0013),
                (0.0025, 0.0011),
                (0.0028, 0.0006),
                (0.0029, 0.0),
            ];
            self.turned(at, way, &jewel.map(|(out, r)| (x + out, r)), 10, look::RUBY);
        }
    }

    /// The outlines' plane at `x` out to the right: its x is forward, its y up, its z right.
    pub(crate) fn side(&self, x: f32) -> Transform3D {
        Transform3D::new(
            Basis::from_cols(Vector3::FORWARD, Vector3::UP, Vector3::RIGHT),
            Vector3::new(x, self.bore, 0.0),
        )
    }

    /// The gun's own frame at the bore's height, for shapes drawn out or turned along it.
    pub(crate) fn along(&self) -> Transform3D {
        Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, self.bore, 0.0))
    }

    pub(crate) fn part(&mut self, part: Part, pivot: (f32, f32)) {
        (self.part, self.pivot) = (part, pivot);
    }

    /// Adds what `make` draws, with `finish` laid on it square to `frame`.
    pub(crate) fn add(
        &mut self,
        finish: Finish,
        frame: Transform3D,
        make: impl FnOnce(&mut MeshBuilder),
    ) {
        // Every part that has a pivot but the key turns about a line across the gun.
        let x = match self.part {
            Part::Shell(round) => f32::from(round) * WHEEL_STEP,
            _ => 0.0,
        };
        let pivot = Vector3::new(x, self.bore + self.pivot.1, -self.pivot.0);
        self.b
            .set_custom((Vector3::FORWARD, 0.0), (pivot, self.part.code()));
        let from = self.b.len();
        make(&mut self.b);
        self.b.map_box(from, frame, finish.span(), finish.layer());
    }

    /// A plate of steel: `outline` (x forward, y up) between `x.1` and `x.0` to the right.
    pub(crate) fn plate(
        &mut self,
        outline: &[(f32, f32, f32)],
        x: (f32, f32),
        bevel: f32,
        color: Color,
    ) {
        let side = self.side(0.0);
        let frame = self.along();
        self.add(Finish::Steel, frame, |b| {
            b.extrude(&rounded(outline), x, (bevel, bevel), side, color);
        });
    }

    /// A turned piece on the gun's side at `at` in the outlines' plane, standing out along x to the
    /// right (`way` 1) or the left (-1): `profile` is (how far from the middle, radius).
    pub(crate) fn turned(
        &mut self,
        at: (f32, f32),
        way: f32,
        profile: &[(f32, f32)],
        sides: u32,
        color: Color,
    ) {
        let t = Transform3D::new(
            Basis::from_axis_angle(Vector3::UP, -way * std::f32::consts::FRAC_PI_2),
            Vector3::new(0.0, self.bore + at.1, -at.0),
        );
        // A lathe's profile faces out where it runs to -z, which is outwards here.
        let profile: Vec<(f32, f32)> = profile.iter().map(|&(out, r)| (-out, r)).collect();
        let frame = self.along();
        self.add(Finish::Steel, frame, |b| b.lathe(&profile, sides, t, color));
    }

    /// A slotted screw's head of `radius` at `at`, from `out` m off the middle.
    pub(crate) fn screw(&mut self, at: (f32, f32), way: f32, out: f32, radius: f32, color: Color) {
        let top = out + 0.0009;
        self.turned(
            at,
            way,
            &[
                (out - 0.001, radius),
                (top - 0.0003, radius),
                (top, radius * 0.75),
                (top, 0.0),
            ],
            12,
            color,
        );
        let bar = Vector3::new(0.0002, radius * 0.36, radius * 1.45);
        let centre = Vector3::new(way * top, self.bore + at.1, -at.0);
        let turned = Basis::from_axis_angle(Vector3::RIGHT, 0.6 + at.0 * 90.0);
        let frame = self.along();
        self.add(Finish::Steel, frame, |b| {
            b.block(centre, bar, turned, look::GUN_DARK);
        });
    }
}

/// A watch's wheel about local z: teeth on a rim, four spokes.
fn wheel(b: &mut MeshBuilder, radius: f32, teeth: u32, t: Transform3D) {
    let mut outline = Vec::new();
    for i in 0..teeth {
        for (part, r) in [(0.0, 0.84), (0.18, 1.0), (0.42, 1.0), (0.60, 0.84)] {
            #[allow(clippy::cast_precision_loss)] // A few teeth.
            let a = std::f32::consts::TAU * (i as f32 + part) / teeth as f32;
            outline.push(Vector2::new(a.cos(), a.sin()) * (radius * r));
        }
    }
    b.extrude(&outline, (0.0005, -0.0005), (0.0, 0.0), t, look::BRASS);
    // The gaps between its spokes, dark on both faces.
    for i in 0_u8..4 {
        let quarter = std::f32::consts::FRAC_PI_2;
        let from = quarter * f32::from(i);
        let at = |a: f32, r: f32| Vector2::new((from + a).cos(), (from + a).sin()) * (radius * r);
        let gap = [
            at(0.42, 0.34),
            at(0.20, 0.66),
            at(0.60, 0.68),
            at(quarter - 0.60, 0.68),
            at(quarter - 0.20, 0.66),
            at(quarter - 0.42, 0.34),
        ];
        b.extrude(&gap, (0.0006, -0.0006), (0.0, 0.0), t, look::GUN_DARK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::weapon::{Pull, WeaponTunables};

    fn fired(shots_left: u8) -> (Gun, GunStats) {
        let stats = WeaponTunables::default().sanitized().pistol;
        let mut gun = Gun::new(&stats);
        while gun.shots_left > shots_left {
            let at = gun.ready_at_us;
            gun.pull(&stats, at);
        }
        (gun, stats)
    }

    #[test]
    fn the_slide_opens_on_a_shot_and_is_closed_when_the_gun_is_ready() {
        let (gun, stats) = fired(4);
        let cooldown = i64::from(stats.cooldown_us);
        let slide = |passed: i64| {
            let now = gun.ready_at_us - cooldown + passed;
            Action::of(GunKind::Pistol, &gun, &stats, now, 0.0).slide
        };
        assert!(slide(0) < 0.5);
        assert!(slide(cooldown / 5) > 0.99, "right back");
        assert!(slide(cooldown * 7 / 10) < 0.9, "on its way home");
        assert!(
            slide(cooldown) < 1e-6 && slide(cooldown * 9) < 1e-6,
            "ready"
        );
        let mut back = slide(cooldown / 2);
        for k in 1_i64..=10 {
            let next = slide(cooldown / 2 + cooldown * k / 20);
            assert!(next <= back);
            back = next;
        }
    }

    #[test]
    fn an_empty_guns_slide_stays_back_and_a_full_guns_is_closed() {
        let (gun, stats) = fired(0);
        let later = Action::of(
            GunKind::Pistol,
            &gun,
            &stats,
            gun.ready_at_us + 10_000_000,
            0.0,
        );
        assert!(later.slide > 0.999);
        let (gun, stats) = fired(stats.shots);
        let full = Action::of(GunKind::Pistol, &gun, &stats, 0, 0.0);
        assert!(full.slide < 1e-6 && full.fired < 1e-6);
    }

    #[test]
    fn the_wheels_step_on_with_each_shot_and_never_back() {
        let mut last = 0.0;
        for left in (0..8).rev() {
            let (gun, stats) = fired(left);
            let cooldown = i64::from(stats.cooldown_us);
            for k in 0..=10 {
                let now = gun.ready_at_us - cooldown + cooldown * k / 10;
                let turned = Action::of(GunKind::Pistol, &gun, &stats, now, 0.0).fired;
                assert!(turned >= last, "{left} left: {turned} after {last}");
                last = turned;
            }
        }
        assert!((last - 8.0).abs() < 1e-6);
    }

    #[test]
    fn the_layers_are_numbered_in_order() {
        for (i, finish) in (0_u8..).zip(Finish::ALL) {
            assert!((finish.layer() - f32::from(i)).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn the_engraving_is_cut_in_and_repeats() {
        let texels = (0..SIZE).map(|y| (60, y));
        let depths: Vec<f32> = texels
            .map(|(x, y)| Finish::Engraved.texel(x, y).height)
            .collect();
        assert!(depths.iter().any(|h| *h < -0.0001), "a border or a scroll");
        // The scroll meets itself where the texture repeats.
        for v in [-0.005, -0.002, 0.0, 0.002, 0.005] {
            assert!(
                (scroll(-0.018, v) - scroll(0.018, v)).abs() < 0.05,
                "at {v}"
            );
        }
    }

    #[test]
    fn a_bursts_bolt_runs_with_every_round_and_shuts_when_the_gun_is_ready() {
        let stats = WeaponTunables::default().sanitized().smg;
        let mut gun = Gun::new(&stats);
        assert_eq!(gun.pull(&stats, 0), Pull::Fired);
        let action = |gun: &Gun, now| Action::of(GunKind::Smg, gun, &stats, now, 1.0);
        let interval = i64::from(stats.burst_interval_us);
        let (mut opened, mut was, mut fired) = (0, 0.0, 0.0);
        for now in (0..=i64::from(stats.cooldown_us)).step_by(1_000) {
            while gun.due_round(&stats, now).is_some() {}
            let a = action(&gun, now);
            opened += i32::from(was < 0.9 && a.slide >= 0.9);
            assert!(a.fired >= fired, "at {now}");
            (was, fired) = (a.slide, a.fired);
        }
        assert_eq!(opened, 3, "once a round");
        assert!((fired - 3.0).abs() < 1e-6 && was < 1e-6);
        assert!(
            action(&gun, interval * 2 + 60_000).slide > 0.5,
            "open until then"
        );
    }

    #[test]
    fn an_empty_smg_stays_open_only_after_its_last_round() {
        let stats = WeaponTunables::default().sanitized().smg;
        let mut gun = Gun::new(&stats);
        for _ in 0..stats.shots {
            let now = gun.ready_at_us;
            gun.pull(&stats, now);
            if gun.shots_left > 0 {
                while gun.due_round(&stats, now + 1_000_000).is_some() {}
            }
        }
        let action = |gun: &Gun, now| Action::of(GunKind::Smg, gun, &stats, now, 0.0);
        let home = gun.next_round_us - 1;
        assert!(
            action(&gun, home).slide < 0.01,
            "it has rounds left in the burst"
        );
        while gun.due_round(&stats, home + 1_000_000).is_some() {}
        let late = action(&gun, gun.ready_at_us + 1_000_000);
        assert!(late.slide > 0.999 && (late.fired - 9.0).abs() < 1e-6);
    }
}
