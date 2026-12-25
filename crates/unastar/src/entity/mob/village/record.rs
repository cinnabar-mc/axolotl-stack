//! What ties a villager to its village in its saved record
//! (`mob::persistence`), under names of ours:
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `UnastarBed`, `UnastarJobSite`, `UnastarBell` | List of three Int | the blocks it claims |
//! | `Willing` | Byte | it wants children; BDS's own tag |
//! | `UnastarSettled` | Byte | it has lived in a village |
//! | `UnastarStandings` | List of Compound | what its village thinks of players: `Player` (String, a UUID), `Standing` and `Changes` (Int) |
//!
//! One villager of a village saves its standings, the one that has been there
//! longest, so that a blow changes one record and not everyone's. When that one
//! unloads or dies the next one saves them.
//!
//! BDS keeps them in records of the village, which this server neither reads
//! nor writes (decisions 0103 and 0129); a villager it saved looks for its
//! places again.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::love::Willing;
use super::poi::Claims;
use super::settlement::{Member, Role, Villages, enrol, returned};
use super::standing::{MAX_STANDINGS, Standing};
use super::{Settled, home};
use crate::entity::components::Position;
use crate::entity::mob::persistence::ActorDecodeError;

const BED: &str = "UnastarBed";
const JOB_SITE: &str = "UnastarJobSite";
const BELL: &str = "UnastarBell";
const WILLING: &str = "Willing";
const SETTLED: &str = "UnastarSettled";
const STANDINGS: &str = "UnastarStandings";
const PLAYER: &str = "Player";
const STANDING: &str = "Standing";
const CHANGES: &str = "Changes";

/// The tags of a villager `mob`.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut out = claims(world, mob);
    if world.get::<Willing>(mob).is_some() {
        out.push((WILLING, NBTTag::Byte(tag::Byte(1))));
    }
    if world.get::<Settled>(mob).is_some() {
        out.push((SETTLED, NBTTag::Byte(tag::Byte(1))));
    }
    let standings: Vec<NBTTag> = world
        .get::<Member>(mob)
        .and_then(|member| world.get_resource::<Villages>()?.get(member.village))
        .filter(|village| village.villagers().first() == Some(&mob))
        .into_iter()
        .flat_map(|village| village.standings.iter())
        .map(standing)
        .collect();
    if !standings.is_empty() {
        out.push((STANDINGS, NBTTag::List(tag::List(standings))));
    }
    out
}

fn standing(standing: &Standing) -> NBTTag {
    let changes = i32::try_from(standing.changes).unwrap_or(i32::MAX);
    let player = standing.player.to_string();
    NBTTag::Compound(tag::Compound(
        [
            (PLAYER.to_owned(), NBTTag::String(tag::String(player))),
            (STANDING.to_owned(), NBTTag::Int(tag::Int(standing.value))),
            (CHANGES.to_owned(), NBTTag::Int(tag::Int(changes))),
        ]
        .into(),
    ))
}

fn read_standing(entry: &NBTTag) -> Result<Standing, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: STANDINGS,
        kind: "a list of a player's UUID, standing and changes",
    };
    let NBTTag::Compound(fields) = entry else {
        return Err(wrong());
    };
    match (
        fields.0.get(PLAYER),
        fields.0.get(STANDING),
        fields.0.get(CHANGES),
    ) {
        (Some(NBTTag::String(player)), Some(NBTTag::Int(value)), Some(NBTTag::Int(changes))) => {
            Ok(Standing::remembered(
                player.0.parse().map_err(|_| wrong())?,
                value.0,
                u32::try_from(changes.0).unwrap_or(0),
            ))
        }
        _ => Err(wrong()),
    }
}

fn claims(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(claims) = world.get::<Claims>(mob) else {
        return Vec::new();
    };
    [
        (BED, claims.bed),
        (JOB_SITE, claims.job),
        (BELL, claims.bell),
    ]
    .into_iter()
    .filter_map(|(name, place)| {
        let axes = place?.to_array().map(|axis| NBTTag::Int(tag::Int(axis)));
        Some((name, NBTTag::List(tag::List(axes.to_vec()))))
    })
    .collect()
}

/// Give a restored `mob` its claims back, and its village what the mob
/// remembers of players; a golem its village counted meanwhile belongs to it
/// again. Another mob may hold its places by now: the next look around settles
/// that.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    if let Some(NBTTag::Long(id)) = fields.get("UniqueID") {
        returned(world, mob, id.0);
    }
    let place = |name: &'static str| match fields.get(name) {
        None => Ok(None),
        Some(NBTTag::List(axes)) => match axes.0.as_slice() {
            [NBTTag::Int(x), NBTTag::Int(y), NBTTag::Int(z)] => Ok(Some(IVec3::new(x.0, y.0, z.0))),
            _ => Err(ActorDecodeError::WrongType {
                name,
                kind: "a list of 3 Ints",
            }),
        },
        Some(_) => Err(ActorDecodeError::WrongType {
            name,
            kind: "a list",
        }),
    };
    let claims = Claims {
        bed: place(BED)?,
        job: place(JOB_SITE)?,
        bell: place(BELL)?,
    };
    let standings = match fields.get(STANDINGS) {
        None => Vec::new(),
        Some(NBTTag::List(standings)) => standings
            .0
            .iter()
            .take(MAX_STANDINGS)
            .map(read_standing)
            .collect::<Result<_, _>>()?,
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: STANDINGS,
                kind: "a list",
            });
        }
    };
    if claims != Claims::default() {
        world.entity_mut(mob).insert(claims);
    }
    if matches!(fields.get(WILLING), Some(NBTTag::Byte(willing)) if willing.0 != 0) {
        world.entity_mut(mob).insert(Willing);
    }
    if !fields.contains_key(SETTLED) {
        return Ok(());
    }
    world.entity_mut(mob).insert(Settled);
    let feet = world.get::<Position>(mob).map(|p| p.0.floor().as_ivec3());
    let Some(village) = feet.and_then(|feet| home(world, claims, feet)) else {
        return Ok(());
    };
    enrol(
        world,
        mob,
        Some(Member {
            village,
            role: Role::Villager,
        }),
    );
    if let Some(village) = world.resource_mut::<Villages>().get_mut(village) {
        for memory in standings {
            village.standings.learn(memory);
        }
    }
    Ok(())
}
