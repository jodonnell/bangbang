//! Sound (docs/plan.md *Feel and polish*: an audio bus with low-pass and pitch tied to the time
//! scale, so the world sounds slowed down; a bullet whizz when one passes your head; a burst
//! per kill).
//!
//! - **Sounds:** small mono WAVs in `assets/audio/`, synthesized offline by `tools/gen_sounds.py`
//!   (deterministic; `make check-sounds`), loaded once at load.
//! - **Buses** (`default_bus_layout.tres`): **World** (a low-pass filter and a pitch shift, set
//!   from the time scale) and **Player** (untouched: real time). The world's sounds go on World:
//!   the wall clock's tick (one every [`TICK_WORLD_US`] of world time, so the ticking slows with
//!   the world too), the ratchet of an enemy starting to aim or winding up, enemy shots, bursts,
//!   bullet whizzes. The player's own hand sounds go on Player (their
//!   gunshots, the empty click, reloading, the throw's whoosh), as do the start chime and the death and win
//!   stings: they are your own actions and the game's answers to them, in real time, so they stay
//!   crisp while the world around them is muffled and low. The cutoff runs exponentially from
//!   [`Feel::cutoff_min_hz`] at the slowest time to [`Feel::cutoff_max_hz`] at real time, the
//!   pitch from [`Feel::pitch_min`] to 1, in [`SCALE_STEPS`] steps: they are set only when the
//!   step changes, not every tick, and the pitch shift (an FFT on the audio thread) is bypassed at
//!   real time.
//! - **Players**, all made at load: [`WORLD_VOICES`] `AudioStreamPlayer3D`s on World and
//!   [`PLAYER_VOICES`] on Player, each pool used round robin (a busy pool cuts its oldest sound),
//!   and one plain `AudioStreamPlayer` for the stings. A sound plays where its event happened.
//!   Starting one is an engine call (and the engine makes its playback object), so at most
//!   [`Feel::sounds_per_tick`] start a tick (the rest are dropped and counted; the stings always play) and a whizz waits
//!   [`Feel::whizz_gap`] after the last.
//! - **Warming:** every sound is played once at -80 dB while the views warm.

use godot::classes::{
    AudioEffectLowPassFilter, AudioEffectPitchShift, AudioServer, AudioStream, AudioStreamPlayer,
    AudioStreamPlayer3D, Node3D, Os,
};
use godot::prelude::*;

use crate::presentation::Feel;

/// The workshop's clock ticks this often (world µs).
pub(crate) const TICK_WORLD_US: i64 = 500_000;
/// World voices: the tick, ratchets, enemy shots, bursts and whizzes overlapping.
pub(crate) const WORLD_VOICES: usize = 16;
/// The player's own voices: two hands' guns and clicks.
pub(crate) const PLAYER_VOICES: usize = 6;
/// The bus follows the time scale in this many steps.
pub(crate) const SCALE_STEPS: u32 = 64;
/// Teardown waits at most this long (µs) for the audio thread to free stopped sounds, polling.
const SETTLE_MAX_US: i32 = 250_000;
const SETTLE_POLL_US: i32 = 1_000;
/// Warming plays at this volume.
const SILENT_DB: f32 = -80.0;
const WORLD_BUS: &str = "World";
const PLAYER_BUS: &str = "Player";

/// Where a sound is mixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bus {
    /// World, positional.
    World,
    /// Player, positional.
    Player,
    /// Player, not positional (the stings).
    Ui,
}

/// Every sound, by its file's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sound {
    GunPistol,
    GunShotgun,
    GunSmg,
    EnemyPistol,
    EnemyShotgun,
    Click,
    MagazineOut,
    MagazineIn,
    Slide,
    Throw,
    Deflect,
    Tick,
    Ratchet,
    Burst,
    Whizz,
    Start,
    Death,
    Win,
}

impl Sound {
    pub(crate) const ALL: [Self; 18] = [
        Self::GunPistol,
        Self::GunShotgun,
        Self::GunSmg,
        Self::EnemyPistol,
        Self::EnemyShotgun,
        Self::Click,
        Self::MagazineOut,
        Self::MagazineIn,
        Self::Slide,
        Self::Throw,
        Self::Deflect,
        Self::Tick,
        Self::Ratchet,
        Self::Burst,
        Self::Whizz,
        Self::Start,
        Self::Death,
        Self::Win,
    ];

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The name the tests count it by.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::GunPistol => "gun_pistol",
            Self::GunShotgun => "gun_shotgun",
            Self::GunSmg => "gun_smg",
            Self::EnemyPistol => "enemy_pistol",
            Self::EnemyShotgun => "enemy_shotgun",
            Self::Click => "click",
            Self::MagazineOut => "magazine_out",
            Self::MagazineIn => "magazine_in",
            Self::Slide => "slide",
            Self::Throw => "throw",
            Self::Deflect => "deflect",
            Self::Tick => "tick",
            Self::Ratchet => "ratchet",
            Self::Burst => "burst",
            Self::Whizz => "whizz",
            Self::Start => "start",
            Self::Death => "death",
            Self::Win => "win",
        }
    }

    /// Its file in `assets/audio/` (an enemy's gun sounds as the player's, on the World bus).
    fn file(self) -> &'static str {
        match self {
            Self::GunPistol | Self::EnemyPistol => "gun_pistol",
            Self::GunShotgun | Self::EnemyShotgun => "gun_shotgun",
            Self::GunSmg => "gun_smg",
            other => other.name(),
        }
    }

    fn bus(self) -> Bus {
        match self {
            Self::EnemyPistol
            | Self::EnemyShotgun
            | Self::Tick
            | Self::Ratchet
            | Self::Burst
            | Self::Whizz => Bus::World,
            Self::GunPistol
            | Self::GunShotgun
            | Self::GunSmg
            | Self::Click
            | Self::MagazineOut
            | Self::MagazineIn
            | Self::Slide
            | Self::Throw
            | Self::Deflect => Bus::Player,
            Self::Start | Self::Death | Self::Win => Bus::Ui,
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// The World bus' effects, kept to be set from the time scale.
#[derive(Debug)]
struct WorldBus {
    index: i32,
    low_pass: Gd<AudioEffectLowPassFilter>,
    pitch: Gd<AudioEffectPitchShift>,
    pitch_on: bool,
}

/// A pool of positional players, used round robin.
#[derive(Debug)]
struct Voices {
    nodes: Vec<Gd<AudioStreamPlayer3D>>,
    /// The sound each was last given.
    holds: Vec<Option<usize>>,
    next: usize,
}

impl Voices {
    fn new(parent: &mut Gd<Node3D>, count: usize, bus: &str, name: &str) -> Self {
        let bus = StringName::from(bus);
        let nodes = (0..count)
            .map(|i| {
                let mut p = AudioStreamPlayer3D::new_alloc();
                p.set_name(&format!("{name}{i}"));
                p.set_bus(&bus);
                p.set_unit_size(3.0);
                p.set_max_distance(30.0);
                parent.add_child(&p);
                p
            })
            .collect();
        Self {
            nodes,
            holds: vec![None; count],
            next: 0,
        }
    }

    fn play(&mut self, sound: usize, stream: &Gd<AudioStream>, at: Vector3, volume_db: f32) {
        let i = self.next;
        self.next = (self.next + 1) % self.nodes.len().max(1);
        let Some(node) = self.nodes.get_mut(i) else {
            return;
        };
        if self.holds[i] != Some(sound) {
            self.holds[i] = Some(sound);
            node.set_stream(stream);
        }
        node.set_volume_db(volume_db);
        node.set_position(at);
        node.play();
    }

    fn stop_all(&mut self) {
        for n in &mut self.nodes {
            n.stop();
            n.set_volume_db(0.0);
        }
    }
}

/// The last sound started, for the tests.
#[derive(Clone, Copy, Debug)]
struct Last {
    sound: Sound,
    at: Vector3,
}

/// The game's sound: streams, pools, the World bus.
#[derive(Debug)]
pub(crate) struct Audio {
    streams: Vec<Option<Gd<AudioStream>>>,
    world: Voices,
    player: Voices,
    ui: Gd<AudioStreamPlayer>,
    bus: Option<WorldBus>,
    /// The time-scale step last set on the bus.
    step: Option<u32>,
    started_this_tick: u32,
    last_whizz_us: Option<i64>,
    feel: Feel,
    counts: [u64; Sound::ALL.len()],
    /// Sounds started, dropped by the per-tick limit, and played silently while warming.
    pub(crate) played: u64,
    pub(crate) dropped: u64,
    pub(crate) warmed: u64,
    last: Option<Last>,
}

impl Audio {
    /// Loads the sounds and makes every player under `parent`. Load time only.
    pub(crate) fn new(parent: &mut Gd<Node3D>, feel: &Feel) -> Self {
        let streams = Sound::ALL
            .iter()
            .map(|s| {
                let path = format!("res://assets/audio/{}.wav", s.file());
                let stream = godot::tools::try_load::<AudioStream>(&path).ok();
                if stream.is_none() {
                    godot_error!("game_godot: no sound at {path}");
                }
                stream
            })
            .collect();
        let world = Voices::new(parent, WORLD_VOICES, WORLD_BUS, "WorldVoice");
        let player = Voices::new(parent, PLAYER_VOICES, PLAYER_BUS, "PlayerVoice");
        let mut ui = AudioStreamPlayer::new_alloc();
        ui.set_name("Stings");
        ui.set_bus(PLAYER_BUS);
        parent.add_child(&ui);
        let server = AudioServer::singleton();
        let index = server.get_bus_index(WORLD_BUS);
        let bus = (index >= 0)
            .then(|| {
                let low_pass = server
                    .get_bus_effect(index, 0)?
                    .try_cast::<AudioEffectLowPassFilter>()
                    .ok()?;
                let pitch = server
                    .get_bus_effect(index, 1)?
                    .try_cast::<AudioEffectPitchShift>()
                    .ok()?;
                Some(WorldBus {
                    index,
                    low_pass,
                    pitch,
                    pitch_on: server.is_bus_effect_enabled(index, 1),
                })
            })
            .flatten();
        if bus.is_none() {
            godot_error!("game_godot: no World bus with a low-pass and a pitch shift (default_bus_layout.tres)");
        }
        Self {
            streams,
            world,
            player,
            ui,
            bus,
            step: None,
            started_this_tick: 0,
            last_whizz_us: None,
            feel: *feel,
            counts: [0; Sound::ALL.len()],
            played: 0,
            dropped: 0,
            warmed: 0,
            last: None,
        }
    }

    /// A new tick: its sounds count against the per-tick limit afresh.
    pub(crate) fn begin_tick(&mut self) {
        self.started_this_tick = 0;
    }

    /// Plays `sound` at `at` (m, world; ignored by the stings), within the per-tick limit;
    /// the stings neither count against it nor are dropped by it.
    pub(crate) fn play(&mut self, sound: Sound, at: Vector3) {
        if sound.bus() != Bus::Ui {
            if self.started_this_tick >= self.feel.sounds_per_tick {
                self.dropped += 1;
                return;
            }
            self.started_this_tick += 1;
        }
        self.start(sound, at, 0.0);
        self.played += 1;
        self.counts[sound.index()] += 1;
        self.last = Some(Last { sound, at });
    }

    /// A whizz at `at` at real time `real_us`, unless the last was under the gap ago.
    pub(crate) fn whizz(&mut self, at: Vector3, real_us: i64) {
        #[allow(clippy::cast_possible_truncation)] // Seconds to µs.
        let gap = (f64::from(self.feel.whizz_gap) * 1e6) as i64;
        if self
            .last_whizz_us
            .is_some_and(|t| real_us - t < gap && real_us >= t)
        {
            return;
        }
        self.last_whizz_us = Some(real_us);
        self.play(Sound::Whizz, at);
    }

    fn start(&mut self, sound: Sound, at: Vector3, volume_db: f32) {
        let i = sound.index();
        let Some(stream) = self.streams[i].as_ref() else {
            return;
        };
        match sound.bus() {
            Bus::World => self.world.play(i, stream, at, volume_db),
            Bus::Player => self.player.play(i, stream, at, volume_db),
            Bus::Ui => {
                self.ui.set_stream(stream);
                self.ui.set_volume_db(volume_db);
                self.ui.play();
            }
        }
    }

    /// Stops every sound (a restart; warming's end).
    pub(crate) fn stop_all(&mut self) {
        self.world.stop_all();
        self.player.stop_all();
        self.ui.stop();
        self.ui.set_volume_db(0.0);
        self.last_whizz_us = None;
    }

    /// Stops every sound and waits for the audio thread to mix a few times, so the stopped
    /// playbacks are freed: one still waiting for a mix at exit is reported as leaked. The
    /// players stop themselves as they leave the tree (before the world does), so this waits
    /// whenever any sound has been started. For teardown only: it blocks.
    pub(crate) fn stop_and_settle(&mut self) {
        self.stop_all();
        if self.played + self.warmed == 0 {
            return;
        }
        // Two mixes after the stop (the time since the last mix drops at each), at most
        // SETTLE_MAX_US.
        let server = AudioServer::singleton();
        let os = Os::singleton();
        let (mut last, mut mixes, mut waited) = (server.get_time_since_last_mix(), 0, 0);
        while mixes < 2 && waited < SETTLE_MAX_US {
            os.delay_usec(SETTLE_POLL_US);
            waited += SETTLE_POLL_US;
            let t = server.get_time_since_last_mix();
            if t < last {
                mixes += 1;
            }
            last = t;
        }
    }

    /// Sets the World bus for the time scale `scale` (0 to 1; `min_scale` the slowest the world
    /// gets), when that moves it a step.
    pub(crate) fn follow_scale(&mut self, scale: f32, min_scale: f32) {
        let span = (1.0 - min_scale).max(1e-6);
        let u = ((scale - min_scale) / span).clamp(0.0, 1.0);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )] // 0 to SCALE_STEPS.
        let step = (u * SCALE_STEPS as f32).round() as u32;
        if self.step == Some(step) {
            return;
        }
        self.step = Some(step);
        let Some(bus) = self.bus.as_mut() else {
            return;
        };
        #[allow(clippy::cast_precision_loss)] // 0 to SCALE_STEPS.
        let u = step as f32 / SCALE_STEPS as f32;
        let (lo, hi) = (
            self.feel.cutoff_min_hz.max(1.0),
            self.feel.cutoff_max_hz.max(1.0),
        );
        bus.low_pass.set_cutoff(lo * (hi / lo).powf(u));
        let pitch = self.feel.pitch_min + (1.0 - self.feel.pitch_min) * u;
        bus.pitch.set_pitch_scale(pitch.max(0.01));
        let on = step < SCALE_STEPS;
        if bus.pitch_on != on {
            bus.pitch_on = on;
            AudioServer::singleton().set_bus_effect_enabled(bus.index, 1, on);
        }
    }

    /// Plays every sound once, silently (warming), or stops them all again.
    pub(crate) fn warm(&mut self, on: bool) {
        if on {
            if self.warmed > 0 {
                return;
            }
            for s in Sound::ALL {
                self.start(s, Vector3::ZERO, SILENT_DB);
                self.warmed += 1;
            }
        } else {
            self.stop_all();
        }
    }

    /// {played, dropped, warmed, world_voices, player_voices, counts {name: n}, playing (pooled
    /// voices sounding now), last, last_at, last_bus, step}.
    /// Allocates: for tests.
    pub(crate) fn info(&self) -> VarDictionary {
        let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        let mut counts = VarDictionary::new();
        for s in Sound::ALL {
            counts.set(s.name(), n(self.counts[s.index()]));
        }
        let last_stream = self.last.and_then(|l| match l.sound.bus() {
            Bus::World => self.world.nodes.iter().find(|p| p.get_position() == l.at),
            Bus::Player => self.player.nodes.iter().find(|p| p.get_position() == l.at),
            Bus::Ui => None,
        });
        let playing = [&self.world, &self.player]
            .into_iter()
            .flat_map(|v| &v.nodes)
            .filter(|p| p.is_playing())
            .count();
        vdict! {
            "played" => n(self.played),
            "dropped" => n(self.dropped),
            "warmed" => n(self.warmed),
            "world_voices" => i64::try_from(self.world.nodes.len()).unwrap_or(0),
            "player_voices" => i64::try_from(self.player.nodes.len()).unwrap_or(0),
            "counts" => &counts,
            "playing" => i64::try_from(playing).unwrap_or(0),
            "last" => self.last.map_or("", |l| l.sound.name()),
            "last_at" => self.last.map_or(Vector3::ZERO, |l| l.at),
            "last_bus" => last_stream.map_or(String::new(), |p| p.get_bus().to_string()),
            "step" => self.step.map_or(-1, i64::from),
        }
    }
}
