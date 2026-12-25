//! Eyes of ender (`entity::projectile::eye`).

use jolyne::valentine::McpePacketData;

use super::*;
use crate::entity::components::{GameMode, ItemEntityStack, MainInventory};
use crate::entity::projectile::eye::Strongholds;
use crate::item::test_support::stack;
use crate::server::game::capture_replay::FEET;
use crate::world::ecs::world_to_chunk_coords;

const EYE: &str = "minecraft:ender_eye";
const SIGNAL: &str = "minecraft:eye_of_ender_signal";

/// An eye is used up, rises over its thrower and is gone after its flight.
#[test]
fn a_thrown_eye_rises_and_ends() {
    let mut h = server();
    let player = h.player;
    let sent = use_item(&mut h, stack(EYE, 3));
    let eye = &added(&sent, SIGNAL)[0];
    assert!(eye.attributes_list.is_empty());
    assert!(sounds(&sent).iter().any(|(name, ..)| name == "throw"));
    let left = |h: &mut Replay| {
        let inventory = h.world().get::<MainInventory>(player).unwrap();
        inventory.0.item(0).unwrap().count
    };
    assert_eq!(left(&mut h), 2);
    let signal = actors(&mut h, SIGNAL)[0];
    let mut height = h.world().get::<Position>(signal).unwrap().0.y;
    for _ in 0..60 {
        h.tick();
        let at = h.world().get::<Position>(signal).unwrap().0;
        assert!(at.y >= height, "it only rises on its way up");
        assert!((at.x - FEET.x).abs() < 1.0e-9 && (at.z - FEET.z).abs() < 1.0e-9);
        height = at.y;
    }
    assert!(height > FEET.y + 3.0, "{height}");
    for _ in 0..30 {
        h.tick();
    }
    assert!(actors(&mut h, SIGNAL).is_empty());
}

/// With a stronghold far to the east, an eye flies east and up, 12 blocks along
/// at most.
#[test]
fn an_eye_points_to_the_nearest_stronghold() {
    let mut h = server();
    let feet = FEET.floor().as_ivec3();
    let from = world_to_chunk_coords(feet.x, feet.z);
    let strongholds = Strongholds::knowing(from, (from.0 + 1000, from.1));
    h.world().insert_resource(strongholds);
    use_item(&mut h, stack(EYE, 1));
    let signal = actors(&mut h, SIGNAL)[0];
    for _ in 0..30 {
        h.tick();
    }
    let at = h.world().get::<Position>(signal).unwrap().0;
    let along = at.x - FEET.x;
    assert!((6.0..13.0).contains(&along), "{along}");
    assert!((at.z - FEET.z).abs() < 0.5, "{}", at.z - FEET.z);
    assert!(at.y > FEET.y + 2.0, "{}", at.y);
}

/// Every eye either drops as an item or shatters, most of them drop.
#[test]
fn eyes_drop_or_shatter() {
    let mut h = server();
    let player = h.player;
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    h.put(0, stack(EYE, 1));
    for _ in 0..60 {
        use_held(&mut h);
    }
    let mut shattered = 0;
    let mut dropped = 0;
    for _ in 0..100 {
        h.tick();
        shattered += h
            .drain()
            .iter()
            .filter(|p| matches!(p, McpePacketData::LevelEventPacket(e) if e.event_id == 2003))
            .count();
        // Taken away as they appear, before anyone picks them up.
        let world = h.world();
        let items: Vec<(Entity, u8)> = world
            .query::<(Entity, &ItemEntityStack)>()
            .iter(world)
            .map(|(item, stack)| (item, stack.0.count))
            .collect();
        for (item, count) in items {
            dropped += usize::from(count);
            world.despawn(item);
        }
    }
    assert!(actors(&mut h, SIGNAL).is_empty());
    assert_eq!(shattered + dropped, 60);
    // One in five: 12 of 60, 3.1 the standard deviation.
    assert!((1..=25).contains(&shattered), "{shattered}");
}
