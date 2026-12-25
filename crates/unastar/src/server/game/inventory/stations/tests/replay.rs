//! Every request of the BDS 1.26.51 captures (`../testdata/`, see its README)
//! through the request engine, compared with what BDS answered: responses,
//! level charges, offers, and the NBT of the items it resent or dropped.

use std::time::Instant;

use glam::IVec3;
use jolyne::valentine::{
    DataItemEntryPayload, EnumsItemStackNetResult as Status, McpePacketData, UpdateAttributesPacket,
};
use serde::Deserialize;
use unastar_data::stations::{self, Worn};

use super::Action;
use crate::entity::components::{
    ArmourInventory, Inventory, PlayerUi, ScreenKind, StationKind, StationScreen,
};
use crate::item::ItemStack;
use crate::item::enchant::{durability_damage, enchantment_list, item_tag};
use crate::item::enchanting::table_enchanting;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockNetworkIds, StateValue};
use crate::server::game::inventory::capture::decode;
use crate::server::game::inventory::containers::ENCHANTING_INPUT_SLOT;
use crate::server::game::inventory::engine::{
    Context, Outcome, RequestIdAssignments, Stores, process,
};
use crate::server::game::inventory::replay::{
    IdMap, assert_response, described, set_slot, set_window, translate,
};
use crate::server::game::inventory::stations::enchanting::{PlayerEnchanting, count_bookshelves};
use crate::server::game::inventory::stations::grindstone;
use crate::server::game::inventory::stations::repair::Repairs;
use crate::server::game::inventory::stations::window::{ANVIL_BROKEN, ANVIL_USED};
use crate::server::game::inventory::stations::{StationUse, anvil};
use crate::server::game::inventory::test_support::{CRAFTING, STATION_RULES, station_context};

const ANVIL: &str = include_str!("../testdata/bds-anvil.jsonl");
const ANVIL_BOOKS: &str = include_str!("../testdata/bds-anvil-books.jsonl");
const ANVIL_WEAR: &str = include_str!("../testdata/bds-anvil-wear.jsonl");
const GRINDSTONE: &str = include_str!("../testdata/bds-grindstone.jsonl");
const GRINDSTONE_COMBINE: &str = include_str!("../testdata/bds-grindstone-combine.jsonl");
const GRINDSTONE_PROBE: &str = include_str!("../testdata/bds-grindstone-probe.jsonl");
const SMITHING: &str = include_str!("../testdata/bds-smithing.jsonl");
const ENCHANTING: &str = include_str!("../testdata/bds-enchanting.jsonl");
const ENCHANTING_SEED2: &str = include_str!("../testdata/bds-enchanting-seed2.jsonl");
const BOOKSHELVES: &str = include_str!("../testdata/bds-enchanting-bookshelves.json");
const STATIONS: &str = include_str!("../testdata/bds-stations.jsonl");
const CARTOGRAPHY: &str = include_str!("../testdata/bds-cartography.jsonl");
const GRID_REPAIR: &str = include_str!("../testdata/bds-grid-repair.jsonl");

/// BDS numbers its recipes for itself: the ones the captures craft, by the
/// identifier (and station tag) or the UUID of its CraftingData.
enum BdsRecipe {
    Named(&'static str, &'static str),
    Multi(&'static str),
}

const BDS_RECIPES: &[(u32, BdsRecipe)] = &[
    (
        909,
        BdsRecipe::Named("minecraft:stonecutter_stonebrick", "stonecutter"),
    ),
    (
        982,
        BdsRecipe::Named("minecraft:stonecutter_stonebrick_slab", "stonecutter"),
    ),
    (
        1172,
        BdsRecipe::Named("minecraft:cartography_table_map", "cartography_table"),
    ),
    (
        1558,
        BdsRecipe::Named("minecraft:smithing_armor_trim", "smithing_table"),
    ),
    (
        1567,
        BdsRecipe::Named("minecraft:smithing_netherite_sword", "smithing_table"),
    ),
    (
        4757,
        BdsRecipe::Multi("00000000-0000-0000-0000-0000000000c8"),
    ),
    (
        4759,
        BdsRecipe::Multi("85939755-ba10-4d9d-a4cc-efb7a8e943c4"),
    ),
    (
        4760,
        BdsRecipe::Multi("442d85ed-8272-4543-a6f1-418f90ded05d"),
    ),
    (
        4761,
        BdsRecipe::Multi("d392b075-4ba1-40ae-8789-af868d56f6ce"),
    ),
    (
        4762,
        BdsRecipe::Multi("8b36268c-1829-483c-a0f1-993b7156a8f2"),
    ),
    (
        4763,
        BdsRecipe::Multi("602234e4-cac1-4353-8bb7-b1ebff70024b"),
    ),
    (
        4764,
        BdsRecipe::Multi("aecd2294-4b94-434b-8667-4499bb2c9327"),
    ),
    (
        4765,
        BdsRecipe::Multi("98c84b38-1085-46bd-b1ce-dd38c159e6cc"),
    ),
    (
        4766,
        BdsRecipe::Multi("00000000-0000-0000-0000-000000000001"),
    ),
];

/// Our network ID of the advertised recipe `identifier` with station `tag`.
pub(super) fn recipe_id(identifier: &str, tag: &str) -> u32 {
    let packet = CRAFTING.0.packet();
    let shapeless = packet
        .shapeless_recipes
        .iter()
        .map(|r| (&r.recipe_id, &r.tag, r.net_id.raw_id));
    let transforms = packet
        .smithing_transform_recipes
        .iter()
        .map(|r| (&r.recipe_id, &r.tag, r.net_id.raw_id));
    let trims = packet
        .smithing_trim_recipes
        .iter()
        .map(|r| (&r.recipe_id, &r.tag, r.net_id.raw_id));
    shapeless
        .chain(transforms)
        .chain(trims)
        .find(|(id, station, _)| &***id == identifier && &***station == tag)
        .map(|(.., net_id)| net_id)
        .unwrap_or_else(|| panic!("{identifier} ({tag}) is advertised"))
}

fn our_recipe(bds: u32) -> u32 {
    let (_, recipe) = BDS_RECIPES
        .iter()
        .find(|(id, _)| *id == bds)
        .unwrap_or_else(|| panic!("captured recipe {bds}"));
    match recipe {
        BdsRecipe::Named(identifier, tag) => recipe_id(identifier, tag),
        BdsRecipe::Multi(uuid) => {
            let uuid: uuid::Uuid = uuid.parse().unwrap();
            CRAFTING
                .0
                .packet()
                .multi_recipes
                .iter()
                .find(|recipe| recipe.multi_recipe_uuid == uuid)
                .map(|recipe| recipe.net_id.raw_id)
                .unwrap_or_else(|| panic!("multi recipe {uuid} is advertised"))
        }
    }
}

/// What an enchanting capture's offers were drawn with besides the item.
struct Table {
    /// The player's seed before the first enchant (its StartGame carried it)
    /// and after each one (the only seed giving the next offers).
    seeds: [u32; 3],
    /// Bookshelves that counted at each offer, in order.
    bookshelves: &'static [u8],
}

/// Both captures run one script: six items at a bare table, one again after
/// reopening it, then the layouts of `bds-enchanting-bookshelves.json`.
const SHELVES: &[u8] = &[
    0, 0, 0, 0, 0, 0, 0, 0, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 7, 7, 6, 6, 15, 15,
];

/// What a replay saw.
#[derive(Debug, Default)]
struct Seen {
    statuses: Vec<Status>,
    uses: Vec<StationUse>,
    /// Items BDS resent whose NBT equals ours.
    compared_resends: usize,
    /// Items the player dropped whose NBT equals ours.
    compared_drops: usize,
    compared_offers: usize,
    /// Anvil level events, in order.
    anvil_events: Vec<i32>,
    /// Blocks the anvil became while its window was open, by network ID.
    anvil_blocks: Vec<u32>,
    /// Experience of the orbs.
    orbs: i32,
}

impl Seen {
    fn levels(&self) -> Vec<i32> {
        self.uses.iter().map(|used| used.levels()).collect()
    }
}

fn level_of(update: &UpdateAttributesPacket) -> Option<i32> {
    update
        .attribute_list
        .iter()
        .find(|attribute| &*attribute.name == "minecraft:player.level")
        .map(|attribute| attribute.current_value as i32)
}

fn assert_same_item(ours: &ItemStack, bds: &ItemStack, context: &str) {
    assert_eq!(ours.item_id(), bds.item_id(), "{context}");
    assert_eq!(ours.count, bds.count, "{context}");
    assert_eq!(item_tag(ours), item_tag(bds), "{context}: NBT");
}

fn replay(capture: &str) -> Seen {
    replay_at(capture, None)
}

fn replay_at(capture: &str, table: Option<&Table>) -> Seen {
    let mut main = Inventory::new(36);
    let mut armor = ArmourInventory::default();
    let mut offhand = ItemStack::empty();
    let mut ui = PlayerUi::default().0;
    let mut stores = Stores {
        main: &mut main,
        armor: &mut armor,
        offhand: &mut offhand,
        ui: &mut ui,
        block: None,
        left: Vec::new(),
    };
    let mut cache = RequestIdAssignments::default();
    let mut ids = IdMap::default();
    let mut screen = ScreenKind::None;
    let mut levels = 0;
    let mut charged = None;
    let mut enchanting = PlayerEnchanting::default();
    let mut enchants = 0;
    let mut pending: Option<Outcome> = None;
    let mut dropped: Vec<ItemStack> = Vec::new();
    let mut seen = Seen::default();

    for line in capture.lines() {
        let entry: serde_json::Value = serde_json::from_str(line).unwrap();
        let context = format!("seq {}", entry["seq"]);
        let from_client = entry["dir"] == "c2s";
        match decode(entry["hex"].as_str().unwrap()) {
            McpePacketData::ContainerOpenPacket(open) => {
                let container_type = open.container_type as i8;
                // The player's own inventory with its 2 x 2 grid.
                if container_type == -1 {
                    screen = ScreenKind::Inventory;
                    continue;
                }
                let kind = StationKind::ALL
                    .into_iter()
                    .find(|kind| kind.window().container_type == container_type)
                    .unwrap_or_else(|| panic!("{context}: {container_type}"));
                screen = ScreenKind::Station(StationScreen {
                    kind,
                    at: IVec3::new(open.position.x, open.position.y, open.position.z),
                    outlives_block: false,
                });
            }
            McpePacketData::ContainerClosePacket(_) if from_client => screen = ScreenKind::None,
            McpePacketData::InventoryContentPacket(content) => {
                if let ScreenKind::Station(station) = screen
                    && !matches!(content.container_id, 0 | 119 | 120 | 124)
                {
                    let slots = station.kind.window().slots;
                    assert_eq!(content.slots.len(), slots, "{context}: window");
                }
                if content.container_id == 0 {
                    for (index, wire) in content.slots.iter().enumerate() {
                        let ours = stores.main.item(index).unwrap();
                        let resent = wire.net_id_variant.and_then(|bds| ids.known(bds));
                        if !ours.is_empty() && resent == Some(ours.net_id) {
                            let context = format!("{context} slot {index}");
                            assert_same_item(ours, &described(wire), &context);
                            seen.compared_resends += 1;
                        }
                    }
                }
                set_window(content.container_id, &content.slots, &mut stores, &mut ids);
            }
            McpePacketData::InventorySlotPacket(slot) => set_slot(
                u32::from(slot.container_id),
                slot.slot as usize,
                &slot.item,
                &mut stores,
                &mut ids,
            ),
            McpePacketData::UpdateAttributesPacket(update) => {
                if let Some(level) = level_of(&update) {
                    if let Some(expected) = charged.take() {
                        assert_eq!(update.attribute_list.len(), 1, "{context}: level alone");
                        assert_eq!(level, expected, "{context}: level after the use");
                    }
                    levels = level;
                }
            }
            McpePacketData::PlayerEnchantOptionsPacket(options) => {
                let Some(first) = options.options.first() else {
                    continue;
                };
                let table = table.expect("an enchanting capture has its table");
                enchanting.seed = table.seeds[enchants];
                let item = stores.ui.item(usize::from(ENCHANTING_INPUT_SLOT)).unwrap();
                let slots = item.item().and_then(table_enchanting).unwrap().slots;
                let offered = enchanting
                    .offer(
                        item,
                        table.bookshelves[seen.compared_offers],
                        first.enchant_net_id.raw_id,
                    )
                    .unwrap_or_else(|| panic!("{context}: no offers for {}", item.item_id()));
                // The numbering goes on by itself after the first offers.
                assert_eq!(offered.packet(slots), options, "{context}");
                seen.compared_offers += 1;
            }
            McpePacketData::LevelEventPacket(event)
                if matches!(event.event_id, ANVIL_USED | ANVIL_BROKEN) =>
            {
                seen.anvil_events.push(event.event_id);
            }
            McpePacketData::UpdateBlockPacket(update) if screen != ScreenKind::None => {
                seen.anvil_blocks.push(update.block_runtime_id);
            }
            McpePacketData::AddActorPacket(actor) => {
                assert_eq!(&*actor.actor_type, "minecraft:xp_orb", "{context}");
                let value = actor
                    .actor_data
                    .data
                    .iter()
                    .find_map(|row| match &row.payload {
                        DataItemEntryPayload::DataItemIntPayload(value) if row.id == 15 => {
                            Some(value.value)
                        }
                        _ => None,
                    });
                seen.orbs += value.expect("an orb has its value");
            }
            McpePacketData::AddItemActorPacket(actor) => {
                let ours = dropped.remove(0);
                assert_same_item(&ours, &described(&actor.item), &context);
                seen.compared_drops += 1;
            }
            McpePacketData::ItemStackRequestPacket(packet) => {
                let [request] = &packet.requests[..] else {
                    panic!("{context}: one request a packet");
                };
                let mut request = request.clone();
                for action in &mut request.actions {
                    if let Action::CraftRecipeActionData(craft) = action
                        && !matches!(screen, ScreenKind::Station(station)
                            if station.kind == StationKind::EnchantingTable)
                    {
                        craft.recipe_net_id.raw_id = our_recipe(craft.recipe_net_id.raw_id);
                    }
                }
                translate(&mut request, &ids);
                let mut station = station_context(levels);
                station.offered = enchanting.offered();
                let context = Context {
                    screen,
                    creative: false,
                    can_drop: true,
                    now: Instant::now(),
                    creative_item: &|_| None,
                    crafting: &CRAFTING.1,
                    mount: &crate::entity::mob::mounts::screen::NO_MOUNT,
                    station,
                };
                pending = Some(process(&request, &mut stores, &mut cache, &context));
            }
            McpePacketData::ItemStackResponsePacket(packet) => {
                let outcome = pending.take().expect("a response follows its request");
                let bds = &packet.responses[0];
                let ours = outcome.response.expect("negative odd IDs are answered");
                assert_response(bds, ours, &mut ids, &context);
                seen.statuses.push(bds.result);
                dropped.extend(outcome.drops);
                if let Some(used) = outcome.station_use {
                    if used.levels() > 0 {
                        charged = Some(levels - used.levels());
                    }
                    enchants += usize::from(matches!(used, StationUse::Enchant { .. }));
                    seen.uses.push(used);
                }
            }
            _ => {}
        }
    }
    assert_eq!(charged, None, "every charge was followed by the level");
    seen
}

/// Network IDs of the anvil's blocks in wear order, then air, as BDS sends
/// them: hashed, for the anvil the captures place.
fn worn_blocks() -> Vec<u32> {
    let registry = BlockRegistry::vanilla();
    let mut block = "minecraft:anvil";
    let mut ids = Vec::new();
    loop {
        let entry = registry.get_by_name(block).unwrap();
        let state = entry
            .with_state_value(
                entry.default_state_id,
                "minecraft:cardinal_direction",
                StateValue::Str("south"),
            )
            .unwrap();
        ids.push(BlockNetworkIds::Hashed.to_wire(state));
        match stations::worn_anvil(block).unwrap() {
            Worn::Damaged(next) => block = next,
            Worn::Broken => break,
        }
    }
    ids.push(BlockNetworkIds::Hashed.to_wire(*crate::world::chunk::blocks::AIR));
    ids
}

#[test]
fn anvil_answers_like_bds() {
    let seen = replay(ANVIL);
    // Renames, unit repairs, a combination, merged enchantments and the
    // doubling prior-work penalty.
    assert_eq!(seen.levels(), [1, 1, 1, 3, 2, 1, 5, 1, 3, 7, 11, 17, 35]);
    // A sacrifice whose only enchantment conflicts.
    let refused = seen
        .statuses
        .iter()
        .filter(|status| **status == Status::Invalidcraftresult);
    assert_eq!(refused.count(), 1);
    assert_eq!(seen.anvil_events, [ANVIL_USED; 13]);
}

#[test]
fn anvil_books_and_nbt_match_bds() {
    let seen = replay(ANVIL_BOOKS);
    // The books cost half: Unbreaking II is 1 + 2 where a sword's was 1 + 4.
    assert_eq!(seen.levels(), [1, 1, 1, 3, 2, 1, 3]);
    // Five results were dropped with their names, wear, penalty and
    // enchantments.
    assert_eq!(seen.compared_drops, 5);
}

#[test]
fn anvil_wears_through_its_blocks_like_bds() {
    let seen = replay(ANVIL_WEAR);
    assert_eq!(seen.uses.len(), 60);
    assert!(seen.levels().iter().all(|levels| *levels == 1));
    // Twelve uses with a sound, the last one breaking the anvil; the window
    // then worked on without any.
    let mut events = [ANVIL_USED; 12];
    events[11] = ANVIL_BROKEN;
    assert_eq!(seen.anvil_events, events);
    assert_eq!(seen.anvil_blocks, worn_blocks()[1..]);

    // The wear rate is the captures' own: worn uses out of uses at an anvil.
    let captures = [ANVIL, ANVIL_BOOKS, ANVIL_WEAR, SMITHING].map(replay);
    let uses: usize = captures.iter().map(|seen| seen.anvil_events.len()).sum();
    let worn: usize = captures.iter().map(|seen| seen.anvil_blocks.len()).sum();
    let wear = stations::anvil().wear;
    assert_eq!((worn, uses), (wear.worn as usize, wear.uses as usize));
}

#[test]
fn grindstone_answers_like_bds() {
    // The action must name the input's stack ID; nothing else grinds.
    let probe = replay(GRINDSTONE_PROBE);
    assert!(probe.uses.is_empty() && probe.statuses.len() == 7);

    for (capture, uses, orbs) in [
        (GRINDSTONE, &[StationUse::Grindstone { value: 23 }][..], 16),
        (
            GRINDSTONE_COMBINE,
            &[
                StationUse::Grindstone { value: 23 },
                StationUse::Grindstone { value: 0 },
            ][..],
            18,
        ),
    ] {
        let seen = replay(capture);
        assert_eq!(seen.uses, uses);
        assert_eq!(seen.orbs, orbs);
        // BDS's experience is one our draw can give.
        let paid = |roll: fn(i32) -> i32| grindstone::experience(23, roll) as i32;
        assert!((paid(|_| 0)..=paid(|half| half - 1)).contains(&orbs));
    }
    // Both results were dropped: no enchantment, `RepairCost` 0.
    assert_eq!(replay(GRINDSTONE_COMBINE).compared_drops, 2);
}

#[test]
fn smithing_table_answers_like_bds() {
    let seen = replay(SMITHING);
    assert_eq!(
        seen.uses,
        [
            StationUse::Anvil { levels: 1 },
            StationUse::Smithing,
            StationUse::Smithing
        ]
    );
    // The netherite sword and the trimmed chestplate were dropped, NBT and all.
    assert_eq!(seen.compared_drops, 2);
}

#[test]
fn enchanting_table_answers_like_bds() {
    for (capture, seeds) in [
        (ENCHANTING, [600_484_243, 1_589_289_030, 1_578_384_666]),
        (
            ENCHANTING_SEED2,
            [1_135_045_863, 1_106_337_166, 1_541_535_686],
        ),
    ] {
        let table = Table {
            seeds,
            bookshelves: SHELVES,
        };
        let seen = replay_at(capture, Some(&table));
        assert_eq!(seen.compared_offers, SHELVES.len());
        // The sword takes the third offer, the book the first; at level 2 the
        // third is refused.
        assert_eq!(seen.levels(), [3, 1]);
        assert!(
            seen.statuses
                .contains(&Status::Insufficientplayerleveltoenchant)
        );
        // The enchanted sword and book, resent with their enchantments.
        assert!(seen.compared_resends > 0, "{seen:?}");
    }
}

#[test]
fn stonecutter_loom_and_cartography_table_answer_like_bds() {
    // Stone bricks, two slabs, a border and a flower woven on a banner (whose
    // NBT BDS then resent), and paper made into an empty map.
    let seen = replay(STATIONS);
    assert_eq!(seen.uses, [StationUse::Crafted; 5]);
    assert!(seen.statuses.iter().all(|s| *s == Status::Success));
    assert!(seen.compared_resends > 0, "{seen:?}");

    // The map recipes made nothing on BDS as requested here, nor do ours.
    let seen = replay(CARTOGRAPHY);
    assert!(seen.uses.is_empty());
    let refused = seen
        .statuses
        .iter()
        .filter(|status| **status == Status::Invalidcraftresult);
    assert_eq!(refused.count(), 9);
}

#[derive(Deserialize)]
struct Bookshelves {
    layouts: Vec<Layout>,
}

#[derive(Deserialize)]
struct Layout {
    bookshelves: Vec<[[i32; 3]; 2]>,
    stone: Vec<[[i32; 3]; 2]>,
    count: u8,
}

#[test]
fn bookshelves_count_like_the_captured_layouts() {
    let captured: Bookshelves = serde_json::from_str(BOOKSHELVES).unwrap();
    let within = |boxes: &[[[i32; 3]; 2]], at: IVec3| {
        boxes.iter().any(|corners| {
            let [from, to] = corners.map(IVec3::from_array);
            at.cmpge(from).all() && at.cmple(to).all()
        })
    };
    assert_eq!(captured.layouts.len(), 5);
    for layout in &captured.layouts {
        let shelf = |at| within(&layout.bookshelves, at);
        let count = count_bookshelves(shelf, |at| !shelf(at) && !within(&layout.stone, at));
        assert_eq!(count, layout.count);
    }
}

/// Two wooden pickaxes put into the grid and made one: responses, stack IDs and
/// the wear left.
///
/// The committed packets do not say when BDS gave the first pickaxe a new stack
/// ID: the inventory of seq 270 still has it as 2, the client's request and
/// BDS's answer to it (seq 319 and 320) as 5.
#[test]
fn a_grid_repair_is_answered_like_bds() {
    // The ID as it is sent, before the user data.
    let id = |id: i32| format!("0001{:02x}001c", id << 1);
    let last_inventory = GRID_REPAIR
        .lines()
        .find(|line| line.contains("\"seq\":270,"))
        .unwrap();
    let renumbered = last_inventory.replacen(&id(2), &id(5), 1);
    assert_ne!(renumbered, last_inventory);
    let seen = replay(&GRID_REPAIR.replace(last_inventory, &renumbered));
    assert_eq!(seen.statuses, [Status::Success; 3]);
}

/// The durability bonus of combining two items is the one BDS gave in the
/// crafting grid.
#[test]
fn combining_repairs_like_the_captured_grid_repair() {
    let responses: Vec<i32> = GRID_REPAIR
        .lines()
        .filter_map(|line| {
            let entry: serde_json::Value = serde_json::from_str(line).unwrap();
            match decode(entry["hex"].as_str().unwrap()) {
                McpePacketData::ItemStackResponsePacket(packet) => Some(packet),
                _ => None,
            }
        })
        .flat_map(|packet| packet.responses[0].containers.clone().unwrap())
        .flat_map(|container| container.slots)
        .filter(|slot| slot.amount > 0)
        .map(|slot| slot.durability_correction)
        .collect();
    let [first, second, repaired] = responses[..] else {
        panic!("{responses:?}");
    };
    let pickaxe = |damage| {
        crate::item::enchant::with_durability_damage(
            &crate::item::test_support::stack("minecraft:wooden_pickaxe", 1),
            damage,
        )
    };
    let repairs: &Repairs = &STATION_RULES.repairs;
    assert_eq!(
        repairs.combined_damage(&pickaxe(first), &pickaxe(second)),
        repaired
    );
    // An anvil combines by the same rule.
    let work = anvil::work(&pickaxe(first), &pickaxe(second), None, repairs).unwrap();
    assert_eq!(durability_damage(&work.output), repaired);
    assert!(enchantment_list(&work.output).is_empty());
}
