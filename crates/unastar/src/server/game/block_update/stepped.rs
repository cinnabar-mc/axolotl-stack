//! Blocks that react to who touches them: a big dripleaf tilts under an actor
//! and redstone ore lights up.
//!
//! None of it is measured on BDS 1.26.51 yet; the rules and times are Java
//! Edition's (`docs/parity` lists them as provisional). BDS is only seen
//! keeping a tilted leaf that nobody stepped on as it was set
//! (`redstone/redstone_dust_blocks.json`): the leaf moves on by its own ticks.
//!
//! - A leaf somebody stands on shakes, tilts halfway, then drops them (it has no
//!   collision then) and comes back up. A projectile tilts it all the way at
//!   once. Power keeps a leaf up, and lifts a tilted one (BDS shows that much:
//!   `redstone/redstone_dust_blocks.json`). A leaf left tilted by a restart or an
//!   unloaded chunk, which drop the planned ticks, goes on when somebody touches
//!   it, a flat one also at a change beside it.
//! - Ore lights when a player hits or clicks it, or when a player who does not
//!   sneak or a mob walks on it; a random tick turns it dark again
//!   (`random_ticks`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::{NEIGHBOURS, world_changed};
use crate::entity::components::{GameMode, OnGround, Player, PlayerInput, PlayerState, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_use::{is_scheduled, schedule};
use crate::server::game::blocks::together::{tell, together};
use crate::server::game::blocks::write_block;
use crate::server::game::types::BlockRegistryResource;

/// The stages of a leaf after the first, and the ticks each stage before lasts.
const TILTS: [(&str, u64, &str); 3] = [
    ("unstable", 10, "partial_tilt"),
    ("partial_tilt", 10, "full_tilt"),
    ("full_tilt", 100, "none"),
];

const TILT_DOWN: &str = "tilt_down.big_dripleaf";
const TILT_UP: &str = "tilt_up.big_dripleaf";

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
    actor: Entity,
    feet: DVec3,
    /// A sneaking player leaves ore dark.
    careful: bool,
}

/// Exclusive system: the blocks mobs and players stand on react to them.
pub(crate) fn step_on_blocks(world: &mut World) {
    let mut standing = Vec::new();
    let mut mobs =
        world.query_filtered::<(Entity, &Position, &OnGround), (With<MobKind>, Without<Dead>)>();
    for (actor, position, on_ground) in mobs.iter(world) {
        if on_ground.0 {
            standing.push(Standing {
                actor,
                feet: position.0,
                careful: false,
            });
        }
    }
    let mut players = world.query_filtered::<(
        Entity,
        &Position,
        &PlayerInput,
        Option<&PlayerState>,
        Option<&GameMode>,
    ), (With<Player>, Without<Dead>)>();
    for (actor, position, input, state, mode) in players.iter(world) {
        if input.on_ground && mode.is_none_or(GameMode::has_collision) {
            standing.push(Standing {
                actor,
                feet: position.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT,
                careful: state.is_some_and(|state| state.sneaking),
            });
        }
    }
    for Standing {
        actor,
        feet,
        careful,
    } in standing
    {
        if !feet.is_finite() {
            continue;
        }
        let pos = (feet - DVec3::Y * UNDERFOOT).floor().as_ivec3();
        // A flat leaf has no collision: they stand in it.
        let inside = feet.floor().as_ivec3();
        if inside != pos {
            resume(world, inside, "full_tilt");
        }
        let Some(state) = world.block_at(pos) else {
            continue;
        };
        match world.registry().block_id(state) {
            Some(BlockId::REDSTONE_ORE | BlockId::DEEPSLATE_REDSTONE_ORE) if !careful => {
                touched(world, pos);
            }
            Some(
                BlockId::SCULK_SENSOR | BlockId::CALIBRATED_SCULK_SENSOR | BlockId::SCULK_SHRIEKER,
            ) if !careful => {
                crate::server::game::sculk::stepped_on(world, actor, pos);
            }
            Some(BlockId::BIG_DRIPLEAF) if feet.y > f64::from(pos.y) + LEAF_TOP => {
                tilt(world, pos, state);
            }
            _ => {}
        }
    }
}

/// A change at `pos`: a flat leaf there or beside it that waits for no tick
/// comes back up.
pub(crate) fn changed(world: &mut World, pos: IVec3) {
    for at in std::iter::once(pos).chain(NEIGHBOURS.map(|offset| pos + offset)) {
        if !lift_powered(world, at) {
            resume(world, at, "full_tilt");
        }
    }
}

/// The leaf `state` of `entry` at `pos` goes to `tilt`, with its sound.
fn move_leaf(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32, tilt: &'static str) {
    let Some(next) = entry
        .with_state_value(state, TILT, StateValue::Str(tilt))
        .filter(|next| *next != state)
    else {
        return;
    };
    // Told before the sound.
    together(world, |world| {
        write_block(world, pos, next, false);
        tell(world);
    });
    let sound = match tilt {
        "unstable" => return,
        "none" => TILT_UP,
        _ => {
            crate::server::game::vibration::at_block(
                world,
                pos,
                crate::server::game::vibration::GameEvent::BlockChange,
                None,
            );
            TILT_DOWN
        }
    };
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    crate::entity::mob::net::sound::play_level_sound(world, None, centre, sound, -1);
}

fn leaf_at(world: &World, pos: IVec3) -> Option<(BlockEntry, u32)> {
    let state = world.block_at(pos)?;
    let entry = world.registry().get_by_runtime_id(state)?;
    (entry.block_id() == BlockId::BIG_DRIPLEAF).then(|| (entry.clone(), state))
}

fn is_powered(world: &World, pos: IVec3) -> bool {
    crate::server::game::redstone::strength_at(world, pos) > 0
}

/// Power lifts the tilted leaf at `pos`, if there is one. Whether it did.
fn lift_powered(world: &mut World, pos: IVec3) -> bool {
    let Some((entry, state)) = leaf_at(world, pos) else {
        return false;
    };
    let lifts = tilt_of(&entry, state) != Some("none") && is_powered(world, pos);
    if lifts {
        move_leaf(world, pos, &entry, state, "none");
    }
    lifts
}

/// A projectile hit the block at `pos`: a leaf there drops flat at once.
pub(crate) fn shot(world: &mut World, pos: IVec3) {
    let Some((entry, state)) = leaf_at(world, pos) else {
        return;
    };
    let head = entry.state_value(state, "big_dripleaf_head") == Some(StateValue::Byte(1));
    if head && !is_powered(world, pos) {
        move_leaf(world, pos, &entry, state, "full_tilt");
        resume(world, pos, "full_tilt");
    }
}

/// Plan the next tick of the leaf at `pos` if it is at `stage` and none is
/// planned.
fn resume(world: &mut World, pos: IVec3, stage: &str) {
    let tilted = world.block_at(pos).is_some_and(|state| {
        world.registry().is(state, BlockId::BIG_DRIPLEAF)
            && world
                .registry()
                .get_by_runtime_id(state)
                .is_some_and(|leaf| tilt_of(leaf, state) == Some(stage))
    });
    if tilted
        && !is_scheduled(world, pos)
        && let Some((_, ticks, _)) = TILTS.iter().find(|(at, ..)| *at == stage)
    {
        schedule(world, pos, *ticks);
    }
}

/// The ticks until the leaf `state` goes on, if it is tilting.
pub(crate) fn tilt_wait(leaf: &BlockEntry, state: u32) -> Option<u64> {
    if leaf.block_id() != BlockId::BIG_DRIPLEAF {
        return None;
    }
    let stage = tilt_of(leaf, state)?;
    TILTS
        .iter()
        .find(|(at, ..)| *at == stage)
        .map(|(_, ticks, _)| *ticks)
}

fn tilt_of(leaf: &BlockEntry, state: u32) -> Option<&'static str> {
    match leaf.state_value(state, TILT)? {
        StateValue::Str(tilt) => Some(tilt),
        _ => None,
    }
}

/// Start the leaf `state` at `pos` shaking if it lies still, or let it go on if
/// it was left halfway.
fn tilt(world: &mut World, pos: IVec3, state: u32) {
    for stage in ["unstable", "partial_tilt"] {
        resume(world, pos, stage);
    }
    let next = world.registry().get_by_runtime_id(state).and_then(|leaf| {
        let still = leaf.state_value(state, "big_dripleaf_head") == Some(StateValue::Byte(1))
            && tilt_of(leaf, state) == Some("none");
        let (first, ..) = TILTS[0];
        still
            .then(|| leaf.with_state_value(state, TILT, StateValue::Str(first)))
            .flatten()
    });
    if let Some(next) = next.filter(|_| !is_powered(world, pos)) {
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
        .position(|&(stage, ..)| tilt_of(entry, state) == Some(stage));
    let Some(stage) = stage else {
        return true;
    };
    if lift_powered(world, pos) {
        return true;
    }
    move_leaf(world, pos, entry, state, TILTS[stage].2);
    if let Some((_, ticks, _)) = TILTS.get(stage + 1) {
        schedule(world, pos, *ticks);
    }
    true
}
