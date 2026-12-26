//! The saved records of loose actors: dropped items, experience orbs, falling
//! blocks and projectiles ([`projectile`]).
//!
//! They are stored with their chunk like mobs. Besides the tags every actor has
//! (`identifier`, `UniqueID`, `Pos`, `Rotation`, `Motion`, `OnGround`,
//! `definitions`, `Tags`):
//!
//! | Tag | Type | Actor | Meaning |
//! |---|---|---|---|
//! | `Pos` | List of 3 Float | item, block | where clients are told it is: 0.125 (item) or 0.49 (block) above its feet |
//! | `Age` | Short | item, orb | ticks it lay in a loaded chunk; both end at 6000 |
//! | `Health` | Short | item | 5 |
//! | `Item` | item Compound | item | the stack |
//! | `OwnerID`, `OwnerNew` | Long | item | the unique id of who threw it, -1 for nobody |
//! | `PickupDelay`, `ThrowDelay` | Int | item | what is left of its two pickup gates ([`PickupDelay`]), if they were closed when it was first saved. Our names |
//! | `experience value` | Int | orb | the points it is worth |
//! | `FallingBlock` | Compound | block | `name`, `states`, `version` |
//! | `Time` | Byte | block | ticks it fell, at most 127 |
//! | `FallStart`, `FallDamage` | Float | block | the height it fell from and what it deals a block, for one that hurts. Our names |
//!
//! Items and orbs: records BDS 1.26.51 saved
//! (`testdata/bds-1.26.51-loose-actors.json`). None of its item records has a
//! pickup delay, the youngest 53 ticks old. No BDS record of a falling block
//! was read; its two tags are those of the Minecraft Wiki ("Bedrock Edition
//! level format/Entity format"), its height is taken to follow the items'.
//!
//! Items and orbs keep their record encoded ([`kept`]).

pub mod kept;
pub mod projectile;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, tag};

use kept::{Ages, Numbers};

use super::load::{ActorDecodeError, Fields};
use super::save::list;
use super::{MobUniqueId, unique_id};
use crate::block_entity::{item_from_nbt, item_to_nbt};
use crate::entity::bundles::ItemBundle;
use crate::entity::components::{
    ActorViewers, Age, DespawnTimer, DroppedItem, FallingBlock, ItemEntityStack, ItemOwner,
    OnGround, PhysicsBody, PickupDelay, Player, Position, Rotation, RuntimeEntityId, RuntimeId,
    Tags, Velocity,
};
use crate::entity::item_drop::next_actor_id;
use crate::entity::mob::MobKind;
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::projectile::{ProjectileFlight, own};
use crate::entity::xp_orb::{XP_ORB_BODY, XpOrb, place_orb};
use crate::item::ItemStack;
use crate::item::nbt::write_sorted;
use crate::registry::block::SavedStateValue;
use crate::server::game::block_actors::block_tag;
use crate::server::game::falling::impact::Impact;
use crate::server::game::falling::spawn_falling;
use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};
use crate::world::ecs::{ChunkManager, ChunkStateFlags};
use crate::world::scoreboard::PlayerUniqueId;

const ITEM: &str = "minecraft:item";
const ORB: &str = "minecraft:xp_orb";
const FALLING_BLOCK: &str = "minecraft:falling_block";

/// The `Health` of every item BDS saved.
const ITEM_HEALTH: i16 = 5;
/// The id of no actor.
const NOBODY: i64 = -1;

const AGE: &str = "Age";
const OWNER_ID: &str = "OwnerID";
const OWNER_NEW: &str = "OwnerNew";
const PICKUP_DELAY: &str = "PickupDelay";
const THROW_DELAY: &str = "ThrowDelay";
const VALUE: &str = "experience value";
const BLOCK: &str = "FallingBlock";
const TIME: &str = "Time";
const FALL_START: &str = "FallStart";
const FALL_DAMAGE: &str = "FallDamage";

/// Who threw or shot an actor, by the id that one is saved under. It stays
/// when the owner leaves the world.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct SavedOwner {
    pub id: i64,
    /// Read from a record, and the owner has not been in the world since.
    awaited: bool,
}

/// `actor` belongs to `owner`, if that one is saved under an id.
pub fn remember_owner(world: &mut World, actor: Entity, owner: Entity) {
    let id = world
        .get::<PlayerUniqueId>(owner)
        .map(|id| id.0)
        .or_else(|| world.get::<MobUniqueId>(owner).map(|id| id.0));
    if let Some(id) = id {
        let awaited = false;
        world.entity_mut(actor).insert(SavedOwner { id, awaited });
    }
}

/// An item came into the world at `feet`. Its chunk has to be saved together
/// with the players even if somebody takes the item before a save copied it and
/// nothing else is left to tell: what it dropped from is gone.
pub(crate) fn mark_dropped_at(world: &mut World, feet: DVec3) {
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return;
    };
    let (x, z) = super::home_chunk(Some(chunks), &Position(feet));
    let Some(chunk) = chunks.get_by_coords(x, z) else {
        return;
    };
    if let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk) {
        flags.mark_dirty();
    }
}

/// Before `projectile` is copied: gives the mob that shot it the id both are
/// saved with.
pub(super) fn note_owner(world: &mut World, projectile: Entity) {
    world.init_resource::<projectile::ServerRun>();
    let owner = world
        .get::<ProjectileFlight>(projectile)
        .and_then(|flight| flight.owner);
    let Some(owner) = owner.filter(|&owner| world.get_entity(owner).is_ok()) else {
        return;
    };
    if world.get::<MobKind>(owner).is_some() {
        unique_id(world, owner);
    }
    remember_owner(world, projectile, owner);
}

/// Someone who may be the owner of a projectile arrived.
type OwnerArrived = Or<(Added<SavedOwner>, Added<MobUniqueId>, Added<PlayerUniqueId>)>;

/// System (exclusive, before the projectiles fly): give projectiles back to
/// owners who are in the world again, with their chunk or by joining. Looks
/// for them only in ticks in which one may have come.
pub fn reunite_owners(
    world: &mut World,
    projectiles: &mut QueryState<(Entity, &SavedOwner, &ProjectileFlight)>,
    arrived: &mut QueryState<(), OwnerArrived>,
    players: &mut QueryState<(Entity, &PlayerUniqueId)>,
    mobs: &mut QueryState<(Entity, &MobUniqueId)>,
) {
    let waiting: Vec<(Entity, i64)> = projectiles
        .iter(world)
        .filter(|(_, saved, flight)| match flight.owner {
            Some(owner) => world.get_entity(owner).is_err(),
            None => saved.awaited,
        })
        .map(|(projectile, saved, _)| (projectile, saved.id))
        .collect();
    if waiting.is_empty() || arrived.iter(world).next().is_none() {
        return;
    }
    let wanted: HashSet<i64> = waiting.iter().map(|(_, id)| *id).collect();
    let here: HashMap<i64, Entity> = mobs
        .iter(world)
        .map(|(mob, id)| (id.0, mob))
        .chain(players.iter(world).map(|(player, id)| (id.0, player)))
        .filter(|(id, _)| wanted.contains(id))
        .collect();
    for (projectile, id) in waiting {
        let Some(&owner) = here.get(&id) else {
            continue;
        };
        own(world, projectile, owner);
    }
}

fn int(value: u64) -> NBTTag {
    NBTTag::Int(tag::Int(i32::try_from(value).unwrap_or(i32::MAX)))
}

fn long(value: i64) -> NBTTag {
    NBTTag::Long(tag::Long(value))
}

fn floats(values: DVec3) -> NBTTag {
    list(values.to_array().map(|value| tag::Float(value as f32)))
}

/// The record of a dropped item, orb or falling block; `None` for anything
/// else, an item that was just taken up, and one whose data does not fit NBT.
pub(super) fn encode(
    world: &mut World,
    actor: Entity,
    unique_id: i64,
    ages: Ages,
) -> Option<Vec<u8>> {
    if world.get::<FallingBlock>(actor).is_none() {
        return kept::encode(world, actor, unique_id, ages);
    }
    let numbers = Numbers::of(world, actor);
    let fields = record_fields(world, actor, unique_id, &numbers)?;
    let mut out = Vec::new();
    match write_sorted(&mut out, &fields.into()) {
        Ok(()) => Some(out),
        Err(error) => {
            tracing::error!(%error, unique_id, "A falling block cannot be saved");
            None
        }
    }
}

/// The record of a dropped item, orb or falling block for a structure: it is none of
/// the world's, so nothing of it is remembered.
pub(super) fn copy(world: &World, actor: Entity) -> Option<tag::Compound> {
    let fields = record_fields(world, actor, 0, &Numbers::of(world, actor))?;
    Some(tag::Compound(fields))
}

/// The `Age` of an item or orb.
fn age_of(world: &World, actor: Entity) -> i16 {
    let age = match world.get::<DespawnTimer>(actor) {
        Some(timer) => i64::from(DespawnTimer::ITEM_LIFETIME) - i64::from(timer.ticks_remaining),
        None => {
            let age = world.get::<Age>(actor).map_or(0, |age| age.0);
            i64::try_from(age).unwrap_or(i64::MAX)
        }
    };
    age.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
}

/// The tags of a dropped item, orb or falling block.
fn record_fields(
    world: &World,
    actor: Entity,
    unique_id: i64,
    numbers: &Numbers,
) -> Option<HashMap<String, NBTTag>> {
    let age = (AGE, NBTTag::Short(tag::Short(numbers.age)));
    let (identifier, own) = if let Some(stack) = world.get::<ItemEntityStack>(actor) {
        let mut own = item_fields(world, actor, &stack.0, numbers)?;
        own.push(age);
        (ITEM, own)
    } else if let Some(orb) = world.get::<XpOrb>(actor) {
        (ORB, vec![age, (VALUE, int(u64::from(orb.value)))])
    } else {
        let block = world.get::<FallingBlock>(actor)?;
        (FALLING_BLOCK, falling_fields(world, actor, block.state)?)
    };
    let owner = world
        .get::<SavedOwner>(actor)
        .map_or(NOBODY, |owner| owner.id);
    // BDS lists nothing for an item.
    let definitions = (identifier != ITEM).then(|| tag::String(format!("+{identifier}")));
    let mut fields: HashMap<String, NBTTag> = [
        ("identifier", NBTTag::String(identifier.into())),
        ("UniqueID", long(unique_id)),
        ("Pos", list(numbers.at.map(tag::Float))),
        ("Rotation", list(numbers.rotation.map(tag::Float))),
        ("Motion", list(numbers.motion.map(tag::Float))),
        (
            "OnGround",
            NBTTag::Byte(tag::Byte(u8::from(numbers.on_ground))),
        ),
        (OWNER_NEW, long(owner)),
        ("definitions", list(definitions)),
    ]
    .into_iter()
    .chain(own)
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    if let Some(tags) = world.get::<Tags>(actor).filter(|tags| !tags.0.is_empty()) {
        let tags = list(tags.0.iter().cloned().map(tag::String));
        fields.insert("Tags".to_owned(), tags);
    }
    Some(fields)
}

fn item_fields(
    world: &World,
    item: Entity,
    stack: &ItemStack,
    numbers: &Numbers,
) -> Option<Vec<(&'static str, NBTTag)>> {
    if stack.is_empty() {
        return None;
    }
    let owner = world
        .get::<SavedOwner>(item)
        .map_or(NOBODY, |owner| owner.id);
    let mut fields = vec![
        ("Health", NBTTag::Short(tag::Short(ITEM_HEALTH))),
        ("Item", NBTTag::Compound(item_to_nbt(stack))),
        (OWNER_ID, long(owner)),
    ];
    for (name, left) in [PICKUP_DELAY, THROW_DELAY].into_iter().zip(numbers.gates) {
        if left > 0 {
            fields.push((name, int(u64::from(left))));
        }
    }
    Some(fields)
}

fn falling_fields(world: &World, actor: Entity, state: u32) -> Option<Vec<(&'static str, NBTTag)>> {
    let blocks = world.get_resource::<BlockRegistryResource>()?;
    let entry = blocks.0.get_by_runtime_id(state)?;
    let fell = world.get::<Age>(actor).map_or(0, |age| age.0).min(127);
    let mut fields = vec![
        (BLOCK, block_tag(entry, state)),
        (TIME, NBTTag::Byte(tag::Byte(fell as u8))),
    ];
    if let Some(impact) = world.get::<Impact>(actor) {
        let (from, per_block) = impact.saved();
        fields.push((FALL_START, NBTTag::Float(tag::Float(from as f32))));
        fields.push((FALL_DAMAGE, NBTTag::Float(tag::Float(per_block))));
    }
    Some(fields)
}

/// Where and how a record places its actor.
pub(super) struct Placed {
    /// What the record says, which is not where the feet are ([`Numbers::of`]).
    pub position: DVec3,
    pub velocity: DVec3,
    pub rotation: Rotation,
}

/// Whether [`restore`] makes the actor.
pub(super) fn is_loose(identifier: &str) -> bool {
    matches!(identifier, ITEM | ORB | FALLING_BLOCK)
}

/// Restore the dropped item, orb or falling block of a record; `None` for
/// another actor. A record that is not whole restores nothing.
pub(super) fn restore(
    world: &mut World,
    identifier: &str,
    placed: &Placed,
    fields: &Fields<'_>,
) -> Result<Option<Entity>, ActorDecodeError> {
    let body = match identifier {
        ITEM => PhysicsBody::ITEM,
        ORB => XP_ORB_BODY,
        FALLING_BLOCK => PhysicsBody::FALLING_BLOCK,
        _ => return Ok(None),
    };
    let placed = &Placed {
        position: placed.position - DVec3::Y * body.network_y_offset,
        ..*placed
    };
    let grounded = OnGround(fields.flag("OnGround")?);
    let tags = fields.tags()?;
    let actor = match identifier {
        ITEM => restore_item(world, placed, fields)?,
        ORB => {
            let value = u32::try_from(fields.required_int(VALUE)?)
                .map_err(|_| ActorDecodeError::OutOfRange(VALUE))?;
            let age = Age(u64::try_from(fields.short(AGE)?.unwrap_or(0)).unwrap_or(0));
            let (velocity, rotation) = (placed.velocity, placed.rotation);
            let orb = place_orb(world, placed.position, velocity, rotation, value);
            world.entity_mut(orb).insert((age, grounded));
            record_spawn_state(world, orb, None);
            orb
        }
        FALLING_BLOCK => restore_falling(world, placed, fields)?,
        _ => return Ok(None),
    };
    let mut entity = world.entity_mut(actor);
    entity.insert(grounded);
    if !tags.is_empty() {
        entity.insert(Tags(tags));
    }
    Ok(Some(actor))
}

/// The item a record holds under `name`, if it has the tag.
fn read_item(
    world: &World,
    fields: &Fields<'_>,
    name: &'static str,
) -> Result<Option<ItemStack>, ActorDecodeError> {
    let Some(item) = fields.compound(name)? else {
        return Ok(None);
    };
    let (Some(items), Some(blocks)) = (
        world.get_resource::<ItemRegistryResource>(),
        world.get_resource::<BlockRegistryResource>(),
    ) else {
        return Err(ActorDecodeError::UnknownItem(name));
    };
    item_from_nbt(item, &items.0, &blocks.0)
        .map(Some)
        .ok_or(ActorDecodeError::UnknownItem(name))
}

/// The owner a record names. Some projectiles have only one of the two tags.
fn read_owner(fields: &Fields<'_>) -> Result<Option<i64>, ActorDecodeError> {
    let somebody = |id: &i64| !matches!(*id, 0 | NOBODY);
    let named = fields.optional_long(OWNER_NEW)?.filter(somebody);
    Ok(named.or(fields.optional_long(OWNER_ID)?.filter(somebody)))
}

fn restore_item(
    world: &mut World,
    placed: &Placed,
    fields: &Fields<'_>,
) -> Result<Entity, ActorDecodeError> {
    let stack = read_item(world, fields, "Item")?.ok_or(ActorDecodeError::MissingField {
        name: "Item",
        kind: "item compound",
    })?;
    let age = i64::from(fields.short(AGE)?.unwrap_or(0));
    // One that is too old goes on the next tick, as it would have.
    let left = (i64::from(DespawnTimer::ITEM_LIFETIME) - age).max(1);
    let gate = |name| -> Result<u32, ActorDecodeError> {
        let left = fields.int(name)?.unwrap_or(0);
        Ok(u32::try_from(left).unwrap_or(0))
    };
    let pickup_delay = PickupDelay::restored(gate(PICKUP_DELAY)?, gate(THROW_DELAY)?);
    let owner = read_owner(fields)?;
    // Clients know the thrower by the id it has while it is here.
    let shown_owner = owner.and_then(|id| {
        let mut players = world.query::<(&PlayerUniqueId, &RuntimeEntityId)>();
        let mut players = players.iter(world);
        players.find_map(|(saved, runtime)| (saved.0 == id).then_some(runtime.0))
    });
    let runtime_id = next_actor_id(world);
    let mut item = world.spawn(ItemBundle {
        dropped_item: DroppedItem,
        stack: ItemEntityStack(stack),
        position: Position(placed.position),
        velocity: Velocity(placed.velocity),
        rotation: placed.rotation,
        on_ground: OnGround(false),
        physics: PhysicsBody::ITEM,
        runtime_id: RuntimeId(runtime_id),
        pickup_delay,
        item_owner: shown_owner.map_or_else(ItemOwner::default, ItemOwner),
        despawn_timer: DespawnTimer {
            ticks_remaining: u32::try_from(left).unwrap_or(u32::MAX),
        },
        // It paces the search for stacks to merge with; those of a full chunk
        // load over several ticks and do not all search in the same one.
        age: Age(0),
        viewers: ActorViewers::default(),
    });
    if let Some(id) = owner {
        let awaited = false;
        item.insert(SavedOwner { id, awaited });
    }
    Ok(item.id())
}

fn restore_falling(
    world: &mut World,
    placed: &Placed,
    fields: &Fields<'_>,
) -> Result<Entity, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: BLOCK,
        kind: "a block state",
    };
    let block = fields
        .compound(BLOCK)?
        .ok_or(ActorDecodeError::MissingField {
            name: BLOCK,
            kind: "block state",
        })?;
    let (Some(NBTTag::String(name)), Some(NBTTag::Compound(states))) =
        (block.0.get("name"), block.0.get("states"))
    else {
        return Err(wrong());
    };
    let states = states
        .0
        .iter()
        .map(|(property, value)| {
            let value = match value {
                NBTTag::Byte(value) => SavedStateValue::Byte(value.0),
                NBTTag::Int(value) => SavedStateValue::Int(value.0),
                NBTTag::String(value) => SavedStateValue::Str(&value.0),
                _ => return Err(wrong()),
            };
            Ok((property.as_str(), value))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let version = match block.0.get("version") {
        Some(NBTTag::Int(version)) => Some(version.0),
        _ => None,
    };
    let fell = fields.byte(TIME)?.unwrap_or(0);
    let start = fields.float(FALL_START)?.map(f64::from);
    let damage = fields.float(FALL_DAMAGE)?;
    let cell = placed.position.floor().as_ivec3();
    let (state, impact) = {
        let blocks = world
            .get_resource::<BlockRegistryResource>()
            .ok_or_else(wrong)?;
        let state = blocks.0.saved_state(&name.0, &states, version)?;
        let entry = blocks.0.get_by_runtime_id(state).ok_or_else(wrong)?;
        let impact = match start.zip(damage) {
            Some((from, per_block)) => Some(Impact::restored(entry, from, per_block)),
            None => Impact::of_anvil(entry, cell),
        };
        (state, impact)
    };
    let actor = spawn_falling(world, cell, state, impact);
    world.entity_mut(actor).insert((
        Position(placed.position),
        Velocity(placed.velocity),
        placed.rotation,
        Age(u64::from(fell)),
    ));
    Ok(actor)
}

/// Whether `owner` is a player in the world.
fn is_player(world: &World, owner: Entity) -> bool {
    world.get::<Player>(owner).is_some()
}
