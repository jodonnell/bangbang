//! `GameWorld`: the bridge between the scene and the core's world. It owns the
//! `game_core::world::World` (the arena, `LevelDesc::arena()`, with the tunables resource's
//! values), builds every view of it at load, and steps it once per tick for `GameRoot`:
//!
//! 1. **Input.** The rig's snapshot becomes the core's `TickInput` (`convert::snapshot_input`:
//!    millimetres, the eyes and the neck pivot from the head, each hand's grip position and aim
//!    directions, its buttons), or, with the bot on (`--bot`, `set_bot()`, the bot soak),
//!    `game_core::bot`'s input from the world as it stands, or with the stress schedule on
//!    (`set_stress()`, the stress soak) `game_core::stress`'s (the tick's real length kept).
//! 2. **Step.** One `World::step` into an event buffer made once and reused; the stress schedule
//!    then tops the caps up (bullets, kills, returns) into the same buffer.
//! 3. **Events** go to the views (muzzle flashes, a kill's burst, the death flash, a restart),
//!    to sound (`audio.rs`: gunshots, clicks, throws, bursts, stings, at most a few a tick) and
//!    to haptics (one pulse a hand a tick at most, see `haptics.rs`).
//! 4. **Views** sync from the core's state: the bullets in one MultiMesh upload (and the near
//!    misses it finds: a pulse and a whizz), the props and enemies by transform (only those that
//!    moved; an enemy's arm and glint by its state and the world time, `enemy_views.rs`), the
//!    start object, end messages and the room's tint when the phase changes (`flow_views.rs`),
//!    the wrist gauge's uniform and the World bus' filter when the scale moves a step.
//!
//! **Effects time** (`fx_time`, a global shader uniform, seconds): what shader effects animate by
//! (the burst). It follows world time while the world steps, so effects slow with it; while
//! the world is frozen (won or dead) it runs on at `Feel::frozen_rate` of real time, so the last
//! kill's burst still plays out; a restart sets it back to world time (0). Set once a tick.
//!
//! One bridge call a tick (`GameWorld::tick`, from `GameRoot`'s `_process`), no GDScript, no node
//! created or freed and nothing allocated after load (docs/plan.md *Frame rate*).
//!
//! **A tick of zero** (the display time did not move: `game_core::display::tick_length_us`) steps
//! nothing: the world isn't called, so the poses sampled in it are never read as a period's
//! movement; the next tick's poses are measured over that tick's real length, which covers the
//! skipped frame (the display time it measures from is the same).
//!
//! **Restart in place** (docs/plan.md *Architecture*): Won and Dead freeze the world; grabbing
//! the start object again restarts it inside `World::step` (`Restarted`), and `restart_level()`
//! calls `World::restart()` directly. Either way the same world, views and rig carry on: no scene
//! reload, no node made.
//!
//! **The stress level** (`set_stress(true)`: `LevelDesc::stress()`, a debug level for soaks) is a
//! new world: the old views are freed and the new level's built and warmed, at the soak's start
//! (load time), never in play. Its kill bursts are the `EnemyKilled` events the kill-effect view (M3b)
//! plays; without one a killed enemy just disappears.
//!
//! **Warming** (docs/plan.md *Frame rate*: warm everything before the start object appears): in
//! the first [`WARM_FRAMES`] frames (all but the last) every view (every prop and enemy mesh, a bullet, the flashes,
//! the start object) is drawn tiny just in front of the camera, so each material and mesh is
//! compiled and uploaded during loading; the world doesn't step meanwhile.

// godot-rust's `#[export]` generates `pub` accessors on this crate-private class.
#![allow(unreachable_pub)]

use std::time::Instant;

use game_core::bot::Bot;
use game_core::enemy::EnemyState;
use game_core::frame_stream::phase_code;
use game_core::level::LevelDesc;
use game_core::prop::{Hand, PropState};
use game_core::reloader::Reloader;
use game_core::stress::Stress;
use game_core::world::{Event, Phase, World};
use godot::classes::{
    INode3D, MeshInstance3D, MultiMeshInstance3D, Node3D, Os, RenderingServer, ShaderMaterial,
};
use godot::prelude::*;

use crate::audio::{Audio, Sound, TICK_WORLD_US};
use crate::belt::BeltView;
use crate::bullet_field::BulletField;
use crate::burst::{fx_seconds, Bursts, BURSTS, FX_TIME};
use crate::casings::Casings;
use crate::convert::{frame_basis, metres, snapshot_input, unit};
use crate::effects::{Flashes, Gauge};
use crate::enemy_views::{ArmRig, EnemyViews};
use crate::flow_views::{FlowViews, Message};
use crate::gloves::Hold;
use crate::haptics::{Haptics, PulseKind};
use crate::input::{InputSnapshot, LEFT};
use crate::look;
use crate::player_rig::PlayerRig;
use crate::presentation::{Feel, PresentationTunables};
use crate::prop_views::PropViews;
use crate::room;
use crate::scenery;
use crate::tunables::GameTunables;

/// The command-line argument (after `--`) that hands the player's input to the bot.
const BOT_ARG: &str = "--bot";
/// Frames at the start that draw every view once, before the world steps.
pub(crate) const WARM_FRAMES: u32 = 3;
/// An enemy bullet this close to the eyes (mm) is a near miss: a faint pulse.
const NEAR_MISS_MM: i32 = 300;
/// Where the warm-up draws everything: this far ahead of the camera (m), this small.
const WARM_AHEAD: f32 = 0.6;
const WARM_SCALE: f32 = 0.001;
/// The big clock on the front wall (`scenery.rs`), where the ticking comes from (m).
const CLOCK_AT: Vector3 = Vector3::new(0.0, 2.3, -5.5);
/// The bridge cost histogram: buckets of this many µs, the last one open-ended.
const COST_BUCKET_US: u32 = 5;
const COST_BUCKETS: usize = 200;

/// Event kinds, for counting (`event_count`).
const EVENT_NAMES: [&str; 33] = [
    "TurretFired",
    "BulletRefused",
    "BulletHitWall",
    "PlayerHit",
    "BulletBlocked",
    "TargetShot",
    "TargetHitByProp",
    "TargetPunched",
    "TargetDestroyed",
    "Grabbed",
    "Caught",
    "Threw",
    "Dropped",
    "GunFired",
    "GunClicked",
    "PropBounced",
    "PropLanded",
    "LevelStarted",
    "Restarted",
    "EnemySpawned",
    "EnemyAiming",
    "EnemyFired",
    "EnemyDisarmed",
    "EnemyWindup",
    "EnemyStruck",
    "EnemyKilled",
    "PlayerKilled",
    "WaveCleared",
    "BulletDeflected",
    "MagazineDropped",
    "MagazineInserted",
    "SlideTaken",
    "SlideDrawn",
];
/// `LevelWon` is counted apart (the array above is full).
const WON_NAME: &str = "LevelWon";

fn event_index(e: &Event) -> usize {
    match e {
        Event::TurretFired { .. } => 0,
        Event::BulletRefused => 1,
        Event::BulletHitWall { .. } => 2,
        Event::PlayerHit { .. } => 3,
        Event::BulletBlocked { .. } => 4,
        Event::TargetShot { .. } => 5,
        Event::TargetHitByProp { .. } => 6,
        Event::TargetPunched { .. } => 7,
        Event::TargetDestroyed { .. } => 8,
        Event::Grabbed { .. } => 9,
        Event::Caught { .. } => 10,
        Event::Threw { .. } => 11,
        Event::Dropped { .. } => 12,
        Event::GunFired { .. } => 13,
        Event::GunClicked { .. } => 14,
        Event::PropBounced { .. } => 15,
        Event::PropLanded { .. } => 16,
        Event::LevelStarted => 17,
        Event::Restarted => 18,
        Event::EnemySpawned { .. } => 19,
        Event::EnemyAiming { .. } => 20,
        Event::EnemyFired { .. } => 21,
        Event::EnemyDisarmed { .. } => 22,
        Event::EnemyWindup { .. } => 23,
        Event::EnemyStruck { .. } => 24,
        Event::EnemyKilled(_) => 25,
        Event::PlayerKilled { .. } => 26,
        Event::WaveCleared { .. } => 27,
        Event::BulletDeflected { .. } => 28,
        Event::MagazineDropped { .. } => 29,
        Event::MagazineInserted { .. } => 30,
        Event::SlideTaken { .. } => 31,
        Event::SlideDrawn { .. } => 32,
        Event::LevelWon => EVENT_NAMES.len(),
    }
}

/// Notes `fx` as sent in `sent` and gives it as the uniform's value. Used only as the argument of
/// the call that sends it, so nothing is noted that wasn't sent.
fn record_sent(sent: &mut Option<f32>, fx: f32) -> Variant {
    *sent = Some(fx);
    fx.to_variant()
}

fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Start => "start",
        Phase::Playing => "playing",
        Phase::Won => "won",
        Phase::Dead => "dead",
    }
}

/// Every view of the world, made at load.
#[derive(Debug)]
struct Views {
    /// The node every view hangs under (freed with them when the level changes).
    root: Gd<Node3D>,
    room: Gd<MeshInstance3D>,
    room_material: Gd<ShaderMaterial>,
    bullets: BulletField,
    props: PropViews,
    belt: BeltView,
    enemies: EnemyViews,
    /// How enemies hold their arms (and guns).
    arms: ArmRig,
    flashes: Flashes,
    bursts: Bursts,
    casings: Casings,
    flow: FlowViews,
    audio: Audio,
    /// The material the props and the gauge's backing share.
    lit: Gd<ShaderMaterial>,
}

/// What the bridge's ticks cost (µs of wall-clock time: input, step, events and views).
#[derive(Debug)]
struct Cost {
    last_us: u32,
    max_us: u32,
    sum_us: u64,
    ticks: u64,
    histogram: [u32; COST_BUCKETS],
    /// The most bullets alive in a measured tick.
    most_bullets: usize,
    /// Ticks with a kill (a burst and its sound start): how many, their total and the dearest.
    kill_ticks: u64,
    kill_sum_us: u64,
    kill_max_us: u32,
}

impl Cost {
    fn new() -> Self {
        Self {
            last_us: 0,
            max_us: 0,
            sum_us: 0,
            ticks: 0,
            histogram: [0; COST_BUCKETS],
            most_bullets: 0,
            kill_ticks: 0,
            kill_sum_us: 0,
            kill_max_us: 0,
        }
    }

    fn record_kill(&mut self, us: u32) {
        self.kill_ticks += 1;
        self.kill_sum_us += u64::from(us);
        self.kill_max_us = self.kill_max_us.max(us);
    }

    fn record(&mut self, us: u32, bullets: usize) {
        self.last_us = us;
        self.max_us = self.max_us.max(us);
        self.sum_us += u64::from(us);
        self.ticks += 1;
        let bucket = usize::try_from(us / COST_BUCKET_US).unwrap_or(usize::MAX);
        self.histogram[bucket.min(COST_BUCKETS - 1)] += 1;
        self.most_bullets = self.most_bullets.max(bullets);
    }

    /// The cost (µs, bucket's upper edge) that `part` (0 to 1) of the ticks stay under.
    fn quantile(&self, part: f64) -> u32 {
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        let wanted = (self.ticks as f64 * part).ceil() as u64;
        let mut seen = 0;
        for (i, n) in self.histogram.iter().enumerate() {
            seen += u64::from(*n);
            if seen >= wanted {
                return (u32::try_from(i).unwrap_or(u32::MAX) + 1) * COST_BUCKET_US;
            }
        }
        self.max_us
    }
}

/// Not `Debug`: the world is large and the views hold nodes.
#[derive(GodotClass)]
#[class(base = Node3D)]
pub(crate) struct GameWorld {
    base: Base<Node3D>,
    /// The core's constants (`res://tunables.tres`); the core's defaults without one.
    #[export]
    tunables: Option<Gd<GameTunables>>,
    /// The views' and sound's feel values (`res://presentation.tres`); defaults without one.
    #[export]
    presentation: Option<Gd<PresentationTunables>>,
    feel: Feel,
    world: Option<World>,
    events: Vec<Event>,
    views: Option<Views>,
    rig: Option<Gd<PlayerRig>>,
    gauge: Option<Gauge>,
    /// What each glove was last told its hand holds.
    holds: [Hold; 2],
    bot: Option<Bot>,
    /// A reload the flat rig's key started, moving the free hand.
    reloader: Option<Reloader>,
    /// The stress schedule, when the world is the stress level.
    stress: Option<Stress>,
    haptics: Haptics,
    shown_phase: Option<Phase>,
    warm_left: u32,
    /// Real µs the world has been stepped (for haptics' rate limit).
    real_us: i64,
    /// World steps run.
    steps: u64,
    /// Effects time (µs; see the module docs), and the seconds last sent to the shaders.
    fx_us: i64,
    /// How far each hand's trigger is pulled, for the gun in it (0 to 1).
    triggers: [f32; 2],
    fx_sent: Option<f32>,
    fx_name: StringName,
    counts: [u64; EVENT_NAMES.len() + 1],
    cost: Cost,
}

#[godot_api]
impl INode3D for GameWorld {
    fn init(base: Base<Node3D>) -> Self {
        Self {
            base,
            tunables: None,
            presentation: None,
            feel: Feel::default(),
            world: None,
            events: World::new_event_buffer(),
            views: None,
            rig: None,
            gauge: None,
            holds: [Hold::Nothing; 2],
            bot: None,
            reloader: None,
            stress: None,
            haptics: Haptics::new(),
            shown_phase: None,
            warm_left: WARM_FRAMES,
            real_us: 0,
            steps: 0,
            fx_us: 0,
            triggers: [0.0; 2],
            fx_sent: None,
            fx_name: StringName::from(FX_TIME),
            counts: [0; EVENT_NAMES.len() + 1],
            cost: Cost::new(),
        }
    }

    /// Stops every sound as the world leaves the tree (a quit, a test unloading the scene) and
    /// lets the audio thread mix a few times: a stopped sound's playback is freed only by a later
    /// mix, and one still pending at exit is reported as leaked. Teardown only, never in play.
    fn exit_tree(&mut self) {
        if let Some(views) = self.views.as_mut() {
            views.audio.stop_and_settle();
        }
    }

    fn ready(&mut self) {
        self.feel = self
            .presentation
            .as_ref()
            .map_or_else(Feel::default, |p| p.bind().to_feel());
        self.load_level(LevelDesc::arena());
        let bot = GString::from(BOT_ARG);
        if Os::singleton().get_cmdline_user_args().contains(&bot) {
            self.set_bot(true);
            godot_print!("game_godot: {BOT_ARG}: the bot plays the level");
        }
    }
}

#[godot_api]
impl GameWorld {
    /// Hands the player's input to the bot (`game_core::bot`), or back to the rig. The bot plays
    /// the arena: turning it on leaves the stress level first.
    #[func]
    pub(crate) fn set_bot(&mut self, on: bool) {
        if on && self.stress.is_some() {
            self.set_stress(false);
        }
        self.bot = match (on, self.world.as_ref()) {
            (true, Some(world)) => Some(Bot::new(world.level())),
            _ => None,
        };
    }

    #[func]
    fn uses_bot(&self) -> bool {
        self.bot.is_some()
    }

    /// Swaps the world for the stress level played by the stress schedule (`game_core::stress`:
    /// the content caps held at once), or back to the arena and the rig's input. A new world and
    /// views (built and warmed again): for a soak's start, not for play.
    #[func]
    pub(crate) fn set_stress(&mut self, on: bool) {
        if on == self.stress.is_some() {
            return;
        }
        self.bot = None;
        if on {
            self.load_level(LevelDesc::stress());
            self.stress = self.world.as_ref().map(|w| Stress::new(w.level()));
        } else {
            self.stress = None;
            self.load_level(LevelDesc::arena());
        }
    }

    #[func]
    fn uses_stress(&self) -> bool {
        self.stress.is_some()
    }

    /// Whether the views are still being warmed (the world doesn't step yet).
    #[func]
    fn warming(&self) -> bool {
        self.warm_left > 0
    }

    /// Restarts the level in place (`World::restart`): back to Start, the same nodes.
    #[func]
    fn restart_level(&mut self) {
        if let Some(world) = self.world.as_mut() {
            world.restart();
            self.fx_us = world.now_us();
        }
        if self.bot.is_some() {
            self.set_bot(true);
        }
        if self.stress.is_some() {
            self.stress = self.world.as_ref().map(|w| Stress::new(w.level()));
        }
        self.on_restart();
        self.sync_views();
    }

    /// "start", "playing", "won" or "dead".
    #[func]
    fn phase(&self) -> GString {
        GString::from(
            self.world
                .as_ref()
                .map_or("start", |w| phase_name(w.phase())),
        )
    }

    /// Reloads the pistol the player holds: the free hand does it, from the next tick on
    /// (`game_core::reloader`; the flat rig's reload key). Nothing without a pistol to reload and a
    /// magazine to do it with, or with a reload under way.
    #[func]
    fn reload(&mut self) {
        if self.reloader.is_none() {
            self.reloader = self.world.as_ref().and_then(Reloader::start);
        }
    }

    /// Whether the game is moving the player's free hand through a reload.
    #[func]
    fn reloading(&self) -> bool {
        self.reloader.is_some()
    }

    /// World steps run so far.
    #[func]
    fn step_count(&self) -> i64 {
        i64::try_from(self.steps).unwrap_or(i64::MAX)
    }

    /// World time (µs).
    #[func]
    fn world_usec(&self) -> i64 {
        self.world.as_ref().map_or(0, World::now_us)
    }

    /// The world's time scale (0 to 1).
    #[func]
    fn time_scale(&self) -> f64 {
        self.world
            .as_ref()
            .map_or(1.0, |w| f64::from(w.clock().model().scale()) / 1e6)
    }

    /// How many events of `name` (an `Event` variant's name, e.g. "GunFired") were seen so far.
    #[func]
    fn event_count(&self, name: GString) -> i64 {
        let name = name.to_string();
        let i = if name == WON_NAME {
            Some(EVENT_NAMES.len())
        } else {
            EVENT_NAMES.iter().position(|n| *n == name)
        };
        i.map_or(-1, |i| i64::try_from(self.counts[i]).unwrap_or(i64::MAX))
    }

    #[func]
    fn live_bullets(&self) -> i64 {
        self.world
            .as_ref()
            .map_or(0, |w| i64::try_from(w.live_bullets()).unwrap_or(0))
    }

    /// The bullets' MultiMesh node.
    #[func]
    fn bullet_field(&self) -> Option<Gd<MultiMeshInstance3D>> {
        self.views.as_ref().map(|v| v.bullets.node())
    }

    /// The room's mesh node.
    #[func]
    fn room(&self) -> Option<Gd<MeshInstance3D>> {
        self.views.as_ref().map(|v| v.room.clone())
    }

    /// The room's tint (its material's `tint`).
    #[func]
    fn room_tint(&self) -> Color {
        self.views
            .as_ref()
            .and_then(|v| v.room_material.get_shader_parameter("tint").try_to().ok())
            .map_or(look::TINT_NONE, |t: Vector3| Color::from_rgb(t.x, t.y, t.z))
    }

    /// The level's box count and doorway count (what the room is built from).
    #[func]
    fn level_counts(&self) -> VarDictionary {
        let (boxes, doorways) = self.world.as_ref().map_or((0, 0), |w| {
            (w.level().boxes.len(), w.level().doorways.len())
        });
        vdict! {
            "boxes" => i64::try_from(boxes).unwrap_or(0),
            "doorways" => i64::try_from(doorways).unwrap_or(0),
        }
    }

    /// How many props the world has (and views).
    #[func]
    fn prop_count(&self) -> i64 {
        self.world
            .as_ref()
            .map_or(0, |w| i64::try_from(w.props().len()).unwrap_or(0))
    }

    /// Prop `i`'s view node.
    #[func]
    fn prop_view(&self, i: i64) -> Option<Gd<MeshInstance3D>> {
        let i = usize::try_from(i).ok()?;
        self.views.as_ref()?.props.node(i)
    }

    /// Prop `i`: {kind, state ("resting", "held_left", "held_right", "thrown", "falling",
    /// "carried", "loaded", "belted"), position (m), shots_left, ready (a gun with a round up)}. Allocates: for tests.
    #[func]
    fn prop_info(&self, i: i64) -> VarDictionary {
        let Some(p) = usize::try_from(i)
            .ok()
            .and_then(|i| self.world.as_ref()?.props().get(i).copied())
        else {
            return VarDictionary::new();
        };
        let state = match p.state {
            PropState::Resting => "resting",
            PropState::Held {
                hand: Hand::Left, ..
            } => "held_left",
            PropState::Held {
                hand: Hand::Right, ..
            } => "held_right",
            PropState::Thrown(_) => "thrown",
            PropState::Falling(_) => "falling",
            PropState::Carried { .. } => "carried",
            PropState::Loaded { .. } => "loaded",
            PropState::Belted { .. } => "belted",
        };
        vdict! {
            "kind" => format!("{:?}", p.kind).to_lowercase(),
            "state" => state,
            "position" => metres(p.pos),
            "shots_left" => i64::from(p.gun.shots_left),
            "ready" => p.gun.chambered,
        }
    }

    /// Gun `i`'s parts as drawn: {slide (0 closed to 1 back), trigger (0 to 1), fired (rounds)};
    /// empty for a prop without any. Allocates: for tests.
    #[func]
    fn prop_action(&self, i: i64) -> VarDictionary {
        let action = usize::try_from(i)
            .ok()
            .and_then(|i| self.views.as_ref()?.props.action(i));
        match action {
            Some(a) => vdict! { "slide" => a.slide, "trigger" => a.trigger, "fired" => a.fired },
            None => VarDictionary::new(),
        }
    }

    /// The belt's node.
    #[func]
    fn belt_view(&self) -> Option<Gd<MeshInstance3D>> {
        self.views.as_ref().map(|v| v.belt.node())
    }

    /// How many enemies the level has.
    #[func]
    fn enemy_count(&self) -> i64 {
        self.world
            .as_ref()
            .map_or(0, |w| i64::try_from(w.enemies().len()).unwrap_or(0))
    }

    /// Enemy `i`: {state ("waiting", "entering", "advancing", "aiming", "firing", "charging",
    /// "winding_up", "dead"), feet (m), head (m)}. Allocates: for tests.
    #[func]
    fn enemy_info(&self, i: i64) -> VarDictionary {
        let Some(world) = self.world.as_ref() else {
            return VarDictionary::new();
        };
        let Some(e) = usize::try_from(i).ok().and_then(|i| world.enemies().get(i)) else {
            return VarDictionary::new();
        };
        let state = match e.state {
            EnemyState::Waiting => "waiting",
            EnemyState::Entering => "entering",
            EnemyState::Advancing => "advancing",
            EnemyState::Aiming { .. } => "aiming",
            EnemyState::Firing { .. } => "firing",
            EnemyState::Charging => "charging",
            EnemyState::WindingUp { .. } => "winding_up",
            EnemyState::Dead => "dead",
        };
        let t = &world.tunables().enemies;
        vdict! {
            "state" => state,
            "feet" => metres(e.pos),
            "head" => metres(e.pos + game_core::fixed::Vec3::new(0, t.head_height_mm, 0)),
        }
    }

    /// How many enemy views are shown.
    #[func]
    fn enemies_shown(&self) -> i64 {
        self.views
            .as_ref()
            .map_or(0, |v| i64::try_from(v.enemies.shown_count()).unwrap_or(0))
    }

    /// The start object's node.
    #[func]
    fn start_object_view(&self) -> Option<Gd<MeshInstance3D>> {
        self.views.as_ref().map(|v| v.flow.start.clone())
    }

    /// Enemy `i`'s view as drawn: {shown, arm_dir (world, unit), glint_shown, glint_size (m),
    /// glint_at (world), light_shown, light_fill, light_at}. Allocates: for tests.
    #[func]
    fn enemy_view_info(&self, i: i64) -> VarDictionary {
        let (Ok(i), Some(v)) = (usize::try_from(i), self.views.as_ref()) else {
            return VarDictionary::new();
        };
        v.enemies.info(i)
    }

    /// When enemy `i`'s telegraph started and how long it is (world µs), while it aims: {start,
    /// length}; empty otherwise. For tests.
    #[func]
    fn enemy_telegraph(&self, i: i64) -> VarDictionary {
        let Some(world) = self.world.as_ref() else {
            return VarDictionary::new();
        };
        let Some(e) = usize::try_from(i).ok().and_then(|i| world.enemies().get(i)) else {
            return VarDictionary::new();
        };
        let length = world.tunables().enemies.telegraph_us;
        match e.state {
            EnemyState::Aiming { fire_at_us } => vdict! {
                "start" => fire_at_us - i64::from(length),
                "length" => i64::from(length),
            },
            _ => VarDictionary::new(),
        }
    }

    /// The burst pool's size.
    #[func]
    fn burst_count(&self) -> i64 {
        i64::try_from(BURSTS).unwrap_or(0)
    }

    /// Burst instance `i`: {shown, enemy, kill_time (s), push, hit, position, facing,
    /// started_usec, lifetime_usec}. Allocates: for tests.
    #[func]
    fn burst_info(&self, i: i64) -> VarDictionary {
        let (Ok(i), Some(v)) = (usize::try_from(i), self.views.as_ref()) else {
            return VarDictionary::new();
        };
        v.bursts.info(i)
    }

    /// Bursts shown now, and started so far: {shown, started}.
    #[func]
    fn burst_counts(&self) -> VarDictionary {
        let (shown, started) = self
            .views
            .as_ref()
            .map_or((0, 0), |v| (v.bursts.shown(), v.bursts.started_total));
        vdict! {
            "shown" => i64::try_from(shown).unwrap_or(0),
            "started" => i64::try_from(started).unwrap_or(0),
        }
    }

    /// Effects time (µs; see the module docs).
    #[func]
    fn fx_usec(&self) -> i64 {
        self.fx_us
    }

    /// The effects time last sent to the shaders (s; -1 before the first). The server can't be
    /// asked for a global uniform outside the editor, so this is what `record_sent` noted as it
    /// was sent.
    #[func]
    fn fx_sent(&self) -> f64 {
        self.fx_sent.map_or(-1.0, f64::from)
    }

    /// Gun `kind`'s geometry from the core's weapon data ("pistol", "shotgun", "smg"): {muzzle,
    /// grip}, mm in the hand's frame (x right, y up, z forward). Allocates: for tests.
    #[func]
    fn gun_geometry(&self, kind: GString) -> VarDictionary {
        use game_core::weapon::GunKind;
        let kind = match kind.to_string().as_str() {
            "pistol" => GunKind::Pistol,
            "shotgun" => GunKind::Shotgun,
            "smg" => GunKind::Smg,
            _ => return VarDictionary::new(),
        };
        let Some(world) = self.world.as_ref() else {
            return VarDictionary::new();
        };
        let stats = world.tunables().guns.stats(kind);
        let mm = |v: game_core::fixed::Vec3| Vector3i::new(v.x, v.y, v.z);
        vdict! { "muzzle" => mm(stats.muzzle), "grip" => mm(stats.grip) }
    }

    /// Asks for `sound` (by its name in `sound_info()`'s counts) at `at` with this tick's, through
    /// the same limits as the world's events (a whizz through its gap): a seam for tests. Unknown
    /// names are ignored.
    #[func]
    fn want_sound(&mut self, sound: GString, at: Vector3) {
        let Some(sound) = Sound::from_name(&sound.to_string()) else {
            return;
        };
        if let Some(v) = self.views.as_mut() {
            match sound {
                Sound::Whizz => v.audio.whizz(at, self.real_us),
                _ => v.audio.play(sound, at),
            }
        }
    }

    /// The flow's views: {flash_shown, flash_fade, flash_parent, message ("", "dead", "won"),
    /// celebrating, start_shown, dead_text, message_at, dead_width, won_width (m)}. Allocates: for tests.
    #[func]
    fn flow_info(&self) -> VarDictionary {
        self.views
            .as_ref()
            .map_or_else(VarDictionary::new, |v| v.flow.info())
    }

    /// Sound so far: {played, dropped, warmed, world_voices, player_voices, counts {name: n},
    /// last, last_at, last_bus, step}. Allocates: for tests.
    #[func]
    fn sound_info(&self) -> VarDictionary {
        self.views
            .as_ref()
            .map_or_else(VarDictionary::new, |v| v.audio.info())
    }

    /// Sets the World bus as for time scale `scale` (0 to 1), as a tick does: a seam for tests.
    #[func]
    fn follow_audio_scale(&mut self, scale: f64) {
        let min = self.min_scale();
        if let Some(v) = self.views.as_mut() {
            #[allow(clippy::cast_possible_truncation)] // 0 to 1.
            v.audio.follow_scale(scale as f32, min);
        }
    }

    /// Flashes shown so far and up now: {shown, up}.
    #[func]
    fn flash_counts(&self) -> VarDictionary {
        let (shown, up) = self
            .views
            .as_ref()
            .map_or((0, 0), |v| (v.flashes.shown, v.flashes.up()));
        vdict! {
            "shown" => i64::try_from(shown).unwrap_or(0),
            "up" => i64::try_from(up).unwrap_or(0),
        }
    }

    /// The spent cases lying or flying: [{at (m), flying}]. Allocates: for tests.
    #[func]
    fn casings(&self) -> Array<VarDictionary> {
        self.views.as_ref().map_or_else(Array::new, |v| {
            let cases = v.casings.list().into_iter();
            cases
                .map(|(at, flying)| vdict! { "at" => at, "flying" => flying })
                .collect()
        })
    }

    /// The haptic pulses sent (the last 64): [{hand ("left"/"right"), kind, at_usec}], and the
    /// total in `haptic_total()`. Allocates: for tests.
    #[func]
    fn haptic_log(&self) -> Array<VarDictionary> {
        self.haptics
            .log()
            .map(|p| {
                vdict! {
                    "hand" => if p.hand == LEFT { "left" } else { "right" },
                    "kind" => p.kind.name(),
                    "at_usec" => p.at_us,
                }
            })
            .collect()
    }

    /// Asks for a pulse of `kind` (a `haptics::PulseKind` name: "grab", "fire", "near_miss", ...)
    /// on `hand` (0 left, 1 right) with this tick's: a seam for tests and tools, through the same
    /// rate limit as the world's events. Unknown kinds are ignored.
    #[func]
    fn want_pulse(&mut self, hand: i64, kind: GString) {
        let kind = kind.to_string();
        if let (Ok(hand), Some(kind)) = (usize::try_from(hand), PulseKind::from_name(&kind)) {
            self.haptics.want(hand, kind);
        }
    }

    #[func]
    fn haptic_total(&self) -> i64 {
        i64::try_from(self.haptics.sent).unwrap_or(i64::MAX)
    }

    /// The wrist gauge: {visible, fill (0 to 1, -1 before the first)}.
    #[func]
    fn gauge_state(&self) -> VarDictionary {
        let (visible, fill) = self.gauge.as_ref().map_or((false, -1.0), |g| {
            (g.is_visible(), g.fill().unwrap_or(-1.0))
        });
        vdict! { "visible" => visible, "fill" => fill }
    }

    /// The core's `time.min_scale` as the world has it (a tunables spot check).
    #[func]
    fn core_min_scale(&self) -> i64 {
        self.world
            .as_ref()
            .map_or(0, |w| i64::from(w.tunables().time.min_scale))
    }

    /// The core's own bot run of the arena with the default tunables (`game_core::bot::
    /// scripted_run`, no Godot in the loop): {phase, ticks, kills, digest}. The bridge driven by
    /// the bot must match it tick for tick. Allocates: for tests.
    #[func]
    fn core_bot_run(max_ticks: i64) -> VarDictionary {
        let max = u32::try_from(max_ticks).unwrap_or(0);
        let r = game_core::bot::scripted_run(LevelDesc::arena(), Default::default(), max);
        vdict! {
            "phase" => phase_name(r.phase),
            "ticks" => i64::from(r.ticks),
            "kills" => i64::from(r.kills),
            "digest" => i64::from_ne_bytes(r.digest.to_ne_bytes()),
        }
    }

    /// The world's digest (`World::digest`), for replay checks.
    #[func]
    fn digest(&self) -> i64 {
        self.world
            .as_ref()
            .map_or(0, |w| i64::from_ne_bytes(w.digest().to_ne_bytes()))
    }

    /// What the bridge's ticks cost so far (µs, wall clock): {ticks, last, mean, p50, p99, max,
    /// most_bullets}, and the bullet buffer's uploads and moves (a move is a copy on write).
    #[func]
    fn bridge_cost(&self) -> VarDictionary {
        let c = &self.cost;
        #[allow(clippy::cast_precision_loss)]
        let mean = if c.ticks > 0 {
            c.sum_us as f64 / c.ticks as f64
        } else {
            0.0
        };
        let (uploads, moves) = self
            .views
            .as_ref()
            .map_or((0, 0), |v| v.bullets.upload_stats());
        let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        vdict! {
            "ticks" => n(c.ticks),
            "last" => i64::from(c.last_us),
            "mean" => mean,
            "p50" => i64::from(c.quantile(0.5)),
            "p99" => i64::from(c.quantile(0.99)),
            "max" => i64::from(c.max_us),
            "most_bullets" => n(u64::try_from(c.most_bullets).unwrap_or(0)),
            "kill_ticks" => n(c.kill_ticks),
            "kill_mean" => if c.kill_ticks > 0 {
                #[allow(clippy::cast_precision_loss)]
                let m = c.kill_sum_us as f64 / c.kill_ticks as f64;
                m
            } else {
                0.0
            },
            "kill_max" => i64::from(c.kill_max_us),
            "uploads" => n(uploads),
            "buffer_moves" => n(moves),
        }
    }
}

impl GameWorld {
    /// The level's phase as the frame stream's `ph` (`frame_stream::phase_code`), `None` before
    /// the world exists.
    pub(crate) fn phase_code(&self) -> Option<u8> {
        self.world
            .as_ref()
            .map(|w| phase_code(w.phase(), w.wave().0))
    }

    /// A new world of `level` with the tunables resource's values, and its views (the old ones
    /// freed), warmed again before it steps. Load time only.
    fn load_level(&mut self, level: LevelDesc) {
        let tunables = self
            .tunables
            .as_ref()
            .map_or_else(Default::default, |t| t.bind().to_core());
        let world = World::new(level, tunables);
        if let Some(mut views) = self.views.take() {
            views.audio.stop_and_settle();
            // The flash hangs on the camera once a rig is attached, so not under the root.
            views.flow.free_flash();
            views.root.free();
        }
        self.build_views(&world);
        self.attach_flash();
        self.fx_us = world.now_us();
        self.world = Some(world);
        self.reloader = None;
        self.warm_left = WARM_FRAMES;
        self.shown_phase = None;
        self.haptics.reset();
    }

    /// Builds the room and every view under one node under this one. Load time only.
    fn build_views(&mut self, world: &World) {
        let lit = look::clockwork(false);
        let turning = look::clockwork(true);
        let glow = look::glow();
        let (room, room_material) = room::build(world.level());
        let mut root = Node3D::new_alloc();
        root.set_name("Views");
        self.to_gd().upcast::<Node3D>().add_child(&root);
        let mut base = root.clone();
        base.add_child(&room);
        let level = world.level();
        base.add_child(&scenery::build(level, &turning));
        base.add_child(&scenery::air());
        let (lo, hi) = level
            .boxes
            .iter()
            .fold((Vector3::ZERO, Vector3::ZERO), |(lo, hi), b| {
                (lo.coord_min(metres(b.min)), hi.coord_max(metres(b.max)))
            });
        let bullets = BulletField::new(Aabb::new(lo, hi - lo));
        base.add_child(&bullets.node());
        let mut group = |name: &str| {
            let mut node = Node3D::new_alloc();
            node.set_name(name);
            base.add_child(&node);
            node
        };
        let mut prop_root = group("Props");
        let mut enemy_root = group("Enemies");
        let mut flash_root = group("Flashes");
        let mut burst_root = group("Bursts");
        let mut casing_root = group("Casings");
        let mut flow_root = group("Flow");
        let mut sound_root = group("Sounds");
        let feel = self.feel;
        let props = PropViews::new(world, &mut prop_root, &lit);
        let belt = BeltView::new(world, &mut prop_root, &lit);
        let enemies = EnemyViews::new(world, &mut enemy_root, &turning, &glow, &feel);
        let flashes = Flashes::new(&mut flash_root, &glow);
        let bursts = Bursts::new(world, &mut burst_root, &feel);
        let boxes = level.boxes.iter();
        let boxes = boxes.map(|b| (metres(b.min), metres(b.max))).collect();
        let casings = Casings::new(boxes, Aabb::new(lo, hi - lo), &mut casing_root, &lit);
        #[allow(clippy::cast_precision_loss)] // Millimetres.
        let radius = world.tunables().flow.start_radius_mm as f32 / 1_000.0;
        let home = level.start.map_or(Vector3::ZERO, metres);
        let flow = FlowViews::new(
            &mut flow_root,
            radius,
            home,
            metres(level.player_spot),
            &feel,
        );
        let audio = Audio::new(&mut sound_root, &feel);
        self.views = Some(Views {
            root,
            room,
            room_material,
            bullets,
            props,
            belt,
            arms: enemies.rig(),
            enemies,
            flashes,
            bursts,
            casings,
            flow,
            audio,
            lit,
        });
    }

    /// Takes the rig: the bot shows its poses on it, the gauge goes on its left hand, the death
    /// flash on its camera, and on the headset haptics go to its controllers. `GameRoot` calls
    /// this once it is ready.
    pub(crate) fn attach_rig(&mut self, rig: Gd<PlayerRig>) {
        let lit = self.views.as_ref().map(|v| v.lit.clone());
        if let (Some(mut wrist), Some(lit)) = (rig.bind().wrist_node(LEFT), lit) {
            let mut gauge = Gauge::new(&mut wrist, &lit);
            let shown = self
                .tunables
                .as_ref()
                .is_none_or(|t| t.bind().shows_scale_gauge());
            gauge.set_visible(shown);
            self.gauge = Some(gauge);
        }
        if rig.bind().uses_xr() {
            if let Some(interface) = crate::xr::openxr() {
                self.haptics.use_xr(interface.upcast());
            }
        }
        self.rig = Some(rig);
        self.attach_flash();
    }

    /// Puts the death flash on the rig's camera, once there is a rig. Load time.
    fn attach_flash(&mut self) {
        let camera = self.rig.as_ref().and_then(|r| r.bind().camera_node());
        if let (Some(camera), Some(views)) = (camera, self.views.as_mut()) {
            views.flow.attach_camera(&camera);
        }
    }

    /// One tick of `tick_us` real µs with the rig's `snapshot` (see the module docs).
    pub(crate) fn tick(&mut self, snapshot: &InputSnapshot, tick_us: u32) {
        if tick_us == 0 {
            return;
        }
        if self.warm_left > 0 {
            self.warm_left -= 1;
            self.warm(self.warm_left > 0);
            if self.warm_left == 0 {
                // Show the world as it stands (the start object, the gauge) before it steps.
                self.sync_views();
            }
            return;
        }
        let started = Instant::now();
        if snapshot.reload {
            self.reload();
        }
        let Some(world) = self.world.as_mut() else {
            return;
        };
        let mut reaching = None;
        let input = match (self.stress.as_ref(), self.bot.as_mut()) {
            (Some(stress), _) => stress.input(tick_us),
            (None, Some(bot)) => game_core::world::TickInput {
                tick_us,
                ..bot.input(world)
            },
            (None, None) => {
                let mut input = snapshot_input(snapshot, tick_us);
                if let Some(reloader) = self.reloader.as_mut() {
                    reaching = reloader.drive(world, &mut input);
                    if reaching.is_none() {
                        self.reloader = None;
                    }
                }
                input
            }
        };
        // How far the triggers look pulled: the player's as they are, a scripted one's all the way.
        self.triggers = if self.stress.is_some() || self.bot.is_some() {
            input.hands.map(|h| if h.trigger { 1.0 } else { 0.0 })
        } else {
            snapshot.hands.map(|h| h.trigger)
        };
        let (before, was_frozen) = (
            world.now_us(),
            matches!(world.phase(), Phase::Won | Phase::Dead),
        );
        world.step(&input, &mut self.events);
        if let Some(stress) = self.stress.as_mut() {
            stress.after_step(world, &mut self.events);
        }
        self.real_us += i64::from(tick_us);
        self.steps += 1;
        // Effects time (module docs).
        if self.events.first() == Some(&Event::Restarted) {
            self.fx_us = world.now_us();
        } else if was_frozen {
            #[allow(clippy::cast_possible_truncation)] // A tick's µs.
            let frozen = (f64::from(tick_us) * f64::from(self.feel.frozen_rate.max(0.0))) as i64;
            self.fx_us += frozen;
        } else {
            self.fx_us += world.now_us() - before;
        }
        let killed = self
            .events
            .iter()
            .any(|e| matches!(e, Event::EnemyKilled(_)));
        self.route_events(before);
        self.sync_views();
        if let Some(views) = self.views.as_mut() {
            // Real time for the death flash's fade.
            views.flow.tick(tick_us);
        }
        self.haptics.flush(self.real_us);
        let bullets = self.world.as_ref().map_or(0, World::live_bullets);
        let us = u32::try_from(started.elapsed().as_micros()).unwrap_or(u32::MAX);
        self.cost.record(us, bullets);
        if killed {
            self.cost.record_kill(us);
        }
        if self.bot.is_some() || self.stress.is_some() {
            self.show_scripted();
        }
        self.show_holds();
        if let Some((hand, at)) = reaching {
            self.show_reaching(hand, metres(at));
        }
    }

    /// Shows the hand a reload moves where it is, turned as the one with the pistol.
    fn show_reaching(&mut self, hand: Hand, at: Vector3) {
        if let (Some(world), Some(rig)) = (self.world.as_ref(), self.rig.as_mut()) {
            let turned = frame_basis(&world.hand(hand.other()).frame);
            rig.bind_mut()
                .place_hand(hand.index(), Transform3D::new(turned, at));
        }
    }

    /// A frame of `frame_us` with the ticks held (the XR session has no focus). The world doesn't
    /// step, but the death flash fades on: it must never stay over the whole view.
    pub(crate) fn hold(&mut self, frame_us: u32) {
        if let Some(views) = self.views.as_mut() {
            views.flow.tick(frame_us);
        }
    }

    /// The world's slowest time scale (0 to 1).
    fn min_scale(&self) -> f32 {
        #[allow(clippy::cast_precision_loss)] // Parts per million.
        self.world
            .as_ref()
            .map_or(0.0, |w| w.tunables().time.min_scale as f32 / 1e6)
    }

    /// Sends this tick's events to the views, sound and haptics, and counts them: one arm an event
    /// kind, so a new event's effects are a new arm here. The world's clock ticks first (`before`
    /// is the world time the tick started at).
    fn route_events(&mut self, before: i64) {
        let (Some(world), Some(views)) = (self.world.as_ref(), self.views.as_mut()) else {
            return;
        };
        let fx = self.fx_us;
        views.audio.begin_tick();
        let playing = matches!(world.phase(), Phase::Playing);
        if playing && world.now_us() / TICK_WORLD_US > before / TICK_WORLD_US {
            views.audio.play(Sound::Tick, CLOCK_AT);
        }
        let hand_at = |hand: Hand| metres(world.hand(hand).frame.pos);
        for e in &self.events {
            self.counts[event_index(e)] += 1;
            let h = &mut self.haptics;
            match *e {
                Event::Grabbed { hand, .. } | Event::Caught { hand, .. } => {
                    h.want(hand.index(), PulseKind::Grab);
                }
                Event::GunFired { hand, prop } => {
                    h.want(hand.index(), PulseKind::Fire);
                    if let Some(gun) = world.props().get(prop).and_then(|p| p.kind.gun()) {
                        let frame = world.hand(hand).frame;
                        let stats = world.tunables().guns.stats(gun);
                        let at = game_core::weapon::muzzle(stats, &frame);
                        views.flashes.fire(metres(at), unit(frame.forward));
                        let sound = match gun {
                            game_core::weapon::GunKind::Pistol => Sound::GunPistol,
                            game_core::weapon::GunKind::Shotgun => Sound::GunShotgun,
                            game_core::weapon::GunKind::Smg => Sound::GunSmg,
                        };
                        views.audio.play(sound, metres(at));
                        if let Some(drawn) = views.props.transform(world, prop, &views.arms) {
                            views.casings.throw(gun, stats, &drawn);
                        }
                    }
                }
                Event::GunClicked { hand, .. } => {
                    h.want(hand.index(), PulseKind::Click);
                    views.audio.play(Sound::Click, hand_at(hand));
                }
                Event::MagazineDropped { hand, .. } => {
                    h.want(hand.index(), PulseKind::MagazineOut);
                    views.audio.play(Sound::MagazineOut, hand_at(hand));
                }
                Event::MagazineInserted { hand, .. } => {
                    h.want_both(PulseKind::MagazineIn);
                    views.audio.play(Sound::MagazineIn, hand_at(hand));
                }
                Event::SlideTaken { hand, .. } => h.want(hand.index(), PulseKind::Grab),
                Event::SlideDrawn { hand, .. } => {
                    h.want_both(PulseKind::Slide);
                    views.audio.play(Sound::Slide, hand_at(hand));
                }
                Event::Threw { hand, .. } => {
                    h.want(hand.index(), PulseKind::Throw);
                    views.audio.play(Sound::Throw, hand_at(hand));
                }
                Event::BulletBlocked { hand, .. } => h.want(hand.index(), PulseKind::Block),
                Event::BulletDeflected { at, by_hand, .. } => {
                    h.want(by_hand.index(), PulseKind::Deflect);
                    views.audio.play(Sound::Deflect, metres(at));
                }
                Event::TargetPunched { hand, .. } => h.want(hand.index(), PulseKind::Punch),
                Event::EnemyFired { enemy, prop } => {
                    if let Some(e) = world.enemies().get(enemy) {
                        let t = &world.tunables().enemies;
                        let muzzle = e.muzzle(t);
                        let aim = e.aim_point(world.eyes(), t);
                        let toward = unit(aim - muzzle);
                        let forward = if toward == Vector3::ZERO {
                            unit(e.facing)
                        } else {
                            toward
                        };
                        views.flashes.fire(metres(muzzle), forward);
                        let sound = match world.props().get(prop).and_then(|p| p.kind.gun()) {
                            Some(game_core::weapon::GunKind::Shotgun) => Sound::EnemyShotgun,
                            _ => Sound::EnemyPistol,
                        };
                        views.audio.play(sound, metres(muzzle));
                        let gun = world.props().get(prop).and_then(|p| p.kind.gun());
                        let drawn = views.props.transform(world, prop, &views.arms);
                        if let (Some(gun), Some(drawn)) = (gun, drawn) {
                            let stats = world.tunables().guns.stats(gun);
                            views.casings.throw(gun, stats, &drawn);
                        }
                    }
                }
                Event::EnemyAiming { enemy, .. } | Event::EnemyWindup { enemy, .. } => {
                    if let Some(e) = world.enemies().get(enemy) {
                        let at = metres(e.muzzle(&world.tunables().enemies));
                        views.audio.play(Sound::Ratchet, at);
                    }
                }
                Event::EnemyKilled(kill) => {
                    views.bursts.start(&kill, fx);
                    views.audio.play(Sound::Burst, metres(kill.at));
                }
                Event::LevelStarted => {
                    h.want_both(PulseKind::Start);
                    views.audio.play(Sound::Start, Vector3::ZERO);
                }
                Event::PlayerKilled { .. } => {
                    h.want_both(PulseKind::Death);
                    views.flow.flash();
                    views.audio.play(Sound::Death, Vector3::ZERO);
                }
                Event::LevelWon => views.audio.play(Sound::Win, Vector3::ZERO),
                // First in its tick: what the old run left (flashes, bursts, the death flash,
                // sounds, pulses asked for) goes before the new run's events (LevelStarted's
                // pulse and chime) are routed.
                Event::Restarted => {
                    views.flashes.clear();
                    views.bursts.clear();
                    views.casings.clear();
                    views.flow.clear_flash();
                    views.audio.stop_all();
                    views.audio.begin_tick();
                    h.reset();
                }
                _ => {}
            }
        }
    }

    /// After `restart_level()`: nothing left over from the last run is shown (a restart by grab
    /// does the same as it routes `Restarted`).
    fn on_restart(&mut self) {
        if let Some(views) = self.views.as_mut() {
            views.flashes.clear();
            views.bursts.clear();
            views.casings.clear();
            views.flow.clear_flash();
            views.audio.stop_all();
        }
        self.haptics.reset();
    }

    /// Moves every view to the world's state.
    fn sync_views(&mut self) {
        let min_scale = self.min_scale();
        let (Some(world), Some(views)) = (self.world.as_ref(), self.views.as_mut()) else {
            return;
        };
        views.flashes.tick();
        let (near, near_at) = views
            .bullets
            .sync(world.bullets(), world.eyes(), NEAR_MISS_MM);
        if near > 0 {
            self.haptics.want_both(PulseKind::NearMiss);
            if let Some(at) = near_at {
                views.audio.whizz(at, self.real_us);
            }
        }
        views.props.sync(world, &views.arms, self.triggers);
        views.belt.sync(world);
        views.enemies.sync(world);
        views.bursts.tick(self.fx_us);
        views.casings.tick(self.fx_us);
        let phase = world.phase();
        if self.shown_phase != Some(phase) {
            self.shown_phase = Some(phase);
            let tint = match phase {
                Phase::Won => look::TINT_WON,
                Phase::Dead => look::TINT_DEAD,
                Phase::Start | Phase::Playing => look::TINT_NONE,
            };
            let tint = Vector3::new(tint.r, tint.g, tint.b);
            views
                .room_material
                .set_shader_parameter("tint", &tint.to_variant());
            let message = match phase {
                Phase::Won => Message::Won,
                Phase::Dead => Message::Dead,
                Phase::Start | Phase::Playing => Message::None,
            };
            views
                .flow
                .show(world.start_object().is_some(), phase == Phase::Won, message);
        }
        #[allow(clippy::cast_precision_loss)] // Parts per million.
        let scale = world.clock().model().scale() as f32 / 1e6;
        views.audio.follow_scale(scale, min_scale);
        if let Some(gauge) = self.gauge.as_mut() {
            gauge.show(scale);
        }
        let fx = fx_seconds(self.fx_us);
        if self.fx_sent != Some(fx) {
            RenderingServer::singleton()
                .global_shader_parameter_set(&self.fx_name, &record_sent(&mut self.fx_sent, fx));
        }
    }

    /// Tells the gloves what the hands hold, when that changes.
    fn show_holds(&mut self) {
        let (Some(world), Some(rig)) = (self.world.as_ref(), self.rig.as_mut()) else {
            return;
        };
        for hand in [Hand::Left, Hand::Right] {
            let state = world.hand(hand);
            let free = if state.slide.is_some() {
                Hold::Slide
            } else {
                Hold::Nothing
            };
            let held = state.held.and_then(|prop| world.props().get(prop));
            let hold = held.map_or(free, |p| Hold::of(p.kind));
            let shown = &mut self.holds[hand.index()];
            if *shown != hold {
                *shown = hold;
                rig.bind_mut().set_hold(hand.index(), hold);
            }
        }
    }

    /// The scripted player's poses (the bot's, the stress schedule's) on the rig: the camera at its
    /// eyes looking ahead (-z), the gloves at its hands.
    fn show_scripted(&mut self) {
        let (Some(world), Some(rig)) = (self.world.as_ref(), self.rig.as_mut()) else {
            return;
        };
        let hand = |h: Hand| {
            let frame = world.hand(h).frame;
            Transform3D::new(frame_basis(&frame), metres(frame.pos))
        };
        let head = Transform3D::new(Basis::IDENTITY, metres(world.eyes()));
        rig.bind_mut()
            .show_poses(head, [hand(Hand::Left), hand(Hand::Right)]);
    }

    /// Draws every view tiny in front of the camera (`on`), or puts them back (`!on`): see the
    /// module docs. Every sound plays once, silently.
    fn warm(&mut self, on: bool) {
        let camera = self
            .rig
            .as_ref()
            .map_or(Transform3D::IDENTITY, |rig| rig.bind().camera_transform());
        let at = camera
            * Transform3D::new(
                Basis::from_scale(Vector3::splat(WARM_SCALE)),
                Vector3::new(0.0, 0.0, -WARM_AHEAD),
            );
        let home = self
            .world
            .as_ref()
            .and_then(|w| w.level().start)
            .map_or(Vector3::ZERO, metres);
        let fx = self.fx_us;
        let Some(views) = self.views.as_mut() else {
            return;
        };
        let at = on.then_some(at);
        views.props.warm(at);
        views.belt.warm(at);
        views.enemies.warm(at);
        views.flashes.warm(at);
        views.bursts.warm(at, fx);
        views.casings.warm(at);
        views.flow.warm(at, home);
        views.audio.warm(on);
        views.bullets.warm(at.map(|t| t.origin));
        if !on {
            // The next sync shows what the world has.
            self.shown_phase = None;
        }
    }
}
