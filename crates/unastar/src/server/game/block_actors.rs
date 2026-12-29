//! Shared plumbing for block actors that are only data (signs, skulls,
//! banners, flower pots): read and write the actor NBT kept in the chunk, and
//! send it to the players that see the block.
//!
//! The NBT stays in the chunk's actor list (network form) like every other
//! block actor, so it is saved with the chunk and sent with its sub-chunk to
//! players that load it later.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::{BlockActorDataPacket, BlockPos, McpePacket};
use tracing::warn;
use unastar_data::added::OwnedValue;
use zuri_nbt::{NBTTag, tag};

use crate::entity::components::PlayerSession;
use crate::network::outbound::SharedPacket;
use crate::registry::block::BlockId;
use crate::world::block_entity::BlockEntity;
use crate::world::ecs::{
    BlockBroadcastEvent, ChunkData, ChunkManager, ChunkStateFlags, ChunkViewers,
    world_to_chunk_coords,
};

pub(crate) fn chunk_entity(world: &World, pos: IVec3) -> Option<Entity> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    world.get_resource::<ChunkManager>()?.get_by_coords(cx, cz)
}

pub(crate) fn block_pos(pos: IVec3) -> BlockPos {
    BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

/// The actor compound stored at `pos`, if its chunk is loaded and holds one.
pub(crate) fn read(world: &World, pos: IVec3) -> Option<tag::Compound> {
    let chunk = chunk_entity(world, pos)?;
    let actor = world
        .get::<ChunkData>(chunk)?
        .inner
        .block_entities()
        .iter()
        .find(|actor| actor.position() == pos.to_array())?
        .clone();
    match actor.bedrock_compound()? {
        Ok(compound) => Some(compound),
        Err(error) => {
            warn!(?pos, %error, "unreadable block actor");
            None
        }
    }
}

/// Store `compound` (which carries its own `id` and coordinates) in its
/// chunk and mark the chunk for saving.
pub(crate) fn write(world: &mut World, pos: IVec3, compound: tag::Compound) -> Option<BlockEntity> {
    let actor = match BlockEntity::from_bedrock_compound(compound) {
        Ok(actor) => actor,
        Err(error) => {
            warn!(?pos, %error, "block actor failed to encode");
            return None;
        }
    };
    let chunk = chunk_entity(world, pos)?;
    world
        .get_mut::<ChunkData>(chunk)?
        .inner
        .set_block_entity(actor.clone());
    if let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk) {
        flags.mark_dirty();
    }
    Some(actor)
}

/// The actors stored in the loaded part of the box `min..=max`.
pub(crate) fn in_box(world: &World, min: IVec3, max: IVec3) -> Vec<(IVec3, tag::Compound)> {
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return Vec::new();
    };
    let (min_cx, min_cz) = world_to_chunk_coords(min.x, min.z);
    let (max_cx, max_cz) = world_to_chunk_coords(max.x, max.z);
    let mut out = Vec::new();
    for (cx, cz) in (min_cx..=max_cx).flat_map(|cx| (min_cz..=max_cz).map(move |cz| (cx, cz))) {
        let chunk = chunks.get_by_coords(cx, cz);
        let Some(chunk) = chunk.and_then(|chunk| world.get::<ChunkData>(chunk)) else {
            continue;
        };
        for actor in chunk.inner.block_entities() {
            let pos = IVec3::from_array(actor.position());
            if pos.cmpge(min).all()
                && pos.cmple(max).all()
                && let Some(Ok(compound)) = actor.bedrock_compound()
            {
                out.push((pos, compound));
            }
        }
    }
    out
}

/// What runs from more than the actor in the chunk reads the actor at `pos`
/// again.
fn read_again(world: &mut World, pos: IVec3) {
    super::jukebox::forget(world, pos);
    super::utility::forget(world, pos);
    super::operator_blocks::copied(world, pos);
    super::maps::frame_changed(world, pos);
}

/// Takes the actor at `pos` out of its chunk, whose block stays or moves with
/// it: a container's viewers go, and nothing drops.
pub(crate) fn take_away(world: &mut World, pos: IVec3) {
    super::containers::moving(world, pos);
    let Some(chunk) = chunk_entity(world, pos) else {
        return;
    };
    if let Some(mut data) = world.get_mut::<ChunkData>(chunk) {
        data.inner.remove_block_entity(pos.x, pos.y, pos.z);
    }
    if let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk) {
        flags.mark_dirty();
    }
    read_again(world, pos);
}

/// What [`paste`] did.
#[derive(Debug, Default)]
pub(crate) struct Pasted {
    /// Where a block changed: for the caller's block updates.
    pub written: Vec<IVec3>,
    /// Where an actor was stored: to be sent once the blocks were.
    pub actors: Vec<IVec3>,
}

/// Writes `blocks` and, with them, the `actors` other places had, as `/clone`
/// and `/structure` do: no block update runs before every block is there, or
/// a torch whose wall comes later would pop. The actors are stored and not
/// sent: the caller sends them after the blocks ([`send_pasted`]).
pub(crate) fn paste(
    world: &mut World,
    blocks: &[(IVec3, u32)],
    actors: Vec<(IVec3, tag::Compound)>,
) -> Pasted {
    let corners = blocks.iter().map(|(pos, _)| *pos);
    let (Some(min), Some(max)) = (
        corners.clone().reduce(IVec3::min),
        corners.reduce(IVec3::max),
    ) else {
        return Pasted::default();
    };
    let state_at =
        |world: &World, pos: IVec3| super::blocks::block_at(world, (pos.x, pos.y, pos.z));
    // What stands there goes first: a double chest is taken apart before the
    // halves that replace it are put together, and open windows close. A block
    // of the same kind would keep its actor, so it is taken away.
    let here = in_box(world, min, max);
    if !here.is_empty() {
        let new: HashMap<IVec3, u32> = blocks.iter().copied().collect();
        for (pos, _) in here {
            let Some((old, new)) = state_at(world, pos).zip(new.get(&pos).copied()) else {
                continue;
            };
            let same_kind = world
                .get_resource::<super::types::BlockRegistryResource>()
                .is_some_and(|registry| registry.0.block_id(old) == registry.0.block_id(new));
            if same_kind {
                take_away(world, pos);
            } else {
                super::containers::moving(world, pos);
            }
        }
    }
    let mut written = Vec::new();
    for &(pos, state) in blocks {
        if state_at(world, pos).is_some_and(|old| old != state) {
            let flags = BlockBroadcastEvent::WRITTEN;
            super::blocks::write_block_by_command(world, pos, state, flags);
            written.push(pos);
        }
    }
    let mut stored = Vec::with_capacity(actors.len());
    for (pos, mut actor) in actors {
        for (key, value) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
            actor.0.insert(key.into(), int(value));
        }
        if write(world, pos, actor).is_some() {
            read_again(world, pos);
            stored.push(pos);
        }
    }
    Pasted {
        written,
        actors: stored,
    }
}

/// Where [`paste`] stored actors that the clients have not been sent.
#[derive(Resource, Default)]
struct PastedActors(Vec<IVec3>);

/// Sends the actors [`paste`] stored at `actors` to those who see them, once
/// they were sent the tick's blocks ([`send_pasted_actors`]): a block sent
/// after its actor would take it from the client.
pub(crate) fn send_pasted(world: &mut World, actors: Vec<IVec3>) {
    for &pos in &actors {
        super::containers::reload(world, pos);
    }
    let mut pasted = world.get_resource_or_insert_with(PastedActors::default);
    pasted.0.extend(actors);
}

/// System, after the tick's block updates: the actors that came with them.
pub(crate) fn send_pasted_actors(world: &mut World) {
    let Some(mut pasted) = world.get_resource_mut::<PastedActors>() else {
        return;
    };
    for pos in std::mem::take(&mut pasted.0) {
        if !super::containers::show_state(world, pos) {
            resend(world, pos);
        }
    }
}

/// Points the actor of half a double chest at where its other half went, or
/// makes it a single chest when that stayed behind.
pub(crate) fn move_pair(actor: &mut tag::Compound, moved: impl Fn(i32, i32) -> Option<(i32, i32)>) {
    let (Some(NBTTag::Int(x)), Some(NBTTag::Int(z))) = (actor.0.get("pairx"), actor.0.get("pairz"))
    else {
        return;
    };
    if let Some((x, z)) = moved(x.0, z.0) {
        actor.0.insert("pairx".into(), int(x));
        actor.0.insert("pairz".into(), int(z));
    } else {
        for key in ["pairlead", "pairx", "pairz"] {
            actor.0.remove(key);
        }
    }
}

/// `BlockActorData` with the actor as stored.
pub(crate) fn data_packet(pos: IVec3, actor: &BlockEntity) -> McpePacket {
    McpePacket::from(BlockActorDataPacket {
        block_position: block_pos(pos),
        actor_data_tags: actor.network_nbt().clone(),
    })
}

/// What those who see the actor at `pos` are told of it, as the senders of its kind tell
/// it: not what a container holds or a vault has yet to give. `None` when there is nothing
/// to tell.
pub(crate) fn shown(world: &mut World, pos: IVec3) -> Option<McpePacket> {
    if super::containers::kind_at(world, pos).is_some() {
        return super::containers::shown(world, pos);
    }
    let chunk = chunk_entity(world, pos)?;
    let actors = world.get::<ChunkData>(chunk)?.inner.block_entities();
    let actor = actors
        .iter()
        .find(|actor| actor.position() == pos.to_array())?;
    // One in its Java form has no network data yet.
    actor.bedrock_bytes()?;
    super::utility::shown(world, pos, actor)
}

/// Send `packet` to every player that sees the chunk holding `pos`, except
/// `skip`.
pub(crate) fn broadcast(world: &World, pos: IVec3, packet: &McpePacket, skip: Option<Entity>) {
    let Some(chunk) = chunk_entity(world, pos) else {
        return;
    };
    let Some(viewers) = world.get::<ChunkViewers>(chunk) else {
        return;
    };
    let packet = SharedPacket::new(packet.clone());
    for viewer in viewers.iter().filter(|viewer| Some(*viewer) != skip) {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.share(&packet);
        }
    }
}

/// Send the actor stored at `pos` again to every player that sees it (a bed
/// whose block changed under it).
pub(crate) fn resend(world: &World, pos: IVec3) {
    let Some(actor) = chunk_entity(world, pos)
        .and_then(|chunk| world.get::<ChunkData>(chunk))
        .and_then(|chunk| {
            chunk
                .inner
                .block_entities()
                .iter()
                .find(|actor| actor.position() == pos.to_array())
                .cloned()
        })
    else {
        return;
    };
    broadcast(world, pos, &data_packet(pos, &actor), None);
}

pub(crate) fn send(world: &World, player: Entity, packet: impl Into<McpePacket>) {
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet.into());
    }
}

/// The header every actor carries: `id`, `x`, `y`, `z`.
pub(crate) fn header(id: &str, pos: IVec3) -> HashMap<String, NBTTag> {
    let mut out = HashMap::new();
    out.insert("id".into(), string(id));
    out.insert("x".into(), int(pos.x));
    out.insert("y".into(), int(pos.y));
    out.insert("z".into(), int(pos.z));
    out
}

/// Use up one of the stack in `player`'s selected hotbar slot (survival
/// only), as using a dye, ink sac, honeycomb or similar on a block does.
pub(crate) fn consume_held(world: &mut World, player: Entity) {
    use crate::entity::components::{GameMode, HeldSlot, MainInventory};
    if world.get::<GameMode>(player) != Some(&GameMode::Survival) {
        return;
    }
    let Some(slot) = world
        .get::<HeldSlot>(player)
        .map(|slot| usize::from(slot.0))
    else {
        return;
    };
    if let Some(mut inventory) = world.get_mut::<MainInventory>(player)
        && let Some(item) = inventory.0.item_mut(slot)
    {
        *item = item.grow(-1);
    }
}

/// A block a player placed at `pos` from the stack `held`: signs get a blank actor
/// ([`super::signs::placed`]); the other blocks BDS gives an actor when
/// placed get the measured default one (`block_actor_defaults.json`), a
/// standing skull turned to the placer's look, and everyone who sees the
/// block is sent it. Containers keep their own actor.
pub(crate) fn placed(
    world: &mut World,
    player: Entity,
    pos: IVec3,
    held: Option<&crate::item::ItemStack>,
) {
    super::signs::placed(world, player, pos);
    if super::operator_blocks::placed(world, pos) {
        return;
    }
    let Some(state) = super::blocks::block_at(world, (pos.x, pos.y, pos.z)) else {
        return;
    };
    let Some(entry) = world
        .get_resource::<super::types::BlockRegistryResource>()
        .and_then(|registry| registry.0.get_by_runtime_id(state).cloned())
    else {
        return;
    };
    if crate::block_entity::ContainerKind::from_block(&entry.string_id).is_some() {
        return;
    }
    if super::utility::placed_hive(world, held, pos, &entry) {
        return;
    }
    let compound = match entry.block_id() {
        BlockId::BEACON => Some(super::power::beacon::actor(pos, None)),
        BlockId::CONDUIT => Some(super::power::conduit::actor(pos)),
        BlockId::JUKEBOX => Some(super::jukebox::new_actor(pos)),
        _ => default_compound(&entry.string_id, pos),
    };
    let Some(mut compound) = compound else {
        return;
    };
    if compound.0.contains_key("SkullType") {
        compound.0.insert(
            "Rotation".into(),
            NBTTag::Float(tag::Float(skull_rotation(world, player, &entry, state))),
        );
    }
    if matches!(
        entry.block_id(),
        BlockId::STANDING_BANNER | BlockId::WALL_BANNER
    ) && let Some(held) = held
    {
        super::utility::dress_banner(&mut compound, held);
    }
    if entry.block_id() == BlockId::BED
        && let Some(held) = held
    {
        super::utility::dress_bed(&mut compound, held);
    }
    if entry.block_id() == BlockId::DECORATED_POT
        && let Some(held) = held
    {
        super::utility::dress_pot(&mut compound, held);
    }
    super::golem_statue::dress(held, &entry, &mut compound);
    if let Some(stored) = write(world, pos, compound) {
        broadcast(world, pos, &data_packet(pos, &stored), None);
    }
}

/// Whether the block `state` may have an actor whose data is sent once it is in
/// place.
pub(crate) fn may_have_one(world: &World, state: u32) -> bool {
    world
        .get_resource::<super::types::BlockRegistryResource>()
        .and_then(|registry| registry.0.get_by_runtime_id(state))
        .is_some_and(|entry| {
            crate::block_entity::ContainerKind::from_block(&entry.string_id).is_some()
                || super::signs::actor_id(entry).is_some()
                || unastar_data::block_updates::block_actor_default(&entry.string_id).is_some()
                || super::operator_blocks::OperatorBlock::of(entry.block_id()).is_some()
                || matches!(
                    entry.block_id(),
                    BlockId::BEACON
                        | BlockId::CONDUIT
                        | BlockId::BEEHIVE
                        | BlockId::BEE_NEST
                        | BlockId::JUKEBOX
                )
        })
}

/// Give the block at `pos`, which no player placed, the actor it has when one
/// does, and show it.
pub(crate) fn give_default(world: &mut World, pos: IVec3) {
    let Some(compound) = super::blocks::block_at(world, (pos.x, pos.y, pos.z))
        .and_then(|state| {
            let registry = &world
                .get_resource::<super::types::BlockRegistryResource>()?
                .0;
            Some(registry.get_by_runtime_id(state)?.string_id.clone())
        })
        .and_then(|block| default_compound(&block, pos))
    else {
        return;
    };
    if let Some(stored) = write(world, pos, compound) {
        broadcast(world, pos, &data_packet(pos, &stored), None);
    }
}

/// Power reached or left the dragon or piglin head at `pos`: its viewers see it
/// move or stop. `DoingAnimation` is in the actor BDS gives a new head; that power
/// sets it follows public reference.
pub(crate) fn animate_head(world: &mut World, pos: IVec3, powered: bool) {
    let Some(state) = super::blocks::block_at(world, (pos.x, pos.y, pos.z)) else {
        return;
    };
    let name = world
        .get_resource::<super::types::BlockRegistryResource>()
        .and_then(|registry| registry.0.get_by_runtime_id(state))
        .map(|entry| entry.string_id.clone());
    let actor = read(world, pos).or_else(|| default_compound(&name?, pos));
    let Some(mut actor) = actor else {
        return;
    };
    actor
        .0
        .insert("DoingAnimation".into(), byte(u8::from(powered)));
    if let Some(stored) = write(world, pos, actor) {
        broadcast(world, pos, &data_packet(pos, &stored), None);
    }
}

/// The actor BDS gives `block` when a player places it
/// (`block_actor_defaults.json`), at `pos`.
pub(crate) fn default_compound(block: &str, pos: IVec3) -> Option<tag::Compound> {
    // One wood was measured.
    let block = if super::utility::is_shelf(block) {
        "minecraft:oak_shelf"
    } else {
        block
    };
    let block = super::golem_statue::recorded_as(block);
    let template = unastar_data::block_updates::block_actor_default(block)?;
    let template = jolyne::valentine::bedrock::codec::Nbt(template.to_vec().into());
    let Ok(mut compound) = BlockEntity::from_network_nbt(template)
        .ok()?
        .bedrock_compound()?
    else {
        return None;
    };
    for (key, value) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
        compound.0.insert(key.into(), int(value));
    }
    Some(compound)
}

/// The rotation a standing skull keeps: the placer's yaw to the nearest
/// sixteenth of a turn, between -180 and 180 (BDS 1.26.51: yaw 30 gives
/// 22.5, yaw 200 gives -157.5); 0 on a wall.
fn skull_rotation(
    world: &World,
    player: Entity,
    entry: &crate::registry::block::BlockEntry,
    state: u32,
) -> f32 {
    if entry.state_value(state, "facing_direction")
        != Some(crate::registry::block::StateValue::Int(1))
    {
        return 0.0;
    }
    let yaw = world
        .get::<crate::entity::components::Rotation>(player)
        .map_or(0.0, |rotation| f64::from(rotation.yaw));
    let wrapped = (yaw + 180.0).rem_euclid(360.0) - 180.0;
    ((wrapped / 22.5).round() * 22.5) as f32
}

/// The block version BDS 1.26.51 writes in a block-state compound inside an
/// actor (a potted plant's `PlantBlock`, a moving block's `movingBlock`).
const BLOCK_VERSION: i32 = 18_168_865;

/// A block state as an actor holds one: its name, its states and the block
/// version.
pub(crate) fn block_tag(entry: &crate::registry::block::BlockEntry, state: u32) -> NBTTag {
    use crate::registry::block::StateValue;
    if let Some(saved) = unastar_data::added::of(state).and_then(|added| added.saved.as_ref()) {
        // One nobody knows, as the world had it.
        let states = saved.states.iter().map(|(name, value)| {
            let value = match value {
                OwnedValue::Byte(value) => byte(*value),
                OwnedValue::Int(value) => int(*value),
                OwnedValue::Str(value) => string(value),
            };
            (name.clone(), value)
        });
        let states = match saved.data {
            Some(data) => ("val".to_owned(), NBTTag::Short(tag::Short(data))),
            None => (
                "states".to_owned(),
                NBTTag::Compound(tag::Compound(states.collect())),
            ),
        };
        let mut fields = HashMap::from([("name".to_owned(), string(&saved.name)), states]);
        if let Some(version) = saved.version {
            fields.insert("version".to_owned(), int(version));
        }
        return NBTTag::Compound(tag::Compound(fields));
    }
    let mut states = HashMap::new();
    for property in entry.data.properties {
        let value = match entry.state_value(state, property.name) {
            Some(StateValue::Byte(value)) => byte(value),
            Some(StateValue::Int(value)) => int(value),
            Some(StateValue::Str(value)) => string(value),
            None => continue,
        };
        states.insert(property.name.to_owned(), value);
    }
    let mut compound = HashMap::new();
    compound.insert("name".to_owned(), string(&entry.string_id));
    compound.insert("states".to_owned(), NBTTag::Compound(tag::Compound(states)));
    compound.insert("version".to_owned(), int(BLOCK_VERSION));
    NBTTag::Compound(tag::Compound(compound))
}

/// The runtime id of the block state in `tag` ([`block_tag`]).
pub(crate) fn state_of(
    registry: &crate::registry::BlockRegistry,
    tag: &NBTTag,
) -> Result<u32, String> {
    use crate::registry::block::SavedStateValue;
    let NBTTag::Compound(tag) = tag else {
        return Err("not a block state".to_owned());
    };
    let version = match tag.0.get("version") {
        Some(NBTTag::Int(version)) => Some(version.0),
        _ => None,
    };
    if let (Some(NBTTag::String(name)), Some(NBTTag::Short(data))) =
        (tag.0.get("name"), tag.0.get("val"))
    {
        // From before 1.13.
        return registry
            .saved_block_with_data(&name.0, data.0, version)
            .map(|(state, _)| state)
            .map_err(|error| error.to_string());
    }
    let (Some(NBTTag::String(name)), Some(NBTTag::Compound(states))) =
        (tag.0.get("name"), tag.0.get("states"))
    else {
        return Err("a block state without a name or states".to_owned());
    };
    let states = states
        .0
        .iter()
        .map(|(key, value)| {
            let value = match value {
                NBTTag::Byte(value) => SavedStateValue::Byte(value.0),
                NBTTag::Int(value) => SavedStateValue::Int(value.0),
                NBTTag::String(value) => SavedStateValue::Str(&value.0),
                _ => return Err(format!("{key} has a value no block state has")),
            };
            Ok((key.as_str(), value))
        })
        .collect::<Result<Vec<_>, _>>()?;
    registry
        .saved_state(&name.0, &states, version)
        .map_err(|error| error.to_string())
}

pub(crate) fn string(value: &str) -> NBTTag {
    NBTTag::String(tag::String(value.to_owned()))
}

pub(crate) fn int(value: i32) -> NBTTag {
    NBTTag::Int(tag::Int(value))
}

pub(crate) fn byte(value: u8) -> NBTTag {
    NBTTag::Byte(tag::Byte(value))
}

pub(crate) fn long(value: i64) -> NBTTag {
    NBTTag::Long(tag::Long(value))
}
