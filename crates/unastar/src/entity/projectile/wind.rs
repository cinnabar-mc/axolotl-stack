//! Wind charges: how one is thrown, and the burst it ends in
//! (`on_hit.wind_burst_on_hit` with the actor's `minecraft:explode`).
//!
//! **Thrown.** The item's `minecraft:throwable` scales the projectile's
//! power, and the projectile's uncertainty spreads the shot as it spreads a
//! mob's. BDS 1.26.51 (the three throws of
//! `item_use/testdata/bds-throwables.jsonl`): launched 0.1 below the eyes at
//! 2.25 blocks a tick, each axis off by at most 0.017 of that, with the
//! `CRITICAL` flag and the thrower as owner.
//!
//! **The burst.** Everything about it but the formula is the actor's data:
//! power, knockback scaling, sound, whether it toggles blocks and spares the
//! fall. The push is an explosion's (`server::game::explosion`: exposure and
//! distance within twice the power), without a hurt, since `damage_scaling`
//! is 0. BDS 1.26.51 sends `LevelEvent` 3614 and the burst's sound where it
//! hits and throws its thrower up when that is at its feet (throwables
//! capture); how hard is not measured.
//!
//! Not measured, from public references: which blocks it works
//! (`block_use::blown`: those an explosion's rays reach, their resistance
//! capped by the actor's `max_resistance`), that it pushes creative players
//! who do not fly, and the fall it spares: a player it threw up only hurts
//! itself for what it falls below the height it was thrown from, until it
//! stands again or something else carries it ([`settle_thrown`]).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use unastar_data::item_components::Throwable;
use unastar_rules::movement::{BlockKind, Terrain};

use super::ProjectileConfig;
use super::launch::{gaussian, heading};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    EffectType, Effects, GameMode, PhysicsBody, Player, PlayerInput, PlayerState, Position,
    Rotation, Velocity,
};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::attributes::worn_knockback_resistance;
use crate::entity::mob::components::explode::{Explode, ExplodeConfig, ExplosionLook};
use crate::entity::mob::constants::RANGED_SPREAD_SCALE;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::{level_event, move_synced_sounds, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::authority::{MotionTable, PlayerMotion, WorldTerrain};
use crate::entity::player_life::hurt;
use crate::entity::player_life::sleep::Sleeping;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::server::game::block_use;
use crate::server::game::client_packets::permissions::{Ability, may, may_hurt};
use crate::server::game::explosion::{
    ExplosionBlocks, ExplosionRandom, Sight, Target, blasted_blocks, exposure, impact, push,
};
use crate::world::rules::{Difficulty, GameRules};

/// How far below the thrower's eyes the item launches its projectile.
pub(super) const HAND_DROP: f64 = 0.1;
/// `LevelEvent` of a wind charge's burst. Its data is not known; 0 is ours.
const WIND_BURST_LEVEL_EVENT: i32 = 3614;
/// The breeze's, as the public protocol documentation numbers it.
const BREEZE_WIND_BURST_LEVEL_EVENT: i32 = 3610;
/// The burst starts this far back along the flight, out of the face it hit.
const BACK_OFF: f64 = 0.05;
/// Ticks after a burst during which standing on the ground does not end the
/// spared fall: the player has not left the ground yet.
const LIFT_OFF: u64 = 10;

/// Launch `projectile`, thrown with the default spec, as its item's
/// `throwable` throws it, from `drop` below where it is ([`HAND_DROP`] from a
/// hand, nothing from a dispenser).
pub(super) fn throw(world: &mut World, projectile: Entity, throwable: &Throwable, drop: f64) {
    let (Some(rules), Some(feet), Some(velocity)) = (
        world
            .get::<ProjectileConfig>(projectile)
            .map(|config| config.0.clone()),
        world.get::<Position>(projectile).map(|p| p.0),
        world.get::<Velocity>(projectile).map(|v| v.0),
    ) else {
        return;
    };
    let difficulty = world
        .get_resource::<Difficulty>()
        .copied()
        .unwrap_or_default();
    let uncertainty =
        rules.uncertainty_base - f32::from(difficulty as u8) * rules.uncertainty_multiplier;
    let spread = RANGED_SPREAD_SCALE * f64::from(uncertainty.max(0.0));
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    let direction = velocity.normalize_or_zero()
        + DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * spread;
    let velocity = direction * rules.power * f64::from(throwable.launch_power_scale.unwrap_or(1.0));
    let feet = feet - DVec3::Y * drop;
    let half = world
        .get::<RawCollisionBox>(projectile)
        .map_or(0.0, |b| f64::from(b.height.max(0.0)) / 2.0);
    move_synced_sounds(world, projectile, feet + DVec3::Y * half);
    let (yaw, pitch) = heading(velocity);
    let mut entity = world.entity_mut(projectile);
    entity.insert((
        Position(feet),
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
    ));
    if let Some(mut flags) = entity.get_mut::<ActorFlags>() {
        flags
            .update(actor_flags::CRITICAL, true)
            .expect("catalogue flag index");
        let word = flags.snapshot().words()[0];
        if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
            metadata.set_long(ids::RESERVED_0, word as i64);
        }
    }
    record_spawn_state(world, projectile, Some(false));
}

/// `wind_burst_on_hit`: `projectile` bursts where it hit, at `at`.
pub(super) fn burst(world: &mut World, projectile: Entity, owner: Option<Entity>, at: DVec3) {
    let Some(config) = world
        .get::<Explode>(projectile)
        .map(|explode| explode.config.clone())
    else {
        return;
    };
    let flight = world
        .get::<Velocity>(projectile)
        .map_or(DVec3::ZERO, |v| v.0.normalize_or_zero());
    let centre = at - flight * BACK_OFF;
    go_off(world, &config, (projectile, owner), (at, centre));
}

/// A burst of wind as `config` says, seen and heard at `at` and pushing from
/// `centre`. `source` bursts, for `owner`.
pub(crate) fn go_off(
    world: &mut World,
    config: &ExplodeConfig,
    (source, owner): (Entity, Option<Entity>),
    (at, centre): (DVec3, DVec3),
) {
    let event = match config.look {
        ExplosionLook::WindBurst => Some(WIND_BURST_LEVEL_EVENT),
        ExplosionLook::BreezeWindBurst => Some(BREEZE_WIND_BURST_LEVEL_EVENT),
        _ => None,
    };
    if let Some(event) = event {
        level_event(world, at, event, 0);
    }
    play_level_sound(world, None, at, &config.sound, -1);
    push_actors(world, owner, config, centre);
    let thrower = owner.filter(|owner| world.get::<Player>(*owner).is_some());
    // Whoever is gone works nothing: nobody can tell what it might.
    let gone = owner.is_some_and(|owner| world.get_entity(owner).is_err());
    let allowed = !gone
        && match thrower {
            Some(player) => may(world, player, Ability::DoorsAndSwitches),
            None => world
                .get_resource::<GameRules>()
                .is_none_or(|rules| rules.mob_griefing),
        };
    if config.toggles_blocks && allowed {
        work_blocks(world, config, source, centre);
    }
}

/// Push the actors within twice the burst's power, as far as the burst sees
/// them, but nobody its thrower may not hurt.
fn push_actors(world: &mut World, owner: Option<Entity>, config: &ExplodeConfig, centre: DVec3) {
    let reach = 2.0 * f64::from(config.power);
    let mut targets: Vec<(Target, bool)> = Vec::new();
    let mut players = world.query_filtered::<(
        Entity,
        &Position,
        Option<&GameMode>,
        Option<&PlayerState>,
    ), (With<Player>, Without<Dead>, Without<Sleeping>)>();
    for (player, eyes, mode, state) in players.iter(world) {
        let flies = state.is_some_and(|state| state.flying);
        if !flies && mode != Some(&GameMode::Spectator) {
            targets.push((Target::player(player, eyes.0), true));
        }
    }
    let mut mobs =
        world.query_filtered::<(Entity, &Position, &PhysicsBody), (With<MobKind>, Without<Dead>)>();
    for (mob, feet, body) in mobs.iter(world) {
        targets.push((Target::mob(mob, feet.0, body), false));
    }
    targets.retain(|(target, _)| {
        target.distance(centre) <= reach
            && owner.is_none_or(|owner| may_hurt(world, owner, target.entity))
    });
    if targets.is_empty() {
        return;
    }
    let exposures: Vec<f64> = {
        let mut sight = Sight::around(&*world, centre, reach);
        targets
            .iter()
            .map(|(target, _)| exposure(&mut sight, centre, &target.aabb))
            .collect()
    };
    for ((target, player), seen) in targets.into_iter().zip(exposures) {
        let strength = impact(target.distance(centre), config.power, seen)
            * f64::from(config.knockback_scaling);
        if strength <= 0.0 {
            continue;
        }
        if !player {
            let resistance = worn_knockback_resistance(world, target.entity).value();
            if let Some(mut velocity) = world.get_mut::<Velocity>(target.entity) {
                velocity.0 += push(centre, target.eyes, strength, resistance);
            }
            continue;
        }
        let resistance = hurt::worn_knockback_resistance(world, target.entity).value();
        let shove = push(centre, target.eyes, strength, resistance);
        hurt::push_player(world, target.entity, shove);
        if config.negates_fall_damage {
            throw_up(world, target.entity, target.feet.y);
        }
    }
}

/// Work the doors, buttons and the like the burst's rays reach.
fn work_blocks(world: &mut World, config: &ExplodeConfig, projectile: Entity, centre: DVec3) {
    let Some(ids) = ExplosionBlocks::of(world) else {
        return;
    };
    let mut reached = Vec::new();
    world.init_resource::<ExplosionRandom>();
    world.resource_scope(|world, mut rng: Mut<ExplosionRandom>| {
        blasted_blocks(
            &*world,
            &ids,
            centre,
            config.power,
            config.max_resistance,
            &mut rng.0,
            Some(&mut reached),
        );
    });
    for pos in reached {
        block_use::blown(world, projectile, pos);
    }
}

/// A burst of wind threw this player up from the height `from` (its feet).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct ThrownUp {
    from: f64,
    tick: u64,
}

/// A burst (a wind charge's, or a mace's Wind Burst) throws `player` up from
/// the height `from`, its feet: it spares the fall back to there.
pub(crate) fn throw_up(world: &mut World, player: Entity, from: f64) {
    let tick = world.resource::<TickCounter>().current;
    world.entity_mut(player).insert(ThrownUp { from, tick });
}

/// What a landing at `feet` after falling `distance` counts for: a player a
/// burst threw up falls only from where it was thrown.
pub(crate) fn fall_after_burst(world: &World, player: Entity, feet: DVec3, distance: f64) -> f64 {
    world.get::<ThrownUp>(player).map_or(distance, |thrown| {
        distance.min((thrown.from - feet.y).max(0.0))
    })
}

/// A player a burst threw up, and what else can carry it.
type Thrown = (
    Entity,
    &'static ThrownUp,
    &'static PlayerInput,
    &'static PlayerState,
    &'static Position,
    Option<&'static PlayerMotion>,
    Option<&'static Effects>,
);

/// System (exclusive, after this tick's landings): the bursts that threw
/// players up are over once they stand again, or once anything else carries
/// them: a glide, flight, water or lava, something climbable or levitation.
/// Otherwise a burst would spare a fall from wherever those take a player.
pub(crate) fn settle_thrown(world: &mut World, thrown: &mut QueryState<Thrown>) {
    let now = world.resource::<TickCounter>().current;
    let climbs = |eyes: DVec3| {
        let Some(table) = world.get_resource::<MotionTable>() else {
            return false;
        };
        let terrain = WorldTerrain {
            blocks: &*world,
            table,
        };
        // A little up: feet on a block's top must not round into it.
        let feet = eyes - DVec3::Y * (PLAYER_EYE_HEIGHT - 1.0e-4);
        let feet = feet.floor().as_ivec3();
        terrain.block(feet.to_array()).kind == BlockKind::Climbable
    };
    let over: Vec<Entity> = thrown
        .iter(world)
        .filter(|(_, thrown, input, state, eyes, motion, effects)| {
            (input.on_ground && now > thrown.tick + LIFT_OFF)
                || state.gliding
                || state.flying
                || state.swimming
                || motion.is_some_and(|motion| motion.body.in_water || motion.body.in_lava)
                || effects.is_some_and(|effects| effects.has(EffectType::LEVITATION))
                || climbs(eyes.0)
        })
        .map(|(player, ..)| player)
        .collect();
    for player in over {
        world.entity_mut(player).remove::<ThrownUp>();
    }
}
