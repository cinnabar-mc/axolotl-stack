//! Pet components: `minecraft:tameable`, `minecraft:trusting`,
//! `minecraft:is_tamed`, `minecraft:sittable`, `minecraft:healable` and the
//! goals of a tamed mob (run by `mob::life::pets`, `mob::interaction::pets`,
//! `mob::ai::{owner, beg}`).
//!
//! Which items tame, heal or make a wolf beg, how likely an item tames and
//! what taming changes (the tamed component groups, 40 health, the red
//! collar) all come from the definitions.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use thiserror::Error;
use unastar_data::actor_components::body::{self, EventTrigger, ItemDescriptor, TameItem};
use unastar_rules::filter::{BuiltinTest, Filter};

use super::common::{
    FilterError, ItemMatcher, ItemNameError, SelfEvent, SelfEventError, filter, filter_with,
    insert, items, self_event,
};
use super::hostile::{HostileError, TargetGoalBase, controls, owner_target_base};
use crate::entity::components::EffectType;
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::{
    PET_LANDS_BEYOND_STOP, PET_TELEPORT_MAX_RING, TICKS_PER_SECOND,
};

/// Why a pet component body cannot be compiled.
#[derive(Debug, Error)]
pub enum TameError {
    #[error("healing item effect {0:?} is no effect")]
    HealEffect(String),
    #[error("behavior.beg item {0} is not a name")]
    BegItem(String),
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Target(#[from] HostileError),
}

impl ComponentError for TameError {}

/// Items that change a mob's attitude with a chance per use.
#[derive(Debug, Clone, PartialEq)]
pub struct Persuasion {
    /// Chance of each item use, 0 to 1.
    pub probability: f32,
    pub items: Arc<[ItemMatcher]>,
    /// The items that leave something in the player's hand, and what.
    pub results: Arc<[(ItemMatcher, ItemMatcher)]>,
    /// Fired on the mob when an item works.
    pub event: Option<SelfEvent>,
}

/// `minecraft:tameable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TameableConfig(pub Persuasion);

/// `minecraft:trusting`: like taming, but nobody owns the mob after it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TrustingConfig(pub Persuasion);

/// `minecraft:sittable`.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct SittableConfig {
    pub sit_event: Option<SelfEvent>,
    pub stand_event: Option<SelfEvent>,
}

/// One `minecraft:healable` item.
#[derive(Debug, Clone, PartialEq)]
pub struct HealItem {
    pub item: ItemMatcher,
    pub amount: f32,
    /// What one leaves in the player's hand.
    pub result: Option<ItemMatcher>,
    /// What else it does to the mob (the parrot's cookie poisons it).
    pub effects: Arc<[ItemEffect]>,
}

/// One effect of a [`HealItem`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemEffect {
    pub effect: EffectType,
    pub level: u8,
    pub ticks: u32,
    /// Chance of each use, 0 to 1.
    pub chance: f32,
}

/// `minecraft:healable`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HealableConfig {
    pub items: Arc<[HealItem]>,
    /// The items also work at full health.
    pub force_use: bool,
    /// Evaluated with the feeding player as `other`.
    pub filter: Option<Arc<Filter>>,
}

/// `minecraft:behavior.stay_while_sitting`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct StayWhileSittingGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:behavior.follow_owner`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FollowOwnerGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// The goal starts at this distance from the owner and stops within
    /// `stop_distance`.
    pub start_distance: f64,
    pub stop_distance: f64,
    pub can_teleport: bool,
    /// Without `can_teleport`, a mob farther than this does not follow.
    pub max_distance: f64,
    /// How far from the owner a teleport lands, in blocks.
    pub teleport_ring: i32,
    /// The mob follows whatever it heard.
    pub ignore_vibration: bool,
}

/// `minecraft:behavior.teleport_to_owner`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TeleportToOwnerGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub cooldown_ticks: u64,
    /// May also test `is_panicking` ([`crate::entity::mob::ai`] answers it).
    pub filter: Option<Arc<Filter>>,
}

/// `minecraft:behavior.owner_hurt_by_target`: attack what hurt the owner.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OwnerHurtByTargetGoal {
    pub base: TargetGoalBase,
}

/// `minecraft:behavior.owner_hurt_target`: attack what the owner hurt.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OwnerHurtTargetGoal {
    pub base: TargetGoalBase,
}

/// `minecraft:behavior.beg`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BegGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub items: Arc<[ItemMatcher]>,
    pub look_distance: f64,
    /// Authored directly in ticks (vanilla 20 to 40).
    pub look_ticks: (i32, i32),
}

/// Register the pet component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    register_flag::<body::IsTamed, { actor_flags::TAMED }>(builder)?;
    insert(builder, compile_tameable)?;
    insert(builder, |b: body::Trusting| {
        Ok::<_, TameError>(TrustingConfig(Persuasion {
            probability: b.probability,
            items: items(b.trust_items.iter().map(String::as_str))?,
            results: Arc::default(),
            event: b.trust_event.as_ref().map(self_event).transpose()?,
        }))
    })?;
    insert(builder, |b: body::Sittable| {
        let event = |trigger: &Option<EventTrigger>| trigger.as_ref().map(self_event).transpose();
        Ok::<_, TameError>(SittableConfig {
            sit_event: event(&b.sit_event)?,
            stand_event: event(&b.stand_event)?,
        })
    })?;
    insert(builder, compile_healable)?;
    insert(builder, |b: body::BehaviorStayWhileSitting| {
        Ok::<_, TameError>(StayWhileSittingGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::JUMP),
        })
    })?;
    insert(builder, |b: body::BehaviorFollowOwner| {
        // An unset distance (vanilla -1) is counted from where the mob stops
        // following.
        let ring = if b.post_teleport_distance >= 0 {
            b.post_teleport_distance
        } else {
            b.stop_distance as i32 + PET_LANDS_BEYOND_STOP
        };
        Ok::<_, TameError>(FollowOwnerGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            speed_multiplier: b.speed_multiplier,
            start_distance: f64::from(b.start_distance),
            stop_distance: f64::from(b.stop_distance),
            can_teleport: b.can_teleport,
            max_distance: f64::from(b.max_distance),
            teleport_ring: ring.clamp(1, PET_TELEPORT_MAX_RING),
            ignore_vibration: b.ignore_vibration,
        })
    })?;
    insert(builder, |b: body::BehaviorTeleportToOwner| {
        Ok::<_, TameError>(TeleportToOwnerGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
            cooldown_ticks: (b.cooldown.max(0.0) * TICKS_PER_SECOND) as u64,
            filter: b
                .filters
                .as_ref()
                .map(|json| filter_with(json, &[BuiltinTest::IsPanicking]))
                .transpose()?
                .map(Arc::new),
        })
    })?;
    insert(builder, |b: body::BehaviorOwnerHurtByTarget| {
        Ok::<_, TameError>(OwnerHurtByTargetGoal {
            base: owner_target_base(b.priority, &b.entity_types)?,
        })
    })?;
    insert(builder, |b: body::BehaviorOwnerHurtTarget| {
        Ok::<_, TameError>(OwnerHurtTargetGoal {
            base: owner_target_base(b.priority, &b.entity_types)?,
        })
    })?;
    insert(builder, compile_beg)
}

fn compile_tameable(b: body::Tameable) -> Result<TameableConfig, TameError> {
    let mut names = Vec::new();
    let mut results = Vec::new();
    for item in &b.tame_items {
        let (name, result) = match item {
            TameItem::Item(name) => (name, None),
            TameItem::Entry(entry) => (&entry.item, entry.result_item.as_deref()),
        };
        names.push(name.as_str());
        if let Some(result) = result {
            results.push((ItemMatcher::parse(name)?, ItemMatcher::parse(result)?));
        }
    }
    Ok(TameableConfig(Persuasion {
        probability: b.probability,
        items: items(names)?,
        results: results.into(),
        event: b.tame_event.as_ref().map(self_event).transpose()?,
    }))
}

/// The duration is taken to be seconds, as in `minecraft:spell_effects`; no
/// source says. The one vanilla item with an effect kills long before it ends.
fn compile_item_effect(b: &body::HealEffect) -> Result<ItemEffect, TameError> {
    let effect =
        EffectType::from_name(&b.name).ok_or_else(|| TameError::HealEffect(b.name.clone()))?;
    Ok(ItemEffect {
        effect,
        level: b.amplifier.clamp(0, 255) as u8,
        ticks: b.duration.max(0).unsigned_abs().saturating_mul(20),
        chance: b.chance,
    })
}

fn compile_healable(b: body::Healable) -> Result<HealableConfig, TameError> {
    let items = b
        .items
        .iter()
        .map(|item| {
            Ok::<_, TameError>(HealItem {
                item: ItemMatcher::parse(&item.item)?,
                amount: item.heal_amount,
                result: item
                    .result_item
                    .as_deref()
                    .map(ItemMatcher::parse)
                    .transpose()?,
                effects: item
                    .effects
                    .iter()
                    .map(compile_item_effect)
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(HealableConfig {
        items: items.into(),
        force_use: b.force_use,
        filter: b.filters.as_ref().map(filter).transpose()?.map(Arc::new),
    })
}

fn compile_beg(b: body::BehaviorBeg) -> Result<BegGoal, TameError> {
    // Vanilla writes `{"name": "minecraft:bone"}`.
    let names = b
        .items
        .iter()
        .map(|item| match item {
            ItemDescriptor::String(name) => Ok(name.as_str()),
            ItemDescriptor::Map(fields) => fields
                .get("name")
                .filter(|_| fields.len() == 1)
                .map(String::as_str)
                .ok_or_else(|| TameError::BegItem(format!("{fields:?}"))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(BegGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::LOOK),
        items: items(names)?,
        look_distance: f64::from(b.look_distance),
        look_ticks: (b.look_time.min, b.look_time.max),
    })
}
