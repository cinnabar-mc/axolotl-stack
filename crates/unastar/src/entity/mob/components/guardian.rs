//! `minecraft:behavior.guardian_attack`, the beam of the guardians (run by
//! `mob::ai::guardian`, its damage dealt by `mob::combat::beam`).

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::insert_infallible;
use super::hostile::controls;
use super::shore::ticks;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// `minecraft:behavior.guardian_attack`. The published form lets only the
/// guardian classes use it (`NativeTraits::guardian`); on any other mob it
/// never starts.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GuardianAttackGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Added to the mob's attack damage...
    pub magic_damage: f32,
    /// ... on Hard, and for an elder guardian.
    pub hard_extra_damage: f32,
    pub elder_extra_damage: f32,
    /// Closer than this only an elder keeps its beam on its target.
    pub min_distance: f64,
    /// Ticks from the start of the attack to its sound.
    pub sound_delay_ticks: u32,
    /// Degrees a tick its head turns up or down, and sideways, to its target.
    pub x_max_rotation: f32,
    pub y_max_head_rotation: f32,
}

/// Register the guardian's goal.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorGuardianAttack| {
        GuardianAttackGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            magic_damage: b.magic_damage as f32,
            hard_extra_damage: b.hard_mode_extra_magic_damage as f32,
            elder_extra_damage: b.elder_extra_magic_damage as f32,
            min_distance: f64::from(b.min_distance.max(0.0)),
            sound_delay_ticks: ticks(b.sound_delay_time),
            x_max_rotation: b.x_max_rotation.max(0.0),
            y_max_head_rotation: b.y_max_head_rotation,
        }
    })
}
