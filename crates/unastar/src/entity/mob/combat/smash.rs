//! A mace's smash pushes away who stands around its target.
//!
//! Numbers and rule are public reference (Minecraft Wiki "Mace", Java Edition's
//! strength), not measured on BDS: everybody within [`RADIUS`] of the target but the
//! two themselves, less the farther off, twice as hard after a long fall, and always
//! a little up.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::super::attributes::worn_knockback_resistance;
use super::super::life::pets::present_owner;
use super::super::state::Dead;
use crate::entity::components::{
    GameMode, Health, PhysicsBody, Player, PlayerState, Position, Velocity,
};
use crate::entity::geometry::feet_position;
use crate::entity::mob::MobKind;
use crate::entity::mob::net::sound::level_event;
use crate::entity::player_life::hurt;
use crate::server::game::client_packets::permissions::may_hurt;

/// How far from its target a smash pushes, in blocks.
const RADIUS: f64 = 3.5;
/// Blocks a tick for each block nearer than [`RADIUS`], and upwards.
const STRENGTH: f64 = 0.7;

/// `LevelEvent` of the dust a smash raises, as Mojang's protocol docs number it.
/// The client draws it from the packs' `smash_ground_particle` effects, whose
/// disc is [`RADIUS`] wide. Its data is not documented; 0 is ours.
const DUST_LEVEL_EVENT: i32 = 9815;

/// A smash on a target that stands at `feet` raises the ground's dust.
pub(super) fn raise_dust(world: &World, feet: DVec3) {
    level_event(world, feet, DUST_LEVEL_EVENT, 0);
}

/// The push on somebody `away` from the target; `None` out of reach.
fn push(away: DVec3, heavy: bool, resistance: f64) -> Option<DVec3> {
    let distance = away.length();
    if !distance.is_finite() || distance > RADIUS {
        return None;
    }
    let power = (RADIUS - distance) * STRENGTH * if heavy { 2.0 } else { 1.0 };
    let power = power * (1.0 - resistance.clamp(0.0, 1.0));
    let along = away.normalize_or_zero() * power;
    (power > 0.0).then(|| DVec3::new(along.x, STRENGTH, along.z))
}

/// `attacker` smashed `target`: push those around it, but nobody it may not hurt,
/// and not its own pets.
pub(super) fn push_around(world: &mut World, attacker: Entity, target: Entity, heavy: bool) {
    let Some(centre) = feet_position(world, target) else {
        return;
    };
    let mut living = world.query_filtered::<(
        Entity,
        &Position,
        &Health,
        Has<Player>,
        Option<&GameMode>,
        Option<&PlayerState>,
    ), (
        Or<(With<Player>, (With<MobKind>, With<PhysicsBody>))>,
        Without<Dead>,
    )>();
    let near: Vec<(Entity, bool)> = living
        .iter(world)
        .filter(|(actor, at, health, player, mode, state)| {
            // A player's position is its eye.
            let reach = RADIUS + crate::entity::PLAYER_EYE_HEIGHT;
            let flies = state.is_some_and(|state| state.flying);
            *actor != attacker
                && *actor != target
                && !health.is_dead()
                && at.0.distance_squared(centre) <= reach * reach
                && !(*player && (flies || *mode == Some(&GameMode::Spectator)))
        })
        .map(|(actor, _, _, player, ..)| (actor, player))
        .collect();
    for (actor, player) in near {
        let own = present_owner(world, actor) == Some(attacker);
        if own || !may_hurt(world, attacker, actor) {
            continue;
        }
        let Some(feet) = feet_position(world, actor) else {
            continue;
        };
        let resistance = if player {
            hurt::worn_knockback_resistance(world, actor).value()
        } else {
            worn_knockback_resistance(world, actor).value()
        };
        let Some(push) = push(feet - centre, heavy, f64::from(resistance)) else {
            continue;
        };
        if player {
            hurt::push_player(world, actor, push);
        } else if let Some(mut velocity) = world.get_mut::<Velocity>(actor) {
            velocity.0 += push;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearer_the_harder() {
        let near = push(DVec3::X, false, 0.0).unwrap();
        assert!((near - DVec3::new(1.75, 0.7, 0.0)).length() < 1e-9);
        let heavy = push(DVec3::X, true, 0.5).unwrap();
        assert!((heavy - near).length() < 1e-9, "twice, then half of it");
        assert!(push(DVec3::X * 3.6, true, 0.0).is_none());
        assert!(push(DVec3::X, false, 1.0).is_none());
        assert!(push(DVec3::ZERO, false, 0.0).unwrap().is_finite());
    }
}
