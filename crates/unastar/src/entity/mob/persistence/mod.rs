//! Saving mobs and loose actors (dropped items, experience orbs, falling
//! blocks and projectiles: [`loose`]) with their chunk and restoring them when
//! the chunk loads.
//!
//! A mob is stored as Bedrock actor NBT (a rooted little-endian compound) in
//! the chunk its feet are in:
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `identifier` | String | actor identifier |
//! | `UniqueID` | Long | unique ID, stable across saves ([`MobUniqueId`]); the record's key comes of it (`storage::keys::actor_key`). BDS writes the bytes of the key into the record too, as a string that is no text: they are left out as it is read (`item::nbt::without_storage_keys`) |
//! | `Pos` | List of 3 Float | feet position |
//! | `Rotation` | List of 2 Float | body yaw, pitch (degrees) |
//! | `Motion` | List of 3 Float | velocity, blocks per tick |
//! | `OnGround` | Byte | |
//! | `definitions` | List of String | `+<identifier>`, then every component group added (`+group`) or removed (`-group`) in order of its latest change |
//! | `Attributes` | List of Compound | every attribute the mob has ([`attributes`]). Read back are its health, the bonuses it rolled, what is left of an Absorption, and the speed and jump it drew ([`super::mounts::stats`]); the others follow from its definition |
//! | `NaturalSpawn`, `Surface` | Byte | it appeared by itself, and on the surface ([`crate::entity::spawning`]) |
//! | `OwnerNew` | Long | the `UniqueID` of the player it belongs to, -1 for nobody ([`super::life::pets`]) |
//! | `properties` | Compound | actor properties by name; enums by value name |
//! | `Air` | Short | the ticks of air it has left, of one with `minecraft:breathable`; at most what its definition gives it, and at least where it is hurt |
//! | `Persistent` | Byte | it never despawns by itself; left out otherwise |
//! | `InLove` | Int | remaining love ticks, when in love |
//! | `BreedCooldown` | Int | remaining breed-cooldown ticks, when cooling down |
//! | `Age` | Int | baby age: negative ticks until grown, when growing |
//! | `GrowthPaused` | Byte | baby growth paused |
//! | `entries` | List of Compound | `minecraft:spawn_entity` timers by rule: `SpawnTimer` (Int, ticks until the rule fires, 0 = roll a new wait) and `StopSpawning` (Byte, a fired single-use rule) |
//! | `HasExecuted` | Byte | `minecraft:timer`: it fired already (listed for timers on minecraft.wiki) |
//! | `TimeStamp` | Long | `minecraft:timer`: the tick of the world it runs out in. It goes on while the mob is stored. `TimerRemaining` and `TimerSpan` (Int), ours from before, are still read |
//! | `UnastarTransformation` | Int | ticks until it turns into something else (a cure, a zombie under water), once that began |
//! | `Mainhand`, `Offhand` | List of 1 item Compound | held items ([`crate::entity::mob::gear::persist`]: `Name`, `Count`, `Damage`, `WasPickedUp`, optional `tag`) |
//! | `Armor` | List of 4 item Compounds | head, chest, legs, feet |
//! | `SlotDropChances` | List of Compound | authored drop chances: `Slot` (String: `mainhand`, `offhand`, `head`, `chest`, `legs`, `feet`) and `DropChance` (Float) |
//! | `ChestItems`, `InventoryVersion` | List of item Compounds, String | what the mob carries (`minecraft:inventory`): each slot's item with its `Slot` (Byte) |
//! | `Nuisances` | List of Compound | who a warden is angry at, `ActorId` (Long), `Anger` (Int) and `Priority` (Byte, 0 for a player and 1 for a mob) ([`crate::entity::mob::life::suspicion`]) |
//! | `AllayDuplicationCooldown` | Long | ticks until the allay can be duplicated again, when it waits ([`crate::entity::mob::life::allay`]) |
//! | `PendingEquip` | List of 1 item Compound | an item it took and has not put on yet. Our name, as the next one: neither is in the public description of BDS's records |
//! | `OwesTrade` | Byte | it kept a player's currency and has not paid for it yet |
//! | `canPickupItems`, `hasSetCanPickupItems` | Byte | the `pickup_based_on_chance` roll, once made |
//! | `Pose` | Compound | an armor stand's ([`super::armor_stand`]): `PoseIndex` (Int, 0 to 12) and `LastSignal` (Int, the redstone signal it last saw) |
//! | `LinksTag` | List of Compound | mob riders ([`crate::entity::riding::persist`]): `entityID` (Long, the rider's `UniqueID`) and `linkID` (Int, its place) |
//! | `CustomName` | String | the name a name tag or a command gave the mob, when named |
//! | `CustomNameVisible` | Byte | the name shows from afar (`minecraft:nameable` `always_show`), with `CustomName` |
//! | `ActiveEffects` | List of Compound | the effects on it (`effects`) |
//! | `Sheared` | Byte | it is shorn |
//! | `Size` | Byte | how big a slime, magma cube or sulfur cube is, its `Variant` again: BDS goes by this one |
//! | `LeasherID` | Long | the `UniqueID` of the holder of the lead it is on ([`super::leash`]), when leashed |
//! | `HomePos`, `HomeDimensionId` | List of 3 Float, Int | where the mob belongs (`minecraft:home`, [`super::life::home`]), when it has a home |
//! | `Invul`, `AirAttack` | Int, Byte | a wither's ticks left to grow, and whether it is not armoured yet ([`super::boss::wither`]) |
//! | `UnastarFalls`, `UnastarLies`, `UnastarSkullGap` | Byte, Int, Int | of ours: a wither crashes, the ticks it still lies there, and those between its skulls ([`super::boss::wither`]) |
//! | `Temper` | Int | how near a wild mount is to being tamed ([`super::mounts::temper`]) |
//! | `RawtextName`, `InteractiveText`, `Actions`, `Variant`, `PlayerSceneMapping` | | what an NPC is called, says, runs and looks like ([`super::npc`]) |
//! | `Dead`, `DeathTime` | Byte, Short | an ender dragon or a wither is dying, for so many ticks ([`crate::entity::dragon`], [`crate::entity::mob::boss::wither`]); no other mob is saved dead |
//! | `ShowBottom` | Byte | the foot of an end crystal shows |
//! | `Tags` | List of String | the `/tag` tags in the order they were added, when any |
//! | `Offers`, `TradeTier`, `TradeExperience`, ... | | a trader's offers and level ([`crate::entity::mob::trade::record`]) |
//! | `OwnerNew` | Long | of a vex the `UniqueID` of the evoker that summoned it ([`crate::entity::mob::ai::spell`]); `UnastarSummoner` of other summoned mobs |
//! | `UnastarBed`, `UnastarJobSite`, `UnastarBell` | List of Int | a villager's claims ([`crate::entity::mob::village::record`]) |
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

mod attributes;
#[cfg(test)]
pub(in crate::entity::mob) mod bds_zombie;
mod bucketed;
mod copied;
pub(crate) mod effects;
mod load;
pub mod loose;
mod save;

use std::collections::{HashMap, HashSet};

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::tag;

pub(crate) use bucketed::{bucket_record, release_bucketed, release_housed, whole_record};
pub(crate) use copied::{copy_record, spawn_copy};
use load::restore_stored;
pub use load::{ActorDecodeError, RestoreError, restore_mob};
use loose::kept::{self, Ages};
use save::encode_mob;

use crate::entity::components::{DroppedItem, FallingBlock, ItemEntityStack, Position, Projectile};
use crate::entity::dragon::Dragon;
use crate::entity::mob::MobKind;
use crate::entity::mob::boss::wither::Fading;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{MobEquipment, PendingEquip};
use crate::entity::mob::leash::knot::LeashKnot;
use crate::entity::mob::state::Dead;
use crate::entity::mob::village::saved::SavedVillages;
use crate::entity::painting::{self, Painting};
use crate::entity::vehicle::VehicleClass;
use crate::entity::xp_orb::XpOrb;
use crate::server::game::item_use::fishing::FishingHook;
use crate::server::game::waits::{self, StoredWaits, Unused, Waits};
use crate::storage::{ChunkColumn, StoredActor};
use crate::world::ChunkPos;
use crate::world::ecs::{
    ChunkActorStore, ChunkData, ChunkManager, ChunkPosition, ChunkStateFlags, PendingActorRestore,
    SaveInFlight,
};

pub(super) const HEALTH_ATTRIBUTE: &str = "minecraft:health";
pub(super) const ABSORPTION_ATTRIBUTE: &str = "minecraft:absorption";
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
pub(super) const TIMER_AT: &str = "TimeStamp";
/// What this server wrote in place of [`TIMER_AT`] before.
pub(super) const TIMER_REMAINING: &str = "TimerRemaining";
const TRANSFORMATION: &str = "UnastarTransformation";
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

/// The actor gave or took something since it was last copied: an item, or
/// itself in place of one. So did a loose actor that was never copied: it was in
/// an inventory, a block or a mob before. Its chunk then counts as changed
/// ([`Unsaved::Exchanged`]), so that a save copies it in the same tick as the
/// players. Otherwise a crash could leave the item on both sides, or on none.
/// Set by [`mark_exchanged`], and by [`note_exchanges`] for what a mob holds,
/// wears and carries and for loose actors.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Exchanged;

/// `mob` gave or took something (see [`Exchanged`]).
pub fn mark_exchanged(world: &mut World, mob: Entity) {
    if let Ok(mut mob) = world.get_entity_mut(mob) {
        mob.insert(Exchanged);
    }
}

/// Marks the mobs whose items changed since the last call, new loose actors, and
/// saved items of which some were taken or added ([`Exchanged`]). What a mob
/// spawns with and what an actor loads with is no exchange.
pub fn note_exchanges(world: &mut World) {
    type ItemsChanged = Or<(
        Changed<MobEquipment>,
        Changed<MobInventory>,
        Changed<PendingEquip>,
    )>;
    type New = (Loose, Without<MobUniqueId>, Without<Exchanged>);
    type StackChanged = (
        Changed<ItemEntityStack>,
        With<MobUniqueId>,
        Without<Exchanged>,
    );
    fn mark(
        mobs: Query<(Entity, Ref<MobKind>), (ItemsChanged, Without<Exchanged>)>,
        new: Query<Entity, New>,
        stacks: Query<(Entity, Ref<ItemEntityStack>), StackChanged>,
        mut commands: Commands,
    ) {
        for actor in &new {
            commands.entity(actor).insert(Exchanged);
        }
        for (item, stack) in &stacks {
            // A player may take some of a stack in the tick it loads in.
            if stack.last_changed() != stack.added() {
                commands.entity(item).insert(Exchanged);
            }
        }
        for (mob, kind) in &mobs {
            if !kind.is_added() {
                commands.entity(mob).insert(Exchanged);
            }
        }
    }
    if let Err(error) = world.run_system_cached(mark) {
        tracing::error!(?error, "the actors' exchanges are not noted");
    }
}

/// The actors that are in the world only for a while.
type Loose = Or<(
    With<DroppedItem>,
    With<XpOrb>,
    With<FallingBlock>,
    With<Projectile>,
)>;

/// The actors a chunk is saved with. A fishing hook goes with its line.
type Savable = (
    Or<(
        With<MobKind>,
        With<LeashKnot>,
        With<Painting>,
        With<DroppedItem>,
        With<XpOrb>,
        With<FallingBlock>,
    )>,
    Without<FishingHook>,
);

/// Ours, in the records of vehicles this server writes: their `Pos` is [`above_feet`].
const AT_ORIGIN: &str = "UnastarAtOrigin";

/// Whether `Pos` in the record of a vehicle is [`above_feet`]. Until 2026-12-25 this
/// server saved the feet, also of a vehicle of BDS, whose `FallDistance` it kept; it wrote
/// `Persistent` into every record, which BDS never does for a vehicle (37 records).
fn saved_at_origin(record: &tag::Compound) -> bool {
    let has = |name: &str| record.0.contains_key(name);
    has(AT_ORIGIN) || has("FallDistance") && !has("Persistent")
}

/// How far above the feet of the actor `identifier` the `Pos` of its record is: BDS
/// 1.26.51 saves a boat and a minecart where it tells clients they are.
fn above_feet(identifier: &str) -> f64 {
    ActorType::from_name(identifier)
        .and_then(VehicleClass::of)
        .map_or(0.0, VehicleClass::network_y_offset)
}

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
    /// Have a record that no stored list names: their chunk was written after they left it
    /// for another. The write of that one lists them again; if they die first, any write
    /// deletes the record. Changed by finished writes only ([`ListsWritten`]).
    unlisted: HashSet<i64>,
    /// [`Self::gone`] is pruned when it reaches this size (0: not set yet).
    prune_at: usize,
}

/// The fewest dead actors remembered before the ones no loaded chunk lists
/// any more are forgotten.
const MIN_PRUNE: usize = 1024;

impl ActorIds {
    /// Forgets the dead actors that `listed`, the stored lists of all loaded
    /// chunks, no longer name, once enough of them piled up.
    /// An actor may also have died while its first copy is being written, which
    /// storage will list.
    fn prune<'a>(&mut self, listed: impl Iterator<Item = &'a ChunkActorStore>) {
        if self.gone.len() < self.prune_at.max(MIN_PRUNE) {
            return;
        }
        let gone = std::mem::take(&mut self.gone);
        self.gone = listed
            .flat_map(|store| store.stored.iter().chain(&store.writing))
            .chain(&self.unlisted)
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
        // One that comes from storage came by a list.
        ids.unlisted.remove(&id);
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
        // Also one that died before it was a member of any village.
        if let Some(mut villages) = world.get_resource_mut::<SavedVillages>() {
            villages.forget(id);
        }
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

/// Whether `mob` is dying and not saved any more. A dragon and a wither are until their
/// death is over: they pay only then.
fn gone_with_its_death(world: &World, mob: Entity) -> bool {
    world.get::<Dead>(mob).is_some()
        && world.get::<Dragon>(mob).is_none()
        && world.get::<Fading>(mob).is_none()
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
    if let Some(mut villages) = world.get_resource_mut::<SavedVillages>() {
        villages.forget(id);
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

/// Whether the actor `id` is in this world now.
pub(in crate::entity::mob) fn is_loaded(world: &World, id: i64) -> bool {
    world
        .get_resource::<ActorIds>()
        .is_some_and(|ids| ids.live.contains(&id))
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

/// The NBT a save writes for the mob or loose actor `mob` (tests).
#[cfg(test)]
pub(crate) fn encode_for_tests(world: &mut World, mob: Entity) -> Vec<u8> {
    let id = unique_id(world, mob);
    encode_actor(world, mob, id, Ages::Fresh).expect("a saved actor")
}

/// Restore all stored actors waiting on `chunk` ([`restore_some_actors`]).
pub fn restore_actors_of_chunk(world: &mut World, chunk: Entity) {
    restore_some_actors(world, chunk, usize::MAX);
}

/// Restore at most `most` of the stored actors waiting on `chunk`, in stored
/// order; the others wait on. Actors this server does not run, and records it
/// cannot read, are kept in the chunk's [`ChunkActorStore`] and written back
/// unchanged.
pub fn restore_some_actors(world: &mut World, chunk: Entity, most: usize) {
    let Some(PendingActorRestore(mut actors)) =
        world.entity_mut(chunk).take::<PendingActorRestore>()
    else {
        return;
    };
    if actors.len() > most {
        let later = actors.split_off(most);
        world.entity_mut(chunk).insert(PendingActorRestore(later));
    }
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
    /// Something in it may have come from a player or gone to one since it was
    /// last written: a block or container changed that does not change by
    /// itself, an actor stored with it died, or one in it exchanged something
    /// ([`Exchanged`]). It is written in one tick with the players.
    Exchanged,
    /// It only changed by itself since it was last written: something grew,
    /// flowed or burned.
    Edited,
    /// Mobs stand in it or storage lists actors for it. Only a copy tells
    /// whether they changed.
    Actors,
    /// Nothing but time passed for what waits in it (`waits::StoredWaits`): written
    /// when the server stops and when it unloads, not by a pass of the autosave.
    Waiting,
    /// The generator made it, and nothing else happened to it.
    Untouched,
}

/// The loaded chunks a save has something to write for. The others can leave
/// the world without a write.
pub(crate) fn unsaved_chunks(world: &mut World, waits: &Waits) -> Vec<(Entity, Unsaved)> {
    let occupied = occupied_chunks(world);
    let mut dying =
        world.query_filtered::<&MobUniqueId, (With<Dead>, Without<Dragon>, Without<Fading>)>();
    let mut chunks = world.query::<(
        Entity,
        &ChunkPosition,
        &ChunkStateFlags,
        Option<&ChunkActorStore>,
        Has<StoredWaits>,
    )>();
    // What an actor that died dropped may be with a player already.
    let dying: HashSet<i64> = dying.iter(world).map(|id| id.0).collect();
    let ids = world.get_resource::<ActorIds>();
    let died = |id: &i64| dying.contains(id) || ids.is_some_and(|ids| ids.gone.contains(id));
    chunks
        .iter(world)
        .filter_map(|(chunk, pos, flags, store, stored_waits)| {
            let inside = occupied.get(&pos.as_tuple());
            let unsaved = if flags.is_exchanged()
                || inside == Some(&true)
                || store.is_some_and(|store| store.stored.iter().any(died))
            {
                Unsaved::Exchanged
            } else if flags.is_dirty() && !flags.is_untouched() {
                Unsaved::Edited
            } else if inside.is_some() || store.is_some_and(|store| !store.is_empty()) {
                Unsaved::Actors
            } else if flags.is_dirty() {
                Unsaved::Untouched
            } else if stored_waits
                || !flags.is_untouched()
                    && (!waits.of(pos.as_tuple()).is_empty()
                        || waits::any_events(world, pos.as_tuple()))
            {
                Unsaved::Waiting
            } else {
                return None;
            };
            Some((chunk, unsaved))
        })
        .collect()
}

/// The chunks actors are saved with, and whether one of them exchanged
/// something.
fn occupied_chunks(world: &mut World) -> HashMap<(i32, i32), bool> {
    let mut actors = world.query_filtered::<(&Position, Has<Exchanged>), Savable>();
    let chunks = world.get_resource::<ChunkManager>();
    let mut occupied = HashMap::new();
    for (position, exchanged) in actors.iter(world) {
        *occupied
            .entry(home_chunk(chunks, position))
            .or_insert(false) |= exchanged;
    }
    occupied
}

/// Which of `chunks` a save without the players would tear from them: blocks or
/// containers changed there and not by themselves, an actor in it exchanged
/// something ([`Exchanged`]), or it has the record of one that is gone, whose
/// items a player may have.
pub fn chunks_with_exchanges(world: &mut World, chunks: &[Entity]) -> Vec<Entity> {
    if chunks.is_empty() {
        return Vec::new();
    }
    let mut exchanged = world.query_filtered::<&Position, (Savable, With<Exchanged>)>();
    let manager = world.get_resource::<ChunkManager>();
    let exchanged: HashSet<(i32, i32)> = exchanged
        .iter(world)
        .map(|position| home_chunk(manager, position))
        .collect();
    let gone = world.get_resource::<ActorIds>().map(|ids| &ids.gone);
    let mut held = chunks.to_vec();
    held.retain(|&chunk| {
        let position = world.get::<ChunkPosition>(chunk);
        let changed = world
            .get::<ChunkStateFlags>(chunk)
            .is_some_and(ChunkStateFlags::is_exchanged);
        let lists_gone = || {
            let store = world.get::<ChunkActorStore>(chunk);
            store
                .zip(gone)
                .is_some_and(|(store, gone)| store.stored.iter().any(|id| gone.contains(id)))
        };
        changed
            || position.is_some_and(|position| exchanged.contains(&position.as_tuple()))
            || lists_gone()
    });
    held
}

/// The chunk `position` is in.
pub(crate) fn chunk_at(position: &Position) -> (i32, i32) {
    (
        (position.0.x.floor() as i32) >> 4,
        (position.0.z.floor() as i32) >> 4,
    )
}

/// The chunk an actor at `position` is saved with: the one it is in or, for one
/// that flew out of the loaded chunks and waits there, the nearest loaded one
/// beside it. No other would write it.
pub(crate) fn home_chunk(chunks: Option<&ChunkManager>, position: &Position) -> (i32, i32) {
    let (x, z) = chunk_at(position);
    let Some(chunks) = chunks.filter(|chunks| !chunks.contains_coords(x, z)) else {
        return (x, z);
    };
    // How far it is to the neighbours on each side.
    let away = |at: f64, chunk: i32| {
        let inside = at - f64::from(chunk) * 16.0;
        [(-1, inside), (0, 0.0), (1, 16.0 - inside)]
    };
    let mut nearest: Option<(f64, (i32, i32))> = None;
    for (dx, across_x) in away(position.0.x, x) {
        for (dz, across_z) in away(position.0.z, z) {
            let beside = (x + dx, z + dz);
            let distance = across_x.hypot(across_z);
            if chunks.contains_coords(beside.0, beside.1)
                && nearest.is_none_or(|(least, _)| distance < least)
            {
                nearest = Some((distance, beside));
            }
        }
    }
    nearest.map_or((x, z), |(_, beside)| beside)
}

/// The chunks holding an actor whose copy is being written with the chunk it was
/// in before ([`SaveInFlight`]). They are written only after that, or the
/// older copy of its record could land last.
pub fn chunks_awaiting_mob_writes(world: &mut World) -> HashSet<(i32, i32)> {
    let mut actors = world.query_filtered::<&Position, (Savable, With<SaveInFlight>)>();
    let chunks = world.get_resource::<ChunkManager>();
    actors
        .iter(world)
        .map(|position| home_chunk(chunks, position))
        .collect()
}

/// How many actors a copy of each of `chunks` has to encode: all but the items
/// and orbs whose records are kept ([`loose::kept`]).
pub fn actors_to_encode(world: &mut World, chunks: &[Entity]) -> Vec<usize> {
    let mut counts = vec![0; chunks.len()];
    each_actor(world, chunks, |world, slot, actor, id| {
        let lies =
            world.get::<ItemEntityStack>(actor).is_some() || world.get::<XpOrb>(actor).is_some();
        counts[slot] += usize::from(!lies || kept::is_missing(world, actor, id));
    });
    counts
}

/// Encodes at most `most` of the items and orbs in `chunks` that have no kept
/// record, so that the copy of a chunk full of them does not have to. Returns
/// how many it was: fewer than `most` when none is left.
pub fn encode_ahead(world: &mut World, chunks: &[Entity], most: usize) -> usize {
    let mut missing = Vec::new();
    each_actor(world, chunks, |world, _, actor, id| {
        if missing.len() < most && kept::is_missing(world, actor, id) {
            missing.push(actor);
        }
    });
    for &actor in &missing {
        let unique_id = unique_id(world, actor);
        loose::encode(world, actor, unique_id, Ages::Fresh);
    }
    missing.len()
}

/// Calls `visit` with every actor saved with one of `chunks`, the index of that
/// chunk and the actor's unique id.
fn each_actor(
    world: &mut World,
    chunks: &[Entity],
    mut visit: impl FnMut(&World, usize, Entity, Option<i64>),
) {
    let slots: HashMap<(i32, i32), usize> = chunks
        .iter()
        .enumerate()
        .filter_map(|(slot, &chunk)| Some((world.get::<ChunkPosition>(chunk)?.as_tuple(), slot)))
        .collect();
    if slots.is_empty() {
        return;
    }
    let mut actors = world.query_filtered::<(Entity, &Position, Option<&MobUniqueId>), Savable>();
    let manager = world.get_resource::<ChunkManager>();
    for (actor, position, id) in actors.iter(world) {
        if let Some(&slot) = slots.get(&home_chunk(manager, position)) {
            visit(world, slot, actor, id.map(|id| id.0));
        }
    }
}

/// A chunk prepared for saving.
pub struct ChunkSnapshot {
    pub chunk: Entity,
    pub pos: ChunkPos,
    /// The column to write, or `None` when storage is already up to date
    /// (clean terrain, no mobs, no actors stored before).
    pub column: Option<ChunkColumn>,
    /// Every mob and loose actor saved with the chunk ([`home_chunk`]), dying
    /// ones included (those are not written).
    pub mobs: Vec<Entity>,
    /// Storage has records of what waits in it, or something waits in it: time alone
    /// makes what is stored old.
    pub aged: bool,
    /// Whether `column` has such records ([`StoredWaits`]).
    pub stores_waits: bool,
}

/// `chunk` is being written, with records of waits or without.
pub(crate) fn note_waits(chunk: &mut EntityWorldMut, stores_waits: bool) {
    if stores_waits {
        chunk.insert(StoredWaits);
    } else {
        chunk.remove::<StoredWaits>();
    }
}

/// The record of `actor`; `None` for an item somebody just took.
fn encode_actor(world: &mut World, actor: Entity, unique_id: i64, ages: Ages) -> Option<Vec<u8>> {
    if world.get::<LeashKnot>(actor).is_some() {
        return Some(super::leash::knot::encode(world, actor, unique_id));
    }
    if world.get::<Painting>(actor).is_some() {
        return Some(painting::encode(world, actor, unique_id));
    }
    if world.get::<MobKind>(actor).is_none() {
        return loose::encode(world, actor, unique_id, ages);
    }
    loose::note_owner(world, actor);
    Some(encode_mob(world, actor, unique_id))
}

/// Prepare `chunks` for saving: the mobs standing in each, encoded, plus the
/// chunk's stored actors that are not in the world: the ones this server does
/// not run and the ones still to be restored. With `take_terrain` (unloading)
/// the block data is moved out of the chunk instead of copied. `waits` is what waits
/// in the dimension now.
pub(crate) fn snapshot_with(
    world: &mut World,
    chunks: &[Entity],
    take_terrain: bool,
    waits: &Waits,
) -> Vec<ChunkSnapshot> {
    snapshot(world, chunks, take_terrain, Ages::Fresh, waits)
}

/// [`snapshot_with`] of what waits now (tests).
#[cfg(test)]
pub fn snapshot_chunks(
    world: &mut World,
    chunks: &[Entity],
    take_terrain: bool,
) -> Vec<ChunkSnapshot> {
    let waits = Waits::reckon(world);
    snapshot_with(world, chunks, take_terrain, &waits)
}

/// [`snapshot_with`] of chunks that stay loaded, with the `ages` of what lies
/// there.
pub(crate) fn snapshot_in_passing(
    world: &mut World,
    chunks: &[Entity],
    ages: Ages,
    waits: &Waits,
) -> Vec<ChunkSnapshot> {
    snapshot(world, chunks, false, ages, waits)
}

fn snapshot(
    world: &mut World,
    chunks: &[Entity],
    take_terrain: bool,
    ages: Ages,
    waits: &Waits,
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
        Has<Fading>,
        Option<&MobUniqueId>,
    ), Savable>();
    let manager = world.get_resource::<ChunkManager>();
    for (mob, position, dead, dragon, fading, id) in mobs.iter(world) {
        if dead
            && !dragon
            && !fading
            && let Some(id) = id
        {
            dying.insert(id.0);
        }
        if let Some(&slot) = index.get(&home_chunk(manager, position)) {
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
            if let Some(nbt) = encode_actor(world, mob, unique_id, ages) {
                actors.push(StoredActor { unique_id, nbt });
            }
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
        let waiting = waits.of((pos.x, pos.z));
        let untouched = world
            .get::<ChunkStateFlags>(chunk)
            .is_some_and(ChunkStateFlags::is_untouched);
        let waits_here = !waiting.is_empty() || waits::any_events(world, (pos.x, pos.z));
        let aged = world.get::<StoredWaits>(chunk).is_some() || !untouched && waits_here;
        let unused = world.get::<Unused>(chunk).cloned();
        let column = if dirty || aged || !actors.is_empty() || !stored.is_empty() {
            let terrain = if take_terrain {
                world
                    .entity_mut(chunk)
                    .take::<ChunkData>()
                    .map(|data| data.inner)
            } else {
                world.get::<ChunkData>(chunk).map(|data| data.inner.clone())
            };
            terrain.map(|mut chunk| {
                waits::store_events(world, &mut chunk, (pos.x, pos.z));
                if !waiting.is_empty() || unused.is_some() {
                    waits::store(&mut chunk, waiting, unused.as_ref());
                }
                let gone = &world.resource::<ActorIds>().gone;
                let removed_actors = stored
                    .into_iter()
                    .filter(|id| gone.contains(id) || dying.contains(id))
                    .collect();
                ChunkColumn {
                    chunk,
                    actors,
                    removed_actors,
                    terrain_stored: false,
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
            aged,
            stores_waits: waits_here,
        });
    }
    let ids = world.resource::<ActorIds>();
    let mut dead: Vec<i64> = ids.unlisted.intersection(&ids.gone).copied().collect();
    if !dead.is_empty() {
        // Its own chunk deletes the record of one that is listed, together with what
        // became of its things.
        let named: HashSet<i64> = crate::dimension::worlds(world)
            .flat_map(|world| {
                let stores = world.try_query::<&ChunkActorStore>();
                stores.map_or_else(Vec::new, |mut stores| {
                    let ids =
                        |store: &ChunkActorStore| [&store.stored[..], &store.writing].concat();
                    stores.iter(world).flat_map(ids).collect()
                })
            })
            .collect();
        dead.retain(|id| !named.contains(id));
        dead.sort_unstable();
        if let Some(column) = snapshots.iter_mut().find_map(|s| s.column.as_mut()) {
            column.removed_actors.extend(dead);
        }
    }
    snapshots
}

/// How many actors have a record no list names (tests).
#[cfg(test)]
pub(crate) fn unlisted(world: &World) -> usize {
    world
        .get_resource::<ActorIds>()
        .map_or(0, |ids| ids.unlisted.len())
}

/// What the write of a chunk changes about which actors the stored lists name.
#[derive(Debug, Default)]
pub struct ListsWritten {
    listed: Vec<i64>,
    removed: Vec<i64>,
    /// Listed before, and alive elsewhere.
    left: Vec<i64>,
}

impl ListsWritten {
    /// Of the write of `column` over a chunk whose list was `stored`.
    pub(crate) fn of(stored: &[i64], column: &ChunkColumn) -> Self {
        let listed = column.actors.iter().map(|actor| actor.unique_id).collect();
        Self::from_lists(stored, listed, column.removed_actors.clone())
    }

    pub(crate) fn from_lists(stored: &[i64], listed: Vec<i64>, removed: Vec<i64>) -> Self {
        let still: HashSet<i64> = listed.iter().chain(&removed).copied().collect();
        let left = stored.iter().copied().filter(|id| !still.contains(id));
        Self {
            left: left.collect(),
            listed,
            removed,
        }
    }

    /// The write is done.
    pub(crate) fn settle(self, world: &mut World) {
        let Some(mut ids) = world.get_resource_mut::<ActorIds>() else {
            return;
        };
        for id in self.listed.iter().chain(&self.removed) {
            ids.unlisted.remove(id);
        }
        ids.unlisted.extend(self.left);
    }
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
    note_waits(&mut chunk, snapshot.stores_waits);
    let stored = chunk
        .get::<ChunkActorStore>()
        .map_or(&[][..], |store| store.stored.as_slice());
    let written = ListsWritten::of(stored, column);
    if let Some(mut store) = chunk.get_mut::<ChunkActorStore>() {
        store.stored.clear();
        store
            .stored
            .extend(column.actors.iter().map(|actor| actor.unique_id));
    }
    if let Some(mut flags) = chunk.get_mut::<ChunkStateFlags>() {
        flags.clear_dirty();
    }
    written.settle(world);
    for &mob in &snapshot.mobs {
        if let Ok(mut mob) = world.get_entity_mut(mob) {
            mob.remove::<Exchanged>();
        }
    }
}

#[cfg(test)]
mod tests;
