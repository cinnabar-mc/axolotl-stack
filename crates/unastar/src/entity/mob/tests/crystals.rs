//! End crystals: their summon against BDS 1.26.51's, placing them through the
//! block click, what sets them off and how a row of them goes. What one that goes off
//! does to the dragon is compared with BDS in `entity::dragon::fight`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::{BlockPos, ItemUseInventoryTransaction};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{GameMode, Health, MainInventory, Position, Velocity};
use crate::entity::end_crystal::EndCrystal;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::server::game::explosion::ExplosionRandom;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::world::rules::{Difficulty, GameRules};

const CRYSTAL: &str = "minecraft:ender_crystal";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// A flat arena without natural spawning whose player outlives the test.
fn quiet(seed: u64, mode: GameMode) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, 2, |_| None);
    let player = a.player;
    let world = a.world();
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    world.insert_resource(ExplosionRandom::seeded(seed));
    world.entity_mut(player).insert(Health::new(10_000.0));
    a
}

fn crystal(a: &mut Arena, feet: DVec3) -> Entity {
    spawn_mob(a.world(), CRYSTAL, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{CRYSTAL}: {error}"))
}

fn crystals(a: &mut Arena) -> Vec<DVec3> {
    let world = a.world();
    world
        .query_filtered::<&Position, With<EndCrystal>>()
        .iter(world)
        .map(|position| position.0)
        .collect()
}

fn is_air(a: &mut Arena, cell: IVec3) -> bool {
    a.world().block_at(cell) == Some(block("minecraft:air"))
}

/// The powers of the explosions the player was shown since the last call.
fn explosions(a: &mut Arena) -> Vec<i32> {
    a.packets()
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelEventPacket(event) if event.event_id == 2025 => Some(event.data),
            _ => None,
        })
        .collect()
}

fn prod(damage: f32) -> combat::Hit {
    combat::Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

/// The player clicks `face` of the block at `clicked` with its held item.
fn click(a: &mut Arena, clicked: IVec3, face: u8) {
    let player = a.player;
    let click = ItemUseInventoryTransaction {
        position: BlockPos {
            x: clicked.x,
            y: clicked.y,
            z: clicked.z,
        },
        face,
        ..Default::default()
    };
    a.world()
        .resource_mut::<BlockPacketQueue>()
        .0
        .push((player, BlockAction::BlockClick(click)));
    a.ticks(1);
}

fn held(a: &mut Arena) -> u8 {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).unwrap().count
}

#[test]
fn a_summoned_crystals_add_actor_matches_bds() {
    let mut a = quiet(1, GameMode::Creative);
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/ender_crystal.bin"
    ));
    let at = &native.position;
    let feet = DVec3::new(f64::from(at.x), f64::from(at.y), f64::from(at.z));
    let mob = crystal(&mut a, feet);
    assert_eq!(a.world().get::<Velocity>(mob).unwrap().0, DVec3::ZERO);
    assert_add_actor_matches(a.world(), CRYSTAL, mob, &native);
}

/// A crystal goes on obsidian and bedrock, whichever side is clicked, and uses one
/// item outside creative; on anything else, under a block one or two up and where
/// another stands it does not (BDS 1.26.71: under stone and a pane two up as well).
#[test]
fn a_crystal_is_placed_on_obsidian_and_bedrock_only() {
    for (base, face, over, placed) in [
        ("minecraft:obsidian", 1, None, true),
        ("minecraft:bedrock", 5, None, true),
        ("minecraft:stone", 1, None, false),
        ("minecraft:crying_obsidian", 1, None, false),
        ("minecraft:obsidian", 1, Some((1, "minecraft:glass")), false),
        ("minecraft:obsidian", 1, Some((2, "minecraft:stone")), false),
        (
            "minecraft:obsidian",
            1,
            Some((2, "minecraft:glass_pane")),
            false,
        ),
        ("minecraft:obsidian", 1, Some((3, "minecraft:stone")), true),
    ] {
        for mode in [GameMode::Survival, GameMode::Creative] {
            let mut a = quiet(2, mode);
            a.move_player(GROUND);
            let clicked = IVec3::new(3, 64, 0);
            a.set_block(clicked, base);
            if let Some((up, over)) = over {
                a.set_block(clicked + IVec3::Y * up, over);
            }
            a.hold("minecraft:end_crystal", 5);
            click(&mut a, clicked, face);
            let there = clicked.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
            let expected: Vec<DVec3> = placed.then_some(there).into_iter().collect();
            assert_eq!(crystals(&mut a), expected, "{base} under {over:?}");
            let used = u8::from(placed && mode == GameMode::Survival);
            assert_eq!(held(&mut a), 5 - used, "{base} in {mode:?}");
            // Its place is taken now.
            click(&mut a, clicked, face);
            assert_eq!(crystals(&mut a), expected, "a second on {base}");
            assert_eq!(held(&mut a), 5 - used);
        }
    }
}

/// Out of its reach a player places none.
#[test]
fn a_far_click_places_no_crystal() {
    let mut a = quiet(3, GameMode::Survival);
    let clicked = IVec3::new(-12, 64, 0);
    a.set_block(clicked, "minecraft:obsidian");
    a.hold("minecraft:end_crystal", 1);
    click(&mut a, clicked, 1);
    assert!(crystals(&mut a).is_empty());
    assert_eq!(held(&mut a), 1);
}

/// `on_hurt`, `explode`, `health`, `fire_immune`: any hit but fire's sets a crystal
/// off with a power of 6, which breaks blocks while `mobGriefing` is on and hurts
/// whoever is near; it leaves nothing.
#[test]
fn a_hurt_crystal_explodes() {
    for griefing in [true, false] {
        let mut a = quiet(4, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let mob = crystal(&mut a, GROUND);
        let cow = a.adult("minecraft:cow", GROUND + DVec3::X * 6.0);
        a.world().entity_mut(cow).insert(Health::new(10_000.0));
        a.ticks(2);
        assert_eq!(a.feet(mob), GROUND);
        let fire = combat::Hit {
            cause: ActorDamageCause::Fire,
            ..prod(1.0)
        };
        combat::hurt_mob(a.world(), mob, fire);
        a.ticks(2);
        assert_eq!(crystals(&mut a), [GROUND], "fire does nothing to it");
        explosions(&mut a);

        // A snowball's hit takes no health and is enough.
        combat::hurt_mob(a.world(), mob, prod(0.0));
        a.ticks(1);
        assert_eq!(explosions(&mut a), [6]);
        assert!(crystals(&mut a).is_empty());
        assert_eq!(is_air(&mut a, IVec3::new(0, 63, 0)), griefing);
        let health = a.world().get::<Health>(cow).unwrap();
        assert!(health.current < health.max, "the cow is unhurt");
        let drops = a.take_drops();
        assert!(!drops.iter().any(|(id, _)| id.contains("crystal")));
        a.ticks(5);
        assert!(explosions(&mut a).is_empty(), "it goes off once");
    }
}

/// A crystal's explosion sets off the crystals it reaches, a tick later, and no
/// more than a few go off in one tick however many there are.
#[test]
fn a_crowd_of_crystals_goes_off_a_few_at_a_time() {
    let mut a = quiet(5, GameMode::Creative);
    a.world().resource_mut::<GameRules>().mob_griefing = false;
    // All in one another's reach, 12 blocks.
    for x in 0..5 {
        for z in 0..6 {
            crystal(&mut a, GROUND + DVec3::new(f64::from(x), 0.0, f64::from(z)));
        }
    }
    let first = crystal(&mut a, GROUND - DVec3::X * 2.0);
    combat::hurt_mob(a.world(), first, prod(1.0));
    a.ticks(1);
    assert_eq!(explosions(&mut a).len(), 1);
    assert_eq!(crystals(&mut a).len(), 30);
    let mut ticks = 0;
    while !crystals(&mut a).is_empty() {
        a.ticks(1);
        ticks += 1;
        let went_off = explosions(&mut a).len();
        assert!((1..=8).contains(&went_off), "{went_off} in one tick");
    }
    assert_eq!(ticks, 4, "30 crystals, 8 a tick");
}

/// Persistence: a crystal comes back where it stood, whole.
#[test]
fn a_crystal_comes_back_from_its_record() {
    let mut a = quiet(6, GameMode::Creative);
    let mob = crystal(&mut a, GROUND);
    a.ticks(2);
    let record = encode_for_tests(a.world(), mob);
    a.world().despawn(mob);
    restore_mob(a.world(), &record).unwrap();
    a.ticks(20);
    assert_eq!(crystals(&mut a), [GROUND]);
}

/// `pushable_by_entity`: the pack lets actors push a crystal, so two in one place
/// drift apart.
#[test]
fn overlapping_crystals_push_each_other_apart() {
    let mut a = quiet(7, GameMode::Creative);
    let first = crystal(&mut a, GROUND);
    let second = crystal(&mut a, GROUND + DVec3::X * 0.5);
    a.ticks(20);
    let apart = a.feet(second).x - a.feet(first).x;
    assert!(apart > 0.6, "{apart}");
}

/// A crystal that goes off takes nothing from the dragon it was healing but by its
/// explosion: out of its reach nothing at all.
#[test]
fn a_crystal_that_goes_off_far_away_costs_the_dragon_nothing() {
    let mut a = quiet(8, GameMode::Creative);
    let player = a.player;
    let dragon = a.adult("minecraft:ender_dragon", GROUND + DVec3::Y * 20.0);
    let healer = crystal(&mut a, GROUND);
    a.world().get_mut::<Health>(dragon).unwrap().current = 100.0;
    let health = |a: &mut Arena| a.world().get::<Health>(dragon).unwrap().current;
    // Beside the dragon wherever it flies, and beyond the 12 blocks of a blast.
    let follow = |a: &mut Arena| {
        a.ticks(1);
        let beside = a.feet(dragon) + DVec3::Y * 25.0;
        a.world().get_mut::<Position>(healer).unwrap().0 = beside;
    };
    let heals = (0..400).any(|_| {
        follow(&mut a);
        health(&mut a) > 100.0
    });
    assert!(heals, "the crystal heals nobody");

    let before = health(&mut a);
    let blow = combat::Hit {
        attacker: Some(player),
        by_player: true,
        ..prod(1.0)
    };
    combat::hurt_mob(a.world(), healer, blow);
    a.ticks(1);
    assert!(a.world().get_entity(healer).is_err());
    assert!(health(&mut a) >= before, "it only ever healed");
}

/// `/kill` takes a crystal without setting it off, as on BDS.
#[test]
fn a_killed_crystal_goes_without_an_explosion() {
    let native: serde_json::Value = serde_json::from_str(include_str!(
        "../../dragon/testdata/bds-1.26.51-crystal-loss.json"
    ))
    .unwrap();
    assert_eq!(native["killed"], serde_json::json!([2, 0]));
    let mut a = quiet(9, GameMode::Creative);
    let mob = crystal(&mut a, GROUND);
    a.ticks(2);
    explosions(&mut a);
    assert!(combat::kill_mob(a.world(), mob));
    a.ticks(3);
    assert!(crystals(&mut a).is_empty() && explosions(&mut a).is_empty());
}
