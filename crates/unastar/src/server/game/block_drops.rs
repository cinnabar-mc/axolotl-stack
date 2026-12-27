//! Items dropped by broken blocks.
//!
//! BDS 1.26.51 ships no loot tables for most blocks (their drops are built
//! into the server); unastar expresses them as the `blocks/*` loot tables of
//! `unastar-data` (`data/overrides/loot_tables/blocks.json`, written by
//! `tools/block_drop_tables.py` from the BDS drop sweep, for the blocks that
//! differ from the rules below). Resolution order for a broken block:
//!
//! 1. A block that requires the correct tool drops nothing without it
//!    (`requiresCorrectToolForDrops`, [`super::mining::can_harvest`]).
//! 2. `blocks/<name>` loot table if one exists. It covers both halves of a
//!    two-block plant: each half of tall grass rolls for itself.
//! 3. Otherwise the block's own item, and nothing from the upper half of a
//!    two-block structure (`upper_block_bit` set: doors, tall flowers).
//!
//! A block that pops off, or that water, a piston or an explosion breaks,
//! skips rule 1.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;
use unastar_rules::ids::Enchantment;

use super::items::{saved_stack, world_stack};
use super::loot::LootContext;
use super::mining::can_harvest;
use super::types::{BlockRegistryResource, ItemRegistryResource};
use crate::entity::components::PhysicsBody;
use crate::entity::systems::BlockSource;
use crate::entity::{EntityRandom, spawn_item_drop};
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::registry::block::BlockId;
use crate::registry::block::StateValue;
use crate::registry::tables::Tables;
use crate::world::rules::GameRules;
use unastar_rules::loot::{LootDrop, roll};

/// Spawn `stack` as an item popping out of the block at `pos`: the item's
/// centre lands within ±0.25 of the block centre (dragonfly
/// `world.dropItem`-style scatter).
pub(crate) fn pop_resource(world: &mut World, pos: IVec3, stack: ItemStack) -> Option<Entity> {
    let offset = {
        let mut rng = world.get_resource_or_init::<EntityRandom>();
        DVec3::new(
            rng.0.gen_range(-0.25..0.25),
            rng.0.gen_range(-0.25..0.25),
            rng.0.gen_range(-0.25..0.25),
        )
    };
    let centre = pos.as_dvec3() + DVec3::splat(0.5) + offset;
    let feet = centre - DVec3::new(0.0, PhysicsBody::ITEM.height / 2.0, 0.0);
    spawn_item_drop(world, feet, stack, None)
}

/// Whether blocks that break drop anything: the `doTileDrops` game rule.
/// `/loot … mine` rolls [`block_drops`] with the rule off too, as on BDS, and
/// a container's contents are no drops of its block.
pub(crate) fn tile_drops(world: &World) -> bool {
    world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.do_tile_drops)
}

/// Item stacks breaking `block_runtime_id` with `tool` yields.
pub(crate) fn block_drops(
    world: &mut World,
    block_runtime_id: u32,
    tool: Option<&ItemStack>,
) -> Vec<ItemStack> {
    resolve_drops(world, block_runtime_id, tool, true)
}

/// What a block that can no longer stay drops when a block update pops it:
/// its drops by hand, without the correct-tool requirement (BDS 1.26.51: a
/// popped grindstone, which needs a pickaxe when mined, drops itself;
/// `measured/block_updates/support.json`). Nothing without [`tile_drops`].
pub(crate) fn popped_drops(world: &mut World, block_runtime_id: u32) -> Vec<ItemStack> {
    if !tile_drops(world) {
        return Vec::new();
    }
    resolve_drops(world, block_runtime_id, None, false)
}

/// What a block that lost its hold drops: what it drops when it pops, but for a
/// chorus flower, of which BDS 1.26.51 leaves nothing
/// (`measured/block_updates/support.json`), though a hand or a piston breaks it
/// into its item.
pub(crate) fn unheld_drops(world: &mut World, block_runtime_id: u32) -> Vec<ItemStack> {
    if is_block(world, block_runtime_id, BlockId::CHORUS_FLOWER) {
        return Vec::new();
    }
    popped_drops(world, block_runtime_id)
}

/// What a block that water breaks drops: what it drops when it loses its hold,
/// but for a snow layer and a straw bed, of which BDS 1.26.51 leaves nothing
/// (`measured/liquids/blocks.json`; a piston breaking one gives its snowball,
/// `measured/pistons/pistons_blocks.json`).
pub(crate) fn washed_drops(world: &mut World, block_runtime_id: u32) -> Vec<ItemStack> {
    if [BlockId::SNOW_LAYER, BlockId::STRAW_BED]
        .into_iter()
        .any(|block| is_block(world, block_runtime_id, block))
    {
        return Vec::new();
    }
    unheld_drops(world, block_runtime_id)
}

fn is_block(world: &World, state: u32, block: BlockId) -> bool {
    world
        .get_resource::<BlockRegistryResource>()
        .is_some_and(|registry| registry.0.is(state, block))
}

fn resolve_drops(
    world: &mut World,
    block_runtime_id: u32,
    tool: Option<&ItemStack>,
    needs_correct_tool: bool,
) -> Vec<ItemStack> {
    let Some(registry) = world
        .get_resource::<BlockRegistryResource>()
        .map(|r| r.0.clone())
    else {
        return Vec::new();
    };
    let Some(block) = registry.get_by_runtime_id(block_runtime_id) else {
        return Vec::new();
    };
    if needs_correct_tool && !can_harvest(block, tool) {
        return Vec::new();
    }
    let name = block
        .string_id
        .strip_prefix("minecraft:")
        .unwrap_or(&block.string_id);
    // A block of a pack names its table, or drops itself.
    let own = unastar_data::added::of(block_runtime_id)
        .and_then(|block| block.facts(block_runtime_id).loot.as_deref());
    let tables = Tables::of(world);
    let table = match own {
        Some(own) => tables.loot_table(own),
        None => tables.loot_table(&format!("blocks/{name}")),
    };
    let upper = block.state_value(block_runtime_id, "upper_block_bit") == Some(StateValue::Byte(1));
    let Some(table) = table else {
        if upper {
            return Vec::new();
        }
        // One whose pack is gone leaves its item, which works again with the pack.
        let gone = unastar_data::added::of(block_runtime_id).is_some_and(|b| b.is_placeholder);
        let itself = if gone { saved_stack } else { world_stack };
        return itself(world, &block.string_id, 1).into_iter().collect();
    };
    let ctx = LootContext {
        tool,
        block: Some((block, block_runtime_id)),
        ..LootContext::default()
    };
    let rolled = {
        let tables = Tables::of(world);
        let mut rng = world.get_resource_or_init::<EntityRandom>();
        roll(tables.loot, table, &ctx, &mut rng.0)
    };
    match rolled {
        Ok(drops) => loot_stacks(world, drops)
            .into_iter()
            .map(|stack| describe_state(&registry, stack))
            .collect(),
        Err(error) => {
            warn!(table = table.name, %error, "Block loot table cannot be evaluated");
            Vec::new()
        }
    }
}

/// A block item's data value in a block table is the state its stack
/// describes, as the value of the block's only property: a silk-touched
/// mushroom block (14) describes the cap on every side, sheared glow lichen
/// (63) every face, where `/give`'s stacks describe the first state. The
/// stack itself carries data 0, as BDS's block stacks do (`/give`), and so
/// joins others of its item. Items that are no block items (beds) keep their
/// data value.
fn describe_state(registry: &BlockRegistry, stack: ItemStack) -> ItemStack {
    if stack.damage == 0 {
        return stack;
    }
    let described = unastar_data::item_blocks::item_blocks()
        .get(stack.item_id())
        .flatten()
        .and_then(|item| registry.get_by_name(&item.block))
        .and_then(|block| {
            let [property] = block.data.properties else {
                return None;
            };
            let value = StateValue::Int(i32::from(stack.damage));
            block.with_state_value(block.default_state_id, property.name, value)
        })
        .and_then(|state| i32::try_from(state).ok());
    match described {
        Some(state) => stack.with_damage(0).with_runtime_id(state),
        None => stack,
    }
}

/// Item stacks for rolled loot, oversized counts split into full stacks. A
/// legacy name and aux the measured identities alias to another item drops
/// that item: the wither skeleton's `minecraft:skull` with data 1 drops a
/// `minecraft:wither_skeleton_skull` with data 0 (BDS 1.26.51: 19 skulls in
/// 800 `/loot spawn … kill` rolls, every one of them so), and the
/// squid's and the fishing junk's `minecraft:dye` with data 0 ink sacs.
pub(crate) fn loot_stacks(world: &World, drops: Vec<LootDrop>) -> Vec<ItemStack> {
    let mut stacks = Vec::new();
    for drop in drops {
        if let Some(destination) = &drop.explorer_map {
            stacks.extend(super::maps::explorer_map(world, destination));
            continue;
        }
        let (item_id, data) =
            match unastar_data::item_identity::input_alias(&drop.item_id, Some(drop.data)) {
                Some(alias) => (alias.name.to_owned(), alias.data.unwrap_or(0)),
                _ => (drop.item_id.clone(), drop.data),
            };
        let Some(template) = world_stack(world, &item_id, 1) else {
            warn!(item = item_id, "Loot item is not in the item registry");
            continue;
        };
        let mut template = template.with_damage(data);
        if let Some(nbt) = &drop.nbt {
            template = template.with_raw_nbt(Some(bytes::Bytes::from(nbt.clone())));
        }
        if let Some(items) = world.get_resource::<ItemRegistryResource>() {
            template = super::loot::dress(template, &drop, &items.0);
        }
        let mut left = drop.count;
        while left > 0 {
            let take = left.min(u32::from(template.max_stack_size()));
            let mut stack = template.clone();
            stack.count = take as u8;
            stacks.push(stack);
            left -= take;
        }
    }
    stacks
}

/// The experience a survival break of a block drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockExperience {
    /// The total's range, inclusive.
    pub min: u32,
    pub max: u32,
    /// Silk Touch does not stop it.
    pub with_silk_touch: bool,
    /// Only a hoe gets it.
    pub needs_hoe: bool,
}

/// The experience a survival break of `block` drops. Measured on BDS
/// 1.26.51 (`block_drops/testdata/bds-block-experience.json`): 30 breaks of
/// each block with an Efficiency V netherite pickaxe and one with Silk Touch
/// (`tools/bds-sweep/scripts/ore-xp.txt`), and six with a netherite hoe, a
/// wooden pickaxe on diamond ore and the hand on coal ore
/// (`scripts/ore-xp-2.txt`). Iron, copper and gold ores drop none.
pub(crate) fn block_experience(block: &str) -> Option<BlockExperience> {
    let range = |min, max| BlockExperience {
        min,
        max,
        with_silk_touch: false,
        needs_hoe: false,
    };
    Some(match block {
        "minecraft:coal_ore" | "minecraft:deepslate_coal_ore" => range(0, 2),
        "minecraft:diamond_ore"
        | "minecraft:deepslate_diamond_ore"
        | "minecraft:emerald_ore"
        | "minecraft:deepslate_emerald_ore" => range(3, 7),
        "minecraft:lapis_ore" | "minecraft:deepslate_lapis_ore" | "minecraft:quartz_ore" => {
            range(2, 5)
        }
        "minecraft:redstone_ore"
        | "minecraft:deepslate_redstone_ore"
        | "minecraft:lit_redstone_ore"
        | "minecraft:lit_deepslate_redstone_ore" => range(1, 4),
        "minecraft:nether_gold_ore" => range(0, 1),
        "minecraft:sculk" => range(1, 1),
        // 5 with a hoe, none with a pickaxe.
        "minecraft:sculk_catalyst"
        | "minecraft:sculk_shrieker"
        | "minecraft:sculk_sensor"
        | "minecraft:calibrated_sculk_sensor" => BlockExperience {
            needs_hoe: true,
            ..range(5, 5)
        },
        // 15-42 in 31 breaks, Silk Touch included; how the total spreads
        // between them is not measured (two rolls of 0-14, as the public
        // formula has it).
        "minecraft:mob_spawner" => BlockExperience {
            with_silk_touch: true,
            ..range(15, 43)
        },
        _ => return None,
    })
}

/// The experience breaking `state` of `block` with `tool` drops, if any.
pub(crate) fn experience_drop(
    block: &crate::registry::block::BlockEntry,
    state: u32,
    tool: Option<&ItemStack>,
) -> Option<BlockExperience> {
    let experience =
        block_experience(&block.string_id).or_else(|| heart_experience(block, state))?;
    let silk_touch = tool.is_some_and(|tool| tool.enchantment_level(Enchantment::SilkTouch) > 0);
    let hoe = tool
        .and_then(ItemStack::item)
        .is_some_and(|entry| entry.has_tag("minecraft:is_hoe"));
    let drops = (!silk_touch || experience.with_silk_touch)
        && (!experience.needs_hoe || hoe)
        && can_harvest(block, tool);
    drops.then_some(experience)
}

/// The experience of a creaking heart that the world grew, `state` of `block`: 20 to 24
/// (Minecraft Wiki, "Creaking Heart"). One a player placed gives none.
fn heart_experience(
    block: &crate::registry::block::BlockEntry,
    state: u32,
) -> Option<BlockExperience> {
    let grown = block.block_id() == BlockId::CREAKING_HEART
        && block.state_value(state, "natural") == Some(StateValue::Byte(1));
    grown.then_some(BlockExperience {
        min: 20,
        max: 24,
        with_silk_touch: false,
        needs_hoe: false,
    })
}

/// The experience orbs a survival player's break of `block_runtime_id` at
/// `pos` with `tool` drops (see [`block_experience`]); none when the tool
/// cannot harvest the block (a wooden pickaxe on diamond ore, the hand on
/// coal ore). As BDS 1.26.51 drops them: split into the native
/// orb sizes, every orb added at the block's corner moved 0.125 toward -x,
/// with no x velocity, y uniform in [0, 0.4) and z in [-0.2, 0.2). Nothing
/// without [`tile_drops`].
pub(crate) fn drop_block_experience(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    tool: Option<&ItemStack>,
) {
    drop_experience(world, pos, block_runtime_id, |block| {
        experience_drop(block, block_runtime_id, tool)
    });
}

/// [`drop_block_experience`] of a block that an explosion or a command's
/// `destroy` took, which need no tool: BDS 1.26.51's diamond ore gave orbs
/// under `/setblock ... destroy` and in a TNT blast, three times of three each,
/// with doTileDrops on (`measured/block_updates/tile_drops.json`). What gives
/// experience to a hoe only gives none.
pub(crate) fn drop_destroyed_experience(world: &mut World, pos: IVec3, block_runtime_id: u32) {
    drop_experience(world, pos, block_runtime_id, |block| {
        block_experience(&block.string_id)
            .or_else(|| heart_experience(block, block_runtime_id))
            .filter(|experience| !experience.needs_hoe)
    });
}

/// Drop the experience `of` finds in the block `block_runtime_id` at `pos`.
fn drop_experience(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    of: impl FnOnce(&crate::registry::block::BlockEntry) -> Option<BlockExperience>,
) {
    if !tile_drops(world) {
        return;
    }
    let Some(registry) = world
        .get_resource::<BlockRegistryResource>()
        .map(|r| r.0.clone())
    else {
        return;
    };
    let Some(block) = registry.get_by_runtime_id(block_runtime_id) else {
        return;
    };
    let Some(experience) = of(block) else {
        return;
    };
    let amount = {
        let rng = &mut world
            .get_resource_or_init::<crate::entity::EntityRandom>()
            .0;
        if block.block_id() == BlockId::MOB_SPAWNER {
            experience.min + rng.gen_range(0..=14) + rng.gen_range(0..=14)
        } else {
            rng.gen_range(experience.min..=experience.max)
        }
    };
    let at = pos.as_dvec3() - DVec3::new(0.125, 0.0, 0.0);
    for value in crate::entity::xp_orb::orb_values(amount).collect::<Vec<_>>() {
        let orb = crate::entity::xp_orb::spawn_orb(world, at, value);
        let velocity = {
            let rng = &mut world
                .get_resource_or_init::<crate::entity::EntityRandom>()
                .0;
            DVec3::new(0.0, rng.gen_range(0.0..0.4), rng.gen_range(-0.2..0.2))
        };
        if let Some(mut current) = world.get_mut::<crate::entity::components::Velocity>(orb) {
            current.0 = velocity;
        }
    }
}

/// Drop what breaking `block_runtime_id` at `pos` with `tool` yields: nothing
/// without [`tile_drops`].
pub(crate) fn drop_block_items(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    tool: Option<&ItemStack>,
) {
    drop_block_items_as(world, pos, block_runtime_id, tool, None);
}

/// [`drop_block_items`], the block's own item dropping as `own`: a banner as
/// the banner its actor was ([`super::utility::breaking`]).
pub(crate) fn drop_block_items_as(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    tool: Option<&ItemStack>,
    own: Option<&ItemStack>,
) {
    if !tile_drops(world) {
        return;
    }
    let drops = block_drops(world, block_runtime_id, tool);
    // A decorated pot shatters into its sherds.
    let sherds = own.and_then(|own| super::utility::shattered(world, &drops, own));
    // The bricks of a plain pot are its shards.
    let shattered = drops
        .first()
        .is_some_and(|stack| stack.item_id() == crate::item::pottery::BRICK);
    for stack in sherds.unwrap_or(drops) {
        pop_resource(world, pos, as_own(stack, own));
    }
    break_sound(world, pos, block_runtime_id, shattered);
}

/// What is heard of some blocks as they break and drop, besides the particles that every
/// block has: recorded from BDS 1.26.51 for a pot that stays whole and for frog spawn.
/// That a pot in sherds has the other sound of its kind is provisional.
fn break_sound(world: &World, pos: IVec3, state: u32, shattered: bool) {
    let Some(block) = world.registry().get_by_runtime_id(state) else {
        return;
    };
    let wire = || crate::server::game::types::block_network_ids(world).to_wire(state) as i32;
    let (sound, data) = match block.string_id.as_str() {
        "minecraft:decorated_pot" if shattered => ("shatter_pot", wire()),
        "minecraft:decorated_pot" => ("break_pot", wire()),
        "minecraft:frog_spawn" => ("block.frog_spawn.break", -1),
        _ => return,
    };
    let corner = pos.as_dvec3();
    crate::entity::mob::net::sound::play_level_sound(world, None, corner, sound, data);
}

/// `drop` as the block's `own` stack when it is that item.
pub(crate) fn as_own(drop: ItemStack, own: Option<&ItemStack>) -> ItemStack {
    match own {
        Some(own) if own.item_id() == drop.item_id() => own.clone().with_count(drop.count),
        _ => drop,
    }
}

#[cfg(test)]
mod experience_tests;
#[cfg(test)]
mod grass_tests;
#[cfg(test)]
mod sweep;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::enchant::with_enchantments;
    use crate::registry::{BlockRegistry, ItemRegistry};
    use crate::server::game::types::ItemRegistryResource;
    use std::sync::Arc;
    use unastar_rules::ids::Enchantment;

    fn world() -> World {
        let mut world = World::new();
        let mut items = ItemRegistry::new();
        items.load_vanilla();
        world.insert_resource(ItemRegistryResource(Arc::new(items)));
        world.insert_resource(BlockRegistryResource(Arc::new(
            BlockRegistry::vanilla().clone(),
        )));
        world.insert_resource(EntityRandom::seeded(11));
        world
    }

    fn state(name: &str) -> u32 {
        BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .unwrap()
    }

    fn ids(stacks: &[ItemStack]) -> Vec<(&str, u8)> {
        stacks.iter().map(|s| (s.item_id(), s.count)).collect()
    }

    #[test]
    fn stone_needs_a_pickaxe_and_drops_cobblestone() {
        let mut world = world();
        let pick = crate::item::test_support::stack("minecraft:wooden_pickaxe", 1);
        assert!(block_drops(&mut world, state("minecraft:stone"), None).is_empty());
        assert!(
            block_drops(
                &mut world,
                state("minecraft:stone"),
                Some(&crate::item::test_support::stack(
                    "minecraft:iron_shovel",
                    1
                ))
            )
            .is_empty()
        );
        assert_eq!(
            ids(&block_drops(
                &mut world,
                state("minecraft:stone"),
                Some(&pick)
            )),
            vec![("minecraft:cobblestone", 1)]
        );
        let silk = with_enchantments(&pick, [(Enchantment::SilkTouch, 1)]);
        assert_eq!(
            ids(&block_drops(
                &mut world,
                state("minecraft:stone"),
                Some(&silk)
            )),
            vec![("minecraft:stone", 1)]
        );
    }

    #[test]
    fn ores_drop_items_and_tier_gates_them() {
        let mut world = world();
        let stone_pick = crate::item::test_support::stack("minecraft:stone_pickaxe", 1);
        let iron_pick = crate::item::test_support::stack("minecraft:iron_pickaxe", 1);
        assert_eq!(
            ids(&block_drops(
                &mut world,
                state("minecraft:iron_ore"),
                Some(&stone_pick)
            )),
            vec![("minecraft:raw_iron", 1)]
        );
        assert!(
            block_drops(
                &mut world,
                state("minecraft:diamond_ore"),
                Some(&stone_pick)
            )
            .is_empty()
        );
        assert_eq!(
            ids(&block_drops(
                &mut world,
                state("minecraft:diamond_ore"),
                Some(&iron_pick)
            )),
            vec![("minecraft:diamond", 1)]
        );
        assert_eq!(
            ids(&block_drops(
                &mut world,
                state("minecraft:coal_ore"),
                Some(&iron_pick)
            )),
            vec![("minecraft:coal", 1)]
        );
    }

    #[test]
    fn default_rule_tool_free_blocks_and_upper_halves() {
        let mut world = world();
        assert_eq!(
            ids(&block_drops(&mut world, state("minecraft:dirt"), None)),
            vec![("minecraft:dirt", 1)]
        );
        assert_eq!(
            ids(&block_drops(
                &mut world,
                state("minecraft:grass_block"),
                None
            )),
            vec![("minecraft:dirt", 1)]
        );
        assert!(block_drops(&mut world, state("minecraft:glass"), None).is_empty());
        let door = BlockRegistry::vanilla()
            .get_by_name("minecraft:wooden_door")
            .unwrap();
        let upper = door
            .with_state_value(
                door.default_state_id,
                "upper_block_bit",
                StateValue::Byte(1),
            )
            .unwrap();
        assert!(block_drops(&mut world, upper, None).is_empty());
        assert_eq!(
            ids(&block_drops(&mut world, door.default_state_id, None)),
            vec![("minecraft:wooden_door", 1)]
        );
        assert_eq!(
            ids(&block_drops(
                &mut world,
                state("minecraft:lit_furnace"),
                Some(&crate::item::test_support::stack(
                    "minecraft:wooden_pickaxe",
                    1
                ))
            )),
            vec![("minecraft:furnace", 1)]
        );
    }

    /// The tables of the behaviour pack: ice, snow and calcite give what was placed, a
    /// double slab both of its slabs, and what needs a tool nothing without it.
    #[test]
    fn the_building_blocks_of_1_26_70_drop_themselves_to_their_tool() {
        let mut world = world();
        let tool = |name| crate::item::test_support::stack(name, 1);
        let (pickaxe, shovel) = (
            tool("minecraft:wooden_pickaxe"),
            tool("minecraft:wooden_shovel"),
        );
        let stones = ["calcite", "polished_calcite", "polished_calcite_brick"];
        for (stem, tool, needs_it) in stones
            .map(|stem| (stem, &pickaxe, true))
            .into_iter()
            .chain([
                ("snow_brick", &shovel, true),
                ("packed_ice_brick", &pickaxe, false),
            ])
        {
            for (kind, drop, count) in [
                ("stairs", "stairs", 1),
                ("slab", "slab", 1),
                ("double_slab", "slab", 2),
                ("wall", "wall", 1),
            ] {
                let block = state(&format!("minecraft:{stem}_{kind}"));
                let expected = format!("minecraft:{stem}_{drop}");
                let drops = block_drops(&mut world, block, Some(tool));
                assert_eq!(ids(&drops), [(expected.as_str(), count)], "{stem}_{kind}");
                let by_hand = block_drops(&mut world, block, None);
                let is_native = BlockRegistry::vanilla().get_by_runtime_id(block).unwrap();
                let needs = is_native.data.requires_correct_tool_for_drops;
                assert_eq!(by_hand.is_empty(), needs, "{stem}_{kind} by hand");
                assert_eq!(needs, needs_it, "{stem}_{kind}");
            }
        }
        for name in [
            "calcite_pillar",
            "polished_calcite",
            "polished_calcite_bricks",
            "packed_ice_bricks",
            "chiseled_packed_ice",
            "chiseled_soulshale",
        ] {
            let name = format!("minecraft:{name}");
            let drops = block_drops(&mut world, state(&name), Some(&pickaxe));
            assert_eq!(ids(&drops), [(name.as_str(), 1)]);
        }
    }

    /// The upper half of tall grass has drops of its own (BDS 1.26.51 drop
    /// sweep), and gives them when it pops off too (`halves.json`: seeds
    /// after only the lower half was removed): one in eight here, as mined.
    #[test]
    fn an_upper_half_of_tall_grass_drops_mined_or_popped() {
        let mut world = world();
        let grass = BlockRegistry::vanilla()
            .get_by_name("minecraft:tall_grass")
            .unwrap();
        let upper = grass
            .with_state_value(
                grass.default_state_id,
                "upper_block_bit",
                StateValue::Byte(1),
            )
            .unwrap();
        let shears = crate::item::test_support::stack("minecraft:shears", 1);
        assert_eq!(
            ids(&block_drops(&mut world, upper, Some(&shears))),
            vec![("minecraft:short_grass", 1), ("minecraft:short_grass", 1)]
        );
        let mut seeds = 0;
        for _ in 0..800 {
            let drops = popped_drops(&mut world, upper);
            if !drops.is_empty() {
                assert_eq!(ids(&drops), vec![("minecraft:wheat_seeds", 1)]);
                seeds += 1;
            }
        }
        assert!((50..=150).contains(&seeds), "{seeds} of 800");
    }

    /// Every block that flowing water breaks drops what BDS 1.26.51 dropped
    /// (`liquids/blocks.json`, one break each), or can where drops are
    /// random. Of a two-block plant the capture placed the lower half alone.
    #[test]
    fn blocks_water_breaks_drop_like_bds() {
        use unastar_data::liquids::Reaction;
        // Its two seeds are taken for one of each half (its parity row).
        const NOT_ALIKE: [&str; 1] = ["minecraft:large_fern"];
        let mut world = world();
        let broken: std::collections::BTreeMap<_, _> = unastar_data::liquids::blocks()
            .iter()
            .filter_map(|(name, facts)| match &facts.water {
                Reaction::Breaks(items) => Some((name.as_str(), items)),
                _ => None,
            })
            .collect();
        assert_eq!(broken.len(), 169);
        let mut wrong = Vec::new();
        for (name, bds) in broken {
            let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
            let like_bds = (0..2000).any(|_| {
                washed_drops(&mut world, block.default_state_id)
                    .iter()
                    .map(|stack| stack.item_id().trim_start_matches("minecraft:"))
                    .eq(bds)
            });
            if !like_bds {
                wrong.push(name);
            }
        }
        assert_eq!(wrong, NOT_ALIKE);
    }

    /// Every sampled cell of the BDS 1.26.51 drop sweep whose drops are fixed:
    /// each measured state with each tool drops exactly that, item, count and
    /// described block state. The blocks the sweep could not measure are the
    /// ones `blocks.json` names.
    #[test]
    fn measured_block_tables_reproduce_the_bds_drop_sweep() {
        let mut world = world();
        let (mut blocks, mut cells) = (0, 0);
        let mut wrong = Vec::new();
        let (mut unsampled, mut refused) = (Vec::new(), Vec::new());
        for block in sweep::blocks() {
            if sweep::NOT_COMPARED
                .iter()
                .any(|(name, _)| *name == block.name)
            {
                continue;
            }
            let mut harvested = false;
            let mut differs = None;
            for group in &block.cells {
                for tool in &group.tools {
                    harvested |= can_harvest(block.entry, tool.stack.as_ref());
                    let Some(bds) = block.fixed_outcome(group, tool) else {
                        continue;
                    };
                    for &state in &group.states {
                        let ours =
                            sweep::outcome(&block_drops(&mut world, state, tool.stack.as_ref()));
                        cells += 1;
                        if ours != *bds && differs.is_none() {
                            let state = crate::server::game::block_update::tests::describe(state);
                            differs = Some(format!(
                                "{state} with {}: BDS {bds:?}, ours {ours:?}",
                                tool.key
                            ));
                        }
                    }
                }
            }
            wrong.extend(differs);
            blocks += 1;
            if block.cells.is_empty() {
                unsampled.push(block.name);
            } else if !harvested {
                refused.push(block.name);
            }
        }
        assert!(
            wrong.is_empty(),
            "{} blocks:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
        assert_eq!(blocks, 1475);
        assert!(cells > 280_000, "{cells}");
        let tables: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../unastar-data/data/overrides/loot_tables/blocks.json"
        ))
        .unwrap();
        let expected = serde_json::json!({
            "BDS stores another block for every state": unsampled,
            "no swept tool harvests it": refused,
        });
        assert_eq!(tables["//unmeasured"], expected);
    }

    /// The blocks whose drops varied in the sweep. Each cell is broken twice
    /// as often as BDS sampled it, from a seeded RNG, so any group of cells is
    /// the same mix on both sides. Within five standard errors must lie:
    ///
    /// - the share of every outcome, per block and tool kind and per block
    ///   and state;
    /// - the mean count of every item, per block and enchantment, and per
    ///   enchantment over all blocks, where the chances that many blocks
    ///   share (sticks, saplings, crop seeds) have the samples to show.
    #[test]
    fn random_block_drops_follow_the_bds_drop_sweep() {
        let mut world = world();
        let (mut shares, mut means) = (sweep::Groups::default(), sweep::Groups::default());
        let mut blocks = 0;
        for block in sweep::blocks() {
            let random = block.cells.iter().any(|group| group.outcomes.len() > 1);
            if !random {
                continue;
            }
            blocks += 1;
            world.insert_resource(EntityRandom::seeded(blocks));
            let name = &block.name;
            for group in &block.cells {
                let samples: u32 = group.outcomes.values().sum();
                for tool in &group.tools {
                    if !can_harvest(block.entry, tool.stack.as_ref()) {
                        continue;
                    }
                    let (kind, enchantment) = (tool.kind(), tool.enchantment());
                    for &state in &group.states {
                        let mut ours = sweep::Histogram::default();
                        for _ in 0..2 * samples {
                            let drops = block_drops(&mut world, state, tool.stack.as_ref());
                            ours.add(&sweep::outcome(&drops), 1);
                        }
                        let bds = &group.outcomes;
                        shares.record(format!("{name} with {kind}"), bds, &ours);
                        shares.record(format!("{name} state {state}"), bds, &ours);
                        means.record(format!("{name} with {enchantment}"), bds, &ours);
                        means.record(format!("every block with {enchantment}"), bds, &ours);
                    }
                }
            }
        }
        assert_eq!(blocks, 59);
        let mut wrong = shares.different(sweep::Sides::different_shares);
        wrong.extend(means.different(sweep::Sides::different_means));
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn dropped_stacks_carry_registry_data() {
        let mut world = world();
        let pick = crate::item::test_support::stack("minecraft:iron_pickaxe", 1);
        let stacks = block_drops(&mut world, state("minecraft:stone"), Some(&pick));
        let cobble = &stacks[0];
        assert_eq!(cobble.max_stack_size(), 64);
        assert_eq!(
            u32::try_from(cobble.runtime_id).unwrap(),
            state("minecraft:cobblestone")
        );
    }

    /// The wither skeleton's loot names its skull `minecraft:skull` with
    /// data 1; BDS 1.26.51 drops it as `minecraft:wither_skeleton_skull`
    /// with data 0 (19 of 800 `/loot spawn … kill` rolls), and so does a
    /// roll here: every dropped identity is one BDS dropped.
    #[test]
    fn a_legacy_skull_drops_as_the_wither_skeleton_skull_like_bds() {
        use rand::SeedableRng;
        let world = world();
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "testdata/bds-1.26.51-wither-skeleton-loot.json"
        ))
        .unwrap();
        let identity = |stack: &str| stack.split('x').next().unwrap().to_owned();
        let bds: std::collections::BTreeSet<String> = fixture["outcomes"]
            .as_object()
            .unwrap()
            .keys()
            .flat_map(|outcome| outcome.split(';').filter(|s| !s.is_empty()))
            .map(identity)
            .collect();
        assert!(bds.contains("minecraft:wither_skeleton_skull@0"));
        let table = unastar_data::loot::get("entities/wither_skeleton").expect("the loot table");
        let ctx = LootContext {
            killed_by_player: true,
            ..LootContext::default()
        };
        let mut ours = std::collections::BTreeSet::new();
        for seed in 0..2000 {
            let drops = roll(
                unastar_data::loot::vanilla(),
                table,
                &ctx,
                &mut rand::rngs::StdRng::seed_from_u64(seed),
            )
            .unwrap();
            for stack in loot_stacks(&world, drops) {
                ours.insert(format!("{}@{}", stack.item_id(), stack.damage));
            }
        }
        assert_eq!(ours, bds);
    }
}
