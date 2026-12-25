//! Events a goal fires about a block it reached (`behavior.go_home`,
//! `behavior.move_to_block`): on the mob itself, or on the block, which only
//! a beehive or bee nest answers.

use std::sync::Arc;

use bevy_ecs::prelude::{Entity, World};
use glam::IVec3;
use thiserror::Error;
use unastar_data::actor_components::FilterJson;
use unastar_data::actor_components::body::{ActorDefinitionTrigger, FilterSubject};
use unastar_rules::filter::{BuiltinTest, Fact, Filter, FilterContext, FilterTest, Subject};

use super::block_filter::BlockFacts;
use super::common::{FilterError, SelfEvent, parse_filter};
use crate::entity::mob::events::MobFacts;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::LayeredBlocks;
use crate::registry::block::LiquidKind;

/// Why a block filter or a block's event cannot be compiled.
#[derive(Debug, Error)]
pub enum BlockTriggerError {
    #[error("filter test {test} on {subject} is not implemented for a block")]
    Test { test: String, subject: &'static str },
    #[error("no block answers the event {0}")]
    Event(String),
    #[error("event {event} targets {target:?}; only self and block are supported")]
    Target {
        event: String,
        target: FilterSubject,
    },
    #[error(transparent)]
    Filter(#[from] FilterError),
}

/// Whose event it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockEvent {
    /// The mob's own.
    Mob(SelfEvent),
    /// `minecraft:bee_returned_to_hive` on the block: the mob goes in.
    EnterHive,
}

/// One event of a goal and what the block must be for it.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockTrigger {
    filter: Option<Filter>,
    pub event: BlockEvent,
}

impl BlockTrigger {
    /// Whether the event is due for `mob` at the block at `pos`.
    pub fn passes(&self, world: &World, mob: Entity, pos: IVec3) -> bool {
        self.filter
            .as_ref()
            .is_none_or(|filter| block_passes(world, mob, pos, filter))
    }
}

/// The event a beehive answers.
const BEE_RETURNED: &str = "minecraft:bee_returned_to_hive";

/// Compile a filter about the block a mob reached (`subject` `block`).
pub fn reached_block_filter(json: &FilterJson) -> Result<Filter, BlockTriggerError> {
    let filter = parse_filter(json)?;
    let mut unknown = None;
    filter.for_each_test(&mut |test| {
        let known = test.subject == Subject::Block
            && matches!(
                test.builtin(),
                Some(BuiltinTest::IsBlock | BuiltinTest::IsWaterlogged)
            );
        if !known && unknown.is_none() {
            unknown = Some(BlockTriggerError::Test {
                test: test.name.clone(),
                subject: test.subject.name(),
            });
        }
    });
    unknown.map_or(Ok(filter), Err)
}

/// Compile a goal's list of triggers.
pub fn block_triggers(
    triggers: &[ActorDefinitionTrigger],
) -> Result<Arc<[BlockTrigger]>, BlockTriggerError> {
    triggers
        .iter()
        .filter(|trigger| !trigger.event.is_empty())
        .map(|trigger| {
            let event = match trigger.target {
                FilterSubject::SelfValue => {
                    BlockEvent::Mob(SelfEvent(Arc::from(trigger.event.as_str())))
                }
                FilterSubject::Block if trigger.event == BEE_RETURNED => BlockEvent::EnterHive,
                FilterSubject::Block => {
                    return Err(BlockTriggerError::Event(trigger.event.clone()));
                }
                target => {
                    return Err(BlockTriggerError::Target {
                        event: trigger.event.clone(),
                        target,
                    });
                }
            };
            let filter = trigger
                .filters
                .as_ref()
                .map(reached_block_filter)
                .transpose()?;
            Ok(BlockTrigger { filter, event })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Into::into)
}

/// The block a mob reached, as its filters ask about it.
struct ReachedBlock<'w> {
    facts: BlockFacts<'w>,
    waterlogged: bool,
}

impl FilterContext for ReachedBlock<'_> {
    fn fact(&self, subject: Subject, test: &FilterTest) -> Option<Fact> {
        match test.builtin()? {
            BuiltinTest::IsWaterlogged => Some(Fact::Bool(self.waterlogged)),
            _ => self.facts.fact(subject, test),
        }
    }
}

/// Whether the block at `pos` passes `filter` of `mob`; none does in a chunk
/// that is not loaded.
pub fn block_passes(world: &World, mob: Entity, pos: IVec3, filter: &Filter) -> bool {
    let Some(block) = world.block_at(pos) else {
        return false;
    };
    let waterlogged = world
        .second_layer_at(pos)
        .and_then(|layer| world.registry().liquid_state(layer))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water);
    let mob = MobFacts {
        world,
        entity: mob,
        other: None,
    };
    filter.evaluate(&ReachedBlock {
        facts: BlockFacts {
            mob,
            block: Some(block),
        },
        waterlogged,
    })
}
