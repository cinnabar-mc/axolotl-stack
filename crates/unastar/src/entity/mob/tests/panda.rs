//! The panda: its native AddActor, its personalities, sitting, lying, snacks,
//! thunder, sneezing, rolling, hitting back and breeding near bamboo, driven
//! through the real tick and interaction paths.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};

use super::facets::{Arena, SURFACE};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{flag, held_count, target, wait};
use super::rabbit::{adult_with_variant, field, variant};
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Health, PickupDelay, Velocity};
use crate::entity::definition::components::MovementConfig;
use crate::entity::mob::components::panda::{LayDownGoal, RandomSittingGoal, RollGoal, SneezeGoal};
use crate::entity::mob::components::{LookAtPlayerGoal, RandomLookAroundGoal, RandomStrollGoal};
use crate::entity::mob::gear::mainhand;
use crate::entity::mob::life::genetics::Genes;
use crate::entity::mob::state::InLove;
use crate::entity::mob::*;
use crate::entity::spawn_item_drop;
use crate::server::game::world_stack;
use crate::world::rules::GameRules;
use crate::world::weather::WeatherLevels;

const PANDA: &str = "minecraft:panda";
const BAMBOO: &str = "minecraft:bamboo";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// Within the 32 blocks of [`GROUND`] beyond which a mob despawns by chance.
const FAR: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);

pub(super) const NORMAL: i32 = 0;
pub(super) const LAZY: i32 = 1;
const WORRIED: i32 = 2;
pub(super) const PLAYFUL: i32 = 3;
const BROWN: i32 = 4;
const WEAK: i32 = 5;
const AGGRESSIVE: i32 = 6;

pub(super) fn quiet(seed: u64, mode: GameMode) -> Arena {
    let mut a = field(seed, mode, 2, |_| None);
    a.move_player(FAR);
    a
}

/// A grown panda of `personality` that does not stroll, sit or look about by
/// itself.
pub(super) fn panda(a: &mut Arena, feet: DVec3, personality: i32) -> Entity {
    let panda = adult_with_variant(a, PANDA, feet, personality);
    a.world().entity_mut(panda).remove::<(
        RandomStrollGoal,
        RandomSittingGoal,
        RandomLookAroundGoal,
        LookAtPlayerGoal,
    )>();
    panda
}

fn weather(a: &mut Arena, thunder: f32) {
    let world = a.world();
    let now = world.resource::<TickCounter>().current;
    world.insert_resource(WeatherLevels::holding(now, thunder, thunder));
}

/// How long `flag` stays set, at most `most` ticks.
fn lasts(a: &mut Arena, mob: Entity, index: u32, most: u32) -> u32 {
    let mut ticks = 0;
    while flag(a, mob, index) {
        a.ticks(1);
        ticks += 1;
        assert!(ticks <= most, "flag {index} never ends");
    }
    ticks
}

fn sounds(a: &mut Arena) -> Vec<String> {
    a.packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn spawned_panda_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/panda.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let panda = adult_with_variant(&mut a, PANDA, feet, NORMAL);
    assert_add_actor_matches(a.world(), PANDA, panda, &native);
}

/// `genetics`: the personality a panda shows is the one its two alleles give
/// it, the weak and brown ones only when both do, and it has what that
/// personality brings.
#[test]
fn a_pandas_genes_make_its_personality() {
    let mut a = quiet(2, GameMode::Creative);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..600 {
        let panda = a.adult(PANDA, GROUND);
        let world = a.world();
        let genes = world.get::<Genes>(panda).unwrap().0[0];
        let both = |range: std::ops::RangeInclusive<i32>| {
            range.contains(&genes.main) && range.contains(&genes.hidden)
        };
        let expected = match genes.main {
            0 => LAZY,
            1 => WORRIED,
            2 => PLAYFUL,
            3 => AGGRESSIVE,
            _ if both(4..=7) => WEAK,
            _ if both(8..=9) => BROWN,
            _ => NORMAL,
        };
        assert_eq!(variant(world, panda), expected, "{genes:?}");
        let health = world.get::<Health>(panda).unwrap().max;
        assert_eq!(health, if expected == WEAK { 10.0 } else { 20.0 });
        let speed = world.get::<MovementConfig>(panda).unwrap().value;
        assert_eq!(speed, if expected == LAZY { 0.07 } else { 0.15 });
        seen.insert(expected);
        world.despawn(panda);
    }
    assert_eq!(seen.len(), 7, "{seen:?}");
}

/// `lay_down` and `random_sitting`: a lazy panda lies down and gets up again,
/// and any panda sits for at least ten seconds. A hurt gets it up.
#[test]
fn pandas_sit_and_lazy_ones_lie_down() {
    let mut a = quiet(3, GameMode::Creative);
    let lazy = panda(&mut a, GROUND, LAZY);
    a.world()
        .get_mut::<LayDownGoal>(lazy)
        .unwrap()
        .stop_interval = 40;
    wait(&mut a, 6000, "a lying panda", |a| {
        flag(a, lazy, actor_flags::LAYING_DOWN)
    });
    let place = a.feet(lazy);
    lasts(&mut a, lazy, actor_flags::LAYING_DOWN, 2000);
    assert_eq!(a.feet(lazy), place, "it does not move lying down");

    let sitter = adult_with_variant(&mut a, PANDA, GROUND - DVec3::Z * 8.0, NORMAL);
    a.world().entity_mut(sitter).remove::<RandomStrollGoal>();
    wait(&mut a, 3000, "a sitting panda", |a| {
        flag(a, sitter, actor_flags::SITTING)
    });
    let sat = lasts(&mut a, sitter, actor_flags::SITTING, 2000);
    assert!(sat >= 199, "sat for {sat} ticks");
    wait(&mut a, 3000, "a sitting panda", |a| {
        flag(a, sitter, actor_flags::SITTING)
    });
    let magic = combat::Hit {
        damage: 1.0,
        cause: unastar_data::actor_components::body::ActorDamageCause::Magic,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: components::KnockbackPower::DEFAULT,
    };
    combat::hurt_mob(a.world(), sitter, magic);
    // Six ticks to get up.
    a.ticks(8);
    assert!(!flag(&mut a, sitter, actor_flags::SITTING));
}

/// `snacking`: a panda fetches one bamboo from the ground, sits down to eat
/// it and has eaten just that one.
#[test]
fn a_panda_fetches_a_snack_and_eats_it() {
    let mut a = quiet(4, GameMode::Creative);
    let panda = panda(&mut a, GROUND, NORMAL);
    let stack = world_stack(a.world(), BAMBOO, 3).unwrap();
    spawn_item_drop(a.world(), GROUND + DVec3::X * 4.0, stack, None);
    wait(&mut a, 1200, "a snack in hand", |a| {
        mainhand(a.world(), panda).is_some()
    });
    let held = mainhand(a.world(), panda).unwrap().clone();
    assert_eq!((held.item_id(), held.count), (BAMBOO, 1));
    wait(&mut a, 1000, "an eating panda", |a| {
        flag(a, panda, actor_flags::EATING)
    });
    assert!(flag(&mut a, panda, actor_flags::SITTING));
    lasts(&mut a, panda, actor_flags::EATING, 1000);
    assert!(mainhand(a.world(), panda).is_none(), "eaten");
    assert_eq!(a.take_drops(), [(BAMBOO.to_owned(), 2)]);
    // The next one near it takes as soon as it stands.
    let stack = world_stack(a.world(), BAMBOO, 1).unwrap();
    let feet = a.feet(panda);
    let next = spawn_item_drop(a.world(), feet + DVec3::X * 0.8, stack, None).unwrap();
    // It has lain there for a while.
    a.world().get_mut::<PickupDelay>(next).unwrap().0 = 0;
    wait(&mut a, 30, "another one", |a| {
        mainhand(a.world(), panda).is_some()
    });
}

/// A snack it sees but cannot get to costs a panda one search for a way each
/// `snacking_cooldown`.
#[test]
fn a_panda_gives_up_on_a_snack_out_of_reach() {
    // The snack's island: nothing under the three blocks around it.
    let mut a = field(12, GameMode::Creative, 2, |pos| {
        let off = (pos.x - 4).abs().max(pos.z.abs());
        (pos.y == 63 && (2..=4).contains(&off)).then(|| super::facets::block("minecraft:air"))
    });
    a.move_player(FAR);
    let panda = panda(&mut a, DVec3::new(-1.0, SURFACE, 0.5), NORMAL);
    let stack = world_stack(a.world(), BAMBOO, 1).unwrap();
    let snack = spawn_item_drop(a.world(), DVec3::new(4.5, SURFACE, 0.5), stack, None).unwrap();
    a.world().get_mut::<Velocity>(snack).unwrap().0 = DVec3::ZERO;
    a.ticks(1500);
    let made = a.world().get::<ai::MobBrain>(panda).unwrap().searches();
    assert!((1..=10).contains(&made), "{made} searches in 1500 ticks");
    assert_eq!(a.take_drops(), [(BAMBOO.to_owned(), 1)]);
}

#[test]
fn a_panda_takes_nothing_from_the_ground_without_mob_griefing() {
    let mut a = quiet(12, GameMode::Creative);
    a.world().resource_mut::<GameRules>().mob_griefing = false;
    let panda = panda(&mut a, GROUND, NORMAL);
    let stack = world_stack(a.world(), BAMBOO, 1).unwrap();
    spawn_item_drop(a.world(), GROUND + DVec3::X, stack, None);
    a.ticks(700);
    assert!(mainhand(a.world(), panda).is_none());
    assert_eq!(a.take_drops(), [(BAMBOO.to_owned(), 1)]);
}

/// Bamboo stalks: `count` of them in two rows three and four blocks south.
fn grove(count: i32) -> impl Fn(IVec3) -> Option<u32> {
    let stalk = super::facets::block(BAMBOO);
    move |pos| {
        let index = (pos.x + 2) + (pos.z - 3) * 5;
        ((-2..=2).contains(&pos.x) && (3..=4).contains(&pos.z) && pos.y == 64 && index < count)
            .then_some(stalk)
    }
}

/// `environment_requirements`, `breedable` and `giveable`: a grown panda falls in
/// love over bamboo wherever it is, and two have a cub only with eight stalks
/// within five blocks (BDS 1.26.71: none with 7, a cub with 8). In love it takes
/// more to eat, sits down and eats; while it holds one it takes no more.
#[test]
fn pandas_have_a_cub_only_near_eight_bamboo() {
    for (stalks, bears) in [(8, true), (7, false)] {
        let mut a = field(5, GameMode::Survival, 2, grove(stalks));
        a.move_player(GROUND + DVec3::X * 2.0);
        let pandas = [0.0, 1.4].map(|x| panda(&mut a, GROUND + DVec3::X * x, NORMAL));
        for panda in pandas {
            a.hold(BAMBOO, 5);
            a.interact(panda);
            assert_eq!(held_count(&mut a), 4, "{stalks} stalks");
            assert!(a.world().get::<InLove>(panda).is_some());
            assert!(mainhand(a.world(), panda).is_none());
        }
        a.move_player(FAR);
        a.ticks(200);
        assert_eq!(
            super::rabbit::others(&mut a, &pandas).len(),
            usize::from(bears)
        );
    }

    let mut a = field(5, GameMode::Survival, 2, |_| None);
    a.move_player(GROUND + DVec3::X * 2.0);
    let panda = panda(&mut a, GROUND, NORMAL);
    for (what, left, holds) in [("love", 4, false), ("a snack", 3, true), ("full", 4, true)] {
        a.hold(BAMBOO, if what == "love" { 5 } else { 4 });
        a.interact(panda);
        assert_eq!(held_count(&mut a), left, "{what}");
        assert_eq!(mainhand(a.world(), panda).is_some(), holds, "{what}");
    }
}

/// `scared`: a worried panda sits trembling through a thunderstorm; the
/// others do not mind it.
#[test]
fn a_worried_panda_is_scared_of_thunder() {
    let mut a = quiet(6, GameMode::Creative);
    super::fox::set_biome(&mut a, "minecraft:plains");
    let worried = panda(&mut a, GROUND, WORRIED);
    let calm = panda(&mut a, GROUND + DVec3::X * 6.0, NORMAL);
    a.ticks(20);
    assert!(!flag(&mut a, worried, actor_flags::SCARED));
    weather(&mut a, 1.0);
    // Seven ticks to sit down.
    a.ticks(9);
    for trembles in [actor_flags::SCARED, actor_flags::SITTING] {
        assert!(flag(&mut a, worried, trembles));
        assert!(!flag(&mut a, calm, trembles));
    }
    weather(&mut a, 0.0);
    a.ticks(5);
    assert!(!flag(&mut a, worried, actor_flags::SCARED));
}

/// `sneeze`: after a second of `SNEEZING` a baby sneezes, the grown pandas
/// near it jump, the other babies do not, and it may drop a slime ball.
#[test]
fn a_sneezing_baby_startles_grown_pandas() {
    let mut a = quiet(7, GameMode::Creative);
    let baby = a.spawn(PANDA, GROUND, true);
    let grown = panda(&mut a, GROUND + DVec3::X * 4.0, NORMAL);
    let sibling = a.spawn(PANDA, GROUND + DVec3::Z * 4.0, true);
    let far = panda(&mut a, GROUND + DVec3::X * 14.0, NORMAL);
    a.ticks(5);
    for mob in [sibling, grown, far] {
        a.world()
            .entity_mut(mob)
            .remove::<(ai::MobBrain, SneezeGoal)>();
    }
    let world = a.world();
    world.entity_mut(baby).remove::<(
        RandomStrollGoal,
        RandomSittingGoal,
        RandomLookAroundGoal,
        LookAtPlayerGoal,
        RollGoal,
    )>();
    let mut goal = world.get_mut::<SneezeGoal>(baby).unwrap();
    (goal.probability, goal.drop_chance, goal.cooldown_ticks) = (1.0, 1.0, 1000);
    a.packets();
    wait(&mut a, 40, "a sneeze", |a| {
        flag(a, baby, actor_flags::SNEEZING)
    });
    let ready = lasts(&mut a, baby, actor_flags::SNEEZING, 40);
    assert!((20..=22).contains(&ready), "sneezed after {ready} ticks");
    a.ticks(1);
    assert!(a.feet(grown).y > SURFACE, "startled");
    for calm in [sibling, far] {
        assert_eq!(a.feet(calm).y, SURFACE);
    }
    let heard = sounds(&mut a);
    for sound in ["presneeze", "sneeze"] {
        assert_eq!(heard.iter().filter(|name| *name == sound).count(), 1);
    }
    assert_eq!(a.take_drops(), [("minecraft:slime_ball".to_owned(), 1)]);
}

/// `roll`: a playful panda rolls for 32 ticks, forward and in hops.
#[test]
fn a_playful_panda_rolls() {
    let mut a = quiet(8, GameMode::Creative);
    let panda = panda(&mut a, GROUND, PLAYFUL);
    a.world().get_mut::<RollGoal>(panda).unwrap().probability = 1.0;
    wait(&mut a, 40, "a rolling panda", |a| {
        flag(a, panda, actor_flags::ROLLING)
    });
    a.world().get_mut::<RollGoal>(panda).unwrap().probability = 0.0;
    let start = a.feet(panda);
    let (mut ticks, mut highest) = (0, SURFACE);
    while flag(&mut a, panda, actor_flags::ROLLING) {
        a.ticks(1);
        ticks += 1;
        highest = highest.max(a.feet(panda).y);
        assert!(ticks < 100, "it never stops");
    }
    assert!((31..=33).contains(&ticks), "rolled for {ticks} ticks");
    assert!(highest > SURFACE + 0.2, "hopped to {highest}");
    let across = (a.feet(panda) - start).with_y(0.0).length();
    assert!(across > 2.0, "rolled {across} blocks");
}

/// `attack_once`, `on_target_acquired` and `on_target_escape`: a panda hits
/// back once for each time it is hurt; an aggressive one goes on.
#[test]
fn a_panda_hits_back_once_and_an_aggressive_one_goes_on() {
    for (personality, bites) in [(NORMAL, 1), (AGGRESSIVE, 3)] {
        let mut a = field(9, GameMode::Survival, 2, |_| None);
        let player = a.player;
        a.world().entity_mut(player).insert(Health::new(10_000.0));
        a.move_player(GROUND + DVec3::X * 2.0);
        let panda = panda(&mut a, GROUND, personality);
        for round in 0..2 {
            combat::player_attack(a.world(), player, panda, &Default::default());
            a.ticks(1);
            assert_eq!(target(&mut a, panda), Some(player), "round {round}");
            let (mut health, mut hits) = (player_health(&mut a), 0);
            for _ in 0..700 {
                a.ticks(1);
                let now = player_health(&mut a);
                hits += i32::from(now < health);
                health = now;
            }
            if personality == NORMAL {
                assert_eq!(hits, bites, "round {round}");
                assert_eq!(target(&mut a, panda), None, "it let the player go");
            } else {
                assert!(hits >= bites, "{hits} hits in round {round}");
            }
        }
    }
}

/// `angry` and `on_friendly_anger`: an aggressive panda takes the side of one
/// that was hurt 20 blocks away; others do not.
#[test]
fn an_aggressive_panda_joins_a_hurt_one() {
    let mut a = field(11, GameMode::Survival, 2, |_| None);
    let player = a.player;
    a.world().entity_mut(player).insert(Health::new(10_000.0));
    a.move_player(GROUND + DVec3::X * 2.0);
    let hurt = panda(&mut a, GROUND, NORMAL);
    let brawler = panda(&mut a, GROUND - DVec3::X * 20.0, AGGRESSIVE);
    let calm = panda(&mut a, GROUND - DVec3::X * 10.0, NORMAL);
    combat::player_attack(a.world(), player, hurt, &Default::default());
    wait(&mut a, 20, "an ally", |a| {
        target(a, brawler) == Some(player)
    });
    assert_eq!(target(&mut a, calm), None);
}

fn player_health(a: &mut Arena) -> f32 {
    let player = a.player;
    a.world().get::<Health>(player).unwrap().current
}

/// `behavior.avoid_mob_type`: a worried panda keeps away from whatever is no
/// panda.
#[test]
fn a_worried_panda_keeps_away_from_other_mobs() {
    let mut a = quiet(10, GameMode::Creative);
    let worried = panda(&mut a, GROUND, WORRIED);
    let other = panda(&mut a, GROUND + DVec3::X * 3.0, NORMAL);
    a.world().entity_mut(other).remove::<ai::MobBrain>();
    a.ticks(100);
    assert!(a.feet(worried).distance(GROUND) < 1.0, "pandas are fine");
    let cow = a.adult("minecraft:cow", GROUND + DVec3::Z * 4.0);
    a.world().entity_mut(cow).remove::<ai::MobBrain>();
    wait(&mut a, 1500, "a panda far from the cow", |a| {
        a.feet(worried).distance(GROUND + DVec3::Z * 4.0) > 15.0
    });
}
