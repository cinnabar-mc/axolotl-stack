//! The `on_hit` effects of the fireballs and wither skulls: setting fire,
//! giving mob effects and firing definition events, which is how a fireball
//! explodes (its event adds a lit `minecraft:explode` with no fuse).
//!
//! No capture shows any of these projectiles; each rule follows the published
//! meaning of its field (see the parity rows' `provisional`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use tracing::warn;

use super::config::{HitEvent, LightsBlocks, ProjectileRules};
use super::flight::Target;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{ActiveEffect, GameMode, Player, Position};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::{explode, fire};
use crate::entity::mob::components::explode::Fuse;
use crate::entity::mob::events::{MobFacts, fire_event};
use crate::entity::player_life::environment::ignite_player;
use crate::entity::systems::BlockSource;
use crate::server::game::blocks::set_block;
use crate::server::game::explosion::fire_can_stand;
use crate::world::rules::{Difficulty, GameRules};

/// How far back along its flight a projectile looks for the cell in front of
/// the block it hit.
const BEFORE_FACE: f64 = 1.0e-3;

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
    owner: Option<Entity>,
    lights: LightsBlocks,
    at: DVec3,
    flight: DVec3,
) {
    let by_mob = owner.is_none_or(|owner| world.get::<Player>(owner).is_none());
    let griefing = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing);
    if lights.affected_by_griefing && by_mob && !griefing {
        return;
    }
    let cell = (at - flight.normalize_or_zero() * BEFORE_FACE)
        .floor()
        .as_ivec3();
    let registry = world.registry();
    let (Some(air), Some(fire)) = (
        registry.default_state_id_by_name("minecraft:air"),
        registry.default_state_id_by_name("minecraft:fire"),
    ) else {
        return;
    };
    if world.block_at(cell) == Some(air) && fire_can_stand(world, cell) {
        set_block(world, cell, fire, false);
    }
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
/// actor it hit, as the definition asks. Returns whether the projectile went
/// off: an event that lights a `minecraft:explode` without a fuse explodes it
/// at the hit, instead of where this tick's move would have taken it.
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
    explode::explode_actor(world, projectile);
    true
}
