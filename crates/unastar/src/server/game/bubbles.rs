//! Bubble columns: still water above soul sand rises, above magma it pulls
//! down.
//!
//! A column forms when the block under water that is already there becomes soul
//! sand or magma; water put in over soul sand stays water (BDS 1.26.51,
//! `docs/research/dimensions-bds-1.26.51.md`, Q7b, `bubbles`). It reaches up as
//! far as there is still water, and turns back into water above whatever
//! interrupts it. That it forms at once, and not some ticks later, is ours. In new terrain
//! it is not there at first and goes up a block a tick (`liquids_settling.json`).

use bevy_ecs::prelude::World;
use glam::IVec3;

use super::blocks::write_block;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, LiquidKind, StateValue};
use crate::world::chunk::blocks::WATER;

/// Which way a column carries: `true` is down.
type Down = bool;

/// The column the block `state` is part of, or makes of the water above it.
fn column(blocks: &impl BlockSource, state: u32) -> Option<Down> {
    let entry = blocks.registry().get_by_runtime_id(state)?;
    match entry.block_id() {
        BlockId::SOUL_SAND => Some(false),
        BlockId::MAGMA => Some(true),
        BlockId::BUBBLE_COLUMN => {
            Some(entry.state_value(state, "drag_down") == Some(StateValue::Byte(1)))
        }
        _ => None,
    }
}

/// The bubble column that the block at `pos` makes of still water above it.
fn bubbling(world: &World, pos: IVec3) -> Option<u32> {
    let down = column(world, world.block_at(pos)?)?;
    let entry = world.registry().get(BlockId::BUBBLE_COLUMN.0)?;
    let value = StateValue::Byte(u8::from(down));
    entry.with_state_value(entry.default_state_id, "drag_down", value)
}

fn is_still_water(world: &World, pos: IVec3) -> bool {
    world
        .block_at(pos)
        .and_then(|state| world.registry().liquid_state(state))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water && liquid.depth == 0)
}

/// The block at `pos` changed: the water and bubbles above it follow.
pub(crate) fn changed(world: &mut World, pos: IVec3) {
    let becomes = bubbling(world, pos).unwrap_or(*WATER);
    // The world has an upper end, so this has one too.
    let mut at = pos + IVec3::Y;
    while let Some(state) = world.block_at(at) {
        let still_water = is_still_water(world, at);
        let bubbles = world.registry().is(state, BlockId::BUBBLE_COLUMN);
        if state == becomes || !(still_water || bubbles) {
            break;
        }
        write_block(world, at, becomes, false);
        at += IVec3::Y;
    }
}

/// The tick due at `pos`, of new terrain or of a world BDS saved before the bubbles rose:
/// the column over soul sand and magma goes a block higher each tick
/// (`liquids_settling.json`), and each cell of it waits for that. Whether it is one.
pub(super) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry) -> bool {
    let is_one = matches!(
        entry.block_id(),
        BlockId::SOUL_SAND | BlockId::MAGMA | BlockId::BUBBLE_COLUMN
    );
    let above = pos + IVec3::Y;
    if is_one
        && let Some(becomes) = bubbling(world, pos)
        && is_still_water(world, above)
    {
        write_block(world, above, becomes, false);
        super::scheduled::schedule(world, above, 1);
    }
    is_one
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::game::blocks::layer_at;
    use crate::server::game::capture_replay::Replay;
    use crate::server::game::liquids::take_source;
    use crate::world::chunk::blocks::AIR;

    /// The blocks of the water at x 3 from its floor up, by their first letters.
    fn seen(h: &mut Replay) -> String {
        (0..6)
            .map(|up| {
                let world = h.world();
                let state = world.block_at(IVec3::new(3, -60 + up, 0)).unwrap();
                match column(&*world, state) {
                    Some(true) => 'v',
                    Some(false) => '^',
                    None if world.registry().liquid_state(state).is_some() => '~',
                    None => '.',
                }
            })
            .collect()
    }

    /// A pool of one block, five deep, with walls that hold the water in.
    fn pool() -> Replay {
        let mut h = Replay::new();
        for y in -60..=-55 {
            for (x, z) in [(2, 0), (4, 0), (3, -1), (3, 1)] {
                h.set(IVec3::new(x, y, z), "minecraft:stone");
            }
        }
        for y in -60..=-56 {
            h.set(IVec3::new(3, y, 0), "minecraft:water");
        }
        h
    }

    const FLOOR: IVec3 = IVec3::new(3, -61, 0);

    /// An empty bucket takes a block of a column whole, and what is above it is
    /// water again.
    #[test]
    fn a_bucket_takes_the_water_of_a_column() {
        let mut h = pool();
        h.set(FLOOR, "minecraft:soul_sand");
        let at = FLOOR + IVec3::Y * 3;
        assert_eq!(take_source(h.world(), at), Some(LiquidKind::Water));
        assert_eq!(seen(&mut h), "^^.~~.");
        assert_eq!(h.world().block_at(at), Some(*AIR));
        assert_eq!(layer_at(h.world(), at), Some(*AIR));
    }

    /// Soul sand and magma under a pool.
    #[test]
    fn columns_form_over_soul_sand_and_magma_placed_under_water() {
        let mut h = pool();
        let mut steps = Vec::new();
        for (at, block) in [
            (FLOOR, "soul_sand"),
            (FLOOR, "magma"),
            (FLOOR, "stone"),
            (FLOOR, "soul_sand"),
            // Something in the way ends it, and it comes back afterwards.
            (IVec3::new(3, -58, 0), "stone"),
        ] {
            h.set(at, &format!("minecraft:{block}"));
            steps.push(seen(&mut h));
        }
        assert_eq!(steps, ["^^^^^.", "vvvvv.", "~~~~~.", "^^^^^.", "^^.~~."]);
    }

    /// Water that the generator left over magma: the column goes up a block a tick, from
    /// the first tick on.
    #[test]
    fn a_column_of_new_terrain_rises_a_block_a_tick() {
        let mut h = pool();
        let magma = crate::world::chunk::blocks::get_block_id("minecraft:magma");
        let world = h.world();
        let chunk = crate::server::game::block_actors::chunk_entity(world, FLOOR).unwrap();
        let mut data = world
            .get_mut::<crate::world::ecs::ChunkData>(chunk)
            .unwrap();
        let (x, y, z) = crate::world::ecs::world_to_local_coords(FLOOR.x, FLOOR.y, FLOOR.z);
        data.inner.set_block(x, y, z, magma);
        crate::server::game::scheduled::schedule(world, FLOOR, 1);
        let mut steps = vec![seen(&mut h)];
        for _ in 0..6 {
            h.tick();
            steps.push(seen(&mut h));
        }
        let rising = [
            "~~~~~.", "v~~~~.", "vv~~~.", "vvv~~.", "vvvv~.", "vvvvv.", "vvvvv.",
        ];
        assert_eq!(steps, rising);
    }

    /// Water poured in over soul sand makes no column.
    #[test]
    fn water_over_soul_sand_stays_water() {
        let mut h = Replay::new();
        h.set(FLOOR, "minecraft:soul_sand");
        h.set(FLOOR + IVec3::Y, "minecraft:water");
        assert_eq!(seen(&mut h), "~.....");
    }
}
