//! Potent sulfur: dry on land, under water it lets out gas that makes who swims there
//! sick, over magma it erupts now and then and over lava without end. What has its
//! feet in the column of a geyser is lifted ([`lift`]).
//!
//! BDS 1.26.51 stores `dry` whatever state one is set with where there is no
//! water (`block_updates/support.json`). The rest is not measured: the states,
//! the depth, the gas, the times and how high a geyser goes are what the Minecraft
//! Wiki describes. Nothing says how fast it lifts: mobs and items rise here as fast as
//! in a bubble column, a player is thrown up again and again.

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, Has, Mut, Resource, With, Without, World};
use glam::{DVec3, IVec3};

use super::{block, water_depth};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    ActiveEffect, EffectType, Effects, GameMode, Player, Position, Velocity,
};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::hurt::launch_player;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, LiquidKind, StateValue};
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::write_block;
use crate::server::game::scheduled::{is_scheduled, schedule};

/// Ticks between two looks of sulfur under water.
const EVERY: u64 = 20;
/// The deepest water that gas and geysers get through.
const DEEPEST: i32 = 4;
/// How far the gas spreads over the water, and how long it makes sick.
const GAS_REACH: f64 = 3.5;
const SICK_TICKS: u32 = 80;
/// Blocks a geyser goes up for each block of water over it.
const HEIGHT: i32 = 5;
/// How much faster what is no player gets in a tick, and how fast it rises at most.
const LIFT: f64 = 0.2;
const RISE: f64 = 0.7;
/// How often a player in it is thrown up, in ticks, and how fast.
const THROW_EVERY: u64 = 10;
const THROW: f64 = 0.9;

/// The geysers that erupt, and how many blocks over the sulfur each reaches.
#[derive(Resource, Debug, Default)]
pub(crate) struct Geysers(HashMap<IVec3, i32>);

/// How far a geyser at `pos` under `height` blocks of water gets: up to the first block
/// that stops a body.
fn reach(world: &World, pos: IVec3, height: i32) -> i32 {
    let free = |up: &i32| {
        world
            .block_at(pos + IVec3::Y * *up)
            .and_then(|state| world.registry().get_by_runtime_id(state))
            .is_some_and(|block| !block.data.blocks_motion)
    };
    (1..=HEIGHT * height).take_while(free).count() as i32
}

/// System (exclusive, after the blocks' work and before the bodies move): the geysers
/// lift what has its feet in them.
pub(crate) fn lift(world: &mut World) {
    // Whoever swam in this tick may be elsewhere in the next.
    if let Some(mut swimmers) = world.get_resource_mut::<Swimmers>() {
        swimmers.0 = None;
    }
    let Some(geysers) = world
        .get_resource::<Geysers>()
        .filter(|all| !all.0.is_empty())
    else {
        return;
    };
    let mut columns: HashMap<(i32, i32), Vec<(i32, i32)>> = HashMap::new();
    let mut gone = Vec::new();
    for (&pos, &reach) in &geysers.0 {
        if block(world, pos) == Some(BlockId::POTENT_SULFUR) {
            let column = columns.entry((pos.x, pos.z)).or_default();
            column.push((pos.y, pos.y + reach));
        } else {
            gone.push(pos);
        }
    }
    for pos in gone {
        world.resource_mut::<Geysers>().0.remove(&pos);
    }
    let throws = world
        .get_resource::<TickCounter>()
        .is_some_and(|ticks| ticks.current.is_multiple_of(THROW_EVERY));
    let inside = |feet: DVec3| {
        let cell = feet.floor().as_ivec3();
        columns.get(&(cell.x, cell.z)).is_some_and(|all| {
            all.iter()
                .any(|(low, high)| (low + 1..=*high).contains(&cell.y))
        })
    };
    let mut thrown = Vec::new();
    let mut bodies = world.query_filtered::<(
        Entity,
        &Position,
        Option<&mut Velocity>,
        Option<&GameMode>,
        Has<Player>,
    ), Without<Dead>>();
    for (body, at, velocity, mode, player) in bodies.iter_mut(world) {
        if player {
            let feet = at.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
            if throws && mode.is_none_or(GameMode::allows_damage) && inside(feet) {
                thrown.push(body);
            }
        } else if let Some(mut velocity) = velocity.filter(|_| inside(at.0)) {
            rise(&mut velocity);
        }
    }
    for player in thrown {
        if crate::entity::riding::mount_of(world, player).is_none() {
            launch_player(world, player, THROW);
        }
    }
}

fn rise(velocity: &mut Mut<Velocity>) {
    if velocity.0.y < RISE {
        velocity.0.y = (velocity.0.y + LIFT).min(RISE);
    }
}

/// How many sources of water stand on `pos` with air over them; `None` for
/// flowing water, too much of it, or none.
fn open_water(world: &World, pos: IVec3) -> Option<i32> {
    let height = (1..=DEEPEST + 1)
        .take_while(|&up| water_depth(world, pos + IVec3::Y * up) == Some(0))
        .count() as i32;
    let surface = block(world, pos + IVec3::Y * (height + 1));
    ((1..=DEEPEST).contains(&height) && surface == Some(BlockId::AIR)).then_some(height)
}

/// Whether a geyser over magma under `height` blocks of water erupts at `now`:
/// each has times of its own, by where it is.
fn erupts(pos: IVec3, height: i32, now: u64) -> bool {
    let mixed = pos.x.wrapping_mul(73_856_093)
        ^ pos.y.wrapping_mul(19_349_663)
        ^ pos.z.wrapping_mul(83_492_791);
    let own = u64::from(mixed.unsigned_abs());
    let deeper = u64::from((height - 1).unsigned_abs());
    let rests = 10 * deeper + 15 + own % 16;
    let lasts = deeper + 1 + own / 16 % 2;
    (now / 20 + own) % (rests + lasts) >= rests
}

/// The tick due at `pos`, where potent sulfur `state` stands.
pub(super) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) {
    let wet = water_depth(world, pos + IVec3::Y).is_some();
    let open = open_water(world, pos);
    let below = pos - IVec3::Y;
    let lava = world
        .block_at(below)
        .and_then(|below| world.registry().liquid_state(below))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Lava && liquid.depth == 0);
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current);
    let name = if !wet {
        "dry"
    } else if lava {
        "continuous"
    } else if block(world, below) == Some(BlockId::MAGMA) {
        match open {
            Some(height) if erupts(pos, height, now) => "erupting",
            _ => "dormant",
        }
    } else {
        "wet"
    };
    let next = entry.with_state_value(state, "potent_sulfur_state", StateValue::Str(name));
    if let Some(next) = next.filter(|next| *next != state) {
        write_block(world, pos, next, false);
        world_changed(world, pos, false);
    }
    let erupts = open.filter(|_| matches!(name, "erupting" | "continuous"));
    let reach = erupts.map(|height| reach(world, pos, height));
    let mut geysers = world.get_resource_or_init::<Geysers>();
    match reach {
        Some(reach) => geysers.0.insert(pos, reach),
        None => geysers.0.remove(&pos),
    };
    if !wet {
        return;
    }
    if !is_scheduled(world, pos) {
        schedule(world, pos, EVERY);
    }
    if let Some(height) = open.filter(|_| name == "wet") {
        make_sick(world, pos, height);
    }
}

/// Players and mobs with their feet in water, by chunk, looked for once in a tick in which
/// gas comes out anywhere.
#[derive(Resource, Debug, Default)]
struct Swimmers(Option<ByChunk>);

/// Bodies and where their feet are.
type ByChunk = HashMap<(i32, i32), Vec<(Entity, DVec3)>>;

fn swimmers(world: &mut World) -> ByChunk {
    let mut bodies = world.query_filtered::<(
        Entity,
        &Position,
        Option<&GameMode>,
        Has<Player>,
    ), (With<Effects>, Without<Dead>)>();
    let mut swimmers: HashMap<_, Vec<_>> = HashMap::new();
    for (body, at, mode, player) in bodies.iter(world) {
        let eyes = if player {
            crate::entity::PLAYER_EYE_HEIGHT
        } else {
            0.0
        };
        let feet = at.0 - DVec3::Y * eyes;
        let cell = feet.floor().as_ivec3();
        if mode.is_none_or(GameMode::allows_damage)
            && feet.is_finite()
            && water_depth(world, cell).is_some()
        {
            let chunk = (cell.x >> 4, cell.z >> 4);
            swimmers.entry(chunk).or_default().push((body, feet));
        }
    }
    swimmers
}

/// Players and mobs in the water around the surface over `pos` get sick.
fn make_sick(world: &mut World, pos: IVec3, height: i32) {
    let surface = pos + IVec3::Y * height;
    let middle = surface.as_dvec3() + DVec3::splat(0.5);
    if world.get_resource_or_init::<Swimmers>().0.is_none() {
        let found = swimmers(world);
        world.resource_mut::<Swimmers>().0 = Some(found);
    }
    let chunk = |at: f64| (at.floor() as i32) >> 4;
    let (west, east) = (chunk(middle.x - GAS_REACH), chunk(middle.x + GAS_REACH));
    let (north, south) = (chunk(middle.z - GAS_REACH), chunk(middle.z + GAS_REACH));
    let chunks = (west..=east).flat_map(|x| (north..=south).map(move |z| (x, z)));
    let all = world.resource::<Swimmers>().0.as_ref();
    let near: Vec<Entity> = chunks
        .filter_map(|chunk| all?.get(&chunk))
        .flatten()
        .filter(|(_, feet)| {
            let off = *feet - middle;
            off.x.abs().max(off.z.abs()) <= GAS_REACH
                && (feet.floor().y as i32 - surface.y).abs() <= DEEPEST
        })
        .map(|(swimmer, _)| *swimmer)
        .collect();
    for swimmer in near {
        let sick = ActiveEffect {
            ambient: true,
            ..ActiveEffect::new(0, SICK_TICKS)
        };
        crate::entity::effects::give(world, swimmer, EffectType::NAUSEA, sick);
    }
}
