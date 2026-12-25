//! Sculk sensors and calibrated sculk sensors.
//!
//! A sensor at rest takes a vibration, is active for 30 ticks (a calibrated
//! one for 10), cools down for 10 and rests again. Measured on BDS 1.26.51: the
//! sensors that went off in the redstone and piston sweeps
//! (`mob/tests/sculk.rs`).
//!
//! Active it powers what is around it, the more the nearer the vibration
//! began, and a comparator reads what it was. A calibrated sensor has an input
//! at its back, which it does not power: a signal there makes it take only
//! vibrations of that frequency. A block of amethyst beside a sensor that goes
//! off resonates: other sensors hear that, at the same frequency.
//!
//! The power falls from 15 to 1 over the sensor's range as in Java Edition.
//! BDS left two strengths in the sweeps (`redstone_dust_blocks.json`, the
//! `climb` rows), and nothing there says what the sensors heard. The 10 of the
//! calibrated one is on that line for 5.3 to 6.4 blocks. The 6 of the plain one
//! needs 4.8 to 5.3 blocks, and the cells were 6 apart, which gives 4 at most:
//! the line of a plain sensor is unsettled. That the block under a sensor
//! is powered strongly, and that neither range nor frequency table differ from
//! Java Edition, is the Minecraft Wiki's.

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::{Block, Sculk, SculkKind};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockId, StateValue};
use crate::server::game::block_update::support::Face;
use crate::server::game::redstone::kinds::FACES;
use crate::server::game::redstone::signal_into;
use crate::server::game::vibration::{self, GameEvent, Vibration};

/// The phases of `sculk_sensor_phase`.
const PHASE: &str = "sculk_sensor_phase";
const RESTING: i32 = 0;
const ACTIVE: i32 = 1;
const COOLING: i32 = 2;

const ACTIVE_TICKS: u64 = 30;
const CALIBRATED_ACTIVE_TICKS: u64 = 10;
const COOLING_TICKS: u64 = 10;

/// What a sensor took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Signal {
    power: u8,
    frequency: u8,
}

/// The side a calibrated sensor of `block` has its input on.
fn input(block: &Block) -> Option<Face> {
    match block
        .entry()
        .state_value(block.state, "minecraft:cardinal_direction")?
    {
        StateValue::Str(front) => Face::from_name(front).map(Face::opposite),
        _ => None,
    }
}

pub(super) fn rests(block: &Block) -> bool {
    block.int(PHASE) == RESTING
}

/// The one frequency the sensor `block` at `pos` takes, if its input names one.
pub(super) fn filter(world: &mut World, pos: IVec3, block: &Block) -> Option<u8> {
    let input = input(block).filter(|_| block.kind == SculkKind::Calibrated)?;
    Some(signal_into(world, pos, input)).filter(|wanted| *wanted != 0)
}

/// Whether a resting sensor at `pos` that takes only `filter` takes
/// `vibration`.
pub(super) fn wants(pos: IVec3, filter: Option<u8>, vibration: &Vibration) -> bool {
    let frequency = vibration.event.frequency();
    // Nor does it hear itself being placed or broken.
    let own = matches!(
        vibration.event,
        GameEvent::BlockPlace | GameEvent::BlockDestroy
    ) && vibration.at.floor().as_ivec3() == pos;
    frequency != 0 && !own && filter.is_none_or(|wanted| wanted == frequency)
}

/// The power of a sensor of `kind` for a vibration that began `distance`
/// blocks away.
fn strength(kind: SculkKind, distance: f64) -> u8 {
    let range = f64::from(kind.hearing().unwrap_or(1));
    let lost = (15.0 / range * distance).floor();
    (15.0 - lost).clamp(1.0, 15.0) as u8
}

/// The sensor goes off.
pub(super) fn activate(
    world: &mut World,
    pos: IVec3,
    block: &Block,
    distance: f64,
    event: GameEvent,
    source: Option<Entity>,
) {
    if block.int(PHASE) != RESTING {
        return;
    }
    let ticks = match block.kind {
        SculkKind::Calibrated => CALIBRATED_ACTIVE_TICKS,
        _ => ACTIVE_TICKS,
    };
    let now = vibration::now(world);
    let signal = Signal {
        power: strength(block.kind, distance),
        frequency: event.frequency(),
    };
    let mut sculk = world.resource_mut::<Sculk>();
    sculk.signals.insert(pos, signal);
    sculk.schedule(pos, now + ticks);
    block.set(world, pos, PHASE, StateValue::Int(ACTIVE));
    click(world, pos, "power.on.sculk_sensor");
    let tendrils = Vibration {
        event: GameEvent::TendrilsClick,
        at: vibration::centre(pos),
        source,
    };
    vibration::emit(world, tendrils, None);
    resonate(world, pos, signal.frequency, source);
}

/// The amethyst around the sensor at `pos` passes on what it took. The sound of
/// that is left out: the pack has one, but no level sound event names it.
fn resonate(world: &mut World, pos: IVec3, frequency: u8, source: Option<Entity>) {
    for face in FACES {
        let beside = pos + face.offset();
        let block = world
            .block_at(beside)
            .and_then(|state| world.registry().block_id(state));
        if block != Some(BlockId::AMETHYST_BLOCK) {
            continue;
        }
        let at = vibration::centre(beside);
        let event = GameEvent::Resonate(frequency);
        vibration::emit(world, Vibration { event, at, source }, None);
    }
}

/// Somebody walks on the sensor: it feels a step at no distance.
pub(super) fn stepped_on(world: &mut World, pos: IVec3, block: &Block, actor: Entity) {
    let step = Vibration {
        event: GameEvent::Step,
        at: vibration::centre(pos),
        source: Some(actor),
    };
    if !vibration::is_audible(world, actor, GameEvent::Step) || !rests(block) {
        return;
    }
    let filter = filter(world, pos, block);
    if wants(pos, filter, &step) {
        activate(world, pos, block, 0.0, GameEvent::Step, Some(actor));
    }
}

/// The phase of the sensor is over. One that is at it without a signal was
/// saved like that: it goes on from here.
pub(super) fn next_phase(world: &mut World, pos: IVec3, block: &Block) {
    match block.int(PHASE) {
        ACTIVE => {
            let now = vibration::now(world);
            let mut sculk = world.resource_mut::<Sculk>();
            sculk.schedule(pos, now + COOLING_TICKS);
            block.set(world, pos, PHASE, StateValue::Int(COOLING));
            click(world, pos, "power.off.sculk_sensor");
        }
        COOLING => {
            world.resource_mut::<Sculk>().signals.remove(&pos);
            block.set(world, pos, PHASE, StateValue::Int(RESTING));
        }
        _ => {}
    }
}

/// The sound of its tendrils, but not under water.
fn click(world: &World, pos: IVec3, sound: &str) {
    let wet = crate::server::game::blocks::layer_at(world, pos)
        .is_some_and(|layer| world.registry().liquid_state(layer).is_some());
    if !wet {
        let at = vibration::centre(pos);
        play_level_sound(world, None, at, sound, -1);
    }
}

/// The power the active sensor at `pos` gives.
pub(crate) fn power(world: &World, pos: IVec3) -> u8 {
    world
        .get_resource::<Sculk>()
        .and_then(|sculk| sculk.signals.get(&pos))
        .map_or(0, |signal| signal.power)
}

/// What a comparator reads from the sensor at `pos`: the frequency it took,
/// while it is active. `None` when no sensor is there.
pub(crate) fn comparator_signal(world: &World, pos: IVec3) -> Option<u8> {
    let block = Block::at(world, pos)
        .filter(|block| matches!(block.kind, SculkKind::Sensor | SculkKind::Calibrated))?;
    let signal = world.get_resource::<Sculk>()?.signals.get(&pos);
    Some(match signal {
        Some(signal) if block.int(PHASE) == ACTIVE => signal.frequency,
        _ => 0,
    })
}
