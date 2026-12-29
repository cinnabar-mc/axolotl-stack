//! Vaults pay for a trial key, each player once.
//!
//! - A trial key, for an ominous vault an ominous one, opens a vault that is awake
//!   (`block_update::vault`). It is used up, the vault rolls its table of the
//!   vanilla pack at once and keeps what came out in its actor.
//! - [`UNLOCKING`] ticks later its shutter opens, and it throws one stack a
//!   [`BETWEEN`] ticks upwards. After the last it closes and looks for players again.
//! - One that is awake shows its clients an item it may give, another each second, and
//!   whom it sees ([`show`]). The client draws both from the actor's `display_item`,
//!   `connected_players` and `connected_particle_range`; those names and the
//!   `LevelEvent`s [`SLEPT`] and [`EJECTED`] are what a public translator
//!   between the editions sends (Geyser).
//! - It remembers the last [`MOST_REWARDED`] players it paid; they neither open nor
//!   wake it again.
//!
//! The keys, tables and sounds are the pack's. The times, the memory and that a
//! player is paid once follow public reference (minecraft.wiki "Vault"); nothing of
//! it is measured on BDS 1.26.51. A vault that is broken while it pays drops the
//! rest (ours: the key is spent).

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::McpePacket;
use zuri_nbt::{NBTTag, tag};

use super::{Click, centre, exchange, may_move_item, sound, store_actor};
use crate::block_entity::{item_from_nbt, item_to_nbt};
use crate::ecs::TickCounter;
use crate::entity::mob::net::sound::level_event;
use crate::item::ItemStack;
use crate::registry::block::{BlockEntry, StateValue};
use crate::server::game::block_drops::pop_resource;
use crate::server::game::blocks::write_block;
use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};
use crate::server::game::{block_actors, containers, scheduled};
use crate::world::block_entity::BlockEntity;
use crate::world::scoreboard::PlayerUniqueId;

const ACTOR: &str = "Vault";
const STATE: &str = "vault_state";
const OMINOUS: &str = "ominous";
/// Ours, as no actor of a vault was recorded.
const TO_EJECT: &str = "items_to_eject";
const REWARDED: &str = "rewarded_players";
/// The server tick (kept over restarts) before which a vault that pays does nothing.
const RESUMES: &str = "state_updating_resumes_at";

const KEYS: [(&str, &str); 2] = [
    (
        "minecraft:trial_key",
        "loot_tables/chests/trial_chambers/reward.json",
    ),
    (
        "minecraft:ominous_trial_key",
        "loot_tables/chests/trial_chambers/reward_ominous.json",
    ),
];
const UNLOCKING: u64 = 14;
const BETWEEN: u64 = 20;
const MOST_REWARDED: usize = 128;

const SLEPT: i32 = 9812;
const EJECTED: i32 = 9813;
/// How far the particles between it and those it sees reach.
const PARTICLES_REACH: f32 = 4.5;

fn actor(world: &World, pos: IVec3) -> tag::Compound {
    block_actors::read(world, pos)
        .unwrap_or_else(|| tag::Compound(block_actors::header(ACTOR, pos)))
}

/// The players the vault at `pos` paid, by unique id, the oldest first.
pub(crate) fn rewarded(world: &World, pos: IVec3) -> Vec<i64> {
    let Some(actor) = block_actors::read(world, pos) else {
        return Vec::new();
    };
    let Some(NBTTag::List(players)) = actor.0.get(REWARDED) else {
        return Vec::new();
    };
    let ids = players.0.iter().filter_map(|id| match id {
        NBTTag::Long(id) => Some(id.0),
        _ => None,
    });
    ids.collect()
}

/// The vault at `pos` fell asleep: it shows nothing more. (What a client is told of one
/// that wakes is recorded, `block_update::vault`; this is its counterpart.)
pub(crate) fn fell_asleep(world: &mut World, pos: IVec3) {
    level_event(world, pos.as_dvec3(), SLEPT, 0);
    show_to_clients(world, pos, None, &[]);
}

/// The vault at `pos`, `state` of `block`, is awake and sees `players`: its clients are
/// shown one of the items its table rolls.
pub(crate) fn show(world: &mut World, pos: IVec3, block: &BlockEntry, state: u32, players: &[i64]) {
    let ominous = block.state_value(state, OMINOUS) == Some(StateValue::Byte(1));
    let (_, table) = KEYS[usize::from(ominous)];
    let seed = containers::loot_seed(world, 0);
    let mut items = containers::rolled_loot(world, table, seed, pos);
    show_to_clients(world, pos, items.pop(), players);
}

/// Send the actor of the vault at `pos` with what only clients need. Nothing of it is
/// kept.
fn show_to_clients(world: &World, pos: IVec3, item: Option<ItemStack>, players: &[i64]) {
    if let Some(packet) = shown(world, pos, item, players) {
        block_actors::broadcast(world, pos, &packet, None);
    }
}

/// What clients are told of the vault at `pos` while it shows `item` and sees `players`, not
/// what it has yet to throw out.
pub(super) fn shown(
    world: &World,
    pos: IVec3,
    item: Option<ItemStack>,
    players: &[i64],
) -> Option<McpePacket> {
    let mut actor = actor(world, pos);
    actor.0.remove(TO_EJECT);
    let item = item.map_or_else(tag::Compound::default, |item| item_to_nbt(&item));
    let players = players.iter().map(|id| NBTTag::Long(tag::Long(*id)));
    for (key, value) in [
        ("display_item", NBTTag::Compound(item)),
        (
            "connected_players",
            NBTTag::List(tag::List(players.collect())),
        ),
        (
            "connected_particle_range",
            NBTTag::Float(tag::Float(PARTICLES_REACH)),
        ),
    ] {
        actor.0.insert(key.into(), value);
    }
    let actor = BlockEntity::from_bedrock_compound(actor).ok()?;
    Some(block_actors::data_packet(pos, &actor))
}

fn set_state(world: &mut World, pos: IVec3, block: &BlockEntry, state: u32, to: &'static str) {
    if let Some(next) = block.with_state_value(state, STATE, StateValue::Str(to)) {
        write_block(world, pos, next, false);
    }
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    let ominous = click.block.state_value(click.state, OMINOUS) == Some(StateValue::Byte(1));
    let (key, table) = KEYS[usize::from(ominous)];
    let held = click.held.as_ref()?.item_id();
    if click.block.state_value(click.state, STATE) != Some(StateValue::Str("active"))
        || !KEYS.iter().any(|(any, _)| *any == held)
    {
        return None;
    }
    let player = world.get::<PlayerUniqueId>(click.player)?.0;
    let mut paid = rewarded(world, click.pos);
    if held != key || paid.contains(&player) || !may_move_item(world, click.player) {
        sound(world, centre(click.pos), "vault.insert_item_fail", -1);
        return Some(false);
    }
    let seed = containers::loot_seed(world, 0);
    let rewards = containers::rolled_loot(world, table, seed, click.pos);
    if rewards.is_empty() {
        // The table cannot be read, which was logged: the key stays.
        return Some(false);
    }
    paid.push(player);
    let forgotten = paid.len().saturating_sub(MOST_REWARDED);
    let paid = paid
        .drain(forgotten..)
        .map(|id| NBTTag::Long(tag::Long(id)));
    let mut actor = actor(world, click.pos);
    actor
        .0
        .insert(REWARDED.into(), NBTTag::List(tag::List(paid.collect())));
    put_items(&mut actor, &rewards);
    wait(world, &mut actor, click.pos, UNLOCKING);
    exchange(world, click.player, None);
    set_state(world, click.pos, &click.block, click.state, "unlocking");
    store_actor(world, click.pos, actor);
    sound(world, centre(click.pos), "vault.insert_item", -1);
    Some(true)
}

/// The vault goes on in `ticks` ticks. Whatever look comes sooner finds that it
/// waits.
fn wait(world: &mut World, actor: &mut tag::Compound, pos: IVec3, ticks: u64) {
    let resumes = i64::try_from(now(world) + ticks).unwrap_or(i64::MAX);
    actor
        .0
        .insert(RESUMES.into(), NBTTag::Long(tag::Long(resumes)));
    look_in(world, pos, ticks);
}

fn look_in(world: &mut World, pos: IVec3, ticks: u64) {
    if !scheduled::is_scheduled(world, pos) {
        scheduled::schedule(world, pos, ticks);
    }
}

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current)
}

/// The ticks a vault with this actor still waits, never more than it waits at most.
fn left(world: &World, actor: &tag::Compound) -> u64 {
    let resumes = match actor.0.get(RESUMES) {
        Some(NBTTag::Long(at)) => u64::try_from(at.0).unwrap_or(0),
        _ => 0,
    };
    resumes.saturating_sub(now(world)).min(BETWEEN)
}

fn put_items(actor: &mut tag::Compound, items: &[ItemStack]) {
    let items = items
        .iter()
        .map(|item| NBTTag::Compound(item_to_nbt(item)))
        .collect();
    actor
        .0
        .insert(TO_EJECT.into(), NBTTag::List(tag::List(items)));
}

/// What the vault at `pos` still has to throw out, the next one last.
pub(super) fn contents(world: &World, pos: IVec3) -> Vec<ItemStack> {
    let actor = block_actors::read(world, pos);
    let Some(NBTTag::List(items)) = actor.as_ref().and_then(|actor| actor.0.get(TO_EJECT)) else {
        return Vec::new();
    };
    let (Some(known), Some(blocks)) = (
        world.get_resource::<ItemRegistryResource>(),
        world.get_resource::<BlockRegistryResource>(),
    ) else {
        return Vec::new();
    };
    let items = items.0.iter().filter_map(|item| match item {
        NBTTag::Compound(item) => item_from_nbt(item, &known.0, &blocks.0),
        _ => None,
    });
    items.filter(|item| !item.is_empty()).collect()
}

/// The turn of a vault that pays, due at `pos`. Whether it is paying; one that is
/// not looks for players instead.
pub(crate) fn pay(world: &mut World, pos: IVec3, block: &BlockEntry, state: u32) -> bool {
    let opens = match block.state_value(state, STATE) {
        Some(StateValue::Str("unlocking")) => true,
        Some(StateValue::Str("ejecting")) => false,
        _ => return false,
    };
    let mut actor = actor(world, pos);
    let left = left(world, &actor);
    if left > 0 {
        look_in(world, pos, left);
        return true;
    }
    if opens {
        set_state(world, pos, block, state, "ejecting");
        sound(world, centre(pos), "vault.open_shutter", -1);
    } else {
        let mut items = contents(world, pos);
        let Some(next) = items.pop() else {
            // Its next look wakes it for whoever has a key left to use.
            set_state(world, pos, block, state, "inactive");
            sound(world, centre(pos), "vault.close_shutter", -1);
            look_in(world, pos, BETWEEN);
            return true;
        };
        put_items(&mut actor, &items);
        pop_resource(world, pos + IVec3::Y, next);
        sound(world, centre(pos), "vault.eject_item", -1);
        level_event(world, pos.as_dvec3(), EJECTED, 0);
    }
    wait(world, &mut actor, pos, BETWEEN);
    store_actor(world, pos, actor);
    true
}
