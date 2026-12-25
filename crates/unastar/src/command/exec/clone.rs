//! `/clone <begin> <end> <destination> [replace|masked] [normal|force|move]`
//! and `/clone … filtered <normal|force|move> <tileName> [blockStates]`.
//!
//! Measured (BDS 1.26.51): cloning a 2×1×2 floor answers
//! `commands.clone.success [4]` (success count 1).
//!
//! [INFERENCE] As the lang keys and the Java rules describe: the count is
//! the number of blocks cloned (every block with `replace`, non-air with
//! `masked`, filter matches with `filtered`) and 0 answers
//! `commands.clone.failed`; overlapping regions need `force`
//! (`commands.clone.noOverlap`); `move` clears the cloned source blocks
//! before writing the destination; regions outside the world or in unloaded
//! chunks answer `commands.generic.outOfWorld`; the limit is 524288 blocks
//! (`commands.clone.tooManyBlocks`).
//!
//! Block entity data (container contents, sign text, a command block's
//! command) goes with its block; `move` leaves none behind and drops nothing.
//! The liquid layer (a waterlogged block's water) is not cloned.
//! Unsettled: no capture clones a block that has any, and public references
//! do not say what Bedrock does; to be asked of BDS.

use super::setblock::{BlockSpec, volume};
use crate::command::prelude::*;
use crate::server::game::block_actors;
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::{block_at, write_block};
use crate::world::chunk::blocks::AIR;

/// The most blocks one `/clone` may cover.
const MAX_BLOCKS: i64 = 524_288;

arg_enum! {
    /// Captured `MaskMode`.
    pub enum MaskMode in "MaskMode" {
        Replace = "replace",
        Masked = "masked",
    }
}

arg_enum! {
    /// Captured `CloneMode`.
    pub enum CloneMode in "CloneMode" {
        Normal = "normal",
        Force = "force",
        Move = "move",
    }
}

overloads! {
    pub enum CloneArgs for "clone" {
        0 => Masked {
            begin: BlockPosition,
            end: BlockPosition,
            destination: BlockPosition,
            mask_mode: Option<MaskMode> = "maskMode",
            clone_mode: Option<CloneMode> = "cloneMode",
        },
        1 => Filtered {
            begin: BlockPosition,
            end: BlockPosition,
            destination: BlockPosition,
            mask_mode: EnumValue = "maskMode",
            clone_mode: CloneMode = "cloneMode",
            tile_name: EnumValue = "tileName",
            block_states: Option<BlockStates> = "blockStates",
        },
    }
}

/// Which source blocks are cloned.
enum Mask {
    All,
    NonAir,
    Matching(BlockSpec),
}

pub fn run(ctx: &mut CommandContext<'_>, args: CloneArgs) -> CommandResult {
    let (begin, end, destination, mask, clone_mode) = match args {
        CloneArgs::Masked {
            begin,
            end,
            destination,
            mask_mode,
            clone_mode,
        } => (
            begin,
            end,
            destination,
            match mask_mode {
                Some(MaskMode::Masked) => Mask::NonAir,
                Some(MaskMode::Replace) | None => Mask::All,
            },
            clone_mode.unwrap_or(CloneMode::Normal),
        ),
        CloneArgs::Filtered {
            begin,
            end,
            destination,
            clone_mode,
            tile_name,
            block_states,
            ..
        } => (
            begin,
            end,
            destination,
            Mask::Matching(BlockSpec::resolve(&tile_name, block_states.as_ref())?),
            clone_mode,
        ),
    };
    let (a, b) = (
        ctx.block_position(Some(begin)),
        ctx.block_position(Some(end)),
    );
    let (min, max) = (a.min(b), a.max(b));
    let dest_min = ctx.block_position(Some(destination));
    let dest_max = dest_min + (max - min);

    let count = volume(min, max);
    if count > MAX_BLOCKS {
        return failure!("commands.clone.tooManyBlocks", count, MAX_BLOCKS);
    }
    if !ctx.box_loaded(min, max) || !ctx.box_loaded(dest_min, dest_max) {
        return failure!("commands.generic.outOfWorld");
    }
    let overlap = min.cmple(dest_max).all() && dest_min.cmple(max).all();
    if overlap && clone_mode != CloneMode::Force {
        return failure!("commands.clone.noOverlap");
    }

    let keeps = |state: u32| match &mask {
        Mask::All => true,
        Mask::NonAir => state != *AIR,
        Mask::Matching(filter) => filter.matches(state),
    };
    // Read the whole source first: with `force` the destination may overlap it.
    let mut cloned = Vec::new();
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let state = block_at(ctx.world, (x, y, z)).expect("the box is loaded");
                if keeps(state) {
                    cloned.push((dest_min + (IVec3::new(x, y, z) - min), state));
                }
            }
        }
    }
    if cloned.is_empty() {
        return failure!("commands.clone.failed");
    }
    let kept_at = |world: &World, pos: IVec3| {
        pos.cmpge(min).all()
            && pos.cmple(max).all()
            && block_at(world, (pos.x, pos.y, pos.z)).is_some_and(&keeps)
    };
    let mut actors = block_actors::in_box(ctx.world, min, max);
    actors.retain(|(pos, _)| kept_at(ctx.world, *pos));
    let sources: Vec<IVec3> = actors.iter().map(|(pos, _)| *pos).collect();
    for (pos, actor) in &mut actors {
        let y = pos.y;
        block_actors::move_pair(actor, |x, z| {
            // A saved chest can name any place: only one in the box is moved.
            let other = IVec3::new(x, y, z);
            kept_at(ctx.world, other).then(|| {
                let to = dest_min + (other - min);
                (to.x, to.z)
            })
        });
        *pos = dest_min + (*pos - min);
    }
    // Every cell is written before any block update runs: updating while
    // the source is half moved would pop attached blocks (a torch whose wall
    // moved first) that are also copied, duplicating their drops.
    let mut written = Vec::with_capacity(cloned.len() * 2);
    if clone_mode == CloneMode::Move {
        // The actors move: with the block still holding one, a jukebox would
        // drop the record that is also copied.
        for pos in sources {
            block_actors::take_away(ctx.world, pos);
        }
        for &(to, _) in &cloned {
            let from = min + (to - dest_min);
            if block_at(ctx.world, (from.x, from.y, from.z)) != Some(*AIR) {
                write_block(ctx.world, from, *AIR, false);
                written.push(from);
            }
        }
    }
    let pasted = block_actors::paste(ctx.world, &cloned, actors);
    written.extend(pasted.written);
    block_actors::send_pasted(ctx.world, &pasted.actors);
    for pos in written {
        world_changed(ctx.world, pos, true);
    }
    success!("commands.clone.success", cloned.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::args::assert_covers;
    use crate::command::exec::setblock::tests::{block, place, state};
    use crate::command::exec::test_support::Harness;

    #[test]
    fn enums_cover_the_captured_values() {
        assert_covers::<MaskMode>();
        assert_covers::<CloneMode>();
    }

    /// A 2×1×2 floor under the player at (3, 63, 3): stone, dirt / glass, air.
    fn floor(h: &mut Harness) {
        place(h, 3, 63, 3, "minecraft:stone");
        place(h, 3, 63, 4, "minecraft:dirt");
        place(h, 4, 63, 3, "minecraft:glass");
    }

    #[test]
    fn clones_a_floor_like_bds() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        floor(&mut h);
        place(&mut h, 9, 63, 9, "minecraft:oak_planks");
        assert_eq!(
            h.run(op, "/clone ~ ~-1 ~ ~1 ~-1 ~1 ~5 ~-1 ~5"),
            CommandOutput::success("commands.clone.success", vec!["4".into()])
        );
        assert_eq!(block(&mut h, 8, 63, 8), state("minecraft:stone"));
        assert_eq!(block(&mut h, 8, 63, 9), state("minecraft:dirt"));
        assert_eq!(block(&mut h, 9, 63, 8), state("minecraft:glass"));
        // `replace` copies the air too.
        assert_eq!(block(&mut h, 9, 63, 9), *AIR);
        // The source is untouched.
        assert_eq!(block(&mut h, 3, 63, 3), state("minecraft:stone"));
    }

    #[test]
    fn masked_filtered_and_move() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        floor(&mut h);
        place(&mut h, 9, 63, 9, "minecraft:oak_planks");
        assert_eq!(
            h.run(op, "/clone 3 63 3 4 63 4 8 63 8 masked"),
            CommandOutput::success("commands.clone.success", vec!["3".into()])
        );
        assert_eq!(block(&mut h, 9, 63, 9), state("minecraft:oak_planks"));

        assert_eq!(
            h.run(op, "/clone 3 63 3 4 63 4 3 70 3 filtered normal dirt"),
            CommandOutput::success("commands.clone.success", vec!["1".into()])
        );
        assert_eq!(block(&mut h, 3, 70, 4), state("minecraft:dirt"));
        assert_eq!(block(&mut h, 3, 70, 3), *AIR);
        assert_eq!(
            h.run(op, "/clone 3 63 3 4 63 4 3 71 3 filtered normal oak_planks"),
            CommandOutput::failure("commands.clone.failed", vec![])
        );

        assert_eq!(
            h.run(op, "/clone 3 63 3 4 63 4 3 60 3 replace move"),
            CommandOutput::success("commands.clone.success", vec!["4".into()])
        );
        assert_eq!(block(&mut h, 3, 60, 3), state("minecraft:stone"));
        assert_eq!(block(&mut h, 3, 63, 3), *AIR);
        assert_eq!(block(&mut h, 3, 63, 4), *AIR);
    }

    /// A standing torch moved with its stone: no cell is updated until every
    /// cell is written, so the torch never loses its support on the way and
    /// nothing drops (it used to pop once the stone left, and be copied too).
    #[test]
    fn move_keeps_attached_blocks_without_drops() {
        use crate::command::exec::setblock::tests::drops;
        use crate::registry::BlockRegistry;
        use unastar_data::blocks::StateValue;
        let torch_block = BlockRegistry::vanilla()
            .get_by_name("minecraft:torch")
            .unwrap();
        let torch = (torch_block.min_state_id..=torch_block.max_state_id)
            .find(|&id| {
                torch_block.state_value(id, "torch_facing_direction")
                    == Some(StateValue::Str("top"))
            })
            .unwrap();
        let mut h = Harness::new();
        let op = h.player("Op", true);
        place(&mut h, 10, 63, 10, "minecraft:stone");
        crate::server::game::blocks::set_block(h.world(), IVec3::new(10, 64, 10), torch, false);
        assert_eq!(block(&mut h, 10, 64, 10), torch);
        assert_eq!(
            h.run(op, "/clone 10 63 10 10 64 10 12 63 12 replace move"),
            CommandOutput::success("commands.clone.success", vec!["2".into()])
        );
        assert_eq!(block(&mut h, 12, 63, 12), state("minecraft:stone"));
        assert_eq!(block(&mut h, 12, 64, 12), torch);
        assert_eq!(block(&mut h, 10, 63, 10), *AIR);
        assert_eq!(block(&mut h, 10, 64, 10), *AIR);
        assert_eq!(drops(&mut h), []);
    }

    /// Puts `item` into slot 0 of the container at `pos`.
    fn fill_slot(h: &mut Harness, pos: IVec3, item: &str, count: u8) {
        let stack = crate::item::test_support::stack(item, count).into_slot();
        let filled = crate::server::game::command_set_container_slot(h.world(), pos, 0, stack);
        assert!(filled, "{pos}");
    }

    /// What the first slot of the container at `pos` holds.
    fn first_slot(h: &mut Harness, pos: IVec3) -> Option<(String, u8)> {
        let slots = crate::server::game::command_container_slots(h.world(), pos)?;
        let stack = slots.first().filter(|stack| !stack.is_empty())?;
        Some((stack.item_id().to_owned(), stack.count))
    }

    /// A clone has the contents of its chest and leaves the old one alone; a
    /// clone over a chest with something else in it replaces that; `move`
    /// leaves nothing behind and drops nothing.
    #[test]
    fn containers_are_cloned_with_their_contents() {
        use crate::command::exec::setblock::tests::drops;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let [from, to] = [IVec3::new(2, 63, 2), IVec3::new(2, 63, 8)];
        for pos in [from, to] {
            place(&mut h, pos.x, pos.y, pos.z, "minecraft:chest");
        }
        fill_slot(&mut h, from, "minecraft:diamond", 5);
        fill_slot(&mut h, to, "minecraft:dirt", 1);
        let diamonds = Some(("minecraft:diamond".to_owned(), 5));
        assert!(h.run(op, "/clone 2 63 2 2 63 2 2 63 8").is_success());
        assert_eq!(first_slot(&mut h, from), diamonds);
        assert_eq!(first_slot(&mut h, to), diamonds);
        // Two chests now, not one shown twice.
        fill_slot(&mut h, to, "minecraft:stone", 1);
        assert_eq!(first_slot(&mut h, from), diamonds);

        let moved = h.run(op, "/clone 2 63 2 2 63 2 5 63 5 replace move");
        assert!(moved.is_success());
        assert_eq!(first_slot(&mut h, IVec3::new(5, 63, 5)), diamonds);
        assert_eq!(block(&mut h, 2, 63, 2), *AIR);
        // An empty chest over a full one empties it, whichever way it faces.
        let chest = crate::registry::BlockRegistry::vanilla()
            .get_by_name("minecraft:chest")
            .unwrap();
        let west = unastar_data::blocks::StateValue::Str("west");
        let west = chest
            .with_state_value(chest.default_state_id, "minecraft:cardinal_direction", west)
            .unwrap();
        assert_ne!(west, chest.default_state_id);
        crate::server::game::blocks::set_block(h.world(), IVec3::new(2, 63, 2), west, false);
        assert!(h.run(op, "/clone 2 63 2 2 63 2 5 63 5").is_success());
        assert_eq!(first_slot(&mut h, IVec3::new(5, 63, 5)), None);
        assert_eq!(drops(&mut h), []);
    }

    /// Both halves of a double chest stay one chest where they go, also over
    /// another one; half of one is a single chest.
    #[test]
    fn double_chests_stay_together() {
        use crate::server::game::block_actors;
        use zuri_nbt::NBTTag;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let pair = |h: &mut Harness, pos: IVec3| {
            let actor = block_actors::read(h.world(), pos).expect("a chest");
            match (actor.0.get("pairx"), actor.0.get("pairz")) {
                (Some(NBTTag::Int(x)), Some(NBTTag::Int(z))) => Some((x.0, z.0)),
                _ => None,
            }
        };
        let halves = [IVec3::new(2, 63, 2), IVec3::new(3, 63, 2)];
        for (half, other) in [(halves[0], halves[1]), (halves[1], halves[0])] {
            place(&mut h, half.x, half.y, half.z, "minecraft:chest");
            fill_slot(&mut h, half, "minecraft:diamond", half.x as u8);
            let mut actor = block_actors::read(h.world(), half).unwrap();
            for (key, value) in [("pairx", other.x), ("pairz", other.z)] {
                actor.0.insert(key.into(), block_actors::int(value));
            }
            let lead = block_actors::byte(u8::from(half == halves[0]));
            actor.0.insert("pairlead".into(), lead);
            block_actors::paste(
                h.world(),
                &[(half, state("minecraft:chest"))],
                vec![(half, actor)],
            );
        }
        for _ in 0..2 {
            assert!(h.run(op, "/clone 2 63 2 3 63 2 6 63 7").is_success());
            assert_eq!(pair(&mut h, IVec3::new(6, 63, 7)), Some((7, 7)));
            assert_eq!(pair(&mut h, IVec3::new(7, 63, 7)), Some((6, 7)));
        }
        let right = first_slot(&mut h, IVec3::new(7, 63, 7));
        assert_eq!(right, Some(("minecraft:diamond".to_owned(), 3)));
        assert_eq!(
            pair(&mut h, halves[0]),
            Some((3, 2)),
            "the source is left alone"
        );
        assert!(h.run(op, "/clone 2 63 2 2 63 2 9 63 9").is_success());
        assert_eq!(pair(&mut h, IVec3::new(9, 63, 9)), None);
    }

    /// A jukebox moves with its record: none drops.
    #[test]
    fn a_moved_jukebox_keeps_its_only_record() {
        use crate::command::exec::setblock::tests::drops;
        use crate::server::game::block_actors;
        use std::collections::HashMap;
        use zuri_nbt::{NBTTag, tag};
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let at = IVec3::new(2, 63, 2);
        let record = crate::item::test_support::stack("minecraft:music_disc_cat", 1);
        let record = NBTTag::Compound(crate::block_entity::item_to_nbt(&record));
        let mut actor = block_actors::header("Jukebox", at);
        actor.extend(HashMap::from([("RecordItem".to_owned(), record.clone())]));
        block_actors::paste(
            h.world(),
            &[(at, state("minecraft:jukebox"))],
            vec![(at, tag::Compound(actor))],
        );
        assert!(
            h.run(op, "/clone 2 63 2 2 63 2 6 63 6 replace move")
                .is_success()
        );
        h.server.tick();
        assert_eq!(drops(&mut h), []);
        let moved = block_actors::read(h.world(), IVec3::new(6, 63, 6)).expect("the jukebox");
        assert_eq!(moved.0.get("RecordItem"), Some(&record));
    }

    #[test]
    fn overlap_limits_and_the_world_edge() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        floor(&mut h);
        assert_eq!(
            h.run(op, "/clone ~ ~ ~ ~1 ~1 ~1 ~1 ~ ~"),
            CommandOutput::failure("commands.clone.noOverlap", vec![])
        );
        assert_eq!(
            h.run(op, "/clone 3 63 3 4 63 4 4 63 4"),
            CommandOutput::failure("commands.clone.noOverlap", vec![])
        );
        assert_eq!(
            h.run(op, "/clone 3 63 3 4 63 4 4 63 4 replace force"),
            CommandOutput::success("commands.clone.success", vec!["4".into()])
        );
        assert_eq!(block(&mut h, 4, 63, 4), state("minecraft:stone"));
        assert_eq!(block(&mut h, 4, 63, 5), state("minecraft:dirt"));
        assert_eq!(
            h.run(op, "/clone 0 0 0 100 100 100 0 0 0"),
            CommandOutput::failure(
                "commands.clone.tooManyBlocks",
                vec!["1030301".into(), "524288".into()]
            )
        );
        assert_eq!(
            h.run(op, "/clone 3 63 3 4 63 4 15 63 15"),
            CommandOutput::failure("commands.generic.outOfWorld", vec![])
        );
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::Replay;

    #[test]
    fn clone_matches_the_bds_capture() {
        Replay::new().assert_segment("clone", &[]);
    }
}
