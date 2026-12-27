//! Players on happy ghasts, from the client's packets: the keys push it through
//! the air at its own speed, up to four ride, and they get off onto its top.

use super::*;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::components::FloatWanderGoal;
use crate::entity::mob::components::interact::RowSlot;
use crate::entity::mob::gear::body::put_on;

/// The fastest it flies, in blocks a tick: the push 0.016 over what the air
/// takes, 1 - 0.91.
const PACE: f64 = 0.016 / 0.09;
/// Above the ground, out of the way of everything.
pub(super) const ALOFT: DVec3 = DVec3::new(HOME.x, GROUND + 12.0, HOME.z);

/// Room to fly: 47 blocks around the player.
pub(super) fn sky() -> Harness {
    harness_sized(Difficulty::Peaceful, 3, 3)
}

/// A harnessed happy ghast at `feet` that only goes where it is driven.
pub(super) fn harnessed(h: &mut Harness, feet: DVec3) -> Entity {
    let reference = "minecraft:happy_ghast<minecraft:spawn_adult>";
    let reference = reference.parse().unwrap();
    let world = h.world();
    let ghast = spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned).unwrap();
    let harness = world_stack(world, "minecraft:white_harness", 1).unwrap();
    assert!(put_on(world, ghast, RowSlot::Body, harness));
    let kind = world.get::<MobKind>(ghast).unwrap();
    let event = kind.0.events.event("minecraft:on_harnessed").unwrap();
    fire_event(world, ghast, &event, None).unwrap();
    apply_pending_definitions(world);
    world.entity_mut(ghast).remove::<FloatWanderGoal>();
    h.ticks(2);
    h.drain();
    ghast
}

pub(super) fn board(h: &mut Harness, rider: Entity, ghast: Entity) {
    riding::mount(h.world(), rider, ghast, Boarding::Asked).unwrap();
}

/// One input with the keys `(left, ahead)` held, looking to +z and down by
/// `pitch` degrees.
pub(super) fn keys((left, ahead): (f32, f32), pitch: f32, flags: &[Flag]) -> PlayerAuthInputPacket {
    PlayerAuthInputPacket {
        move_vector: Vec2 { x: left, y: ahead },
        player_rotation: Vec2 { x: pitch, y: 0.0 },
        ..input(HOME, 0.0, flags)
    }
}

/// Send `packet` once a tick for `ticks` ticks; how far the last one moved it.
fn fly(h: &mut Harness, ghast: Entity, packet: &PlayerAuthInputPacket, ticks: u32) -> DVec3 {
    let mut moved = DVec3::ZERO;
    for _ in 0..ticks {
        let before = feet_of(h, ghast);
        h.route(packet.clone());
        h.tick();
        moved = feet_of(h, ghast) - before;
    }
    moved
}

fn shows(h: &mut Harness, mob: Entity, flag: u32) -> bool {
    let flags = h.world().get::<ActorFlags>(mob).unwrap();
    flags.get(flag).unwrap()
}

/// `player_ride_tamed`, `free_camera_controlled`, `vertical_movement_action`,
/// `flying_speed`: ahead along the view, half as fast backwards, level to the
/// sides, and up with the jump key at half the speed.
#[test]
fn the_keys_fly_a_happy_ghast_in_three_dimensions() {
    let mut h = sky();
    let player = h.player;
    let ghast = harnessed(&mut h, ALOFT);
    assert!(!shows(
        &mut h,
        ghast,
        actor_flags::WASD_FREE_CAMERA_CONTROLLED
    ));
    board(&mut h, player, ghast);
    h.tick();
    assert!(shows(
        &mut h,
        ghast,
        actor_flags::WASD_FREE_CAMERA_CONTROLLED
    ));
    assert!(!shows(&mut h, ghast, actor_flags::WASD_CONTROLLED));
    let jump = [Flag::JumpDown];
    for (packet, wanted) in [
        (keys((0.0, 1.0), 0.0, &[]), DVec3::Z),
        (keys((0.0, -1.0), 0.0, &[]), DVec3::NEG_Z * 0.5),
        (keys((1.0, 0.0), 0.0, &[]), DVec3::X),
        (keys((0.0, 0.0), 0.0, &jump), DVec3::Y * 0.5),
        (keys((0.0, 1.0), 90.0, &[]), DVec3::NEG_Y),
        (keys((0.0, 0.0), 0.0, &[]), DVec3::ZERO),
    ] {
        // Long enough to forget the keys before.
        let moved = fly(&mut h, ghast, &packet, 60);
        assert!(moved.distance(wanted * PACE) < 2.0e-3, "{wanted}: {moved}");
    }
}

/// Speed and height are the server's: endless keys, five inputs a tick, flags
/// and a position far away gain nothing.
#[test]
fn a_lying_client_flies_its_happy_ghast_no_faster() {
    let mut h = sky();
    let player = h.player;
    let ghast = harnessed(&mut h, ALOFT);
    board(&mut h, player, ghast);
    let lies = [
        Flag::StartFlying,
        Flag::StartSprinting,
        Flag::IsInClientPredictedVehicle,
    ];
    for _ in 0..60 {
        let before = feet_of(&mut h, ghast);
        let lie = PlayerAuthInputPacket {
            move_vector: Vec2 { x: 1e30, y: 1e30 },
            ..input(before + DVec3::splat(40.0), 0.0, &lies)
        };
        for _ in 0..5 {
            h.route(lie.clone());
        }
        h.tick();
        let moved = feet_of(&mut h, ghast) - before;
        assert!(moved.length() <= PACE + 1.0e-6, "{moved}");
        assert!(moved.y.abs() < 1.0e-6, "{moved}");
    }
}

/// `rideable`: four players sit around the middle, the first ahead, and only
/// the first drives. There is no fifth seat. `dismount_mode` `on_top_center`:
/// who gets off stands on top, and the happy ghast stands still under them,
/// until the next one drives it off again.
#[test]
fn four_players_ride_and_get_off_onto_the_top() {
    let mut h = sky();
    let ghast = harnessed(&mut h, ALOFT);
    let steve = h.player;
    let others = [("Alex", 1), ("Bo", 2), ("Cy", 3), ("Dee", 4)].map(|(name, beside)| {
        let at = HOME + DVec3::X * beside as f64;
        join(&mut h.server, VIEWER + beside, name, at, None)
    });
    board(&mut h, steve, ghast);
    for rider in &others[..3] {
        board(&mut h, rider.entity, ghast);
    }
    let fifth = others[3].entity;
    assert!(riding::mount(h.world(), fifth, ghast, Boarding::Asked).is_err());
    h.tick();
    let feet = feet_of(&mut h, ghast);
    let seats = [(0.0, 1.7), (-1.7, 0.0), (0.0, -1.7), (1.7, 0.0)];
    let riders = [steve, others[0].entity, others[1].entity, others[2].entity];
    assert_eq!(riders_of(h.world(), ghast), riders);
    for (rider, (x, z)) in riders.into_iter().zip(seats) {
        let at = feet_of(&mut h, rider) - feet;
        assert!(
            (at.x - x).abs() < 1.0e-3 && (at.z - z).abs() < 1.0e-3,
            "{at}"
        );
    }

    riding::dismount(h.world(), steve, riding::Leave::Asked);
    let eye = feet_of(&mut h, steve);
    let top = feet_of(&mut h, ghast) + DVec3::Y * 4.0;
    assert!(
        eye.distance(top + DVec3::Y * PLAYER_EYE_HEIGHT) < 1.0e-3,
        "{eye}"
    );
    h.ticks(3);
    assert!(shows(&mut h, ghast, actor_flags::COLLIDABLE));
    assert!(shows(&mut h, ghast, actor_flags::BODY_ROTATION_BLOCKED));
}

/// A player that gets off in the air stands on the top (BDS 1.26.51, `on_happy_ghast`):
/// the server's copy and its client agree, and a fall from there hurts like any other.
#[test]
fn getting_off_in_the_air_leaves_a_player_on_the_top() {
    let mut h = sky();
    let player = h.player;
    let ghast = harnessed(&mut h, ALOFT);
    board(&mut h, player, ghast);
    h.tick();
    interact(&mut h, Interact::StopRiding, 0);
    h.tick();
    assert_eq!(mount_of(h.world(), player), None);
    h.drain();
    for _ in 0..40 {
        h.idle();
        let top = feet_of(&mut h, ghast).y + 4.0;
        assert!((h.feet().y - top).abs() < 0.01, "{} on {top}", h.feet());
    }
    assert!(corrections(h.drain()).is_empty());
    assert_eq!(h.health(), 20.0);
    // The happy ghast is gone, and with it the ground.
    h.world().despawn(ghast);
    for _ in 0..100 {
        h.idle();
        if h.feet().y <= GROUND + 1.0e-6 {
            break;
        }
    }
    h.idle();
    assert!(h.health() < 15.0, "{}", h.health());
}

/// Who leaves the game on a happy ghast, in a seat or on its top, comes back
/// on the ground below, or over lava where it got on, if that is near.
#[test]
fn a_player_leaving_in_the_air_is_saved_on_the_ground() {
    let saved = |h: &mut Harness| {
        let player = h.player;
        let (_, record) = crate::server::game::player_record(h.world(), player).unwrap();
        DVec3::from_array(record.position) - DVec3::Y * PLAYER_EYE_HEIGHT
    };
    let mut h = sky();
    let player = h.player;
    h.put(HOME);
    h.idle();
    h.idle();
    let home = h.feet();
    let ghast = harnessed(&mut h, ALOFT + DVec3::X * 3.0);
    board(&mut h, player, ghast);
    h.tick();
    let below = saved(&mut h);
    let under = feet_of(&mut h, ghast).with_y(GROUND);
    assert!(below.distance(under) < 1.0e-3, "{below}");

    let cell = under.floor().as_ivec3();
    h.set_block(cell, blocks::get_block_id("minecraft:lava"));
    let kept = saved(&mut h);
    assert!(kept.distance(home) < 1.0e-3, "{kept}");
    // Too far from there, that would be a teleport: beside the mount.
    let high = under + DVec3::Y * 80.0;
    h.world().get_mut::<Position>(ghast).unwrap().0 = high;
    h.tick();
    let far = saved(&mut h);
    let mount = feet_of(&mut h, ghast);
    assert!(mount.y > GROUND + 70.0, "{mount}");
    assert!(far.distance(mount) < 8.0, "{far} beside {mount}");
    h.world().get_mut::<Position>(ghast).unwrap().0 = under + DVec3::Y * 12.0;
    h.tick();
    h.set_block(cell, blocks::get_block_id("minecraft:air"));

    interact(&mut h, Interact::StopRiding, 0);
    h.tick();
    h.idle();
    let standing = saved(&mut h);
    assert!((standing.y - GROUND).abs() < 1.0e-3, "{standing}");
}
