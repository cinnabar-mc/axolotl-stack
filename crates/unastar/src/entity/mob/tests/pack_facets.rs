//! What the camel husk, the llama and the trader llama share with other mobs,
//! checked mob by mob with the values of its vanilla definition, so a parity
//! sub-row `<mob>/<component>` names a test that exercises that mob. The camel
//! is among the animals of [`wild_facets`](super::wild_facets); what the four
//! do alone is in [`pack_animals`](super::pack_animals).

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, block};
use super::rabbit::{field, others};
use crate::ecs::TickCounter;
use crate::entity::components::{
    GameMode, Health, MainInventory, OnGround, PhysicsBody, Position, Rotation,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{
    KnockbackPower, LeashableToConfig, LookAroundAndSitGoal, LookAtPlayerGoal,
    RandomLookAroundGoal, RandomStrollGoal, TamemountConfig,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::state::Dead;
use crate::entity::mob::*;
use crate::entity::riding::riders_of;
use crate::entity::xp_orb::XpOrb;

const CAMEL_HUSK: &str = "minecraft:camel_husk";
const LLAMA: &str = "minecraft:llama";
const TRADER_LLAMA: &str = "minecraft:trader_llama";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const FAR: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);

/// Each mob, what it follows a player for, and its adult box width.
const MOBS: [(&str, &str, f64); 3] = [
    (CAMEL_HUSK, "minecraft:rabbit_foot", 1.7),
    (LLAMA, "minecraft:hay_block", 0.9),
    (TRADER_LLAMA, "minecraft:hay_block", 0.9),
];
const LLAMAS: [&str; 2] = [LLAMA, TRADER_LLAMA];

/// A plain field with the player in `mode` far from its middle.
fn quiet_field(seed: u64, mode: GameMode) -> Arena {
    let mut a = field(seed, mode, 2, |_| None);
    a.move_player(FAR);
    a
}

/// `mob` neither wanders nor sits down by itself.
fn settle(a: &mut Arena, mob: Entity) {
    a.world()
        .entity_mut(mob)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal, LookAroundAndSitGoal)>();
}

fn calm(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    settle(a, mob);
    mob
}

fn is_baby(a: &mut Arena, mob: Entity) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(actor_flags::BABY).unwrap()
}

fn width(a: &mut Arena, mob: Entity) -> f64 {
    a.world().get::<PhysicsBody>(mob).unwrap().width
}

/// `physics`, `collision_box`: dropped from six blocks up it lands on the
/// floor and stays there. `behavior.random_stroll`, `navigation.walk`,
/// `movement`: left alone, it walks somewhere.
#[test]
fn pack_mobs_land_and_stroll() {
    for (identifier, _, wide) in MOBS {
        let mut a = quiet_field(140, GameMode::Creative);
        let mob = calm(&mut a, identifier, GROUND + DVec3::Y * 6.0);
        a.ticks(60);
        assert_eq!(a.feet(mob).y, SURFACE, "{identifier}");
        assert!(a.world().get::<OnGround>(mob).unwrap().0, "{identifier}");
        assert!((width(&mut a, mob) - wide).abs() < 1.0e-6, "{identifier}");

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
/// `behavior.random_look_around` turns it by itself.
#[test]
fn pack_mobs_look_at_players_and_around() {
    for (identifier, ..) in MOBS {
        let mut a = quiet_field(141, GameMode::Creative);
        let mob = calm(&mut a, identifier, GROUND);
        a.move_player(GROUND + DVec3::X * 4.0);
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, -90.0) < 1.0
        });
        assert!(looked, "{identifier} never looked at the player");

        a.world().despawn(mob);
        let mob = a.adult(identifier, GROUND);
        a.world()
            .entity_mut(mob)
            .remove::<(RandomStrollGoal, LookAtPlayerGoal, LookAroundAndSitGoal)>();
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, 0.0) > 5.0
        });
        assert!(looked, "{identifier} never looked around");
    }
}

/// `behavior.float`: it rises from the floor of a pool.
#[test]
fn pack_mobs_float() {
    let water = block("minecraft:water");
    for (identifier, ..) in MOBS {
        let mut a = field(142, GameMode::Creative, 1, |pos| {
            (64..=69).contains(&pos.y).then_some(water)
        });
        let mob = calm(&mut a, identifier, GROUND);
        a.ticks(150);
        let feet = a.feet(mob);
        assert!(feet.y > SURFACE + 3.0, "{identifier} sunk at {feet}");
    }
}

/// `behavior.panic`: a hurt no mob dealt sends a llama running.
#[test]
fn llamas_panic_when_hurt() {
    for identifier in LLAMAS {
        let mut a = quiet_field(143, GameMode::Creative);
        let mob = calm(&mut a, identifier, GROUND);
        a.ticks(5);
        let start = a.feet(mob);
        let hit = combat::Hit {
            damage: 1.0,
            cause: ActorDamageCause::Magic,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        combat::hurt_mob(a.world(), mob, hit);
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

/// `behavior.tempt`: it follows a player who holds its food, up a block too:
/// a llama by a jump (`jump.static`), the camel husk in its stride
/// (`variable_max_auto_step`).
#[test]
fn pack_mobs_follow_their_food_up_a_block() {
    let stone = block("minecraft:stone");
    for (identifier, food, _) in MOBS {
        let mut a = field(144, GameMode::Creative, 1, |pos| {
            (pos.y == 64 && pos.x >= 4).then_some(stone)
        });
        let mob = calm(&mut a, identifier, GROUND);
        let player = DVec3::new(8.5, SURFACE + 1.0, 0.5);
        a.move_player(player);
        a.hold(food, 1);
        let came = (0..600).any(|_| {
            a.ticks(1);
            let feet = a.feet(mob);
            feet.y == SURFACE + 1.0 && feet.distance(player) < 4.0
        });
        assert!(came, "{identifier} at {}", a.feet(mob));
    }
}

/// `healable`: food heals a hurt one by what its definition says and is eaten.
#[test]
fn food_heals_hurt_pack_animals() {
    for (identifier, food, heals) in [
        ("minecraft:camel", "minecraft:cactus", 2.0),
        (CAMEL_HUSK, "minecraft:rabbit_foot", 2.0),
        (LLAMA, "minecraft:wheat", 2.0),
        (LLAMA, "minecraft:hay_block", 10.0),
        (TRADER_LLAMA, "minecraft:wheat", 2.0),
        (TRADER_LLAMA, "minecraft:hay_block", 10.0),
    ] {
        let mut a = quiet_field(145, GameMode::Survival);
        let mob = calm(&mut a, identifier, GROUND);
        a.move_player(GROUND + DVec3::X * 2.0);
        a.world().get_mut::<Health>(mob).unwrap().current = 3.0;
        a.hold(food, 2);
        a.interact(mob);
        let health = a.world().get::<Health>(mob).unwrap().current;
        assert_eq!(health, 3.0 + heals, "{identifier} on {food}");
        let player = a.player;
        let inventory = a.world().get::<MainInventory>(player).unwrap();
        let left = inventory.0.item(0).map_or(0, |stack| stack.count);
        assert_eq!(left, 1, "{identifier} ate one {food}");
    }
}

/// `spawn_egg_interaction`, `is_baby`, `scale`, `behavior.follow_parent` and
/// `ageable`: a llama's own egg makes a small one that comes to its parent,
/// grows by a tenth on wheat and nine tenths on hay, and is then a wild adult.
#[test]
fn llamas_have_young_that_follow_and_grow_up() {
    for identifier in LLAMAS {
        let mut a = quiet_field(146, GameMode::Survival);
        let adult = calm(&mut a, identifier, GROUND);
        a.world().entity_mut(adult).remove::<MobBrain>();
        a.hold(&format!("{identifier}_spawn_egg"), 1);
        a.move_player(GROUND + DVec3::X * 2.0);
        a.interact(adult);
        a.move_player(FAR);
        let born = others(&mut a, &[adult]);
        let [cria] = born[..] else {
            panic!("{identifier}: {} young", born.len());
        };
        assert!(is_baby(&mut a, cria), "{identifier}");
        assert!((width(&mut a, cria) - 0.45).abs() < 1.0e-6, "{identifier}");
        assert!(a.world().get::<TamemountConfig>(cria).is_none());

        settle(&mut a, cria);
        a.world().get_mut::<Position>(cria).unwrap().0 = GROUND + DVec3::X * 7.0;
        let followed = (0..900).any(|_| {
            a.ticks(1);
            a.feet(cria).distance(GROUND) < 3.5
        });
        assert!(followed, "{identifier} young at {}", a.feet(cria));

        let feet = a.feet(cria);
        a.move_player(feet + DVec3::X * 2.0);
        let remaining = |a: &mut Arena| {
            let now = a.world().resource::<TickCounter>().current;
            let age = *a.world().get::<BabyAge>(cria).unwrap();
            age.remaining(now).unwrap()
        };
        let before = remaining(&mut a);
        a.hold("minecraft:wheat", 1);
        a.interact(cria);
        assert_eq!(before - remaining(&mut a), 2400, "{identifier}");
        a.hold("minecraft:hay_block", 1);
        a.interact(cria);
        a.move_player(FAR);
        a.ticks(5);
        assert!(!is_baby(&mut a, cria), "{identifier} never grew up");
        assert!(a.world().get::<TamemountConfig>(cria).is_some(), "wild");
        assert!(a.world().get::<LeashableToConfig>(cria).is_some());
    }
}

/// `behavior.mount_pathing`: the camel husk takes its riders to the player
/// they are after.
#[test]
fn a_camel_husk_takes_its_riders_to_their_target() {
    let mut a = field(147, GameMode::Survival, 1, |_| None);
    let player = a.player;
    a.world()
        .entity_mut(player)
        .insert(Health::new(1_000_000.0));
    let goal = DVec3::new(12.5, SURFACE, 0.5);
    a.move_player(goal);
    let reference: ActorReference = "minecraft:camel_husk<minecraft:spawn_with_rider>"
        .parse()
        .unwrap();
    let mob = spawn_mob_as(a.world(), &reference, GROUND, 0.0, SpawnCause::Spawned).unwrap();
    settle(&mut a, mob);
    let came = (0..900).any(|_| {
        a.ticks(1);
        a.feet(mob).distance(goal) < 3.0
    });
    assert!(came, "it is at {}", a.feet(mob));
    assert_eq!(riders_of(a.world(), mob).len(), 2);
}

/// `type_family`; `hurt_on_condition`: lava kills it. `experience_reward` and
/// `loot`: killed by a player it leaves 1 to 3 experience and what its table
/// says.
#[test]
fn pack_mobs_die_as_their_definitions_say() {
    let lava = block("minecraft:lava");
    for (identifier, ..) in MOBS {
        let mut a = field(148, GameMode::Creative, 1, |pos| {
            (pos.y == 64).then_some(lava)
        });
        let mob = calm(&mut a, identifier, GROUND);
        let (families, item, most): (&[&str], _, _) = match identifier {
            CAMEL_HUSK => (
                &["camel_husk", "mob", "undead"],
                "minecraft:rotten_flesh",
                3,
            ),
            LLAMA => (&["llama", "mob"], "minecraft:leather", 2),
            _ => (&["trader_llama", "llama", "mob"], "minecraft:leather", 2),
        };
        for family in families {
            assert!(is_family(a.world(), mob, family), "{identifier} {family}");
        }
        assert!(!is_family(a.world(), mob, "monster"), "{identifier}");
        let trader = is_family(a.world(), mob, "trader_llama");
        assert_eq!(trader, identifier == TRADER_LLAMA);
        let burned = (0..200).any(|_| {
            a.ticks(1);
            let world = a.world();
            world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some()
        });
        assert!(burned, "{identifier} lives in lava");

        let mut a = quiet_field(149, GameMode::Survival);
        a.move_player(GROUND + DVec3::X * 2.0);
        let player = a.player;
        let mut counts = BTreeSet::new();
        for _ in 0..60 {
            let mob = calm(&mut a, identifier, GROUND);
            let world = a.world();
            world.get_mut::<Health>(mob).unwrap().current = 1.0;
            combat::player_attack(world, player, mob, &Default::default());
            assert!(world.get::<Dead>(mob).is_some(), "{identifier}");
            let dropped = a.take_drops();
            assert!(dropped.iter().all(|(name, _)| name == item), "{dropped:?}");
            counts.insert(dropped.iter().map(|(_, count)| count).sum::<u32>());
        }
        let least = if identifier == CAMEL_HUSK { 2 } else { 0 };
        let all: BTreeSet<u32> = (least..=most).collect();
        assert_eq!(counts, all, "{identifier}");
        a.ticks(21);
        let world = a.world();
        let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
        assert!((60..=180).contains(&orbs), "{identifier}: {orbs} from 60");
    }
}

/// `despawn` and `pushable_by_entity`: kept near a player, gone at once 200
/// blocks from it; two in one spot push each other apart.
#[test]
fn pack_mobs_push_apart_and_despawn_far_from_players() {
    for (identifier, ..) in MOBS {
        let mut a = quiet_field(150, GameMode::Creative);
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
            assert!(a.world().get_entity(mob).is_err(), "{identifier}");
        }
    }
}
