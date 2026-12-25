//! Eyes in frames, against two recorded clicks on BDS 1.26.51.

use jolyne::valentine::McpePacketData;

use super::*;
use crate::dimension::tests::{Joined, join, server, succeed};
use crate::dimension::within;
use crate::entity::components::MainInventory;
use crate::item::test_support::stack;
use crate::server::GameServer;
use crate::server::game::block_use;

/// Our platform is this far over BDS's flat world.
const UP: IVec3 = IVec3::new(0, 80, 0);

fn cell(place: &serde_json::Value) -> IVec3 {
    let at = |axis: usize| place[axis].as_i64().unwrap() as i32;
    IVec3::new(at(0), at(1), at(2)) + UP
}

fn framed(world: &World, facing: Horizontal, filled: bool) -> u32 {
    let entry = world.registry().get(BlockId::END_PORTAL_FRAME.0).unwrap();
    entry
        .with_state_value(
            entry.default_state_id,
            FACING,
            StateValue::Str(facing.cardinal()),
        )
        .and_then(|state| entry.with_state_value(state, EYE, StateValue::Byte(u8::from(filled))))
        .unwrap()
}

/// A survival player with `held` in hand on a platform with eleven full frames
/// and an empty one at `last`.
fn room(middle: IVec3, last: IVec3, inwards: bool, held: &str) -> (GameServer, Joined) {
    let mut server = server();
    let player = join(&mut server, 1, Dimension::Overworld);
    succeed(
        &mut server,
        Dimension::Overworld,
        "gamemode survival Player1",
    );
    let entity = player.actor.entity();
    within(server.ecs.world_mut(), Dimension::Overworld, |world| {
        for (at, wanted) in ring(middle) {
            let facing = if inwards { wanted } else { wanted.opposite() };
            let state = framed(world, facing, at != last);
            set_block(world, at, state, false);
        }
        let mut inventory = world.get_mut::<MainInventory>(entity).unwrap();
        inventory.0.set_item(0, stack(held, 2)).unwrap();
    });
    (server, player)
}

fn click(server: &mut GameServer, player: &Joined, at: IVec3) -> Option<bool> {
    let entity = player.actor.entity();
    within(server.ecs.world_mut(), Dimension::Overworld, |world| {
        block_use::used(world, entity, at)
    })
    .unwrap()
}

fn portals(server: &mut GameServer, middle: IVec3) -> usize {
    within(server.ecs.world_mut(), Dimension::Overworld, |world| {
        inside(middle).filter(|at| is_portal(world, *at)).count()
    })
    .unwrap()
}

/// The last eye of a ring that faces its middle opens nine blocks in the same
/// tick; one of a ring that faces outwards only goes in. The sounds and what is
/// left in the hand are the recorded ones.
#[test]
fn the_last_eye_does_what_it_did_on_bds() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-last-eye.json")).unwrap();
    let clicks = recorded["end_portal"].as_array().unwrap();
    assert_eq!(clicks.len(), 2);
    let middle = IVec3::new(2, -60, 2) + UP;
    for (recorded, inwards) in clicks.iter().zip([true, false]) {
        let last = cell(&recorded["positions"]["last_frame"]);
        let (mut server, mut player) = room(middle, last, inwards, "minecraft:ender_eye");
        player.drain();
        assert_eq!(click(&mut server, &player, last), Some(false));
        let opened = if inwards { 9 } else { 0 };
        assert_eq!(portals(&mut server, middle), opened);
        let sounds: Vec<(String, [f64; 3], i32)> = player
            .drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(sound) => {
                    let at = &sound.position;
                    let at = [at.x, at.y, at.z].map(f64::from);
                    Some((sound.sound_event.to_string(), at, sound.data))
                }
                _ => None,
            })
            .collect();
        let expected: Vec<(String, [f64; 3], i32)> = recorded["sounds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sound| {
                let up = UP.as_dvec3().to_array();
                let at = std::array::from_fn(|axis| {
                    sound["position"][axis].as_f64().unwrap() + up[axis]
                });
                let name = sound["sound"].as_str().unwrap().to_owned();
                (name, at, sound["data"].as_i64().unwrap() as i32)
            })
            .collect();
        assert_eq!(sounds, expected, "inwards: {inwards}");
        let hand = server
            .ecs
            .world()
            .get::<MainInventory>(player.actor.entity())
            .unwrap();
        let left = hand.0.item(0).unwrap().count;
        assert_eq!(u64::from(left), recorded["held_after"][1].as_u64().unwrap());
        // A full frame takes no other.
        assert_eq!(click(&mut server, &player, last), None);
        assert_eq!(portals(&mut server, middle), opened);
    }
}

/// Nothing but an eye goes into a frame, and a frame that goes takes the portal
/// with it.
#[test]
fn a_ring_wants_eyes_and_all_its_frames() {
    let middle = IVec3::new(4, 20, 4);
    let last = middle + IVec3::Z * 2;
    let (mut server, player) = room(middle, last, true, "minecraft:ender_pearl");
    click(&mut server, &player, last);
    assert_eq!(portals(&mut server, middle), 0, "a pearl is no eye");

    let (mut server, player) = room(middle, last, true, "minecraft:ender_eye");
    click(&mut server, &player, last);
    assert_eq!(portals(&mut server, middle), 9);
    server.tick();
    assert_eq!(portals(&mut server, middle), 9, "it stays");
    remove(&mut server, middle + IVec3::new(-2, 0, 1), IVec3::ZERO);
    server.tick();
    assert_eq!(portals(&mut server, middle), 0);
}

/// Several frames that go in one tick, on one side or on two, take the portal
/// with them too.
#[test]
fn a_portal_does_not_outlive_two_frames_lost_at_once() {
    let middle = IVec3::new(4, 20, 4);
    let last = middle + IVec3::Z * 2;
    let (west, east) = (IVec3::new(-2, 0, -1), IVec3::new(2, 0, 1));
    let whole_side = [(west, IVec3::Z * 2)];
    let two_sides = [(west, IVec3::ZERO), (east, IVec3::ZERO)];
    for lost in [&whole_side[..], &two_sides[..]] {
        let (mut server, player) = room(middle, last, true, "minecraft:ender_eye");
        click(&mut server, &player, last);
        server.tick();
        assert_eq!(portals(&mut server, middle), 9);
        for &(from, more) in lost {
            remove(&mut server, middle + from, more);
        }
        server.tick();
        assert_eq!(portals(&mut server, middle), 0, "{lost:?}");
    }
}

/// Takes away the blocks from `at` to `more` beyond it.
fn remove(server: &mut GameServer, at: IVec3, more: IVec3) {
    let [from, to] = [at, at + more].map(|at| format!("{} {} {}", at.x, at.y, at.z));
    succeed(
        server,
        Dimension::Overworld,
        &format!("fill {from} {to} air"),
    );
}
