//! What a hit does to the dragon.
//!
//! A hit on the head counts in full, one anywhere else a quarter and one point
//! more at most. Only players and explosions hurt it; what players shoot does not
//! while it perches. After a quarter of its health in damage it leaves its perch.
//! All of it is provisional: Java Edition's rules, which public references give
//! for Bedrock too.
//!
//! The hit does not say which part it met. Whoever deals it notes that first
//! ([`aim_blow`], [`aim_shot`], [`aim_blast`]), worked out here from where the
//! attacker stands and looks, not from what a client says; without a note it is
//! the body.

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;

use super::Dragon;
use super::crystals::Shielded;
use super::parts::{Part, Parts, met, nearest};
use crate::entity::components::{Health, Player, Position, Rotation};
use crate::entity::mob::combat::Hit;
use crate::entity::mob::constants::MELEE_REACH;
use crate::entity::projectile::view_direction;

/// The share of a hit past the head, and the most it adds.
const DULLED: f32 = 0.25;
const AT_LEAST: f32 = 1.0;
/// Less than this does not count as a hit.
const NOTHING: f32 = 0.01;
/// The share of its health it bears on its perch.
const PATIENCE: f32 = 0.25;

fn parts(world: &World, dragon: Entity) -> Option<Parts> {
    let feet = world.get::<Position>(dragon)?.0;
    Some(world.get::<Dragon>(dragon)?.pose(feet).parts())
}

/// A player with its eye at `eye` strikes `dragon`: the square of how far away
/// what it strikes is. That is the part it looks at within its reach, else the
/// nearest, which is only noted if it is within reach. `None` for what is no
/// dragon.
pub(crate) fn aim_blow(
    world: &mut World,
    dragon: Entity,
    player: Entity,
    eye: DVec3,
) -> Option<f64> {
    let parts = parts(world, dragon)?;
    let ahead = world
        .get::<Rotation>(player)
        .map(|look| view_direction(look.yaw, look.pitch) * MELEE_REACH)
        .filter(|ahead| ahead.is_finite());
    let (part, far) = ahead
        .and_then(|ahead| {
            let (part, way) = met(&parts, eye, ahead, 0.0)?;
            Some((part, (ahead * way).length_squared()))
        })
        .unwrap_or_else(|| nearest(&parts, eye));
    let struck = (far <= MELEE_REACH * MELEE_REACH).then_some(part);
    world.get_mut::<Dragon>(dragon)?.struck = struck;
    Some(far)
}

/// How far along `velocity` from `from` a projectile meets a part of `dragon`,
/// each grown by `grow`.
pub(crate) fn meets(
    world: &World,
    dragon: Entity,
    from: DVec3,
    velocity: DVec3,
    grow: f64,
) -> Option<f64> {
    met(&parts(world, dragon)?, from, velocity, grow).map(|(_, way)| way)
}

/// A projectile hits `target` at `at`: note the part, if it is a dragon.
pub(crate) fn aim_shot(world: &mut World, target: Entity, at: DVec3) {
    if let Some(parts) = parts(world, target)
        && let Some(mut state) = world.get_mut::<Dragon>(target)
    {
        state.struck = Some(nearest(&parts, at).0);
    }
}

/// An explosion at `centre` is about to hurt `target`: it hits the part nearest
/// to it.
pub(crate) fn aim_blast(world: &mut World, target: Entity, centre: DVec3) {
    aim_shot(world, target, centre);
}

/// What `hit` comes to on `target`; `None` when it does nothing. Hits on
/// anything but a dragon and a crystal that nothing can hurt pass unchanged.
pub(crate) fn taken(world: &mut World, target: Entity, hit: Hit) -> Option<Hit> {
    use ActorDamageCause as Cause;
    if world.get::<Shielded>(target).is_some() && hit.cause != Cause::Override {
        return None;
    }
    let by_player = hit.by_player
        || hit
            .attacker
            .is_some_and(|attacker| world.get::<Player>(attacker).is_some());
    let Some(mut state) = world.get_mut::<Dragon>(target) else {
        return Some(hit);
    };
    let part = state.struck.take().unwrap_or_default();
    let explosion = match hit.cause {
        Cause::Override | Cause::SelfDestruct | Cause::Void => return Some(hit),
        Cause::Projectile if state.phase.perched() => return None,
        Cause::EntityExplosion | Cause::BlockExplosion => true,
        _ => false,
    };
    if !(explosion || by_player) {
        return None;
    }
    let damage = if part == Part::Head {
        hit.damage
    } else {
        hit.damage * DULLED + hit.damage.min(AT_LEAST)
    };
    (damage >= NOTHING).then_some(Hit { damage, ..hit })
}

/// `target` lost `damage`: a dragon that bore enough on its perch leaves it.
pub(crate) fn wounded(world: &mut World, target: Entity, damage: f32) {
    let max = world.get::<Health>(target).map_or(0.0, |health| health.max);
    let Some(mut state) = world.get_mut::<Dragon>(target) else {
        return;
    };
    if state.phase.perched() {
        state.borne += damage;
        state.driven_off |= state.borne > max * PATIENCE;
    }
}
