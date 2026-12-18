//! The player's hands: Meta's hand meshes (`assets/models/hands/`, the `generic-hand` profile of the
//! WebXR input profiles, MIT) drawn as leather gloves with a cuff, whose fingers close with the
//! trigger and the grip and take hold of what the hand holds.
//!
//! **Made once at load** into one mesh a hand, in the controller's grip frame as OpenXR defines it:
//! the origin in the middle of the closed fist, -z along what the fist holds, towards the thumb, x
//! through the back of the hand (+x on the right hand, -x on the left). The model has no such
//! frame, so it is worked out from its own joints with the fingers closed ([`fist_frame`]).
//!
//! **The fingers close in the vertex shader**, so a moving hand costs a few uniforms and no
//! skeleton: every vertex carries its finger and how far it follows each of that finger's three
//! joints (from the model's skin weights), and turns about them by the finger's curl, 0 (the
//! model's flat hand) to 1 (a fist).
//!
//! **What a hand does** ([`Pose`]) follows what it holds ([`Hold`]): how it lies on the thing, and
//! how far each finger closes. A held thing points where the hand aims, not along the grip, so the
//! glove turns on to it: on the Quest 3 the grip frame is the aim frame turned [`GRIP_TILT`] up.

use godot::classes::mesh::ArrayType;
use godot::classes::{Mesh, MeshInstance3D, Node3D, PackedScene, ShaderMaterial, Skin};
use godot::obj::EngineEnum;
use godot::prelude::*;

use crate::input::LEFT;
use crate::look;
use crate::mesh::MeshBuilder;

/// The models, left and right.
const MODELS: [&str; 2] = [
    "res://assets/models/hands/left.glb",
    "res://assets/models/hands/right.glb",
];
/// The thumb, then index to little finger.
const FINGERS: usize = 5;
/// The joints a finger bends at, from the palm out, and its tip.
const JOINTS: [[&str; 4]; FINGERS] = [
    [
        "thumb-metacarpal",
        "thumb-phalanx-proximal",
        "thumb-phalanx-distal",
        "thumb-tip",
    ],
    [
        "index-finger-phalanx-proximal",
        "index-finger-phalanx-intermediate",
        "index-finger-phalanx-distal",
        "index-finger-tip",
    ],
    [
        "middle-finger-phalanx-proximal",
        "middle-finger-phalanx-intermediate",
        "middle-finger-phalanx-distal",
        "middle-finger-tip",
    ],
    [
        "ring-finger-phalanx-proximal",
        "ring-finger-phalanx-intermediate",
        "ring-finger-phalanx-distal",
        "ring-finger-tip",
    ],
    [
        "pinky-finger-phalanx-proximal",
        "pinky-finger-phalanx-intermediate",
        "pinky-finger-phalanx-distal",
        "pinky-finger-tip",
    ],
];
const WRIST: &str = "wrist";
/// How far each joint turns in a fist (radians), from the palm out.
const THUMB_BEND: [f32; 3] = [0.30, 0.55, 0.75];
const FINGER_BEND: [f32; 3] = [1.15, 1.55, 0.95];

/// How far the grip frame is turned up from the aim frame (radians, about x): 60.2° measured on
/// the Quest 3's Touch Plus controller.
pub(crate) const GRIP_TILT: f32 = 1.05;
/// How far round the wrist from its back, towards the thumb, something worn on it sits (radians).
const WATCH_TURN: f32 = 1.45;
/// How fast a glove takes its pose (a part of the way left, a second).
const SPEED: f32 = 28.0;
/// Changes smaller than this aren't sent.
const STILL: f32 = 0.002;

const SHADER: &str = r"
// How far the thumb, the index finger and the other three are closed, 0 to 1.
uniform vec3 curl = vec3(0.0);

varying vec3 world_normal;
varying vec3 to_eye;

void vertex() {
	// CUSTOM0: how far this vertex follows its finger's joints, from the palm out, and the finger.
	int finger = int(CUSTOM0.w + 0.5);
	float closed = finger == 0 ? curl.x : (finger == 1 ? curl.y : curl.z);
	vec3 n = NORMAL;
	if (CUSTOM0.x > 0.0) {
		for (int joint = 2; joint >= 0; joint--) {
			int at = finger * 3 + joint;
			float a = BEND[at] * closed * CUSTOM0[joint];
			VERTEX = PIVOT[at] + turn(VERTEX - PIVOT[at], AXIS[at], a);
			n = turn(n, AXIS[at], a);
		}
	}
	world_normal = mat3(MODEL_MATRIX) * n;
	to_eye = CAMERA_POSITION_WORLD - (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
}

void fragment() {
	ALBEDO = finish(COLOR, normalize(world_normal), normalize(to_eye));
}
";

/// What a hand has hold of, as far as its glove shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Hold {
    #[default]
    Nothing,
    /// A gun, by its handle, a finger on the trigger.
    Gun,
    /// Something long that points ahead (a bat, a bottle).
    Shaft,
    /// Something to get the hand round (a mug, an ashtray).
    Thing,
}

impl Hold {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Gun => "gun",
            Self::Shaft => "shaft",
            Self::Thing => "thing",
        }
    }
}

/// How a glove lies and how far its fingers are closed.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    /// The fist's line up from where the hand aims (radians).
    tilt: f32,
    /// How far the hand is moved towards its back (m), round a thick thing.
    out: f32,
    /// The thumb, the index finger and the others, 0 to 1.
    curl: Vector3,
}

impl Pose {
    /// The pose for `hold` with the trigger and the grip pulled so far (0 to 1).
    fn of(hold: Hold, trigger: f32, grip: f32) -> Self {
        // A hand at rest is a little closed.
        let ease = |pulled: f32| 0.2 + 0.8 * pulled.clamp(0.0, 1.0);
        match hold {
            Hold::Nothing => Self {
                tilt: GRIP_TILT,
                out: 0.0,
                curl: Vector3::new(0.10 + 0.9 * grip.clamp(0.0, 1.0), ease(trigger), ease(grip)),
            },
            Hold::Gun => Self {
                tilt: std::f32::consts::FRAC_PI_2 - 0.26,
                out: 0.004,
                curl: Vector3::new(0.75, 0.34 + 0.22 * trigger.clamp(0.0, 1.0), 0.86),
            },
            Hold::Shaft => Self {
                // Not all the way on to it: it lies across the palm, as the wrist allows.
                tilt: 0.6,
                out: 0.002,
                curl: Vector3::new(0.85, 0.86, 0.86),
            },
            Hold::Thing => Self {
                tilt: std::f32::consts::FRAC_PI_2,
                out: 0.022,
                curl: Vector3::new(0.35, 0.55, 0.55),
            },
        }
    }

    /// `part` of the way (0 to 1) to `to`; all of it once what is left doesn't show.
    fn toward(self, to: Self, part: f32) -> Self {
        let next = Self {
            tilt: self.tilt + (to.tilt - self.tilt) * part,
            out: self.out + (to.out - self.out) * part,
            curl: self.curl.lerp(to.curl, part),
        };
        if next.off(&to) < STILL {
            to
        } else {
            next
        }
    }

    /// The largest difference from `other`, the shift in centimetres.
    fn off(&self, other: &Self) -> f32 {
        let c = (self.curl - other.curl).abs();
        (self.tilt - other.tilt)
            .abs()
            .max((self.out - other.out).abs() * 100.0)
            .max(c.x.max(c.y).max(c.z))
    }
}

/// One hand's glove: a node under the hand's, in its grip frame.
#[derive(Debug)]
pub(crate) struct Glove {
    node: Gd<MeshInstance3D>,
    /// On the cuff, where a watch is read ([`Model::wrist_top`]).
    wrist: Gd<Node3D>,
    material: Gd<ShaderMaterial>,
    curl_name: StringName,
    /// +1 on the right hand, whose back is to +x, -1 on the left.
    side: f32,
    hold: Hold,
    pose: Pose,
    /// What the node and the shader have: the pose, and the hand's tilt.
    sent: Option<(Pose, f32)>,
}

impl Glove {
    /// The glove of hand `side` (`input::LEFT` or `RIGHT`), under `hand`. `None`, with an error,
    /// if its model isn't as expected. Load time only.
    pub(crate) fn new(side: usize, hand: &mut Gd<Node3D>) -> Option<Self> {
        let Some(model) = Model::load(side) else {
            godot_error!("game_godot: no hand in {}", MODELS[side]);
            return None;
        };
        let material = look::shader_material(&model.shader());
        let mut node = MeshInstance3D::new_alloc();
        node.set_name("Glove");
        node.set_mesh(&model.mesh(look::CUFFS[side]).commit_custom());
        node.set_material_override(&material);
        // The shader moves the fingers: a box that holds them open and closed.
        node.set_custom_aabb(Aabb::new(Vector3::splat(-0.2), Vector3::splat(0.4)));
        node.set_cast_shadows_setting(
            godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
        );
        let mut wrist = Node3D::new_alloc();
        wrist.set_name("Wrist");
        wrist.set_transform(model.wrist_top());
        node.add_child(&wrist);
        hand.add_child(&node);
        let mut glove = Self {
            node,
            wrist,
            material,
            curl_name: StringName::from("curl"),
            side: back_sign(side),
            hold: Hold::Nothing,
            pose: Pose::of(Hold::Nothing, 0.0, 0.0),
            sent: None,
        };
        glove.send(0.0);
        Some(glove)
    }

    /// Where something worn on the wrist goes.
    pub(crate) fn wrist(&self) -> Gd<Node3D> {
        self.wrist.clone()
    }

    pub(crate) fn set_hold(&mut self, hold: Hold) {
        self.hold = hold;
    }

    /// A frame of `dt` seconds with the trigger and the grip pulled so far (0 to 1), on a hand node
    /// turned `hand_tilt` up from where the hand aims ([`GRIP_TILT`] in the grip pose, 0 when the
    /// node has the aim's basis). Allocates nothing; a glove that is still sends nothing.
    pub(crate) fn tick(&mut self, dt: f32, trigger: f32, grip: f32, hand_tilt: f32) {
        let to = Pose::of(self.hold, trigger, grip);
        self.pose = self.pose.toward(to, 1.0 - (-SPEED * dt).exp());
        self.send(hand_tilt);
    }

    fn send(&mut self, hand_tilt: f32) {
        if self
            .sent
            .is_some_and(|(pose, tilt)| pose == self.pose && (tilt - hand_tilt).abs() < STILL)
        {
            return;
        }
        self.sent = Some((self.pose, hand_tilt));
        self.node.set_transform(Transform3D::new(
            Basis::from_axis_angle(Vector3::RIGHT, self.pose.tilt - hand_tilt),
            Vector3::new(self.side * self.pose.out, 0.0, 0.0),
        ));
        self.material
            .set_shader_parameter(&self.curl_name, &self.pose.curl.to_variant());
    }

    /// {hold, tilt (degrees up from the aim), curl (thumb, index, others)}. Allocates: for tests.
    pub(crate) fn info(&self) -> VarDictionary {
        vdict! {
            "hold" => self.hold.name(),
            "tilt" => self.pose.tilt.to_degrees(),
            "curl" => self.pose.curl,
        }
    }
}

/// Which way along x the back of hand `side` is.
fn back_sign(side: usize) -> f32 {
    if side == LEFT {
        -1.0
    } else {
        1.0
    }
}

/// `at` turned about `joint`'s x by `bend`, towards the palm: OpenXR's joints have -z along the
/// finger and y out of its back.
fn bent(joint: &Transform3D, bend: f32, at: Vector3) -> Vector3 {
    let axis = joint.basis.col_a().normalized_or_zero();
    joint.origin + Basis::from_axis_angle(axis, -bend) * (at - joint.origin)
}

/// The bend of `finger`'s joints in a fist.
fn bends(finger: usize) -> [f32; 3] {
    if finger == 0 {
        THUMB_BEND
    } else {
        FINGER_BEND
    }
}

/// Where `finger`'s joints and tip are with it closed `curl` of the way.
fn closed(joints: &[Transform3D; 4], bend: [f32; 3], curl: f32) -> [Vector3; 4] {
    let mut at = joints.map(|j| j.origin);
    for k in (0..3).rev() {
        for p in &mut at[k + 1..] {
            *p = bent(&joints[k], bend[k] * curl, *p);
        }
    }
    at
}

/// The grip frame (module docs) in the model's space, from its joints: the fist's line from the
/// little finger to the index with both closed, the back of the hand from the middle finger's
/// knuckle, and the middle of the ring the closed fingers make. `back` is the hand's
/// [`back_sign`].
fn fist_frame(joints: &[[Transform3D; 4]; FINGERS], back: f32) -> Transform3D {
    let ring = |finger: usize| closed(&joints[finger], bends(finger), 0.86);
    let (index, little) = (ring(1), ring(4));
    let thumbward = (index[1] - little[1]).normalized_or_zero();
    let up = joints[2][0].basis.col_b();
    let x = (up - thumbward * up.dot(thumbward)).normalized_or_zero() * back;
    let z = -thumbward;
    let mut middle = Vector3::ZERO;
    for finger in 1..FINGERS {
        for p in ring(finger) {
            middle += p / 16.0;
        }
    }
    Transform3D::new(Basis::from_cols(x, z.cross(x), z), middle)
}

/// One vertex of a model.
#[derive(Clone, Copy, Debug)]
struct Vertex {
    at: Vector3,
    normal: Vector3,
    finger: usize,
    /// How far it follows each of its finger's joints, from the palm out.
    follow: [f32; 3],
}

/// A hand model in its grip frame.
#[derive(Debug)]
struct Model {
    joints: [[Transform3D; 4]; FINGERS],
    wrist: Transform3D,
    vertices: Vec<Vertex>,
    index: Vec<i32>,
}

impl Model {
    fn load(side: usize) -> Option<Self> {
        let scene = try_load::<PackedScene>(MODELS[side]).ok()?;
        let root = scene.instantiate()?;
        let model = root
            .find_children_ex("*")
            .type_("MeshInstance3D")
            .owned(false)
            .done()
            .iter_shared()
            .find_map(|n| n.try_cast::<MeshInstance3D>().ok())
            .and_then(|node| Self::read(&node.get_mesh()?, &node.get_skin()?, back_sign(side)));
        root.free();
        model
    }

    fn read(mesh: &Gd<Mesh>, skin: &Gd<Skin>, back: f32) -> Option<Self> {
        let names: Vec<String> = (0..skin.get_bind_count())
            .map(|i| skin.get_bind_name(i).to_string())
            .collect();
        let bind = |name: &str| {
            let i = names.iter().position(|n| n == name)?;
            Some(skin.get_bind_pose(i32::try_from(i).ok()?).affine_inverse())
        };
        let mut joints = [[Transform3D::IDENTITY; 4]; FINGERS];
        for (finger, named) in joints.iter_mut().zip(JOINTS) {
            for (joint, name) in finger.iter_mut().zip(named) {
                *joint = bind(name)?;
            }
        }
        // Which finger's joint each bone is (its tip moves with its last joint).
        let place: Vec<Option<(usize, usize)>> = names
            .iter()
            .map(|n| {
                JOINTS.iter().enumerate().find_map(|(finger, named)| {
                    let joint = named.iter().position(|j| j == n)?;
                    Some((finger, joint.min(2)))
                })
            })
            .collect();
        let arrays = mesh.surface_get_arrays(0);
        let slot = |kind: ArrayType| arrays.get(usize::try_from(kind.ord()).ok()?);
        let at = slot(ArrayType::VERTEX)?
            .try_to::<PackedVector3Array>()
            .ok()?;
        let normals = slot(ArrayType::NORMAL)?
            .try_to::<PackedVector3Array>()
            .ok()?;
        let bones = slot(ArrayType::BONES)?.try_to::<PackedInt32Array>().ok()?;
        let weights = slot(ArrayType::WEIGHTS)?
            .try_to::<PackedFloat32Array>()
            .ok()?;
        let index = slot(ArrayType::INDEX)?.try_to::<PackedInt32Array>().ok()?;
        let each = bones.len() / at.len().max(1);
        let frame = fist_frame(&joints, back);
        let to_fist = frame.affine_inverse();
        let mut vertices = Vec::with_capacity(at.len());
        for (i, (v, n)) in at.as_slice().iter().zip(normals.as_slice()).enumerate() {
            let mut pulls = [[0.0_f32; 3]; FINGERS];
            let span = i * each..(i + 1) * each;
            for (bone, weight) in bones.as_slice()[span.clone()]
                .iter()
                .zip(&weights.as_slice()[span])
            {
                let bone = usize::try_from(*bone).ok()?;
                if let Some((finger, joint)) = place.get(bone).copied().flatten() {
                    // What follows a joint follows those before it.
                    for pull in &mut pulls[finger][..=joint] {
                        *pull += weight;
                    }
                }
            }
            let finger = (0..FINGERS)
                .max_by(|a, b| pulls[*a][0].total_cmp(&pulls[*b][0]))
                .unwrap_or(0);
            vertices.push(Vertex {
                at: to_fist * *v,
                normal: (to_fist.basis * *n).normalized_or_zero(),
                finger,
                follow: pulls[finger].map(|p| p.min(1.0)),
            });
        }
        Some(Self {
            joints: joints.map(|f| f.map(|j| to_fist * j)),
            wrist: to_fist * bind(WRIST)?,
            vertices,
            index: index.to_vec(),
        })
    }

    /// The glove's mesh: the hand in leather, darker over the fingertips, and the cuff.
    fn mesh(&self, band: Color) -> MeshBuilder {
        let mut b = MeshBuilder::new();
        for i in &self.index {
            let Some(v) = usize::try_from(*i).ok().and_then(|i| self.vertices.get(i)) else {
                continue;
            };
            #[allow(clippy::cast_precision_loss)] // A finger.
            let finger = v.finger as f32;
            let [a, c, d] = v.follow;
            b.set_custom((Vector3::new(a, c, d), finger), (Vector3::ZERO, 0.0));
            // A seam's width from leather to fingertip.
            let tip = ((d - 0.45) / 0.1).clamp(0.0, 1.0);
            b.vertex(
                v.at,
                v.normal,
                look::LEATHER.lerp(look::LEATHER_TIP, f64::from(tip)),
            );
        }
        b.set_custom((Vector3::ZERO, 0.0), (Vector3::ZERO, 0.0));
        // The cuff flares from the wrist towards the elbow (the wrist's +z), flatter than round.
        let cuff = self.wrist
            * Transform3D::new(
                Basis::from_scale(Vector3::new(1.0, 0.78, 1.0)),
                Vector3::ZERO,
            );
        for (ends, radii, color) in [
            ((0.040, 0.002), (0.0345, 0.0310), look::LEATHER),
            ((0.026, 0.012), (0.0343, 0.0328), band),
            ((0.044, 0.039), (0.0358, 0.0354), look::BRASS),
            ((0.005, 0.0), (0.0322, 0.0314), look::BRASS),
            // Its open end, dark inside.
            ((0.0445, 0.043), (0.0326, 0.0326), look::CUFF_INSIDE),
        ] {
            b.tube(ends, radii, 28, cuff, color);
        }
        b
    }

    /// The cuff's band where a watch is read: between the back of the wrist and the thumb's side,
    /// which is up with the thumb up. y out, -z towards the fingers.
    fn wrist_top(&self) -> Transform3D {
        // The thumb's side of the wrist: its own x, whichever way the hand has it.
        let thumb = self.wrist.affine_inverse() * self.joints[0][1].origin;
        let turn = Basis::from_axis_angle(Vector3::BACK, -WATCH_TURN * thumb.x.signum());
        let up = turn.col_b();
        let at = Vector3::new(up.x * 0.036, up.y * 0.028, 0.019);
        self.wrist * Transform3D::new(turn, at)
    }

    /// The shader, with the model's joints in it.
    fn shader(&self) -> String {
        let vector = |v: Vector3| format!("vec3({:?}, {:?}, {:?})", v.x, v.y, v.z);
        let (mut pivots, mut axes, mut turns) = (Vec::new(), Vec::new(), Vec::new());
        for (finger, joints) in self.joints.iter().enumerate() {
            for (joint, bend) in joints.iter().zip(bends(finger)) {
                pivots.push(vector(joint.origin));
                axes.push(vector(joint.basis.col_a().normalized_or_zero()));
                turns.push(format!("{:?}", -bend));
            }
        }
        format!(
            "shader_type spatial;\nrender_mode unshaded;\n\
             const vec3 PIVOT[15] = {{ {} }};\nconst vec3 AXIS[15] = {{ {} }};\n\
             const float BEND[15] = {{ {} }};\n{}{SHADER}",
            pivots.join(", "),
            axes.join(", "),
            turns.join(", "),
            look::LIGHT
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up right hand, flat: fingers along -z, its back up (+y), the thumb to -x.
    fn flat_hand() -> [[Transform3D; 4]; FINGERS] {
        let mut joints = [[Transform3D::IDENTITY; 4]; FINGERS];
        for (f, finger) in joints.iter_mut().enumerate() {
            let x = -0.04 + 0.02 * f32::from(u8::try_from(f).unwrap_or(0));
            for (joint, z) in finger.iter_mut().zip([0.0, -0.045, -0.07, -0.09]) {
                joint.origin = Vector3::new(x, 0.0, z);
            }
        }
        joints
    }

    #[test]
    fn closing_a_finger_brings_its_tip_round_under_the_palm() {
        let finger = flat_hand()[2];
        let open = closed(&finger, FINGER_BEND, 0.0);
        assert!((open[3] - finger[3].origin).length() < 1e-6);
        let fist = closed(&finger, FINGER_BEND, 1.0);
        assert!(fist[3].y < -0.02, "below the palm: {}", fist[3]);
        assert!(fist[3].z > -0.04, "and back towards it: {}", fist[3]);
        for (a, b) in [(0, 1), (1, 2), (2, 3)] {
            let length = |p: &[Vector3; 4]| p[a].distance_to(p[b]);
            assert!((length(&fist) - length(&open)).abs() < 1e-6, "bones keep");
        }
    }

    #[test]
    fn the_grip_frame_is_openxrs() {
        let frame = fist_frame(&flat_hand(), 1.0);
        assert!((frame.basis.determinant() - 1.0).abs() < 1e-5);
        // -z towards the thumb's side, +x out of the right hand's back, the origin under the palm.
        assert!((frame.basis.col_c() - Vector3::RIGHT).length() < 1e-5);
        assert!((frame.basis.col_a() - Vector3::UP).length() < 1e-5);
        assert!(frame.origin.y < -0.005, "{}", frame.origin);
    }

    #[test]
    fn a_pose_arrives_and_stays() {
        let to = Pose::of(Hold::Gun, 0.0, 1.0);
        let mut pose = Pose::of(Hold::Nothing, 0.0, 0.0);
        for _ in 0..60 {
            pose = pose.toward(to, 0.2);
        }
        assert_eq!(pose, to);
    }

    #[test]
    fn the_trigger_and_grip_close_their_own_fingers() {
        let open = Pose::of(Hold::Nothing, 0.0, 0.0).curl;
        let trigger = Pose::of(Hold::Nothing, 1.0, 0.0).curl;
        let grip = Pose::of(Hold::Nothing, 0.0, 1.0).curl;
        assert!(trigger.y > open.y && (trigger.x - open.x).abs() < 1e-6);
        assert!((trigger.z - open.z).abs() < 1e-6);
        assert!(grip.x > open.x && grip.z > open.z && (grip.y - open.y).abs() < 1e-6);
    }
}
