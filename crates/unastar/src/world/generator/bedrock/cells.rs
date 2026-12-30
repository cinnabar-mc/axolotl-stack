//! Terrain noise in cells: sampled at their corners, linear in between.

use crate::world::ChunkPos;
use std::simd::f64x4;
use unastar_noise::BlendedNoise;

/// Size of the cells in blocks; they start at y 0.
#[derive(Clone, Copy)]
pub(super) struct Cells {
    pub(super) width: usize,
    pub(super) height: usize,
}

impl Cells {
    /// Both dimensions sample four heights at a time, then the top boundary.
    pub(super) fn samples<const LAYERS: usize>(
        self,
        noise: &BlendedNoise,
        x: i32,
        z: i32,
    ) -> [f64; LAYERS] {
        let (x, z) = (f64::from(x), f64::from(z));
        let height = |layer: usize| (layer * self.height) as f64;
        let mut samples = [0.0; LAYERS];
        let (batches, tail) = samples.as_chunks_mut::<4>();
        for (i, batch) in batches.iter_mut().enumerate() {
            let y = f64x4::from_array(std::array::from_fn(|lane| height(i * 4 + lane)));
            *batch = noise.sample_java_4(x, y, z).to_array();
        }
        for (i, sample) in tail.iter_mut().enumerate() {
            *sample = noise.sample_java(x, height(batches.len() * 4 + i), z);
        }
        samples
    }

    /// `each(x, y, z, density)` for every block of a chunk, `x` and `z` inside
    /// it. `corner(x, z)` gives the samples above a block column, from y 0.
    pub(super) fn chunk<const LAYERS: usize>(
        self,
        pos: ChunkPos,
        corner: impl Fn(i32, i32) -> [f64; LAYERS],
        mut each: impl FnMut(u8, i16, u8, f64),
    ) {
        let side = 16 / self.width + 1;
        let corners: Vec<[f64; LAYERS]> = (0..side * side)
            .map(|i| {
                corner(
                    pos.x * 16 + (i % side * self.width) as i32,
                    pos.z * 16 + (i / side * self.width) as i32,
                )
            })
            .collect();
        for z in 0..16 {
            for x in 0..16 {
                let first = z / self.width * side + x / self.width;
                let cell = [first, first + 1, first + side, first + side + 1].map(|i| &corners[i]);
                let column = self.between(cell, x % self.width, z % self.width);
                for (y, density) in column.enumerate() {
                    each(x as u8, y as i16, z as u8, density);
                }
            }
        }
    }

    /// The densities of one block column, from y 0.
    pub(super) fn column<const LAYERS: usize>(
        self,
        x: i32,
        z: i32,
        corner: impl Fn(i32, i32) -> [f64; LAYERS],
    ) -> impl ExactSizeIterator<Item = f64> + DoubleEndedIterator {
        let width = self.width as i32;
        let (in_x, in_z) = (x.rem_euclid(width), z.rem_euclid(width));
        let (x, z) = (x - in_x, z - in_z);
        let cell =
            [(0, 0), (width, 0), (0, width), (width, width)].map(|(dx, dz)| corner(x + dx, z + dz));
        self.between(cell.each_ref(), in_x as usize, in_z as usize)
    }

    /// The densities of a column inside a cell, whose corners are given in the
    /// order (x, z), (x + 1, z), (x, z + 1), (x + 1, z + 1).
    fn between<const LAYERS: usize>(
        self,
        corners: [&[f64; LAYERS]; 4],
        in_x: usize,
        in_z: usize,
    ) -> impl ExactSizeIterator<Item = f64> + DoubleEndedIterator + use<LAYERS> {
        let part = |blocks: usize, of: usize| blocks as f64 / of as f64;
        let lerp = |t: f64, a: f64, b: f64| a + t * (b - a);
        let (tx, tz) = (part(in_x, self.width), part(in_z, self.width));
        let layers: [f64; LAYERS] = std::array::from_fn(|layer| {
            let [a, b, c, d] = corners.map(|corner| corner[layer]);
            lerp(tz, lerp(tx, a, b), lerp(tx, c, d))
        });
        let height = self.height;
        (0..(LAYERS - 1) * height).map(move |y| {
            let layer = y / height;
            lerp(part(y % height, height), layers[layer], layers[layer + 1])
        })
    }
}
