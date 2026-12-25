//! Minecarts: on rails they follow the track, off them they fall and slide.
//!
//! Measured (BDS 1.26.51, `mob/net/testdata/bds-1.26.51-replication.json`): a
//! falling cart gains 0.04 a tick before it moves, with no drag, and stops
//! dead where it lands. On rails and off their end, empty and ridden, it is
//! followed tick by tick (`unastar-data/data/measured/technical/carts.json`).
//! From the definitions: the top speed (`minecraft:rail_movement`) and what
//! activator rails do (`minecraft:rail_sensor`). Provisional: the rider's
//! push.
//!
//! The server moves every cart by itself. A riding player's keys push a slow
//! cart a little, as they do in the game; no position it reports is read.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::damage::{self, Spark};
use super::push::Nearby;
use super::{GRAVITY, Vehicle, container_data, driver, fire_filtered};
use crate::entity::components::{OnGround, PhysicsBody, PlayerInput, Position, Rotation, Velocity};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::storage::InventoryConfig;
use crate::entity::mob::components::vehicle::{RailMovement, RailSensor, Stackable};
use crate::entity::riding::place::facing;
use crate::entity::riding::{let_off, riders_of};
use crate::entity::systems::physics::{BlockSource, collides_with_blocks, move_aabb_among};
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::server::game::block_update::rails::{connections, direction, rail_kind};

/// How far above a rail's block floor a cart stands on it.
const RAIL_TOP: f64 = 0.15;
/// Blocks a tick a slope adds.
const SLOPE: f64 = 0.007_812_5;
/// Speed gained for each block a tick took the cart down.
const DROP_GAIN: f64 = 0.05;
/// What a powered rail adds a tick, and the speed it starts a cart at that
/// stands against a block, for an empty and for a ridden cart.
const EMPTY_BOOST: f64 = 0.06;
const RIDDEN_BOOST: f64 = 0.045;
const EMPTY_START: f64 = 0.02;
const RIDDEN_START: f64 = 0.015;
/// Below this a powered rail starts a cart rather than speeding it up.
const STANDING: f64 = 0.01;
/// What a powered rail without power leaves a cart, and the speed it stops
/// it below.
const BRAKE: f64 = 0.5;
const BRAKED_TO_REST: f64 = 0.03;
/// The share of its speed a ridden and an empty cart keep, and one with a chest
/// or a hopper (`mobs/pushed.json`). Provisional: whatever is in it.
const RIDDEN_GLIDE: f64 = 0.997;
const EMPTY_GLIDE: f64 = 0.96;
const LADEN_GLIDE: f64 = 0.995;
/// The share of its speed a ridden cart moves by on rails; off them it moves by all
/// of it (`technical/carts.json`: the last rail of a ridden trial). The ridden boost,
/// start and limits are of what it moves by.
const RIDDEN_SHARE: f64 = 0.75;
/// A rider pushes a cart slower than this, by so much a tick. Provisional.
const RIDER_PUSHES_BELOW: f64 = 0.1;
const RIDER_PUSH: f64 = 0.01;
/// The share of its speed a cart off rails keeps on the ground; in the air it
/// keeps all.
const GROUND_SLIDE: f64 = 0.5;
/// The box that goes round a bend: a whole cart would catch on the block in
/// the inner corner. At its top speed a cart overshoots the end of a bend by
/// 0.29 on each axis before the next rail takes it; this box still clears the
/// outer wall of a tunnel one block wide then.
const BEND_WIDTH: f64 = 0.4;
/// Blocks a TNT minecart falls before it goes off as it lands: BDS 1.26.51's
/// lay there from 3 blocks and went off from 4
/// (`unastar-data/data/measured/technical/tnt_carts.json`). A little less, as
/// its steps add up with rounding.
const EXPLOSIVE_FALL: f64 = 4.0 - 1.0e-6;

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
    /// It has room for things (`minecraft:inventory`).
    pub laden: bool,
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
    /// One tick on `track`, in the measured order: it is slowed; a slope pulls
    /// it; it moves, no farther than its top speed; a powered rail pushes it.
    /// The speed it has may be more than it moves by, and is used up later.
    pub fn run(&self, blocks: &impl BlockSource, track: &Track, from: Motion) -> Motion {
        let start = track.point(from.feet);
        let line = track.line();
        let (share, glide, boost, start_speed) = if self.ridden {
            (RIDDEN_SHARE, RIDDEN_GLIDE, RIDDEN_BOOST, RIDDEN_START)
        } else {
            let glide = if self.laden { LADEN_GLIDE } else { EMPTY_GLIDE };
            (1.0, glide, EMPTY_BOOST, EMPTY_START)
        };
        let velocity = from.velocity.with_y(0.0) * share * glide + track.downhill() * SLOPE;
        let along = |v: DVec3| if v.dot(line) < 0.0 { -line } else { line };
        let mut ahead = along(velocity);
        let mut speed = velocity.length();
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
        let out = move_aabb_among(blocks, aabb, first, self.others);
        let moved = out.moved + move_aabb_among(blocks, out.aabb, way - first, self.others).moved;
        // A wall takes its speed, and so does a cart or a boat it runs into
        // (`mobs/pushed.json`): what sends it back is their push (`super::push`).
        if (moved - way).length_squared() > 1.0e-12 {
            speed = 0.0;
        }

        let at = start + moved;
        let step = at.floor().as_ivec3().with_y(0) - track.pos.with_y(0);
        let mut on = Some(*track);
        let mut feet = track.point(at);
        if step != IVec3::ZERO {
            let (next, height) = track.next(blocks, step);
            on = next;
            // It gets to the middle of a bend with its next step.
            feet = at.with_y(next.map_or(height, |next| next.point(at).y));
            ahead = step.as_dvec3().normalize();
        }
        if on.is_some() && speed > 0.0 {
            speed = (speed + (start.y - feet.y) * DROP_GAIN).max(0.0);
        }
        if track.kind == (RailKind::Powered { on: true }) {
            if speed > STANDING {
                speed += boost;
            } else if let Some(away) = track.start(blocks) {
                ahead = away;
                speed = start_speed;
            }
        }
        if let Some(on) = on {
            let line = on.line();
            ahead = if ahead.dot(line) < 0.0 { -line } else { line };
        }
        Motion {
            feet,
            velocity: ahead * speed / share,
            on_ground: on.is_some(),
        }
    }

    /// One tick off the rails.
    pub fn fall(&self, blocks: &impl BlockSource, from: Motion) -> Motion {
        let slide = if from.on_ground { GROUND_SLIDE } else { 1.0 };
        let across = from.velocity.with_y(0.0).clamp_length_max(self.max_speed) * slide;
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
        // The one with a command block has the component, and no room.
        laden: world.get::<InventoryConfig>(cart).is_some()
            && world
                .get::<MobKind>(cart)
                .and_then(|kind| container_data(kind.0.actor_type?))
                .is_none(),
        push: rider_push(world, cart),
        others: &others,
    };
    let track = Track::under(&*world, feet);
    let to = match &track {
        Some(track) => shape.run(&*world, track, from),
        None => shape.fall(&*world, from),
    };
    store(world, cart, from, to);
    if landed_hard(world, cart, from, to) && damage::prime(world, cart, Spark::Fall) {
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
    // It faces the way it went, across the corner of a bend too.
    let way = (to.feet - from.feet).with_y(0.0);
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
    let ticks = match rail {
        Some(RailKind::Activator { on: true }) => sensor.ticks_command_on_activate,
        Some(RailKind::Activator { on: false }) => sensor.ticks_command_on_deactivate,
        _ => false,
    };
    crate::server::game::operator_blocks::minecart::on_rail(world, cart, ticks);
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

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::entity::systems::physics::tests::TestBlocks;

    const RAIL: &str = "minecraft:rail";
    const POWERED: &str = "minecraft:golden_rail";
    // `rail_direction`s.
    const NORTH_SOUTH: i32 = 0;
    const EAST_WEST: i32 = 1;
    const UP_EAST: i32 = 2;
    const UP_WEST: i32 = 3;
    const SOUTH_WEST: i32 = 7;

    fn rail(blocks: &mut TestBlocks, pos: [i32; 3], kind: &str, way: i32, on: bool) {
        let entry = blocks.registry().get_by_name(kind).unwrap();
        let mut state = entry
            .with_state_value(
                entry.default_state_id,
                "rail_direction",
                StateValue::Int(way),
            )
            .unwrap();
        if kind != RAIL {
            state = entry
                .with_state_value(state, "rail_data_bit", StateValue::Byte(u8::from(on)))
                .unwrap();
        }
        blocks.set_state(IVec3::from(pos), state);
    }

    fn flat(blocks: &mut TestBlocks, along: std::ops::RangeInclusive<i32>, y: i32) {
        for x in along {
            rail(blocks, [x, y, 0], RAIL, EAST_WEST, false);
        }
    }

    fn powered(blocks: &mut TestBlocks, along: std::ops::RangeInclusive<i32>, y: i32) {
        for x in along {
            rail(blocks, [x, y, 0], POWERED, EAST_WEST, true);
        }
    }

    fn stone(blocks: &mut TestBlocks, x: i32, heights: std::ops::Range<i32>) {
        for y in heights {
            blocks.set(IVec3::new(x, y, 0), "minecraft:stone");
        }
    }

    /// The track of a trial (`tools/bds-sweep/technical/scenarios/carts.js`),
    /// where its cart starts, and the push it gets after ten ticks.
    fn trial(name: &str) -> (TestBlocks, DVec3, f64) {
        let mut b = TestBlocks::default();
        for x in -1..=130 {
            stone(&mut b, x, -1..0);
        }
        for (x, z) in (8..=10).flat_map(|x| (1..=6).map(move |z| (x, z))) {
            b.set(IVec3::new(x, -1, z), "minecraft:stone");
        }
        stone(&mut b, 0, 0..1);
        let mut start = DVec3::new(1.5, 0.0, 0.5);
        let mut push = 0.0;
        match name.split(", ").next().unwrap() {
            "one powered rail" => {
                flat(&mut b, 1..=60, 0);
                powered(&mut b, 1..=1, 0);
            }
            "six powered rails" => {
                flat(&mut b, 1..=120, 0);
                powered(&mut b, 1..=6, 0);
            }
            "powered all the way" => powered(&mut b, 1..=50, 0),
            "unpowered golden rails brake" => {
                flat(&mut b, 1..=60, 0);
                powered(&mut b, 1..=4, 0);
                for x in 12..=16 {
                    rail(&mut b, [x, 0, 0], POWERED, EAST_WEST, false);
                }
            }
            "up five and down again" => {
                flat(&mut b, 1..=50, 0);
                powered(&mut b, 1..=6, 0);
                for i in 0..5 {
                    stone(&mut b, 12 + i, 0..i);
                    rail(&mut b, [12 + i, i, 0], RAIL, UP_EAST, false);
                    stone(&mut b, 21 + i, 0..4 - i);
                    rail(&mut b, [21 + i, 4 - i, 0], RAIL, UP_WEST, false);
                }
                for x in 17..=20 {
                    stone(&mut b, x, 0..5);
                }
                flat(&mut b, 17..=20, 5);
            }
            "down a long slope from rest" => {
                stone(&mut b, 1, 11..12);
                flat(&mut b, 1..=1, 12);
                for i in 0..12 {
                    stone(&mut b, 2 + i, 0..11 - i);
                    rail(&mut b, [2 + i, 11 - i, 0], RAIL, UP_WEST, false);
                }
                flat(&mut b, 14..=70, 0);
                start = DVec3::new(4.5, 9.0, 0.5);
            }
            "detector rails" => {
                flat(&mut b, 1..=60, 0);
                powered(&mut b, 1..=2, 0);
                for x in 8..=10 {
                    let kind = "minecraft:detector_rail";
                    rail(&mut b, [x, 0, 0], kind, EAST_WEST, false);
                }
            }
            "round a curve" => {
                flat(&mut b, 1..=8, 0);
                powered(&mut b, 1..=3, 0);
                rail(&mut b, [9, 0, 0], RAIL, SOUTH_WEST, false);
                for z in 1..=4 {
                    rail(&mut b, [9, 0, z], RAIL, NORTH_SOUTH, false);
                }
            }
            "off the end onto grass" => {
                flat(&mut b, 1..=8, 0);
                powered(&mut b, 1..=3, 0);
            }
            "off the end over an edge" => {
                for x in 0..=8 {
                    stone(&mut b, x, 0..4);
                }
                stone(&mut b, 0, 4..5);
                flat(&mut b, 1..=8, 4);
                powered(&mut b, 1..=3, 4);
                start.y = 4.0;
            }
            "into a stone" => {
                flat(&mut b, 1..=12, 0);
                powered(&mut b, 1..=3, 0);
                stone(&mut b, 13, 0..1);
            }
            "a push of 0.1 west onto powered rails" => {
                flat(&mut b, 1..=30, 0);
                powered(&mut b, 2..=5, 0);
                (start.x, push) = (8.5, -0.1);
            }
            "a push of 0.5 on grass" => (start.x, push) = (2.5, 0.5),
            pushed => {
                flat(&mut b, 1..=60, 0);
                start.x = 2.5;
                push = match pushed {
                    "a push of 0.5 on flat rail" => 0.5,
                    "a push of 1.5 on flat rail" => 1.5,
                    _ => panic!("{pushed}"),
                };
            }
        }
        (b, start, push)
    }

    /// Every trial of `measured/technical/carts.json`, tick by tick, to within
    /// 0.0004 blocks: rails under power and without, slopes, a curve, off the
    /// end and into a wall, empty and with a rider.
    #[test]
    fn carts_run_as_on_bds() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../unastar-data/data/measured/technical/carts.json"
        ))
        .unwrap();
        let cases = fixture["cases"].as_object().unwrap();
        assert_eq!(cases.len(), 25);
        for (name, case) in cases {
            let (blocks, start, push) = trial(name);
            let shape = Cart {
                width: 0.98,
                height: 0.7,
                max_speed: 0.4,
                ridden: name.ends_with(" in it"),
                laden: false,
                push: None,
                others: &[],
            };
            let mut cart = Motion {
                feet: start,
                velocity: DVec3::ZERO,
                on_ground: false,
            };
            let mut yaw = 0.0;
            let mut tick = 0;
            for row in case["rows"].as_array().unwrap() {
                while tick < row[0].as_u64().unwrap() {
                    tick += 1;
                    if tick == 11 {
                        cart.velocity.x += push;
                    }
                    let before = cart.feet;
                    cart = match Track::under(&blocks, cart.feet) {
                        Some(track) => shape.run(&blocks, &track, cart),
                        None => shape.fall(&blocks, cart),
                    };
                    let way = (cart.feet - before).with_y(0.0);
                    if way.length_squared() > 1.0e-6 {
                        yaw = turned_to(yaw, way);
                    }
                }
                if row[1] == "cart" {
                    let bds =
                        DVec3::from_array(std::array::from_fn(|i| row[2][i].as_f64().unwrap()));
                    let off = cart.feet.distance(bds);
                    assert!(off < 4.0e-4, "{name}, tick {tick}: {} for {bds}", cart.feet);
                } else if name == "round a curve" {
                    let bds = row[2].as_f64().unwrap();
                    let off = f64::from(yaw) - bds;
                    assert!(off.abs() < 0.06, "tick {tick}: yaw {yaw} for {bds}");
                }
            }
        }
    }
}
