//! Minecarts: on rails they follow the track, off them they fall and slide.
//!
//! Measured (BDS 1.26.51, `mob/net/testdata/bds-1.26.51-replication.json`): a
//! falling cart gains 0.04 a tick before it moves, with no drag, and stops
//! dead where it lands. From the definitions: the top speed
//! (`minecraft:rail_movement`) and what activator rails do
//! (`minecraft:rail_sensor`). Provisional, after public descriptions of the
//! older editions: the pull of slopes, what powered rails give and take, the
//! friction, the rider's push and how high a cart sits.
//!
//! The server moves every cart by itself. A riding player's keys push a slow
//! cart a little, as they do in the game; no position it reports is read.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::push::Nearby;
use super::{GRAVITY, Vehicle, damage, driver, fire_filtered};
use crate::entity::components::{OnGround, PhysicsBody, PlayerInput, Position, Rotation, Velocity};
use crate::entity::mob::components::vehicle::{RailMovement, RailSensor, Stackable};
use crate::entity::riding::place::facing;
use crate::entity::riding::{let_off, riders_of};
use crate::entity::systems::physics::{BlockSource, collides_with_blocks, move_aabb_among};
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::server::game::block_update::rails::{connections, direction, rail_kind};

/// How far above a rail's block floor a cart stands on it (BDS 1.26.51, as
/// everything called measured here: `mob/testdata/bds-1.26.51-minecart.json`).
const RAIL_TOP: f64 = 0.15;
/// Blocks a tick a slope adds.
const SLOPE: f64 = 0.007_812_5;
/// Speed gained for each block a tick took the cart down.
const DROP_GAIN: f64 = 0.05;
/// What a powered rail adds a tick, and the speed it starts a cart at that
/// stands against a block (measured).
const BOOST: f64 = 0.06;
const START: f64 = 0.02;
/// Below this a powered rail starts a cart rather than speeding it up.
const STANDING: f64 = 0.01;
/// What a powered rail without power leaves a cart, and the speed it stops
/// it below.
const BRAKE: f64 = 0.5;
const BRAKED_TO_REST: f64 = 0.03;
/// The share of its speed a ridden and an empty (measured) cart keep.
const RIDDEN_GLIDE: f64 = 0.997;
const EMPTY_GLIDE: f64 = 0.96;
/// A rider pushes a cart slower than this, by so much a tick.
const RIDER_PUSHES_BELOW: f64 = 0.1;
const RIDER_PUSH: f64 = 0.01;
/// Shares kept off rails, on the ground (measured) and in the air.
const GROUND_SLIDE: f64 = 0.5;
const AIR_SLIDE: f64 = 0.95;
/// The box that goes round a bend: a whole cart would catch on the block in
/// the inner corner. At its top speed a cart overshoots the end of a bend by
/// 0.29 on each axis before the next rail takes it; this box still clears the
/// outer wall of a tunnel one block wide then.
const BEND_WIDTH: f64 = 0.4;
/// Blocks a TNT minecart falls before it goes off as it lands.
const EXPLOSIVE_FALL: f64 = 3.0;

/// What a rail does beyond guiding a cart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RailKind {
    Plain,
    Powered { on: bool },
    Activator { on: bool },
}

/// A rail block and the two sides it joins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Track {
    pub pos: IVec3,
    /// Steps to the blocks its ends lead to; the upper end of a slope leads
    /// a block up.
    ends: [IVec3; 2],
    pub kind: RailKind,
}

impl Track {
    /// The rail at `pos`.
    pub fn at(blocks: &impl BlockSource, pos: IVec3) -> Option<Self> {
        let state = blocks.block_at(pos)?;
        let entry = blocks.registry().get_by_runtime_id(state)?;
        rail_kind(entry)?;
        let ends = connections(IVec3::ZERO, direction(entry, state));
        let on = entry.state_value(state, "rail_data_bit") == Some(StateValue::Byte(1));
        Some(Self {
            pos,
            ends: [*ends.first()?, *ends.get(1)?],
            kind: match entry.string_id.as_str() {
                "minecraft:golden_rail" => RailKind::Powered { on },
                "minecraft:activator_rail" => RailKind::Activator { on },
                _ => RailKind::Plain,
            },
        })
    }

    /// The rail under a cart at `feet`: in the block it stands in, or, near
    /// the top of a slope, the one below.
    pub fn under(blocks: &impl BlockSource, feet: DVec3) -> Option<Self> {
        let pos = feet.floor().as_ivec3();
        Self::at(blocks, pos - IVec3::Y).or_else(|| Self::at(blocks, pos))
    }

    /// Where a cart is on the edge of the block at end `index`.
    fn end(&self, index: usize) -> DVec3 {
        let step = self.ends[index].as_dvec3();
        self.pos.as_dvec3() + DVec3::new(0.5 + step.x / 2.0, RAIL_TOP + step.y, 0.5 + step.z / 2.0)
    }

    /// The point of the track nearest to `at`, seen from above.
    pub fn point(&self, at: DVec3) -> DVec3 {
        let (from, to) = (self.end(0), self.end(1));
        let line = (to - from).with_y(0.0);
        let share = (at - from).with_y(0.0).dot(line) / line.length_squared();
        from + (to - from) * share.clamp(0.0, 1.0)
    }

    /// The way along the track, from its first end to its second.
    fn line(&self) -> DVec3 {
        (self.end(1) - self.end(0)).with_y(0.0).normalize()
    }

    /// Down a slope; zero on the level.
    fn downhill(&self) -> DVec3 {
        self.ends
            .iter()
            .filter(|end| end.y > 0)
            .map(|end| -end.with_y(0).as_dvec3())
            .sum()
    }

    fn sloped(&self) -> bool {
        self.ends.iter().any(|end| end.y > 0)
    }

    /// The part of `way` along a bend that leads away from its inner corner.
    fn outward(&self, way: DVec3) -> DVec3 {
        let corner = (self.ends[0] + self.ends[1]).as_dvec3();
        DVec3::new(
            if way.x * corner.x < 0.0 { way.x } else { 0.0 },
            0.0,
            if way.z * corner.z < 0.0 { way.z } else { 0.0 },
        )
    }

    fn bends(&self) -> bool {
        self.ends[0].with_y(0) + self.ends[1].with_y(0) != IVec3::ZERO
    }

    /// The rail a cart gets to over the end that leads `step` away, and the
    /// height it leaves the rails at if there is none: the floor (measured).
    fn next(&self, blocks: &impl BlockSource, step: IVec3) -> (Option<Self>, f64) {
        let rise = self
            .ends
            .iter()
            .find(|end| end.with_y(0) == step)
            .map_or(0, |end| end.y);
        let pos = self.pos + step + IVec3::Y * rise;
        let next = Self::at(blocks, pos).or_else(|| Self::at(blocks, pos - IVec3::Y));
        (next, f64::from(pos.y))
    }

    /// A cart at rest on a powered rail that ends at a block is sent away
    /// from it.
    fn start(&self, blocks: &impl BlockSource) -> Option<DVec3> {
        if self.sloped() || self.bends() {
            return None;
        }
        self.ends
            .iter()
            .find(|end| {
                let beside = self.pos + **end;
                let middle = beside.as_dvec3() + DVec3::splat(0.5);
                // What is not loaded is solid, but no block to start from.
                blocks.block_at(beside).is_some()
                    && collides_with_blocks(blocks, Aabb::from_feet(middle, 0.1, 0.1))
            })
            .map(|end| -end.as_dvec3())
    }
}

/// What a cart is, apart from its motion.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cart<'a> {
    pub width: f64,
    pub height: f64,
    pub max_speed: f64,
    pub ridden: bool,
    /// The way a riding player pushes, a unit vector.
    pub push: Option<DVec3>,
    /// Carts it stops at (`minecraft:is_stackable`).
    pub others: &'a [Aabb],
}

/// Where a cart is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Motion {
    pub feet: DVec3,
    pub velocity: DVec3,
    pub on_ground: bool,
}

impl Cart<'_> {
    /// One tick on `track`, in the measured order: it moves, no farther than
    /// its top speed; a powered rail pushes it; it is slowed. The speed an
    /// empty cart has may be more than it moves by, as measured. A ridden one
    /// was not measured and keeps so much of its speed that it would store
    /// fifty times its top speed, so it has no more than that (provisional).
    pub fn run(&self, blocks: &impl BlockSource, track: &Track, from: Motion) -> Motion {
        let start = track.point(from.feet);
        let line = track.line();
        let velocity = from.velocity.with_y(0.0) + track.downhill() * SLOPE;
        let along = |v: DVec3| if v.dot(line) < 0.0 { -line } else { line };
        let mut ahead = along(velocity);
        let most = if self.ridden {
            self.max_speed
        } else {
            f64::INFINITY
        };
        let mut speed = velocity.length().min(most);
        if let Some(push) = self.push.filter(|_| speed < RIDER_PUSHES_BELOW) {
            let pushed = ahead * speed + push * RIDER_PUSH;
            ahead = along(pushed);
            speed = pushed.dot(ahead);
        } else if track.kind == (RailKind::Powered { on: false }) {
            speed = if speed < BRAKED_TO_REST {
                0.0
            } else {
                speed * BRAKE
            };
        }

        // On a slope the box goes at the height of its top: the block that
        // carries the upper rail is ahead of the lower one.
        let lift = if track.sloped() {
            f64::from(track.pos.y) + 1.0 + RAIL_TOP - start.y
        } else {
            0.0
        };
        let width = if track.bends() {
            self.width.min(BEND_WIDTH)
        } else {
            self.width
        };
        let way = ahead * speed.min(self.max_speed);
        let aabb = Aabb::from_feet(start + DVec3::Y * lift, width, self.height);
        // A move goes along one axis after the other. In a bend it first goes
        // away from the inner corner, which it would cut otherwise.
        let first = if track.bends() {
            track.outward(way)
        } else {
            DVec3::ZERO
        };
        let go = |others: &[Aabb]| {
            let out = move_aabb_among(blocks, aabb, first, others);
            out.moved + move_aabb_among(blocks, out.aabb, way - first, others).moved
        };
        let moved = go(self.others);
        // A wall takes its speed; another cart shares it (`super::push`).
        let free = go(&[]);
        if (free - way).length_squared() > 1.0e-12 {
            speed = 0.0;
        }

        let at = start + moved;
        let step = at.floor().as_ivec3().with_y(0) - track.pos.with_y(0);
        let mut on = Some(*track);
        let mut feet = track.point(at);
        if step != IVec3::ZERO {
            let (next, height) = track.next(blocks, step);
            on = next;
            feet = next.map_or(at.with_y(height), |next| next.point(at));
            ahead = step.as_dvec3().normalize();
        }
        if on.is_some() && speed > 0.0 {
            speed = (speed + (start.y - feet.y) * DROP_GAIN).max(0.0);
        }
        if track.kind == (RailKind::Powered { on: true }) {
            if speed > STANDING {
                speed += BOOST;
            } else if let Some(away) = track.start(blocks) {
                ahead = away;
                speed = START;
            }
        }
        // The track slows and turns what it still carries.
        if let Some(on) = on {
            speed *= if self.ridden {
                RIDDEN_GLIDE
            } else {
                EMPTY_GLIDE
            };
            let line = on.line();
            ahead = if ahead.dot(line) < 0.0 { -line } else { line };
        }
        Motion {
            feet,
            velocity: ahead * speed.min(most),
            on_ground: on.is_some(),
        }
    }

    /// One tick off the rails.
    pub fn fall(&self, blocks: &impl BlockSource, from: Motion) -> Motion {
        let slide = if from.on_ground { GROUND_SLIDE } else { 1.0 };
        let across = (from.velocity.with_y(0.0) * slide).clamp_length_max(self.max_speed);
        let way = across.with_y(from.velocity.y - GRAVITY);
        let moved = move_aabb_among(
            blocks,
            Aabb::from_feet(from.feet, self.width, self.height),
            way,
            self.others,
        );
        let mut velocity = way;
        for axis in 0..3 {
            if moved.moved[axis] != way[axis] {
                velocity[axis] = 0.0;
            }
        }
        if !moved.on_ground {
            velocity *= DVec3::new(AIR_SLIDE, 1.0, AIR_SLIDE);
        }
        Motion {
            feet: moved.aabb.feet(),
            velocity,
            on_ground: moved.on_ground,
        }
    }
}

/// One tick of the minecart `cart`.
pub(super) fn tick(world: &mut World, cart: Entity, nearby: &Nearby) {
    let (Some(feet), Some(velocity), Some(on_ground), Some(body), Some(rails)) = (
        world.get::<Position>(cart).map(|position| position.0),
        world.get::<Velocity>(cart).map(|velocity| velocity.0),
        world.get::<OnGround>(cart).map(|ground| ground.0),
        world.get::<PhysicsBody>(cart).copied(),
        world.get::<RailMovement>(cart).copied(),
    ) else {
        return;
    };
    let from = Motion {
        feet,
        velocity,
        on_ground,
    };
    let others = if world.get::<Stackable>(cart).is_some() {
        nearby.stackable(world, cart, &Aabb::from_feet(feet, body.width, body.height))
    } else {
        Vec::new()
    };
    let shape = Cart {
        width: body.width,
        height: body.height,
        max_speed: rails.max_speed,
        ridden: !riders_of(world, cart).is_empty(),
        push: rider_push(world, cart),
        others: &others,
    };
    let track = Track::under(&*world, feet);
    let to = match &track {
        Some(track) => shape.run(&*world, track, from),
        None => shape.fall(&*world, from),
    };
    store(world, cart, from, to);
    if landed_hard(world, cart, from, to) && damage::prime(world, cart) {
        return;
    }
    sense(world, cart, track.map(|track| track.kind));
}

/// The way the player riding `cart` pushes it with its keys, by its view.
fn rider_push(world: &World, cart: Entity) -> Option<DVec3> {
    let player = driver(world, cart)?;
    let input = world.get::<PlayerInput>(player)?;
    let view = world.get::<Rotation>(player)?.yaw;
    let push =
        facing(view) * f64::from(input.move_z) + facing(view - 90.0) * f64::from(input.move_x);
    push.try_normalize()
}

fn store(world: &mut World, cart: Entity, from: Motion, to: Motion) {
    let mut cart = world.entity_mut(cart);
    if from.feet != to.feet
        && let Some(mut position) = cart.get_mut::<Position>()
    {
        position.0 = to.feet;
    }
    if from.velocity != to.velocity
        && let Some(mut velocity) = cart.get_mut::<Velocity>()
    {
        velocity.0 = to.velocity;
    }
    if from.on_ground != to.on_ground
        && let Some(mut ground) = cart.get_mut::<OnGround>()
    {
        ground.0 = to.on_ground;
    }
    let way = to.velocity.with_y(0.0);
    if way.length_squared() > 1.0e-6
        && let Some(mut rotation) = cart.get_mut::<Rotation>()
    {
        let yaw = turned_to(rotation.yaw, way);
        if rotation.yaw != yaw {
            rotation.yaw = yaw;
        }
    }
}

/// The yaw of a cart that goes along `way`: its box lies along its own x
/// axis, and either end may be ahead, so it takes the smaller turn.
fn turned_to(yaw: f32, way: DVec3) -> f32 {
    let along = way.z.atan2(way.x).to_degrees() as f32;
    let off = (along - yaw + 180.0).rem_euclid(360.0) - 180.0;
    let turned = if off.abs() > 90.0 {
        along + 180.0
    } else {
        along
    };
    turned.rem_euclid(360.0)
}

/// Count the fall of this tick. Returns whether the cart landed from high
/// enough to set TNT off.
fn landed_hard(world: &mut World, cart: Entity, from: Motion, to: Motion) -> bool {
    let Some(mut state) = world.get_mut::<Vehicle>(cart) else {
        return false;
    };
    let fallen = state.fallen + (from.feet.y - to.feet.y).max(0.0);
    state.fallen = if to.on_ground { 0.0 } else { fallen };
    to.on_ground && !from.on_ground && fallen >= EXPLOSIVE_FALL
}

/// `minecraft:rail_sensor`: what the activator rail under a cart does to it.
fn sense(world: &mut World, cart: Entity, rail: Option<RailKind>) {
    let Some(sensor) = world.get::<RailSensor>(cart).cloned() else {
        return;
    };
    let (event, eject) = match rail {
        Some(RailKind::Activator { on: true }) => (&sensor.on_activate, sensor.eject_on_activate),
        Some(RailKind::Activator { on: false }) => {
            (&sensor.on_deactivate, sensor.eject_on_deactivate)
        }
        _ if sensor.check_block_types => (&sensor.on_deactivate, false),
        _ => return,
    };
    if eject {
        let_off(world, cart);
    }
    fire_filtered(world, cart, event.as_ref(), "rail_sensor");
}
