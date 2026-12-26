//! Hostile-mob components: `minecraft:attack`, the melee and targeting
//! goals and `minecraft:burns_in_daylight` (run by `mob::ai::{melee,
//! targeting}` and `mob::combat::{melee, fire}`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, AttackDamage, EntityTypes, EquipmentSlot, EventTrigger, MobDescriptor,
};
use unastar_rules::filter::Filter;

use super::common::{
    FilterError, SelfEvent, SelfEventError, filter, insert, insert_infallible, self_event,
};
use crate::entity::components::EffectType;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::gear::GearSlot;

/// Why a hostile component body cannot be compiled.
#[derive(Debug, Error)]
pub enum HostileError {
    #[error("attack effect {0:?} is not a known mob effect")]
    UnknownEffect(String),
    #[error("attack_types {0:?}: actor-category attack filters are not implemented")]
    AttackTypes(String),
    #[error(
        "melee_attack reach_multiplier {0}: only 0 (chase without hitting, the creeper's) is implemented, the goal's reach is not measured"
    )]
    MeleeReachMultiplier(f32),
    #[error("delayed_attack require_complete_path is not implemented")]
    CompletePath,
    #[error("burns_in_daylight protection slot {0:?} is not a head, chest, legs or feet slot")]
    ProtectionSlot(EquipmentSlot),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for HostileError {}

/// A mob effect a melee hit applies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackEffect {
    pub effect: EffectType,
    pub duration_ticks: u32,
}

/// `minecraft:attack`: the base melee damage (drawn uniformly from
/// `damage` on every attack, as BDS refreshes the attack-damage attribute)
/// and the effect a hit applies.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AttackConfig {
    pub damage_min: f32,
    pub damage_max: f32,
    pub effect: Option<AttackEffect>,
    /// From `minecraft:attack_damage`, which bounds the attribute of that name not at all
    /// where `minecraft:attack` holds it to the damage.
    pub unbound: bool,
}

/// How close a melee goal's target must be to be hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MeleeReach {
    /// `behavior.melee_box_attack`: the target's box touches the mob's box
    /// grown by `horizontal` blocks sideways.
    Box { horizontal: f64 },
    /// `behavior.stomp_attack`: the target's feet within `sqrt(reach_sq)`
    /// of the mob's, where `reach_sq` is `(width × reach_multiplier)²` plus
    /// the target's width; within `no_damage_range_multiplier` times that
    /// squared distance the mob rears up (`STANDING`) for the last ten
    /// ticks of its cooldown, and a cooldown that runs out there restarts
    /// without a hit (BDS 1.26.51 polar bear: `sweep.py polar-bear`).
    Stomp {
        reach_multiplier: f64,
        no_damage_range_multiplier: f64,
    },
    /// `behavior.delayed_attack`, the ravager's: the reach of a stomp, but the
    /// hit lands `hit_ticks` after the swing began, if the target is still in
    /// reach. The goal's cooldown is the length of the swing. Provisional: the
    /// reach; the published text gives it only as a multiple of the mob's size.
    Delayed {
        reach_multiplier: f64,
        hit_ticks: i32,
        /// Played as the swing begins.
        sound: Option<&'static str>,
    },
    /// `behavior.melee_attack` with `reach_multiplier` 0, the creeper's
    /// ("this prevents creepers from occasionally performing melee
    /// attacks", its definition says): the mob chases its target and never
    /// hits it. Other multipliers are refused: the goal's reach is not
    /// measured.
    Never,
}

/// A melee goal (`minecraft:behavior.melee_box_attack` or
/// `minecraft:behavior.stomp_attack`), its seconds converted to ticks and
/// its boundaries squared as the native goal stores them.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MeleeAttackGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub reach: MeleeReach,
    pub attack_once: bool,
    pub can_spread_on_fire: bool,
    pub cooldown_ticks: i32,
    pub min_path_ticks: i32,
    pub max_path_ticks: i32,
    pub path_fail_ticks: i32,
    pub inner_boundary_ticks: i32,
    pub outer_boundary_ticks: i32,
    pub inner_boundary_sq: f64,
    pub outer_boundary_sq: f64,
    /// Full view cone, degrees: the target must be closer to the look
    /// direction than this to be hit (`None`: no cone, as the stomp goal).
    pub melee_fov: Option<f32>,
    pub y_max_head_rotation: f32,
    pub on_attack: Option<SelfEvent>,
    pub on_kill: Option<SelfEvent>,
    /// 1-in-N chance per tick to give up the attack; 0 never does.
    pub random_stop_interval: i32,
    pub speed_multiplier: f32,
    /// Keep re-pathing without line of sight to the target.
    pub track_target: bool,
}

/// `minecraft:behavior.swell`: the creeper's goal while its fuse burns. It
/// runs while the mob is lit (the `IGNITED` flag `minecraft:explode` sets),
/// stops the mob and plays `fuse` (BDS 1.26.51: a lit creeper stands still
/// and hisses two ticks after it lights, with or without a target).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SwellGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Authored, but not told apart from the creeper's
    /// `target_nearby_sensor` ranges, which are the same numbers in vanilla
    /// and decide when the fuse lights and goes out.
    pub start_distance: f32,
    pub stop_distance: f32,
}

/// One `entity_types` entry of a target goal.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetEntry {
    pub filter: Filter,
    pub max_dist: f32,
    /// Negative: no vertical limit.
    pub max_height: f32,
    /// Overrides the goal's `must_see` (and forget time) for this entry.
    pub must_see: Option<bool>,
    pub must_see_forget_ticks: i32,
    pub cooldown_ticks: i32,
    pub reevaluate_description: bool,
}

/// What every target goal shares (the native target-goal base).
#[derive(Debug, Clone, PartialEq)]
pub struct TargetGoalBase {
    pub priority: i32,
    pub entries: Arc<[TargetEntry]>,
    pub attack_owner: bool,
    pub must_reach: bool,
    pub must_see: bool,
    pub must_see_forget_ticks: i32,
    pub persist_ticks: i32,
}

/// `minecraft:behavior.nearest_attackable_target`, or one priority of a
/// `minecraft:behavior.nearest_prioritized_attackable_target`
/// (`super::prioritized`).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct NearestAttackableTargetGoal {
    pub base: TargetGoalBase,
    /// `within_radius`: the distance beyond which any target goal drops its
    /// target, instead of the mob's follow range.
    pub within_radius: Option<f32>,
    /// 1-in-N chance per tick to scan when positive; else scans run every
    /// `scan_interval` ticks.
    pub attack_interval_ticks: i32,
    pub scan_interval: i32,
    pub reselect_targets: bool,
    pub set_persistent: bool,
    pub target_acquisition_probability: f32,
    pub target_invisible_multiplier: f32,
    /// Negative: the largest `max_dist` of the entries.
    pub target_search_height: f32,
    pub target_sneak_visibility_multiplier: f32,
}

/// `minecraft:behavior.hurt_by_target`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HurtByTargetGoal {
    pub base: TargetGoalBase,
}

/// `minecraft:burns_in_daylight`: an item in `protection_slot` keeps the
/// mob from catching fire in daylight.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BurnsInDaylightConfig {
    /// `None` for `slot.armor.body`, a mount's armour
    /// (`mob::mounts::storage::body_armour`).
    pub protection_slot: Option<GearSlot>,
}

/// Register the hostile component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::BehaviorSwell| SwellGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        start_distance: b.start_distance,
        stop_distance: b.stop_distance,
    })?;
    insert(builder, compile_attack)?;
    // The cat's and the ocelot's legacy form of `minecraft:attack`.
    insert_infallible(builder, |b: body::FixedAttackDamage| AttackConfig {
        damage_min: b.value,
        damage_max: b.value,
        effect: None,
        unbound: true,
    })?;
    insert(builder, compile_melee_box_attack)?;
    insert(builder, compile_stomp_attack)?;
    insert(builder, compile_delayed_attack)?;
    insert(builder, compile_melee_attack)?;
    insert(builder, compile_nearest_attackable_target)?;
    insert(builder, |b: body::BehaviorHurtByTarget| {
        Ok::<_, HostileError>(HurtByTargetGoal {
            base: TargetGoalBase {
                priority: b.priority,
                entries: retaliation_entries(&b.entity_types)?,
                attack_owner: b.hurt_owner,
                must_reach: false,
                must_see: false,
                must_see_forget_ticks: seconds_to_ticks(MUST_SEE_FORGET_SECONDS),
                persist_ticks: 0,
            },
        })
    })?;
    insert(builder, |b: body::BurnsInDaylight| {
        let protection_slot = GearSlot::from_body(b.protection_slot);
        if protection_slot.is_some_and(GearSlot::is_hand) {
            return Err(HostileError::ProtectionSlot(b.protection_slot));
        }
        Ok(BurnsInDaylightConfig { protection_slot })
    })
}

/// The published `must_see_forget_duration` default of a target goal
/// (`behavior.hurt_by_target` has no such field).
pub(super) const MUST_SEE_FORGET_SECONDS: f32 = 3.0;

pub(super) fn seconds_to_ticks(seconds: f32) -> i32 {
    (seconds * TICKS_PER_SECOND) as i32
}

fn compile_attack(b: body::Attack) -> Result<AttackConfig, HostileError> {
    let (damage_min, damage_max) = match b.damage {
        AttackDamage::Value(value) => (value, value),
        AttackDamage::Pair([min, max]) => (min, max),
        AttackDamage::Range(range) => (range.range_min, range.range_max),
    };
    let effect = b
        .effect_name
        .filter(|name| !name.is_empty())
        .map(|name| {
            Ok::<_, HostileError>(AttackEffect {
                effect: EffectType::from_name(&name).ok_or(HostileError::UnknownEffect(name))?,
                duration_ticks: (b.effect_duration.max(0.0) * TICKS_PER_SECOND) as u32,
            })
        })
        .transpose()?;
    Ok(AttackConfig {
        damage_min,
        damage_max,
        effect,
        unbound: false,
    })
}

/// Authored goal control flags, or the goal's native `default` when none
/// are authored.
pub(super) fn controls(flags: &[body::GoalsControlFlags], default: GoalControls) -> GoalControls {
    use body::GoalsControlFlags as Flag;
    if flags.is_empty() {
        return default;
    }
    flags
        .iter()
        .map(|flag| match flag {
            Flag::Move => GoalControls::MOVE,
            Flag::Look => GoalControls::LOOK,
            Flag::Jump => GoalControls::JUMP,
        })
        .fold(GoalControls::NONE, GoalControls::union)
}

/// An `on_attack`/`on_kill` trigger; the published default is an empty
/// event (none).
fn optional_event(
    trigger: body::ActorDefinitionTrigger,
) -> Result<Option<SelfEvent>, HostileError> {
    if trigger.event.is_empty() {
        return Ok(None);
    }
    Ok(Some(self_event(&EventTrigger::Trigger(trigger))?))
}

fn compile_melee_box_attack(
    b: body::BehaviorMeleeBoxAttack,
) -> Result<MeleeAttackGoal, HostileError> {
    if !b.attack_types.is_empty() {
        return Err(HostileError::AttackTypes(b.attack_types));
    }
    Ok(MeleeAttackGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        reach: MeleeReach::Box {
            horizontal: f64::from(b.horizontal_reach),
        },
        attack_once: b.attack_once,
        can_spread_on_fire: b.can_spread_on_fire,
        cooldown_ticks: seconds_to_ticks(b.cooldown_time),
        min_path_ticks: seconds_to_ticks(b.min_path_time),
        max_path_ticks: seconds_to_ticks(b.max_path_time),
        path_fail_ticks: seconds_to_ticks(b.path_fail_time_increase),
        inner_boundary_ticks: seconds_to_ticks(b.inner_boundary_time_increase),
        outer_boundary_ticks: seconds_to_ticks(b.outer_boundary_time_increase),
        inner_boundary_sq: f64::from(b.path_inner_boundary * b.path_inner_boundary),
        outer_boundary_sq: f64::from(b.path_outer_boundary * b.path_outer_boundary),
        melee_fov: Some(b.melee_fov),
        y_max_head_rotation: b.y_max_head_rotation,
        on_attack: optional_event(b.on_attack)?,
        on_kill: optional_event(b.on_kill)?,
        random_stop_interval: b.random_stop_interval,
        speed_multiplier: b.speed_multiplier,
        track_target: b.track_target,
    })
}

/// `behavior.melee_attack`: the melee goal that only chases
/// ([`MeleeReach::Never`]). Its path timers and speed are the box goal's;
/// BDS 1.26.51's creeper walked in from 6 blocks as the replay in
/// `mob/tests/creeper.rs` checks.
fn compile_melee_attack(b: body::BehaviorMeleeAttack) -> Result<MeleeAttackGoal, HostileError> {
    if !b.attack_types.is_empty() {
        return Err(HostileError::AttackTypes(b.attack_types));
    }
    if b.reach_multiplier != 0.0 {
        return Err(HostileError::MeleeReachMultiplier(b.reach_multiplier));
    }
    Ok(MeleeAttackGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        reach: MeleeReach::Never,
        attack_once: b.attack_once,
        can_spread_on_fire: b.can_spread_on_fire,
        cooldown_ticks: seconds_to_ticks(b.cooldown_time),
        min_path_ticks: seconds_to_ticks(b.min_path_time),
        max_path_ticks: seconds_to_ticks(b.max_path_time),
        path_fail_ticks: seconds_to_ticks(b.path_fail_time_increase),
        inner_boundary_ticks: seconds_to_ticks(b.inner_boundary_time_increase),
        outer_boundary_ticks: seconds_to_ticks(b.outer_boundary_time_increase),
        inner_boundary_sq: f64::from(b.path_inner_boundary * b.path_inner_boundary),
        outer_boundary_sq: f64::from(b.path_outer_boundary * b.path_outer_boundary),
        melee_fov: Some(b.melee_fov),
        y_max_head_rotation: b.y_max_head_rotation,
        on_attack: optional_event(b.on_attack)?,
        on_kill: optional_event(b.on_kill)?,
        random_stop_interval: b.random_stop_interval,
        speed_multiplier: b.speed_multiplier,
        track_target: b.track_target,
    })
}

/// `behavior.stomp_attack`: the melee goal with the stomp reach. Its
/// `stomp_range_multiplier` (an area hit around the target) is accepted
/// without behaviour: BDS 1.26.51's polar bear hurt only its target.
fn compile_stomp_attack(b: body::BehaviorStompAttack) -> Result<MeleeAttackGoal, HostileError> {
    if !b.attack_types.is_empty() {
        return Err(HostileError::AttackTypes(b.attack_types));
    }
    Ok(MeleeAttackGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        reach: MeleeReach::Stomp {
            reach_multiplier: f64::from(b.reach_multiplier),
            no_damage_range_multiplier: f64::from(b.no_damage_range_multiplier),
        },
        attack_once: b.attack_once,
        can_spread_on_fire: b.can_spread_on_fire,
        cooldown_ticks: seconds_to_ticks(b.cooldown_time),
        min_path_ticks: seconds_to_ticks(b.min_path_time),
        max_path_ticks: seconds_to_ticks(b.max_path_time),
        path_fail_ticks: seconds_to_ticks(b.path_fail_time_increase),
        inner_boundary_ticks: seconds_to_ticks(b.inner_boundary_time_increase),
        outer_boundary_ticks: seconds_to_ticks(b.outer_boundary_time_increase),
        inner_boundary_sq: f64::from(b.path_inner_boundary * b.path_inner_boundary),
        outer_boundary_sq: f64::from(b.path_outer_boundary * b.path_outer_boundary),
        melee_fov: None,
        y_max_head_rotation: b.y_max_head_rotation,
        on_attack: optional_event(b.on_attack)?,
        on_kill: optional_event(b.on_kill)?,
        random_stop_interval: b.random_stop_interval,
        speed_multiplier: b.speed_multiplier,
        track_target: b.track_target,
    })
}

fn compile_delayed_attack(b: body::BehaviorDelayedAttack) -> Result<MeleeAttackGoal, HostileError> {
    if !b.attack_types.is_empty() {
        return Err(HostileError::AttackTypes(b.attack_types));
    }
    if b.require_complete_path {
        return Err(HostileError::CompletePath);
    }
    let swing = seconds_to_ticks(b.attack_duration).max(1);
    Ok(MeleeAttackGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        reach: MeleeReach::Delayed {
            reach_multiplier: f64::from(b.reach_multiplier),
            // BDS 1.26.51 lands the hit of half of 15 ticks in the 6th
            // (`docs/research/differences-found.md`).
            hit_ticks: ((swing as f32 * b.hit_delay_pct) as i32 - 1).clamp(1, swing),
            sound: b.sound_event.sound_name(),
        },
        attack_once: b.attack_once,
        can_spread_on_fire: b.can_spread_on_fire,
        cooldown_ticks: swing,
        min_path_ticks: seconds_to_ticks(b.min_path_time),
        max_path_ticks: seconds_to_ticks(b.max_path_time),
        path_fail_ticks: seconds_to_ticks(b.path_fail_time_increase),
        inner_boundary_ticks: seconds_to_ticks(b.inner_boundary_time_increase),
        outer_boundary_ticks: seconds_to_ticks(b.outer_boundary_time_increase),
        inner_boundary_sq: f64::from(b.path_inner_boundary * b.path_inner_boundary),
        outer_boundary_sq: f64::from(b.path_outer_boundary * b.path_outer_boundary),
        melee_fov: Some(b.melee_fov),
        y_max_head_rotation: b.y_max_head_rotation,
        on_attack: optional_event(b.on_attack)?,
        on_kill: optional_event(b.on_kill)?,
        random_stop_interval: b.random_stop_interval,
        speed_multiplier: b.speed_multiplier,
        track_target: b.track_target,
    })
}

/// `behavior.hurt_by_target` entries. The published default is an empty
/// list, which vanilla relies on to retaliate against any attacker (the
/// wither skeleton and the zombie pigman author no `entity_types`): an empty
/// list is one entry with no filter and no distance limit, leaving only the
/// goal's own `must_see` (measured: BDS zombie pigmen 12, 24 and 40 blocks
/// from the player that hit them all took it as their target).
pub(super) fn retaliation_entries(types: &EntityTypes) -> Result<Arc<[TargetEntry]>, HostileError> {
    match types {
        EntityTypes::List(list) if list.is_empty() => {
            let any: MobDescriptor = serde_json::from_value(serde_json::json!({}))
                .expect("every descriptor field has a published default");
            let mut entries = entries(&EntityTypes::MobDescriptor(any))?.to_vec();
            for entry in &mut entries {
                entry.max_dist = f32::INFINITY;
                entry.must_see = None;
            }
            Ok(entries.into())
        }
        _ => entries(types),
    }
}

/// The target rules of the owner-hurt goals: like retaliation, an empty
/// `entity_types` (every vanilla pet) accepts any actor at any distance.
pub(super) fn owner_target_base(
    priority: i32,
    types: &EntityTypes,
) -> Result<TargetGoalBase, HostileError> {
    Ok(TargetGoalBase {
        priority,
        entries: retaliation_entries(types)?,
        attack_owner: false,
        must_reach: false,
        must_see: false,
        must_see_forget_ticks: seconds_to_ticks(MUST_SEE_FORGET_SECONDS),
        persist_ticks: 0,
    })
}

pub(super) fn entries(types: &EntityTypes) -> Result<Arc<[TargetEntry]>, HostileError> {
    let list: &[MobDescriptor] = match types {
        EntityTypes::List(list) => list,
        EntityTypes::MobDescriptor(one) => std::slice::from_ref(one),
    };
    list.iter()
        .map(|entry| {
            Ok(TargetEntry {
                filter: match &entry.filters {
                    Some(json) => filter(json)?,
                    None => Filter::always(),
                },
                max_dist: entry.max_dist,
                max_height: entry.max_height,
                must_see: entry.must_see,
                must_see_forget_ticks: entry.must_see_forget_duration * TICKS_PER_SECOND as i32,
                cooldown_ticks: entry.cooldown * TICKS_PER_SECOND as i32,
                reevaluate_description: entry.reevaluate_description,
            })
        })
        .collect::<Result<Vec<_>, HostileError>>()
        .map(Into::into)
}

pub(super) fn compile_nearest_attackable_target(
    b: body::BehaviorNearestAttackableTarget,
) -> Result<NearestAttackableTargetGoal, HostileError> {
    Ok(NearestAttackableTargetGoal {
        base: TargetGoalBase {
            priority: b.priority,
            entries: entries(&b.entity_types)?,
            attack_owner: b.attack_owner,
            must_reach: b.must_reach,
            must_see: b.must_see,
            must_see_forget_ticks: seconds_to_ticks(b.must_see_forget_duration),
            persist_ticks: seconds_to_ticks(b.persist_time),
        },
        within_radius: (b.within_radius > 0.0).then_some(b.within_radius),
        attack_interval_ticks: seconds_to_ticks(b.attack_interval.max),
        scan_interval: b.scan_interval.max(1),
        reselect_targets: b.reselect_targets,
        set_persistent: b.set_persistent,
        target_acquisition_probability: b.target_acquisition_probability,
        target_invisible_multiplier: b.target_invisible_multiplier,
        target_search_height: b.target_search_height,
        target_sneak_visibility_multiplier: b.target_sneak_visibility_multiplier,
    })
}
