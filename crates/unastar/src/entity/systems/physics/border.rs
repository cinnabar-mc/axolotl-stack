//! Border blocks are walls without end.
//!
//! Measured on BDS 1.26.51 (`unastar-data/data/measured/borders.json`, two worlds alike,
//! Education features off): from 60 blocks below to 100 above, one that stands alone as
//! well as a row, stops who is not let through at the edge of the full block, also at
//! its own height, not at the thinner wall it looks like. So does a push by a piston,
//! slime or a shulker's lid.
//!
//! - Stopped: players, mobs that walk, the wither, armor stands, items, orbs, boats,
//!   minecarts and lit TNT.
//! - Stopped by its own block alone, and past it above and below: operators in creative
//!   mode, spectators, arrows, snowballs, potions, wind charges, vexes and the dragon
//!   (the last two go through every block).
//!
//! The paths of mobs do not go around it.
//!
//! This is the one place that says where such a wall is: what moves by
//! [`super::move_aabb`] and players' own movement (`player_life::authority`) ask here.
//! A chunk knows which of its columns have one ([`crate::world::Chunk::borders`]), so
//! where there is none this looks at each chunk once and at no block.
//!
//! Provisional: that everything else thrown flies on like the arrow, and that falling
//! blocks and bats stop like the cow.

use glam::DVec3;

use super::clip_sequence;
use crate::registry::collision::Aabb;
use crate::world::chunk::Borders;

/// A body that reaches into a column by no more than this only touches it.
const TOUCH: f64 = 1.0e-3;

/// Give `add` the wall of every column with a border block that `area` reaches into, by
/// what `borders` says of each chunk. A column `body` is in already does not hold it: it
/// can always walk out.
pub(crate) fn walls<'a>(
    borders: impl Fn((i32, i32)) -> Option<&'a Borders>,
    body: &Aabb,
    area: &Aabb,
    mut add: impl FnMut(Aabb),
) {
    let (min, max) = (area.min.floor().as_ivec3(), area.max.floor().as_ivec3());
    for cx in min.x >> 4..=max.x >> 4 {
        for cz in min.z >> 4..=max.z >> 4 {
            let Some(columns) = borders((cx, cz)) else {
                continue;
            };
            for z in min.z.max(cz * 16)..=max.z.min(cz * 16 + 15) {
                for x in min.x.max(cx * 16)..=max.x.min(cx * 16 + 15) {
                    if columns[(z & 15) as usize] & (1 << (x & 15)) == 0 {
                        continue;
                    }
                    // Without a top to stand on or an underside within `area`.
                    let (x, z) = (f64::from(x), f64::from(z));
                    let wall = Aabb::new(
                        DVec3::new(x, area.min.y - 1.0, z),
                        DVec3::new(x + 1.0, area.max.y + 1.0, z + 1.0),
                    );
                    let inside = body.min.x + TOUCH < wall.max.x
                        && body.max.x - TOUCH > wall.min.x
                        && body.min.z + TOUCH < wall.max.z
                        && body.max.z - TOUCH > wall.min.z;
                    if !inside && wall.intersects(area) {
                        add(wall);
                    }
                }
            }
        }
    }
}

/// Whether a wall stops `body` on its way `by`, whatever else is there.
pub(crate) fn stops<'a>(
    borders: impl Fn((i32, i32)) -> Option<&'a Borders>,
    body: Aabb,
    by: DVec3,
) -> bool {
    let mut boxes = Vec::new();
    walls(borders, &body, &body.expand_towards(by), |wall| {
        boxes.push(wall);
    });
    !boxes.is_empty() && clip_sequence(&boxes, body, by).1.distance(by) > TOUCH
}

#[cfg(test)]
mod tests {
    use glam::IVec3;

    use super::super::{BlockSource, fly_aabb, move_aabb};
    use super::*;
    use crate::registry::BlockRegistry;
    use crate::world::Chunk;

    /// The chunk at the origin; nothing else is loaded.
    struct One(Chunk);

    impl BlockSource for One {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            let inside = (0..16).contains(&pos.x) && (0..16).contains(&pos.z);
            inside.then(|| self.0.get_block(pos.x as u8, pos.y as i16, pos.z as u8))
        }

        fn registry(&self) -> &BlockRegistry {
            BlockRegistry::vanilla()
        }

        fn borders(&self, chunk: (i32, i32)) -> Option<&Borders> {
            self.0.borders().filter(|_| chunk == (0, 0))
        }
    }

    /// Three border blocks in a row at x 6 and y 20.
    fn row() -> One {
        let border = BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:border_block")
            .unwrap();
        let mut chunk = Chunk::new(0, 0);
        for z in 4..=6 {
            chunk.set_block(6, 20, z, border);
        }
        One(chunk)
    }

    /// One alone is as wide.
    #[test]
    fn a_border_block_alone_is_a_full_block_wide() {
        let One(mut chunk) = row();
        for z in [4, 6] {
            chunk.set_block(6, 20, z, *crate::world::chunk::blocks::AIR);
        }
        let world = One(chunk);
        for (z, passes) in [(4.6, false), (5.5, false), (6.4, false), (6.5, true)] {
            let cow = Aabb::from_feet(DVec3::new(4.0, 23.0, z), 0.9, 1.3);
            let moved = move_aabb(&world, cow, EAST, 0.0, false).moved;
            assert_eq!(moved == EAST, passes, "z {z}");
        }
    }

    const EAST: DVec3 = DVec3::new(4.0, 0.0, 0.0);

    /// As recorded: a cow stops at 5.55 before a block at 6, at the height of the row,
    /// 3 above and 5 below it; an arrow only at its height.
    #[test]
    fn bodies_stop_at_the_full_block_at_any_height() {
        let world = row();
        for y in [15.0, 20.0, 23.0, 120.0, -39.0] {
            let feet = DVec3::new(4.0, y, 5.5);
            let cow = Aabb::from_feet(feet, 0.9, 1.3);
            let moved = move_aabb(&world, cow, EAST, 0.5625, true);
            let at = moved.aabb.feet().x;
            assert!((at - 5.55).abs() < 1.0e-9, "y {y}: {at}");
            assert!(stops(|chunk| world.borders(chunk), cow, EAST));
            // And from the other side.
            let feet = DVec3::new(9.0, y, 5.5);
            let moved = move_aabb(&world, Aabb::from_feet(feet, 0.9, 1.3), -EAST, 0.0, true);
            let at = moved.aabb.feet().x;
            assert!((at - 7.45).abs() < 1.0e-9, "y {y}: {at}");

            let arrow = Aabb::from_feet(DVec3::new(4.0, y + 0.3, 5.5), 0.1, 0.1);
            let flown = fly_aabb(&world, arrow, EAST, &[]);
            assert_eq!(flown.moved != EAST, y == 20.0, "y {y}: {flown:?}");
            if y == 20.0 {
                assert!((flown.aabb.max.x - 6.0).abs() < 1.0e-9, "at the edge");
            }
        }
    }

    /// Nobody stands on it, falls onto it or is caught in it, and past the end of the
    /// row the way is free.
    #[test]
    fn a_wall_holds_nobody_who_is_in_it_or_beside_it() {
        let world = row();
        let cow = |x: f64, y: f64, z: f64| Aabb::from_feet(DVec3::new(x, y, z), 0.9, 1.3);
        let down = DVec3::NEG_Y * 3.0;
        for x in [5.55, 6.5] {
            let fallen = move_aabb(&world, cow(x, 40.0, 5.5), down, 0.0, false);
            assert_eq!((fallen.moved, fallen.on_ground), (down, false), "{x}");
        }
        let out = move_aabb(&world, cow(6.5, 40.0, 5.5), EAST, 0.0, false);
        assert_eq!(out.moved, EAST);
        let past = cow(4.0, 20.0, 8.5);
        assert_eq!(move_aabb(&world, past, EAST, 0.0, false).moved, EAST);
        assert!(!stops(|chunk| world.borders(chunk), past, EAST));
    }

    /// Without a border block a chunk has no walls, and with the last one its wall goes.
    #[test]
    fn a_chunk_keeps_which_columns_have_one() {
        let One(mut chunk) = row();
        let columns = *chunk.borders().unwrap();
        assert!((0..16).all(|z| columns[z] == if (4..=6).contains(&z) { 1 << 6 } else { 0 }));
        assert_eq!(chunk.clone().borders(), Some(&columns));
        let border = chunk.get_block(6, 20, 4);
        chunk.set_block(6, 90, 4, border);
        let air = *crate::world::chunk::blocks::AIR;
        for z in 4..=6 {
            assert!(chunk.borders().is_some());
            chunk.set_block(6, 20, z, air);
        }
        assert_eq!(chunk.borders().unwrap()[4], 1 << 6, "the one above");
        chunk.set_block(6, 90, 4, air);
        assert_eq!(chunk.borders(), None);
        chunk.fill_subchunk_solid(3, border);
        assert_eq!(chunk.borders(), Some(&[u16::MAX; 16]));
        chunk.fill_subchunk_solid(3, air);
        assert_eq!(chunk.borders(), None);
    }
}
