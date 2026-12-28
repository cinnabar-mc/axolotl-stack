//! The mobs of the world as the population caps count them: by chunk, by category and
//! by type, those the cycle spawned on the surface apart from all others.
//!
//! It is taken when the first herd of a tick asks for it. Nothing else adds, moves or
//! removes a mob while the cycle runs, so adding the mobs that spawn keeps it exact.

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;

use crate::entity::components::Position;
use crate::entity::mob::MobKind;
use crate::entity::mob::constants::{
    MOBS_PER_CHUNK_SURFACE, MOBS_PER_CHUNK_UNDERGROUND, SPAWN_CENSUS_RADIUS_CHUNKS,
};
use crate::entity::spawning::SurfaceMob;
use crate::entity::spawning::rules::{Category, NaturalSpawnRules};
use crate::world::ecs::systems::world_to_chunk_coords;

type ChunkCoords = (i32, i32);

/// The mobs of one chunk, `[surface as usize]`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Count {
    categories: [[i32; Category::ALL.len()]; 2],
    types: BTreeMap<Arc<str>, [i32; 2]>,
}

#[derive(Debug, Default)]
pub(super) struct Census {
    chunks: BTreeMap<ChunkCoords, Count>,
    /// The mobs of any category when it was taken (the global limit).
    spawnable: u32,
}

impl Census {
    pub(super) fn take(world: &mut World, rules: &NaturalSpawnRules) -> Self {
        let mut census = Self::default();
        let mut mobs = world.query::<(&MobKind, &Position, Has<SurfaceMob>)>();
        for (kind, position, surface) in mobs.iter(world) {
            let at = position.0.floor().as_ivec3();
            let category = rules.category(&kind.0.identifier);
            census.spawnable += u32::from(category.is_some());
            let chunk = world_to_chunk_coords(at.x, at.z);
            census.add(chunk, &kind.0.identifier, category, surface);
        }
        census
    }

    fn add(
        &mut self,
        chunk: ChunkCoords,
        actor: &Arc<str>,
        category: Option<Category>,
        surface: bool,
    ) {
        let pool = usize::from(surface);
        let count = self.chunks.entry(chunk).or_default();
        if let Some(category) = category {
            count.categories[pool][category.index()] += 1;
        }
        count.types.entry(Arc::clone(actor)).or_default()[pool] += 1;
    }

    pub(super) fn spawnable(&self) -> u32 {
        self.spawnable
    }

    /// The counts within [`SPAWN_CENSUS_RADIUS_CHUNKS`] of a chunk.
    fn around(&self, (cx, cz): ChunkCoords) -> impl Iterator<Item = &Count> {
        const RADIUS: i32 = SPAWN_CENSUS_RADIUS_CHUNKS;
        self.chunks
            .range((cx - RADIUS, i32::MIN)..=(cx + RADIUS, i32::MAX))
            .filter(move |((_, z), _)| (z - cz).abs() <= RADIUS)
            .map(|(_, count)| count)
    }

    /// How many mobs of the type `actor` there are around `chunk`.
    pub(super) fn of_type(&self, chunk: ChunkCoords, actor: &str, surface: bool) -> i32 {
        self.around(chunk)
            .filter_map(|count| count.types.get(actor))
            .map(|counts| counts[usize::from(surface)])
            .sum()
    }

    /// The mobs around `chunk`, for a herd that spawns in it.
    pub(super) fn near(&mut self, chunk: ChunkCoords, surface: bool) -> Near<'_> {
        let mut categories = [0; Category::ALL.len()];
        for count in self.around(chunk) {
            for (sum, mobs) in categories
                .iter_mut()
                .zip(count.categories[usize::from(surface)])
            {
                *sum += mobs;
            }
        }
        Near {
            census: self,
            chunk,
            surface,
            categories,
        }
    }
}

/// What the caps of a herd are checked against while it spawns.
pub(super) struct Near<'c> {
    census: &'c mut Census,
    chunk: ChunkCoords,
    pub(super) surface: bool,
    categories: [i32; Category::ALL.len()],
}

impl Near<'_> {
    /// Whether the population cap of `category` lets another mob spawn.
    pub(super) fn allows(&self, category: Option<Category>) -> bool {
        let Some(category) = category else {
            return false;
        };
        let caps = if self.surface {
            &MOBS_PER_CHUNK_SURFACE
        } else {
            &MOBS_PER_CHUNK_UNDERGROUND
        };
        let cap = caps[category.index()] as i32;
        cap > 0 && self.categories[category.index()] < cap
    }

    /// Count a mob the herd spawned as `named`. The herd's own caps go by that name,
    /// later herds by the type it has: an alias (`zombie_villager`) spawns another.
    pub(super) fn add(&mut self, rules: &NaturalSpawnRules, named: &str, actor: &Arc<str>) {
        if let Some(category) = rules.category(named) {
            self.categories[category.index()] += 1;
        }
        let category = rules.category(actor);
        self.census.add(self.chunk, actor, category, self.surface);
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, IVec3};
    use rand::Rng;

    use super::*;
    use crate::entity::EntityRandom;
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::entity::spawning::cycle::{Conditions, Tick, draw_herd, spawn_herd};
    use crate::entity::spawning::tests::{GROUND_Y, Terrain, build_server};
    use crate::world::rules::WorldTime;

    fn on_the_ground(x: i32, z: i32, surface: bool) -> Conditions {
        Conditions {
            surface,
            water: false,
            lava: false,
            underground: !surface,
            brightness: 0,
            weather_brightness: 0,
            pos: IVec3::new(x, i32::from(GROUND_Y), z),
        }
    }

    /// What [`Census::near`] and [`Census::of_type`] answer, by looking at every mob.
    fn scan(
        world: &mut World,
        rules: &NaturalSpawnRules,
        (cx, cz): ChunkCoords,
        actor: &str,
        surface: bool,
    ) -> ([i32; Category::ALL.len()], i32) {
        let (mut categories, mut of_type) = ([0; Category::ALL.len()], 0);
        let mut mobs = world.query::<(&MobKind, &Position, Has<SurfaceMob>)>();
        for (kind, position, on_surface) in mobs.iter(world) {
            let at = position.0.floor().as_ivec3();
            let (x, z) = world_to_chunk_coords(at.x, at.z);
            if on_surface != surface || (x - cx).abs() > 4 || (z - cz).abs() > 4 {
                continue;
            }
            if let Some(category) = rules.category(&kind.0.identifier) {
                categories[category.index()] += 1;
            }
            of_type += i32::from(&*kind.0.identifier == actor);
        }
        (categories, of_type)
    }

    /// Herds of every rule all over the world in one tick, among mobs that were there:
    /// after each the counts are those of a new look at the world.
    #[test]
    fn a_census_kept_up_equals_a_new_one() {
        let (mut server, _rx) = build_server(&Terrain::plains(7), 9);
        let world = server.ecs.world_mut();
        let mut random = EntityRandom::seeded(5).0;
        let kinds = ["cow", "zombie", "zombie_villager", "bat", "cat", "arrow"];
        for index in 0..90 {
            let kind = format!("minecraft:{}", kinds[index % kinds.len()]);
            let mut along = || random.gen_range(-150.0..150.0);
            let at = DVec3::new(along(), 64.0, along());
            let mob = spawn_mob(world, &kind, at, 0.0, SpawnCause::Spawned).expect(&kind);
            if random.gen_bool(0.5) {
                world.entity_mut(mob).insert(SurfaceMob);
            }
        }
        world.resource_scope(|world, rules: Mut<NaturalSpawnRules>| {
            let mut spawned = 0;
            for time in [6_000, 18_000] {
                world.resource_mut::<WorldTime>().ticks = time;
                let mut tick = Tick::new(world, Vec::new());
                let before = Census::take(world, &rules).spawnable;
                for _ in 0..3 {
                    for entry in rules.spawnable() {
                        let mut along = || random.gen_range(-110..110);
                        let conditions = on_the_ground(along(), along(), random.gen_bool(0.5));
                        let herd = draw_herd(world, entry);
                        let herd = (&herd, random.gen_range(1..5));
                        let any = spawn_herd(world, &rules, &mut tick, entry, herd, &conditions);
                        spawned += usize::from(any);
                        let census = tick.census.as_mut().expect("a herd asked for it");
                        assert_eq!(census.chunks, Census::take(world, &rules).chunks);
                        assert_eq!(census.spawnable, before, "as the tick began");
                        let chunk = (random.gen_range(-12..12), random.gen_range(-12..12));
                        let actor = &*entry.identifier;
                        for surface in [false, true] {
                            let (categories, of_type) = scan(world, &rules, chunk, actor, surface);
                            assert_eq!(census.near(chunk, surface).categories, categories);
                            assert_eq!(census.of_type(chunk, actor, surface), of_type);
                        }
                    }
                }
            }
            assert!(spawned > 20, "{spawned} herds spawned");
        });
    }

    /// Herds of one tick share the caps: ten herds of four leave four animals, in one
    /// chunk or in chunks that see each other.
    #[test]
    fn herds_of_one_tick_share_the_caps() {
        let (mut server, _rx) = build_server(&Terrain::plains(3), 11);
        let world = server.ecs.world_mut();
        world.resource_scope(|world, rules: Mut<NaturalSpawnRules>| {
            let sheep = rules.spawnable();
            let sheep = sheep.filter(|entry| &*entry.identifier == "minecraft:sheep");
            let sheep = sheep.last().expect("sheep spawn");
            let mut tick = Tick::new(world, Vec::new());
            let herds: Vec<bool> = (0..10)
                .map(|index| {
                    let conditions = on_the_ground(index % 3 * 16 + 8, 8, true);
                    let herd = draw_herd(world, sheep);
                    spawn_herd(world, &rules, &mut tick, sheep, (&herd, 3), &conditions)
                })
                .collect();
            assert_eq!(herds.iter().filter(|spawned| **spawned).count(), 2);
            let (categories, _) = scan(world, &rules, (0, 0), "minecraft:sheep", true);
            assert_eq!(categories[Category::Animal.index()], 4);
        });
    }
}
