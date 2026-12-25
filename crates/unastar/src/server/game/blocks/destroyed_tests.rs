//! What a block gives beside its drops when a command, an explosion or a
//! silverfish takes it, against BDS 1.26.51: silverfish
//! (`infested/infested_release.json`) and an ore's experience
//! (`block_updates/tile_drops.json`).

use glam::DVec3;
use serde::Deserialize;
use unastar_rules::ids::Enchantment;

use super::infested_tests::{MINED, server};
use super::tile_drops_tests::take_drops;
use super::*;
use crate::command::CommandSource;
use crate::entity::components::{GameMode, Health, MainInventory, Position};
use crate::entity::mob::combat::explode::explode_actor;
use crate::entity::mob::life::infested::released_at;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::server::game::explosion::prime_tnt;
use crate::world::rules::{Difficulty, GameRule, GameRules};

#[derive(Deserialize)]
struct Table<R> {
    rows: Vec<R>,
}

#[derive(Deserialize)]
struct Release {
    block: String,
    way: String,
    difficulty: Difficulty,
    mob_griefing: bool,
    tile_drops: bool,
    trials: usize,
    gone: usize,
    silverfish: usize,
    /// The block, and where the silverfish stood from it.
    #[serde(default)]
    spots: Vec<([i32; 3], [f64; 3])>,
}

#[derive(Deserialize)]
struct Drops {
    case: String,
    tile_drops: bool,
    orbs: bool,
}

fn measured<R: for<'de> Deserialize<'de>>(table: &str) -> Vec<R> {
    serde_json::from_str::<Table<R>>(table).unwrap().rows
}

fn state(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(&format!("minecraft:{name}"))
        .expect(name)
}

fn command(world: &mut World, line: &str) {
    crate::command::execute(world, CommandSource::server(), line);
}

/// The silverfish in the world, each with its health, taken away.
fn take_silverfish(world: &mut World) -> Vec<(DVec3, Health)> {
    let found: Vec<(Entity, DVec3, Health)> = world
        .query::<(Entity, &MobKind, &Position, &Health)>()
        .iter(world)
        .filter(|(_, kind, ..)| &*kind.0.identifier == "minecraft:silverfish")
        .map(|(entity, _, position, health)| (entity, position.0, health.clone()))
        .collect();
    for (entity, ..) in &found {
        world.despawn(*entity);
    }
    found
        .into_iter()
        .map(|(_, feet, health)| (feet, health))
        .collect()
}

/// The eight blocks around the exploding actor at [`MINED`].
fn ring() -> impl Iterator<Item = IVec3> {
    (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| IVec3::new(x, 0, z)))
        .filter(|offset| *offset != IVec3::ZERO)
        .map(|offset| MINED + offset)
}

fn blow_up(world: &mut World, creeper: bool) {
    let feet = MINED.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let actor = if creeper {
        let creeper = spawn_mob(world, "minecraft:creeper", feet, 0.0, SpawnCause::Spawned);
        crate::entity::definition::apply_pending_definitions(world);
        command(
            world,
            "event entity @e[type=creeper] minecraft:start_exploding",
        );
        creeper.unwrap()
    } else {
        prime_tnt(world, MINED, None).expect("a primed TNT")
    };
    explode_actor(world, actor);
}

/// Every way BDS took an infested block, once each: as many silverfish come
/// out of a block, unhurt.
#[test]
fn destroyed_infested_blocks_let_silverfish_out_like_bds() {
    let rows: Vec<Release> = measured(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/infested/infested_release.json"
    )));
    let (mut server, player) = server();
    let world = server.ecs.world_mut();
    let mut wrong = Vec::new();
    for row in &rows {
        for &(block, offset) in &row.spots {
            let block = IVec3::from_array(block);
            let ours = released_at(block) - block.as_dvec3();
            assert!(ours.abs_diff_eq(DVec3::from_array(offset), 1e-3), "{block}");
        }
        *world.resource_mut::<Difficulty>() = row.difficulty;
        let mut rules = world.resource_mut::<GameRules>();
        rules.set(GameRule::DoTileDrops, row.tile_drops);
        rules.set(GameRule::MobGriefing, row.mob_griefing);
        let block = state(&row.block);
        let blast = matches!(row.way.as_str(), "tnt" | "creeper");
        let cells: Vec<IVec3> = if blast { ring().collect() } else { vec![MINED] };
        set_block(world, MINED, *blocks::AIR, false);
        for &cell in &cells {
            set_block(world, cell, block, false);
        }
        *world.get_mut::<GameMode>(player).unwrap() = if row.way.starts_with("survival") {
            GameMode::Survival
        } else {
            GameMode::Creative
        };
        let held = match row.way.as_str() {
            "survival_pickaxe" | "creative_pickaxe" => stack("minecraft:diamond_pickaxe", 1),
            "creative_silk_touch" => with_enchantments(
                &stack("minecraft:diamond_pickaxe", 1),
                [(Enchantment::SilkTouch, 1)],
            ),
            _ => ItemStack::empty(),
        };
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, held)
            .unwrap();
        let at = format!("{} {} {}", MINED.x, MINED.y, MINED.z);
        match row.way.as_str() {
            "tnt" => blow_up(world, false),
            "creeper" => blow_up(world, true),
            "setblock_destroy" => command(world, &format!("setblock {at} air destroy")),
            "setblock_stone_destroy" => command(world, &format!("setblock {at} stone destroy")),
            "setblock_replace" => command(world, &format!("setblock {at} air")),
            "fill_destroy" => command(world, &format!("fill {at} {at} air destroy")),
            way => {
                assert!(way.starts_with("survival") || way.starts_with("creative"));
                let broken = ServerEvent::BlockBreak {
                    entity: player,
                    player_id: String::new(),
                    position: (MINED.x, MINED.y, MINED.z),
                    block_id: block,
                };
                commit_block_event(world, &broken);
            }
        }
        let gone = cells
            .iter()
            .filter(|cell| block_at(world, (cell.x, cell.y, cell.z)) != Some(block))
            .count();
        let out = take_silverfish(world);
        take_drops(world);
        // BDS's counts are over its trials.
        let same = gone * row.trials == row.gone && out.len() * row.trials == row.silverfish;
        // Two stone rows count what the blast broke around the infested ones.
        if !same && row.block != "stone" {
            wrong.push(format!(
                "{} {} {:?} tile drops {} griefing {}: BDS {} of {} in {}, we {} of {gone}",
                row.block,
                row.way,
                row.difficulty,
                row.tile_drops,
                row.mob_griefing,
                row.silverfish,
                row.gone,
                row.trials,
                out.len()
            ));
        }
        for (feet, health) in &out {
            assert_eq!(health.current, health.max, "hurt by what let it out");
            assert!(
                cells.iter().any(|&cell| released_at(cell) == *feet),
                "{feet}"
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Diamond ore gives its experience to nobody's tool: under
/// `/setblock ... destroy` and in a TNT blast, with doTileDrops on only.
#[test]
fn destroyed_ore_gives_experience_like_bds() {
    let rows: Vec<Drops> = measured(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/block_updates/tile_drops.json"
    )));
    let (mut server, _) = server();
    let world = server.ecs.world_mut();
    let mut compared = 0;
    for row in &rows {
        if !matches!(row.case.as_str(), "ore_destroy" | "blast") {
            continue;
        }
        world
            .resource_mut::<GameRules>()
            .set(GameRule::DoTileDrops, row.tile_drops);
        let ore = if row.case == "blast" {
            MINED + IVec3::X
        } else {
            MINED
        };
        set_block(world, ore, state("diamond_ore"), false);
        if row.case == "blast" {
            blow_up(world, false);
        } else {
            let at = format!("{} {} {}", ore.x, ore.y, ore.z);
            command(world, &format!("setblock {at} air destroy"));
        }
        assert_eq!(
            block_at(world, (ore.x, ore.y, ore.z)),
            Some(*blocks::AIR),
            "{}",
            row.case
        );
        let (_, experience) = take_drops(world);
        assert_eq!(experience > 0, row.orbs, "{} {}", row.case, row.tile_drops);
        assert!(!row.orbs || (3..=7).contains(&experience), "{experience}");
        compared += 1;
    }
    assert_eq!(compared, 6);
}
