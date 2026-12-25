//! What moving actors are heard doing: steps, swimming strokes, wing beats,
//! landings and splashes.
//!
//! Which of the first three an actor makes is its
//! `minecraft:game_event_movement_tracking`; one without it steps and swims,
//! as the published description of the component says of every mob, and so does
//! a player. Boats and minecarts count as mobs here. How often is Java Edition's: once for every [`STRIDE`] it moves,
//! across the ground or any way through water and air. A landing is heard
//! after any fall. What an actor stands on as it steps or lands says whether
//! the wool swallows it.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::{GameEvent, Vibration, Vibrations, emit, now};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    GameMode, OnGround, PhysicsBody, Player, PlayerInput, PlayerState, Position,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::vibration::MovementSounds;
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::state::Dead;
use crate::entity::riding::Riding;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::living_liquid;
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;

/// Ticks between two times a gliding player is heard (Java Edition's).
const GLIDE_TICKS: u64 = 10;
/// Blocks between two steps.
const STRIDE: f64 = 1.0 / 0.6;
/// An actor that moved farther than this in a tick was put there.
const PUT_THERE: f64 = 10.0;
/// How far under its feet the block an actor stands on is looked for.
const UNDERFOOT: f64 = 1.0e-5;

/// An actor somebody could hear, as it is this tick.
pub(crate) struct Mover {
    actor: Entity,
    feet: DVec3,
    size: (f64, f64),
    on_ground: bool,
    glides: bool,
    sounds: MovementSounds,
}

/// How an actor moved until the last tick.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Course {
    tick: u64,
    feet: DVec3,
    /// Blocks since the last step.
    walked: f64,
    /// The highest it was since it left the ground.
    top: f64,
    on_ground: bool,
    in_water: bool,
}

impl Course {
    /// Go on to where `mover` is at `tick`, and what is heard of that.
    fn follow(self, mover: &Mover, in_water: bool, tick: u64) -> (Self, Vec<GameEvent>) {
        let moved = mover.feet - self.feet;
        let mut next = Self {
            tick,
            feet: mover.feet,
            walked: self.walked,
            top: if mover.on_ground || in_water {
                mover.feet.y
            } else {
                self.top.max(mover.feet.y)
            },
            on_ground: mover.on_ground,
            in_water,
        };
        let mut heard = Vec::new();
        if in_water && !self.in_water && !self.on_ground {
            heard.push(GameEvent::Splash);
        }
        if mover.on_ground && !self.on_ground && !in_water && self.top > mover.feet.y {
            heard.push(GameEvent::HitGround);
        }
        if mover.glides && tick.is_multiple_of(GLIDE_TICKS) {
            heard.push(GameEvent::Glide);
        }
        next.walked += if mover.on_ground && !in_water {
            moved.with_y(0.0).length()
        } else {
            moved.length()
        };
        if next.walked >= STRIDE {
            next.walked %= STRIDE;
            let sounds = mover.sounds;
            heard.extend(if in_water {
                sounds.swims.then_some(GameEvent::Swim)
            } else if mover.on_ground {
                sounds.steps.then_some(GameEvent::Step)
            } else {
                sounds.flaps.then_some(GameEvent::Flap)
            });
        }
        (next, heard)
    }
}

type MovingMob = (
    Entity,
    &'static Position,
    &'static OnGround,
    &'static PhysicsBody,
    Option<&'static MovementSounds>,
);
type MovingPlayer = (
    Entity,
    &'static Position,
    &'static PlayerInput,
    Option<&'static GameMode>,
    Option<&'static PlayerState>,
);
type OnFoot<Kind, Gone> = (With<Kind>, Without<Gone>, Without<Riding>);

/// System (exclusive, after everything moved): the steps of this tick. Only
/// actors with a listener within a chunk are followed.
pub(crate) fn emit_movement(
    world: &mut World,
    mobs: &mut QueryState<MovingMob, OnFoot<MobKind, Dead>>,
    players: &mut QueryState<MovingPlayer, OnFoot<Player, crate::entity::player_life::Dead>>,
    mut courses: Local<HashMap<Entity, Course>>,
    mut movers: Local<Vec<Mover>>,
) {
    let Some(ears) = world.get_resource::<Vibrations>() else {
        return;
    };
    movers.extend(
        mobs.iter(world)
            .map(|(actor, position, on_ground, body, sounds)| Mover {
                actor,
                feet: position.0,
                size: (body.width, body.height),
                on_ground: on_ground.0,
                glides: false,
                sounds: sounds.copied().unwrap_or_default(),
            })
            .filter(|mover| mover.feet.is_finite() && !ears.is_silent(mover.feet)),
    );
    movers.extend(
        players
            .iter(world)
            .filter(|(_, _, _, mode, _)| mode.is_none_or(GameMode::has_collision))
            .map(|(actor, position, input, _, state)| Mover {
                actor,
                feet: position.0 - DVec3::Y * PLAYER_EYE_HEIGHT,
                size: (PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT),
                on_ground: input.on_ground,
                glides: state.is_some_and(|state| state.gliding),
                sounds: MovementSounds::default(),
            })
            .filter(|mover| mover.feet.is_finite() && !ears.is_silent(mover.feet)),
    );
    let tick = now(world);
    for mover in movers.drain(..) {
        let body = Aabb::from_feet(mover.feet, mover.size.0, mover.size.1);
        let in_water = living_liquid(world, body) == Some(LiquidKind::Water);
        let known = courses.get(&mover.actor).copied().filter(|course| {
            course.tick + 1 == tick && course.feet.distance(mover.feet) <= PUT_THERE
        });
        let Some(known) = known else {
            // Not heard until its next move.
            let course = Course {
                tick,
                feet: mover.feet,
                walked: 0.0,
                top: mover.feet.y,
                on_ground: mover.on_ground,
                in_water,
            };
            courses.insert(mover.actor, course);
            continue;
        };
        let (course, heard) = known.follow(&mover, in_water, tick);
        courses.insert(mover.actor, course);
        if heard.is_empty() {
            continue;
        }
        let under = (mover.feet - DVec3::Y * UNDERFOOT).floor().as_ivec3();
        let ground = world.block_at(under).filter(|_| mover.on_ground);
        for event in heard {
            let vibration = Vibration {
                event,
                at: mover.feet,
                source: Some(mover.actor),
            };
            emit(world, vibration, ground);
        }
    }
    courses.retain(|_, course| course.tick == tick);
}
