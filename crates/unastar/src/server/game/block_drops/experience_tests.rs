//! Experience from broken blocks against BDS 1.26.51.
//!
//! `testdata/bds-block-experience.json` (`tools/bds-sweep/scripts/ore-xp.txt`)
//! and `bds-block-experience-tools.json` (`scripts/ore-xp-2.txt`) list every
//! break of a scripted player against plain BDS 1.26.51 (2026-11-10): the
//! block, the held tool and the values of the experience orbs BDS added
//! (`tools/bds-sweep/experience_table.py` over the capture). Each break must
//! fit [`experience_drop`]: no orbs when it gives none, else a total inside
//! its range, split into the same orbs as [`orb_values`]. The range's ends
//! must be what BDS dropped least and most for every block broken 30 times.
//! The ores are also broken in a world, through the committed break: the
//! totals of their orbs must be the ones BDS dropped, no more and no fewer.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use unastar_rules::ids::Enchantment;

use super::*;
use crate::entity::xp_orb::orb_values;
use crate::item::enchant::with_enchantments;
use crate::registry::BlockRegistry;

#[derive(Deserialize)]
struct Table {
    breaks: Vec<Break>,
}

#[derive(Deserialize)]
struct Break {
    block: String,
    tool: String,
    orbs: Vec<u32>,
}

/// The stack a table's tool key names (`netherite_pickaxe+efficiency5`).
fn tool(key: &str) -> Option<ItemStack> {
    let mut parts = key.split('+');
    let item = parts.next()?;
    if item == "hand" {
        return None;
    }
    let stack = crate::item::test_support::stack(&format!("minecraft:{item}"), 1);
    let enchantments: Vec<(Enchantment, u8)> = parts
        .map(|part| {
            let split = part.find(|c: char| c.is_ascii_digit()).unwrap();
            let (name, level) = part.split_at(split);
            (
                name.parse::<Enchantment>()
                    .unwrap_or_else(|error| panic!("{name}: {error}")),
                level.parse().unwrap(),
            )
        })
        .collect();
    Some(with_enchantments(&stack, enchantments))
}

fn tables() -> Vec<Table> {
    [
        include_str!("testdata/bds-block-experience.json"),
        include_str!("testdata/bds-block-experience-tools.json"),
    ]
    .iter()
    .map(|text| serde_json::from_str(text).unwrap())
    .collect()
}

/// A heart the world grew gives experience to an axe, one a player placed none.
#[test]
fn only_a_grown_creaking_heart_gives_experience() {
    let registry = BlockRegistry::vanilla();
    let heart = registry.get_by_name("minecraft:creaking_heart").unwrap();
    let placed = heart.default_state_id;
    let natural = crate::registry::block::StateValue::Byte(1);
    let grown = heart.with_state_value(placed, "natural", natural).unwrap();
    let axe = tool("minecraft:iron_axe");
    assert_eq!(experience_drop(heart, placed, axe.as_ref()), None);
    let experience = experience_drop(heart, grown, axe.as_ref()).unwrap();
    assert_eq!((experience.min, experience.max), (20, 24));
}

#[test]
fn block_experience_matches_the_bds_breaks() {
    let registry = BlockRegistry::vanilla();
    let mut totals: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    let tables = tables();
    let mut wrong = Vec::new();
    for row in tables.iter().flat_map(|table| &table.breaks) {
        let state = registry.default_state_id_by_name(&row.block).unwrap();
        let block = registry.get_by_runtime_id(state).unwrap();
        let held = tool(&row.tool);
        let total: u32 = row.orbs.iter().sum();
        let mut orbs = row.orbs.clone();
        orbs.sort_unstable_by(|a, b| b.cmp(a));
        match experience_drop(block, state, held.as_ref()) {
            None if total == 0 => {}
            None => wrong.push(format!("{} {}: BDS dropped {total}", row.block, row.tool)),
            Some(experience) => {
                if !(experience.min..=experience.max).contains(&total) {
                    wrong.push(format!(
                        "{} {}: BDS dropped {total}, outside {experience:?}",
                        row.block, row.tool
                    ));
                }
                if orb_values(total).collect::<Vec<_>>() != orbs {
                    wrong.push(format!(
                        "{} {}: BDS split {total} as {orbs:?}",
                        row.block, row.tool
                    ));
                }
                if !row.tool.contains("silk_touch") {
                    totals.entry(&row.block).or_default().push(total);
                }
            }
        }
    }
    // The range's ends are what BDS dropped, for every block broken 30 times
    // (the spawner's 43 was not seen in 30 breaks).
    for (block, seen) in &totals {
        let state = registry.default_state_id_by_name(block).unwrap();
        let experience =
            block_experience(&registry.get_by_runtime_id(state).unwrap().string_id).unwrap();
        let (least, most) = (*seen.iter().min().unwrap(), *seen.iter().max().unwrap());
        if seen.len() >= 30
            && *block != "minecraft:mob_spawner"
            && (least, most) != (experience.min, experience.max)
        {
            wrong.push(format!(
                "{block}: BDS dropped {least}..={most}, ours {experience:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(
        totals.len() >= 15,
        "{} blocks with experience",
        totals.len()
    );
}

#[test]
fn orbs_start_at_the_blocks_corner_without_x_velocity() {
    let mut world = World::new();
    world.insert_resource(BlockRegistryResource(std::sync::Arc::new(
        BlockRegistry::vanilla().clone(),
    )));
    world.insert_resource(crate::entity::EntityRandom::seeded(9));
    let ore = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:diamond_ore")
        .unwrap();
    let pickaxe = crate::item::test_support::stack("minecraft:iron_pickaxe", 1);
    drop_block_experience(&mut world, IVec3::new(1, -59, 0), ore, Some(&pickaxe));
    let mut orbs = world.query::<(
        &crate::entity::xp_orb::XpOrb,
        &crate::entity::components::Position,
        &crate::entity::components::Velocity,
    )>();
    let mut total = 0;
    for (orb, position, velocity) in orbs.iter(&world) {
        total += orb.value;
        assert_eq!(position.0, DVec3::new(0.875, -59.0, 0.0));
        assert_eq!(velocity.0.x, 0.0);
        assert!((0.0..0.4).contains(&velocity.0.y) && (-0.2..0.2).contains(&velocity.0.z));
    }
    assert!((3..=7).contains(&total), "diamond ore dropped {total}");
}

/// Every ore that drops experience.
const ORES: [&str; 14] = [
    "minecraft:coal_ore",
    "minecraft:deepslate_coal_ore",
    "minecraft:deepslate_diamond_ore",
    "minecraft:deepslate_emerald_ore",
    "minecraft:deepslate_lapis_ore",
    "minecraft:deepslate_redstone_ore",
    "minecraft:diamond_ore",
    "minecraft:emerald_ore",
    "minecraft:lapis_ore",
    "minecraft:lit_deepslate_redstone_ore",
    "minecraft:lit_redstone_ore",
    "minecraft:nether_gold_ore",
    "minecraft:quartz_ore",
    "minecraft:redstone_ore",
];

/// Where [`mining_world`]'s player mines.
const MINED: IVec3 = IVec3::new(1, 64, 1);

/// A world with one empty chunk and a survival player within reach of
/// [`MINED`].
fn mining_world() -> (World, Entity) {
    use crate::entity::components::{GameMode, HeldSlot, MainInventory, Position};
    use crate::world::ecs::{BlockBroadcastEvent, ChunkData, ChunkManager, ChunkPosition};
    let mut items = crate::registry::ItemRegistry::new();
    items.load_vanilla();
    let mut world = World::new();
    world.insert_resource(ChunkManager::new(
        crate::world::WorldConfig::void_spawn_platform(1),
    ));
    world.insert_resource(crate::server::game::types::ServerConfigResource(
        Default::default(),
    ));
    world.insert_resource(crate::ecs::resources::TickCounter::default());
    world.insert_resource(BlockRegistryResource(std::sync::Arc::new(
        BlockRegistry::vanilla().clone(),
    )));
    world.insert_resource(crate::server::game::types::ItemRegistryResource(
        std::sync::Arc::new(items),
    ));
    world.insert_resource(Messages::<BlockBroadcastEvent>::default());
    world.insert_resource(crate::entity::EntityRandom::seeded(5));
    let chunk = world
        .spawn(ChunkData::new(crate::world::chunk::Chunk::new(0, 0)))
        .id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(0, 0), chunk);
    let player = world
        .spawn((
            GameMode::Survival,
            Position(DVec3::new(1.5, 65.0, 3.5)),
            MainInventory::default(),
            HeldSlot(0),
        ))
        .id();
    (world, player)
}

/// The experience the player's break of `ore` with `held` leaves in the world.
fn break_ore(world: &mut World, player: Entity, ore: u32, held: Option<&ItemStack>) -> u32 {
    use crate::entity::xp_orb::XpOrb;
    use crate::server::game::blocks::{commit_block_event, set_block};
    world
        .get_mut::<crate::entity::components::MainInventory>(player)
        .unwrap()
        .0
        .set_item(0, held.cloned().unwrap_or_else(ItemStack::empty))
        .unwrap();
    set_block(world, MINED, ore, false);
    commit_block_event(
        world,
        &crate::ecs::events::ServerEvent::BlockBreak {
            entity: player,
            player_id: String::new(),
            position: (MINED.x, MINED.y, MINED.z),
            block_id: ore,
        },
    );
    let orbs: Vec<(Entity, u32)> = world
        .query::<(Entity, &XpOrb)>()
        .iter(world)
        .map(|(entity, orb)| (entity, orb.value))
        .collect();
    for (entity, _) in &orbs {
        world.despawn(*entity);
    }
    orbs.iter().map(|(_, value)| value).sum()
}

#[test]
fn every_ore_drops_the_experience_bds_drops_when_broken() {
    // BDS's totals per ore and held tool. Its 30 breaks of an ore with the
    // pickaxe showed every total of the ore's range.
    let tables = tables();
    let mut bds: BTreeMap<&str, BTreeMap<&str, BTreeSet<u32>>> = BTreeMap::new();
    for row in tables.iter().flat_map(|table| &table.breaks) {
        bds.entry(&row.block)
            .or_default()
            .entry(&row.tool)
            .or_default()
            .insert(row.orbs.iter().sum());
    }
    let (mut world, player) = mining_world();
    let mut wrong = Vec::new();
    for name in ORES {
        let ore = BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .unwrap();
        let measured = &bds[name];
        assert!(measured.len() >= 2, "{name}: a pickaxe and Silk Touch");
        for (key, totals) in measured {
            let held = tool(key);
            // Enough breaks that a total one in five has cannot stay unseen.
            let ours: BTreeSet<u32> = (0..100)
                .map(|_| break_ore(&mut world, player, ore, held.as_ref()))
                .collect();
            if ours != *totals {
                wrong.push(format!("{name} {key}: BDS dropped {totals:?}, we {ours:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
