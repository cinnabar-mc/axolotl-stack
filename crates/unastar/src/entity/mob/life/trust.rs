//! The players a mob trusts (`minecraft:trust`, the fox's).
//!
//! A bred baby trusts whoever fed its parents, at most one player a parent.
//! What trust changes is the definition's: the `trusts` filter keeps the fox
//! from fleeing and waking for them, and `behavior.defend_trusted_target`
//! (`mob::ai::fox`) turns it on what hurts them.
//!
//! Players are known by their UUID, as a pet's owner is (decision 0082). The
//! saved record carries it in `TrustedPlayerUUIDs`, a tag of ours. Bedrock's
//! own `TrustedPlayersAmount` and `TrustedPlayer<n>` (Minecraft Wiki, "Entity
//! format") name players by an actor id no player here has: a record keeps
//! them, and nobody gets the trust.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use uuid::Uuid;
use zuri_nbt::{NBTTag, tag};

use crate::entity::components::PlayerUuid;
use crate::entity::mob::components::fox::TrustsPlayers;
use crate::entity::mob::persistence::ActorDecodeError;
use crate::entity::mob::state::InLove;

const AMOUNT: &str = "TrustedPlayersAmount";
/// The most trusted players a record is read for: vanilla's foxes trust two.
const NATIVE: [&str; 4] = [
    "TrustedPlayer0",
    "TrustedPlayer1",
    "TrustedPlayer2",
    "TrustedPlayer3",
];
const UUIDS: &str = "TrustedPlayerUUIDs";

/// Whom a mob trusts.
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Trusted {
    pub players: Vec<Uuid>,
    /// The trusted players of a BDS record, kept for the next save.
    pub native_ids: Vec<i64>,
}

/// Whether `mob` trusts `actor`.
pub fn trusts(world: &World, mob: Entity, actor: Entity) -> bool {
    world.get::<Trusted>(mob).is_some_and(|trusted| {
        world
            .get::<PlayerUuid>(actor)
            .is_some_and(|id| trusted.players.contains(&id.0))
    })
}

/// The players who fed `parents` into love, by UUID.
pub(super) fn feeders(world: &World, parents: [Entity; 2]) -> Vec<Uuid> {
    let mut feeders: Vec<Uuid> = parents
        .into_iter()
        .filter_map(|parent| world.get::<InLove>(parent)?.player)
        .filter_map(|player| world.get::<PlayerUuid>(player))
        .map(|id| id.0)
        .collect();
    feeders.dedup();
    feeders
}

/// Make a newborn trust `players`, if its kind trusts anyone.
pub(super) fn born_to(world: &mut World, baby: Entity, players: &[Uuid]) {
    if !players.is_empty() && world.get::<TrustsPlayers>(baby).is_some() {
        world.entity_mut(baby).insert(Trusted {
            players: players.to_vec(),
            native_ids: Vec::new(),
        });
    }
}

/// The tags of `mob`'s trust, none for a mob that trusts nobody.
pub(super) fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(trusted) = world.get::<Trusted>(mob) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if !trusted.native_ids.is_empty() {
        let amount = i32::try_from(trusted.native_ids.len()).unwrap_or(i32::MAX);
        out.push((AMOUNT, NBTTag::Int(amount.into())));
        let ids = trusted.native_ids.iter();
        out.extend(
            NATIVE
                .into_iter()
                .zip(ids.map(|&id| NBTTag::Long(id.into()))),
        );
    }
    if !trusted.players.is_empty() {
        let players = trusted
            .players
            .iter()
            .map(|id| NBTTag::String(tag::String(id.to_string())))
            .collect();
        out.push((UUIDS, NBTTag::List(tag::List(players))));
    }
    out
}

/// Restore what [`save`] wrote. A damaged list of players refuses the record,
/// which then stays as it is, instead of losing whom the mob trusts.
pub(super) fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let wrong = |name, kind| ActorDecodeError::WrongType { name, kind };
    let amount = match fields.get(AMOUNT) {
        None => 0,
        Some(NBTTag::Int(amount)) => usize::try_from(amount.0).unwrap_or(0),
        Some(_) => return Err(wrong(AMOUNT, "an Int")),
    };
    let native_ids = NATIVE
        .into_iter()
        .take(amount)
        .filter_map(|name| match fields.get(name) {
            Some(NBTTag::Long(id)) => Some(id.0),
            _ => None,
        })
        .collect::<Vec<_>>();
    let players = match fields.get(UUIDS) {
        None => Vec::new(),
        Some(NBTTag::List(players)) => players
            .0
            .iter()
            .take(NATIVE.len())
            .map(|player| match player {
                NBTTag::String(id) => {
                    Uuid::parse_str(&id.0).map_err(|_| wrong(UUIDS, "a list of UUIDs"))
                }
                _ => Err(wrong(UUIDS, "a list of UUIDs")),
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(wrong(UUIDS, "a list of UUIDs")),
    };
    if !(players.is_empty() && native_ids.is_empty()) {
        world.entity_mut(mob).insert(Trusted {
            players,
            native_ids,
        });
    }
    Ok(())
}
