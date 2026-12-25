//! What the dolphin, axolotl, turtle and frog share with other mobs, checked
//! on each of them ([`shore`](super::shore) has what sets them apart).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::pool;
use super::facets::{Arena, SURFACE, block};
use super::rabbit::{field, others};
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Health, PhysicsBody, Position, Rotation, Velocity};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::swim::{FlockingConfig, RandomSwimGoal, SwimIdleGoal};
use crate::entity::mob::components::{
    CroakGoal, FollowParentGoal, GoHomeGoal, JumpToBlockGoal, KnockbackPower, LookAtPlayerGoal,
    MoveToLandGoal, MoveToWaterGoal, PanicGoal, RandomBreachGoal, RandomLookAroundGoal,
    RandomStrollGoal, SwimWithEntityGoal, TemptGoal,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::state::{AttackTarget, Dead, InLove};
use crate::entity::mob::*;
use crate::entity::xp_orb::XpOrb;

const DOLPHIN: &str = "minecraft:dolphin";
const AXOLOTL: &str = "minecraft:axolotl";
const TURTLE: &str = "minecraft:turtle";
const FROG: &str = "minecraft:frog";
const ALL: [&str; 4] = [DOLPHIN, AXOLOTL, TURTLE, FROG];
/// The three that walk, and what each eats.
const WALKERS: [(&str, &str); 3] = [
    (AXOLOTL, "minecraft:tropical_fish_bucket"),
    (TURTLE, "minecraft:seagrass"),
    (FROG, "minecraft:slime_ball"),
];
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const FAR: DVec3 = DVec3::new(-14.5, SURFACE, -14.5);
/// The middle of the pool's water (x 3..=19, y 64..=70, z -7..=7).
const MIDDLE: DVec3 = DVec3::new(11.5, 66.0, 0.5);

/// A dry field where no mob spawns, the player far from its middle.
fn dry_field(seed: u64, mode: GameMode) -> Arena {
    let mut a = field(seed, mode, 1, |_| None);
    a.move_player(FAR);
    a
}

/// Take away every goal that moves a mob about by itself.
fn calm(a: &mut Arena, mob: Entity) {
    a.world().entity_mut(mob).remove::<(
        RandomSwimGoal,
        RandomStrollGoal,
        RandomLookAroundGoal,
        RandomBreachGoal,
        JumpToBlockGoal,
        FlockingConfig,
        MoveToWaterGoal,
        MoveToLandGoal,
        SwimWithEntityGoal,
        CroakGoal,
    )>();
}

fn calm_adult(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    calm(a, mob);
    mob
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    a.world()
        .get::<ActorFlags>(mob)
        .unwrap()
        .get(index)
        .unwrap()
}

fn hit(damage: f32, cause: ActorDamageCause) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

fn punch(a: &mut Arena, mob: Entity) {
    let feet = a.feet(mob);
    a.move_player(feet - DVec3::X * 2.0);
    let player = a.player;
    combat::player_attack(a.world(), player, mob, &Default::default());
}

/// How far the mob gets from where it is in `ticks` ticks.
fn strays(a: &mut Arena, mob: Entity, ticks: u32) -> f64 {
    let start = a.feet(mob);
    (0..ticks).fold(0.0, |farthest: f64, _| {
        a.ticks(1);
        farthest.max(a.feet(mob).distance(start))
    })
}

/// `physics`: dropped from three blocks up each lands on the floor.
/// `random_stroll`, `movement`: the three that walk then stroll off, and
/// only with the goal.
#[test]
fn shore_animals_land_and_stroll() {
    for identifier in ALL {
        let mut a = dry_field(1, GameMode::Creative);
        let mob = calm_adult(&mut a, identifier, GROUND + DVec3::Y * 3.0);
        a.ticks(40);
        let feet = a.feet(mob);
        // The dolphin hops aside in its first tick.
        let off = feet - GROUND;
        let aside = if identifier == "minecraft:dolphin" {
            0.5
        } else {
            0.01
        };
        assert!(
            off.y.abs() < 0.01 && off.with_y(0.0).length() < aside,
            "{identifier} at {feet}"
        );
    }
    for ((identifier, _), strolls) in WALKERS.into_iter().flat_map(|w| [(w, true), (w, false)]) {
        let mut a = dry_field(2, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        let goal = a.world().get::<RandomStrollGoal>(mob).unwrap().clone();
        calm(&mut a, mob);
        if strolls {
            a.world().entity_mut(mob).insert(goal);
        }
        let strayed = strays(&mut a, mob, if strolls { 1500 } else { 200 });
        assert_eq!(strayed > 1.0, strolls, "{identifier}: {strayed}");
    }
}

/// `random_swim`, `underwater_movement`, `navigation.generic`: in a pool the
/// dolphin, the axolotl and the turtle swim about, showing `SWIMMING`, and
/// stay in it.
#[test]
fn shore_animals_swim_about() {
    for identifier in [DOLPHIN, AXOLOTL, TURTLE] {
        let mut a = pool(3, GameMode::Creative, false);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        let mob = a.adult(identifier, MIDDLE);
        let goal = *a.world().get::<RandomSwimGoal>(mob).unwrap();
        calm(&mut a, mob);
        a.world()
            .entity_mut(mob)
            .insert(goal)
            .remove::<SwimIdleGoal>();
        let (mut travelled, mut showed) = (0.0, false);
        let mut last = MIDDLE;
        for _ in 0..1500 {
            a.ticks(1);
            let feet = a.feet(mob);
            travelled += feet.distance(last);
            last = feet;
            showed |= flag(&mut a, mob, actor_flags::SWIMMING);
            assert!(
                (3.0..=20.0).contains(&feet.x)
                    && (64.0..=71.5).contains(&feet.y)
                    && (-7.0..=8.0).contains(&feet.z),
                "{identifier} left the pool: {feet}"
            );
        }
        assert!(travelled > 8.0 && showed, "{identifier}: {travelled}");
    }
}

/// `swim_idle`: an axolotl that always idles stays where it is although it
/// would swim about.
#[test]
fn an_idling_axolotl_stays_in_place() {
    for idles in [true, false] {
        let mut a = pool(4, GameMode::Creative, false);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        let mob = a.adult(AXOLOTL, MIDDLE);
        if idles {
            let mut goal = a.world().get_mut::<SwimIdleGoal>(mob).unwrap();
            goal.success_rate = 1.0;
        } else {
            a.world().entity_mut(mob).remove::<SwimIdleGoal>();
        }
        let strayed = strays(&mut a, mob, if idles { 90 } else { 1000 });
        assert_eq!(strayed < 0.5, idles, "{strayed}");
    }
}

/// `look_at_player`: each turns its head to a player four blocks away; the
/// dolphin's `random_look_around` turns it without one.
#[test]
fn shore_animals_look_at_a_player() {
    let head_off = |a: &mut Arena, mob: Entity, yaw: f32| {
        let rotation = *a.world().get::<Rotation>(mob).unwrap();
        ((rotation.head_yaw - yaw + 540.0).rem_euclid(360.0) - 180.0).abs()
    };
    for identifier in ALL {
        let mut a = pool(5, GameMode::Creative, false);
        let mob = calm_adult(&mut a, identifier, MIDDLE);
        a.move_player(MIDDLE + DVec3::X * 4.0);
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, -90.0) < 5.0
        });
        assert!(looked, "{identifier} never looked at the player");
    }
    let mut a = pool(6, GameMode::Creative, false);
    a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
    let mob = a.adult(DOLPHIN, MIDDLE);
    let goal = a.world().get::<RandomLookAroundGoal>(mob).unwrap().clone();
    calm(&mut a, mob);
    a.world()
        .entity_mut(mob)
        .insert(goal)
        .remove::<LookAtPlayerGoal>();
    let looked = (0..3000).any(|_| {
        a.ticks(1);
        head_off(&mut a, mob, 0.0) > 5.0
    });
    assert!(looked, "the dolphin never looked around");
}

/// `tempt` and `jump.static`: each of the three that walk comes to a player
/// that holds its food, up a block too; not without the goal.
#[test]
fn shore_animals_follow_their_food_up_a_block() {
    let stone = block("minecraft:stone");
    for ((identifier, food), tempted) in WALKERS.into_iter().flat_map(|w| [(w, true), (w, false)]) {
        let mut a = field(7, GameMode::Creative, 1, move |pos| {
            (pos.y == 64 && pos.x >= 4).then_some(stone)
        });
        a.move_player(DVec3::new(8.5, SURFACE + 1.0, 0.5));
        a.hold(food, 1);
        let mob = calm_adult(&mut a, identifier, GROUND);
        if !tempted {
            a.world().entity_mut(mob).remove::<TemptGoal>();
        }
        let up = (0..if tempted { 3000 } else { 300 }).any(|_| {
            a.ticks(1);
            let feet = a.feet(mob);
            feet.y > SURFACE + 0.99 && feet.x > 4.0
        });
        assert_eq!(up, tempted, "{identifier} at {}", a.feet(mob));
    }
}

/// `panic`: a hurt frog runs, a hurt baby dolphin darts off; without the
/// goal they stay.
#[test]
fn hurt_frogs_and_baby_dolphins_panic() {
    for (identifier, panics) in [
        (FROG, true),
        (FROG, false),
        (DOLPHIN, true),
        (DOLPHIN, false),
    ] {
        let (mut a, start) = if identifier == FROG {
            (dry_field(8, GameMode::Creative), GROUND)
        } else {
            (pool(8, GameMode::Creative, false), MIDDLE)
        };
        a.move_player(FAR);
        let mob = a.spawn(identifier, start, identifier == DOLPHIN);
        calm(&mut a, mob);
        a.world().entity_mut(mob).remove::<FollowParentGoal>();
        if !panics {
            a.world().entity_mut(mob).remove::<PanicGoal>();
        }
        let mut farthest = 0.0f64;
        for _ in 0..6 {
            combat::hurt_mob(a.world(), mob, hit(0.0, ActorDamageCause::EntityAttack));
            farthest = farthest.max(strays(&mut a, mob, 30));
        }
        let away = a.feet(mob).distance(start).max(farthest);
        assert_eq!(away > 1.0, panics, "{identifier}: {away}");
    }
}

/// `breedable`, `behavior.breed`, `offspring` and `on_bred`: two fed axolotls
/// have a baby, two fed frogs one pregnancy and no baby; both leave
/// experience.
#[test]
fn fed_pairs_breed() {
    for (identifier, food) in [WALKERS[0], WALKERS[2]] {
        let mut a = dry_field(9, GameMode::Creative);
        let parents =
            [GROUND, GROUND + DVec3::X * 2.0].map(|feet| calm_adult(&mut a, identifier, feet));
        a.hold(food, 2);
        a.move_player(GROUND + DVec3::new(1.0, 0.0, 1.5));
        for parent in parents {
            a.interact(parent);
            assert!(a.world().get::<InLove>(parent).is_some(), "{identifier}");
        }
        // Out of its hand, or they would follow the food.
        a.hold("minecraft:stone", 1);
        a.move_player(FAR);
        let mated = (0..590).any(|_| {
            a.ticks(1);
            parents
                .iter()
                .all(|&parent| a.world().get::<InLove>(parent).is_none())
        });
        assert!(mated, "{identifier}");
        a.ticks(2);
        let babies = others(&mut a, &parents);
        let pregnant = parents
            .iter()
            .filter(|&&parent| {
                let wants = a.world().get::<components::LayEggGoal>(parent).is_some();
                wants || a.world().get::<GoHomeGoal>(parent).is_some()
            })
            .count();
        let expected = if identifier == AXOLOTL {
            (1, 0)
        } else {
            (0, 1)
        };
        assert_eq!((babies.len(), pregnant), expected, "{identifier}");
        let world = a.world();
        let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
        assert!((1..=7).contains(&orbs), "{identifier}: {orbs}");
    }
}

/// `spawn_egg_interaction`, `is_baby`, `scale`, `collision_box`,
/// `follow_parent` and `ageable`: an adult's own egg makes a small baby that
/// keeps to it (the dolphin's and the axolotl's), is brought on by its food
/// and grows up.
#[test]
fn shore_animals_have_babies_that_follow_and_grow_up() {
    for (identifier, food, small, grown, follows) in [
        (DOLPHIN, "minecraft:cod", 0.9 * 0.65, 0.9, true),
        (AXOLOTL, WALKERS[0].1, 0.75 * 0.5, 0.75, true),
        (TURTLE, WALKERS[1].1, 4.0 * 0.16, 1.2, false),
    ] {
        let mut a = pool(10, GameMode::Creative, false);
        let adult = calm_adult(&mut a, identifier, MIDDLE - DVec3::X * 6.0);
        a.world().entity_mut(adult).remove::<ai::MobBrain>();
        a.hold(&format!("{identifier}_spawn_egg"), 1);
        a.move_player(MIDDLE - DVec3::X * 5.0);
        a.interact(adult);
        let born = others(&mut a, &[adult]);
        assert_eq!(born.len(), 1, "{identifier}");
        let baby = born[0];
        assert!(flag(&mut a, baby, actor_flags::BABY), "{identifier}");
        let width = |a: &mut Arena| a.world().get::<PhysicsBody>(baby).unwrap().width;
        assert!((width(&mut a) - small).abs() < 1.0e-6, "{identifier}");

        let remaining = |a: &mut Arena| {
            let now = a.world().resource::<TickCounter>().current;
            let age = *a.world().get::<BabyAge>(baby).unwrap();
            age.remaining(now).unwrap()
        };
        let before = remaining(&mut a);
        a.hold(food, 1);
        a.interact(baby);
        assert_eq!(before - remaining(&mut a), 2400, "{identifier}: a tenth");
        a.move_player(FAR);
        if follows {
            calm(&mut a, baby);
            a.world().get_mut::<Position>(baby).unwrap().0 = MIDDLE + DVec3::X * 1.5;
            let came = (0..900).any(|_| {
                a.ticks(1);
                let parent = a.feet(adult);
                a.feet(baby).distance(parent) < 3.2
            });
            assert!(came, "{identifier} baby at {}", a.feet(baby));
        }
        let now = a.world().resource::<TickCounter>().current;
        a.world()
            .entity_mut(baby)
            .insert(BabyAge::Growing { grow_tick: now + 1 });
        a.ticks(4);
        assert!(!flag(&mut a, baby, actor_flags::BABY), "{identifier}");
        assert!((width(&mut a) - grown).abs() < 1.0e-6, "{identifier}");
    }
}

/// `hurt_by_target`, `on_target_acquired`, `angry`, `melee_box_attack` and
/// `attack`: a dolphin a survival player hits turns on it, angry, and hurts
/// it.
#[test]
fn a_dolphin_fights_back() {
    let mut a = pool(11, GameMode::Survival, false);
    let dolphin = calm_adult(&mut a, DOLPHIN, MIDDLE);
    a.ticks(2);
    punch(&mut a, dolphin);
    // A swimmer goes to the bottom of the block its target's feet are in, and
    // its bite reaches no higher than its back: feet at the top of a block are
    // out of its reach (what BDS does there is not measured).
    a.move_player(MIDDLE - DVec3::X * 2.0 - DVec3::Y * 0.7);
    let player = a.player;
    a.world().get_mut::<Health>(player).unwrap().current = 20.0;
    let bitten = (0..300).any(|_| {
        a.ticks(1);
        a.world().get::<Health>(player).unwrap().current <= 17.5
    });
    assert!(bitten, "the dolphin is at {}", a.feet(dolphin));
    assert_eq!(a.world().get::<AttackTarget>(dolphin).unwrap().0, player);
    assert!(flag(&mut a, dolphin, actor_flags::ANGRY));
}

/// `hurt_by_target`: a turtle a survival player hits takes it as its target,
/// though it has no attack.
#[test]
fn a_hit_turtle_remembers_who_hit_it() {
    let mut a = dry_field(18, GameMode::Survival);
    let turtle = calm_adult(&mut a, TURTLE, GROUND);
    a.ticks(2);
    punch(&mut a, turtle);
    a.ticks(2);
    let player = a.player;
    let target = a.world().get::<AttackTarget>(turtle).map(|target| target.0);
    assert_eq!(target, Some(player));
}

/// `loot`, `experience_reward`: over many kills by a player the dolphin
/// drops fish and the turtle seagrass, the other two nothing, and each gives
/// 1 to 3 experience.
#[test]
fn shore_animals_drop_their_loot_and_experience() {
    for (identifier, item) in [
        (DOLPHIN, Some("minecraft:cod")),
        (TURTLE, Some("minecraft:seagrass")),
        (AXOLOTL, None),
        (FROG, None),
    ] {
        let mut a = dry_field(12, GameMode::Survival);
        let mut dropped = false;
        for _ in 0..15 {
            let mob = a.adult(identifier, GROUND);
            a.world().get_mut::<Health>(mob).unwrap().current = 0.5;
            punch(&mut a, mob);
            assert!(a.world().get::<Dead>(mob).is_some(), "{identifier}");
            for (drop, _) in a.take_drops() {
                assert_eq!(Some(&*drop), item, "{identifier}");
                dropped = true;
            }
            a.ticks(u64::from(constants::DEATH_TICKS) + 1);
            let world = a.world();
            let orbs: Vec<(Entity, u32)> = world
                .query::<(Entity, &XpOrb)>()
                .iter(world)
                .map(|(orb, xp)| (orb, xp.value))
                .collect();
            let experience: u32 = orbs.iter().map(|(_, value)| value).sum();
            assert!((1..=3).contains(&experience), "{identifier}: {experience}");
            for (orb, _) in orbs {
                world.despawn(orb);
            }
        }
        assert_eq!(dropped, item.is_some(), "{identifier}");
    }
}

/// `hurt_on_condition` and `health`: lava kills each. `damage_sensor`: a
/// spark of lightning kills an axolotl and a turtle outright, and a frog
/// takes five less from a fall.
#[test]
fn shore_animals_are_hurt_as_their_definitions_say() {
    for identifier in ALL {
        let mut a = dry_field(13, GameMode::Creative);
        for x in 0..=2 {
            for z in 0..=2 {
                a.set_block(IVec3::new(x, 64, z), "minecraft:lava");
            }
        }
        let mob = a.adult(identifier, DVec3::new(1.5, SURFACE, 1.5));
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        let dead = (0..300).any(|_| {
            a.ticks(1);
            let world = a.world();
            world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some()
        });
        assert!(dead, "{identifier} lived in lava");
    }
    let mut a = dry_field(14, GameMode::Creative);
    for (identifier, cause, damage, left) in [
        (AXOLOTL, ActorDamageCause::Lightning, 1.0, 0.0),
        (TURTLE, ActorDamageCause::Lightning, 1.0, 0.0),
        (FROG, ActorDamageCause::Fall, 7.0, 8.0),
        (FROG, ActorDamageCause::Contact, 7.0, 3.0),
    ] {
        let mob = a.adult(identifier, GROUND);
        combat::hurt_mob(a.world(), mob, hit(damage, cause));
        let health = a.world().get::<Health>(mob).unwrap().current;
        assert_eq!(health, left, "{identifier}, {cause:?}");
        a.world().despawn(mob);
    }
}

/// `type_family`, `despawn`, `pushable_by_entity` and
/// `ambient_sound_interval`: their families; two in one place push apart;
/// far from every player they go; the dolphin and the axolotl sound
/// different in water.
#[test]
fn shore_animals_share_the_common_components() {
    let families: [(&str, &[&str], &str); 4] = [
        (DOLPHIN, &["aquatic", "dolphin", "mob"], "fish"),
        (AXOLOTL, &["aquatic", "axolotl", "mob"], "fish"),
        (TURTLE, &["aquatic", "turtle", "mob"], "baby_turtle"),
        (FROG, &["frog", "mob"], "aquatic"),
    ];
    for (identifier, belongs, absent) in families {
        let mut a = dry_field(15, GameMode::Creative);
        let pair =
            [GROUND, GROUND + DVec3::X * 0.2].map(|feet| calm_adult(&mut a, identifier, feet));
        let world = a.world();
        for family in belongs {
            assert!(is_family(world, pair[0], family), "{identifier}: {family}");
        }
        assert!(!is_family(world, pair[0], absent), "{identifier}");
        a.ticks(40);
        let apart = a.feet(pair[0]).distance(a.feet(pair[1]));
        assert!(apart > 0.3, "{identifier}: {apart} apart");
        let kept = pair[1];
        a.world().entity_mut(kept).insert(state::Persistent);
        a.move_player(DVec3::new(300.5, SURFACE, 0.5));
        a.ticks(2);
        assert!(a.world().get_entity(pair[0]).is_err(), "{identifier}");
        assert!(a.world().get_entity(kept).is_ok(), "{identifier}");
    }
    for (identifier, wet) in [
        (DOLPHIN, "ambient.in.water"),
        (AXOLOTL, "ambient.in.water"),
        (FROG, "ambient"),
    ] {
        let mut a = pool(16, GameMode::Creative, false);
        for (feet, expected) in [(MIDDLE, wet), (DVec3::new(-4.5, SURFACE, 0.5), "ambient")] {
            let mob = calm_adult(&mut a, identifier, feet);
            // It first looks for the name 80 ticks after it spawned.
            for _ in 0..90 {
                a.world()
                    .entity_mut(mob)
                    .insert((Position(feet), Velocity(DVec3::ZERO)));
                a.ticks(1);
            }
            let world = a.world();
            let metadata = world.get::<EntityMetadata>(mob).unwrap();
            let Some(DataItemEntryPayload::DataItemStringPayload(name)) =
                metadata.get(ids::AMBIENT_SOUND_EVENT_NAME)
            else {
                panic!("{identifier} has no ambient sound");
            };
            assert_eq!(name.value.to_string(), expected, "{identifier} at {feet}");
            world.despawn(mob);
        }
    }
}

/// `water_movement`: a turtle's push in water dies down at its own 0.9 a
/// tick, an axolotl's at the water's 0.8.
#[test]
fn a_turtle_glides_farther_in_water() {
    for (identifier, kept) in [(TURTLE, 0.9), (AXOLOTL, 0.8)] {
        let mut a = pool(17, GameMode::Creative, false);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        let mob = a.adult(identifier, MIDDLE);
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        a.ticks(1);
        a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::X * 0.2;
        a.ticks(1);
        let left = a.world().get::<Velocity>(mob).unwrap().0.x / 0.2;
        assert!((left - kept).abs() < 1.0e-6, "{identifier} keeps {left}");
    }
}
