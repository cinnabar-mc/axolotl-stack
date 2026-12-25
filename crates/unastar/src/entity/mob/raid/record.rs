//! Raids in the world's level data: one record of ours for each dimension
//! (`unastar_raids`, `unastar_raids_nether`, `unastar_raids_the_end`), which BDS
//! does not know. It is copied in the tick in which an autosave pass copies the
//! last chunks (`world::level_data::copy_closing`), and who a raid names and was
//! never saved is marked to be in one of those. So a raid finds its raiders again
//! by the unique ids they are saved under.
//!
//! `Raids` is a list of compounds: `Bounds` (the village's lowest and highest
//! corner), `Waves`, `Wave`, `Left` and `Of` (the ticks to the next wave; `Of` 0
//! while it is fought), `Began` (the server tick), `Strength`, `Heroes` (two
//! longs each), and `Raiders` with their `Health`. A raid that is over is not
//! saved. `Villagers` are the unique ids of its villagers: it waits for them.
//!
//! A record that cannot be read stays on disk as it is (`world::level_data`). A
//! raid of a readable one that does not make sense is left out, and the others go
//! on.

use std::collections::{BTreeMap, HashSet};

use bevy_ecs::prelude::*;
use glam::IVec3;
use uuid::Uuid;

use super::{
    FOUND_TICKS, MOST_ABSENT, MOST_HEROES, MOST_RAIDERS, MOST_RAIDS, Phase, Raid, RaidId, Raids,
    WAVES,
};
use crate::dimension::Dimension;
use crate::ecs::resources::TickCounter;
use crate::entity::mob::persistence::unique_id;
use crate::entity::mob::village::settlement::Bounds;
use crate::storage::level::nbt::{Compound, Tag, read_record, write_record};
use crate::world::level_data::LevelStorage;

fn encode(raid: &Raid, raiders: &[(i64, f32)], villagers: Vec<i64>) -> Option<Tag> {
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
        ("Villagers", Tag::LongArray(villagers)),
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

/// A raid and its raiders at the tick `now`; `None` when a field is missing or
/// makes no sense.
fn decode(fields: &Compound, now: u64) -> Option<(Raid, Vec<(i64, f32)>)> {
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
    let (ids, heroes, villagers) = (longs("Raiders")?, longs("Heroes")?, longs("Villagers")?);
    let raiders: Vec<(i64, f32)> = ids
        .iter()
        .zip(health)
        .map(|(id, health)| match health {
            Tag::Float(health) if health.is_finite() && *health >= 0.0 => Some((*id, *health)),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let bounds = Bounds {
        min: IVec3::new(x0, y0, z0),
        max: IVec3::new(x1, y1, z1),
    };
    let sound = (1..=WAVES.len()).contains(&waves)
        && wave <= waves
        && left <= of
        // A wave is due only while one is left, and one is fought once it came.
        && (if of > 0 { wave < waves } else { wave > 0 })
        && strength.is_finite()
        && *strength >= 0.0
        && bounds.plausible()
        && ids.len() == health.len()
        && ids.len() <= MOST_RAIDERS
        && heroes.len() <= 2 * MOST_HEROES
        && villagers.len() <= MOST_ABSENT;
    sound.then(|| {
        let raid = Raid {
            village: None,
            patience: FOUND_TICKS,
            absent: villagers.iter().copied().collect::<HashSet<i64>>(),
            bounds,
            waves,
            wave,
            phase: if of > 0 {
                Phase::Gathering { left, of }
            } else {
                Phase::Fighting
            },
            // Its time runs out by then, whatever the record says.
            began: u64::try_from(*began).unwrap_or(0).min(now),
            tries: 0,
            raiders: Vec::new(),
            away: (0, 0.0),
            strength: *strength,
            remains: 0.0,
            heroes: heroes
                .chunks_exact(2)
                .map(|pair| Uuid::from_u64_pair(pair[0] as u64, pair[1] as u64))
                .collect(),
            beat: 0,
            toll: 0,
            quiet: 0,
            horn: super::HORN_TICKS,
            watched: true,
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
                let here = raid
                    .village
                    .map_or_else(Vec::new, |village| super::villagers_of(world, village));
                let mut villagers: Vec<i64> = here
                    .into_iter()
                    .map(|villager| unique_id(world, villager))
                    .collect();
                villagers.extend(&raid.absent);
                villagers.truncate(MOST_ABSENT);
                encode(raid, &raiders, villagers)
            })
            .collect();
        (!saved.is_empty())
            .then(|| write_record(&BTreeMap::from([("Raids".to_owned(), Tag::list(saved))])))
    })?
}

/// The raids saved with the current dimension go on in its world, unless it has
/// taken them over before.
pub fn adopt(world: &mut World) {
    if world.contains_resource::<Raids>() {
        return;
    }
    let dimension = Dimension::of(world);
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current);
    let raids = world
        .get_resource_mut::<LevelStorage>()
        .and_then(|mut storage| storage.take_raids(dimension))
        .and_then(|record| load(&record, now));
    if let Some(raids) = raids {
        world.insert_resource(raids);
    }
}

/// The raids of a [`save`]d record at the tick `now`, without those that make no
/// sense; `None` when none does. They wait for their villages.
pub fn load(record: &[u8], now: u64) -> Option<Raids> {
    let root = read_record(record).ok()?;
    let Some(Tag::List(_, saved)) = root.get("Raids") else {
        return None;
    };
    if root.len() != 1 || saved.len() > MOST_RAIDS {
        return None;
    }
    let mut out = Raids::default();
    for saved in saved {
        let raid = saved.as_compound().and_then(|raid| decode(raid, now));
        let Some((raid, raiders)) = raid else {
            tracing::warn!("a saved raid makes no sense and is left out");
            continue;
        };
        let id = RaidId(out.next);
        out.next += 1;
        out.raids.insert(id, raid);
        for (raider, health) in raiders {
            out.away.insert(raider, (id, health));
        }
    }
    (!out.raids.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Compound {
        let raid = Raid {
            village: None,
            patience: 0,
            absent: HashSet::from([5]),
            bounds: Bounds {
                min: IVec3::new(-32, 52, -32),
                max: IVec3::new(32, 76, 32),
            },
            waves: 3,
            wave: 1,
            phase: Phase::Fighting,
            began: 90,
            tries: 0,
            raiders: Vec::new(),
            away: (0, 0.0),
            strength: 24.0,
            remains: 0.0,
            heroes: vec![Uuid::from_u128(7)],
            beat: 0,
            toll: 0,
            quiet: 0,
            horn: crate::entity::mob::raid::HORN_TICKS,
            watched: true,
        };
        let Some(Tag::Compound(fields)) = encode(&raid, &[(9, 24.0)], vec![5]) else {
            panic!("a raid is a compound");
        };
        fields
    }

    #[test]
    fn a_raid_reads_as_it_was_written() {
        let (raid, raiders) = decode(&fields(), 100).expect("readable");
        assert_eq!((raid.waves, raid.wave, raid.began), (3, 1, 90));
        assert_eq!(raid.phase, Phase::Fighting);
        assert_eq!(raid.heroes, [Uuid::from_u128(7)]);
        assert_eq!(raid.absent, HashSet::from([5]));
        assert_eq!(raiders, [(9, 24.0)]);
    }

    /// No record keeps a raid beyond its time, or makes one of nonsense.
    #[test]
    fn a_broken_record_is_no_raid() {
        let mut late = fields();
        late.insert("Began".into(), Tag::Long(i64::MAX));
        assert_eq!(decode(&late, 100).expect("readable").0.began, 100);
        let health = |health| Tag::list(vec![Tag::Float(health)]);
        for (name, value) in [
            ("Bounds", Tag::IntArray(vec![32, 52, -32, -32, 76, 32])),
            ("Bounds", Tag::IntArray(vec![-300, 52, -32, 32, 76, 32])),
            (
                "Bounds",
                Tag::IntArray(vec![i32::MIN, 52, -32, i32::MAX, 76, 32]),
            ),
            ("Health", health(f32::NAN)),
            ("Health", health(f32::INFINITY)),
            ("Health", Tag::list(Vec::new())),
            ("Strength", Tag::Float(f32::NAN)),
            ("Wave", Tag::Int(4)),
            ("Waves", Tag::Int(8)),
        ] {
            let mut broken = fields();
            broken.insert(name.into(), value.clone());
            assert!(decode(&broken, 100).is_none(), "{name} {value:?}");
        }
        assert!(load(b"nonsense", 100).is_none());

        // One of them does not take the others with it.
        let mut broken = fields();
        broken.insert("Waves".into(), Tag::Int(8));
        let record = |raids: Vec<Compound>| {
            let raids = raids.into_iter().map(Tag::Compound).collect();
            write_record(&BTreeMap::from([("Raids".to_owned(), Tag::list(raids))]))
        };
        let read = load(&record(vec![broken.clone(), fields()]), 100).expect("one is sound");
        assert_eq!((read.raids.len(), read.away.len()), (1, 1));
        assert!(load(&record(vec![broken]), 100).is_none());
    }
}
