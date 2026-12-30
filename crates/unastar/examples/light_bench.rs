//! What block light costs: time and cells visited per operation, headless.
//!
//! Every case runs on a 5 x 5 column world of its own with a stone floor and
//! prints the median of `--rounds` runs. "read" is one
//! [`LightField::level`], which first follows whatever changed; writes only
//! log themselves, so the first read after them pays.
//!
//! ```text
//! cargo run --release -p unastar --example light_bench -- --rounds 50
//! ```

use std::collections::HashMap;
use std::hint::black_box;
use std::time::{Duration, Instant};

use glam::IVec3;
use unastar::registry::BlockRegistry;
use unastar::server::tick_log::median;
use unastar::world::light::LightField;
use unastar::world::{Chunk, ChunkData};

const MIDDLE: IVec3 = IVec3::new(8, 64, 8);

struct Bench {
    chunks: HashMap<(i32, i32), ChunkData>,
    field: LightField,
}

impl Bench {
    fn new() -> Self {
        let mut chunks = HashMap::new();
        for x in -2..=2 {
            for z in -2..=2 {
                let mut chunk = Chunk::new(x, z);
                chunk.fill_subchunk_solid(7, id("minecraft:stone"));
                chunks.insert((x, z), ChunkData::new(chunk));
            }
        }
        Self {
            chunks,
            field: LightField::default(),
        }
    }

    fn put(&mut self, pos: IVec3, state: u32) {
        if let Some(data) = self.chunks.get_mut(&(pos.x >> 4, pos.z >> 4)) {
            data.inner
                .set_block((pos.x & 15) as u8, pos.y as i16, (pos.z & 15) as u8, state);
        }
    }

    fn cube(&mut self, low: IVec3, side: i32, state: u32) {
        for x in 0..side {
            for y in 0..side {
                for z in 0..side {
                    self.put(low + IVec3::new(x, y, z), state);
                }
            }
        }
    }

    fn read(&mut self, pos: IVec3) {
        black_box(self.field.level(&self.chunks, pos));
    }
}

fn id(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect("a vanilla block")
}

/// Run `prepare` then time `run`, `rounds` times on fresh worlds.
fn case(rounds: usize, name: &str, prepare: impl Fn(&mut Bench), run: impl Fn(&mut Bench)) {
    let mut times: Vec<Duration> = Vec::with_capacity(rounds);
    let mut visited = 0;
    for _ in 0..rounds {
        let mut bench = Bench::new();
        prepare(&mut bench);
        let before = bench.field.cells_visited();
        let started = Instant::now();
        run(&mut bench);
        times.push(started.elapsed());
        visited = bench.field.cells_visited() - before;
    }
    println!(
        "{name:<44} {:>10.2} us {visited:>8} cells",
        median(times).as_secs_f64() * 1e6
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rounds = args
        .iter()
        .position(|arg| arg == "--rounds")
        .and_then(|index| args.get(index + 1)?.parse().ok())
        .filter(|rounds| *rounds > 0)
        .unwrap_or(50);
    let (air, stone) = (id("minecraft:air"), id("minecraft:stone"));
    let (torch, glowstone, lava) = (
        id("minecraft:torch"),
        id("minecraft:glowstone"),
        id("minecraft:lava"),
    );
    let low = IVec3::new(-8, 64, -8);
    let settle = |bench: &mut Bench| bench.read(MIDDLE);
    let nothing = |_: &mut Bench| {};

    case(rounds, "first read, no emitters", nothing, settle);
    case(
        rounds,
        "first read, 25 columns with 20 lava each",
        |bench| {
            for i in 0..500 {
                let at = IVec3::new(i * 7 % 80 - 32, 48 + i % 40, i * 13 % 80 - 32);
                bench.put(at, lava);
            }
        },
        settle,
    );
    case(rounds, "1000 reads, nothing changed", settle, |bench| {
        for i in 0..1000 {
            bench.read(MIDDLE - IVec3::Y * (i % 2));
        }
    });
    case(rounds, "place a torch, read", settle, |bench| {
        bench.put(MIDDLE, torch);
        bench.read(MIDDLE);
    });
    let lit = |bench: &mut Bench| {
        bench.put(MIDDLE, torch);
        bench.read(MIDDLE);
    };
    case(rounds, "remove a torch, read", lit, |bench| {
        bench.put(MIDDLE, air);
        bench.read(MIDDLE);
    });
    case(
        rounds,
        "blast 9 x 9 x 9 beside a torch, read",
        lit,
        |bench| {
            bench.cube(MIDDLE - IVec3::Y * 10, 9, air);
            bench.read(MIDDLE);
        },
    );
    case(
        rounds,
        "fill 32 x 32 x 32 with stone, no read",
        lit,
        |bench| {
            bench.cube(low, 32, stone);
        },
    );
    let stone_filled = |bench: &mut Bench| {
        bench.read(MIDDLE);
        bench.cube(low, 32, stone);
    };
    case(
        rounds,
        "read after filling 32^3 with stone",
        stone_filled,
        settle,
    );
    let glowstone_filled = |bench: &mut Bench| {
        bench.read(MIDDLE);
        bench.cube(low, 32, glowstone);
    };
    case(
        rounds,
        "read after filling 32^3 with glowstone",
        glowstone_filled,
        settle,
    );
    case(
        rounds,
        "drop the light of 24 unloaded columns",
        |bench| {
            glowstone_filled(bench);
            for x in -2..=2 {
                for z in -2..=2 {
                    bench.read(IVec3::new(x * 16 + 8, 64, z * 16 + 8));
                }
            }
            bench.chunks.retain(|key, _| *key == (0, 0));
        },
        |bench| bench.field.forget_unloaded(&bench.chunks),
    );
}
