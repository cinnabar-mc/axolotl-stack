//! What ends dropped items and orbs (`entity::loose_harm`), and orbs in water.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use zuri_nbt::{NBTTag, tag};

use super::facets::{Arena, SURFACE, arena, block, floor};
use crate::block_entity::item_to_nbt;
use crate::entity::components::{DespawnTimer, GameMode, Position, Velocity};
use crate::entity::item_drop::spawn_item_drop;
use crate::entity::loose_harm::{Harm, hurt};
use crate::entity::xp_orb::spawn_orb;
use crate::item::ItemStack;
use crate::item::enchant::with_item_tag;
use crate::item::test_support::stack;
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::respawn_anchor::anchor_blast;
use crate::world::rules::Difficulty;
use crate::world::weather::lightning;

const CELL: IVec3 = IVec3::new(0, 64, 0);
const IN_CELL: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// More health than anything loose has.
const PLENTY: f32 = 100.0;

fn room(seed: u64) -> Arena {
    floor(seed, Difficulty::Normal, GameMode::Creative)
}

fn lay(a: &mut Arena, stack: ItemStack, at: DVec3) -> Entity {
    let world = a.world();
    let item = spawn_item_drop(world, at, stack, None).expect("an item");
    world.get_mut::<Velocity>(item).unwrap().0 = DVec3::ZERO;
    item
}

fn orb(a: &mut Arena, at: DVec3) -> Entity {
    let world = a.world();
    let orb = spawn_orb(world, at, 3);
    world.get_mut::<Velocity>(orb).unwrap().0 = DVec3::ZERO;
    orb
}

fn there(a: &mut Arena, actor: Entity) -> bool {
    a.world().get_entity(actor).is_ok()
}

/// Lava ends a diamond and an orb in two ticks and is heard to; netherite stays,
/// as it did on BDS 1.26.51 (`bds-1.26.51-motion.json`: 100 ticks).
#[test]
fn lava_destroys_items_and_orbs_but_not_netherite() {
    let mut a = room(701);
    a.set_block(CELL, "minecraft:lava");
    let diamond = lay(&mut a, stack("minecraft:diamond", 5), IN_CELL);
    let scrap = lay(&mut a, stack("minecraft:netherite_scrap", 1), IN_CELL);
    let orb = orb(&mut a, IN_CELL);
    a.packets();
    a.ticks(1);
    assert!(there(&mut a, diamond) && there(&mut a, orb));
    a.ticks(1);
    assert!(!there(&mut a, diamond), "the diamond is still there");
    assert!(!there(&mut a, orb), "the orb is still there");
    let fizzed = a.packets().iter().any(|packet| {
        matches!(packet, McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "fizz")
    });
    assert!(fizzed);
    a.ticks(18);
    assert!(there(&mut a, scrap), "the netherite burnt");
}

/// Fire and a cactus take five ticks, soul fire three.
#[test]
fn fire_and_cacti_destroy_items() {
    // Beside the cactus, whose collision box is a sixteenth in.
    let beside = DVec3::new(1.07, SURFACE, 0.5);
    for (seed, name, at, ticks) in [
        (702, "minecraft:fire", IN_CELL, 5),
        (703, "minecraft:soul_fire", IN_CELL, 3),
        (704, "minecraft:cactus", beside, 5),
    ] {
        let mut a = room(seed);
        a.set_block(CELL, name);
        let dirt = lay(&mut a, stack("minecraft:dirt", 1), at);
        let away = lay(&mut a, stack("minecraft:dirt", 1), at + DVec3::X * 3.0);
        a.ticks(ticks - 1);
        assert!(there(&mut a, dirt), "{name}: gone too soon");
        a.ticks(1);
        assert!(!there(&mut a, dirt), "{name}: still there");
        assert!(there(&mut a, away), "{name}: hurts from afar");
    }
}

/// An explosion ends items and orbs, not the nether star, whose `explodable` is
/// off in BDS's item table, nor what is out of its reach.
#[test]
fn an_explosion_destroys_all_but_the_nether_star() {
    let mut a = room(705);
    let near = IN_CELL + DVec3::X * 2.0;
    let diamond = lay(&mut a, stack("minecraft:diamond", 5), near);
    let star = lay(&mut a, stack("minecraft:nether_star", 1), near);
    let orb = orb(&mut a, near);
    let far = lay(
        &mut a,
        stack("minecraft:dirt", 1),
        IN_CELL - DVec3::X * 14.0,
    );
    let blast = Blast {
        breaks_blocks: false,
        causes_fire: false,
        ..anchor_blast(CELL)
    };
    explode(a.world(), &blast);
    assert!(!there(&mut a, diamond));
    assert!(!there(&mut a, orb));
    assert!(there(&mut a, star), "the star is gone");
    assert!(there(&mut a, far));
    let pushed = a.world().get::<Velocity>(star).unwrap().0;
    assert!(pushed.x > 0.0, "{pushed}");
}

/// A bolt ends the items around it, not what the mob it kills drops.
#[test]
fn lightning_destroys_what_lies_there() {
    let mut a = room(706);
    let diamond = lay(&mut a, stack("minecraft:diamond", 1), IN_CELL);
    let orb = orb(&mut a, IN_CELL);
    let far = lay(&mut a, stack("minecraft:dirt", 1), IN_CELL + DVec3::X * 6.0);
    lightning::summon(a.world(), IN_CELL);
    assert!(!there(&mut a, diamond) && !there(&mut a, orb));
    assert!(there(&mut a, far));
}

/// A shulker box spills what it holds, once.
#[test]
fn a_destroyed_shulker_box_spills_its_contents() {
    let mut a = room(707);
    let held = [("minecraft:diamond", 3), ("minecraft:dirt", 64)]
        .into_iter()
        .map(|(name, count)| NBTTag::Compound(item_to_nbt(&stack(name, count))))
        .collect();
    let user = HashMap::from([("Items".to_owned(), NBTTag::List(tag::List(held)))]);
    let full = with_item_tag(&stack("minecraft:lime_shulker_box", 1), tag::Compound(user));
    let lies = lay(&mut a, full, IN_CELL);
    assert!(hurt(a.world(), lies, PLENTY, Harm::Other));
    assert!(!hurt(a.world(), lies, PLENTY, Harm::Other), "twice");
    let mut drops = a.take_drops();
    drops.sort();
    assert_eq!(
        drops,
        [
            ("minecraft:diamond".to_owned(), 3),
            ("minecraft:dirt".to_owned(), 64)
        ]
    );
}

/// `shouldDespawn` of BDS's item table is off for the nether star alone.
#[test]
fn a_nether_star_never_despawns() {
    let mut a = room(708);
    let star = lay(&mut a, stack("minecraft:nether_star", 1), IN_CELL);
    let dirt = lay(&mut a, stack("minecraft:dirt", 1), IN_CELL);
    for item in [star, dirt] {
        let mut timer = a.world().get_mut::<DespawnTimer>(item).unwrap();
        timer.ticks_remaining = 2;
    }
    a.ticks(4);
    assert!(there(&mut a, star));
    assert!(!there(&mut a, dirt));
}

/// `buoyant` of the experience orb: it rises to the surface and bobs there, in
/// the uppermost block of water.
#[test]
fn an_orb_floats_up_in_water() {
    let water = block("minecraft:water");
    let mut a = arena(709, Difficulty::Normal, GameMode::Creative, move |pos| {
        let pool = pos.x.abs() <= 6 && pos.z.abs() <= 6 && (64..=66).contains(&pos.y);
        pool.then_some(water)
    });
    a.move_player(DVec3::new(-14.5, 70.0, -14.5));
    let orb = orb(&mut a, IN_CELL + DVec3::Y * 0.5);
    a.ticks(150);
    for _ in 0..40 {
        a.ticks(1);
        let feet = a.world().get::<Position>(orb).expect("the orb").0;
        assert!((66.0..=67.05).contains(&feet.y), "{feet}");
    }
}
