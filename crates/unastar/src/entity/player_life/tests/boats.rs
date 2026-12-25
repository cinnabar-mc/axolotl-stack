//! Boats steered by a player: what its client reports is taken where a boat
//! could be, and nowhere else (decision 0101). Everything goes through the
//! client's packets.

use jolyne::valentine::CorrectPlayerMovePredictionPacket;
use jolyne::valentine::types::{
    ActorUniqueId, DataItemEntryPayload, EnumsPlayerAuthInputPacketPayloadInputData as Flag,
    EnumsRewindType, PlayerInputTick, Vec2,
};
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use super::riding::{feet_of, id, mounted, player_data, sent};
use super::*;
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::MobKind;
use crate::entity::mob::events::fire_event;
use crate::entity::riding::{Boarding, mount, riders_of};
use crate::entity::vehicle::steer::{SteerReport, SteerReports};

const BOAT: DVec3 = DVec3::new(HOME.x - 2.0, GROUND, HOME.z);
/// How far above its feet clients see a boat.
const RISE: f64 = 0.375;
/// The yaw of a boat whose bow points to -z.
const NORTH: f32 = -90.0;
/// The top speed of a paddled boat on water: 0.04 gained and a tenth lost.
const TOP: f64 = 0.4;
/// How far beyond its bound a report is still taken.
const SLACK: f64 = 0.05;

/// The player on a boat heading -z; `water` puts both on a lake.
fn aboard(water: bool) -> (Harness, Entity) {
    let mut h = harness(Difficulty::Peaceful);
    if water {
        for x in -4..=9 {
            for z in -14..=12 {
                h.set_block(IVec3::new(x, 15, z), *blocks::WATER);
            }
        }
    }
    let boat = spawn_mob(
        h.world(),
        "minecraft:boat",
        BOAT,
        NORTH,
        SpawnCause::Spawned,
    )
    .unwrap();
    apply_pending_definitions(h.world());
    h.ticks(80);
    mounted(&mut h, boat);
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

fn corrections(packets: &[McpePacketData]) -> Vec<CorrectPlayerMovePredictionPacket> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::CorrectPlayerMovePredictionPacket(packet) => Some(packet.clone()),
            _ => None,
        })
        .collect()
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
    let mut h = harness(Difficulty::Peaceful);
    drop(h.drain());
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
    assert!(corrections(&own).is_empty());
    assert_eq!(moves(&own, boat_id), 0);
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
        let told = corrections(&h.drain());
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
    assert!(corrections(&h.drain()).is_empty());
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
    assert!(!corrections(&h.drain()).is_empty());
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
    // 20 inputs in hand at most, and one more each tick.
    let went = start.distance(feet);
    assert!(went <= 40.0 * (TOP + SLACK), "{went}");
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

/// A client that goes on driving over a downward bubble column, or stops
/// sending, has no say.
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
    let went = (feet_of(&mut h, boat) - start).with_y(0.0).length();
    assert!(went <= 2.0 * SLACK, "{went}");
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
