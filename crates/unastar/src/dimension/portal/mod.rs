//! Nether portals: lighting and breaking them ([`frame`]), the ones there are
//! ([`records`]), waiting in one ([`contact`]) and where it leads ([`link`]).
//!
//! All as BDS 1.26.51 does it (`docs/research/dimensions-bds-1.26.51.md`, Q4 to
//! Q6). Going through is a journey like any other
//! ([`travel`](super::travel), `Arrival::NetherPortal`).
//!
//! What goes through besides players is in [`passers`]. End portals are in
//! [`end`], the End's gateways in [`gateway`].

pub mod contact;
pub mod end;
pub mod frame;
pub mod gateway;
pub mod link;
pub mod passers;
pub mod records;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::sync::LazyLock;

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::{Dimension, home, runs};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, StateValue};
use crate::server::game::blocks::set_block;
use crate::server::game::blocks::together::together;
use frame::{Frame, Search};
pub use records::Axis;
use records::{Portal, PortalRecords};

/// The states of the blocks a portal is made of (vanilla registry ids).
struct Blocks {
    obsidian: u32,
    netherrack: u32,
    fire: RangeInclusive<u32>,
    portal: RangeInclusive<u32>,
    portal_x: u32,
    portal_z: u32,
}

static BLOCKS: LazyLock<Blocks> = LazyLock::new(|| {
    let registry = BlockRegistry::vanilla();
    let entry = |id: BlockId| registry.get(id.0).expect("a vanilla block");
    let portal = entry(BlockId::PORTAL);
    let along = |axis| {
        portal
            .with_state_value(
                portal.default_state_id,
                "portal_axis",
                StateValue::Str(axis),
            )
            .expect("a portal has an axis")
    };
    let fire = entry(BlockId::FIRE);
    Blocks {
        obsidian: entry(BlockId::OBSIDIAN).default_state_id,
        netherrack: entry(BlockId::NETHERRACK).default_state_id,
        fire: fire.min_state_id..=fire.max_state_id,
        portal: portal.min_state_id..=portal.max_state_id,
        portal_x: along("x"),
        portal_z: along("z"),
    }
});

/// Whether `state` is a portal block.
pub fn is_portal(state: u32) -> bool {
    BLOCKS.portal.contains(&state)
}

/// The axis of the portal block `state`; one without counts as x.
fn axis_of(state: u32) -> Axis {
    if state == BLOCKS.portal_z {
        Axis::Z
    } else {
        Axis::X
    }
}

fn portal_state(axis: Axis) -> u32 {
    match axis {
        Axis::X => BLOCKS.portal_x,
        Axis::Z => BLOCKS.portal_z,
    }
}

/// What the block changes of a tick left to do here.
#[derive(Resource, Debug, Default)]
pub struct PortalWork {
    /// Where a fire came to be.
    lit: Vec<IVec3>,
    /// The fires a player set, and who.
    lighters: Vec<(IVec3, Entity)>,
    /// Portal blocks beside which something changed.
    disturbed: Vec<IVec3>,
}

impl PortalWork {
    pub fn lit(&mut self, fire: IVec3) {
        self.lit.push(fire);
    }

    pub fn lit_by(&mut self, fire: IVec3, player: Entity) {
        self.lighters.push((fire, player));
    }

    pub fn disturbed(&mut self, portal: IVec3) {
        self.disturbed.push(portal);
    }
}

/// Where a portal of the current dimension leads; `None` when it leads nowhere,
/// so that none can be lit: in the End, and on a server without the Overworld
/// or the Nether.
pub fn leads_to(world: &World) -> Option<Dimension> {
    let to = match Dimension::of(world) {
        Dimension::Overworld => Dimension::Nether,
        Dimension::Nether => Dimension::Overworld,
        Dimension::TheEnd => return None,
    };
    (home(world) == Dimension::Overworld && runs(world, to)).then_some(to)
}

/// System (exclusive, after the tick's block changes): lights the frames that
/// got a fire and breaks the portals that lost their frame.
pub fn tick(world: &mut World) {
    let work = std::mem::take(&mut *world.resource_mut::<PortalWork>());
    if !work.lit.is_empty() && leads_to(world).is_some() {
        for fire in work.lit {
            let by = |(at, player): &(IVec3, Entity)| (*at == fire).then_some(*player);
            let player = work.lighters.iter().find_map(by);
            if light(world, fire)
                && let Some(player) = player
            {
                crate::server::game::telemetry::portal_lit(world, player);
            }
        }
    }
    // The cells of a new portal disturbed each other. They are looked at now that it
    // is whole: a tick later one of them may have been set along the other axis.
    let mut disturbed = work.disturbed;
    disturbed.append(&mut world.resource_mut::<PortalWork>().disturbed);
    // What a break disturbs is gone by the time it is looked at.
    let mut whole = HashSet::new();
    while !disturbed.is_empty() {
        for cell in disturbed.drain(..) {
            if !whole.contains(&cell) {
                check(world, cell, &mut whole);
            }
        }
        disturbed = std::mem::take(&mut world.resource_mut::<PortalWork>().disturbed);
    }
}

/// The random tick of a portal block: now and then somebody comes out by
/// itself, who does not go back in at once.
pub(crate) fn random_tick(world: &mut World, pos: IVec3) {
    if let Some(mob) = crate::entity::spawning::portal::emerge(world, pos) {
        world.entity_mut(mob).insert(passers::CameThrough::NOW);
    }
}

/// The fire at `pos` lights the frame around it, along x before z. Whether there was one.
fn light(world: &mut World, pos: IVec3) -> bool {
    if !world
        .block_at(pos)
        .is_some_and(|state| BLOCKS.fire.contains(&state))
    {
        return false;
    }
    let found =
        [Axis::X, Axis::Z]
            .into_iter()
            .find_map(|axis| match frame::search(&*world, pos, axis) {
                Search::Found(frame) if frame.portals == 0 => Some(frame),
                _ => None,
            });
    if let Some(frame) = &found {
        fill(world, frame);
    }
    found.is_some()
}

/// Fills `frame` with portal blocks and remembers it.
fn fill(world: &mut World, frame: &Frame) {
    together(world, |world| {
        for cell in frame.cells() {
            set_block(world, cell, portal_state(frame.axis), false);
        }
    });
    let portal = Portal {
        dimension: Dimension::of(world),
        corner: frame.corner,
        axis: frame.axis,
        width: frame.width,
    };
    world.get_resource_or_init::<PortalRecords>().add(portal);
}

/// The portal block that stays when the others go: in a portal of 2 by 3 along x whose
/// middle block in the east became a solid one, the middle one in the west (BDS 1.26.51,
/// three of three; the other way round all go). `gone` is what is left of the portal.
fn left_alone(world: &World, axis: Axis, gone: &HashSet<IVec3>) -> Option<IVec3> {
    let corner = gone.iter().copied().reduce(IVec3::min)?;
    let east = corner + IVec3::new(1, 1, 0);
    let is_left = |cell: IVec3| gone.contains(&cell) != (cell == east);
    let shape = (0..2).flat_map(|x| (0..3).map(move |y| corner + IVec3::new(x, y, 0)));
    let solid = world
        .registry()
        .get_by_runtime_id(world.block_at(east)?)
        .is_some_and(|block| block.data.blocks_motion);
    (axis == Axis::X && gone.len() == 5 && solid && shape.into_iter().all(is_left))
        .then_some(corner + IVec3::Y)
}

/// Looks whether the portal block at `pos` still stands in a frame full of
/// them. If not, all that are connected go. The cells of a portal found `whole`
/// need no second look this tick.
fn check(world: &mut World, pos: IVec3, whole: &mut HashSet<IVec3>) {
    let Some(state) = world.block_at(pos).filter(|state| is_portal(*state)) else {
        return;
    };
    let axis = axis_of(state);
    match frame::search(&*world, pos, axis) {
        Search::Found(frame) if frame.portals == frame.width * frame.height => {
            whole.extend(frame.cells());
            return;
        }
        // Nobody can say; a change beside it asks again.
        Search::Unloaded => return,
        Search::Found(_) | Search::None => {}
    }
    let mut gone = frame::connected(&*world, pos, axis);
    if let Some(alone) = left_alone(world, axis, &gone) {
        gone.retain(|cell| *cell != alone);
        whole.insert(alone);
    }
    // In the same order in every run of a seed: what stands beside them may draw from it.
    let mut cells: Vec<IVec3> = gone.iter().copied().collect();
    cells.sort_unstable_by_key(IVec3::to_array);
    together(world, |world| {
        for cell in cells {
            set_block(world, cell, *crate::world::chunk::blocks::AIR, false);
        }
    });
    let dimension = Dimension::of(world);
    world
        .get_resource_or_init::<PortalRecords>()
        .remove(|portal| portal.dimension == dimension && gone.contains(&portal.corner));
}
