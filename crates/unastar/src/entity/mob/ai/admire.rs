//! `minecraft:admire_item` with `minecraft:behavior.admire_item`: a piglin
//! looks at a shiny item before it keeps it or trades for it.
//!
//! An item its `shareables` entry marks `admire`, picked up or handed over
//! (`minecraft:interact` `admire`), goes to the off hand and `ADMIRING` is
//! set; the mob drops its target and takes no new one from its
//! nearest-target goal. The goal holds the mob still for `duration`
//! seconds and repeats its sound. Then the item leaves the hand: currency
//! (`barter`) is owed a trade (`super::barter`), anything else is worn or
//! held when the mob wants it more than what it has there, else put in its
//! inventory. An actor hurting the mob ends the admiring early: nothing is
//! traded and the currency is kept. No item is admired within
//! `cooldown_after_being_attacked` of such a hurt. The time left is not
//! saved: a mob loaded with an admirable item still in its off hand has
//! looked at it long enough, or it would hold it, and refuse trades, for
//! good.
//!
//! The durations, sounds, events and `ADMIRING` (the client's piglin plays
//! its admiring animation on `query.is_admiring`) are the pack's. Not
//! measured: the off hand (Java Edition and the Minecraft Wiki), what a hurt
//! piglin does with the item, and what it does with one it keeps.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::goals::GoalContext;
use super::{drop_target, set_flag};
use crate::ecs::TickCounter;
use crate::entity::components::Position;
use crate::entity::mob::components::equipment::ShareableEntry;
use crate::entity::mob::components::{
    AdmireItemConfig, AdmireItemGoal, BarterConfig, SelfEvent, ShareablesConfig,
};
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear::choice::would_equip;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{GearSlot, MobEquipment, PendingEquip};
use crate::entity::mob::state::{Dead, LastHurt, LastPlayerHit, Persistent};
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;

/// The mob is admiring the item in its off hand.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Admiring {
    pub since_tick: u64,
    pub until_tick: u64,
}

/// The mob owes a trade for currency it admired.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct OwesTrade;

/// The tick an actor last hurt `mob`. Its last hurt may be the fire that a
/// player's Fire Aspect left ([`LastPlayerHit`] still knows the hit).
fn last_hit(world: &World, mob: Entity) -> Option<u64> {
    let by_actor = world
        .get::<LastHurt>(mob)
        .filter(|hurt| hurt.attacker.is_some())
        .map(|hurt| hurt.tick);
    let by_player = world.get::<LastPlayerHit>(mob).map(|hit| hit.tick);
    by_actor.max(by_player)
}

/// Whether an actor hurt `mob` within the last `ticks`.
pub(crate) fn recently_hurt(world: &World, mob: Entity, ticks: u64) -> bool {
    let now = world.resource::<TickCounter>().current;
    last_hit(world, mob).is_some_and(|tick| now < tick + ticks)
}

fn has_room(world: &World, mob: Entity, item: &ItemStack) -> bool {
    world
        .get::<MobInventory>(mob)
        .is_some_and(|inventory| inventory.has_room_for(item))
}

/// Whether `mob` wants `item`, which its `entry` marks admired or stored: it
/// must be free to admire it, and able to trade it, use it or store it.
pub(crate) fn wants(world: &World, mob: Entity, item: &ItemStack, entry: &ShareableEntry) -> bool {
    if entry.admire {
        let Some(config) = world.get::<AdmireItemConfig>(mob) else {
            return false;
        };
        if world.get::<Dead>(mob).is_some()
            || world.get::<Admiring>(mob).is_some()
            || world.get::<OwesTrade>(mob).is_some()
            || recently_hurt(world, mob, config.hurt_ticks)
        {
            return false;
        }
    }
    (entry.barter && world.get::<BarterConfig>(mob).is_some())
        || has_room(world, mob, item)
        || (!entry.barter && would_equip(world, mob, item))
}

/// Whether `mob` takes one of `item` from a player to admire it (`trade`:
/// only when the item is currency).
pub(crate) fn accepts(world: &World, mob: Entity, item: &ItemStack, trade: bool) -> bool {
    world
        .get::<ShareablesConfig>(mob)
        .and_then(|shareables| shareables.entry(item.item_id(), item.damage))
        .is_some_and(|entry| {
            entry.admire && (entry.barter || !trade) && wants(world, mob, item, entry)
        })
}

/// `mob` was given or picked up `item`: it starts admiring it or stores it.
/// Returns the item when it is neither admired nor stored.
pub(crate) fn receive(world: &mut World, mob: Entity, item: ItemStack) -> Option<ItemStack> {
    let (admire, stored) = world
        .get::<ShareablesConfig>(mob)
        .and_then(|shareables| shareables.entry(item.item_id(), item.damage))
        .map_or((false, false), |entry| {
            (entry.admire, entry.stored_in_inventory)
        });
    if admire {
        start(world, mob, item);
    } else if stored {
        store(world, mob, item);
    } else {
        return Some(item);
    }
    None
}

fn start(world: &mut World, mob: Entity, item: ItemStack) {
    let now = world.resource::<TickCounter>().current;
    let ticks = world
        .get::<AdmireItemConfig>(mob)
        .map_or(0, |config| config.ticks);
    let mut equipment = world
        .entity_mut(mob)
        .take::<MobEquipment>()
        .unwrap_or_default();
    let held = equipment.set(GearSlot::Offhand, item, true).stack;
    let mut entity = world.entity_mut(mob);
    entity.insert((
        equipment,
        Persistent,
        Admiring {
            since_tick: now,
            // The goods lie there 162 ticks after BDS's piglins take an ingot.
            until_tick: now + ticks + 1,
        },
    ));
    set_flag(&mut entity, actor_flags::ADMIRING, true);
    drop_at(world, mob, held);
    drop_target(world, mob);
    fire(world, mob, |goal| goal.on_start.clone());
}

fn fire(world: &mut World, mob: Entity, event: impl Fn(&AdmireItemGoal) -> Option<SelfEvent>) {
    if let Some(event) = world.get::<AdmireItemGoal>(mob).and_then(event) {
        fire_named(world, mob, &event, None, "admire_item");
    }
}

/// The mob stops admiring: after the full time (`finished`) currency is
/// owed a trade, everything else is kept.
pub(super) fn finish(world: &mut World, mob: Entity, finished: bool) {
    world.entity_mut(mob).remove::<Admiring>();
    set_flag(&mut world.entity_mut(mob), actor_flags::ADMIRING, false);
    let item = world
        .get_mut::<MobEquipment>(mob)
        .map(|mut equipment| equipment.take(GearSlot::Offhand).stack)
        .unwrap_or_default();
    if item.is_empty() {
        // Something took the item out of its hand.
        fire(world, mob, |goal| goal.on_stop.clone());
        return;
    }
    let barter = world
        .get::<ShareablesConfig>(mob)
        .and_then(|shareables| shareables.entry(item.item_id(), item.damage))
        .is_some_and(|entry| entry.barter);
    if barter && finished && world.get::<BarterConfig>(mob).is_some() {
        world.entity_mut(mob).insert(OwesTrade);
    } else if !barter && would_equip(world, mob, &item) {
        world.entity_mut(mob).insert(PendingEquip(item));
    } else {
        store(world, mob, item);
    }
    fire(world, mob, |goal| goal.on_stop.clone());
}

/// Put `item` into the mob's inventory; what does not fit falls.
fn store(world: &mut World, mob: Entity, item: ItemStack) {
    let left = match world.get_mut::<MobInventory>(mob) {
        Some(mut inventory) => inventory.add(item),
        None => item,
    };
    drop_at(world, mob, left);
}

fn drop_at(world: &mut World, mob: Entity, item: ItemStack) {
    if let Some(feet) = world.get::<Position>(mob).map(|position| position.0) {
        spawn_item_drop(world, feet, item, None);
    }
}

impl GoalContext<'_> {
    pub(super) fn admiring(&self) -> bool {
        self.config::<Admiring>().is_some()
    }

    /// The mob's off hand holds an item it admires.
    fn holds_admired(&self) -> bool {
        self.config::<MobEquipment>()
            .map(|equipment| equipment.get(GearSlot::Offhand))
            .filter(|item| !item.is_empty())
            .zip(self.config::<ShareablesConfig>())
            .and_then(|(item, shareables)| shareables.entry(item.item_id(), item.damage))
            .is_some_and(|entry| entry.admire)
    }

    pub(super) fn admire_can_start(&self) -> bool {
        self.config::<AdmireItemGoal>().is_some() && (self.admiring() || self.holds_admired())
    }

    pub(super) fn admire_start(&mut self) {
        self.states.next_admire_sound = self.tick;
        self.nav.stop(self.movement);
    }

    pub(super) fn admire_tick(&mut self) {
        let Some(goal) = self.config::<AdmireItemGoal>() else {
            return;
        };
        let Some(admiring) = self.config::<Admiring>().copied() else {
            self.effects.hand = Some(super::HandWork::StopAdmiring { finished: true });
            return;
        };
        let hurt =
            last_hit(self.world, self.entity).is_some_and(|tick| tick >= admiring.since_tick);
        if hurt || self.tick >= admiring.until_tick {
            self.effects.hand = Some(super::HandWork::StopAdmiring { finished: !hurt });
            return;
        }
        if self.tick >= self.states.next_admire_sound
            && let Some(sound) = &goal.sound
        {
            let (min, max) = goal.sound_interval;
            let wait = min + (max - min) * self.rng.r#gen::<f32>();
            // An interval of nothing still leaves a tick between sounds.
            self.states.next_admire_sound = self.tick + ((wait * TICKS_PER_SECOND) as u64).max(1);
            self.effects.sounds.push(sound.clone());
        }
    }
}
