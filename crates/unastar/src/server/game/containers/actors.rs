//! Hoppers and actors: minecarts and boats that carry a container, the
//! hopper minecart's own hopper, and dropped items.
//!
//! A hopper or dropper that finds no container block uses the actor with a
//! container in that block: it puts items into any, and takes them out of
//! one with `can_be_siphoned_from`. `minecraft:item_hopper` (the hopper
//! minecart has it until an activator rail turns it off) takes one item at a
//! time from the container above it, else the items around it.
//!
//! Provisional, after public descriptions of both editions: an actor is in
//! every block its box reaches into, one of several is the first; the
//! hopper minecart looks a block and a half above its feet, and reaches
//! [`ITEM_REACH`] around its box. How often it works is measured
//! ([`COOLDOWN`]).
//!
//! Which actors and items are in which block is worked out at most once a
//! tick ([`Nearby`]), and only when a hopper asks.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::{BlockContainers, insert_one, pull_from_container, pull_items};
use crate::entity::components::{DroppedItem, Inventory, ItemEntityStack, PhysicsBody, Position};
use crate::entity::mob::components::{InventoryConfig, ItemHopper};
use crate::entity::mob::mounts::screen::{container_slots, store};
use crate::entity::mob::state::Dead;
use crate::item::ItemStack;
use crate::registry::collision::Aabb;
use crate::registry::tables::Tables;

/// Ticks between two items an item hopper takes: four times as many as a
/// hopper block (BDS 1.26.51,
/// `unastar-data/data/measured/technical/hoppers.json`).
const COOLDOWN: u8 = 2;
/// How far beside its box an item hopper takes items.
const ITEM_REACH: f64 = 0.25;
/// How far above its feet an item hopper looks for a container.
const CONTAINER_ABOVE: f64 = 1.5;
/// A box that only touches a block's side is not in it.
const EDGE: f64 = 1.0e-6;

/// An entity and a block it is in.
type Cell = ([i32; 3], Entity);

/// The actors with a container and the dropped items, by block, as of the
/// tick they were last asked for.
#[derive(Default)]
pub(super) struct Nearby {
    carriers: (Option<u64>, Vec<Cell>),
    items: (Option<u64>, Vec<Cell>),
}

/// The entities in the block `pos`, by the sorted `cells`.
fn at(cells: &[Cell], pos: IVec3) -> impl Iterator<Item = Entity> {
    let key = pos.to_array();
    let start = cells.partition_point(|(cell, _)| *cell < key);
    cells[start..]
        .iter()
        .take_while(move |(cell, _)| *cell == key)
        .map(|(_, entity)| *entity)
}

/// The blocks from the one `min` is in to the one `max` is in.
fn blocks(min: DVec3, max: DVec3) -> impl Iterator<Item = IVec3> {
    let (min, max) = (min.floor().as_ivec3(), max.floor().as_ivec3());
    (min.x..=max.x).flat_map(move |x| {
        (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| IVec3::new(x, y, z)))
    })
}

/// The actor with a container in the block `pos`, but not `itself`; only one
/// that hoppers may empty when `siphoned`.
fn carrier(
    world: &mut World,
    pos: IVec3,
    siphoned: bool,
    itself: Option<Entity>,
) -> Option<Entity> {
    let containers = world.get_resource::<BlockContainers>()?;
    let tick = containers.tick;
    if containers.nearby.carriers.0 != Some(tick) {
        let mut cells: Vec<Cell> = Vec::new();
        let mut actors = world
            .query_filtered::<(Entity, &Position, &PhysicsBody, &InventoryConfig), Without<Dead>>();
        for (actor, position, body, config) in actors.iter(world) {
            if config.screen.is_plain() {
                let aabb = Aabb::from_feet(position.0, body.width, body.height)
                    .inflate(DVec3::splat(-EDGE));
                cells.extend(blocks(aabb.min, aabb.max).map(|pos| (pos.to_array(), actor)));
            }
        }
        cells.sort_unstable();
        world.resource_mut::<BlockContainers>().nearby.carriers = (Some(tick), cells);
    }
    at(&world.resource::<BlockContainers>().nearby.carriers.1, pos).find(|actor| {
        Some(*actor) != itself
            && world
                .get::<InventoryConfig>(*actor)
                .is_some_and(|config| config.siphoned || !siphoned)
    })
}

/// The dropped items whose feet are in `area`.
pub(super) fn items_in(world: &mut World, area: Aabb) -> Vec<Entity> {
    let tick = world.resource::<BlockContainers>().tick;
    if world.resource::<BlockContainers>().nearby.items.0 != Some(tick) {
        let mut items = world.query_filtered::<(Entity, &Position), With<DroppedItem>>();
        let mut cells: Vec<Cell> = items
            .iter(world)
            .map(|(item, position)| (position.0.floor().as_ivec3().to_array(), item))
            .collect();
        cells.sort_unstable();
        world.resource_mut::<BlockContainers>().nearby.items = (Some(tick), cells);
    }
    let cells = &world.resource::<BlockContainers>().nearby.items.1;
    blocks(area.min, area.max)
        .flat_map(|pos| at(cells, pos))
        .filter(|item| {
            world.get::<Position>(*item).is_some_and(|position| {
                position.0.cmpge(area.min).all() && position.0.cmplt(area.max).all()
            })
        })
        .collect()
}

/// Whether a hopper finds neither an actor to empty in the block `pos` nor an item in
/// `area`.
pub(super) fn none_in(world: &mut World, pos: IVec3, area: Aabb) -> bool {
    carrier(world, pos, true, None).is_none() && items_in(world, area).is_empty()
}

/// Put one of `stack` into the actor in the block `pos`: `None` without one,
/// else whether it had room.
pub(super) fn insert(world: &mut World, pos: IVec3, stack: &ItemStack) -> Option<bool> {
    let actor = carrier(world, pos, false, None)?;
    let mut slots = container_slots(world, actor)?;
    let size = slots.size();
    let took = insert_one(&mut slots, 0..size, stack);
    if took {
        store(world, actor, None, &slots);
    }
    Some(took)
}

/// Move one item that fits from the actor in the block `pos` into `into`,
/// which is `itself`'s: `None` without such an actor, else whether one moved.
pub(super) fn extract(
    world: &mut World,
    pos: IVec3,
    into: &mut Inventory,
    itself: Option<Entity>,
) -> Option<bool> {
    let actor = carrier(world, pos, true, itself)?;
    let mut slots = container_slots(world, actor)?;
    let size = into.size();
    for slot in 0..slots.size() {
        let stack = slots.item(slot)?.clone();
        if stack.is_empty() || !insert_one(into, 0..size, &stack) {
            continue;
        }
        let _ = slots.set_item(slot, stack.grow(-1));
        store(world, actor, None, &slots);
        return Some(true);
    }
    Some(false)
}

/// What a comparator reads from the actor with a container in the block
/// `pos`, which is on a detector rail.
pub(crate) fn carried_signal(world: &mut World, pos: IVec3) -> Option<u8> {
    let actor = carrier(world, pos, false, None)?;
    Some(super::reading(&container_slots(world, actor)?))
}

/// Fill the container `actor` carries from the loot table its record names
/// (a mineshaft's chest minecart) with the saved seed. Returns whether there
/// is such a container and such a table. A container block's table is rolled
/// when it is first opened; this one when the actor loads, which differs only
/// for a comparator that nobody opened the cart for.
pub(crate) fn unpack_carried(world: &mut World, actor: Entity, path: &str, seed: i64) -> bool {
    let known = Tables::of(world)
        .loot_table(super::loot_name(path))
        .is_some();
    let at = world.get::<Position>(actor).map(|position| position.0);
    let (true, Some(at), Some(mut slots)) = (known, at, container_slots(world, actor)) else {
        return false;
    };
    let seed = super::loot_seed(world, seed);
    super::roll_loot(world, path, seed, at.floor().as_ivec3(), &mut slots);
    store(world, actor, None, &slots);
    true
}

/// One tick of every `minecraft:item_hopper`.
pub(super) fn tick_item_hoppers(world: &mut World) {
    let mut hoppers =
        world.query_filtered::<(Entity, &Position, &PhysicsBody, &mut ItemHopper), Without<Dead>>();
    let mut due = Vec::new();
    for (hopper, position, body, mut state) in hoppers.iter_mut(world) {
        state.cooldown = state.cooldown.saturating_sub(1);
        if state.cooldown == 0 {
            let aabb = Aabb::from_feet(position.0, body.width, body.height);
            due.push((hopper, position.0, aabb));
        }
    }
    for (hopper, feet, aabb) in due {
        let Some(mut slots) = container_slots(world, hopper) else {
            continue;
        };
        let above = (feet + DVec3::Y * CONTAINER_ABOVE).floor().as_ivec3();
        let took = pull_from_container(world, above, &mut slots, Some(hopper))
            .unwrap_or_else(|| pull_items(world, reach(aabb), &mut slots));
        if !took {
            continue;
        }
        store(world, hopper, None, &slots);
        if let Some(mut state) = world.get_mut::<ItemHopper>(hopper) {
            state.cooldown = COOLDOWN;
        }
    }
}

/// Where the feet of an item are that an item hopper with the box `aabb`
/// touches.
fn reach(aabb: Aabb) -> Aabb {
    let item = PhysicsBody::ITEM;
    let aside = ITEM_REACH + item.width / 2.0;
    Aabb {
        min: aabb.min - DVec3::new(aside, item.height, aside),
        max: aabb.max + DVec3::new(aside, 0.0, aside),
    }
}

/// What `entity` is, if it is an item that still lies there.
pub(super) fn lying(world: &World, entity: Entity) -> Option<ItemStack> {
    world
        .get::<ItemEntityStack>(entity)
        .map(|stack| stack.0.clone())
        .filter(|stack| !stack.is_empty())
}
