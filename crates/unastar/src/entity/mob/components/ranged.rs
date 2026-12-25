//! Ranged and avoidance components: `minecraft:behavior.ranged_attack`,
//! `minecraft:shooter` and `minecraft:behavior.avoid_mob_type` (run by
//! `mob::ai::{ranged, avoid}` and `mob::combat::ranged`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, EntityTypes, MobDescriptor, RangedAttackGoalDefinitionInRangeMovementMode,
};
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::filter::Filter;

use super::avoid_block::{FleeSound, UnnamedSound, self_events};
use super::common::{FilterError, SelfEvent, SelfEventError, filter, insert};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a ranged or avoidance body cannot be compiled.
#[derive(Debug, Error)]
pub enum RangedError {
    #[error("ranged_attack in_range_movement_mode follow_target is not implemented")]
    FollowTarget,
    #[error("shooter {0} is not implemented")]
    Shooter(&'static str),
    #[error("shooter aux_val {0}: the tipped arrow's hit effect is not measured")]
    TippedArrow(u8),
    #[error(transparent)]
    Sound(#[from] UnnamedSound),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for RangedError {}

/// The charged attack of a `behavior.ranged_attack` with a
/// `charge_shoot_trigger` (the blaze, the ghast), from the published meaning
/// of its fields: the charge grows while the target is in sight and in range
/// and falls while it is not, the mob shows it from `charge_shoot_trigger`
/// on, and a full charge fires `burst_shots` shots `burst_interval` apart.
/// It is full at `charge_shoot_trigger` plus `charge_charged_trigger`, or at
/// twice `charge_shoot_trigger` without the latter. The timing is
/// provisional: no capture shows a charged shooter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChargedAttack {
    /// Ticks of charge from which the mob shows it.
    pub shown_ticks: i32,
    /// Ticks of charge that fire the burst.
    pub full_ticks: i32,
    pub shots: i32,
    /// Ticks between the shots of a burst.
    pub shot_interval_ticks: i32,
}

/// `minecraft:behavior.ranged_attack`: shoot the target from range.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RangedAttackGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Charged bursts instead of the reload timer.
    pub charged: Option<ChargedAttack>,
    /// Reload ticks at no distance and at `range_max` (seconds × 20); the
    /// reload scales with the target's distance between them.
    pub interval_min_ticks: f32,
    pub interval_max_ticks: f32,
    /// The target must be closer than this to be shot at, blocks.
    pub range_max: f32,
    /// Below this the mob does not shoot either (0: no minimum).
    pub range_min: f32,
    /// Ticks the target must be in sight before the mob stops to shoot.
    pub sight_ticks: i32,
    pub speed_multiplier: f32,
    pub x_max_rotation: f32,
    pub y_max_head_rotation: f32,
    pub swing: bool,
    pub set_persistent: bool,
}

/// `minecraft:shooter`: the projectile the ranged attack launches.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ShooterConfig {
    pub projectile: Arc<str>,
    /// The projectile's aux value (a tipped arrow's potion plus one), if
    /// any.
    pub aux: Option<u8>,
    /// Launch speed instead of the projectile's own `power`.
    pub power: Option<f64>,
    /// Played by the shooter as it shoots (none when empty).
    pub sound: Option<Arc<str>>,
    /// `magic`: the ranged goal waits while the mob drinks a potion
    /// (`mob::ai::potion`).
    pub magic: bool,
    /// Projectiles shot instead of `projectile`: the first whose filter and
    /// chance pass.
    pub choices: Arc<[ShooterChoice]>,
}

/// One `projectiles` entry of `minecraft:shooter`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShooterChoice {
    pub projectile: Arc<str>,
    pub aux: Option<u8>,
    /// Evaluated with the target as `other`.
    pub filter: Filter,
    pub chance: f32,
    /// The shooter drops its target after the shot.
    pub lose_target: bool,
}

/// One `entity_types` entry of `behavior.avoid_mob_type`.
#[derive(Debug, Clone, PartialEq)]
pub struct AvoidEntry {
    pub filter: Filter,
    pub max_dist: f32,
    pub max_flee: f32,
    pub sprint_distance: f32,
    pub walk_speed_multiplier: f32,
    pub sprint_speed_multiplier: f32,
    /// Only an actor whose group is larger than the mob's is avoided.
    pub check_if_outnumbered: bool,
}

/// `minecraft:behavior.avoid_mob_type`: walk away from mobs of the listed
/// types.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AvoidMobTypeGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub entries: Arc<[AvoidEntry]>,
    /// Flee positions are drawn this far away horizontally and vertically.
    pub avoid_target_xz: i32,
    pub avoid_target_y: i32,
    pub ignore_visibility: bool,
    /// `probability_per_strength`: how likely each point of the other's
    /// strength makes it stay. (Java Edition's wolves mind strong llamas more.)
    pub boldness: f32,
    /// The mob drops its attack target when it flees.
    pub remove_target: bool,
    pub sound: FleeSound,
    /// Fired once the mob stops fleeing.
    pub on_escape: Arc<[SelfEvent]>,
}

/// Register the ranged and avoidance component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile_ranged_attack)?;
    insert(builder, compile_shooter)?;
    insert(builder, compile_avoid_mob_type)
}

fn seconds_to_ticks(seconds: f32) -> f32 {
    seconds * TICKS_PER_SECOND
}

/// The charged attack of a goal; `charge_shoot_trigger` turns it on (its
/// published description), and the burst fields only count with it.
fn charged_attack(b: &body::BehaviorRangedAttack) -> Option<ChargedAttack> {
    let ticks = |seconds: f32| (seconds * TICKS_PER_SECOND).round() as i32;
    if b.charge_shoot_trigger <= 0.0 {
        return None;
    }
    let full = if b.charge_charged_trigger > 0.0 {
        b.charge_shoot_trigger + b.charge_charged_trigger
    } else {
        b.charge_shoot_trigger * 2.0
    };
    Some(ChargedAttack {
        shown_ticks: ticks(b.charge_shoot_trigger),
        full_ticks: ticks(full).max(1),
        shots: b.burst_shots.max(1),
        shot_interval_ticks: ticks(b.burst_interval).max(1),
    })
}

fn compile_ranged_attack(b: body::BehaviorRangedAttack) -> Result<RangedAttackGoal, RangedError> {
    let charged = charged_attack(&b);
    if b.in_range_movement_mode == RangedAttackGoalDefinitionInRangeMovementMode::FollowTarget {
        return Err(RangedError::FollowTarget);
    }
    // The legacy fields (`attack_interval_min/max`, `attack_radius`,
    // `attack_radius_min`) win over the current ones when authored, as the
    // bogged's `attack_interval: 3.5` and `attack_radius: 15` do.
    let interval_min = b.attack_interval_min.unwrap_or(b.attack_interval.min);
    let interval_max = b.attack_interval_max.unwrap_or(b.attack_interval.max);
    let range_max = b.attack_radius.unwrap_or(b.attack_range.max);
    let range_min = b.attack_radius_min.unwrap_or(b.attack_range.min);
    Ok(RangedAttackGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        charged,
        interval_min_ticks: seconds_to_ticks(interval_min.max(0.0)),
        interval_max_ticks: seconds_to_ticks(interval_max.max(interval_min).max(0.0)),
        range_max,
        range_min: range_min.max(0.0),
        sight_ticks: seconds_to_ticks(b.target_in_sight_time) as i32,
        speed_multiplier: b.speed_multiplier,
        x_max_rotation: b.x_max_rotation,
        y_max_head_rotation: b.y_max_head_rotation,
        swing: b.swing,
        set_persistent: b.set_persistent,
    })
}

fn compile_shooter(b: body::Shooter) -> Result<ShooterConfig, RangedError> {
    if !b.power.is_finite() || b.power < 0.0 {
        return Err(RangedError::Shooter("a negative power"));
    }
    let (projectile, aux) = shot(&b.def, b.aux_val)?;
    let choices = b
        .projectiles
        .iter()
        .map(|choice| {
            let (projectile, aux) = shot(&choice.def, choice.aux_val)?;
            Ok(ShooterChoice {
                projectile,
                aux,
                filter: match &choice.filters {
                    Some(json) => filter(json)?,
                    None => Filter::always(),
                },
                chance: choice.chance,
                lose_target: choice.lose_target,
            })
        })
        .collect::<Result<Vec<_>, RangedError>>()?;
    Ok(ShooterConfig {
        projectile,
        aux,
        // "A power of 0 will be overwritten by the default projectile throw
        // power" (the published description).
        power: (b.power > 0.0)
            .then(|| f64::from(b.power).min(crate::entity::projectile::MAX_POWER)),
        sound: (!b.sound.is_empty()).then(|| Arc::from(b.sound.as_str())),
        magic: b.magic,
        choices: choices.into(),
    })
}

/// A shot's projectile and its aux value: a splash potion's potion, or a
/// tipped arrow's potion plus one, whose hit effect must be measured.
fn shot(def: &str, aux_val: i32) -> Result<(Arc<str>, Option<u8>), RangedError> {
    let projectile = if def.contains(':') {
        def.to_owned()
    } else {
        format!("minecraft:{def}")
    };
    let aux = u8::try_from(aux_val).ok();
    if projectile != ActorType::SplashPotion.name()
        && let Some(aux) = aux
        && !crate::entity::mob::constants::MEASURED_TIPPED_ARROWS.contains(&aux)
    {
        return Err(RangedError::TippedArrow(aux));
    }
    Ok((Arc::from(projectile.as_str()), aux))
}

/// The published `max_flee` of the goal and of its entries.
const DEFAULT_MAX_FLEE: f32 = 10.0;
/// The published `max_dist` of the goal, and the one of its entries.
const DEFAULT_GOAL_MAX_DIST: f32 = 3.0;
const DEFAULT_ENTRY_MAX_DIST: f32 = 16.0;

fn compile_avoid_mob_type(b: body::BehaviorAvoidMobType) -> Result<AvoidMobTypeGoal, RangedError> {
    let list: &[MobDescriptor] = match &b.entity_types {
        EntityTypes::List(list) => list,
        EntityTypes::MobDescriptor(one) => std::slice::from_ref(one),
    };
    let entries = list
        .iter()
        .map(|entry| {
            // An entry always carries its own distances and speeds (the
            // descriptor's published defaults); only the sprint distance is
            // the goal's. Provisional: an entry that leaves its flight or its
            // range at the default takes the goal's `max_flee` (the panda's
            // 20) or `max_dist` (the wandering trader's 6, "maximum distance
            // to look for an avoid target"), if the goal has one of its own.
            let range = if entry.max_dist == DEFAULT_ENTRY_MAX_DIST
                && b.max_dist != DEFAULT_GOAL_MAX_DIST
            {
                b.max_dist
            } else {
                entry.max_dist
            };
            let max_flee = if entry.max_flee == DEFAULT_MAX_FLEE {
                b.max_flee
            } else {
                entry.max_flee
            };
            Ok(AvoidEntry {
                filter: match &entry.filters {
                    Some(json) => filter(json)?,
                    None => Filter::always(),
                },
                max_dist: range,
                max_flee,
                sprint_distance: b.sprint_distance,
                walk_speed_multiplier: entry.walk_speed_multiplier,
                sprint_speed_multiplier: entry.sprint_speed_multiplier,
                check_if_outnumbered: entry.check_if_outnumbered,
            })
        })
        .collect::<Result<Vec<_>, RangedError>>()?;
    Ok(AvoidMobTypeGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        entries: entries.into(),
        avoid_target_xz: b.avoid_target_xz,
        avoid_target_y: b.avoid_target_y,
        ignore_visibility: b.ignore_visibility,
        boldness: b.probability_per_strength,
        remove_target: b.remove_target,
        sound: FleeSound::compile(b.avoid_mob_sound, &b.sound_interval)?,
        on_escape: self_events(std::slice::from_ref(&b.on_escape_event))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The goal's own `max_dist` counts for an entry without one (the wandering
    /// trader's 6), and the entry's where it has one.
    #[test]
    fn a_goals_range_counts_for_entries_without_their_own() {
        let compile = |max_dist: f32| {
            let goal = serde_json::json!({
                "max_dist": max_dist,
                "entity_types": [{"filters": {"test": "is_family", "subject": "other", "value": "cat"}}],
            });
            let body = unastar_data::actor_components::decode(&goal).expect("the goal decodes");
            compile_avoid_mob_type(body)
        };
        let range = |max_dist: f32| compile(max_dist).unwrap().entries[0].max_dist;
        assert_eq!([range(6.0), range(16.0), range(3.0)], [6.0, 16.0, 16.0]);
    }
}
