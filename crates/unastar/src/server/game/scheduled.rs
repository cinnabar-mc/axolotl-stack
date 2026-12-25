//! Scheduled block ticks: a block asks to be looked at again in so many ticks
//! ([`schedule`]), and at that tick whatever stands there is asked what it does
//! with it ([`block_update::check_due`](super::block_update::check_due), and
//! buttons, which pop back up).
//!
//! A block may wait more than once; each wait counts. What comes due in a chunk
//! that does not tick, or is not loaded, comes in the chunk's first tick back
//! ([`chunk_work`]). Waits are saved with their chunk (`super::waits`); a block
//! of a world saved without them waits anew if its state shows that it does
//! ([`wait_of`]), or goes on by something else (a random tick, a change beside it).
//! Whoever schedules without end must bound its work itself,
//! as scaffolding does; the queue is as long as the blocks that wait.
//!
//! Liquids and falling blocks keep queues of their own, which take turns with this
//! one ([`chunk_work`]), and so does fire; redstone runs apart.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::block_update::frosted_ice::LOADED_LOOK;
use super::block_update::stepped;
use super::block_use::{button_wait, pop_up_button};
use super::chunk_work::{self, ChunkWaits, Column, Due};
use super::redstone::daylight;
use super::types::BlockRegistryResource;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId};

/// Most scaffolding checked in one tick. Each may leave an item or a falling
/// block, so a large scaffold coming down is spread over the ticks after it.
const MAX_SCAFFOLD_CHECKS: usize = 256;

/// Block ticks waiting for their time (that of their chunk,
/// [`chunk_work::time_at`]).
#[derive(Resource, Debug, Default)]
pub(crate) struct ScheduledBlocks {
    pub(super) waits: ChunkWaits,
    /// How many ticks each position of `waits` waits for.
    waiting: HashMap<IVec3, u32>,
}

impl ScheduledBlocks {
    fn add(&mut self, pos: IVec3, at: u64) {
        self.waits.add(pos, at);
        *self.waiting.entry(pos).or_default() += 1;
    }

    /// Take what is due in `chunk` at `now`, before `until`.
    fn take(&mut self, chunk: Column, now: u64, until: Due) -> Vec<IVec3> {
        let due = self.waits.take(chunk, now, until);
        self.forget(&due);
        due
    }

    fn forget(&mut self, taken: &[IVec3]) {
        for pos in taken {
            if let Some(waits) = self.waiting.get_mut(pos) {
                *waits -= 1;
                if *waits == 0 {
                    self.waiting.remove(pos);
                }
            }
        }
    }

    pub(super) fn unloaded(&mut self, chunk: Column) {
        let forgotten = self.waits.unloaded(chunk);
        self.forget(&forgotten);
    }
}

/// How many scaffolds were checked in the running tick, all chunks together.
#[derive(Resource, Debug, Default)]
struct ScaffoldChecks {
    tick: u64,
    count: usize,
}

/// Look at the block at `pos` again in `ticks` ticks, at least one.
pub(crate) fn schedule(world: &mut World, pos: IVec3, ticks: u64) {
    let now = chunk_work::time_at(world, pos);
    world
        .get_resource_or_insert_with(ScheduledBlocks::default)
        .add(pos, now + ticks.max(1));
}

/// Whether the block at `pos` waits for a tick.
pub(crate) fn is_scheduled(world: &World, pos: IVec3) -> bool {
    world
        .get_resource::<ScheduledBlocks>()
        .is_some_and(|scheduled| scheduled.waiting.contains_key(&pos))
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

/// The blocks that wait for a look, and the ticks until it (`super::waits`).
pub(super) fn left(world: &World) -> Vec<(IVec3, u64)> {
    world
        .get_resource::<ScheduledBlocks>()
        .map_or_else(Vec::new, |blocks| blocks.waits.left(world))
}

/// Look at the blocks of a chunk that loaded once the ticks of `saved` are over, as often
/// as each was to be looked at, and at those of `anew` that do not wait then. One that
/// waits already keeps to that.
pub(super) fn resume(
    world: &mut World,
    mut saved: Vec<(IVec3, u64)>,
    anew: impl IntoIterator<Item = (IVec3, u64)>,
) {
    saved.retain(|(pos, _)| !is_scheduled(world, *pos));
    for (pos, ticks) in saved {
        schedule(world, pos, ticks);
    }
    for (pos, ticks) in anew {
        if !is_scheduled(world, pos) {
            schedule(world, pos, ticks);
        }
    }
}

/// The first wait of `chunk` that is over.
pub(super) fn first(world: &World, chunk: Column, now: u64) -> Option<Due> {
    world
        .get_resource::<ScheduledBlocks>()?
        .waits
        .first(chunk, now)
}

/// The blocks of `chunk` whose time has come before `until`.
pub(super) fn tick_chunk(world: &mut World, chunk: Column, now: u64, until: Due) {
    let due = world
        .get_resource_or_insert_with(ScheduledBlocks::default)
        .take(chunk, now, until);
    if due.is_empty() {
        return;
    }
    let mut checks = world.get_resource_or_init::<ScaffoldChecks>();
    if checks.tick != now {
        *checks = ScaffoldChecks {
            tick: now,
            count: 0,
        };
    }
    let mut scaffolds = HashSet::new();
    for pos in due {
        let Some(state) = world.block_at(pos) else {
            continue;
        };
        let Some(entry) = world
            .get_resource::<BlockRegistryResource>()
            .and_then(|registry| registry.0.get_by_runtime_id(state).cloned())
        else {
            continue;
        };
        if entry.block_id() == BlockId::SCAFFOLDING {
            if !scaffolds.insert(pos) {
                continue;
            }
            let mut checks = world.resource_mut::<ScaffoldChecks>();
            checks.count += 1;
            if checks.count > MAX_SCAFFOLD_CHECKS {
                schedule(world, pos, 1);
                continue;
            }
        }
        if !super::block_update::check_due(world, pos, &entry, state) {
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

    /// Two looks at one block come back as two; what the state of a block shows is not
    /// added to them.
    #[test]
    fn every_look_that_was_saved_comes_back() {
        let mut h = Harness::new();
        let world = h.world();
        let other = BUTTON + IVec3::X;
        resume(
            world,
            vec![(BUTTON, 7), (BUTTON, 30)],
            [(BUTTON, 12), (other, 12)],
        );
        let waiting = |world: &World| {
            let mut waiting = left(world);
            waiting.retain(|(pos, _)| [BUTTON, other].contains(pos));
            waiting.sort_by_key(|(pos, ticks)| (pos.x, *ticks));
            waiting
        };
        let all = [(BUTTON, 7), (BUTTON, 30), (other, 12)];
        assert_eq!(waiting(world), all);
        resume(world, vec![(BUTTON, 3)], []);
        assert_eq!(waiting(world), all, "it waits already");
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
