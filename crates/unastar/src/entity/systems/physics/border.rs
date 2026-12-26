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

/// How deep a body may be in `wall` and still only touch it: more than positions round
/// at that distance from the middle of the world, theirs in 32 bits (a step is 0.002 at
/// 16,384) and what the simulation of players lets pass on top. Nobody gets deeper by
/// creeping, as this is not for each move but for where it ends.
fn touch(wall: &Aabb) -> f64 {
    let far = [wall.min.x, wall.max.x, wall.min.z, wall.max.z]
        .into_iter()
        .fold(0.0, |far: f64, face| far.max(face.abs()));
    (4.0 * far * f64::from(f32::EPSILON)).max(1.0e-4)
}

/// Calls `each` with the full column, as high as `area` and a block more both ways, of
/// every border block `area` reaches into. Without a top to stand on or an underside
/// within `area`.
fn columns<'a>(
    borders: impl Fn((i32, i32)) -> Option<&'a Borders>,
    area: &Aabb,
    mut each: impl FnMut(Aabb),
) {
    let (min, max) = (area.min.floor().as_ivec3(), area.max.floor().as_ivec3());
    for cx in min.x >> 4..=max.x >> 4 {
        for cz in min.z >> 4..=max.z >> 4 {
            let Some(columns) = borders((cx, cz)) else {
                continue;
            };
            for z in min.z.max(cz * 16)..=max.z.min(cz * 16 + 15) {
                for x in min.x.max(cx * 16)..=max.x.min(cx * 16 + 15) {
                    if columns[(z & 15) as usize] & (1 << (x & 15)) != 0 {
                        let (x, z) = (f64::from(x), f64::from(z));
                        each(Aabb::new(
                            DVec3::new(x, area.min.y - 1.0, z),
                            DVec3::new(x + 1.0, area.max.y + 1.0, z + 1.0),
                        ));
                    }
                }
            }
        }
    }
}

/// Whether the middle of `body` is in `wall`.
fn within(body: &Aabb, wall: &Aabb) -> bool {
    let middle = (body.min + body.max) / 2.0;
    (wall.min.x < middle.x && middle.x < wall.max.x)
        && (wall.min.z < middle.z && middle.z < wall.max.z)
}

/// How deep `body` is in `wall`: the shortest way out along an axis, none or less for one
/// that is not in it.
fn depth(body: &Aabb, wall: &Aabb) -> f64 {
    let x = (body.max.x - wall.min.x).min(wall.max.x - body.min.x);
    let z = (body.max.z - wall.min.z).min(wall.max.z - body.min.z);
    x.min(z)
}

/// How far `body` is over the west, east, north and south face of `wall`, of those faces
/// its middle is not behind.
fn over(body: &Aabb, wall: &Aabb) -> [Option<f64>; 4] {
    let middle = (body.min + body.max) / 2.0;
    [
        (middle.x <= wall.min.x).then_some(body.max.x - wall.min.x),
        (middle.x >= wall.max.x).then_some(wall.max.x - body.min.x),
        (middle.z <= wall.min.z).then_some(body.max.z - wall.min.z),
        (middle.z >= wall.max.z).then_some(wall.max.z - body.min.z),
    ]
}

/// How deep `body` is in the walls it reaches into without its middle, over the faces of
/// each side: the nearest one of every wall.
fn reaches<'a>(borders: impl Fn((i32, i32)) -> Option<&'a Borders>, body: &Aabb) -> [f64; 4] {
    let mut reaches = [0.0_f64; 4];
    columns(borders, body, |wall| {
        let nearest = over(body, &wall)
            .into_iter()
            .enumerate()
            .filter_map(|(side, over)| Some((side, over?)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((side, over)) = nearest.filter(|_| depth(body, &wall) > 0.0) {
            reaches[side] = reaches[side].max(over);
        }
    });
    reaches
}

/// `wall` as it is to a `body` whose middle is not in it, and that `reaches` into walls:
/// so much is taken away on the sides it stands, so that it gets no deeper but can go
/// back, and along to the next block of the wall.
fn held_off(body: &Aabb, reaches: &[f64; 4], mut wall: Aabb) -> Aabb {
    /// What is left of a wall at least that a wide body covers.
    const THICK: f64 = 0.5;
    let over = over(body, &wall);
    let is_in = |side: usize| over[side].is_some_and(|over| over > 0.0 && over <= reaches[side]);
    if is_in(0) {
        wall.min.x = body.max.x;
        wall.max.x = wall.max.x.max(wall.min.x + THICK);
    }
    if is_in(1) {
        wall.max.x = body.min.x;
        wall.min.x = wall.min.x.min(wall.max.x - THICK);
    }
    if is_in(2) {
        wall.min.z = body.max.z;
        wall.max.z = wall.max.z.max(wall.min.z + THICK);
    }
    if is_in(3) {
        wall.max.z = body.min.z;
        wall.min.z = wall.min.z.min(wall.max.z - THICK);
    }
    wall
}

/// Give `add` the wall of every column with a border block that `area` reaches into, by
/// what `borders` says of each chunk. A column that the middle of `body` is in does not
/// hold it: it can always walk out. One it only reaches into lets it no deeper
/// ([`held_off`]).
pub(crate) fn walls<'a>(
    borders: impl Fn((i32, i32)) -> Option<&'a Borders>,
    body: &Aabb,
    area: &Aabb,
    mut add: impl FnMut(Aabb),
) {
    let mut found = Vec::new();
    columns(&borders, area, |wall| {
        if !within(body, &wall) {
            found.push(wall);
        }
    });
    if found.is_empty() {
        return;
    }
    let reaches = reaches(&borders, body);
    for wall in found {
        let wall = held_off(body, &reaches, wall);
        if wall.intersects(area) {
            add(wall);
        }
    }
}

/// Whether a chunk that `area` reaches into has a border block at all.
pub(crate) fn near<'a>(borders: impl Fn((i32, i32)) -> Option<&'a Borders>, area: &Aabb) -> bool {
    let (min, max) = (area.min.floor().as_ivec3(), area.max.floor().as_ivec3());
    (min.x >> 4..=max.x >> 4)
        .any(|cx| (min.z >> 4..=max.z >> 4).any(|cz| borders((cx, cz)).is_some()))
}

/// Whether a wall stops `body` on its way `by`, whatever else is there: it gets round
/// none, neither first along one axis nor first along the other, or it ends deeper in one
/// than it was and than [`touch`] allows.
pub(crate) fn stops<'a>(
    borders: impl Fn((i32, i32)) -> Option<&'a Borders>,
    body: Aabb,
    by: DVec3,
) -> bool {
    let by = by.with_y(0.0);
    let end = body.offset(by);
    let mut boxes = Vec::new();
    columns(&borders, &body.expand_towards(by), |wall| {
        if !within(&body, &wall) {
            boxes.push(wall);
        }
    });
    if boxes.is_empty() {
        return false;
    }
    let reaches = reaches(&borders, &body);
    let deepest = reaches.into_iter().fold(0.0, f64::max);
    let most = boxes.iter().map(touch).fold(0.0, f64::max);
    if boxes
        .iter()
        .any(|wall| depth(&end, wall) > deepest.max(most))
    {
        return true;
    }
    for wall in &mut boxes {
        *wall = held_off(&body, &reaches, *wall);
    }
    let blocked = |first: DVec3| {
        let (there, a) = clip_sequence(&boxes, body, first);
        a.distance(first) > most || {
            let then = by - first;
            clip_sequence(&boxes, there, then).1.distance(then) > most
        }
    };
    blocked(by.with_z(0.0)) && blocked(by.with_x(0.0))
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

    /// One that is in a wall by less than half of itself gets no deeper, however small its
    /// steps, along it or not, but back; a wide one that covers the wall neither. Above the
    /// row: at its height the blocks themselves stop who is in them, as any block does.
    #[test]
    fn nobody_creeps_into_a_wall() {
        let world = row();
        let borders = |chunk| world.borders(chunk);
        let stops = |body, by| super::stops(borders, body, by);
        for deep in [0.0, 5.0e-5, 9.0e-4, 0.1, 0.29] {
            let body = Aabb::from_feet(DVec3::new(5.7 + deep, 40.0, 5.5), 0.6, 1.8);
            for by in [9.0e-4, 0.05, 0.5, 4.0] {
                let by = DVec3::X * by;
                assert!(stops(body, by), "{deep} {by}");
                let moved = move_aabb(&world, body, by, 0.0, false).moved;
                assert!(moved.x.abs() < 1.0e-9, "{deep} {by}: {moved}");
                assert!(!stops(body, -by), "{deep} {by}");
                assert_eq!(move_aabb(&world, body, -by, 0.0, false).moved, -by);
            }
            let along = DVec3::Z * 0.5;
            assert!(!stops(body, along), "{deep}");
            assert_eq!(move_aabb(&world, body, along, 0.0, false).moved, along);
        }
        let mut at = 5.7;
        for _ in 0..1000 {
            let body = Aabb::from_feet(DVec3::new(at, 40.0, 5.5), 0.6, 1.8);
            if !stops(body, DVec3::X * 3.0e-5) {
                at += 3.0e-5;
            }
        }
        assert!(at <= 5.7 + 1.0e-4 + 1.0e-9, "{at}");
        let wide = Aabb::from_feet(DVec3::new(5.5, 40.0, 5.5), 4.0, 4.0);
        assert!(stops(wide, EAST));
        assert_eq!(move_aabb(&world, wide, EAST, 0.0, false).moved.x, 0.0);
        // Round the end of the row is no way through it.
        let corner = Aabb::from_feet(DVec3::new(5.5, 40.0, 7.4), 0.6, 1.8);
        assert!(!stops(corner, DVec3::new(0.6, 0.0, 0.6)));
        assert!(!stops(corner, DVec3::new(0.6, 0.0, -0.05)));
        assert!(stops(corner, DVec3::new(0.6, 0.0, -0.6)));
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
