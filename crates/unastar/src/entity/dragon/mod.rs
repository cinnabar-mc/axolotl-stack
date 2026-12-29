//! The ender dragon.
//!
//! It is a mob like any other to its definition (health, boss bar, families,
//! component groups) but thinks and moves by rules of its own, not by goals over
//! a path: [`tick_dragons`] runs the phase it is in ([`phases`]), flies it one
//! step ([`flight`]), lets it break what it flies through and hurt whom it
//! touches ([`contact`]), and heals it from the crystals near it ([`crystals`]).
//! What hurts it depends on the part that was hit ([`parts`], [`hits`]).
//!
//! Every place is relative to a centre: the top of the ground there is where it
//! perches and dies, and it flies around it. The fight in the End ([`fight`]) gives
//! its dragon one ([`enter`]); any other makes for (0, 0) of its dimension, wherever
//! it appears, as on BDS 1.26.51.
//!
//! The definition's groups follow the phases: `on_start_landing` fires as it
//! comes down, `on_start_takeoff` as it leaves its perch, `on_death` as it dies.
//! The phase itself is not saved. A loaded dragon goes on by its groups: one that
//! was down lands again, any other flies on. One that is dying goes on dying
//! ([`record`]).
//!
//! Its deaths are BDS 1.26.51's (`mob/testdata/bds-1.26.51-dragon-death.json`). The
//! numbers of its goals are the published ones; how it flies, decides, strikes and is hurt
//! is measured on BDS 1.26.71 (`docs/research/dragon-bds-1.26.71.md`).

mod contact;
mod crystals;
pub mod fight;
mod flight;
mod hits;
mod parts;
mod phases;
pub(in crate::entity) mod record;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;

use self::contact::Reach;
use self::flight::{Flight, heading};
use self::parts::{Part, Parts, Pose, Trail};
use crate::entity::EntityRandom;
use crate::entity::components::{Position, Rotation, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::wire_actor_id;
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::systems::BlockSource;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};

pub use crystals::{HealsDragons, crystal_destroyed};
pub use phases::Phase;

pub(crate) use hits::{aim_blow, aim_shot, meets, taken, wounded};

/// The experience of a dragon: a world's first, and every other.
pub const FIRST_EXPERIENCE: u32 = 12_000;
pub const LATER_EXPERIENCE: u32 = 500;

/// Blocks all dragons together may look at in a tick for something to break. A
/// safety cap of ours: one dragon looks at up to 250.
const CELLS_PER_TICK: usize = 4096;

/// Ticks before its first growl, then between two in flight, with a draw on top
/// (BDS 1.26.51: the first in the 101st, then 204 to 399 apart).
const FIRST_GROWL: u32 = 100;
const GROWL: (u32, u32) = (200, 200);
/// Wing beats a tick: perched, and in flight at no speed.
const PERCHED_BEAT: f64 = 0.1;
const FLYING_BEAT: f64 = 0.2;
/// The wings are heard as they pass this point of their beat (its cosine).
const BEAT_HEARD: f64 = -0.3;
const FLAP_SOUND: &str = "flap";
/// Its growl, in flight and before it breathes.
const GROWL_SOUND: &str = "mad";
/// How it warns whom it sets its eyes on.
const WARNING_SOUND: &str = "mob.warning";
/// Where BDS 1.26.51 has its sounds come from: from its head, this far up and
/// ahead, or from the middle of its box.
const HEAD_HEARD: (f64, f64) = (1.0, 5.6875);
const MIDDLE_HEARD: f64 = 2.0;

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
    /// Where it was a tick ago, and its parts: what it bites with.
    held: Option<(DVec3, Parts)>,
    /// Breaths, and damage it took, since it perched.
    breaths: u32,
    borne: f32,
    /// It bore too much there.
    driven_off: bool,
    /// The crystal that heals it.
    healer: Option<Entity>,
    /// The part the hit about to hurt it met.
    struck: Option<Part>,
    /// It was told to die, not struck down: it does not fly to its centre first.
    killed: bool,
    /// Whom it has its eyes on, as its viewers are told.
    target: Option<Entity>,
    /// It has since the last tick, and warns them in this one.
    warns: bool,
    /// Ticks it lives.
    age: u64,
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

/// What a newly spawned `actor` has of this module's: a dragon its state, an end
/// crystal its power to heal one.
pub(in crate::entity) fn born(world: &mut World, actor: Entity, class: ActorType) {
    match class {
        ActorType::EnderDragon => {
            world.entity_mut(actor).insert(Dragon {
                growl_in: FIRST_GROWL,
                ..Dragon::default()
            });
        }
        ActorType::EnderCrystal => {
            world.entity_mut(actor).insert(HealsDragons);
        }
        _ => {}
    }
}

/// Give `dragon` its place in a fight. It starts over, flying, unless it is dying.
pub fn enter(world: &mut World, dragon: Entity, stage: Stage) {
    let yaw = facing(world, dragon);
    if let Some(mut state) = world.get_mut::<Dragon>(dragon) {
        let phase = Some(state.phase).filter(|phase| matches!(phase, Phase::Fading(_)));
        *state = Dragon {
            stage: Some(stage),
            phase: phase.unwrap_or_default(),
            killed: state.killed,
            growl_in: FIRST_GROWL,
            flight: Flight {
                yaw,
                ..Flight::default()
            },
            ..Dragon::default()
        };
    }
}

fn facing(world: &World, dragon: Entity) -> f64 {
    world
        .get::<Rotation>(dragon)
        .map_or(0.0, |rotation| f64::from(rotation.yaw))
}

/// Where the head of a dragon with its feet there is heard, and its middle.
fn heard_ahead(feet: DVec3, yaw: f64) -> DVec3 {
    let (up, ahead) = HEAD_HEARD;
    feet + DVec3::Y * up + heading(yaw) * ahead
}

fn heard(feet: DVec3) -> DVec3 {
    feet + DVec3::Y * MIDDLE_HEARD
}

/// The dragon's health is gone. Its body stays for a death of its own
/// ([`phases`]): `true` for a dragon, which no other death then takes.
pub(in crate::entity) fn falls(world: &mut World, mob: Entity) -> bool {
    use ActorDamageCause::{Override, SelfDestruct, Void};
    let killed = world
        .get::<LastHurt>(mob)
        .is_some_and(|hurt| matches!(hurt.cause, Override | SelfDestruct | Void));
    let Some(mut state) = world.get_mut::<Dragon>(mob) else {
        return false;
    };
    state.killed = killed;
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
    let top = ground(world, centre).filter(|&top| {
        let block = centre.with_y(top - 1.0).floor().as_ivec3();
        world.block_at(block).is_some_and(|state| state != *AIR)
    });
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
        if let Some(reach) = tick(world, dragon, &mut cells) {
            contact::touch(world, dragon, &reach, bystanders);
        }
    }
}

/// One tick of `dragon`; what it strikes with, while it lives.
fn tick(world: &mut World, dragon: Entity, cells: &mut usize) -> Option<Reach> {
    let feet = world.get::<Position>(dragon)?.0;
    // It waits, frozen, for its chunk, as every mob does.
    ground(world, feet)?;
    let mut state = std::mem::take(&mut *world.get_mut::<Dragon>(dragon)?);
    // What a hit that came to nothing had aimed at.
    state.struck = None;
    phases::think(world, dragon, &mut state, feet);
    // Its death may be over.
    world.get_entity(dragon).ok()?;
    let from = feet;
    let feet = fly(world, dragon, &mut state, from);
    let target = state
        .target
        .map_or(0, |target| wire_actor_id(world, target));
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(dragon) {
        metadata.set_long(ids::TARGET, target);
    }
    let reach = world.get::<Dead>(dragon).is_none().then(|| {
        let parts = state.pose(feet).parts();
        state.braked = contact::crush(world, &parts, cells);
        crystals::heal(world, dragon, &mut state, feet);
        be_heard(world, dragon, &mut state, (from, feet));
        let held = state.held.replace((feet, parts));
        Reach {
            wings: parts,
            jaws: held
                .map(|(was, parts)| parts.map(|(part, aabb)| (part, aabb.offset(feet - was)))),
        }
    });
    *world.get_mut::<Dragon>(dragon)? = state;
    reach
}

/// Move the dragon the way its phase flies; where it is then.
fn fly(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) -> DVec3 {
    let step = match phases::pace(world, dragon, state.phase) {
        Some(pace) => state.flight.steer(feet, pace, state.braked),
        None => {
            state.flight.motion = DVec3::ZERO;
            DVec3::ZERO
        }
    };
    let feet = if ground(world, feet + step).is_some() {
        feet + step
    } else {
        // Out there it would be frozen, and saved with no chunk.
        phases::turn_back(state);
        feet
    };
    state.trail.note(state.flight.yaw, feet.y);
    // It moves itself: block physics has nothing to add.
    world.entity_mut(dragon).insert((
        Position(feet),
        Velocity(DVec3::ZERO),
        Rotation::new(state.flight.yaw as f32, 0.0),
    ));
    feet
}

/// Its wings and its growl, as it moves from one place to another.
fn be_heard(world: &mut World, dragon: Entity, state: &mut Dragon, (from, to): (DVec3, DVec3)) {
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
        // BDS sends the wings between its two moves of a tick.
        let at = heard(from.midpoint(to));
        play_level_sound(world, Some(dragon), at, FLAP_SOUND, -1);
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
    let at = heard_ahead(from, state.flight.yaw);
    play_level_sound(world, Some(dragon), at, GROWL_SOUND, -1);
}
