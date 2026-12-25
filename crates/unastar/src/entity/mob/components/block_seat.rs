//! `minecraft:behavior.ocelot_sit_on_block`: a tamed cat looks for a chest, a
//! bed or a burning furnace to sit on (run by `mob::ai::block_seat`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body;

use super::common::{UnknownBlock, block_entry, insert};
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::registry::block::StateValue;

/// The blocks a cat sits on. The component names none; these are the Java
/// Edition cat's (provisional).
const CHEST: &str = "minecraft:chest";
const BURNING_FURNACE: &str = "minecraft:lit_furnace";
const BED: &str = "minecraft:bed";
/// Of a bed it takes the half without the pillow.
const HEAD_PIECE: &str = "head_piece_bit";

/// `minecraft:behavior.ocelot_sit_on_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SitOnBlockGoal {
    pub priority: i32,
    pub speed_multiplier: f32,
    /// First and last runtime id of the block states it sits on.
    seats: Arc<[(u32, u32)]>,
}

impl SitOnBlockGoal {
    /// Whether the mob sits on the block state `state`.
    pub fn seats(&self, state: u32) -> bool {
        let mut seats = self.seats.iter();
        seats.any(|&(first, last)| (first..=last).contains(&state))
    }
}

fn compile(b: body::BehaviorOcelotSitOnBlock) -> Result<SitOnBlockGoal, UnknownBlock> {
    let mut seats = Vec::new();
    for name in [CHEST, BURNING_FURNACE] {
        let entry = block_entry(name)?;
        seats.push((entry.min_state_id, entry.max_state_id));
    }
    let bed = block_entry(BED)?;
    let foot = |state: &u32| {
        matches!(
            bed.state_value(*state, HEAD_PIECE),
            Some(StateValue::Byte(0) | StateValue::Int(0))
        )
    };
    seats.extend(
        (bed.min_state_id..=bed.max_state_id)
            .filter(foot)
            .map(|state| (state, state)),
    );
    Ok(SitOnBlockGoal {
        priority: b.priority,
        speed_multiplier: b.speed_multiplier,
        seats: seats.into(),
    })
}

/// Register the goal's kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)
}
