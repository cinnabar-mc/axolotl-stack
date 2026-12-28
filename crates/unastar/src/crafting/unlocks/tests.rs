//! Replays of what BDS 1.26.51 unlocked: every list of the command capture,
//! both pick probes, the saved player record and the recipe rules, ticks and
//! water of `testdata/bds-1.26.51-recipe-unlocks.json`; then items that only
//! move, the join with a saved book, water and what a check costs.

use std::path::Path;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use serde::Deserialize;
use tokio::sync::mpsc::Receiver;

use super::*;
use crate::command::exec::evidence::{Replay, capture, segment};
use crate::command::exec::recipes_join_packet;
use crate::command::exec::test_support::Harness;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{PLAYER_UI_SIZE, Position};
use crate::entity::player_life::motion::{Move, PlayerMoves, Toggles};
use crate::entity::systems::BlockSource;
use crate::item::test_support::stack;
use crate::server::game::test_support::tick_until_loaded;
use crate::server::game::types::PlayerSpawnData;
use crate::server::game::{GameServer, ServerConfig, player_record};
use crate::storage::PlayerData;
use crate::storage::level::nbt::{self, CompoundExt, Tag};
use crate::world::chunk::blocks;
use crate::world::ecs::{ChunkData, ChunkManager};

fn check(world: &mut World) {
    world
        .run_system_cached(unlock_recipes)
        .expect("the unlock system runs");
    world
        .run_system_cached(unlock_in_water)
        .expect("the water system runs");
}

fn unlock_packets(packets: &[McpePacketData]) -> Vec<&McpePacketData> {
    packets
        .iter()
        .filter(|packet| matches!(packet, McpePacketData::UnlockedRecipesPacket(_)))
        .collect()
}

/// The recipes of the blocks and of the potion 1.26.70 brought, which the recordings of
/// 1.26.51 have not.
fn is_of_1_26_70(recipe: &str) -> bool {
    ["calcite", "packed_ice", "snow_brick"]
        .iter()
        .any(|block| recipe.contains(block))
        || ["weapon_arrow_recipe_47", "weapon_arrow_recipe_48"].contains(&recipe)
}

/// Kinds and lists of the unlock packets, each list sorted: BDS lists recipes in an order
/// that every version with new ones shuffles.
fn in_any_order(packets: &[McpePacketData]) -> Vec<(String, Vec<String>)> {
    let told = unlock_packets(packets).into_iter().map(|packet| {
        let McpePacketData::UnlockedRecipesPacket(list) = packet else {
            unreachable!()
        };
        let mut names = names(packet);
        names.retain(|name| !is_of_1_26_70(name));
        names.sort();
        (format!("{:?}", list.packet_type), names)
    });
    told.collect()
}

fn names(packet: &McpePacketData) -> Vec<String> {
    let McpePacketData::UnlockedRecipesPacket(packet) = packet else {
        panic!("not UnlockedRecipes: {packet:?}")
    };
    packet
        .unlocked_recipes_list
        .iter()
        .map(|name| name.to_string())
        .collect()
}

/// The list BDS sent for a command of the capture.
fn captured_list(command: &str) -> Vec<String> {
    let step = capture()
        .iter()
        .find(|step| step.command == command)
        .expect("a captured command");
    names(unlock_packets(&step.packets)[0])
}

fn fixture(relative: &str) -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    let text = std::fs::read_to_string(&path).expect("a committed fixture");
    serde_json::from_str(&text).expect("fixture JSON")
}

/// A player whose main inventory the test fills.
struct Holder {
    h: Harness,
    player: Entity,
}

impl Holder {
    fn new() -> Self {
        let mut h = Harness::new();
        let player = h.player("Holder", true);
        Self { h, player }
    }

    fn main(&mut self) -> Mut<'_, MainInventory> {
        let player = self.player;
        self.h.world().get_mut::<MainInventory>(player).unwrap()
    }

    fn set(&mut self, slot: usize, item: &str, aux: i16, count: u8) {
        let stack = stack(item, count).with_damage(aux);
        self.main().0.set_item(slot, stack).unwrap();
    }

    /// Takes the stack out of a main inventory slot.
    fn lift(&mut self, slot: usize) -> ItemStack {
        self.main().0.set_item(slot, ItemStack::empty()).unwrap()
    }

    fn lay(&mut self, slot: usize, stack: ItemStack) {
        self.main().0.set_item(slot, stack).unwrap();
    }

    fn cursor(&mut self, stack: ItemStack) {
        let player = self.player;
        let mut ui = self.h.world().get_mut::<PlayerUi>(player).unwrap();
        ui.set_cursor(stack);
    }

    fn offhand(&mut self, stack: ItemStack) {
        let player = self.player;
        self.h.world().get_mut::<OffhandSlot>(player).unwrap().0 = stack;
    }

    fn command(&mut self, line: &str) {
        assert!(self.h.run(self.player, line).is_success(), "{line}");
        self.h.sent(self.player);
    }

    /// One tick's check: the recipes of its packet, if it sent one.
    fn check(&mut self) -> Option<Vec<String>> {
        check(self.h.world());
        let sent = self.h.sent(self.player);
        let packets = unlock_packets(&sent);
        assert!(packets.len() <= 1, "one packet a tick: {packets:?}");
        packets.first().map(|packet| names(packet))
    }

    /// Empties the inventory, then puts one item in it.
    fn only(&mut self, item: &str, aux: i16) -> Option<Vec<String>> {
        self.main().0.clear();
        assert_eq!(self.check(), None, "losing items unlocks nothing");
        self.set(0, item, aux, 1);
        self.check()
    }

    fn work(&mut self) -> UnlockWork {
        *self.h.world().resource::<UnlockWork>()
    }
}

/// The capture's inventory segments in script order, one player throughout:
/// after every command the same packets with the same lists, in BDS's order.
/// `/recipe give @s *` closes the count: it lists all that is still locked,
/// so nothing was unlocked in between without a packet either.
#[test]
fn every_unlock_list_of_the_command_capture_is_reproduced() {
    let mut replay = Replay::new();
    let mut lists = Vec::new();
    for name in ["give", "enchant", "replaceitem", "loot", "recipe"] {
        for captured in segment(name) {
            replay.step(&captured.command);
            check(replay.h.world());
            let sent = replay.h.sent(replay.player);
            // In the order of 1.26.51's recipes; 1.26.71's own is held by
            // `the_index_holds_the_recipes_of_the_command_syntax_in_its_order`.
            assert_eq!(
                in_any_order(&sent),
                in_any_order(&captured.packets),
                "{name}: {}",
                captured.command
            );
            if !captured.command.starts_with("/recipe") {
                lists.extend(unlock_packets(&sent).into_iter().map(names));
            }
        }
    }
    let lengths: Vec<usize> = lists.iter().map(Vec::len).collect();
    assert_eq!(lengths, [3, 1, 20, 41, 3, 14, 1, 1, 19]);
}

/// Whether BDS sent `UnlockedRecipes` after each request of a pick probe.
fn unlock_after_requests(session: &str) -> Vec<bool> {
    let timeline = fixture(&format!(
        "../bds-extractor/captures/1.26.51/protocol/{session}/timeline.json"
    ));
    let timeline: Vec<(u32, serde_json::Number, String, String)> =
        serde_json::from_value(timeline).expect("timeline rows");
    let mut after = Vec::new();
    for (_, _, _, packet) in timeline {
        match packet.as_str() {
            "CommandRequestPacket" | "ActorPickRequestPacket" | "BlockPickRequestPacket" => {
                after.push(false);
            }
            "UnlockedRecipesPacket" => *after.last_mut().expect("after a request") = true,
            _ => {}
        }
    }
    after
}

/// The requests of a pick probe that put one known item into an empty
/// inventory: index in the script (`tools/bds-sweep/protocol_probe.py`),
/// item (from BDS's `GuiDataPickItem` or the command) and data value.
type ProbeStep = (usize, &'static str, i16);

const PICK_UNTIL_FULL_HOTBAR: [ProbeStep; 14] = [
    (8, "minecraft:cow_spawn_egg", 0),
    (13, "minecraft:zombie_spawn_egg", 0),
    (18, "minecraft:villager_spawn_egg", 0),
    (23, "minecraft:sheep_spawn_egg", 0),
    (33, "minecraft:minecart", 0),
    (38, "minecraft:chest_minecart", 0),
    (43, "minecraft:hopper_minecart", 0),
    (48, "minecraft:oak_boat", 0),
    (53, "minecraft:oak_chest_boat", 0),
    (58, "minecraft:end_crystal", 0),
    (68, "minecraft:snow_golem_spawn_egg", 0),
    (73, "minecraft:iron_golem_spawn_egg", 0),
    (78, "minecraft:wither_spawn_egg", 0),
    (103, "minecraft:trader_llama_spawn_egg", 0),
];

/// Nine commands that put stone into hotbar slots 0 to 8, one each.
const PICK_STONES: std::ops::Range<usize> = 127..136;
/// The pick that adds a tenth stack to them.
const PICK_TENTH: usize = 137;

const PICK_AFTER_FULL_HOTBAR: [ProbeStep; 12] = [
    (139, "minecraft:cow_spawn_egg", 0),
    (154, "minecraft:chest", 0),
    (157, "minecraft:oak_log", 0),
    (160, "minecraft:red_wool", 0),
    (163, "minecraft:furnace", 0),
    (166, "minecraft:oak_stairs", 0),
    (169, "minecraft:bed", 14),
    (172, "minecraft:flower_pot", 0),
    (175, "minecraft:oak_sign", 0),
    (182, "minecraft:stone", 0),
    (184, "minecraft:chest", 0),
    (185, "minecraft:red_wool", 0),
];

const PICK_DATA: [ProbeStep; 9] = [
    (17, "minecraft:chest", 0),
    (20, "minecraft:chest", 0),
    (23, "minecraft:furnace", 0),
    (26, "minecraft:barrel", 0),
    (29, "minecraft:oak_sign", 0),
    (32, "minecraft:flower_pot", 0),
    (37, "minecraft:cow_spawn_egg", 0),
    (41, "minecraft:cow_spawn_egg", 0),
    (44, "minecraft:chest", 0),
];

fn assert_probe(holder: &mut Holder, bds: &[bool], steps: &[ProbeStep]) {
    for &(request, item, aux) in steps {
        let ours = holder.only(item, aux);
        assert_eq!(
            ours.is_some(),
            bds[request],
            "request {request}, {item}:{aux}: {ours:?}"
        );
    }
}

/// The probes' payloads are not committed, only which requests brought an
/// unlock. That settles what the lists leave open: a produced item needs the
/// recipe's data value (the red bed after red wool brings nothing), and ten
/// stacks are many items while nine are not.
#[test]
fn the_pick_probes_unlock_after_the_same_requests() {
    let bds = unlock_after_requests("pick/pick");
    assert_eq!(bds.len(), 192);
    let mut holder = Holder::new();
    assert_probe(&mut holder, &bds, &PICK_UNTIL_FULL_HOTBAR);
    holder.main().0.clear();
    for (slot, request) in PICK_STONES.enumerate() {
        holder.set(slot, "minecraft:stone", 0, 1);
        let ours = holder.check();
        assert_eq!(ours.is_some(), bds[request], "stack {}: {ours:?}", slot + 1);
    }
    holder.set(9, "minecraft:cow_spawn_egg", 0, 1);
    assert!(bds[PICK_TENTH]);
    assert_eq!(
        holder.check(),
        Some(vec!["minecraft:Chest_recipeId".to_owned()])
    );
    assert_probe(&mut holder, &bds, &PICK_AFTER_FULL_HOTBAR);

    let bds = unlock_after_requests("pick-data/pick-data");
    assert_eq!(bds.len(), 47);
    assert_probe(&mut Holder::new(), &bds, &PICK_DATA);
}

/// BDS saved a player that was given diamonds, an iron sword, a helmet and
/// torches while `dolimitedcrafting` was on: its book holds the initial
/// recipes and the one `/recipe` gave.
#[test]
fn under_limited_crafting_items_unlock_nothing_like_the_saved_bds_player() {
    let level = fixture("tests/fixtures/bds_1_26_51_level_data.json");
    let record = level["saved"]["records"]
        .as_object()
        .expect("records")
        .iter()
        .find(|(key, _)| key.starts_with("player_server_"))
        .and_then(|(_, value)| value.as_str())
        .expect("a saved player");
    let bytes: Vec<u8> = (0..record.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&record[i..i + 2], 16).expect("hex"))
        .collect();
    let saved = nbt::read_record(&bytes).expect("the player record");
    let mut theirs: Vec<String> = saved
        .compound("recipe_unlocking")
        .and_then(|unlocking| unlocking.list("unlocked_recipes"))
        .expect("the saved book")
        .iter()
        .map(|name| match name {
            Tag::String(name) => name.clone(),
            other => panic!("not a recipe name: {other:?}"),
        })
        .collect();

    let mut holder = Holder::new();
    let player = holder.player;
    let mut lines = vec!["/gamerule dolimitedcrafting true"];
    lines.extend(
        level["player_script"]
            .as_array()
            .expect("the player's commands")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .filter(|line| {
                ["/give", "/replaceitem", "/recipe"]
                    .iter()
                    .any(|command| line.starts_with(command))
            }),
    );
    assert_eq!(lines.len(), 6);
    for line in lines {
        assert!(holder.h.run(player, line).is_success(), "{line}");
        check(holder.h.world());
    }
    let mut ours = holder
        .h
        .world()
        .get::<UnlockedRecipes>(player)
        .expect("a book")
        .0
        .clone();
    assert_eq!(ours.last(), theirs.last());
    ours.sort_unstable();
    theirs.sort_unstable();
    assert_eq!(ours, theirs);
}

#[test]
fn the_index_holds_the_recipes_of_the_command_syntax_in_its_order() {
    let mut h = Harness::new();
    let unlocks = h.world().resource::<RecipeUnlocks>();
    let mut listed = HashSet::new();
    let syntax: Vec<&str> = unlockable_recipes(unastar_data::commands::vanilla())
        .filter(|name| listed.insert(*name))
        .collect();
    assert_eq!(unlocks.names, syntax);
    let many: Vec<&str> = unlocks
        .many_items
        .iter()
        .map(|&recipe| unlocks.names[recipe as usize].as_str())
        .collect();
    assert_eq!(many, ["minecraft:Chest_recipeId"]);
}

#[test]
fn items_of_one_tick_share_one_packet() {
    let mut holder = Holder::new();
    holder.set(0, "minecraft:wheat", 0, 1);
    holder.set(20, "minecraft:diamond", 0, 1);
    let mut ours = holder.check().expect("a packet");
    // BDS's player had the sword's recipe already when it got a diamond.
    let mut expected = captured_list("/give @s wheat 64");
    expected.extend(captured_list(
        "/replaceitem entity @s slot.hotbar 0 diamond 3",
    ));
    expected.push("minecraft:diamond_sword".to_owned());
    ours.sort_unstable();
    expected.sort_unstable();
    assert_eq!(ours, expected);
    assert_eq!(holder.check(), None);
}

/// Ours (BDS's answer is not measured): a recipe taken with `/recipe` stays
/// locked while its item is only held, and returns with more of the item.
#[test]
fn a_taken_recipe_returns_with_the_next_such_item() {
    let mut holder = Holder::new();
    let player = holder.player;
    holder.set(0, "minecraft:wheat", 0, 1);
    assert_eq!(holder.check().map(|list| list.len()), Some(3));
    let taken = holder.h.run(player, "/recipe take @s minecraft:bread");
    assert!(taken.is_success());
    holder.h.sent(player);
    assert_eq!(holder.check(), None);
    holder.set(1, "minecraft:cow_spawn_egg", 0, 1);
    assert_eq!(holder.check(), None);
    holder.set(0, "minecraft:wheat", 0, 2);
    assert_eq!(holder.check(), Some(vec!["minecraft:bread".to_owned()]));
}

/// Ours (BDS's answer is not measured): dragging, splitting or putting on
/// what the player has is no new item, so it does not undo `/recipe take`.
#[test]
fn moving_a_held_item_does_not_return_a_taken_recipe() {
    let wheat = |count| stack("minecraft:wheat", count);
    let mut holder = Holder::new();
    holder.set(0, "minecraft:wheat", 0, 64);
    assert_eq!(holder.check().map(|list| list.len()), Some(3));
    holder.command("/recipe take @s minecraft:bread");
    assert_eq!(holder.check(), None);

    let held = holder.lift(0);
    holder.lay(5, held);
    assert_eq!(holder.check(), None, "another slot");
    holder.lay(5, wheat(32));
    holder.lay(6, wheat(32));
    assert_eq!(holder.check(), None, "two stacks");

    let held = holder.lift(6);
    holder.cursor(held.clone());
    assert_eq!(holder.check(), None, "on the cursor");
    holder.cursor(ItemStack::empty());
    holder.lay(7, held);
    assert_eq!(holder.check(), None, "off the cursor");
    let held = holder.lift(7);
    holder.offhand(held.clone());
    assert_eq!(holder.check(), None, "in the off hand");
    holder.offhand(ItemStack::empty());
    holder.lay(8, held);
    assert_eq!(holder.check(), None, "out of the off hand");

    // More from a chest is new once it is in the main inventory.
    holder.cursor(wheat(1));
    assert_eq!(holder.check(), None, "still on the cursor");
    holder.cursor(ItemStack::empty());
    holder.lay(9, wheat(1));
    let bread = Some(vec!["minecraft:bread".to_owned()]);
    assert_eq!(holder.check(), bread, "one more");

    // What left the player over the cursor is new when it comes back.
    holder.command("/recipe take @s minecraft:bread");
    let held = holder.lift(9);
    holder.cursor(held.clone());
    assert_eq!(holder.check(), None);
    holder.cursor(ItemStack::empty());
    assert_eq!(holder.check(), None, "thrown");
    holder.lay(9, held);
    assert_eq!(holder.check(), bread, "picked up");
}

/// Turning `doLimitedCrafting` off is no reason to unlock what came before,
/// nor is moving it (ours for the move).
#[test]
fn items_from_before_the_rule_unlock_nothing_when_they_move() {
    let mut holder = Holder::new();
    holder.command("/gamerule dolimitedcrafting true");
    holder.set(0, "minecraft:wheat", 0, 10);
    assert_eq!(holder.check(), None);
    holder.command("/gamerule dolimitedcrafting false");
    let held = holder.lift(0);
    holder.lay(4, held);
    assert_eq!(holder.check(), None);
    holder.set(4, "minecraft:wheat", 0, 11);
    assert_eq!(holder.check(), Some(captured_list("/give @s wheat 64")));
}

#[derive(Deserialize)]
struct Unlocks {
    rows: Vec<UnlockCase>,
}

#[derive(Deserialize)]
struct UnlockCase {
    case: String,
    /// The console's commands by tick.
    commands: Vec<(u64, Vec<String>)>,
    /// `["unlocked", tick, recipes]` and `["response", tick, statuses]`.
    packets: Vec<(String, u64, Vec<String>)>,
}

/// The tick the sweep put the rules back on, still in the water.
const RULES_BACK: u64 = 40;

/// Every case of the recipe sweep: which items and rules unlock what, on
/// which tick, in one list or two, and what being in water does. A case is
/// compared up to its craft, which this harness has no client for. BDS's
/// water came a tick later in some runs.
#[test]
fn rules_ticks_and_water_unlock_like_bds() {
    let cases: Unlocks =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-recipe-unlocks.json")).unwrap();
    assert_eq!(cases.rows.len(), 83);
    let mut wrong = Vec::new();
    for case in &cases.rows {
        // It needs the slab's shape under the player.
        if case.case == "water-waterlogged_slab" {
            continue;
        }
        let mut holder = Holder::new();
        let player = holder.player;
        let craft = case
            .commands
            .iter()
            .filter(|(_, lines)| lines.iter().any(|line| line.starts_with("bds-sweep:craft")))
            .map(|(tick, _)| *tick)
            .next();
        let end = craft.unwrap_or(RULES_BACK + 5);
        let mut ours: Vec<(u64, Vec<String>)> = Vec::new();
        for tick in 0..end {
            let world = holder.h.world();
            if tick == 0 {
                crate::command::run_as_player(world, player, "recipe take @s *");
            }
            if tick == RULES_BACK {
                for line in ["dolimitedcrafting false", "recipesunlock true"] {
                    let line = format!("gamerule {line}");
                    crate::command::run_as_player(world, player, &line);
                }
            }
            for (_, lines) in case.commands.iter().filter(|(at, _)| *at == tick) {
                for line in lines.iter().filter(|line| !line.starts_with("bds-sweep:")) {
                    if let Some(block) = line.strip_prefix("setblock 0 -60 0 ") {
                        let water = InWater(block.contains("water"));
                        world.entity_mut(player).insert(water);
                    } else {
                        let line = line.replace("{player}", "Holder");
                        crate::command::run_as_player(world, player, &line);
                    }
                }
            }
            check(world);
            let sent = holder.h.sent(player);
            let lists = unlock_packets(&sent).into_iter().map(names);
            ours.extend(lists.map(|list| (tick, list)));
        }
        let bds: Vec<(u64, Vec<String>)> = case
            .packets
            .iter()
            .filter(|(kind, tick, _)| kind == "unlocked" && *tick < end)
            .map(|(_, tick, list)| (*tick, list.clone()))
            .collect();
        let late = u64::from(case.case.starts_with("water-"));
        let plain = |list: &[String]| -> std::collections::BTreeSet<String> {
            list.iter()
                .map(|name| name.trim_start_matches("minecraft:").to_owned())
                .collect()
        };
        let same = ours.len() == bds.len()
            && ours.iter().zip(&bds).all(|(ours, bds)| {
                plain(&ours.1) == plain(&bds.1) && (ours.0..=ours.0 + late).contains(&bds.0)
            });
        if !same {
            wrong.push(format!("{}: BDS {bds:?}, ours {ours:?}", case.case));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Many items are ten occupied slots, however the tenth got its stack.
#[test]
fn a_split_into_the_tenth_slot_unlocks_the_chest() {
    let mut holder = Holder::new();
    holder.set(0, "minecraft:stone", 0, 2);
    for slot in 1..9 {
        holder.set(slot, "minecraft:stone", 0, 1);
    }
    assert!(holder.check().is_some());
    holder.set(0, "minecraft:stone", 0, 1);
    holder.set(9, "minecraft:stone", 0, 1);
    assert_eq!(
        holder.check(),
        Some(vec!["minecraft:Chest_recipeId".to_owned()])
    );
}

#[test]
fn a_check_reads_only_what_changed() {
    let mut holder = Holder::new();
    holder.set(0, "minecraft:wheat", 0, 5);
    assert!(holder.check().is_some());
    assert_eq!(
        holder.work().triggers,
        3,
        "wheat's recipes, not all of them"
    );
    // The first book joins the player as a new component; that is one visit.
    holder.check();

    let settled = holder.work();
    for _ in 0..100 {
        assert_eq!(holder.check(), None);
    }
    assert_eq!(holder.work(), settled, "no inventory changed");

    // Using an item up changes the inventory without anything arriving.
    holder.set(0, "minecraft:wheat", 0, 4);
    assert_eq!(holder.check(), None);
    let used = holder.work();
    assert_eq!(used.players, settled.players + 1);
    // The main inventory, the cursor and crafting grid, armour, off hand.
    assert_eq!(used.slots, settled.slots + 36 + PLAYER_UI_SIZE as u64 + 5);
    assert_eq!(used.triggers, settled.triggers);
}

/// A joined player after its spawn status, and its packets.
fn join(
    saved: Option<PlayerData>,
) -> (GameServer, Entity, Receiver<jolyne::valentine::McpePacket>) {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let (outbound_tx, rx) = tokio::sync::mpsc::channel(4096);
    let player = server
        .spawn_player(PlayerSpawnData {
            session_id: 9,
            display_name: "Reader".into(),
            xuid: None,
            uuid: Some(uuid::Uuid::from_u128(9).to_string()),
            runtime_id: 9,
            position: glam::DVec3::new(0.5, 17.0, 0.5),
            outbound_tx,
            saved_data: saved,
            chunk_radius: 2,
        })
        .expect("a valid player");
    for _ in 0..20 {
        server.tick();
    }
    assert!(
        server
            .ecs
            .world()
            .get::<AwaitingSpawnStatus>(player)
            .is_none()
    );
    (server, player, rx)
}

fn put(server: &mut GameServer, player: Entity, slot: usize, item: &str) {
    server
        .ecs
        .world_mut()
        .get_mut::<MainInventory>(player)
        .unwrap()
        .0
        .set_item(slot, stack(item, 1))
        .unwrap();
}

fn received(rx: &mut Receiver<jolyne::valentine::McpePacket>) -> Vec<McpePacketData> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|packet| packet.data)
        .filter(|packet| matches!(packet, McpePacketData::UnlockedRecipesPacket(_)))
        .collect()
}

/// Through real ticks and the stored JSON: the join lists the saved book, the
/// items the player still holds bring nothing, a new one only what is new.
#[test]
fn a_saved_book_is_listed_at_the_next_join_and_only_new_recipes_follow() {
    let wheat = captured_list("/give @s wheat 64");
    let (mut server, player, mut rx) = join(None);
    let mut book = UnlockedRecipes::default();
    assert_eq!(
        received(&mut rx),
        [McpePacketData::UnlockedRecipesPacket(recipes_join_packet(
            &book
        ))]
    );
    put(&mut server, player, 0, "minecraft:wheat");
    server.tick();
    assert_eq!(
        received(&mut rx),
        [McpePacketData::UnlockedRecipesPacket(
            newly_unlocked_packet(wheat.clone())
        )]
    );
    book.0.extend(wheat);

    let (_, record) = player_record(server.ecs.world(), player).expect("a record");
    let stored = serde_json::to_vec(&record).unwrap();
    let (mut server, player, mut rx) = join(Some(serde_json::from_slice(&stored).unwrap()));
    assert_eq!(
        received(&mut rx),
        [McpePacketData::UnlockedRecipesPacket(recipes_join_packet(
            &book
        ))]
    );
    put(&mut server, player, 1, "minecraft:stone");
    server.tick();
    // Two stacks are not many items: BDS's list without the chest.
    let mut stone = captured_list("/give @s stone 600");
    assert_eq!(stone.remove(0), "minecraft:Chest_recipeId");
    let stone = McpePacketData::UnlockedRecipesPacket(newly_unlocked_packet(stone));
    assert_eq!(in_any_order(&received(&mut rx)), in_any_order(&[stone]));

    let settled = *server.ecs.world().resource::<UnlockWork>();
    for _ in 0..20 {
        server.tick();
    }
    assert_eq!(*server.ecs.world().resource::<UnlockWork>(), settled);
    assert!(received(&mut rx).is_empty());
}

/// The recipes the vanilla data unlocks in water, in the `/recipe` syntax
/// order.
const IN_WATER: [&str; 11] = [
    "minecraft:poplar_boat",
    "minecraft:pale_oak_boat",
    "minecraft:acacia_boat",
    "minecraft:birch_boat",
    "minecraft:boat",
    "minecraft:dark_oak_boat",
    "minecraft:jungle_boat",
    "minecraft:spruce_boat",
    "minecraft:bamboo_raft",
    "minecraft:cherry_boat",
    "minecraft:mangrove_boat",
];

/// The block `player`'s feet are in.
fn feet(world: &World, player: Entity) -> IVec3 {
    let eyes = world.get::<Position>(player).unwrap().0;
    (eyes - DVec3::Y * PLAYER_EYE_HEIGHT).floor().as_ivec3()
}

/// The block at `player`'s feet becomes `block`; then a tick in which the
/// player sends an input without moving.
fn stand_in(server: &mut GameServer, player: Entity, block: u32) {
    let world = server.ecs.world_mut();
    let feet = feet(world, player);
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(feet.x >> 4, feet.z >> 4)
        .expect("a loaded chunk");
    world.get_mut::<ChunkData>(chunk).unwrap().inner.set_block(
        (feet.x & 15) as u8,
        feet.y as i16,
        (feet.z & 15) as u8,
        block,
    );
    assert_eq!(world.block_at(feet), Some(block));
    let still = Move {
        delta: DVec3::ZERO,
        jumped: false,
        on_ground: true,
    };
    world
        .get_mut::<PlayerMoves>(player)
        .unwrap()
        .record(still, false, Toggles::default());
    server.tick();
}

/// Through real ticks: the boats come one tick after the player got into
/// water, and staying there costs nothing.
#[test]
fn getting_into_water_unlocks_the_boats_a_tick_later() {
    let (mut server, player, mut rx) = join(None);
    let at = feet(server.ecs.world(), player);
    tick_until_loaded(&mut server, &[at], GameServer::tick);
    received(&mut rx);

    stand_in(&mut server, player, *blocks::AIR);
    assert!(received(&mut rx).is_empty());

    stand_in(&mut server, player, *blocks::WATER);
    assert!(received(&mut rx).is_empty(), "the tick it gets in");
    stand_in(&mut server, player, *blocks::WATER);
    let boats = IN_WATER.map(str::to_owned).to_vec();
    assert_eq!(
        received(&mut rx),
        [McpePacketData::UnlockedRecipesPacket(
            newly_unlocked_packet(boats)
        )]
    );

    // The first book joins the player as a new component; that is one visit.
    stand_in(&mut server, player, *blocks::WATER);
    let settled = *server.ecs.world().resource::<UnlockWork>();
    for _ in 0..5 {
        stand_in(&mut server, player, *blocks::WATER);
    }
    let now = *server.ecs.world().resource::<UnlockWork>();
    assert_eq!(now, settled, "staying in water costs no check");

    // A taken boat comes back at once.
    let world = server.ecs.world_mut();
    let mut book = world.get_mut::<UnlockedRecipes>(player).unwrap();
    book.0.retain(|recipe| recipe != "minecraft:boat");
    stand_in(&mut server, player, *blocks::WATER);
    assert_eq!(
        received(&mut rx),
        [McpePacketData::UnlockedRecipesPacket(
            newly_unlocked_packet(vec!["minecraft:boat".to_owned()])
        )]
    );
}
