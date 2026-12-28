//! Trading with a villager as a joined player does it: the click, the item
//! stack requests and the close go through the server's queues and tick.
//!
//! The trader is a fletcher: its first offer is always 32 sticks for an
//! emerald, its third 26 flint for an emerald at the second tier. The prices of
//! BDS are compared in `mob::trade`; its answers to requests (`answers` of
//! `measured/technical/trading.json`) are named where a test expects them.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{
    ContainerClosePacket, EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status,
    FullContainerName, ItemStackRequestCerealConsumeActionData,
    ItemStackRequestCerealCraftRecipeActionData, ItemStackRequestCerealCraftRecipeAutoActionData,
    ItemStackRequestCerealSlotInfoData, ItemStackRequestCerealTakeActionData,
    ItemStackRequestPacket, ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action, McpePacketData,
    TypedClientNetIdstructItemStackRequestIdTagint32T0, TypedServerNetIdstructRecipeNetIdTag,
    UpdateTradePacket, actor_data_i_ds as ids,
};
use unastar_data::actor_components::body::ActorDamageCause;
use zuri_nbt::NBTTag;

use super::raiders::hit;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ContainerWindows, EffectType, Effects, MainInventory, PlayerUi, Position, Rotation, RuntimeId,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::{SelfEvent, SpawnEntityConfig, SpawnEntityTimers};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::interaction::actions::MobActionQueue;
#[cfg(feature = "java-data")]
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::Dead;
#[cfg(feature = "java-data")]
use crate::entity::mob::trade::make_maps;
use crate::entity::mob::trade::{Customer, LEVEL_UP_TICKS, Trades, stock};
use crate::entity::mob::village::love::Willing;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::xp_orb::XpOrb;
use crate::item::ItemStack;
use crate::protection::{Protection, Tier};
use crate::server::game::capture_replay::{FEET, Replay, SESSION};
#[cfg(feature = "java-data")]
use crate::server::game::maps::{Maps, items::shown};
use crate::server::game::packet_queues::{InventoryAction, InventoryPacketQueue};
use crate::server::game::types::ServerConfigResource;
use crate::server::game::{PlayerSpawnData, world_stack};

const VILLAGER: &str = "minecraft:villager_v2";
const STICK: &str = "minecraft:stick";
const EMERALD: &str = "minecraft:emerald";
const FLINT: &str = "minecraft:flint";
/// What a fletcher's second offer gives: one of the two.
const ARROW: &str = "minecraft:arrow";
/// The offers used here, by the number a request names them by.
const STICKS_FOR_EMERALD: u32 = 1;
const SECOND_OFFER: u32 = 2;
const FLINT_FOR_EMERALD: u32 = 3;

/// A container a request names, and the slot in it.
type Place = (Name, u8);
const FIRST: Place = (Name::Trade2Ingredient1Container, 4);
const SECOND: Place = (Name::Trade2Ingredient2Container, 5);
const CREATED: Name = Name::CreatedOutputContainer;

const fn hotbar(slot: u8) -> Place {
    (Name::HotbarContainer, slot)
}

/// A joined player two blocks from a fletcher that never moves by itself.
struct Shop {
    h: Replay,
    trader: Entity,
    /// The id of the next request.
    request: i32,
    /// What the client was sent with the answer to the last one.
    answer: Vec<McpePacketData>,
}

/// A villager with `event` fired on it, two blocks from the player.
fn villager(h: &mut Replay, event: &str) -> Entity {
    let world = h.world();
    let feet = FEET + DVec3::X * 2.0;
    let mob = spawn_mob(world, VILLAGER, feet, 0.0, SpawnCause::Spawned).unwrap();
    fire_named(world, mob, &SelfEvent(event.into()), None, "test");
    apply_pending_definitions(world);
    world.entity_mut(mob).remove::<MobBrain>();
    mob
}

/// A fletcher whose second offer gives `sells`.
fn fletcher(h: &mut Replay, sells: &str) -> Entity {
    for _ in 0..200 {
        let mob = villager(h, "minecraft:become_fletcher");
        assert!(stock(h.world(), mob));
        let trades = h.world().get::<Trades>(mob).unwrap();
        if trades.offers[1].gives.item_id() == sells {
            return mob;
        }
        h.world().despawn(mob);
    }
    panic!("no fletcher sells {sells} in 200 spawns");
}

fn craft(net_id: u32, times: u8) -> Action {
    Action::CraftRecipeActionData(ItemStackRequestCerealCraftRecipeActionData {
        recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id: net_id },
        numberofrequestedcrafts: times,
        ..Default::default()
    })
}

/// The craft of a player that clicks the offer: paid from the inventory.
fn craft_auto(net_id: u32, times: u8) -> Action {
    Action::CraftRecipeAutoActionData(ItemStackRequestCerealCraftRecipeAutoActionData {
        recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id: net_id },
        numberofrequestedcrafts: times,
        ..Default::default()
    })
}

fn at((container_name, slot): Place, net_id_variant: i32) -> ItemStackRequestCerealSlotInfoData {
    ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: None,
        },
        slot,
        net_id_variant,
    }
}

fn take(
    amount: u8,
    source: ItemStackRequestCerealSlotInfoData,
    destination: ItemStackRequestCerealSlotInfoData,
) -> Action {
    Action::TakeActionData(ItemStackRequestCerealTakeActionData {
        amount,
        source,
        destination,
        ..Default::default()
    })
}

impl Shop {
    fn new(sells: &str) -> Self {
        let mut h = Replay::new();
        let trader = fletcher(&mut h, sells);
        let mut shop = Self {
            h,
            trader,
            request: -1,
            answer: Vec::new(),
        };
        shop.settle();
        shop
    }

    /// Let the trader come to stand on the ground.
    fn settle(&mut self) {
        self.ticks(5);
        self.h.drain();
    }

    fn ticks(&mut self, n: u64) {
        for _ in 0..n {
            self.h.tick();
        }
    }

    fn trades(&mut self) -> Trades {
        let trader = self.trader;
        self.h.world().get::<Trades>(trader).unwrap().clone()
    }

    fn trades_mut(&mut self) -> Mut<'_, Trades> {
        let trader = self.trader;
        self.h.world().get_mut::<Trades>(trader).unwrap()
    }

    fn give(&mut self, slot: usize, item: &str, count: u8) {
        let stack = world_stack(self.h.world(), item, count).unwrap();
        self.h.put(slot, stack);
    }

    /// `player` clicks the trader.
    fn click(&mut self, player: Entity) {
        let trader = self.trader;
        let runtime_id = self.h.world().get::<RuntimeId>(trader).unwrap().0;
        let transaction = ItemUseOnActorInventoryTransaction {
            runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id as u64,
            },
            action_type: ActionType::Interact,
            ..Default::default()
        };
        self.h
            .world()
            .resource_mut::<MobActionQueue>()
            .0
            .push((player, transaction));
        self.h.tick();
    }

    /// Click the trader; the screen that opened.
    fn open(&mut self) -> UpdateTradePacket {
        let player = self.h.player;
        self.h.drain();
        self.click(player);
        self.h
            .drain()
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::UpdateTradePacket(packet) => Some(packet),
                _ => None,
            })
            .expect("the trade screen opens")
    }

    fn window(&mut self) -> Option<u8> {
        let player = self.h.player;
        let windows = self.h.world().get::<ContainerWindows>(player).unwrap();
        windows.open_id()
    }

    fn queue(&mut self, action: InventoryAction) {
        let player = self.h.player;
        self.h
            .world()
            .resource_mut::<InventoryPacketQueue>()
            .0
            .push((player, action));
        self.h.tick();
    }

    fn close(&mut self) {
        let container_id = self.window().expect("a screen is open");
        self.queue(InventoryAction::ContainerClose(ContainerClosePacket {
            container_id,
            container_type: 15,
            server_initiated_close: false,
        }));
    }

    fn stack(&mut self, (name, slot): Place) -> ItemStack {
        let player = self.h.player;
        let world = self.h.world();
        let inventory = match name {
            Name::HotbarContainer => &world.get::<MainInventory>(player).unwrap().0,
            _ => &world.get::<PlayerUi>(player).unwrap().0,
        };
        inventory.item(usize::from(slot)).unwrap().clone()
    }

    /// Everything the player has: its inventory, then what is on the screen.
    fn belongings(&mut self) -> Vec<(String, u8)> {
        let player = self.h.player;
        let world = self.h.world();
        let main = world.get::<MainInventory>(player).unwrap().0.slots();
        let ui = world.get::<PlayerUi>(player).unwrap().0.slots();
        main.iter()
            .chain(ui)
            .map(|stack| (stack.item_id().to_owned(), stack.count))
            .collect()
    }

    /// How many of `item` the player has.
    fn has(&mut self, item: &str) -> u32 {
        self.belongings()
            .iter()
            .filter(|(name, _)| name == item)
            .map(|(_, count)| u32::from(*count))
            .sum()
    }

    fn pay(&mut self, from: Place, amount: u8) -> Action {
        let net_id = self.stack(from).net_id;
        Action::ConsumeActionData(ItemStackRequestCerealConsumeActionData {
            amount,
            source: at(from, net_id),
            ..Default::default()
        })
    }

    /// Send a packet with a request of each of `requests`; how each ended.
    fn send(&mut self, requests: Vec<Vec<Action>>) -> Vec<Status> {
        let requests = requests
            .into_iter()
            .map(|actions| {
                let id = self.request;
                self.request -= 2;
                ItemStackRequestPacketDataRequestData {
                    client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
                    actions,
                    ..Default::default()
                }
            })
            .collect();
        self.h.drain();
        self.queue(InventoryAction::ItemStackRequest(ItemStackRequestPacket {
            requests,
        }));
        self.answer = self.h.drain();
        self.answer
            .iter()
            .find_map(|packet| match packet {
                McpePacketData::ItemStackResponsePacket(packet) => {
                    Some(packet.responses.iter().map(|r| r.result).collect())
                }
                _ => None,
            })
            .expect("a response")
    }

    /// Move `amount` from one slot to another.
    fn carry(&mut self, amount: u8, from: Place, to: Place) -> Status {
        let source = at(from, self.stack(from).net_id);
        let target = at(to, self.stack(to).net_id);
        self.send(vec![vec![take(amount, source, target)]])[0]
    }

    /// Trade: `craft`, pay with `paid`, take `amount` of the output to `to`.
    fn buy(&mut self, craft: Action, paid: &[(Place, u8)], amount: u8, to: Place) -> Status {
        let mut actions = vec![craft];
        for &(from, count) in paid {
            let pay = self.pay(from, count);
            actions.push(pay);
        }
        actions.push(take(amount, at((CREATED, 50), self.request), at(to, 0)));
        self.send(vec![actions])[0]
    }

    fn customer(&mut self) -> Option<Entity> {
        let trader = self.trader;
        let customer = self.h.world().get::<Customer>(trader);
        customer.map(|customer| customer.player)
    }

    /// An `Int` of the trader's actor data.
    fn shown(&mut self, key: u32) -> i32 {
        use jolyne::valentine::types::DataItemEntryPayload;
        let trader = self.trader;
        let data = self.h.world().get::<EntityMetadata>(trader).unwrap();
        match data.get(key) {
            Some(DataItemEntryPayload::DataItemIntPayload(row)) => row.value,
            other => panic!("actor data {key}: {other:?}"),
        }
    }
}

type Recipe = std::collections::HashMap<String, NBTTag>;

/// The offers a trade screen shows.
fn recipes(packet: &UpdateTradePacket) -> Vec<Recipe> {
    let mut data: &[u8] = &packet.data.0;
    let NBTTag::Compound(root) =
        NBTTag::read(&mut data, crate::world::block_entity::NetworkReader).unwrap()
    else {
        panic!("the offers are a compound");
    };
    let Some(NBTTag::List(recipes)) = root.0.get("Recipes") else {
        panic!("the offers have recipes");
    };
    let compound = |recipe: &NBTTag| match recipe {
        NBTTag::Compound(recipe) => recipe.0.clone(),
        other => panic!("{other:?}"),
    };
    recipes.0.iter().map(compound).collect()
}

/// The whole number `name` of `recipe`; `Count` of an item in it as
/// `buyA.Count`.
fn number(recipe: &Recipe, name: &str) -> i32 {
    if let Some((item, field)) = name.split_once('.') {
        let Some(NBTTag::Compound(item)) = recipe.get(item) else {
            panic!("{name}: no such item");
        };
        return number(&item.0, field);
    }
    match recipe.get(name) {
        Some(NBTTag::Int(value)) => value.0,
        Some(NBTTag::Byte(value)) => i32::from(value.0),
        other => panic!("{name}: {other:?}"),
    }
}

/// The player clicks a fletcher, puts sticks in the first slot and takes an
/// emerald for them. The trader counts the use, learns from it and drops
/// experience.
#[test]
fn a_player_sells_sticks_to_a_fletcher() {
    let mut shop = Shop::new(ARROW);
    let player = shop.h.player;
    let packet = shop.open();
    assert_eq!(Some(packet.container_id), shop.window());
    assert_eq!((packet.type_, packet.trader_tier), (15, 0));
    assert!(packet.use_new_trade_screen && packet.using_economy_trade);
    assert_eq!(&*packet.display_name, "entity.villager.fletcher");
    assert_eq!(shop.customer(), Some(player));

    // Every offer of every tier, numbered from 1.
    let offers = shop.trades().offers;
    let shown = recipes(&packet);
    assert_eq!(shown.len(), offers.len());
    for ((recipe, offer), net_id) in shown.iter().zip(&offers).zip(1..) {
        assert_eq!(number(recipe, "netId"), net_id);
        assert_eq!(number(recipe, "tier"), offer.tier as i32);
        assert_eq!(number(recipe, "sell.Count"), i32::from(offer.gives.count));
    }
    assert_eq!(offers.last().unwrap().tier, 4);

    shop.give(0, STICK, 40);
    assert_eq!(shop.carry(32, hotbar(0), FIRST), Status::Success);
    let craft = craft(STICKS_FOR_EMERALD, 1);
    let bought = shop.buy(craft, &[(FIRST, 32)], 1, hotbar(1));
    assert_eq!(bought, Status::Success);
    let told = crate::server::game::telemetry::tests::told_as_bds(&shop.answer);
    assert_eq!(told, ["Trading"]);
    assert_eq!(shop.stack(hotbar(1)).item_id(), EMERALD);
    assert_eq!((shop.has(STICK), shop.has(EMERALD)), (8, 1));
    let trades = shop.trades();
    assert_eq!((trades.offers[0].uses, trades.experience), (1, 2));
    assert_eq!(shop.shown(ids::TRADE_EXPERIENCE), 2);
    let world = shop.h.world();
    assert!(world.get::<Willing>(shop.trader).is_some(), "a new offer");
    let orbs: u32 = world
        .query::<&XpOrb>()
        .iter(world)
        .map(|orb| orb.value)
        .sum();
    assert!((3..=6).contains(&orbs), "{orbs} experience");
}

/// What a hostile client asks for is refused whole: nothing is taken, given
/// or counted.
#[test]
fn a_trade_is_refused_whole_when_its_request_lies() {
    let mut shop = Shop::new(ARROW);
    shop.open();
    for (slot, item, count) in [
        (0, STICK, 64),
        (1, "minecraft:dirt", 64),
        (2, FLINT, 64),
        (3, EMERALD, 13),
    ] {
        shop.give(slot, item, count);
    }
    let (sticks, dirt, flint, emeralds) = (hotbar(0), hotbar(1), hotbar(2), hotbar(3));
    let free = hotbar(8);
    let before = (shop.belongings(), shop.trades());

    type Lie<'a> = (&'a str, u32, u8, &'a [(Place, u8)], u8);
    let lies: [Lie<'_>; 13] = [
        ("unpaid", STICKS_FOR_EMERALD, 1, &[], 1),
        ("one short", STICKS_FOR_EMERALD, 1, &[(sticks, 31)], 1),
        ("one too many", STICKS_FOR_EMERALD, 1, &[(sticks, 33)], 1),
        ("dirt", STICKS_FOR_EMERALD, 1, &[(dirt, 32)], 1),
        (
            "two for one price",
            STICKS_FOR_EMERALD,
            2,
            &[(sticks, 32)],
            2,
        ),
        (
            "more than it gives",
            STICKS_FOR_EMERALD,
            1,
            &[(sticks, 32)],
            2,
        ),
        (
            "a slot named twice",
            STICKS_FOR_EMERALD,
            3,
            &[(sticks, 48), (sticks, 48)],
            3,
        ),
        (
            "a tier not reached",
            FLINT_FOR_EMERALD,
            1,
            &[(flint, 26)],
            1,
        ),
        ("no offer", 0, 1, &[(sticks, 32)], 1),
        ("past the last offer", 99, 1, &[(sticks, 32)], 1),
        ("no such number", u32::MAX, 1, &[(sticks, 32)], 1),
        ("no times", STICKS_FOR_EMERALD, 0, &[], 1),
        (
            "more than its uses",
            SECOND_OFFER,
            13,
            &[(emeralds, 13)],
            208,
        ),
    ];
    for (lie, net_id, times, paid, amount) in lies {
        for craft in [craft(net_id, times), craft_auto(net_id, times)] {
            assert_ne!(
                shop.buy(craft, paid, amount, free),
                Status::Success,
                "{lie}"
            );
            assert_eq!((shop.belongings(), shop.trades()), before, "{lie}");
        }
    }

    // Paid without taking the output, crafted twice for one price, and paid
    // without a trade.
    let paid = shop.pay(sticks, 32);
    let output = |shop: &Shop| take(1, at((CREATED, 50), shop.request), at(free, 0));
    let twice = vec![
        craft(STICKS_FOR_EMERALD, 1),
        craft(STICKS_FOR_EMERALD, 1),
        paid.clone(),
        output(&shop),
    ];
    for actions in [
        vec![craft(STICKS_FOR_EMERALD, 1), paid.clone()],
        twice,
        vec![paid.clone()],
    ] {
        assert_ne!(
            shop.send(vec![actions.clone()])[0],
            Status::Success,
            "{actions:?}"
        );
        assert_eq!((shop.belongings(), shop.trades()), before, "{actions:?}");
    }

    // The same trade is refused once the screen is closed, and done on it.
    shop.close();
    let price: &[(Place, u8)] = &[(sticks, 32)];
    let late = shop.buy(craft(STICKS_FOR_EMERALD, 1), price, 1, free);
    assert_ne!(late, Status::Success);
    assert_eq!((shop.belongings(), shop.trades()), before);
    shop.open();
    let fair = shop.buy(craft(STICKS_FOR_EMERALD, 1), price, 1, free);
    assert_eq!(fair, Status::Success);
}

/// The last use of an offer is sold once, also to two requests in a packet.
#[test]
fn an_offer_is_sold_as_often_as_it_has_uses() {
    let mut shop = Shop::new(ARROW);
    let most = shop.trades().offers[0].max_uses;
    shop.trades_mut().offers[0].uses = most - 1;
    shop.open();
    shop.give(0, STICK, 64);
    let requests = (0..2)
        .map(|index| {
            let paid = shop.pay(hotbar(0), 32);
            let output = at((CREATED, 50), shop.request - 2 * index);
            let to = at(hotbar(4 + index as u8), 0);
            vec![craft(STICKS_FOR_EMERALD, 1), paid, take(1, output, to)]
        })
        .collect();
    let results = shop.send(requests);
    assert_eq!(results[0], Status::Success);
    // As BDS answers for an offer that is used up.
    assert_eq!(results[1], Status::InvalidCraftResult);
    assert_eq!((shop.has(STICK), shop.has(EMERALD)), (32, 1));
    assert_eq!(shop.trades().offers[0].uses, most);
}

/// The price a trade takes is the one shown: raised by demand, lowered by a
/// cure. A second item keeps its count.
#[test]
fn a_trade_takes_the_price_its_screen_showed() {
    let mut shop = Shop::new(FLINT);
    for (demand, cured, price) in [(16, [0, 0], 57_u8), (0, [-25, -20], 26)] {
        shop.trades_mut().offers[0].demand = demand;
        shop.trades_mut().cured = cured;
        let packet = shop.open();
        let shown = &recipes(&packet)[0];
        assert_eq!(number(shown, "buyA.Count"), i32::from(price));
        assert_eq!(number(shown, "buyCountA"), 32);
        shop.give(0, STICK, 64);
        let sticks = hotbar(0);
        let craft = craft(STICKS_FOR_EMERALD, 1);
        let cheap = shop.buy(craft.clone(), &[(sticks, price - 1)], 1, hotbar(4));
        assert_ne!(cheap, Status::Success, "{price}");
        let paid = shop.buy(craft, &[(sticks, price)], 1, hotbar(4));
        assert_eq!(paid, Status::Success, "{price}");
        assert_eq!(shop.has(STICK), u32::from(64 - price));
        shop.h.clear();
        shop.close();
    }

    // An emerald and ten gravel for ten flint.
    shop.trades_mut().cured = [0, 0];
    let packet = shop.open();
    assert_eq!(number(&recipes(&packet)[1], "buyB.Count"), 10);
    shop.give(0, EMERALD, 1);
    shop.give(1, "minecraft:gravel", 10);
    assert_eq!(shop.carry(1, hotbar(0), FIRST), Status::Success);
    let craft = craft(SECOND_OFFER, 1);
    let half = shop.buy(craft.clone(), &[(FIRST, 1)], 10, hotbar(4));
    assert_ne!(half, Status::Success);
    assert_eq!(shop.carry(10, hotbar(1), SECOND), Status::Success);
    let whole = shop.buy(craft, &[(FIRST, 1), (SECOND, 10)], 10, hotbar(4));
    assert_eq!(whole, Status::Success);
    assert_eq!(shop.has(FLINT), 10);
    assert_eq!(shop.has(EMERALD) + shop.has("minecraft:gravel"), 0);
}

/// `technical/locked_offers.json`: BDS sells a new fletcher's offers of every tier for
/// their full price. A world does as its protection says; the usual one refuses.
#[test]
fn an_offer_of_a_later_tier_is_sold_only_where_bds_rules() {
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/locked_offers.json"
    ))
    .unwrap();
    let screens = recorded["cases"]["screens"]["only"][0].as_array().unwrap();
    let flint = |label: &str| {
        let screen = screens.iter().find(|screen| screen[0] == label).unwrap();
        assert_eq!(screen[2]["data"]["Recipes"][2]["tier"], 1);
        screen[2]["data"]["Recipes"][2]["uses"].as_u64().unwrap() as u32
    };
    assert_eq!((flint("fresh"), flint("after")), (0, 1));

    for (tier, uses) in [
        (Tier::Vanilla, flint("after")),
        (Tier::Standard, 0),
        (Tier::Competitive, 0),
    ] {
        let mut shop = Shop::new(ARROW);
        let mut config = shop.h.world().resource_mut::<ServerConfigResource>();
        config.0.protection = Protection::of_tier(tier);
        shop.give(0, FLINT, 26);
        shop.open();
        let price: &[(Place, u8)] = &[(hotbar(0), 26)];
        let craft = craft_auto(FLINT_FOR_EMERALD, 1);
        let status = shop.buy(craft, price, 1, hotbar(5));
        assert_eq!(status == Status::Success, uses == 1, "{tier:?}");
        assert_eq!(shop.trades().offers[2].uses, uses, "{tier:?}");
        // Paid in full: nothing is made.
        let had = (shop.has(FLINT), shop.has(EMERALD));
        assert_eq!(had, (26 * (1 - uses), uses), "{tier:?}");
    }
}

/// However a trade ends, the screen closes and the trader is free. What lay on the
/// screen stays there, out of reach, until the player trades again, with whomever: BDS
/// 1.26.51 in `technical/trade_left.json`.
#[test]
fn the_items_on_the_screen_wait_for_the_next_trade_like_bds() {
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/trade_left.json"
    ))
    .unwrap();
    // The sticks went and came back for every way the screen closed, and never
    // lay on the ground.
    let trading = &recorded["cases"]["trading"];
    for session in trading["only"].as_array().unwrap() {
        let rows = session.as_array().unwrap();
        let gone = rows.iter().filter(|row| row[2] == serde_json::json!({}));
        assert_eq!(gone.count(), 4);
    }
    let rows = trading["rows"].as_array().unwrap();
    let mut lying = rows.iter().filter(|row| row[1] == "items");
    assert!(lying.all(|row| row[2] == serde_json::json!([])));

    let mut shop = Shop::new(ARROW);
    let first = shop.trader;
    shop.h.world().despawn(first);
    type End = fn(&mut Shop);
    let ends: [(&str, End); 5] = [
        ("closed", Shop::close),
        ("walked away", |shop| {
            let player = shop.h.player;
            let away = FEET + DVec3::new(-10.0, PLAYER_EYE_HEIGHT, 0.0);
            shop.h.world().get_mut::<Position>(player).unwrap().0 = away;
        }),
        ("hurt", |shop| {
            let trader = shop.trader;
            let blow = hit(1.0, ActorDamageCause::EntityAttack, None);
            hurt_mob(shop.h.world(), trader, blow);
        }),
        ("killed", |shop| {
            let trader = shop.trader;
            let blow = hit(1000.0, ActorDamageCause::EntityAttack, None);
            hurt_mob(shop.h.world(), trader, blow);
            assert!(shop.h.world().get::<Dead>(trader).is_some());
        }),
        ("gone", |shop| {
            let trader = shop.trader;
            shop.h.world().despawn(trader);
        }),
    ];
    for (why, end) in ends {
        shop.trader = fletcher(&mut shop.h, ARROW);
        shop.settle();
        shop.h.clear();
        shop.give(0, STICK, 64);
        shop.open();
        assert_eq!(shop.carry(40, hotbar(0), FIRST), Status::Success, "{why}");
        assert_eq!(shop.stack(FIRST).count, 40, "{why}");
        end(&mut shop);
        shop.ticks(2);

        assert_eq!(shop.window(), None, "{why}");
        assert_eq!(shop.stack(hotbar(0)).count, 24, "{why}");
        assert_eq!(shop.stack(FIRST).count, 40, "{why}");
        assert_eq!(shop.customer(), None, "{why}");
        let paid = [(FIRST, 32)];
        let late = shop.buy(craft(STICKS_FOR_EMERALD, 1), &paid, 1, hotbar(5));
        assert_ne!(late, Status::Success, "{why}");
        assert_ne!(shop.carry(40, FIRST, hotbar(0)), Status::Success, "{why}");
        assert_eq!((shop.has(STICK), shop.has(EMERALD)), (64, 0), "{why}");

        let (player, trader) = (shop.h.player, shop.trader);
        let world = shop.h.world();
        world.get_mut::<Position>(player).unwrap().0 = FEET + DVec3::Y * PLAYER_EYE_HEIGHT;
        if world.get_entity(trader).is_ok() {
            world.despawn(trader);
        }
        shop.trader = fletcher(&mut shop.h, ARROW);
        shop.settle();
        shop.open();
        assert_eq!(shop.carry(40, FIRST, hotbar(0)), Status::Success, "{why}");
        assert_eq!(shop.stack(hotbar(0)).count, 64, "{why}");
        shop.close();
        let trader = shop.trader;
        shop.h.world().despawn(trader);
    }
}

/// One player at a time: the next is served when the first closed the screen
/// or left the server.
#[test]
fn a_trader_serves_one_player_at_a_time() {
    let mut shop = Shop::new(ARROW);
    let first = shop.h.player;
    let (outbound_tx, _packets) = tokio::sync::mpsc::channel(1 << 16);
    let second = shop
        .h
        .server
        .spawn_player(PlayerSpawnData {
            session_id: SESSION + 1,
            display_name: "Second".into(),
            xuid: None,
            uuid: Some(format!("00000000-0000-0000-0000-{:012}", SESSION + 1)),
            runtime_id: SESSION as i64 + 1,
            position: FEET + DVec3::new(0.0, PLAYER_EYE_HEIGHT, 1.0),
            outbound_tx,
            saved_data: None,
            chunk_radius: 2,
        })
        .expect("a second player joins");
    shop.ticks(2);
    shop.open();
    shop.click(second);
    assert_eq!(shop.customer(), Some(first));
    let windows = shop.h.world().get::<ContainerWindows>(second).unwrap();
    assert_eq!(windows.open_id(), None);

    shop.close();
    shop.click(second);
    assert_eq!(shop.customer(), Some(second));
    shop.h.server.despawn_player(SESSION + 1);
    shop.ticks(2);
    assert_eq!(shop.customer(), None);
    shop.open();
    assert_eq!(shop.customer(), Some(first));
}

/// A villager that has learnt enough waits for its customer to leave, then
/// reaches its next tier, whose offers can be used from then on.
#[test]
fn a_villager_reaches_its_next_tier_once_its_customer_left() {
    let mut shop = Shop::new(ARROW);
    shop.open();
    for slot in 0..3 {
        shop.give(slot, STICK, 64);
    }
    let paid = [(hotbar(0), 64), (hotbar(1), 64), (hotbar(2), 32)];
    // BDS: a click on the offer sells one at a time, the slots several.
    let bought = shop.buy(craft_auto(STICKS_FOR_EMERALD, 5), &paid, 5, hotbar(5));
    assert_eq!(bought, Status::ConsumedTooMuchFromSlot);
    let bought = shop.buy(craft(STICKS_FOR_EMERALD, 5), &paid, 5, hotbar(5));
    assert_eq!(bought, Status::Success);
    assert_eq!(shop.trades().experience, 10);
    shop.ticks(LEVEL_UP_TICKS + 5);
    assert_eq!(shop.trades().tier, 0, "its customer is still there");

    shop.close();
    shop.ticks(LEVEL_UP_TICKS + 5);
    assert_eq!(shop.trades().tier, 1);
    assert_eq!(shop.shown(ids::TRADE_TIER), 1);
    let trader = shop.trader;
    let effects = shop.h.world().get::<Effects>(trader).unwrap();
    assert!(effects.has(EffectType::REGENERATION));

    assert_eq!(shop.open().trader_tier, 1);
    shop.give(6, FLINT, 26);
    let craft = craft(FLINT_FOR_EMERALD, 1);
    let bought = shop.buy(craft, &[(hotbar(6), 26)], 1, hotbar(7));
    assert_eq!(bought, Status::Success);
}

/// A villager without a trade opens no screen.
#[test]
fn an_unskilled_villager_does_not_trade() {
    let mut shop = Shop::new(ARROW);
    let trader = shop.trader;
    shop.h.world().despawn(trader);
    shop.trader = villager(&mut shop.h, "minecraft:become_unskilled");
    shop.settle();
    let player = shop.h.player;
    shop.click(player);
    assert_eq!((shop.window(), shop.customer()), (None, None));
}

/// `behavior.trade_with_player` and `behavior.look_at_trading_player`: a
/// villager stands still for its customer and looks at it.
#[test]
fn a_trader_stands_still_and_looks_at_its_customer() {
    let mut shop = Shop::new(ARROW);
    serves_its_customer(&mut shop);
}

/// The same for the wandering trader, whose screen has its nine offers and no
/// level.
#[test]
fn a_wandering_trader_serves_its_customer() {
    let mut shop = Shop::new(ARROW);
    let villager = shop.trader;
    let world = shop.h.world();
    world.despawn(villager);
    let feet = FEET + DVec3::X * 2.0;
    let cause = SpawnCause::Spawned;
    shop.trader = spawn_mob(world, "minecraft:wandering_trader", feet, 0.0, cause).unwrap();
    // It comes alone and stays where it is.
    world
        .entity_mut(shop.trader)
        .remove::<(MobBrain, SpawnEntityConfig, SpawnEntityTimers)>();
    shop.settle();
    serves_its_customer(&mut shop);
    let trades = shop.trades();
    assert_eq!((trades.offers.len(), trades.requirements.len()), (9, 1));
    assert!(trades.offers.iter().all(|offer| offer.tier == 0));
}

fn serves_its_customer(shop: &mut Shop) {
    let (player, trader) = (shop.h.player, shop.trader);
    let world = shop.h.world();
    world.entity_mut(trader).insert(MobBrain::default());
    shop.open();
    shop.ticks(10);
    let at = |shop: &mut Shop, actor: Entity| {
        let world = shop.h.world();
        world.get::<Position>(actor).unwrap().0
    };
    let place = at(shop, trader);
    shop.ticks(80);
    let moved = at(shop, trader).distance(place);
    assert!(moved < 0.05, "it moved {moved}");
    let way = at(shop, player) - place;
    let asked = (-way.x).atan2(way.z).to_degrees() as f32;
    let head = shop.h.world().get::<Rotation>(trader).unwrap().head_yaw;
    let off = (head - asked + 540.0).rem_euclid(360.0) - 180.0;
    assert!(off.abs() < 10.0, "it looks at {head}, not at {asked}");
}

/// A cartographer sells explorer maps where the generator makes what they lead
/// to: each offer has a map of its own that stays the same over a reload. In a
/// world without structures it has other trades instead, and no map.
#[cfg(feature = "java-data")]
#[test]
fn a_cartographer_sells_maps_to_what_the_world_has() {
    const CARTOGRAPHER: &str = "minecraft:become_cartographer";
    let maps_of = |h: &mut Replay, mob: Entity| -> Vec<i64> {
        let offers = &h.world().get::<Trades>(mob).unwrap().offers;
        let maps = offers
            .iter()
            .filter(|offer| offer.gives.item_id() == "minecraft:filled_map");
        maps.map(|offer| shown(&offer.gives).expect("a map with an id").id)
            .collect()
    };
    let mut h = Replay::new();
    for _ in 0..10 {
        let mob = villager(&mut h, CARTOGRAPHER);
        assert!(stock(h.world(), mob));
        assert!(maps_of(&mut h, mob).is_empty(), "nowhere to lead to");
        let offers = &h.world().get::<Trades>(mob).unwrap().offers;
        assert!((0..5).all(|tier| offers.iter().any(|offer| offer.tier == tier)));
        h.world().despawn(mob);
    }
    crate::world::search::tests::with_java_chunks(move |chunks| {
        let mut h = Replay::new();
        h.world().insert_resource(chunks);
        let mob = villager(&mut h, CARTOGRAPHER);
        assert!(stock(h.world(), mob));
        assert_eq!(
            h.world().resource::<Maps>().count_with_promised(),
            0,
            "nobody looked yet"
        );
        make_maps(h.world(), mob);
        let sold = maps_of(&mut h, mob);
        make_maps(h.world(), mob);
        assert_eq!(maps_of(&mut h, mob), sold, "made once");
        assert!(!sold.is_empty(), "the fifth tier has the mansion's");
        // The maps are there from the next tick on, and blank until seen.
        h.world().resource_mut::<Maps>().arrive(1);
        for id in &sold {
            let map = h.world().resource::<Maps>().get(*id).expect("a map");
            assert!(map.leads_to.is_some());
        }
        let record = encode_for_tests(h.world(), mob);
        h.world().despawn(mob);
        let back = restore_mob(h.world(), &record).unwrap();
        assert_eq!(maps_of(&mut h, back), sold, "the same maps");
    });
}
