//! Who a generated structure is built with: the villagers, cats, golems and
//! animals of a village, the witch and the black cat of a swamp hut, and
//! whoever else the templates of the Java-style generator were saved with.
//!
//! The generator only says who stands where ([`Inhabitant`]). They are no part of
//! a chunk's record: a chunk the generator made brings them into the world, once,
//! as it is loaded, and is then saved with its mobs. One that is lost before that
//! is generated again with them.
//!
//! Provisional: which event of the Bedrock definition each of them spawns with.
//! Villagers get their pack's `spawn_from_village`, which also draws children and
//! nitwits, where the template says who is one only for children; none of them
//! despawns, as in Java Edition. Entities that are no mobs here (item frames,
//! armor stands, minecarts) are left out.

use bevy_ecs::prelude::*;
use glam::DVec3;
use tracing::warn;
use unastar_noise::features::eval;
use unastar_noise::structures::kinds::scattered::SWAMP_HUT_CAT;

use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{ActorReference, MobSpawnError, SpawnCause, spawn_mob_as};
use crate::world::ecs::ChunkStateFlags;

/// Somebody a structure is built with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inhabitant {
    /// Bedrock identifier.
    pub identifier: &'static str,
    /// The event it spawns with, if not the usual one.
    pub event: Option<&'static str>,
    pub feet: DVec3,
    pub yaw: f32,
}

/// The Java ids that have another name or a spawn event of their own here.
const KINDS: [(&str, &str, Option<&str>); 11] = [
    (
        "minecraft:villager",
        "minecraft:villager_v2",
        Some("minecraft:spawn_from_village"),
    ),
    (
        "minecraft:zombie_villager",
        "minecraft:zombie_villager_v2",
        None,
    ),
    (
        "minecraft:cat",
        "minecraft:cat",
        Some("minecraft:spawn_from_village"),
    ),
    (
        "minecraft:iron_golem",
        "minecraft:iron_golem",
        Some("minecraft:from_village"),
    ),
    // The cat of a swamp hut, which has no id of its own in Java Edition.
    (
        SWAMP_HUT_CAT,
        "minecraft:cat",
        Some("minecraft:spawn_midnight_cat"),
    ),
    (
        "minecraft:zombified_piglin",
        "minecraft:zombie_pigman",
        None,
    ),
    // Those of BDS's outposts. The golem in a cage is nobody's.
    (
        "outpost:captain",
        "minecraft:pillager",
        Some("minecraft:spawn_as_illager_captain"),
    ),
    ("outpost:iron_golem", "minecraft:iron_golem", None),
    // Those of BDS's bastion templates, which are saved with these groups: they do
    // not hunt, and nobody hunts the hoglins.
    (
        "bastion:crossbow_piglin",
        "minecraft:piglin",
        Some("spawn_adult_ranged_no_hunting"),
    ),
    (
        "bastion:sword_piglin",
        "minecraft:piglin",
        Some("spawn_adult_melee_no_hunting"),
    ),
    (
        "minecraft:hoglin",
        "minecraft:hoglin",
        Some("spawn_adult_unhuntable"),
    ),
];

impl Inhabitant {
    /// What `java` is here; `None` for a place that is none.
    pub fn from_java(java: eval::Inhabitant) -> Option<Self> {
        let kind = KINDS.iter().find(|(id, ..)| *id == java.id);
        let (identifier, event) = kind.map_or((java.id, None), |(_, id, event)| (*id, *event));
        let event = match identifier {
            "minecraft:villager_v2" if java.baby => Some("minecraft:entity_born"),
            _ => event,
        };
        let feet = DVec3::from_array(java.pos);
        (feet.is_finite() && !identifier.is_empty()).then_some(Self {
            identifier,
            event,
            feet,
            yaw: java.yaw,
        })
    }
}

/// Who is still to move into the chunk.
#[derive(Component, Debug, Clone, PartialEq)]
#[component(storage = "SparseSet")]
pub struct MovingIn(pub Vec<Inhabitant>);

/// System (exclusive): those that came with a generated chunk are in the world.
pub fn move_in(world: &mut World) {
    let mut chunks = world.query_filtered::<Entity, With<MovingIn>>();
    let chunks: Vec<Entity> = chunks.iter(world).collect();
    for chunk in chunks {
        if let Some(MovingIn(inhabitants)) = world.entity_mut(chunk).take::<MovingIn>() {
            settle(world, chunk, inhabitants);
        }
    }
}

/// Somebody moved into the chunk as it was generated. A save writes it before the
/// chunks they may have walked to (`server::autosave`): a crash after those alone
/// were written would bring them a second time.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct FirstHome;

/// Spawn `inhabitants` in the freshly generated `chunk`, which from then on is
/// saved: generated again it would bring them again. Whatever chunk they are in is
/// saved in the last part of a pass, their first home before it.
pub fn settle(world: &mut World, chunk: Entity, inhabitants: Vec<Inhabitant>) {
    let mut any = false;
    for inhabitant in inhabitants {
        let reference = ActorReference {
            identifier: inhabitant.identifier.into(),
            event: inhabitant.event.map(Into::into),
        };
        let (feet, yaw) = (inhabitant.feet, inhabitant.yaw);
        match spawn_mob_as(world, &reference, feet, yaw, SpawnCause::Spawned) {
            Ok(mob) => {
                world.entity_mut(mob).insert(Persistent);
                mark_exchanged(world, mob);
                any = true;
            }
            // An item frame, an armor stand, a minecart: no mob here.
            Err(
                MobSpawnError::UnknownActor(_)
                | MobSpawnError::Unsupported { .. }
                | MobSpawnError::NoRegistry,
            ) => {}
            Err(error) => warn!(%error, "somebody of a generated structure did not come"),
        }
    }
    if any && let Some(mut flags) = world.get_mut::<ChunkStateFlags>(chunk) {
        flags.mark_dirty();
        world.entity_mut(chunk).insert(FirstHome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_villagers_are_the_new_ones_here() {
        let java = |id, baby| eval::Inhabitant {
            id,
            pos: [1.5, 64.0, -2.5],
            yaw: 90.0,
            baby,
        };
        let here = |id, baby| {
            let one = Inhabitant::from_java(java(id, baby)).unwrap();
            assert_eq!((one.feet, one.yaw), (DVec3::new(1.5, 64.0, -2.5), 90.0));
            (one.identifier, one.event)
        };
        let villager = "minecraft:villager_v2";
        assert_eq!(
            here("minecraft:villager", false),
            (villager, Some("minecraft:spawn_from_village"))
        );
        assert_eq!(
            here("minecraft:villager", true),
            (villager, Some("minecraft:entity_born"))
        );
        assert_eq!(here("minecraft:pig", false), ("minecraft:pig", None));
        assert_eq!(
            here(SWAMP_HUT_CAT, false),
            ("minecraft:cat", Some("minecraft:spawn_midnight_cat"))
        );
        assert!(Inhabitant::from_java(java("", false)).is_none());
    }
}
