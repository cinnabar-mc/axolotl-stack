//! `minecraft:combat_regeneration` (the axolotl): whoever kills the mob's
//! target gets Regeneration I and loses Mining Fatigue. `apply_to_family` and
//! `apply_to_self` say whether that holds for its own kind and for itself.
//! The published description names no distance: the killer has it from any
//! mob that has the target. Provisional: that Regeneration it already has is
//! not lengthened.

use std::sync::Arc;

use bevy_ecs::prelude::*;

use crate::entity::components::{ActiveEffect, EffectType};
use crate::entity::effects;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::CombatRegenerationConfig;
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt};

/// `dead` died: reward its killer.
pub(super) fn reward_killer(world: &mut World, dead: Entity) {
    let Some(killer) = world.get::<LastHurt>(dead).and_then(|hurt| hurt.attacker) else {
        return;
    };
    let mut hunters = world
        .query_filtered::<(Entity, &CombatRegenerationConfig, &AttackTarget, &MobKind), Without<Dead>>();
    let killer_kind = world.get::<MobKind>(killer).map(|kind| Arc::clone(&kind.0));
    let ticks = hunters
        .iter(world)
        .filter(|(hunter, config, target, kind)| {
            let itself = *hunter == killer;
            let family = killer_kind
                .as_ref()
                .is_some_and(|killer| Arc::ptr_eq(killer, &kind.0));
            target.0 == dead && (!itself || config.itself) && (itself || !family || config.family)
        })
        .map(|(_, config, ..)| config.duration_ticks)
        .max();
    let Some(ticks) = ticks else {
        return;
    };
    let regeneration = ActiveEffect::new(0, ticks);
    effects::give(world, killer, EffectType::REGENERATION, regeneration);
    effects::take(world, killer, EffectType::MINING_FATIGUE);
}
