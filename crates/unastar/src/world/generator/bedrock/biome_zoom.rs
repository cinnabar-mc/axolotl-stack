//! From the biomes of the climate to those of the blocks.
//!
//! BDS asks its climate for a biome every 8 blocks in each direction and gives a block the biome of the nearest of the 8
//! points around it. A point does not lie on its corner: it is moved by up to 0.45 cells along each axis, by Java's 48-bit
//! random at the corner's position ([`get_seed`]) under the low half of the world seed. That is what makes borders ragged.
//!
//! Java does the same with cells of 4 blocks, moved by half a cell, and another random. Measured on 2,806 whole chunks
//! BDS 1.26.51 saved at the seeds 12345 and 1: 99.97 % of 89 million blocks, all but 29 chunks to the block. There a climate
//! value lies on the edge between two biomes.

use unastar_noise::xoroshiro::{JavaRandom, get_seed};

use crate::world::ChunkPos;
use crate::world::chunk::MIN_Y;
use crate::world::generator::proto::{QUARTS_Y, QuartBiomes, SectionBiomes};

/// Side of a cell in blocks.
pub(super) const CELL: i32 = 8;
/// Corners of a chunk's cells: along x and z, and along y.
pub(super) const CORNERS: usize = 3;
pub(super) const CORNERS_Y: usize = QUARTS_Y / 2 + 1;
/// The corners' biomes, x first, then z, then y.
pub(super) type Corners = [[[u16; CORNERS_Y]; CORNERS]; CORNERS];

pub(super) struct BiomeZoom {
    seed: i64,
}

/// The eight corners of a cell, in the order in which the first of the nearest wins.
fn corner(index: usize) -> [i32; 3] {
    [index >> 2 & 1, index >> 1 & 1, index & 1].map(|bit| bit as i32)
}

impl BiomeZoom {
    /// BDS mixes in the low half of the world seed, without a sign.
    pub(super) fn new(level_seed: u32) -> Self {
        Self {
            seed: level_seed.into(),
        }
    }

    /// Where the point of the corner at `cell` lies, in cells from that corner's cell `offset`.
    fn point(&self, cell: [i32; 3], offset: [i32; 3]) -> [f64; 3] {
        let [x, y, z] = std::array::from_fn(|axis| cell[axis] + offset[axis]);
        let mut random = JavaRandom::from_seed(get_seed(x, y, z) ^ self.seed);
        offset.map(|offset| f64::from(offset) - (f64::from(random.next_float()) - 0.5) * 0.9)
    }

    fn points(&self, cell: [i32; 3]) -> [[f64; 3]; 8] {
        std::array::from_fn(|index| self.point(cell, corner(index)))
    }

    /// The nearest of `points` to the block `inside` its cell.
    fn nearest(points: &[[f64; 3]; 8], inside: [i32; 3]) -> usize {
        let at = inside.map(|block| f64::from(block) / f64::from(CELL));
        let mut best = (f64::INFINITY, 0);
        for (index, point) in points.iter().enumerate() {
            let away = (0..3).map(|axis| (at[axis] - point[axis]).powi(2)).sum();
            if away < best.0 {
                best = (away, index);
            }
        }
        best.1
    }

    /// The block whose climate decides the biome of the block (`x`, `y`, `z`).
    pub(super) fn source(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        let block = [x, y, z];
        let cell = block.map(|v| v.div_euclid(CELL));
        let nearest = Self::nearest(&self.points(cell), block.map(|v| v.rem_euclid(CELL)));
        let offset = corner(nearest);
        std::array::from_fn(|axis| (cell[axis] + offset[axis]) * CELL)
    }

    /// The biomes of a chunk's blocks from those at its cells' corners. A quart has the biome of its lowest corner.
    pub(super) fn chunk(&self, pos: ChunkPos, corners: &Corners) -> QuartBiomes {
        let mut biomes = QuartBiomes::filled(0);
        let first = [pos.x * 2, MIN_Y / CELL, pos.z * 2];
        for section in 0..QUARTS_Y / 4 {
            let mut blocks = SectionBiomes::filled(0);
            let mut mixed = false;
            for index in 0..8 {
                let at = corner(index);
                let [cx, cy, cz] = [at[0], section as i32 * 2 + at[1], at[2]];
                let ids: [u16; 8] = std::array::from_fn(|index| {
                    let [dx, dy, dz] = corner(index);
                    corners[(cx + dx) as usize][(cz + dz) as usize][(cy + dy) as usize]
                });
                let same = ids.iter().all(|&id| id == ids[0]);
                mixed |= same.then_some(ids[0]) != Some(corners[0][0][section * 2]);
                let points =
                    (!same).then(|| self.points([first[0] + cx, first[1] + cy, first[2] + cz]));
                for y in 0..CELL {
                    for z in 0..CELL {
                        for x in 0..CELL {
                            let id = points
                                .map_or(ids[0], |points| ids[Self::nearest(&points, [x, y, z])]);
                            let block = [at[0] * CELL + x, at[1] * CELL + y, at[2] * CELL + z];
                            blocks.set(block.map(|v| v as usize), id);
                        }
                    }
                }
            }
            if mixed {
                biomes.set_section(section, blocks);
            } else {
                biomes.fill_section(section, corners[0][0][section * 2]);
            }
        }
        biomes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a chunk's blocks have is what each block has when it is asked for alone.
    #[test]
    fn a_block_has_the_same_biome_alone_and_in_its_chunk() {
        let zoom = BiomeZoom::new(12345);
        let pos = ChunkPos::new(-3, 7);
        let id = |[x, y, z]: [i32; 3]| ((x * 31 + y * 17 + z * 7).rem_euclid(5)) as u16;
        let corners: Corners = std::array::from_fn(|x| {
            std::array::from_fn(|z| {
                std::array::from_fn(|y| {
                    let at = [pos.x * 2 + x as i32, y as i32 - 8, pos.z * 2 + z as i32];
                    id(at.map(|v| v * CELL))
                })
            })
        });
        let biomes = zoom.chunk(pos, &corners);
        for y in (-64..320).step_by(3) {
            for z in 0..16 {
                for x in 0..16 {
                    let alone = id(zoom.source(pos.x * 16 + x, y, pos.z * 16 + z));
                    assert_eq!(biomes.at_block(x as u8, y, z as u8), alone, "{x} {y} {z}");
                }
            }
        }
        assert_eq!(biomes.get(1, 5, 2), biomes.at_block(4, -44, 8));
    }
}
