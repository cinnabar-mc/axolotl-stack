//! Scheduled block ticks: a block asks to be looked at again in so many ticks
//! ([`schedule`]), and at that tick whatever stands there is asked what it does
//! with it ([`block_update::check_due`](super::block_update::check_due), and
//! buttons, which pop back up).
//!
//! A block may wait more than once; each wait counts, and has its place among the hundred
//! a chunk does in a tick with everything else that waits there ([`chunk_work::events`]).
//! What comes due in a chunk that does not tick, or is not loaded, comes when the chunk is
//! back. Waits are saved with their chunk (`super::waits`); a block
//! of a world saved without them waits anew if its state shows that it does
//! ([`wait_of`]), or goes on by something else (a random tick, a change beside it).
//!
//! Liquids, falling blocks and fire wait there too and have work of their own; redstone
//! runs apart.

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::block_update::frosted_ice::LOADED_LOOK;
use super::block_update::stepped;
use super::block_use::{button_wait, pop_up_button};
use super::chunk_work;
use super::chunk_work::events::{BlockEvents, Event, Kind};
use super::redstone::daylight;
use super::types::BlockRegistryResource;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId};

/// Look at the block that stands at `pos` now again in `ticks` ticks, at least one. When
/// another is there by then, nothing happens.
pub(crate) fn schedule(world: &mut World, pos: IVec3, ticks: u64) {
    let block = world
        .block_at(pos)
        .and_then(|state| {
            let registry = world.get_resource::<BlockRegistryResource>()?;
            registry.0.block_id(state)
        })
        .map(|block| block.0);
    let Some(block) = block else {
        return;
    };
    let due = chunk_work::time_at(world, pos) + ticks.max(1);
    let kind = Kind::Look;
    world
        .get_resource_or_init::<BlockEvents>()
        .add(Event { pos, kind, block }, due);
}

/// Whether the block at `pos` waits for a tick.
pub(crate) fn is_scheduled(world: &World, pos: IVec3) -> bool {
    world
        .get_resource::<BlockEvents>()
        .is_some_and(|events| events.is_waiting(pos))
}

/// The ticks the block `state` of `entry` waits for at first, as far as its state
/// shows it: a pressed button, a tilting leaf, frosted ice, a daylight detector, a
/// vault and a trial spawner.
pub(super) fn wait_of(entry: &BlockEntry, state: u32) -> Option<u64> {
    button_wait(entry, state)
        .or_else(|| stepped::tilt_wait(entry, state))
        .or_else(|| (entry.block_id() == BlockId::FROSTED_ICE).then_some(LOADED_LOOK))
        .or_else(|| {
            matches!(entry.block_id(), BlockId::VAULT | BlockId::TRIAL_SPAWNER).then_some(1)
        })
        .or_else(|| daylight::is_detector(entry).then_some(1))
}

/// The blocks of a chunk that loaded whose state shows that they wait do so anew, unless
/// a wait of theirs was saved.
pub(super) fn wait_anew(world: &mut World, anew: Vec<(IVec3, u64)>) {
    for (pos, ticks) in anew {
        if !is_scheduled(world, pos) {
            schedule(world, pos, ticks);
        }
    }
}

/// The blocks whose turn it is do what they waited for.
pub(super) fn look(world: &mut World, due: &[Event]) {
    for &Event { pos, block, .. } in due {
        let Some(state) = world.block_at(pos) else {
            continue;
        };
        let Some(entry) = world
            .get_resource::<BlockRegistryResource>()
            .and_then(|registry| registry.0.get_by_runtime_id(state).cloned())
        else {
            continue;
        };
        if entry.block_id().0 == block && !super::block_update::check_due(world, pos, &entry, state)
        {
            pop_up_button(world, pos, &entry, state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    use crate::world::ecs::ChunkData;
    use crate::world::ecs::ChunkManager;

    const BUTTON: IVec3 = IVec3::new(1, 64, 1);

    fn button(pressed: u8) -> u32 {
        let button = BlockRegistry::vanilla()
            .get_by_name("minecraft:stone_button")
            .unwrap();
        let pressed = StateValue::Byte(pressed);
        button
            .with_state_value(button.default_state_id, "button_pressed_bit", pressed)
            .unwrap()
    }

    /// Two looks at one block are two waits; what the state of a block shows is added only
    /// where none is.
    #[test]
    fn every_look_waits_and_a_state_adds_none() {
        let mut h = Harness::new();
        let world = h.world();
        let other = BUTTON + IVec3::X;
        for pos in [BUTTON, other] {
            super::super::blocks::write_block(
                world,
                pos + IVec3::Y,
                *crate::world::chunk::blocks::STONE,
                false,
            );
            super::super::blocks::write_block(world, pos, button(1), false);
        }
        schedule(world, BUTTON, 7);
        schedule(world, BUTTON, 30);
        wait_anew(world, vec![(BUTTON, 12), (other, 12)]);
        let now = chunk_work::time_at(world, BUTTON) as i64;
        let mut waiting: Vec<_> = (world.resource::<BlockEvents>().listed((0, 0)).iter())
            .filter(|(event, _)| [BUTTON, other].contains(&event.pos))
            .map(|(event, due)| (event.pos.x, due - now))
            .collect();
        waiting.sort_unstable();
        assert_eq!(waiting, [(BUTTON.x, 7), (BUTTON.x, 30), (other.x, 12)]);
    }

    /// A pressed button whose chunk is away when its time comes pops up once it
    /// is back, and waits no more.
    #[test]
    fn a_wait_outlasts_the_unloading_of_its_chunk() {
        let mut h = Harness::new();
        let world = h.world();
        // It hangs from a block, or popping up it would drop.
        let stone = *crate::world::chunk::blocks::STONE;
        super::super::blocks::write_block(world, BUTTON + IVec3::Y, stone, false);
        super::super::blocks::write_block(world, BUTTON, button(1), false);
        schedule(world, BUTTON, 3);
        let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
        let chunk = chunk.expect("the harness has it loaded");
        let away = world.entity_mut(chunk).take::<ChunkData>().unwrap();
        for _ in 0..5 {
            chunk_work::tick_chunks(world);
        }
        world.entity_mut(chunk).insert(away);
        assert_eq!(world.block_at(BUTTON), Some(button(1)));
        assert!(is_scheduled(world, BUTTON));
        chunk_work::tick_chunks(world);
        assert_eq!(world.block_at(BUTTON), Some(button(0)));
        assert!(!is_scheduled(world, BUTTON));
    }
}
