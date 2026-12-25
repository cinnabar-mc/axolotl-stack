//! Components of a mob at home in a liquid (the strider): the goals that take
//! it there and keep it at the surface, run by `mob::ai::liquid`, its speed in
//! lava and the spacing of its step sounds.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body::{self, LiquidMaterialType};

use super::common::insert_infallible;
use super::goals::GoalBase;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::registry::block::LiquidKind;

/// The step sound spacing of a mob without the component, as every native
/// summon but the strider's carries it.
const STEP_SOUND_SPACING: f32 = 1.0;
/// Most blocks one mob looks at in a tick, whatever `search_count` says, and
/// the farthest it looks. Limits on work, not behaviour: the strider looks at
/// 30 blocks a tick within 16.
const MAX_LOOKS: u32 = 1024;
const MAX_SEARCH: i32 = 32;

/// `minecraft:lava_movement`: the push per unit of forward input in lava, as
/// `minecraft:underwater_movement` is in water. A mob without it keeps the
/// value of its native summon's `minecraft:lava_movement` row (0.02).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct LavaMovementConfig {
    pub value: f32,
}

/// `minecraft:behavior.rise_to_liquid_level`: in a liquid the feet go to
/// `depth` below its surface.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RiseToLiquidLevelGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Blocks from the surface down to the feet.
    pub depth: f64,
    /// Blocks a tick from below and from above.
    pub rise: f64,
    pub sink: f64,
}

/// `minecraft:behavior.move_to_liquid`: out of its liquid the mob looks for
/// some and walks there.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveToLiquidGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// `None` for any liquid.
    pub liquid: Option<LiquidKind>,
    /// It has arrived this close to the block, in the liquid.
    pub goal_radius: f64,
    /// Blocks it looks sideways, and up and down.
    pub range: i32,
    pub height: i32,
    /// Blocks it looks at in a tick.
    pub looks: u32,
}

/// Register the liquid component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::LavaMovement| LavaMovementConfig {
        value: b.value,
    })?;
    builder.register(
        |b: body::MovementSoundDistanceOffset| Ok(b.value),
        |spacing: &f32, entity| set_step_sounds(entity, *spacing),
        |entity| set_step_sounds(entity, STEP_SOUND_SPACING),
    )?;
    insert_infallible(builder, |b: body::BehaviorRiseToLiquidLevel| {
        RiseToLiquidLevelGoal {
            priority: b.priority,
            // As `behavior.float`: a mob at the surface goes on walking.
            controls: super::hostile::controls(&b.control_flags, GoalControls::JUMP),
            depth: f64::from(b.liquid_y_offset),
            rise: f64::from(b.rise_delta.max(0.0)),
            sink: f64::from(b.sink_delta.max(0.0)),
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorMoveToLiquid| MoveToLiquidGoal {
        base: GoalBase {
            priority: b.priority,
            speed_multiplier: b.speed_multiplier,
        },
        controls: super::hostile::controls(&b.control_flags, GoalControls::MOVE),
        liquid: match b.material_type {
            LiquidMaterialType::Any => None,
            LiquidMaterialType::Water => Some(LiquidKind::Water),
            LiquidMaterialType::Lava => Some(LiquidKind::Lava),
        },
        goal_radius: f64::from(b.goal_radius),
        range: b.search_range.clamp(0, MAX_SEARCH),
        height: b.search_height.clamp(0, MAX_SEARCH),
        // 0 is the whole box in one tick.
        looks: match u32::try_from(b.search_count) {
            Ok(count @ 1..) => count.min(MAX_LOOKS),
            _ => MAX_LOOKS,
        },
    })
}

fn set_step_sounds(entity: &mut EntityWorldMut<'_>, spacing: f32) {
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_float(ids::MOVEMENT_SOUND_DISTANCE_OFFSET, spacing);
    }
}
