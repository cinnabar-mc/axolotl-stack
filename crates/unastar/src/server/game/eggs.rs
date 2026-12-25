//! Turtle eggs and frog spawn: laid by their mobs, cracking and hatching on
//! random ticks, trampled by whoever stands or lands on them.
//!
//! - A clutch on sand goes from uncracked to cracked to nearly hatched and
//!   then lets one baby turtle out per egg. Before dawn ([`EGG_HATCH_HOURS`])
//!   every random tick brings it a stage further, at other times one in
//!   [`EGG_CRACK_ROLL`]. A baby's home is where it hatched
//!   (`minecraft:home`).
//! - Frog spawn hatches into tadpoles on one random tick in
//!   [`FROG_SPAWN_HATCH_ROLL`].
//! - Any mob or player that stands on a clutch may break an egg, and more
//!   likely one that lands on it. Turtles and bats never do, a zombie does
//!   not by landing (it stomps on purpose, `mob::ai::shore`), and mobs only
//!   with `mobGriefing` on.
//!
//! The sounds are the level sound events the published schema and the vanilla
//! resource pack name for these blocks. Everything else is provisional: no
//! capture shows a clutch or frog spawn hatch, or being trampled, so the
//! chances, hours and counts are Java Edition's (`mob::constants`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::actor_identifiers::ActorType;

use super::blocks::set_block;
use super::vibration::{GameEvent, at_block, to_block};
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Health, OnGround, Player, PlayerState, Position};
use crate::entity::mob::ai::shore::{EggWork, clutch_at, takes_egg};
use crate::entity::mob::components::LayEggGoal;
use crate::entity::mob::constants::{
    EGG_CRACK_ROLL, EGG_HATCH_HOURS, EGG_LAND_ROLL, EGG_STEP_ROLL, FROG_SPAWN_HATCH_ROLL,
    FROG_SPAWN_TADPOLES,
};
use crate::entity::mob::events::{fire_named, is_family};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockId, StateValue};
use crate::world::chunk::blocks::AIR;
use crate::world::rules::{GameRules, WorldTime};

const COUNT: &str = "turtle_egg_count";
const COUNTS: [&str; 4] = ["one_egg", "two_egg", "three_egg", "four_egg"];
const CRACKS: &str = "cracked_state";
/// The stages of a clutch; past the last it hatches.
const STAGES: [&str; 3] = ["no_cracks", "cracked", "max_cracked"];

/// Which of `names` the block state `state` has as its `property`.
fn step(world: &World, state: u32, property: &str, names: &[&str]) -> Option<usize> {
    match world
        .registry()
        .get_by_runtime_id(state)?
        .state_value(state, property)?
    {
        StateValue::Str(value) => names.iter().position(|name| *name == value),
        _ => None,
    }
}

fn with(world: &World, state: u32, property: &str, value: &'static str) -> Option<u32> {
    world.registry().get_by_runtime_id(state)?.with_state_value(
        state,
        property,
        StateValue::Str(value),
    )
}

/// `sound` at the eggs, after what became of their block.
fn play(world: &mut World, pos: IVec3, sound: &str) {
    super::blocks::together::tell(world);
    let centre = pos.as_dvec3() + DVec3::splat(0.5);
    play_level_sound(world, None, centre, sound, -1);
}

/// A player set down what is at `pos`: a turtle's first egg on sand glitters, at the
/// corner of its block (BDS 1.26.51, `holders`), and one put to it does not
/// (`turtle_egg_onto_turtle_egg`).
pub(super) fn placed(world: &World, pos: IVec3) {
    const GLITTER: i32 = 2034;
    let Some(state) = world.block_at(pos).filter(|_| clutch_at(world, pos)) else {
        return;
    };
    let on_sand = world
        .block_at(pos - IVec3::Y)
        .and_then(|below| world.registry().get_by_runtime_id(below))
        .is_some_and(|block| {
            matches!(
                block.string_id.as_str(),
                "minecraft:sand" | "minecraft:red_sand" | "minecraft:suspicious_sand"
            )
        });
    if on_sand && step(world, state, COUNT, &COUNTS) == Some(0) {
        let data = super::types::block_network_ids(world).to_wire(state) as i32;
        crate::entity::mob::net::sound::level_event(world, pos.as_dvec3(), GLITTER, data);
    }
}

/// The random tick of the turtle eggs or frog spawn `state` at `pos`.
pub(super) fn random_tick(world: &mut World, pos: IVec3, state: u32, rng: &mut impl Rng) {
    if world.registry().is(state, BlockId::FROG_SPAWN) {
        if rng.gen_range(0..FROG_SPAWN_HATCH_ROLL) == 0 {
            hatch_frog_spawn(world, pos, rng);
        }
        return;
    }
    let hour = world
        .get_resource::<WorldTime>()
        .map_or(0, |time| time.time_of_day());
    let ripens = EGG_HATCH_HOURS.contains(&hour) || rng.gen_range(0..EGG_CRACK_ROLL) == 0;
    if !ripens || !on_sand(world, pos) {
        return;
    }
    let (Some(stage), Some(eggs)) = (
        step(world, state, CRACKS, &STAGES),
        step(world, state, COUNT, &COUNTS),
    ) else {
        return;
    };
    let Some(&next) = STAGES.get(stage + 1) else {
        hatch_clutch(world, pos, eggs + 1, rng);
        return;
    };
    if let Some(cracked) = with(world, state, CRACKS, next) {
        set_block(world, pos, cracked, false);
        at_block(world, pos, GameEvent::BlockChange, None);
        play(world, pos, "block.turtle_egg.crack");
    }
}

/// Give the block at `pos` one random tick, as [`super::random_ticks`] does.
#[cfg(test)]
pub(crate) fn random_tick_at(world: &mut World, pos: IVec3, rng: &mut rand::rngs::StdRng) {
    use super::random_ticks::{Live, random_tick};
    let state = world.block_at(pos).expect("a loaded block");
    random_tick(&mut Live(world), pos, state, rng);
}

fn on_sand(world: &World, pos: IVec3) -> bool {
    world
        .block_at(pos - IVec3::Y)
        .and_then(|state| world.registry().block_id(state))
        .is_some_and(|block| matches!(block, BlockId::SAND | BlockId::RED_SAND))
}

fn hatch_clutch(world: &mut World, pos: IVec3, eggs: usize, rng: &mut impl Rng) {
    set_block(world, pos, *AIR, false);
    at_block(world, pos, GameEvent::BlockDestroy, None);
    play(world, pos, "block.turtle_egg.hatch");
    for k in 0..eggs {
        let offset = DVec3::new(0.3 + k as f64 * 0.2, 0.0, 0.3);
        bear(world, ActorType::Turtle, pos.as_dvec3() + offset, rng);
    }
}

fn hatch_frog_spawn(world: &mut World, pos: IVec3, rng: &mut impl Rng) {
    set_block(world, pos, *AIR, false);
    play(world, pos, "block.frog_spawn.hatch");
    for _ in 0..rng.gen_range(FROG_SPAWN_TADPOLES) {
        // Into the water under the spawn, clear of the blocks beside it.
        let offset = DVec3::new(rng.gen_range(0.4..=0.6), -0.7, rng.gen_range(0.4..=0.6));
        bear(world, ActorType::Tadpole, pos.as_dvec3() + offset, rng);
    }
}

fn bear(world: &mut World, actor: ActorType, feet: DVec3, rng: &mut impl Rng) {
    let yaw = rng.gen_range(0.0f32..360.0);
    if let Err(error) = spawn_mob(world, actor.name(), feet, yaw, SpawnCause::Born) {
        tracing::warn!(actor = actor.name(), %error, "nothing came out of an egg");
    }
}

/// Do an egg goal's work for `mob`.
pub(crate) fn finish(world: &mut World, mob: Entity, work: EggWork) {
    match work {
        EggWork::Lay(on) => lay(world, mob, on),
        EggWork::Stomp(pos) => {
            // Another zombie may have been faster.
            if clutch_at(world, pos) {
                set_block(world, pos, *AIR, false);
                at_block(world, pos, GameEvent::BlockDestroy, Some(mob));
                play(world, pos, "block.turtle_egg.break");
            }
        }
    }
}

/// `mob` lays its egg on the block at `on`: a turtle's clutch has one to four
/// (published: "the number of eggs in the block is randomly set").
fn lay(world: &mut World, mob: Entity, on: IVec3) {
    let Some(goal) = world.get::<LayEggGoal>(mob).cloned() else {
        return;
    };
    if world.get::<Dead>(mob).is_some() || !takes_egg(world, &goal, on) {
        return;
    }
    let mut egg = goal.egg;
    if world.registry().is(egg, BlockId::TURTLE_EGG) {
        let count = world
            .resource_mut::<EntityRandom>()
            .0
            .gen_range(0..COUNTS.len());
        egg = with(world, egg, COUNT, COUNTS[count]).unwrap_or(egg);
    }
    let nest = on + IVec3::Y;
    set_block(world, nest, egg, false);
    to_block(world, nest, egg, GameEvent::BlockPlace, Some(mob));
    if let Some(sound) = &goal.sound {
        play(world, nest, sound);
    }
    if let Some(event) = &goal.on_lay {
        fire_named(world, mob, event, None, "lay_egg");
    }
}

/// Break one egg of the clutch at `pos`.
fn break_one(world: &mut World, pos: IVec3) {
    let Some(state) = world.block_at(pos) else {
        return;
    };
    let left = step(world, state, COUNT, &COUNTS)
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| with(world, state, COUNT, COUNTS[index]));
    set_block(world, pos, left.unwrap_or(*AIR), false);
    play(world, pos, "block.turtle_egg.break");
}

/// The clutch `actor` breaks an egg of when it treads on it with its feet at
/// `feet`; none when it may not.
fn trodden(world: &World, actor: Entity, feet: DVec3) -> Option<IVec3> {
    // The top of a clutch is under half a block up in its own cell.
    let pos = (feet - DVec3::Y * 0.01).floor().as_ivec3();
    if !clutch_at(world, pos) || world.get::<Health>(actor).is_some_and(Health::is_dead) {
        return None;
    }
    let may = match world.get::<MobKind>(actor) {
        Some(kind) => {
            !matches!(kind.0.actor_type, Some(ActorType::Turtle | ActorType::Bat))
                && world
                    .get_resource::<GameRules>()
                    .is_none_or(|rules| rules.mob_griefing)
        }
        None => world
            .get::<GameMode>(actor)
            .is_some_and(|mode| *mode != GameMode::Spectator),
    };
    may.then_some(pos)
}

/// `actor` landed with its feet at `feet`.
pub(crate) fn land(world: &mut World, actor: Entity, feet: DVec3) {
    if let Some(pos) = trodden(world, actor, feet)
        && !is_family(world, actor, "zombie")
        && world
            .resource_mut::<EntityRandom>()
            .0
            .gen_range(0..EGG_LAND_ROLL)
            == 0
    {
        break_one(world, pos);
    }
}

/// The actors that may tread on eggs, with their feet when they stand.
type Treader = (
    Entity,
    &'static Position,
    Option<&'static OnGround>,
    Option<&'static PlayerState>,
    Has<Player>,
);

/// System (exclusive, after physics): each actor standing on a clutch breaks
/// an egg one tick in [`EGG_STEP_ROLL`]. The chance is taken by turns, by
/// entity and tick, so that a tick reads a block for one actor in a hundred.
#[allow(clippy::type_complexity)]
pub(crate) fn tread(
    world: &mut World,
    actors: &mut QueryState<Treader, (Or<(With<MobKind>, With<Player>)>, Without<Dead>)>,
    mut due: Local<Vec<(Entity, DVec3)>>,
) {
    let now = world.resource::<crate::ecs::TickCounter>().current;
    due.extend(
        actors
            .iter(world)
            .filter_map(|(actor, position, ground, state, player)| {
                // Scattered, or neighbours would tread in step.
                let turn = u64::from(actor.index())
                    .wrapping_mul(0x9E37_79B9)
                    .wrapping_add(now)
                    .wrapping_mul(0xD1B5_4A32_D192_ED03)
                    >> 32;
                if turn % u64::from(EGG_STEP_ROLL) != 0 {
                    return None;
                }
                if player {
                    let sneaks = state.is_some_and(|state| state.sneaking);
                    let feet = position.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
                    return (!sneaks).then_some((actor, feet));
                }
                ground
                    .is_some_and(|ground| ground.0)
                    .then_some((actor, position.0))
            }),
    );
    for (actor, feet) in due.drain(..) {
        if let Some(pos) = trodden(world, actor, feet) {
            break_one(world, pos);
        }
    }
}
