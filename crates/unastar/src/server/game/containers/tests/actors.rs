//! Minecarts and boats that carry a container: their windows, what breaks
//! out of them, and hoppers and droppers that fill and empty them.

use super::*;
use crate::entity::components::{PlayerState, Position};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::ai::wire_actor_id;
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::interaction::interact::player_interact;
use crate::entity::mob::mounts::screen::{container_slots, store};
use crate::entity::mob::{SpawnCause, spawn_mob};
use jolyne::valentine::ItemUseOnActorInventoryTransaction;
use unastar_data::actor_components::body::ActorDamageCause;

const CHEST_CART: &str = "minecraft:chest_minecart";
const HOPPER_CART: &str = "minecraft:hopper_minecart";
const CHEST_BOAT: &str = "minecraft:chest_boat";
/// Each with the container type of its summon and its slots.
const CARRIERS: [(&str, u8, usize); 3] = [
    (CHEST_CART, 10, 27),
    (HOPPER_CART, 11, 5),
    (CHEST_BOAT, 34, 27),
];
/// A place in the player's reach.
const NEAR: DVec3 = DVec3::new(2.5, 64.0, 0.5);
const STONE: &str = "minecraft:cobblestone";
const DIAMOND: &str = "minecraft:diamond";

fn carrier(h: &mut Harness, actor: &str, feet: DVec3) -> Entity {
    let world = h.world();
    let carrier = spawn_mob(world, actor, feet, 0.0, SpawnCause::Spawned).unwrap();
    apply_pending_definitions(world);
    carrier
}

fn put(h: &mut Harness, carrier: Entity, slot: usize, item: &str, count: u8) {
    let mut slots = container_slots(h.world(), carrier).unwrap();
    slots
        .set_item(slot, stack(item, count).into_slot())
        .unwrap();
    store(h.world(), carrier, None, &slots);
}

fn total<'a>(stacks: impl IntoIterator<Item = &'a ItemStack>, item: &str) -> u32 {
    stacks
        .into_iter()
        .filter(|stack| !stack.is_empty() && stack.item_id() == item)
        .map(|stack| u32::from(stack.count))
        .sum()
}

fn carried(h: &mut Harness, carrier: Entity, item: &str) -> u32 {
    total(container_slots(h.world(), carrier).unwrap().slots(), item)
}

/// How many of `item` the container block at `pos` holds.
fn stored(h: &mut Harness, pos: IVec3, item: &str) -> u32 {
    total(h.saved(pos).items.slots(), item)
}

/// How many of `item` lie on the ground.
fn dropped(h: &mut Harness, item: &str) -> u32 {
    let world = h.world();
    let mut items = world.query::<&ItemEntityStack>();
    total(items.iter(world).map(|stack| &stack.0), item)
}

/// `player` uses `target` with an empty hand; it sneaks at a boat, which it
/// would get into otherwise.
fn open_by_hand(h: &mut Harness, player: Entity, target: Entity, actor: &str) {
    let state = PlayerState {
        sneaking: actor == CHEST_BOAT,
        ..Default::default()
    };
    h.world().entity_mut(player).insert(state);
    let transaction = ItemUseOnActorInventoryTransaction::default();
    player_interact(h.world(), player, target, &transaction);
}

fn screen(h: &mut Harness, player: Entity) -> ScreenKind {
    let windows = h.world().get::<ContainerWindows>(player).unwrap();
    windows.screen()
}

#[test]
fn a_carried_container_opens_moves_items_and_closes_out_of_reach() {
    for (actor, container_type, size) in CARRIERS {
        with_world(GameMode::Survival, move |h| {
            let player = h.player;
            let carrier = carrier(h, actor, NEAR);
            put(h, carrier, 2, STONE, 5);
            let sticks = h.give(1, "minecraft:stick", 20);
            h.packets();
            open_by_hand(h, player, carrier, actor);
            let packets = h.packets();
            let opened = packets
                .iter()
                .find_map(|packet| match packet {
                    McpePacketData::ContainerOpenPacket(open) => Some(open),
                    _ => None,
                })
                .expect(actor);
            let id = wire_actor_id(h.world(), carrier);
            assert_eq!(opened.container_type, container_type, "{actor}");
            assert_eq!(opened.target_actor_id.actor_unique_id, id, "{actor}");
            let window = opened.container_id;
            let content = packets.iter().find_map(|packet| match packet {
                McpePacketData::InventoryContentPacket(content)
                    if content.container_id == u32::from(window) =>
                {
                    Some(content.slots.len())
                }
                _ => None,
            });
            assert_eq!(content, Some(size), "{actor}");

            // Any slot takes anything, and no other slot is there.
            let own = Name::LevelEntityContainer;
            let main = Name::HotbarContainer;
            assert_eq!(h.take(12, (main, 1, sticks), (own, 3, 0)), Status::Success);
            assert_eq!(carried(h, carrier, "minecraft:stick"), 12);
            let stones = container_slots(h.world(), carrier).unwrap();
            let stones = stones.item(2).unwrap().net_id;
            assert_eq!(h.take(5, (own, 2, stones), (main, 4, 0)), Status::Success);
            assert_eq!(h.main_slot(4).count, 5);
            assert_eq!(carried(h, carrier, STONE), 0);
            assert_ne!(
                h.take(1, (main, 1, sticks), (own, size as u8, 0)),
                Status::Success
            );

            h.world().get_mut::<Position>(player).unwrap().0 += DVec3::X * 12.0;
            h.packets();
            h.server.tick();
            assert_eq!(screen(h, player), ScreenKind::None, "{actor}");
            assert!(h.packets().iter().any(|packet| matches!(packet,
                McpePacketData::ContainerClosePacket(close)
                    if close.server_initiated_close
                        && (close.container_id, close.container_type)
                            == (window, container_type))));
            assert_ne!(
                h.take(1, (main, 1, sticks), (own, 3, 0)),
                Status::Success,
                "{actor}: closed"
            );
            assert_eq!(carried(h, carrier, "minecraft:stick"), 12);
        });
    }
}

/// Both ask for the only diamond in one tick; one gets it, the other is
/// shown that it is gone.
#[test]
fn two_players_cannot_both_take_an_item() {
    with_world(GameMode::Survival, |h| {
        let carrier = carrier(h, CHEST_CART, NEAR);
        put(h, carrier, 0, DIAMOND, 1);
        let (tx, mut seen) = crate::network::outbound::channel(8192);
        let other = h
            .server
            .spawn_player(crate::PlayerSpawnData {
                session_id: 8,
                display_name: "other".into(),
                xuid: None,
                uuid: Some(uuid::Uuid::from_u128(8).to_string()),
                runtime_id: 78,
                position: glam::DVec3::new(0.5, 66.62, 0.5),
                saved_data: None,
                outbound_tx: tx,
                chunk_radius: 0,
            })
            .unwrap();
        let players = [h.player, other];
        for player in players {
            open_by_hand(h, player, carrier, CHEST_CART);
            assert!(matches!(screen(h, player), ScreenKind::Mount(_)));
        }
        while seen.try_recv().is_ok() {}
        let diamond = container_slots(h.world(), carrier).unwrap();
        let diamond = diamond.item(0).unwrap().net_id;
        for player in players {
            let from = (Name::LevelEntityContainer, 0, diamond);
            let request = take_request(-1, 1, from, (Name::HotbarContainer, 0, 0));
            h.world()
                .resource_mut::<InventoryPacketQueue>()
                .0
                .push((player, InventoryAction::ItemStackRequest(request)));
        }
        let mut schedule = Schedule::default();
        schedule.add_systems(super::super::super::inventory::apply_inventory);
        schedule.run(h.world());

        let got = players.map(|player| {
            let main = h.world().get::<MainInventory>(player).unwrap();
            total(main.0.slots(), DIAMOND)
        });
        assert_eq!(got, [1, 0]);
        assert_eq!(carried(h, carrier, DIAMOND), 0);
        let told = std::iter::from_fn(|| seen.try_recv().ok()).any(|packet| {
            matches!(packet.data, McpePacketData::InventoryContentPacket(content)
                if content.slots.len() == 27)
        });
        assert!(told, "the other player sees the empty slot");
    });
}

#[test]
fn a_broken_carrier_spills_what_it_held_once() {
    for (actor, ..) in CARRIERS {
        for mode in [GameMode::Survival, GameMode::Creative] {
            with_world(mode, move |h| {
                let player = h.player;
                let carrier = carrier(h, actor, NEAR);
                put(h, carrier, 1, DIAMOND, 3);
                open_by_hand(h, player, carrier, actor);
                assert!(matches!(screen(h, player), ScreenKind::Mount(_)));
                for _ in 0..2 {
                    hurt_mob(
                        h.world(),
                        carrier,
                        Hit {
                            damage: 10.0,
                            cause: ActorDamageCause::EntityAttack,
                            attacker: Some(player),
                            by_player: true,
                            knockback_from: None,
                            knockback_power: KnockbackPower::DEFAULT,
                        },
                    );
                }
                assert!(h.world().get_entity(carrier).is_err());
                let item = match actor {
                    CHEST_BOAT => "minecraft:oak_chest_boat",
                    cart => cart,
                };
                let survival = u32::from(mode == GameMode::Survival);
                assert_eq!(dropped(h, item), survival, "{actor}, {mode:?}");
                assert_eq!(dropped(h, DIAMOND), 3, "{actor}, {mode:?}");
                h.server.tick();
                assert_eq!(screen(h, player), ScreenKind::None);
            });
        }
    }
}

/// A hopper above fills the actor and one below empties it; no item is lost
/// or doubled on the way.
#[test]
fn hoppers_fill_and_empty_carried_containers() {
    for (actor, ..) in CARRIERS {
        with_world(GameMode::Survival, move |h| {
            let (upper, lower) = (IVec3::new(8, 65, 8), IVec3::new(8, 63, 8));
            for hopper in [upper, lower] {
                h.place(
                    hopper,
                    "minecraft:hopper",
                    &[("facing_direction", StateValue::Int(0))],
                );
            }
            let carrier = carrier(h, actor, DVec3::new(8.5, 64.0, 8.5));
            assert!(command_set_container_slot(
                h.world(),
                upper,
                2,
                stack(STONE, 3).into_slot()
            ));
            let mut passed = false;
            for _ in 0..60 {
                h.tick(1);
                let on_the_way = carried(h, carrier, STONE);
                passed |= on_the_way > 0;
                let ends = stored(h, upper, STONE) + stored(h, lower, STONE);
                assert_eq!(ends + on_the_way, 3, "{actor}");
            }
            assert!(passed, "{actor}");
            assert_eq!(stored(h, lower, STONE), 3, "{actor}");
        });
    }
}

#[test]
fn a_dropper_puts_an_item_into_a_minecart() {
    with_world(GameMode::Survival, |h| {
        let at = IVec3::new(6, 64, 6);
        h.place(
            at,
            "minecraft:dropper",
            &[("facing_direction", StateValue::Int(5))],
        );
        let stones = stack(STONE, 2).into_slot();
        assert!(command_set_container_slot(h.world(), at, 0, stones));
        let cart = carrier(h, CHEST_CART, DVec3::new(7.5, 64.0, 6.5));
        triggered(h.world(), at);
        h.tick(4);
        assert_eq!((stored(h, at, STONE), carried(h, cart, STONE)), (1, 1));
        assert_eq!(dropped(h, STONE), 0);
    });
}

/// `minecraft:item_hopper`: from the container above one item each eight
/// ticks, without one whole stacks from the ground around the cart.
#[test]
fn a_hopper_minecart_takes_from_above_and_from_the_ground() {
    let feet = DVec3::new(8.5, 64.0, 8.5);
    with_world(GameMode::Survival, move |h| {
        let chest = IVec3::new(8, 65, 8);
        h.place(chest, "minecraft:chest", &[north()]);
        let stones = stack(STONE, 3).into_slot();
        assert!(command_set_container_slot(h.world(), chest, 0, stones));
        let cart = carrier(h, HOPPER_CART, feet);
        // One each second tick, as on BDS.
        for (ticks, count) in [(1, 1), (1, 1), (1, 2), (1, 2), (1, 3), (8, 3)] {
            h.tick(ticks);
            assert_eq!(carried(h, cart, STONE), count);
            assert_eq!(stored(h, chest, STONE), 3 - count);
        }
    });
    for (actor, takes) in [(HOPPER_CART, true), (CHEST_CART, false)] {
        with_world(GameMode::Survival, move |h| {
            let cart = carrier(h, actor, feet);
            for (aside, item) in [(0.7, STONE), (1.1, DIAMOND)] {
                let at = feet + DVec3::X * aside;
                let item = stack(item, 7).into_slot();
                crate::entity::item_drop::spawn_item_drop(h.world(), at, item, None).unwrap();
            }
            h.tick(1);
            let took = if takes { 7 } else { 0 };
            assert_eq!(carried(h, cart, STONE), took, "{actor}");
            assert_eq!(dropped(h, STONE), 7 - took, "{actor}");
            assert_eq!(dropped(h, DIAMOND), 7, "{actor}: out of its reach");
        });
    }
}
