//! `minecraft:behavior.follow_caravan` and `minecraft:strength`: llamas walk
//! in a row behind a leashed one (`mob::ai::caravan`) and carry more the
//! stronger they are.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body;

use super::common::insert;
use super::goals::GoalBase;
use super::hostile::{HostileError, TargetEntry, controls, entries};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// The longest caravan whatever a definition allows; the llamas allow 10. A
/// limit on the walk from a caravan's end to its head.
const MAX_CARAVAN: i32 = 64;

/// `minecraft:behavior.follow_caravan`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FollowCaravanGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// Members a caravan can have, its leashed head included.
    pub most: usize,
    /// Whom the mob walks behind.
    pub entries: Arc<[TargetEntry]>,
}

/// The `(value, max)` of `minecraft:strength`.
type Strength = (i32, i32);

/// Register the caravan goal's and the strength's kinds. The strength is
/// actor data alone (BDS 1.26.51 summons a llama with `STRENGTH` 3 and
/// `STRENGTH_MAX` 5); like a variant it stays when its group goes.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)?;
    builder.register(
        |b: body::Strength| Ok((b.value, b.max)),
        |&(value, max): &Strength, entity| {
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_int(ids::STRENGTH, value);
                metadata.set_int(ids::STRENGTH_MAX, max);
            }
        },
        |_| {},
    )
}

pub(crate) fn compile(b: body::BehaviorFollowCaravan) -> Result<FollowCaravanGoal, HostileError> {
    Ok(FollowCaravanGoal {
        base: GoalBase {
            priority: b.priority,
            speed_multiplier: b.speed_multiplier,
        },
        controls: controls(&b.control_flags, GoalControls::MOVE),
        most: b.entity_count.clamp(0, MAX_CARAVAN) as usize,
        entries: entries(&b.entity_types)?,
    })
}

/// The strength of `mob` as its actor data carries it; 0 for a mob without
/// one.
pub fn strength_of(world: &World, mob: Entity) -> i32 {
    world
        .get::<EntityMetadata>(mob)
        .and_then(|metadata| super::variant::appearance_id(metadata, ids::STRENGTH))
        .unwrap_or(0)
}
