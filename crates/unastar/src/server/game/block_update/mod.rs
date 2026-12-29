//! Block updates: how blocks react when a block next to them changes.
//!
//! Measured on BDS 1.26.51 with the block scenario sweeps in
//! `crates/unastar-data/data/measured/block_updates/` (`tools/bds-sweep`,
//! family `scenarios`); this module's tests replay every measured scenario.
//!
//! - A block that changes (placed, broken, replaced) gives its six
//!   neighbours a *neighbour update*: each re-derives its neighbour-dependent
//!   state ([`shape`]: stair corners, fence, pane, bars and wall connections,
//!   wall heights and posts, a fence gate's `in_wall_bit`) and, when it can no
//!   longer stay ([`support`]: what holds it up, its soil, the other half of a
//!   door), breaks and drops what it drops by hand. An attached block (torch,
//!   button, lantern, ...) is only checked when the block on its support side
//!   changes; plants and door halves on any neighbour change.
//! - A placed block takes its own neighbour-dependent state at once. An
//!   attached block is checked when placed (a torch set against air drops at
//!   once); plants are not (a dandelion set on stone stays until a neighbour
//!   changes).
//! - A block that pops gives its neighbours neighbour updates in turn; a
//!   block that only re-derives its state gives its neighbours shape updates
//!   (re-derive, no check: BDS leaves a torch standing on a wall whose post
//!   changed). This repeats until nothing changes (at most [`MAX_UPDATES`]
//!   positions per change).
//!
//! BDS applies a few of these a tick or two later (walls, carpets,
//! lanterns); unastar applies them in the same tick, so the state after the
//! change settles is the same. Live coral ([`coral`]) and scaffolding
//! ([`scaffold`]) wait for their measured tick ([`check_due`]).

use std::collections::VecDeque;
use std::ops::Range;

use bevy_ecs::prelude::World;
use glam::IVec3;

use super::falling::impact::Impact;
use crate::dimension::portal::PortalWork;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId};

mod arms;
pub(crate) mod coral;
pub(crate) mod frosted_ice;
#[cfg(test)]
#[cfg(feature = "java-data")]
mod generated_tests;
#[cfg(test)]
mod live_tests;
pub(crate) mod plants;
pub(crate) mod rails;
pub(crate) mod scaffold;
pub(crate) mod shape;
pub(crate) mod spikes;
pub(crate) mod stepped;
pub(crate) mod support;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod trial_spawner;
mod vault;

/// Positions one change may update before the pass stops (a cascade such as
/// a tall cactus losing its sand stays far below this).
pub(crate) const MAX_UPDATES: usize = 16_384;

/// The six neighbours, in protocol face order (down, up, north, south,
/// west, east).
pub(crate) const NEIGHBOURS: [IVec3; 6] = [
    IVec3::NEG_Y,
    IVec3::Y,
    IVec3::NEG_Z,
    IVec3::Z,
    IVec3::NEG_X,
    IVec3::X,
];

/// A block store the update pass can change.
pub(crate) trait UpdateTarget: BlockSource {
    /// Store `state` at `pos` without block updates.
    fn write(&mut self, pos: IVec3, state: u32);
    /// Remove the block `state` at `pos`, which can no longer stay: it breaks
    /// and drops what it drops by hand.
    fn pop(&mut self, pos: IVec3, state: u32);
    /// Something changed beside the portal block at `pos`, which has to look
    /// for its frame once the change is done. Only the live world has portals.
    fn disturb_portal(&mut self, _pos: IVec3) {}
    /// The block at `pos` changed by itself (it grew, decayed or spread): run
    /// its block updates. In the live world the liquids and coral around it
    /// react too, as they do to any other write ([`world_changed`]).
    fn settle(&mut self, pos: IVec3)
    where
        Self: Sized,
    {
        changed(self, pos, false);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Update {
    /// The block was just placed: it takes its shape, and an attached block
    /// is checked against what holds it (BDS drops a torch set against air at
    /// once, but keeps a dandelion set on stone).
    Placed,
    /// `/setblock` put it there: as [`Self::Placed`], but dust stays as it is set until
    /// something beside it changes (BDS 1.26.71, `connections-setblock.json`).
    Set,
    /// A neighbour only changed its neighbour-dependent state: re-derive,
    /// no check.
    Shape,
    /// The neighbour on `from` was placed or removed.
    Neighbour { from: support::Face },
}

/// The face of a block at `offset` from the changed block that faces it.
fn facing_back(offset: IVec3) -> support::Face {
    use support::Face;
    match (offset.x, offset.y, offset.z) {
        (0, -1, 0) => Face::Up,
        (0, 1, 0) => Face::Down,
        (0, 0, -1) => Face::South,
        (0, 0, 1) => Face::North,
        (-1, 0, 0) => Face::East,
        _ => Face::West,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reaction {
    Keep,
    Become(u32),
    Pop,
    /// A portal block looks for its frame later
    /// ([`UpdateTarget::disturb_portal`]).
    Disturbed,
}

/// The neighbour updates a change at `pos` gives the six blocks around it.
fn around(pos: IVec3) -> [(IVec3, Update); 6] {
    NEIGHBOURS.map(|offset| {
        let from = facing_back(offset);
        (pos + offset, Update::Neighbour { from })
    })
}

/// The block updates of one change, still to run. A caller that reacts to
/// each block they change (the liquids) runs them change by change.
pub(crate) struct Pass {
    /// The change they come from.
    pos: IVec3,
    queue: VecDeque<(IVec3, Update)>,
    /// Positions the pass may still update.
    budget: usize,
}

impl Pass {
    /// The updates of a change at `pos` that placed nothing there.
    pub(crate) fn of_change(pos: IVec3) -> Self {
        Self {
            pos,
            queue: around(pos).into(),
            budget: MAX_UPDATES,
        }
    }

    /// Run the updates up to the next block they change, and return its
    /// position; `None` once none is left.
    pub(crate) fn next_change<T: UpdateTarget>(&mut self, target: &mut T) -> Option<IVec3> {
        while let Some((at, update)) = self.queue.pop_front() {
            if self.budget == 0 {
                let pos = self.pos;
                tracing::warn!(?pos, "block updates stopped after {MAX_UPDATES} positions");
                self.queue.clear();
                break;
            }
            self.budget -= 1;
            let Some(state) = target.block_at(at) else {
                continue;
            };
            match react(target, at, state, update) {
                Reaction::Keep => continue,
                Reaction::Disturbed => {
                    target.disturb_portal(at);
                    continue;
                }
                // A shape-only change re-shapes the neighbours without
                // checking them (BDS leaves a torch standing on a wall whose
                // post changed).
                Reaction::Become(next) => {
                    target.write(at, next);
                    self.queue
                        .extend(NEIGHBOURS.map(|offset| (at + offset, Update::Shape)));
                    // But a vine that lost a side may have held the vine below by it.
                    let below = at - IVec3::Y;
                    let vine = |state| target.registry().is(state, BlockId::VINE);
                    if vine(next) && target.block_at(below).is_some_and(vine) {
                        let from = support::Face::Up;
                        self.queue.push_back((below, Update::Neighbour { from }));
                    }
                }
                Reaction::Pop => {
                    target.pop(at, state);
                    self.queue.extend(around(at));
                    if target.registry().is(state, BlockId::REDSTONE_WIRE) {
                        let dust = arms::dust_across(target, at);
                        self.queue.extend(dust.map(|at| (at, Update::Shape)));
                    }
                }
            }
            return Some(at);
        }
        None
    }
}

/// Run the block updates of a change at `pos`. `placed` gives the block now
/// at `pos` its own neighbour-dependent state first.
pub(crate) fn changed<T: UpdateTarget>(target: &mut T, pos: IVec3, placed: bool) {
    change(target, pos, placed.then_some(Update::Placed));
}

/// [`changed`] for a block `/setblock` put at `pos`: the test's way to
/// [`world_set_by_command`].
#[cfg(test)]
pub(crate) fn set_by_command<T: UpdateTarget>(target: &mut T, pos: IVec3) {
    change(target, pos, Some(Update::Set));
}

fn change<T: UpdateTarget>(target: &mut T, pos: IVec3, placed: Option<Update>) {
    let mut queue = VecDeque::with_capacity(16);
    if let Some(placed) = placed {
        // A placed rail takes its shape from the rails around it and turns
        // the rails it joins (`rails`); their neighbours re-shape.
        for moved in rails::placed(target, pos) {
            if moved != pos {
                queue.extend(NEIGHBOURS.map(|offset| (moved + offset, Update::Shape)));
            }
        }
        if let Some(state) = shape::placed_tripwire(target, pos) {
            target.write(pos, state);
        }
        // A placed hook or string brings its tripwire line up to date.
        for (at, state) in crate::server::game::redstone::tripwire::update_lines(target, &[pos]) {
            target.write(at, state);
        }
        queue.push_back((pos, placed));
    }
    queue.extend(around(pos));
    queue.extend(arms::dust_across(target, pos).map(|at| (at, Update::Shape)));
    let mut pass = Pass {
        pos,
        queue,
        budget: MAX_UPDATES,
    };
    while pass.next_change(target).is_some() {}
}

fn react(blocks: &impl BlockSource, pos: IVec3, state: u32, update: Update) -> Reaction {
    let Some(entry) = blocks.registry().get_by_runtime_id(state) else {
        return Reaction::Keep;
    };
    if entry.block_id() == BlockId::PORTAL {
        // One a command sets stays until something beside it changes.
        return match update {
            Update::Neighbour { .. } => Reaction::Disturbed,
            Update::Placed | Update::Set | Update::Shape => Reaction::Keep,
        };
    }
    if let Some(after) = super::fire::after_update(blocks, pos, state) {
        return if after == state {
            Reaction::Keep
        } else {
            Reaction::Become(after)
        };
    }
    if let Update::Neighbour { .. } = update
        && let Some(dirt) = super::nature::farmland::covered(blocks, pos, entry)
    {
        return Reaction::Become(dirt);
    }
    if let Update::Neighbour { from } = update
        && let Some(after) = support::multiface_after(blocks, pos, entry, state, from)
    {
        return after.map_or(Reaction::Pop, Reaction::Become);
    }
    let check = match update {
        Update::Placed | Update::Set => support::Check::Placed,
        Update::Shape => support::Check::None,
        Update::Neighbour { from } => support::Check::Neighbour(from),
    };
    if !support::stays_after(blocks, pos, entry, state, check) {
        return Reaction::Pop;
    }
    let shaped = match update {
        Update::Set if entry.block_id() == BlockId::REDSTONE_WIRE => state,
        Update::Placed | Update::Set if plants::kept_as_set(entry) => state,
        Update::Placed | Update::Set if entry.block_id() == BlockId::SCAFFOLDING => {
            scaffold::set(blocks, pos, entry, state)
        }
        Update::Neighbour { from } => {
            let shaped = shape::shaped(blocks, pos, entry, state);
            super::growth::stem_after(blocks, pos, entry, shaped, from)
        }
        _ => shape::shaped(blocks, pos, entry, state),
    };
    if shaped == state {
        Reaction::Keep
    } else {
        Reaction::Become(shaped)
    }
}

/// The live world: writes go through the chunk store and reach viewers;
/// pops break the block with particles and drops, and a hanging spike falls.
struct Live<'w> {
    world: &'w mut World,
    /// The column of a spike that is falling, taken apart from its root down:
    /// where its next segment is, and how many went already.
    falling_spike: Option<(IVec3, u32)>,
    /// The cells whose block went, in order.
    popped: Vec<IVec3>,
}

/// Segments of a hanging column that fall in one go; the rest follow a tick
/// later, so a column as tall as the world does not become actors at once.
const MAX_FALLING_SEGMENTS: u32 = 64;

impl BlockSource for Live<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.world.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        self.world.registry()
    }

    fn brightness_at(&self, pos: IVec3) -> Option<u8> {
        self.world.brightness_at(pos)
    }

    fn build_range(&self) -> Range<i32> {
        self.world.build_range()
    }
}

impl UpdateTarget for Live<'_> {
    fn write(&mut self, pos: IVec3, state: u32) {
        super::blocks::write_block(self.world, pos, state, false);
    }

    fn disturb_portal(&mut self, pos: IVec3) {
        if let Some(mut work) = self.world.get_resource_mut::<PortalWork>() {
            work.disturbed(pos);
        }
    }

    fn pop(&mut self, pos: IVec3, state: u32) {
        let hanging_tip = self
            .registry()
            .get_by_runtime_id(state)
            .filter(|entry| spikes::is_spike(entry) && spikes::hangs(entry, state))
            .map(|entry| spikes::is_tip(entry, state));
        let Some(is_tip) = hanging_tip else {
            super::blocks::pop_unheld_block(self.world, pos, state);
            self.popped.push(pos);
            return;
        };
        let above = match self.falling_spike {
            Some((next, above)) if next == pos => above,
            _ => 0,
        };
        if above >= MAX_FALLING_SEGMENTS {
            super::block_use::schedule(self.world, pos, 1);
            return;
        }
        self.popped.push(pos);
        self.falling_spike = Some((pos - IVec3::Y, above + 1));
        let impact = is_tip.then(|| Impact::of_spike(above + 1, pos));
        super::falling::let_go(self.world, pos, state, impact);
    }
}

/// Run the block updates of a change at `pos` in the live world (no-op for
/// a world without a block registry, as in some unit tests).
pub(crate) fn world_changed(world: &mut World, pos: IVec3, placed: bool) {
    world_change(world, pos, placed.then_some(Update::Placed));
}

/// [`world_changed`] for a block `/setblock` put at `pos`.
pub(crate) fn world_set_by_command(world: &mut World, pos: IVec3) {
    world_change(world, pos, Some(Update::Set));
}

fn world_change(world: &mut World, pos: IVec3, placed: Option<Update>) {
    if world
        .get_resource::<super::types::BlockRegistryResource>()
        .is_none()
    {
        return;
    }
    let mut live = Live {
        world: &mut *world,
        falling_spike: None,
        popped: Vec::new(),
    };
    change(&mut live, pos, placed);
    let popped = live.popped;
    settle(world, pos, placed.is_some());
    for pos in popped {
        settle(world, pos, false);
    }
}

/// Tell what waits for a tick of its own of the change at `pos` (`placed`: a
/// block was set there): the coral, the scaffolding, a dripleaf and the liquids
/// beside it. Every cell whose block goes needs this, also the ones a block
/// update pops.
pub(crate) fn settle(world: &mut World, pos: IVec3, placed: bool) {
    coral::changed(world, pos, placed);
    scaffold::changed(world, pos);
    stepped::changed(world, pos);
    vault::changed(world, pos);
    trial_spawner::changed(world, pos);
    super::bubbles::changed(world, pos);
    super::nature::changed(world, pos, placed);
    super::liquids::note_change(world, pos);
    if placed {
        frosted_ice::placed(world, pos);
    }
}

/// The check planned for `pos`, where `state` of `entry` stands, is due
/// (`super::scheduled`). Whether the block is of a kind that has
/// such checks here.
pub(crate) fn check_due(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    coral::check(world, pos, entry, state)
        || scaffold::check(world, pos, entry, state)
        || stepped::check(world, pos, entry, state)
        || spikes::check(world, pos, entry, state)
        || super::dried_ghast::check(world, pos, entry, state)
        || frosted_ice::check(world, pos, entry, state)
        || vault::check(world, pos, entry, state)
        || trial_spawner::check(world, pos, entry, state)
        || super::redstone::check_due(world, pos, entry, state)
        || super::nature::check(world, pos, entry, state)
        || super::bubbles::check(world, pos, entry)
}
