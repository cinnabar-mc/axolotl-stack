//! Command blocks and structure blocks: the blocks that act with an
//! operator's rights, and who may touch them.
//!
//! **Who.** Only a player the server knows as an operator (level `operator`,
//! not a custom player with operator commands), in creative, alive and not
//! kicked, may place, open, edit or break one ([`may_use`]). It is asked when a
//! packet is handled, never remembered: a window left open gives no rights.
//!
//! **What a client can name.** An edit is applied when its target is in reach
//! and is that block ([`target`]); each field is bounded, and the rest of the
//! packet (a "last output", filtered names) is not read. What a block does is
//! kept in its block actor, which only these edits, a copy an operator's
//! command makes (`/clone`, `/structure`) and the saved world write: never an
//! item, so nobody can carry a loaded command block ([`placed`]).
//!
//! **What a stored command may do.** It runs from a source of its own at the
//! level `gamedirectors` ([`runner::run_stored`]).
//!
//! When in a tick command blocks run, their delays and the way of a chain are measured
//! on BDS 1.26.51 (`unastar-data/data/measured/technical/order_commands_*.json`). No
//! capture has their packets or structure blocks: the packets are the published
//! protocol's, the actors' fields those of public descriptions of saved worlds; what is
//! ours is listed in the blocks' parity rows.

mod command_block;
pub(crate) mod minecart;
pub(crate) mod runner;
mod structure_block;
#[cfg(test)]
mod tests;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::types::{
    ActorUniqueId, CommandBlockUpdatePacketTarget, EnumsPlayerPermissionLevel,
};
use jolyne::valentine::{
    CommandBlockUpdatePacket, ContainerOpenPacket, McpePacket, StructureBlockUpdatePacket,
    StructureTemplateDataRequestPacket,
};
use valentine::bedrock::codec::BedrockSized;
use zuri_nbt::{NBTTag, tag};

use super::block_actors;
use super::client_packets::limits;
use super::client_packets::permissions::access_of;
use super::types::BlockRegistryResource;
use crate::command::exec::Kicked;
use crate::entity::components::{
    ContainerWindows, EditorKind, GameMode, PlayerSession, ScreenKind,
};
use crate::entity::player_life::Dead;
use crate::registry::block::{BlockEntry, BlockId};
use crate::world::block_entity::BlockEntity;
use crate::world::ecs::{BlockChanged, ChunkData, world_to_local_coords};
use command_block::{CommandBlock, Mode};
use runner::CommandBlocks;
use structure_block::StructureBlocks;

/// The longest text one field may have, in bytes: what a saved string can
/// hold. A longer one would be lost with the block's actor at the next save.
const MAX_TEXT_BYTES: usize = i16::MAX as usize;
/// The longest name of a command block or structure and the longest label of a
/// data structure block. The protocol documents 256 for a structure's name.
const MAX_NAME_CHARS: usize = 256;

/// A block that acts with an operator's rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperatorBlock {
    Command(Mode),
    Structure,
}

impl OperatorBlock {
    pub(crate) fn of(block: BlockId) -> Option<Self> {
        Some(match block {
            BlockId::COMMAND_BLOCK => Self::Command(Mode::Impulse),
            BlockId::REPEATING_COMMAND_BLOCK => Self::Command(Mode::Repeating),
            BlockId::CHAIN_COMMAND_BLOCK => Self::Command(Mode::Chain),
            BlockId::STRUCTURE_BLOCK => Self::Structure,
            _ => return None,
        })
    }
}

/// Why a client's edit is not applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The player sends more than it may ([`limits`]).
    TooFast,
    /// Not an operator in creative.
    NotAllowed,
    /// Too far away, or not loaded.
    OutOfReach,
    /// The block there is not the one the packet edits.
    WrongBlock,
    /// A field is out of its bounds.
    BadValue,
}

/// Whether `player` may place, open, edit and break operator blocks now.
pub(crate) fn may_use(world: &World, player: Entity) -> bool {
    access_of(world, player).level == EnumsPlayerPermissionLevel::Operator
        && world.get::<GameMode>(player) == Some(&GameMode::Creative)
        && world.get::<Dead>(player).is_none()
        && world.get::<Kicked>(player).is_none()
}

/// Whether `player` may place `block`: any but an operator block or one that rules
/// who builds where, or [`may_use`]. BDS 1.26.51 refuses a survival player those and
/// lets it place barriers, structure voids, jigsaws and end portal frames.
pub(super) fn may_place(world: &World, player: Entity, block: &BlockEntry) -> bool {
    !is_for_operators(block.block_id()) || may_use(world, player)
}

/// Tells `player` why it may not place `state`, when that is for whom it is: BDS 1.26.51
/// does for allow, deny and border blocks (`placing`: 17 clicks of each survival player).
/// Command and structure blocks are refused without a word.
pub(super) fn tell_refused(world: &World, player: Entity, state: u32) {
    let rules = world
        .get_resource::<BlockRegistryResource>()
        .and_then(|registry| registry.0.block_id(state))
        .is_some_and(|block| {
            matches!(
                block,
                BlockId::ALLOW | BlockId::DENY | BlockId::BORDER_BLOCK
            )
        });
    if rules
        && !may_use(world, player)
        && let Some(session) = world.get::<PlayerSession>(player)
    {
        let line = serde_json::json!({
            "rawtext": [
                { "text": "\u{a7}c" },
                { "translate": "item.worldbuilder.block.failed" },
            ]
        });
        let line = crate::entity::player_life::sleep::text_object(line);
        let _ = session.send(McpePacket::from(line));
    }
}

/// Whether `player` may break the block at `pos`, by the same rule: no
/// survival player of BDS 1.26.51 breaks one (`block_breaks.json`). An operator in
/// creative mode was not tried there.
pub(super) fn may_break(world: &World, player: Entity, pos: IVec3) -> bool {
    let block = super::blocks::block_at(world, pos.into()).and_then(|state| {
        world
            .get_resource::<BlockRegistryResource>()?
            .0
            .block_id(state)
    });
    !block.is_some_and(is_for_operators) || may_use(world, player)
}

pub(super) fn is_for_operators(block: BlockId) -> bool {
    matches!(
        block,
        BlockId::ALLOW | BlockId::DENY | BlockId::BORDER_BLOCK
    ) || OperatorBlock::of(block).is_some()
}

/// The operator block at `pos` and its state.
fn at(world: &World, pos: IVec3) -> Option<(OperatorBlock, u32)> {
    let state = super::blocks::block_at(world, (pos.x, pos.y, pos.z))?;
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    Some((OperatorBlock::of(registry.block_id(state)?)?, state))
}

/// The block a client's packet of `bytes` may edit at `pos`: the player may
/// ([`may_use`]), reaches it, and it is an operator block.
fn target(
    world: &mut World,
    player: Entity,
    pos: IVec3,
    bytes: usize,
) -> Result<(OperatorBlock, u32), Refusal> {
    if !limits::take(world, player, bytes) {
        return Err(Refusal::TooFast);
    }
    if !may_use(world, player) {
        return Err(Refusal::NotAllowed);
    }
    if !super::blocks::can_interact(world, player, (pos.x, pos.y, pos.z)) {
        return Err(Refusal::OutOfReach);
    }
    at(world, pos).ok_or(Refusal::WrongBlock)
}

/// `text` when it is within `chars` characters and can be saved.
fn bounded(text: &str, chars: usize) -> Result<String, Refusal> {
    if text.len() > MAX_TEXT_BYTES || text.chars().count() > chars {
        return Err(Refusal::BadValue);
    }
    Ok(text.to_owned())
}

/// A client edits a command block, or the minecart that carries one
/// (`CommandBlockUpdate`).
pub(crate) fn command_block_update(
    world: &mut World,
    player: Entity,
    packet: &CommandBlockUpdatePacket,
) -> Result<(), Refusal> {
    let block = match &packet.target {
        CommandBlockUpdatePacketTarget::BlockCommandData(block) => block,
        CommandBlockUpdatePacketTarget::EntityCommandTarget(cart) => {
            let id = cart.target_runtime_id.actor_runtime_id;
            return minecart::edit(world, player, id, packet);
        }
    };
    let pos = IVec3::new(
        block.block_position.x,
        block.block_position.y,
        block.block_position.z,
    );
    let (OperatorBlock::Command(_), state) = target(world, player, pos, packet.encoded_size())?
    else {
        return Err(Refusal::WrongBlock);
    };
    if packet.tick_delay < 0 {
        return Err(Refusal::BadValue);
    }
    let edit = runner::Edit {
        mode: Mode::from_wire(block.command_block_mode).ok_or(Refusal::BadValue)?,
        conditional: block.is_conditional,
        always_active: !block.redstone_mode,
        command: bounded(&packet.command, MAX_TEXT_BYTES)?,
        name: bounded(&packet.name, MAX_NAME_CHARS)?,
        track_output: packet.track_output,
        tick_delay: packet.tick_delay,
        execute_on_first_tick: packet.execute_on_first_tick,
    };
    runner::edit(world, pos, state, edit);
    Ok(())
}

/// A client edits a structure block, or presses its button
/// (`StructureBlockUpdate`).
pub(crate) fn structure_block_update(
    world: &mut World,
    player: Entity,
    packet: &StructureBlockUpdatePacket,
) -> Result<(), Refusal> {
    let pos = &packet.block_position;
    let pos = IVec3::new(pos.x, pos.y, pos.z);
    let (OperatorBlock::Structure, state) = target(world, player, pos, packet.encoded_size())?
    else {
        return Err(Refusal::WrongBlock);
    };
    let edit = structure_block::read_edit(packet)?;
    structure_block::edit(world, pos, state, edit);
    if packet.trigger {
        structure_block::press(world, pos);
    }
    Ok(())
}

/// A client asks for the contents of a structure
/// (`StructureTemplateDataRequest`). The published protocol notes say this
/// "is completely disabled and does nothing", so nobody is answered: a
/// structure's contents, stored commands included, leave the server only with
/// the blocks of the world.
pub(crate) fn structure_data_requested(
    world: &mut World,
    player: Entity,
    packet: &StructureTemplateDataRequestPacket,
) {
    let _ = limits::take(world, player, packet.encoded_size());
    tracing::debug!(?player, "Ignored a StructureTemplateDataRequest");
}

/// Says why an edit was refused and shows the client the block as it is.
fn refused(world: &World, player: Entity, pos: IVec3, refusal: Refusal) {
    tracing::debug!(
        ?player,
        ?pos,
        ?refusal,
        "Refused an edit of an operator block"
    );
    if matches!(refusal, Refusal::BadValue | Refusal::WrongBlock) {
        super::blocks::correct_block(world, player, (pos.x, pos.y, pos.z));
    }
}

/// A player used the block at `pos`: its editor opens for one who may use it.
/// For anybody else it is a block like stone, and the click goes on.
pub(super) fn used(world: &mut World, player: Entity, pos: IVec3) -> Option<bool> {
    let (block, state) = at(world, pos)?;
    if !may_use(world, player) {
        return None;
    }
    let editor = match block {
        OperatorBlock::Command(_) => EditorKind::CommandBlock,
        OperatorBlock::Structure => EditorKind::StructureBlock,
    };
    let stored = store(world, pos, block, state)?;
    let mut windows = world.get_mut::<ContainerWindows>(player)?;
    if windows.open_id().is_some() {
        return Some(false);
    }
    let container_id = windows.open(ScreenKind::Editor(editor));
    // What it holds now: the output of its last run was not sent before.
    block_actors::send(world, player, block_actors::data_packet(pos, &stored));
    block_actors::send(
        world,
        player,
        ContainerOpenPacket {
            container_id,
            container_type: editor.wire_type(),
            position: block_actors::block_pos(pos),
            target_actor_id: ActorUniqueId {
                actor_unique_id: -1,
            },
        },
    );
    Some(false)
}

/// Writes the actor of the block at `pos` as the server knows it, a blank one
/// when it has none.
fn store(world: &mut World, pos: IVec3, block: OperatorBlock, state: u32) -> Option<BlockEntity> {
    match block {
        OperatorBlock::Command(_) => {
            runner::load(world, pos)?;
            runner::save(world, pos, state)
        }
        OperatorBlock::Structure => structure_block::store(world, pos),
    }
}

/// A player placed a block at `pos`: an operator block starts blank, whatever
/// the item in the player's hand carries. Whether it is one.
pub(super) fn placed(world: &mut World, pos: IVec3) -> bool {
    let Some((block, state)) = at(world, pos) else {
        return false;
    };
    if let Some(stored) = store(world, pos, block, state) {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
    true
}

/// Power reached or left the block at `pos` (the circuit).
pub(super) fn powered(world: &mut World, pos: IVec3, powered: bool) {
    if !world.contains_resource::<CommandBlocks>() {
        return;
    }
    match at(world, pos) {
        Some((OperatorBlock::Command(_), _)) => runner::powered(world, pos, powered),
        Some((OperatorBlock::Structure, _)) => structure_block::powered(world, pos, powered),
        None => {}
    }
}

/// What a comparator reads from a command block: how many targets its last run
/// succeeded for, up to 15.
pub(super) fn comparator_signal(world: &mut World, pos: IVec3) -> Option<u8> {
    if !world.contains_resource::<CommandBlocks>() {
        return None;
    }
    runner::success_count(world, pos).map(|count| count.clamp(0, 15) as u8)
}

/// `/clone` or `/structure` put an actor down at `pos`: what the server
/// remembers of the block there is read from it again. Whether it is powered
/// is the circuit's to say, not the copied actor's: it says so before a
/// repeating block runs.
pub(super) fn copied(world: &mut World, pos: IVec3) {
    let Some((block, _)) = at(world, pos) else {
        return;
    };
    super::redstone::look_again(world, pos);
    let OperatorBlock::Command(mode) = block else {
        return;
    };
    let block = block_actors::read(world, pos).map(|actor| CommandBlock::decode(mode, actor));
    if let Some(mut blocks) = world.get_resource_mut::<CommandBlocks>() {
        blocks.adopt(pos, mode, block.as_ref(), runner::CIRCUIT_TICKS);
    }
}

/// A repeating command block at `pos` that is always active and runs `command` every
/// `delay` ticks.
#[cfg(test)]
pub(crate) fn stored(world: &mut World, pos: IVec3, command: &str, delay: i32) {
    let repeating = Mode::Repeating.block().0;
    stored_in(world, pos, repeating, command, (true, delay, true));
}

/// A command block of the state `block` at `pos` that runs `command`: whether it is always
/// active, its delay, and whether it executes on the first tick.
#[cfg(test)]
pub(crate) fn stored_in(
    world: &mut World,
    pos: IVec3,
    block: u32,
    command: &str,
    (auto, delay, first): (bool, i32, bool),
) {
    super::blocks::set_block(world, pos, block, false);
    let mut actor = block_actors::header("CommandBlock", pos);
    actor.insert("Command".into(), block_actors::string(command));
    actor.insert("auto".into(), block_actors::byte(u8::from(auto)));
    actor.insert(
        "ExecuteOnFirstTick".into(),
        block_actors::byte(u8::from(first)),
    );
    actor.insert("TickDelay".into(), block_actors::int(delay));
    actor.insert("TrackOutput".into(), block_actors::byte(1));
    block_actors::write(world, pos, zuri_nbt::tag::Compound(actor)).expect("a loaded chunk");
    copied(world, pos);
}

/// A tick begins, before the first turn of `chunks`.
pub(super) fn begin(world: &mut World, chunks: &[super::chunk_work::Column]) {
    runner::begin(world, chunks);
}

/// The stored commands of `chunk` that are due run, in its turn.
pub(super) fn tick_chunk(world: &mut World, chunk: super::chunk_work::Column) {
    runner::tick_chunk(world, chunk);
}

/// Runs what comes after the circuit: the structure blocks it set off, and minecarts,
/// which have their turn with the entities (exclusive: commands change everything).
pub(super) fn tick(world: &mut World) {
    structure_block::run_triggered(world);
    runner::end(world);
    minecart::tick(world);
}

pub(super) fn install(world: &mut World) {
    world.init_resource::<CommandBlocks>();
    world.init_resource::<StructureBlocks>();
    world.add_observer(register_chunk);
    world.add_observer(forget_replaced);
    world.add_observer(structure_block::watch_new);
}

/// Repeating command blocks of a chunk that just loaded go on.
fn register_chunk(
    add: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    commands: Option<ResMut<CommandBlocks>>,
) {
    let (Ok(chunk), Some(blocks), Some(mut commands)) = (chunks.get(add.entity), blocks, commands)
    else {
        return;
    };
    for actor in chunk.inner.block_entities() {
        let [x, y, z] = actor.position();
        let (lx, ly, lz) = world_to_local_coords(x, y, z);
        let block = blocks.0.block_id(chunk.inner.get_block(lx, ly, lz));
        if let Some(OperatorBlock::Command(mode)) = block.and_then(OperatorBlock::of)
            && let Some(Ok(actor)) = actor.bedrock_compound()
        {
            let block = CommandBlock::decode(mode, actor);
            commands.adopt(IVec3::new(x, y, z), mode, Some(&block), 0);
        }
    }
}

/// Forget a command block another block took the place of: its actor is gone
/// too.
fn forget_replaced(
    changed: On<BlockChanged>,
    blocks: Option<Res<BlockRegistryResource>>,
    commands: Option<ResMut<CommandBlocks>>,
) {
    let (Some(blocks), Some(mut commands)) = (blocks, commands) else {
        return;
    };
    let event = changed.event();
    if commands.knows(event.block_pos)
        && blocks.0.block_id(event.old_block) != blocks.0.block_id(event.new_block)
    {
        commands.forget(event.block_pos);
    }
}

/// The fields of an actor being read.
struct Fields(tag::Compound);

impl Fields {
    fn number(&self, name: &str) -> Option<i64> {
        match self.0.0.get(name)? {
            NBTTag::Byte(value) => Some(i64::from(value.0 as i8)),
            NBTTag::Short(value) => Some(i64::from(value.0)),
            NBTTag::Int(value) => Some(i64::from(value.0)),
            NBTTag::Long(value) => Some(value.0),
            _ => None,
        }
    }

    fn int(&self, name: &str) -> Option<i32> {
        i32::try_from(self.number(name)?).ok()
    }

    fn flag(&self, name: &str) -> Option<bool> {
        Some(self.number(name)? != 0)
    }

    fn float(&self, name: &str) -> Option<f32> {
        match self.0.0.get(name)? {
            NBTTag::Float(value) => Some(value.0).filter(|value| value.is_finite()),
            _ => None,
        }
    }

    fn text(&self, name: &str) -> Option<String> {
        match self.0.0.get(name)? {
            NBTTag::String(value) => Some(value.0.clone()),
            _ => None,
        }
    }

    /// What is left without the fields `known` names, to be written back.
    fn rest(mut self, known: &[&str]) -> tag::Compound {
        self.0.0.retain(|name, _| !known.contains(&name.as_str()));
        self.0
    }
}

/// [`command_block_update`] for the packet router: refusals are logged and
/// corrected.
pub(crate) fn command_block_requested(
    world: &mut World,
    player: Entity,
    packet: &CommandBlockUpdatePacket,
) {
    if let Err(refusal) = command_block_update(world, player, packet) {
        let pos = match &packet.target {
            CommandBlockUpdatePacketTarget::BlockCommandData(block) => &block.block_position,
            CommandBlockUpdatePacketTarget::EntityCommandTarget(_) => {
                tracing::debug!(?player, ?refusal, "Refused an edit of a minecart's command");
                return;
            }
        };
        refused(world, player, IVec3::new(pos.x, pos.y, pos.z), refusal);
    }
}

/// [`structure_block_update`] for the packet router.
pub(crate) fn structure_block_requested(
    world: &mut World,
    player: Entity,
    packet: &StructureBlockUpdatePacket,
) {
    if let Err(refusal) = structure_block_update(world, player, packet) {
        let pos = &packet.block_position;
        refused(world, player, IVec3::new(pos.x, pos.y, pos.z), refusal);
    }
}
