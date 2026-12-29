//! Chunk sampling keeps interpolation at its graph markers, before downstream nonlinear operations.
//!
//! Includes pre-sky-top layer pruning, 8-corner cell interval proving, and a thread-safe
//! sharded cache for chunk-boundary corner columns shared between adjacent chunks.

use super::{
    Overworld,
    compile::{Graph, Id},
    eval::{Scratch, V},
    interval::Interval,
};
use crate::native_density::interpolate_bulk_4;
use crate::overworld_settings::{HEIGHT, MIN_Y};
use std::sync::Mutex;

const CACHE_SHARDS: usize = 32;
const SETS_PER_SHARD: usize = 16;
const WAYS: usize = 2;
const MAX_CACHED_COL_LEN: usize = 4096;

/// Base terrain material produced by [`Overworld::fill_cells`] and [`Overworld::fill_blocks`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TerrainBlock {
    Air = 0,
    Stone = 1,
    Water = 2,
    Bedrock = 3,
}

/// Axis-aligned block box inside a single chunk (`x0..x1`, `y0..y1`, `z0..z1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellBox {
    pub x0: u8,
    pub x1: u8,
    pub y0: i32,
    pub y1: i32,
    pub z0: u8,
    pub z1: u8,
}

/// Output item emitted by [`Overworld::fill_cells`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellWrite {
    /// A proven uniform block box (`x0..x1`, `y0..y1`, `z0..z1`).
    Box(CellBox, TerrainBlock),
    /// A single block from a mixed cell that straddles the density threshold.
    Block {
        x: u8,
        y: i32,
        z: u8,
        block: TerrainBlock,
    },
}

/// Uniform sign proof for a cell or full Y-layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CellKind {
    /// Every block density in the region is strictly `> 0.0`.
    Solid,
    /// Every block density in the region is `<= 0.0`.
    NonSolid,
}

/// Static Y-layer proofs derived from interval propagation over the compiled density graph.
pub(super) struct LayerSummary {
    pub layer_proven: Vec<Option<CellKind>>,
    pub row_needed: Vec<bool>,
    pub pre_sky_top_y: i32,
}

impl LayerSummary {
    /// Analyze every vertical cell layer `[MIN_Y + cy*height, MIN_Y + (cy+1)*height]`
    /// to identify statically proven solid/non-solid layers and the `pre_sky_top` cutoff.
    pub(super) fn analyze(graph: &Graph, density: Id, height: usize, sea_level: i32) -> Self {
        let cells_y = HEIGHT as usize / height;
        let rows = cells_y + 1;
        let mut layer_proven = Vec::with_capacity(cells_y);
        for cy in 0..cells_y {
            let y0 = MIN_Y + (cy * height) as i32;
            let y1 = y0 + height as i32;
            // Include both the bottom corner `y0` and top corner `y1` so any `Op::Interpolate`
            // inside cell `cy` is soundly bounded across the entire cell.
            let bounds = graph.all_intervals(Some((f64::from(y0), f64::from(y1))));
            let d = bounds[density];
            let proven = if d.is_strictly_positive() {
                Some(CellKind::Solid)
            } else if d.is_non_positive() {
                Some(CellKind::NonSolid)
            } else {
                None
            };
            layer_proven.push(proven);
        }

        let mut row_needed = vec![false; rows];
        for (gy, needed) in row_needed.iter_mut().enumerate() {
            let below = gy > 0 && layer_proven[gy - 1].is_none();
            let above = gy < cells_y && layer_proven[gy].is_none();
            *needed = below || above;
        }

        let mut sky_top_cell = cells_y;
        while sky_top_cell > 0 {
            let cy = sky_top_cell - 1;
            let y0 = MIN_Y + (cy * height) as i32;
            if layer_proven[cy] == Some(CellKind::NonSolid) && y0 >= sea_level && y0 > MIN_Y {
                sky_top_cell = cy;
            } else {
                break;
            }
        }
        let pre_sky_top_y = MIN_Y + (sky_top_cell * height) as i32;

        Self {
            layer_proven,
            row_needed,
            pre_sky_top_y,
        }
    }
}

struct CachedColumn {
    bx: i32,
    bz: i32,
    /// `true` if all `rows` were evaluated; `false` if only `row_needed` rows were evaluated.
    full: bool,
    data: Box<[f64]>,
}

#[derive(Default)]
struct CacheSet {
    entries: [Option<CachedColumn>; WAYS],
    victim: u8,
}

struct CacheShard {
    sets: [CacheSet; SETS_PER_SHARD],
}

impl Default for CacheShard {
    fn default() -> Self {
        Self {
            sets: std::array::from_fn(|_| CacheSet::default()),
        }
    }
}

/// Thread-safe, bounded-memory, 32-shard cache of chunk-boundary corner columns.
///
/// Only columns on chunk boundaries (`(bx & 15) == 0 || (bz & 15) == 0`) are cached,
/// avoiding lock contention and cache pollution for chunk-interior columns while saving
/// up to 36% of corner evaluations across neighboring chunks.
pub(super) struct CornerColumnCache {
    col_len: usize,
    shards: Option<Box<[Mutex<CacheShard>]>>,
}

impl CornerColumnCache {
    pub(super) fn new(col_len: usize) -> Self {
        let shards = if col_len == 0 || col_len > MAX_CACHED_COL_LEN {
            None
        } else {
            let v: Vec<Mutex<CacheShard>> = (0..CACHE_SHARDS)
                .map(|_| Mutex::new(CacheShard::default()))
                .collect();
            Some(v.into_boxed_slice())
        };
        Self { col_len, shards }
    }

    #[inline]
    fn is_boundary(bx: i32, bz: i32) -> bool {
        (bx & 15) == 0 || (bz & 15) == 0
    }

    #[inline]
    fn hash(bx: i32, bz: i32) -> usize {
        let mut h = (bx as u32 as u64) | ((bz as u32 as u64) << 32);
        h ^= h >> 30;
        h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
        (h ^ (h >> 31)) as usize
    }

    /// Look up a cached boundary column. Returns `true` and populates `dst` on a hit.
    #[inline]
    fn get(&self, bx: i32, bz: i32, require_full: bool, dst: &mut [f64]) -> bool {
        let Some(shards) = &self.shards else {
            return false;
        };
        if !Self::is_boundary(bx, bz) || dst.len() != self.col_len {
            return false;
        }
        let h = Self::hash(bx, bz);
        let shard_idx = h & (CACHE_SHARDS - 1);
        let set_idx = (h >> 5) & (SETS_PER_SHARD - 1);
        let Ok(shard) = shards[shard_idx].lock() else {
            return false;
        };
        for entry in shard.sets[set_idx].entries.iter().flatten() {
            if entry.bx == bx && entry.bz == bz && (!require_full || entry.full) {
                dst.copy_from_slice(&entry.data);
                return true;
            }
        }
        false
    }

    /// Insert or upgrade a cached boundary column. Reuses evicted buffers to avoid allocations.
    #[inline]
    fn put(&self, bx: i32, bz: i32, full: bool, src: &[f64]) {
        let Some(shards) = &self.shards else {
            return;
        };
        if !Self::is_boundary(bx, bz) || src.len() != self.col_len {
            return;
        }
        let h = Self::hash(bx, bz);
        let shard_idx = h & (CACHE_SHARDS - 1);
        let set_idx = (h >> 5) & (SETS_PER_SHARD - 1);
        let Ok(mut shard) = shards[shard_idx].lock() else {
            return;
        };
        let set = &mut shard.sets[set_idx];
        for slot in &mut set.entries {
            if let Some(entry) = slot
                && entry.bx == bx
                && entry.bz == bz
            {
                if full && !entry.full {
                    entry.data.copy_from_slice(src);
                    entry.full = true;
                }
                return;
            }
        }
        if let Some(empty) = set.entries.iter_mut().find(|slot| slot.is_none()) {
            *empty = Some(CachedColumn {
                bx,
                bz,
                full,
                data: src.to_vec().into_boxed_slice(),
            });
            return;
        }
        let victim_idx = usize::from(set.victim & 1);
        set.victim ^= 1;
        if let Some(entry) = &mut set.entries[victim_idx] {
            entry.bx = bx;
            entry.bz = bz;
            entry.full = full;
            entry.data.copy_from_slice(src);
        }
    }
}

#[inline]
fn classify_block(y: i32, density: f64, sea_level: i32) -> TerrainBlock {
    if y == MIN_Y {
        TerrainBlock::Bedrock
    } else if density > 0.0 {
        TerrainBlock::Stone
    } else if y < sea_level {
        TerrainBlock::Water
    } else {
        TerrainBlock::Air
    }
}

/// Emit one or more uniform-block [`CellBox`]es covering `[x0..x1, y0..y1, z0..z1]`,
/// splitting cleanly at `MIN_Y + 1` (bedrock floor) and `sea_level` (water/air boundary).
#[inline]
#[allow(clippy::too_many_arguments)]
fn emit_proven_box(
    x0: u8,
    x1: u8,
    y0: i32,
    y1: i32,
    z0: u8,
    z1: u8,
    kind: CellKind,
    sea_level: i32,
    emit: &mut impl FnMut(CellWrite),
) {
    let mut cur_y = y0;
    if cur_y == MIN_Y {
        emit(CellWrite::Box(
            CellBox {
                x0,
                x1,
                y0: MIN_Y,
                y1: MIN_Y + 1,
                z0,
                z1,
            },
            TerrainBlock::Bedrock,
        ));
        cur_y = MIN_Y + 1;
    }
    if cur_y >= y1 {
        return;
    }
    match kind {
        CellKind::Solid => {
            emit(CellWrite::Box(
                CellBox {
                    x0,
                    x1,
                    y0: cur_y,
                    y1,
                    z0,
                    z1,
                },
                TerrainBlock::Stone,
            ));
        }
        CellKind::NonSolid => {
            if y1 <= sea_level {
                emit(CellWrite::Box(
                    CellBox {
                        x0,
                        x1,
                        y0: cur_y,
                        y1,
                        z0,
                        z1,
                    },
                    TerrainBlock::Water,
                ));
            } else if cur_y >= sea_level {
                emit(CellWrite::Box(
                    CellBox {
                        x0,
                        x1,
                        y0: cur_y,
                        y1,
                        z0,
                        z1,
                    },
                    TerrainBlock::Air,
                ));
            } else {
                emit(CellWrite::Box(
                    CellBox {
                        x0,
                        x1,
                        y0: cur_y,
                        y1: sea_level,
                        z0,
                        z1,
                    },
                    TerrainBlock::Water,
                ));
                emit(CellWrite::Box(
                    CellBox {
                        x0,
                        x1,
                        y0: sea_level,
                        y1,
                        z0,
                        z1,
                    },
                    TerrainBlock::Air,
                ));
            }
        }
    }
}

impl Overworld {
    /// Lowest Y above which every block is statically proven to be open air.
    pub fn pre_sky_top_y(&self) -> i32 {
        self.layers.pre_sky_top_y
    }

    /// Populate corner columns `(across × across)` into `grid`.
    ///
    /// When `full` is `false`, skips any 4-row SIMD batch where no row is needed by
    /// an unproven vertical layer (including all corner rows above `pre_sky_top_y`).
    fn fill_corner_grid(
        &self,
        x: i32,
        z: i32,
        full: bool,
        scratch: &mut Scratch,
        grid: &mut [f64],
    ) {
        let across = 16 / self.width + 1;
        let rows = HEIGHT as usize / self.height + 1;
        let num_sources = self.material.sources.len();
        if num_sources == 0 {
            return;
        }
        let col_len = num_sources * rows;
        let graph = &self.router.graph;
        let row_needed = &self.layers.row_needed;
        for gx in 0..across {
            for gz in 0..across {
                let col_offset = (gx * across + gz) * col_len;
                let col_slice = &mut grid[col_offset..col_offset + col_len];
                let (bx, bz) = (x + (gx * self.width) as i32, z + (gz * self.width) as i32);
                if self.corner_cache.get(bx, bz, full, col_slice) {
                    continue;
                }
                graph.run(&self.corners.column, scratch, bx, [0; 4], bz);
                for gy in (0..rows).step_by(4) {
                    let count = (rows - gy).min(4);
                    if !full && !(0..count).any(|lane| row_needed[gy + lane]) {
                        continue;
                    }
                    let ys = std::array::from_fn(|lane| MIN_Y + ((gy + lane) * self.height) as i32);
                    graph.run(&self.corners.batch, scratch, bx, ys, bz);
                    for (source, &id) in self.material.sources.iter().enumerate() {
                        let offset = source * rows + gy;
                        col_slice[offset..offset + count]
                            .copy_from_slice(&scratch.regs[id].as_array()[..count]);
                    }
                }
                self.corner_cache.put(bx, bz, full, col_slice);
            }
        }
    }

    /// Visit four successive block densities at a time, from a chunk's block origin.
    ///
    /// Preserves bit-exact `f64` density values while using lazy branch evaluation and
    /// shared chunk-boundary corner-column caching.
    pub fn fill_density(&self, x: i32, z: i32, mut set: impl FnMut(u8, i32, u8, [f64; 4])) {
        let mut scratch = self.scratch();
        let graph = &self.router.graph;
        let across = 16 / self.width + 1;
        let rows = HEIGHT as usize / self.height + 1;
        let num_sources = self.material.sources.len();
        let index = |gx: usize, gz: usize, source: usize, gy: usize| {
            ((gx * across + gz) * num_sources + source) * rows + gy
        };
        let mut grid = vec![0.; across * across * rows * num_sources];
        self.fill_corner_grid(x, z, true, &mut scratch, &mut grid);
        for dx in 0..16 {
            for dz in 0..16 {
                let (bx, bz) = (x + dx as i32, z + dz as i32);
                let (gx, gz) = (dx / self.width, dz / self.width);
                let tx = (dx % self.width) as f64 / self.width as f64;
                let tz = V::splat((dz % self.width) as f64 / self.width as f64);
                graph.run(&self.material.column, &mut scratch, bx, [0; 4], bz);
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
                        scratch.regs[id] = interpolate_bulk_4(&corners, tx, ty, tz);
                    }
                    graph.run(&self.material.batch, &mut scratch, bx, ys, bz);
                    set(
                        dx as u8,
                        ys[0],
                        dz as u8,
                        scratch.regs[self.density].to_array(),
                    );
                }
            }
        }
    }

    /// Fill base terrain blocks using pre-sky-top pruning and 8-corner cell interval proving.
    ///
    /// Uniform proven regions are emitted via `fill_box` (skipping all per-block interpolation
    /// and density evaluation); only cells whose interval straddles `0.0` evaluate individual
    /// blocks via `set_block`. Every `(dx, y, dz)` in the chunk is covered exactly once.
    pub fn fill_cells(&self, x: i32, z: i32, mut emit: impl FnMut(CellWrite)) {
        let cells_x = 16 / self.width;
        let cells_z = 16 / self.width;
        let cells_y = HEIGHT as usize / self.height;

        // Emit statically proven full-chunk Y layers first, coalescing contiguous layers.
        let mut any_unproven_layer = false;
        let mut cy = 0;
        while cy < cells_y {
            if let Some(kind) = self.layers.layer_proven[cy] {
                let start_cy = cy;
                cy += 1;
                while cy < cells_y && self.layers.layer_proven[cy] == Some(kind) {
                    cy += 1;
                }
                let y0 = MIN_Y + (start_cy * self.height) as i32;
                let y1 = MIN_Y + (cy * self.height) as i32;
                emit_proven_box(0, 16, y0, y1, 0, 16, kind, self.sea_level, &mut emit);
            } else {
                any_unproven_layer = true;
                cy += 1;
            }
        }
        if !any_unproven_layer {
            return;
        }

        let mut scratch = self.scratch();
        let graph = &self.router.graph;
        let across = cells_x + 1;
        let rows = cells_y + 1;
        let num_sources = self.material.sources.len();
        let index = |gx: usize, gz: usize, source: usize, gy: usize| {
            ((gx * across + gz) * num_sources + source) * rows + gy
        };
        let mut grid = vec![0.; across * across * rows * num_sources];
        self.fill_corner_grid(x, z, false, &mut scratch, &mut grid);

        let mut cell_bounds = vec![Interval::ANY; graph.ops.len()];
        let mut mixed = [0usize; 96];

        for cx in 0..cells_x {
            let x0 = (cx * self.width) as u8;
            let x1 = x0 + self.width as u8;
            for cz in 0..cells_z {
                let z0 = (cz * self.width) as u8;
                let z1 = z0 + self.width as u8;
                let mut mixed_len = 0usize;

                // Prove each unproven cell from its 8 corners before doing any per-block work.
                for cy in 0..cells_y {
                    if self.layers.layer_proven[cy].is_some() {
                        continue;
                    }
                    let y0 = MIN_Y + (cy * self.height) as i32;
                    let y1 = y0 + self.height as i32;
                    for (source, &id) in self.material.sources.iter().enumerate() {
                        let at = |u, w| index(u, w, source, cy);
                        let (a, b) = (at(cx, cz), at(cx, cz + 1));
                        let (c, d) = (at(cx + 1, cz), at(cx + 1, cz + 1));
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
                        cell_bounds[id] = Interval::from_corners(&corners);
                    }
                    graph.propagate_material_intervals(
                        &self.material.material_ops,
                        &self.material.folded,
                        &mut cell_bounds,
                        (f64::from(y0), f64::from(y1 - 1)),
                    );
                    let d = cell_bounds[self.density];
                    if d.is_strictly_positive() {
                        emit_proven_box(
                            x0,
                            x1,
                            y0,
                            y1,
                            z0,
                            z1,
                            CellKind::Solid,
                            self.sea_level,
                            &mut emit,
                        );
                    } else if d.is_non_positive() {
                        emit_proven_box(
                            x0,
                            x1,
                            y0,
                            y1,
                            z0,
                            z1,
                            CellKind::NonSolid,
                            self.sea_level,
                            &mut emit,
                        );
                    } else {
                        mixed[mixed_len] = cy;
                        mixed_len += 1;
                    }
                }

                if mixed_len == 0 {
                    continue;
                }

                // Only mixed cells execute per-block trilinear interpolation and material ops.
                for lx in 0..self.width {
                    let dx = (cx * self.width + lx) as u8;
                    let bx = x + i32::from(dx);
                    let tx = lx as f64 / self.width as f64;
                    for lz in 0..self.width {
                        let dz = (cz * self.width + lz) as u8;
                        let bz = z + i32::from(dz);
                        let tz = V::splat(lz as f64 / self.width as f64);
                        graph.run(&self.material.column, &mut scratch, bx, [0; 4], bz);
                        for &cy in &mixed[..mixed_len] {
                            let cell_y0 = MIN_Y + (cy * self.height) as i32;
                            for ly in (0..self.height).step_by(4) {
                                let y = cell_y0 + ly as i32;
                                let ys = std::array::from_fn(|lane| y + lane as i32);
                                let ty = V::from_array(std::array::from_fn(|lane| {
                                    (ly + lane) as f64 / self.height as f64
                                }));
                                for (source, &id) in self.material.sources.iter().enumerate() {
                                    let at = |u, w| index(u, w, source, cy);
                                    let (a, b) = (at(cx, cz), at(cx, cz + 1));
                                    let (c, d) = (at(cx + 1, cz), at(cx + 1, cz + 1));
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
                                    scratch.regs[id] = interpolate_bulk_4(&corners, tx, ty, tz);
                                }
                                graph.run(&self.material.batch, &mut scratch, bx, ys, bz);
                                let vals = scratch.regs[self.density].to_array();
                                for (lane, density) in vals.into_iter().enumerate() {
                                    let by = y + lane as i32;
                                    emit(CellWrite::Block {
                                        x: dx,
                                        y: by,
                                        z: dz,
                                        block: classify_block(by, density, self.sea_level),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Fill a flat `16 × HEIGHT × 16` chunk block buffer (`((dx * 16 + dz) * HEIGHT) + (y - MIN_Y)`).
    pub fn fill_blocks(&self, x: i32, z: i32, out: &mut [TerrainBlock]) {
        let height = HEIGHT as usize;
        assert_eq!(
            out.len(),
            16 * 16 * height,
            "chunk block buffer size mismatch"
        );
        self.fill_cells(x, z, |write| match write {
            CellWrite::Box(b, block) => {
                let y0 = (b.y0 - MIN_Y) as usize;
                let y1 = (b.y1 - MIN_Y) as usize;
                for dx in b.x0..b.x1 {
                    for dz in b.z0..b.z1 {
                        let base = (usize::from(dx) * 16 + usize::from(dz)) * height;
                        out[base + y0..base + y1].fill(block);
                    }
                }
            }
            CellWrite::Block {
                x: dx,
                y,
                z: dz,
                block,
            } => {
                let idx = (usize::from(dx) * 16 + usize::from(dz)) * height + (y - MIN_Y) as usize;
                out[idx] = block;
            }
        });
    }

    /// Brute-force unoptimized reference density fill for bit-exact parity tests.
    #[cfg(test)]
    pub(super) fn fill_density_naive(
        &self,
        x: i32,
        z: i32,
        mut set: impl FnMut(u8, i32, u8, [f64; 4]),
    ) {
        let mut r = vec![V::splat(0.); self.router.graph.ops.len()];
        let graph = &self.router.graph;
        let across = 16 / self.width + 1;
        let rows = HEIGHT as usize / self.height + 1;
        let naive_sources = &self.material.naive_sources;
        let (naive_corner_col, naive_corner_batch, _) = graph.plan_naive(naive_sources, false);
        let num_sources = naive_sources.len();
        let index = |gx: usize, gz: usize, source: usize, gy: usize| {
            ((gx * across + gz) * num_sources + source) * rows + gy
        };
        let mut grid = vec![0.; across * across * rows * num_sources];
        for gx in 0..across {
            for gz in 0..across {
                let (bx, bz) = (x + (gx * self.width) as i32, z + (gz * self.width) as i32);
                graph.run_naive(&naive_corner_col, &mut r, bx, [0; 4], bz);
                for gy in (0..rows).step_by(4) {
                    let ys = std::array::from_fn(|lane| MIN_Y + ((gy + lane) * self.height) as i32);
                    graph.run_naive(&naive_corner_batch, &mut r, bx, ys, bz);
                    for (source, &id) in naive_sources.iter().enumerate() {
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
                graph.run_naive(&self.material.naive_column, &mut r, bx, [0; 4], bz);
                for dy in (0..HEIGHT as usize).step_by(4) {
                    let ys = std::array::from_fn(|lane| MIN_Y + (dy + lane) as i32);
                    let ty = V::from_array(std::array::from_fn(|lane| {
                        ((dy + lane) % self.height) as f64 / self.height as f64
                    }));
                    for (source, &id) in naive_sources.iter().enumerate() {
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
                    graph.run_naive(&self.material.naive_batch, &mut r, bx, ys, bz);
                    set(dx as u8, ys[0], dz as u8, r[self.density].to_array());
                }
            }
        }
    }
}
