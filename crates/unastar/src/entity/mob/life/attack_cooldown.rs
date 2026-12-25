//! `minecraft:attack_cooldown`: fires its event once its time is up (the
//! component is compiled in `mob::components::ram`). The definition uses
//! the component's presence itself: a goat with one takes no target.

use bevy_ecs::prelude::*;

use super::sensors::fire;
use crate::ecs::TickCounter;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::{AttackCooldown, SelfEvent};
use crate::entity::mob::state::Dead;

/// System (exclusive, `EntityLogicSet`): end the cooldowns that ran out.
#[allow(clippy::type_complexity)]
pub fn tick_attack_cooldowns(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &mut AttackCooldown), (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<(Entity, SelfEvent)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (mob, mut cooldown) in mobs.iter_mut(world) {
        if cooldown.deadline.is_some_and(|deadline| deadline <= now) {
            cooldown.deadline = None;
            due.push((mob, cooldown.on_complete.clone()));
        }
    }
    for (mob, event) in due.drain(..) {
        fire(world, mob, &event, "attack_cooldown");
    }
}
