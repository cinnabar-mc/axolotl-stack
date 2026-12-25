//! Drawing the world on a map.
//!
//! A pixel shows the colour most of its blocks have, seen from above
//! ([`unastar_data::map_colors`]), brighter where the ground rises towards the
//! south and darker where it falls, and darker over deep water. The shades and
//! the reach of [`REACH`] blocks are those of public reference (minecraft.wiki,
//! "Map"); no BDS map was compared.
//!
//! The server draws from its own chunks, [`COLUMNS_PER_TICK`] columns of
//! pixels a tick for each map held, from left to right. A client can neither
//! add a pixel nor make the server load a chunk.

use bevy_ecs::prelude::World;
use unastar_data::map_colors::{self, Paint, Rgb, Tint};

use super::data::{Column, MapData, SIDE, pixel};
use crate::world::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

/// How far around its holder a map is drawn, in blocks.
pub const REACH: i32 = 128;
/// Columns of pixels drawn for one holder in a tick.
pub const COLUMNS_PER_TICK: usize = 8;
/// Blocks looked at for one column of pixels; what is left of it then stays as
/// it is. Only a tower of glass over the whole column needs so many.
const COLUMN_READS: usize = 16 * 1024;
/// Blocks along each side of a pixel that are looked at, at most.
const SAMPLES: i32 = 4;
/// Water this deep is as dark as it gets.
const DEEPEST: u32 = 10;

const LOW: u32 = 180;
const NORMAL: u32 = 220;
const HIGH: u32 = 255;

/// The world as a map sees it.
pub struct Terrain<'w> {
    world: &'w World,
    chunks: &'w ChunkManager,
    /// The chunk last looked at; `None` inside when it is not loaded.
    last: Option<((i32, i32), Option<&'w Chunk>)>,
    /// Blocks looked at so far.
    pub reads: usize,
}

/// What is seen of one block column.
struct Top {
    /// `None` where nothing has a colour.
    color: Option<Rgb>,
    /// How deep the water is, 0 for land.
    depth: u32,
    height: i32,
}

impl<'w> Terrain<'w> {
    pub fn of(world: &'w World) -> Option<Self> {
        Some(Self {
            world,
            chunks: world.get_resource::<ChunkManager>()?,
            last: None,
            reads: 0,
        })
    }

    pub fn dimension(&self) -> i32 {
        self.chunks.dimension()
    }

    fn chunk(&mut self, x: i32, z: i32) -> Option<&'w Chunk> {
        let key = world_to_chunk_coords(x, z);
        if let Some((last, chunk)) = self.last
            && last == key
        {
            return chunk;
        }
        let chunk = self
            .chunks
            .get_by_coords(key.0, key.1)
            .and_then(|chunk| self.world.get::<ChunkData>(chunk))
            .map(|data| &data.inner);
        self.last = Some((key, chunk));
        chunk
    }

    /// `None` in a chunk that is not loaded.
    fn top(&mut self, x: i32, z: i32) -> Option<Top> {
        let chunk = self.chunk(x, z)?;
        let (local_x, _, local_z) = world_to_local_coords(x, 0, z);
        let paint = |y: i32| {
            let y = y as i16;
            match map_colors::of(chunk.get_block(local_x, y, local_z)) {
                Paint::Clear => map_colors::of(chunk.get_block_layer(local_x, y, local_z, 1)),
                paint => paint,
            }
        };
        let floor = chunk.block_bounds().start;
        let mut height = i32::from(chunk.height_map().at(local_x, local_z)) - 1;
        while height >= floor {
            self.reads += 1;
            let tint = match paint(height) {
                Paint::Clear => {
                    let section = height >> 4;
                    height = if chunk.is_subchunk_empty(section) {
                        section * 16 - 1
                    } else {
                        height - 1
                    };
                    continue;
                }
                Paint::Color(color) => {
                    return Some(Top {
                        color: Some(color),
                        depth: 0,
                        height,
                    });
                }
                Paint::Tint(tint) => tint,
            };
            let depth = if tint == Tint::Water {
                (1..DEEPEST)
                    .take_while(|down| paint(height - *down as i32) == Paint::Tint(Tint::Water))
                    .count() as u32
                    + 1
            } else {
                0
            };
            self.reads += depth as usize;
            let color = chunk
                .biome_at(local_x, height as i16, local_z)
                .and_then(map_colors::biome)
                .map(|biome| biome.of(tint));
            return Some(Top {
                color,
                depth,
                height,
            });
        }
        Some(Top {
            color: None,
            depth: 0,
            height: floor,
        })
    }
}

/// One pixel before it is shaded: its colour, and the average height and depth
/// of its water.
struct Ground {
    color: Option<Rgb>,
    water: bool,
    depth: f64,
    height: f64,
}

/// The ground under pixel (`x`, `z`), counted from the map's corner; `None`
/// when none of it is loaded.
fn ground(terrain: &mut Terrain<'_>, map: &MapData, x: i32, z: i32) -> Option<Ground> {
    let blocks = map.blocks_per_pixel();
    let step = (blocks / SAMPLES).max(1);
    let half = SIDE as i32 / 2;
    let corner = [
        map.center[0] + (x - half) * blocks,
        map.center[1] + (z - half) * blocks,
    ];
    let mut votes = [(None, false, 0_u32); (SAMPLES * SAMPLES) as usize];
    let (mut kinds, mut seen, mut depth, mut height) = (0, 0_u32, 0_u32, 0_i64);
    for down in (0..blocks).step_by(step as usize) {
        for right in (0..blocks).step_by(step as usize) {
            let Some(top) = terrain.top(corner[0] + right, corner[1] + down) else {
                continue;
            };
            seen += 1;
            depth += top.depth;
            height += i64::from(top.height);
            let kind = (top.color, top.depth > 0);
            match votes[..kinds]
                .iter_mut()
                .find(|(color, water, _)| (*color, *water) == kind)
            {
                Some((_, _, count)) => *count += 1,
                None => {
                    votes[kinds] = (kind.0, kind.1, 1);
                    kinds += 1;
                }
            }
        }
    }
    if seen == 0 {
        return None;
    }
    // Of two that are as common, the one seen first.
    let (color, water, _) = votes[..kinds]
        .iter()
        .rev()
        .max_by_key(|(_, _, count)| *count)
        .copied()?;
    Some(Ground {
        color,
        water,
        depth: f64::from(depth) / f64::from(seen),
        height: height as f64 / f64::from(seen),
    })
}

/// How bright the pixel at (`x`, `z`) is, of 255, next to the ground `north`
/// of it. Every other pixel leans to the brighter side, which breaks up flat
/// slopes.
fn brightness(ground: &Ground, north: f64, blocks: i32, x: i32, z: i32) -> u32 {
    let odd = f64::from((x + z) & 1);
    let (value, bright, dark) = if ground.water {
        (-(ground.depth * 0.1 + odd * 0.2), -0.5, -0.9)
    } else {
        let rise = (ground.height - north) * 4.0 / f64::from(blocks + 4);
        (rise + (odd - 0.5) * 0.4, 0.6, -0.6)
    };
    if value > bright {
        HIGH
    } else if value < dark {
        LOW
    } else {
        NORMAL
    }
}

fn shaded(color: Rgb, brightness: u32) -> Rgb {
    [16, 8, 0]
        .into_iter()
        .map(|shift| (((color >> shift) & 0xff) * brightness / 255) << shift)
        .sum()
}

/// Column `x` of `map`, for the rows in `rows`.
fn column(terrain: &mut Terrain<'_>, map: &MapData, x: i32, rows: std::ops::Range<i32>) -> Column {
    let most = terrain.reads + COLUMN_READS;
    let mut colors = [None; SIDE];
    let mut north = ground(terrain, map, x, rows.start - 1).map(|ground| ground.height);
    for z in rows {
        if terrain.reads >= most {
            break;
        }
        let ground = ground(terrain, map, x, z);
        if let Some(ground) = &ground {
            let north = north.unwrap_or(ground.height);
            let light = brightness(ground, north, map.blocks_per_pixel(), x, z);
            // Nothing there: a clear pixel.
            let color = ground.color.map_or(0, |color| pixel(shaded(color, light)));
            colors[z as usize] = Some(color);
        }
        north = ground.map(|ground| ground.height);
    }
    colors
}

/// The next columns of `map` around a holder standing at (`x`, `z`), with
/// where they go. `next` remembers the column the next call goes on at.
pub fn columns(
    terrain: &mut Terrain<'_>,
    map: &MapData,
    [x, z]: [f64; 2],
    next: &mut i32,
) -> Vec<(usize, Column)> {
    let side = SIDE as i32;
    let [holder_x, holder_z] = map
        .offset(x, z)
        .map(|offset| (offset.floor() as i32).saturating_add(side / 2));
    let reach = REACH / map.blocks_per_pixel();
    let around = |middle: i32, reach: i32| {
        middle.saturating_sub(reach).max(0)..middle.saturating_add(reach).min(side)
    };
    let across = around(holder_x, reach);
    let mut drawn = Vec::new();
    for _ in 0..COLUMNS_PER_TICK.min(across.len()) {
        if !across.contains(&*next) {
            *next = across.start;
        }
        let off = *next - holder_x;
        let rows = around(holder_z, (reach * reach - off * off).isqrt());
        if !rows.is_empty() {
            drawn.push((*next as usize, column(terrain, map, *next, rows)));
        }
        *next += 1;
    }
    drawn
}
