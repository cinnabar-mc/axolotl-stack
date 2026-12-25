//! Scheduled block ticks: a block asks to be looked at again in so many ticks
//! ([`schedule`]), and at that tick whatever stands there is asked what it does
//! with it ([`block_update::check_due`](super::block_update::check_due), and
//! buttons, which pop back up).
//!
//! A block may wait more than once; each wait counts. What comes due in a chunk
//! that is not loaded goes on in the tick after the chunk is back
//! ([`wake_chunk`]). A restart forgets every wait; a block whose state shows that
//! it waits begins its wait anew when its chunk loads ([`wait_of`]), where BDS goes
//! on with what was left of it. Others go on by something else (a random tick, a
//! change beside them). Whoever schedules without end must bound its work itself,
//! as scaffolding does; the queue is as long as the blocks that wait.
//!
//! Liquids, redstone, fire and falling blocks keep queues of their own: BDS
//! orders those differently.

use std::collections::{BTreeMap, HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::block_update::frosted_ice::LOADED_LOOK;
use super::block_update::stepped;
use super::block_use::{button_wait, pop_up_button};
use super::redstone::daylight;
use super::types::BlockRegistryResource;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId};
use crate::world::ecs::{ChunkData, world_to_chunk_coords};

/// Most scaffolding checked in one tick. Each may leave an item or a falling
/// block, so a large scaffold coming down is spread over the ticks after it.
const MAX_SCAFFOLD_CHECKS: usize = 256;
/// Most waits kept for chunks that are not loaded; more are forgotten (a safety
/// limit, some megabytes).
const MAX_ASLEEP: usize = 1 << 17;

/// Block ticks waiting for their time (of [`ScheduledBlocks::now`]).
#[derive(Resource, Debug, Default)]
pub(crate) struct ScheduledBlocks {
    now: u64,
    due: BTreeMap<u64, Vec<IVec3>>,
    /// How many ticks each position of `due` waits for.
    waiting: HashMap<IVec3, u32>,
    /// What came due while its chunk was not loaded, by chunk.
    asleep: HashMap<(i32, i32), Vec<IVec3>>,
    sleepers: usize,
}

impl ScheduledBlocks {
    fn add(&mut self, pos: IVec3, ticks: u64) {
        self.due.entry(self.now + ticks).or_default().push(pos);
        *self.waiting.entry(pos).or_default() += 1;
    }

    /// Begin the next tick; the positions due in it, the longest waiting first.
    fn next(&mut self) -> Vec<IVec3> {
        self.now += 1;
        let later = self.due.split_off(&(self.now + 1));
        let due: Vec<IVec3> = std::mem::replace(&mut self.due, later)
            .into_values()
            .flatten()
            .collect();
        for pos in &due {
            if let Some(waits) = self.waiting.get_mut(pos) {
                *waits -= 1;
                if *waits == 0 {
                    self.waiting.remove(pos);
                }
            }
        }
        due
    }

    fn sleep(&mut self, pos: IVec3) {
        if self.sleepers < MAX_ASLEEP {
            self.sleepers += 1;
            let chunk = world_to_chunk_coords(pos.x, pos.z);
            self.asleep.entry(chunk).or_default().push(pos);
        }
    }
}

/// Keep the waits of `world`, over the unloading of chunks too.
pub(crate) fn install(world: &mut World) {
    world.init_resource::<ScheduledBlocks>();
    world.add_observer(wake_chunk);
}

/// Look at the block at `pos` again in `ticks` ticks.
pub(crate) fn schedule(world: &mut World, pos: IVec3, ticks: u64) {
    world
        .get_resource_or_insert_with(ScheduledBlocks::default)
        .add(pos, ticks);
}

/// Whether the block at `pos` waits for a tick.
pub(crate) fn is_scheduled(world: &World, pos: IVec3) -> bool {
    world
        .get_resource::<ScheduledBlocks>()
        .is_some_and(|scheduled| scheduled.waiting.contains_key(&pos))
}

/// The ticks the block `state` of `entry` waits for, as far as its state shows it:
/// a pressed button, a tilting leaf, frosted ice and a daylight detector.
fn wait_of(entry: &BlockEntry, state: u32) -> Option<u64> {
    button_wait(entry, state)
        .or_else(|| stepped::tilt_wait(entry, state))
        .or_else(|| (entry.block_id() == BlockId::FROSTED_ICE).then_some(LOADED_LOOK))
        .or_else(|| daylight::is_detector(entry).then_some(1))
}

/// Observer: what came due in a chunk while it was away goes on, and so does what
/// a restart forgot. Only sections whose palette names such a block are searched.
pub(crate) fn wake_chunk(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut scheduled: ResMut<ScheduledBlocks>,
) {
    let Ok(chunk) = chunks.get(added.entity) else {
        return;
    };
    let at = (chunk.inner.x, chunk.inner.z);
    for pos in scheduled.asleep.remove(&at).unwrap_or_default() {
        scheduled.sleepers -= 1;
        scheduled.add(pos, 1);
    }
    let Some(blocks) = blocks else {
        return;
    };
    let wait = |state: u32| wait_of(blocks.0.get_by_runtime_id(state)?, state);
    chunk.inner.for_each_block(
        |state| wait(state).is_some(),
        |pos, state| {
            if !scheduled.waiting.contains_key(&pos)
                && let Some(ticks) = wait(state)
            {
                scheduled.add(pos, ticks);
            }
        },
    );
}

/// System (exclusive: edits chunks), once a server tick: the blocks whose time
/// has come.
pub(crate) fn tick_scheduled_blocks(world: &mut World) {
    let due = world
        .get_resource_or_insert_with(ScheduledBlocks::default)
        .next();
    let mut scaffolds = HashSet::new();
    for pos in due {
        let Some(state) = world.block_at(pos) else {
            world.resource_mut::<ScheduledBlocks>().sleep(pos);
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
            if scaffolds.len() > MAX_SCAFFOLD_CHECKS {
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

    /// A button that was pressed when the server stopped pops up again.
    #[test]
    fn a_wait_begins_anew_after_a_restart() {
        let mut h = Harness::new();
        let world = h.world();
        super::super::blocks::write_block(world, BUTTON, button(1), false);
        let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
        let chunk = chunk.expect("the harness has it loaded");
        let saved = world.entity_mut(chunk).take::<ChunkData>().unwrap();
        world.insert_resource(ScheduledBlocks::default());
        world.entity_mut(chunk).insert(saved);
        for _ in 0..19 {
            tick_scheduled_blocks(world);
        }
        assert_eq!(world.block_at(BUTTON), Some(button(1)));
        tick_scheduled_blocks(world);
        assert_eq!(world.block_at(BUTTON), Some(button(0)));
        assert!(!is_scheduled(world, BUTTON));
    }

    /// A pressed button whose chunk is away when its time comes pops up once it
    /// is back, and waits no more.
    #[test]
    fn a_wait_outlasts_the_unloading_of_its_chunk() {
        let mut h = Harness::new();
        let world = h.world();
        super::super::blocks::write_block(world, BUTTON, button(1), false);
        schedule(world, BUTTON, 3);
        let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
        let chunk = chunk.expect("the harness has it loaded");
        let away = world.entity_mut(chunk).take::<ChunkData>().unwrap();
        for _ in 0..5 {
            tick_scheduled_blocks(world);
        }
        assert!(!is_scheduled(world, BUTTON), "it came due");
        world.entity_mut(chunk).insert(away);
        assert_eq!(world.block_at(BUTTON), Some(button(1)));
        assert!(is_scheduled(world, BUTTON));
        tick_scheduled_blocks(world);
        assert_eq!(world.block_at(BUTTON), Some(button(0)));
        assert!(!is_scheduled(world, BUTTON));
    }
}
