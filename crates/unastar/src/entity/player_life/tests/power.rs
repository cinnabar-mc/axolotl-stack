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
use crate::entity::mob::ai::MobBrain;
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

/// What a beacon's power depends on, for a failure's message.
fn around_the_beacon(h: &mut Harness) -> String {
    use crate::entity::mob::MobKind;
    use crate::server::game::power::beacon;
    let player = h.player;
    let world = h.world();
    let mobs: Vec<String> = world
        .query::<(&MobKind, &Position)>()
        .iter(world)
        .map(|(kind, at)| format!("{} at {}", kind.0.identifier, at.0))
        .collect();
    let loaded: Vec<(i32, i32)> = (-4..=4)
        .flat_map(|x| (-4..=4).map(move |z| (x, z)))
        .filter(|&(x, z)| world.block_at(IVec3::new(x * 16, 15, z * 16)).is_some())
        .collect();
    format!(
        "tick {}, time {:?}, player at {:?}, health {:?}, dead {}, mode {:?}, last hurt {:?}, \
         effects {:?}; beacon {:?}, level {}; mobs {mobs:?}; loaded {loaded:?}",
        world
            .resource::<crate::ecs::resources::TickCounter>()
            .current,
        world.resource::<crate::world::rules::WorldTime>().ticks,
        world.get::<Position>(player).map(|at| at.0),
        world.get::<Health>(player).map(|health| health.current),
        world
            .get::<crate::entity::player_life::Dead>(player)
            .is_some(),
        world.get::<GameMode>(player),
        world.get::<LastHurt>(player),
        world.get::<Effects>(player),
        world
            .block_at(BEACON)
            .and_then(|state| world.registry().block_id(state)),
        beacon::level(world, BEACON),
    )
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

    // One layer reaches 21 blocks from its corner to all four sides.
    let corner = BEACON.as_dvec3();
    for side in [DVec3::X, DVec3::NEG_X, DVec3::Z, DVec3::NEG_Z] {
        for (distance, reaches) in [(20.9, true), (21.1, false)] {
            h.put(corner + side * distance);
            let power = gets(&mut h, EffectType::SPEED, 81);
            let state = around_the_beacon(&mut h);
            assert_eq!(power.is_some(), reaches, "{distance} along {side}: {state}");
        }
    }
}

/// The powers `name` of the session names, as effect ids.
fn powers(name: &str) -> [i32; 2] {
    let id = |power: &str| match power {
        "no power" => 0,
        other => {
            let effect = EffectType::from_name(&other.replace(' ', "_")).unwrap();
            i32::from(effect.0)
        }
    };
    let (first, second) = name.split_once(" and ").unwrap_or((name, "no power"));
    [id(first), id(second)]
}

/// Every payment at a beacon of 1 to 4 layers in `measured/technical/beacons.json`:
/// what the player has at the next beat, and for how long.
#[test]
fn a_beacon_gives_what_bds_gives_for_each_payment() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/beacons.json"
    ))
    .unwrap();
    let mut compared = 0;
    for layers in 1..=4 {
        let case = &fixture["cases"][&format!("{layers} layers, each power")];
        let mut payments: Vec<(&str, Vec<String>)> = Vec::new();
        let mut lasts = 0;
        for row in case["rows"].as_array().unwrap() {
            match row[1].as_str().unwrap() {
                "pays for" => payments.push((row[2].as_str().unwrap(), Vec::new())),
                "BDSSweep given" => lasts = row[2].as_u64().unwrap() as u32,
                "BDSSweep has" => {
                    let has = row[2].as_array().unwrap().iter();
                    let has = has
                        .map(|power| power.as_str().unwrap().to_owned())
                        .collect();
                    if let Some(payment) = payments.last_mut() {
                        payment.1 = has;
                    }
                }
                _ => {}
            }
        }
        let mut h = beside_a_beacon(layers);
        click(&mut h, BEACON);
        let player = h.player;
        for (request, (name, bds)) in (0..).zip(payments) {
            let emerald = stack("minecraft:emerald", 1);
            let mut main = h.world().get_mut::<MainInventory>(player).unwrap();
            main.0.set_item(usize::from(PURSE), emerald).unwrap();
            pay(&mut h, -1 - 2 * request, powers(name), 1);
            // The beat of the powers before fell into this payment, or it was
            // not the same in both sessions.
            let asked = name.split(" and ").count();
            if bds.is_empty() || bds.len() > asked || name == "speed and haste" {
                continue;
            }
            h.world().get_mut::<Effects>(player).unwrap().active.clear();
            h.ticks(81);
            let effects = h.world().get::<Effects>(player).unwrap();
            let mut ours = Vec::new();
            for power in [
                "haste",
                "jump_boost",
                "regeneration",
                "resistance",
                "speed",
                "strength",
            ] {
                if let Some(active) = effects.get(EffectType::from_name(power).unwrap()) {
                    ours.push(format!("{power} {}", active.level));
                }
            }
            assert_eq!(ours, bds, "{layers} layers, {name}");
            compared += 1;
        }
        assert_eq!(lasts, 180 + 40 * layers as u32);
    }
    assert!(compared > 35, "{compared}");
}

/// On four layers any second power is taken as paid, and only regeneration and
/// the first one again are given; regeneration is a first power, too.
#[test]
fn a_whole_pyramid_takes_more_powers_than_it_gives() {
    for (powers, speed, regeneration) in [
        ([SPEED, REGENERATION], Some(0), Some(0)),
        ([SPEED, STRENGTH], Some(0), None),
        ([REGENERATION, 0], None, Some(0)),
    ] {
        let mut h = beside_a_beacon(4);
        click(&mut h, BEACON);
        assert_eq!(pay(&mut h, -1, powers, 1), Status::Success, "{powers:?}");
        assert_eq!(emeralds(&mut h), 0);
        assert_eq!(gets(&mut h, EffectType::SPEED, 81), speed, "{powers:?}");
        let healed = gets(&mut h, EffectType::REGENERATION, 81);
        assert_eq!(healed, regeneration, "{powers:?}");
        assert_eq!(gets(&mut h, EffectType::STRENGTH, 81), None, "{powers:?}");
    }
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
        h.world().entity_mut(mob).remove::<MobBrain>();
        // It chooses at one look and strikes at the next.
        h.ticks(85);
        let cause = h.world().get::<LastHurt>(mob).map(|hurt| hurt.cause);
        let magic = cause == Some(ActorDamageCause::Magic);
        assert_eq!(magic, hurt, "{identifier} at {frame}: {cause:?}");
    }
}

/// It keeps to one monster until that is dead, and strikes the next 80 ticks
/// after its last blow (`measured/technical/conduits.json`).
#[test]
fn a_conduit_kills_one_monster_after_the_other() {
    let mut h = beside_a_conduit(42);
    let feet = CONDUIT.as_dvec3() + DVec3::new(-0.5, -1.0, 0.5);
    let mobs = [DVec3::ZERO, DVec3::X * 0.4].map(|aside| {
        let name = "minecraft:zombie";
        let mob = spawn_mob(h.world(), name, feet + aside, 0.0, SpawnCause::Spawned).unwrap();
        h.world().get_mut::<Health>(mob).unwrap().current = 7.0;
        h.world().entity_mut(mob).remove::<MobBrain>();
        mob
    });
    let mut blows = Vec::new();
    let mut last = [7.0; 2];
    for tick in 0..400 {
        h.tick();
        for (index, mob) in mobs.into_iter().enumerate() {
            let left = h.world().get::<Health>(mob).map_or(0.0, |it| it.current);
            if left < last[index] {
                blows.push((tick, index));
            }
            last[index] = left;
        }
    }
    let [(a, first), (b, same), (c, second), (d, again)] = blows[..] else {
        panic!("two blows each: {blows:?}");
    };
    assert!(first == same && second == again && first != second);
    assert_eq!([b - a, c - b, d - c], [40, 80, 40]);
}

/// Put `actor` in the place of the beacon's.
fn put_actor(h: &mut Harness, actor: crate::world::block_entity::BlockEntity) {
    let world = h.world();
    let chunk = crate::server::game::block_actors::chunk_entity(world, BEACON).unwrap();
    let mut chunk = world.get_mut::<ChunkData>(chunk).unwrap();
    assert!(chunk.inner.set_block_entity(actor));
}

/// The powers somebody paid for are in the chunk's saved actors, and a server
/// that loads the chunk gives them without another payment.
#[test]
fn a_beacons_powers_outlast_a_save_and_a_load() {
    use crate::server::game::power::PowerBlocks;
    use crate::world::block_entity::BlockEntity;
    let mut h = beside_a_beacon(4);
    click(&mut h, BEACON);
    assert_eq!(pay(&mut h, -1, [SPEED, REGENERATION], 1), Status::Success);
    let world = h.world();
    let chunk = crate::server::game::block_actors::chunk_entity(world, BEACON).unwrap();
    let mut away = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    let live = away.inner.block_entities().to_vec();
    let mut saved = Vec::new();
    for actor in &live {
        actor.write_disk_nbt(&mut saved).unwrap();
    }
    let mut read = saved.as_slice();
    let mut beacons = 0;
    while !read.is_empty() {
        let actor = BlockEntity::read_disk_nbt(&mut read).unwrap();
        beacons += usize::from(actor.position() == BEACON.to_array());
        assert!(away.inner.set_block_entity(actor));
    }
    assert_eq!(beacons, 1);
    // Nothing is left of the running server's knowledge.
    world.insert_resource(PowerBlocks::default());
    world.entity_mut(chunk).insert(away);
    assert_eq!(gets(&mut h, EffectType::SPEED, 81), Some(0));
    assert_eq!(gets(&mut h, EffectType::REGENERATION, 81), Some(0));
}

/// A beacon's actor as a Bedrock world holds it on disk, byte by byte: its
/// powers count, and numbers that are no beacon's power give nothing. (The
/// layout is the public one; no capture of ours has a beacon.)
#[test]
fn a_beacon_of_a_bedrock_world_gives_its_powers() {
    fn record(primary: i32, secondary: i32) -> Vec<u8> {
        let mut out = vec![10, 0, 0];
        let mut tag = |kind: u8, name: &str, value: &[u8]| {
            out.push(kind);
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(value);
        };
        tag(8, "id", &[&6u16.to_le_bytes()[..], b"Beacon"].concat());
        tag(1, "isMovable", &[1]);
        tag(3, "primary", &primary.to_le_bytes());
        tag(3, "secondary", &secondary.to_le_bytes());
        for (name, at) in ["x", "y", "z"].into_iter().zip(BEACON.to_array()) {
            tag(3, name, &at.to_le_bytes());
        }
        out.push(0);
        out
    }
    for (primary, secondary, speed, regeneration) in [
        (SPEED, REGENERATION, Some(0), Some(0)),
        (SPEED, SPEED, Some(1), None),
        (SPEED, 0, Some(0), None),
        (0, 0, None, None),
        (REGENERATION, SPEED, None, Some(0)),
        (i32::MAX, -1, None, None),
    ] {
        let mut h = beside_a_beacon(4);
        let bytes = record(primary, secondary);
        let mut read = bytes.as_slice();
        let actor = crate::world::block_entity::BlockEntity::read_disk_nbt(&mut read).unwrap();
        put_actor(&mut h, actor);
        let case = format!("{primary} and {secondary}");
        assert_eq!(gets(&mut h, EffectType::SPEED, 81), speed, "{case}");
        assert_eq!(
            gets(&mut h, EffectType::REGENERATION, 81),
            regeneration,
            "{case}"
        );
    }
}
