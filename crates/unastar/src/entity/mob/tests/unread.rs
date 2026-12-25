//! Components a mob has and never uses, because nothing in its definition asks
//! for what they give: a squid has a jump and swims in strokes. The same mob goes
//! the same way with quite another value of them.

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use glam::DVec3;

use super::drowned::pool;
use super::facets::{Arena, SURFACE};
use super::rabbit::field;
use crate::entity::components::{GameMode, Health, Position};
use crate::entity::mob::attributes::FollowRange;
use crate::entity::mob::components::{AttackConfig, BasicMovementConfig, JumpConfig};
use crate::entity::mob::*;
use crate::entity::riding::{Boarding, mount};

/// Where `identifier` goes in 300 ticks beside a player it may hurt, and what it
/// does to the player, after `change`.
fn course(
    identifier: &str,
    in_water: bool,
    change: impl FnOnce(&mut EntityWorldMut<'_>),
) -> Vec<(DVec3, f32)> {
    let mut a: Arena = if in_water {
        pool(840, GameMode::Survival, false)
    } else {
        field(840, GameMode::Survival, 1, |_| None)
    };
    let start = if in_water {
        DVec3::new(11.5, 66.0, 0.5)
    } else {
        DVec3::new(0.5, SURFACE, 0.5)
    };
    let player = a.player;
    a.world().entity_mut(player).insert(Health::new(10_000.0));
    a.move_player(start + DVec3::X * 3.0);
    let mob = a.adult(identifier, start);
    change(&mut a.world().entity_mut(mob));
    (0..30)
        .map(|_| {
            a.ticks(10);
            let at = a.world().get::<Position>(mob).map_or(DVec3::ZERO, |p| p.0);
            (at, a.world().get::<Health>(player).unwrap().current)
        })
        .collect()
}

/// `jump.static` of what swims in strokes, flies or floats: no height it gives is
/// ever jumped.
#[test]
fn what_swims_or_flies_never_jumps() {
    for (identifier, in_water) in [
        ("minecraft:squid", true),
        ("minecraft:glow_squid", true),
        ("minecraft:guardian", true),
        ("minecraft:elder_guardian", true),
        ("minecraft:allay", false),
        ("minecraft:bee", false),
        ("minecraft:parrot", false),
        ("minecraft:bat", false),
        ("minecraft:ghast", false),
        ("minecraft:happy_ghast", false),
        ("minecraft:vex", false),
        ("minecraft:wither", false),
    ] {
        let own = course(identifier, in_water, |mob| {
            assert!(mob.contains::<JumpConfig>(), "{identifier}");
        });
        let high = course(identifier, in_water, |mob| {
            mob.insert(JumpConfig { jump_power: 3.0 });
        });
        assert_eq!(own, high, "{identifier} jumps");
    }
}

/// `movement.basic` of the squids and the bat: their own control turns them.
#[test]
fn squids_and_bats_turn_as_their_class_does() {
    for (identifier, in_water) in [
        ("minecraft:squid", true),
        ("minecraft:glow_squid", true),
        ("minecraft:bat", false),
    ] {
        let own = course(identifier, in_water, |mob| {
            assert!(mob.contains::<BasicMovementConfig>(), "{identifier}");
        });
        let stiff = course(identifier, in_water, |mob| {
            mob.insert(BasicMovementConfig { max_turn: 1.0 });
        });
        assert_eq!(own, stiff, "{identifier}");
    }
}

/// `attack` of what has no goal that deals it: slimes hurt by touch
/// (`area_attack`), a creeper by its explosion, golems of snow by snowballs, one of
/// copper by nothing.
#[test]
fn nothing_deals_the_attack_of_these() {
    for identifier in [
        "minecraft:slime",
        "minecraft:magma_cube",
        "minecraft:snow_golem",
        "minecraft:copper_golem",
        "minecraft:creeper",
    ] {
        let own = course(identifier, false, |mob| {
            assert!(mob.contains::<AttackConfig>(), "{identifier}");
        });
        let strong = course(identifier, false, |mob| {
            let mut attack = mob.get_mut::<AttackConfig>().unwrap();
            (attack.damage_min, attack.damage_max) = (500.0, 500.0);
        });
        assert_eq!(own, strong, "{identifier}");
    }
}

/// `navigation.walk` of the squids, slimes and the vex: no goal of theirs asks for
/// a path. `on_target_escape` of the dolphin names no event.
#[test]
fn no_goal_of_these_walks_a_path() {
    let goals = |identifier: &str| {
        let definition = unastar_data::actor_definitions::get(identifier).unwrap();
        let groups = definition.component_groups.values();
        let mut goals: Vec<String> = std::iter::once(&definition.components)
            .chain(groups)
            .flat_map(|components| components.keys())
            .filter_map(|name| Some(name.strip_prefix("minecraft:behavior.")?.to_owned()))
            .collect();
        goals.sort();
        goals.dedup();
        goals
    };
    let free = |goal: &str| {
        goal.starts_with("squid_")
            || goal.starts_with("slime_")
            || [
                "charge_attack",
                "float",
                "hurt_by_target",
                "look_at_entity",
                "look_at_player",
                "nearest_attackable_target",
            ]
            .contains(&goal)
    };
    for identifier in ["squid", "glow_squid", "slime", "magma_cube", "vex"] {
        let goals = goals(&format!("minecraft:{identifier}"));
        assert!(
            !goals.is_empty() && goals.iter().all(|goal| free(goal)),
            "{identifier}: {goals:?}"
        );
    }
    let dolphin = unastar_data::actor_definitions::get("minecraft:dolphin").unwrap();
    let escape = &dolphin.components["minecraft:on_target_escape"];
    assert!(escape.get("event").is_none(), "{escape}");
}

/// `behavior.mount_pathing` of the llamas follows the target of a mob that rides,
/// and none may.
#[test]
fn only_players_ride_llamas() {
    let mut a = field(841, GameMode::Creative, 1, |_| None);
    let at = DVec3::new(0.5, SURFACE, 0.5);
    for identifier in ["minecraft:llama", "minecraft:trader_llama"] {
        let llama = a.adult(identifier, at);
        let zombie = a.spawn("minecraft:zombie", at, true);
        assert!(mount(a.world(), zombie, llama, Boarding::Placed).is_err());
        a.world().despawn(llama);
        a.world().despawn(zombie);
    }
}

/// `follow_range` of the warden: its anger holds a target 40 blocks away, its range
/// of 30 notwithstanding.
#[test]
fn a_wardens_anger_reaches_past_its_follow_range() {
    use crate::entity::mob::state::AttackTarget;
    let mut a = field(842, GameMode::Survival, 3, |_| None);
    let player = a.player;
    a.world().entity_mut(player).insert(Health::new(10_000.0));
    let warden = a.adult("minecraft:warden", DVec3::new(-20.5, SURFACE, 0.5));
    a.move_player(DVec3::new(22.5, SURFACE, 0.5));
    assert_eq!(a.world().get::<FollowRange>(warden).unwrap().base, 30.0);
    let hit = combat::Hit {
        damage: 1.0,
        cause: unastar_data::actor_components::body::ActorDamageCause::EntityAttack,
        attacker: Some(player),
        by_player: true,
        knockback_from: None,
        knockback_power: components::KnockbackPower::DEFAULT,
    };
    a.ticks(2);
    combat::hurt_mob(a.world(), warden, hit);
    a.ticks(10);
    let target = a.world().get::<AttackTarget>(warden).map(|target| target.0);
    assert_eq!(target, Some(player));
}
