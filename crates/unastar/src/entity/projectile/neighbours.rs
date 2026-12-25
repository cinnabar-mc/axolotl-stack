//! The actors a projectile or a mob that hurts by touch may meet, by chunk: they are
//! gathered once a tick, so that nobody looks at every actor of the world.

use bevy_ecs::prelude::*;
use glam::DVec3;

use crate::registry::collision::Aabb;

/// How far from its feet a mob's box reaches sideways, for a mob that is looked
/// for in its own chunk and the ones it may stick out into.
const REACH: f64 = 2.5;

type ChunkOf = (i32, i32);

/// Where the actors were when they were gathered.
#[derive(Default)]
pub(crate) struct Neighbours {
    /// Sorted by chunk.
    by_chunk: Vec<(ChunkOf, Entity)>,
    /// Those that reach farther than [`REACH`] (the ender dragon), met anywhere.
    wide: Vec<Entity>,
}

fn chunk_of(x: f64, z: f64) -> ChunkOf {
    let axis = |v: f64| (v.floor() as i32) >> 4;
    (axis(x), axis(z))
}

impl Neighbours {
    /// Take the `mobs` with their feet and box widths.
    pub(crate) fn gather(&mut self, mobs: impl Iterator<Item = (Entity, DVec3, f64)>) {
        self.by_chunk.clear();
        self.wide.clear();
        for (mob, feet, width) in mobs {
            if width / 2.0 > REACH {
                self.wide.push(mob);
            } else {
                self.by_chunk.push((chunk_of(feet.x, feet.z), mob));
            }
        }
        self.by_chunk.sort_by_key(|(chunk, _)| *chunk);
    }

    /// Put into `near` every mob whose box may meet `area`.
    pub(crate) fn around(&self, area: &Aabb, near: &mut Vec<Entity>) {
        near.clear();
        near.extend_from_slice(&self.wide);
        let (west, north) = chunk_of(area.min.x - REACH, area.min.z - REACH);
        let (east, south) = chunk_of(area.max.x + REACH, area.max.z + REACH);
        // The chunks of one `x` lie next to each other, by `z`. Only chunks that
        // hold a mob are visited, however far the area goes.
        let mut next = self.by_chunk.partition_point(|(at, _)| *at < (west, north));
        while let Some(&((x, z), mob)) = self.by_chunk.get(next) {
            if x > east {
                break;
            }
            if z < north {
                next += self.by_chunk[next..].partition_point(|(at, _)| *at < (x, north));
            } else if z > south {
                next += self.by_chunk[next..].partition_point(|(at, _)| at.0 <= x);
            } else {
                near.push(mob);
                next += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the area, a mob whose box meets it is among those around it, and
    /// mobs chunks away are not.
    #[test]
    fn every_mob_that_an_area_meets_is_around_it() {
        const WIDTH: f64 = 4.0;
        let mut world = World::new();
        let mut mobs: Vec<(Entity, DVec3, f64)> = (-8..8)
            .flat_map(|x| (-8..8).map(move |z| (x, z)))
            .map(|(x, z)| {
                let feet = DVec3::new(f64::from(x) * 7.3, 64.0, f64::from(z) * 7.3);
                (world.spawn_empty().id(), feet, WIDTH)
            })
            .collect();
        let dragon = (world.spawn_empty().id(), DVec3::splat(1000.0), 13.0);
        mobs.push(dragon);
        let mut neighbours = Neighbours::default();
        neighbours.gather(mobs.iter().copied());

        let mut near = Vec::new();
        for (from, to) in [
            (DVec3::new(0.0, 64.0, 0.0), DVec3::new(0.5, 65.0, 0.5)),
            (DVec3::new(-17.0, 64.0, 14.0), DVec3::new(-15.0, 65.0, 18.0)),
            (DVec3::new(-60.0, 64.0, -3.0), DVec3::new(60.0, 65.0, 3.0)),
            (DVec3::new(-1e12, 0.0, -1e12), DVec3::new(1e12, 99.0, 1e12)),
        ] {
            let area = Aabb::new(from, to);
            neighbours.around(&area, &mut near);
            assert!(near.contains(&dragon.0), "{area:?}");
            for &(mob, feet, width) in &mobs[..mobs.len() - 1] {
                let around = near.iter().filter(|other| **other == mob).count();
                if Aabb::from_feet(feet, width, 2.0).intersects(&area) {
                    assert_eq!(around, 1, "{feet} meets {area:?}");
                } else {
                    assert!(around <= 1);
                }
                let away = (from - feet).max(feet - to);
                assert!(around == 0 || away.x.max(away.z) <= 16.0 + REACH, "{feet}");
            }
        }
    }
}
