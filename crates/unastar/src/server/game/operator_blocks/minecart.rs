//! Minecarts with a command block (`minecraft:command_block_minecart`).
//!
//! Who may open and edit one is the block's rule ([`may_use`]), asked for every
//! packet, and the cart has to be in reach. Its command runs as a block's does
//! ([`runner::run_stored`]): never above `gamedirectors`, whoever wrote it. It is
//! kept on the cart and in the cart's saved record alone; the item a broken cart
//! leaves carries none.
//!
//! The definition ticks the command block while the cart is on an activator rail
//! that is on (`minecraft:rail_sensor`, `tick_command_block_on_activate`).
//!
//! Provisional, no BDS recording has one run: it runs like a repeating block, in
//! the first tick on such a rail (`ExecuteOnFirstTick`) and then every
//! `TickDelay` ticks, at least one; and its record has the names a command
//! block's has.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    ActorRuntimeId, ActorUniqueId, BlockPos, DataItemEntry, PlayerInputTick, PropertySyncData,
    SynchedActorDataCopyableDataList,
};
use jolyne::valentine::{
    CommandBlockUpdatePacket, ContainerOpenPacket, SetActorDataPacket, actor_data_i_ds as ids,
};
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::command_block::{CommandBlock, Mode, Output};
use super::runner::{self, MAX_STARTS};
use super::{MAX_NAME_CHARS, MAX_TEXT_BYTES, Refusal, bounded, limits, may_use};
use crate::command::{CommandSource, SourceKind};
use crate::dimension::ActorRef;
use crate::entity::components::{ContainerWindows, EditorKind, Position, ScreenKind};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::wire_actor_id;
use crate::entity::mob::interaction::actions::mob_by_runtime_id;
use crate::entity::mob::interaction::interact::within_reach;
use crate::entity::mob::interaction::naming::{CustomName, set_custom_name};
use crate::server::game::block_actors::{self, byte, int, string};
use valentine::bedrock::codec::BedrockSized;

/// The command a cart carries, and whether it is on a rail that runs it.
#[derive(Component, Debug, Clone, PartialEq)]
pub(crate) struct CartCommand {
    /// Its name is the cart's ([`CustomName`]), not the block's.
    block: CommandBlock,
    active: bool,
    /// Ticks until it runs, while it is active.
    wait: u64,
}

impl CartCommand {
    fn of(block: CommandBlock) -> Self {
        Self {
            block,
            active: false,
            wait: 0,
        }
    }
}

/// The tags of a cart's record that are read and written here.
const TAGS: [&str; 7] = [
    "Command",
    "TickDelay",
    "ExecuteOnFirstTick",
    "TrackOutput",
    "SuccessCount",
    "LastOutput",
    "LastOutputParams",
];

/// The actor data the editor reads.
const SHOWN: [u32; 5] = [
    ids::COMMAND_NAME,
    ids::LAST_COMMAND_OUTPUT,
    ids::TRACK_COMMAND_OUTPUT,
    ids::COMMAND_BLOCK_TICK_DELAY,
    ids::COMMAND_BLOCK_EXECUTE_ON_FIRST_TICK,
];

fn is_cart(world: &World, actor: Entity) -> bool {
    world
        .get::<MobKind>(actor)
        .is_some_and(|kind| kind.0.actor_type == Some(ActorType::CommandBlockMinecart))
}

/// `cart` stands on an activator rail that is on, or does no more. The command
/// itself runs in [`tick`], when all vehicles have moved.
pub(crate) fn on_rail(world: &mut World, cart: Entity, on: bool) {
    let Some(mut command) = world.get_mut::<CartCommand>(cart) else {
        return;
    };
    if command.active != on {
        command.wait = command.block.first_wait();
        command.active = on;
    }
}

/// Runs the commands that are due, as many as command blocks may start in a tick;
/// the others stay due.
pub(super) fn tick(world: &mut World) {
    if !runner::enabled(world) {
        return;
    }
    let mut due = Vec::new();
    let mut carts = world.query::<(Entity, &mut CartCommand)>();
    for (cart, mut command) in carts.iter_mut(world) {
        if !command.active || command.block.command.trim().is_empty() {
            continue;
        }
        if command.wait > 0 {
            command.wait -= 1;
        } else if due.len() < MAX_STARTS {
            command.wait = command.block.period() - 1;
            due.push(cart);
        }
    }
    for cart in due {
        run(world, cart);
    }
}

fn run(world: &mut World, cart: Entity) {
    // Another cart's command may have removed this one.
    let (Some(command), Some(at)) = (
        world.get::<CartCommand>(cart),
        world.get::<Position>(cart).map(|position| position.0),
    ) else {
        return;
    };
    let line = command.block.command.clone();
    let name = world
        .get::<CustomName>(cart)
        .map_or_else(|| command.block.name().to_owned(), |name| name.0.clone());
    let kind = SourceKind::Actor(ActorRef::of(world, cart));
    let source = CommandSource::stored_command(world, kind, at, name);
    let ran = runner::run_stored(world, source, &line);
    let Some(mut command) = world.get_mut::<CartCommand>(cart) else {
        return;
    };
    command.block.success_count = ran.success_count;
    if command.block.track_output {
        command.block.last_output = ran.last_output;
    }
}

/// A player used `target`: the editor opens when it is such a cart and the player
/// may use it. Whether it did.
pub(crate) fn used(world: &mut World, player: Entity, target: Entity) -> bool {
    if !is_cart(world, target) || !may_use(world, player) {
        return false;
    }
    show(world, target);
    let id = wire_actor_id(world, target);
    let at = world
        .get::<Position>(target)
        .map_or(DVec3::ZERO, |position| position.0)
        .floor()
        .as_ivec3();
    let Some(mut windows) = world.get_mut::<ContainerWindows>(player) else {
        return false;
    };
    if windows.open_id().is_some() {
        return true;
    }
    let editor = EditorKind::CommandBlock;
    let container_id = windows.open(ScreenKind::Editor(editor));
    tell(world, player, target);
    block_actors::send(
        world,
        player,
        ContainerOpenPacket {
            container_id,
            container_type: editor.wire_type(),
            position: BlockPos {
                x: at.x,
                y: at.y,
                z: at.z,
            },
            target_actor_id: ActorUniqueId {
                actor_unique_id: id,
            },
        },
    );
    true
}

/// A client edits the cart with this runtime id. What it claims of the last
/// output is not read.
pub(super) fn edit(
    world: &mut World,
    player: Entity,
    runtime_id: u64,
    packet: &CommandBlockUpdatePacket,
) -> Result<(), Refusal> {
    if !limits::take(world, player, packet.encoded_size()) {
        return Err(Refusal::TooFast);
    }
    if !may_use(world, player) {
        return Err(Refusal::NotAllowed);
    }
    let cart = mob_by_runtime_id(world, runtime_id)
        .filter(|&actor| is_cart(world, actor))
        .ok_or(Refusal::WrongBlock)?;
    if !within_reach(world, player, cart) {
        return Err(Refusal::OutOfReach);
    }
    if packet.tick_delay < 0 {
        return Err(Refusal::BadValue);
    }
    let mut block = CommandBlock::new(Mode::Repeating);
    block.command = bounded(&packet.command, MAX_TEXT_BYTES)?;
    let name = bounded(&packet.name, MAX_NAME_CHARS)?;
    block.track_output = packet.track_output;
    block.tick_delay = packet.tick_delay;
    block.execute_on_first_tick = packet.execute_on_first_tick;
    let mut entity = world.entity_mut(cart);
    entity.insert(CartCommand::of(block));
    set_custom_name(&mut entity, &name);
    show(world, cart);
    Ok(())
}

/// Tell the cart's viewers what the editor shows.
fn show(world: &mut World, cart: Entity) {
    let Some(CartCommand { block, .. }) = world.get::<CartCommand>(cart).cloned() else {
        return;
    };
    let Some(mut data) = world.get_mut::<EntityMetadata>(cart) else {
        return;
    };
    let (output, _): Output = block.last_output.unwrap_or_default();
    data.set_string(ids::COMMAND_NAME, block.command);
    data.set_string(ids::LAST_COMMAND_OUTPUT, output);
    data.set_byte(ids::TRACK_COMMAND_OUTPUT, i8::from(block.track_output));
    data.set_int(ids::COMMAND_BLOCK_TICK_DELAY, block.tick_delay);
    data.set_byte(
        ids::COMMAND_BLOCK_EXECUTE_ON_FIRST_TICK,
        i8::from(block.execute_on_first_tick),
    );
}

/// Send `player` what the editor shows of `cart` before it opens: the cart's
/// viewers hear of a change only at the end of the tick.
fn tell(world: &World, player: Entity, cart: Entity) {
    let Some(data) = world.get::<EntityMetadata>(cart) else {
        return;
    };
    let rows: Vec<DataItemEntry> = SHOWN
        .into_iter()
        .filter_map(|id| {
            let payload = data.get(id)?.clone();
            Some(DataItemEntry { id, payload })
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    let packet = SetActorDataPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: wire_actor_id(world, cart) as u64,
        },
        actor_data: SynchedActorDataCopyableDataList { data: rows },
        synched_properties: PropertySyncData::default(),
        tick: PlayerInputTick { inputtick: 0 },
    };
    block_actors::send(world, player, packet);
}

/// The tags of `actor`'s record this module writes.
pub(crate) fn save(world: &World, actor: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(CartCommand { block, .. }) = world.get::<CartCommand>(actor) else {
        return Vec::new();
    };
    let (key, params) = block.last_output.clone().unwrap_or_default();
    let params = params.iter().map(|param| string(param)).collect();
    let values = [
        string(&block.command),
        int(block.tick_delay),
        byte(u8::from(block.execute_on_first_tick)),
        byte(u8::from(block.track_output)),
        int(block.success_count),
        string(&key),
        NBTTag::List(tag::List(params)),
    ];
    TAGS.into_iter().zip(values).collect()
}

/// `actor` was restored from `record`: a cart gets its command back.
pub(crate) fn restored(world: &mut World, actor: Entity, record: &HashMap<String, NBTTag>) {
    if !is_cart(world, actor) || !record.contains_key("Command") {
        return;
    }
    let own = TAGS
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), record.get(name)?.clone())))
        .collect();
    let block = CommandBlock::decode(Mode::Repeating, tag::Compound(own));
    world.entity_mut(actor).insert(CartCommand::of(block));
    show(world, actor);
}
