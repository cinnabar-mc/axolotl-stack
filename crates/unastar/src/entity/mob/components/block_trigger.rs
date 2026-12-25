//! Events a goal fires about a block it reached (`behavior.go_home`,
//! `behavior.move_to_block`): on the mob itself, or on the block, which only
//! a beehive or bee nest answers.

use std::sync::Arc;

use bevy_ecs::prelude::World;
use glam::IVec3;
use thiserror::Error;
use unastar_data::actor_components::FilterJson;
use unastar_data::actor_components::body::{ActorDefinitionTrigger, FilterSubject};
use unastar_rules::filter::{BuiltinTest, Fact, Filter, FilterContext, FilterTest, Subject};

use super::common::{FilterError, SelfEvent, parse_filter};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::LayeredBlocks;
use crate::registry::block::{BlockEntry, LiquidKind};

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
    /// Whether the event is due at the block at `pos`.
    pub fn passes(&self, world: &World, pos: IVec3) -> bool {
        self.filter
            .as_ref()
            .is_none_or(|filter| block_passes(world, pos, filter))
    }
}

/// The event a beehive answers.
const BEE_RETURNED: &str = "minecraft:bee_returned_to_hive";

/// Compile a filter about a block (`subject` `block`).
pub fn block_filter(json: &FilterJson) -> Result<Filter, BlockTriggerError> {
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
            let filter = trigger.filters.as_ref().map(block_filter).transpose()?;
            Ok(BlockTrigger { filter, event })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Into::into)
}

struct BlockFacts<'w> {
    block: &'w BlockEntry,
    waterlogged: bool,
}

impl FilterContext for BlockFacts<'_> {
    fn fact(&self, _: Subject, test: &FilterTest) -> Option<Fact> {
        Some(match test.builtin()? {
            BuiltinTest::IsBlock => {
                let want = test.value.as_str()?;
                let named = &*self.block.string_id;
                Fact::Matches(
                    named == want || named.strip_prefix("minecraft:").is_some_and(|n| n == want),
                )
            }
            BuiltinTest::IsWaterlogged => Fact::Bool(self.waterlogged),
            _ => return None,
        })
    }
}

/// Whether the block at `pos` passes `filter`; none does in a chunk that is
/// not loaded.
pub fn block_passes(world: &World, pos: IVec3, filter: &Filter) -> bool {
    let registry = world.registry();
    let Some(block) = world
        .block_at(pos)
        .and_then(|state| registry.get_by_runtime_id(state))
    else {
        return false;
    };
    let waterlogged = world
        .second_layer_at(pos)
        .and_then(|layer| registry.liquid_state(layer))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water);
    filter.evaluate(&BlockFacts { block, waterlogged })
}
