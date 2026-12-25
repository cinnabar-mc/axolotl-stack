//! How a mob meets the blocks around it: `minecraft:block_climber`,
//! `minecraft:can_stand_on_powder_snow`,
//! `minecraft:block_movement_slowdown_immunity`, `minecraft:freezing_immune`
//! and `minecraft:freezing_vulnerable` (`minecraft:can_climb` is an actor
//! flag, `entity::definition::flags`).
//!
//! `mob::derive` gathers the first three into the physics body's
//! [`BlockTraits`](crate::entity::components::BlockTraits);
//! `mob::environment::exposure` reads the freezing ones.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, BlockDescriptor};

use super::common::{UnknownBlock, block_entry, insert, insert_infallible};
use crate::entity::components::SlowingBlocks;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::registry::BlockRegistry;

/// Why a block component cannot be compiled.
#[derive(Debug, Error)]
pub enum BlockTraitError {
    #[error(transparent)]
    UnknownBlock(#[from] UnknownBlock),
    #[error("block_movement_slowdown_immunity: block states and tags are not supported")]
    DescriptorStates,
    #[error("blocks_to_avoid: {0} is neither a block nor query.any_tag of block tags")]
    Avoided(String),
}

impl ComponentError for BlockTraitError {}

/// A set of blocks, as the state ranges of the blocks a component names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NamedBlocks(Arc<[(u32, u32)]>);

impl NamedBlocks {
    /// The blocks `names` means (`minecraft:` is implied).
    pub fn resolve(names: &[String]) -> Result<Self, UnknownBlock> {
        names
            .iter()
            .map(|name| block_entry(name).map(|entry| (entry.min_state_id, entry.max_state_id)))
            .collect::<Result<Vec<_>, _>>()
            .map(|ranges| Self(ranges.into()))
    }

    /// The blocks of `list`: named ones, and those with a tag of
    /// `query.any_tag('...')`, the only tag query vanilla writes in a navigation.
    fn described(list: &[BlockDescriptor]) -> Result<Self, BlockTraitError> {
        let mut names = Vec::new();
        for block in list {
            match block {
                BlockDescriptor::String(name) => names.push(name.clone()),
                BlockDescriptor::BlockDescriptorProxy(proxy) if proxy.states.is_empty() => {
                    if proxy.tags.is_empty() {
                        names.push(proxy.name.clone());
                        continue;
                    }
                    let tags = tags_asked(&proxy.tags)
                        .ok_or_else(|| BlockTraitError::Avoided(proxy.tags.clone()))?;
                    names.extend(
                        BlockRegistry::vanilla()
                            .iter()
                            .filter(|entry| tags.iter().any(|tag| entry.has_tag(tag)))
                            .map(|entry| entry.string_id.clone()),
                    );
                }
                BlockDescriptor::BlockDescriptorProxy(proxy) => {
                    return Err(BlockTraitError::Avoided(proxy.name.clone()));
                }
            }
        }
        Ok(Self::resolve(&names)?)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, state: u32) -> bool {
        self.0
            .iter()
            .any(|&(min, max)| (min..=max).contains(&state))
    }
}

/// The tags of `query.any_tag('a', 'b')`.
fn tags_asked(query: &str) -> Option<Vec<&str>> {
    let tags = query.trim().strip_prefix("query.any_tag(")?;
    tags.strip_suffix(')')?
        .split(',')
        .map(|tag| tag.trim().strip_prefix('\'')?.strip_suffix('\''))
        .collect()
}

/// `blocks_to_avoid` of a mob's navigation (the breeze's trapdoors).
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct ShunnedBlocks(pub NamedBlocks);

impl ShunnedBlocks {
    /// What a navigation avoids, if anything.
    pub(in crate::entity::mob) fn of(
        b: &body::NavigationWalk,
    ) -> Result<Option<Self>, BlockTraitError> {
        b.blocks_to_avoid
            .as_deref()
            .filter(|blocks| !blocks.is_empty())
            .map(|blocks| NamedBlocks::described(blocks).map(Self))
            .transpose()
    }
}

/// `minecraft:block_climber`: a jump inside scaffolding climbs it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockClimber;

/// `minecraft:can_stand_on_powder_snow`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct StandsOnPowderSnow;

/// `minecraft:block_movement_slowdown_immunity`: these blocks do not slow
/// the mob.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlowdownImmunity(pub SlowingBlocks);

/// `minecraft:freezing_immune`: powder snow never freezes the mob.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreezingImmune;

/// `minecraft:freezing_vulnerable`: freezing hurts the mob more.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreezingVulnerable;

/// Register the block component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |_: body::BlockClimber| BlockClimber)?;
    insert_infallible(builder, |_: body::CanStandOnPowderSnow| StandsOnPowderSnow)?;
    insert_infallible(builder, |_: body::FreezingImmune| FreezingImmune)?;
    insert_infallible(builder, |_: body::FreezingVulnerable| FreezingVulnerable)?;
    insert(builder, |b: body::BlockMovementSlowdownImmunity| {
        slowdown_immunity(&b.blocks)
    })
}

fn slowdown_immunity(blocks: &[BlockDescriptor]) -> Result<SlowdownImmunity, BlockTraitError> {
    let mut immune = SlowingBlocks::default();
    for descriptor in blocks {
        let name = match descriptor {
            BlockDescriptor::String(name) => name,
            BlockDescriptor::BlockDescriptorProxy(proxy) => {
                if !proxy.states.is_empty() || !proxy.tags.is_empty() {
                    return Err(BlockTraitError::DescriptorStates);
                }
                &proxy.name
            }
        };
        let entry = block_entry(name)?;
        immune.insert(unastar_data::motion::block(entry.default_state_id).kind);
    }
    Ok(SlowdownImmunity(immune))
}

#[cfg(test)]
mod tests {
    use super::*;
    use unastar_rules::movement::BlockKind;

    #[test]
    fn slowdown_immunity_covers_the_named_blocks_only() {
        let SlowdownImmunity(blocks) =
            slowdown_immunity(&[BlockDescriptor::String("minecraft:web".into())]).unwrap();
        assert!(blocks.contains(BlockKind::Cobweb));
        assert!(!blocks.contains(BlockKind::PowderSnow));
        assert!(matches!(
            slowdown_immunity(&[BlockDescriptor::String("minecraft:no_such_block".into())]),
            Err(BlockTraitError::UnknownBlock(_))
        ));
    }
}
