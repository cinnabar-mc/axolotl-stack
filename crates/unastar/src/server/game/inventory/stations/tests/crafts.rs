//! Station crafts the captures do not cover: requests that claim another
//! output, price, offer or slot, and the rules around the captured cases.

use std::time::Instant;

use glam::IVec3;
use jolyne::valentine::{
    EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status,
    ItemStackRequestCerealCraftLoomActionData, ItemStackRequestCerealCraftResultsActionData,
    ItemStackRequestCerealItemNameDescriptorData,
    ItemStackRequestCerealNetworkItemInstanceDescriptorData as ClaimedResult,
    ItemStackRequestCerealNetworkItemInstanceDescriptorDataItemDescriptor as ClaimedItem,
    ItemStackRequestPacketDataRequestData,
};
use unastar_rules::enchanting::EnchantmentInstance;
use unastar_rules::ids::Enchantment;

use super::replay::recipe_id;
use super::{Action, anvil_work, consume, craft, grind, request, slot, take, take_output};
use crate::entity::components::{
    ArmourInventory, Inventory, PlayerUi, ScreenKind, StationKind, StationScreen,
};
use crate::item::ItemStack;
use crate::item::enchant::{
    custom_name, durability_damage, enchantment_list, item_tag, repair_cost, with_custom_name,
    with_durability_damage, with_enchantments, with_repair_cost,
};
use crate::item::enchanting::Offer;
use crate::item::test_support::{VANILLA, stack};
use crate::server::game::inventory::engine::{
    Context, Outcome, RequestIdAssignments, Stores, process,
};
use crate::server::game::inventory::stations::anvil::{self, Work};
use crate::server::game::inventory::stations::enchanting::{Offered, PlayerEnchanting};
use crate::server::game::inventory::stations::grindstone::{self, Ground};
use crate::server::game::inventory::stations::{StationUse, smithing};
use crate::server::game::inventory::test_support::{
    self, CRAFTING, STATION_RULES, station_context,
};

const SWORD: &str = "minecraft:iron_sword";
const BOOK: &str = "minecraft:enchanted_book";

pub(super) fn enchanted(name: &str, list: &[(Enchantment, u8)]) -> ItemStack {
    with_enchantments(&stack(name, 1), list.iter().copied())
}

pub(super) fn worn(name: &str, damage: i32) -> ItemStack {
    with_durability_damage(&stack(name, 1), damage)
}

fn levels(stack: &ItemStack) -> Vec<(Enchantment, u8)> {
    enchantment_list(stack)
        .into_iter()
        .map(|e| (e.enchantment, e.level))
        .collect()
}

/// A survival player at a station.
pub(super) struct Bench {
    pub(super) main: Inventory,
    armor: ArmourInventory,
    offhand: ItemStack,
    pub(super) ui: Inventory,
    cache: RequestIdAssignments,
    pub(super) screen: ScreenKind,
    pub(super) creative: bool,
    levels: i32,
    offered: Option<Offered>,
    next: i32,
}

impl Bench {
    /// A player with its inventory or a crafting table open.
    pub(super) fn grid(screen: ScreenKind) -> Self {
        Self {
            screen,
            ..Self::new(StationKind::Anvil)
        }
    }

    fn new(kind: StationKind) -> Self {
        Self {
            main: Inventory::new(36),
            armor: ArmourInventory::default(),
            offhand: ItemStack::empty(),
            ui: PlayerUi::default().0,
            cache: RequestIdAssignments::default(),
            screen: ScreenKind::Station(StationScreen {
                kind,
                at: IVec3::ZERO,
                outlives_block: false,
            }),
            creative: false,
            levels: 30,
            offered: None,
            next: -1,
        }
    }

    /// Put `stack` into UI slot `slot`; its stack network ID.
    pub(super) fn put(&mut self, slot: u8, stack: ItemStack) -> i32 {
        let slot = usize::from(slot);
        self.ui.set_item(slot, stack).unwrap();
        self.ui.item(slot).unwrap().net_id
    }

    /// Put `stack` into main inventory slot `slot`; its stack network ID.
    pub(super) fn carry(&mut self, slot: u8, stack: ItemStack) -> i32 {
        let slot = usize::from(slot);
        self.main.set_item(slot, stack).unwrap();
        self.main.item(slot).unwrap().net_id
    }

    pub(super) fn held(&self, slot: u8) -> &ItemStack {
        self.ui.item(usize::from(slot)).unwrap()
    }

    /// Run one request; `actions` gets its ID.
    pub(super) fn run(
        &mut self,
        strings: &[&str],
        actions: impl FnOnce(i32) -> Vec<Action>,
    ) -> Outcome {
        let id = self.next;
        self.next -= 2;
        self.process(&request(id, actions(id), strings))
    }

    pub(super) fn process(&mut self, request: &ItemStackRequestPacketDataRequestData) -> Outcome {
        let mut station = station_context(self.levels);
        station.offered = self.offered.as_ref();
        process(
            request,
            &mut Stores {
                main: &mut self.main,
                armor: &mut self.armor,
                offhand: &mut self.offhand,
                ui: &mut self.ui,
                block: None,
                left: Vec::new(),
            },
            &mut self.cache,
            &Context {
                screen: self.screen,
                creative: self.creative,
                can_drop: true,
                now: Instant::now(),
                creative_item: &|_| None,
                crafting: &CRAFTING.1,
                mount: &crate::entity::mob::mounts::screen::NO_MOUNT,
                station,
            },
        )
    }

    /// Every stack with its slot and stack network ID.
    fn contents(&self) -> Vec<(ItemStack, i32)> {
        self.main
            .slots()
            .iter()
            .chain(self.ui.slots())
            .map(|stack| (stack.clone(), stack.net_id))
            .collect()
    }

    /// Run a request that must be answered `status` and change nothing.
    pub(super) fn refuse(
        &mut self,
        status: Status,
        strings: &[&str],
        actions: impl FnOnce(i32) -> Vec<Action>,
    ) {
        let before = self.contents();
        let outcome = self.run(strings, actions);
        let response = outcome.response.expect("answered");
        assert_eq!(response.result, status);
        assert!(response.containers.is_none());
        assert_eq!(outcome.station_use, None);
        assert!(outcome.drops.is_empty());
        assert_eq!(self.contents(), before);
    }

    /// Run a request that must succeed; the station work it did.
    pub(super) fn succeed(
        &mut self,
        strings: &[&str],
        actions: impl FnOnce(i32) -> Vec<Action>,
    ) -> Option<StationUse> {
        let outcome = self.run(strings, actions);
        assert_eq!(outcome.response.expect("answered").result, Status::Success);
        outcome.station_use
    }
}

fn rename(input: i32) -> impl Fn(i32) -> Vec<Action> {
    move |id| {
        vec![
            anvil_work(),
            consume(Name::Anvilinputcontainer, 1, input, 1),
            take_output(id, 1, 0),
        ]
    }
}

// ── Anvil ───────────────────────────────────────────────────────────────────

#[test]
fn anvil_work_must_be_affordable() {
    let mut bench = Bench::new(StationKind::Anvil);
    let input = bench.put(1, stack("minecraft:stick", 1));
    bench.levels = 0;
    bench.refuse(Status::Invalidcraftresult, &["S"], rename(input));
    bench.levels = 1;
    let used = bench.succeed(&["S"], rename(input));
    assert_eq!(used, Some(StationUse::Anvil { levels: 1 }));
    assert_eq!(
        custom_name(bench.main.item(0).unwrap()).as_deref(),
        Some("S")
    );
    assert!(bench.held(1).is_empty());

    // Too expensive for any survival player, not in creative.
    let mut bench = Bench::new(StationKind::Anvil);
    let input = bench.put(1, with_repair_cost(&stack(SWORD, 1), 39));
    bench.levels = 1000;
    bench.refuse(Status::Invalidcraftresult, &["X"], rename(input));
    bench.creative = true;
    bench.levels = 0;
    let used = bench.succeed(&["X"], rename(input));
    assert_eq!(used, Some(StationUse::Anvil { levels: 40 }));
}

#[test]
fn an_anvil_request_must_take_exactly_its_inputs_and_output() {
    let mut bench = Bench::new(StationKind::Anvil);
    let pickaxe = bench.put(1, worn("minecraft:iron_pickaxe", 200));
    let ingots = bench.put(2, stack("minecraft:iron_ingot", 5));
    let input = |amount| consume(Name::Anvilinputcontainer, 1, pickaxe, amount);
    let material = |amount| consume(Name::Anvilmaterialcontainer, 2, ingots, amount);
    // 200 damage needs four ingots: no fewer, no more, and both inputs.
    bench.refuse(Status::Expecteditemslotnotfullyconsumed, &[""], |id| {
        vec![anvil_work(), input(1), material(1), take_output(id, 1, 0)]
    });
    bench.refuse(Status::Consumedtoomuchfromslot, &[""], |id| {
        vec![anvil_work(), input(1), material(5), take_output(id, 1, 0)]
    });
    bench.refuse(Status::Expecteditemslotnotfullyconsumed, &[""], |id| {
        vec![anvil_work(), material(4), take_output(id, 1, 0)]
    });
    // Inputs taken out from under the craft.
    bench.refuse(Status::Mismatchslotexpectedconsumeditem, &[""], |id| {
        vec![
            anvil_work(),
            take(
                1,
                slot(Name::Anvilinputcontainer, 1, pickaxe),
                slot(Name::Hotbarcontainer, 5, 0),
            ),
            input(1),
            material(4),
            take_output(id, 1, 0),
        ]
    });
    // The output left behind, taken twice, or two crafts in one request.
    bench.refuse(Status::Error, &[""], |_| {
        vec![anvil_work(), input(1), material(4)]
    });
    bench.refuse(Status::Failedtovalidatesrcslot, &[""], |id| {
        vec![
            anvil_work(),
            input(1),
            material(4),
            take_output(id, 1, 0),
            take_output(id, 1, 1),
        ]
    });
    bench.refuse(Status::Actionrequestnotallowed, &[""], |id| {
        vec![
            anvil_work(),
            input(1),
            material(4),
            take_output(id, 1, 0),
            anvil_work(),
        ]
    });
    // A stale stack ID, and an output without any craft.
    bench.refuse(
        Status::Mismatchslotexpectedconsumeditemnetidvariant,
        &[""],
        |id| {
            vec![
                anvil_work(),
                consume(Name::Anvilinputcontainer, 1, pickaxe + 1000, 1),
                material(4),
                take_output(id, 1, 0),
            ]
        },
    );
    bench.refuse(Status::Failedtovalidatesrcslot, &[""], |id| {
        vec![take_output(id, 1, 0)]
    });

    // The client's idea of the result counts for nothing.
    let claim = Action::CraftResultsActionData(ItemStackRequestCerealCraftResultsActionData {
        craft_results: vec![ClaimedResult {
            item_descriptor: ClaimedItem::ItemNameDescriptorData(
                ItemStackRequestCerealItemNameDescriptorData {
                    full_name: "minecraft:netherite_pickaxe".into(),
                    ..Default::default()
                },
            ),
            stacksize: 64,
            ..Default::default()
        }],
        ..Default::default()
    });
    let used = bench.succeed(&[""], |id| {
        vec![
            anvil_work(),
            claim,
            input(1),
            material(4),
            take_output(id, 1, 0),
        ]
    });
    assert_eq!(used, Some(StationUse::Anvil { levels: 4 }));
    let made = bench.main.item(0).unwrap();
    assert_eq!((made.item_id(), made.count), ("minecraft:iron_pickaxe", 1));
    assert_eq!(durability_damage(made), 0);
    assert!(bench.held(1).is_empty());
    assert_eq!(bench.held(2).count, 1);
}

fn work(target: &ItemStack, material: &ItemStack, name: Option<&str>) -> Option<Work> {
    anvil::work(target, material, name, &STATION_RULES.repairs)
}

#[test]
fn names_change_clear_and_stay_short() {
    let none = ItemStack::empty();
    let stick = stack("minecraft:stick", 5);
    let named = work(&stick, &none, Some("S")).unwrap();
    assert_eq!((named.levels, named.target_used), (1, 5));
    assert_eq!((named.output.count, repair_cost(&named.output)), (5, 0));
    // The same name, no name, or an empty one on an unnamed item.
    assert_eq!(work(&named.output, &none, Some("S")), None);
    assert_eq!(work(&stick, &none, None), None);
    assert_eq!(work(&stick, &none, Some("")), None);
    let cleared = work(&named.output, &none, Some("")).unwrap();
    assert_eq!(custom_name(&cleared.output), None);
    let long = "x".repeat(30);
    assert!(work(&stick, &none, Some(&long)).is_some());
    assert_eq!(work(&stick, &none, Some(&format!("{long}x"))), None);
    assert_eq!(work(&none, &stick, Some("S")), None);
}

#[test]
fn repair_materials_come_from_the_packs() {
    let repair = |item: &str, material: &str| {
        work(&worn(item, 30), &stack(material, 64), None)
            .map(|work| (durability_damage(&work.output), work.material_used))
    };
    // A spear's own component, by name and by tag.
    assert_eq!(
        repair("minecraft:iron_spear", "minecraft:iron_ingot"),
        Some((0, 1))
    );
    for (spear, material) in [
        ("wooden", "birch_planks"),
        ("stone", "cobblestone"),
        ("copper", "copper_ingot"),
        ("golden", "gold_ingot"),
        ("diamond", "diamond"),
        ("netherite", "netherite_ingot"),
    ] {
        let spear = format!("minecraft:{spear}_spear");
        assert!(
            repair(&spear, &format!("minecraft:{material}")).is_some(),
            "{spear}"
        );
        assert_eq!(repair(&spear, "minecraft:stick"), None, "{spear}");
    }
    // The other items of its tier.
    assert!(repair("minecraft:stone_axe", "minecraft:blackstone").is_some());
    assert!(repair("minecraft:diamond_chestplate", "minecraft:diamond").is_some());
    assert_eq!(repair(SWORD, "minecraft:gold_ingot"), None);
    // Items without such a tier (public reference), a quarter a unit: a mace
    // has a diamond tool's tier and another material.
    for (item, material, units) in [
        ("minecraft:leather_boots", "minecraft:leather", 2),
        ("minecraft:chainmail_leggings", "minecraft:iron_ingot", 1),
        ("minecraft:turtle_helmet", "minecraft:turtle_scute", 1),
        ("minecraft:elytra", "minecraft:phantom_membrane", 1),
        ("minecraft:mace", "minecraft:breeze_rod", 1),
        ("minecraft:shield", "minecraft:cherry_planks", 1),
    ] {
        assert_eq!(repair(item, material), Some((0, units)), "{item}");
        assert_eq!(repair(item, "minecraft:diamond"), None, "{item}");
    }
    // Nothing to repair.
    let whole = stack("minecraft:iron_pickaxe", 1);
    assert_eq!(work(&whole, &stack("minecraft:iron_ingot", 1), None), None);
}

#[test]
fn enchantments_merge_only_where_they_fit() {
    use Enchantment::{Efficiency, Fortune, Looting, Protection, Sharpness, Smite, Unbreaking};
    // A lower level adds nothing, an equal one at the maximum neither.
    let merged = work(
        &enchanted(SWORD, &[(Sharpness, 5), (Unbreaking, 3)]),
        &enchanted(SWORD, &[(Sharpness, 5), (Unbreaking, 1), (Looting, 1)]),
        None,
    )
    .unwrap();
    assert_eq!(
        levels(&merged.output),
        [(Sharpness, 5), (Unbreaking, 3), (Looting, 1)]
    );
    assert_eq!((merged.levels, repair_cost(&merged.output)), (4, 1));
    // Protection does not go on a sword, Smite not beside Sharpness.
    let book = enchanted(BOOK, &[(Protection, 3), (Smite, 1), (Looting, 2)]);
    let merged = work(&enchanted(SWORD, &[(Sharpness, 1)]), &book, None).unwrap();
    assert_eq!(levels(&merged.output), [(Sharpness, 1), (Looting, 2)]);
    assert_eq!(merged.levels, 4);
    let useless = enchanted(BOOK, &[(Protection, 1)]);
    assert_eq!(work(&stack(SWORD, 1), &useless, Some("Named")), None);
    // Books merge with books, but not into a plain one or from an item.
    let merged = work(&enchanted(BOOK, &[(Looting, 2)]), &book, None).unwrap();
    assert_eq!(
        levels(&merged.output),
        [(Looting, 3), (Protection, 3), (Smite, 1)]
    );
    assert_eq!(work(&stack("minecraft:book", 1), &book, None), None);
    let sword = enchanted(SWORD, &[(Sharpness, 1)]);
    assert_eq!(work(&book, &sword, None), None);
    // Shears take a tool's enchantments, but no Fortune.
    let tools = enchanted(BOOK, &[(Efficiency, 4), (Fortune, 3), (Unbreaking, 3)]);
    let merged = work(&stack("minecraft:shears", 1), &tools, None).unwrap();
    assert_eq!(levels(&merged.output), [(Efficiency, 4), (Unbreaking, 3)]);
    // A level above the maximum, from edited NBT, is cut to it.
    let edited = enchanted(BOOK, &[(Sharpness, 200)]);
    let merged = work(&stack(SWORD, 1), &edited, None).unwrap();
    assert_eq!(levels(&merged.output), [(Sharpness, 5)]);
}

#[test]
fn an_edited_penalty_cannot_overflow_the_price() {
    let edited = with_repair_cost(&stack(SWORD, 1), i32::MAX);
    let book = with_repair_cost(&enchanted(BOOK, &[(Enchantment::Looting, 1)]), i32::MAX);
    let work = work(&edited, &book, Some("X")).unwrap();
    assert_eq!(work.levels, i32::MAX);
    assert_eq!(repair_cost(&work.output), i32::MAX);
}

// ── Grindstone ──────────────────────────────────────────────────────────────

fn ground(input: &ItemStack, additional: &ItemStack) -> Option<Ground> {
    grindstone::grind(input, additional, &VANILLA, &STATION_RULES.repairs)
}

#[test]
fn grinding_strips_an_item_but_never_a_curse() {
    use Enchantment::{Sharpness, Vanishing};
    let none = ItemStack::empty();
    let sword = with_custom_name(&enchanted(SWORD, &[(Sharpness, 3)]), Some("Blade"));
    let sword = with_durability_damage(&with_repair_cost(&sword, 3), 40);
    for result in [ground(&sword, &none), ground(&none, &sword)] {
        let result = result.unwrap();
        assert_eq!(result.value, 23);
        assert!(levels(&result.output).is_empty());
        assert_eq!(repair_cost(&result.output), 0);
        assert_eq!(custom_name(&result.output).as_deref(), Some("Blade"));
        assert_eq!(durability_damage(&result.output), 40);
    }
    let cursed = enchanted(SWORD, &[(Sharpness, 2), (Vanishing, 1)]);
    assert_eq!(ground(&cursed, &none), None);
    assert_eq!(ground(&worn(SWORD, 9), &cursed), None);
    // Nothing to strip, and nothing at all.
    assert_eq!(ground(&stack(SWORD, 1), &none), None);
    assert_eq!(ground(&none, &none), None);
    // An enchanted book becomes a plain one.
    let book = ground(&enchanted(BOOK, &[(Sharpness, 1)]), &none).unwrap();
    assert_eq!(book.output, stack("minecraft:book", 1));
    // Two different items, or two that do not wear.
    assert_eq!(
        ground(&worn(SWORD, 9), &worn("minecraft:iron_axe", 9)),
        None
    );
    let shelf = enchanted(BOOK, &[(Sharpness, 1)]);
    assert_eq!(ground(&shelf, &shelf), None);
}

#[test]
fn a_grindstone_request_names_and_takes_both_items() {
    let mut bench = Bench::new(StationKind::Grindstone);
    let first = bench.put(16, worn(SWORD, 100));
    let second = bench.put(17, worn(SWORD, 150));
    let input = consume(Name::Grindstoneinputcontainer, 16, first, 1);
    let additional = consume(Name::Grindstoneadditionalcontainer, 17, second, 1);
    // The second item kept back, or named instead of the first.
    bench.refuse(Status::Expecteditemslotnotfullyconsumed, &[], |id| {
        vec![grind(first), input.clone(), take_output(id, 1, 0)]
    });
    bench.refuse(Status::Invalidcraftresult, &[], |id| {
        vec![
            grind(second),
            input.clone(),
            additional.clone(),
            take_output(id, 1, 0),
        ]
    });
    let used = bench.succeed(&[], |id| {
        vec![grind(first), input, additional, take_output(id, 1, 0)]
    });
    assert_eq!(used, Some(StationUse::Grindstone { value: 0 }));
    assert_eq!(durability_damage(bench.main.item(0).unwrap()), 0);
    assert!(bench.held(16).is_empty() && bench.held(17).is_empty());
}

// ── Loom ────────────────────────────────────────────────────────────────────

/// Weave `pattern` on `count` banners into hotbar slot 0.
fn weave(pattern: &str, count: u8, banner: i32, dye: i32) -> impl Fn(i32) -> Vec<Action> {
    let pattern = pattern.to_owned();
    move |id| {
        vec![
            Action::CraftLoomActionData(ItemStackRequestCerealCraftLoomActionData {
                pattern_name_id: pattern.as_str().into(),
                num_crafts: count,
                ..Default::default()
            }),
            consume(Name::Loominputcontainer, 9, banner, count),
            consume(Name::Loomdyecontainer, 10, dye, count),
            take_output(id, count, 0),
        ]
    }
}

fn pattern_count(banner: &ItemStack) -> usize {
    match item_tag(banner).and_then(|design| design.0.get("Patterns").cloned()) {
        Some(zuri_nbt::NBTTag::List(patterns)) => patterns.0.len(),
        _ => 0,
    }
}

#[test]
fn a_loom_stops_at_six_patterns_and_needs_the_pattern_item() {
    let mut bench = Bench::new(StationKind::Loom);
    let mut banner = bench.put(9, stack("minecraft:banner", 2));
    let dye = bench.put(10, stack("minecraft:red_dye", 64));
    for patterns in 1..=6 {
        bench.succeed(&[], weave("bs", 2, banner, dye));
        let woven = bench.main.item(0).unwrap().clone();
        assert_eq!((woven.count, pattern_count(&woven)), (2, patterns));
        bench.main.set_item(0, ItemStack::empty()).unwrap();
        banner = bench.put(9, woven);
    }
    bench.refuse(Status::Invalidcraftresult, &[], weave("bs", 2, banner, dye));

    let banner = bench.put(9, stack("minecraft:banner", 2));
    for pattern in ["cre", "no such pattern", ""] {
        let craft = weave(pattern, 1, banner, dye);
        bench.refuse(Status::Invalidcraftresult, &[], craft);
    }
    // More than there are.
    bench.refuse(Status::Invalidcraftresult, &[], weave("bs", 3, banner, dye));
    bench.refuse(Status::Invalidnumcrafts, &[], weave("bs", 0, banner, dye));
    bench.put(11, stack("minecraft:creeper_banner_pattern", 1));
    bench.succeed(&[], weave("cre", 1, banner, dye));
    assert_eq!(bench.held(11).count, 1, "the pattern item stays");

    // Only a banner takes a pattern, and only a dye colours it.
    let shield = bench.put(9, stack("minecraft:shield", 1));
    bench.refuse(Status::Invalidcraftresult, &[], weave("bs", 1, shield, dye));
    let banner = bench.put(9, stack("minecraft:banner", 1));
    let stick = bench.put(10, stack("minecraft:stick", 1));
    bench.refuse(
        Status::Invalidcraftresult,
        &[],
        weave("bs", 1, banner, stick),
    );
}

// ── Copying in the crafting grid ────────────────────────────────────────────

pub(super) fn multi_recipe(uuid: &str) -> u32 {
    let uuid: uuid::Uuid = uuid.parse().unwrap();
    let recipes = &CRAFTING.0.packet().multi_recipes;
    let recipe = recipes.iter().find(|r| r.multi_recipe_uuid == uuid);
    recipe.expect("advertised").net_id.raw_id
}

const COPY_BOOK: &str = "d1ca6b84-338e-4f2f-9c6b-76cc8b4bd98d";
const COPY_BANNER: &str = "b5c5d105-75a2-4076-af2b-923ea2bf4bf0";

fn book(generation: i32) -> ItemStack {
    use zuri_nbt::{NBTTag, tag};
    let text = |text: &str| NBTTag::String(tag::String(text.to_owned()));
    let entries = [
        ("title".to_owned(), text("Notes")),
        ("generation".to_owned(), NBTTag::Int(tag::Int(generation))),
    ];
    let written = stack("minecraft:written_book", 1);
    crate::item::enchant::with_item_tag(&written, tag::Compound(entries.into_iter().collect()))
}

fn generation(book: &ItemStack) -> Option<zuri_nbt::NBTTag> {
    item_tag(book)?.0.get("generation").cloned()
}

/// Take from the grid cells of `used` (UI slot, stack network ID) and put
/// `count` copies into hotbar slot 0.
fn copy(recipe: u32, used: Vec<(u8, i32)>, count: u8) -> impl Fn(i32) -> Vec<Action> {
    move |id| {
        let grid = Name::Craftinginputcontainer;
        std::iter::once(craft(recipe, 1))
            .chain(used.iter().map(|(slot, id)| consume(grid, *slot, *id, 1)))
            .chain([take_output(id, count, 0)])
            .collect()
    }
}

#[test]
fn a_written_book_is_copied_twice_removed_and_stays_in_the_grid() {
    let recipe = multi_recipe(COPY_BOOK);
    let mut bench = Bench::new(StationKind::Anvil);
    bench.screen = ScreenKind::Inventory;
    let original = bench.put(28, book(0));
    let first = bench.put(29, stack("minecraft:writable_book", 1));
    let second = bench.put(31, stack("minecraft:writable_book", 1));
    let blanks = vec![(29, first), (31, second)];

    // The original is not for taking, and every quill makes one copy.
    let greedy = copy(recipe, vec![(28, original), (29, first), (31, second)], 2);
    bench.refuse(Status::Consumeditemnotallowed, &[], greedy);
    let short = copy(recipe, vec![(29, first)], 2);
    bench.refuse(Status::Expecteditemslotnotfullyconsumed, &[], short);
    bench.succeed(&[], copy(recipe, blanks, 2));
    let copies = bench.main.item(0).unwrap().clone();
    assert_eq!(
        (copies.item_id(), copies.count),
        ("minecraft:written_book", 2)
    );
    assert_eq!(generation(&copies), generation(&book(1)));
    assert_eq!(bench.held(28), &book(0));
    assert!(bench.held(29).is_empty() && bench.held(31).is_empty());

    // Nor is a book copied that carries more than a book can.
    let load = zuri_nbt::NBTTag::String(zuri_nbt::tag::String("x".repeat(30_000)));
    let mut heavy = item_tag(&book(0)).unwrap();
    for key in ["a", "b", "c"] {
        heavy.0.insert(key.to_owned(), load.clone());
    }
    bench.put(28, crate::item::enchant::with_item_tag(&book(0), heavy));
    let quill = bench.put(29, stack("minecraft:writable_book", 1));
    let last = Status::Mismatchedrecipeforinputgriditems;
    bench.refuse(last, &[], copy(recipe, vec![(29, quill)], 1));

    // A copy of a copy is the last; so is a grid with anything else in it.
    bench.put(28, book(2));
    bench.refuse(last, &[], copy(recipe, vec![(29, quill)], 1));
    bench.put(28, book(0));
    bench.put(30, stack("minecraft:stick", 1));
    bench.refuse(last, &[], copy(recipe, vec![(29, quill)], 1));
}

#[test]
fn a_banner_is_copied_onto_a_blank_one_of_its_colour() {
    let recipe = multi_recipe(COPY_BANNER);
    let mut bench = Bench::new(StationKind::Loom);
    let blank = |colour| stack("minecraft:banner", 1).with_damage(colour);
    let banner = bench.put(9, blank(4));
    let dye = bench.put(10, stack("minecraft:red_dye", 1));
    bench.succeed(&[], weave("bs", 1, banner, dye));
    let woven = bench.main.item(0).unwrap().clone();

    bench.screen = ScreenKind::Inventory;
    bench.put(28, woven.clone());
    let other = bench.put(29, blank(5));
    let mismatch = Status::Mismatchedrecipeforinputgriditems;
    bench.refuse(mismatch, &[], copy(recipe, vec![(29, other)], 1));
    let same = bench.put(29, blank(4));
    bench.main.set_item(0, ItemStack::empty()).unwrap();
    bench.succeed(&[], copy(recipe, vec![(29, same)], 1));
    let copied = bench.main.item(0).unwrap();
    assert_eq!((copied.damage, item_tag(copied)), (4, item_tag(&woven)));
    assert_eq!(bench.held(28), &woven, "the original stays");
}

// ── Screens ─────────────────────────────────────────────────────────────────

#[test]
fn a_station_does_only_its_own_work() {
    // Anvil work anywhere else. A client crafts with the same action at the
    // cartography table, where it has to name a recipe.
    for kind in StationKind::ALL {
        let status = match kind {
            StationKind::Anvil => continue,
            StationKind::CartographyTable => Status::Failedtofindrecipebynetid,
            _ => Status::Invalidrequestcraftactiontype,
        };
        let mut bench = Bench::new(kind);
        let input = bench.put(1, stack("minecraft:stick", 1));
        bench.refuse(status, &["S"], rename(input));
    }
    for screen in [ScreenKind::Inventory, ScreenKind::Workbench] {
        let mut bench = Bench::new(StationKind::Anvil);
        bench.screen = screen;
        let input = bench.put(1, stack("minecraft:stick", 1));
        bench.refuse(Status::Invalidrequestcraftactiontype, &["S"], rename(input));
    }
    // A crafting-table recipe at a station, whatever lies in the grid slots.
    let planks = test_support::recipe_id("minecraft:oak_planks");
    for (kind, status) in [
        (StationKind::Anvil, Status::Invalidrequestcraftactiontype),
        (
            StationKind::Stonecutter,
            Status::Mismatchedrecipeforinputgriditems,
        ),
        (
            StationKind::SmithingTable,
            Status::Mismatchedrecipeforinputgriditems,
        ),
        (
            StationKind::EnchantingTable,
            Status::Failedtofindrecipebynetid,
        ),
    ] {
        let mut bench = Bench::new(kind);
        bench.put(28, stack("minecraft:oak_log", 1));
        bench.refuse(status, &[], |id| {
            vec![craft(planks, 1), take_output(id, 4, 0)]
        });
    }
    // Another station's slots.
    let mut bench = Bench::new(StationKind::Anvil);
    let sword = bench.put(16, enchanted(SWORD, &[(Enchantment::Sharpness, 1)]));
    bench.refuse(Status::Failedtovalidatesrcslot, &[], |_| {
        vec![take(
            1,
            slot(Name::Grindstoneinputcontainer, 16, sword),
            slot(Name::Hotbarcontainer, 0, 0),
        )]
    });
}

// ── Smithing table, stonecutter ─────────────────────────────────────────────

#[test]
fn smithing_needs_the_recipes_items_and_takes_one_of_each() {
    let upgrade = recipe_id("minecraft:smithing_netherite_sword", "smithing_table");
    let trim = recipe_id("minecraft:smithing_armor_trim", "smithing_table");
    let mut bench = Bench::new(StationKind::SmithingTable);
    let sword = bench.put(51, worn("minecraft:diamond_sword", 12));
    let ingots = bench.put(52, stack("minecraft:netherite_ingot", 3));
    let template = bench.put(
        53,
        stack("minecraft:netherite_upgrade_smithing_template", 2),
    );
    let actions = |recipe: u32, count: u8| {
        move |id| {
            vec![
                craft(recipe, count),
                consume(Name::Smithingtableinputcontainer, 51, sword, 1),
                consume(Name::Smithingtablematerialcontainer, 52, ingots, 1),
                consume(Name::Smithingtabletemplatecontainer, 53, template, 1),
                take_output(id, 1, 0),
            ]
        }
    };
    bench.refuse(
        Status::Mismatchedrecipeforinputgriditems,
        &[],
        actions(trim, 1),
    );
    bench.refuse(Status::Invalidnumcrafts, &[], actions(upgrade, 2));
    bench.refuse(Status::Failedtofindrecipebynetid, &[], actions(u32::MAX, 1));
    let used = bench.succeed(&[], actions(upgrade, 1));
    assert_eq!(used, Some(StationUse::Smithing));
    let made = bench.main.item(0).unwrap();
    assert_eq!(made.item_id(), "minecraft:netherite_sword");
    assert_eq!(durability_damage(made), 12);
    assert!(bench.held(51).is_empty());
    assert_eq!((bench.held(52).count, bench.held(53).count), (2, 1));
    // The sword is used up: the same request makes no second one.
    bench.refuse(
        Status::Mismatchedrecipeforinputgriditems,
        &[],
        actions(upgrade, 1),
    );
}

#[test]
fn every_trim_item_of_the_packs_has_bds_trim_data() {
    let chestplate = stack("minecraft:iron_chestplate", 1);
    let with_tag = |tag: &str| {
        VANILLA
            .iter()
            .filter(|item| item.has_tag(tag))
            .map(|item| stack(item.identifier(), 1))
            .collect::<Vec<_>>()
    };
    let trims = &STATION_RULES.trims;
    let templates = with_tag("minecraft:trim_templates");
    let materials = with_tag("minecraft:trim_materials");
    assert!(!templates.is_empty() && !materials.is_empty());
    for template in &templates {
        for material in &materials {
            let trimmed = trims.trimmed(&chestplate, template, material).unwrap();
            assert!(item_tag(&trimmed).unwrap().0.contains_key("Trim"));
        }
    }
    let stick = stack("minecraft:stick", 1);
    assert_eq!(trims.trimmed(&chestplate, &stick, &materials[0]), None);
    // A transform keeps the base's data and count of one.
    let base = with_custom_name(&chestplate, Some("Plate")).with_count(3);
    let made = smithing::transformed(&stack("minecraft:netherite_chestplate", 1), &base);
    assert_eq!(
        (made.count, custom_name(&made).as_deref()),
        (1, Some("Plate"))
    );
}

#[test]
fn the_stonecutter_cuts_as_often_as_asked() {
    let slab = recipe_id("minecraft:stonecutter_stonebrick_slab", "stonecutter");
    let mut bench = Bench::new(StationKind::Stonecutter);
    let stone = bench.put(3, stack("minecraft:stone", 5));
    let cut = |crafts: u8, takes: u8| {
        move |id| {
            vec![
                craft(slab, crafts),
                consume(Name::Stonecutterinputcontainer, 3, stone, crafts),
                take_output(id, takes, 0),
            ]
        }
    };
    // More than there is, and slabs left behind.
    bench.refuse(Status::Mismatchedrecipeforinputgriditems, &[], cut(6, 12));
    bench.refuse(Status::Error, &[], cut(2, 3));
    let used = bench.succeed(&[], cut(2, 4));
    assert_eq!(used, Some(StationUse::Crafted));
    let slabs = bench.main.item(0).unwrap().clone();
    assert_eq!(slabs.count, 4);
    assert_eq!(bench.held(3).count, 3);

    // Onto slabs that were not cut here.
    let found = stack(slabs.item_id(), 10).with_damage(slabs.damage);
    let found = bench.carry(1, found);
    bench.succeed(&[], |id| {
        vec![
            craft(slab, 1),
            consume(Name::Stonecutterinputcontainer, 3, stone, 1),
            take(
                2,
                slot(Name::Createdoutputcontainer, 50, id),
                slot(Name::Hotbarcontainer, 1, found),
            ),
        ]
    });
    assert_eq!(bench.main.item(1).unwrap().count, 12);
}

// ── Enchanting table ────────────────────────────────────────────────────────

mod enchant_requests;

/// First network ID of the offers under test.
const FIRST_OFFER: u32 = 90_000;

/// A table with an iron sword, lapis and the offers shown for the sword.
fn table(lapis: u8) -> (Bench, i32, i32) {
    let mut bench = Bench::new(StationKind::EnchantingTable);
    let sword = bench.put(14, stack(SWORD, 1));
    let lapis = bench.put(15, stack("minecraft:lapis_lazuli", lapis));
    let mut enchanting = PlayerEnchanting::with_seed(600_484_243);
    let offered = enchanting.offer(bench.held(14), 15, FIRST_OFFER);
    bench.offered = offered.cloned();
    (bench, sword, lapis)
}

fn enchant(position: u32, sword: i32, lapis: i32, paid: u8) -> impl Fn(i32) -> Vec<Action> {
    move |id| {
        vec![
            craft(FIRST_OFFER + position, 1),
            consume(Name::Enchantinginputcontainer, 14, sword, 1),
            consume(Name::Enchantingmaterialcontainer, 15, lapis, paid),
            take_output(id, 1, 0),
        ]
    }
}

#[test]
fn an_enchant_applies_the_offer_shown_for_its_price() {
    let (mut bench, sword, lapis) = table(5);
    let offers: [Offer; 3] = bench.offered.clone().unwrap().offers;
    // The third offer: 30 levels needed, three lapis and levels paid.
    bench.refuse(
        Status::Expecteditemslotnotfullyconsumed,
        &[],
        enchant(2, sword, lapis, 1),
    );
    bench.levels = 29;
    bench.refuse(
        Status::Insufficientplayerleveltoenchant,
        &[],
        enchant(2, sword, lapis, 3),
    );
    bench.levels = 30;
    let used = bench.succeed(&[], enchant(2, sword, lapis, 3));
    assert_eq!(used, Some(StationUse::Enchant { levels: 3 }));
    let made = bench.main.item(0).unwrap();
    assert_eq!(enchantment_list(made), offers[2].enchantments);
    assert!(bench.held(14).is_empty());
    assert_eq!(bench.held(15).count, 2);
    // The offers went with the sword.
    bench.refuse(
        Status::Failedtofindrecipebynetid,
        &[],
        enchant(0, sword, lapis, 1),
    );
}

#[test]
fn a_creative_player_enchants_without_levels_or_lapis() {
    // The lapis slot empty; lapis there but left alone.
    for there in [0, 5] {
        let (mut bench, sword, lapis) = table(5);
        if there == 0 {
            bench.ui.set_item(15, ItemStack::empty()).unwrap();
        }
        let request = |id| {
            let mut actions = enchant(2, sword, lapis, 0)(id);
            actions.remove(2);
            actions
        };
        bench.levels = 0;
        bench.refuse(Status::Insufficientplayerleveltoenchant, &[], request);
        bench.creative = true;
        let offer = bench.offered.clone().unwrap().offers[2].clone();
        bench.succeed(&[], request);
        assert_eq!(
            enchantment_list(bench.main.item(0).unwrap()),
            offer.enchantments
        );
        assert!(bench.held(14).is_empty());
        assert_eq!(bench.held(15).count, there);
    }
}

#[test]
fn an_enchant_needs_a_shown_offer_for_the_item_in_the_table() {
    // A fourth offer, one before the first, and none shown at all.
    let (mut bench, sword, lapis) = table(5);
    for position in [3, u32::MAX] {
        bench.refuse(Status::Failedtofindrecipebynetid, &[], |id| {
            vec![
                craft(FIRST_OFFER.wrapping_add(position), 1),
                consume(Name::Enchantinginputcontainer, 14, sword, 1),
                take_output(id, 1, 0),
            ]
        });
    }
    bench.offered = None;
    bench.refuse(
        Status::Failedtofindrecipebynetid,
        &[],
        enchant(0, sword, lapis, 1),
    );
    // Another sword put into the table within the request.
    let (mut bench, sword, lapis) = table(5);
    bench.main.set_item(4, stack(SWORD, 1)).unwrap();
    let other = bench.main.item(4).unwrap().net_id;
    bench.refuse(Status::Failedtofindrecipebynetid, &[], |id| {
        let mut actions = vec![
            take(
                1,
                slot(Name::Enchantinginputcontainer, 14, sword),
                slot(Name::Hotbarcontainer, 1, 0),
            ),
            take(
                1,
                slot(Name::Hotbarcontainer, 4, other),
                slot(Name::Enchantinginputcontainer, 14, 0),
            ),
        ];
        actions.extend(enchant(0, other, lapis, 1)(id));
        actions
    });
    // Too little lapis.
    let (mut bench, sword, lapis) = table(2);
    bench.refuse(
        Status::Missingmaterialitem,
        &[],
        enchant(2, sword, lapis, 2),
    );
    // An offer that carries nothing.
    let (mut bench, sword, lapis) = table(5);
    bench.offered.as_mut().unwrap().offers[0].enchantments = Vec::<EnchantmentInstance>::new();
    bench.refuse(Status::Failedtoenchant, &[], enchant(0, sword, lapis, 1));
}
