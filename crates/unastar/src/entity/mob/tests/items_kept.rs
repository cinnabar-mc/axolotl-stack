//! Blocks and items that mobs take are in one place at a time, also when two
//! mobs want the same one in a tick and when a mob is saved in between
//! (`docs/research/item-conservation-audit.md`).

use glam::{DVec3, IVec3};

use super::facets::{SURFACE, block, floor};
use crate::entity::components::GameMode;
use crate::entity::mob::ai::admire::OwesTrade;
use crate::entity::mob::ai::carry::{CarryWork, carried, finish};
use crate::entity::mob::gear::PendingEquip;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::server::game::world_stack;
use crate::world::chunk::blocks::AIR;
use crate::world::rules::Difficulty;

const ENDERMAN: &str = "minecraft:enderman";

/// All mobs of a tick choose before anything they ask for is done, so two can
/// ask for one block or one place: only the first gets it. A mob that was
/// killed meanwhile already dropped what it had and takes nothing more.
#[test]
fn endermen_that_chose_the_same_block_do_not_both_get_it() {
    let mut a = floor(301, Difficulty::Normal, GameMode::Creative);
    let (here, there) = (IVec3::new(4, 64, 4), IVec3::new(8, 64, 4));
    let (sand, gravel) = (block("minecraft:sand"), block("minecraft:gravel"));
    a.set_block(here, "minecraft:sand");
    a.set_block(there, "minecraft:gravel");
    let first = a.adult(ENDERMAN, DVec3::new(2.5, SURFACE, 4.5));
    let second = a.adult(ENDERMAN, DVec3::new(6.5, SURFACE, 4.5));
    let world = a.world();
    finish(world, first, CarryWork::Take(here, sand));
    finish(world, second, CarryWork::Take(here, sand));
    assert_eq!(carried(world, first), Some(sand));
    assert_eq!(carried(world, second), None);

    finish(world, second, CarryWork::Take(there, gravel));
    finish(world, first, CarryWork::Place(here));
    finish(world, second, CarryWork::Place(here));
    assert_eq!(world.block_at(here), Some(sand));
    assert_eq!(carried(world, first), None);
    assert_eq!(carried(world, second), Some(gravel));

    world.entity_mut(first).insert(Dead);
    finish(world, first, CarryWork::Take(here, sand));
    assert_eq!(world.block_at(here), Some(sand));
    assert_eq!(world.block_at(there), Some(*AIR));
}

/// A cactus an enderman carries is set on sand, not on stone, where it could not
/// stay.
#[test]
fn an_enderman_keeps_what_could_not_stay_where_it_would_set_it() {
    let mut a = floor(303, Difficulty::Normal, GameMode::Creative);
    let (from, stone, sand) = (
        IVec3::new(4, 64, 4),
        IVec3::new(6, 65, 4),
        IVec3::new(8, 65, 4),
    );
    let cactus = block("minecraft:cactus");
    a.set_block(from, "minecraft:cactus");
    a.set_block(stone - IVec3::Y, "minecraft:stone");
    a.set_block(sand - IVec3::Y, "minecraft:sand");
    let enderman = a.adult(ENDERMAN, DVec3::new(2.5, SURFACE, 4.5));
    let world = a.world();
    finish(world, enderman, CarryWork::Take(from, cactus));
    finish(world, enderman, CarryWork::Place(stone));
    assert_eq!(world.block_at(stone), Some(*AIR));
    assert_eq!(carried(world, enderman), Some(cactus));
    finish(world, enderman, CarryWork::Place(sand));
    assert_eq!(world.block_at(sand), Some(cactus));
    assert_eq!(carried(world, enderman), None);
}

/// An item taken from the ground waits a tick before the mob puts it on, and a
/// piglin that put gold away pays a tick later. A save in between lost both.
#[test]
fn what_a_mob_has_between_its_hands_is_saved_with_it() {
    let mut a = floor(302, Difficulty::Normal, GameMode::Creative);
    let feet = DVec3::new(4.5, SURFACE, 4.5);
    let zombie = a.adult("minecraft:zombie", feet);
    let piglin = a.adult("minecraft:piglin", feet);
    let world = a.world();
    let sword = world_stack(world, "minecraft:diamond_sword", 1).unwrap();
    world.entity_mut(zombie).insert(PendingEquip(sword.clone()));
    world.entity_mut(piglin).insert(OwesTrade);
    let [zombie, piglin] = [zombie, piglin].map(|mob| {
        let record = encode_for_tests(world, mob);
        world.despawn(mob);
        restore_mob(world, &record).unwrap()
    });
    assert_eq!(
        world.get::<PendingEquip>(zombie),
        Some(&PendingEquip(sword))
    );
    assert!(world.get::<OwesTrade>(zombie).is_none());
    assert!(world.get::<OwesTrade>(piglin).is_some());
    assert!(world.get::<PendingEquip>(piglin).is_none());
}
