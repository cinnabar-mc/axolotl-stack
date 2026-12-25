//! The effects a player takes along when it leaves.

use bevy_ecs::prelude::*;

use super::{HEALTH_PER_LEVEL, absorption, affects, give, set_absorption};
use crate::entity::components::{ActiveEffect, EFFECTS, EffectType, Effects, Health};
use crate::server::game::attributes::MAX_ABSORPTION;

/// The duration of an effect that never ends, as BDS 1.26.51 saves it.
pub(crate) const ENDLESS: i32 = -1;

/// An effect in a saved record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredEffect {
    pub id: u8,
    /// From 0: level I.
    pub level: u8,
    /// What was left of it, [`ENDLESS`] for one that never ends.
    pub ticks: i32,
    pub ambient: bool,
    pub particles: bool,
}

impl StoredEffect {
    /// The effect, if this version knows it and it can last: a record is a file.
    pub(crate) fn active(&self) -> Option<(EffectType, ActiveEffect)> {
        let effect = EffectType(self.id);
        let known = EFFECTS.iter().any(|info| info.effect == effect);
        let infinite = self.ticks == ENDLESS;
        let lasts = known && !effect.is_instant() && (infinite || self.ticks > 0);
        lasts.then(|| {
            let active = ActiveEffect {
                level: self.level,
                duration_ticks: self.ticks.unsigned_abs(),
                ambient: self.ambient,
                show_particles: self.particles,
                infinite,
            };
            (effect, active)
        })
    }
}

/// The effects `entity` has, in the order it got them.
pub(crate) fn stored(world: &World, entity: Entity) -> Vec<StoredEffect> {
    let Some(held) = world.get::<Effects>(entity) else {
        return Vec::new();
    };
    let mut active: Vec<_> = held.active.iter().collect();
    active.sort_by_key(|(effect, _)| (held.applied_order(**effect), effect.0));
    active
        .into_iter()
        .map(|(effect, active)| StoredEffect {
            id: effect.0,
            level: active.level,
            ticks: if active.infinite {
                ENDLESS
            } else {
                i32::try_from(active.duration_ticks).unwrap_or(i32::MAX)
            },
            ambient: active.ambient,
            particles: active.show_particles,
        })
        .collect()
}

/// Gives a player that comes back its effects, and what was `left` of its
/// absorption. The health it was saved with counts a health boost in already.
pub(crate) fn restore(world: &mut World, player: Entity, saved: &[StoredEffect], left: f32) {
    let mut effects: Vec<(EffectType, ActiveEffect)> = Vec::new();
    for (effect, active) in saved.iter().filter_map(StoredEffect::active) {
        let twice = effects.iter().any(|(other, _)| *other == effect);
        if !twice && affects(world, player, effect) {
            effects.push((effect, active));
        }
    }
    let boost = effects
        .iter()
        .find(|(effect, _)| *effect == EffectType::HEALTH_BOOST)
        .map(|(_, active)| HEALTH_PER_LEVEL * (f32::from(active.level) + 1.0));
    if let (Some(boost), Some(mut health)) = (boost, world.get_mut::<Health>(player)) {
        // Giving the effect adds it again.
        health.max = (health.max - boost).max(1.0);
    }
    let absorbs = effects
        .iter()
        .any(|(effect, _)| *effect == EffectType::ABSORPTION);
    for (effect, active) in effects {
        give(world, player, effect, active);
    }
    if absorbs && absorption(world, player) != left {
        set_absorption(world, player, left.clamp(0.0, MAX_ABSORPTION));
    }
}
