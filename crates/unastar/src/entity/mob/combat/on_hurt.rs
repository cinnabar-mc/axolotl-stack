//! `minecraft:on_hurt` and `minecraft:on_hurt_by_player`: events a mob fires
//! on itself when a player's hit lands and it lives, a snowball's or an egg's too. BDS
//! 1.26.71's blaze and pillager fire neither, not `on_hurt` either, for the blow or the
//! arrow of an iron golem, magic or nobody's hit
//! (`mob/testdata/bds-1.26.71-nether.json`). A hit the hurt timer or the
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

/// Fire `trigger`'s event on `mob`, if `other` passes its filter.
pub(crate) fn run(world: &mut World, mob: Entity, trigger: &TargetTrigger, other: Option<Entity>) {
    let passes = trigger.filter.as_ref().is_none_or(|filter| {
        filter.evaluate(&MobFacts {
            world,
            entity: mob,
            other,
        })
    });
    let (Some(event), true) = (&trigger.event, passes) else {
        return;
    };
    let Some(handle) = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.events.event(&event.0))
    else {
        warn!(event = %event.0, "a trigger names an event the mob does not define");
        return;
    };
    if let Err(error) = fire_event(world, mob, &handle, other) {
        warn!(event = %event.0, %error, "a trigger's event failed");
    }
}
