//! `minecraft:behavior.avoid_block`: walk away from listed blocks (run by
//! `mob::ai::avoid_block`), and the sound a fleeing mob repeats
//! ([`FleeSound`], shared with `behavior.avoid_mob_type`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, ActorDefinitionTrigger, EventTrigger, FloatRange, ItemDescriptor, LevelSoundEvent,
};

use super::common::{SelfEvent, SelfEventError, UnknownBlock, block_entry, insert, self_event};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;

/// The furthest it looks for blocks, every cell of a box (ours; vanilla's is 8).
const MAX_SEARCH: i32 = 16;

/// Why a `minecraft:behavior.avoid_block` body cannot be compiled.
#[derive(Debug, Error)]
pub enum AvoidBlockError {
    #[error("target_selection_method {0:?} is not implemented")]
    Selection(String),
    #[error("target block {0:?} is not a block name")]
    Descriptor(ItemDescriptor),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
    #[error(transparent)]
    Sound(#[from] UnnamedSound),
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for AvoidBlockError {}

/// A flee sound no vanilla mob authors.
#[derive(Debug, Error)]
#[error("flee sound {0:?} is not implemented")]
pub struct UnnamedSound(pub LevelSoundEvent);

/// The sound a mob makes while it flees, again after every interval.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FleeSound {
    pub name: Option<Arc<str>>,
    /// Seconds between two sounds.
    pub interval: (f32, f32),
}

impl FleeSound {
    pub fn compile(sound: LevelSoundEvent, interval: &FloatRange) -> Result<Self, UnnamedSound> {
        let name = match sound {
            LevelSoundEvent::Undefined => None,
            LevelSoundEvent::Retreat => Some(Arc::from("retreat")),
            other => return Err(UnnamedSound(other)),
        };
        Ok(Self {
            name,
            interval: (interval.min.max(0.0), interval.max.max(interval.min)),
        })
    }
}

/// `minecraft:behavior.avoid_block`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AvoidBlockGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// The mob looks for a block every this many ticks.
    pub tick_interval: u64,
    pub search_range: i32,
    pub search_height: i32,
    pub walk_speed: f32,
    pub sprint_speed: f32,
    /// The states of every avoided block, lowest and highest id.
    pub blocks: Arc<[(u32, u32)]>,
    pub sound: FleeSound,
    pub on_escape: Arc<[SelfEvent]>,
}

impl AvoidBlockGoal {
    pub fn avoids(&self, state: u32) -> bool {
        self.blocks
            .iter()
            .any(|&(min, max)| (min..=max).contains(&state))
    }
}

/// Every trigger of a list as an event on the mob itself.
pub(super) fn self_events(
    triggers: &[ActorDefinitionTrigger],
) -> Result<Arc<[SelfEvent]>, SelfEventError> {
    triggers
        .iter()
        .filter(|trigger| !trigger.event.is_empty())
        .map(|trigger| self_event(&EventTrigger::Trigger(trigger.clone())))
        .collect()
}

/// Register the `minecraft:behavior.avoid_block` kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile)
}

fn compile(b: body::BehaviorAvoidBlock) -> Result<AvoidBlockGoal, AvoidBlockError> {
    if b.target_selection_method != "nearest" {
        return Err(AvoidBlockError::Selection(b.target_selection_method));
    }
    let blocks = b
        .target_blocks
        .iter()
        .map(|descriptor| {
            let ItemDescriptor::String(name) = descriptor else {
                return Err(AvoidBlockError::Descriptor(descriptor.clone()));
            };
            let entry = block_entry(name)?;
            Ok((entry.min_state_id, entry.max_state_id))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AvoidBlockGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        tick_interval: b.tick_interval.max(1) as u64,
        search_range: b.search_range.clamp(0, MAX_SEARCH),
        search_height: b.search_height.clamp(0, MAX_SEARCH),
        walk_speed: b.walk_speed_modifier,
        sprint_speed: b.sprint_speed_modifier,
        blocks: blocks.into(),
        sound: FleeSound::compile(b.avoid_block_sound, &b.sound_interval)?,
        on_escape: self_events(&b.on_escape)?,
    })
}
