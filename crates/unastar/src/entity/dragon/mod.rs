//! The ender dragon.
//!
//! It is a mob like any other to its definition (health, boss bar, families,
//! component groups) but thinks and moves by rules of its own, not by goals over
//! a path: [`tick_dragons`] runs the phase it is in ([`phases`]), flies it one
//! step ([`flight`]), lets it break what it flies through and hurt whom it
//! touches ([`contact`]), and heals it from the crystals near it. What hurts it
//! depends on the part that was hit ([`parts`], [`hits`]).
//!
//! Every place is relative to a centre: the top of the ground there is where it
//! perches and dies, and it flies around it. A fight gives its dragon one
//! ([`enter`]); any other dragon takes the place it appeared at.
//!
//! The definition's groups follow the phases: `on_start_landing` fires as it
//! comes down, `on_start_takeoff` as it leaves its perch, `on_death` as it dies.
//! The phase itself is not saved. A loaded dragon goes on by its groups: one that
//! was down lands again, any other flies on, around where it was.
//!
//! No capture shows a dragon do anything. The numbers of its goals are the
//! published ones; they fit Java Edition's dragon exactly, so what they leave
//! open is that dragon's, and provisional.

mod contact;
mod flight;
mod hits;
mod parts;
mod phases;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_identifiers::ActorType;

use self::flight::Flight;
use self::parts::{Part, Parts, Pose, Trail};
use self::phases::Phase;
use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{Health, Position, Rotation, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::end_crystal::{self, EndCrystal};
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Dead;
use crate::world::chunk::MIN_Y;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

pub(crate) use hits::{aim_blast, aim_blow, aim_shot, crystal_destroyed, meets, taken, wounded};

/// The native actor this module runs.
pub(crate) const DRAGON: ActorType = ActorType::EnderDragon;

/// The experience of a dragon: a world's first, and every other.
pub const FIRST_EXPERIENCE: u32 = 12_000;
pub const LATER_EXPERIENCE: u32 = 500;

/// Blocks all dragons together may look at in a tick for something to break. A
/// safety cap of ours: one dragon looks at up to 250.
const CELLS_PER_TICK: usize = 4096;

/// A crystal this near its box heals the dragon, one point every so many ticks.
const HEAL_RANGE: f64 = 32.0;
const HEAL_TICKS: u64 = 10;
/// One tick in this many it looks for the nearest crystal.
const HEAL_LOOK: u32 = 10;
/// The dragon's box, from its definition.
const HALF_WIDTH: f64 = 6.5;

/// Ticks between two growls in flight, and a draw on top.
const GROWL: (u32, u32) = (200, 200);
/// Wing beats a tick: perched, and in flight at no speed.
const PERCHED_BEAT: f64 = 0.1;
const FLYING_BEAT: f64 = 0.2;
/// The wings are heard as they pass this point of their beat (its cosine).
const BEAT_HEARD: f64 = -0.3;
const FLAP_SOUND: &str = "flap";
const GROWL_SOUND: &str = "mad";

/// Where a dragon fights, and what it leaves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    /// It perches on the ground here and flies rounds around it.
    pub centre: DVec3,
    pub experience: u32,
}

/// The ender dragon's own state.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub struct Dragon {
    stage: Option<Stage>,
    phase: Phase,
    flight: Flight,
    trail: Trail,
    /// Breaths, and damage it took, since it perched.
    breaths: u32,
    borne: f32,
    /// The crystal that heals it.
    healer: Option<Entity>,
    /// The part the hit about to hurt it met.
    struck: Option<Part>,
    /// Who destroyed a crystal: it turns on them.
    provoked: Option<Entity>,
    /// It is in something it cannot break.
    braked: bool,
    growl_in: u32,
    beat: f64,
}

impl Dragon {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    fn pose(&self, feet: DVec3) -> Pose<'_> {
        Pose {
            feet,
            yaw: self.flight.yaw,
            turning: self.flight.turning,
            trail: &self.trail,
            perched: self.phase.perched(),
        }
    }
}

/// The actor data its class changes: it has no name tag (BDS 1.26.51's summon).
pub(in crate::entity) fn actor_data(metadata: &mut EntityMetadata) {
    metadata.set_byte(ids::NAMETAG_ALWAYS_SHOW, -1);
}

/// Give `dragon` its place in a fight. It starts over, flying.
pub fn enter(world: &mut World, dragon: Entity, stage: Stage) {
    if let Some(mut state) = world.get_mut::<Dragon>(dragon) {
        *state = Dragon {
            stage: Some(stage),
            ..Dragon::default()
        };
    }
}

/// The dragon's health is gone. Its body stays for a death of its own
/// ([`phases`]): `true` for a dragon, which no other death then takes.
pub(in crate::entity) fn falls(world: &mut World, mob: Entity) -> bool {
    if world.get::<Dragon>(mob).is_none() {
        return false;
    }
    world.entity_mut(mob).insert(Dead);
    true
}

/// The top of the ground under `at`; `None` where no chunk is loaded.
fn ground(world: &World, at: DVec3) -> Option<f64> {
    let cell = at.floor().as_ivec3();
    let (cx, cz) = world_to_chunk_coords(cell.x, cell.z);
    let chunk = world
        .get_resource::<ChunkManager>()?
        .get_by_coords(cx, cz)?;
    let (x, _, z) = world_to_local_coords(cell.x, 0, cell.z);
    let top = world.get::<ChunkData>(chunk)?.inner.height_map().at(x, z);
    Some(f64::from(top))
}

/// Where a dragon with this centre perches: on the ground there, or at the
/// centre over nothing.
fn perch(world: &World, centre: DVec3) -> DVec3 {
    let top = ground(world, centre).filter(|&top| top > f64::from(MIN_Y));
    centre.with_y(top.unwrap_or(centre.y))
}

fn one_in(world: &mut World, count: usize) -> bool {
    use rand::Rng;
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    rng.gen_range(0..count.max(1)) == 0
}

/// A draw between 0 and 1.
fn draw(world: &mut World) -> f64 {
    use rand::Rng;
    world.get_resource_or_init::<EntityRandom>().0.r#gen()
}

/// Dragons, but not in the tick they appeared.
type Dragons = (Entity, Option<&'static MobNetState>);

/// System (exclusive, `EntityLogicSet`): every dragon's tick.
pub fn tick_dragons(
    world: &mut World,
    dragons: &mut QueryState<Dragons, With<Dragon>>,
    bystanders: &mut QueryState<contact::Bystander, contact::Hurtable>,
    mut due: Local<Vec<Entity>>,
) {
    due.extend(
        dragons
            .iter(world)
            .filter(|(_, net)| !net.is_some_and(MobNetState::in_spawn_tick))
            .map(|(dragon, _)| dragon),
    );
    let mut cells = CELLS_PER_TICK;
    for dragon in due.drain(..) {
        let Some(parts) = tick(world, dragon, &mut cells) else {
            continue;
        };
        contact::touch(world, dragon, &parts, bystanders);
    }
}

/// One tick of `dragon`; its parts, while it lives.
fn tick(world: &mut World, dragon: Entity, cells: &mut usize) -> Option<Parts> {
    let feet = world.get::<Position>(dragon)?.0;
    // It waits, frozen, for its chunk, as every mob does.
    ground(world, feet)?;
    let mut state = std::mem::take(&mut *world.get_mut::<Dragon>(dragon)?);
    phases::think(world, dragon, &mut state, feet);
    // Its death may be over.
    world.get_entity(dragon).ok()?;
    let feet = fly(world, dragon, &mut state, feet);
    let parts = world.get::<Dead>(dragon).is_none().then(|| {
        let parts = state.pose(feet).parts();
        state.braked = contact::crush(world, &parts, cells);
        heal(world, dragon, &mut state, feet);
        be_heard(world, dragon, &mut state, feet);
        parts
    });
    *world.get_mut::<Dragon>(dragon)? = state;
    parts
}

/// Move the dragon the way its phase flies; where it is then.
fn fly(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) -> DVec3 {
    let step = match phases::pace(world, dragon, state.phase) {
        Some(pace) => state.flight.steer(feet, pace, state.braked),
        None => {
            state.flight.motion = DVec3::ZERO;
            phases::drift(state.phase)
        }
    };
    let feet = feet + step;
    state.trail.note(state.flight.yaw, feet.y);
    // It moves itself: block physics has nothing to add.
    world.entity_mut(dragon).insert((
        Position(feet),
        Velocity(DVec3::ZERO),
        Rotation::new(state.flight.yaw as f32, 0.0),
    ));
    feet
}

/// The nearest crystal gives the dragon health.
fn heal(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) {
    state.healer = state
        .healer
        .filter(|&crystal| world.get::<EndCrystal>(crystal).is_some());
    let now = world.resource::<TickCounter>().current;
    if state.healer.is_some()
        && now.is_multiple_of(HEAL_TICKS)
        && let Some(mut health) = world.get_mut::<Health>(dragon)
        && health.current < health.max
    {
        health.current = (health.current + 1.0).min(health.max);
    }
    if one_in(world, HEAL_LOOK as usize) {
        state.healer = end_crystal::within(world, feet, HEAL_RANGE + HALF_WIDTH)
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(crystal, _)| crystal);
    }
}

/// Its wings and its growl.
fn be_heard(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) {
    let perched = state.phase.perched();
    let beat = if perched {
        PERCHED_BEAT
    } else {
        let motion = state.flight.motion;
        let speed = motion.with_y(0.0).length();
        FLYING_BEAT / (speed * 10.0 + 1.0) * motion.y.exp2()
    };
    let height = |beat: f64| (beat * std::f64::consts::TAU).cos();
    let next = (state.beat + beat).fract();
    if height(next) <= BEAT_HEARD && height(state.beat) > BEAT_HEARD {
        play_level_sound(world, Some(dragon), feet, FLAP_SOUND, -1);
    }
    state.beat = next;
    if perched {
        return;
    }
    if state.growl_in > 0 {
        state.growl_in -= 1;
        return;
    }
    let (least, spread) = GROWL;
    state.growl_in = least + (draw(world) * f64::from(spread)) as u32;
    play_level_sound(world, Some(dragon), feet, GROWL_SOUND, -1);
}
