//! `GameTunables`: every constant of the core in one resource (`res://tunables.tres`), editable in
//! the editor and loaded at the start, so the time model, the guns, props and enemies can be tuned
//! without a rebuild (docs/plan.md *The time model*). A new resource holds the core's own
//! defaults (`WorldTunables::default()`), so the `.tres` stores only what was changed.
//!
//! Each property is the core field of the same name (grouped by the core struct it belongs to),
//! in the core's units (mm, mm/s, µs, permille, parts per million), as an `int` (or a `Vector3i`
//! for an offset in mm). Values out of a field's range are clamped into it when the resource is
//! converted ([`GameTunables::to_core`]); the core then sanitizes what would break it.
//!
//! The one presentation flag here, `show_scale_gauge`, isn't the core's: it shows the debug time
//! gauge on the left wrist.

// godot-rust's `#[export]` generates `pub` accessors on this crate-private class.
#![allow(unreachable_pub)]

use std::hash::{Hash, Hasher};

use game_core::fixed::Vec3;
use game_core::world::WorldTunables;
use godot::classes::{IResource, Resource};
use godot::prelude::*;

/// A core field's value as the resource holds it, and back.
trait Knob<Core> {
    fn from_core(core: &Core) -> Self;
    fn to_core(&self) -> Core;
}

macro_rules! int_knob {
    ($($t:ty),*) => {$(
        impl Knob<$t> for i64 {
            fn from_core(core: &$t) -> Self {
                i64::from(*core)
            }
            fn to_core(&self) -> $t {
                <$t>::try_from(*self).unwrap_or(if *self < 0 { <$t>::MIN } else { <$t>::MAX })
            }
        }
    )*};
}
int_knob!(u8, u32, i32);

impl Knob<Vec3> for Vector3i {
    fn from_core(core: &Vec3) -> Self {
        Vector3i::new(core.x, core.y, core.z)
    }
    fn to_core(&self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }
}

/// Declares the resource: per group, its fields (`name: type = (path in WorldTunables);`), and
/// the conversions both ways and the list of names, all from the one table.
macro_rules! tunables {
    ($(
        $group:tt {
            $first:ident : $first_ty:ty = ($($first_path:tt)+);
            $($field:ident : $ty:ty = ($($path:tt)+);)*
        }
    )*) => {
        #[derive(GodotClass, Debug)]
        #[class(base = Resource, tool)]
        pub(crate) struct GameTunables {
            base: Base<Resource>,
            $(
                #[export_group(name = $group)]
                #[export]
                $first: $first_ty,
                $(
                    #[export]
                    $field: $ty,
                )*
            )*
            #[export_group(name = "Presentation")]
            /// Shows the time-scale gauge on the left wrist (a debug readout).
            #[export]
            show_scale_gauge: bool,
        }

        impl GameTunables {
            fn from_core(t: &WorldTunables, base: Base<Resource>) -> Self {
                Self {
                    base,
                    $(
                        $first: Knob::from_core(&t.$($first_path)+),
                        $($field: Knob::from_core(&t.$($path)+),)*
                    )*
                    show_scale_gauge: true,
                }
            }

            /// The core's tunables these values give.
            pub(crate) fn to_core(&self) -> WorldTunables {
                let mut t = WorldTunables::default();
                $(
                    t.$($first_path)+ = self.$first.to_core();
                    $(t.$($path)+ = self.$field.to_core();)*
                )*
                t
            }

            /// Every core property's name, in the table's order.
            const NAMES: &'static [&'static str] = &[$(stringify!($first), $(stringify!($field),)*)*];
        }
    };
}

tunables! {
    "Time" {
        time_min_scale: i64 = (time.min_scale);
        time_full_speed_mm_s: i64 = (time.full_speed_mm_s);
        time_deadzone_mm_s: i64 = (time.deadzone_mm_s);
        time_head_weight_permille: i64 = (time.head_weight_permille);
        time_hand_weight_permille: i64 = (time.hand_weight_permille);
        time_speed_window_us: i64 = (time.speed_window_us);
        time_rise_us: i64 = (time.rise_us);
        time_fall_us: i64 = (time.fall_us);
        time_burst_world_us: i64 = (time.burst_world_us);
        time_burst_rate: i64 = (time.burst_rate);
        time_burst_max_pending_us: i64 = (time.burst_max_pending_us);
    }
    "World" {
        turret_period_us: i64 = (turret_period_us);
        turret_bullet_speed_mm_s: i64 = (turret_bullet_speed_mm_s);
        turret_radius_mm: i64 = (turret_radius_mm);
        turret_height_mm: i64 = (turret_height_mm);
        bullet_radius_mm: i64 = (bullet_radius_mm);
        bullet_lifetime_us: i64 = (bullet_lifetime_us);
        body_head_radius_mm: i64 = (body.head_radius_mm);
        body_torso_top_mm: i64 = (body.torso_top_mm);
        body_torso_bottom_mm: i64 = (body.torso_bottom_mm);
        body_torso_radius_mm: i64 = (body.torso_radius_mm);
    }
    "Props" {
        props_pistol_radius_mm: i64 = (props.shapes[0].radius_mm);
        props_pistol_half_length_mm: i64 = (props.shapes[0].half_length_mm);
        props_shotgun_radius_mm: i64 = (props.shapes[1].radius_mm);
        props_shotgun_half_length_mm: i64 = (props.shapes[1].half_length_mm);
        props_smg_radius_mm: i64 = (props.shapes[2].radius_mm);
        props_smg_half_length_mm: i64 = (props.shapes[2].half_length_mm);
        props_bottle_radius_mm: i64 = (props.shapes[3].radius_mm);
        props_bottle_half_length_mm: i64 = (props.shapes[3].half_length_mm);
        props_ashtray_radius_mm: i64 = (props.shapes[4].radius_mm);
        props_ashtray_half_length_mm: i64 = (props.shapes[4].half_length_mm);
        props_mug_radius_mm: i64 = (props.shapes[5].radius_mm);
        props_mug_half_length_mm: i64 = (props.shapes[5].half_length_mm);
        props_bat_radius_mm: i64 = (props.shapes[6].radius_mm);
        props_bat_half_length_mm: i64 = (props.shapes[6].half_length_mm);
        props_magazine_radius_mm: i64 = (props.shapes[7].radius_mm);
        props_magazine_half_length_mm: i64 = (props.shapes[7].half_length_mm);
        props_reach_mm: i64 = (props.reach_mm);
        props_fist_radius_mm: i64 = (props.fist_radius_mm);
        props_throw_window_us: i64 = (props.throw_window_us);
        props_throw_lookback_us: i64 = (props.throw_lookback_us);
        props_throw_boost_permille: i64 = (props.throw_boost_permille);
        props_throw_boost_up_permille: i64 = (props.throw_boost_up_permille);
        props_bat_grip_mm: Vector3i = (props.bat_grip);
        props_punch_window_us: i64 = (props.punch_window_us);
        props_throw_min_speed_mm_s: i64 = (props.throw_min_speed_mm_s);
        props_throw_max_speed_mm_s: i64 = (props.throw_max_speed_mm_s);
        props_punch_min_speed_mm_s: i64 = (props.punch_min_speed_mm_s);
        props_deflect_min_speed_mm_s: i64 = (props.deflect_min_speed_mm_s);
        props_deflect_speed_permille: i64 = (props.deflect_speed_permille);
        props_gravity_mm_s2: i64 = (props.gravity_mm_s2);
        props_restitution_permille: i64 = (props.restitution_permille);
        props_friction_permille: i64 = (props.friction_permille);
        props_rest_speed_mm_s: i64 = (props.rest_speed_mm_s);
        props_spin_mdeg_per_mm: i64 = (props.spin_mdeg_per_mm);
        props_flight_lifetime_us: i64 = (props.flight_lifetime_us);
    }
    "Pistol" {
        pistol_shots: i64 = (guns.pistol.shots);
        pistol_pellets: i64 = (guns.pistol.pellets);
        pistol_burst: i64 = (guns.pistol.burst);
        pistol_burst_interval_us: i64 = (guns.pistol.burst_interval_us);
        pistol_cooldown_us: i64 = (guns.pistol.cooldown_us);
        pistol_bullet_speed_mm_s: i64 = (guns.pistol.bullet_speed_mm_s);
        pistol_spread_permille: i64 = (guns.pistol.spread_permille);
        pistol_muzzle_mm: Vector3i = (guns.pistol.muzzle);
        pistol_grip_mm: Vector3i = (guns.pistol.grip);
    }
    "Shotgun" {
        shotgun_shots: i64 = (guns.shotgun.shots);
        shotgun_pellets: i64 = (guns.shotgun.pellets);
        shotgun_burst: i64 = (guns.shotgun.burst);
        shotgun_burst_interval_us: i64 = (guns.shotgun.burst_interval_us);
        shotgun_cooldown_us: i64 = (guns.shotgun.cooldown_us);
        shotgun_bullet_speed_mm_s: i64 = (guns.shotgun.bullet_speed_mm_s);
        shotgun_spread_permille: i64 = (guns.shotgun.spread_permille);
        shotgun_muzzle_mm: Vector3i = (guns.shotgun.muzzle);
        shotgun_grip_mm: Vector3i = (guns.shotgun.grip);
    }
    "SMG" {
        smg_shots: i64 = (guns.smg.shots);
        smg_pellets: i64 = (guns.smg.pellets);
        smg_burst: i64 = (guns.smg.burst);
        smg_burst_interval_us: i64 = (guns.smg.burst_interval_us);
        smg_cooldown_us: i64 = (guns.smg.cooldown_us);
        smg_bullet_speed_mm_s: i64 = (guns.smg.bullet_speed_mm_s);
        smg_spread_permille: i64 = (guns.smg.spread_permille);
        smg_muzzle_mm: Vector3i = (guns.smg.muzzle);
        smg_grip_mm: Vector3i = (guns.smg.grip);
    }
    "Enemies" {
        enemy_walk_speed_mm_s: i64 = (enemies.walk_speed_mm_s);
        enemy_run_speed_mm_s: i64 = (enemies.run_speed_mm_s);
        enemy_telegraph_us: i64 = (enemies.telegraph_us);
        enemy_recover_us: i64 = (enemies.recover_us);
        enemy_windup_us: i64 = (enemies.windup_us);
        enemy_melee_range_mm: i64 = (enemies.melee_range_mm);
        enemy_fist_reach_mm: i64 = (enemies.fist_reach_mm);
        enemy_fist_radius_mm: i64 = (enemies.fist_radius_mm);
        enemy_head_height_mm: i64 = (enemies.head_height_mm);
        enemy_head_radius_mm: i64 = (enemies.head_radius_mm);
        enemy_torso_bottom_mm: i64 = (enemies.torso_bottom_mm);
        enemy_torso_top_mm: i64 = (enemies.torso_top_mm);
        enemy_torso_radius_mm: i64 = (enemies.torso_radius_mm);
        enemy_shoulder_mm: i64 = (enemies.shoulder_mm);
        enemy_arm_mm: i64 = (enemies.arm_mm);
        enemy_bullet_speed_mm_s: i64 = (enemies.bullet_speed_mm_s);
        enemy_chest_drop_mm: i64 = (enemies.chest_drop_mm);
        enemy_replan_us: i64 = (enemies.replan_us);
        enemy_drop_flight_us: i64 = (enemies.drop_flight_us);
        enemy_drop_ahead_mm: i64 = (enemies.drop_ahead_mm);
        enemy_drop_below_eyes_mm: i64 = (enemies.drop_below_eyes_mm);
        enemy_pistol_shots: i64 = (enemies.pistol_shots);
    }
    "Reload" {
        reload_belt_magazines: i64 = (reload.belt_magazines);
        reload_belt_below_mm: i64 = (reload.belt_below_mm);
        reload_insert_reach_mm: i64 = (reload.insert_reach_mm);
        reload_slide_reach_mm: i64 = (reload.slide_reach_mm);
        reload_slide_pull_mm: i64 = (reload.slide_pull_mm);
        reload_eject_speed_mm_s: i64 = (reload.eject_speed_mm_s);
    }
    "Flow" {
        flow_first_wave_delay_us: i64 = (flow.first_wave_delay_us);
        flow_wave_delay_us: i64 = (flow.wave_delay_us);
        flow_start_radius_mm: i64 = (flow.start_radius_mm);
    }
}

#[godot_api]
impl IResource for GameTunables {
    fn init(base: Base<Resource>) -> Self {
        Self::from_core(&WorldTunables::default(), base)
    }
}

#[godot_api]
impl GameTunables {
    /// Whether these values are exactly the core's defaults (`WorldTunables::default()`).
    #[func]
    fn is_core_default(&self) -> bool {
        self.to_core() == WorldTunables::default()
    }

    /// A hash of the core tunables these values give (for tests: each property must reach the
    /// core, and reach its own field).
    #[func]
    fn core_hash(&self) -> i64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.to_core().hash(&mut h);
        i64::from_ne_bytes(h.finish().to_ne_bytes())
    }

    /// The names of every property that maps to a core field, in order.
    #[func]
    fn core_property_names() -> PackedStringArray {
        Self::NAMES
            .iter()
            .map(|name| GString::from(*name))
            .collect()
    }

    /// Whether the scale gauge shows (see the module docs).
    pub(crate) fn shows_scale_gauge(&self) -> bool {
        self.show_scale_gauge
    }
}
