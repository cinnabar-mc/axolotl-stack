//! Dispensers and droppers.
//!
//! Recorded on BDS 1.26.51 (`testdata/bds-dispensers.json`, tick by tick):
//! - Power sets `triggered_bit` (`server::game::redstone`); the block fires 4
//!   ticks later, once, however long it stays powered.
//! - Items leave from 0.7 blocks out of the middle, 0.3 above the block's
//!   bottom. What fires sends `LevelEvent` 2000 there and `block.click`.
//! - A plain item pops out: a little lower, at 0.2 to 0.3 blocks a tick along
//!   the facing and 0.2 up, scattered.
//! - Arrows and thrown items fly ([`launch_dispensed`]) with `LevelEvent` 1002.
//! - A water bucket empties into the block in front, an empty one takes the
//!   source back. A fish bucket empties its fish with the water.
//! - A dropper moves the item into a container in front, without a sound.
//!
//! Not recorded, after public references: which slot fires (any filled one,
//! equally likely), the clicks of a block that has nothing to fire or whose
//! item cannot act here, and what TNT, flint and steel, bone meal, armour,
//! firework rockets, shulker boxes, wither skeleton skulls (placed on a wither's
//! body, worn elsewhere), lava and powder snow buckets, and shears and glass
//! bottles at a hive do.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

mod acts;

use super::super::RequestIdAssignments;
use super::super::item_use::fish_bucket;
use super::super::items::world_stack;
use super::super::liquids::Poured;
use super::super::vibration::GameEvent;
use super::super::{durability, explosion, item_use, liquids};
use super::{
    BlockContainers, container_mut, crafter, insert_into, kind_at, load, refresh_viewers, save,
    shulker, state_value, store_view, view, wire_block,
};
use crate::block_entity::{ContainerKind, is_shulker_box, is_to_fire};
use crate::entity::components::{
    ArmourInventory, GameMode, Health, Inventory, PlayerSession, Position, Velocity,
};
use crate::entity::item_drop::EntityRandom;
use crate::entity::mob::armor_stand;
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::net::sound::{level_event, play_level_sound};
use crate::entity::projectile::{gaussian, launch_dispensed};
use crate::entity::systems::BlockSource;
use crate::entity::vehicle;
use crate::item::ItemStack;
use crate::item::bundle::is_bundle;
use crate::protection::{Exploit, Protection};
use crate::registry::block::{BlockId, LiquidKind, StateValue};
use crate::registry::collision::Aabb;
use crate::world::block_entity::BlockEntity;

/// Ticks from power to firing.
const FIRE_DELAY: u64 = 4;
/// The smoke of a block that fired; its data tells the direction.
const SMOKE_EVENT: i32 = 2000;
/// A launched projectile, and the data BDS sends with it.
const LAUNCH_EVENT: i32 = 1002;
const LAUNCH_DATA: i32 = 78_642;
const CLICK: &str = "block.click";
const CLICK_FAIL: &str = "block.click.fail";
/// The data of the click when a bucket was emptied; -1 for the others.
const EMPTIED: i32 = 1000;
/// How far below the dispense position a popped item starts, by facing.
const POP_DROP_SIDE: f64 = 0.156_25;
const POP_DROP_VERTICAL: f64 = 0.125;
/// The scatter of a popped item's speed, per axis.
const POP_SPREAD: f64 = 0.045;

/// Where a dispenser, dropper or crafter fires.
pub(super) struct Shot {
    step: IVec3,
    /// The block in front.
    front: IVec3,
    /// The dispense position.
    at: DVec3,
}

impl Shot {
    pub(super) fn new(world: &World, pos: IVec3) -> Self {
        let facing = state_value(world, pos, "facing_direction")
            .or_else(|| state_value(world, pos, "orientation"));
        let step = match facing {
            Some(StateValue::Int(1)) => IVec3::Y,
            Some(StateValue::Int(2)) => IVec3::NEG_Z,
            Some(StateValue::Int(3)) => IVec3::Z,
            Some(StateValue::Int(4)) => IVec3::NEG_X,
            Some(StateValue::Int(5)) => IVec3::X,
            // A crafter's front, then its top.
            Some(StateValue::Str(orientation)) => match orientation.split('_').next() {
                Some("up") => IVec3::Y,
                Some("north") => IVec3::NEG_Z,
                Some("south") => IVec3::Z,
                Some("west") => IVec3::NEG_X,
                Some("east") => IVec3::X,
                _ => IVec3::NEG_Y,
            },
            _ => IVec3::NEG_Y,
        };
        let middle = pos.as_dvec3() + DVec3::new(0.5, 0.3, 0.5);
        Self {
            step,
            front: pos + step,
            at: middle + step.as_dvec3() * 0.7,
        }
    }
}

/// What an item did when it was fired.
enum Fired {
    /// It acted.
    Used(Box<Used>),
    /// It cannot act here and stays in its slot.
    Failed,
    /// It does nothing of its own and pops out.
    Popped,
}

/// What is left of an item that acted, and what is heard and seen of it.
struct Used {
    /// What the slot keeps.
    rest: ItemStack,
    /// What goes into the other slots.
    extra: ItemStack,
    /// The data of the click, if there is one.
    click: Option<i32>,
    launched: bool,
    /// Its water evaporated.
    fizzed: bool,
}

impl Used {
    /// The slot keeps `rest`; the usual click.
    fn leaving(rest: ItemStack) -> Self {
        Self {
            rest,
            extra: ItemStack::empty(),
            click: Some(-1),
            launched: false,
            fizzed: false,
        }
    }

    /// One of `stack` was used up.
    fn one_of(stack: &ItemStack) -> Self {
        Self::leaving(stack.grow(-1))
    }
}

impl From<Used> for Fired {
    fn from(used: Used) -> Self {
        Self::Used(Box::new(used))
    }
}

/// Ticks after its chunk loads until one fires that waited to, however long it had
/// left (BDS 1.26.51, `technical/restart.json`).
pub(super) const LOADED_DELAY: u64 = 2;

/// Whether power makes a container of `kind` fire.
pub(super) fn fires(kind: ContainerKind) -> bool {
    matches!(
        kind,
        ContainerKind::Dispenser | ContainerKind::Dropper | ContainerKind::Crafter
    )
}

/// Whether the one saved as `actor` was triggered and has not fired: its chunk was
/// unloaded or the server stopped meanwhile. A world that BDS saved keeps this where
/// we do not look, so a shot that waited in one is lost.
pub(super) fn is_waiting(actor: &BlockEntity) -> bool {
    matches!(actor.bedrock_compound(), Some(Ok(actor)) if is_to_fire(&actor))
}

/// Power reached the dispenser, dropper or crafter at `pos`: it fires in
/// [`FIRE_DELAY`] ticks. One that is about to fire already is left at that.
pub(in crate::server::game) fn triggered(world: &mut World, pos: IVec3) {
    if !world.contains_resource::<BlockContainers>() || !load(world, pos).is_some_and(fires) {
        return;
    }
    let mut containers = world.resource_mut::<BlockContainers>();
    let due = containers.tick + FIRE_DELAY;
    containers.fire_at(due, pos.to_array());
    set_waiting(world, pos, true);
}

/// Save whether the container at `pos` has yet to fire.
fn set_waiting(world: &mut World, pos: IVec3, waits: bool) {
    let Some(mut container) = container_mut(world, pos).filter(|c| c.fires != waits) else {
        return;
    };
    container.fires = waits;
    save(world, pos);
}

/// Fire what is due at `tick`. What stands in a chunk that is not loaded fires once
/// it is back ([`is_waiting`]).
pub(super) fn fire_due(world: &mut World, tick: u64) {
    loop {
        let mut containers = world.resource_mut::<BlockContainers>();
        let Some(due) = containers
            .firing
            .first_entry()
            .filter(|due| *due.key() <= tick)
        else {
            return;
        };
        for pos in due.remove() {
            let pos = IVec3::from_array(pos);
            let Some(kind) = load(world, pos).filter(|&kind| fires(kind)) else {
                continue;
            };
            set_waiting(world, pos, false);
            match kind {
                ContainerKind::Crafter => crafter::craft(world, pos),
                _ => fire(world, pos),
            }
        }
    }
}

/// A filled slot of `slots`, each as likely as the others.
fn pick(world: &mut World, slots: &Inventory) -> Option<usize> {
    let filled: Vec<usize> = slots
        .items()
        .filter(|(_, stack)| !stack.is_empty())
        .map(|(slot, _)| slot)
        .collect();
    if filled.is_empty() {
        return None;
    }
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    Some(filled[rng.gen_range(0..filled.len())])
}

fn fire(world: &mut World, pos: IVec3) {
    let Some((kind @ (ContainerKind::Dispenser | ContainerKind::Dropper), state)) =
        kind_at(world, pos)
    else {
        return;
    };
    let Some((_, mut slots)) = load(world, pos).and_then(|_| view(world, pos)) else {
        return;
    };
    let shot = Shot::new(world, pos);
    let Some((slot, stack)) =
        pick(world, &slots).and_then(|slot| Some((slot, slots.item(slot)?.clone())))
    else {
        let data = wire_block(world, state);
        play_level_sound(world, None, pos.as_dvec3(), CLICK_FAIL, data);
        return;
    };
    if kind == ContainerKind::Dropper {
        // What goes on is the bundle itself; what stays with those who look into it, if
        // anything does, has its old number.
        let passed = if is_bundle(&stack) {
            stack.clone().with_net_id(0)
        } else {
            stack.clone()
        };
        match feed(world, &shot, &passed) {
            Some(false) => return,
            Some(true) => leave_bundle(world, &shot, &stack),
            None => pop(world, &shot, &stack),
        }
        let _ = slots.set_item(slot, stack.grow(-1).into_slot());
    } else {
        match act(world, &shot, &stack) {
            Fired::Failed => {
                play_level_sound(world, None, shot.at, CLICK_FAIL, -1);
                return;
            }
            Fired::Popped => {
                pop(world, &shot, &stack);
                let _ = slots.set_item(slot, stack.grow(-1).into_slot());
            }
            Fired::Used(used) => {
                if used.launched {
                    level_event(world, shot.at, LAUNCH_EVENT, LAUNCH_DATA);
                }
                smoke(world, &shot);
                if used.fizzed {
                    liquids::evaporate::fizz(world, shot.front);
                }
                if let Some(data) = used.click {
                    play_level_sound(world, None, shot.at, CLICK, data);
                }
                let _ = slots.set_item(slot, used.rest.into_slot());
                let (_, left) = slots.add_item(used.extra.into_slot());
                if !left.is_empty() {
                    pop(world, &shot, &left);
                }
            }
        }
    }
    store_view(world, pos, &slots);
    refresh_viewers(world, pos, None);
}

/// A dropper passed `stack` into the container in front. With the duplication of BDS's
/// open, a player who was looking into that bundle can go on taking from it. One: what BDS
/// does with two at a dropper is not measured, and no item comes oftener than it was seen to.
fn leave_bundle(world: &mut World, shot: &Shot, stack: &ItemStack) {
    if !is_bundle(stack)
        || kind_at(world, shot.front).is_none()
        || !Protection::of(world).allows(Exploit::BundleDropperDuplication)
    {
        return;
    }
    for mut ids in world.query::<&mut RequestIdAssignments>().iter_mut(world) {
        if ids.bundles.leave(stack) {
            return;
        }
    }
}

pub(super) fn smoke(world: &World, shot: &Shot) {
    let data = shot.step.x + 4 + shot.step.z * 3;
    level_event(world, shot.at, SMOKE_EVENT, data);
}

/// Pop one of `stack` out.
fn pop(world: &mut World, shot: &Shot, stack: &ItemStack) {
    throw_out(world, shot, stack.clone().with_count(1));
    smoke(world, shot);
    // The click names the block in front.
    let block = world.block_at(shot.front);
    let data = block.map_or(0, |state| wire_block(world, state));
    play_level_sound(world, None, shot.at, CLICK, data);
}

/// Throw all of `stack` out in front.
pub(super) fn throw_out(world: &mut World, shot: &Shot, stack: ItemStack) {
    let drop = if shot.step.y == 0 {
        POP_DROP_SIDE
    } else {
        POP_DROP_VERTICAL
    };
    let thrown = stack.with_net_id(0).into_slot();
    let start = shot.at - DVec3::Y * drop;
    let item = crate::entity::spawn_item_drop(world, start, thrown, None);
    let velocity = {
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let speed = rng.gen_range(0.2..0.3);
        let along = DVec3::new(f64::from(shot.step.x), 0.0, f64::from(shot.step.z)) * speed;
        let scatter = DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * POP_SPREAD;
        along + DVec3::Y * 0.2 + scatter
    };
    if let Some(mut current) = item.and_then(|item| world.get_mut::<Velocity>(item)) {
        current.0 = velocity;
    }
}

/// An item into the container in front, a block's or an actor's:
/// `None` without one, else whether it took one item, as a hopper would put
/// it there.
pub(super) fn feed(world: &mut World, shot: &Shot, stack: &ItemStack) -> Option<bool> {
    let Some(kind) = load(world, shot.front) else {
        let from_above = shot.step == IVec3::NEG_Y;
        return super::super::utility::fed(world, shot.front, stack, from_above)
            .or_else(|| super::actors::insert(world, shot.front, stack));
    };
    if kind == ContainerKind::EnderChest {
        return None;
    }
    let (_, mut slots) = view(world, shot.front)?;
    let from_above = shot.step == IVec3::NEG_Y;
    let took = insert_into(world, (shot.front, kind), &mut slots, stack, from_above);
    if took {
        store_view(world, shot.front, &slots);
        refresh_viewers(world, shot.front, None);
    }
    Some(took)
}

/// What `stack` does when a dispenser fires it.
fn act(world: &mut World, shot: &Shot, stack: &ItemStack) -> Fired {
    match launch_dispensed(world, stack, shot.at, shot.step.as_dvec3()) {
        Ok(None) => {}
        Ok(Some(_)) => {
            return Used {
                launched: true,
                ..Used::one_of(stack)
            }
            .into();
        }
        Err(error) => {
            tracing::warn!(%error, item = stack.item_id(), "a dispenser could not launch");
            return Fired::Popped;
        }
    }
    if let Some(fired) = acts::act(world, shot, stack) {
        return fired;
    }
    match stack.item_id() {
        "minecraft:water_bucket" => empty_bucket(world, shot, Some(LiquidKind::Water)),
        "minecraft:lava_bucket" => empty_bucket(world, shot, Some(LiquidKind::Lava)),
        "minecraft:powder_snow_bucket" => empty_bucket(world, shot, None),
        "minecraft:bucket" => fill_bucket(world, shot, stack),
        id if fish_bucket::is_fish_bucket(id) => empty_fish_bucket(world, shot, stack),
        "minecraft:bone_meal" => {
            if item_use::on_block::grow(world, shot.front) {
                Used::one_of(stack).into()
            } else {
                Fired::Failed
            }
        }
        "minecraft:firework_rocket" => {
            use crate::entity::projectile::firework::launch_from_block;
            if launch_from_block(world, stack, shot.front - shot.step, shot.step) {
                Used {
                    launched: true,
                    ..Used::one_of(stack)
                }
                .into()
            } else {
                Fired::Popped
            }
        }
        "minecraft:flint_and_steel" => light(world, shot, stack),
        "minecraft:shears" | "minecraft:glass_bottle" => harvest(world, shot, stack),
        "minecraft:wither_skeleton_skull"
            if super::super::wither::skull_dispensed(world, shot.front) =>
        {
            Used::one_of(stack).into()
        }
        "minecraft:carved_pumpkin"
            if super::super::golems::pumpkin_dispensed(world, shot.front) =>
        {
            Used::one_of(stack).into()
        }
        "minecraft:glowstone" => {
            match super::super::respawn_anchor::charge_dispensed(world, shot.front) {
                Some(true) => Used::one_of(stack).into(),
                Some(false) => Fired::Failed,
                None => Fired::Popped,
            }
        }
        "minecraft:tnt" => {
            let primed = in_world(world, shot.front)
                && explosion::tnt_explodes(world)
                && explosion::prime_tnt(world, shot.front, None).is_some();
            if primed {
                // Its fuse is all there is to hear.
                Used {
                    click: None,
                    ..Used::one_of(stack)
                }
                .into()
            } else {
                Fired::Popped
            }
        }
        item if vehicle::place::places(world, item) => {
            if vehicle::place::dispense(world, item, shot.front, shot.step) {
                Used::one_of(stack).into()
            } else {
                Fired::Popped
            }
        }
        armor_stand::place::ITEM => {
            if armor_stand::place::dispense(world, shot.front, shot.step) {
                Used::one_of(stack).into()
            } else {
                Fired::Popped
            }
        }
        item if is_shulker_box(item) => {
            if shulker::dispense(world, stack, shot.front, shot.step) {
                heard(world, shot, GameEvent::BlockPlace);
                Used::one_of(stack).into()
            } else {
                Fired::Failed
            }
        }
        _ if dress(world, shot, stack) => Used::one_of(stack).into(),
        _ => Fired::Popped,
    }
}

/// Whether there is a block to act on at `pos`: not above or below the world,
/// nor in a chunk that is not loaded.
fn in_world(world: &World, pos: IVec3) -> bool {
    super::super::blocks::block_at(world, pos.into()).is_some()
}

fn is_block(world: &World, pos: IVec3, id: BlockId) -> bool {
    world
        .block_at(pos)
        .and_then(|state| world.registry().get_by_runtime_id(state))
        .is_some_and(|entry| entry.block_id() == id)
}

/// Empty a bucket of `liquid` (powder snow without one) into the block in
/// front; one that cannot be emptied there pops out.
fn empty_bucket(world: &mut World, shot: &Shot, liquid: Option<LiquidKind>) -> Fired {
    if !in_world(world, shot.front) {
        return Fired::Popped;
    }
    let Some(bucket) = world_stack(world, "minecraft:bucket", 1) else {
        return Fired::Popped;
    };
    let mut fizzed = false;
    let emptied = match liquid {
        Some(kind) => liquids::place_source(world, shot.front, kind)
            .inspect(|poured| fizzed = *poured == Poured::Evaporated)
            .is_some(),
        None => {
            let snow = world
                .registry()
                .default_state_id_by_name("minecraft:powder_snow")
                .filter(|_| is_block(world, shot.front, BlockId::AIR));
            if let Some(snow) = snow {
                super::super::blocks::set_block(world, shot.front, snow, false);
            }
            snow.is_some()
        }
    };
    if !emptied {
        return Fired::Popped;
    }
    heard(world, shot, GameEvent::FluidPlace);
    Used {
        click: Some(EMPTIED),
        fizzed,
        ..Used::leaving(bucket)
    }
    .into()
}

/// What a dispenser does to the block in front is heard there, by nobody.
fn heard(world: &mut World, shot: &Shot, event: GameEvent) {
    crate::server::game::vibration::at_block(world, shot.front, event, None);
}

/// Empty a fish bucket into the block in front: its water and its mob, which
/// comes out alone where water does not last (BDS 1.26.51,
/// `docs/research/dimensions-bds-1.26.51.md`, Q8).
fn empty_fish_bucket(world: &mut World, shot: &Shot, stack: &ItemStack) -> Fired {
    if !in_world(world, shot.front) {
        return Fired::Popped;
    }
    let Some(bucket) = world_stack(world, "minecraft:bucket", 1) else {
        return Fired::Popped;
    };
    let Some((_, poured)) = fish_bucket::pour(world, stack, &[shot.front]) else {
        return Fired::Popped;
    };
    heard(world, shot, GameEvent::FluidPlace);
    Used {
        click: Some(EMPTIED),
        fizzed: poured == Poured::Evaporated,
        ..Used::leaving(bucket)
    }
    .into()
}

/// Fill one empty bucket of `stack` from the block in front.
fn fill_bucket(world: &mut World, shot: &Shot, stack: &ItemStack) -> Fired {
    if !in_world(world, shot.front) {
        return Fired::Popped;
    }
    let snow = world
        .registry()
        .default_state_id_by_name("minecraft:powder_snow")
        .is_some_and(|snow| world.block_at(shot.front) == Some(snow));
    let filled = if snow {
        let air = *crate::world::chunk::blocks::AIR;
        super::super::blocks::set_block(world, shot.front, air, false);
        "minecraft:powder_snow_bucket"
    } else {
        match liquids::take_source(world, shot.front) {
            Some(LiquidKind::Water) => "minecraft:water_bucket",
            Some(LiquidKind::Lava) => "minecraft:lava_bucket",
            None => return Fired::Popped,
        }
    };
    heard(world, shot, GameEvent::FluidPickup);
    let filled = world_stack(world, filled, 1).unwrap_or_else(ItemStack::empty);
    let (rest, extra) = if stack.count == 1 {
        (filled, ItemStack::empty())
    } else {
        (stack.grow(-1), filled)
    };
    Used {
        extra,
        ..Used::leaving(rest)
    }
    .into()
}

/// Flint and steel lights TNT, a campfire or a candle in front or sets fire to the air there, and
/// wears.
fn light(world: &mut World, shot: &Shot, stack: &ItemStack) -> Fired {
    let front = shot.front;
    if !in_world(world, front) {
        return Fired::Failed;
    }
    if is_block(world, front, BlockId::TNT) && explosion::tnt_explodes(world) {
        let air = *crate::world::chunk::blocks::AIR;
        super::super::blocks::write_block(world, front, air, false);
        explosion::prime_tnt(world, front, None);
        super::super::block_update::world_changed(world, front, false);
    } else if !item_use::on_block::light_at(world, front) {
        let registry = world.registry();
        let on_soul = world
            .block_at(front - IVec3::Y)
            .and_then(|state| registry.get_by_runtime_id(state))
            .is_some_and(|below| {
                matches!(
                    below.string_id.as_str(),
                    "minecraft:soul_sand" | "minecraft:soul_soil"
                )
            });
        let fire = if on_soul {
            "minecraft:soul_fire"
        } else {
            "minecraft:fire"
        };
        let Some(fire) = registry
            .default_state_id_by_name(fire)
            .filter(|_| is_block(world, front, BlockId::AIR))
        else {
            return Fired::Failed;
        };
        super::super::blocks::set_block(world, front, fire, false);
        heard(world, shot, GameEvent::BlockPlace);
    }
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    let worn = durability::wear(stack, 1, rng);
    Used::leaving(worn.unwrap_or_else(|| stack.clone())).into()
}

/// Shears and a glass bottle take the honey of a full hive in front, a bottle
/// also the water of a source; anywhere else they pop out.
fn harvest(world: &mut World, shot: &Shot, stack: &ItemStack) -> Fired {
    let honey = super::super::utility::dispensed_at_hive(world, shot.front, stack).or_else(|| {
        (stack.item_id() == "minecraft:glass_bottle")
            .then(|| acts::bottle(world, shot))
            .flatten()
    });
    let cell = Aabb::new(shot.front.as_dvec3(), (shot.front + IVec3::ONE).as_dvec3());
    let sheared = honey.is_none()
        && stack.item_id() == "minecraft:shears"
        && crate::entity::mob::interaction::interact::shear_dispensed(world, cell, stack);
    let Some(honey) = honey.or_else(|| sheared.then(ItemStack::empty)) else {
        return Fired::Popped;
    };
    if honey.is_empty() {
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let worn = durability::wear(stack, 1, rng);
        return Used::leaving(worn.unwrap_or_else(|| stack.clone())).into();
    }
    let (rest, extra) = if stack.count == 1 {
        (honey, ItemStack::empty())
    } else {
        (stack.grow(-1), honey)
    };
    Used {
        extra,
        ..Used::leaving(rest)
    }
    .into()
}

/// Put the armour piece `stack` on a player in the block in front whose slot
/// for it is empty, else on an armor stand there.
fn dress(world: &mut World, shot: &Shot, stack: &ItemStack) -> bool {
    let Some(slot) = (0..4).find(|slot| crate::item::equipment::accepts_armour(stack, *slot))
    else {
        return false;
    };
    let cell = Aabb::new(shot.front.as_dvec3(), (shot.front + IVec3::ONE).as_dvec3());
    let mut players = world.query_filtered::<(
        Entity,
        &Position,
        &ArmourInventory,
        Option<&GameMode>,
        Option<&Health>,
    ), With<PlayerSession>>();
    let wearer = players
        .iter(world)
        .find(|(_, position, armour, mode, health)| {
            let feet = position.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
            Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT).intersects(&cell)
                && armour.slot(slot).is_some_and(ItemStack::is_empty)
                && *mode != Some(&GameMode::Spectator)
                && !health.is_some_and(Health::is_dead)
        })
        .map(|(player, ..)| player);
    let Some(player) = wearer else {
        return armor_stand::hands::dress(world, &cell, stack);
    };
    let one = stack.clone().with_count(1).with_net_id(0).into_slot();
    let worn = world
        .get_mut::<ArmourInventory>(player)
        .is_some_and(|mut armour| armour.set_slot(slot, one).is_ok());
    if worn {
        super::super::inventory::send_armour_slot(world, player, slot);
    }
    worn
}
