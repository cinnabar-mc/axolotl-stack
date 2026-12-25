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

fn pack(path: &str, documents: &[(&str, Value)]) -> Pack {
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

fn item(identifier: &str, components: Value) -> Value {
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
    assert_eq!(Some(listed.runtime_id - 1), highest);
    assert!(listed.is_summonable);
    assert!(entities.get_by_name("ours:classless").is_none());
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
        &["entities/player.json", "not supported"],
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
        &["ours:fine", "nothing with minecraft:throwable"],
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

/// An axe is repaired with an ingot, whose name comes later. A third document
/// that is broken makes the pack be read piece by piece.
#[test]
fn what_needs_a_later_document_is_taken_beside_a_broken_one() {
    let repaired = |with: &str| {
        let rows = json!({"repair_items": [{"items": [with], "repair_amount": 10}]});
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
