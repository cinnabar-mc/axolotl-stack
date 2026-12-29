//! Players on horses, from the client's packets: driving and jumping by the
//! keys at the mount's own speed, the mount's screen and its item requests,
//! and the correction of a client that predicts its mount.

use jolyne::valentine::types::{ActorUniqueId, EnumsRewindType, PlayerInputTick};
use jolyne::valentine::{
    ContainerClosePacket, EnumsContainerEnumName as Container, EnumsItemStackNetResult as Status,
    FullContainerName, ItemStackRequestCerealSlotInfoData, ItemStackRequestCerealTakeActionData,
    ItemStackRequestPacket, ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action,
    TypedClientNetIdstructItemStackRequestIdTagint32T0,
};

use super::*;
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::derive_entity;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::mounts::{stats, storage};

const SADDLE: &str = "minecraft:saddle";
const SKELETON_HORSE: &str = "minecraft:skeleton_horse";
/// The speed of the test's mounts, and the blocks a tick their full jump
/// leaves the ground with.
const SPEED: f32 = 0.3;
const JUMP: f32 = 1.0;
/// Steady pace on normal ground: the push 0.3 over the friction loss 1 - 0.546.
const PACE: f64 = 0.3 / (1.0 - 0.546);

/// Room to ride: 47 blocks around the player.
pub(super) fn field() -> Harness {
    harness_sized(Difficulty::Peaceful, 3, 3)
}

/// A tame adult `identifier` without a saddle at `feet`.
fn mount_at(h: &mut Harness, identifier: &str, feet: DVec3) -> Entity {
    let event = if identifier == SKELETON_HORSE {
        "minecraft:spring_trap"
    } else {
        "minecraft:spawn_tame_adult"
    };
    let reference = format!("{identifier}<{event}>").parse().unwrap();
    let world = h.world();
    let mount = spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned).unwrap();
    let mut entity = world.entity_mut(mount);
    // It stays where it is unless it is driven.
    entity.remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    entity.insert(MovementConfig { value: SPEED });
    stats::set_jump_strength(&mut entity, JUMP);
    derive_entity(world, mount);
    h.ticks(2);
    h.drain();
    mount
}

fn saddled_horse(h: &mut Harness, feet: DVec3) -> Entity {
    let horse = mount_at(h, "minecraft:horse", feet);
    saddle(h, horse);
    horse
}

pub(super) fn saddle(h: &mut Harness, mount: Entity) {
    let world = h.world();
    let saddle = world_stack(world, SADDLE, 1).unwrap();
    assert!(storage::equip(world, mount, 0, saddle));
    h.ticks(2);
    h.drain();
}

fn shows(h: &mut Harness, mob: Entity, flag: u32) -> bool {
    let flags = h.world().get::<ActorFlags>(mob).unwrap();
    flags.get(flag).unwrap()
}

/// One input with the key vector `(left, ahead)`, looking to +z.
pub(super) fn keys((left, ahead): (f32, f32), flags: &[Flag]) -> PlayerAuthInputPacket {
    PlayerAuthInputPacket {
        move_vector: Vec2 { x: left, y: ahead },
        ..input(HOME, 0.0, flags)
    }
}

/// Send `packet` and tick; how far `mount` moved.
fn drive(h: &mut Harness, mount: Entity, packet: PlayerAuthInputPacket) -> DVec3 {
    let before = feet_of(h, mount);
    h.route(packet);
    h.tick();
    feet_of(h, mount) - before
}

// ----- driving -----

#[test]
fn a_horse_goes_at_its_own_speed_whatever_the_client_sends() {
    let mut h = field();
    let horse = saddled_horse(&mut h, PIG);
    mounted(&mut h, horse);
    let mut moved = DVec3::ZERO;
    for _ in 0..30 {
        moved = drive(&mut h, horse, keys((0.0, 1.0), &[]));
    }
    assert!((moved.z - PACE).abs() < 1e-3, "{moved}");
    assert!(moved.x.abs() < 1e-3 && moved.y.abs() < 1e-6, "{moved}");

    // Keys of any length, five inputs a tick, a position far ahead, sprinting
    // and flying: no faster and no higher.
    for _ in 0..20 {
        let at = feet_of(&mut h, horse) + DVec3::new(40.0, 30.0, 40.0);
        let lies = [
            Flag::StartFlying,
            Flag::StartSprinting,
            Flag::StartGliding,
            Flag::IsInClientPredictedVehicle,
        ];
        let lie = PlayerAuthInputPacket {
            move_vector: Vec2 { x: 1e30, y: 1e30 },
            ..input(at, 0.0, &lies)
        };
        for _ in 0..4 {
            h.route(lie.clone());
        }
        let moved = drive(&mut h, horse, lie);
        assert!(moved.with_y(0.0).length() <= PACE + 1e-6, "{moved}");
        assert!(moved.y.abs() < 1e-6, "{moved}");
    }
}

#[test]
fn a_horse_is_slower_sideways_and_backwards() {
    let mut h = field();
    let horse = saddled_horse(&mut h, PIG);
    mounted(&mut h, horse);
    for (vector, expected) in [
        ((1.0, 0.0), DVec3::X * (0.5 * PACE)),
        ((0.0, -1.0), DVec3::NEG_Z * (0.25 * PACE)),
    ] {
        let mut moved = DVec3::ZERO;
        for _ in 0..30 {
            moved = drive(&mut h, horse, keys(vector, &[]));
        }
        assert!(moved.distance(expected) < 1e-3, "{vector:?}: {moved}");
    }
}

/// The horse of a driver whose client falls silent soon stands still
/// (`measured::a_silent_drivers_mount_waits_for_it` has the rest).
#[test]
fn a_silent_drivers_horse_stops() {
    let mut h = field();
    let horse = saddled_horse(&mut h, PIG);
    mounted(&mut h, horse);
    for _ in 0..10 {
        drive(&mut h, horse, keys((0.0, 1.0), &[]));
    }
    let mut moved = Vec::new();
    for _ in 0..45 {
        let before = feet_of(&mut h, horse);
        h.tick();
        moved.push((feet_of(&mut h, horse) - before).z);
    }
    assert!(moved[2] > 0.9 * PACE, "{moved:?}");
    assert_eq!(moved[4], 0.0, "{moved:?}");
    assert!(moved[44].abs() < 1e-3, "{moved:?}");
}

/// `input_ground_controlled` comes and goes with the saddle.
#[test]
fn only_a_saddled_horse_heeds_the_keys() {
    let mut h = field();
    let horse = mount_at(&mut h, "minecraft:horse", PIG);
    mounted(&mut h, horse);
    for with_saddle in [false, true, false] {
        if with_saddle {
            saddle(&mut h, horse);
        } else if storage::take_out(h.world(), horse, 0).is_some() {
            // Out of what speed it had.
            h.ticks(30);
        }
        assert_eq!(
            shows(&mut h, horse, actor_flags::WASD_CONTROLLED),
            with_saddle
        );
        let mut moved = DVec3::ZERO;
        for _ in 0..10 {
            moved = drive(&mut h, horse, keys((0.0, 1.0), &[]));
        }
        assert_eq!(moved.length() > 0.5, with_saddle, "{moved}");
    }
}

#[test]
fn a_driven_horse_steps_up_one_block_and_not_two() {
    let mut h = field();
    let horse = saddled_horse(&mut h, PIG);
    mounted(&mut h, horse);
    let wall = PIG.floor().as_ivec3() + IVec3::Z * 4;
    for x in -2..=2 {
        for z in 0..10 {
            h.set_block(wall + IVec3::new(x, 0, z), *blocks::STONE);
        }
        for y in 1..=2 {
            h.set_block(wall + IVec3::new(x, y, 6), *blocks::STONE);
        }
    }
    for _ in 0..60 {
        drive(&mut h, horse, keys((0.0, 1.0), &[]));
    }
    let feet = feet_of(&mut h, horse);
    assert!((feet.y - (GROUND + 1.0)).abs() < 1e-6, "{feet}");
    let far = f64::from(wall.z + 6);
    assert!((far - 1.5..far).contains(&feet.z), "{feet}");
}

// ----- jumping -----

/// Hold the jump key for `ticks`, let go, and wait for the landing. With
/// `mash`, press and let go again all the way. How high the horse got.
fn jump(h: &mut Harness, horse: Entity, ticks: usize, mash: bool) -> f64 {
    let pressed = [Flag::JumpDown, Flag::Jumping];
    for _ in 0..ticks {
        drive(h, horse, keys((0.0, 0.0), &pressed));
        assert!(
            (feet_of(h, horse).y - GROUND).abs() < 1e-6,
            "still charging"
        );
    }
    let mut top = 0.0f64;
    for tick in 0..80 {
        let flags: &[Flag] = if mash && tick % 2 == 1 && tick < 30 {
            &pressed
        } else {
            &[]
        };
        drive(h, horse, keys((0.0, 0.0), flags));
        top = top.max(feet_of(h, horse).y - GROUND);
        if tick == 1 {
            assert!(shows(h, horse, actor_flags::STANDING), "it rears");
        }
    }
    assert!((feet_of(h, horse).y - GROUND).abs() < 1e-6, "back down");
    // What the fall took.
    let world = h.world();
    let mut health = world.get_mut::<Health>(horse).unwrap();
    health.current = health.max;
    let player = h.player;
    h.world().get_mut::<Health>(player).unwrap().current = 20.0;
    top
}

/// `can_power_jump`, `horse.jump_strength`: the longer the key was held the
/// higher, up to the strength's own height (5.9 blocks for 1.0); held too long
/// it gives less again. What is pressed in the air changes nothing.
#[test]
fn a_horse_jumps_as_high_as_the_key_was_held() {
    let mut h = field();
    let horse = saddled_horse(&mut h, PIG);
    mounted(&mut h, horse);
    let tap = jump(&mut h, horse, 1, false);
    let half = jump(&mut h, horse, 5, false);
    let full = jump(&mut h, horse, 12, false);
    assert!((1.0..2.0).contains(&tap), "{tap}");
    assert!(tap < half && half < full, "{tap} {half} {full}");
    assert!((5.5..6.1).contains(&full), "{full}");
    let late = jump(&mut h, horse, 60, false);
    assert!(half < late && late < full, "{late}");
    assert!((jump(&mut h, horse, 12, true) - full).abs() < 1e-6);
}

/// `rideable`, `behavior.player_ride_tamed`: the whole family is driven and
/// jumps, the skeleton horse without a saddle.
#[test]
fn every_kind_of_horse_is_driven_and_jumps() {
    let mut h = field();
    for identifier in [
        "minecraft:donkey",
        "minecraft:mule",
        "minecraft:zombie_horse",
        SKELETON_HORSE,
    ] {
        h.put(HOME);
        let mount = mount_at(&mut h, identifier, PIG);
        if identifier != SKELETON_HORSE {
            saddle(&mut h, mount);
        }
        mounted(&mut h, mount);
        let mut moved = DVec3::ZERO;
        for _ in 0..20 {
            moved = drive(&mut h, mount, keys((0.0, 1.0), &[]));
        }
        assert!((moved.z - PACE).abs() < 1e-3, "{identifier}: {moved}");
        let top = jump(&mut h, mount, 12, false);
        assert!((5.5..6.1).contains(&top), "{identifier}: {top}");
        h.world().despawn(mount);
        h.tick();
    }
}

// ----- the screen -----

/// The mount screen `packets` open: its window and the items in it.
fn opened(packets: &[McpePacketData], mount: i64) -> Option<(u8, Vec<i16>)> {
    let block_window = packets
        .iter()
        .any(|packet| matches!(packet, McpePacketData::ContainerOpenPacket(_)));
    assert!(!block_window, "UpdateEquip alone opens it");
    let window = packets.iter().find_map(|packet| match packet {
        McpePacketData::UpdateEquipPacket(equip) => {
            assert_eq!((equip.type_, equip.size), (12, 0));
            assert_eq!(equip.entity_unique_id.actor_unique_id, mount);
            Some(equip.container_id)
        }
        _ => None,
    })?;
    Some((window, content(packets, window)?))
}

/// The last content `packets` give `window`.
fn content(packets: &[McpePacketData], window: u8) -> Option<Vec<i16>> {
    packets.iter().rev().find_map(|packet| match packet {
        McpePacketData::InventoryContentPacket(content)
            if content.container_id == u32::from(window) =>
        {
            Some(content.slots.iter().map(|slot| slot.id).collect())
        }
        _ => None,
    })
}

/// A container, a slot of it and the stack id it holds (0 for none).
type Place = (Container, u8, i32);

const EQUIPMENT: Container = Container::HorseEquipContainer;
const CHEST: Container = Container::LevelEntityContainer;
const HOTBAR: Container = Container::HotbarContainer;

fn take_request(count: u8, from: Place, to: Place) -> ItemStackRequestPacket {
    let slot = |(container_name, slot, net_id_variant): Place| ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: None,
        },
        slot,
        net_id_variant,
    };
    ItemStackRequestPacket {
        requests: vec![ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id: -1 },
            actions: vec![Action::TakeActionData(
                ItemStackRequestCerealTakeActionData {
                    amount: count,
                    source: slot(from),
                    destination: slot(to),
                    ..Default::default()
                },
            )],
            ..Default::default()
        }],
    }
}

fn answers(packets: &[McpePacketData]) -> Vec<Status> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ItemStackResponsePacket(answer) => Some(&answer.responses),
            _ => None,
        })
        .flatten()
        .map(|answer| answer.result)
        .collect()
}

/// The player moves `count` items; what the server answers.
fn take(h: &mut Harness, count: u8, from: Place, to: Place) -> Status {
    h.drain();
    h.route(take_request(count, from, to));
    h.tick();
    let answers = answers(&h.drain());
    assert_eq!(answers.len(), 1);
    answers[0]
}

/// Put `count` of `item` into the player's hotbar slot; its stack id.
fn give(h: &mut Harness, slot: usize, item: &str, count: u8) -> i32 {
    let stack = world_stack(h.world(), item, count).unwrap().into_slot();
    let net_id = stack.net_id;
    let player = h.player;
    let mut inventory = h.world().get_mut::<MainInventory>(player).unwrap();
    inventory.0.set_item(slot, stack).unwrap();
    net_id
}

/// Name, count and stack id of the player's hotbar slot.
fn in_hotbar(h: &mut Harness, slot: usize) -> (String, u8, i32) {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    let stack = inventory.0.item(slot).unwrap();
    (stack.item_id().to_owned(), stack.count, stack.net_id)
}

/// Count and stack id of what the mount carries in `slot`.
fn carried(h: &mut Harness, mount: Entity, slot: usize) -> (u8, i32) {
    let inventory = h.world().get::<MobInventory>(mount).unwrap();
    let stack = &inventory.slots()[slot];
    (stack.count, stack.net_id)
}

/// Every saddle there is: carried by players and mounts, and on the ground.
fn saddles(h: &mut Harness) -> usize {
    let world = h.world();
    let held = world
        .query::<&MainInventory>()
        .iter(world)
        .flat_map(|main| main.0.slots())
        .filter(|stack| stack.item_id() == SADDLE)
        .count();
    let worn = world
        .query::<&MobInventory>()
        .iter(world)
        .flat_map(|inventory| inventory.items())
        .filter(|stack| stack.item_id() == SADDLE)
        .count();
    let dropped = world
        .query::<&ItemEntityStack>()
        .iter(world)
        .filter(|stack| stack.0.item_id() == SADDLE)
        .count();
    held + worn + dropped
}

/// The player of `session` starts or stops sneaking at `at`.
fn sneak(h: &mut Harness, session: u64, at: DVec3, start: bool) {
    let flags: &[Flag] = if start {
        &[Flag::StartSneaking, Flag::Sneaking]
    } else {
        &[Flag::StopSneaking]
    };
    h.route_as(session, input(at, 0.0, flags));
    h.tick();
}

#[test]
fn a_rider_takes_the_saddle_off_and_puts_it_on_in_the_mounts_screen() {
    let mut h = harness(Difficulty::Peaceful);
    let horse = saddled_horse(&mut h, PIG);
    let horse_id = id(&mut h, horse);
    mounted(&mut h, horse);
    h.drain();
    interact(&mut h, Interact::OpenInventory, 0);
    h.tick();
    let (window, items) = opened(&h.drain(), horse_id).expect("the screen opens");
    assert_eq!(items.len(), 2);
    assert!(items[0] != 0 && items[1] == 0, "{items:?}");
    assert!(shows(&mut h, horse, actor_flags::WASD_CONTROLLED));

    let (_, net_id) = carried(&mut h, horse, 0);
    let taken = take(&mut h, 1, (EQUIPMENT, 0, net_id), (HOTBAR, 3, 0));
    assert_eq!(taken, Status::Success);
    h.ticks(2);
    let (item, count, net_id) = in_hotbar(&mut h, 3);
    assert_eq!((item.as_str(), count), (SADDLE, 1));
    assert_eq!(carried(&mut h, horse, 0).0, 0);
    assert!(!shows(&mut h, horse, actor_flags::SADDLED));
    assert!(!shows(&mut h, horse, actor_flags::WASD_CONTROLLED));

    // A saddle is no armour, dirt neither, and there is no third slot.
    let dirt = give(&mut h, 4, "minecraft:dirt", 5);
    for (from, slot) in [
        ((HOTBAR, 3, net_id), 1),
        ((HOTBAR, 4, dirt), 0),
        ((HOTBAR, 4, dirt), 1),
        ((HOTBAR, 4, dirt), 2),
        ((HOTBAR, 4, dirt), 200),
    ] {
        let refused = take(&mut h, 1, from, (EQUIPMENT, slot, 0));
        assert_eq!(refused, Status::CannotPlaceItem, "slot {slot}");
    }
    assert_eq!(in_hotbar(&mut h, 4).1, 5);

    let put = take(&mut h, 1, (HOTBAR, 3, net_id), (EQUIPMENT, 0, 0));
    assert_eq!(put, Status::Success);
    h.ticks(2);
    assert!(shows(&mut h, horse, actor_flags::SADDLED));
    assert!(shows(&mut h, horse, actor_flags::WASD_CONTROLLED));
    assert_eq!(saddles(&mut h), 1);

    h.drain();
    h.route(ContainerClosePacket {
        container_id: window,
        ..Default::default()
    });
    h.tick();
    let closed = h.drain().into_iter().find_map(|packet| match packet {
        McpePacketData::ContainerClosePacket(close) => Some(close),
        _ => None,
    });
    // BDS names no container type (-9) in its answer.
    let answer = ContainerClosePacket {
        container_id: window,
        container_type: 247,
        server_initiated_close: false,
    };
    assert_eq!(closed, Some(answer));
}

/// `is_chested`, `inventory`: the chest of a donkey opens its other fifteen
/// slots; without one they take nothing.
#[test]
fn a_chested_donkey_carries_fifteen_stacks() {
    let mut h = harness(Difficulty::Peaceful);
    let donkey = mount_at(&mut h, "minecraft:donkey", PIG);
    let donkey_id = id(&mut h, donkey);
    let open = |h: &mut Harness| {
        sneak(h, SESSION, HOME, true);
        h.drain();
        use_on(h, donkey);
        let (window, items) = opened(&h.drain(), donkey_id).expect("the screen opens");
        assert_eq!(items, [0; 16]);
        window
    };
    let window = open(&mut h);
    let dirt = give(&mut h, 4, "minecraft:dirt", 10);
    let refused = take(&mut h, 1, (HOTBAR, 4, dirt), (CHEST, 1, 0));
    assert_eq!(refused, Status::CannotPlaceItem);
    h.route(ContainerClosePacket {
        container_id: window,
        ..Default::default()
    });
    sneak(&mut h, SESSION, HOME, false);

    give(&mut h, 0, "minecraft:chest", 1);
    use_on(&mut h, donkey);
    h.ticks(2);
    assert!(shows(&mut h, donkey, actor_flags::CHESTED));
    assert_eq!(in_hotbar(&mut h, 0).1, 0, "the chest was used");
    open(&mut h);
    for (count, slot, answer) in [
        (4, 1, Status::Success),
        (5, 15, Status::Success),
        (1, 0, Status::CannotPlaceItem),
        (1, 16, Status::CannotPlaceItem),
    ] {
        let (_, _, dirt) = in_hotbar(&mut h, 4);
        let put = take(&mut h, count, (HOTBAR, 4, dirt), (CHEST, slot, 0));
        assert_eq!(put, answer, "slot {slot}");
    }
    assert_eq!(carried(&mut h, donkey, 1).0, 4);
    let (count, net_id) = carried(&mut h, donkey, 15);
    assert_eq!((count, in_hotbar(&mut h, 4).1), (5, 1));
    let back = take(&mut h, 5, (CHEST, 15, net_id), (HOTBAR, 5, 0));
    assert_eq!(back, Status::Success);
    assert_eq!(in_hotbar(&mut h, 5).1, 5);
    assert_eq!(carried(&mut h, donkey, 15).0, 0);
}

/// Two players at one horse: one seat, one driver, and a saddle both take in
/// the same tick is given to one of them.
#[test]
fn two_players_share_a_horse_but_no_item() {
    let mut h = harness(Difficulty::Peaceful);
    let beside = PIG + DVec3::Z * 2.0;
    let mut alex = join(&mut h.server, VIEWER, "Alex", beside, None);
    let horse = saddled_horse(&mut h, PIG);
    let horse_id = id(&mut h, horse);
    mounted(&mut h, horse);
    let use_as_alex = |h: &mut Harness| {
        h.route_as(
            VIEWER,
            InventoryTransactionPacket {
                transaction:
                    InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(
                        ItemUseOnActorInventoryTransaction {
                            runtime_id: ActorRuntimeId {
                                actor_runtime_id: horse_id as u64,
                            },
                            action_type: Use::Interact,
                            ..Default::default()
                        },
                    ),
                ..Default::default()
            },
        );
        h.tick();
    };
    use_as_alex(&mut h);
    assert_eq!(mount_of(h.world(), alex.entity), None, "the seat is taken");
    let steve = h.player;
    assert_eq!(riders_of(h.world(), horse), [steve]);

    h.drain();
    interact(&mut h, Interact::OpenInventory, 0);
    h.tick();
    assert!(opened(&h.drain(), horse_id).is_some());
    sneak(&mut h, VIEWER, beside, true);
    sent(&mut alex);
    use_as_alex(&mut h);
    let (window, _) = opened(&sent(&mut alex), horse_id).expect("Alex sees it too");

    let (_, net_id) = carried(&mut h, horse, 0);
    for session in [SESSION, VIEWER] {
        let request = take_request(1, (EQUIPMENT, 0, net_id), (HOTBAR, 3, 0));
        h.route_as(session, request);
    }
    h.tick();
    assert_eq!(answers(&h.drain()), [Status::Success]);
    let seen = sent(&mut alex);
    let refused = answers(&seen);
    assert_eq!(refused.len(), 1);
    assert_ne!(refused[0], Status::Success);
    assert_eq!(
        content(&seen, window),
        Some(vec![0, 0]),
        "Alex sees it gone"
    );
    assert_eq!(saddles(&mut h), 1);
}

/// A mount that dies or is left behind takes its screen with it, and no
/// request of the same tick gets at what it dropped.
#[test]
fn a_lost_mounts_screen_closes_and_gives_nothing() {
    for dies in [true, false] {
        let mut h = harness(Difficulty::Peaceful);
        let horse = saddled_horse(&mut h, PIG);
        let horse_id = id(&mut h, horse);
        sneak(&mut h, SESSION, HOME, true);
        h.drain();
        use_on(&mut h, horse);
        let (window, _) = opened(&h.drain(), horse_id).expect("the screen opens");
        let (_, net_id) = carried(&mut h, horse, 0);
        if dies {
            let blow = Hit {
                damage: 1000.0,
                cause: ActorDamageCause::EntityAttack,
                attacker: None,
                by_player: false,
                knockback_from: None,
                knockback_power: KnockbackPower::DEFAULT,
            };
            hurt_mob(h.world(), horse, blow);
        } else {
            h.put(HOME + DVec3::X * 12.0);
        }
        h.route(take_request(1, (EQUIPMENT, 0, net_id), (HOTBAR, 3, 0)));
        h.tick();
        let packets = h.drain();
        assert!(!answers(&packets).contains(&Status::Success), "dies {dies}");
        let closed = packets.iter().any(|packet| {
            matches!(packet, McpePacketData::ContainerClosePacket(close)
                if close.container_id == window && close.server_initiated_close)
        });
        assert!(closed, "dies {dies}");
        assert_eq!(in_hotbar(&mut h, 3).1, 0);
        assert_eq!(saddles(&mut h), 1, "dies {dies}");
    }
}

// ----- prediction -----

/// The input of a client that predicts `vehicle` and has it at `at`.
fn predicting(vehicle: i64, at: DVec3, tick: u64) -> PlayerAuthInputPacket {
    let at = at.as_vec3();
    PlayerAuthInputPacket {
        position: Vec3 {
            x: at.x,
            y: at.y,
            z: at.z,
        },
        client_predicted_vehicle: Some(ActorUniqueId {
            actor_unique_id: vehicle,
        }),
        client_tick: PlayerInputTick { inputtick: tick },
        ..keys((0.0, 1.0), &[Flag::IsInClientPredictedVehicle])
    }
}

/// How often `packets` move the actor `runtime_id`.
fn moves(packets: &[McpePacketData], runtime_id: i64) -> usize {
    packets
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::MoveActorDeltaPacket(moved)
                if moved.move_data.actor_runtime_id.actor_runtime_id == runtime_id as u64)
        })
        .count()
}

/// A client whose horse is where the server has it is left alone and gets no
/// moves of its own mount, which every other client does. One whose horse is
/// elsewhere is corrected, not once per input but every six ticks, as on BDS.
#[test]
fn a_predicting_client_is_corrected_when_its_horse_is_elsewhere() {
    let mut h = field();
    let mut alex = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::Z * 3.0, None);
    let horse = saddled_horse(&mut h, PIG);
    let horse_id = id(&mut h, horse);
    mounted(&mut h, horse);
    h.drain();
    sent(&mut alex);
    let run = |h: &mut Harness, vehicle: i64, off: DVec3, ticks: u64| {
        let mut corrections = Vec::new();
        let mut own_moves = 0;
        for tick in 0..ticks {
            let at = feet_of(h, horse) + off;
            h.route(predicting(vehicle, at, tick));
            h.tick();
            let packets = h.drain();
            own_moves += moves(&packets, horse_id);
            let feet = feet_of(h, horse);
            corrections.extend(packets.into_iter().filter_map(|packet| match packet {
                McpePacketData::CorrectPlayerMovePredictionPacket(fix) => {
                    assert_eq!(fix.prediction_type, EnumsRewindType::Vehicle);
                    let to = DVec3::new(fix.pos.x.into(), fix.pos.y.into(), fix.pos.z.into());
                    assert!(to.distance(feet) < 1e-3, "{to} is not {feet}");
                    Some(fix.tick.inputtick)
                }
                _ => None,
            }));
        }
        (corrections, own_moves)
    };
    let (corrections, own_moves) = run(&mut h, horse_id, DVec3::ZERO, 20);
    assert!(corrections.is_empty(), "{corrections:?}");
    assert_eq!(own_moves, 0);
    assert!(moves(&sent(&mut alex), horse_id) > 3);

    let (corrections, _) = run(&mut h, horse_id, DVec3::X * 30.0, 25);
    assert_eq!(corrections, [0, 6, 12, 18, 24]);
    // One that names another actor predicts nothing: it is told of the moves.
    let (corrections, own_moves) = run(&mut h, VIEWER as i64, DVec3::X * 30.0, 15);
    assert!(corrections.is_empty(), "{corrections:?}");
    assert!(own_moves > 3, "{own_moves}");
}

/// The client of a driver that gets off has the horse where it predicted it;
/// one update with every axis and the rotation puts that right, although the
/// horse moved along one axis only.
#[test]
fn a_driver_that_gets_off_is_told_where_its_horse_is() {
    let mut h = harness(Difficulty::Peaceful);
    let mut alex = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::Z * 3.0, None);
    let horse = saddled_horse(&mut h, PIG);
    let horse_id = id(&mut h, horse);
    mounted(&mut h, horse);
    h.drain();
    for tick in 0..6 {
        let near = feet_of(&mut h, horse) + DVec3::X * 0.4;
        h.route(predicting(horse_id, near, tick));
        h.tick();
    }
    assert_eq!(moves(&h.drain(), horse_id), 0);
    assert!(moves(&sent(&mut alex), horse_id) > 1, "Alex was told of it");
    interact(&mut h, Interact::StopRiding, horse_id as u64);
    h.ticks(3);
    let first = h.drain().into_iter().find_map(|packet| match packet {
        McpePacketData::MoveActorDeltaPacket(moved)
            if moved.move_data.actor_runtime_id.actor_runtime_id == horse_id as u64 =>
        {
            Some(moved.move_data)
        }
        _ => None,
    });
    let first = first.expect("the driver is told");
    assert_eq!(first.new_position_y, Some(PIG.y as f32));
    // The player that got off beside it pushes it a little across.
    let across = f64::from(first.new_position_x.expect("every axis"));
    assert!((across - PIG.x).abs() < 0.3, "{across} is not near {PIG}");
    let feet = feet_of(&mut h, horse);
    let along = f64::from(first.new_position_z.expect("every axis"));
    assert!((along - feet.z).abs() < 1.5, "{along} is not near {feet}");
    let turns = [first.rotation_x, first.rotation_y, first.rotation_y_head];
    assert!(turns.iter().all(Option::is_some), "{turns:?}");
}
