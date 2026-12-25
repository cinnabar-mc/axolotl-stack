//! A survival player breaking infested blocks against BDS 1.26.51.
//!
//! `unastar-data/data/measured/infested/infested_break.json`
//! (`tools/bds-sweep/infested.py`) lists every break of a scripted player:
//! each infested block by hand, infested stone with a wooden pickaxe, with
//! Silk Touch and with doTileDrops off, all on normal and on peaceful, and
//! the actors in the cell tick by tick. Every break is done again here, from
//! the start action to the commit, and what comes out is compared: how many
//! silverfish, and where, and the items (the plain block with Silk Touch).

use std::collections::{BTreeMap, BTreeSet};

use glam::DVec3;
use serde::Deserialize;
use serde::de::IgnoredAny;
use unastar_rules::ids::Enchantment;

use super::*;
use crate::entity::components::{GameMode, HeldSlot, MainInventory, Position};
use crate::entity::mob::MobKind;
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::item::test_support::stack;
use crate::protection::{Protection, Tier};
use crate::registry::BlockRegistry;
use crate::server::game::{GameServer, ServerConfig};
use crate::world::ecs::{ChunkData, ChunkPosition};
use crate::world::rules::{Difficulty, GameRule, GameRules};

const CAPTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../unastar-data/data/measured/infested/infested_break.json"
));

/// The mined block; the capture has it at (1, 0, 0) of its cell.
pub(super) const MINED: IVec3 = IVec3::new(5, 64, 5);

#[derive(Deserialize)]
struct Capture {
    rows: Vec<Row>,
}

/// `[[block, case, difficulty], witness, steps, trace, items, actors]`.
type Row = (
    (String, String, Difficulty),
    IgnoredAny,
    IgnoredAny,
    Vec<Change>,
    Vec<(String, IgnoredAny, u32)>,
    Vec<(u64, Vec<Actor>)>,
);

/// `[tick, watched position, block, states]`.
type Change = (u64, IgnoredAny, String, IgnoredAny);

/// `[id, type, dx, dy, dz, vx, vy, vz, health]`, relative to the cell.
type Actor = (
    IgnoredAny,
    String,
    f64,
    f64,
    f64,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
);

/// Where BDS's silverfish stood relative to the mined block in the tick it
/// broke.
fn bds_released(trace: &[Change], actors: &[(u64, Vec<Actor>)]) -> Vec<DVec3> {
    let silverfish = |actors: &[Actor]| -> Vec<DVec3> {
        actors
            .iter()
            .filter(|actor| actor.1 == "silverfish")
            .map(|actor| DVec3::new(actor.2, actor.3, actor.4) - DVec3::X)
            .collect()
    };
    let (broke, ..) = trace
        .iter()
        .find(|change| change.2 == "air")
        .expect("BDS broke the block");
    let released = actors
        .iter()
        .find(|(tick, _)| tick == broke)
        .map_or_else(Vec::new, |(_, actors)| silverfish(actors));
    let most = actors.iter().map(|(_, actors)| silverfish(actors).len());
    assert_eq!(most.max().unwrap_or(0), released.len(), "none came later");
    released
}

/// A server with a survival player on a stone floor two blocks south of
/// [`MINED`].
pub(super) fn server() -> (GameServer, Entity) {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        protection: Protection::of_tier(Tier::Vanilla),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    world.insert_resource(crate::entity::EntityRandom::seeded(3));
    let mut column = crate::world::chunk::Chunk::new(0, 0);
    for x in 0..16 {
        for z in 0..16 {
            column.set_block(x, 63, z, *blocks::STONE);
        }
    }
    let chunk = world.spawn(ChunkData::new(column)).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(0, 0), chunk);
    let feet = MINED.as_dvec3() + DVec3::new(0.5, 0.0, 2.5);
    let player = world
        .spawn((
            Position(feet + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT),
            GameMode::Survival,
            MainInventory::default(),
            HeldSlot(0),
        ))
        .id();
    (server, player)
}

/// The player mines [`MINED`] until it breaks.
pub(super) fn mine(world: &mut World, player: Entity) {
    world.entity_mut(player).insert(BreakingState::default());
    let start = jolyne::valentine::PlayerBlockActionData {
        player_action_type: EnumsPlayerActionType::Startdestroyblock,
        position: BlockPos {
            x: MINED.x,
            y: MINED.y,
            z: MINED.z,
        },
        facing: 3,
    };
    process_auth_input_block_actions(world, player, &[start]);
    for _ in 0..200 {
        let events = world.resource_mut::<EventBuffer>().drain();
        if let Some(event) = events
            .iter()
            .find(|event| matches!(event, ServerEvent::BlockBreak { .. }))
        {
            commit_block_event(world, event);
            return;
        }
        process_auth_input_block_actions(world, player, &[]);
    }
    panic!("the block did not break in 200 inputs");
}

#[test]
fn infested_blocks_let_silverfish_out_like_bds() {
    let capture: Capture = serde_json::from_str(CAPTURE).unwrap();
    let (mut server, player) = server();
    let world = server.ecs.world_mut();
    let mut wrong = Vec::new();
    let mut mined = BTreeSet::new();
    let mut let_out = 0;
    for ((block, case, difficulty), _, _, trace, items, actors) in &capture.rows {
        let held = match case.as_str() {
            "hand" | "no_tile_drops" => ItemStack::empty(),
            "wooden_pickaxe" => stack("minecraft:wooden_pickaxe", 1),
            "silk_touch" => with_enchantments(
                &stack("minecraft:diamond_pickaxe", 1),
                [(Enchantment::SilkTouch, 1)],
            ),
            other => panic!("unknown case {other}"),
        };
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, held)
            .unwrap();
        *world.resource_mut::<Difficulty>() = *difficulty;
        world
            .resource_mut::<GameRules>()
            .set(GameRule::DoTileDrops, case.as_str() != "no_tile_drops");
        let name = format!("minecraft:{block}");
        let state = BlockRegistry::vanilla()
            .default_state_id_by_name(&name)
            .expect(&name);
        set_block(world, MINED, state, false);
        mine(world, player);
        assert_eq!(
            block_at(world, (MINED.x, MINED.y, MINED.z)),
            Some(*blocks::AIR)
        );

        let ours: Vec<(Entity, DVec3)> = world
            .query::<(Entity, &MobKind, &Position)>()
            .iter(world)
            .filter(|(_, kind, _)| &*kind.0.identifier == "minecraft:silverfish")
            .map(|(entity, _, position)| (entity, position.0 - MINED.as_dvec3()))
            .collect();
        let released = bds_released(trace, actors);
        let same = ours.len() == released.len()
            && ours
                .iter()
                .zip(&released)
                .all(|((_, ours), bds)| ours.abs_diff_eq(*bds, 1e-6));
        if !same {
            wrong.push(format!(
                "{block} {case} {difficulty:?}: BDS let out {released:?}, we {ours:?}"
            ));
        }
        let bds: BTreeMap<String, u32> = items
            .iter()
            .map(|(item, _, count)| (format!("minecraft:{item}"), *count))
            .collect();
        let (dropped, _) = super::tile_drops_tests::take_drops(world);
        if dropped != bds {
            wrong.push(format!(
                "{block} {case} {difficulty:?}: BDS dropped {bds:?}, we {dropped:?}"
            ));
        }
        let_out += released.len();
        mined.insert(name);
        for (entity, _) in ours {
            world.despawn(entity);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let infested: BTreeSet<String> = unastar_data::infested::infested_pairs()
        .iter()
        .map(|pair| pair.infested.clone())
        .collect();
    assert_eq!(mined, infested, "every infested block was broken");
    assert_eq!(let_out, 8, "each by hand, and stone with a wooden pickaxe");
}
