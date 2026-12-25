//! The sculk blocks: sensors ([`sensor`]), shriekers ([`shrieker`]) and
//! catalysts with what they grow ([`catalyst`], [`spread`]). What they hear
//! comes from [`super::vibration`], which also knows where they are.
//!
//! What a block shows is in its state and saved with it. The rest, a sensor's
//! power, a shrieker's warning and the charge a catalyst still spreads, lives
//! here and is gone after a restart: [`Sculk::wake`] then puts a sensor or
//! shrieker saved in the middle of something back to rest. BDS keeps the
//! charge in the catalyst's block actor.

pub(crate) mod catalyst;
mod sensor;
mod shrieker;
mod spread;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::types::BlockRegistryResource;
use super::vibration::{Heard, Vibration};
use crate::entity::components::{GameMode, Player};
use crate::entity::player_life;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::riding;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::registry::BlockRegistry;

pub(crate) use sensor::{comparator_signal, power};

/// The sculk blocks that listen, or that something listens for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SculkKind {
    Sensor,
    Calibrated,
    Shrieker,
    Catalyst,
}

impl SculkKind {
    pub(crate) fn of(block: BlockId) -> Option<Self> {
        Some(match block {
            BlockId::SCULK_SENSOR => Self::Sensor,
            BlockId::CALIBRATED_SCULK_SENSOR => Self::Calibrated,
            BlockId::SCULK_SHRIEKER => Self::Shrieker,
            BlockId::SCULK_CATALYST => Self::Catalyst,
            _ => return None,
        })
    }

    /// How far it hears, in blocks (Minecraft Wiki, both editions); `None` for
    /// the catalyst, which a death finds by itself.
    pub(crate) fn hearing(self) -> Option<i32> {
        match self {
            Self::Sensor | Self::Shrieker => Some(8),
            Self::Calibrated => Some(16),
            Self::Catalyst => None,
        }
    }
}

/// What the sculk blocks are at.
#[derive(Resource, Debug, Default)]
pub(crate) struct Sculk {
    /// What each sensor that is not at rest took.
    signals: HashMap<IVec3, sensor::Signal>,
    /// The warning each shrieking shrieker gives.
    shrieks: HashMap<IVec3, u8>,
    /// The charge each catalyst spreads.
    charges: BTreeMap<[i32; 3], Vec<spread::Cursor>>,
    /// Blocks whose next change is due.
    due: BTreeMap<u64, Vec<IVec3>>,
    /// Blocks of chunks that just loaded.
    woken: Vec<IVec3>,
}

impl Sculk {
    /// The block at `pos` came with its chunk: see to it that it does not stay
    /// in the middle of something.
    pub(super) fn wake(&mut self, pos: IVec3) {
        self.woken.push(pos);
    }

    fn schedule(&mut self, pos: IVec3, tick: u64) {
        self.due.entry(tick).or_default().push(pos);
    }
}

/// A sculk block as it stands.
struct Block {
    kind: SculkKind,
    entry: BlockEntry,
    state: u32,
}

impl Block {
    fn at(world: &World, pos: IVec3) -> Option<Self> {
        let state = world.block_at(pos)?;
        let entry = world.registry().get_by_runtime_id(state)?;
        Some(Self {
            kind: SculkKind::of(entry.block_id())?,
            entry: entry.clone(),
            state,
        })
    }

    fn int(&self, property: &str) -> i32 {
        match self.entry.state_value(self.state, property) {
            Some(StateValue::Int(value)) => value,
            _ => 0,
        }
    }

    fn bit(&self, property: &str) -> bool {
        self.entry.state_value(self.state, property) == Some(StateValue::Byte(1))
    }

    /// Set `property` of this block, which stands at `pos`.
    fn set(&self, world: &mut World, pos: IVec3, property: &str, value: StateValue) {
        if let Some(next) = self.entry.with_state_value(self.state, property, value) {
            super::blocks::set_block(world, pos, next, false);
        }
    }
}

fn registry(world: &World) -> Option<std::sync::Arc<BlockRegistry>> {
    Some(world.get_resource::<BlockRegistryResource>()?.0.clone())
}

/// The living player behind `source`: itself, who shot it, or who rides it.
fn player_behind(world: &World, source: Entity) -> Option<Entity> {
    let shooter = world
        .get::<ProjectileFlight>(source)
        .and_then(|flight| flight.owner);
    let rider = riding::riders_of(world, source).first().copied();
    [Some(source), shooter, rider]
        .into_iter()
        .flatten()
        .find(|&actor| {
            world.get::<Player>(actor).is_some()
                && world.get::<player_life::Dead>(actor).is_none()
                && world.get::<GameMode>(actor) != Some(&GameMode::Spectator)
        })
}

/// Whether the block at `pos` takes `vibration` when it is free to.
pub(super) fn wants(world: &mut World, pos: IVec3, vibration: &Vibration) -> bool {
    let Some(block) = Block::at(world, pos) else {
        return false;
    };
    match block.kind {
        SculkKind::Sensor | SculkKind::Calibrated => sensor::wants(world, pos, &block, vibration),
        SculkKind::Shrieker => shrieker::wants(world, &block, vibration),
        SculkKind::Catalyst => false,
    }
}

/// What the block at `pos` took has reached it.
pub(super) fn hears(world: &mut World, pos: IVec3, heard: Heard) {
    let Some(block) = Block::at(world, pos) else {
        return;
    };
    let source = heard.vibration.source;
    match block.kind {
        SculkKind::Sensor | SculkKind::Calibrated => sensor::activate(
            world,
            pos,
            &block,
            heard.distance,
            heard.vibration.event,
            source,
        ),
        SculkKind::Shrieker => {
            if let Some(player) = source.and_then(|source| player_behind(world, source)) {
                shrieker::call(world, pos, &block, player);
            }
        }
        SculkKind::Catalyst => {}
    }
}

/// `actor` stands on the block at `pos` without sneaking: a sensor goes off at
/// once, a shrieker calls.
pub(super) fn stepped_on(world: &mut World, actor: Entity, pos: IVec3) {
    let Some(block) = Block::at(world, pos) else {
        return;
    };
    match block.kind {
        SculkKind::Sensor | SculkKind::Calibrated => sensor::stepped_on(world, pos, &block, actor),
        SculkKind::Shrieker => {
            if let Some(player) = player_behind(world, actor) {
                shrieker::call(world, pos, &block, player);
            }
        }
        SculkKind::Catalyst => {}
    }
}

/// Once a tick (`vibration::tick`): changes that are due, shriekers that broke
/// while they shrieked, and charge that spreads.
pub(super) fn tick(world: &mut World) {
    let now = super::vibration::now(world);
    let (due, woken) = {
        let mut sculk = world.resource_mut::<Sculk>();
        let later = sculk.due.split_off(&(now + 1));
        let due = std::mem::replace(&mut sculk.due, later);
        (due, std::mem::take(&mut sculk.woken))
    };
    for pos in woken.into_iter().chain(due.into_values().flatten()) {
        let Some(block) = Block::at(world, pos) else {
            continue;
        };
        match block.kind {
            SculkKind::Sensor | SculkKind::Calibrated => sensor::next_phase(world, pos, &block),
            SculkKind::Shrieker => shrieker::fall_silent(world, pos, &block),
            SculkKind::Catalyst => catalyst::fade(world, pos, &block),
        }
    }
    shrieker::answer_broken(world);
    spread::tick(world);
}
