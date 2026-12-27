//! Containers a mob looks into (`mob::ai::transport`): finding them, their
//! lids, and moving items between them and the mob's hand.
//!
//! Every move takes the items out of one place and puts them into the other
//! in one call, on the slots as they are then, so nothing is lost or doubled
//! whoever else takes or puts meanwhile; players who look into the container
//! are shown it.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::actor_components::body::BehaviorTransportItemsPlaceStrategy as PlaceStrategy;

use super::{BlockContainers, halves, kind_at, lid, refresh_viewers, set_lid, store_view, view};
use crate::entity::components::Inventory;
use crate::item::ItemStack;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// The containers around `feet`, at most `across` blocks away on x and z and
/// `up` on y, whose block state `wanted` takes. Only blocks with an actor
/// count: a container has one from the moment it is placed.
pub(crate) fn near(
    world: &World,
    feet: DVec3,
    (across, up): (f64, f64),
    wanted: impl Fn(u32) -> bool,
) -> Vec<IVec3> {
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return Vec::new();
    };
    let corner = |sign: f64| {
        let at = (feet + DVec3::new(across, 0.0, across) * sign)
            .floor()
            .as_ivec3();
        world_to_chunk_coords(at.x, at.z)
    };
    let ((low_x, low_z), (high_x, high_z)) = (corner(-1.0), corner(1.0));
    (low_x..=high_x)
        .flat_map(|x| (low_z..=high_z).map(move |z| (x, z)))
        .filter_map(|(x, z)| world.get::<ChunkData>(chunks.get_by_coords(x, z)?))
        .flat_map(|chunk| {
            let wanted = &wanted;
            chunk
                .inner
                .block_entities()
                .iter()
                .filter_map(move |actor| {
                    let pos = IVec3::from_array(actor.position());
                    let away = (pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5) - feet).abs();
                    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
                    (away.x <= across
                        && away.z <= across
                        && away.y <= up
                        && wanted(chunk.inner.get_block(x, y, z)))
                    .then_some(pos)
                })
        })
        .collect()
}

/// The blocks of the container at `pos`: two of a double chest.
pub(crate) fn blocks_of(world: &mut World, pos: IVec3) -> Vec<IVec3> {
    halves(world, pos).map_or_else(
        || vec![pos],
        |(first, second)| std::iter::once(first).chain(second).collect(),
    )
}

/// Whether a player or another mob than `mob` looks into the container at
/// `pos`.
pub(crate) fn in_use(world: &mut World, pos: IVec3, mob: Entity) -> bool {
    let Some(lid) = lid(world, pos) else {
        return false;
    };
    let containers = world.resource::<BlockContainers>();
    containers.viewers.contains_key(&lid)
        || containers
            .lookers
            .get(&lid)
            .is_some_and(|mobs| mobs.iter().any(|other| *other != mob))
}

/// Whether a player or a mob looks into the container at `pos` or into one
/// beside it, which may be its other half.
pub(crate) fn looked_into(world: &World, pos: IVec3) -> bool {
    let Some(containers) = world.get_resource::<BlockContainers>() else {
        return false;
    };
    let beside = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
    let mut lids = beside.into_iter().chain([IVec3::ZERO]).map(|by| pos + by);
    lids.any(|lid| containers.viewers.contains_key(&lid) || containers.lookers.contains_key(&lid))
}

/// `mob` looks into the container at `pos`: its lid opens for the first who
/// does. Returns the lid's place, `None` without a container.
pub(crate) fn look_in(world: &mut World, pos: IVec3, mob: Entity) -> Option<IVec3> {
    let lid = lid(world, pos)?;
    let (kind, _) = kind_at(world, lid)?;
    let mut containers = world.resource_mut::<BlockContainers>();
    let lookers = containers.lookers.entry(lid).or_default();
    let first = lookers.is_empty();
    if !lookers.contains(&mob) {
        lookers.push(mob);
    }
    if first && !containers.viewers.contains_key(&lid) && kind.viewer_sounds().is_some() {
        set_lid(world, kind, lid, true);
    }
    Some(lid)
}

/// `mob` stops looking into the container whose lid is at `lid`.
pub(crate) fn look_away(world: &mut World, lid: IVec3, mob: Entity) {
    let mut containers = world.resource_mut::<BlockContainers>();
    let Some(lookers) = containers.lookers.get_mut(&lid) else {
        return;
    };
    lookers.retain(|other| *other != mob);
    if !lookers.is_empty() {
        return;
    }
    containers.lookers.remove(&lid);
    if containers.viewers.contains_key(&lid) {
        return;
    }
    if let Some((kind, _)) = kind_at(world, lid)
        && kind.viewer_sounds().is_some()
    {
        set_lid(world, kind, lid, false);
    }
}

/// Every mob that looks into a container, with the lid.
pub(crate) fn lookers(world: &World) -> Vec<(IVec3, Entity)> {
    world
        .get_resource::<BlockContainers>()
        .into_iter()
        .flat_map(|containers| &containers.lookers)
        .flat_map(|(lid, mobs)| mobs.iter().map(|mob| (*lid, *mob)))
        .collect()
}

/// Whether the container at `pos` holds anything.
pub(crate) fn holds_any(world: &mut World, pos: IVec3) -> bool {
    view(world, pos).is_some_and(|(_, slots)| slots.slots().iter().any(|stack| !stack.is_empty()))
}

/// Take at most `most` of the first stack in the container at `pos`.
pub(crate) fn take(world: &mut World, pos: IVec3, most: u8) -> Option<ItemStack> {
    let (_, mut slots) = view(world, pos)?;
    let index = slots.slots().iter().position(|stack| !stack.is_empty())?;
    let (taken, rest) = slots.item(index)?.split(most);
    if taken.is_empty() {
        return None;
    }
    slots.set_item(index, rest.into_slot()).ok()?;
    store_view(world, pos, &slots);
    refresh_viewers(world, pos, None);
    Some(taken.with_net_id(0))
}

/// `slots` with as much of `stack` as `place` lets in, and what is left of it.
fn filled(mut slots: Inventory, stack: &ItemStack, place: PlaceStrategy) -> (Inventory, ItemStack) {
    let empty = slots.slots().iter().all(ItemStack::is_empty);
    let matching = slots.slots().iter().any(|other| other.same_kind(stack));
    let allowed = match place {
        PlaceStrategy::Any => true,
        PlaceStrategy::WithMatching => matching,
        PlaceStrategy::WithMatchingOrEmpty => matching || empty,
    };
    if !allowed {
        return (slots, stack.clone());
    }
    let (_, rest) = slots.add_item(stack.clone());
    (slots, rest)
}

/// Whether the container at `pos` takes any of `stack`.
pub(crate) fn takes(
    world: &mut World,
    pos: IVec3,
    stack: &ItemStack,
    place: PlaceStrategy,
) -> bool {
    view(world, pos).is_some_and(|(_, slots)| filled(slots, stack, place).1.count < stack.count)
}

/// Put `stack` into the container at `pos`, as far as `place` and the room
/// allow; returns what is left.
pub(crate) fn put(
    world: &mut World,
    pos: IVec3,
    stack: ItemStack,
    place: PlaceStrategy,
) -> ItemStack {
    let Some((_, slots)) = view(world, pos) else {
        return stack;
    };
    let (slots, rest) = filled(slots, &stack, place);
    if rest.count == stack.count {
        return stack;
    }
    store_view(world, pos, &slots);
    refresh_viewers(world, pos, None);
    rest
}
