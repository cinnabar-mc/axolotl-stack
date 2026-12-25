//! The crafting grid and the recipe book: BDS's recorded recipe-book craft,
//! results with something left over, the multi recipes, and requests that try
//! to make or lose an item.

use std::collections::HashMap;

use jolyne::valentine::{
    EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status,
    ItemStackRequestCerealCraftRecipeAutoActionData, ItemStackRequestCerealCreateActionData,
    ItemStackRequestCerealDropActionData, ItemStackRequestCerealItemNameDescriptorData,
    ItemStackRequestCerealItemTagDescriptorData, ItemStackRequestCerealPlaceActionData,
    ItemStackRequestCerealRecipeIngredientData as Ingredient,
    ItemStackRequestCerealRecipeIngredientDataItemDescriptor as Descriptor,
    ItemStackRequestPacketDataRequestData, McpePacketData, TypedServerNetIdstructRecipeNetIdTag,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use unastar_rules::ids::Enchantment;
use zuri_nbt::NBTTag;

use super::crafts::{Bench, enchanted, multi_recipe, worn};
use super::{Action, consume, craft, slot, take, take_output};
use crate::entity::components::ScreenKind;
use crate::entity::projectile::firework::{Fireworks, Star};
use crate::item::ItemStack;
use crate::item::enchant::{
    durability_damage, enchantment_list, item_tag, with_custom_name, with_durability_damage,
};
use crate::item::test_support::stack;
use crate::server::game::inventory::capture::decode;
use crate::server::game::inventory::replay::{IdMap, assert_response, translate};
use crate::server::game::inventory::test_support::{CRAFTING, recipe_id};

const REPAIR: &str = "00000000-0000-0000-0000-000000000001";
const FIREWORKS: &str = "00000000-0000-0000-0000-000000000002";
const MAIN: Name = Name::Combinedhotbarandinventorycontainer;
const GRID: Name = Name::Craftinginputcontainer;

fn from_book(net_id: u32, crafts: u8, ingredients: Vec<Ingredient>) -> Action {
    Action::CraftRecipeAutoActionData(ItemStackRequestCerealCraftRecipeAutoActionData {
        recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id: net_id },
        numberofrequestedcrafts: crafts,
        ingredients,
        ..Default::default()
    })
}

fn create(index: u8) -> Action {
    Action::CreateActionData(ItemStackRequestCerealCreateActionData {
        results_index: index,
        ..Default::default()
    })
}

fn named(name: &str) -> Ingredient {
    Ingredient {
        item_descriptor: Descriptor::ItemNameDescriptorData(
            ItemStackRequestCerealItemNameDescriptorData {
                full_name: name.into(),
                aux_value: 32767,
                ..Default::default()
            },
        ),
        stack_size: 1,
    }
}

// ── The recipe book ─────────────────────────────────────────────────────────

/// The recipe-book craft BDS 1.26.51 accepted (planks out of 8 oak logs in the
/// hotbar), answered as BDS answered it: `wire_probe.jsonl`, see
/// `crates/valentine/tests/wire_probe_conformance.rs`.
#[test]
fn a_recorded_recipe_book_craft_is_answered_like_bds() {
    let packet = |case: &str| {
        include_str!("../../../../../../../valentine/tests/fixtures/conformance/wire_probe.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|entry| entry["case"] == case)
            .map(|entry| decode(entry["hex"].as_str().unwrap()))
            .unwrap()
    };
    let McpePacketData::ItemStackRequestPacket(mut request) = packet("craft_recipe_auto_request")
    else {
        panic!("a request");
    };
    let McpePacketData::ItemStackResponsePacket(response) = packet("craft_recipe_auto_response")
    else {
        panic!("a response");
    };
    let request = &mut request.requests[0];
    let mut bench = Bench::grid(ScreenKind::Inventory);
    bench.creative = true;
    let logs = bench.carry(0, stack("minecraft:oak_log", 8));
    let mut ids = IdMap::default();
    for action in &mut request.actions {
        match action {
            Action::CraftRecipeAutoActionData(craft) => {
                // Recipe numbering is server-local.
                craft.recipe_net_id.raw_id = recipe_id("minecraft:oak_planks");
            }
            Action::ConsumeActionData(consume) => {
                ids.pair(consume.source.net_id_variant, logs, "the logs");
            }
            _ => {}
        }
    }
    translate(request, &ids);
    let outcome = bench.process(request);
    let ours = outcome.response.expect("answered");
    assert_response(&response.responses[0], ours, &mut ids, "recipe book");
    let planks = bench.main.item(18).unwrap();
    assert_eq!(
        (planks.item_id(), planks.count),
        ("minecraft:oak_planks", 4)
    );
}

/// The refusals BDS 1.26.51 gave the same probe (docs/quirks/bds.md): nothing
/// open, a tag named for an item, and the logs taken from the hotbar's or the
/// inventory's own container instead of the combined one.
#[test]
fn a_recipe_book_craft_is_refused_like_on_bds() {
    let planks = recipe_id("minecraft:oak_planks");
    let request = |logs: i32, ingredient: Ingredient, container: Name, from: u8| {
        move |id| {
            vec![
                from_book(planks, 1, vec![ingredient]),
                consume(container, from, logs, 1),
                take_output(id, 4, 5),
            ]
        }
    };
    let tag = Ingredient {
        item_descriptor: Descriptor::ItemTagDescriptorData(
            ItemStackRequestCerealItemTagDescriptorData {
                item_tag: "minecraft:logs".into(),
                ..Default::default()
            },
        ),
        stack_size: 1,
    };
    let log = || named("minecraft:oak_log");
    let mut bench = Bench::grid(ScreenKind::None);
    let hotbar = bench.carry(0, stack("minecraft:oak_log", 8));
    let inner = bench.carry(9, stack("minecraft:oak_log", 8));
    let closed = request(hotbar, log(), MAIN, 0);
    bench.refuse(Status::Invalidcraftrequest, &[], closed);
    bench.screen = ScreenKind::Inventory;
    for (status, request) in [
        (
            Status::Failedtomatchexpectedallowedanywhereconsumeditem,
            request(hotbar, tag, MAIN, 0),
        ),
        (
            Status::Consumeditemnotallowed,
            request(hotbar, log(), Name::Hotbarcontainer, 0),
        ),
        (
            Status::Cannotremoveitem,
            request(inner, log(), Name::Inventorycontainer, 9),
        ),
    ] {
        bench.refuse(status, &[], request);
    }
    bench.succeed(&[], request(inner, log(), MAIN, 9));
}

/// The server knows what the recipe takes: no less, nothing else, and nothing
/// that is not there.
#[test]
fn a_recipe_book_craft_takes_exactly_its_ingredients() {
    let torch = recipe_id("minecraft:torch");
    let mut bench = Bench::grid(ScreenKind::Inventory);
    let coal = bench.carry(3, stack("minecraft:coal", 5));
    let few = bench.carry(4, stack("minecraft:stick", 1));
    let many = bench.carry(20, stack("minecraft:stick", 9));
    let stone = bench.carry(8, stack("minecraft:stone", 9));
    let out = |id| take_output(id, 8, 0);
    let start = || from_book(torch, 2, Vec::new());
    let unmatched = Status::Failedtomatchexpectedallowedanywhereconsumeditem;

    // Too little of one, of the other, and of both.
    bench.refuse(Status::Failedtovalidatesrcslot, &[], |id| {
        vec![start(), consume(MAIN, 3, coal, 2), out(id)]
    });
    bench.refuse(Status::Expectedanywhereitemnotfullyconsumed, &[], |_| {
        vec![start(), consume(MAIN, 3, coal, 2), consume(MAIN, 4, few, 1)]
    });
    bench.refuse(Status::Expectedanywhereitemnotfullyconsumed, &[], |_| {
        vec![start()]
    });
    // Too much, another item, more than the stack has, none, a stale ID.
    for (status, wrong) in [
        (unmatched, consume(MAIN, 3, coal, 3)),
        (unmatched, consume(MAIN, 8, stone, 2)),
        (Status::Consumedtoomuchfromslot, consume(MAIN, 4, few, 2)),
        (Status::Consumedtoomuchfromslot, consume(MAIN, 3, coal, 0)),
        (
            Status::Mismatchslotexpectedconsumeditemnetidvariant,
            consume(MAIN, 3, coal + 1000, 2),
        ),
    ] {
        bench.refuse(status, &[], |id| vec![start(), wrong, out(id)]);
    }
    // Paid for, and the torches left behind.
    let paid = move || {
        vec![
            start(),
            consume(MAIN, 3, coal, 2),
            consume(MAIN, 4, few, 1),
            consume(MAIN, 20, many, 1),
        ]
    };
    bench.refuse(Status::Error, &[], |_| paid());
    // No craft at all, and a recipe of the furnace.
    bench.refuse(Status::Invalidnumcrafts, &[], |_| {
        vec![from_book(torch, 0, Vec::new())]
    });
    let smelt = recipe_id("minecraft:furnace_iron_ore");
    bench.refuse(Status::Invalidrequestcraftactiontype, &[], |_| {
        vec![from_book(smelt, 1, Vec::new())]
    });

    let request = |id| {
        let mut actions = paid();
        actions.push(out(id));
        actions
    };
    bench.succeed(&[], request);
    let held = |slot: usize| bench.main.item(slot).unwrap().count;
    assert_eq!([held(0), held(3), held(4), held(20)], [8, 3, 0, 8]);
    // The same request again finds one stick gone.
    bench.refuse(
        Status::Mismatchslotexpectedconsumeditemnetidvariant,
        &[],
        request,
    );
}

/// Dyeing keeps the item's data, whatever it is and wherever it is taken from.
#[test]
fn dyeing_keeps_what_the_item_carries() {
    let recipes = &CRAFTING.0.packet().user_data_shapeless_recipes;
    for (from, dye, to) in [
        ("bundle", "red_dye", "red_bundle"),
        ("black_shulker_box", "red_dye", "red_shulker_box"),
        ("red_cushion", "blue_dye", "blue_cushion"),
        ("black_harness", "red_dye", "red_harness"),
    ] {
        let [from, dye, to] = [from, dye, to].map(|name| format!("minecraft:{name}"));
        let recipe = recipes
            .iter()
            .find(|recipe| {
                let named = |index: usize| &*recipe.ingredients[index].descriptor[0].value;
                named(0) == from && named(1) == dye
            })
            .unwrap_or_else(|| panic!("{from} with {dye}"));
        let mut bench = Bench::grid(ScreenKind::Inventory);
        let kept = with_custom_name(&stack(&from, 1), Some("Mine"));
        let item = bench.carry(2, kept.clone());
        let dye = bench.carry(3, stack(&dye, 1));
        bench.succeed(&[], |id| {
            vec![
                from_book(recipe.net_id.raw_id, 1, Vec::new()),
                consume(MAIN, 3, dye, 1),
                consume(MAIN, 2, item, 1),
                take_output(id, 1, 0),
            ]
        });
        let made = bench.main.item(0).unwrap();
        assert_eq!(made.item_id(), to);
        assert_eq!(item_tag(made), item_tag(&kept), "{to}");
    }
}

/// A 3 x 3 recipe needs a crafting table, from the book too.
#[test]
fn the_recipe_book_keeps_to_the_open_grid() {
    let cake = recipe_id("minecraft:cake");
    let mut bench = Bench::grid(ScreenKind::Inventory);
    bench.refuse(Status::Mismatchedcraftingsize, &[], |_| {
        vec![from_book(cake, 1, Vec::new())]
    });
}

// ── More than one result ────────────────────────────────────────────────────

/// Put `count` of what was created into main inventory slot `to`.
fn place(id: i32, count: u8, to: u8) -> Action {
    Action::PlaceActionData(ItemStackRequestCerealPlaceActionData {
        amount: count,
        source: slot(Name::Createdoutputcontainer, 50, id),
        destination: slot(MAIN, to, 0),
        ..Default::default()
    })
}

/// A cake's ingredients in the crafting table's grid, or in the inventory's
/// first slots, and the actions that take them.
fn cake_inputs(bench: &mut Bench, container: Name) -> Vec<Action> {
    let row = |name: &str| stack(name, 1);
    let milk = "minecraft:milk_bucket";
    let [sugar, egg, wheat] = ["minecraft:sugar", "minecraft:egg", "minecraft:wheat"];
    [milk, milk, milk, sugar, egg, sugar, wheat, wheat, wheat]
        .into_iter()
        .zip(0u8..)
        .map(|(name, cell)| {
            let (at, id) = if container == GRID {
                (32 + cell, bench.put(32 + cell, row(name)))
            } else {
                (cell, bench.carry(cell, row(name)))
            };
            consume(container, at, id, 1)
        })
        .collect()
}

#[test]
fn a_cake_gives_its_buckets_back() {
    let cake = recipe_id("minecraft:cake");
    for container in [GRID, MAIN] {
        let mut bench = Bench::grid(ScreenKind::Workbench);
        let inputs = cake_inputs(&mut bench, container);
        let start = || {
            let first = if container == GRID {
                craft(cake, 1)
            } else {
                from_book(cake, 1, Vec::new())
            };
            let mut actions = vec![first];
            actions.extend(inputs.iter().cloned());
            actions
        };
        let then = |rest: Vec<Action>| {
            let mut actions = start();
            actions.extend(rest);
            actions
        };
        // The buckets, or everything, left behind.
        bench.refuse(Status::Error, &[], |id| {
            then(vec![create(0), place(id, 1, 30)])
        });
        bench.refuse(Status::Error, &[], |_| then(Vec::new()));
        // A result twice, one there is not, and one on top of another.
        bench.refuse(Status::Invalidcraftresultindex, &[], |id| {
            then(vec![create(0), place(id, 1, 30), create(0)])
        });
        bench.refuse(Status::Invalidcraftresultindex, &[], |_| {
            then(vec![create(2)])
        });
        bench.refuse(Status::Failedtosetcreateditemoutputslot, &[], |_| {
            then(vec![create(0), create(1)])
        });
        // Results before anything is paid.
        if container == MAIN {
            bench.refuse(Status::Invalidcraftresultindex, &[], |_| {
                vec![from_book(cake, 1, Vec::new()), create(0)]
            });
        }

        bench.succeed(&[], |id| {
            then(vec![
                create(0),
                place(id, 1, 30),
                create(1),
                place(id, 2, 31),
                place(id, 1, 32),
            ])
        });
        let made: Vec<(&str, u8)> = bench
            .main
            .slots()
            .iter()
            .chain(bench.ui.slots())
            .filter(|stack| !stack.is_empty())
            .map(|stack| (stack.item_id(), stack.count))
            .collect();
        let bucket = "minecraft:bucket";
        assert_eq!(made, [("minecraft:cake", 1), (bucket, 2), (bucket, 1)]);
    }
}

/// With no free slot the buckets can be thrown; nothing else is a way to end
/// the request.
#[test]
fn a_full_inventory_loses_nothing() {
    let mut bench = Bench::grid(ScreenKind::Workbench);
    let inputs = cake_inputs(&mut bench, GRID);
    let stones: Vec<i32> = (0..36)
        .map(|slot| bench.carry(slot, stack("minecraft:stone", 64)))
        .collect();
    let cake = recipe_id("minecraft:cake");
    let start = || {
        let mut actions = vec![craft(cake, 1)];
        actions.extend(inputs.iter().cloned());
        actions.push(create(0));
        actions
    };
    let onto = |id, stone| {
        take(
            1,
            slot(Name::Createdoutputcontainer, 50, id),
            slot(MAIN, 0, stone),
        )
    };
    let stone = stones[0];
    bench.refuse(Status::Cannotplaceitem, &[], |id| {
        let mut actions = start();
        actions.push(onto(id, stone));
        actions
    });
    let throw = |id, amount| {
        Action::DropActionData(ItemStackRequestCerealDropActionData {
            amount,
            source: slot(Name::Createdoutputcontainer, 50, id),
            ..Default::default()
        })
    };
    let outcome = bench.run(&[], |id| {
        let mut actions = start();
        actions.extend([throw(id, 1), create(1), throw(id, 3)]);
        actions
    });
    assert_eq!(outcome.response.unwrap().result, Status::Success);
    let thrown: Vec<_> = outcome
        .drops
        .iter()
        .map(|stack| (stack.item_id(), stack.count))
        .collect();
    assert_eq!(thrown, [("minecraft:cake", 1), ("minecraft:bucket", 3)]);
}

// ── Repair ──────────────────────────────────────────────────────────────────

#[test]
fn a_grid_repair_takes_two_of_a_kind_and_keeps_no_enchantment() {
    let repair = multi_recipe(REPAIR);
    let mut bench = Bench::grid(ScreenKind::Inventory);
    let mismatch = Status::Mismatchedrecipeforinputgriditems;
    let request = |a: i32, b: i32, crafts: u8| {
        move |id| {
            vec![
                craft(repair, crafts),
                consume(GRID, 28, a, 1),
                consume(GRID, 31, b, 1),
                take_output(id, 1, 0),
            ]
        }
    };
    let pickaxe = "minecraft:wooden_pickaxe";
    let sharp = with_durability_damage(&enchanted(pickaxe, &[(Enchantment::Efficiency, 1)]), 30);
    let first = bench.put(28, sharp);
    for other in ["minecraft:stone_pickaxe", "minecraft:stick"] {
        let second = bench.put(31, stack(other, 1));
        bench.refuse(mismatch, &[], request(first, second, 1));
    }
    let second = bench.put(31, worn(pickaxe, 40));
    bench.refuse(mismatch, &[], request(first, second, 2));
    bench.put(29, worn(pickaxe, 1));
    bench.refuse(mismatch, &[], request(first, second, 1));
    bench.put(29, ItemStack::empty());

    bench.succeed(&[], request(first, second, 1));
    let made = bench.main.item(0).unwrap();
    // As the captured repair: 59 - (29 + 19 + 2).
    assert_eq!((made.item_id(), durability_damage(made)), (pickaxe, 9));
    assert!(enchantment_list(made).is_empty());
    assert!(bench.held(28).is_empty() && bench.held(31).is_empty());
}

// ── Fireworks ───────────────────────────────────────────────────────────────

/// Craft `cells` (UI slots of the crafting table from its first on) with the
/// fireworks recipe; what comes out, or the refusal.
fn fireworks(cells: &[ItemStack]) -> Result<ItemStack, Status> {
    let recipe = multi_recipe(FIREWORKS);
    let mut bench = Bench::grid(ScreenKind::Workbench);
    let used: Vec<Action> = cells
        .iter()
        .zip(32u8..)
        .map(|(cell, at)| {
            let id = bench.put(at, cell.clone());
            consume(GRID, at, id, 1)
        })
        .collect();
    let rocket = cells.iter().any(|cell| cell.item_id() == "minecraft:paper");
    let outcome = bench.run(&[], |id| {
        let mut actions = vec![craft(recipe, 1)];
        actions.extend(used);
        actions.push(take_output(id, if rocket { 3 } else { 1 }, 0));
        actions
    });
    match outcome.response.unwrap().result {
        Status::Success => Ok(bench.main.item(0).unwrap().clone()),
        refused => Err(refused),
    }
}

/// BDS lists the simplest fireworks as recipes of their own, results included;
/// the multi recipe makes the very same items.
#[test]
fn simple_fireworks_equal_the_captured_recipes() {
    let packet = CRAFTING.0.packet();
    let mut compared = 0;
    for recipe in &packet.shapeless_recipes {
        if !recipe.recipe_id.starts_with("paper_sulphur") {
            continue;
        }
        let cells: Vec<ItemStack> = recipe
            .ingredients
            .iter()
            .map(|ingredient| {
                let name = &*ingredient.descriptor[0].value;
                if name != "minecraft:firework_star" {
                    return stack(name, 1);
                }
                // The captured star of that colour.
                let colour = u32::try_from(ingredient.aux_value).unwrap();
                packet
                    .shapeless_recipes
                    .iter()
                    .find(|star| {
                        star.recipe_id.starts_with("paper_sulphur_dye")
                            && star.results[0].auxvalue == colour
                    })
                    .map(|star| {
                        stack(name, 1)
                            .with_damage(i16::try_from(colour).unwrap())
                            .with_nbt(star.results[0].user_data_buffer.clone())
                    })
                    .expect("a star of each colour")
            })
            .collect();
        let made =
            fireworks(&cells).unwrap_or_else(|status| panic!("{}: {status:?}", recipe.recipe_id));
        let bds = &recipe.results[0];
        let context = &recipe.recipe_id;
        assert_eq!(made.item().unwrap().network_id(), bds.id, "{context}");
        assert_eq!(u16::from(made.count), bds.stacksize, "{context}");
        assert_eq!(made.damage as u32, bds.auxvalue, "{context}");
        assert_eq!(made.user_data(), bds.user_data_buffer, "{context}");
        compared += 1;
    }
    // Twenty dyes, twenty rockets with a star and the plain one.
    assert_eq!(compared, 41);
}

#[test]
fn fireworks_take_shapes_effects_fades_and_more_gunpowder() {
    let one = |name: &str| stack(name, 1);
    let [powder, red, blue] =
        ["gunpowder", "red_dye", "blue_dye"].map(|n| one(&format!("minecraft:{n}")));
    let [dust, diamond, feather] =
        ["glowstone_dust", "diamond", "feather"].map(|n| one(&format!("minecraft:{n}")));
    let mismatch = Err(Status::Mismatchedrecipeforinputgriditems);
    let star_of = |stack: &ItemStack| Star::of(&item_tag(stack).unwrap()).unwrap();

    let cells = [&red, &powder, &blue, &dust, &feather, &diamond].map(Clone::clone);
    let star = fireworks(&cells).unwrap();
    let full = Star {
        dyes: vec![1, 4],
        fade: Vec::new(),
        flicker: true,
        trail: true,
        shape: 4,
    };
    assert_eq!(star_of(&star), full);
    // Red 0xb02e26 and blue 0x3c44aa, channel by channel.
    let Some(NBTTag::Int(colour)) = item_tag(&star).unwrap().0.remove("customColor") else {
        panic!("a colour");
    };
    assert_eq!(colour.0 as u32, 0xff76_3968);

    let fading = fireworks(&[blue.clone(), star.clone(), blue.clone()]).unwrap();
    let fade = Star {
        fade: vec![4, 4],
        ..full.clone()
    };
    assert_eq!(star_of(&fading), fade);

    let paper = one("minecraft:paper");
    let rocket = fireworks(&[
        powder.clone(),
        star.clone(),
        paper.clone(),
        powder.clone(),
        fading.clone(),
        powder.clone(),
    ])
    .unwrap();
    assert_eq!(
        (rocket.item_id(), rocket.count),
        ("minecraft:firework_rocket", 3)
    );
    let carried = Fireworks {
        flight: 3,
        stars: vec![full, fade],
    };
    assert_eq!(Fireworks::of(&rocket), Some(carried));

    let four = [&paper, &powder, &powder, &powder, &powder].map(Clone::clone);
    for refused in [
        &four[..],
        &[paper.clone(), paper.clone(), powder.clone()],
        &[paper.clone(), star.clone()],
        &[paper.clone(), powder.clone(), red.clone()],
        &[powder.clone()],
        &[powder.clone(), powder.clone(), red.clone()],
        &[
            powder.clone(),
            red.clone(),
            feather.clone(),
            feather.clone(),
        ],
        &[powder.clone(), red.clone(), one("minecraft:stone")],
        &[star.clone(), powder.clone(), red.clone()],
        &[star.clone(), star.clone(), red.clone()],
        &[star.clone(), feather],
    ] {
        assert_eq!(fireworks(refused), mismatch);
    }
}

// ── Whatever a client sends ─────────────────────────────────────────────────

/// What a pile of items is worth in planks.
fn worth<'a>(stacks: impl Iterator<Item = &'a ItemStack>) -> u32 {
    let worth = HashMap::from([
        ("minecraft:oak_log", 4),
        ("minecraft:oak_planks", 1),
        // Four planks make one.
        ("minecraft:crafting_table", 4),
    ]);
    stacks
        .filter(|stack| !stack.is_empty())
        .map(|stack| worth[stack.item_id()] * u32::from(stack.count))
        .sum()
}

/// Ten thousand crafts and moves, most of them bent in some place: no request
/// makes or loses an item, whether it is taken or refused.
#[test]
fn no_request_makes_or_loses_an_item() {
    let planks = recipe_id("minecraft:oak_planks");
    let table = CRAFTING
        .0
        .packet()
        .shaped_recipes
        .iter()
        .find(|recipe| {
            &*recipe.recipe_id == "minecraft:WorkBench_recipeId" && &*recipe.tag == "crafting_table"
        })
        .expect("advertised")
        .net_id
        .raw_id;
    let mut rng = StdRng::seed_from_u64(1);
    let mut bench = Bench::grid(ScreenKind::Inventory);
    let restock = |bench: &mut Bench| {
        for slot in 0..36 {
            bench.carry(slot, ItemStack::empty());
        }
        for cell in 28..32 {
            bench.put(cell, ItemStack::empty());
        }
        bench.carry(0, stack("minecraft:oak_log", 40));
        bench.carry(1, stack("minecraft:oak_planks", 33));
        bench.put(28, stack("minecraft:oak_log", 20));
    };
    restock(&mut bench);
    let [mut crafted, mut refused] = [0, 0];
    for round in 0..10_000 {
        if round % 20 == 0 {
            restock(&mut bench);
        }
        let actions = |rng: &mut StdRng, bench: &Bench, id: i32| {
            let cell = |rng: &mut StdRng| -> (Name, u8, i32) {
                if rng.gen_bool(0.5) {
                    let at = rng.gen_range(0..6u8);
                    (MAIN, at, bench.main.item(at.into()).unwrap().net_id)
                } else {
                    let at = rng.gen_range(28..32u8);
                    (GRID, at, bench.held(at).net_id)
                }
            };
            let crafts = rng.gen_range(1..4u8);
            let output = |rng: &mut StdRng, amount: u8| {
                let (name, at, net_id) = cell(rng);
                take(
                    amount,
                    slot(Name::Createdoutputcontainer, 50, id),
                    slot(name, at, net_id),
                )
            };
            let mut actions = match rng.gen_range(0..4) {
                0 => {
                    let log = bench.held(28).net_id;
                    let taken = consume(GRID, 28, log, crafts);
                    vec![craft(planks, crafts), taken, output(rng, 4 * crafts)]
                }
                1 => {
                    let log = bench.main.item(0).unwrap().net_id;
                    let taken = consume(MAIN, 0, log, crafts);
                    vec![
                        from_book(planks, crafts, Vec::new()),
                        taken,
                        output(rng, 4 * crafts),
                    ]
                }
                2 => {
                    let wood = bench.main.item(1).unwrap().net_id;
                    let taken = consume(MAIN, 1, wood, 4 * crafts);
                    vec![
                        from_book(table, crafts, Vec::new()),
                        taken,
                        output(rng, crafts),
                    ]
                }
                _ => {
                    let (from, to) = (cell(rng), cell(rng));
                    let amount = rng.gen_range(0..70);
                    vec![take(
                        amount,
                        slot(from.0, from.1, from.2),
                        slot(to.0, to.1, to.2),
                    )]
                }
            };
            // Bend it: leave an action out, repeat one, or change an amount.
            if rng.gen_bool(0.6) {
                let at = rng.gen_range(0..actions.len());
                match rng.gen_range(0..4) {
                    0 => drop(actions.remove(at)),
                    1 => {
                        let to = rng.gen_range(0..=actions.len());
                        actions.insert(to, actions[at].clone());
                    }
                    2 => {
                        let extra = output(rng, crafts);
                        actions.insert(at, extra);
                    }
                    _ => match &mut actions[at] {
                        Action::TakeActionData(take) => take.amount = rng.gen_range(0..80),
                        Action::ConsumeActionData(consume) => {
                            consume.amount = rng.gen_range(0..80);
                        }
                        Action::CraftRecipeActionData(craft) => {
                            craft.numberofrequestedcrafts = rng.gen_range(0..70);
                        }
                        Action::CraftRecipeAutoActionData(craft) => {
                            craft.numberofrequestedcrafts = rng.gen_range(0..70);
                        }
                        _ => {}
                    },
                }
            }
            actions
        };
        let id = -1 - 2 * round;
        let actions = actions(&mut rng, &bench, id);
        let crafts = !matches!(actions[..], [] | [Action::TakeActionData(_)]);
        let everything = |bench: &Bench| worth(bench.main.slots().iter().chain(bench.ui.slots()));
        let before = everything(&bench);
        let outcome = bench.process(&ItemStackRequestPacketDataRequestData {
            actions: actions.clone(),
            ..super::request(id, Vec::new(), &[])
        });
        assert!(outcome.drops.is_empty());
        assert_eq!(everything(&bench), before, "round {round}: {actions:?}");
        match outcome.response.unwrap().result {
            Status::Success if crafts => crafted += 1,
            Status::Success => {}
            _ => refused += 1,
        }
    }
    // Both ways were walked.
    assert!(crafted > 300, "{crafted} crafts");
    assert!(refused > 2_000, "{refused} refusals");
}
