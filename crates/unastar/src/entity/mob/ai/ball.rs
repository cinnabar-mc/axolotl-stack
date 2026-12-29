//! Mobs kicked like balls (`minecraft:pushable_by_entity` in `ball` mode: the
//! sulfur cube that holds a block).
//!
//! Whoever moves within a block of such a mob, centre to centre, pushes it
//! straight away from itself every tick: by twice the authored share of its
//! own speed (0.6 of it for the vanilla blocks), times the block's
//! `push_scale_self`, and from the ground by `vertical_kick_multiplier` of
//! that upwards. The pushes add up, so one who walks on behind a slow ball
//! makes it faster, and one who gets past it pushes it back. Standing still
//! pushes nothing (BDS 1.26.71, a player walking and sprinting into each of
//! the twelve kinds: `mob::tests::cubes_measured`). Whether the bounds of the
//! speed are taken before or after it is doubled is not measured: nobody who
//! walks reaches them. Not copied: BDS pushes with the speed of two ticks
//! before, which shows once the player brakes.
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

/// Something that may push a ball this tick.
#[derive(Debug, Clone, Copy)]
pub struct Kicker {
    entity: Entity,
    aabb: Aabb,
    /// Its motion along the ground.
    motion: DVec3,
}

/// A pusher reaches this much less far than the preset's `max_distance` of 1:
/// on BDS 1.26.71 one 0.987 blocks off pushed and one 0.993 off did not,
/// walking or sprinting.
const FALLS_SHORT: f64 = 0.01;

/// How many times the authored share of its speed a pusher gives.
const PUSH: f64 = 2.0;

/// What `kicker` adds to the motion of a ball whose box is `ball` in a tick, by
/// `preset`: along the ground.
fn push(preset: &BallPreset, ball: &Aabb, kicker: &Kicker) -> Option<DVec3> {
    let apart = (ball.feet() - kicker.aabb.feet()).with_y(0.0);
    let distance = apart.length();
    let level = ball.min.y < kicker.aabb.max.y && kicker.aabb.min.y < ball.max.y;
    if !level
        || !(preset.min_distance..=preset.max_distance - FALLS_SHORT).contains(&distance)
        || preset.overlap && !ball.intersects(&kicker.aabb)
    {
        return None;
    }
    let speed = kicker.motion.length() * preset.speed_scale;
    let speed = PUSH * speed.clamp(preset.slowest, preset.fastest);
    Some(apart.try_normalize()? * speed * preset.scale)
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
                .filter_map(|preset| Some((preset, push(preset, &aabb, kicker)?)))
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
            velocity.0 += kick;
            if grounded {
                velocity.0.y += kick.length() * preset.lift;
            }
            let heard = preset.sound.filter(|sound| {
                kick.length() >= sound.threshold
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
