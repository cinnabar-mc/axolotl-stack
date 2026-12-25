//! Servers without packs hold one content; nothing one server is given or does
//! to its own reaches it.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::ServerConfig;
use crate::command::CommandResult;
use crate::command::context::CommandContext;
use crate::registry::addons::Pack;
use crate::world::WorldConfig;

fn server_with(ids: BlockNetworkIds, addons: Addons) -> GameServer {
    let config = ServerConfig {
        block_network_ids: ids,
        world: WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    };
    GameServer::with_addons(config, addons)
}

fn vanilla_server(ids: BlockNetworkIds) -> GameServer {
    server_with(ids, Addons::default())
}

/// A pack with a block and another table for the cow.
fn addons(block: &str) -> Addons {
    let document =
        |name: &str, value: serde_json::Value| (name.to_owned(), value.to_string().into());
    Addons::read(vec![Pack {
        path: "p".into(),
        documents: vec![
            document(
                "blocks/own.json",
                json!({"format_version": "1.21.100", "minecraft:block": {
                    "description": {"identifier": block}, "components": {}}}),
            ),
            document("loot_tables/entities/cow.json", json!({"pools": []})),
        ],
    }])
}

fn blocks(server: &GameServer) -> &Arc<BlockRegistry> {
    &server
        .ecs
        .world()
        .resource::<types::BlockRegistryResource>()
        .0
}

fn template(server: &GameServer) -> &WorldTemplate {
    &server
        .ecs
        .world()
        .resource::<types::ServerWorldTemplate>()
        .0
}

#[test]
fn servers_without_packs_hold_the_same_content() {
    let [one, two] = [(); 2].map(|()| vanilla_server(BlockNetworkIds::Hashed));
    assert!(Arc::ptr_eq(blocks(&one), blocks(&two)));
    let creative = |server| Arc::clone(&template(server).creative_content);
    assert!(Arc::ptr_eq(&creative(&one), &creative(&two)));

    // The creative inventory names blocks by their numbers.
    let sequential = vanilla_server(BlockNetworkIds::Sequential);
    assert!(Arc::ptr_eq(blocks(&one), blocks(&sequential)));
    assert_ne!(*creative(&one), *creative(&sequential));
}

#[test]
fn what_a_server_does_to_its_own_stays_there() {
    let mut one = vanilla_server(BlockNetworkIds::Hashed);
    let world = one.ecs.world_mut();
    world.resource_mut::<NaturalSpawnRules>().pools.clear();
    let mine = |_: &mut CommandContext<'_>, _: &crate::command::Args| -> CommandResult {
        unreachable!("never run")
    };
    let mut commands = world.resource_mut::<CommandRegistry>();
    let free = commands
        .unimplemented()
        .next()
        .expect("one without executor");
    commands.register_raw(free, mine);

    let two = vanilla_server(BlockNetworkIds::Hashed);
    assert!(
        !two.ecs
            .world()
            .resource::<NaturalSpawnRules>()
            .pools
            .is_empty()
    );
    assert!(
        two.ecs
            .world()
            .resource::<CommandRegistry>()
            .handler(free)
            .is_none()
    );
}

/// Two servers with packs and one without, started in turn: each has its own
/// blocks and tables, and the shared content is still what vanilla compiles to.
#[test]
fn packs_reach_neither_other_servers_nor_the_shared_content() {
    let before = vanilla_server(BlockNetworkIds::Hashed);
    let [one, two] =
        ["ours:one", "ours:two"].map(|block| server_with(BlockNetworkIds::Hashed, addons(block)));
    let after = vanilla_server(BlockNetworkIds::Hashed);

    let has = |server, block| blocks(server).get_by_name(block).is_some();
    let picture = [&before, &one, &two, &after].map(|server| {
        let cow = Tables::of(server.ecs.world())
            .loot_table("entities/cow")
            .unwrap();
        (
            has(server, "ours:one"),
            has(server, "ours:two"),
            cow.pools.is_empty(),
        )
    });
    let vanilla = (false, false, false);
    assert_eq!(
        picture,
        [vanilla, (true, false, true), (false, true, true), vanilla]
    );

    let fresh = Content::compile(&mut Addons::default(), BlockNetworkIds::Hashed);
    let mut told = WorldTemplate::default();
    fresh.advertise(&mut told);
    let shared = template(&after);
    assert_eq!(told.item_registry, shared.item_registry);
    assert_eq!(told.biome_definitions, shared.biome_definitions);
    assert_eq!(told.available_entities, shared.available_entities);
    assert_eq!(told.creative_content, shared.creative_content);
    assert_eq!(told.voxel_shapes, shared.voxel_shapes);
    assert_eq!(
        told.start_game_template.block_properties,
        shared.start_game_template.block_properties
    );
    assert_eq!(
        fresh.catalog.packet(),
        after
            .ecs
            .world()
            .resource::<types::CraftingCatalogResource>()
            .0
            .packet()
    );
    assert_eq!(
        fresh.actor_properties.packets(),
        after
            .ecs
            .world()
            .resource::<ActorPropertyRegistry>()
            .packets()
    );
    let kinds = |mobs: &MobRegistry| mobs.get("minecraft:cow").is_some();
    assert!(kinds(&fresh.mobs) && kinds(after.ecs.world().resource::<MobRegistry>()));
}
