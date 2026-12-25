//! What a block that breaks drops with `doTileDrops` on and off.
//!
//! Measured on BDS 1.26.51 with the rule off: a survival player's breaks
//! (`breaking_tests.rs`, `testdata/bds-breaking-3.jsonl`) and `/setblock` and
//! `/fill` with `destroy` (`command/exec/fill.rs`, the command capture) drop
//! nothing. The other causes and a broken container's contents are not
//! measured; what they do here is ours (`provisional` in the
//! `world.game_rules` parity row).

use std::collections::BTreeMap;

use super::infested_tests::{MINED, mine, server};
use super::*;
use crate::entity::components::ItemEntityStack;
use crate::entity::xp_orb::XpOrb;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::server::game::{block_drops, containers};
use crate::world::rules::{GameRule, GameRules};

fn state(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

/// The items lying around, by name, and the experience in orbs; both are
/// taken away.
pub(super) fn take_drops(world: &mut World) -> (BTreeMap<String, u32>, u32) {
    let mut items = BTreeMap::new();
    let mut experience = 0;
    let mut query = world.query::<(Entity, Option<&ItemEntityStack>, Option<&XpOrb>)>();
    let mut taken = Vec::new();
    for (entity, item, orb) in query.iter(world) {
        if let Some(item) = item {
            *items.entry(item.0.item_id().to_owned()).or_insert(0) += u32::from(item.0.count);
        }
        experience += orb.map_or(0, |orb| orb.value);
        if item.is_some() || orb.is_some() {
            taken.push(entity);
        }
    }
    for entity in taken {
        world.despawn(entity);
    }
    (items, experience)
}

#[test]
fn a_mined_chest_spills_its_items_but_drops_no_chest_without_tile_drops() {
    let (mut server, player) = server();
    let world = server.ecs.world_mut();
    for tile_drops in [true, false] {
        world
            .resource_mut::<GameRules>()
            .set(GameRule::DoTileDrops, tile_drops);
        set_block(world, MINED, state("minecraft:chest"), false);
        containers::placed(world, MINED, None);
        let diamonds = stack("minecraft:diamond", 40);
        assert!(containers::command_set_container_slot(
            world, MINED, 4, diamonds
        ));
        mine(world, player);
        let mut expected = BTreeMap::from([("minecraft:diamond".to_owned(), 40)]);
        if tile_drops {
            expected.insert("minecraft:chest".to_owned(), 1);
        }
        assert_eq!(take_drops(world).0, expected, "doTileDrops {tile_drops}");
    }
}

/// Breaks a block at [`MINED`], or drops what breaking it would.
type Cause = fn(&mut World);

#[test]
fn a_block_drops_no_items_or_experience_without_tile_drops_whatever_breaks_it() {
    let causes: [(&str, Cause); 3] = [
        ("destroyed by a command", |world| {
            set_block(world, MINED, state("minecraft:dirt"), false);
            destroy_block(world, MINED);
        }),
        ("popped by a block update", |world| {
            // A dandelion set on stone stays until a neighbour changes.
            set_block(world, MINED, state("minecraft:dandelion"), false);
            set_block(world, MINED + IVec3::X, *blocks::STONE, false);
            set_block(world, MINED + IVec3::X, *blocks::AIR, false);
        }),
        ("experience of a mined ore", |world| {
            let pickaxe = stack("minecraft:iron_pickaxe", 1);
            let ore = state("minecraft:diamond_ore");
            block_drops::drop_block_experience(world, MINED, ore, Some(&pickaxe));
        }),
    ];
    let (mut server, _) = server();
    let world = server.ecs.world_mut();
    for (name, cause) in causes {
        for tile_drops in [true, false] {
            world
                .resource_mut::<GameRules>()
                .set(GameRule::DoTileDrops, tile_drops);
            cause(world);
            let (items, experience) = take_drops(world);
            assert_eq!(
                !items.is_empty() || experience > 0,
                tile_drops,
                "{name}, doTileDrops {tile_drops}: {items:?}, {experience} experience"
            );
        }
    }
}
