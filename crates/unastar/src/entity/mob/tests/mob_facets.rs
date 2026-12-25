//! Facets that took a scene of their own: how often viewers hear of a moving
//! actor, arrows against `minecraft:custom_hit_test`, the enderman's hunt for
//! endermites, the creeper's fuse without a target and the spiders' jump.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_identifiers::ActorType;

use super::facets::{Arena, SURFACE, arena, block, floor};
use super::raiders::{health, still, target, tough_player, without};
use super::row_facets::only;
use crate::entity::components::{GameMode, Health, Position, Rotation, RuntimeId, Velocity};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{
    EnvironmentSensorConfig, OnTargetEscape, RandomStrollGoal, TargetNearbySensorConfig,
    TeleportConfig,
};
use crate::entity::mob::state::{Dead, Persistent};
use crate::entity::mob::*;
use crate::entity::projectile::cloud::{Breath, breathe};
use crate::entity::projectile::eye;
use crate::entity::projectile::firework::{Fireworks, launch_free};
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// The most ticks a viewer `distance` blocks from an `identifier` may go
/// without an update, by the values its pack gives it (10 ticks over 80 blocks
/// where it gives none).
fn authored_band(identifier: &str, distance: f64) -> u64 {
    let definition = unastar_data::actor_definitions::get(identifier).unwrap();
    let authored = definition
        .components
        .get("minecraft:conditional_bandwidth_optimization")
        .unwrap_or_else(|| panic!("{identifier} has no values"));
    let value = |name: &str| authored["default_values"][name].as_f64();
    let most = value("max_dropped_ticks").unwrap_or(10.0);
    let reach = value("max_optimized_distance").unwrap_or(80.0);
    (distance.min(reach) / reach * most).floor() as u64
}

/// The tick and the `ticks` of every position update of `actor` while it
/// drifts through the air for `ticks` ticks, level with the player's eyes and `distance` blocks
/// from them.
fn updates(a: &mut Arena, actor: Entity, distance: f64, ticks: u64) -> Vec<(u64, u64)> {
    let start = DVec3::new(-10.5, SURFACE + 20.0, -3.5);
    let player = a.player;
    let world = a.world();
    world.get_mut::<Position>(player).unwrap().0 = start + DVec3::X * distance;
    let runtime_id = world.get::<RuntimeId>(actor).unwrap().0 as u64;
    let mut updates = Vec::new();
    for tick in 0..ticks {
        let world = a.world();
        world.get_mut::<Position>(actor).unwrap().0 = start + DVec3::Z * 0.05 * tick as f64;
        if let Some(mut velocity) = world.get_mut::<Velocity>(actor) {
            velocity.0 = DVec3::ZERO;
        }
        a.ticks(1);
        for packet in a.packets() {
            if let McpePacketData::MoveActorDeltaPacket(moved) = packet
                && moved.move_data.actor_runtime_id.actor_runtime_id == runtime_id
            {
                updates.push((tick, moved.move_data.ticks));
            }
        }
    }
    updates
}

/// `conditional_bandwidth_optimization`: a viewer hears of an actor that keeps
/// moving exactly as often as the actor's own values say, the longer away the
/// less, and is told how many ticks an update stands for. (That BDS follows
/// these values is replayed in `mob::net::bds_replication`.)
#[test]
fn viewers_hear_of_a_moving_actor_as_often_as_its_own_values_say() {
    for identifier in [
        "minecraft:cod",
        "minecraft:salmon",
        "minecraft:tropicalfish",
        "minecraft:pufferfish",
        "minecraft:squid",
        "minecraft:spider",
        "minecraft:cave_spider",
        "minecraft:creeper",
        "minecraft:enderman",
        "minecraft:evocation_illager",
        "minecraft:vindicator",
        "minecraft:pillager",
        "minecraft:witch",
        "minecraft:ravager",
        "minecraft:cushion",
        "minecraft:hoglin",
        "minecraft:piglin",
        "minecraft:piglin_brute",
        "minecraft:armadillo",
        "minecraft:rabbit",
        "minecraft:ender_pearl",
        "minecraft:fishing_hook",
        "minecraft:lingering_potion",
    ] {
        for distance in [17.0, 36.0] {
            let mut a = floor(400, Difficulty::Normal, GameMode::Creative);
            let at = GROUND + DVec3::Y * 20.0;
            let actor = spawn_mob(a.world(), identifier, at, 0.0, SpawnCause::Spawned)
                .unwrap_or_else(|error| panic!("{identifier}: {error}"));
            a.world()
                .entity_mut(actor)
                .insert(Persistent)
                .remove::<(MobBrain, TeleportConfig)>();
            assert_cadence(&mut a, identifier, actor, distance, 60);
        }
    }
}

/// `actor` of `identifier`, seen for `ticks` ticks from `distance` blocks away, is
/// heard of as often as its own values say.
fn assert_cadence(a: &mut Arena, identifier: &str, actor: Entity, distance: f64, ticks: u64) {
    let band = authored_band(identifier, distance);
    assert!(band > 0, "{identifier}: every tick proves nothing");
    let updates = updates(a, actor, distance, ticks);
    // The first ones follow its `AddActor`.
    let steady: Vec<_> = updates.into_iter().filter(|(tick, _)| *tick > 12).collect();
    assert!(steady.len() > 5, "{identifier} at {distance}: {steady:?}");
    assert!(
        steady.iter().all(|(_, ticks)| *ticks == band)
            && steady.windows(2).all(|pair| pair[1].0 - pair[0].0 == band),
        "{identifier} at {distance}, every {band}: {steady:?}"
    );
}

/// `conditional_bandwidth_optimization` of what only an item or a dragon makes: a
/// cloud, an eye of ender and a rocket. Each is gone before the 60 ticks of the
/// others are over, or would be.
#[test]
fn viewers_hear_of_clouds_eyes_and_rockets_as_often_as_their_values_say() {
    for identifier in [
        "minecraft:area_effect_cloud",
        "minecraft:eye_of_ender_signal",
        "minecraft:fireworks_rocket",
    ] {
        for distance in [17.0, 33.0] {
            let mut a = floor(406, Difficulty::Normal, GameMode::Creative);
            let at = GROUND + DVec3::Y * 20.0;
            let player = a.player;
            let world = a.world();
            match identifier {
                "minecraft:area_effect_cloud" => {
                    let breath = Breath {
                        radius: 3.0,
                        ticks: 400,
                        colour: -1,
                    };
                    breathe(world, player, at, &breath);
                }
                "minecraft:eye_of_ender_signal" => {
                    let stack = world_stack(world, "minecraft:ender_eye", 1).unwrap();
                    assert!(eye::throw(world, player, &stack));
                }
                _ => {
                    let fireworks = Fireworks {
                        flight: 3,
                        stars: Vec::new(),
                    };
                    launch_free(world, fireworks, at);
                }
            }
            let actor = only(&mut a, identifier);
            assert_cadence(&mut a, identifier, actor, distance, 38);
        }
    }
}

/// `custom_hit_test`: an arrow that passes 0.85 blocks beside the middle of a
/// hoglin or a zoglin misses the 1.4-wide collision box and hits the 2-wide hit
/// box; it flies past a polar bear, as wide but without the component.
#[test]
fn an_arrow_hits_the_hit_box_beside_the_collision_box() {
    for (identifier, hits) in [
        ("minecraft:hoglin", true),
        ("minecraft:zoglin", true),
        ("minecraft:polar_bear", false),
    ] {
        let mut a = floor(401, Difficulty::Normal, GameMode::Creative);
        let mob = still(&mut a, identifier, GROUND);
        a.move_player(GROUND + DVec3::new(-2.5, 0.0, 0.85));
        a.ticks(1);
        // East, and down to the height of its back.
        let player = a.player;
        *a.world().get_mut::<Rotation>(player).unwrap() = Rotation::new(-90.0, 10.0);
        let before = health(&mut a, mob);
        crate::entity::projectile::launch(a.world(), player, ActorType::Arrow, None)
            .expect("an arrow");
        a.ticks(4);
        assert_eq!(health(&mut a, mob) < before, hits, "{identifier}");
    }
}

/// `behavior.nearest_attackable_target`, `behavior.melee_box_attack`, `attack`:
/// an enderman hunts the endermite near it and hits it for its authored 7.
#[test]
fn an_enderman_hunts_endermites() {
    let mut a = floor(402, Difficulty::Normal, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let enderman = a.adult("minecraft:enderman", GROUND);
    a.world()
        .entity_mut(enderman)
        .remove::<(TeleportConfig, RandomStrollGoal)>();
    let endermite = still(&mut a, "minecraft:endermite", GROUND + DVec3::X * 6.0);
    a.world().entity_mut(endermite).insert(Health::new(100.0));
    let hit = (0..1200).any(|_| {
        a.ticks(1);
        health(&mut a, endermite) < 100.0
    });
    assert!(hit, "it is at {}", a.feet(enderman));
    assert_eq!(health(&mut a, endermite), 93.0);
    assert_eq!(target(&mut a, enderman), Some(endermite));
}

/// `on_target_escape` of the creeper, `stop_exploding`: its fuse goes out when
/// its target is gone, also without the sensor that watches the distance; one
/// without the trigger explodes.
#[test]
fn a_creeper_without_its_target_puts_its_fuse_out() {
    for (trigger, explodes) in [(true, false), (false, true)] {
        let mut a = floor(403, Difficulty::Normal, GameMode::Survival);
        let player = tough_player(&mut a);
        let creeper = a.adult("minecraft:creeper", GROUND);
        without::<RandomStrollGoal>(&mut a, creeper);
        a.move_player(GROUND + DVec3::X * 2.0);
        let lit = |a: &mut Arena| {
            let flags = a.world().get::<ActorFlags>(creeper);
            flags.is_some_and(|flags| flags.get(actor_flags::IGNITED).unwrap())
        };
        let burns = (0..200).any(|_| {
            a.ticks(1);
            lit(&mut a)
        });
        assert!(burns, "the fuse is never lit");
        without::<TargetNearbySensorConfig>(&mut a, creeper);
        if !trigger {
            without::<OnTargetEscape>(&mut a, creeper);
        }
        *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        a.ticks(60);
        let world = a.world();
        let gone = world.get_entity(creeper).is_err() || world.get::<Dead>(creeper).is_some();
        assert_eq!(gone, explodes, "with its trigger: {trigger}");
        assert!(!lit(&mut a), "still burning");
    }
}

/// `behavior.melee_box_attack` of a mob whose path ends beside its target's
/// block, being over a block wide: while the target stands still it does not
/// search the same path again each time its timer runs out (every 4 to 11
/// ticks, some nine times on this way).
#[test]
fn a_wide_mob_keeps_its_path_to_a_target_that_stands_still() {
    let mut a = floor(405, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 7.0);
    let zoglin = a.adult("minecraft:zoglin", GROUND - DVec3::X * 8.0);
    without::<RandomStrollGoal>(&mut a, zoglin);
    let unhurt = health(&mut a, player);
    let mut chase = 0;
    while health(&mut a, player) == unhurt {
        a.ticks(1);
        chase += u32::from(target(&mut a, zoglin) == Some(player));
        assert!(chase < 400, "it is at {}", a.feet(zoglin));
    }
    assert!(chase > 40, "too short a way: {chase} ticks");
    let searches = a.world().get::<MobBrain>(zoglin).unwrap().searches();
    // The first, and now and then one by chance (MELEE_REPATH_CHANCE).
    assert!((1..=4).contains(&searches), "{searches} in {chase} ticks");
}

/// `jump.static` of the spiders: on their way out of a pit they jump at its
/// edge. The jump lifts them 0.42 in its first tick, climbing only 0.2 a tick.
#[test]
fn spiders_jump_at_a_ledge_before_they_climb_it() {
    let grass = block("minecraft:grass_block");
    for identifier in ["minecraft:spider", "minecraft:cave_spider"] {
        let mut a = arena(404, Difficulty::Normal, GameMode::Creative, move |pos| {
            let pit = (-1..=1).contains(&pos.x) && (-1..=1).contains(&pos.z);
            (pos.y == 64 && !pit).then_some(grass)
        });
        a.move_player(DVec3::new(-14.5, SURFACE + 1.0, -14.5));
        let mob = a.adult(identifier, GROUND);
        without::<EnvironmentSensorConfig>(&mut a, mob);
        let mut before = a.feet(mob).y;
        let jumped = (0..2400).any(|_| {
            a.ticks(1);
            let rise = a.feet(mob).y - before;
            before += rise;
            (rise - 0.42).abs() < 1.0e-3
        });
        assert!(jumped, "{identifier} at {}", a.feet(mob));
    }
}
