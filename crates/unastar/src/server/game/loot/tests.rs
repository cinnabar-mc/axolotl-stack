//! Loot adapter tests over the vanilla block and entity tables.
use super::*;
use crate::item::enchant::with_enchantments;
use crate::item::test_support::{VANILLA, stack};
use crate::registry::BlockRegistry;
use crate::server::game::loot_stacks;
use rand::SeedableRng;
use rand::rngs::StdRng;
use std::collections::BTreeSet;
use unastar_rules::loot::{LootDrop, LootError, LootTable};

fn roll(
    table: &LootTable,
    ctx: &LootContext<'_>,
    rng: &mut impl rand::Rng,
) -> Result<Vec<LootDrop>, LootError> {
    unastar_rules::loot::roll(unastar_data::loot::vanilla(), table, ctx, rng)
}

fn block_ctx<'a>(name: &str, tool: Option<&'a ItemStack>) -> LootContext<'a> {
    let block = BlockRegistry::vanilla().get_by_name(name).expect(name);
    LootContext {
        tool,
        block: Some((block, block.default_state_id)),
        ..LootContext::default()
    }
}

fn table(name: &str) -> &'static LootTable {
    unastar_data::loot::get(name).expect(name)
}

fn counts(name: &str, ctx: &LootContext<'_>, seeds: u64) -> Vec<Vec<LootDrop>> {
    (0..seeds)
        .map(|seed| roll(table(name), ctx, &mut StdRng::seed_from_u64(seed)).unwrap())
        .collect()
}

#[test]
fn stone_drops_cobblestone_unless_silk_touched() {
    let pick = stack("minecraft:iron_pickaxe", 1);
    let silk = with_enchantments(&pick, [(Enchantment::SilkTouch, 1)]);
    let mut rng = StdRng::seed_from_u64(1);
    let plain = roll(
        table("blocks/stone"),
        &block_ctx("minecraft:stone", Some(&pick)),
        &mut rng,
    )
    .unwrap();
    assert_eq!(
        plain,
        vec![LootDrop {
            item_id: "minecraft:cobblestone".into(),
            count: 1,
            data: 0,
            ..LootDrop::default()
        }]
    );
    let silky = roll(
        table("blocks/stone"),
        &block_ctx("minecraft:stone", Some(&silk)),
        &mut rng,
    )
    .unwrap();
    assert_eq!(silky[0].item_id, "minecraft:stone");
}

#[test]
fn fortune_multiplies_ore_drops_within_vanilla_bounds() {
    let pick = stack("minecraft:iron_pickaxe", 1);
    let fortune = with_enchantments(&pick, [(Enchantment::Fortune, 3)]);
    let plain = counts(
        "blocks/diamond_ore",
        &block_ctx("minecraft:diamond_ore", Some(&pick)),
        50,
    );
    assert!(plain.iter().all(|d| d
        == &vec![LootDrop {
            item_id: "minecraft:diamond".into(),
            count: 1,
            data: 0,
            ..LootDrop::default()
        }]));
    let lucky = counts(
        "blocks/diamond_ore",
        &block_ctx("minecraft:diamond_ore", Some(&fortune)),
        200,
    );
    let amounts: Vec<u32> = lucky.iter().map(|d| d[0].count).collect();
    assert!(amounts.iter().all(|c| (1..=4).contains(c)));
    assert!(amounts.contains(&4) && amounts.contains(&1));
    let lapis = counts(
        "blocks/lapis_ore",
        &block_ctx("minecraft:lapis_ore", Some(&pick)),
        100,
    );
    assert!(lapis.iter().all(|d| (4..=9).contains(&d[0].count)));
}

#[test]
fn gravel_sometimes_drops_flint_and_leaves_need_shears() {
    let gravel = counts("blocks/gravel", &block_ctx("minecraft:gravel", None), 300);
    let flint = gravel
        .iter()
        .filter(|d| d[0].item_id == "minecraft:flint")
        .count();
    assert!(
        (10..=60).contains(&flint),
        "about 10% flint, got {flint}/300"
    );
    let shears = stack("minecraft:shears", 1);
    let sheared = roll(
        table("blocks/oak_leaves"),
        &block_ctx("minecraft:oak_leaves", Some(&shears)),
        &mut StdRng::seed_from_u64(2),
    )
    .unwrap();
    assert_eq!(
        sheared,
        vec![LootDrop {
            item_id: "minecraft:oak_leaves".into(),
            count: 1,
            data: 0,
            ..LootDrop::default()
        }]
    );
    let by_hand = counts(
        "blocks/oak_leaves",
        &block_ctx("minecraft:oak_leaves", None),
        400,
    );
    assert!(
        by_hand
            .iter()
            .flatten()
            .all(|d| d.item_id != "minecraft:oak_leaves")
    );
    assert!(
        by_hand
            .iter()
            .flatten()
            .any(|d| d.item_id == "minecraft:oak_sapling")
    );
}

#[test]
fn crops_drop_produce_only_when_mature() {
    let block = BlockRegistry::vanilla()
        .get_by_name("minecraft:wheat")
        .unwrap();
    let young = LootContext {
        block: Some((block, block.default_state_id)),
        ..LootContext::default()
    };
    let mature_state = block
        .with_state_value(block.default_state_id, "growth", StateValue::Int(7))
        .unwrap();
    let mature = LootContext {
        block: Some((block, mature_state)),
        ..LootContext::default()
    };
    let mut rng = StdRng::seed_from_u64(5);
    assert_eq!(
        roll(table("blocks/wheat"), &young, &mut rng).unwrap(),
        vec![LootDrop {
            item_id: "minecraft:wheat_seeds".into(),
            count: 1,
            data: 0,
            ..LootDrop::default()
        }]
    );
    // Ripe: one wheat and up to three seeds, sometimes none.
    let mut seeds = std::collections::BTreeSet::new();
    for ripe in counts("blocks/wheat", &mature, 200) {
        assert_eq!(
            (ripe[0].item_id.as_str(), ripe[0].count),
            ("minecraft:wheat", 1)
        );
        assert!(
            ripe[1..]
                .iter()
                .all(|d| d.item_id == "minecraft:wheat_seeds")
        );
        seeds.insert(ripe[1..].iter().map(|d| d.count).sum::<u32>());
    }
    assert_eq!(Vec::from_iter(seeds), [0, 1, 2, 3]);
}

/// Every block table must evaluate without unsupported features, with and
/// without tools and enchantments. Vanilla also ships `blocks/*` tables
/// that no block shares a name with (e.g. `shelf_mushroom_growth_0`,
/// referenced from block JSON); those roll without a block.
#[test]
fn block_tables_only_use_supported_features() {
    let pick = stack("minecraft:diamond_pickaxe", 1);
    let silk = with_enchantments(&pick, [(Enchantment::SilkTouch, 1)]);
    let fortune = with_enchantments(&pick, [(Enchantment::Fortune, 3)]);
    let shears = stack("minecraft:shears", 1);
    let registry = BlockRegistry::vanilla();
    let mut items = crate::registry::ItemRegistry::new();
    items.load_vanilla();
    for table in unastar_data::loot::vanilla()
        .iter()
        .filter(|t| t.name.starts_with("blocks/"))
    {
        let states: Vec<_> = registry
            .get_by_name(&format!("minecraft:{}", &table.name["blocks/".len()..]))
            .map_or_else(
                || vec![None],
                |block| {
                    (block.min_state_id..=block.max_state_id)
                        .map(|state| Some((block, state)))
                        .collect()
                },
            );
        for tool in [
            None,
            Some(&pick),
            Some(&silk),
            Some(&fortune),
            Some(&shears),
        ] {
            for (seed, &block) in states.iter().enumerate() {
                let ctx = LootContext {
                    tool,
                    block,
                    ..LootContext::default()
                };
                let drops = roll(table, &ctx, &mut StdRng::seed_from_u64(seed as u64))
                    .unwrap_or_else(|e| panic!("{}: {e}", table.name));
                for drop in drops {
                    assert!(
                        items.get_by_name(&drop.item_id).is_some(),
                        "{} drops unknown item {}",
                        table.name,
                        drop.item_id
                    );
                }
            }
        }
    }
}

#[test]
fn vanilla_entity_tables_roll_with_looting() {
    let ctx = LootContext {
        killed_by_player: true,
        looting: 3,
        ..LootContext::default()
    };
    let rolls: Vec<Vec<LootDrop>> = (0..50)
        .map(|seed| {
            roll(
                table("entities/spider"),
                &ctx,
                &mut StdRng::seed_from_u64(seed),
            )
            .unwrap()
        })
        .collect();
    let strings: Vec<u32> = rolls
        .iter()
        .flatten()
        .filter(|d| d.item_id == "minecraft:string")
        .map(|d| d.count)
        .collect();
    assert!(
        strings.iter().all(|c| *c <= 5),
        "0-2 plus up to 3 from looting"
    );
    assert!(strings.iter().any(|c| *c > 2), "looting adds string");
}

/// `damaged_by_entity`: a ghast drops its music disc only when a player killed
/// it with a fireball, not with another weapon, nor when the fireball is
/// someone else's.
#[test]
fn a_ghast_drops_its_music_disc_when_killed_with_a_players_fireball() {
    for (killer, damager, discs) in [
        (ActorType::Player, ActorType::Fireball, 1),
        (ActorType::Player, ActorType::Arrow, 0),
        (ActorType::Ghast, ActorType::Fireball, 0),
    ] {
        let ctx = LootContext {
            killed_by_player: killer == ActorType::Player,
            killer: Some(killer),
            damager: Some(damager),
            ..LootContext::default()
        };
        for drops in counts("entities/ghast", &ctx, 20) {
            let dropped = drops
                .iter()
                .filter(|d| d.item_id == "minecraft:music_disc_tears")
                .count();
            assert_eq!(dropped, discs, "{killer:?} with {damager:?}: {drops:?}");
        }
    }
}

/// Every table the vanilla pack ships evaluates, on a player's kill with every
/// fact set and in a container, and every item it rolls exists under its name of
/// today, not a legacy one the registry still holds (`minecraft:dye`, which no
/// ink sac joins). No function is unknown; only the maps give nothing here, in a
/// world without structures.
#[test]
fn every_shipped_table_rolls_and_only_maps_are_refused() {
    let world = crate::server::game::test_support::drops_world(1);
    let recipes = unastar_data::recipes::RecipeRegistry::vanilla().unwrap();
    let kill = LootContext {
        killed_by_player: true,
        killer: Some(ActorType::Player),
        damager: Some(ActorType::Fireball),
        victim: Some(ActorType::Slime),
        looting: 3,
        on_fire: Some(true),
        recipes: Some(&recipes),
        color_index: Some(14),
        mark_variant: Some(0),
        variant: Some(1),
        level: level(Difficulty::Hard, 1.0),
        items: Some(&VANILLA),
        ..LootContext::default()
    };
    let container = LootContext {
        level: level(Difficulty::Easy, 0.0),
        items: Some(&VANILLA),
        ..LootContext::default()
    };
    let mut maps = BTreeSet::new();
    let mut rolled = 0;
    let mut ink = BTreeSet::new();
    for table in unastar_data::loot::vanilla().iter() {
        assert!(table.refused().is_empty(), "{}", table.name);
        // `block_tables_only_use_supported_features` rolls the blocks'.
        if table.name.starts_with("blocks/") {
            continue;
        }
        rolled += 1;
        for ctx in [&kill, &container] {
            let mut rng = StdRng::seed_from_u64(rolled);
            for _ in 0..40 {
                let drops =
                    roll(table, ctx, &mut rng).unwrap_or_else(|e| panic!("{}: {e}", table.name));
                for drop in drops {
                    let stacks = loot_stacks(&world, vec![drop.clone()]);
                    let count: u32 = stacks.iter().map(|stack| u32::from(stack.count)).sum();
                    if drop.explorer_map.is_some() {
                        maps.insert(table.name.as_str());
                        assert_eq!(count, 0, "{}: {drop:?}", table.name);
                        continue;
                    }
                    assert_eq!(count, drop.count, "{}: {drop:?}", table.name);
                    for stack in &stacks {
                        let name = stack.item_id();
                        let today =
                            unastar_data::item_identity::input_alias(name, Some(stack.damage));
                        assert!(
                            today.is_none_or(|item| item.name == name),
                            "{} gives {name}, which is {today:?}",
                            table.name
                        );
                        if name == "minecraft:ink_sac" {
                            ink.insert(table.name.as_str());
                        }
                    }
                }
            }
        }
    }
    assert!(rolled > 200, "{rolled} tables");
    assert!(ink.contains("entities/squid"), "{ink:?}");
    assert_eq!(
        Vec::from_iter(maps),
        [
            "chests/abandoned_camp_common_chest",
            "chests/abandoned_camp_secret_chest",
            "chests/shipwreck",
            "chests/underwater_ruin_big",
            "chests/underwater_ruin_small",
        ]
    );
}

/// The dye of the fishing junk and the stronghold is an ink sac.
#[test]
fn black_dye_of_old_tables_is_an_ink_sac() {
    for stack in functions_on(
        "minecraft:dye",
        serde_json::json!([{"function": "set_data", "data": 0}, {"function": "set_count", "count": 10}]),
    ) {
        assert_eq!((stack.item_id(), stack.damage), ("minecraft:ink_sac", 0));
        assert_eq!(stack.count, 10);
    }
}

/// The stacks 200 rolls of one entry give, with `functions` on `item`.
fn functions_on(item: &str, functions: serde_json::Value) -> Vec<ItemStack> {
    let world = crate::server::game::test_support::drops_world(1);
    let table = unastar_rules::loot::decode_table(
        "test",
        "test",
        &serde_json::json!({"pools": [{"rolls": 1, "entries": [
            {"type": "item", "name": item, "functions": functions}
        ]}]}),
    )
    .unwrap();
    let ctx = LootContext {
        items: Some(&VANILLA),
        ..LootContext::default()
    };
    let mut rng = StdRng::seed_from_u64(17);
    let stacks: Vec<_> = (0..200)
        .flat_map(|_| loot_stacks(&world, roll(&table, &ctx, &mut rng).unwrap()))
        .collect();
    assert_eq!(stacks.len(), 200);
    stacks
}

fn enchanted_with(
    functions: serde_json::Value,
    item: &str,
) -> Vec<(ItemStack, Vec<(Enchantment, u8)>)> {
    functions_on(item, functions)
        .into_iter()
        .map(|stack| {
            let list = crate::item::enchant::enchantment_list(&stack);
            let list = list.iter().map(|e| (e.enchantment, e.level)).collect();
            (stack, list)
        })
        .collect()
}

/// A stray, bogged or parched drops its tipped arrow to a player: the data
/// value is the potion's plus one, as of the arrows they shoot on BDS.
#[test]
fn skeleton_kinds_drop_their_tipped_arrows_to_players() {
    for (mob, data) in [("stray", 18), ("bogged", 26), ("parched", 35)] {
        let name = format!("entities/{mob}");
        let tipped = |ctx: &LootContext<'_>| {
            counts(&name, ctx, 100)
                .iter()
                .flatten()
                .filter(|drop| drop.item_id == "minecraft:arrow" && drop.data != 0)
                .map(|drop| drop.data)
                .collect::<Vec<_>>()
        };
        let by_player = tipped(&LootContext {
            killed_by_player: true,
            ..LootContext::default()
        });
        assert!(by_player.len() > 20, "{mob}: {}", by_player.len());
        assert!(by_player.iter().all(|had| *had == data), "{mob}");
        assert!(tipped(&LootContext::default()).is_empty(), "{mob}");
    }
}

#[test]
fn enchanted_loot_books_become_enchanted_books() {
    use serde_json::json;
    let books = enchanted_with(json!([{"function": "enchant_randomly"}]), "minecraft:book");
    let mut kinds = BTreeSet::new();
    for (stack, list) in &books {
        assert_eq!(stack.item_id(), "minecraft:enchanted_book");
        let [(enchantment, level)] = list[..] else {
            panic!("{list:?}");
        };
        assert!((1..=enchantment.max_level()).contains(&level));
        assert!(
            enchantment != Enchantment::Mending && !enchantment.is_curse(),
            "{enchantment:?} needs treasure"
        );
        kinds.insert(enchantment.id());
    }
    assert!(kinds.len() > 15, "{} kinds", kinds.len());
    let treasure = enchanted_with(
        json!([{"function": "enchant_randomly", "treasure": true}]),
        "minecraft:fishing_rod",
    );
    assert!(
        treasure
            .iter()
            .any(|(_, list)| list[0].0 == Enchantment::Mending)
    );
    for (_, list) in &treasure {
        assert!(!list.iter().any(|(e, _)| *e == Enchantment::Sharpness));
    }

    for (stack, list) in enchanted_with(
        json!([{"function": "enchant_with_levels", "levels": 30, "treasure": true}]),
        "minecraft:book",
    ) {
        assert_eq!(stack.item_id(), "minecraft:enchanted_book");
        assert!(!list.is_empty());
    }
    let traded = enchanted_with(
        json!([{"function": "enchant_book_for_trading", "enchantments": [
            {"name": "breach", "min": 1, "max": 4}, {"name": "density", "min": 2, "max": 5}
        ]}]),
        "minecraft:book",
    );
    let traded = BTreeSet::from_iter(traded.iter().map(|(_, list)| (list[0].0.id(), list[0].1)));
    let (breach, density) = (Enchantment::Breach.id(), Enchantment::Density.id());
    let wanted = (1..=4)
        .map(|level| (breach, level))
        .chain((2..=5).map(|level| (density, level)));
    assert_eq!(traded, BTreeSet::from_iter(wanted));
}

/// `specific_enchants` puts every listed enchantment on, also protections that
/// an anvil would refuse together, as the trial chamber armour lists them.
#[test]
fn specific_enchantments_are_all_put_on() {
    use serde_json::json;
    for (_, list) in enchanted_with(
        json!([{"function": "specific_enchants", "enchants": [
            {"id": "protection", "level": 4}, {"id": "fire_protection", "level": 4}
        ]}]),
        "minecraft:iron_helmet",
    ) {
        assert_eq!(
            list,
            [
                (Enchantment::Protection, 4),
                (Enchantment::FireProtection, 4)
            ]
        );
    }
    let levels: BTreeSet<u8> = enchanted_with(
        json!([{"function": "specific_enchants", "enchants": [
            {"id": "soul_speed", "level": [1, 3]}
        ]}]),
        "minecraft:iron_boots",
    )
    .iter()
    .map(|(_, list)| list[0].1)
    .collect();
    assert_eq!(Vec::from_iter(levels), [1, 2, 3]);
}

/// `set_damage` leaves the given part of the durability; what does not wear
/// stays unworn.
#[test]
fn worn_loot_has_the_given_durability_left() {
    use crate::item::enchant::durability_damage;
    use serde_json::json;
    let worn = json!([{"function": "set_damage", "damage": {"min": 0.3, "max": 0.9}}]);
    for item in ["minecraft:iron_sword", "minecraft:fishing_rod"] {
        let stacks = functions_on(item, worn.clone());
        let max = f64::from(crate::server::game::durability::max_durability(
            stacks[0].item().unwrap(),
        ));
        let left = stacks
            .iter()
            .map(|stack| 1.0 - f64::from(durability_damage(stack)) / max);
        let (least, most) = left.fold((1.0f64, 0.0f64), |(a, b), l| (a.min(l), b.max(l)));
        assert!((0.3..0.35).contains(&least), "{item}: {least}");
        // Damage rounds down.
        assert!((0.85..0.9 + 1.0 / max).contains(&most), "{item}: {most}");
    }
    for stack in functions_on("minecraft:compass", worn) {
        assert!(stack.nbt().is_none());
    }
    let broken = json!([{"function": "set_damage", "damage": 0}]);
    for stack in functions_on("minecraft:iron_sword", broken) {
        let max = crate::server::game::durability::max_durability(stack.item().unwrap());
        assert_eq!(durability_damage(&stack), max - 1, "one use is left");
    }
}

/// Potions, stews and ominous bottles say what they are with their data value.
#[test]
fn loot_drinks_and_stews_carry_their_kind() {
    use serde_json::json;
    let data = |item: &str, functions: serde_json::Value| -> BTreeSet<i16> {
        BTreeSet::from_iter(
            functions_on(item, functions)
                .iter()
                .map(|stack| stack.damage),
        )
    };
    let strong_slowness = json!([{"function": "minecraft:set_potion", "id": "strong_slowness"}]);
    for (item, value) in [
        ("minecraft:potion", 42),
        ("minecraft:lingering_potion", 42),
        ("minecraft:arrow", 43),
    ] {
        assert_eq!(data(item, strong_slowness.clone()), BTreeSet::from([value]));
    }
    assert_eq!(
        data(
            "minecraft:suspicious_stew",
            json!([{"function": "set_stew_effect", "effects": [{"id": 0}, {"id": 3}]}])
        ),
        BTreeSet::from([0, 3])
    );
    assert_eq!(
        data(
            "minecraft:suspicious_stew",
            json!([{"function": "random_aux_value", "values": {"min": 0, "max": 6}}])
        ),
        BTreeSet::from_iter(0..=6)
    );
    assert_eq!(
        data(
            "minecraft:ominous_bottle",
            json!([{"function": "set_ominous_bottle_amplifier", "amplifier": {"min": 2, "max": 4}}])
        ),
        BTreeSet::from_iter(2..=4)
    );
}

/// A captain's banner is the illager banner of BDS's creative inventory, and
/// the trial chamber armour's trims are ones BDS sends.
#[test]
fn banners_and_trims_are_ones_bds_knows() {
    use crate::item::enchant::item_tag;
    use zuri_nbt::NBTTag;
    let world = crate::server::game::test_support::drops_world(1);
    let ctx = LootContext {
        level: level(Difficulty::Hard, 1.0),
        items: Some(&VANILLA),
        ..LootContext::default()
    };
    let rolled = |name: &str| {
        let drops = counts(name, &ctx, 30).into_iter().flatten().collect();
        loot_stacks(&world, drops)
    };
    let mut banners = rolled("entities/pillager_captain_equipment");
    banners.retain(|stack| stack.item_id() == "minecraft:banner");
    assert!(!banners.is_empty());
    for banner in banners {
        assert_eq!(banner.damage, 15);
        let tag = item_tag(&banner).unwrap();
        assert!(matches!(tag.0.get("Type"), Some(NBTTag::Int(kind)) if kind.0 == 1));
    }
    let known = crate::server::game::join_data::trim_data();
    let mut trimmed = 0;
    for name in ["chainmail", "iron", "diamond"] {
        for stack in rolled(&format!("equipment/trial_chamber_{name}")) {
            let tag = item_tag(&stack).unwrap();
            let Some(NBTTag::Compound(trim)) = tag.0.get("Trim") else {
                panic!("{} has no trim", stack.item_id());
            };
            let text = |key: &str| match trim.0.get(key) {
                Some(NBTTag::String(text)) => text.0.clone(),
                other => panic!("{key}: {other:?}"),
            };
            let (material, pattern) = (text("Material"), text("Pattern"));
            assert!(
                known
                    .trim_material_list
                    .iter()
                    .any(|m| *m.material_id == *material)
            );
            assert!(
                known
                    .trim_pattern_list
                    .iter()
                    .any(|p| *p.pattern_id == *pattern)
            );
            trimmed += 1;
        }
    }
    assert!(trimmed > 0);
}

/// `has_variant`, `bool_property` and `biome_has_tag` read the facts of the
/// roll; without them nothing matches.
#[test]
fn actor_and_biome_conditions_read_the_roll() {
    use serde_json::json;
    let when = |condition: serde_json::Value| {
        unastar_rules::loot::decode_table(
            "test",
            "test",
            &json!({"pools": [{"rolls": 1, "conditions": [condition], "entries": [
                {"type": "item", "name": "minecraft:stick"}
            ]}]}),
        )
        .unwrap()
    };
    let passes = |condition: serde_json::Value, ctx: &LootContext<'_>| {
        let drops = roll(&when(condition), ctx, &mut StdRng::seed_from_u64(1)).unwrap();
        !drops.is_empty()
    };
    let jungle = unastar_data::biomes::vanilla()
        .iter()
        .find(|biome| biome.identifier.ends_with("jungle"))
        .unwrap();
    let ctx = LootContext {
        variant: Some(2),
        victim: Some(ActorType::MagmaCube),
        biome_tags: &jungle.tags,
        ..LootContext::default()
    };
    let nowhere = LootContext::default();
    let variant = |value: i32| json!({"condition": "has_variant", "value": value});
    assert!(passes(variant(2), &ctx) && !passes(variant(0), &ctx) && !passes(variant(0), &nowhere));
    let killed = json!({"condition": "entity_killed", "entity_type": "minecraft:magma_cube"});
    assert!(passes(killed.clone(), &ctx) && !passes(killed, &nowhere));
    let tag = |operator: &str, tag: &str| json!({"condition": "biome_has_tag", "operator": operator, "tag": tag});
    assert!(passes(tag("==", "jungle"), &ctx) && !passes(tag("!=", "jungle"), &ctx));
    assert!(passes(tag("!=", "birch"), &ctx) && !passes(tag("==", "birch"), &ctx));
    assert!(passes(tag("!=", "jungle"), &nowhere) && !passes(tag("==", "jungle"), &nowhere));
    let flower = json!({
        "condition": "bool_property", "domain": "minecraft:has_flower", "value": true
    });
    assert!(!passes(flower, &nowhere));
}

/// `killed_by_entity`: a creeper a skeleton killed drops one music disc
/// besides its gunpowder; one a player killed drops none.
#[test]
fn a_creeper_killed_by_a_skeleton_drops_a_music_disc() {
    let by_skeleton = LootContext {
        killer: Some(ActorType::Skeleton),
        ..LootContext::default()
    };
    for drops in counts("entities/creeper", &by_skeleton, 50) {
        let discs = drops
            .iter()
            .filter(|d| d.item_id != "minecraft:gunpowder")
            .count();
        assert_eq!(discs, 1, "{drops:?}");
    }
    let by_player = LootContext {
        killed_by_player: true,
        killer: Some(ActorType::Player),
        ..LootContext::default()
    };
    for drops in counts("entities/creeper", &by_player, 50) {
        assert!(
            drops.iter().all(|d| d.item_id == "minecraft:gunpowder"),
            "{drops:?}"
        );
    }
}

const RARE: [&str; 3] = [
    "minecraft:iron_ingot",
    "minecraft:carrot",
    "minecraft:potato",
];
const DISC: &str = "minecraft:music_disc_lava_chicken";

fn level(difficulty: Difficulty, clamped_regional_difficulty: f32) -> Option<LootLevel> {
    Some(LootLevel {
        difficulty,
        clamped_regional_difficulty,
    })
}

fn zombie_kills(ctx: &LootContext<'_>, seeds: u64) -> Vec<Vec<LootDrop>> {
    counts("entities/zombie", ctx, seeds)
}

fn count_of(drops: &[LootDrop], item: &str) -> u32 {
    drops
        .iter()
        .filter(|d| d.item_id == item)
        .map(|d| d.count)
        .sum()
}

fn rare_rolls(kills: &[Vec<LootDrop>]) -> usize {
    kills
        .iter()
        .filter(|d| RARE.iter().any(|item| count_of(d, item) > 0))
        .count()
}

#[test]
fn zombie_player_kill_drops_flesh_and_rare_produce_at_the_bds_rate() {
    let player = LootContext {
        killed_by_player: true,
        ..LootContext::default()
    };
    let kills = zombie_kills(&player, 4000);
    let flesh: Vec<u32> = kills
        .iter()
        .map(|d| count_of(d, "minecraft:rotten_flesh"))
        .collect();
    assert!(flesh.iter().all(|c| *c <= 2));
    assert!((0..=2).all(|n| flesh.contains(&n)), "0, 1 and 2 flesh");
    let rare = rare_rolls(&kills);
    assert!((65..=140).contains(&rare), "2.5% of 4000: {rare}");
    for item in RARE {
        assert!(kills.iter().any(|d| count_of(d, item) == 1), "{item}");
    }
    assert!(kills.iter().all(|d| count_of(d, DISC) == 0));

    let looting = LootContext {
        looting: 3,
        ..player
    };
    let kills = zombie_kills(&looting, 4000);
    let flesh: Vec<u32> = kills
        .iter()
        .map(|d| count_of(d, "minecraft:rotten_flesh"))
        .collect();
    assert!(flesh.iter().all(|c| *c <= 5), "0-2 plus up to 3");
    assert!(flesh.iter().any(|c| *c > 2), "looting adds flesh");
    let rare = rare_rolls(&kills);
    assert!((170..=280).contains(&rare), "2.5% + 3 × 1%: {rare}");
}

#[test]
fn zombie_killed_by_other_causes_drops_only_flesh() {
    let kills = zombie_kills(&LootContext::default(), 2000);
    assert!(
        kills
            .iter()
            .flatten()
            .all(|d| d.item_id == "minecraft:rotten_flesh")
    );
    let pet = LootContext {
        killed_by_pet: true,
        ..LootContext::default()
    };
    let rare = rare_rolls(&zombie_kills(&pet, 4000));
    assert!((65..=140).contains(&rare), "a pet kill counts: {rare}");
}

#[test]
fn baby_chicken_jockey_drops_the_lava_chicken_disc_only_to_players() {
    let jockey = LootContext {
        killed_by_player: true,
        is_baby: true,
        vehicle: Some(ActorType::Chicken),
        ..LootContext::default()
    };
    assert!(
        zombie_kills(&jockey, 50)
            .iter()
            .all(|d| count_of(d, DISC) == 1)
    );
    for ctx in [
        LootContext {
            killed_by_player: false,
            ..jockey
        },
        LootContext {
            is_baby: false,
            ..jockey
        },
        LootContext {
            vehicle: None,
            ..jockey
        },
        LootContext {
            vehicle: Some(ActorType::Pig),
            ..jockey
        },
    ] {
        assert!(
            zombie_kills(&ctx, 50)
                .iter()
                .all(|d| count_of(d, DISC) == 0)
        );
    }
}

const WEAPONS: [&str; 3] = [
    "minecraft:iron_spear",
    "minecraft:iron_sword",
    "minecraft:iron_shovel",
];

fn is_armour(item: &str) -> bool {
    ["_helmet", "_chestplate", "_leggings", "_boots"]
        .iter()
        .any(|piece| item.ends_with(piece))
}

fn material(item: &str) -> &str {
    &item[..item.rfind('_').expect("armour piece")]
}

fn equipment(level: Option<LootLevel>, seeds: u64) -> Vec<Vec<LootDrop>> {
    let ctx = LootContext {
        level,
        items: Some(&VANILLA),
        ..LootContext::default()
    };
    counts("entities/zombie_equipment", &ctx, seeds)
}

fn armoured(rolls: &[Vec<LootDrop>]) -> usize {
    rolls
        .iter()
        .filter(|d| d.iter().any(|d| is_armour(&d.item_id)))
        .count()
}

#[test]
fn zombie_equipment_needs_normal_or_hard_and_regional_difficulty() {
    // Easy clamps the regional difficulty to 0 and its armour chance is 0.
    assert!(
        equipment(level(Difficulty::Easy, 0.0), 2000)
            .iter()
            .all(Vec::is_empty)
    );
    assert_eq!(armoured(&equipment(level(Difficulty::Easy, 1.0), 2000)), 0);
    let hard = equipment(level(Difficulty::Hard, 1.0), 4000);
    let armour = armoured(&hard);
    assert!((500..=700).contains(&armour), "15% of 4000: {armour}");
    let weapons: Vec<&str> = hard
        .iter()
        .flatten()
        .map(|d| d.item_id.as_str())
        .filter(|item| WEAPONS.contains(item))
        .collect();
    assert!(
        (140..=260).contains(&weapons.len()),
        "5% of 4000: {}",
        weapons.len()
    );
    let spears = weapons.iter().filter(|w| w.ends_with("spear")).count();
    let shovels = weapons.iter().filter(|w| w.ends_with("shovel")).count();
    assert!(spears < shovels, "weights 1:2:3");
    let armour = armoured(&equipment(level(Difficulty::Normal, 0.5), 4000));
    assert!((230..=380).contains(&armour), "7.5% of 4000: {armour}");
    assert_eq!(
        roll(
            table("entities/zombie_equipment"),
            &LootContext::default(),
            &mut StdRng::seed_from_u64(0)
        ),
        Err(LootError::MissingContext("regional difficulty"))
    );
}

#[test]
fn zombie_armour_tiers_give_one_material_chained_from_the_helmet() {
    let mut materials = std::collections::BTreeSet::new();
    let (mut helmets, mut chests) = (0, 0);
    for drops in equipment(level(Difficulty::Hard, 1.0), 20_000) {
        let armour: Vec<&LootDrop> = drops.iter().filter(|d| is_armour(&d.item_id)).collect();
        let Some(first) = armour.first() else {
            continue;
        };
        let set = material(&first.item_id);
        assert!(
            armour.iter().all(|d| material(&d.item_id) == set),
            "{armour:?}"
        );
        let order = ["_helmet", "_chestplate", "_leggings", "_boots"];
        for (piece, suffix) in armour.iter().zip(order) {
            assert!(piece.item_id.ends_with(suffix), "chained order {armour:?}");
        }
        helmets += 1;
        chests += usize::from(armour.len() > 1);
        materials.insert(set.to_owned());
    }
    for set in [
        "minecraft:leather",
        "minecraft:copper",
        "minecraft:golden",
        "minecraft:chainmail",
        "minecraft:iron",
    ] {
        assert!(materials.contains(set), "{set} in {materials:?}");
    }
    // Hard: each further piece follows with 60%.
    let ratio = chests as f32 / helmets as f32;
    assert!((0.55..=0.65).contains(&ratio), "{ratio}");
}

#[test]
fn zombie_gear_is_randomly_enchanted_on_hard() {
    let gear: Vec<LootDrop> = equipment(level(Difficulty::Hard, 1.0), 4000)
        .into_iter()
        .flatten()
        .collect();
    let enchanted = gear.iter().filter(|d| !d.enchantments.is_empty()).count();
    let ratio = enchanted as f32 / gear.len() as f32;
    assert!((0.18..=0.32).contains(&ratio), "25% of pieces: {ratio}");
    for drop in &gear {
        let item = VANILLA.get_by_name(&drop.item_id).unwrap();
        let facts = crate::item::enchanting::item_enchanting(item).unwrap();
        let mut check = Vec::new();
        for e in &drop.enchantments {
            assert!(
                unastar_rules::enchanting::add_enchantment(&mut check, facts.slots, *e),
                "{} cannot carry {e:?}",
                drop.item_id
            );
        }
    }
    assert!(
        equipment(level(Difficulty::Normal, 0.0), 2000)
            .iter()
            .flatten()
            .all(|d| d.enchantments.is_empty())
    );
}

/// Every zombie table, and the tables they reference, evaluates for any
/// killer, difficulty and rider state.
#[test]
fn vanilla_zombie_tables_evaluate() {
    let names = [
        "entities/zombie",
        "entities/zombie_equipment",
        "entities/zombie_rider",
        "entities/zombie_rider_equipment",
    ];
    for name in names {
        for difficulty in [
            Difficulty::Peaceful,
            Difficulty::Easy,
            Difficulty::Normal,
            Difficulty::Hard,
        ] {
            for (player, baby) in [(false, false), (true, false), (true, true)] {
                let ctx = LootContext {
                    killed_by_player: player,
                    is_baby: baby,
                    vehicle: baby.then_some(ActorType::Chicken),
                    level: level(difficulty, 1.0),
                    items: Some(&VANILLA),
                    ..LootContext::default()
                };
                for seed in 0..200 {
                    roll(table(name), &ctx, &mut StdRng::seed_from_u64(seed))
                        .unwrap_or_else(|e| panic!("{name}: {e}"));
                }
            }
        }
    }
}
