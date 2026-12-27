//! Chunk sampling keeps interpolation at its graph markers, before downstream nonlinear operations.

use super::{Overworld, eval::V};
use crate::native_density::interpolate_bulk_4;
use crate::overworld_settings::{HEIGHT, MIN_Y};

impl Overworld {
    /// Visit four successive block densities at a time, from a chunk's block origin.
    pub fn fill_density(&self, x: i32, z: i32, mut set: impl FnMut(u8, i32, u8, [f64; 4])) {
        let mut r = self.registers();
        let graph = &self.router.graph;
        let across = 16 / self.width + 1;
        let rows = HEIGHT as usize / self.height + 1;
        let index = |gx: usize, gz: usize, source: usize, gy: usize| {
            ((gx * across + gz) * self.material.sources.len() + source) * rows + gy
        };
        let mut grid = vec![0.; across * across * rows * self.material.sources.len()];
        for gx in 0..across {
            for gz in 0..across {
                let (bx, bz) = (x + (gx * self.width) as i32, z + (gz * self.width) as i32);
                graph.run(&self.corners.column, &mut r, bx, [0; 4], bz);
                for gy in (0..rows).step_by(4) {
                    let ys = std::array::from_fn(|lane| MIN_Y + ((gy + lane) * self.height) as i32);
                    graph.run(&self.corners.batch, &mut r, bx, ys, bz);
                    for (source, &id) in self.material.sources.iter().enumerate() {
                        let offset = index(gx, gz, source, gy);
                        let count = (rows - gy).min(4);
                        grid[offset..offset + count].copy_from_slice(&r[id].as_array()[..count]);
                    }
                }
            }
        }
        for dx in 0..16 {
            for dz in 0..16 {
                let (bx, bz) = (x + dx as i32, z + dz as i32);
                let (gx, gz) = (dx / self.width, dz / self.width);
                let tx = (dx % self.width) as f64 / self.width as f64;
                let tz = V::splat((dz % self.width) as f64 / self.width as f64);
                graph.run(&self.material.column, &mut r, bx, [0; 4], bz);
                for dy in (0..HEIGHT as usize).step_by(4) {
                    let ys = std::array::from_fn(|lane| MIN_Y + (dy + lane) as i32);
                    let ty = V::from_array(std::array::from_fn(|lane| {
                        ((dy + lane) % self.height) as f64 / self.height as f64
                    }));
                    for (source, &id) in self.material.sources.iter().enumerate() {
                        let at = |u, w| index(u, w, source, dy / self.height);
                        let (a, b) = (at(gx, gz), at(gx, gz + 1));
                        let (c, d) = (at(gx + 1, gz), at(gx + 1, gz + 1));
                        let corners = [
                            grid[a],
                            grid[b],
                            grid[a + 1],
                            grid[b + 1],
                            grid[c],
                            grid[d],
                            grid[c + 1],
                            grid[d + 1],
                        ];
                        r[id] = interpolate_bulk_4(&corners, tx, ty, tz);
                    }
                    graph.run(&self.material.batch, &mut r, bx, ys, bz);
                    set(dx as u8, ys[0], dz as u8, r[self.density].to_array());
                }
            }
        }
    }
}
