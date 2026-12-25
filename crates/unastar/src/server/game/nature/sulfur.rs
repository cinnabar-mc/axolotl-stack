//! Potent sulfur: dry on land, under water it lets out gas that makes players
//! sick, over magma it erupts now and then and over lava without end.
//!
//! BDS 1.26.51 stores `dry` whatever state one is set with where there is no
//! water (`block_updates/support.json`). The rest is not measured: the states,
//! the depth, the gas and the times are what the Minecraft Wiki describes. A
//! geyser's push is missing: nothing says how fast it lifts.

use bevy_ecs::prelude::{Entity, With, Without, World};
use glam::{DVec3, IVec3};

use super::{block, water_depth};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{ActiveEffect, EffectType, GameMode, Player, Position};
use crate::entity::mob::state::Dead;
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

/// Players in the water around the surface over `pos` get sick.
fn make_sick(world: &mut World, pos: IVec3, height: i32) {
    let surface = pos + IVec3::Y * height;
    let middle = surface.as_dvec3() + DVec3::splat(0.5);
    let mut players = world
        .query_filtered::<(Entity, &Position, Option<&GameMode>), (With<Player>, Without<Dead>)>();
    let near: Vec<_> = players
        .iter(world)
        .filter(|(_, _, mode)| mode.is_none_or(GameMode::allows_damage))
        .map(|(player, eyes, _)| {
            let feet = eyes.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
            (player, feet)
        })
        .filter(|(_, feet)| {
            let off = *feet - middle;
            feet.is_finite()
                && off.x.abs().max(off.z.abs()) <= GAS_REACH
                && (feet.floor().y as i32 - surface.y).abs() <= DEEPEST
        })
        .collect();
    for (player, feet) in near {
        if water_depth(world, feet.floor().as_ivec3()).is_none() {
            continue;
        }
        let sick = ActiveEffect {
            ambient: true,
            ..ActiveEffect::new(0, SICK_TICKS)
        };
        crate::entity::effects::give(world, player, EffectType::NAUSEA, sick);
    }
}
