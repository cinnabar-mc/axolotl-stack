//! `minecraft:on_hurt` and `minecraft:on_hurt_by_player`: events a mob fires
//! on itself when a hit lands and it lives. A hit the hurt timer or the
//! damage sensor swallows fires neither. The order of the two is authored
//! nowhere and unmeasured; the vanilla mobs that have both name one event.

use bevy_ecs::prelude::*;
use tracing::warn;

use super::Hit;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{OnHurt, OnHurtByPlayer, TargetTrigger};
use crate::entity::mob::events::{MobFacts, fire_event};

/// `hit` landed on `mob`.
pub fn fire(world: &mut World, mob: Entity, hit: &Hit) {
    let hurt = world.get::<OnHurt>(mob).map(|trigger| trigger.0.clone());
    let by_player = world
        .get::<OnHurtByPlayer>(mob)
        .filter(|_| hit.by_player)
        .map(|trigger| trigger.0.clone());
    for trigger in [hurt, by_player].into_iter().flatten() {
        run(world, mob, &trigger, hit.attacker);
    }
}

fn run(world: &mut World, mob: Entity, trigger: &TargetTrigger, attacker: Option<Entity>) {
    let passes = trigger.filter.as_ref().is_none_or(|filter| {
        filter.evaluate(&MobFacts {
            world,
            entity: mob,
            other: attacker,
        })
    });
    let (Some(event), true) = (&trigger.event, passes) else {
        return;
    };
    let Some(handle) = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.events.event(&event.0))
    else {
        warn!(event = %event.0, "on_hurt names an event the mob does not define");
        return;
    };
    if let Err(error) = fire_event(world, mob, &handle, attacker) {
        warn!(event = %event.0, %error, "on_hurt event failed");
    }
}
