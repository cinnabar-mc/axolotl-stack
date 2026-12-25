//! The crafting grid and the recipe book: BDS's recorded recipe-book craft,
//! results with something left over, the multi recipes, and requests that try
//! to make or lose an item.

use std::collections::BTreeMap;

use jolyne::valentine::{
    EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status,
    ItemStackRequestCerealCraftRecipeAutoActionData, ItemStackRequestCerealCreateActionData,
    ItemStackRequestCerealDropActionData, ItemStackRequestCerealItemNameDescriptorData,
    ItemStackRequestCerealItemTagDescriptorData, ItemStackRequestCerealPlaceActionData,
    ItemStackRequestCerealRecipeIngredientData as Ingredient,
    ItemStackRequestCerealRecipeIngredientDataItemDescriptor as Descriptor,
    ItemStackRequestPacketDataRequestData, McpePacketData, ShapelessRecipePayload,
    TypedServerNetIdstructRecipeNetIdTag,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use unastar_rules::ids::Enchantment;
use zuri_nbt::{NBTTag, tag};

use super::crafts::{Bench, enchanted, multi_recipe, worn};
use super::{Action, consume, craft, slot, take, take_output};
use crate::block_entity::item_to_nbt;
use crate::entity::components::ScreenKind;
use crate::entity::projectile::firework::{Fireworks, Star};
use crate::item::ItemStack;
use crate::item::enchant::{
    durability_damage, enchantment_list, item_tag, with_custom_name, with_durability_damage,
    with_item_tag,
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

/// What the recipe book makes stacks with what the player found.
#[test]
fn a_recipe_book_craft_goes_onto_found_items() {
    let mut bench = Bench::grid(ScreenKind::Inventory);
    let log = bench.carry(3, stack("minecraft:oak_log", 1));
    let found = bench.carry(8, stack("minecraft:oak_planks", 60));
    bench.succeed(&[], |id| {
        vec![
            from_book(recipe_id("minecraft:oak_planks"), 1, Vec::new()),
            consume(MAIN, 3, log, 1),
            take(
                4,
                slot(Name::Createdoutputcontainer, 50, id),
                slot(MAIN, 8, found),
            ),
        ]
    });
    assert_eq!(bench.main.item(8).unwrap().count, 64);
    assert!(bench.main.item(3).unwrap().is_empty());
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
        std::slice::from_ref(&powder),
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

/// What one of `item` is made of, in kinds of matter no recipe below changes.
/// Dyes are used up, so they are of no kind.
fn matter(item: &str) -> Vec<(&str, i64)> {
    match item.trim_start_matches("minecraft:") {
        "oak_log" => vec![("wood", 4)],
        "oak_planks" => vec![("wood", 1)],
        "crafting_table" => vec![("wood", 4)],
        "wooden_sword" => vec![("wood", 2), ("stick", 1)],
        "milk_bucket" | "bucket" => vec![("bucket", 1)],
        "cake" => vec![("wheat", 3), ("sugar", 2), ("egg", 1)],
        "red_dye" => Vec::new(),
        box_ if box_.ends_with("shulker_box") => vec![("box", 1)],
        bundle if bundle.ends_with("bundle") => vec![("bundle", 1)],
        // Sticks, wheat and what lies in the boxes.
        other => vec![(other, 1)],
    }
}

type Tally = BTreeMap<String, i64>;

/// Adds every item in `compound`, which there are `times` of.
fn tally_nested(out: &mut Tally, compound: &tag::Compound, times: i64) {
    let mut times = times;
    if let (Some(NBTTag::String(name)), Some(NBTTag::Byte(count))) =
        (compound.0.get("Name"), compound.0.get("Count"))
    {
        times *= i64::from(count.0);
        for (kind, units) in matter(&name.0) {
            *out.entry(kind.to_owned()).or_default() += units * times;
        }
    }
    for value in compound.0.values() {
        match value {
            NBTTag::Compound(inner) => tally_nested(out, inner, times),
            NBTTag::List(list) => {
                for value in &list.0 {
                    if let NBTTag::Compound(inner) = value {
                        tally_nested(out, inner, times);
                    }
                }
            }
            _ => {}
        }
    }
}

/// All matter in `stacks`, that in boxes and bundles too.
fn tally<'a>(stacks: impl Iterator<Item = &'a ItemStack>) -> Tally {
    let mut out = Tally::new();
    for stack in stacks.filter(|stack| !stack.is_empty()) {
        let count = i64::from(stack.count);
        for (kind, units) in matter(stack.item_id()) {
            *out.entry(kind.to_owned()).or_default() += units * count;
        }
        if let Some(data) = item_tag(stack) {
            tally_nested(&mut out, &data, count);
        }
    }
    out
}

fn everything(bench: &Bench) -> Tally {
    tally(bench.main.slots().iter().chain(bench.ui.slots()))
}

/// One `item` (a box or a bundle) that holds `held`.
fn holding(item: &str, held: &[ItemStack]) -> ItemStack {
    let key = if item.ends_with("bundle") {
        "storage_item_component_content"
    } else {
        "Items"
    };
    let held = held
        .iter()
        .map(|stack| NBTTag::Compound(item_to_nbt(stack)))
        .collect();
    let data = [(key.to_owned(), NBTTag::List(tag::List(held)))];
    with_item_tag(&stack(item, 1), tag::Compound(data.into_iter().collect()))
}

fn dye_recipe(item: &str) -> u32 {
    let recipes = &CRAFTING.0.packet().user_data_shapeless_recipes;
    let named = |recipe: &ShapelessRecipePayload, index: usize, name: &str| {
        &*recipe.ingredients[index].descriptor[0].value == name
    };
    recipes
        .iter()
        .find(|recipe| named(recipe, 0, item) && named(recipe, 1, "minecraft:red_dye"))
        .unwrap_or_else(|| panic!("{item} takes red dye"))
        .net_id
        .raw_id
}

/// Two boxes or bundles dyed in one recipe-book request share one user data, so
/// they have to be alike: otherwise one's contents would come out twice and the
/// other's never. One by one each keeps its own.
#[test]
fn dyeing_two_at_once_never_mixes_their_contents() {
    let gold = stack("minecraft:gold_ingot", 12);
    let gems = stack("minecraft:diamond", 3);
    for item in ["minecraft:undyed_shulker_box", "minecraft:bundle"] {
        let recipe = dye_recipe(item);
        let full = holding(item, std::slice::from_ref(&gold));
        let other = holding(item, std::slice::from_ref(&gems));
        let empty = stack(item, 1);
        for (first, second, alike) in [
            (&full, &empty, false),
            (&empty, &full, false),
            (&full, &other, false),
            (&other, &full, false),
            (&empty, &empty, true),
            (&full, &full, true),
        ] {
            let mut bench = Bench::grid(ScreenKind::Inventory);
            let a = bench.carry(9, first.clone());
            let b = bench.carry(10, second.clone());
            let dye = bench.carry(11, stack("minecraft:red_dye", 2));
            let before = everything(&bench);
            let both = |id| {
                vec![
                    from_book(recipe, 2, Vec::new()),
                    consume(MAIN, 9, a, 1),
                    consume(MAIN, 11, dye, 2),
                    consume(MAIN, 10, b, 1),
                    take_output(id, 1, 0),
                    take_output(id, 1, 1),
                ]
            };
            if alike {
                bench.succeed(&[], both);
            } else {
                bench.refuse(Status::Mismatchslotexpectedconsumeditem, &[], both);
                for (to, from, id) in [(0, 9, a), (1, 10, b)] {
                    bench.succeed(&[], |request| {
                        vec![
                            from_book(recipe, 1, Vec::new()),
                            consume(MAIN, from, id, 1),
                            consume(MAIN, 11, dye, 1),
                            take_output(request, 1, to),
                        ]
                    });
                }
            }
            assert_eq!(everything(&bench), before);
            let made = [0, 1].map(|slot| item_tag(bench.main.item(slot).unwrap()));
            assert_eq!(made, [item_tag(first), item_tag(second)], "{item}");
        }

        // A dyed one does not pay for an undyed one, in either order.
        let red = item
            .replace("undyed", "red")
            .replace(":bundle", ":red_bundle");
        for dyed_first in [true, false] {
            let mut bench = Bench::grid(ScreenKind::Inventory);
            let (dyed, plain) = (holding(&red, std::slice::from_ref(&gold)), full.clone());
            let [first, second] = if dyed_first {
                [dyed, plain]
            } else {
                [plain, dyed]
            };
            let a = bench.carry(9, first);
            let b = bench.carry(10, second);
            let dye = bench.carry(11, stack("minecraft:red_dye", 2));
            let wrong = Status::Failedtomatchexpectedallowedanywhereconsumeditem;
            bench.refuse(wrong, &[], |id| {
                vec![
                    from_book(recipe, 2, Vec::new()),
                    consume(MAIN, 9, a, 1),
                    consume(MAIN, 10, b, 1),
                    consume(MAIN, 11, dye, 2),
                    take_output(id, 1, 0),
                    take_output(id, 1, 1),
                ]
            });
        }
        // Two in the grid are no recipe.
        let mut bench = Bench::grid(ScreenKind::Inventory);
        let a = bench.put(28, full.clone());
        let b = bench.put(29, empty.clone());
        let dye = bench.put(30, stack("minecraft:red_dye", 2));
        bench.refuse(Status::Mismatchedrecipeforinputgriditems, &[], |id| {
            vec![
                craft(recipe, 1),
                consume(GRID, 28, a, 1),
                consume(GRID, 29, b, 1),
                consume(GRID, 30, dye, 1),
                take_output(id, 1, 0),
            ]
        });
    }
}

/// A furnace's recipe is for the furnace: neither the grid nor the book smelts.
#[test]
fn a_furnace_recipe_is_not_crafted_by_hand() {
    let smelt = recipe_id("minecraft:furnace_iron_ore");
    for screen in [ScreenKind::Inventory, ScreenKind::Workbench] {
        let mut bench = Bench::grid(screen);
        let cell = if screen == ScreenKind::Workbench {
            32
        } else {
            28
        };
        let ore = bench.put(cell, stack("minecraft:iron_ore", 1));
        bench.refuse(Status::Invalidrequestcraftactiontype, &[], |id| {
            vec![
                craft(smelt, 1),
                consume(GRID, cell, ore, 1),
                take_output(id, 1, 0),
            ]
        });
    }
}

/// A recipe the random requests craft: what lies in which cell of the crafting
/// table, and how many of each result a craft makes.
struct Known {
    id: u32,
    cells: Vec<(u8, &'static str)>,
    makes: &'static [u8],
    /// What it makes does not stack.
    single: bool,
}

fn known() -> Vec<Known> {
    let crafting_table = CRAFTING.0.packet().shaped_recipes.iter().find(|recipe| {
        &*recipe.recipe_id == "minecraft:WorkBench_recipeId" && &*recipe.tag == "crafting_table"
    });
    let [log, planks, stick] = ["oak_log", "oak_planks", "stick"];
    let [milk, sugar, egg, wheat] = ["milk_bucket", "sugar", "egg", "wheat"];
    let recipe =
        |id: u32, cells: &[(u8, &'static str)], makes: &'static [u8], single: bool| Known {
            id,
            cells: cells.to_vec(),
            makes,
            single,
        };
    let cake = [milk, milk, milk, sugar, egg, sugar, wheat, wheat, wheat];
    let cake: Vec<_> = (0u8..).zip(cake).collect();
    vec![
        recipe(recipe_id("minecraft:oak_planks"), &[(4, log)], &[4], false),
        recipe(
            crafting_table.expect("advertised").net_id.raw_id,
            &[(0, planks), (1, planks), (3, planks), (4, planks)],
            &[1],
            false,
        ),
        recipe(
            recipe_id("minecraft:wooden_sword"),
            &[(0, planks), (3, planks), (6, stick)],
            &[1],
            true,
        ),
        recipe(recipe_id("minecraft:cake"), &cake, &[1, 3], true),
        recipe(
            dye_recipe("minecraft:undyed_shulker_box"),
            &[(0, "undyed_shulker_box"), (5, "red_dye")],
            &[1],
            true,
        ),
        recipe(
            dye_recipe("minecraft:bundle"),
            &[(2, "bundle"), (1, "red_dye")],
            &[1],
            true,
        ),
    ]
}

/// The inventory as a client shows it while it writes one request.
struct View {
    request: i32,
    /// Each slot's stack, and whether this request changed it.
    main: Vec<(ItemStack, bool)>,
    free: Vec<u8>,
}

impl View {
    fn new(bench: &Bench, request: i32, rng: &mut StdRng) -> Self {
        let main: Vec<_> = bench
            .main
            .slots()
            .iter()
            .map(|stack| (stack.clone(), false))
            .collect();
        let mut free: Vec<u8> = (0u8..)
            .zip(&main)
            .filter(|(_, (stack, _))| stack.is_empty())
            .map(|(slot, _)| slot)
            .collect();
        for last in (1..free.len()).rev() {
            free.swap(last, rng.gen_range(0..=last));
        }
        Self {
            request,
            main,
            free,
        }
    }

    /// Up to `wanted`, at least `least`, of `item` from some slot: the slot, the
    /// ID the client knows it by, and how many.
    fn take(
        &mut self,
        rng: &mut StdRng,
        item: &str,
        least: u8,
        wanted: u8,
    ) -> Option<(u8, i32, u8)> {
        let start = rng.gen_range(0..self.main.len());
        let slot = (0..self.main.len())
            .map(|step| (start + step) % self.main.len())
            .find(|slot| {
                let (stack, _) = &self.main[*slot];
                stack.item_id().trim_start_matches("minecraft:") == item && stack.count >= least
            })?;
        let (stack, changed) = &mut self.main[slot];
        let id = if *changed { self.request } else { stack.net_id };
        let taken = wanted.min(stack.count);
        *changed = true;
        let left = stack.count - taken;
        *stack = std::mem::take(stack).with_count(left);
        Some((u8::try_from(slot).unwrap(), id, taken))
    }
}

/// An honest request for `crafts` crafts of `recipe`; `None` when the player
/// has not got the ingredients.
fn honest(
    rng: &mut StdRng,
    view: &mut View,
    recipe: &Known,
    crafts: u8,
    book: bool,
) -> Option<Vec<Action>> {
    let mut actions = Vec::new();
    if book {
        actions.push(from_book(recipe.id, crafts, Vec::new()));
        for (_, item) in &recipe.cells {
            let mut owed = crafts;
            while owed > 0 {
                let (slot, id, paid) = view.take(rng, item, 1, owed)?;
                actions.push(consume(MAIN, slot, id, paid));
                owed -= paid;
            }
        }
    } else {
        for (cell, item) in &recipe.cells {
            let (from, id, moved) = view.take(rng, item, crafts, crafts)?;
            actions.push(take(moved, slot(MAIN, from, id), slot(GRID, 32 + cell, 0)));
        }
        actions.push(craft(recipe.id, crafts));
        for (cell, _) in &recipe.cells {
            actions.push(consume(GRID, 32 + cell, view.request, crafts));
        }
    }
    for (index, makes) in (0u8..).zip(recipe.makes) {
        if recipe.makes.len() > 1 {
            actions.push(create(index));
        }
        let mut left = makes * crafts;
        // Only the first result of a cake is one that does not stack.
        let piece = if recipe.single && index == 0 { 1 } else { left };
        while left > 0 {
            let created = slot(Name::Createdoutputcontainer, 50, view.request);
            actions.push(if rng.gen_bool(0.1) {
                Action::DropActionData(ItemStackRequestCerealDropActionData {
                    amount: piece,
                    source: created,
                    ..Default::default()
                })
            } else {
                take(piece, created, slot(MAIN, view.free.pop()?, 0))
            });
            left -= piece;
        }
    }
    Some(actions)
}

/// Leave an action out, repeat or move one, put a stray move in, or change a
/// number.
fn bend(rng: &mut StdRng, actions: &mut Vec<Action>, bench: &Bench) {
    let at = rng.gen_range(0..actions.len());
    match rng.gen_range(0..5) {
        0 => drop(actions.remove(at)),
        1 => {
            let to = rng.gen_range(0..=actions.len());
            actions.insert(to, actions[at].clone());
        }
        2 => {
            let moved = actions.remove(at);
            let to = rng.gen_range(0..=actions.len());
            actions.insert(to, moved);
        }
        3 => {
            let [from, to] = [0; 2].map(|_: u8| {
                let at = rng.gen_range(0..36u8);
                slot(MAIN, at, bench.main.item(at.into()).unwrap().net_id)
            });
            let amount = rng.gen_range(0..70);
            actions.insert(at, take(amount, from, to));
        }
        _ => {
            let number = rng.gen_range(0..80);
            match &mut actions[at] {
                Action::TakeActionData(take) => take.amount = number,
                Action::DropActionData(drop) => drop.amount = number,
                Action::ConsumeActionData(consume) => consume.amount = number,
                Action::CreateActionData(create) => create.results_index = number,
                Action::CraftRecipeActionData(craft) => craft.numberofrequestedcrafts = number,
                Action::CraftRecipeAutoActionData(craft) => {
                    craft.numberofrequestedcrafts = number;
                }
                _ => {}
            }
        }
    }
}

/// Everything the recipes of [`known`] need, with three boxes and three bundles
/// that hold different things.
fn restock(bench: &mut Bench) {
    let one = |item: &str, count| stack(&format!("minecraft:{item}"), count);
    let mut stacks = vec![
        one("oak_log", 20),
        one("oak_log", 7),
        one("oak_planks", 30),
        one("oak_planks", 11),
        one("stick", 9),
        one("sugar", 9),
        one("egg", 5),
        one("wheat", 15),
        one("red_dye", 9),
    ];
    stacks.extend((0..6).map(|_| one("milk_bucket", 1)));
    for item in ["minecraft:undyed_shulker_box", "minecraft:bundle"] {
        stacks.extend([
            holding(item, &[one("gold_ingot", 9), one("emerald", 2)]),
            stack(item, 1),
            holding(item, &[one("diamond", 3)]),
        ]);
    }
    stacks.resize(36, ItemStack::empty());
    for (slot, stack) in (0u8..).zip(stacks) {
        bench.carry(slot, stack);
    }
    for cell in 32..41 {
        bench.put(cell, ItemStack::empty());
    }
}

/// Thousands of crafts in the grid and from the book, two requests written at
/// once as in one packet, most of them bent in some place: none makes or loses
/// an item, nor one inside a box, whether it is taken or refused.
#[test]
fn no_request_makes_or_loses_an_item() {
    let known = known();
    let mut rng = StdRng::seed_from_u64(1);
    let mut bench = Bench::grid(ScreenKind::Workbench);
    let mut honest_crafts = BTreeMap::new();
    let mut refused = 0;
    for round in 0..4_000 {
        if round % 4 == 0 {
            restock(&mut bench);
        }
        // Both are written from what the client sees now, so the second may
        // name what the first uses up.
        let requests: Vec<_> = [0, 1]
            .into_iter()
            .filter_map(|which| {
                let id = -1 - 2 * (2 * round + which);
                let kind = rng.gen_range(0..known.len());
                let (crafts, book) = (rng.gen_range(1..4), rng.gen_bool(0.5));
                let mut view = View::new(&bench, id, &mut rng);
                let mut actions = honest(&mut rng, &mut view, &known[kind], crafts, book)?;
                let bent = rng.gen_bool(0.6);
                if bent {
                    bend(&mut rng, &mut actions, &bench);
                }
                Some((id, actions, (!bent).then_some((kind, book))))
            })
            .collect();
        for (id, actions, whole) in requests {
            let before = everything(&bench);
            let outcome = bench.process(&ItemStackRequestPacketDataRequestData {
                actions: actions.clone(),
                ..super::request(id, Vec::new(), &[])
            });
            let mut after = everything(&bench);
            // What a craft in the grid made and nobody took is gone, as on BDS.
            let elsewhere = outcome.drops.iter().chain(&outcome.wasted);
            for (kind, units) in tally(elsewhere) {
                *after.entry(kind).or_default() += units;
            }
            assert_eq!(after, before, "round {round}: {actions:?}");
            match (outcome.response.unwrap().result, whole) {
                (Status::Success, Some(craft)) => *honest_crafts.entry(craft).or_insert(0) += 1,
                (Status::Success, None) => {}
                _ => refused += 1,
            }
        }
    }
    // Every recipe was crafted in the grid and from the book.
    for kind in 0..known.len() {
        for book in [false, true] {
            let crafted = honest_crafts.get(&(kind, book)).copied().unwrap_or(0);
            assert!(crafted >= 10, "recipe {kind}, book {book}: {crafted}");
        }
    }
    assert!(refused > 500, "{refused} refusals");
}
