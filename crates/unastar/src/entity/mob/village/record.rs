//! The claims of a villager in its saved record (`mob::persistence`), under
//! names of ours: `UnastarBed`, `UnastarJobSite` and `UnastarBell`, each a
//! List of three Int, the block. BDS keeps them in records of the village,
//! which this server neither reads nor writes (decision 0103); a villager it
//! saved looks for its places again.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::poi::Claims;
use crate::entity::mob::persistence::ActorDecodeError;

const BED: &str = "UnastarBed";
const JOB_SITE: &str = "UnastarJobSite";
const BELL: &str = "UnastarBell";

/// The claim tags of `mob`.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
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

/// Give a restored `mob` its claims back. Another mob may hold them by now:
/// the next look around settles that.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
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
    if claims != Claims::default() {
        world.entity_mut(mob).insert(claims);
    }
    Ok(())
}
