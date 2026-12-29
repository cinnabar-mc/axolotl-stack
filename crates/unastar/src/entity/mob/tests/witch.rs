//! The witch against the BDS 1.26.51 witch sweep
//! (`docs/research/witch-bds-1.26.51.md`): which potion it throws at whom
//! and when, what it drinks and for how long, and the magic it resists. The
//! expected numbers are that sweep's.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, arena, block, floor};
use super::raiders::{
    GROUND, WITCH, data, freeze, health, held, hit, still, target, tough_player, without,
};
use crate::entity::components::{
    ActiveEffect, EffectType, Effects, GameMode, Health, Position, Velocity,
};
use crate::entity::mob::combat::{self, fire};
use crate::entity::mob::components::FloatGoal;
use crate::entity::projectile::ProjectilePotion;
use crate::world::rules::Difficulty;

const HEALING: i16 = 21;
const FIRE_RESISTANCE: i16 = 12;
const SWIFTNESS: i16 = 14;
const SLOWNESS: i16 = 17;
const WATER_BREATHING: i16 = 19;
const HARMING: i16 = 23;
const POISON: i16 = 25;

/// Every splash potion launched over `ticks`: when, and its potion.
fn throws(a: &mut Arena, ticks: u64, mut each: impl FnMut(&mut Arena)) -> Vec<(u64, i16)> {
    let mut seen = std::collections::HashSet::new();
    let mut thrown = Vec::new();
    for tick in 1..=ticks {
        each(a);
        a.ticks(1);
        let world = a.world();
        let potions: Vec<(Entity, i16)> = world
            .query::<(Entity, &ProjectilePotion)>()
            .iter(world)
            .map(|(entity, potion)| (entity, potion.0))
            .collect();
        for (entity, potion) in potions {
            if seen.insert(entity) {
                thrown.push((tick, potion));
            }
        }
    }
    thrown
}

/// A frozen witch `distance` blocks from a survival player who cannot die.
fn duel(seed: u64, distance: f64) -> (Arena, Entity) {
    let mut a = floor(seed, Difficulty::Normal, GameMode::Survival);
    tough_player(&mut a);
    a.move_player(GROUND);
    let witch = a.adult(WITCH, GROUND + DVec3::X * distance);
    freeze(&mut a, witch);
    (a, witch)
}

/// `shooter`, `behavior.ranged_attack`,
/// `behavior.nearest_prioritized_attackable_target`: slowness first at 9
/// blocks and not at 6 or 3, then poison, then harming, 61 ticks apart (more
/// only when the witch drank between, as its own splash makes it at 3
/// blocks), and nothing at all at 10.
#[test]
fn a_witch_throws_the_potions_bds_threw() {
    let cases: [(f64, &[i16]); 4] = [
        (3.0, &[POISON, HARMING, HARMING]),
        (6.0, &[POISON, HARMING, HARMING]),
        (9.0, &[SLOWNESS, POISON, HARMING, HARMING]),
        (10.0, &[]),
    ];
    for (distance, potions) in cases {
        let (mut a, _) = duel(320, distance);
        let thrown = throws(&mut a, 330, |_| {});
        let kinds: Vec<i16> = thrown.iter().map(|(_, potion)| *potion).collect();
        assert!(
            kinds.starts_with(potions) && kinds.is_empty() == potions.is_empty(),
            "{distance} blocks: {thrown:?}"
        );
        for pair in thrown.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            assert!(gap >= 61 && (gap - 61).is_multiple_of(33), "{thrown:?}");
            assert!(distance < 4.0 || gap == 61, "{distance}: {thrown:?}");
        }
        if let Some((first, _)) = thrown.first() {
            // BDS: 62 to 71 ticks after the spawn, by when it found its target.
            assert!((62..=73).contains(first), "{distance}: {thrown:?}");
        }
    }
}

/// BDS's potions landed 2 to 10 ticks after the throw over the sweep's 3 to
/// 9 blocks, counting as the throws are counted here: from the tick a potion
/// is first there to the tick it breaks.
#[test]
fn a_witchs_throw_flies_as_long_as_on_bds() {
    for (distance, flight) in [(3.0, 2..=2), (6.0, 6..=6), (9.0, 10..=11)] {
        let (mut a, _) = duel(329, distance);
        let mut aloft: Option<u64> = None;
        let mut flights = Vec::new();
        for tick in 0..330u64 {
            a.ticks(1);
            let world = a.world();
            let flying = world.query::<&ProjectilePotion>().iter(world).count() > 0;
            match (aloft, flying) {
                (None, true) => aloft = Some(tick),
                (Some(thrown), false) => {
                    flights.push(tick - thrown);
                    aloft = None;
                }
                _ => {}
            }
        }
        assert!(flights.len() >= 3, "{distance}: {flights:?}");
        assert!(
            flights.iter().all(|f| flight.contains(f)),
            "{distance}: {flights:?}"
        );
    }
}

/// The weakness potion is for a poisoned target within 3 blocks of its eyes
/// with less than 8 health, one time in four. (Any nearer than here a potion
/// breaks in the tick it is thrown, before [`throws`] looks.)
#[test]
fn a_witch_throws_weakness_at_a_weak_poisoned_player_beside_it() {
    let (mut a, witch) = duel(321, 2.4);
    let player = a.player;
    let world = a.world();
    let poison = ActiveEffect::new(0, 1_000_000);
    crate::entity::effects::give(world, player, EffectType::POISON, poison);
    let kinds: Vec<i16> = throws(&mut a, 1600, |a| {
        let world = a.world();
        world.get_mut::<Health>(player).unwrap().current = 7.0;
        world.get_mut::<Health>(witch).unwrap().current = 26.0;
    })
    .into_iter()
    .map(|(_, potion)| potion)
    .collect();
    let weakness = kinds.iter().filter(|&&potion| potion == 34).count();
    assert!(weakness >= 1, "{kinds:?}");
    assert!(kinds.iter().all(|p| [34, HARMING].contains(p)), "{kinds:?}");
}

/// The witch's shooter is `magic`: a drink stops its reload for the 33 ticks
/// it takes and the reload then goes on (BDS: 94 ticks between two throws).
#[test]
fn a_drink_holds_up_the_next_throw() {
    let (mut a, witch) = duel(322, 6.0);
    let thrown = throws(&mut a, 1500, |a| {
        a.world().get_mut::<Health>(witch).unwrap().current = 10.0;
    });
    let gaps: Vec<u64> = thrown.windows(2).map(|p| p[1].0 - p[0].0).collect();
    assert!(gaps.contains(&94), "{gaps:?}");
    assert!(
        gaps.iter().all(|gap| (gap - 61).is_multiple_of(33)),
        "{gaps:?}"
    );
}

/// A drink: when its hand first held a potion and when it was empty again,
/// in ticks since the witch spawned, and the potion.
fn drinks(a: &mut Arena, witch: Entity, ticks: u64) -> Vec<(u64, u64, i16)> {
    let mut drinks = Vec::new();
    let mut holding: Option<(u64, i16)> = None;
    for tick in 1..=ticks {
        a.ticks(1);
        let using = data(a, witch, ids::USING_ITEM) == Some(1);
        let potion = held(a, witch).map(|(item, potion)| {
            assert_eq!(item, "minecraft:potion");
            potion
        });
        assert_eq!(using, potion.is_some(), "USING_ITEM at {tick}");
        match (holding, potion) {
            (None, Some(potion)) => holding = Some((tick, potion)),
            (Some((since, potion)), None) => {
                drinks.push((since, tick, potion));
                holding = None;
            }
            _ => {}
        }
    }
    drinks
}

/// `behavior.drink_potion`: hurt by 12, the witch holds a healing potion for
/// 33 ticks and heals when it is empty, and drinks until it is whole. Drinks
/// begin 5 ticks after a multiple of 6 of its age, as every first one did on
/// BDS.
#[test]
fn a_hurt_witch_drinks_healing_until_it_is_whole() {
    let mut a = floor(323, Difficulty::Normal, GameMode::Creative);
    let witch = a.adult(WITCH, GROUND);
    freeze(&mut a, witch);
    let blow = hit(12.0, ActorDamageCause::EntityAttack, None);
    combat::hurt_mob(a.world(), witch, blow);
    let drinks = drinks(&mut a, witch, 3000);
    assert_eq!(drinks.len(), 3, "12 health back, 4 a potion: {drinks:?}");
    let mut begins = [5, 1, 3].into_iter();
    for (from, to, potion) in drinks {
        assert_eq!((to - from, potion), (33, HEALING));
        // The first, second and third in the rhythm of six, counted anew after each.
        assert_eq!(from % 6, begins.next().unwrap(), "a drink began at {from}");
    }
    assert_eq!(health(&mut a, witch), 26.0);
}

/// Under water it drinks water breathing once; on fire it drinks fire
/// resistance and healing, and the fire then no longer hurts it.
#[test]
fn a_witch_drinks_against_water_and_fire() {
    let water = block("minecraft:water");
    let mut a = arena(324, Difficulty::Normal, GameMode::Creative, move |pos| {
        (64..=70).contains(&pos.y).then_some(water)
    });
    let witch = a.adult(WITCH, GROUND);
    without::<FloatGoal>(&mut a, witch);
    let drunk = drinks(&mut a, witch, 1200);
    assert_eq!(drunk.len(), 1, "{drunk:?}");
    assert_eq!(drunk[0].2, WATER_BREATHING);

    let mut a = floor(325, Difficulty::Normal, GameMode::Creative);
    let witch = a.adult(WITCH, GROUND);
    fire::ignite(a.world(), witch, 100_000);
    let drunk = drinks(&mut a, witch, 600);
    let potions: Vec<i16> = drunk.iter().map(|(_, _, potion)| *potion).collect();
    assert_eq!(
        potions.iter().filter(|&&p| p == FIRE_RESISTANCE).count(),
        1,
        "{potions:?}"
    );
    assert!(
        potions
            .iter()
            .all(|p| [FIRE_RESISTANCE, HEALING].contains(p)),
        "{potions:?}"
    );
    let effects = a.world().get::<Effects>(witch).unwrap();
    assert!(effects.has(EffectType::FIRE_RESISTANCE));
    let before = health(&mut a, witch);
    a.ticks(60);
    assert!(health(&mut a, witch) >= before, "fire still hurts it");
}

/// `follow_range` (64): a target 20 blocks away (one that hurt it: it finds
/// none itself beyond 10) is kept and makes it drink swiftness.
#[test]
fn a_witch_drinks_swiftness_for_a_far_target() {
    let (mut a, witch) = duel(326, 20.0);
    let player = a.player;
    a.ticks(30);
    assert_eq!(target(&mut a, witch), None, "beyond its range");
    let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
    combat::hurt_mob(a.world(), witch, blow);
    let drank = (0..2000).any(|_| {
        a.ticks(1);
        held(&mut a, witch).is_some_and(|(_, potion)| potion == SWIFTNESS)
    });
    assert!(drank);
    assert_eq!(
        target(&mut a, witch),
        Some(player),
        "within follow_range 64"
    );
}

/// The damage BDS measured: 15 % of magic, whatever its source, and all of
/// anything else.
#[test]
fn a_witch_resists_magic_as_bds_measured() {
    use ActorDamageCause as Cause;
    let mut a = floor(327, Difficulty::Normal, GameMode::Creative);
    let witch = still(&mut a, WITCH, GROUND);
    let mut lost = |act: &mut dyn FnMut(&mut World)| {
        let world = a.world();
        world.get_mut::<Health>(witch).unwrap().current = 26.0;
        act(world);
        a.ticks(1);
        let lost = 26.0 - health(&mut a, witch);
        a.ticks(20);
        lost
    };
    let mut damage = |amount, cause| {
        lost(&mut |world| {
            combat::hurt_mob(world, witch, hit(amount, cause, None));
        })
    };
    assert!((damage(20.0, Cause::Magic) - 3.0).abs() < 1e-3);
    assert_eq!(damage(5.0, Cause::EntityAttack), 5.0);
    assert_eq!(damage(10.0, Cause::Wither), 10.0);
    let harmed = lost(&mut |world| {
        let harm = ActiveEffect::new(1, 1);
        crate::entity::effects::give(world, witch, EffectType::INSTANT_DAMAGE, harm);
    });
    assert!((harmed - 1.8).abs() < 1e-3, "{harmed}");
}

/// A splash reaches mobs: a witch and a cow beside the player its poison
/// breaks on are poisoned too, the cow for more.
#[test]
fn a_witchs_splash_reaches_the_mobs_beside_its_target() {
    let (mut a, witch) = duel(328, 3.0);
    let cow = still(&mut a, "minecraft:cow", GROUND - DVec3::X * 1.5);
    let poisoned = (0..120).any(|_| {
        a.ticks(1);
        let world = a.world();
        [witch, cow].iter().all(|&mob| {
            world
                .get::<Effects>(mob)
                .is_some_and(|effects| effects.has(EffectType::POISON))
        })
    });
    assert!(poisoned);
}

/// Where a potion starts and how fast: every different throw of BDS 1.26.71 at a player
/// and at an iron golem that stood still, 2.3 to 9.0 blocks away.
#[test]
fn a_witch_aims_as_on_bds() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-witch.json")).unwrap();
    let throws = recording["throws"].as_array().unwrap();
    assert!(throws.len() >= 150);
    let mut a = floor(330, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    let golem = still(&mut a, "minecraft:iron_golem", GROUND + DVec3::Z * 8.0);
    let witch = still(&mut a, WITCH, GROUND);
    for throw in throws {
        let number = |at: usize| throw[at].as_f64().unwrap();
        let far = GROUND + DVec3::X * number(1);
        let target = if throw[0] == "player" {
            a.move_player(far);
            player
        } else {
            a.world().get_mut::<Position>(golem).unwrap().0 = far;
            golem
        };
        crate::entity::mob::combat::ranged::shoot(a.world(), witch, target);
        let world = a.world();
        let (potion, at, velocity) = world
            .query_filtered::<(Entity, &Position, &Velocity), With<ProjectilePotion>>()
            .iter(world)
            .map(|(potion, at, velocity)| (potion, at.0 - GROUND, velocity.0))
            .next()
            .unwrap();
        world.despawn(potion);
        // The recorded places are rounded to a thousandth, and where BDS aims is fitted: the speeds agree to
        // two.
        assert!((velocity.x - number(2)).abs() < 3e-3, "{throw}: {velocity}");
        assert!((velocity.y - number(3)).abs() < 3e-3, "{throw}: {velocity}");
        assert!((at.x - number(4)).abs() < 1e-2, "{throw}: {at}");
        assert!((at.y - number(5)).abs() < 1.5e-2, "{throw}: {at}");
    }
}

/// A witch looks for a drink every six ticks, counted anew from the end of each: of 60
/// hurt witches the first drinks all ended on one tick of six, the second ones two later,
/// the third ones four.
#[test]
fn witches_drink_in_the_rhythm_of_bds() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-witch.json")).unwrap();
    let drinks: Vec<[u64; 3]> = serde_json::from_value(
        recording["which drink, the tick it ends on modulo 6, how many"].clone(),
    )
    .unwrap();
    assert_eq!(drinks.len(), 3, "{drinks:?}");
    let later = |[nth, tick, _]: &[u64; 3], first: u64| (*nth, (tick + 6 - first) % 6);
    let bds: Vec<(u64, u64)> = drinks.iter().map(|row| later(row, drinks[0][1])).collect();
    assert_eq!(bds, [(1, 0), (2, 2), (3, 4)]);
    assert!(drinks.iter().all(|row| row[2] >= 40), "{drinks:?}");
    let mut a = floor(331, Difficulty::Normal, GameMode::Creative);
    a.move_player(GROUND + DVec3::Z * 30.0);
    let witches: Vec<Entity> = (0..12)
        .map(|n| a.adult(WITCH, GROUND + DVec3::X * f64::from(n - 6)))
        .collect();
    let mut before = Vec::new();
    for &witch in &witches {
        freeze(&mut a, witch);
        a.world().get_mut::<Health>(witch).unwrap().current = 14.0;
        before.push((14.0, 0));
    }
    let mut ended = std::collections::BTreeSet::new();
    for tick in 1..=900u64 {
        a.ticks(1);
        for (&witch, (was, nth)) in witches.iter().zip(&mut before) {
            let now = health(&mut a, witch);
            if now > *was {
                *nth += 1;
                ended.insert((*nth, tick % 6));
            }
            *was = now;
        }
    }
    let ended: Vec<(u64, u64)> = ended.into_iter().filter(|(nth, _)| *nth <= 3).collect();
    assert_eq!(ended.len(), 3, "{ended:?}");
    let ours: Vec<(u64, u64)> = ended
        .iter()
        .map(|(nth, tick)| (*nth, (tick + 6 - ended[0].1) % 6))
        .collect();
    assert_eq!(ours, bds);
}
