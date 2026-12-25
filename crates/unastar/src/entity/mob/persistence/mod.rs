//! Saving mobs with their chunk and restoring them when the chunk loads.
//!
//! A mob is stored as Bedrock actor NBT (a rooted little-endian compound) in
//! the chunk its feet are in:
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `identifier` | String | actor identifier |
//! | `UniqueID` | Long | unique ID, stable across saves ([`MobUniqueId`]) |
//! | `Pos` | List of 3 Float | feet position |
//! | `Rotation` | List of 2 Float | body yaw, pitch (degrees) |
//! | `Motion` | List of 3 Float | velocity, blocks per tick |
//! | `OnGround` | Byte | |
//! | `definitions` | List of String | `+<identifier>`, then every component group added (`+group`) or removed (`-group`) in order of its latest change |
//! | `Attributes` | List of Compound | `minecraft:health` with `Base`, `Current`, `Max`, `Min`, `DefaultMax`, `DefaultMin`; for a mob with a spawn knockback resistance (the zombie) also `minecraft:knockback_resistance` as BDS saves it: `Base` 0, `Current` the resistance, `Min` -2, `Max` 1 (and the same defaults), `Modifiers` holding one `RandomSpawnBonus` (`Amount` the resistance, `Operation` 0, `Operand` 2, fixed `UUIDMost`/`UUIDLeast`); for the zombie classes also `minecraft:follow_range` at `Base` 16 (`Max` 2048, `Min` 0, the same defaults), with a rolled follow-range bonus as one `RandomSpawnBonus` multiplier (`Amount` the bonus, `Operation` 2, `Operand` 2, the same id) and `Current` base × (1 + bonus); for a mob that drew its speed or jump from a range (the horse) also `minecraft:movement` and `minecraft:horse.jump_strength` ([`super::mounts::stats`]) |
//! | `properties` | Compound | actor properties by name; enums by value name |
//! | `Persistent` | Byte | never despawns |
//! | `InLove` | Int | remaining love ticks, when in love |
//! | `BreedCooldown` | Int | remaining breed-cooldown ticks, when cooling down |
//! | `Age` | Int | baby age: negative ticks until grown, when growing |
//! | `GrowthPaused` | Byte | baby growth paused |
//! | `entries` | List of Compound | `minecraft:spawn_entity` timers by rule: `SpawnTimer` (Int, ticks until the rule fires, 0 = roll a new wait) and `StopSpawning` (Byte, a fired single-use rule) |
//! | `HasExecuted` | Byte | `minecraft:timer`: it fired already (listed for timers on minecraft.wiki) |
//! | `TimerRemaining`, `TimerSpan` | Int, Int | `minecraft:timer`: ticks until it fires, the span it was drawn. Our names: BDS keeps a Long `TimeStamp` beside `HasExecuted`, whose meaning is unknown, so it is neither read nor written |
//! | `Mainhand`, `Offhand` | List of 1 item Compound | held items ([`crate::entity::mob::gear::persist`]: `Name`, `Count`, `Damage`, `WasPickedUp`, optional `tag`) |
//! | `Armor` | List of 4 item Compounds | head, chest, legs, feet |
//! | `SlotDropChances` | List of Compound | authored drop chances: `Slot` (String: `mainhand`, `offhand`, `head`, `chest`, `legs`, `feet`) and `DropChance` (Float) |
//! | `ChestItems`, `InventoryVersion` | List of item Compounds, String | what the mob carries (`minecraft:inventory`): each slot's item with its `Slot` (Byte) |
//! | `PendingEquip` | List of 1 item Compound | an item it took and has not put on yet. Our name, as the next one: neither is in the public description of BDS's records |
//! | `OwesTrade` | Byte | it kept a player's currency and has not paid for it yet |
//! | `canPickupItems`, `hasSetCanPickupItems` | Byte | the `pickup_based_on_chance` roll, once made |
//! | `Pose` | Compound | an armor stand's ([`super::armor_stand`]): `PoseIndex` (Int, 0 to 12) and `LastSignal` (Int, the redstone signal it last saw) |
//! | `LinksTag` | List of Compound | mob riders ([`crate::entity::riding::persist`]): `entityID` (Long, the rider's `UniqueID`) and `LinkID` (Int, its place) |
//! | `CustomName` | String | the name a name tag or a command gave the mob, when named |
//! | `CustomNameVisible` | Byte | the name shows from afar (`minecraft:nameable` `always_show`), with `CustomName` |
//! | `LeasherID` | Long | the `UniqueID` of the holder of the lead it is on ([`super::leash`]), when leashed |
//! | `HomePos`, `HomeDimensionId` | List of 3 Float, Int | where the mob belongs (`minecraft:home`, [`super::life::home`]), when it has a home |
//! | `Invul`, `AirAttack` | Int, Byte | a wither's ticks left to grow, and whether it is not armoured yet ([`super::boss::wither`]) |
//! | `Temper` | Int | how near a wild mount is to being tamed ([`super::mounts::temper`]) |
//! | `RawtextName`, `InteractiveText`, `Actions`, `Variant`, `PlayerSceneMapping` | | what an NPC is called, says, runs and looks like ([`super::npc`]) |
//! | `Dead`, `DeathTime` | Byte, Short | an ender dragon is dying, for so many ticks ([`crate::entity::dragon`]); no other mob is saved dead |
//! | `ShowBottom` | Byte | the foot of an end crystal shows |
//! | `Tags` | List of String | the `/tag` tags in the order they were added, when any |
//! | `OwnerNew`, `OwnerID` | Long, Long | of a pearl: who threw it, by the player's unique id ([`crate::entity::projectile::pearl`]) |
//! | `PortalCooldown` | Int | ticks until a portal takes it again, for one that came through |
//! | `DimensionId` | Int | the dimension it is in. Our name: a chunk of the one it left may still list it after a crash, and then leaves it alone |
//! | `AttachFace` | Byte | the side a shulker's holder is on (0 down, 1 up, 2 north, 3 south, 4 west, 5 east) |
//! | `OwnerNew`, `OwnerID` | Long, Long | of a pearl: who threw it, by the player's unique id ([`crate::entity::projectile::pearl`]) |
//! | `PortalCooldown` | Int | ticks until a portal takes it again, for one that came through |
//! | `DimensionId` | Int | the dimension it is in. Our name: a chunk of the one it left may still list it after a crash, and then leaves it alone |
//!
//! The record of a boat, a minecart, an end crystal or a shulker keeps every
//! other tag it was loaded with ([`save::KeptTags`]), such as a command block
//! minecart's `Command`: BDS writes them, and this server does not act on them
//! yet.
//!
//! Restoring spawns the mob without its lifecycle event, replays the saved
//! groups (so a baby stays a baby and an adult keeps its adult components)
//! and then applies the saved runtime state.
//!
//! Chunk bookkeeping: each chunk's [`ChunkActorStore`] remembers which actor
//! IDs storage lists for it. A save writes the mobs now in the chunk and
//! drops every other ID from the list. The record of a dropped actor is
//! deleted only when this server saw the actor die or despawn
//! ([`ActorIds`]). Not being in the world is no proof of that: the actor may
//! have walked into another chunk and been unloaded with it, and that chunk's
//! list names the same record.

#[cfg(test)]
mod bds_zombie;
mod bucketed;
mod copied;
mod load;
mod save;

use std::collections::{HashMap, HashSet};

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;

pub(crate) use bucketed::{bucket_record, release_bucketed, release_housed, whole_record};
pub(crate) use copied::{copy_record, spawn_copy};
use load::restore_stored;
pub use load::{ActorDecodeError, RestoreError, restore_mob};
use save::encode_mob;

use crate::entity::components::Position;
use crate::entity::dragon::Dragon;
use crate::entity::mob::MobKind;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{MobEquipment, PendingEquip};
use crate::entity::mob::leash::knot::LeashKnot;
use crate::entity::mob::state::Dead;
use crate::entity::painting::{self, Painting};
use crate::entity::projectile::pearl::Pearl;
use crate::storage::{ChunkColumn, StoredActor};
use crate::world::ChunkPos;
use crate::world::ecs::{
    ChunkActorStore, ChunkData, ChunkManager, ChunkPosition, ChunkStateFlags, PendingActorRestore,
    SaveInFlight,
};

pub(super) const HEALTH_ATTRIBUTE: &str = "minecraft:health";
pub(super) const KNOCKBACK_RESISTANCE_ATTRIBUTE: &str = "minecraft:knockback_resistance";
pub(super) const FOLLOW_RANGE_ATTRIBUTE: &str = "minecraft:follow_range";
/// The attribute modifier a zombie's random knockback resistance is saved
/// as, with the modifier id BDS 1.26.51 writes for it (the same for every
/// zombie, and for its follow-range bonus:
/// `testdata/bds-1.26.51-zombie-reload.json`).
pub(super) const SPAWN_BONUS_MODIFIER: &str = "RandomSpawnBonus";
/// The dimension of a stored actor, and the ticks until a portal takes it.
pub(super) const DIMENSION: &str = "DimensionId";
pub(super) const PORTAL_COOLDOWN: &str = "PortalCooldown";
pub(super) const TIMER_REMAINING: &str = "TimerRemaining";
pub(super) const TIMER_SPAN: &str = "TimerSpan";
pub(super) const TIMER_FIRED: &str = "HasExecuted";
pub(super) const SPAWN_BONUS_UUID: (i64, i64) =
    (-4_391_065_492_226_947_424, -5_445_178_238_703_144_195);

/// The mob's actor unique ID in storage (`UniqueID`). Assigned when the mob
/// is first saved and kept across saves and restarts. Sparse-set storage, so
/// the late insert does not move the mob's other components.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet", on_insert = unique_id_inserted, on_replace = unique_id_replaced)]
pub struct MobUniqueId(pub i64);

/// The mob is being restored from storage ([`restore_mob`]): component
/// kinds that roll state when they are added (the gear table, the pickup
/// chance) leave it to the saved record. Inserted by `spawn_mob` for
/// [`crate::entity::mob::SpawnCause::Loaded`] and removed when the restore
/// finishes or fails.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Restoring;

/// The mob or knot gave or took something since it was last copied: an item, or
/// itself in place of one. Its chunk then counts as changed
/// ([`Unsaved::Edited`]), so that a save copies it in the same tick as the
/// players. Otherwise a crash could leave the item on both sides, or on none.
/// Set by [`mark_exchanged`], and by [`note_exchanges`] for what a mob holds,
/// wears and carries.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Exchanged;

/// `mob` gave or took something (see [`Exchanged`]).
pub fn mark_exchanged(world: &mut World, mob: Entity) {
    if let Ok(mut mob) = world.get_entity_mut(mob) {
        mob.insert(Exchanged);
    }
}

/// Marks the mobs whose items changed since the last call ([`Exchanged`]). What
/// a mob spawns or loads with is no exchange.
pub fn note_exchanges(world: &mut World) {
    type ItemsChanged = Or<(
        Changed<MobEquipment>,
        Changed<MobInventory>,
        Changed<PendingEquip>,
    )>;
    fn mark(
        mobs: Query<(Entity, Ref<MobKind>), (ItemsChanged, Without<Exchanged>)>,
        mut commands: Commands,
    ) {
        for (mob, kind) in &mobs {
            if !kind.is_added() {
                commands.entity(mob).insert(Exchanged);
            }
        }
    }
    if let Err(error) = world.run_system_cached(mark) {
        tracing::error!(?error, "the mobs' exchanges are not noted");
    }
}

/// The actors a chunk is saved with. Of projectiles only pearls are: the flight
/// state of the others (owner, ticks in flight) has no saved form here, so they
/// stay in memory, frozen until their chunk loads again.
type Savable = (
    Or<(With<MobKind>, With<LeashKnot>, With<Painting>)>,
    Or<(Without<crate::entity::components::Projectile>, With<Pearl>)>,
);

/// What became of the actors with a unique ID.
#[derive(Resource, Debug, Default)]
pub struct ActorIds {
    /// In the world now, so an actor listed by two chunks' stored actor lists
    /// is restored once.
    live: HashSet<i64>,
    /// Killed or despawned: the only actors whose records a save deletes. An
    /// actor that left the world with its chunk ([`unload_mob`]) is in
    /// neither set.
    gone: HashSet<i64>,
    /// [`Self::gone`] is pruned when it reaches this size (0: not set yet).
    prune_at: usize,
}

/// The fewest dead actors remembered before the ones no loaded chunk lists
/// any more are forgotten.
const MIN_PRUNE: usize = 1024;

impl ActorIds {
    /// Forgets the dead actors that `listed`, the stored lists of all loaded
    /// chunks, no longer name, once enough of them piled up.
    fn prune<'a>(&mut self, listed: impl Iterator<Item = &'a ChunkActorStore>) {
        if self.gone.len() < self.prune_at.max(MIN_PRUNE) {
            return;
        }
        let gone = std::mem::take(&mut self.gone);
        self.gone = listed
            .flat_map(|store| &store.stored)
            .copied()
            .filter(|id| gone.contains(id))
            .collect();
        self.prune_at = self.gone.len() * 2;
    }
}

fn unique_id_inserted(mut world: DeferredWorld<'_>, context: HookContext) {
    let Some(id) = world.get::<MobUniqueId>(context.entity).map(|id| id.0) else {
        return;
    };
    if let Some(mut ids) = world.get_resource_mut::<ActorIds>() {
        ids.live.insert(id);
        ids.gone.remove(&id);
    }
}

fn unique_id_replaced(mut world: DeferredWorld<'_>, context: HookContext) {
    let Some(id) = world.get::<MobUniqueId>(context.entity).map(|id| id.0) else {
        return;
    };
    // Unless `unload_mob` took it out, a mob that leaves the world is gone.
    if let Some(mut ids) = world.get_resource_mut::<ActorIds>()
        && ids.live.remove(&id)
    {
        ids.gone.insert(id);
    }
}

/// Takes `mob` out of the world together with its chunk, whose stored column
/// it lives on in. Every other way out of the world is the actor's end, and
/// so it is for a mob that was already dying.
pub fn unload_mob(world: &mut World, mob: Entity) {
    if !gone_with_its_death(world, mob)
        && let Some(id) = world.get::<MobUniqueId>(mob).map(|id| id.0)
        && let Some(mut ids) = world.get_resource_mut::<ActorIds>()
    {
        ids.live.remove(&id);
    }
    world.despawn(mob);
}

/// Whether `mob` is dying and not saved any more. A dragon is until its death is
/// over: it pays only then.
fn gone_with_its_death(world: &World, mob: Entity) -> bool {
    world.get::<Dead>(mob).is_some() && world.get::<Dragon>(mob).is_none()
}

/// The record of `mob`, which leaves for another dimension, and its unique ID,
/// which is free from now on: the mob restored from the record takes it
/// ([`restore_mob`]), or `mob` gets it back ([`give_back_id`]).
pub(crate) fn take_record(world: &mut World, mob: Entity) -> (i64, Vec<u8>) {
    let id = unique_id(world, mob);
    let record = encode_mob(world, mob, id);
    if let Some(mut ids) = world.get_resource_mut::<ActorIds>() {
        ids.live.remove(&id);
    }
    world.entity_mut(mob).remove::<MobUniqueId>();
    (id, record)
}

/// `mob` stays after [`take_record`].
pub(crate) fn give_back_id(world: &mut World, mob: Entity, id: i64) {
    world.entity_mut(mob).insert(MobUniqueId(id));
}

/// The actor `id`, stood where `was` still is, lives in another dimension now.
/// If storage lists it for its chunk here, that chunk counts as changed, so
/// that a save writes both sides in one pass.
pub(crate) fn left_dimension(world: &mut World, was: Entity, id: i64) {
    let Some((x, z)) = world.get::<Position>(was).map(chunk_at) else {
        return;
    };
    let chunk = world
        .get_resource::<ChunkManager>()
        .and_then(|manager| manager.get_by_coords(x, z));
    if let Some(chunk) = chunk
        && world
            .get::<ChunkActorStore>(chunk)
            .is_some_and(|store| store.stored.contains(&id))
        && let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk)
    {
        flags.mark_dirty();
    }
}

/// The mob's unique ID, assigning a fresh one on first use. IDs are drawn
/// from the operating system's randomness (not the seeded gameplay RNG), so
/// they do not collide with actors stored in other, unloaded chunks.
pub(crate) fn unique_id(world: &mut World, mob: Entity) -> i64 {
    if let Some(id) = world.get::<MobUniqueId>(mob) {
        return id.0;
    }
    let id = fresh_unique_id(world);
    world.entity_mut(mob).insert(MobUniqueId(id));
    id
}

/// A unique ID no loaded mob has.
fn fresh_unique_id(world: &mut World) -> i64 {
    world.init_resource::<ActorIds>();
    loop {
        let id: i64 = rand::random();
        // -1 is the invalid actor ID.
        if id != -1 && id != 0 && !world.resource::<ActorIds>().live.contains(&id) {
            return id;
        }
    }
}

/// Gives every mob a save would store its unique ID now, for level data that
/// is written before the chunks: scores are stored under these IDs.
pub fn assign_unique_ids(world: &mut World) {
    let mut mobs = world.query_filtered::<Entity, (Savable, Without<MobUniqueId>)>();
    let mobs: Vec<Entity> = mobs.iter(world).collect();
    for mob in mobs {
        unique_id(world, mob);
    }
}

/// The NBT a save writes for `mob` (tests).
#[cfg(test)]
pub(crate) fn encode_for_tests(world: &mut World, mob: Entity) -> Vec<u8> {
    let id = unique_id(world, mob);
    encode_mob(world, mob, id)
}

/// Restore the stored actors waiting on `chunk`. Actors this server does not
/// run are kept in the chunk's [`ChunkActorStore`] and written back unchanged.
pub fn restore_actors_of_chunk(world: &mut World, chunk: Entity) {
    let Some(PendingActorRestore(actors)) = world.entity_mut(chunk).take::<PendingActorRestore>()
    else {
        return;
    };
    let mut foreign = Vec::new();
    for actor in actors {
        // An old copy, read before the save that deletes it.
        if world
            .get_resource::<ActorIds>()
            .is_some_and(|ids| ids.gone.contains(&actor.unique_id))
        {
            tracing::debug!(unique_id = actor.unique_id, "Stored actor is dead");
            continue;
        }
        match restore_stored(world, &actor.nbt) {
            Ok(_) => {}
            Err(RestoreError::Elsewhere(id)) => {
                tracing::debug!(unique_id = id, "Stored actor went to another dimension");
            }
            Err(RestoreError::AlreadyLoaded(id)) => {
                tracing::debug!(unique_id = id, "Stored actor is already loaded");
            }
            Err(RestoreError::Decode(error)) => {
                tracing::warn!(
                    unique_id = actor.unique_id,
                    %error,
                    "Keeping a stored actor this server cannot run"
                );
                foreign.push(actor);
            }
        }
    }
    if !foreign.is_empty()
        && let Some(mut store) = world.get_mut::<ChunkActorStore>(chunk)
    {
        store.foreign.extend(foreign);
    }
}

/// Why a loaded chunk has something to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsaved {
    /// It changed since it was last written, an actor stored with it died, or
    /// one in it exchanged something ([`Exchanged`]).
    Edited,
    /// Mobs stand in it or storage lists actors for it. Only a copy tells
    /// whether they changed.
    Actors,
    /// The generator made it, and nothing else happened to it.
    Untouched,
}

/// The loaded chunks a save has something to write for. The others can leave
/// the world without a write.
pub fn unsaved_chunks(world: &mut World) -> Vec<(Entity, Unsaved)> {
    let mut actors = world.query_filtered::<(&Position, Has<Exchanged>), Savable>();
    let mut dying = world.query_filtered::<&MobUniqueId, (With<Dead>, Without<Dragon>)>();
    let mut chunks = world.query::<(
        Entity,
        &ChunkPosition,
        &ChunkStateFlags,
        Option<&ChunkActorStore>,
    )>();
    // The chunks actors are in, and whether one of them exchanged something.
    let mut occupied = HashMap::new();
    for (position, exchanged) in actors.iter(world) {
        *occupied.entry(chunk_at(position)).or_insert(false) |= exchanged;
    }
    // What an actor that died dropped may be with a player already.
    let dying: HashSet<i64> = dying.iter(world).map(|id| id.0).collect();
    let ids = world.get_resource::<ActorIds>();
    let died = |id: &i64| dying.contains(id) || ids.is_some_and(|ids| ids.gone.contains(id));
    chunks
        .iter(world)
        .filter_map(|(chunk, pos, flags, store)| {
            let inside = occupied.get(&pos.as_tuple());
            let unsaved = if flags.is_dirty() && !flags.is_untouched()
                || inside == Some(&true)
                || store.is_some_and(|store| store.stored.iter().any(died))
            {
                Unsaved::Edited
            } else if inside.is_some() || store.is_some_and(|store| !store.is_empty()) {
                Unsaved::Actors
            } else if flags.is_dirty() {
                Unsaved::Untouched
            } else {
                return None;
            };
            Some((chunk, unsaved))
        })
        .collect()
}

/// The chunk `position` is in.
pub(crate) fn chunk_at(position: &Position) -> (i32, i32) {
    (
        (position.0.x.floor() as i32) >> 4,
        (position.0.z.floor() as i32) >> 4,
    )
}

/// The chunks holding a mob whose copy is being written with the chunk it was
/// in before ([`SaveInFlight`]). They are written only after that, or the
/// older copy of the mob's record could land last.
pub fn chunks_awaiting_mob_writes(world: &mut World) -> HashSet<(i32, i32)> {
    let mut mobs = world.query_filtered::<&Position, (With<MobKind>, With<SaveInFlight>)>();
    mobs.iter(world).map(chunk_at).collect()
}

/// A chunk prepared for saving.
pub struct ChunkSnapshot {
    pub chunk: Entity,
    pub pos: ChunkPos,
    /// The column to write, or `None` when storage is already up to date
    /// (clean terrain, no mobs, no actors stored before).
    pub column: Option<ChunkColumn>,
    /// Every mob whose feet are in the chunk, dying ones included (those are
    /// not written).
    pub mobs: Vec<Entity>,
}

/// Prepare `chunks` for saving: the mobs standing in each, encoded, plus the
/// chunk's stored actors that are not in the world: the ones this server does
/// not run and the ones still to be restored. With `take_terrain` (unloading)
/// the block data is moved out of the chunk instead of copied.
pub fn snapshot_chunks(
    world: &mut World,
    chunks: &[Entity],
    take_terrain: bool,
) -> Vec<ChunkSnapshot> {
    let mut index = HashMap::with_capacity(chunks.len());
    for (slot, &chunk) in chunks.iter().enumerate() {
        if let Some(pos) = world.get::<ChunkPosition>(chunk) {
            index.insert((pos.x, pos.z), slot);
        }
    }
    world.init_resource::<ActorIds>();
    world.resource_scope(|world, mut ids: Mut<ActorIds>| {
        // The set has the dead of every dimension.
        let listed = crate::dimension::worlds(world).flat_map(|world| {
            let stores = world.try_query::<&ChunkActorStore>();
            stores.map_or_else(Vec::new, |mut stores| stores.iter(world).collect())
        });
        ids.prune(listed);
    });
    let mut mobs_by_chunk = vec![Vec::new(); chunks.len()];
    let mut dying = HashSet::new();
    let mut mobs = world.query_filtered::<(
        Entity,
        &Position,
        Has<Dead>,
        Has<Dragon>,
        Option<&MobUniqueId>,
    ), Savable>();
    for (mob, position, dead, dragon, id) in mobs.iter(world) {
        if dead
            && !dragon
            && let Some(id) = id
        {
            dying.insert(id.0);
        }
        if let Some(&slot) = index.get(&chunk_at(position)) {
            mobs_by_chunk[slot].push(mob);
        }
    }

    let mut snapshots = Vec::with_capacity(chunks.len());
    for (&chunk, mobs) in chunks.iter().zip(mobs_by_chunk) {
        let Some(pos) = world
            .get::<ChunkPosition>(chunk)
            .map(ChunkPosition::to_chunk_pos)
        else {
            continue;
        };
        let mut actors = Vec::with_capacity(mobs.len());
        for &mob in &mobs {
            if gone_with_its_death(world, mob) {
                continue;
            }
            let unique_id = unique_id(world, mob);
            let nbt = if world.get::<LeashKnot>(mob).is_some() {
                super::leash::knot::encode(world, mob, unique_id)
            } else if world.get::<Painting>(mob).is_some() {
                painting::encode(world, mob, unique_id)
            } else {
                encode_mob(world, mob, unique_id)
            };
            actors.push(StoredActor { unique_id, nbt });
        }
        let (stored, dirty) = {
            let ids = world.resource::<ActorIds>();
            if let Some(pending) = world.get::<PendingActorRestore>(chunk) {
                let elsewhere = |id: &i64| ids.live.contains(id) || ids.gone.contains(id);
                let waiting = pending.0.iter();
                actors.extend(waiting.filter(|a| !elsewhere(&a.unique_id)).cloned());
            }
            let store = world.get::<ChunkActorStore>(chunk);
            if let Some(store) = store {
                actors.extend(store.foreign.iter().cloned());
            }
            (
                store.map(|store| store.stored.clone()).unwrap_or_default(),
                world
                    .get::<ChunkStateFlags>(chunk)
                    .is_some_and(ChunkStateFlags::is_dirty),
            )
        };
        let column = if dirty || !actors.is_empty() || !stored.is_empty() {
            let terrain = if take_terrain {
                world
                    .entity_mut(chunk)
                    .take::<ChunkData>()
                    .map(|data| data.inner)
            } else {
                world.get::<ChunkData>(chunk).map(|data| data.inner.clone())
            };
            terrain.map(|chunk| {
                let gone = &world.resource::<ActorIds>().gone;
                let removed_actors = stored
                    .into_iter()
                    .filter(|id| gone.contains(id) || dying.contains(id))
                    .collect();
                ChunkColumn {
                    chunk,
                    actors,
                    removed_actors,
                }
            })
        } else {
            None
        };
        snapshots.push(ChunkSnapshot {
            chunk,
            pos,
            column,
            mobs,
        });
    }
    snapshots
}

/// Record that `snapshot` was written: storage now lists exactly its actors
/// and the terrain is clean.
pub fn mark_saved(world: &mut World, snapshot: &ChunkSnapshot) {
    let Some(column) = &snapshot.column else {
        return;
    };
    let Ok(mut chunk) = world.get_entity_mut(snapshot.chunk) else {
        return;
    };
    if let Some(mut store) = chunk.get_mut::<ChunkActorStore>() {
        store.stored.clear();
        store
            .stored
            .extend(column.actors.iter().map(|actor| actor.unique_id));
    }
    if let Some(mut flags) = chunk.get_mut::<ChunkStateFlags>() {
        flags.clear_dirty();
    }
    for &mob in &snapshot.mobs {
        if let Ok(mut mob) = world.get_entity_mut(mob) {
            mob.remove::<Exchanged>();
        }
    }
}

#[cfg(test)]
mod tests;
