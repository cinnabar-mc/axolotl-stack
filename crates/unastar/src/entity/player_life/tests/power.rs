//! Beacons and conduits, from the click and the payment to what the players
//! and monsters around them get.

use jolyne::valentine::types::{
    EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status,
    InventoryTransactionPacketTransaction, ItemUseInventoryTransaction,
    TypedClientNetIdstructItemStackRequestIdTagint32T0,
};
use jolyne::valentine::{
    FullContainerName, InventoryTransactionPacket, ItemStackRequestCerealBeaconPaymentActionData,
    ItemStackRequestCerealDestroyActionData, ItemStackRequestCerealSlotInfoData,
    ItemStackRequestCerealTakeActionData, ItemStackRequestPacket,
    ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action,
};

use super::*;
use crate::entity::components::{
    EffectType, Effects, MainInventory, PlayerUi, ScreenKind, StationKind,
};
use crate::entity::mob::state::LastHurt;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::server::game::blocks::set_block;

/// The beacon beside the player, on a pyramid let into the platform.
const BEACON: IVec3 = IVec3::new(6, 16, 4);
/// Where the payment lies; the player's hand is empty.
const PURSE: u8 = 5;
const PAYMENT: u8 = 27;

fn id(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

/// A survival player beside a beacon on `layers` full layers, with an emerald.
fn beside_a_beacon(layers: i32) -> Harness {
    let mut h = harness(Difficulty::Normal);
    for layer in 1..=layers {
        for x in -layer..=layer {
            for z in -layer..=layer {
                h.set_block(
                    BEACON + IVec3::new(x, -layer, z),
                    id("minecraft:iron_block"),
                );
            }
        }
    }
    set_block(h.world(), BEACON, id("minecraft:beacon"), false);
    let player = h.player;
    let mut main = h.world().get_mut::<MainInventory>(player).unwrap();
    let emerald = stack("minecraft:emerald", 1);
    main.0.set_item(usize::from(PURSE), emerald).unwrap();
    h.tick();
    h.drain();
    h
}

fn click(h: &mut Harness, pos: IVec3) {
    let click = ItemUseInventoryTransaction {
        position: jolyne::valentine::BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        face: 1,
        ..Default::default()
    };
    h.route(InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            click,
        )),
        ..Default::default()
    });
    h.tick();
}

fn at(container_name: Name, slot: u8, net_id_variant: i32) -> ItemStackRequestCerealSlotInfoData {
    ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: None,
        },
        slot,
        net_id_variant,
    }
}

/// The request of a client that pays the stack in the purse for the effects
/// `primary` and `secondary`, `destroys` of it. Its answer.
fn pay(h: &mut Harness, request: i32, [primary, secondary]: [i32; 2], destroys: u8) -> Status {
    let player = h.player;
    let main = &h.world().get::<MainInventory>(player).unwrap().0;
    let paid = main.item(usize::from(PURSE)).unwrap().net_id;
    let mut actions = vec![
        Action::TakeActionData(ItemStackRequestCerealTakeActionData {
            amount: 1,
            source: at(Name::Combinedhotbarandinventorycontainer, PURSE, paid),
            destination: at(Name::Beaconpaymentcontainer, PAYMENT, 0),
            ..Default::default()
        }),
        Action::BeaconPaymentActionData(ItemStackRequestCerealBeaconPaymentActionData {
            primary_effect_id: primary,
            secondary_effect_id: secondary,
            ..Default::default()
        }),
    ];
    if destroys > 0 {
        actions.push(Action::DestroyActionData(
            ItemStackRequestCerealDestroyActionData {
                amount: destroys,
                source: at(Name::Beaconpaymentcontainer, PAYMENT, request),
                ..Default::default()
            },
        ));
    }
    h.route(ItemStackRequestPacket {
        requests: vec![ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id: request },
            actions,
            ..Default::default()
        }],
    });
    h.drain();
    h.tick();
    let answers: Vec<Status> = h
        .drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::ItemStackResponsePacket(packet) => Some(packet.responses[0].result),
            _ => None,
        })
        .collect();
    assert_eq!(answers.len(), 1, "one answer");
    answers[0]
}

/// How many emeralds the player has, in its inventory and its open screen.
fn emeralds(h: &mut Harness) -> u32 {
    let player = h.player;
    let world = h.world();
    let main = &world.get::<MainInventory>(player).unwrap().0;
    let ui = &world.get::<PlayerUi>(player).unwrap().0;
    let all = main.slots().iter().chain(ui.slots());
    all.filter(|stack| stack.item_id() == "minecraft:emerald")
        .map(|stack| u32::from(stack.count))
        .sum()
}

/// The amplifier of `effect` on the player once `ticks` more have gone by
/// without it before.
fn gets(h: &mut Harness, effect: EffectType, ticks: usize) -> Option<u8> {
    let player = h.player;
    if let Some(mut effects) = h.world().get_mut::<Effects>(player) {
        effects.active.clear();
    }
    h.ticks(ticks);
    let effects = h.world().get::<Effects>(player)?;
    effects.get(effect).map(|active| {
        assert!(active.ambient, "a beacon's effect is ambient");
        active.level
    })
}

const SPEED: i32 = 1;
const STRENGTH: i32 = 5;
const REGENERATION: i32 = 10;

#[test]
fn a_paid_beacon_gives_its_power_to_who_is_near() {
    let mut h = beside_a_beacon(1);
    click(&mut h, BEACON);
    let player = h.player;
    let windows = h
        .world()
        .get::<crate::entity::components::ContainerWindows>(player)
        .unwrap();
    assert!(
        matches!(windows.screen(), ScreenKind::Station(screen) if screen.kind == StationKind::Beacon)
    );
    assert_eq!(gets(&mut h, EffectType::SPEED, 100), None, "nobody paid");

    assert_eq!(pay(&mut h, -1, [SPEED, 0], 1), Status::Success);
    assert_eq!(emeralds(&mut h), 0);
    assert_eq!(gets(&mut h, EffectType::SPEED, 81), Some(0));

    // One layer reaches 20 blocks.
    h.put(DVec3::new(26.9, GROUND, 4.5));
    assert_eq!(gets(&mut h, EffectType::SPEED, 81), Some(0));
    h.put(DVec3::new(27.1, GROUND, 4.5));
    assert_eq!(gets(&mut h, EffectType::SPEED, 81), None);
}

/// Requests for powers the pyramid does not give, or without the payment,
/// change nothing.
#[test]
fn a_beacon_gives_nothing_that_is_not_its_own_or_not_paid() {
    let mut h = beside_a_beacon(1);
    click(&mut h, BEACON);
    for (request, powers, destroys, status) in [
        (-1, [STRENGTH, 0], 1, Status::Primaryeffectunavailable),
        (
            -3,
            [SPEED, REGENERATION],
            1,
            Status::Secondaryeffectunavailable,
        ),
        (-5, [0, 0], 1, Status::Unknownprimaryeffect),
        (-7, [i32::MIN, 0], 1, Status::Unknownprimaryeffect),
        (-9, [SPEED, 0], 0, Status::Expecteditemslotnotfullyconsumed),
        (-11, [SPEED, 0], 2, Status::Consumedtoomuchfromslot),
    ] {
        assert_eq!(pay(&mut h, request, powers, destroys), status, "{powers:?}");
        assert_eq!(emeralds(&mut h), 1);
    }
    assert_eq!(gets(&mut h, EffectType::SPEED, 100), None);
    // Without its layer there is nothing to choose from.
    h.set_block(BEACON - IVec3::Y, id("minecraft:stone"));
    let status = pay(&mut h, -13, [SPEED, 0], 1);
    assert_eq!(status, Status::Primaryeffectunavailable);
    assert_eq!(emeralds(&mut h), 1);
}

#[test]
fn a_whole_pyramid_gives_a_power_twice_until_it_loses_a_layer() {
    let mut h = beside_a_beacon(4);
    click(&mut h, BEACON);
    assert_eq!(pay(&mut h, -1, [STRENGTH, STRENGTH], 1), Status::Success);
    assert_eq!(gets(&mut h, EffectType::STRENGTH, 81), Some(1));
    h.set_block(BEACON + IVec3::new(4, -4, 4), id("minecraft:stone"));
    assert_eq!(gets(&mut h, EffectType::STRENGTH, 81), Some(0));
    h.set_block(BEACON + IVec3::new(3, -3, 3), id("minecraft:stone"));
    assert_eq!(gets(&mut h, EffectType::STRENGTH, 81), None);
}

#[test]
fn only_what_lets_no_light_through_blocks_the_beam() {
    let mut h = beside_a_beacon(1);
    click(&mut h, BEACON);
    assert_eq!(pay(&mut h, -1, [SPEED, 0], 1), Status::Success);
    for (cover, shines) in [
        ("minecraft:glass", true),
        ("minecraft:stone", false),
        ("minecraft:bedrock", true),
        ("minecraft:air", true),
    ] {
        h.set_block(BEACON + IVec3::Y * 6, id(cover));
        let power = gets(&mut h, EffectType::SPEED, 81);
        assert_eq!(power.is_some(), shines, "{cover}");
    }
}

/// The middle of the pool a conduit stands in, above the platform.
const CONDUIT: IVec3 = IVec3::new(4, 24, 4);

/// A conduit in a pool of 27 cells with `frame` blocks of prismarine around it.
fn beside_a_conduit(frame: usize) -> Harness {
    let mut h = harness(Difficulty::Normal);
    set_block(h.world(), CONDUIT, id("minecraft:conduit"), false);
    let mut left = frame;
    for x in -2i32..=2 {
        for y in -2i32..=2 {
            for z in -2i32..=2 {
                let cell = IVec3::new(x, y, z);
                let far = cell.abs();
                if far.max_element() < 2 && cell != IVec3::ZERO {
                    h.set_block(CONDUIT + cell, id("minecraft:water"));
                } else if far.max_element() == 2 && far.min_element() == 0 && left > 0 {
                    left -= 1;
                    h.set_block(CONDUIT + cell, id("minecraft:prismarine"));
                }
            }
        }
    }
    assert_eq!(left, 0);
    let world = h.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(CONDUIT.x >> 4, CONDUIT.z >> 4)
        .unwrap();
    let mut chunk = world.get_mut::<ChunkData>(chunk).unwrap();
    let (x, y, z) = (CONDUIT.x as u8, CONDUIT.y as i16, CONDUIT.z as u8);
    let water = Some(id("minecraft:water"));
    chunk
        .inner
        .set_block_layers(x, y, z, id("minecraft:conduit"), water)
        .unwrap();
    // In the pool, beside the conduit.
    h.put(CONDUIT.as_dvec3() + DVec3::new(1.5, -1.0, 0.5));
    h
}

#[test]
fn a_framed_conduit_gives_its_power_to_who_is_wet() {
    let mut h = beside_a_conduit(16);
    assert_eq!(gets(&mut h, EffectType::CONDUIT_POWER, 41), Some(0));
    h.put(CONDUIT.as_dvec3() + DVec3::new(5.5, 0.0, 0.5));
    assert_eq!(gets(&mut h, EffectType::CONDUIT_POWER, 41), None, "dry");

    let mut h = beside_a_conduit(15);
    assert_eq!(gets(&mut h, EffectType::CONDUIT_POWER, 41), None);

    let mut h = beside_a_conduit(16);
    h.set_block(CONDUIT + IVec3::ONE, id("minecraft:stone"));
    assert_eq!(gets(&mut h, EffectType::CONDUIT_POWER, 41), None, "no pool");
}

#[test]
fn a_whole_conduit_hurts_monsters_in_water_only() {
    for (frame, identifier, hurt) in [
        (42, "minecraft:zombie", true),
        (42, "minecraft:cow", false),
        (41, "minecraft:zombie", false),
    ] {
        let mut h = beside_a_conduit(frame);
        let feet = CONDUIT.as_dvec3() + DVec3::new(-0.5, -1.0, 0.5);
        let mob = spawn_mob(h.world(), identifier, feet, 0.0, SpawnCause::Spawned)
            .expect("the vanilla mob spawns");
        h.ticks(45);
        let cause = h.world().get::<LastHurt>(mob).map(|hurt| hurt.cause);
        let magic = cause == Some(ActorDamageCause::Magic);
        assert_eq!(magic, hurt, "{identifier} at {frame}: {cause:?}");
    }
}
