//! `/fill <from> <to> <tileName> [blockStates] [outline|hollow|destroy|keep]`
//! and `/fill … replace [replaceTileName] [replaceBlockStates]`.
//!
//! Measured (BDS 1.26.51): filling a 3×3×3 box answers
//! `commands.fill.success [27]` (success count 1), both with glass over air
//! and with air over that glass; a box over 32768 blocks answers
//! `commands.fill.tooManyBlocks [<volume>, 32768]`. The changes are sent
//! once, batched per sub-chunk (`UpdateSubChunkBlocks`).
//!
//! The count is the number of blocks the fill itself changed: a fill that
//! changes nothing answers `commands.fill.success [0]` as a failure, and so
//! does `air destroy` over a box, whose breaking already left air (measured).
//! [INFERENCE] A replace filter without states matches every state of its
//! block.

use super::setblock::{BlockSpec, volume};
use crate::command::prelude::*;
use crate::entity::systems::BlockSource;
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::{block_at, destroy_block_with, write_block_by_command};
use crate::server::game::liquids::evaporate::ice_broke;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::BlockBroadcastEvent;

/// The most blocks one `/fill` may cover.
const MAX_BLOCKS: i64 = 32_768;

arg_enum! {
    /// Captured `FillMode`.
    pub enum FillMode in "FillMode" {
        Outline = "outline",
        Hollow = "hollow",
        Destroy = "destroy",
        Keep = "keep",
    }
}

overloads! {
    pub enum FillArgs for "fill" {
        0 => WithStates {
            from: BlockPosition,
            to: BlockPosition,
            tile_name: EnumValue = "tileName",
            block_states: BlockStates = "blockStates",
            old_block_handling: Option<FillMode> = "oldBlockHandling",
        },
        1 => Plain {
            from: BlockPosition,
            to: BlockPosition,
            tile_name: EnumValue = "tileName",
            old_block_handling: Option<FillMode> = "oldBlockHandling",
        },
        2 => ReplaceWithStates {
            from: BlockPosition,
            to: BlockPosition,
            tile_name: EnumValue = "tileName",
            block_states: BlockStates = "blockStates",
            old_block_handling: EnumValue = "oldBlockHandling",
            replace_tile_name: Option<EnumValue> = "replaceTileName",
            replace_block_states: Option<BlockStates> = "replaceBlockStates",
        },
        3 => Replace {
            from: BlockPosition,
            to: BlockPosition,
            tile_name: EnumValue = "tileName",
            old_block_handling: EnumValue = "oldBlockHandling",
            replace_tile_name: Option<EnumValue> = "replaceTileName",
            replace_block_states: Option<BlockStates> = "replaceBlockStates",
        },
    }
}

/// What a fill does with the blocks already in the box.
enum Mode {
    /// Every block, or only those matching the filter.
    Replace(Option<BlockSpec>),
    Outline,
    Hollow,
    Destroy,
    Keep,
}

pub fn run(ctx: &mut CommandContext<'_>, args: FillArgs) -> CommandResult {
    let (from, to, tile_name, states, mode, filter) = match args {
        FillArgs::WithStates {
            from,
            to,
            tile_name,
            block_states,
            old_block_handling,
        } => (
            from,
            to,
            tile_name,
            Some(block_states),
            old_block_handling,
            None,
        ),
        FillArgs::Plain {
            from,
            to,
            tile_name,
            old_block_handling,
        } => (from, to, tile_name, None, old_block_handling, None),
        FillArgs::ReplaceWithStates {
            from,
            to,
            tile_name,
            block_states,
            replace_tile_name,
            replace_block_states,
            ..
        } => (
            from,
            to,
            tile_name,
            Some(block_states),
            None,
            Some((replace_tile_name, replace_block_states)),
        ),
        FillArgs::Replace {
            from,
            to,
            tile_name,
            replace_tile_name,
            replace_block_states,
            ..
        } => (
            from,
            to,
            tile_name,
            None,
            None,
            Some((replace_tile_name, replace_block_states)),
        ),
    };
    let block = BlockSpec::resolve(ctx.world.registry(), &tile_name, states.as_ref())?.state();
    let mode = match (mode, filter) {
        (_, Some((Some(name), filter_states))) => Mode::Replace(Some(BlockSpec::resolve(
            ctx.world.registry(),
            &name,
            filter_states.as_ref(),
        )?)),
        (_, Some((None, _))) | (None, None) => Mode::Replace(None),
        (Some(FillMode::Outline), None) => Mode::Outline,
        (Some(FillMode::Hollow), None) => Mode::Hollow,
        (Some(FillMode::Destroy), None) => Mode::Destroy,
        (Some(FillMode::Keep), None) => Mode::Keep,
    };

    let (a, b) = (ctx.block_position(Some(from)), ctx.block_position(Some(to)));
    let (min, max) = (a.min(b), a.max(b));
    let count = volume(min, max);
    if count > MAX_BLOCKS {
        return failure!("commands.fill.tooManyBlocks", count, MAX_BLOCKS);
    }
    if !ctx.box_loaded(min, max) {
        return failure!("commands.fill.outOfWorld");
    }

    // Every cell is written before any block update runs, so an attached
    // block inside the box never pops because a cell next to it was written
    // first.
    let mut changed = 0usize;
    let mut written = Vec::new();
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let pos = IVec3::new(x, y, z);
                let old = block_at(ctx.world, (x, y, z)).expect("the box is loaded");
                let shell = x == min.x
                    || x == max.x
                    || y == min.y
                    || y == max.y
                    || z == min.z
                    || z == max.z;
                let new = match &mode {
                    Mode::Replace(None) | Mode::Destroy => Some(block),
                    Mode::Replace(Some(filter)) => filter.matches(old).then_some(block),
                    Mode::Outline => shell.then_some(block),
                    Mode::Hollow => Some(if shell { block } else { *AIR }),
                    Mode::Keep => (old == *AIR).then_some(block),
                };
                let Some(new) = new.filter(|&new| new != old) else {
                    continue;
                };
                if matches!(mode, Mode::Destroy) {
                    destroy_block_with(ctx.world, pos, |world| {
                        write_block_by_command(world, pos, *AIR, BlockBroadcastEvent::FLAGS);
                    });
                }
                if block_at(ctx.world, (x, y, z)) != Some(new) {
                    write_block_by_command(ctx.world, pos, new, BlockBroadcastEvent::WRITTEN);
                    written.push(pos);
                    changed += 1;
                }
                if matches!(mode, Mode::Destroy) && new == *AIR {
                    ice_broke(ctx.world, pos, old);
                }
            }
        }
    }
    for pos in written {
        world_changed(ctx.world, pos, true);
    }
    if changed == 0 {
        return failure!("commands.fill.success", 0);
    }
    success!("commands.fill.success", changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::args::assert_covers;
    use crate::command::exec::setblock::tests::{block, drops, place, state};
    use crate::command::exec::test_support::Harness;

    #[test]
    fn enum_covers_the_captured_values() {
        assert_covers::<FillMode>();
    }

    /// A fill over water changes the block layer only for the viewers, as BDS
    /// answers `/setblock` there: the client keeps or drops the water itself.
    #[test]
    fn a_fill_into_water_sends_no_liquid_layer() {
        use jolyne::valentine::McpePacketData;
        let mut h = Harness::new();
        let player = h.player("Op", true);
        h.view_chunk(player);
        for x in 1..=3 {
            place(&mut h, x, 63, 1, "minecraft:water");
        }
        // The water is told in a tick of its own.
        h.end_tick();
        h.sent(player);
        assert!(h.run(player, "/fill 1 63 1 3 63 1 oak_slab").is_success());
        h.end_tick();
        let mut slabs = 0;
        for packet in h.sent(player) {
            match packet {
                McpePacketData::UpdateBlockPacket(update) => assert_eq!(update.layer, 0),
                McpePacketData::UpdateSubChunkBlocksPacket(update) => {
                    slabs += update.blocks_changed.blocks_changed_standards.len();
                    assert!(update.blocks_changed.blocks_changed_extras.is_empty());
                }
                _ => {}
            }
        }
        assert_eq!(slabs, 3);
        assert_eq!(
            crate::server::game::blocks::layer_at(h.world(), IVec3::new(2, 63, 1)),
            Some(state("minecraft:water")),
            "the slab keeps the water"
        );
    }

    fn count(h: &mut Harness, min: IVec3, max: IVec3, name: &str) -> usize {
        let wanted = state(name);
        let mut n = 0;
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    n += usize::from(block(h, x, y, z) == wanted);
                }
            }
        }
        n
    }

    #[test]
    fn fills_and_clears_a_box_like_bds() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let (min, max) = (IVec3::new(3, 64, 3), IVec3::new(5, 66, 5));
        assert_eq!(
            h.run(op, "/fill ~ ~ ~ ~2 ~2 ~2 glass"),
            CommandOutput::success("commands.fill.success", vec!["27".into()])
        );
        assert_eq!(count(&mut h, min, max, "minecraft:glass"), 27);
        assert_eq!(
            h.run(op, "/fill ~ ~ ~ ~2 ~2 ~2 air"),
            CommandOutput::success("commands.fill.success", vec!["27".into()])
        );
        assert_eq!(count(&mut h, min, max, "minecraft:air"), 27);
        assert_eq!(
            h.run(op, "/fill ~ ~ ~ ~2 ~2 ~2 air"),
            CommandOutput::failure("commands.fill.success", vec!["0".into()])
        );
    }

    #[test]
    fn too_many_blocks_and_outside_the_world_fail() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        assert_eq!(
            h.run(op, "/fill ~ ~ ~ ~100 ~100 ~100 stone"),
            CommandOutput::failure(
                "commands.fill.tooManyBlocks",
                vec!["1030301".into(), "32768".into()]
            )
        );
        assert_eq!(
            h.run(op, "/fill 10 64 10 20 64 10 stone"),
            CommandOutput::failure("commands.fill.outOfWorld", vec![])
        );
        assert_eq!(block(&mut h, 10, 64, 10), *AIR);
    }

    #[test]
    fn outline_hollow_and_keep() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let (min, max) = (IVec3::new(0, 64, 0), IVec3::new(2, 66, 2));
        place(&mut h, 1, 65, 1, "minecraft:dirt");
        assert_eq!(
            h.run(op, "/fill 0 64 0 2 66 2 stone outline"),
            CommandOutput::success("commands.fill.success", vec!["26".into()])
        );
        assert_eq!(block(&mut h, 1, 65, 1), state("minecraft:dirt"));
        assert_eq!(
            h.run(op, "/fill 0 64 0 2 66 2 stone hollow"),
            CommandOutput::success("commands.fill.success", vec!["1".into()])
        );
        assert_eq!(block(&mut h, 1, 65, 1), *AIR);
        assert_eq!(count(&mut h, min, max, "minecraft:stone"), 26);
        assert_eq!(
            h.run(op, "/fill 0 64 0 2 66 2 glass keep"),
            CommandOutput::success("commands.fill.success", vec!["1".into()])
        );
        assert_eq!(block(&mut h, 1, 65, 1), state("minecraft:glass"));
        assert_eq!(count(&mut h, min, max, "minecraft:stone"), 26);
    }

    #[test]
    fn replace_with_a_filter_and_destroy() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        place(&mut h, 0, 64, 0, "minecraft:dirt");
        place(&mut h, 1, 64, 0, "minecraft:stone");
        assert_eq!(
            h.run(op, "/fill 0 64 0 2 64 0 glass replace dirt"),
            CommandOutput::success("commands.fill.success", vec!["1".into()])
        );
        assert_eq!(block(&mut h, 0, 64, 0), state("minecraft:glass"));
        assert_eq!(block(&mut h, 1, 64, 0), state("minecraft:stone"));
        assert_eq!(block(&mut h, 2, 64, 0), *AIR);
        assert_eq!(
            h.run(op, "/fill 0 64 0 2 64 0 dirt replace"),
            CommandOutput::success("commands.fill.success", vec!["3".into()])
        );
        // Breaking already leaves air: nothing is left for the fill to change.
        assert_eq!(
            h.run(op, "/fill 0 64 0 1 64 0 air destroy"),
            CommandOutput::failure("commands.fill.success", vec!["0".into()])
        );
        assert_eq!(block(&mut h, 0, 64, 0), *AIR);
        let dirt = ("minecraft:dirt".to_owned(), 1);
        assert_eq!(drops(&mut h), [dirt.clone(), dirt]);
    }

    /// A block written twice in a tick, the second time by a fill, ends on the
    /// clients as the server has it: the tick's own block updates do not bring
    /// the first one back.
    #[test]
    fn no_older_block_reaches_the_client_after_a_fill() {
        use crate::command::exec::FunctionRegistry;
        use jolyne::valentine::McpePacketData;
        use std::collections::HashMap;

        let mut h = Harness::new();
        let op = h.player("Op", true);
        h.view_chunk(op);
        let mut registry = FunctionRegistry::default();
        registry.insert("twice", "setblock 9 63 9 air\nfill 9 63 9 10 63 9 stone");
        h.world().insert_resource(registry);
        // The torch falls when the dirt under it breaks, before it is filled.
        place(&mut h, 5, 63, 5, "minecraft:dirt");
        place(&mut h, 5, 64, 5, "minecraft:torch");
        place(&mut h, 9, 63, 9, "minecraft:dirt");
        h.server.tick();
        h.sent(op);
        assert!(h.run(op, "/fill 5 63 5 5 64 5 stone destroy").is_success());
        assert!(h.run(op, "/function twice").is_success());
        h.server.tick();
        // What the client shows: the last block it was sent for each place.
        let mut shown = HashMap::new();
        for packet in h.sent(op) {
            match packet {
                McpePacketData::UpdateBlockPacket(p) if p.layer == 0 => {
                    let pos = p.block_position;
                    shown.insert((pos.x, pos.y, pos.z), p.block_runtime_id);
                }
                McpePacketData::UpdateSubChunkBlocksPacket(p) => {
                    for b in p.blocks_changed.blocks_changed_standards {
                        shown.insert((b.pos.x, b.pos.y, b.pos.z), b.runtime_id);
                    }
                }
                _ => {}
            }
        }
        let stone = crate::server::game::types::block_network_ids(h.world())
            .to_wire(state("minecraft:stone"));
        for pos in [(5, 63, 5), (5, 64, 5), (9, 63, 9), (10, 63, 9)] {
            assert_eq!(block(&mut h, pos.0, pos.1, pos.2), state("minecraft:stone"));
            assert_eq!(shown.get(&pos), Some(&stone), "{pos:?}");
        }
    }

    /// Blocks filled into water are sent without the liquid layer, as BDS
    /// sends them (`tools/bds-sweep/scripts/liquid-layer-writes.txt`), and
    /// the tick's own block updates do not repeat them.
    #[test]
    fn fills_into_water_send_the_block_layer_once() {
        use crate::world::ecs::BlockBroadcastEvent;
        use bevy_ecs::message::Messages;
        use bevy_ecs::system::RunSystemOnce;
        use jolyne::valentine::McpePacketData;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        h.view_chunk(op);
        let flush = |h: &mut Harness| {
            let world = h.world();
            world
                .run_system_once(crate::server::broadcast::broadcast_block_updates)
                .unwrap();
            // A system run once reads every message still there.
            world
                .resource_mut::<Messages<BlockBroadcastEvent>>()
                .clear();
            h.sent(op)
                .into_iter()
                .filter_map(|packet| match packet {
                    McpePacketData::UpdateSubChunkBlocksPacket(p) => Some((
                        p.blocks_changed.blocks_changed_standards.len(),
                        p.blocks_changed.blocks_changed_extras.len(),
                    )),
                    McpePacketData::UpdateBlockPacket(p) => Some((1, p.layer as usize)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        place(&mut h, 1, 63, 1, "minecraft:water");
        place(&mut h, 2, 63, 1, "minecraft:water");
        flush(&mut h);
        assert!(h.run(op, "/fill 1 63 1 2 63 1 oak_slab").is_success());
        assert_eq!(flush(&mut h), [(2, 0)]);
        assert_eq!(
            crate::server::game::blocks::layer_at(h.world(), IVec3::new(1, 63, 1)),
            Some(state("minecraft:water")),
            "the slab keeps the water"
        );
    }

    #[test]
    fn outline_then_replace_count_the_changed_blocks_like_bds() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let (min, max) = (IVec3::new(3, 64, 3), IVec3::new(5, 66, 5));
        assert_eq!(
            h.run(op, "/fill ~ ~ ~ ~2 ~2 ~2 stone outline"),
            CommandOutput::success("commands.fill.success", vec!["26".into()])
        );
        assert_eq!(count(&mut h, min, max, "minecraft:stone"), 26);
        assert_eq!(
            h.run(op, "/fill ~ ~ ~ ~2 ~2 ~2 glass replace stone"),
            CommandOutput::success("commands.fill.success", vec!["26".into()])
        );
        assert_eq!(count(&mut h, min, max, "minecraft:glass"), 26);
        assert_eq!(block(&mut h, 4, 65, 4), *AIR);
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::{Replay, assert_same_packets};
    use crate::command::exec::setblock::tests::drops;

    #[test]
    fn fill_matches_the_bds_capture() {
        Replay::new().assert_segment("fill", &[]);
    }

    /// The blocks a fill changes, with their flags and order: one packet per
    /// subchunk, an `UpdateBlock` for a single block.
    #[test]
    fn fills_send_the_blocks_bds_sends() {
        let mut replay = Replay::new();
        replay.h.view_chunk(replay.player);
        let steps = replay.segment_in_ticks("fill");
        assert_same_packets(&steps, &["UpdateSubChunkBlocksPacket"], &[]);
        // During the excepted line a random tick changed a block far below.
        assert_same_packets(
            &steps,
            &["UpdateBlockPacket"],
            &["/fill 0 200 12 1 200 12 air"],
        );
        let batches = steps
            .iter()
            .map(|step| step.sent_named("UpdateSubChunkBlocksPacket").len())
            .sum::<usize>();
        assert_eq!(batches, 8);
    }

    /// The capture ran with `doTileDrops` off. BDS sent no item actor for the
    /// blocks `/setblock` and `/fill` destroy, nor for a chest with items in
    /// it that `/fill … air` replaces (segment `clone`).
    #[test]
    fn destroyed_blocks_drop_nothing_without_tile_drops_like_bds() {
        for segment in ["setblock", "fill", "clone"] {
            let mut replay = Replay::new();
            for step in replay.segment(segment) {
                let theirs = step.captured.named("AddItemActorPacket");
                assert!(theirs.is_empty(), "{segment}: {}", step.captured.command);
            }
            let ours = drops(&mut replay.h);
            assert!(ours.is_empty(), "{segment}: {ours:?}");
        }
    }
}
