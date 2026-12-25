//! `ActorPickRequest`, as BDS 1.26.51 answers it.
//!
//! Measured with `tools/bds-sweep/protocol_probe.py pick`, `pick-actors` and
//! `pick-reach` (2026-11-12, a client sending `PlayerAuthInput`; fixtures in
//! `crates/bds-extractor/captures/1.26.51/protocol/pick`, `pick-actors`,
//! `pick-recheck` and `pick-reach`):
//!
//! - A pick of an actor gives the item of the measured table
//!   (`unastar_data::actor_picks`): spawn eggs for most mobs, the item for
//!   boats, minecarts and end crystals. Actors the table lists without an
//!   item (TNT, XP orbs, armor stands, projectiles, ...) and players get no
//!   answer.
//! - In survival the item must already be in the inventory, as for block
//!   picks: an egg in the hotbar is selected, one in the main inventory moves
//!   to the first empty hotbar slot, and without one there is no answer
//!   (`pick-data` run, 2026-11-12). Other game modes follow survival, as
//!   block picks do (not measured), with the reach of [`SURVIVAL_PICK_REACH`].
//! - In creative the actor must be within [`PICK_REACH`] blocks of the player, feet to
//!   feet: a cow 14 blocks away was picked, one 16 blocks away was not (the
//!   same reach as a creative block pick). Mobs that move away right after
//!   their summon (rabbits, fish) were missed in some runs for this reason.
//! - The item is then selected like a block pick (`super::pick::select_item`),
//!   and `GuiDataPickItem` names it first (`item_name` from the table,
//!   `item_effect_name` empty, the selected slot).
//! - A pick with data gives the same item for mobs; for chest boats and chest
//!   minecarts it adds the actor's contents as user data, every slot of them,
//!   and the lore `(+DATA)`. Ours: only up to [`MAX_SHOWN_BYTES`], else the
//!   plain item, as chests of picked chests would grow 27 times each round.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use jolyne::valentine::ActorPickRequestPacket;
use unastar_data::actor_identifiers::ActorType;
use unastar_data::actor_picks::ActorPicks;
use zuri_nbt::{NBTTag, tag};

use crate::entity::components::{GameMode, Health, Position, RuntimeId};
use crate::entity::mob::{MobKind, gear};
use crate::item::ItemStack;
use crate::item::enchant::with_item_tag;
use crate::item::user_data::{MAX_SHOWN_BYTES, fits};
use crate::registry::{ItemRegistry, item::ItemType};

/// How far from the player an actor can be picked in creative mode, feet to feet.
pub const PICK_REACH: f64 = super::pick::CREATIVE_PICK_DISTANCE;
/// And otherwise: BDS 1.26.51 answered for a cow 8 blocks away and not for one 8.64 away
/// (`open-rows`, eleven picks in survival).
pub const SURVIVAL_PICK_REACH: f64 = 8.0;

/// The lore of an item that carries its actor's data.
const DATA_LORE: &str = "(+DATA)";

/// What a pick of one actor type gives.
#[derive(Debug, Clone)]
pub struct PickedItem {
    item: ItemType,
    aux: i16,
    /// The `GuiDataPickItem` name.
    pub name: String,
    /// A pick with data adds the actor's own data.
    data_differs: bool,
}

/// The measured actor pick table, resolved against the item registry.
#[derive(Resource, Debug, Clone, Default)]
pub struct ActorPickItems(HashMap<ActorType, PickedItem>);

/// An item the measured pick table names that the registry does not have.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("actor pick table names unknown item `{item}` for {actor:?}")]
pub struct UnknownPickItem {
    pub actor: ActorType,
    pub item: String,
}

impl ActorPickItems {
    pub fn resolve(table: &ActorPicks, items: &ItemRegistry) -> Result<Self, UnknownPickItem> {
        table
            .items
            .iter()
            .map(|(actor, row)| {
                let item = items.item_type(&row.item).ok_or_else(|| UnknownPickItem {
                    actor: *actor,
                    item: row.item.clone(),
                })?;
                Ok((
                    *actor,
                    PickedItem {
                        item,
                        aux: row.aux,
                        name: row.name.clone(),
                        data_differs: row.data_user_data.is_some(),
                    },
                ))
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    pub fn get(&self, actor: ActorType) -> Option<&PickedItem> {
        self.0.get(&actor)
    }
}

/// The mob with unique id `unique_id` (unastar's actors use one id as unique
/// and runtime id), its type and the position of its feet.
fn picked_actor(world: &World, unique_id: i64) -> Option<(Entity, ActorType, glam::DVec3)> {
    let mut query = world.try_query::<(Entity, &RuntimeId, &MobKind, &Position)>()?;
    let (actor, _, mob, position) = query.iter(world).find(|(_, id, ..)| id.0 == unique_id)?;
    Some((actor, ActorType::from_name(&mob.0.identifier)?, position.0))
}

/// `stack` with the data `tags` and the lore that says so; without them when
/// they are more than [`MAX_SHOWN_BYTES`].
pub(super) fn with_data(stack: ItemStack, mut tags: HashMap<String, NBTTag>) -> ItemStack {
    let lore = tag::List(vec![NBTTag::String(DATA_LORE.into())]);
    let display = tag::Compound::builder().with_list("Lore", lore).build();
    tags.insert("display".to_owned(), NBTTag::Compound(display));
    let full = with_item_tag(&stack, tags.into());
    if full.nbt().is_none_or(|data| fits(data, MAX_SHOWN_BYTES)) {
        full
    } else {
        stack
    }
}

/// Whether the actor at `at` is near enough for a player to pick it; `None` for
/// one that is not alive.
fn reaches(world: &World, entity: Entity, at: glam::DVec3) -> Option<bool> {
    let mode = world.get::<GameMode>(entity)?;
    if !world
        .get::<Health>(entity)
        .is_some_and(|health| health.current > 0.0)
    {
        return None;
    }
    let reach = match mode {
        GameMode::Creative => PICK_REACH,
        _ => SURVIVAL_PICK_REACH,
    };
    // A player's position is its eye; the reach is measured feet to feet.
    let feet = world.get::<Position>(entity)?.0 - glam::DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
    Some(feet.is_finite() && feet.distance(at) <= reach)
}

/// Whether the actor a player picks is near enough; `None` without one.
pub(super) fn in_reach(world: &World, entity: Entity, pk: &ActorPickRequestPacket) -> Option<bool> {
    let (.., at) = picked_actor(world, pk.actor_id)?;
    reaches(world, entity, at)
}

/// The item a valid actor pick selects and its `GuiDataPickItem` name, or
/// `None` when BDS ignores the request (a survival pick then selects the
/// item only if the player has it, `super::pick::select_item`).
pub(super) fn picked_item(
    world: &World,
    entity: Entity,
    pk: &ActorPickRequestPacket,
) -> Option<(ItemStack, String)> {
    let (picked, actor, at) = picked_actor(world, pk.actor_id)?;
    if !reaches(world, entity, at)? {
        return None;
    }
    let row = world.get_resource::<ActorPickItems>()?.get(actor)?;
    let bare = ItemStack::new(row.item.clone(), 1);
    // TNT names its block.
    let stack = crate::server::game::world_stack(world, bare.item_id(), 1);
    let mut stack = stack.unwrap_or(bare).with_damage(row.aux);
    if pk.with_data && row.data_differs {
        let contents = gear::persist::save_inventory(world, picked)
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        stack = with_data(stack, contents);
    }
    Some((stack, row.name.clone()))
}

#[cfg(test)]
pub(super) mod tests;
