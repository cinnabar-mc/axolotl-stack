//! Player-specific components.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use jolyne::valentine::types::{ActorUniqueId, BlockPos};
use jolyne::valentine::{McpePacket, McpePacketData, RemoveActorPacket};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::transform::Position;
use crate::network::outbound::{self, DEFERRABLE_PACKETS, Outbound, SharedPacket};

/// Marker for player entities.
#[derive(Component, Debug)]
pub struct Player;

/// Player display name for network sync.
#[derive(Component, Debug, Clone)]
pub struct PlayerName(pub String);

/// Player UUID for network sync.
#[derive(Component, Debug, Clone, Copy)]
pub struct PlayerUuid(pub Uuid);

/// Network session data for a player.
#[derive(Component)]
pub struct PlayerSession {
    pub session_id: u64,
    pub display_name: String,
    pub xuid: Option<String>,
    pub uuid: Option<String>,
    /// Bounded outbound channel to prevent memory explosion on slow connections.
    pub outbound_tx: outbound::Sender,
    /// Count of dropped packets due to channel being full.
    /// Uses atomic for interior mutability, allowing `send()` to take `&self`.
    packets_dropped: AtomicU32,
    owed: Mutex<Owed>,
    /// Bytes the transport has queued towards the player (none in headless
    /// sessions).
    send_queue: Option<jolyne::stream::transport::SendQueueProbe>,
}

/// Places by sub-chunk.
type Places = BTreeMap<[i32; 3], BTreeSet<[i32; 3]>>;

fn add(places: &mut Places, place: [i32; 3]) {
    let sub_chunk = place.map(|along| along >> 4);
    places.entry(sub_chunk).or_default().insert(place);
}

/// What a full queue kept from a client that nobody would send it again.
#[derive(Debug, Default)]
struct Owed {
    /// Actors whose `RemoveActor` it was. Nothing is sent before them, no `AddActor`
    /// either, so there are never more than the client was shown.
    removals: BTreeSet<i64>,
    /// Where blocks changed: one packet tells those of a sub-chunk. Only those in the
    /// player's view stay ([`PlayerSession::forget_owed_blocks`]).
    blocks: Places,
    /// Where block actors changed, told after the blocks.
    actors: Places,
}

impl Owed {
    /// Remembers what `packet` told; `false` when it is one to drop.
    fn keep(&mut self, packet: &McpePacket) -> bool {
        let mut block = |at: &BlockPos| add(&mut self.blocks, [at.x, at.y, at.z]);
        match &packet.data {
            McpePacketData::RemoveActorPacket(removal) => {
                self.removals
                    .insert(removal.target_actor_id.actor_unique_id);
            }
            McpePacketData::UpdateBlockPacket(update) => block(&update.block_position),
            McpePacketData::UpdateBlockSyncedPacket(update) => block(&update.block_position),
            McpePacketData::BlockActorDataPacket(actor) => {
                let at = &actor.block_position;
                add(&mut self.actors, [at.x, at.y, at.z]);
            }
            McpePacketData::UpdateSubChunkBlocksPacket(update) => {
                let changed = &update.blocks_changed;
                let layers = [
                    &changed.blocks_changed_standards,
                    &changed.blocks_changed_extras,
                ];
                layers
                    .into_iter()
                    .flatten()
                    .for_each(|change| block(&change.pos));
            }
            _ => return false,
        }
        true
    }
}

impl std::fmt::Debug for PlayerSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayerSession")
            .field("session_id", &self.session_id)
            .field("display_name", &self.display_name)
            .field("xuid", &self.xuid)
            .field("uuid", &self.uuid)
            .field(
                "packets_dropped",
                &self.packets_dropped.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl PlayerSession {
    /// Create a new PlayerSession.
    pub fn new(
        session_id: u64,
        display_name: String,
        xuid: Option<String>,
        uuid: Option<String>,
        outbound_tx: outbound::Sender,
    ) -> Self {
        Self {
            session_id,
            display_name,
            xuid,
            uuid,
            outbound_tx,
            packets_dropped: AtomicU32::new(0),
            owed: Mutex::default(),
            send_queue: None,
        }
    }

    /// Attaches the transport's send queue so senders can read it.
    pub fn set_send_queue(&mut self, probe: jolyne::stream::transport::SendQueueProbe) {
        self.send_queue = Some(probe);
    }

    /// Bytes the transport has queued towards this player but not yet put on
    /// the network (0 when the transport does not report them).
    pub fn transport_queued_bytes(&self) -> usize {
        self.send_queue
            .as_ref()
            .map_or(0, jolyne::stream::transport::SendQueueProbe::queued_bytes)
    }

    /// The transport's smoothed round trip to this player, once measured.
    pub fn round_trip(&self) -> Option<std::time::Duration> {
        self.send_queue.as_ref()?.round_trip()
    }

    /// Send a packet to this player without blocking the game thread.
    ///
    /// Returns whether it is in the outbound queue. A full queue (the client's connection
    /// is slow) drops it, which bounds the memory a slow client costs; what the client
    /// cannot do without has to be sent again. A `RemoveActor` and changed blocks are sent
    /// again by themselves ([`Self::send_owed`], `server::broadcast::send_owed_blocks`).
    pub fn send(&self, packet: McpePacket) -> bool {
        self.queue(packet.into())
    }

    /// [`Self::send`] for a packet that goes to several players: encoded once for all.
    pub fn share(&self, packet: &SharedPacket) -> bool {
        self.queue(packet.into())
    }

    /// [`Self::send`] or [`Self::share`], as the packet is.
    pub(crate) fn queue(&self, packet: Outbound) -> bool {
        let mut owed = self.owed.lock();
        let sent = if self.settle(&mut owed.removals) {
            self.outbound_tx.try_send(packet)
        } else {
            Err(mpsc::error::TrySendError::Full(packet))
        };
        match sent {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(packet)) => {
                if owed.keep(&packet) {
                    return false;
                }
                let dropped = self.packets_dropped.fetch_add(1, Ordering::Relaxed) + 1;
                if dropped == 1 || dropped.is_multiple_of(100) {
                    tracing::warn!(
                        session_id = %self.session_id,
                        packets_dropped = dropped,
                        "outbound channel full, dropping packet - client connection may be slow"
                    );
                }
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                // Channel closed, player is disconnecting
                false
            }
        }
    }

    /// Shares all of `packets`, or none of them when the outbound queue has no room for
    /// all. None counts as dropped or is owed then: their sender tries again.
    pub fn share_all(&self, packets: &[SharedPacket]) -> bool {
        let mut owed = self.owed.lock();
        if !self.settle(&mut owed.removals) {
            return false;
        }
        let Ok(rooms) = self.outbound_tx.try_reserve_many(packets.len()) else {
            return false;
        };
        for (room, packet) in rooms.zip(packets) {
            room.send(packet.into());
        }
        true
    }

    /// Room for one packet that can also go later ([`Self::has_room`]), if there is any: for
    /// a sender that must not go on as if it was sent when it was not.
    pub fn reserve(&self) -> Option<mpsc::Permit<'_, Outbound>> {
        let mut owed = self.owed.lock();
        if !self.settle(&mut owed.removals) || self.deferrable_room() == 0 {
            return None;
        }
        self.outbound_tx.try_reserve().ok()
    }

    /// Whether the outbound queue takes another packet that can also go later.
    pub fn has_room(&self) -> bool {
        self.has_room_for(1)
    }

    /// Whether the outbound queue takes `packets` more that can also go later, after the
    /// removals it is owed. The rest of a large queue is for what cannot wait.
    pub fn has_room_for(&self, packets: usize) -> bool {
        self.deferrable_room() >= packets + self.owed.lock().removals.len()
    }

    /// How many more packets may wait in the queue, of those that can also go later.
    fn deferrable_room(&self) -> usize {
        let size = self.outbound_tx.max_capacity();
        let waiting = size - self.outbound_tx.capacity();
        size.min(DEFERRABLE_PACKETS).saturating_sub(waiting)
    }

    /// Sends the removals a full queue kept back, as far as there is room. Every tick does
    /// it, for a player nothing else is sent to.
    pub fn send_owed(&self) {
        self.settle(&mut self.owed.lock().removals);
    }

    /// Keeps what `packet` tells of blocks for later, as if the queue had refused it.
    pub(crate) fn owe(&self, packet: &McpePacket) {
        self.owed.lock().keep(packet);
    }

    /// Whether blocks or their actors changed that the player was not told of.
    pub(crate) fn owes_blocks(&self) -> bool {
        let owed = self.owed.lock();
        !owed.blocks.is_empty() || !owed.actors.is_empty()
    }

    /// Forgets the blocks owed in the columns that are `gone`: they are nothing to the
    /// player, or come whole when it sees them again.
    pub(crate) fn forget_owed_blocks(&self, gone: impl Fn((i32, i32)) -> bool) {
        let mut owed = self.owed.lock();
        let Owed { blocks, actors, .. } = &mut *owed;
        for places in [blocks, actors] {
            places.retain(|&[x, _, z], _| !gone((x, z)));
        }
    }

    /// A sub-chunk with blocks the player is owed, and their places.
    pub(crate) fn owed_blocks(&self) -> Option<([i32; 3], Vec<[i32; 3]>)> {
        let owed = self.owed.lock();
        let (sub_chunk, places) = owed.blocks.first_key_value()?;
        Some((*sub_chunk, places.iter().copied().collect()))
    }

    /// The player was told the blocks of `sub_chunk`, and is still owed the `actors` in
    /// their places: a client may have made new ones for the blocks.
    pub(crate) fn told_blocks(
        &self,
        sub_chunk: [i32; 3],
        actors: impl IntoIterator<Item = [i32; 3]>,
    ) {
        let mut owed = self.owed.lock();
        owed.blocks.remove(&sub_chunk);
        for place in actors {
            add(&mut owed.actors, place);
        }
    }

    /// The place of a block actor the player is owed.
    pub(crate) fn owed_actor(&self) -> Option<[i32; 3]> {
        let owed = self.owed.lock();
        owed.actors.first_key_value()?.1.first().copied()
    }

    /// The player was told the actor at `place`, the one [`Self::owed_actor`] gave.
    pub(crate) fn told_actor(&self, place: [i32; 3]) {
        let mut owed = self.owed.lock();
        if let Some(mut places) = owed.actors.first_entry()
            && places.get_mut().remove(&place)
            && places.get().is_empty()
        {
            places.remove();
        }
    }

    /// Sends `owed` removals as far as there is room; returns whether none is left.
    fn settle(&self, owed: &mut BTreeSet<i64>) -> bool {
        while let Some(&actor_unique_id) = owed.first() {
            let room = match self.outbound_tx.try_reserve() {
                Ok(room) => room,
                Err(mpsc::error::TrySendError::Full(())) => return false,
                // Nobody is there any more to be told.
                Err(mpsc::error::TrySendError::Closed(())) => {
                    owed.clear();
                    return true;
                }
            };
            let target_actor_id = ActorUniqueId { actor_unique_id };
            room.send(McpePacket::from(RemoveActorPacket { target_actor_id }).into());
            owed.pop_first();
        }
        true
    }

    /// Get the number of dropped packets.
    pub fn packets_dropped(&self) -> u32 {
        self.packets_dropped.load(Ordering::Relaxed)
    }
}

/// Player game mode. In `unastar.toml` (`server.default_gamemode`) it is one of
/// `"survival"`, `"creative"`, `"adventure"` or `"spectator"`; anything else fails to load.
#[derive(
    Component, Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl GameMode {
    pub fn allows_damage(&self) -> bool {
        matches!(self, GameMode::Survival | GameMode::Adventure)
    }

    pub fn allows_flight(&self) -> bool {
        matches!(self, GameMode::Creative | GameMode::Spectator)
    }

    pub fn has_collision(&self) -> bool {
        !matches!(self, GameMode::Spectator)
    }

    /// Whether clicks on blocks do anything. What an adventure player may
    /// break or place is up to its item (`server::game::blocks::adventure`).
    pub fn uses_blocks(&self) -> bool {
        !matches!(self, GameMode::Spectator)
    }

    pub fn instant_break(&self) -> bool {
        matches!(self, GameMode::Creative)
    }
}

/// Player movement state flags.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PlayerState {
    pub sneaking: bool,
    pub sprinting: bool,
    pub swimming: bool,
    pub gliding: bool,
    pub flying: bool,
}

/// Per-tick player input from PlayerAuthInput packet.
/// Updated each tick from client input.
#[derive(Component, Debug, Default)]
pub struct PlayerInput {
    /// Movement vector (WASD/controller stick)
    pub move_x: f32,
    pub move_z: f32,
    /// Jump is pressed this tick
    pub jumping: bool,
    /// On ground flag (client reported)
    pub on_ground: bool,
    /// Sneaking state
    pub sneaking: bool,
    /// Sprinting state
    pub sprinting: bool,
    /// Client tick this input was sent
    pub tick: i64,
    /// The player's velocity: that of the server's copy after its last input
    /// (`player_life::authority`), or a knockback the server gave it since.
    pub velocity: glam::DVec3,
}

impl PlayerInput {
    /// The `PlayerInputTick` a packet about this player carries: the tick of
    /// the player's latest `PlayerAuthInput` (0 before the first one).
    ///
    /// Clients treat this as their own input timeline and reject a value
    /// that goes backwards, so it must never be mixed with the server tick.
    pub fn wire_tick(&self) -> jolyne::valentine::types::PlayerInputTick {
        jolyne::valentine::types::PlayerInputTick {
            inputtick: u64::try_from(self.tick).unwrap_or(0),
        }
    }
}

/// The `PlayerInputTick` a packet about `entity` carries: the player's latest
/// input tick ([`PlayerInput::wire_tick`]), or 0 for any other actor.
pub fn input_tick_of(world: &World, entity: Entity) -> jolyne::valentine::types::PlayerInputTick {
    world.get::<PlayerInput>(entity).map_or(
        jolyne::valentine::types::PlayerInputTick { inputtick: 0 },
        PlayerInput::wire_tick,
    )
}

/// Chunk view radius for this player.
#[derive(Component, Debug, Clone, Copy)]
pub struct ChunkRadius(pub i32);

impl Default for ChunkRadius {
    fn default() -> Self {
        Self(8)
    }
}

/// Runtime entity ID for network synchronization.
#[derive(Component, Debug, Clone, Copy)]
pub struct RuntimeEntityId(pub i64);

impl Default for RuntimeEntityId {
    fn default() -> Self {
        Self(1)
    }
}

/// Player food/hunger state.
#[derive(Component, Debug, Clone)]
pub struct Hunger {
    pub food_level: i32,
    pub saturation: f32,
    pub exhaustion: f32,
}

impl Default for Hunger {
    fn default() -> Self {
        Self {
            food_level: 20,
            saturation: 5.0,
            exhaustion: 0.0,
        }
    }
}

impl Hunger {
    pub const MAX_FOOD: i32 = 20;
    /// Exhaustion that costs one saturation (or food) point.
    pub const EXHAUSTION_PER_POINT: f32 = 4.0;
    /// Upper end of the exhaustion attribute (BDS join capture).
    pub const MAX_EXHAUSTION: f32 = 20.0;

    /// Add exhaustion. It is turned into lost saturation or food by the food
    /// tick, one point per tick (`server::game::hunger`).
    pub fn exhaust(&mut self, amount: f32) {
        if amount > 0.0 {
            self.exhaustion = (self.exhaustion + amount).min(Self::MAX_EXHAUSTION);
        }
    }

    /// Eat: `nutrition` food points and `nutrition × modifier × 2`
    /// saturation, saturation capped at the new food level.
    pub fn eat(&mut self, nutrition: i32, saturation_modifier: f32) {
        self.food_level = (self.food_level + nutrition).clamp(0, Self::MAX_FOOD);
        let gained = nutrition as f32 * saturation_modifier * 2.0;
        self.saturation = (self.saturation + gained).clamp(0.0, self.food_level as f32);
    }

    pub fn can_sprint(&self) -> bool {
        self.food_level > 6
    }

    pub fn can_regenerate(&self) -> bool {
        self.food_level >= 18
    }
}

/// Player experience.
#[derive(Component, Debug, Default, Clone)]
pub struct Experience {
    pub level: i32,
    pub progress: f32, // 0.0 to 1.0
}

/// A survival block break in progress. Like BDS, the break advances once per
/// `PlayerAuthInput` of the breaking player, not per server tick (BDS
/// 1.26.51, scripted client: a client that sent no input for 10 ticks paused
/// its break; a 15-tick dirt break completed on the 15th input). Only
/// `AbortDestroyBlock` or a break elsewhere ends it: a completed break goes
/// on at that position from zero.
#[derive(Component, Debug, Default, Clone, PartialEq)]
pub struct BreakingState {
    /// Position being broken (world coords).
    pub position: Option<(i32, i32, i32)>,
    /// The block there when the break started (air included).
    pub block: u32,
    /// Face the break works on (its crack particles show on that side).
    pub face: i32,
    /// Fraction of the block destroyed so far.
    pub progress: f64,
    /// Fraction one input adds: the block, held item and player state when
    /// the break started or last continued.
    pub speed: f64,
    /// A break the server completed itself, waiting for plugin approval:
    /// its commit also corrects the breaking client, which never predicted it.
    pub completing: Option<(i32, i32, i32)>,
    /// Inputs since the break started or moved to another position.
    pub ticks: u32,
    /// Whether the other players still hear the break's hit sound: from a
    /// start on a block that can break until an input finds none there.
    pub sounding: bool,
    /// Inputs since the progress began or last advanced that found no block
    /// that can break there. BDS counts them at the speed of the block that
    /// is there next: obsidian put by hand on the air of dirt broken 21
    /// inputs before did not break, obsidian put on its own air did, and so
    /// did dirt put on the air of obsidian broken with a pickaxe 89 inputs
    /// before.
    pub idle_inputs: u32,
    /// The limit on inputs of progress (see [`BreakInputBudget`]); unused
    /// where `fast_breaking` is open (`crate::protection`).
    pub budget: BreakInputBudget,
}

/// Guarded breaking's cap: since the progress last began from zero,
/// at most one input of progress per server tick, counted from the tick of
/// its first input (so a client that skipped ticks may catch up, never get
/// ahead). A new progress may not count an input in a tick an earlier one
/// already did. BDS counts every input (`docs/quirks/bds.md`, Blocks /
/// mining).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BreakInputBudget {
    /// The server tick the current progress counted its first input in.
    since: Option<u64>,
    /// Inputs counted since then.
    counted: u64,
    /// The server tick of the last input counted.
    last: Option<u64>,
}

impl BreakInputBudget {
    /// Whether an input at server tick `tick` may add progress; counts it if
    /// so.
    pub fn take(&mut self, tick: u64) -> bool {
        if self.last.is_some_and(|last| tick <= last) && self.since.is_none() {
            return false;
        }
        let since = *self.since.get_or_insert(tick);
        if tick < since || self.counted > tick - since {
            return false;
        }
        self.counted += 1;
        self.last = Some(tick);
        true
    }

    /// The progress begins from zero: its inputs are counted afresh.
    pub fn restart(&mut self) {
        self.since = None;
        self.counted = 0;
    }
}

impl BreakingState {
    /// Progress closer to 1 than this counts as complete: fifteen inputs of
    /// 1/15 add up to 0.9999999999999998.
    const COMPLETE: f64 = 1.0 - 1e-6;

    /// `StartDestroyBlock` on `block` at `position`, `speed` per input (0
    /// when the block there cannot break). It begins again from zero unless
    /// that block is the one being broken there: dirt put back after a break
    /// kept the progress, air did not (BDS).
    pub fn start(&mut self, position: (i32, i32, i32), block: u32, face: i32, speed: f64) {
        if self.position == Some(position) && self.block != block {
            self.restart();
        }
        self.block = block;
        self.ticks = 0;
        self.sounding = speed > 0.0;
        self.continue_at(position, block, face, speed);
    }

    /// `ContinueDestroyBlock` on `block` at `position`: another position
    /// begins again from zero. Where no block can break, the speed of the
    /// last one is kept, so the break goes on over the air (BDS).
    pub fn continue_at(&mut self, position: (i32, i32, i32), block: u32, face: i32, speed: f64) {
        if self.position != Some(position) {
            self.restart();
            self.block = block;
            self.speed = speed;
            self.ticks = 0;
            self.sounding = speed > 0.0;
        } else if speed > 0.0 {
            self.speed = speed;
        }
        self.position = Some(position);
        self.face = face;
    }

    /// Stop breaking (`AbortDestroyBlock`).
    pub fn stop(&mut self) {
        self.position = None;
        self.restart();
        self.speed = 0.0;
        self.sounding = false;
    }

    /// The progress begins from zero (a completed break, another block).
    pub fn restart(&mut self) {
        self.progress = 0.0;
        self.idle_inputs = 0;
        self.budget.restart();
    }

    /// Guarded breaking: the block at the position is no longer `self.block`
    /// (another block, or one placed after the progress began over the
    /// air), so the progress begins again on it.
    pub fn retarget(&mut self, block: u32) {
        self.restart();
        self.block = block;
    }

    /// Whether a block is being broken.
    pub fn is_breaking(&self) -> bool {
        self.position.is_some()
    }

    /// One input of progress at `speed`, the speed of the block there now
    /// (`None` where none can break): it adds that input and every idle one
    /// before it at that speed (see [`BreakingState::idle_inputs`]).
    pub fn advance(&mut self, speed: Option<f64>) {
        match speed {
            Some(speed) => {
                self.speed = speed;
                self.progress += speed * f64::from(self.idle_inputs + 1);
                self.idle_inputs = 0;
            }
            None => self.idle_inputs += 1,
        }
    }

    /// Whether the block is destroyed.
    pub fn is_complete(&self) -> bool {
        self.progress >= Self::COMPLETE
    }
}

// =============================================================================
// Broadcast-related components
// =============================================================================

// NOTE: PendingSpawnBroadcast and PendingDespawnBroadcast have been removed.
// They have been replaced by PlayerSpawnedEvent and PlayerDespawnedEvent (in world::ecs::events)
// to eliminate archetype changes during player spawn/despawn.

/// Component tracking the last broadcast position.
/// Used to detect significant movement for broadcasting.
#[derive(Component, Debug, Default)]
pub struct LastBroadcastPosition {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

/// Component tracking the player's current chunk for spatial hashing.
/// Updated when player crosses chunk boundaries.
///
/// Uses component hooks to automatically synchronize with EntityGrid:
/// - `on_insert`: Adds entity to the grid at its chunk position
/// - `on_remove`: Removes entity from the grid
///
/// Note: Chunk boundary crossing during movement is handled by `sync_spatial_chunks` system,
/// which updates this component. The hooks then fire to update EntityGrid.
#[derive(Component, Debug, Default, Clone, Copy)]
#[component(on_insert = spatial_chunk_on_insert, on_remove = spatial_chunk_on_remove)]
pub struct SpatialChunk {
    pub x: i32,
    pub z: i32,
}

impl SpatialChunk {
    /// Create from world position.
    /// Uses floor() to correctly handle negative coordinates.
    pub fn from_position(pos: &Position) -> Self {
        Self {
            x: (pos.0.x.floor() as i32) >> 4,
            z: (pos.0.z.floor() as i32) >> 4,
        }
    }

    /// Get as tuple key.
    pub fn as_tuple(&self) -> (i32, i32) {
        (self.x, self.z)
    }
}

/// Hook called when SpatialChunk is inserted.
/// Adds the entity to EntityGrid at its chunk position.
fn spatial_chunk_on_insert(mut world: DeferredWorld<'_>, context: HookContext) {
    let entity = context.entity;
    let Some(chunk) = world.get::<SpatialChunk>(entity).copied() else {
        return;
    };
    if let Some(mut grid) = world.get_resource_mut::<crate::server::broadcast::EntityGrid>() {
        grid.insert(chunk.as_tuple(), entity);
    }
}

/// Hook called when SpatialChunk is removed.
/// Removes the entity from EntityGrid.
fn spatial_chunk_on_remove(mut world: DeferredWorld<'_>, context: HookContext) {
    let entity = context.entity;
    let Some(chunk) = world.get::<SpatialChunk>(entity).copied() else {
        return;
    };
    if let Some(mut grid) = world.get_resource_mut::<crate::server::broadcast::EntityGrid>() {
        grid.remove(chunk.as_tuple(), entity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;
    use jolyne::valentine::ChunkRadiusUpdatedPacket;

    #[test]
    fn test_spatial_chunk_positive_coords() {
        let pos = Position(DVec3::new(0.5, 64.0, 0.5));
        let chunk = SpatialChunk::from_position(&pos);
        assert_eq!(chunk.x, 0);
        assert_eq!(chunk.z, 0);

        let pos = Position(DVec3::new(16.0, 64.0, 32.0));
        let chunk = SpatialChunk::from_position(&pos);
        assert_eq!(chunk.x, 1);
        assert_eq!(chunk.z, 2);
    }

    #[test]
    fn test_spatial_chunk_negative_coords() {
        // x = -0.5 should map to chunk -1, not 0
        let pos = Position(DVec3::new(-0.5, 64.0, 0.5));
        let chunk = SpatialChunk::from_position(&pos);
        assert_eq!(chunk.x, -1, "x=-0.5 should be chunk -1");
        assert_eq!(chunk.z, 0);

        // x = -16.0 should map to chunk -1 (boundary of chunk -1)
        let pos = Position(DVec3::new(-16.0, 64.0, -16.0));
        let chunk = SpatialChunk::from_position(&pos);
        assert_eq!(chunk.x, -1);
        assert_eq!(chunk.z, -1);

        // x = -16.1 should map to chunk -2
        let pos = Position(DVec3::new(-16.1, 64.0, 0.0));
        let chunk = SpatialChunk::from_position(&pos);
        assert_eq!(chunk.x, -2);
    }

    fn removal(actor_unique_id: i64) -> McpePacket {
        McpePacket::from(RemoveActorPacket {
            target_actor_id: ActorUniqueId { actor_unique_id },
        })
    }

    fn other(chunk_radius: i32) -> McpePacket {
        McpePacket::from(ChunkRadiusUpdatedPacket { chunk_radius })
    }

    /// The next packet: whom it removes, or the number in [`other`].
    fn next(rx: &mut outbound::Receiver) -> Option<Result<i64, i32>> {
        Some(match rx.try_recv().ok()?.data {
            McpePacketData::RemoveActorPacket(remove) => Ok(remove.target_actor_id.actor_unique_id),
            McpePacketData::ChunkRadiusUpdatedPacket(other) => Err(other.chunk_radius),
            packet => panic!("{packet:?}"),
        })
    }

    /// Packets that belong together go out together, after what is owed, or not at all.
    #[test]
    fn packets_sent_together_need_room_for_all() {
        let (tx, mut rx) = outbound::channel(3);
        let session = PlayerSession::new(1, "slow".into(), None, None, tx);
        assert!(session.send(other(1)) && session.send(other(2)));
        let pair = [other(3), other(4)].map(SharedPacket::new);
        assert!(session.has_room() && !session.has_room_for(2));
        assert!(!session.share_all(&pair));
        assert!(session.send(other(5)));
        session.send(removal(7));
        assert_eq!(next(&mut rx), Some(Err(1)));
        assert_eq!(next(&mut rx), Some(Err(2)));
        assert!(
            session.has_room() && !session.has_room_for(2),
            "one is owed"
        );
        assert!(!session.share_all(&pair));
        assert_eq!(next(&mut rx), Some(Err(5)));
        assert!(session.has_room_for(2) && session.share_all(&pair));
        let sent: Vec<_> = std::iter::from_fn(|| next(&mut rx)).collect();
        assert_eq!(sent, [Ok(7), Err(3), Err(4)]);
        assert_eq!(session.packets_dropped(), 0);
    }

    /// A client that is gone is owed nothing, and its queue does not count as full.
    #[test]
    fn a_closed_queue_forgets_what_it_owes() {
        let (tx, rx) = outbound::channel(1);
        let session = PlayerSession::new(1, "gone".into(), None, None, tx);
        assert!(session.send(other(1)));
        session.send(removal(7));
        drop(rx);
        assert!(!session.send(other(2)));
        session.send(removal(8));
        assert_eq!(session.packets_dropped(), 0);
        assert!(session.owed.lock().removals.is_empty());
    }

    /// A removal the full queue has no room for is kept, once, and nothing sent later
    /// overtakes it: the actor may be shown again.
    #[test]
    fn a_removal_waits_for_room_and_goes_first() {
        let (tx, mut rx) = outbound::channel(2);
        let session = PlayerSession::new(1, "slow".into(), None, None, tx);
        assert!(session.send(other(1)) && session.send(other(2)));
        for actor in [7, 8, 7] {
            session.send(removal(actor));
        }
        assert_eq!(next(&mut rx), Some(Err(1)));
        assert!(!session.send(other(3)), "the removals take the room");
        assert_eq!(next(&mut rx), Some(Err(2)));
        assert_eq!(next(&mut rx), Some(Ok(7)));
        assert!(session.send(other(4)));
        assert_eq!(next(&mut rx), Some(Ok(8)));
        assert_eq!(next(&mut rx), Some(Err(4)));
        assert_eq!(next(&mut rx), None);
    }
}
