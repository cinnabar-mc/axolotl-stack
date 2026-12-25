//! `minecraft:attack_cooldown`: the rest a hoglin takes after it fled a
//! repellent block and a piglin after it spawned or calmed. The component's
//! presence is what holds the mob back: the hoglin's player entry and the
//! piglin's hoglin entry test it (`has_component`), and a piglin in it does
//! not spread its anger. This ends it: once the drawn time is up the complete
//! event fires, which removes the group that carries the component. Adding
//! the group again while it is active does not draw a new time. The time left
//! is not saved: a mob loaded from storage rests again in full.

use bevy_ecs::prelude::*;

use crate::ecs::resources::TickCounter;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{AttackCooldown, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::state::Dead;

/// System (exclusive, `EntityLogicSet`): end the cooldowns that ran out.
#[allow(clippy::type_complexity)]
pub fn tick_attack_cooldowns(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &AttackCooldown), (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<(Entity, Option<SelfEvent>)>>,
) {
    let now = world.resource::<TickCounter>().current;
    due.extend(
        mobs.iter(world)
            .filter(|(_, cooldown)| now >= cooldown.until_tick)
            .map(|(mob, cooldown)| (mob, cooldown.on_complete.clone())),
    );
    for (mob, event) in due.drain(..) {
        world.entity_mut(mob).remove::<AttackCooldown>();
        if let Some(event) = event {
            fire_named(world, mob, &event, None, "attack_cooldown");
        }
    }
}
