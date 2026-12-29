//! Crafters: nine slots that craft one item each time power reaches them.
//!
//! A new crafter is announced with a partial actor, `disabled_slots` and
//! `crafting_ticks_remaining` without id or position (BDS 1.26.51 placement
//! capture, `testdata/bds-placements-directions.json`); a change is sent the
//! same way. The window's type and the tags are those of the protocol and the
//! saved format.
//!
//! Not recorded, after public references: a player switches empty slots off
//! and on in the window ([`toggle_slot`]); a hopper or dropper fills the first
//! empty slot that is on, then the smallest stack ([`insert`]); a comparator
//! reads how many slots are filled or off ([`signal`]); four ticks after power
//! reached it, a crafter crafts what the crafting table would make of its
//! slots and puts it into the container in front, or throws out what does not
//! fit ([`craft`]), repairs, fireworks, copies and maps too: a book or banner
//! that is copied stays in its slot, as it does in a player's grid.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::bedrock::codec::Nbt;
use jolyne::valentine::{BlockActorDataPacket, McpePacket, PlayerToggleCrafterSlotRequestPacket};
use zuri_nbt::NBTTag;
use zuri_nbt::encoding::NetworkLittleEndian;
use zuri_nbt::err::{NBTError, WriteError};
use zuri_nbt::writer::Writer;

use super::super::client_packets::limits;
use super::super::inventory::stations::StationRules;
use super::super::maps::{Maps, make_in_crafter};
use super::super::types::{BlockRegistryResource, CraftingExecutorResource};
use super::super::utility::reaches;
use super::dispenser::{Shot, feed, smoke, throw_out};
use super::{
    BlockContainers, block_pos, broadcast, container, container_mut, kind_at, load,
    refresh_viewers, save, send, store_view, view,
};
use crate::block_entity::ContainerKind;
use crate::entity::components::{ContainerWindows, Inventory, ScreenKind};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::player_life::Dead;
use crate::item::ItemStack;
use crate::protection::{Exploit, report};
use crate::registry::block::StateValue;
use crate::world::block_entity::BlockEntity;

/// The slots of a crafter.
const SLOTS: usize = 9;
/// How far from its eyes a player still switches the slots of an open crafter
/// (ours: a little more than the reach of a click).
const SWITCH_REACH: f64 = 8.0;
/// Ticks a crafter shows that it crafted.
const CRAFTING_TICKS: u8 = 6;
/// The block state it shows that with.
const CRAFTING: &str = "crafting";
const CRAFT_SOUND: &str = "crafter.craft";
const FAIL_SOUND: &str = "crafter.fail";
const DISABLE_SOUND: &str = "crafter.disable_slot";
/// The NBT ids of the tags in [`state_nbt`].
const SHORT_TAG: u8 = 2;
const INT_TAG: u8 = 3;
const COMPOUND_TAG: u8 = 10;

fn is_off(disabled: u16, slot: usize) -> bool {
    disabled & (1 << slot) != 0
}

fn centre(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// The fields of [`state_packet`], written one by one: the compound type does
/// not keep BDS's order.
fn state_nbt(crafting_ticks: i32, disabled_slots: i16) -> Result<Vec<u8>, NBTError<WriteError>> {
    let mut nbt = NetworkLittleEndian;
    let mut data = Vec::new();
    nbt.write_u8(&mut data, COMPOUND_TAG)?;
    nbt.write_string(&mut data, "")?;
    nbt.write_u8(&mut data, INT_TAG)?;
    nbt.write_string(&mut data, "crafting_ticks_remaining")?;
    nbt.write_i32(&mut data, crafting_ticks)?;
    nbt.write_u8(&mut data, SHORT_TAG)?;
    nbt.write_string(&mut data, "disabled_slots")?;
    nbt.write_i16(&mut data, disabled_slots)?;
    nbt.write_end(&mut data)?;
    Ok(data)
}

/// The switches and the crafting ticks of the crafter at `pos`, as BDS sends
/// them.
pub(super) fn state_packet(world: &World, pos: IVec3) -> Option<McpePacket> {
    let crafter = container(world, pos)?;
    let data = state_nbt(crafter.crafting_ticks, crafter.disabled_slots as i16).ok()?;
    Some(McpePacket::from(BlockActorDataPacket {
        block_position: block_pos(pos),
        actor_data_tags: Nbt(data.into()),
    }))
}

/// Tell everyone who sees the crafter at `pos` of its switches.
pub(super) fn show(world: &World, pos: IVec3) {
    if let Some(packet) = state_packet(world, pos) {
        broadcast(world, pos, packet);
    }
}

/// A player switches a slot of the crafter it has open. An item in the slot
/// keeps it on. A switch that is refused is put back on the client, which has
/// shown it already.
pub(in crate::server::game) fn toggle_slot(
    world: &mut World,
    player: Entity,
    request: &PlayerToggleCrafterSlotRequestPacket,
) {
    let pos = IVec3::new(request.pos_x, request.pos_y, request.pos_z);
    let slot = usize::from(request.slot_index);
    let has_it_open = world
        .get::<ContainerWindows>(player)
        .is_some_and(|windows| {
            matches!(windows.screen(), ScreenKind::Block(screen)
                if screen.kind == ContainerKind::Crafter && screen.at == pos)
        });
    if !has_it_open || slot >= SLOTS || load(world, pos) != Some(ContainerKind::Crafter) {
        return;
    }
    if !reaches(world, player, pos, SWITCH_REACH) {
        if world.get::<Dead>(player).is_none() {
            report(world, player, Exploit::DistantUse);
        }
        return;
    }
    let allowed = limits::take(world, player, 0);
    let switched = allowed
        && container_mut(world, pos).is_some_and(|mut crafter| {
            let filled = crafter.items.item(slot).is_some_and(|s| !s.is_empty());
            let is_off = is_off(crafter.disabled_slots, slot);
            if is_off == request.is_disabled || (request.is_disabled && filled) {
                return false;
            }
            crafter.disabled_slots ^= 1 << slot;
            true
        });
    if !switched {
        if let Some(packet) = state_packet(world, pos) {
            send(world, player, packet);
        }
        return;
    }
    save(world, pos);
    show(world, pos);
    if request.is_disabled {
        play_level_sound(world, None, centre(pos), DISABLE_SOUND, -1);
    }
}

/// Items a player put into slots that are off switch them on: the request
/// was already carried out, and no item may be out of reach.
pub(super) fn filled_by_player(world: &mut World, pos: IVec3) {
    let Some(mut crafter) = container_mut(world, pos) else {
        return;
    };
    let filled = (0..SLOTS)
        .filter(|&slot| crafter.items.item(slot).is_some_and(|s| !s.is_empty()))
        .fold(0, |filled, slot| filled | (1 << slot));
    if crafter.disabled_slots & filled == 0 {
        return;
    }
    crafter.disabled_slots &= !filled;
    save(world, pos);
    show(world, pos);
}

/// Put one of `stack` into `slots`, those of the crafter at `pos`: into the
/// first empty one that is on, else onto the smallest stack of its kind.
pub(super) fn insert(world: &World, pos: IVec3, slots: &mut Inventory, stack: &ItemStack) -> bool {
    let disabled = container(world, pos).map_or(0, |crafter| crafter.disabled_slots);
    let one = stack.clone().with_count(1);
    let on = || (0..SLOTS.min(slots.size())).filter(move |&slot| !is_off(disabled, slot));
    let held = |slot: usize| slots.item(slot).filter(|stack| !stack.is_empty());
    let empty = on().find(|&slot| held(slot).is_none());
    let (slot, stack) = if let Some(slot) = empty {
        (slot, one.with_net_id(0).into_slot())
    } else {
        let smallest = on()
            .filter_map(|slot| Some((slot, held(slot)?)))
            .filter(|(_, there)| there.comparable(&one))
            .min_by_key(|(_, there)| there.count);
        match smallest {
            Some((slot, there)) if there.count < there.max_stack_size() => (slot, there.grow(1)),
            _ => return false,
        }
    };
    slots.set_item(slot, stack).is_ok()
}

/// What a comparator reads from the crafter at `pos`: its slots that are
/// filled or off.
pub(super) fn signal(world: &World, pos: IVec3) -> Option<u8> {
    let crafter = container(world, pos)?;
    let counted = (0..SLOTS).filter(|&slot| {
        is_off(crafter.disabled_slots, slot)
            || crafter.items.item(slot).is_some_and(|s| !s.is_empty())
    });
    Some(counted.count() as u8)
}

/// The crafter at `pos` crafts once.
pub(super) fn craft(world: &mut World, pos: IVec3) {
    let Some((ContainerKind::Crafter, mut slots)) = load(world, pos).and_then(|_| view(world, pos))
    else {
        return;
    };
    let Some(executor) = world
        .get_resource::<CraftingExecutorResource>()
        .map(|executor| executor.0.clone())
    else {
        return;
    };
    let Ok(cells) = <[&ItemStack; SLOTS]>::try_from(slots.slots().iter().collect::<Vec<_>>())
    else {
        return;
    };
    let fixed = executor.craft(cells).map(|made| {
        let filled = (0..SLOTS).filter(|slot| !cells[*slot].is_empty());
        (made, filled.collect::<Vec<_>>(), None)
    });
    let crafted = fixed.or_else(|| {
        let rules = world.get_resource::<StationRules>()?;
        let mut specials = executor.specials();
        if let Some(made) = specials.find_map(|special| special.make(&cells, 1, &rules.repairs)) {
            return Some((vec![made.output], made.used, None));
        }
        let (map, new) = rules
            .maps
            .worked_in_grid(&cells, world.get_resource::<Maps>()?)?;
        let filled = (0..SLOTS).filter(|slot| !cells[*slot].is_empty());
        Some((vec![map], filled.collect(), new))
    });
    // A new map is started before anything is used up: there may be none left to start.
    let crafted = crafted.filter(|(.., new)| new.is_none_or(|new| make_in_crafter(world, new)));
    let Some((made, used, _)) = crafted else {
        play_level_sound(world, None, centre(pos), FAIL_SOUND, -1);
        return;
    };
    for slot in used {
        if let Some(used) = slots.item(slot).cloned() {
            let _ = slots.set_item(slot, used.grow(-1).into_slot());
        }
    }
    store_view(world, pos, &slots);
    refresh_viewers(world, pos, None);
    show_crafting(world, pos, CRAFTING_TICKS);
    let mut containers = world.resource_mut::<BlockContainers>();
    let done = containers.tick + u64::from(CRAFTING_TICKS);
    containers.show_crafting_until(done, pos.to_array());
    let shot = Shot::new(world, pos);
    for stack in made {
        put_out(world, &shot, stack);
    }
    smoke(world, &shot);
    play_level_sound(world, None, centre(pos), CRAFT_SOUND, -1);
}

/// Hand `stack` to the container in front, one item at a time, and throw out
/// what it does not take.
fn put_out(world: &mut World, shot: &Shot, mut stack: ItemStack) {
    while !stack.is_empty() && feed(world, shot, &stack) == Some(true) {
        stack = stack.grow(-1);
    }
    if !stack.is_empty() {
        throw_out(world, shot, stack);
    }
}

/// The crafter at `pos` shows that it crafts for `ticks` more, or that it is
/// done.
fn show_crafting(world: &mut World, pos: IVec3, ticks: u8) {
    if let Some(mut crafter) = container_mut(world, pos) {
        crafter.crafting_ticks = i32::from(ticks);
    }
    save(world, pos);
    let next = kind_at(world, pos).and_then(|(_, state)| {
        let blocks = &world.get_resource::<BlockRegistryResource>()?.0;
        blocks.get_by_runtime_id(state)?.with_state_value(
            state,
            CRAFTING,
            StateValue::Byte(u8::from(ticks > 0)),
        )
    });
    if let Some(next) = next {
        super::super::blocks::write_block(world, pos, next, false);
    }
    show(world, pos);
}

/// How long a crafter saved as `actor` still shows that it crafted, `None`
/// when it does not: its chunk was unloaded meanwhile.
pub(super) fn ticks_left(actor: &BlockEntity) -> Option<u64> {
    let fields = actor.bedrock_compound()?.ok()?;
    match fields.0.get("crafting_ticks_remaining") {
        Some(NBTTag::Int(ticks)) if ticks.0 > 0 => {
            Some(u64::from(ticks.0.unsigned_abs()).min(u64::from(CRAFTING_TICKS)))
        }
        _ => None,
    }
}

/// The crafters that crafted [`CRAFTING_TICKS`] before `tick` are done.
pub(super) fn finish_due(world: &mut World, tick: u64) {
    loop {
        let mut containers = world.resource_mut::<BlockContainers>();
        let Some(due) = containers
            .crafting
            .first_entry()
            .filter(|due| *due.key() <= tick)
        else {
            return;
        };
        for pos in due.remove() {
            let pos = IVec3::from_array(pos);
            if load(world, pos) == Some(ContainerKind::Crafter) {
                show_crafting(world, pos, 0);
            }
        }
    }
}
