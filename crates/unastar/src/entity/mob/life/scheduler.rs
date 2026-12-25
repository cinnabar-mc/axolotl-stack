//! `minecraft:scheduler` (compiled in `mob::components::scheduler`): the fox's
//! voice by day, at night and asleep, and the hours a villager keeps.
//!
//! The first event whose filter passes is on ("If any filter criteria overlap
//! the first defined event will be picked", says the published description).
//! When another one comes on it fires, after a random delay between
//! `min_delay_secs` and `max_delay_secs`; while it stays on it does not fire
//! again. Each mob looks at its schedule once in [`SCHEDULE_LOOK_TICKS`], on
//! its own tick. A loaded mob fires the event that is on once more.

use bevy_ecs::prelude::*;

use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::RuntimeId;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::scheduler::{Schedule, SchedulerConfig};
use crate::entity::mob::constants::SCHEDULE_LOOK_TICKS;
use crate::entity::mob::events::{MobFacts, fire_named};
use crate::entity::mob::state::Dead;

type Scheduled = (
    Entity,
    &'static RuntimeId,
    &'static SchedulerConfig,
    &'static Schedule,
);

/// System (exclusive, `EntityLogicSet`): follow every mob's schedule.
#[allow(clippy::type_complexity)]
pub fn tick_schedulers(
    world: &mut World,
    mobs: &mut QueryState<Scheduled, (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<(Entity, SchedulerConfig, Schedule)>>,
) {
    let now = world.resource::<TickCounter>().current;
    due.extend(
        mobs.iter(world)
            .filter(|(_, id, _, schedule)| {
                schedule.fires_at.is_some_and(|at| at <= now)
                    || (id.0 as u64)
                        .wrapping_add(now)
                        .is_multiple_of(SCHEDULE_LOOK_TICKS)
            })
            .map(|(mob, _, config, schedule)| (mob, config.clone(), *schedule)),
    );
    for (mob, config, mut schedule) in due.drain(..) {
        let on = config.events.iter().position(|(filter, _)| {
            filter.evaluate(&MobFacts {
                world,
                entity: mob,
                other: None,
            })
        });
        if on != schedule.current {
            let delay = config
                .delay
                .draw(&mut world.get_resource_or_init::<EntityRandom>().0);
            schedule = Schedule {
                current: on,
                fires_at: on.map(|_| now + delay),
            };
        }
        let event = schedule
            .current
            .filter(|_| schedule.fires_at.is_some_and(|at| at <= now))
            .and_then(|index| config.events.get(index));
        if event.is_some() {
            schedule.fires_at = None;
        }
        if let Some(mut state) = world.get_mut::<Schedule>(mob) {
            *state = schedule;
        }
        if let Some((_, event)) = event {
            fire_named(world, mob, event, None, "scheduler");
        }
    }
}
