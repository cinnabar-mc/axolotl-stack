//! Blocks that react to who touches them: a big dripleaf tilts under an actor
//! and redstone ore lights up.
//!
//! None of it is measured on BDS 1.26.51 yet; the rules and times are Java
//! Edition's (`docs/parity` lists them as provisional). BDS is only seen
//! keeping a tilted leaf that nobody stepped on as it was set
//! (`redstone/redstone_dust_blocks.json`): the leaf moves on by its own ticks.
//!
//! - A leaf somebody stands on shakes, tilts halfway, then drops them (it has no
//!   collision then) and comes back up.
//! - Ore lights when a player hits or clicks it, or when a player who does not
//!   sneak or a mob walks on it; a random tick turns it dark again
//!   (`random_ticks`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::world_changed;
use crate::entity::components::{GameMode, OnGround, Player, PlayerInput, PlayerState, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_use::schedule;
use crate::server::game::blocks::write_block;
use crate::server::game::types::BlockRegistryResource;

/// The stages of a leaf after the first, and the ticks each stage before lasts.
const TILTS: [(&str, u64, &str); 3] = [
    ("unstable", 10, "partial_tilt"),
    ("partial_tilt", 10, "full_tilt"),
    ("full_tilt", 100, "none"),
];

/// How far below the feet the block an actor stands on is looked for.
const UNDERFOOT: f64 = 0.2;
/// An actor tilts a leaf from this height in its block.
const LEAF_TOP: f64 = 0.6875;

const TILT: &str = "big_dripleaf_tilt";

/// The lit form of a dark redstone ore.
fn lit(ore: BlockId) -> Option<BlockId> {
    match ore {
        BlockId::REDSTONE_ORE => Some(BlockId::LIT_REDSTONE_ORE),
        BlockId::DEEPSLATE_REDSTONE_ORE => Some(BlockId::LIT_DEEPSLATE_REDSTONE_ORE),
        _ => None,
    }
}

/// Whether the blocks `a` and `b` are the dark and the lit form of one ore: a
/// break goes on through the change.
pub(crate) fn same_ore(world: &World, a: u32, b: u32) -> bool {
    let Some(registry) = world.get_resource::<BlockRegistryResource>() else {
        return false;
    };
    let id = |state| registry.0.block_id(state);
    let (a, b) = (id(a), id(b));
    a.and_then(lit).is_some_and(|lit| Some(lit) == b)
        || b.and_then(lit).is_some_and(|lit| Some(lit) == a)
}

/// Somebody touched the block at `pos`: dark redstone ore there lights up.
pub(crate) fn touched(world: &mut World, pos: IVec3) {
    if !world.contains_resource::<BlockRegistryResource>() {
        return;
    }
    let lit = world.block_at(pos).and_then(|state| {
        let registry = world.registry();
        let lit = lit(registry.block_id(state)?)?;
        registry.get(lit.0).map(|entry| entry.default_state_id)
    });
    if let Some(lit) = lit {
        write_block(world, pos, lit, false);
        world_changed(world, pos, false);
    }
}

/// Where an actor stands.
struct Standing {
    feet: DVec3,
    /// A sneaking player leaves ore dark.
    careful: bool,
}

/// Exclusive system: the blocks mobs and players stand on react to them.
pub(crate) fn step_on_blocks(world: &mut World) {
    let mut standing = Vec::new();
    let mut mobs = world.query_filtered::<(&Position, &OnGround), (With<MobKind>, Without<Dead>)>();
    for (position, on_ground) in mobs.iter(world) {
        if on_ground.0 {
            standing.push(Standing {
                feet: position.0,
                careful: false,
            });
        }
    }
    let mut players = world.query_filtered::<(
        &Position,
        &PlayerInput,
        Option<&PlayerState>,
        Option<&GameMode>,
    ), (With<Player>, Without<Dead>)>();
    for (position, input, state, mode) in players.iter(world) {
        if input.on_ground && mode.is_none_or(GameMode::has_collision) {
            standing.push(Standing {
                feet: position.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT,
                careful: state.is_some_and(|state| state.sneaking),
            });
        }
    }
    for Standing { feet, careful } in standing {
        if !feet.is_finite() {
            continue;
        }
        let pos = (feet - DVec3::Y * UNDERFOOT).floor().as_ivec3();
        let Some(state) = world.block_at(pos) else {
            continue;
        };
        match world.registry().block_id(state) {
            Some(BlockId::REDSTONE_ORE | BlockId::DEEPSLATE_REDSTONE_ORE) if !careful => {
                touched(world, pos);
            }
            Some(BlockId::BIG_DRIPLEAF) if feet.y > f64::from(pos.y) + LEAF_TOP => {
                tilt(world, pos, state);
            }
            _ => {}
        }
    }
}

/// Start the leaf `state` at `pos` shaking, if it is one that lies still.
fn tilt(world: &mut World, pos: IVec3, state: u32) {
    let next = world.registry().get_by_runtime_id(state).and_then(|leaf| {
        let still = leaf.state_value(state, "big_dripleaf_head") == Some(StateValue::Byte(1))
            && leaf.state_value(state, TILT) == Some(StateValue::Str("none"));
        let (first, ..) = TILTS[0];
        still
            .then(|| leaf.with_state_value(state, TILT, StateValue::Str(first)))
            .flatten()
    });
    if let Some(next) = next {
        write_block(world, pos, next, false);
        schedule(world, pos, TILTS[0].1);
    }
}

/// The tick due at `pos`, where `state` of `entry` stands: a tilting leaf goes
/// on to its next stage. Whether the block is a big dripleaf.
pub(crate) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if entry.block_id() != BlockId::BIG_DRIPLEAF {
        return false;
    }
    let stage = TILTS
        .iter()
        .position(|&(stage, ..)| entry.state_value(state, TILT) == Some(StateValue::Str(stage)));
    let Some(stage) = stage else {
        return true;
    };
    if let Some(next) = entry.with_state_value(state, TILT, StateValue::Str(TILTS[stage].2)) {
        write_block(world, pos, next, false);
        if let Some((_, ticks, _)) = TILTS.get(stage + 1) {
            schedule(world, pos, *ticks);
        }
    }
    true
}
