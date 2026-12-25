//! End crystals, as far as the dragon is concerned: they heal it, count for how
//! it flies, and hurt it as they go. The crystal itself, its item and its
//! explosion are not here; whoever destroys one says so to [`crystal_destroyed`].

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;

use super::parts::Part;
use super::phases::Phase;
use super::{Dragon, one_in};
use crate::ecs::TickCounter;
use crate::entity::components::{Health, Player, Position};
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::KnockbackPower;

/// A crystal this near the dragon's box, half of it `HALF_WIDTH` wide, heals it,
/// one point every so many ticks.
const HEAL_RANGE: f64 = 32.0;
const HALF_WIDTH: f64 = 6.5;
const HEAL_TICKS: u64 = 10;
/// One tick in this many it looks for the nearest crystal.
const LOOK: usize = 10;
/// What the dragon loses with the crystal that heals it.
const LOSS: f32 = 10.0;

/// An actor whose nearness heals dragons. Every end crystal has it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealsDragons;

/// Every crystal and where it stands.
pub(super) fn all(world: &mut World) -> Vec<(Entity, DVec3)> {
    let mut crystals = world.query_filtered::<(Entity, &Position), With<HealsDragons>>();
    crystals
        .iter(world)
        .map(|(crystal, position)| (crystal, position.0))
        .collect()
}

/// The nearest crystal gives the dragon health.
pub(super) fn heal(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) {
    state.healer = state
        .healer
        .filter(|&crystal| world.get::<HealsDragons>(crystal).is_some());
    let now = world.resource::<TickCounter>().current;
    if state.healer.is_some()
        && now.is_multiple_of(HEAL_TICKS)
        && let Some(mut health) = world.get_mut::<Health>(dragon)
        && health.current < health.max
    {
        health.current = (health.current + 1.0).min(health.max);
    }
    if one_in(world, LOOK) {
        state.healer = all(world)
            .into_iter()
            .map(|(crystal, at)| (crystal, at.distance(feet)))
            .filter(|(_, far)| *far <= HEAL_RANGE + HALF_WIDTH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(crystal, _)| crystal);
    }
}

/// `crystal` is destroyed, by `by` if an actor did it (call it before the crystal
/// is removed): the dragon it was healing is hurt, on the head, and a dragon
/// flying its rounds turns on the player who did it.
pub fn crystal_destroyed(world: &mut World, crystal: Entity, by: Option<Entity>) {
    let mut dragons = world.query::<(Entity, &mut Dragon)>();
    let player = by.filter(|&by| world.get::<Player>(by).is_some());
    let mut healed = Vec::new();
    for (dragon, mut state) in dragons.iter_mut(world) {
        if state.phase == Phase::Circling && player.is_some() {
            state.provoked = player;
        }
        if state.healer == Some(crystal) {
            state.healer = None;
            state.struck = Some(Part::Head);
            healed.push(dragon);
        }
    }
    for dragon in healed {
        let hit = Hit {
            damage: LOSS,
            cause: ActorDamageCause::EntityExplosion,
            attacker: by,
            by_player: player.is_some(),
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        hurt_mob(world, dragon, hit);
    }
}
