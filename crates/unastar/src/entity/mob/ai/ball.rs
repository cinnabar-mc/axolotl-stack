//! Mobs kicked like balls (`minecraft:pushable_by_entity` in `ball` mode: the
//! sulfur cube that holds a block).
//!
//! Who walks towards such a mob and comes close sends it off the way it walks
//! itself: at a share of its own speed, and a little upwards from the ground.
//! The kick is a speed, not a push: walking on behind the ball does not make
//! it faster. The published descriptions of the fields say as much; that only
//! a pusher coming closer kicks, and that the kick replaces a slower speed
//! along its way, is provisional.
//!
//! Pushers are the players and the mobs players ride: the vanilla presets ask
//! for nothing else.

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::ecs::TickCounter;
use crate::entity::components::{OnGround, PhysicsBody, Player, PlayerInput, Position, Velocity};
use crate::entity::item_drop::PLAYER_EYE_HEIGHT;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::ball::{BallPreset, BallPresets};
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::entity::riding::{Riders, Riding};
use crate::registry::collision::Aabb;

/// The sound the published description names for a push.
const KICK_SOUND: &str = "pushed_by_player";

/// The tick a kick of this mob is next heard.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct KickHeard(u64);

/// Something that may kick a ball this tick.
#[derive(Debug, Clone, Copy)]
pub struct Kicker {
    entity: Entity,
    aabb: Aabb,
    /// Its motion along the ground.
    motion: DVec3,
}

/// The speed `kicker` gives a ball whose box is `ball`, by `preset`.
fn kick(preset: &BallPreset, ball: &Aabb, kicker: &Kicker) -> Option<DVec3> {
    let speed = kicker.motion.length();
    let way = kicker.motion.try_normalize()?;
    let centre = ball.feet();
    let apart = (centre - kicker.aabb.feet()).with_y(0.0);
    let nearest = centre.clamp(kicker.aabb.min, kicker.aabb.max);
    let gap = (centre - nearest).with_y(0.0).length();
    let level = ball.min.y < kicker.aabb.max.y && kicker.aabb.min.y < ball.max.y;
    if !level
        || gap > preset.max_distance
        || apart.length() < preset.min_distance
        || preset.overlap && !ball.intersects(&kicker.aabb)
        || way.dot(apart) <= 0.0
    {
        return None;
    }
    let speed = (speed * preset.speed_scale).clamp(preset.slowest, preset.fastest);
    Some(way * speed * preset.scale)
}

/// `velocity` after a `kick` along the ground, `lift` of it upwards.
fn kicked(velocity: DVec3, kick: DVec3, lift: f64) -> DVec3 {
    let speed = kick.length();
    let Some(way) = kick.try_normalize() else {
        return velocity;
    };
    let along = velocity.dot(way);
    if along >= speed {
        return velocity;
    }
    let mut out = velocity + way * (speed - along);
    out.y = out.y.max(speed * lift);
    out
}

/// System (exclusive, after the mobs decided where to go and before they
/// move): kick the balls.
#[allow(clippy::type_complexity)]
pub fn kick_balls(
    world: &mut World,
    balls: &mut QueryState<
        (Entity, &Position, &PhysicsBody, &BallPresets),
        (With<MobKind>, Without<Dead>, Without<Riding>),
    >,
    players: &mut QueryState<
        (Entity, &Position, &PlayerInput),
        (With<Player>, Without<Dead>, Without<Riding>),
    >,
    mounts: &mut QueryState<
        (Entity, &Position, &PhysicsBody, &Velocity),
        (With<MobKind>, With<Riders>, Without<Dead>),
    >,
    mut kickers: Local<Vec<Kicker>>,
    mut near: Local<Vec<(Entity, Aabb, BallPresets)>>,
) {
    near.extend(balls.iter(world).map(|(ball, position, body, presets)| {
        let aabb = Aabb::from_feet(position.0, body.width, body.height);
        (ball, aabb, presets.clone())
    }));
    if near.is_empty() {
        return;
    }
    kickers.clear();
    let moving = |entity, aabb, motion: DVec3| {
        let motion = motion.with_y(0.0);
        (motion.is_finite() && motion != DVec3::ZERO).then_some(Kicker {
            entity,
            aabb,
            motion,
        })
    };
    kickers.extend(players.iter(world).filter_map(|(player, eye, input)| {
        let feet = eye.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
        let aabb = Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT);
        moving(player, aabb, input.velocity)
    }));
    kickers.extend(
        mounts
            .iter(world)
            .filter_map(|(mount, position, body, velocity)| {
                let aabb = Aabb::from_feet(position.0, body.width, body.height);
                moving(mount, aabb, velocity.0)
            }),
    );
    let now = world.resource::<TickCounter>().current;
    for (ball, aabb, presets) in near.drain(..) {
        for kicker in kickers.iter().filter(|kicker| kicker.entity != ball) {
            let facts = MobFacts {
                world,
                entity: ball,
                other: Some(kicker.entity),
            };
            // The boxes first: a filter costs more.
            let Some((preset, kick)) = presets
                .0
                .iter()
                .filter_map(|preset| Some((preset, kick(preset, &aabb, kicker)?)))
                .find(|(preset, _)| {
                    preset
                        .filter
                        .as_ref()
                        .is_none_or(|filter| filter.evaluate(&facts))
                })
            else {
                continue;
            };
            let grounded = world.get::<OnGround>(ball).is_some_and(|ground| ground.0);
            let Some(mut velocity) = world.get_mut::<Velocity>(ball) else {
                break;
            };
            let lift = if grounded {
                preset.lift
            } else {
                f64::NEG_INFINITY
            };
            let before = velocity.0;
            let after = kicked(before, kick, lift);
            if after == before {
                continue;
            }
            velocity.0 = after;
            let heard = preset.sound.filter(|sound| {
                (after - before).length() >= sound.threshold
                    && world
                        .get::<KickHeard>(ball)
                        .is_none_or(|heard| now >= heard.0)
            });
            if let Some(sound) = heard
                && let Some(centre) = body_centre(world, ball)
            {
                play_level_sound(world, Some(ball), centre, KICK_SOUND, -1);
                world
                    .entity_mut(ball)
                    .insert(KickHeard(now + sound.cooldown));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kick_is_a_speed_not_a_push() {
        let kick = DVec3::X * 0.25;
        let first = kicked(DVec3::ZERO, kick, 0.3);
        assert_eq!(first, DVec3::new(0.25, 0.075, 0.0));
        assert_eq!(kicked(first, kick, 0.3), first, "no faster");
        // A ball that comes back is turned, one that rolls across keeps that.
        let turned = kicked(DVec3::new(-0.5, 0.0, 0.1), kick, f64::NEG_INFINITY);
        assert_eq!(turned, DVec3::new(0.25, 0.0, 0.1));
    }
}
