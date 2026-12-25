//! Raids in the world's level data: one record of ours, `unastar_raids`, which
//! BDS does not know. It is written with the mobs of the same autosave pass, so a
//! raid finds its raiders again by the unique ids they are saved under.
//!
//! `Raids` is a list of compounds: `Bounds` (the village's lowest and highest
//! corner), `Waves`, `Wave`, `Left` and `Of` (the ticks to the next wave; `Of` 0
//! while it is fought), `Began` (the server tick), `Strength`, `Heroes` (two
//! longs each), and `Raiders` with their `Health`. A raid that is over is not
//! saved. A record that cannot be read is dropped: nobody loses more than a raid.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use tracing::warn;
use uuid::Uuid;

use super::{
    FOUND_TICKS, MOST_HEROES, MOST_RAIDERS, MOST_RAIDS, Phase, Raid, RaidId, Raids, WAVES,
};
use crate::entity::mob::persistence::unique_id;
use crate::entity::mob::village::settlement::Bounds;
use crate::storage::level::nbt::{Compound, Tag, read_record, write_record};

fn encode(raid: &Raid, raiders: &[(i64, f32)]) -> Option<Tag> {
    let (left, of) = match raid.phase {
        Phase::Gathering { left, of } => (left, of),
        Phase::Fighting => (0, 0),
        Phase::Over { .. } => return None,
    };
    let int = |value: usize| Tag::Int(i32::try_from(value).unwrap_or(i32::MAX));
    let (min, max) = (raid.bounds.min, raid.bounds.max);
    let heroes = raid.heroes.iter().flat_map(|hero| {
        let (high, low) = hero.as_u64_pair();
        [high as i64, low as i64]
    });
    let fields = [
        (
            "Bounds",
            Tag::IntArray(vec![min.x, min.y, min.z, max.x, max.y, max.z]),
        ),
        ("Waves", int(raid.waves)),
        ("Wave", int(raid.wave)),
        ("Left", int(left as usize)),
        ("Of", int(of as usize)),
        ("Began", Tag::Long(raid.began as i64)),
        ("Strength", Tag::Float(raid.strength)),
        ("Heroes", Tag::LongArray(heroes.collect())),
        (
            "Raiders",
            Tag::LongArray(raiders.iter().map(|(id, _)| *id).collect()),
        ),
        (
            "Health",
            Tag::list(
                raiders
                    .iter()
                    .map(|(_, health)| Tag::Float(*health))
                    .collect(),
            ),
        ),
    ];
    Some(Tag::Compound(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    ))
}

/// A raid and its raiders; `None` when a field is missing or makes no sense.
fn decode(fields: &Compound) -> Option<(Raid, Vec<(i64, f32)>)> {
    let int = |name: &str| match fields.get(name) {
        Some(Tag::Int(value)) => u32::try_from(*value).ok(),
        _ => None,
    };
    let longs = |name: &str| match fields.get(name) {
        Some(Tag::LongArray(values)) => Some(values.as_slice()),
        _ => None,
    };
    let Some(Tag::IntArray(bounds)) = fields.get("Bounds") else {
        return None;
    };
    let &[x0, y0, z0, x1, y1, z1] = bounds.as_slice() else {
        return None;
    };
    let (Some(Tag::Long(began)), Some(Tag::Float(strength)), Some(Tag::List(_, health))) = (
        fields.get("Began"),
        fields.get("Strength"),
        fields.get("Health"),
    ) else {
        return None;
    };
    let (waves, wave) = (int("Waves")? as usize, int("Wave")? as usize);
    let (left, of) = (int("Left")?, int("Of")?);
    let raiders = longs("Raiders")?
        .iter()
        .zip(health)
        .filter_map(|(id, health)| match health {
            Tag::Float(health) => Some((*id, *health)),
            _ => None,
        })
        .take(MOST_RAIDERS)
        .collect();
    let sound = (1..=WAVES.len()).contains(&waves)
        && wave <= waves
        && left <= of
        // A wave is due only while one is left, and one is fought once it came.
        && (if of > 0 { wave < waves } else { wave > 0 })
        && strength.is_finite();
    sound.then(|| {
        let raid = Raid {
            village: None,
            patience: FOUND_TICKS,
            bounds: Bounds {
                min: IVec3::new(x0, y0, z0),
                max: IVec3::new(x1, y1, z1),
            },
            waves,
            wave,
            phase: if of > 0 {
                Phase::Gathering { left, of }
            } else {
                Phase::Fighting
            },
            began: *began as u64,
            tries: 0,
            raiders: Vec::new(),
            away: (0, 0.0),
            strength: *strength,
            heroes: longs("Heroes")
                .unwrap_or_default()
                .chunks_exact(2)
                .map(|pair| Uuid::from_u64_pair(pair[0] as u64, pair[1] as u64))
                .take(MOST_HEROES)
                .collect(),
            beat: 0,
        };
        (raid, raiders)
    })
}

/// The record of the raids there are; `None` without any.
pub fn save(world: &mut World) -> Option<Vec<u8>> {
    world.try_resource_scope(|world, raids: Mut<Raids>| {
        let saved: Vec<Tag> = raids
            .raids
            .iter()
            .filter_map(|(id, raid)| {
                let near = raid.raiders.iter().filter_map(|&raider| {
                    let health = super::health_of(world, raider);
                    let lives = world.get::<super::Raider>(raider).is_some();
                    (lives && health > 0.0).then_some((raider, health))
                });
                let near: Vec<(Entity, f32)> = near.collect();
                let mut raiders: Vec<(i64, f32)> = near
                    .into_iter()
                    .map(|(raider, health)| (unique_id(world, raider), health))
                    .collect();
                let far = raids.away.iter().filter(|(_, (raid, _))| raid == id);
                raiders.extend(far.map(|(raider, (_, health))| (*raider, *health)));
                encode(raid, &raiders)
            })
            .collect();
        (!saved.is_empty())
            .then(|| write_record(&BTreeMap::from([("Raids".to_owned(), Tag::list(saved))])))
    })?
}

/// The raids of a [`save`]d record. They wait for their villages.
pub fn load(record: &[u8]) -> Raids {
    let mut out = Raids::default();
    let root = match read_record(record) {
        Ok(root) => root,
        Err(error) => {
            warn!(%error, "the saved raids are unreadable and forgotten");
            return out;
        }
    };
    let Some(Tag::List(_, saved)) = root.get("Raids") else {
        warn!("the record of the raids has none");
        return out;
    };
    for saved in saved.iter().take(MOST_RAIDS) {
        let Some((raid, raiders)) = saved.as_compound().and_then(decode) else {
            warn!("a saved raid is unreadable and forgotten");
            continue;
        };
        let id = RaidId(out.next);
        out.next += 1;
        out.raids.insert(id, raid);
        let raiders = raiders
            .into_iter()
            .map(|(raider, health)| (raider, (id, health)));
        out.away.extend(raiders);
    }
    out
}
