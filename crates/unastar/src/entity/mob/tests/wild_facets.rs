//! Shared behaviour of the wild land animals ([`rabbit`](super::rabbit),
//! [`goat`](super::goat), [`armadillo`](super::armadillo),
//! [`fox`](super::fox), [`panda`](super::panda),
//! [`sniffer`](super::sniffer), [`strider`](super::strider), the camel of
//! [`pack_animals`](super::pack_animals)), checked animal by animal with the
//! values of its vanilla definition, so a parity sub-row
//! `<mob>/<component>` names a test that exercises that mob.

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, block};
use super::rabbit::{adult_with_variant, field, others};
use crate::entity::components::{GameMode, Health, OnGround, PhysicsBody, Position, Rotation};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{
    AvoidMobTypeGoal, BreedableConfig, KnockbackPower, LookAroundAndSitGoal, LookAtPlayerGoal,
    RandomLookAroundGoal, RandomStrollGoal,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::state::{Dead, InLove};
use crate::entity::mob::*;
use crate::entity::xp_orb::XpOrb;

const RABBIT: &str = "minecraft:rabbit";
const GOAT: &str = "minecraft:goat";
const ARMADILLO: &str = "minecraft:armadillo";
const FOX: &str = "minecraft:fox";
const PANDA: &str = "minecraft:panda";
const SNIFFER: &str = "minecraft:sniffer";
const STRIDER: &str = "minecraft:strider";
const CAMEL: &str = "minecraft:camel";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const FAR: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);

/// Each animal, what it eats and how wide its adult's and its baby's box is.
const ANIMALS: [(&str, &str, f64, f64); 8] = [
    (RABBIT, "minecraft:carrot", 0.816_666_66 * 0.6, 0.6 * 0.4),
    (GOAT, "minecraft:wheat", 0.9, 0.9 * 0.5),
    (ARMADILLO, "minecraft:spider_eye", 0.7, 0.7 * 0.6),
    // The cub's box is 0.72 at half its size.
    (FOX, "minecraft:sweet_berries", 0.6, 0.72 * 0.5),
    (PANDA, "minecraft:bamboo", 1.3, 1.3 * 0.4),
    (SNIFFER, "minecraft:torchflower_seeds", 1.9, 1.9 * 0.45),
    (STRIDER, "minecraft:warped_fungus", 0.9, 0.9 * 0.5),
    (CAMEL, "minecraft:cactus", 1.7, 2.11 * 0.45),
];

/// What `loot_tables/entities/fox_equipment.json` gives a fox.
const FOX_ITEMS: [&str; 7] = [
    "minecraft:emerald",
    "minecraft:egg",
    "minecraft:rabbit_foot",
    "minecraft:rabbit_hide",
    "minecraft:wheat",
    "minecraft:leather",
    "minecraft:feather",
];

/// A plain field with the player in `mode` far from its middle.
fn quiet_field(seed: u64, mode: GameMode) -> Arena {
    let mut a = field(seed, mode, 2, |_| None);
    a.move_player(FAR);
    a
}

/// An adult that neither wanders nor minds players nor sits down.
fn calm(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = if identifier == PANDA {
        // One without a personality: an aggressive panda does not panic.
        adult_with_variant(a, identifier, feet, 0)
    } else {
        a.adult(identifier, feet)
    };
    a.world().entity_mut(mob).remove::<(
        RandomStrollGoal,
        RandomLookAroundGoal,
        AvoidMobTypeGoal,
        LookAroundAndSitGoal,
    )>();
    mob
}

fn is_baby(a: &mut Arena, mob: Entity) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(actor_flags::BABY).unwrap()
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

/// `physics`, `collision_box`: dropped from six blocks up it lands on the
/// floor and stays there. `behavior.random_stroll`, `navigation.walk`,
/// `movement`: left alone, it walks somewhere.
#[test]
fn wild_animals_land_and_stroll() {
    for (identifier, _, width, _) in ANIMALS {
        let mut a = quiet_field(40, GameMode::Creative);
        let mob = calm(&mut a, identifier, GROUND + DVec3::Y * 6.0);
        // The fall costs 3 health, all a rabbit has.
        a.world().entity_mut(mob).insert(Health::new(100.0));
        a.ticks(60);
        assert_eq!(a.feet(mob).y, SURFACE, "{identifier}");
        assert!(a.world().get::<OnGround>(mob).unwrap().0, "{identifier}");
        let body = a.world().get::<PhysicsBody>(mob).unwrap().width;
        assert!((body - width).abs() < 1.0e-6, "{identifier}: {body} wide");

        a.world().despawn(mob);
        let mob = a.adult(identifier, GROUND);
        let strolled = (0..6000).any(|_| {
            a.ticks(1);
            a.feet(mob).distance(GROUND) > 1.0
        });
        assert!(strolled, "{identifier} never strolled");
    }
}

fn head_off(a: &mut Arena, mob: Entity, yaw: f32) -> f32 {
    let rotation = *a.world().get::<Rotation>(mob).unwrap();
    ((rotation.head_yaw - yaw + 540.0).rem_euclid(360.0) - 180.0).abs()
}

/// `behavior.look_at_player` turns the head to a player four blocks away;
/// `behavior.random_look_around` (the rabbit has none) turns it by itself.
#[test]
fn wild_animals_look_at_players_and_around() {
    for (identifier, ..) in ANIMALS {
        let mut a = quiet_field(41, GameMode::Creative);
        let mob = calm(&mut a, identifier, GROUND);
        a.move_player(GROUND + DVec3::X * 4.0);
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, -90.0) < 1.0
        });
        assert!(looked, "{identifier} never looked at the player");
        if identifier == RABBIT {
            continue;
        }
        let mob = a.adult(identifier, GROUND);
        a.world()
            .entity_mut(mob)
            .remove::<(RandomStrollGoal, LookAtPlayerGoal)>();
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, 0.0) > 5.0
        });
        assert!(looked, "{identifier} never looked around");
    }
}

/// `behavior.float`: it rises from the floor of a pool. (The strider has none:
/// water hurts it.)
#[test]
fn wild_animals_float() {
    let water = block("minecraft:water");
    for (identifier, ..) in ANIMALS.into_iter().filter(|(id, ..)| *id != STRIDER) {
        let mut a = field(42, GameMode::Creative, 1, |pos| {
            (64..=69).contains(&pos.y).then_some(water)
        });
        let mob = calm(&mut a, identifier, GROUND);
        a.ticks(150);
        let feet = a.feet(mob);
        assert!(feet.y > SURFACE + 3.0, "{identifier} sunk at {feet}");
    }
}

/// `behavior.panic`: a hurt no mob dealt sends it running.
#[test]
fn wild_animals_panic_when_hurt() {
    for (identifier, ..) in ANIMALS {
        let mut a = quiet_field(43, GameMode::Creative);
        let mob = calm(&mut a, identifier, GROUND);
        a.ticks(5);
        let start = a.feet(mob);
        combat::hurt_mob(a.world(), mob, hit(1.0, ActorDamageCause::Magic));
        let (mut panicked, mut ran) = (false, 0.0f64);
        for _ in 0..60 {
            a.ticks(1);
            panicked |= a.world().get::<MobBrain>(mob).unwrap().is_panicking();
            ran = ran.max(a.feet(mob).distance(start));
        }
        assert!(panicked, "{identifier}");
        assert!(ran > 1.0, "{identifier} ran {ran}");
    }
}

/// `behavior.tempt`: it follows a player who holds its food.
#[test]
fn wild_animals_follow_their_food() {
    for (identifier, food, ..) in ANIMALS {
        let mut a = quiet_field(44, GameMode::Creative);
        let mob = calm(&mut a, identifier, GROUND);
        let player = GROUND + DVec3::X * 8.0;
        a.move_player(player);
        a.hold(food, 1);
        let came = (0..600).any(|_| {
            a.ticks(1);
            a.feet(mob).distance(player) < 4.0
        });
        assert!(came, "{identifier} at {}", a.feet(mob));
    }
}

/// `jump.static`: every animal but the rabbit, whose jump is in `rabbit`,
/// jumps a block to reach its food; `variable_max_auto_step`: a camel steps
/// up it.
#[test]
fn goats_and_armadillos_jump_up_a_block() {
    let stone = block("minecraft:stone");
    for (identifier, food, ..) in &ANIMALS[1..] {
        let mut a = field(45, GameMode::Creative, 1, |pos| {
            (pos.y == 64 && pos.x >= 4).then_some(stone)
        });
        let mob = calm(&mut a, identifier, GROUND);
        a.move_player(DVec3::new(8.5, SURFACE + 1.0, 0.5));
        a.hold(food, 1);
        let climbed = (0..600).any(|_| {
            a.ticks(1);
            a.feet(mob).y == SURFACE + 1.0
        });
        assert!(climbed, "{identifier} at {}", a.feet(mob));
    }
}

/// `breedable`, `behavior.breed`, `offspring` and
/// `experience_reward.on_bred`: two fed adults meet, have one baby of their
/// kind and leave experience. (Sniffers lay an egg: `sniffer`.)
#[test]
fn wild_animals_breed() {
    let bamboo = block("minecraft:bamboo");
    for (identifier, food, ..) in ANIMALS.into_iter().filter(|animal| animal.0 != SNIFFER) {
        // Pandas want eight of bamboo around them.
        let mut a = field(46, GameMode::Survival, 2, |pos| {
            let grove = (-1..=4).contains(&pos.x) && (-4..=-3).contains(&pos.z);
            (identifier == PANDA && grove && pos.y == 64).then_some(bamboo)
        });
        let parents = [
            calm(&mut a, identifier, GROUND),
            calm(&mut a, identifier, GROUND + DVec3::X * 3.0),
        ];
        a.hold(food, 2);
        a.move_player(GROUND + DVec3::X * 1.5);
        for parent in parents {
            a.interact(parent);
            assert!(a.world().get::<InLove>(parent).is_some(), "{identifier}");
        }
        a.move_player(FAR);
        let mut born = Vec::new();
        for _ in 0..590 {
            a.ticks(1);
            born = others(&mut a, &parents);
            if !born.is_empty() {
                break;
            }
        }
        assert_eq!(born.len(), 1, "{identifier}");
        assert!(is_baby(&mut a, born[0]), "{identifier}");
        let world = a.world();
        assert_eq!(
            &*world.get::<MobKind>(born[0]).unwrap().0.identifier,
            identifier
        );
        let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
        assert!((1..=7).contains(&orbs), "{identifier}: {orbs}");
    }
}

/// `spawn_egg_interaction`, `is_baby`, `scale`, `behavior.follow_parent` and
/// `ageable`: an adult's own egg makes a small baby that comes to its
/// parent, grows faster fed, stops at a golden dandelion and grows up into
/// an adult that can breed.
#[test]
fn wild_animals_have_babies_that_follow_and_grow_up() {
    for (identifier, food, _, width) in ANIMALS {
        let mut a = quiet_field(47, GameMode::Survival);
        let adult = calm(&mut a, identifier, GROUND);
        a.world().entity_mut(adult).remove::<MobBrain>();
        a.hold(&format!("{identifier}_spawn_egg"), 1);
        a.move_player(GROUND + DVec3::X * 2.0);
        a.interact(adult);
        a.move_player(FAR);
        let born = others(&mut a, &[adult]);
        assert_eq!(born.len(), 1, "{identifier}");
        let baby = born[0];
        assert!(is_baby(&mut a, baby), "{identifier}");
        let body = a.world().get::<PhysicsBody>(baby).unwrap().width;
        assert!((body - width).abs() < 1.0e-6, "{identifier}: {body}");

        a.world()
            .entity_mut(baby)
            .remove::<(RandomStrollGoal, AvoidMobTypeGoal, LookAroundAndSitGoal)>();
        a.world().get_mut::<Position>(baby).unwrap().0 = GROUND + DVec3::X * 7.0;
        // A snifflet minds its own business.
        let followed = identifier == SNIFFER
            || (0..900).any(|_| {
                a.ticks(1);
                a.feet(baby).distance(GROUND) < 3.5
            });
        assert!(followed, "{identifier} baby at {}", a.feet(baby));

        let remaining = |a: &mut Arena| {
            let now = a.world().resource::<crate::ecs::TickCounter>().current;
            a.world()
                .get::<BabyAge>(baby)
                .unwrap()
                .remaining(now)
                .unwrap()
        };
        let before = remaining(&mut a);
        let feet = a.feet(baby);
        a.move_player(feet + DVec3::X * 2.0);
        a.hold(food, 1);
        a.interact(baby);
        // Snifflets take twice as long to grow up.
        let tenth = if identifier == SNIFFER { 4800 } else { 2400 };
        assert_eq!(before - remaining(&mut a), tenth, "{identifier}: a tenth");
        a.hold("minecraft:golden_dandelion", 2);
        a.interact(baby);
        let paused = remaining(&mut a);
        a.ticks(10);
        assert_eq!(remaining(&mut a), paused, "{identifier}");
        a.interact(baby);
        a.move_player(FAR);
        let now = a.world().resource::<crate::ecs::TickCounter>().current;
        a.world()
            .entity_mut(baby)
            .insert(BabyAge::Growing { grow_tick: now + 2 });
        a.ticks(5);
        assert!(!is_baby(&mut a, baby), "{identifier} never grew up");
        assert!(a.world().get::<BreedableConfig>(baby).is_some());
    }
}

/// `type_family`; `health` and `hurt_on_condition`: lava kills it, but not the
/// strider. `experience_reward` and `loot`: killed by a player it leaves 1 to
/// 3 experience, the rabbit also hide, meat and rarely its foot, the panda
/// bamboo, the strider 2 to 5 string and the fox (`equipment`) what it carried.
#[test]
fn wild_animals_die_as_their_definitions_say() {
    for (identifier, ..) in ANIMALS {
        let lava = block("minecraft:lava");
        let mut a = field(48, GameMode::Creative, 1, |pos| {
            (pos.y == 64).then_some(lava)
        });
        let mob = calm(&mut a, identifier, GROUND);
        let families: (&[&str], &str) = match identifier {
            RABBIT => (&["rabbit", "mob"], "animal"),
            GOAT => (&["goat", "animal"], "mob"),
            ARMADILLO => (&["armadillo", "mob"], "animal"),
            FOX => (&["fox", "mob"], "animal"),
            PANDA => (&["panda"], "mob"),
            STRIDER => (&["strider", "strider_adult", "mob"], "animal"),
            CAMEL => (&["camel", "mob"], "animal"),
            _ => (&["sniffer", "mob"], "animal"),
        };
        for family in families.0 {
            assert!(is_family(a.world(), mob, family), "{identifier} {family}");
        }
        assert!(!is_family(a.world(), mob, families.1), "{identifier}");
        let burned = (0..200).any(|_| {
            a.ticks(1);
            a.world().get::<Dead>(mob).is_some()
        });
        assert_eq!(burned, identifier != STRIDER, "{identifier} in lava");

        let mut a = quiet_field(49, GameMode::Survival);
        a.move_player(GROUND + DVec3::X * 2.0);
        let player = a.player;
        let mut drops = BTreeSet::new();
        for _ in 0..60 {
            let mob = calm(&mut a, identifier, GROUND);
            let world = a.world();
            world.get_mut::<Health>(mob).unwrap().current = 1.0;
            combat::player_attack(world, player, mob, &Default::default());
            assert!(world.get::<Dead>(mob).is_some(), "{identifier}");
            let dropped = a.take_drops();
            if identifier == STRIDER {
                assert!(matches!(&*dropped, [(_, 2..=5)]), "{dropped:?}");
            }
            drops.extend(dropped.into_iter().map(|(name, _)| name));
        }
        a.ticks(21);
        let world = a.world();
        let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
        assert!((60..=180).contains(&orbs), "{identifier}: {orbs} from 60");
        match identifier {
            RABBIT => {
                assert!(drops.contains("minecraft:rabbit"), "{drops:?}");
                assert!(drops.contains("minecraft:rabbit_hide"), "{drops:?}");
                drops.remove("minecraft:rabbit_foot");
                assert_eq!(drops.len(), 2, "{drops:?}");
            }
            // One in five carries something when it appears, and drops it.
            FOX => {
                assert!(!drops.is_empty(), "no fox had an item");
                for drop in &drops {
                    assert!(FOX_ITEMS.contains(&drop.as_str()), "{drop}");
                }
            }
            STRIDER => assert_eq!(Vec::from_iter(drops), ["minecraft:string"]),
            PANDA => assert_eq!(Vec::from_iter(drops), ["minecraft:bamboo"]),
            STRIDER => assert_eq!(Vec::from_iter(drops), ["minecraft:string"]),
            _ => assert!(drops.is_empty(), "{identifier}: {drops:?}"),
        }
    }
}

/// `despawn` and `pushable_by_entity`: kept near a player, gone at once 200
/// blocks from it; two in one spot push each other apart.
#[test]
fn wild_animals_push_apart_and_despawn_far_from_players() {
    for (identifier, ..) in ANIMALS {
        let mut a = quiet_field(50, GameMode::Creative);
        let pair = [
            calm(&mut a, identifier, GROUND),
            calm(&mut a, identifier, GROUND + DVec3::X * 0.2),
        ];
        a.ticks(40);
        let apart = a.feet(pair[0]).distance(a.feet(pair[1]));
        assert!(apart > 0.3, "{identifier}: {apart} apart");
        a.move_player(DVec3::new(200.5, SURFACE, 0.5));
        a.ticks(1);
        for mob in pair {
            // `persistent`: a sniffer never leaves.
            let stays = a.world().get_entity(mob).is_ok();
            assert_eq!(stays, identifier == SNIFFER, "{identifier}");
        }
    }
}
