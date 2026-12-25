//! `/structure save|load|delete`: block structures by name.
//!
//! Measured on BDS 1.26.51 (command capture, `structure` segment):
//!
//! - names without a namespace get `mystructure:` (`s1` is
//!   `mystructure:s1`); save and delete answer the full name
//!   (`commands.structure.save.success`, `delete.success`, `notFound`), load
//!   the name as typed (`load.success [s1]`);
//! - a structure is at most 64 × 384 × 64 (`size.tooBig [64, 384, 64, x, y,
//!   z]`); a box below the world saves (as air);
//! - a load places every block of the box, air included, from `to` on:
//!   `mirror x` flips z, `mirror z` flips x, then the rotation turns the box
//!   clockwise (`90_degrees` maps (x, z) to (depth − 1 − z, x));
//!   `includeBlocks false` places none; a box below the world answers
//!   `y.tooLow [-64]`.
//!
//! Structures live in [`Structures`]; those saved in `disk` mode are saved
//! with the world as `structuretemplate_<name>` records in BDS's layout
//! (`crate::world::level_data`): `memory` saves are gone after a restart, as
//! on BDS.
//!
//! Block states and block actors turn with the box ([`turn`]). [INFERENCE] A
//! save keeps the block actors and the mobs, dropped items, orbs and falling blocks
//! in the box, and a load puts them back, as the `.mcstructure` format has room for and the lang describes; the
//! capture has neither. Integrity drops blocks at random from the seed, with a
//! random of our own.
//!
//! A structure can hold command blocks with their commands. Only an operator's
//! `/structure` or structure block puts one into the world.

mod template;
mod turn;
mod world;

use crate::command::prelude::*;
use bevy_ecs::prelude::Resource;
use std::collections::BTreeMap;

pub use template::StructureTemplate;
pub(crate) use turn::Turn;
pub(crate) use world::{Contents, Placement};

/// The largest structure (blocks per axis).
pub(crate) const MAX_SIZE: IVec3 = IVec3::new(64, 384, 64);

/// Saved structures by full name (`mystructure:s1`).
#[derive(Resource, Debug, Clone, Default)]
pub struct Structures {
    pub templates: BTreeMap<String, StructureTemplate>,
}

/// `mystructure:` unless the name has a namespace.
fn full_name(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("mystructure:{name}")
    }
}

arg_enum! {
    /// Captured `StructureSaveMode`.
    pub enum SaveMode in "StructureSaveMode" {
        Disk = "disk",
        Memory = "memory",
    }
}

arg_enum! {
    /// Captured `Rotation`.
    pub enum Rotation in "Rotation" {
        R0 = "0_degrees",
        R90 = "90_degrees",
        R180 = "180_degrees",
        R270 = "270_degrees",
    }
}

arg_enum! {
    /// Captured `Mirror`.
    pub enum Mirror in "Mirror" {
        X = "x",
        Z = "z",
        None = "none",
        Xz = "xz",
    }
}

arg_enum! {
    /// Captured `StructureAnimationMode`.
    pub enum AnimationMode in "StructureAnimationMode" {
        BlockByBlock = "block_by_block",
        LayerByLayer = "layer_by_layer",
    }
}

overloads! {
    pub enum StructureArgs for "structure" {
        0 => Save {
            action: EnumValue,
            name: Text,
            from: BlockPosition,
            to: BlockPosition,
            save_mode: Option<SaveMode> = "saveMode",
        },
        1 => SaveWith {
            action: EnumValue,
            name: Text,
            from: BlockPosition,
            to: BlockPosition,
            include_entities: Option<bool> = "includeEntities",
            save_mode: Option<SaveMode> = "saveMode",
            include_blocks: Option<bool> = "includeBlocks",
        },
        2 => Delete { action: EnumValue, name: Text },
        3 => Load {
            action: EnumValue,
            name: Text,
            to: BlockPosition,
            rotation: Option<Rotation>,
            mirror: Option<Mirror>,
            include_entities: Option<bool> = "includeEntities",
            include_blocks: Option<bool> = "includeBlocks",
            waterlogged: Option<bool>,
            integrity: Option<f32>,
            seed: Option<Text>,
        },
        4 => LoadAnimated {
            action: EnumValue,
            name: Text,
            to: BlockPosition,
            rotation: Option<Rotation>,
            mirror: Option<Mirror>,
            animation: Option<AnimationMode> = "animationMode",
            animation_seconds: Option<f32> = "animationSeconds",
            include_entities: Option<bool> = "includeEntities",
            include_blocks: Option<bool> = "includeBlocks",
            waterlogged: Option<bool>,
            integrity: Option<f32>,
            seed: Option<Text>,
        },
    }
}

impl Turn {
    fn typed(rotation: Option<Rotation>, mirror: Option<Mirror>) -> Self {
        let quarter_turns = match rotation {
            None | Some(Rotation::R0) => 0,
            Some(Rotation::R90) => 1,
            Some(Rotation::R180) => 2,
            Some(Rotation::R270) => 3,
        };
        Self::new(
            quarter_turns,
            matches!(mirror, Some(Mirror::X | Mirror::Xz)),
            matches!(mirror, Some(Mirror::Z | Mirror::Xz)),
        )
    }
}

fn contents(include_blocks: Option<bool>, include_entities: Option<bool>) -> Contents {
    Contents {
        blocks: include_blocks.unwrap_or(true),
        actors: include_entities.unwrap_or(true),
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: StructureArgs) -> CommandResult {
    match args {
        StructureArgs::Save {
            name,
            from,
            to,
            save_mode,
            ..
        } => save(ctx, &name, (from, to), save_mode, contents(None, None)),
        StructureArgs::SaveWith {
            name,
            from,
            to,
            save_mode,
            include_entities,
            include_blocks,
            ..
        } => save(
            ctx,
            &name,
            (from, to),
            save_mode,
            contents(include_blocks, include_entities),
        ),
        StructureArgs::Delete { name, .. } => {
            let full = full_name(&name);
            let removed = ctx
                .world
                .get_resource_or_insert_with(Structures::default)
                .templates
                .remove(&full);
            match removed {
                Some(_) => success!("commands.structure.delete.success", full),
                None => failure!("commands.structure.notFound", full),
            }
        }
        StructureArgs::Load {
            name,
            to,
            rotation,
            mirror,
            include_entities,
            include_blocks,
            integrity,
            seed,
            ..
        } => load(
            ctx,
            &name,
            to,
            Placement {
                turn: Turn::typed(rotation, mirror),
                contents: contents(include_blocks, include_entities),
                integrity: integrity.unwrap_or(100.0),
                seed: seed_value(seed.as_deref()),
            },
        ),
        StructureArgs::LoadAnimated {
            name,
            to,
            rotation,
            mirror,
            animation_seconds,
            include_entities,
            include_blocks,
            integrity,
            seed,
            ..
        } => {
            if animation_seconds.is_some_and(|s| s < 0.0) {
                return failure!("commands.structure.invalid.animationTime");
            }
            // The animation is not played: the structure appears at once.
            load(
                ctx,
                &name,
                to,
                Placement {
                    turn: Turn::typed(rotation, mirror),
                    contents: contents(include_blocks, include_entities),
                    integrity: integrity.unwrap_or(100.0),
                    seed: seed_value(seed.as_deref()),
                },
            )
        }
    }
}

fn save(
    ctx: &mut CommandContext<'_>,
    name: &str,
    (from, to): (BlockPosition, BlockPosition),
    mode: Option<SaveMode>,
    contents: Contents,
) -> CommandResult {
    let (from, to) = (ctx.block_position(Some(from)), ctx.block_position(Some(to)));
    let min = from.min(to);
    // In i64: corners from the command line can be far apart.
    let size = (from.as_i64vec3().max(to.as_i64vec3()) - min.as_i64vec3()) + glam::I64Vec3::ONE;
    if size.cmpgt(MAX_SIZE.as_i64vec3()).any() {
        return failure!(
            "commands.structure.size.tooBig",
            MAX_SIZE.x,
            MAX_SIZE.y,
            MAX_SIZE.z,
            size.x,
            size.y,
            size.z
        );
    }
    let to_disk = mode == Some(SaveMode::Disk);
    let full = save_box(ctx.world, name, min, size.as_ivec3(), contents, to_disk);
    success!("commands.structure.save.success", full)
}

/// Saves the box of `size` (at most [`MAX_SIZE`]) from `min` on as the
/// structure `name`, with the world when `to_disk`. Returns its full name.
pub(crate) fn save_box(
    world: &mut World,
    name: &str,
    min: IVec3,
    size: IVec3,
    contents: Contents,
    to_disk: bool,
) -> String {
    let mut template = world::capture(world, min, size, contents);
    template.disk = to_disk;
    let full = full_name(name);
    world
        .get_resource_or_insert_with(Structures::default)
        .templates
        .insert(full.clone(), template);
    full
}

/// Loads the structure `name` with its lowest corner at `origin`; whether
/// there is one.
pub(crate) fn load_at(world: &mut World, name: &str, origin: IVec3, placement: &Placement) -> bool {
    let Some(template) = template(world, &full_name(name)) else {
        return false;
    };
    world::place(world, &template, origin, placement);
    true
}

fn template(world: &World, full_name: &str) -> Option<StructureTemplate> {
    let structures = world.get_resource::<Structures>()?;
    structures.templates.get(full_name).cloned()
}

fn load(
    ctx: &mut CommandContext<'_>,
    name: &str,
    to: BlockPosition,
    placement: Placement,
) -> CommandResult {
    let full = full_name(name);
    let Some(template) = template(ctx.world, &full) else {
        return failure!("commands.structure.notFound", full);
    };
    if !(0.0..=100.0).contains(&placement.integrity) {
        return failure!("commands.structure.invalid.integrity");
    }
    let origin = ctx.block_position(Some(to));
    let build = crate::dimension::build_range(ctx.world);
    let (bottom, top) = (build.start, build.end);
    if origin.y < bottom {
        return failure!("commands.structure.y.tooLow", bottom);
    }
    if origin.y.saturating_add(template.size.y) > top {
        return failure!("commands.structure.y.tooHigh", top - template.size.y);
    }
    world::place(ctx.world, &template, origin, &placement);
    success!("commands.structure.load.success", name)
}

/// The integrity seed: a number as written, any other text hashed.
fn seed_value(seed: Option<&str>) -> u64 {
    match seed {
        None | Some("") => 0,
        Some(text) => text.parse::<i64>().map_or_else(
            |_| {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                text.hash(&mut hasher);
                hasher.finish()
            },
            |n| n as u64,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::args::assert_covers;
    use crate::command::exec::setblock::tests::{block, place};
    use crate::command::exec::test_support::Harness;
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    use crate::server::game::blocks::{layer_at, set_block};

    #[test]
    fn enums_cover_the_captured_values() {
        assert_covers::<SaveMode>();
        assert_covers::<Rotation>();
        assert_covers::<Mirror>();
        assert_covers::<AnimationMode>();
    }

    /// `name` with these states.
    fn state(name: &str, states: &[(&str, StateValue)]) -> u32 {
        let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
        states
            .iter()
            .fold(entry.default_state_id, |state, (name, value)| {
                entry.with_state_value(state, name, *value).unwrap()
            })
    }

    /// Stairs, a chest with something in it and water: turned a quarter, each
    /// is where the box puts it and faces the way the box does.
    #[test]
    fn blocks_actors_and_water_turn_with_the_box() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let facing = |name, side| {
            state(
                name,
                &[("minecraft:cardinal_direction", StateValue::Str(side))],
            )
        };
        let stairs = |side| {
            state(
                "minecraft:oak_stairs",
                &[("weirdo_direction", StateValue::Int(side))],
            )
        };
        set_block(h.world(), IVec3::new(1, 70, 1), stairs(0), false);
        set_block(
            h.world(),
            IVec3::new(2, 70, 1),
            facing("minecraft:chest", "north"),
            false,
        );
        let water = state("minecraft:water", &[]);
        crate::server::game::blocks::store_layer(h.world(), IVec3::new(1, 70, 1), water);
        let diamonds = crate::item::test_support::stack("minecraft:diamond", 5).into_slot();
        let chest = IVec3::new(2, 70, 1);
        assert!(crate::server::game::command_set_container_slot(
            h.world(),
            chest,
            3,
            diamonds
        ));

        assert!(h.run(op, "/structure save s 1 70 1 2 70 1").is_success());
        // Through its record, as a world that is saved and loaded has it.
        let registry = BlockRegistry::vanilla();
        let mut structures = h.world().resource_mut::<Structures>();
        let saved = structures.templates.get_mut("mystructure:s").unwrap();
        let read = StructureTemplate::from_stored(&saved.to_stored(registry), registry).unwrap();
        assert_eq!(
            (&read.blocks, &read.liquids),
            (&saved.blocks, &saved.liquids)
        );
        assert_eq!(read.place_data, saved.place_data);
        *saved = read;

        assert!(
            h.run(op, "/structure load s 5 70 5 90_degrees")
                .is_success()
        );
        // East is south now, north east.
        assert_eq!(block(&mut h, 5, 70, 5), stairs(2));
        assert_eq!(block(&mut h, 5, 70, 6), facing("minecraft:chest", "east"));
        assert_eq!(layer_at(h.world(), IVec3::new(5, 70, 5)), Some(water));
        let there = IVec3::new(5, 70, 6);
        let slots = crate::server::game::command_container_slots(h.world(), there).unwrap();
        assert_eq!(
            (slots[3].item_id(), slots[3].count),
            ("minecraft:diamond", 5)
        );

        // Mirror `x` turns north to south; without blocks nothing is placed.
        assert!(
            h.run(op, "/structure load s 8 70 8 0_degrees x")
                .is_success()
        );
        assert_eq!(block(&mut h, 9, 70, 8), facing("minecraft:chest", "south"));
        assert!(
            h.run(op, "/structure load s 8 72 8 0_degrees none true false")
                .is_success()
        );
        assert_eq!(block(&mut h, 9, 72, 8), state("minecraft:air", &[]));
    }

    /// Mobs in the box are kept and put back as new mobs, turned with it, and
    /// only when asked for.
    #[test]
    fn mobs_are_saved_and_loaded() {
        use crate::entity::components::transform::Position;
        use crate::entity::mob::MobKind;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        assert!(h.run(op, "/summon cow 1 70 2").is_success());
        assert!(h.run(op, "/summon pig 9 70 9").is_success());
        assert!(h.run(op, "/structure save herd 0 70 0 3 72 3").is_success());
        let cows = |h: &mut Harness| -> Vec<DVec3> {
            let world = h.world();
            let mut mobs = world.query::<(&Position, &MobKind)>();
            let mut at: Vec<DVec3> = mobs
                .iter(world)
                .filter(|(_, kind)| &*kind.0.identifier == "minecraft:cow")
                .map(|(position, _)| position.0)
                .collect();
            at.sort_by(|a, b| a.x.total_cmp(&b.x));
            at
        };
        let first = cows(&mut h)[0];
        assert!(
            h.run(op, "/structure load herd 8 70 0 180_degrees none false")
                .is_success()
        );
        assert_eq!(cows(&mut h), [first]);
        assert!(
            h.run(op, "/structure load herd 8 70 0 180_degrees")
                .is_success()
        );
        let both = cows(&mut h);
        assert_eq!(both.len(), 2);
        let want = DVec3::new(12.0 - first.x, first.y, 4.0 - first.z);
        assert!(both[1].distance(want) < 1e-3, "{both:?}, want {want}");
    }

    /// Items and orbs in the box are kept with it: a load makes new ones and
    /// leaves those that lie there alone.
    #[test]
    fn items_and_orbs_are_saved_and_loaded() {
        use crate::entity::components::transform::Position;
        use crate::entity::components::{ItemEntityStack, RuntimeId};
        use crate::entity::spawn_item_drop;
        use crate::entity::xp_orb::{XpOrb, spawn_orb};
        use crate::item::test_support::stack;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let at = DVec3::new(1.5, 70.0, 2.25);
        spawn_item_drop(h.world(), at, stack("minecraft:diamond", 5), None).unwrap();
        spawn_orb(h.world(), at, 7);
        assert!(h.run(op, "/structure save loot 0 70 0 3 72 3").is_success());
        assert!(
            h.run(op, "/structure load loot 8 70 8 180_degrees")
                .is_success()
        );
        let world = h.world();
        let mut items = world.query::<(&ItemEntityStack, &Position, &RuntimeId)>();
        let mut items: Vec<_> = items
            .iter(world)
            .map(|(stack, at, id)| (stack.0.item_id().to_owned(), stack.0.count, at.0, id.0))
            .collect();
        items.sort_by(|a, b| a.2.x.total_cmp(&b.2.x));
        assert_eq!(items.len(), 2);
        for item in &items {
            assert_eq!((item.0.as_str(), item.1), ("minecraft:diamond", 5));
        }
        assert_eq!(items[0].2, at);
        let want = DVec3::new(12.0 - at.x, at.y, 12.0 - at.z);
        assert!(items[1].2.distance(want) < 1e-3, "{items:?}, want {want}");
        assert_ne!(items[0].3, items[1].3, "a new actor");
        let mut orbs = world.query::<&XpOrb>();
        assert!(orbs.iter(world).map(|orb| orb.value).eq([7, 7]));
    }

    /// The edge of the numbers is far from everything loaded.
    #[test]
    fn far_corners_place_nothing() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        place(&mut h, 1, 70, 1, "minecraft:stone");
        let edge = i32::MAX;
        assert!(h.run(op, "/structure save s 1 70 1 2 71 2").is_success());
        h.run(
            op,
            &format!("/structure save far {edge} 70 {edge} {edge} 70 {edge}"),
        );
        h.run(op, &format!("/structure load s {edge} 70 {edge}"));
        h.run(op, &format!("/structure load s -{edge} 70 -{edge}"));
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::{Replay, assert_same_packets, segment};
    use crate::registry::block::BlockNetworkIds;
    use crate::server::game::blocks::block_at;
    use jolyne::valentine::McpePacketData;

    #[test]
    fn structure_matches_the_bds_capture() {
        Replay::new().assert_segment("structure", &[]);
    }

    /// A load sends the blocks that changed and then every block of the box
    /// again, air too, in BDS's order and with its flags.
    #[test]
    fn loads_send_the_blocks_bds_sends() {
        let mut replay = Replay::new();
        replay.h.view_chunk(replay.player);
        let steps = replay.segment_in_ticks("structure");
        assert_same_packets(&steps, &["UpdateSubChunkBlocksPacket"], &[]);
        let batches = steps
            .iter()
            .map(|step| step.sent_named("UpdateSubChunkBlocksPacket").len())
            .sum::<usize>();
        assert_eq!(batches, 5);
    }

    /// Every block BDS placed for a load (its first `UpdateSubChunkBlocks`,
    /// flags 2) is the block unastar's world holds after the same load.
    #[test]
    fn loads_place_the_blocks_bds_placed() {
        let mut replay = Replay::new();
        let mut compared = 0;
        for captured in segment("structure") {
            replay.step(&captured.command);
            let placed: Vec<((i32, i32, i32), u32)> = captured
                .named("UpdateSubChunkBlocksPacket")
                .into_iter()
                .filter_map(|p| match p {
                    McpePacketData::UpdateSubChunkBlocksPacket(p) => Some(p),
                    _ => None,
                })
                .flat_map(|p| p.blocks_changed.blocks_changed_standards.clone())
                .filter(|b| b.update_flags == 2)
                .map(|b| ((b.pos.x, b.pos.y, b.pos.z), b.runtime_id))
                .collect();
            for (pos, network_id) in placed {
                let ours = block_at(replay.h.world(), pos).expect("a loaded block");
                assert_eq!(
                    BlockNetworkIds::Hashed.to_wire(ours),
                    network_id,
                    "{} at {pos:?}",
                    captured.command
                );
                compared += 1;
            }
        }
        assert!(compared >= 20, "{compared} blocks compared");
    }
}
