//! What a hit does to the dragon.
//!
//! A shot that meets its head or neck counts in full, one anywhere else a quarter and
//! one point more at most; a blow always counts as the latter. Only players and
//! explosions hurt it; what players shoot does not while it perches. When it lost more
//! than a quarter of its health on its perch it leaves. All measured on BDS 1.26.71
//! (`docs/research/dragon-bds-1.26.71.md`).
//!
//! Where the part that counts in full ends is provisional: of 49 slow arrows that met
//! the neck as it is here, 31 counted in full, and an arrow's place is only known once a
//! tick.
//!
//! The hit does not say which part it met. Whoever deals it notes that first
//! ([`aim_blow`], [`aim_shot`]), worked out here, not from what a client says; without a
//! note it is the body. An explosion never meets the head.

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;

use super::Dragon;
use super::crystals::Shielded;
use super::parts::{Part, Parts, met, nearest};
use crate::entity::components::{Health, Player, Position};
use crate::entity::mob::combat::Hit;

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

/// A player strikes `dragon`. A blow meets no part of it: BDS 1.26.71 takes it as one on
/// the body wherever the player stands and looks, and its reach is that to any other
/// mob. So there is no distance of its own to tell.
pub(crate) fn aim_blow(
    world: &mut World,
    dragon: Entity,
    _player: Entity,
    _eye: DVec3,
) -> Option<f64> {
    if let Some(mut state) = world.get_mut::<Dragon>(dragon) {
        state.struck = None;
    }
    None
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
    let damage = if matches!(part, Part::Head | Part::Neck) {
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
