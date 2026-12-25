//! End crystals, as far as the dragon is concerned: they heal it and count for how
//! it flies. The crystal itself, its item and its explosion are not here; whoever
//! destroys one says so to [`crystal_destroyed`]. The dragon it was healing loses
//! nothing by that but what the explosion does to it, as on BDS 1.26.51
//! (`testdata/bds-1.26.51-crystal-loss.json`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use super::phases::Phase;
use super::{Dragon, fight, one_in};
use crate::ecs::TickCounter;
use crate::entity::components::{Health, Player, Position};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::set_flag;

/// A crystal this near the dragon heals it, one point every so many ticks: BDS
/// 1.26.51 healed one at 24 to 33 blocks and not at 34 to 37.
const HEAL_RANGE: f64 = 33.5;
const HEAL_TICKS: u64 = 10;
/// One tick in this many it looks for the nearest crystal.
const LOOK: usize = 10;

/// An actor whose nearness heals dragons. Every end crystal has it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealsDragons;

/// Nothing hurts the actor: a crystal that just came back to its tower, until its
/// dragon is there.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub(super) struct Shielded;

pub(super) fn shield(world: &mut World, crystal: Entity) {
    world.entity_mut(crystal).insert(Shielded);
}

/// No crystal is [`Shielded`] any more, nor points at a dragon to come.
pub(super) fn unshield(world: &mut World) {
    let mut shielded = world.query_filtered::<Entity, With<Shielded>>();
    let shielded: Vec<Entity> = shielded.iter(world).collect();
    for crystal in shielded {
        world.entity_mut(crystal).remove::<Shielded>();
        aim_beam(world, crystal, None);
    }
}

/// Show the bedrock foot of a crystal, as those on the towers have it.
pub(super) fn show_bottom(world: &mut World, crystal: Entity) {
    set_flag(
        &mut world.entity_mut(crystal),
        actor_flags::SHOW_BOTTOM,
        true,
    );
}

/// Point the beam of `crystal` at `target`, or put it out: it then has the target
/// a new one has.
pub(super) fn aim_beam(world: &mut World, crystal: Entity, target: Option<IVec3>) {
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(crystal) {
        metadata.set_block_pos(ids::BLOCK_TARGET, target.unwrap_or(IVec3::ZERO));
    }
}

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
            .filter(|(_, far)| *far <= HEAL_RANGE)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(crystal, _)| crystal);
    }
}

/// `crystal` is destroyed, by `by` if an actor did it (call it before the crystal
/// is removed): a dragon flying its rounds turns on the player who did it, and one
/// it was calling back does not come.
pub fn crystal_destroyed(world: &mut World, crystal: Entity, by: Option<Entity>) {
    fight::crystal_lost(world, crystal);
    let Some(player) = by.filter(|&by| world.get::<Player>(by).is_some()) else {
        return;
    };
    let mut dragons = world.query::<&mut Dragon>();
    for mut state in dragons.iter_mut(world) {
        if state.phase == Phase::Circling {
            state.provoked = Some(player);
        }
    }
}
