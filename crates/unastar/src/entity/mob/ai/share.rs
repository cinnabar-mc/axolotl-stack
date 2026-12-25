//! `minecraft:behavior.share_items`: a villager with more food than it needs
//! throws some to one that has too little.
//!
//! `minecraft:shareables` says when: a stack of `surplus_amount` or more is
//! too much, and whoever holds less than its own `want_amount` of the item has
//! too little. The villager walks up to it and throws half the stack; an item
//! with `craft_into` (a farmer's wheat) is baked first. The items leave the
//! stack before they are thrown, so nothing is ever there twice, and the
//! thrower leaves them to others for a while. A child gets nothing: BDS 1.26.51's
//! parents kept nine loaves each beside one with none
//! (`measured/technical/village_children.json`).
//!
//! Provisional: half the stack and three wheat a loaf are the Minecraft Wiki's
//! and the recipe's; how often a villager looks for someone, and how long it
//! leaves what it threw, are ours.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::goals::GoalContext;
use super::nearby::MobView;
use crate::entity::components::{Age, ItemOwner, Position, RuntimeId};
use crate::entity::mob::components::ShareablesConfig;
use crate::entity::mob::components::equipment::ShareableEntry;
use crate::entity::mob::components::village_life::ShareItemsGoal;
use crate::entity::mob::constants::{LOOK_AT_PLAYER_HEAD_TURN, MOB_EYE_HEIGHT_RATIO};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::state::Dead;
use crate::entity::mob::village::is_child;
use crate::item::ItemStack;
use crate::server::game::world_stack;

/// Ticks between two looks for someone to give to.
const LOOK_TICKS: u64 = 20;
/// The rest after a gift: the other one picks it up meanwhile.
const REST_TICKS: u64 = 100;
/// Ticks until a walk to someone is given up.
const WALK_TICKS: u32 = 100;
/// How long a villager does not take back what it threw.
const SHY_TICKS: u64 = 100;
/// How many of an item one of what is made of it takes: wheat for bread.
const CRAFT_COST: u8 = 3;

/// Runtime state of the share-items goal.
#[derive(Debug, Default)]
pub struct ShareState {
    /// Who gets what from which slot.
    gift: Option<ShareWork>,
    walked: u32,
    next: u64,
}

/// Throw half of the stack in `slot` to `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareWork {
    pub to: Entity,
    pub slot: usize,
}

/// The slots of `mob` with more than it needs, and what each gift is.
fn surplus(world: &World, mob: Entity) -> Vec<(usize, &str)> {
    let (Some(shares), Some(inventory)) = (
        world.get::<ShareablesConfig>(mob),
        world.get::<MobInventory>(mob),
    ) else {
        return Vec::new();
    };
    let slots = inventory.slots().iter().enumerate();
    slots
        .filter_map(|(slot, stack)| {
            let entry = shared_entry(shares, stack)?;
            let gift = entry.craft_into.as_deref().unwrap_or(stack.item_id());
            Some((slot, gift))
        })
        .collect()
}

/// The entry that lets a mob share some of `stack`.
fn shared_entry<'a>(shares: &'a ShareablesConfig, stack: &ItemStack) -> Option<&'a ShareableEntry> {
    let entry = shares.entry(stack.item_id(), stack.damage)?;
    let enough = u8::try_from(entry.surplus_amount).unwrap_or(0);
    let shared = !stack.is_empty() && !entry.pickup_only && entry.stored_in_inventory;
    (shared && enough > 0 && stack.count >= enough).then_some(entry)
}

/// Whether `mob` has too little of `item`.
fn needs(world: &World, mob: Entity, item: &str) -> bool {
    let (Some(shares), Some(inventory)) = (
        world.get::<ShareablesConfig>(mob),
        world.get::<MobInventory>(mob),
    ) else {
        return false;
    };
    shares.entry(item, 0).is_some_and(|entry| {
        let wanted = u32::try_from(entry.want_amount).unwrap_or(0);
        entry.stored_in_inventory && inventory.count(item) < wanted
    })
}

impl GoalContext<'_> {
    pub(super) fn share_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<ShareItemsGoal>() else {
            return false;
        };
        if self.tick < self.states.share.next {
            return false;
        }
        self.states.share.next = self.tick + LOOK_TICKS;
        let gifts = surplus(self.world, self.entity);
        if gifts.is_empty() {
            return false;
        }
        let feet = self.body.feet;
        let reach = self.aabb().inflate(DVec3::splat(goal.max_dist));
        let mut others: Vec<MobView> = self
            .nearby
            .mobs_in(reach)
            .filter(|other| other.entity != self.entity && !other.dead)
            .filter(|other| !is_child(self.world, other.entity))
            .filter(|other| {
                let facts = MobFacts {
                    world: self.world,
                    entity: self.entity,
                    other: Some(other.entity),
                };
                goal.entries
                    .iter()
                    .any(|entry| entry.filter.evaluate(&facts))
            })
            .copied()
            .collect();
        others.sort_by(|a, b| {
            a.feet
                .distance_squared(feet)
                .total_cmp(&b.feet.distance_squared(feet))
        });
        let gift = others.iter().find_map(|other| {
            let (slot, _) = gifts
                .iter()
                .find(|(_, item)| needs(self.world, other.entity, item))?;
            Some(ShareWork {
                to: other.entity,
                slot: *slot,
            })
        });
        self.states.share.gift = gift;
        self.states.share.walked = 0;
        gift.is_some()
    }

    pub(super) fn share_can_continue(&self) -> bool {
        self.config::<ShareItemsGoal>().is_some()
            && self.states.share.gift.is_some()
            && self.states.share.walked < WALK_TICKS
    }

    pub(super) fn share_tick(&mut self) {
        let (Some(goal), Some(gift)) = (self.config::<ShareItemsGoal>(), self.states.share.gift)
        else {
            return;
        };
        let other = MobView::of(self.world, gift.to, self.tick).filter(|other| !other.dead);
        let Some(other) = other else {
            self.states.share.gift = None;
            return;
        };
        self.states.share.walked += 1;
        let eyes = other.feet + DVec3::Y * other.height * MOB_EYE_HEIGHT_RATIO;
        self.look.look_at(eyes, LOOK_AT_PLAYER_HEAD_TURN);
        if other.feet.distance(self.body.feet) <= goal.goal_radius {
            self.nav.stop(self.movement);
            self.effects.share = self.states.share.gift.take();
            self.states.share.next = self.tick + REST_TICKS;
        } else if self.nav.is_done() {
            self.repath_toward(other.feet, goal.base.speed_multiplier);
        }
    }

    pub(super) fn share_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.share.gift = None;
    }
}

/// `mob` throws its gift, unless the stack is not enough by now.
pub(super) fn finish(world: &mut World, mob: Entity, work: ShareWork) {
    if world.get::<Dead>(mob).is_some() {
        return;
    }
    let (Some(shares), Some(inventory)) = (
        world.get::<ShareablesConfig>(mob),
        world.get::<MobInventory>(mob),
    ) else {
        return;
    };
    let Some(stack) = inventory.slots().get(work.slot) else {
        return;
    };
    let Some(entry) = shared_entry(shares, stack) else {
        return;
    };
    let half = stack.count / 2;
    let (taken, made) = match &entry.craft_into {
        None => (half, None),
        Some(made) => {
            let loaves = half / CRAFT_COST;
            (loaves * CRAFT_COST, world_stack(world, made, loaves))
        }
    };
    if taken == 0 || (entry.craft_into.is_some() && made.is_none()) {
        return;
    }
    let Some(toward) = world.get::<Position>(work.to).map(|position| position.0) else {
        return;
    };
    let gift = world
        .get_mut::<MobInventory>(mob)
        .map(|mut inventory| inventory.take(work.slot, taken));
    let Some(gift) = made.or(gift) else {
        return;
    };
    let thrown = super::barter::throw(world, mob, Some(toward), vec![gift]);
    let owner = world.get::<RuntimeId>(mob).map(|id| id.0);
    for item in thrown {
        if let Some(owner) = owner {
            world.entity_mut(item).insert(ItemOwner(owner));
        }
    }
}

/// Whether `mob` threw `item` a moment ago and leaves it to others.
pub(super) fn leaves_to_others(world: &World, mob: Entity, item: Entity) -> bool {
    let (Some(owner), Some(id), Some(age)) = (
        world.get::<ItemOwner>(item),
        world.get::<RuntimeId>(mob),
        world.get::<Age>(item),
    ) else {
        return false;
    };
    owner.0 == id.0 && age.0 < SHY_TICKS
}
