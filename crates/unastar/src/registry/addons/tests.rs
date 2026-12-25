//! Packs through a real server: what they replace and add, and that nothing
//! they say stops it.

use serde_json::{Value, json};

use super::*;
use crate::command::{CommandRegistry, CommandSource, execute};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::registry::entity::EntityRegistryResource;
use crate::server::game::test_support::tick_until_loaded;
use crate::server::game::types::{
    CraftingCatalogResource, ItemRegistryResource, RecipeRegistryResource, ServerWorldTemplate,
};
use crate::server::game::{GameServer, ServerConfig};
use crate::world::WorldConfig;

pub(crate) fn pack(path: &str, documents: &[(&str, Value)]) -> Pack {
    Pack {
        path: path.to_owned(),
        documents: documents
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string().into_bytes()))
            .collect(),
    }
}

fn server(addons: Addons) -> GameServer {
    let config = ServerConfig {
        world: WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    };
    GameServer::with_addons(config, addons)
}

/// A table that gives `count` of `item`.
fn gives(item: &str, count: u32) -> Value {
    json!({"pools": [{"rolls": 1, "entries": [{"type": "item", "name": item, "weight": 1,
        "functions": [{"function": "set_count", "count": count}]}]}]})
}

pub(crate) fn item(identifier: &str, components: Value) -> Value {
    json!({"format_version": "1.21.100", "minecraft:item": {
        "description": {"identifier": identifier, "menu_category": {"category": "items"}},
        "components": components}})
}

fn recipe(identifier: &str, result: &str) -> Value {
    json!({"format_version": "1.20.10", "minecraft:recipe_shapeless": {
        "description": {"identifier": identifier}, "tags": ["crafting_table"],
        "ingredients": [{"item": "minecraft:stick"}], "unlock": [{"item": "minecraft:stick"}],
        "result": {"item": result}}})
}

/// The vanilla actor `actor` under the name `identifier`, of its class.
pub(crate) fn like(actor: &str, identifier: &str) -> Value {
    let mut document = actor_definitions::get(actor).unwrap().to_json();
    let description = &mut document["minecraft:entity"]["description"];
    description["identifier"] = identifier.into();
    description["runtime_identifier"] = actor.into();
    document
}

/// The vanilla cow with other health, under the name `identifier`.
fn cow(identifier: &str, runtime: Option<&str>, health: i32) -> Value {
    let vanilla = actor_definitions::get("minecraft:cow").unwrap();
    let mut document = vanilla.to_json();
    let entity = &mut document["minecraft:entity"];
    entity["description"]["identifier"] = identifier.into();
    entity["description"]["is_summonable"] = true.into();
    if let Some(runtime) = runtime {
        entity["description"]["runtime_identifier"] = runtime.into();
    }
    entity["components"]["minecraft:health"] = json!({"value": health, "max": health});
    document
}

fn max_health(server: &mut GameServer, identifier: &str) -> f32 {
    let world = server.ecs.world_mut();
    let at = glam::DVec3::new(0.5, 17.0, 0.5);
    let mob = spawn_mob(world, identifier, at, 0.0, SpawnCause::Spawned).unwrap();
    world
        .get::<crate::entity::components::Health>(mob)
        .unwrap()
        .max
}

fn problem(addons: &Addons, parts: &[&str]) {
    let found = |line: &String| parts.iter().all(|part| line.contains(part));
    assert!(
        addons.problems.iter().any(found),
        "{parts:?}: {:?}",
        addons.problems
    );
}

#[test]
fn without_packs_everything_is_vanilla() {
    let mut addons = Addons::default();
    let tables = addons.tables();
    assert!(std::ptr::eq(tables.loot, unastar_data::loot::vanilla()));
    let server = server(addons);
    let items = &server.ecs.world().resource::<ItemRegistryResource>().0;
    assert_eq!(items.len(), unastar_data::items::vanilla().len());
    let definitions = server.ecs.world().resource::<ActorDefinitionRegistry>();
    assert_eq!(
        definitions.iter().count(),
        actor_definitions::vanilla().len()
    );
}

#[test]
fn the_topmost_pack_counts_and_the_rest_stays_vanilla() {
    let addons = Addons::read(vec![
        pack(
            "top",
            &[("loot_tables/entities/cow.json", gives("minecraft:apple", 3))],
        ),
        pack(
            "bottom",
            &[
                ("loot_tables/entities/cow.json", gives("minecraft:bread", 1)),
                ("loot_tables/chests/ours.json", gives("minecraft:stick", 2)),
                ("entities/cow.json", cow("minecraft:cow", None, 31)),
            ],
        ),
    ]);
    assert_eq!(addons.problems(), Vec::<String>::new());
    let mut server = server(addons);
    assert_eq!(max_health(&mut server, "minecraft:cow"), 31.0);
    assert_eq!(max_health(&mut server, "minecraft:pig"), 10.0);
    let world = server.ecs.world_mut();
    let tables = Tables::of(world);
    let count = |name: &str| {
        let table = tables.loot_table(name).unwrap();
        let context = crate::server::game::LootContext::default();
        let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1);
        let drops = unastar_rules::loot::roll(tables.loot, table, &context, &mut rng).unwrap();
        (drops[0].item_id.clone(), drops[0].count)
    };
    assert_eq!(count("entities/cow"), ("minecraft:apple".into(), 3));
    assert_eq!(count("chests/ours"), ("minecraft:stick".into(), 2));
    assert_eq!(
        tables.loot_table("entities/pig"),
        unastar_data::loot::get("entities/pig")
    );
}

#[test]
fn a_new_entity_with_a_vanilla_class_is_listed_and_summoned() {
    let addons = Addons::read(vec![pack(
        "p",
        &[
            ("loot_tables/ours.json", gives("minecraft:apple", 1)),
            ("entities/a.json", {
                let mut ours = cow("ours:cow", Some("minecraft:cow"), 44);
                // A table only the pack has.
                ours["minecraft:entity"]["components"]["minecraft:loot"] =
                    json!({"table": "loot_tables/ours.json"});
                ours
            }),
            ("entities/b.json", cow("ours:classless", None, 10)),
        ],
    )]);
    assert_eq!(addons.problems(), Vec::<String>::new());
    let mut server = server(addons);
    let world = server.ecs.world();
    let entities = &world.resource::<EntityRegistryResource>().0;
    let listed = entities.get_by_name("ours:cow").expect("listed");
    let highest = unastar_data::actor_identifiers::vanilla()
        .iter()
        .map(|vanilla| vanilla.rid)
        .max();
    // After `ours:classless`, by name.
    assert_eq!(Some(listed.runtime_id - 2), highest);
    assert!(listed.is_summonable);
    assert!(entities.get_by_name("ours:classless").is_some());
    let sent = &world.resource::<ServerWorldTemplate>().0.available_entities;
    let sent = &sent.identifier_list.0;
    assert!(sent.windows(8).any(|name| name == b"ours:cow"));

    assert_eq!(max_health(&mut server, "ours:cow"), 44.0);
    // Nobody is there to load the ground.
    let area = "tickingarea add 0 0 0 0 0 0 here";
    let output = execute(server.ecs.world_mut(), CommandSource::server(), area);
    assert!(output.is_success(), "{output:?}");
    let ground = glam::IVec3::new(0, 15, 0);
    tick_until_loaded(&mut server, &[ground], GameServer::tick);
    let line = "summon ours:cow 0 17 0";
    let output = execute(server.ecs.world_mut(), CommandSource::server(), line);
    assert!(output.is_success(), "{output:?}");
}

#[test]
fn new_items_are_registered_told_and_crafted() {
    let addons = Addons::read(vec![pack(
        "p",
        &[
            (
                "items/ruby.json",
                item(
                    "ours:ruby",
                    json!({"minecraft:max_stack_size": 16, "minecraft:icon": "ruby"}),
                ),
            ),
            (
                "items/apple.json",
                item("minecraft:apple", json!({"minecraft:max_stack_size": 5})),
            ),
            ("recipes/ruby.json", recipe("ours:ruby", "ours:ruby")),
        ],
    )]);
    assert_eq!(addons.problems(), Vec::<String>::new());
    let mut server = server(addons);
    let world = server.ecs.world();
    let items = world.resource::<ItemRegistryResource>().0.clone();
    let ruby = items.get_by_name("ours:ruby").unwrap();
    let vanilla = unastar_data::items::vanilla().iter();
    assert_eq!(
        Some(ruby.network_id() - 1),
        vanilla.map(|item| item.network_id).max()
    );
    assert_eq!(ruby.max_stack_size(), 16);
    let apple = items.get_by_name("minecraft:apple").unwrap();
    assert_eq!((apple.network_id(), apple.max_stack_size()), (882, 5));

    let sent = &world.resource::<ServerWorldTemplate>().0.item_registry;
    let sent = sent
        .item_data
        .iter()
        .find(|item| &*item.item_name == "ours:ruby")
        .expect("clients are told");
    assert!(sent.is_component_based);
    let data = unastar_packs::nbt::read_compound(
        "ruby",
        &sent.item_component_data.0,
        unastar_packs::nbt::Encoding::NetworkLittleEndian,
    )
    .unwrap();
    let properties = data
        .get("components")
        .unwrap()
        .get("item_properties")
        .unwrap();
    assert_eq!(properties.get("max_stack_size").unwrap().as_int(), Some(16));
    let icon = properties.get("minecraft:icon").unwrap();
    let texture = icon.get("textures").unwrap().get("default").unwrap();
    assert_eq!(texture.as_str(), Some("ruby"));

    let recipes = &world.resource::<RecipeRegistryResource>().0;
    assert!(recipes.get("ours:ruby").is_some());
    let advertised = world.resource::<CraftingCatalogResource>().0.packet();
    assert!(
        advertised
            .shapeless_recipes
            .iter()
            .any(|recipe| recipe.results[0].id == ruby.network_id())
    );
    // Commands take it, and the join tells clients so.
    let schema = world.resource::<CommandRegistry>().schema().clone();
    assert_eq!(schema.enum_value("Item", "ours:RUBY"), Some("ours:ruby"));
    assert_eq!(schema.enum_value("Item", "ours:nothing"), None);
    let values = &schema.packet().enum_values;
    assert!(values.iter().any(|value| &**value == "ours:ruby"));
    server.tick();
}

/// Every way a document can be wrong costs that document and nothing else.
#[test]
fn broken_documents_are_named_and_left_out() {
    let good = ("recipes/good.json", recipe("ours:good", "minecraft:apple"));
    let mut texts = Addons::read(vec![Pack {
        path: "p".into(),
        documents: vec![
            ("items/text.json".into(), b"{ nope".to_vec()),
            ("items/bytes.json".into(), vec![0xff, 0xfe]),
            (
                "entities/deep.json".into(),
                "[".repeat(100_000).into_bytes(),
            ),
        ],
    }]);
    assert_eq!(texts.problems().len(), 3, "{:?}", texts.problems());
    assert!(texts.items(|_| Ok(())).len() == unastar_data::items::vanilla().len());

    let repairable = json!({"repair_items": [{"items": ["ours:nothing"], "repair_amount": "1"}]});
    let mut addons = Addons::read(vec![pack(
        "p",
        &[
            good,
            (
                "recipes/unknown.json",
                recipe("ours:unknown", "ours:nothing"),
            ),
            ("recipes/empty.json", json!({})),
            ("entities/player.json", cow(PLAYER, None, 1)),
            ("entities/name.json", cow("no name", None, 1)),
            // A class nobody knows, and a table nobody has.
            ("entities/class.json", cow("ours:a", Some("ours:b"), 1)),
            ("entities/pig.json", {
                let mut pig = cow("minecraft:pig", None, 1);
                pig["minecraft:entity"]["components"]["minecraft:loot"] =
                    json!({"table": "loot_tables/nothing.json"});
                pig
            }),
            ("loot_tables/a.json", json!([])),
            ("trading/a.json", json!({"tiers": 3})),
            ("spawn_rules/a.json", json!({"format_version": "1.8.0"})),
            (
                "items/size.json",
                item("ours:size", json!({"minecraft:max_stack_size": 0})),
            ),
            (
                "items/repair.json",
                item("ours:repair", json!({"minecraft:repairable": repairable})),
            ),
            ("items/code.json", item("minecraft:stone", json!({}))),
            ("items/space.json", item("minecraft:ruby", json!({}))),
            (
                "items/fine.json",
                item(
                    "ours:fine",
                    json!({"ours:unknown": 1, "minecraft:throwable": {}, "minecraft:damage": 6}),
                ),
            ),
        ],
    )]);
    // As the server does it, to see what is said.
    let tables = addons.tables();
    let items = Arc::new(addons.items(crate::server::game::check_station_rules));
    let (_, _, mobs) = addons.mobs(&items, tables);
    let mut blocks = BlockRegistry::new();
    blocks.load_vanilla();
    let (recipes, ..) = addons.recipes(&items, &blocks, |_| Ok(()));

    for parts in [
        &["recipes/unknown.json", "ours:nothing"][..],
        &["recipes/empty.json"],
        &["entities/player.json", "minecraft:breathable"],
        &["entities/name.json"],
        &["p/entities/class.json", "ours:a", "ours:b"],
        &[
            "p/entities/pig.json",
            "minecraft:pig",
            "nothing.json",
            "the vanilla one stays",
        ],
        &["loot_tables/a.json"],
        &["trading/a.json"],
        &["spawn_rules/a.json"],
        &["ours:size", "max_stack_size is 0"],
        &["items/repair.json", "ours:nothing"],
        &["minecraft:stone", "in code"],
        &["minecraft:ruby", "namespace"],
        &["ours:fine", "not told of ours:unknown"],
        &["ours:fine", "nothing with minecraft:throwable without"],
    ] {
        problem(&addons, parts);
    }
    assert!(recipes.get("ours:good").is_some());
    assert!(recipes.get("ours:unknown").is_none());
    let fine = items.get_by_name("ours:fine").unwrap();
    assert_eq!(fine.attack_damage(), 7.0);
    assert!(items.get_by_name("ours:repair").is_none());
    assert!(mobs.get("minecraft:pig").is_some());
    assert!(mobs.get("ours:a").is_none());
}

/// Marble as version `extra` of its pack has it: later ones have a state more.
pub(crate) fn marble(extra: bool) -> Value {
    let mut states = json!({"ours:lit": [false, true]});
    if extra {
        states["ours:size"] = json!([1, 2, 3]);
    }
    json!({"format_version": "1.21.100", "minecraft:block": {
        "description": {"identifier": "ours:marble", "states": states,
            "menu_category": {"category": "construction"}},
        "components": {
            "minecraft:destructible_by_mining": {"seconds_to_destroy": 2.5},
            "minecraft:light_emission": 0,
            "minecraft:loot": "loot_tables/marble.json"},
        "permutations": [{"condition": "q.block_state('ours:lit')",
            "components": {"minecraft:light_emission": 15}}]
    }})
}

/// `ours:marble`, and what a piston does to it, if the pack says.
pub(crate) fn marble_that_moves(movement_type: Option<&str>) -> Addons {
    let mut marble = marble(false);
    if let Some(kind) = movement_type {
        let components = &mut marble["minecraft:block"]["components"];
        components["minecraft:movable"] = json!({"movement_type": kind});
    }
    let documents = [
        ("blocks/marble.json", marble),
        ("loot_tables/marble.json", gives("minecraft:apple", 2)),
    ];
    Addons::read(vec![pack("p", &documents)])
}

pub(crate) fn with_marble(extra: bool) -> Addons {
    Addons::read(vec![pack(
        "p",
        &[
            ("blocks/marble.json", marble(extra)),
            ("loot_tables/marble.json", gives("minecraft:apple", 2)),
        ],
    )])
}

fn blocks_of(server: &GameServer) -> Arc<BlockRegistry> {
    let world = server.ecs.world();
    let blocks = world.resource::<crate::server::game::types::BlockRegistryResource>();
    Arc::clone(&blocks.0)
}

#[test]
fn a_packs_block_is_told_placed_and_dropped() {
    use crate::entity::systems::BlockSource;
    let addons = with_marble(false);
    assert_eq!(addons.problems(), Vec::<String>::new());
    let mut server = server(addons);
    let blocks = blocks_of(&server);
    let entry = blocks.get_by_name("ours:marble").expect("registered");
    let (dark, lit) = (entry.default_state_id, entry.default_state_id + 1);
    assert_eq!(unastar_data::light::of(lit).emission, 15);
    let told = blocks.to_block_properties();
    assert!(told.iter().any(|block| &*block.block_name == "ours:marble"));

    // Its item describes it to clients, and a client's names it back.
    let world = server.ecs.world();
    let ids = crate::server::game::types::block_network_ids(world);
    let items = Arc::clone(&world.resource::<ItemRegistryResource>().0);
    let item = items.stack_with_block("ours:marble", 1, &blocks).unwrap();
    assert_eq!(item.runtime_id, dark as i32);
    let wire = ids.to_wire(dark);
    assert_eq!(blocks.network_hash(dark), Some(wire));
    assert_eq!(items.block_from_wire(ids, wire), Some(dark));
    let creative = &world.resource::<ServerWorldTemplate>().0.creative_content;
    let number = item.item().unwrap().network_id();
    let mut listed = creative.entries.iter().map(|entry| &entry.item_instance);
    let listed = listed.find(|item| item.id == number).expect("in the menu");
    assert_eq!(listed.block_runtime_id as u32, wire);

    let area = "tickingarea add 0 0 0 0 0 0 here";
    execute(server.ecs.world_mut(), CommandSource::server(), area);
    let at = glam::IVec3::new(0, 17, 0);
    tick_until_loaded(&mut server, &[at], GameServer::tick);
    let line = r#"setblock 0 17 0 ours:marble ["ours:lit"=true]"#;
    let output = execute(server.ecs.world_mut(), CommandSource::server(), line);
    assert!(output.is_success(), "{output:?}");
    assert_eq!(server.ecs.world().block_at(at), Some(lit));
    let drops = crate::server::game::block_drops(server.ecs.world_mut(), lit, None);
    let drops: Vec<_> = drops.iter().map(|d| (d.item_id(), d.count)).collect();
    assert_eq!(drops, [("minecraft:apple", 2)]);
}

/// A chunk with a pack's block goes through a start without the pack, and one
/// with a later version of it, and the block is there each time.
#[test]
fn a_saved_block_outlives_its_pack_and_takes_new_states() {
    use crate::world::Chunk;
    let first = blocks_of(&server(with_marble(false)));
    let later = blocks_of(&server(with_marble(true)));
    let vanilla = BlockRegistry::vanilla();
    let entry = |blocks: &BlockRegistry| {
        let entry = blocks.get_by_name("ours:marble").unwrap();
        (entry.default_state_id, entry.data)
    };
    let (dark, _) = entry(&first);
    let lit = dark + 1;
    let read = |saved: &[u8], blocks: &BlockRegistry| {
        let mut chunk = Chunk::new(0, 0);
        chunk.decode_subchunk(0, saved).unwrap();
        chunk.define(blocks);
        chunk
    };
    let mut chunk = Chunk::new(0, 0);
    chunk.set_block(1, 2, 3, lit);
    let saved = chunk.encode_subchunk_disk(0).unwrap();
    assert_eq!(read(&saved, &first).get_block(1, 2, 3), lit);

    let without = read(&saved, vanilla);
    let gone = without.get_block(1, 2, 3);
    assert_eq!(
        vanilla.get_by_runtime_id(gone).unwrap().string_id,
        "ours:marble"
    );
    let unknown = vanilla
        .default_state_id_by_name("minecraft:unknown")
        .unwrap();
    assert_eq!(vanilla.network_hash(gone), vanilla.network_hash(unknown));
    let again = without.encode_subchunk_disk(0).unwrap();
    assert_eq!(again, saved, "as it was read");
    // Broken meanwhile, it leaves its item.
    let mut bare = server(Addons::default());
    let drops = crate::server::game::block_drops(bare.ecs.world_mut(), gone, None);
    assert_eq!((drops[0].item_id(), drops.len()), ("ours:marble", 1));

    let state = read(&again, &later).get_block(1, 2, 3);
    let (_, data) = entry(&later);
    use unastar_data::blocks::StateValue;
    assert_eq!(
        data.state_value(state, "ours:lit"),
        Some(StateValue::Byte(1))
    );
    assert_eq!(
        data.state_value(state, "ours:size"),
        Some(StateValue::Int(1))
    );
}

/// Blocks are numbered anew at every start; the stacks of a player are not.
#[test]
fn a_saved_stack_describes_the_block_of_this_start() {
    let server = server(with_marble(false));
    let blocks = blocks_of(&server);
    let items = &server.ecs.world().resource::<ItemRegistryResource>().0;
    let marble = blocks.default_state_id_by_name("ours:marble").unwrap();
    let restored = |item_id: &str, runtime_id| {
        let saved = crate::storage::StoredItemStack {
            item_id: item_id.into(),
            count: 1,
            runtime_id,
            ..Default::default()
        };
        saved.restore(items).unwrap().runtime_id
    };
    for saved in [0, 22_091, 60_000] {
        assert_eq!(restored("ours:marble", saved), marble as i32);
    }
    assert_eq!(restored("minecraft:stick", 60_000), 0);
    assert_eq!(restored("minecraft:stone", 7), 7);
}

#[test]
fn blocks_that_cannot_be_are_left_out() {
    let mut broken = marble(false);
    broken["minecraft:block"]["description"]["identifier"] = "ours:broken".into();
    broken["minecraft:block"]["components"]["minecraft:light_emission"] = 99.into();
    let mut stone = marble(false);
    stone["minecraft:block"]["description"]["identifier"] = "minecraft:stone".into();
    let documents = [
        ("blocks/a.json", broken),
        ("blocks/b.json", stone),
        ("blocks/c.json", marble(false)),
    ];
    let mut addons = Addons::read(vec![pack("p", &documents)]);
    let blocks = addons.blocks(Tables::vanilla());
    assert!(blocks.get_by_name("ours:broken").is_none());
    assert!(blocks.get_by_name("ours:marble").is_some());
    problem(
        &addons,
        &["p/blocks/a.json", "ours:broken", "light_emission"],
    );
    problem(&addons, &["p/blocks/b.json", "cannot replace"]);
    problem(&addons, &["p/blocks/c.json", "drops itself", "marble"]);

    // What it says and nobody here does is named, in a permutation too.
    let mut idle = marble(false);
    let snow = json!({"precipitation_behavior": "snowlogging"});
    idle["minecraft:block"]["permutations"][0]["components"]["minecraft:precipitation_interactions"] =
        snow;
    let mut addons = Addons::read(vec![pack("p", &[("blocks/d.json", idle)])]);
    addons.blocks(Tables::vanilla());
    let all = ["p/blocks/d.json", "does nothing with snowlogging of"];
    problem(&addons, &all);
}

/// An egg for a new entity that wants one, in the menu, and it is of that entity.
#[test]
fn a_new_entity_has_a_spawn_egg() {
    let mut spawnable = cow("ours:cow", Some("minecraft:cow"), 10);
    spawnable["minecraft:entity"]["description"]["is_spawnable"] = true.into();
    let mut hidden = cow("ours:ghost", Some("minecraft:cow"), 10);
    hidden["minecraft:entity"]["description"]["is_spawnable"] = false.into();
    let documents = [("entities/a.json", spawnable), ("entities/b.json", hidden)];
    let server = server(Addons::read(vec![pack("p", &documents)]));
    let world = server.ecs.world();
    let items = &world.resource::<ItemRegistryResource>().0;
    let egg = items.get_by_name("ours:cow_spawn_egg").expect("an egg");
    let hatches = crate::entity::mob::interaction::interact::spawn_egg_actor(egg.identifier());
    assert_eq!(hatches, Some("ours:cow"));
    assert!(items.get_by_name("ours:ghost_spawn_egg").is_none());
    let creative = &world.resource::<ServerWorldTemplate>().0.creative_content;
    let mut entries = creative.entries.iter();
    assert!(entries.any(|entry| entry.item_instance.id == egg.network_id()));
    let numbers = creative
        .entries
        .iter()
        .map(|entry| entry.creative_net_id.id);
    let numbers: HashSet<u32> = numbers.collect();
    assert_eq!(numbers.len(), creative.entries.len(), "each its own");
}

/// An entity that names no vanilla class is what its definition says and nothing
/// more: it lives, thinks and is saved.
#[test]
fn an_entity_without_a_vanilla_class_lives_by_its_definition() {
    use crate::entity::components::{Health, PhysicsBody};
    use crate::entity::definition::attributes::ActorAttributes;
    use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
    use crate::entity::mob::{MobKind, ai::MobBrain};
    let blob = |identifier: &str| {
        json!({"format_version": "1.21.100", "minecraft:entity": {
            "description": {"identifier": identifier, "is_spawnable": true, "is_summonable": true},
            "components": {
                "minecraft:physics": {},
                "minecraft:collision_box": {"width": 0.5, "height": 0.75},
                "minecraft:health": {"value": 7, "max": 7},
                "minecraft:movement": {"value": 0.125},
                "minecraft:movement.basic": {},
                "minecraft:navigation.walk": {},
                "minecraft:behavior.random_stroll": {"priority": 1}}}})
    };
    let documents = [
        ("entities/a.json", blob("ours:blob")),
        ("entities/b.json", blob("ours:other")),
    ];
    let addons = Addons::read(vec![pack("p", &documents)]);
    assert_eq!(addons.problems(), Vec::<String>::new());
    let mut server = server(addons);
    let world = server.ecs.world_mut();
    let egg = world.resource::<ItemRegistryResource>().0.clone();
    assert!(egg.get_by_name("ours:blob_spawn_egg").is_some());
    let at = glam::DVec3::new(0.5, 17.0, 0.5);
    let [mob, other, cow] = ["ours:blob", "ours:other", "minecraft:cow"]
        .map(|name| spawn_mob(world, name, at, 0.0, SpawnCause::Spawned).unwrap());
    let kind =
        |world: &bevy_ecs::prelude::World, mob| Arc::clone(&world.get::<MobKind>(mob).unwrap().0);
    let blob = kind(world, mob);
    assert_eq!(blob.actor_type, None);
    assert!(blob.is_same_kind(&blob));
    assert!(!blob.is_same_kind(&kind(world, other)));
    assert!(!blob.is_same_kind(&kind(world, cow)));
    assert!(world.get::<ActorAttributes>(mob).is_some() && world.get::<MobBrain>(mob).is_some());
    assert_eq!(blob.attributes.names().len(), 9);

    let record = encode_for_tests(world, mob);
    world.despawn(mob);
    let back = restore_mob(world, &record).unwrap();
    assert_eq!(&*kind(world, back).identifier, "ours:blob");
    assert_eq!(world.get::<Health>(back).unwrap().max, 7.0);
    let body = world.get::<PhysicsBody>(back).unwrap();
    assert_eq!((body.width, body.height), (0.5, 0.75));
    for _ in 0..20 {
        server.tick();
    }
}

/// What the server follows of a pack's player counts; the rest is named and stays
/// vanilla.
#[test]
fn a_packs_player_is_followed_in_part() {
    use crate::entity::mob::combat::enchant::Strike;
    use crate::entity::player_life::{PlayerRules, pvp::Swing};
    use crate::server::game::hunger::ExhaustionValues;
    let mut document = actor_definitions::get(PLAYER).unwrap().to_json();
    let entity = &mut document["minecraft:entity"];
    let components = entity["components"].as_object_mut().unwrap();
    components["minecraft:attack"] = json!({"damage": 5});
    components["minecraft:breathable"]["total_supply"] = 30.into();
    components["minecraft:exhaustion_values"]["jump"] = 1.5.into();
    components.remove("minecraft:insomnia");
    components.insert("minecraft:health".into(), json!({"value": 40, "max": 40}));
    components["minecraft:movement"] = json!({"value": 0.5});
    entity["component_groups"]["ours:big"] = json!({"minecraft:scale": {"value": 2}});
    let read = |document: &Value| {
        let documents = [("entities/player.json", document.clone())];
        Addons::read(vec![pack("p", &documents)])
    };
    let addons = read(&document);
    let ignored = "nothing with minecraft:movement, component_groups";
    problem(&addons, &["p/entities/player.json", ignored]);
    assert_eq!(addons.problems().len(), 1);
    let mut server = server(addons);
    let world = server.ecs.world_mut();
    let rules = world.resource::<PlayerRules>();
    assert_eq!((rules.attack, rules.breath.max_air), (5.0, 600));
    assert_eq!((rules.insomnia, rules.height), (None, 1.8_f32 as f64));
    assert_eq!(world.resource::<ExhaustionValues>().jump, 1.5);
    let at = glam::DVec3::new(0.5, 17.0, 0.5);
    let cow = spawn_mob(world, "minecraft:cow", at, 0.0, SpawnCause::Spawned).unwrap();
    let hits = |held: Option<&crate::item::ItemStack>| {
        Strike::of(world, cow, cow, held, Swing::default()).damage
    };
    let sword = crate::item::test_support::stack("minecraft:diamond_sword", 1);
    assert_eq!((hits(None), hits(Some(&sword))), (5.0, 12.0));

    // Who has more air than vanilla knows is saved with what a record can have.
    let (outbound_tx, _packets) = tokio::sync::mpsc::channel(1024);
    let uuid = uuid::Uuid::from_u128(5);
    let player = server
        .spawn_player(crate::server::game::types::PlayerSpawnData {
            session_id: 5,
            display_name: "diver".into(),
            xuid: None,
            uuid: Some(uuid.to_string()),
            runtime_id: 5,
            position: at,
            outbound_tx,
            saved_data: None,
            chunk_radius: 0,
        })
        .unwrap();
    let mut breath = server.ecs.world_mut().entity_mut(player);
    let mut breath = breath
        .get_mut::<crate::entity::player_life::breath::PlayerBreath>()
        .unwrap();
    assert_eq!(breath.air, 600);
    breath.air = 599;
    let saved = crate::server::game::player_record(server.ecs.world(), player).unwrap();
    assert_eq!(saved.1.air, 300);
    // Its health is the pack's, and the record knows only what is vanilla's of it.
    let world = server.ecs.world();
    let health = world
        .get::<crate::entity::components::Health>(player)
        .unwrap();
    assert_eq!((health.current, health.max), (40.0, 40.0));
    assert_eq!((saved.1.health, saved.1.max_health), (20.0, 20.0));
    saved.1.validate(uuid).expect("it can join again");

    // One the server cannot play leaves the vanilla player.
    for (component, body) in [
        ("minecraft:attack", json!({"damage": 1e30})),
        ("minecraft:attack", json!({"damage": [1, 5]})),
        ("minecraft:breathable", json!({"total_supply": -1})),
        ("minecraft:exhaustion_values", json!({"jump": -1})),
        ("minecraft:rideable", json!([])),
        ("minecraft:health", json!({"max": 1e9})),
        ("minecraft:loot", json!({})),
    ] {
        let mut broken = document.clone();
        broken["minecraft:entity"]["components"][component] = body;
        let mut addons = read(&broken);
        problem(&addons, &["p/entities/player.json", component]);
        let vanilla = actor_definitions::get(PLAYER).unwrap();
        assert_eq!(&*addons.player(), &**vanilla, "{component}");
    }
}

/// An egg takes no vanilla item's place, and one of an entity that was left out is
/// not offered.
#[test]
fn eggs_that_would_hatch_nothing_are_not_offered() {
    // Vanilla's evoker is `minecraft:evocation_illager`, its egg is not.
    let mut document = cow("minecraft:evoker", None, 10);
    document["minecraft:entity"]["description"]["is_spawnable"] = true.into();
    let mut broken = cow("ours:broken", None, 10);
    broken["minecraft:entity"]["description"]["is_spawnable"] = true.into();
    broken["minecraft:entity"]["components"]["minecraft:loot"] =
        json!({"table": "loot_tables/nothing.json"});
    let documents = [("entities/a.json", document), ("entities/b.json", broken)];
    let mut addons = Addons::read(vec![pack("p", &documents)]);
    problem(&addons, &["p/entities/a.json", "minecraft namespace"]);
    let tables = addons.tables();
    let items = Arc::new(addons.items(crate::server::game::check_station_rules));
    let vanilla = unastar_data::items::vanilla().iter();
    let native = vanilla.filter(|item| item.identifier == "minecraft:evoker_spawn_egg");
    let native: Vec<i32> = native.map(|item| item.network_id).collect();
    let egg = items.get_by_name("minecraft:evoker_spawn_egg").unwrap();
    assert_eq!([egg.network_id()], native[..]);
    let offered = |addons: &Addons| {
        addons
            .shown
            .iter()
            .any(|s| s.item == "ours:broken_spawn_egg")
    };
    assert!(offered(&addons));
    let (_, _, mobs) = addons.mobs(&items, tables);
    assert!(mobs.get("ours:broken").is_none() && !offered(&addons));
}

/// No box is so large that looking at its cells holds up a tick, whatever scale
/// comes with it, from the start or later.
#[test]
fn entities_are_no_larger_than_the_server_can_move() {
    use crate::entity::components::PhysicsBody;
    use crate::entity::definition::components::{LARGEST_BODY, RawCollisionBox, ScaleConfig};
    let sized = |identifier: &str, width: f32, scale: f32| {
        let mut document = cow(identifier, None, 10);
        let entity = &mut document["minecraft:entity"];
        entity["components"]["minecraft:collision_box"] = json!({"width": width, "height": 1});
        entity["component_groups"]["ours:grown"] = json!({"minecraft:scale": {"value": scale}});
        document
    };
    let documents = [
        ("entities/a.json", sized("ours:wide", 1e6, 1.0)),
        ("entities/b.json", sized("ours:grown", 10.0, 4.0)),
        ("entities/c.json", sized("ours:scaled", 1.0, 1e30)),
        ("entities/d.json", sized("ours:large", 10.0, 3.0)),
    ];
    let mut addons = Addons::read(vec![pack("p", &documents)]);
    let tables = addons.tables();
    let items = Arc::new(addons.items(crate::server::game::check_station_rules));
    let (_, _, mobs) = addons.mobs(&items, tables);
    for (file, name) in [("a", "wide"), ("b", "grown"), ("c", "scaled")] {
        assert!(mobs.get(&format!("ours:{name}")).is_none(), "{name}");
        let file = format!("p/entities/{file}.json");
        problem(&addons, &[file.as_str(), "32"]);
    }
    assert!(mobs.get("ours:large").is_some());

    let documents = [("entities/d.json", sized("ours:large", 10.0, 3.0))];
    let mut server = server(Addons::read(vec![pack("p", &documents)]));
    let world = server.ecs.world_mut();
    let at = glam::DVec3::new(0.5, 17.0, 0.5);
    let mob = spawn_mob(world, "ours:large", at, 0.0, SpawnCause::Spawned).unwrap();
    assert_eq!(world.get::<PhysicsBody>(mob).unwrap().width, 10.0);
    // However it came to that.
    let mut raw = world.get_mut::<RawCollisionBox>(mob).unwrap();
    raw.width = 30.0;
    world.entity_mut(mob).insert(ScaleConfig { value: 1e6 });
    crate::entity::mob::derive::derive_entity(world, mob);
    let body = world.get::<PhysicsBody>(mob).unwrap();
    assert_eq!(body.width, f64::from(LARGEST_BODY));
}

/// An axe is repaired with an ingot, whose name comes later. A third document
/// that is broken makes the pack be read piece by piece.
#[test]
fn what_needs_a_later_document_is_taken_beside_a_broken_one() {
    let repaired = |with: &str| {
        let rows = json!({"repair_items": [{"items": [with], "repair_amount": "10"}]});
        json!({"minecraft:repairable": rows, "minecraft:durability": {"max_durability": 100}})
    };
    let mut addons = Addons::read(vec![pack(
        "p",
        &[
            ("items/a.json", item("ours:axe", repaired("ours:ingot"))),
            (
                "items/b.json",
                item("ours:broken", repaired("ours:nothing")),
            ),
            ("items/c.json", item("ours:ingot", json!({}))),
        ],
    )]);
    let items = addons.items(crate::server::game::check_station_rules);
    assert!(items.get_by_name("ours:axe").is_some());
    assert!(items.get_by_name("ours:ingot").is_some());
    assert!(items.get_by_name("ours:broken").is_none());
    assert_eq!(addons.problems().len(), 1, "{:?}", addons.problems());
    problem(&addons, &["items/b.json", "ours:nothing"]);
}

#[test]
fn a_few_broken_ones_among_many_are_found() {
    let broken = [0, 13, 14, 99];
    let calls = std::cell::Cell::new(0);
    let usable = |numbers: &[u32]| {
        calls.set(calls.get() + 1);
        match numbers.iter().find(|n| broken.contains(n)) {
            Some(n) => Err(format!("{n} is broken")),
            None => Ok(()),
        }
    };
    let (accepted, problems) = accept((0..100).collect(), |n| format!("#{n}"), usable);
    let expected: Vec<u32> = (0..100).filter(|n| !broken.contains(n)).collect();
    assert_eq!(accepted, expected);
    assert_eq!(
        problems,
        [
            "#0: 0 is broken",
            "#13: 13 is broken",
            "#14: 14 is broken",
            "#99: 99 is broken"
        ]
    );
    assert!(calls.get() < 60, "{} tries", calls.get());
}

/// The cameras of a pack are in what everybody who joins is sent, and in the names
/// `/camera` completes.
#[test]
fn cameras_of_a_pack_are_told_to_who_joins() {
    let preset = json!({"format_version": "1.21.90", "minecraft:camera_preset": {
        "identifier": "ours:drone", "inherit_from": "minecraft:free"}});
    let spline = json!({"minecraft:camera_spline": {"identifier": "ours:path", "total_time": 3,
        "control_points": [[0, 70, 0], [5, 71, 0]]}});
    let broken = json!({"minecraft:camera_preset": {}});
    let documents = [
        ("cameras/presets/drone.json", preset),
        ("cameras/presets/broken.json", broken),
        ("camera/splines/path.json", spline),
    ];
    let addons = Addons::read(vec![pack("p", &documents)]);
    problem(&addons, &["p/cameras/presets/broken.json"]);
    let server = server(addons);
    let cameras = Cameras::of(server.ecs.world());
    let (presets, _, splines) = cameras.join_packets();
    let presets = &presets.camera_presets.presets;
    assert!(presets.iter().any(|preset| &*preset.name == "ours:drone"));
    assert_eq!(splines.camera_data_splines.len(), 1);
    let commands = server.ecs.world().resource::<CommandRegistry>();
    let known = &commands.schema().syntax().soft_enums;
    let known = known.iter().find(|known| known.name == "CameraPresets");
    assert!(known.unwrap().values.contains(&"ours:drone".to_owned()));
}

/// A client that numbers its blocks one after the other is told of a pack's too, in the
/// numbers it works out.
#[test]
fn blocks_of_packs_work_with_sequential_numbers() {
    let config = ServerConfig {
        world: WorldConfig::void_spawn_platform(1),
        block_network_ids: BlockNetworkIds::Sequential,
        ..ServerConfig::default()
    };
    let server = GameServer::with_addons(config, with_marble(false));
    let world = server.ecs.world();
    let template = &world.resource::<ServerWorldTemplate>().0;
    assert!(!template.start_game_template.block_network_ids_are_hashes);
    let ids = crate::server::game::types::block_network_ids(world);
    let marble = blocks_of(&server)
        .default_state_id_by_name("ours:marble")
        .unwrap();
    let wire = ids.to_wire(marble);
    assert!(wire < unastar_data::added::FIRST_STATE + 2);
    let items = &world.resource::<ItemRegistryResource>().0;
    assert_eq!(items.block_from_wire(ids, wire), Some(marble));
}
