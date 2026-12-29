//! The `on_hit` effects of the fireballs and wither skulls: setting fire,
//! giving mob effects and firing definition events, which is how a fireball
//! explodes (its event adds a lit `minecraft:explode` with no fuse).
//!
//! A fireball's hits, on whom and from whom, are BDS 1.26.71's
//! (`mob/testdata/bds-1.26.71-nether.json`); the skulls follow the published
//! meaning of their fields (see the parity rows' `provisional`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;

use super::Stuck;
use super::config::{HitEvent, LightsBlocks, ProjectileRules};
use super::flight::Target;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{ActiveEffect, GameMode, Player, Position, Velocity};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::{explode, fire};
use crate::entity::mob::components::explode::Fuse;
use crate::entity::mob::events::{MobFacts, fire_event};
use crate::entity::player_life::environment::ignite_player;
use crate::server::game::client_packets::permissions::Ability;
use crate::server::game::nature::zones::{Doer, may_change_afar, mob_griefing};
use crate::world::rules::Difficulty;

/// How far back along its flight a projectile looks for the cell in front of
/// the block it hit, and ahead for the block.
pub(super) const BEFORE_FACE: f64 = 1.0e-3;

/// What a player's fireball does to a ghast, whatever its health (BDS 1.26.71; one
/// that a ghast or nobody owns does its authored 6).
pub(super) const RETURNED_FIREBALL_DAMAGE: f32 = 1000.0;

/// Whether `projectile` is a player's fireball that met a ghast.
pub(super) fn kills(
    world: &World,
    projectile: Entity,
    owner: Option<Entity>,
    actor: Entity,
) -> bool {
    let is = |entity, wanted| {
        world
            .get::<MobKind>(entity)
            .is_some_and(|kind| kind.0.actor_type == Some(wanted))
    };
    owner.is_some_and(|owner| world.get::<Player>(owner).is_some())
        && is(projectile, ActorType::Fireball)
        && is(actor, ActorType::Ghast)
}

/// Whether `projectile` is a small fireball that met somebody fire cannot hurt: it is
/// gone without a hurt (BDS 1.26.71: ghast, vex and zombified piglin).
pub(super) fn spares(world: &World, projectile: Entity, actor: Entity) -> bool {
    world
        .get::<MobKind>(projectile)
        .is_some_and(|kind| kind.0.actor_type == Some(ActorType::SmallFireball))
        && crate::entity::mob::combat::hit::fire_immune(world, actor)
}

/// Set the actor a projectile hurt alight.
pub(super) fn ignite(world: &mut World, actor: Entity, ticks: u64) {
    if world.get::<Player>(actor).is_some() {
        let now = world.resource::<TickCounter>().current;
        ignite_player(world, actor, now, ticks);
    } else {
        fire::ignite(world, actor, ticks);
    }
}

/// Light the cell in front of the block hit at `at`, flying along `flight`:
/// air where fire can stand.
pub(super) fn light_block(
    world: &mut World,
    projectile: Entity,
    lights: LightsBlocks,
    at: DVec3,
    flight: DVec3,
) {
    let doer = super::doer(world, projectile);
    let by_player = matches!(doer, Doer::Player(_));
    if lights.affected_by_griefing && !by_player && !mob_griefing(world) {
        return;
    }
    let cell = (at - flight.normalize_or_zero() * BEFORE_FACE)
        .floor()
        .as_ivec3();
    // A player that hit it back answers for it, and one that is gone lights nothing.
    if by_player && !may_change_afar(world, doer, Ability::Build, cell) {
        return;
    }
    crate::server::game::fire::light(world, cell);
}

/// `mob_effect`: give the hit actor each effect for the difficulty's
/// duration. A player no damage reaches gets none.
pub(super) fn give_effects(world: &mut World, rules: &ProjectileRules, actor: Entity) {
    if world
        .get::<GameMode>(actor)
        .is_some_and(|mode| !mode.allows_damage())
    {
        return;
    }
    let difficulty = world
        .get_resource::<Difficulty>()
        .copied()
        .unwrap_or_default();
    for effect in rules.effects.iter() {
        let ticks = effect.ticks[difficulty as usize];
        if ticks > 0 {
            crate::entity::effects::give(
                world,
                actor,
                effect.effect,
                ActiveEffect::new(effect.amplifier, ticks),
            );
        }
    }
}

/// `definition_event`: fire the event on the projectile, its shooter and the
/// actor it hit, as the definition asks. Returns whether the projectile went off:
/// an event that lights a `minecraft:explode` without a fuse explodes it at the hit,
/// instead of where this tick's move would have taken it. A ghast's fireball stops
/// there and goes off in the next tick (BDS 1.26.71); the wither's skulls were not
/// tried.
pub(super) fn hit_event(
    world: &mut World,
    projectile: Entity,
    owner: Option<Entity>,
    event: &HitEvent,
    at: DVec3,
    target: Target,
) -> bool {
    let hit = match target {
        Target::Actor(actor) => Some(actor),
        Target::Block => None,
    };
    for (affected, actor, other) in [
        (event.on_projectile, Some(projectile), hit),
        (event.on_shooter, owner, Some(projectile)),
        (event.on_target, hit, Some(projectile)),
    ] {
        let Some(actor) = actor.filter(|_| affected) else {
            continue;
        };
        let passes = event.filter.as_ref().is_none_or(|filter| {
            filter.evaluate(&MobFacts {
                world,
                entity: actor,
                other,
            })
        });
        let handle = world
            .get::<MobKind>(actor)
            .filter(|_| passes)
            .and_then(|kind| kind.0.events.event(&event.event));
        if let Some(handle) = handle
            && let Err(error) = fire_event(world, actor, &handle, other)
        {
            warn!(event = %event.event, %error, "definition_event failed");
        }
    }
    apply_pending_definitions(world);
    if world
        .get::<Fuse>(projectile)
        .is_none_or(|fuse| fuse.remaining > 0)
    {
        return false;
    }
    world.entity_mut(projectile).insert(Position(at));
    if !super::reflect::is_ball(world, projectile) {
        explode::explode_actor(world, projectile);
        return true;
    }
    let since = world.resource::<TickCounter>().current;
    world.entity_mut(projectile).insert((
        Velocity(DVec3::ZERO),
        Stuck { since },
        // One is burned in this tick, after the flight.
        Fuse { remaining: 1 },
    ));
    false
}
