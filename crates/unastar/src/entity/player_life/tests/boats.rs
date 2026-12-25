//! Boats steered by a player: what its client reports is taken where a boat
//! could be, and nowhere else (decision 0101). Everything goes through the
//! client's packets.

use jolyne::valentine::types::{
    ActorUniqueId, DataItemEntryPayload, EnumsActorLinkType as Link,
    EnumsInteractPacketPayloadAction, EnumsPlayerAuthInputPacketPayloadInputData as Flag,
    EnumsRewindType, PlayerInputTick, Vec2,
};
use jolyne::valentine::{InteractPacket, actor_data_i_ds as ids, actor_flags};

use super::riding::{adult_pig, feet_of, id, links, mounted, player_data, sent};
use super::*;
use crate::entity::components::Velocity;
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::MobKind;
use crate::entity::mob::events::fire_event;
use crate::entity::riding::{Boarding, mount, riders_of};
use crate::entity::vehicle::steer::{SteerReport, SteerReports};
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;

const BOAT: DVec3 = DVec3::new(HOME.x - 2.0, GROUND, HOME.z);
/// How far above its feet clients see a boat.
const RISE: f64 = 0.375;
/// The yaw of a boat whose bow points to -z.
const NORTH: f32 = -90.0;
/// The top speed of a paddled boat on water: 0.04 gained and a tenth lost.
const TOP: f64 = 0.4;

/// The player on a boat heading -z; `water` puts both on a lake.
fn aboard(water: bool) -> (Harness, Entity) {
    let (mut h, boat) = beside(water);
    mounted(&mut h, boat);
    h.drain();
    (h, boat)
}

/// The player beside the boat of [`aboard`].
fn beside(water: bool) -> (Harness, Entity) {
    beside_a("minecraft:boat", water)
}

fn beside_a(identifier: &str, water: bool) -> (Harness, Entity) {
    let mut h = harness(Difficulty::Peaceful);
    if water {
        for x in -4..=9 {
            for z in -14..=12 {
                h.set_block(IVec3::new(x, 15, z), *blocks::WATER);
            }
        }
    }
    let boat = spawn_mob(h.world(), identifier, BOAT, NORTH, SpawnCause::Spawned).unwrap();
    apply_pending_definitions(h.world());
    h.ticks(80);
    h.drain();
    (h, boat)
}

/// An input of the client that has `boat` with its feet at `feet`.
fn rowed(h: &mut Harness, boat: Entity, feet: DVec3, tick: u64) -> PlayerAuthInputPacket {
    let at = (feet + DVec3::Y * RISE).as_vec3();
    PlayerAuthInputPacket {
        position: Vec3 {
            x: at.x,
            y: at.y,
            z: at.z,
        },
        move_vector: Vec2 { x: 0.0, y: 1.0 },
        input_data: vec![
            Flag::Isinclientpredictedvehicle,
            Flag::Paddlingleft,
            Flag::Paddlingright,
        ],
        client_tick: PlayerInputTick { inputtick: tick },
        vehicle_rotation: Some(Vec2 { x: 0.0, y: NORTH }),
        client_predicted_vehicle: Some(ActorUniqueId {
            actor_unique_id: id(h, boat),
        }),
        ..Default::default()
    }
}

/// How many `MoveActorDelta` of `boat` are among `packets`.
fn moves(packets: &[McpePacketData], boat: i64) -> usize {
    packets
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::MoveActorDeltaPacket(moved)
                if moved.move_data.actor_runtime_id.actor_runtime_id == boat as u64)
        })
        .count()
}

fn metadata(packets: &[McpePacketData], key: u32) -> f32 {
    match player_data(packets, key) {
        Some(DataItemEntryPayload::DataItemFloatPayload(float)) => float.value,
        Some(DataItemEntryPayload::DataItemBytePayload(byte)) => f32::from(byte.value),
        other => panic!("{key}: {other:?}"),
    }
}

#[test]
fn a_rowed_boat_is_where_its_client_says() {
    let (mut h, boat) = aboard(true);
    let mut alex = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::X * 3.0, None);
    h.ticks(3);
    h.drain();
    sent(&mut alex);

    let boat_id = id(&mut h, boat);
    let mut feet = feet_of(&mut h, boat);
    let mut speed = 0.0;
    for tick in 1..=30 {
        speed = speed * 0.9 + 0.04;
        feet -= DVec3::Z * speed;
        feet.y = feet_of(&mut h, boat).y;
        let input = rowed(&mut h, boat, feet, tick);
        h.route(input);
        h.tick();
        let at = feet_of(&mut h, boat);
        assert!(at.distance(feet) < 1e-3, "tick {tick}: {at} for {feet}");
    }
    assert!(speed > 0.9 * TOP);
    // Its own client moves the boat; everyone else is told.
    let own = h.drain();
    assert_eq!(moves(&own, boat_id), 0);
    assert!(corrections(own).is_empty());
    assert!(moves(&sent(&mut alex), boat_id) > 20);
    // The rider goes with it.
    assert!(h.feet().distance(feet) < 1.0);
}

#[test]
fn a_driver_faces_the_bow_and_a_passenger_sits_behind() {
    let mut h = harness(Difficulty::Peaceful);
    let boat = spawn_mob(
        h.world(),
        "minecraft:boat",
        BOAT,
        NORTH,
        SpawnCause::Spawned,
    )
    .unwrap();
    apply_pending_definitions(h.world());
    h.ticks(5);
    let alex = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::Z * 3.0, None);
    h.ticks(2);
    h.drain();
    mounted(&mut h, boat);
    let told = h.drain();
    assert_eq!(metadata(&told, ids::SEAT_LOCK_PASSENGER_ROTATION), 1.0);
    let lock = metadata(&told, ids::SEAT_LOCK_PASSENGER_ROTATION_DEGREES);
    assert_eq!(lock, 90.0);
    assert_eq!(metadata(&told, ids::SEAT_ROTATION_OFFSET), 1.0);
    let turn = metadata(&told, ids::SEAT_ROTATION_OFFSET_DEGREES);
    assert_eq!(turn, -90.0);

    mount(h.world(), alex.entity, boat, Boarding::Placed).unwrap();
    h.tick();
    let boat_at = feet_of(&mut h, boat);
    let (driver, passenger) = (h.player, alex.entity);
    // The seats of its definition, along the way it heads (-z).
    let ahead = |h: &mut Harness, rider| boat_at.z - feet_of(h, rider).z;
    assert!((ahead(&mut h, driver) - 0.2).abs() < 1e-6);
    assert!((ahead(&mut h, passenger) + 0.6).abs() < 1e-6);
    // Only the first rider steers.
    let input = rowed(&mut h, boat, boat_at - DVec3::Z * 0.04, 1);
    let mut reports = h.world().resource_mut::<SteerReports>();
    reports.push(passenger, SteerReport::of(&input));
    h.tick();
    assert_eq!(feet_of(&mut h, boat).with_y(0.0), boat_at.with_y(0.0));
}

/// A client that claims what no boat can do is told where the boat is, and
/// the boat has gone no farther than its paddles could take it.
#[test]
fn a_lying_driver_gains_nothing() {
    let (mut h, boat) = aboard(true);
    let lies = [
        DVec3::new(0.0, 0.0, -40.0),
        DVec3::new(0.0, 0.0, -2.0 * TOP),
        DVec3::new(0.0, 5.0, 0.0),
        DVec3::new(0.0, 0.6, 0.0),
        DVec3::new(0.0, -1.0, 0.0),
        DVec3::new(1.0e30, 1.0e30, 1.0e30),
    ];
    for (tick, lie) in (1..).zip(lies.into_iter().cycle().take(60)) {
        let before = feet_of(&mut h, boat);
        let input = rowed(&mut h, boat, before + lie, tick);
        h.route(input);
        h.tick();
        let after = feet_of(&mut h, boat);
        let went = (after - before).with_y(0.0).length();
        assert!(went <= TOP + 1e-9, "{lie}: went {went}");
        assert!((after.y - before.y).abs() < 0.1, "{lie}: {before} {after}");
        let told = corrections(h.drain());
        assert_eq!(told.len(), 1, "{lie}");
        assert_eq!(told[0].prediction_type, EnumsRewindType::Vehicle);
        assert_eq!(told[0].tick.inputtick, tick);
        let at = DVec3::new(
            told[0].pos.x.into(),
            told[0].pos.y.into(),
            told[0].pos.z.into(),
        );
        assert!(at.distance(after + DVec3::Y * RISE) < 1e-4);
    }
    // One that is no number is refused with its input.
    let before = feet_of(&mut h, boat);
    let mut input = rowed(&mut h, boat, before, 100);
    input.position.x = f32::NAN;
    h.route(input);
    h.tick();
    assert!(feet_of(&mut h, boat).is_finite());
    assert!(corrections(h.drain()).is_empty());
}

/// What a report may be off is a distance, never a speed: a client that
/// claims the most it may, and has the server move the boat every other tick,
/// goes no faster than one that only claims.
#[test]
fn what_a_report_may_be_off_does_not_add_up() {
    // The server moves the boat for a claim it refuses, and for an input that
    // names no vehicle.
    for refused in [true, false] {
        let (mut h, boat) = aboard(true);
        let mut last = 0.0;
        for tick in 1..=30 {
            let before = feet_of(&mut h, boat);
            let velocity = h.world().get::<Velocity>(boat).unwrap().0;
            let claim = velocity.with_y(0.0).length() * 0.9 + 0.04 + 0.049;
            let mut input = rowed(&mut h, boat, before - DVec3::Z * claim, tick);
            if tick % 2 == 0 && refused {
                input.position.z -= 40.0;
            } else if tick % 2 == 0 {
                input.client_predicted_vehicle = None;
            }
            h.route(input);
            h.tick();
            let went = (feet_of(&mut h, boat) - before).with_y(0.0).length();
            assert!(went <= TOP + 0.05, "tick {tick}: {went}, {refused}");
            last = went;
        }
        assert!(last > 0.8 * TOP, "it is rowed: {last}");
        // Every other claim was taken.
        let told = corrections(h.drain()).len();
        assert_eq!(told, if refused { 15 } else { 0 });
    }
}

/// Nor does the fall a report may be off: a client cannot row a boat down.
#[test]
fn a_boat_does_not_dive() {
    let (mut h, boat) = aboard(true);
    let column = BOAT.floor().as_ivec3();
    for x in -2..=2 {
        for y in 5..=14 {
            for z in -2..=2 {
                let at = IVec3::new(column.x + x, y, column.z + z);
                h.set_block(at, *blocks::WATER);
            }
        }
    }
    for tick in 1..=120 {
        let at = feet_of(&mut h, boat);
        let falls = h.world().get::<Velocity>(boat).unwrap().0.y;
        let claim = at + DVec3::Y * (falls - 0.049);
        let mut input = rowed(&mut h, boat, claim, tick);
        input.move_vector = Vec2::default();
        h.route(input);
        h.tick();
        let feet = feet_of(&mut h, boat);
        assert!(feet.y > 14.5, "tick {tick}: at {feet}");
    }
}

#[test]
fn a_boat_goes_through_no_wall() {
    let (mut h, boat) = aboard(true);
    // Across the lake at z 1, from the water up.
    for x in -4..=9 {
        for y in 15..=18 {
            h.set_block(IVec3::new(x, y, 1), *blocks::STONE);
        }
    }
    let mut feet = feet_of(&mut h, boat);
    let mut speed = 0.0;
    for tick in 1..=60 {
        speed = speed * 0.9 + 0.04;
        // The client goes on as if there were no wall.
        feet -= DVec3::Z * speed;
        feet.y = feet_of(&mut h, boat).y;
        let input = rowed(&mut h, boat, feet, tick);
        h.route(input);
        h.tick();
        let at = feet_of(&mut h, boat);
        assert!(at.z - 0.7 >= 2.0 - 1e-6, "tick {tick}: in the wall at {at}");
    }
    assert!(!corrections(h.drain()).is_empty());
    // Nor does one that pushes a little at a time.
    for tick in 61..=160 {
        let at = feet_of(&mut h, boat);
        let input = rowed(&mut h, boat, at - DVec3::Z * 0.02, tick);
        h.route(input);
        h.tick();
        let at = feet_of(&mut h, boat);
        assert!(at.z - 0.7 >= 2.0 - 1e-6, "tick {tick}: in the wall at {at}");
    }
}

/// More inputs a tick do not make a boat faster.
#[test]
fn a_flood_of_inputs_is_no_speed() {
    let (mut h, boat) = aboard(true);
    let start = feet_of(&mut h, boat);
    let mut feet = start;
    let mut tick = 0;
    for _ in 0..20 {
        for _ in 0..50 {
            tick += 1;
            feet -= DVec3::Z * 0.04;
            let input = rowed(&mut h, boat, feet, tick);
            h.route(input);
        }
        h.tick();
        feet = feet_of(&mut h, boat);
    }
    // 20 inputs in hand at most and one more each tick: 40 steps from rest
    // go 12.5 blocks. The lake is 17 long.
    let went = start.distance(feet);
    assert!(went <= 13.0, "{went}");
}

#[test]
fn a_boat_does_not_hover() {
    let (mut h, boat) = aboard(false);
    let up = BOAT + DVec3::Y * 8.0;
    h.world().get_mut::<Position>(boat).unwrap().0 = up;
    for tick in 1..=60 {
        let input = rowed(&mut h, boat, up, tick);
        h.route(input);
        h.tick();
    }
    let feet = feet_of(&mut h, boat);
    assert!((feet.y - GROUND).abs() < 0.11, "{feet}");
}

/// A client that goes on rowing over a downward bubble column has no say.
#[test]
fn a_boat_out_of_control_is_not_rowed() {
    let (mut h, boat) = aboard(true);
    let world = h.world();
    let kind = world.get::<MobKind>(boat).unwrap().0.clone();
    let event = kind
        .events
        .event("minecraft:entered_bubble_column_down")
        .unwrap();
    fire_event(world, boat, &event, None).unwrap();
    apply_pending_definitions(world);
    let flags = world.get::<ActorFlags>(boat).unwrap();
    assert!(flags.get(actor_flags::OUT_OF_CONTROL).unwrap());
    let start = feet_of(&mut h, boat);
    let (mut feet, mut speed) = (start, 0.0);
    for tick in 1..=40 {
        speed = speed * 0.9 + 0.04;
        feet -= DVec3::Z * speed;
        feet.y = feet_of(&mut h, boat).y;
        let input = rowed(&mut h, boat, feet, tick);
        h.route(input);
        h.tick();
    }
    // It glides on with what a report may be off; rowed, it goes 12 blocks.
    let went = (feet_of(&mut h, boat) - start).with_y(0.0).length();
    assert!(went < 1.0, "{went}");
}

/// Who has used up its time on foot has none left in a boat, though the boat would
/// take 20 reports at once of a driver that was silent.
#[test]
fn a_driver_has_no_more_time_than_on_foot() {
    let (mut h, boat) = beside(true);
    super::authority::use_up_time(&mut h);
    mounted(&mut h, boat);
    h.drain();
    let start = feet_of(&mut h, boat);
    let (mut feet, mut speed) = (start, 0.0);
    for tick in 1000..1020 {
        speed = speed * 0.9 + 0.04;
        feet -= DVec3::Z * speed;
        let input = rowed(&mut h, boat, feet, tick);
        h.route(input);
    }
    h.tick();
    let went = start.distance(feet_of(&mut h, boat));
    assert!(went < 1.0 && start.distance(feet) > 4.0, "{went}");
}

#[test]
fn a_boat_drifts_on_when_its_driver_falls_silent() {
    let (mut h, boat) = aboard(true);
    let up = feet_of(&mut h, boat) + DVec3::Y * 3.0;
    h.world().get_mut::<Position>(boat).unwrap().0 = up;
    h.ticks(5);
    assert_eq!(feet_of(&mut h, boat), up, "a late input is waited for");
    h.ticks(100);
    assert!(feet_of(&mut h, boat).y < GROUND, "it fell into the water");
    let player = h.player;
    assert_eq!(riders_of(h.world(), boat), [player]);
}

/// The client of a driver that gets off has the boat where it rowed it; one
/// update with every axis and the rotation puts that right, although the boat
/// moved along one axis only.
#[test]
fn a_driver_that_gets_off_is_told_where_its_boat_is() {
    let (mut h, boat) = aboard(true);
    let boat_id = id(&mut h, boat);
    let mut feet = feet_of(&mut h, boat);
    for tick in 1..=6 {
        feet -= DVec3::Z * 0.04;
        feet.y = feet_of(&mut h, boat).y;
        let input = rowed(&mut h, boat, feet, tick);
        h.route(input);
        h.tick();
    }
    assert_eq!(moves(&h.drain(), boat_id), 0);
    h.route(InteractPacket {
        action: EnumsInteractPacketPayloadAction::Stopriding,
        ..Default::default()
    });
    h.ticks(3);
    assert!(riders_of(h.world(), boat).is_empty());
    let first = h.drain().into_iter().find_map(|packet| match packet {
        McpePacketData::MoveActorDeltaPacket(moved)
            if moved.move_data.actor_runtime_id.actor_runtime_id == boat_id as u64 =>
        {
            Some(moved.move_data)
        }
        _ => None,
    });
    let first = first.expect("the driver is told");
    let at = feet_of(&mut h, boat);
    let along = f64::from(first.new_position_z.expect("every axis"));
    assert!((along - at.z).abs() < 0.5, "{along} is not near {at}");
    assert_eq!(first.new_position_x, Some(at.x as f32));
    assert!(first.new_position_y.is_some());
    let turns = [first.rotation_x, first.rotation_y, first.rotation_y_head];
    assert!(turns.iter().all(Option::is_some), "{turns:?}");
}

/// A player that gets into a boat with a mob in it steers it, from the first
/// seat; the mob moves to the second, and every client is told.
#[test]
fn a_player_steers_a_boat_a_mob_got_into_first() {
    let (mut h, boat) = beside(true);
    let pig = adult_pig(&mut h, BOAT + DVec3::X * 3.0);
    mount(h.world(), pig, boat, Boarding::Placed).unwrap();
    h.ticks(2);
    h.drain();
    mounted(&mut h, boat);
    let player = h.player;
    assert_eq!(riders_of(h.world(), boat), [player, pig]);
    let (boat_id, pig_id) = (id(&mut h, boat), id(&mut h, pig));
    let told = links(&h.drain());
    assert!(told.contains(&(boat_id, SESSION as i64, Link::Riding, true)));
    assert!(told.contains(&(boat_id, pig_id, Link::Passenger, false)));

    let start = feet_of(&mut h, boat);
    let (mut feet, mut speed) = (start, 0.0);
    for tick in 1..=20 {
        speed = speed * 0.9 + 0.04;
        feet -= DVec3::Z * speed;
        feet.y = feet_of(&mut h, boat).y;
        let input = rowed(&mut h, boat, feet, tick);
        h.route(input);
        h.tick();
    }
    let at = feet_of(&mut h, boat);
    assert!(at.distance(feet) < 1e-3, "{at} for {feet}");
    assert!(corrections(h.drain()).is_empty());
    // The pig sits behind, as a passenger does.
    let behind = feet_of(&mut h, pig).z - at.z;
    assert!((behind - 0.6).abs() < 1e-6, "{behind}");
}

/// On land a boat is slow. A client that lifts it a little every other tick,
/// within what a report may be off, does not make it glide as in the air.
#[test]
fn a_boat_that_hops_on_land_is_no_faster() {
    let (mut h, boat) = aboard(false);
    let start = feet_of(&mut h, boat);
    let mut speed = 0.0;
    for tick in 1..=60 {
        let at = feet_of(&mut h, boat);
        let claim = speed * 0.9 + 0.04;
        let hop = if tick % 2 == 0 { 0.045 } else { 0.0 };
        let input = rowed(&mut h, boat, at + DVec3::new(0.0, hop, -claim), tick);
        h.route(input);
        h.tick();
        let now = feet_of(&mut h, boat);
        assert!((now.y - GROUND).abs() < 1e-6, "tick {tick}: at {now}");
        speed = (now - at).with_y(0.0).length();
    }
    // Stone leaves it 0.6 of its speed, so 0.1 a tick, and a report may be
    // 0.05 off; in the air it would come to 0.4.
    let went = (feet_of(&mut h, boat) - start).with_y(0.0).length();
    assert!(went <= 60.0 * 0.15, "{went}");
}

/// A boat that fell into the water beside a thin floor may come up again,
/// but not through the floor.
#[test]
fn a_boat_does_not_rise_through_a_trapdoor() {
    let (mut h, boat) = aboard(true);
    let trapdoor = BlockRegistry::vanilla()
        .get_by_name("minecraft:trapdoor")
        .unwrap();
    let upper = trapdoor
        .with_state_value(
            trapdoor.default_state_id,
            "upside_down_bit",
            StateValue::Byte(1),
        )
        .unwrap();
    // Its top is level with the water, the boat a hand's breadth beside it.
    for x in 1..=3 {
        h.set_block(IVec3::new(x, 15, 3), upper);
    }
    let from = DVec3::new(2.5, 15.9, 4.75);
    h.world().get_mut::<Position>(boat).unwrap().0 = from;
    h.world().get_mut::<Velocity>(boat).unwrap().0 = DVec3::Y * -0.7;
    let input = rowed(&mut h, boat, DVec3::new(2.5, 16.0, 4.67), 1);
    h.route(input);
    h.tick();
    assert_eq!(corrections(h.drain()).len(), 1);
    let at = feet_of(&mut h, boat);
    assert!(at.y < 15.8, "through the trapdoor to {at}");
}

/// The server moves a minecart: its rider's keys push it along its rails,
/// and where the client says it is counts for nothing.
#[test]
fn a_player_rides_a_minecart() {
    let mut h = harness(Difficulty::Peaceful);
    let rail = BlockRegistry::vanilla()
        .get_by_name("minecraft:rail")
        .unwrap();
    let along_z = rail
        .with_state_value(rail.default_state_id, "rail_direction", StateValue::Int(0))
        .unwrap();
    for z in -12..=12 {
        h.set_block(IVec3::new(2, 16, z), along_z);
    }
    let on_rail = DVec3::new(2.5, GROUND + 0.15, 4.5);
    let world = h.world();
    let cart = spawn_mob(
        world,
        "minecraft:minecart",
        on_rail,
        0.0,
        SpawnCause::Spawned,
    )
    .unwrap();
    apply_pending_definitions(world);
    h.ticks(3);
    mounted(&mut h, cart);
    h.drain();
    let cart_id = id(&mut h, cart);
    for tick in 1..=60 {
        // It claims to be somewhere else altogether.
        let mut input = rowed(&mut h, cart, HOME + DVec3::Y * 5.0, tick);
        input.player_rotation = Vec2 { x: 0.0, y: 180.0 };
        h.route(input);
        h.tick();
        let at = feet_of(&mut h, cart);
        assert!((at.x - 2.5).abs() < 1e-6 && (at.y - on_rail.y).abs() < 1e-6);
        assert!(h.feet().distance(at) < 1.0, "the rider is with it");
    }
    let went = on_rail.z - feet_of(&mut h, cart).z;
    assert!((1.0..60.0 * 0.4).contains(&went), "{went}");
    // Its own client is shown it, too: nobody predicts a minecart.
    assert!(moves(&h.drain(), cart_id) > 20);

    h.route(InteractPacket {
        action: EnumsInteractPacketPayloadAction::Stopriding,
        ..Default::default()
    });
    h.tick();
    assert!(riders_of(h.world(), cart).is_empty());
}

/// A boat with a chest is rowed like any other, and its driver opens the
/// chest with the inventory key.
#[test]
fn a_boat_with_a_chest_is_rowed_and_opened_by_its_driver() {
    let (mut h, boat) = beside_a("minecraft:chest_boat", true);
    mounted(&mut h, boat);
    h.drain();
    let mut feet = feet_of(&mut h, boat);
    let mut speed = 0.0;
    for tick in 1..=20 {
        speed = speed * 0.9 + 0.04;
        feet -= DVec3::Z * speed;
        feet.y = feet_of(&mut h, boat).y;
        let input = rowed(&mut h, boat, feet, tick);
        h.route(input);
        h.tick();
    }
    let at = feet_of(&mut h, boat);
    assert!(at.distance(feet) < 1e-3, "{at} for {feet}");

    let opened = |h: &mut Harness| {
        h.drain().into_iter().find_map(|packet| match packet {
            McpePacketData::ContainerOpenPacket(open) => {
                Some((open.container_type, open.target_actor_id.actor_unique_id))
            }
            _ => None,
        })
    };
    let boat_id = id(&mut h, boat);
    h.route(InteractPacket {
        action: EnumsInteractPacketPayloadAction::Openinventory,
        ..Default::default()
    });
    h.tick();
    assert_eq!(opened(&mut h), Some((34, boat_id)));
}
