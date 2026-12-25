//! A mob asleep in its bed (`minecraft:behavior.sleep` takes it there).
//!
//! Measured on BDS 1.26.51 (docs/research/technical-bds-1.26.51.md, "One evening,
//! night and morning"): it lies `sleep_y_offset` above the bed's block, its box
//! as `sleep_collider_width` and `_height` say, `SLEEPING`, and nothing else
//! changes: not the bed's `occupied_bit`, and no bed position is sent. As the
//! clock reaches the morning it has all its health back, its own box, and stands
//! half a block above the floor beside the pillow.
//!
//! Provisional: which side of the bed that is (a player's), and that it also gets
//! up when the bed is gone, a player lies in it or clicks it, or it is hurt; then
//! it does not heal. A click at a sleeping trader wakes it and opens no screen
//! (`measured/technical/trade_asleep.json`). A nitwit lies until its schedule ends, two hours later.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;

use super::NITWIT;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{Health, Position, Rotation, Velocity};
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::components::village::SleepGoal;
use crate::entity::mob::derive_entity;
use crate::entity::mob::events::is_family;
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::player_life::sleep;
use crate::world::rules::WorldTime;

/// How high above the floor it stands as it gets up.
const RISE: f64 = 0.5;
/// The ticks of a day, and until when a day is young enough to end a sleep.
const DAY: i64 = 24_000;
const MORNING_ENDS: i64 = 2_000;

/// The mob sleeps in the bed with its head at `head` since tick `since`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct Asleep {
    pub head: IVec3,
    pub since: u64,
    /// Its box while it sleeps, and how high above the bed's block it lies.
    pub size: (f32, f32),
    height: f64,
}

/// What the sleep goal does with the bed it reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BedWork {
    LieDown(IVec3),
    GetUp,
}

/// Whether `mob` gets up now because it is morning.
pub fn is_morning(world: &World, mob: Entity) -> bool {
    let time = world
        .get_resource::<WorldTime>()
        .map_or(0, |time| time.ticks.rem_euclid(DAY));
    time < MORNING_ENDS && !is_family(world, mob, NITWIT)
}

pub fn finish(world: &mut World, mob: Entity, work: BedWork) {
    match work {
        BedWork::LieDown(head) => lie_down(world, mob, head),
        BedWork::GetUp => get_up(world, mob),
    }
}

fn lie_down(world: &mut World, mob: Entity, head: IVec3) {
    let Some((size, height)) = world
        .get::<SleepGoal>(mob)
        .map(|goal| (goal.sleeping_box, goal.height))
    else {
        return;
    };
    if world.get::<Dead>(mob).is_some()
        || world.get::<Asleep>(mob).is_some()
        || is_morning(world, mob)
    {
        return;
    }
    let Some(yaw) = sleep::free_bed(world, head) else {
        return;
    };
    let asleep = Asleep {
        head,
        since: world.resource::<TickCounter>().current,
        size,
        height,
    };
    let mut sleeper = world.entity_mut(mob);
    sleeper.insert(asleep);
    if let Some(mut rotation) = sleeper.get_mut::<Rotation>() {
        rotation.yaw = yaw;
        rotation.head_yaw = yaw;
    }
    set_flag(&mut sleeper, actor_flags::SLEEPING, true);
    derive_entity(world, mob);
    hold(world, mob, &asleep);
}

/// `mob` gets up, if it sleeps: beside its bed, with its own box again.
pub fn get_up(world: &mut World, mob: Entity) {
    let mut sleeper = world.entity_mut(mob);
    let Some(asleep) = sleeper.take::<Asleep>() else {
        return;
    };
    set_flag(&mut sleeper, actor_flags::SLEEPING, false);
    derive_entity(world, mob);
    if world.get::<Dead>(mob).is_none()
        && let Some(spot) = sleep::beside_bed(world, asleep.head)
        && let Some(mut position) = world.get_mut::<Position>(mob)
    {
        position.0 = spot.as_dvec3() + DVec3::new(0.5, RISE, 0.5);
    }
}

/// Wake the mob in the bed with its head at `head`; whether there was one.
pub fn wake_who_lies(world: &mut World, head: IVec3) -> bool {
    let mut sleepers = world.query::<(Entity, &Asleep)>();
    let sleeper = sleepers
        .iter(world)
        .find(|(_, asleep)| asleep.head == head)
        .map(|(mob, _)| mob);
    if let Some(mob) = sleeper {
        get_up(world, mob);
    }
    sleeper.is_some()
}

/// Keep the sleeper on its bed: nothing pushes it off.
fn hold(world: &mut World, mob: Entity, asleep: &Asleep) {
    let place = asleep.head.as_dvec3() + DVec3::new(0.5, asleep.height, 0.5);
    if let Some(mut position) = world.get_mut::<Position>(mob)
        && position.0 != place
    {
        position.0 = place;
    }
    if let Some(mut velocity) = world.get_mut::<Velocity>(mob)
        && velocity.0 != DVec3::ZERO
    {
        velocity.0 = DVec3::ZERO;
    }
}

/// System (exclusive, `EntityLogicSet`): sleepers stay on their beds and get
/// up when they are disturbed or the morning comes. Their sleep goal ends with
/// the sleep.
pub fn tick_asleep(
    world: &mut World,
    sleepers: &mut QueryState<(Entity, &Asleep, Option<&LastHurt>)>,
    players: &mut QueryState<&sleep::Sleeping>,
    mut lying: Local<Vec<(Entity, Asleep, bool)>>,
) {
    lying.extend(
        sleepers.iter(world).map(|(mob, asleep, hurt)| {
            (mob, *asleep, hurt.is_some_and(|h| h.tick >= asleep.since))
        }),
    );
    if lying.is_empty() {
        return;
    }
    let taken: Vec<IVec3> = players.iter(world).map(|sleeping| sleeping.head).collect();
    for (mob, asleep, hurt) in lying.drain(..) {
        let disturbed = hurt
            || world.get::<Dead>(mob).is_some()
            || !sleep::bed_stands(world, asleep.head)
            || taken.contains(&asleep.head);
        if disturbed {
            get_up(world, mob);
        } else if is_morning(world, mob) {
            if let Some(mut health) = world.get_mut::<Health>(mob) {
                health.current = health.max;
            }
            get_up(world, mob);
        } else {
            hold(world, mob, &asleep);
        }
    }
}
