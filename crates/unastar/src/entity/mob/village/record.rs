//! What ties a villager to its village in its saved record
//! (`mob::persistence`), under names of ours:
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `UnastarBed`, `UnastarJobSite`, `UnastarBell` | List of three Int | the blocks it claims |
//! | `DwellingUniqueID` | String | BDS's own, as those below: the id of its village, of zeros for none. Golems and cats have it too |
//! | `RewardPlayersOnFirstFounding` | Byte | 1 until it has joined its first village; that of a golem or a cat stays 1 |
//! | `Willing` | Byte | it wants children |
//! | `PreferredProfession` | String | its profession, if it has one |
//! | `IsInRaid`, `ReactToBell` | Byte | its village is raided; it hides from a bell |
//! | `UnastarSettled` | Byte | it has lived in a village |
//! | `UnastarStandings` | List of Compound | what its village thinks of players: `Player` (String, a UUID) and `Id` (Long, a unique id) or one of them, `Standing` and `Changes` (Int) |
//!
//! One villager of a village saves its standings, the one that has been there
//! longest, so that a blow changes one record and not everyone's. When that one
//! unloads or dies the next one saves them.
//!
//! BDS keeps all of it in records of the village (`super::saved`), which this server
//! reads and writes too. A villager without `UnastarSettled` that they name was saved
//! by BDS: it takes its places and what its village thinks of players from there. What
//! a villager carries itself counts for more: it is copied with its chunk, and knows
//! players whose unique id was never seen.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::alarm::Alarmed;
use super::census::LastWorked;
use super::love::Willing;
use super::poi::Claims;
use super::saved::{NOWHERE, SavedVillages, id_of};
use super::settlement::{Member, Role, Villages, enrol, returned};
use super::standing::{MAX_STANDINGS, Standing, Who};
use super::{Settled, home, saved};
use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::mob::components::village::{DwellerConfig, DwellerRole};
use crate::entity::mob::persistence::{ActorDecodeError, MobUniqueId};
use crate::entity::mob::raid::Raids;

const BED: &str = "UnastarBed";
const JOB_SITE: &str = "UnastarJobSite";
const BELL: &str = "UnastarBell";
const WILLING: &str = "Willing";
const DWELLING: &str = "DwellingUniqueID";
const FIRST_VILLAGE: &str = "RewardPlayersOnFirstFounding";
const PROFESSION: &str = "PreferredProfession";
const IN_RAID: &str = "IsInRaid";
const HEARS_BELL: &str = "ReactToBell";
const SETTLED: &str = "UnastarSettled";
const STANDINGS: &str = "UnastarStandings";
const PLAYER: &str = "Player";
const ID: &str = "Id";
const STANDING: &str = "Standing";
const CHANGES: &str = "Changes";

/// The tags of a villager `mob`.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut out = claims(world, mob);
    out.extend(dwelling(world, mob));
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

/// What BDS saves of a dweller beside the records of its village.
fn dwelling(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(config) = world.get::<DwellerConfig>(mob) else {
        return Vec::new();
    };
    if config.role == DwellerRole::Hostile {
        return Vec::new();
    }
    let flag = |on: bool| NBTTag::Byte(tag::Byte(u8::from(on)));
    let text = |text: &str| NBTTag::String(tag::String(text.to_owned()));
    let home = world.get::<Member>(mob).map(|member| member.village);
    let villages = world.get_resource::<Villages>();
    let record = home.and_then(|home| villages?.get(home)?.record.as_deref());
    // Its village may have ended with the last chunk of those that claim a place there.
    let record = record.or_else(|| {
        let id = world.get::<MobUniqueId>(mob)?;
        world.get_resource::<SavedVillages>()?.of(id.0)
    });
    let mut out = vec![(DWELLING, text(record.map_or(NOWHERE, id_of)))];
    if config.role != DwellerRole::Inhabitant {
        out.push((FIRST_VILLAGE, flag(true)));
        return out;
    }
    let raids = world.get_resource::<Raids>();
    let raided = home.is_some_and(|home| raids.is_some_and(|raids| raids.on(home).is_some()));
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current);
    let alarmed = world.get::<Alarmed>(mob);
    let hides = alarmed.is_some_and(|alarmed| alarmed.until > now) && !raided;
    out.extend([
        (FIRST_VILLAGE, flag(world.get::<Settled>(mob).is_none())),
        (WILLING, flag(world.get::<Willing>(mob).is_some())),
        (IN_RAID, flag(raided)),
        (HEARS_BELL, flag(hides)),
    ]);
    if let Some(profession) = &config.profession {
        out.push((PROFESSION, text(profession)));
    }
    out
}

fn standing(standing: &Standing) -> NBTTag {
    let changes = i32::try_from(standing.changes).unwrap_or(i32::MAX);
    let Who { uuid, id } = standing.who;
    let uuid = uuid.map(|uuid| NBTTag::String(tag::String(uuid.to_string())));
    let id = id.map(|id| NBTTag::Long(id.into()));
    let fields = [
        (PLAYER, uuid),
        (ID, id),
        (STANDING, Some(NBTTag::Int(tag::Int(standing.value)))),
        (CHANGES, Some(NBTTag::Int(tag::Int(changes)))),
    ];
    let fields = fields.into_iter();
    NBTTag::Compound(tag::Compound(
        fields
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect(),
    ))
}

fn read_standing(entry: &NBTTag) -> Result<Standing, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: STANDINGS,
        kind: "a list of a player's UUID or unique id, standing and changes",
    };
    let NBTTag::Compound(fields) = entry else {
        return Err(wrong());
    };
    let uuid = match fields.0.get(PLAYER) {
        None => None,
        Some(NBTTag::String(uuid)) => Some(uuid.0.parse().map_err(|_| wrong())?),
        Some(_) => return Err(wrong()),
    };
    let id = match fields.0.get(ID) {
        None => None,
        Some(NBTTag::Long(id)) => Some(id.0),
        Some(_) => return Err(wrong()),
    };
    match (fields.0.get(STANDING), fields.0.get(CHANGES)) {
        (Some(NBTTag::Int(value)), Some(NBTTag::Int(changes)))
            if uuid.is_some() || id.is_some() =>
        {
            let changes = u32::try_from(changes.0).unwrap_or(0);
            Ok(Standing::remembered(Who { uuid, id }, value.0, changes))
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
    let mut dweller = None;
    if let Some(NBTTag::Long(id)) = fields.get("UniqueID") {
        returned(world, mob, id.0);
        let dwells = world.get::<DwellerConfig>(mob);
        if dwells.is_some_and(|config| config.role == DwellerRole::Inhabitant) {
            saved::adopt(world);
            let saved = world.resource::<SavedVillages>();
            dweller = saved.villager(id.0).or_else(|| match fields.get(DWELLING) {
                Some(NBTTag::String(village)) => saved.named(&village.0),
                _ => None,
            });
        }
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
    let mut claims = Claims {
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
    let settled = fields.contains_key(SETTLED);
    if let Some(worked) = dweller.as_ref().and_then(|dweller| dweller.worked) {
        world.entity_mut(mob).insert(LastWorked(worked));
    }
    if let Some(dweller) = dweller.as_ref().filter(|_| !settled) {
        claims = dweller.claims;
    }
    if claims != Claims::default() {
        world.entity_mut(mob).insert(claims);
    }
    if matches!(fields.get(WILLING), Some(NBTTag::Byte(willing)) if willing.0 != 0) {
        world.entity_mut(mob).insert(Willing);
    }
    let joined = matches!(fields.get(FIRST_VILLAGE), Some(NBTTag::Byte(first)) if first.0 == 0);
    let dwells = world.get::<DwellerConfig>(mob);
    let lives = dwells.is_some_and(|config| config.role == DwellerRole::Inhabitant);
    if !settled && dweller.is_none() && !(joined && lives) {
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
    if let Some(dweller) = dweller {
        saved::recognise(world, village, &dweller.village);
    }
    Ok(())
}
