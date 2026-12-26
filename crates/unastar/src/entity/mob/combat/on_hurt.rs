//! `minecraft:on_hurt` and `minecraft:on_hurt_by_player`: events a mob fires
//! on itself when a hit lands and it lives. A hit the hurt timer or the
//! damage sensor swallows fires neither. The order of the two is authored
//! nowhere and cannot be seen; the vanilla mobs that have both name one event.
//!
//! On a mob a player's hit fires both, his arrow's too, and nobody else's any:
//! BDS 1.26.71's blaze fired neither for an iron golem's blows and arrow, magic
//! or a hit without an attacker, and none for a snowball or an egg that was a
//! player's, whose hits BDS does not put down to him
//! (`mob/testdata/bds-1.26.71-nether.json`). An end crystal minds every hit.

use bevy_ecs::prelude::*;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;

use super::Hit;
use crate::ecs::TickCounter;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{OnHurt, OnHurtByPlayer, TargetTrigger};
use crate::entity::mob::events::{MobFacts, fire_event};
use crate::entity::mob::state::StruckBy;

/// `hit` landed on `mob`, which is no end crystal.
pub fn fire_on_mob(world: &mut World, mob: Entity, hit: &Hit) {
    let now = world.resource::<TickCounter>().current;
    let harmless = world.get::<StruckBy>(mob).is_some_and(|by| {
        by.tick == now && matches!(by.actor_type, Some(ActorType::Snowball | ActorType::Egg))
    });
    if hit.by_player && !(harmless && hit.cause == ActorDamageCause::Projectile) {
        fire(world, mob, hit);
    }
}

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
