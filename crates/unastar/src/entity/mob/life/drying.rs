//! `minecraft:drying_out_timer` (the axolotl and the dolphin on land): out
//! of water and rain the timer runs down and `dried_out_event` fires, whose
//! damage the definitions author; back in either, `stopped_drying_out_event`
//! fires at once, also for a mob the timer reaches wet. A splash water
//! bottle adds `water_bottle_refill_time` and brings a dried out mob back
//! (`recover_after_dried_out_event`).
//!
//! Provisional: that the bottle never adds more than the full time, and that
//! wet means what the `in_water_or_rain` filter says
//! ([`MobFacts::soaked`]). The definitions hand the mob back and forth
//! between the two, so they have to agree.

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::ecs::TickCounter;
use crate::entity::components::{PhysicsBody, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{DryingOutConfig, SelfEvent};
use crate::entity::mob::events::{MobFacts, fire_named};
use crate::entity::mob::state::Dead;
use crate::registry::collision::Aabb;

/// How far a mob with the timer has dried.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub enum Drying {
    Wet,
    /// Dries out at this tick.
    Until(u64),
    DriedOut,
}

type Drier = (Entity, &'static DryingOutConfig, Option<&'static Drying>);

/// System (exclusive, `EntityLogicSet`): run the drying timers.
#[allow(clippy::type_complexity)]
pub fn tick_drying(
    world: &mut World,
    mobs: &mut QueryState<Drier, (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<(Entity, Drying, Option<SelfEvent>)>>,
) {
    let now = world.resource::<TickCounter>().current;
    let view: &World = world;
    due.extend(mobs.iter(view).filter_map(|(mob, config, drying)| {
        let facts = MobFacts {
            world: view,
            entity: mob,
            other: None,
        };
        let wet = facts.soaked(mob).unwrap_or(false);
        Some(match drying {
            Some(Drying::Wet) if wet => return None,
            _ if wet => (mob, Drying::Wet, config.stopped.clone()),
            None | Some(Drying::Wet) => (
                mob,
                Drying::Until(now + u64::from(config.total_ticks)),
                None,
            ),
            Some(Drying::Until(tick)) if now >= *tick => {
                (mob, Drying::DriedOut, config.dried_out.clone())
            }
            Some(Drying::Until(_) | Drying::DriedOut) => return None,
        })
    }));
    for (mob, drying, event) in due.drain(..) {
        world.entity_mut(mob).insert(drying);
        if let Some(event) = event {
            fire_named(world, mob, &event, None, "drying_out_timer");
        }
    }
}

/// A splash water bottle broke at `at`: every drying mob whose box is within
/// a splash potion's reach of it gets its refill.
pub(crate) fn splash_water(world: &mut World, at: DVec3) {
    let now = world.resource::<TickCounter>().current;
    let mut mobs = world.query_filtered::<(
        Entity,
        &Position,
        &PhysicsBody,
        &DryingOutConfig,
        &mut Drying,
    ), Without<Dead>>();
    let mut recovered = Vec::new();
    for (mob, feet, body, config, mut drying) in mobs.iter_mut(world) {
        let aabb = Aabb::from_feet(feet.0, body.width, body.height);
        let distance = at.clamp(aabb.min, aabb.max).distance(at);
        if config.refill_ticks == 0
            || crate::entity::projectile::potion::splash_factor(distance).is_none()
        {
            continue;
        }
        let refill = u64::from(config.refill_ticks);
        match *drying {
            Drying::Wet => {}
            Drying::Until(tick) => {
                let full = now + u64::from(config.total_ticks);
                *drying = Drying::Until((tick + refill).min(full));
            }
            Drying::DriedOut => {
                *drying = Drying::Until(now + refill);
                recovered.push((mob, config.recovered.clone()));
            }
        }
    }
    for (mob, event) in recovered {
        if let Some(event) = event {
            fire_named(world, mob, &event, None, "drying_out_timer");
        }
    }
}
