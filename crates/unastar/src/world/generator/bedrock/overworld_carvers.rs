//! What BDS carves out of the Overworld: the packs' cave carvers, and ravines, which no pack names.
//!
//! Each chunk is a source of caves and at most one ravine; [`Openings`] are the blocks of a chunk that those of the 17 x 17
//! sources around it reach. They follow from the world seed alone. What an opened block becomes is the aquifer's to say:
//! air, water, lava, or the rock it was where the aquifer has a barrier (`BedrockGenerator::surface_blocks`).
//!
//! Every carver of a source starts from the same random, BDS's Mersenne Twister seeded with `(x * a + z * b) ^ seed`, `a`
//! and `b` being the world seed's first two draws made odd. Then, draw by draw:
//!
//! | | Caves | Ravine |
//! |---|---|---|
//! | Whether | `n = r(r(r(40) + 1) + 1)` starts, if `r(skip_carve_chance)` is 0 | if `r(100)` is 0 |
//! | Start | z, y = -56 + `r(height_limit)`, x | x, y = 10 + `r(58)`, two draws without use, z |
//! | Shape | both radius multipliers and the floor, of which tunnels use the floor alone | thickness `3 f + 3 f` after the two angles |
//! | Length | `112 - r(28)` | `120 - r(30)`, the first draw of the walk's own random |
//!
//! `height_limit` also is a ceiling: nothing opens more than so many blocks above the world's floor.
//!
//! Measured on 2,806 whole chunks BDS 1.26.51 saved at the seeds 12345 and 1, where the noise has rock: of 798,000 blocks
//! opened by caves 360 are rock in BDS, of 467,000 by ravines 1,190. See "Carvers of the Overworld" in
//! `docs/research/bedrock-same-seed-overworld.md`.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::features::carver::{Params, SOURCE_RADIUS, can_reach};
use super::rng::BedrockRandom;
use crate::world::ChunkPos;
use crate::world::chunk::MIN_Y;
use crate::world::generator::proto::WORLD_HEIGHT;

const WORDS: usize = WORLD_HEIGHT as usize / 64;
/// Lowest start of a cave above the world's floor.
const START_ABOVE_FLOOR: i32 = 8;
/// Bound of the first of the three draws for the number of starts.
const STARTS: i32 = 40;
const TUNNEL: i32 = 112;
/// One chunk in so many starts a ravine.
const RAVINE_CHANCE: i32 = 100;
const RAVINE: i32 = 120;
/// Heights a ravine starts at.
const RAVINE_STARTS: std::ops::Range<i32> = 10..68;
/// How much higher than wide a ravine is.
const RAVINE_HEIGHT: f32 = 4.0;
/// Heights with a width of their own; those above have the last one's.
const RAVINE_WIDTHS: usize = 128;

/// The blocks of a chunk that carvers open.
pub(super) struct Openings(Box<[[u64; WORDS]; 256]>);

impl Openings {
    /// Every one of them as local x, y and local z, column by column.
    pub(super) fn iter(&self) -> impl Iterator<Item = (u8, i32, u8)> + '_ {
        self.0.iter().enumerate().flat_map(|(column, words)| {
            words.iter().enumerate().flat_map(move |(word, &bits)| {
                (0..64)
                    .filter(move |bit| bits >> bit & 1 == 1)
                    .map(move |bit| {
                        let y = MIN_Y + (word * 64) as i32 + bit;
                        ((column & 15) as u8, y, (column >> 4) as u8)
                    })
            })
        })
    }
}

/// The carvers of a world.
pub(super) struct Carvers {
    level_seed: u32,
    multipliers: [u32; 2],
    caves: &'static [Params],
}

impl Carvers {
    pub(super) fn new(level_seed: u32, caves: &'static [Params]) -> Self {
        let mut random = BedrockRandom::new(level_seed);
        let multipliers = [(); 2].map(|()| random.next_non_negative_int() as u32 | 1);
        Self {
            level_seed,
            multipliers,
            caves,
        }
    }

    pub(super) fn openings(&self, pos: ChunkPos) -> Openings {
        let mut carving = Carving {
            corner: [pos.x * 16, pos.z * 16],
            top: 0,
            open: Openings(Box::new([[0; WORDS]; 256])),
        };
        let [a, b] = self.multipliers;
        for x in pos.x - SOURCE_RADIUS..=pos.x + SOURCE_RADIUS {
            for z in pos.z - SOURCE_RADIUS..=pos.z + SOURCE_RADIUS {
                let place = (x as u32)
                    .wrapping_mul(a)
                    .wrapping_add((z as u32).wrapping_mul(b));
                let random = BedrockRandom::new(place ^ self.level_seed);
                let corner = [x * 16, z * 16];
                for params in self.caves {
                    carving.caves(params, random.clone(), corner);
                }
                carving.ravine(random, corner);
            }
        }
        carving.open
    }
}

/// A walk through the rock: where it is and where it heads.
#[derive(Clone, Copy)]
struct Walk {
    at: [f32; 3],
    yaw: f32,
    pitch: f32,
    thickness: f32,
}

impl Walk {
    fn step(&mut self) {
        let level = self.pitch.cos();
        self.at[0] += self.yaw.cos() * level;
        self.at[1] += self.pitch.sin();
        self.at[2] += self.yaw.sin() * level;
    }

    /// Radius after `step` of `steps`, before what a ravine makes of it.
    fn radius(&self, step: i32, steps: i32) -> f32 {
        1.5 + (PI * step as f32 / steps as f32).sin() * self.thickness
    }
}

/// How much a heading changes from here on.
fn turn(random: &mut BedrockRandom, most: f32) -> f32 {
    (random.next_float() - random.next_float()) * random.next_float() * most
}

struct Carving {
    corner: [i32; 2],
    /// The first height that stays shut.
    top: i32,
    open: Openings,
}

impl Carving {
    fn reached(&self, walk: &Walk, step: i32, steps: i32) -> bool {
        let [x, z] = self.corner.map(|corner| f64::from(corner) + 8.0);
        let [at_x, _, at_z] = walk.at.map(f64::from);
        can_reach(x, z, at_x, at_z, step, steps, walk.thickness.into())
    }

    /// Opens what `inside(across, along, y)` says of the box around `at`: the square of the distance from its axis and the
    /// signed height, both in radii. BDS measures a block's height half a block below it.
    fn open(
        &mut self,
        at: [f32; 3],
        [wide, high]: [f32; 2],
        inside: impl Fn(f64, f64, i32) -> bool,
    ) {
        let [x, y, z] = at.map(f64::from);
        let (wide, high) = (f64::from(wide), f64::from(high));
        let span = |centre: f64, corner: i32| {
            let from = ((centre - wide).floor() as i32).max(corner);
            from..=((centre + wide).floor() as i32).min(corner + 15)
        };
        let from = ((y - high).floor() as i32).max(MIN_Y + 1);
        let to = ((y + high).floor() as i32 + 1).min(self.top - 1);
        for block_x in span(x, self.corner[0]) {
            let dx = (f64::from(block_x) + 0.5 - x) / wide;
            for block_z in span(z, self.corner[1]) {
                let dz = (f64::from(block_z) + 0.5 - z) / wide;
                let across = dx * dx + dz * dz;
                if across >= 1.0 {
                    continue;
                }
                let column = &mut self.open.0[((block_z & 15) << 4 | block_x & 15) as usize];
                for block_y in from..=to {
                    if inside(across, (f64::from(block_y) - 0.5 - y) / high, block_y) {
                        let height = (block_y - MIN_Y) as usize;
                        column[height / 64] |= 1 << (height % 64);
                    }
                }
            }
        }
    }

    fn caves(&mut self, params: &Params, mut random: BedrockRandom, [x, z]: [i32; 2]) {
        let bound = random.next_int(STARTS) + 1;
        let bound = random.next_int(bound) + 1;
        let starts = random.next_int(bound);
        if random.next_int(params.skip_carve_chance) != 0 {
            return;
        }
        self.top = MIN_Y + params.height_limit + 1;
        for _ in 0..starts {
            let start_z = z + random.next_int(16);
            let start_y = MIN_Y + START_ABOVE_FLOOR + random.next_int(params.height_limit);
            let start_x = x + random.next_int(16);
            let at = [start_x, start_y, start_z].map(|v| v as f32);
            let wide = params.horizontal_radius_multiplier.sample(&mut random) as f32;
            let high = params.vertical_radius_multiplier.sample(&mut random) as f32;
            let floor = params.floor_level.sample(&mut random);
            let mut tunnels = 1;
            if random.next_int(4) == 0 {
                // A room. It alone takes the multipliers.
                let radius = 2.5 + random.next_float() * 6.0;
                let mut own = BedrockRandom::new(random.next_non_negative_int() as u32);
                let flat = params.y_scale.sample(&mut own) as f32;
                self.open(
                    at,
                    [radius * wide, radius * flat * high],
                    |across, up, _| up > floor && across + up * up < 1.0,
                );
                tunnels += random.next_int(4);
            }
            for _ in 0..tunnels {
                let yaw = random.next_float() * TAU;
                let pitch = (random.next_float() - 0.5) / 4.0;
                let mut thickness = random.next_float() * 2.0 + random.next_float();
                if random.next_int(10) == 0 {
                    thickness *= random.next_float() * random.next_float() * 3.0 + 1.0;
                }
                let steps = TUNNEL - random.next_int(TUNNEL / 4);
                let own = BedrockRandom::new(random.next_non_negative_int() as u32);
                let walk = Walk {
                    at,
                    yaw,
                    pitch,
                    thickness,
                };
                self.tunnel(own, walk, floor, 0..steps);
            }
        }
    }

    /// Thick tunnels split into two thin ones, which never do.
    fn tunnel(
        &mut self,
        mut random: BedrockRandom,
        mut walk: Walk,
        floor: f64,
        range: std::ops::Range<i32>,
    ) {
        let steps = range.end;
        let split = random.next_int(steps / 2) + steps / 4;
        let steep = random.next_int(6) == 0;
        let (mut yaw_change, mut pitch_change) = (0.0, 0.0);
        for step in range {
            let radius = walk.radius(step, steps);
            walk.step();
            walk.pitch *= if steep { 0.92 } else { 0.7 };
            walk.pitch += pitch_change * 0.1;
            walk.yaw += yaw_change * 0.1;
            pitch_change *= 0.9;
            yaw_change *= 0.75;
            pitch_change += turn(&mut random, 2.0);
            yaw_change += turn(&mut random, 4.0);
            if step == split && walk.thickness > 1.0 {
                for side in [-FRAC_PI_2, FRAC_PI_2] {
                    let thickness = random.next_float() * 0.5 + 0.5;
                    let own = BedrockRandom::new(random.next_non_negative_int() as u32);
                    let branch = Walk {
                        at: walk.at,
                        yaw: walk.yaw + side,
                        pitch: walk.pitch / 3.0,
                        thickness,
                    };
                    self.tunnel(own, branch, floor, step..steps);
                }
                return;
            }
            if random.next_int(4) == 0 {
                continue;
            }
            if !self.reached(&walk, step, steps) {
                return;
            }
            self.open(walk.at, [radius; 2], |across, up, _| {
                up > floor && across + up * up < 1.0
            });
        }
    }

    fn ravine(&mut self, mut random: BedrockRandom, [x, z]: [i32; 2]) {
        if random.next_int(RAVINE_CHANCE) != 0 {
            return;
        }
        self.top = MIN_Y + WORLD_HEIGHT;
        let start_x = x + random.next_int(16);
        let start_y = RAVINE_STARTS.start + random.next_int(RAVINE_STARTS.len() as i32);
        random.skip(2);
        let start_z = z + random.next_int(16);
        let yaw = random.next_float() * TAU;
        let pitch = (random.next_float() - 0.5) / 4.0;
        let thickness = random.next_float() * 3.0 + random.next_float() * 3.0;
        random.skip(1);
        let mut walk = Walk {
            at: [start_x, start_y, start_z].map(|v| v as f32),
            yaw,
            pitch,
            thickness,
        };
        let mut random = BedrockRandom::new(random.next_non_negative_int() as u32);
        let steps = RAVINE - random.next_int(RAVINE / 4);
        // The walls have ledges: runs of heights share a width.
        let mut narrow = 1.0;
        let narrow: [f64; RAVINE_WIDTHS] = std::array::from_fn(|height| {
            if height == 0 || random.next_int(3) == 0 {
                narrow = 1.0 + random.next_float() * random.next_float();
            }
            f64::from(narrow * narrow)
        });
        let (mut yaw_change, mut pitch_change) = (0.0, 0.0);
        for step in 0..steps {
            let radius = walk.radius(step, steps);
            let wide = radius * (random.next_float() * 0.25 + 0.75);
            let high = radius * RAVINE_HEIGHT * (random.next_float() * 0.25 + 0.75);
            walk.step();
            walk.pitch *= 0.7;
            walk.pitch += pitch_change * 0.05;
            walk.yaw += yaw_change * 0.05;
            pitch_change *= 0.8;
            yaw_change *= 0.5;
            pitch_change += turn(&mut random, 2.0);
            yaw_change += turn(&mut random, 4.0);
            if random.next_int(4) == 0 {
                continue;
            }
            if !self.reached(&walk, step, steps) {
                return;
            }
            self.open(walk.at, [wide, high], |across, up, y| {
                let height = (y - MIN_Y - 2).clamp(0, RAVINE_WIDTHS as i32 - 1);
                across * narrow[height as usize] + up * up / 6.0 < 1.0
            });
        }
    }
}
