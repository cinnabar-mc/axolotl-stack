//! What the fight builds: towers, the exit portal and gateways, block for block
//! as BDS 1.26.51 does (`testdata/bds-1.26.51-end-blocks.json`).
//!
//! Every write leaves a block that is right already alone. The writes of a tick
//! reach the viewers together, but for those over a block somebody else put there:
//! what such a block held falls as items first (provisional: what BDS does with a
//! chest in the way is not measured).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::super::ground;
use super::places::{self, Tower, square};
use crate::dimension::build_range;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockId, SavedStateValue};
use crate::server::game::blocks::{replace_block, set_block_batched};
use crate::world::chunk::blocks::AIR;

/// The lowest obsidian of a tower.
const TOWER_FOOT: i32 = 0;
/// The exit portal over nothing at all: Java Edition's sea level of the End.
const NO_GROUND: i32 = 64;
/// How far above its origin the pillar of the exit portal reaches, and its
/// torches hang.
const PILLAR: i32 = 3;
const TORCHES: i32 = 2;

/// What the fight itself is built of; none of it holds anything.
const OWN: [BlockId; 9] = [
    BlockId::BEDROCK,
    BlockId::DRAGON_EGG,
    BlockId::END_GATEWAY,
    BlockId::END_PORTAL,
    BlockId::END_STONE,
    BlockId::FIRE,
    BlockId::IRON_BARS,
    BlockId::OBSIDIAN,
    BlockId::TORCH,
];

type States<'a> = &'a [(&'a str, SavedStateValue<'a>)];

fn state(world: &World, name: &str, states: States<'_>) -> u32 {
    world
        .registry()
        .state_by_properties(name, states)
        .expect("a vanilla block state")
}

fn bedrock(world: &World) -> u32 {
    let burns = [("infiniburn_bit", SavedStateValue::Byte(1))];
    state(world, "minecraft:bedrock", &burns)
}

fn put(world: &mut World, pos: IVec3, state: u32) {
    let Some(there) = world.block_at(pos).filter(|&there| there != state) else {
        return;
    };
    let registry = world.registry();
    let own = there == *AIR || OWN.iter().any(|&block| registry.is(there, block));
    if own {
        set_block_batched(world, pos, state);
    } else {
        replace_block(world, pos, state);
    }
}

fn is(world: &World, pos: IVec3, block: BlockId) -> bool {
    world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, block))
}

/// Whether `tower` stands: its bedrock is on its obsidian.
pub fn stands(world: &World, tower: Tower) -> bool {
    is(world, tower.at(tower.top() + 1), BlockId::BEDROCK)
        && is(world, tower.at(tower.top()), BlockId::OBSIDIAN)
}

/// The towers of the End around: the ones that stand, else as BDS places those of
/// `seed`. The Java-style generator orders its own otherwise, and its negative
/// coordinates are one lower. Only where the chunk is loaded.
pub fn towers(world: &World, seed: i64) -> Vec<Tower> {
    let lower = |at: i32| [at, at - 1].into_iter().take(1 + usize::from(at <= 0));
    places::towers(seed)
        .into_iter()
        .filter(|tower| world.block_at(tower.at(tower.top())).is_some())
        .map(|tower| {
            lower(tower.x)
                .flat_map(|x| lower(tower.z).map(move |z| (x, z)))
                .flat_map(|(x, z)| (0..places::TOWERS as i32).map(move |rank| Tower { x, z, rank }))
                .find(|&built| stands(world, built))
                .unwrap_or(tower)
        })
        .collect()
}

/// Build `tower`, or what is missing of it.
pub fn raise(world: &mut World, tower: Tower) {
    let obsidian = state(world, "minecraft:obsidian", &[]);
    let top = tower.top();
    for (dx, dz) in tower.disc() {
        for y in TOWER_FOOT..=top {
            put(world, tower.at(y) + IVec3::new(dx, 0, dz), obsidian);
        }
    }
    let bedrock = bedrock(world);
    put(world, tower.at(top + 1), bedrock);
    light(world, tower.at(top + 2));
    if tower.caged() {
        for (cell, bars) in cage(world) {
            put(world, tower.at(top + 1) + cell, bars);
        }
    }
}

/// Set fire to `pos`, where a crystal stands.
fn light(world: &mut World, pos: IVec3) {
    // New, and clinging to nothing.
    let fire = world.registry().default_state_id_by_name("minecraft:fire");
    let fire = fire.expect("a vanilla block");
    put(world, pos, fire);
}

/// Set fire to `pos` if nothing is there.
pub fn light_air(world: &mut World, pos: IVec3) {
    if world.block_at(pos) == Some(*AIR) {
        light(world, pos);
    }
}

/// The bars around a crystal, from the bedrock under it: a ring three high and a
/// lid, each bar joined to those beside it.
fn cage(world: &World) -> Vec<(IVec3, u32)> {
    let here = |y: i32, x: i32, z: i32| {
        let out = x.abs().max(z.abs());
        out == 2 || y == 3 && out < 2
    };
    let mut bars = Vec::with_capacity(73);
    for y in 0..=3 {
        for (x, z) in square(2).filter(|&(x, z)| here(y, x, z)) {
            let joined = |dx, dz| SavedStateValue::Byte(u8::from(here(y, x + dx, z + dz)));
            let states = [
                ("minecraft:connection_east", joined(1, 0)),
                ("minecraft:connection_north", joined(0, -1)),
                ("minecraft:connection_south", joined(0, 1)),
                ("minecraft:connection_west", joined(-1, 0)),
            ];
            let bar = state(world, "minecraft:iron_bars", &states);
            bars.push((IVec3::new(x, y, z), bar));
        }
    }
    bars
}

/// Clear everything within `reach` of the top of `tower` but the tower.
pub fn clear_around(world: &mut World, tower: Tower, reach: i32) {
    let top = tower.top() + 1;
    let disc: Vec<(i32, i32)> = tower.disc().collect();
    for (dx, dz) in square(reach) {
        let tower_here = disc.contains(&(dx, dz));
        for y in top - reach..=top + reach {
            if !(tower_here && y < top) {
                put(world, tower.at(y) + IVec3::new(dx, 0, dz), *AIR);
            }
        }
    }
}

/// Where a new exit portal goes: the first free block over the ground in the
/// middle. `None` while no chunk is loaded there.
pub fn portal_place(world: &World) -> Option<IVec3> {
    let middle = DVec3::new(0.5, 0.0, 0.5);
    let top = ground(world, middle)?.floor() as i32;
    let built = world.block_at(IVec3::new(0, top - 1, 0)) != Some(*AIR);
    Some(IVec3::new(0, if built { top } else { NO_GROUND }, 0))
}

/// The exit portal that is built in the middle, open or closed, whatever the
/// record says of it.
pub fn portal_built(world: &World) -> Option<IVec3> {
    let top = ground(world, DVec3::new(0.5, 0.0, 0.5))?.floor() as i32;
    (build_range(world).start + 1..=top)
        .rev()
        .map(|y| IVec3::new(0, y, 0))
        .find(|&origin| portal_stands(world, origin))
}

/// Whether an exit portal is built around `origin`: its pillar and a block of its
/// rim, all in the column of the middle.
pub fn portal_stands(world: &World, origin: IVec3) -> bool {
    (-1..=PILLAR)
        .map(|y| IVec3::Y * y)
        .chain([IVec3::X * 3])
        .all(|cell| is(world, origin + cell, BlockId::BEDROCK))
}

/// Whether the egg is on the pillar of the exit portal.
pub fn egg_there(world: &World, origin: IVec3) -> bool {
    is(world, origin + IVec3::Y * (PILLAR + 1), BlockId::DRAGON_EGG)
}

/// Whether the gateway in the middle of this frame is open.
pub fn gateway_there(world: &World, middle: IVec3) -> bool {
    is(world, middle, BlockId::END_GATEWAY)
}

/// Whether the exit portal at `origin` is open.
pub fn portal_open(world: &World, origin: IVec3) -> bool {
    is(world, origin + IVec3::X, BlockId::END_PORTAL)
}

/// Build the exit portal around `origin`, open or closed.
pub fn portal(world: &mut World, origin: IVec3, open: bool) {
    let bedrock = bedrock(world);
    let end_stone = state(world, "minecraft:end_stone", &[]);
    let filling = if open {
        state(world, "minecraft:end_portal", &[])
    } else {
        *AIR
    };
    for y in -1..=PILLAR {
        for (x, z) in square(3) {
            // Twice the distance, squared, to compare with 2.5 and 3.5 blocks.
            let far = 4 * (x * x + y * y + z * z);
            let (inside, near) = (far < 25, far < 49);
            let pillar = x == 0 && z == 0 && y >= 0;
            let block = match y {
                _ if pillar || !near => continue,
                -1 if inside => bedrock,
                -1 => end_stone,
                0 if inside => filling,
                0 => bedrock,
                _ => *AIR,
            };
            // The torches come with the pillar.
            if y == TORCHES && x.abs() + z.abs() == 1 {
                continue;
            }
            put(world, origin + IVec3::new(x, y, z), block);
        }
    }
    for y in 0..=PILLAR {
        put(world, origin + IVec3::Y * y, bedrock);
    }
    for (side, facing) in [
        (IVec3::X, "west"),
        (IVec3::NEG_X, "east"),
        (IVec3::Z, "north"),
        (IVec3::NEG_Z, "south"),
    ] {
        let facing = [("torch_facing_direction", SavedStateValue::Str(facing))];
        let torch = state(world, "minecraft:torch", &facing);
        put(world, origin + IVec3::Y * TORCHES + side, torch);
    }
}

/// Put the dragon egg on the pillar of the exit portal.
pub fn egg(world: &mut World, origin: IVec3) {
    let egg = state(world, "minecraft:dragon_egg", &[]);
    put(world, origin + IVec3::Y * (PILLAR + 1), egg);
}

/// Open a gateway: the block that is one, in its frame.
pub fn gateway(world: &mut World, middle: IVec3) {
    let bedrock = bedrock(world);
    let gateway = state(world, "minecraft:end_gateway", &[]);
    for y in -2i32..=2 {
        for (x, z) in square(1) {
            let aside = x.abs() + z.abs();
            let block = match (y.abs(), aside) {
                (0, 0) => gateway,
                (1, 0 | 1) | (2, 0) => bedrock,
                _ => *AIR,
            };
            put(world, middle + IVec3::new(x, y, z), block);
        }
    }
}
