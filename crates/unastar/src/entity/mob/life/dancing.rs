//! Mobs that dance beside a jukebox while it plays: the allay and the parrot
//! ([`DanceClass`]). Clients draw the dance from the `DANCING` actor flag.
//!
//! A dancer stops when the disc ends or leaves the jukebox, or when it gets
//! out of range. The allay joins a disc that is already playing, the parrot
//! only dances to one put in while it is near.
//!
//! The parrot's range and its rule about starting are the Minecraft Wiki's for
//! both editions; the allay's range is Java Edition's. No capture shows either
//! dancing.

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::actor_flags;

use crate::entity::components::Position;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::native::DanceClass;
use crate::entity::mob::state::Dead;
use crate::server::game::jukebox;

/// The mob's class dances; it has it from its spawn on.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Dances(pub DanceClass);

/// The mob dances to the jukebox at this block.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Dancing(pub IVec3);

/// System (exclusive, `EntityLogicSet`, after the jukeboxes): start and end
/// the dances. Visits only mobs that can dance.
#[allow(clippy::type_complexity)]
pub fn tick_dances(
    world: &mut World,
    dancers: &mut QueryState<(Entity, &Position, &Dances, Option<&Dancing>), Without<Dead>>,
    mut changed: Local<Vec<(Entity, Option<IVec3>)>>,
) {
    if dancers.iter(world).next().is_none() {
        return;
    }
    let playing = jukebox::playing(world);
    for (mob, position, dances, dancing) in dancers.iter(world) {
        let range = dances.0.range * dances.0.range;
        let distance = |song: &jukebox::Playing| song.centre().distance_squared(position.0);
        let now = dancing.map(|dancing| dancing.0);
        let next = playing
            .iter()
            .filter(|song| distance(song) <= range)
            .filter(|song| now == Some(song.block) || dances.0.joins_late || song.started)
            // It keeps to the jukebox it dances to, else takes the nearest.
            .min_by(|a, b| {
                let rank = |song: &jukebox::Playing| (now != Some(song.block), distance(song));
                let (a, b) = (rank(a), rank(b));
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
            })
            .map(|song| song.block);
        if next != now {
            changed.push((mob, next));
        }
    }
    for (mob, next) in changed.drain(..) {
        let mut mob = world.entity_mut(mob);
        match next {
            Some(block) => mob.insert(Dancing(block)),
            None => mob.remove::<Dancing>(),
        };
        set_flag(&mut mob, actor_flags::DANCING, next.is_some());
    }
}
