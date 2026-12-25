//! What a farmer does to its field: it reaps ripe crops, sows what it carries
//! on free farmland, uses bone meal, and turns spare seeds into more at its
//! composter. The goals are in `entity::mob::ai::farm`.
//!
//! Nothing is made up: what a crop drops falls to the ground, where the farmer
//! picks it up, a seed leaves its inventory before the crop stands, and every
//! item put into a composter is used up whether or not the level rises, as a
//! player's is.
//!
//! Provisional: BDS's farmers are not captured. That they reap these four
//! crops at their last stage, bake bread at the composter and which seeds they
//! compost follow the Minecraft Wiki and the packs' `shareables`.

use std::sync::LazyLock;

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::block_drops::drop_block_items;
use super::blocks::{break_particles, set_block};
use super::item_use::on_block::grow;
use super::placement::item_placed_block;
use super::types::BlockRegistryResource;
use super::vibration::{GameEvent, to_block};
use super::{utility, world_stack};
use crate::entity::mob::components::ShareablesConfig;
use crate::entity::mob::components::village::WorkComposterGoal;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::world::chunk::blocks::AIR;

/// The crops a farmer reaps, at [`RIPE`].
const REAPED: [&str; 4] = [
    "minecraft:wheat",
    "minecraft:carrots",
    "minecraft:potatoes",
    "minecraft:beetroot",
];
/// What else it sows.
const SOWN: [&str; 2] = ["minecraft:torchflower_crop", "minecraft:pitcher_crop"];
const GROWTH: &str = "growth";
const RIPE: i32 = 7;
const BONE_MEAL: &str = "minecraft:bone_meal";
/// Loaves a farmer bakes at one use of its composter, and the wheat of each.
const LOAVES: u32 = 3;
const WHEAT_PER_LOAF: u32 = 3;

/// The block states of a field, by runtime id.
struct Field {
    /// The first and last state of farmland.
    farmland: (u32, u32),
    ripe: Vec<u32>,
    unripe: Vec<u32>,
    /// The blocks a farmer sows, by their first and last state.
    sown: Vec<(u32, u32)>,
}

static FIELD: LazyLock<Field> = LazyLock::new(|| {
    let registry = BlockRegistry::vanilla();
    let states = |name: &str| {
        let entry = registry.get_by_name(name).expect("a vanilla block");
        (entry.min_state_id, entry.max_state_id)
    };
    let (mut ripe, mut unripe) = (Vec::new(), Vec::new());
    for name in REAPED {
        let entry = registry.get_by_name(name).expect("a vanilla crop");
        for state in entry.min_state_id..=entry.max_state_id {
            match entry.state_value(state, GROWTH) {
                Some(StateValue::Int(RIPE)) => ripe.push(state),
                _ => unripe.push(state),
            }
        }
    }
    Field {
        farmland: states("minecraft:farmland"),
        ripe,
        unripe,
        sown: REAPED.into_iter().chain(SOWN).map(states).collect(),
    }
});

/// What a farmer does at a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FarmWork {
    /// Reap the ripe crop there, or sow on the farmland below.
    Tend(IVec3),
    Fertilize(IVec3),
    /// Use the composter.
    Compost(IVec3),
}

pub(crate) fn is_farmland(state: u32) -> bool {
    let (first, last) = FIELD.farmland;
    (first..=last).contains(&state)
}

pub(crate) fn is_ripe(state: u32) -> bool {
    FIELD.ripe.contains(&state)
}

/// Whether `state` is a crop bone meal helps along.
pub(crate) fn is_growing(state: u32) -> bool {
    FIELD.unripe.contains(&state)
}

/// The first slot of `inventory` with something to sow, and its crop.
fn seed(world: &World, inventory: &MobInventory) -> Option<(usize, u32)> {
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    let slots = inventory.slots().iter().enumerate();
    slots
        .filter(|(_, stack)| !stack.is_empty())
        .find_map(|(slot, stack)| {
            let crop = item_placed_block(registry, stack.item_id())?;
            let sown = (crop.min_state_id, crop.max_state_id);
            FIELD
                .sown
                .contains(&sown)
                .then_some((slot, crop.default_state_id))
        })
}

pub(crate) fn has_seed(world: &World, mob: Entity) -> bool {
    world
        .get::<MobInventory>(mob)
        .is_some_and(|inventory| seed(world, inventory).is_some())
}

pub(crate) fn has_bone_meal(world: &World, mob: Entity) -> bool {
    world
        .get::<MobInventory>(mob)
        .is_some_and(|inventory| inventory.count(BONE_MEAL) > 0)
}

pub(crate) fn finish(world: &mut World, mob: Entity, work: FarmWork) {
    if world.get::<Dead>(mob).is_some() {
        return;
    }
    match work {
        FarmWork::Tend(pos) => tend(world, mob, pos),
        FarmWork::Fertilize(pos) => fertilize(world, mob, pos),
        FarmWork::Compost(pos) => compost(world, mob, pos),
    }
}

fn tend(world: &mut World, mob: Entity, pos: IVec3) {
    let Some(state) = world.block_at(pos) else {
        return;
    };
    if is_ripe(state) {
        break_particles(world, pos, state);
        to_block(world, pos, state, GameEvent::BlockDestroy, Some(mob));
        set_block(world, pos, *AIR, false);
        drop_block_items(world, pos, state, None);
        return;
    }
    let free = state == *AIR && world.block_at(pos - IVec3::Y).is_some_and(is_farmland);
    if !free {
        return;
    }
    let found = world
        .get::<MobInventory>(mob)
        .and_then(|inventory| seed(world, inventory));
    if let Some((slot, crop)) = found
        && let Some(mut inventory) = world.get_mut::<MobInventory>(mob)
        && !inventory.take(slot, 1).is_empty()
    {
        set_block(world, pos, crop, true);
        to_block(world, pos, crop, GameEvent::BlockPlace, Some(mob));
    }
}

fn fertilize(world: &mut World, mob: Entity, pos: IVec3) {
    let grows = world.block_at(pos).is_some_and(is_growing);
    if !grows || !has_bone_meal(world, mob) || !grow(world, pos) {
        return;
    }
    if let Some(mut inventory) = world.get_mut::<MobInventory>(mob) {
        inventory.use_up(BONE_MEAL, 1);
    }
}

/// One use of the composter at `pos`: take the bone meal out, or put in seeds
/// it has more of than it keeps. It bakes bread there too.
fn compost(world: &mut World, mob: Entity, pos: IVec3) {
    let Some(rules) = world.get::<WorkComposterGoal>(mob).map(|goal| goal.compost) else {
        return;
    };
    bake(world, mob);
    if rules.empties && utility::empty_composter(world, pos) {
        return;
    }
    let (Some(shares), Some(inventory)) = (
        world.get::<ShareablesConfig>(mob),
        world.get::<MobInventory>(mob),
    ) else {
        return;
    };
    // What it only collects: seeds.
    let mut seeds: Vec<String> = inventory
        .items()
        .filter(|stack| {
            let entry = shares.entry(stack.item_id(), stack.damage);
            entry.is_some_and(|entry| entry.pickup_only)
        })
        .map(|stack| stack.item_id().to_owned())
        .collect();
    seeds.sort_unstable();
    seeds.dedup();
    let mut left = if rules.fills { rules.items } else { 0 };
    for item in seeds {
        while left > 0 {
            let held = world
                .get::<MobInventory>(mob)
                .map_or(0, |inventory| inventory.count(&item));
            if held <= rules.keep {
                break;
            }
            let Some(one) = world_stack(world, &item, 1) else {
                break;
            };
            // Full, or no composter any more.
            if !utility::fill_composter(world, pos, &one) {
                return;
            }
            if let Some(mut inventory) = world.get_mut::<MobInventory>(mob) {
                inventory.use_up(&item, 1);
            }
            left -= 1;
        }
    }
}

/// `craft_into`: wheat becomes bread, as long as the bread fits.
fn bake(world: &mut World, mob: Entity) {
    let recipe = world.get::<ShareablesConfig>(mob).and_then(|shares| {
        shares.items.iter().find_map(|entry| {
            let made = entry.craft_into.as_deref()?;
            Some((entry.item.identifier.to_string(), made.to_owned()))
        })
    });
    let Some((grain, bread)) = recipe else {
        return;
    };
    for _ in 0..LOAVES {
        let Some(loaf) = world_stack(world, &bread, 1) else {
            return;
        };
        let Some(mut inventory) = world.get_mut::<MobInventory>(mob) else {
            return;
        };
        if inventory.count(&grain) < WHEAT_PER_LOAF || !inventory.has_room_for(&loaf) {
            return;
        }
        inventory.use_up(&grain, WHEAT_PER_LOAF);
        inventory.add(loaf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every seed the packs let a farmer collect is one it can sow.
    #[test]
    fn a_farmer_sows_what_the_packs_let_it_collect() {
        let definition = unastar_data::actor_definitions::get("minecraft:villager_v2").unwrap();
        let shares = &definition.component_groups["work_schedule_farmer"]["minecraft:shareables"];
        let registry = BlockRegistry::vanilla();
        let mut seeds = 0;
        for entry in shares["items"].as_array().unwrap() {
            if entry["pickup_only"] != true {
                continue;
            }
            let item = entry["item"].as_str().unwrap();
            let crop = item_placed_block(registry, item).expect(item);
            let states = (crop.min_state_id, crop.max_state_id);
            assert!(FIELD.sown.contains(&states), "{item}");
            seeds += 1;
        }
        assert_eq!(seeds, 4);
        assert_eq!(FIELD.ripe.len(), REAPED.len());
    }
}
