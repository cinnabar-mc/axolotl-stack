//! Players on mobs, from the client's packets to what every client is told.

mod ghasts;
mod horses;

use jolyne::valentine::types::{
    ActorLink, DataItemEntryPayload, EnumsActorLinkType as Link,
    EnumsInteractPacketPayloadAction as Interact,
    EnumsItemUseOnActorInventoryTransactionActionType as Use,
    EnumsPlayerAuthInputPacketPayloadInputData as Flag, InventoryTransactionPacketTransaction,
    ItemUseOnActorInventoryTransaction, SynchedActorDataCopyableDataList, Vec2,
};
use jolyne::valentine::{
    InteractPacket, InventoryTransactionPacket, actor_data_i_ds as ids, actor_flags,
};

use super::*;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{MainInventory, PlayerState, RuntimeId};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::components::{RandomLookAroundGoal, RandomStrollGoal};
use crate::entity::mob::events::fire_event;
use crate::entity::mob::{MobKind, spawn_mob_as};
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::player_life::pvp::{InputStart, Swing};
use crate::entity::riding::{self, Boarding, mount_of, riders_of};
use crate::registry::BlockRegistry;
use crate::server::game::world_stack;

/// Where the pig stands: two blocks from the player, inside its reach.
const PIG: DVec3 = DVec3::new(HOME.x - 2.0, GROUND, HOME.z);
/// A saddled pig's seat above its feet (its vanilla definition).
const SEAT: f64 = 0.63;

pub(super) fn adult_pig(h: &mut Harness, feet: DVec3) -> Entity {
    let reference = "minecraft:pig<minecraft:spawn_adult>".parse().unwrap();
    let world = h.world();
    let pig = spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned).unwrap();
    // It stays where it is unless it is steered.
    world
        .entity_mut(pig)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    pig
}

pub(super) fn saddled_pig(h: &mut Harness, feet: DVec3) -> Entity {
    let pig = adult_pig(h, feet);
    let world = h.world();
    let saddle = world
        .get::<MobKind>(pig)
        .unwrap()
        .0
        .events
        .event("minecraft:on_saddled")
        .unwrap();
    fire_event(world, pig, &saddle, None).unwrap();
    apply_pending_definitions(world);
    h.ticks(2);
    h.drain();
    pig
}

pub(super) fn id(h: &mut Harness, mob: Entity) -> i64 {
    h.world().get::<RuntimeId>(mob).unwrap().0
}

pub(super) fn feet_of(h: &mut Harness, mob: Entity) -> DVec3 {
    h.world().get::<Position>(mob).unwrap().0
}

/// The player uses `mob` with whatever it holds.
fn use_on(h: &mut Harness, mob: Entity) {
    let runtime_id = ActorRuntimeId {
        actor_runtime_id: id(h, mob) as u64,
    };
    h.route(InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(
            ItemUseOnActorInventoryTransaction {
                runtime_id,
                action_type: Use::Interact,
                ..Default::default()
            },
        ),
        ..Default::default()
    });
    h.tick();
}

pub(super) fn mounted(h: &mut Harness, mob: Entity) {
    use_on(h, mob);
    let player = h.player;
    assert_eq!(mount_of(h.world(), player), Some(mob), "mounted");
}

fn interact(h: &mut Harness, action: Interact, target: u64) {
    h.route(InteractPacket {
        action,
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: target,
        },
        position: None,
    });
}

/// One input reporting the player's feet at `at`, looking along `yaw`.
fn input(at: DVec3, yaw: f32, flags: &[Flag]) -> PlayerAuthInputPacket {
    let eye = reported(at).as_vec3();
    PlayerAuthInputPacket {
        position: Vec3 {
            x: eye.x,
            y: eye.y,
            z: eye.z,
        },
        player_rotation: Vec2 { x: 0.0, y: yaw },
        player_head_rotation: yaw,
        input_data: flags.to_vec(),
        ..Default::default()
    }
}

pub(super) fn sent(joined: &mut Joined) -> Vec<McpePacketData> {
    std::iter::from_fn(|| joined.rx.try_recv().ok().map(|packet| packet.data)).collect()
}

pub(super) type Told = (i64, i64, Link, bool);

fn told(link: &ActorLink) -> Told {
    (
        link.target_a.actor_unique_id,
        link.target_b.actor_unique_id,
        link.type_,
        link.passenger_initiated,
    )
}

/// Every `SetActorLink`, in order.
pub(super) fn links(packets: &[McpePacketData]) -> Vec<Told> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetActorLinkPacket(packet) => Some(told(&packet.link)),
            _ => None,
        })
        .collect()
}

/// The last value `SetActorData` packets gave `key` of the player.
pub(super) fn player_data(packets: &[McpePacketData], key: u32) -> Option<DataItemEntryPayload> {
    let value = |data: &SynchedActorDataCopyableDataList| {
        data.data
            .iter()
            .find(|entry| entry.id == key)
            .map(|entry| entry.payload.clone())
    };
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetActorDataPacket(packet)
                if packet.target_runtime_id.actor_runtime_id == SESSION =>
            {
                value(&packet.actor_data)
            }
            _ => None,
        })
        .last()
}

fn shows_riding(packets: &[McpePacketData]) -> Option<bool> {
    match player_data(packets, ids::RESERVED_0)? {
        DataItemEntryPayload::DataItemInt64Payload(flags) => {
            Some(flags.value & (1 << actor_flags::RIDING) != 0)
        }
        other => panic!("{other:?}"),
    }
}

/// The player sits on `pig`: its feet 0.4 below the seat.
fn assert_seated(h: &mut Harness, pig: Entity) {
    let seat = feet_of(h, pig) + DVec3::Y * (SEAT - 0.4);
    let feet = h.feet();
    assert!(feet.distance(seat) < 1e-6, "{feet} is not on {seat}");
}

/// The player stands on the ground beside where `pig` was, not in it.
fn assert_beside(h: &mut Harness, pig: DVec3) {
    let feet = h.feet();
    assert!(
        (feet.y - GROUND).abs() < 1e-6,
        "{feet} is not on the ground"
    );
    let across = (feet - pig).with_y(0.0).abs().max_element();
    assert!((0.75..1.0).contains(&across), "{feet} beside {pig}");
}

#[test]
fn using_a_saddled_pig_seats_the_player_for_every_viewer() {
    let mut h = harness(Difficulty::Peaceful);
    let mut alex = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::Z * 3.0, None);
    let pig = saddled_pig(&mut h, PIG);
    let pig_id = id(&mut h, pig);
    sent(&mut alex);

    mounted(&mut h, pig);
    assert_seated(&mut h, pig);
    let steve = SESSION as i64;
    let ride = (pig_id, steve, Link::Riding, true);
    let own = h.drain();
    let seen = sent(&mut alex);
    for packets in [&own, &seen] {
        assert_eq!(links(packets), [ride]);
        assert_eq!(shows_riding(packets), Some(true));
        let Some(DataItemEntryPayload::DataItemVec3Payload(seat)) =
            player_data(packets, ids::RESERVED_056)
        else {
            panic!("no seat");
        };
        // The client places the player's eyes: 1.62001 above its feet.
        assert!((seat.value.y - 1.85001).abs() < 1e-5, "{seat:?}");
        // A seat without a lock is sent with the default turn, not with none.
        let Some(DataItemEntryPayload::DataItemFloatPayload(turn)) =
            player_data(packets, ids::SEAT_LOCK_PASSENGER_ROTATION_DEGREES)
        else {
            panic!("no turn");
        };
        assert_eq!(turn.value, 181.0);
    }

    // The link is sent once; relayed inputs name the mount.
    h.route(input(HOME, 0.0, &[]));
    h.tick();
    let seen = sent(&mut alex);
    assert!(links(&seen).is_empty());
    let relayed = seen.iter().find_map(|packet| match packet {
        McpePacketData::MovePlayerPacket(moved) => Some(moved.riding_runtime_id.actor_runtime_id),
        _ => None,
    });
    assert_eq!(relayed, Some(pig_id as u64));

    // Someone who arrives later learns it with the actors and by one link.
    let mut sam = join(
        &mut h.server,
        VIEWER + 1,
        "Sam",
        HOME + DVec3::Z * 5.0,
        None,
    );
    h.ticks(3);
    let seen = sent(&mut sam);
    let steve_added = seen.iter().find_map(|packet| match packet {
        McpePacketData::AddPlayerPacket(add)
            if add.target_runtime_id.actor_runtime_id == SESSION =>
        {
            Some(add.actor_links.iter().map(told).collect::<Vec<_>>())
        }
        _ => None,
    });
    let pig_added = seen.iter().find_map(|packet| match packet {
        McpePacketData::AddActorPacket(add) if add.target_actor_id.actor_unique_id == pig_id => {
            Some(add.actor_links.iter().map(told).collect::<Vec<_>>())
        }
        _ => None,
    });
    let known = Some(vec![(pig_id, steve, Link::Riding, false)]);
    assert_eq!((steve_added, pig_added), (known.clone(), known));
    assert_eq!(links(&seen), [ride]);
}

#[test]
fn a_rider_gets_off_beside_its_mount_by_sneaking_or_by_asking() {
    let mut h = harness(Difficulty::Peaceful);
    let mut alex = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::Z * 3.0, None);
    let pig = saddled_pig(&mut h, PIG);
    let off = (id(&mut h, pig), SESSION as i64, Link::None, true);
    for sneak in [true, false] {
        mounted(&mut h, pig);
        h.drain();
        sent(&mut alex);
        // Not where it began: a player that got off beside it pushed it.
        let pig_at = feet_of(&mut h, pig);
        if sneak {
            h.route(input(HOME, 0.0, &[Flag::Startsneaking, Flag::Sneaking]));
        } else {
            // Naming another actor gets nobody else off.
            interact(&mut h, Interact::Stopriding, VIEWER);
        }
        h.tick();
        let player = h.player;
        assert_eq!(mount_of(h.world(), player), None);
        assert!(riders_of(h.world(), pig).is_empty());
        assert_beside(&mut h, pig_at);
        let own = h.drain();
        assert_eq!(links(&own), [off]);
        assert_eq!(links(&sent(&mut alex)), [off]);
        assert_eq!(shows_riding(&own), Some(false));
        let at = h.feet();
        h.route(input(at, 0.0, &[Flag::Stopsneaking]));
        h.tick();
    }
}

/// The player holds a carrot on a stick.
fn hold_carrot(h: &mut Harness) {
    let carrot = world_stack(h.world(), "minecraft:carrot_on_a_stick", 1).unwrap();
    let player = h.player;
    let mut inventory = h.world().get_mut::<MainInventory>(player).unwrap();
    inventory.0.set_item(0, carrot).unwrap();
}

/// A rider reports any position, flight and jumps it likes: the server moves
/// the pig at the pig's own speed, along the view, and the player with it.
#[test]
fn a_lying_client_moves_neither_its_mount_nor_itself() {
    let mut h = harness(Difficulty::Peaceful);
    h.set_mode(GameMode::Creative);
    let pig = saddled_pig(&mut h, PIG);
    let player = h.player;
    hold_carrot(&mut h);
    mounted(&mut h, pig);
    h.drain();
    let lies = [
        Flag::Startflying,
        Flag::Startjumping,
        Flag::Jumping,
        Flag::Startsprinting,
        Flag::Startgliding,
        Flag::Startswimming,
        Flag::Isinclientpredictedvehicle,
    ];
    // Steady speed on normal ground at movement 0.25: the push
    // 0.25 × 0.25 × 0.98 over the friction loss 1 - 0.546.
    let fastest = 0.25 * 0.25 * 0.98 / (1.0 - 0.546) + 1e-6;
    for _ in 0..60 {
        let before = feet_of(&mut h, pig);
        let far = before + DVec3::new(40.0, 30.0, 40.0);
        h.route(input(far, 0.0, &lies));
        h.tick();
        let moved = feet_of(&mut h, pig) - before;
        assert!(moved.with_y(0.0).length() <= fastest, "{moved}");
        assert!(moved.y.abs() < 1e-6, "{moved}");
        assert_seated(&mut h, pig);
    }
    let travelled = feet_of(&mut h, pig) - PIG;
    assert!(travelled.z > 5.0, "the pig follows the view: {travelled}");
    assert!(travelled.x.abs() < 0.1, "{travelled}");
    let state = *h.world().get::<PlayerState>(player).unwrap();
    assert_eq!(state, PlayerState::default());
    let corrected = h
        .drain()
        .iter()
        .any(|p| matches!(p, McpePacketData::CorrectPlayerMovePredictionPacket(_)));
    assert!(!corrected, "a seat is not judged");
}

#[test]
fn a_teleport_ends_the_ride_where_it_leads() {
    use crate::command::exec::move_entity;
    use crate::ecs::events::{ActionQueue, PluginAction};
    use crate::server::game::item_use::{TeleportCause, teleport};
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    let there = HOME + DVec3::new(5.0, 0.0, 5.0);
    let ways: [fn(&mut World, Entity, DVec3); 3] = [
        |world, player, to| move_entity(world, player, to, 0.0, 0.0),
        |world, player, to| teleport(world, player, to, TeleportCause::ChorusFruit),
        |world, entity, to| {
            let eye = eyes(to);
            world
                .resource_mut::<ActionQueue>()
                .push(PluginAction::Teleport {
                    entity,
                    position: (eye.x, eye.y, eye.z),
                });
        },
    ];
    for (way, teleport) in ways.into_iter().enumerate() {
        h.put(HOME);
        mounted(&mut h, pig);
        let player = h.player;
        teleport(h.world(), player, there);
        h.ticks(2);
        assert_eq!(mount_of(h.world(), player), None, "way {way}");
        assert!(h.feet().distance(there) < 1e-6, "way {way}");
    }
}

#[test]
fn a_rider_stands_up_when_its_mount_dies_or_is_gone() {
    let ends: [fn(&mut World, Entity); 2] = [
        |world, pig| world.get_mut::<Health>(pig).unwrap().current = 0.0,
        |world, pig| {
            world.despawn(pig);
        },
    ];
    for end in ends {
        let mut h = harness(Difficulty::Peaceful);
        let pig = saddled_pig(&mut h, PIG);
        let off = (id(&mut h, pig), SESSION as i64, Link::None, false);
        mounted(&mut h, pig);
        h.drain();
        end(h.world(), pig);
        h.tick();
        let player = h.player;
        assert_eq!(mount_of(h.world(), player), None);
        assert_beside(&mut h, PIG);
        assert_eq!(links(&h.drain()), [off]);
    }
}

#[test]
fn a_rider_that_dies_or_spectates_rides_no_more() {
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    let player = h.player;
    mounted(&mut h, pig);
    h.set_mode(GameMode::Spectator);
    h.tick();
    assert!(riders_of(h.world(), pig).is_empty());
    h.set_mode(GameMode::Survival);
    h.put(HOME);
    mounted(&mut h, pig);
    assert!(crate::entity::player_life::kill_player(h.world(), player));
    h.tick();
    assert_eq!(mount_of(h.world(), player), None);
    assert!(riders_of(h.world(), pig).is_empty());
}

#[test]
fn a_player_leaving_on_a_pig_is_saved_beside_it() {
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    mounted(&mut h, pig);
    let player = h.player;
    let (_, record) = crate::server::game::player_record(h.world(), player).unwrap();
    let feet = DVec3::from_array(record.position) - DVec3::Y * PLAYER_EYE_HEIGHT;
    assert!((feet.y - GROUND).abs() < 1e-6, "{feet}");
    assert!((feet - PIG).length() > 0.75, "{feet}");
    h.server.despawn_player(SESSION);
    h.tick();
    assert!(riders_of(h.world(), pig).is_empty());
}

/// A visitor mounts nothing and is offered no ride, and a rider made one gets
/// off.
#[test]
fn a_visitor_does_not_ride() {
    use crate::command::exec::PermissionLevel;
    use crate::server::game::client_packets::permissions::set_access;
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    mounted(&mut h, pig);
    let player = h.player;
    set_access(h.world(), player, PermissionLevel::Visitor.into());
    assert_eq!(mount_of(h.world(), player), None);
    assert!(riders_of(h.world(), pig).is_empty());
    h.put(HOME);
    h.tick();
    use_on(&mut h, pig);
    assert_eq!(mount_of(h.world(), player), None);
    set_access(h.world(), player, PermissionLevel::Member.into());
    h.tick();
    mounted(&mut h, pig);
}

/// A click mounts only what the server says it may.
#[test]
fn clicks_the_server_refuses_mount_nothing() {
    let mut h = harness(Difficulty::Peaceful);
    let player = h.player;
    let pig = saddled_pig(&mut h, PIG);
    let far = HOME + DVec3::Z * 9.0;
    h.put(far);
    use_on(&mut h, pig);
    assert_eq!(mount_of(h.world(), player), None, "out of reach");
    h.put(HOME);
    h.route(input(HOME, 0.0, &[Flag::Startsneaking, Flag::Sneaking]));
    use_on(&mut h, pig);
    assert_eq!(mount_of(h.world(), player), None, "sneaking");
    h.route(input(HOME, 0.0, &[Flag::Stopsneaking]));
    h.set_mode(GameMode::Spectator);
    use_on(&mut h, pig);
    assert_eq!(mount_of(h.world(), player), None, "spectating");
    h.set_mode(GameMode::Survival);
    let wild = adult_pig(&mut h, HOME + DVec3::X * 2.0);
    use_on(&mut h, wild);
    assert_eq!(mount_of(h.world(), player), None, "no saddle");
    let alex = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::Z, None);
    riding::mount(h.world(), alex.entity, pig, Boarding::Placed).unwrap();
    use_on(&mut h, pig);
    assert_eq!(riders_of(h.world(), pig), [alex.entity], "taken");
}

#[test]
fn the_ride_button_shows_while_the_player_looks_at_a_mount_in_reach() {
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    let pig_id = id(&mut h, pig) as u64;
    let text = |h: &mut Harness| match player_data(&h.drain(), ids::INTERACT_TEXT) {
        Some(DataItemEntryPayload::DataItemStringPayload(text)) => Some(text.value.to_string()),
        None => None,
        other => panic!("{other:?}"),
    };
    // However often a client says it, once a tick counts.
    for _ in 0..100 {
        interact(&mut h, Interact::Interactupdate, pig_id);
    }
    h.tick();
    assert_eq!(text(&mut h).as_deref(), Some("action.interact.ride.horse"));
    h.tick();
    assert_eq!(text(&mut h), None, "sent once");
    h.put(HOME + DVec3::Z * 9.0);
    h.tick();
    assert_eq!(text(&mut h).as_deref(), Some(""), "out of reach");
    h.put(HOME);
    h.tick();
    assert_eq!(text(&mut h).as_deref(), Some("action.interact.ride.horse"));
    interact(&mut h, Interact::Interactupdate, 0);
    h.tick();
    assert_eq!(text(&mut h).as_deref(), Some(""), "looking away");
}

/// Walls end a player's reach for a ride, or a pig in a closed pen would take
/// anyone inside.
#[test]
fn a_mount_in_a_closed_pen_is_out_of_reach() {
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    let cell = PIG.floor().as_ivec3();
    for x in -1..=1 {
        for y in 0..=2 {
            for z in -1..=1 {
                if (x, z) != (0, 0) || y == 2 {
                    h.set_block(cell + IVec3::new(x, y, z), *blocks::STONE);
                }
            }
        }
    }
    let player = h.player;
    use_on(&mut h, pig);
    assert_eq!(mount_of(h.world(), player), None);
    let pig_id = id(&mut h, pig) as u64;
    interact(&mut h, Interact::Interactupdate, pig_id);
    h.tick();
    assert_eq!(player_data(&h.drain(), ids::INTERACT_TEXT), None);
    // A doorway towards the player.
    h.set_block(cell + IVec3::X, *blocks::AIR);
    h.set_block(cell + IVec3::new(1, 1, 0), *blocks::AIR);
    mounted(&mut h, pig);
}

/// A rider's head can be above a ceiling its mount is under; it still cannot
/// climb onto a mount up there.
#[test]
fn a_ride_is_no_way_through_a_low_ceiling() {
    let mut h = harness(Difficulty::Peaceful);
    let below = saddled_pig(&mut h, PIG);
    let slab = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:smooth_stone_slab")
        .unwrap();
    let cell = PIG.floor().as_ivec3();
    for x in -2..=2 {
        for z in -2..=2 {
            h.set_block(cell + IVec3::new(x, 1, z), slab);
        }
    }
    let above = saddled_pig(&mut h, PIG + DVec3::new(1.4, 1.5, 0.0));
    let player = h.player;
    riding::mount(h.world(), player, below, Boarding::Placed).unwrap();
    h.tick();
    assert!(
        h.feet().y + PLAYER_EYE_HEIGHT > GROUND + 1.5,
        "eyes above it"
    );
    use_on(&mut h, above);
    assert_eq!(mount_of(h.world(), player), Some(below));
}

/// The player on a saddled pig `height` blocks above the ground, falling.
fn falling_ride(h: &mut Harness, height: f64) -> Entity {
    let pig = saddled_pig(h, PIG);
    mounted(h, pig);
    h.world().get_mut::<Position>(pig).unwrap().0.y += height;
    h.tick();
    assert_eq!(h.health(), 20.0);
    pig
}

/// Tick until `pig` is at most `height` above the ground, before it lands.
fn fall_to(h: &mut Harness, pig: Entity, height: f64) {
    for _ in 0..100 {
        if feet_of(h, pig).y <= GROUND + height {
            break;
        }
        h.tick();
    }
    let y = feet_of(h, pig).y;
    assert!(y > GROUND && y <= GROUND + height, "{y}");
}

#[test]
fn a_rider_lands_with_its_mount() {
    let mut h = harness(Difficulty::Easy);
    let pig = falling_ride(&mut h, 10.0);
    fall_to(&mut h, pig, 1.0);
    h.ticks(2);
    // 10 blocks, less the 3 safe ones (one more when a float rounds up).
    let health = h.health();
    assert!((12.0..=13.0).contains(&health), "{health}");
    let player = h.player;
    assert_eq!(mount_of(h.world(), player), Some(pig), "still riding");
}

/// Neither asking to get off just above the ground nor climbing onto a pig
/// that stands there ends a fall unhurt.
#[test]
fn leaving_a_falling_mount_does_not_end_the_fall() {
    for change in [false, true] {
        let mut h = harness(Difficulty::Easy);
        let other = saddled_pig(&mut h, PIG + DVec3::Z * 1.5);
        let pig = falling_ride(&mut h, 12.0);
        fall_to(&mut h, pig, 2.5);
        assert_eq!(h.health(), 20.0);
        let player = h.player;
        if change {
            mounted(&mut h, other);
        } else {
            interact(&mut h, Interact::Stopriding, 0);
            h.tick();
            assert_eq!(mount_of(h.world(), player), None);
        }
        let health = h.health();
        assert!((8.0..=15.0).contains(&health), "change {change}: {health}");
    }
}

/// High above the ground a rider that gets off falls the rest by itself, and
/// what it fell with the mount counts: there is no ground there to jump from.
#[test]
fn a_rider_that_gets_off_in_mid_air_falls_on() {
    for jump in [false, true] {
        let mut h = harness(Difficulty::Easy);
        let pig = falling_ride(&mut h, 14.0);
        fall_to(&mut h, pig, 9.0);
        interact(&mut h, Interact::Stopriding, 0);
        h.tick();
        let player = h.player;
        assert_eq!(mount_of(h.world(), player), None);
        let mut height = h.feet().y;
        assert!(height > GROUND + 6.0, "{height}");
        assert_eq!(h.health(), 20.0, "not landed yet");
        let controls = unastar_rules::movement::Controls {
            jump,
            ..Default::default()
        };
        for _ in 0..100 {
            let motion = h.world().get::<PlayerMotion>(player).unwrap();
            let mut body = motion.body;
            let input = h.predict(&mut body, &controls, 0);
            h.route(input);
            h.tick();
            let now = h.feet().y;
            assert!(now < height, "jump {jump}: up from {height} to {now}");
            height = now;
            if height <= GROUND + 1e-6 {
                break;
            }
        }
        // 14 blocks and the half pig it stood up by.
        let health = h.health();
        assert!((7.0..=10.0).contains(&health), "jump {jump}: {health}");
    }
}

/// Sitting down on a mount at the last moment lands the player there, and its
/// hits of the same tick are no longer from a fall.
#[test]
fn mounting_ends_a_fall_by_landing() {
    let mut h = harness(Difficulty::Easy);
    let pig = saddled_pig(&mut h, PIG);
    h.put(PIG + DVec3::new(1.2, 12.0, 0.0));
    for _ in 0..100 {
        if h.feet().y <= GROUND + 2.5 {
            break;
        }
        h.idle();
    }
    assert!(h.feet().y > GROUND, "still falling");
    assert_eq!(h.health(), 20.0);
    mounted(&mut h, pig);
    let health = h.health();
    assert!((8.0..=15.0).contains(&health), "{health}");

    let player = h.player;
    interact(&mut h, Interact::Stopriding, 0);
    h.tick();
    let world = h.world();
    let tick = world
        .resource::<crate::ecs::resources::TickCounter>()
        .current;
    world
        .get_mut::<crate::entity::player_life::environment::PlayerFall>(player)
        .unwrap()
        .fall
        .distance = 10.0;
    let mut start = world.get_mut::<InputStart>(player).unwrap();
    start.tick = tick;
    start.swing.falling = true;
    riding::mount(world, player, pig, Boarding::Asked).unwrap();
    assert!(!Swing::for_attack(world, player).unwrap().falling);
}

/// The moves plugins are told of: `(from, to)` of the player's eyes.
fn told_moves(h: &mut Harness) -> Vec<(DVec3, DVec3)> {
    let player = h.player;
    h.world()
        .resource_mut::<EventBuffer>()
        .drain()
        .into_iter()
        .filter_map(|event| match event {
            ServerEvent::PlayerMove { entity, from, to } if entity == player => {
                Some((from.into(), to.into()))
            }
            _ => None,
        })
        .collect()
}

/// A plugin that guards a region sees a rider enter it: every move of a ride,
/// from the click to the step off, without a gap.
#[test]
fn plugins_hear_of_every_move_of_a_ride() {
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    hold_carrot(&mut h);
    let start = eyes(h.feet());
    told_moves(&mut h);
    mounted(&mut h, pig);
    h.ticks(40);
    interact(&mut h, Interact::Stopriding, 0);
    h.tick();
    let moves = told_moves(&mut h);
    assert!(moves.len() > 30, "{}", moves.len());
    let mut at = start;
    for (from, to) in moves {
        assert!(from.distance(at) < 0.05, "a gap from {at} to {from}");
        at = to;
    }
    assert!(at.distance(start) > 4.0, "{at}");
    assert!(at.distance(eyes(h.feet())) < 1e-6);
}

/// The server's own copy of the player follows the ride: a dead rider's next
/// input does not throw its body back to where it mounted.
#[test]
fn a_rider_that_died_on_the_way_lies_where_it_died() {
    let mut h = harness(Difficulty::Peaceful);
    let pig = saddled_pig(&mut h, PIG);
    hold_carrot(&mut h);
    mounted(&mut h, pig);
    h.ticks(60);
    let player = h.player;
    assert!(crate::entity::player_life::kill_player(h.world(), player));
    h.tick();
    let died = h.feet();
    assert!(died.distance(HOME) > 4.0, "{died}");
    h.route(input(died, 0.0, &[]));
    h.tick();
    assert!(h.feet().distance(died) < 1.0, "{} from {died}", h.feet());
}
