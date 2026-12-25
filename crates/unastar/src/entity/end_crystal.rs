//! End crystals: the actor and its item.
//!
//! The pack gives a crystal its one point of health, its box and what a hit does:
//! `on_hurt` fires `minecraft:crystal_explode`, whose group explodes it with a
//! power of 6 and no fuse. It does so whatever hurt it, so one crystal's
//! explosion sets off the next. Nothing here calls itself: a hit only marks the
//! crystal ([`Struck`]), and [`burst_crystals`] sets off the marked ones, at
//! most [`BLASTS_PER_TICK`] in a tick, the oldest first; those an explosion marks
//! wait for the next tick.
//!
//! Where one can be placed is Java Edition's rule ([`place_on`]). The beam to the
//! dragon it heals and the fight are the dragon's.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;

use crate::entity::components::{Position, RuntimeId};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::combat::explode::explode_actor;
use crate::entity::mob::combat::{Hit, on_hurt};
use crate::entity::mob::components::explode::Fuse;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::registry::collision::Aabb;
use crate::server::game::explosion::Igniter;
use crate::server::game::placement::obstructed;
use crate::world::chunk::blocks;

/// The native actor this module runs.
pub(crate) const CRYSTAL: ActorType = ActorType::EnderCrystal;
/// The blocks a crystal can be placed on.
const HOLDERS: [&str; 2] = ["minecraft:obsidian", "minecraft:bedrock"];
/// The room a new one needs, free of actors.
const ROOM: DVec3 = DVec3::new(1.0, 2.0, 1.0);
/// Crystals that go off in one tick, a safety cap of ours: each traces 1352 rays
/// and looks at every actor. More take more ticks.
const BLASTS_PER_TICK: usize = 8;

/// An end crystal.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndCrystal;

/// What hurt a crystal that has not gone off yet.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub(crate) struct Struck(Hit);

/// The actor data a crystal starts with (BDS 1.26.51's summon): its beam points
/// nowhere.
pub(crate) fn actor_data() -> EntityMetadata {
    let mut metadata = EntityMetadata::actor_base();
    metadata.set_block_pos(ids::BLOCK_TARGET, IVec3::ZERO);
    metadata.mark_clean();
    metadata
}

/// The crystals within `range` of `centre`, with their distances.
pub fn within(world: &mut World, centre: DVec3, range: f64) -> Vec<(Entity, f64)> {
    world
        .query_filtered::<(Entity, &Position), With<EndCrystal>>()
        .iter(world)
        .map(|(crystal, position)| (crystal, position.0.distance(centre)))
        .filter(|(_, distance)| *distance <= range)
        .collect()
}

/// `hit` lands on `actor`: `true` for a crystal, which goes off for it. One that
/// is about to already goes off once.
pub(crate) fn strike(world: &mut World, actor: Entity, hit: &Hit) -> bool {
    let Ok(mut crystal) = world.get_entity_mut(actor) else {
        return false;
    };
    if !crystal.contains::<EndCrystal>() {
        return false;
    }
    if !crystal.contains::<Struck>() && !crystal.contains::<Fuse>() {
        crystal.insert(Struck(*hit));
    }
    true
}

/// System (exclusive, `EntityLogicSet`): the crystals that were hit go off.
pub(crate) fn burst_crystals(
    world: &mut World,
    struck: &mut QueryState<(Entity, &RuntimeId, &Struck)>,
    mut due: Local<Vec<(i64, Entity, Hit)>>,
) {
    due.extend(
        struck
            .iter(world)
            .map(|(crystal, id, struck)| (id.0, crystal, struck.0)),
    );
    due.sort_unstable_by_key(|(id, _, _)| *id);
    due.truncate(BLASTS_PER_TICK);
    for (_, crystal, hit) in due.drain(..) {
        burst(world, crystal, &hit);
    }
}

fn burst(world: &mut World, crystal: Entity, hit: &Hit) {
    let Ok(mut entity) = world.get_entity_mut(crystal) else {
        return;
    };
    entity.remove::<Struck>();
    if let Some(player) = hit.attacker.filter(|_| hit.by_player) {
        entity.insert(Igniter(player));
    }
    // A dragon this crystal heals learns of its end here (its own lane).
    on_hurt::fire(world, crystal, hit);
    apply_pending_definitions(world);
    match world.get::<Fuse>(crystal).map(|fuse| fuse.remaining) {
        Some(0) => explode_actor(world, crystal),
        // A pack's longer fuse burns down as any other (`tick_fuses`).
        Some(_) => {}
        // A pack's crystal that does not explode just breaks.
        None => {
            world.despawn(crystal);
        }
    }
}

/// Place a crystal on the block `base`: obsidian or bedrock with air above it and
/// no actor in the way. Whether there is one now.
pub(crate) fn place_on(world: &mut World, base: IVec3) -> bool {
    let holds = world
        .block_at(base)
        .and_then(|state| world.registry().get_by_runtime_id(state))
        .is_some_and(|block| HOLDERS.contains(&block.string_id.as_str()));
    let cell = base + IVec3::Y;
    if !holds || world.block_at(cell) != Some(*blocks::AIR) {
        return false;
    }
    let corner = cell.as_dvec3();
    if obstructed(world, &[Aabb::new(corner, corner + ROOM)]) {
        return false;
    }
    let feet = corner + DVec3::new(0.5, 0.0, 0.5);
    match spawn_mob(world, CRYSTAL.name(), feet, 0.0, SpawnCause::Spawned) {
        Ok(_) => true,
        Err(error) => {
            warn!(%error, "an end crystal could not be placed");
            false
        }
    }
}
