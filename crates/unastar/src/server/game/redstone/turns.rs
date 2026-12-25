//! A tick of the circuit in the order BDS 1.26.51 works in
//! (`docs/research/technical-bds-1.26.51.md`, L1): when the entities are done, every
//! second tick, an update *decides* from the world as it stands. What it decided is
//! carried out in the next tick, in each chunk's turn, after the pistons of the chunk:
//!
//! 1. [`Redstone::begin`]: what changed outside the circuit since the last tick.
//! 2. In each chunk's turn: moves end ([`Redstone::land`]), moves start
//!    ([`Redstone::start_piston`]), then the rest ([`Redstone::carry_out`]).
//! 3. [`Redstone::finish`], and after the entities [`Redstone::decide`].
//!
//! The update of tick n is decided at the end of tick n - 1, over an [`Overlay`] that
//! notes what it would do. Nothing of tick n has happened by then, so no change has to
//! be hidden from it.

use std::collections::HashMap;

use glam::IVec3;

use super::kinds::{Consumer, Kind, Table};
use super::{Circuit, OBSERVER_PULSE, PowerSource, Redstone, renamed, with_byte};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::server::game::chunk_work::{Column, column_of};

/// One thing an update does to the world.
#[derive(Debug, Clone, Copy)]
enum Act {
    Write { pos: IVec3, old: u32, new: u32 },
    Head(IVec3, bool),
    NoteBlock(IVec3),
    Bell(IVec3),
    OperatorBlock(IVec3, bool),
    Triggered(IVec3),
    Shelf(IVec3, bool),
    PrimeTnt(IVec3),
}

impl Act {
    fn pos(&self) -> IVec3 {
        match *self {
            Self::Write { pos, .. }
            | Self::Head(pos, _)
            | Self::NoteBlock(pos)
            | Self::Bell(pos)
            | Self::OperatorBlock(pos, _)
            | Self::Triggered(pos)
            | Self::Shelf(pos, _)
            | Self::PrimeTnt(pos) => pos,
        }
    }

    fn carry_out(self, world: &mut (impl Circuit + ?Sized)) {
        match self {
            // Something else came there since: there is nothing to change.
            Self::Write { pos, old, new } => {
                if world.block_at(pos) == Some(old) {
                    world.write(pos, new);
                }
            }
            Self::Head(pos, powered) => world.head(pos, powered),
            Self::NoteBlock(pos) => world.note_block(pos),
            Self::Bell(pos) => world.bell(pos),
            Self::OperatorBlock(pos, powered) => world.operator_block(pos, powered),
            Self::Triggered(pos) => world.triggered(pos),
            Self::Shelf(pos, powered) => world.shelf(pos, powered),
            Self::PrimeTnt(pos) => world.prime_tnt(pos),
        }
    }
}

/// What an update decided, for the next tick.
#[derive(Debug, Default)]
pub(super) struct Decided {
    acts: Vec<Act>,
    /// Positions the acts write, whose block updates come a tick after them.
    written: Vec<IVec3>,
    /// What had power before the update.
    powered: HashMap<IVec3, bool>,
    /// The same of what loaded and was met by the update.
    met: HashMap<IVec3, bool>,
}

impl Decided {
    /// The power the block at `pos` has acted on by now. What the update decided for it
    /// is not carried out yet, and lost if the server stops: whoever saves it has to
    /// save this.
    pub(super) fn acted_on(&self, pos: IVec3) -> Option<bool> {
        self.powered
            .get(&pos)
            .or_else(|| self.met.get(&pos))
            .copied()
    }

    /// Drop what was decided for unloaded chunks. Their blocks were saved without it,
    /// so it is decided anew when they are back.
    pub(super) fn forget(&mut self, stays: impl Fn(&IVec3) -> bool) {
        self.acts.retain(|act| stays(&act.pos()));
        self.written.retain(&stays);
        self.powered.retain(|pos, _| stays(pos));
        self.met.retain(|pos, _| stays(pos));
    }
}

/// A world an update reads and only notes its changes of.
struct Overlay<'w, W: ?Sized> {
    world: &'w W,
    blocks: HashMap<IVec3, u32>,
    acts: Vec<Act>,
}

impl<W: Circuit + ?Sized> BlockSource for Overlay<'_, W> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.blocks
            .get(&pos)
            .copied()
            .or_else(|| self.world.block_at(pos))
    }

    fn registry(&self) -> &BlockRegistry {
        self.world.registry()
    }
}

impl<W: Circuit + ?Sized> PowerSource for Overlay<'_, W> {
    fn sensor_power(&self, pos: IVec3) -> u8 {
        self.world.sensor_power(pos)
    }
}

impl<W: Circuit + ?Sized> Circuit for Overlay<'_, W> {
    fn write(&mut self, pos: IVec3, state: u32) {
        if let Some(old) = self.block_at(pos) {
            self.blocks.insert(pos, state);
            let new = state;
            self.acts.push(Act::Write { pos, old, new });
        }
    }

    fn container_signal(&mut self, _: IVec3) -> Option<u8> {
        unreachable!("an update reads what was noted of containers")
    }

    fn head(&mut self, pos: IVec3, powered: bool) {
        self.acts.push(Act::Head(pos, powered));
    }

    fn note_block(&mut self, pos: IVec3) {
        self.acts.push(Act::NoteBlock(pos));
    }

    fn bell(&mut self, pos: IVec3) {
        self.acts.push(Act::Bell(pos));
    }

    fn operator_block(&mut self, pos: IVec3, powered: bool) {
        self.acts.push(Act::OperatorBlock(pos, powered));
    }

    fn triggered(&mut self, pos: IVec3) {
        self.acts.push(Act::Triggered(pos));
    }

    fn shelf(&mut self, pos: IVec3, powered: bool) {
        self.acts.push(Act::Shelf(pos, powered));
    }

    fn break_block(&mut self, _: IVec3) {
        unreachable!("only pistons break blocks, and not in an update")
    }

    fn tnt_explodes(&self) -> bool {
        self.world.tnt_explodes()
    }

    fn prime_tnt(&mut self, pos: IVec3) {
        self.acts.push(Act::PrimeTnt(pos));
    }
}

/// What the circuit has to do in the turn of a chunk.
#[derive(Debug, Clone, Copy)]
enum Work {
    /// A lamp goes out.
    Lamp(IVec3),
    /// A copper bulb takes its power: (pos, powered, rising).
    Bulb(IVec3, bool, bool),
    /// A bell rings.
    Bell(IVec3),
    Act(Act),
    /// An observer's pulse begins or ends.
    Pulse(IVec3, bool),
}

impl Work {
    fn pos(&self) -> IVec3 {
        match *self {
            Self::Lamp(pos) | Self::Bulb(pos, ..) | Self::Bell(pos) | Self::Pulse(pos, _) => pos,
            Self::Act(act) => act.pos(),
        }
    }
}

/// What is left to do in the running tick, in order.
#[derive(Debug, Default)]
pub(super) struct Turn {
    /// The work of each chunk, numbered in the order it came up.
    work: HashMap<Column, Vec<(usize, Work)>>,
    changed: Vec<(IVec3, u64)>,
}

impl Turn {
    /// Take the work of `chunk`, all there is without one.
    fn take(&mut self, chunk: Option<Column>) -> Vec<Work> {
        let mut work = match chunk {
            Some(chunk) => self.work.remove(&chunk).unwrap_or_default(),
            None => std::mem::take(&mut self.work)
                .into_values()
                .flatten()
                .collect(),
        };
        work.sort_unstable_by_key(|(number, _)| *number);
        work.into_iter().map(|(_, work)| work).collect()
    }
}

impl Redstone {
    /// A tick begins.
    pub(crate) fn begin(&mut self, world: &(impl Circuit + ?Sized)) {
        let Some(table) = self.table.clone() else {
            return;
        };
        self.now += 1;
        let now = self.now;
        let changed = std::mem::take(&mut self.changed);
        self.look_at(world, &table, &changed);
        self.discover(world, &table);
        // What changes from here on is looked at in the next tick.
        self.pending.clear();
        self.pistons.begin(now);
        let decided = std::mem::take(&mut self.decided);
        let mut work = Vec::new();
        // A lamp that had power until this update, or gets it now, stays lit.
        let lamps = self.lamps_off.remove(&now).unwrap_or_default();
        work.extend(
            lamps
                .into_iter()
                .filter(|pos| {
                    decided.powered.get(pos) == Some(&false)
                        && self.powered.get(pos) == Some(&false)
                })
                .map(Work::Lamp),
        );
        let bulbs = self.bulbs.remove(&now).unwrap_or_default();
        work.extend(
            bulbs
                .into_iter()
                .map(|(pos, powered, rising)| Work::Bulb(pos, powered, rising)),
        );
        let bells = self.bells.remove(&now).unwrap_or_default();
        work.extend(bells.into_iter().map(Work::Bell));
        work.extend(decided.acts.into_iter().map(Work::Act));
        for (queue, begins) in [
            (&mut self.observer_on, true),
            (&mut self.observer_off, false),
        ] {
            let these = queue.remove(&now).unwrap_or_default();
            work.extend(these.into_iter().map(|pos| Work::Pulse(pos, begins)));
        }
        self.written.extend(decided.written);
        self.turn = Turn {
            changed,
            ..Turn::default()
        };
        for (number, work) in work.into_iter().enumerate() {
            let chunk = self.turn.work.entry(column_of(work.pos())).or_default();
            chunk.push((number, work));
        }
    }

    /// Whether the circuit has something to do in the turn of `chunk`.
    pub(crate) fn is_busy(&self, chunk: Column) -> bool {
        self.turn.work.contains_key(&chunk) || self.pistons.move_in(chunk, self.now)
    }

    /// Whether hoppers act in this tick: in every second one, the one after the
    /// circuit's (`technical/hoppers.json`).
    pub(crate) fn moves_items(&self) -> bool {
        !Self::update_tick(self.now)
    }

    /// The moves of the pistons in `chunk` that end now, everywhere without one.
    pub(crate) fn land(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        chunk: Option<Column>,
    ) {
        let Some(table) = self.table.clone() else {
            return;
        };
        let written = self
            .pistons
            .end_due(registry, world, &table, self.now, chunk);
        self.pistons_wrote(world, &table, written);
    }

    /// The pistons in `chunk` that start to move now, everywhere without one.
    pub(crate) fn starting(&mut self, chunk: Option<Column>) -> Vec<(IVec3, bool)> {
        self.pistons.take_due(self.now, chunk)
    }

    /// The piston at `pos` starts to move, out if it `extends`.
    pub(crate) fn start_piston(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        (pos, extends): (IVec3, bool),
    ) {
        let Some(table) = self.table.clone() else {
            return;
        };
        let written = self
            .pistons
            .start(registry, world, &table, (pos, extends), self.now);
        self.pistons_wrote(world, &table, written);
    }

    /// What pistons write are circuit changes: block updates come a tick later.
    fn pistons_wrote(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        written: Vec<IVec3>,
    ) {
        let now = self.now;
        for pos in written {
            self.written.push(pos);
            self.track(world, table, pos, now);
            // An observer a piston set down pulses at once.
            if let Some(state) = world.block_at(pos)
                && let Kind::Observer { powered: true, .. } = table.get(state).kind
                && self.observer_busy.insert(pos)
            {
                let off = self.observer_off.entry(now + OBSERVER_PULSE);
                off.or_default().push(pos);
            }
        }
    }

    /// The rest of the circuit's work in `chunk`, everywhere without one: what is due
    /// now and what the last update decided.
    pub(crate) fn carry_out(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        chunk: Option<Column>,
    ) {
        let Some(table) = self.table.clone() else {
            return;
        };
        for work in self.turn.take(chunk) {
            self.do_work(registry, world, &table, work);
        }
    }

    fn do_work(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        work: Work,
    ) {
        let Some(state) = world.block_at(work.pos()) else {
            return;
        };
        let kind = table.get(state).kind;
        match (work, kind) {
            (Work::Lamp(pos), Kind::Consumer(Consumer::Lamp { lit: true })) => {
                if let Some(unlit) = renamed(registry, state, table.blocks.redstone_lamp) {
                    self.write(world, table, pos, unlit);
                }
            }
            (Work::Bulb(pos, powered, rising), Kind::Consumer(Consumer::Bulb { lit, .. })) => {
                let mut next = with_byte(registry, state, "powered_bit", powered);
                if rising {
                    next = with_byte(registry, next, "lit", !lit);
                }
                self.write(world, table, pos, next);
            }
            (Work::Bell(pos), Kind::Consumer(Consumer::Bell { toggled })) => {
                let next = with_byte(registry, state, "toggle_bit", !toggled);
                self.write(world, table, pos, next);
                world.bell(pos);
            }
            (Work::Act(act), _) => act.carry_out(world),
            (Work::Pulse(pos, true), Kind::Observer { .. }) => {
                let on = with_byte(registry, state, "powered_bit", true);
                self.write(world, table, pos, on);
                let off = self.observer_off.entry(self.now + OBSERVER_PULSE);
                off.or_default().push(pos);
            }
            (Work::Pulse(pos, false), Kind::Observer { .. }) => {
                self.observer_busy.remove(&pos);
                let off = with_byte(registry, state, "powered_bit", false);
                self.write(world, table, pos, off);
            }
            // It is no observer any more.
            (Work::Pulse(pos, _), _) => {
                self.observer_busy.remove(&pos);
            }
            (Work::Lamp(_) | Work::Bulb(..) | Work::Bell(_), _) => {}
        }
    }

    /// All chunks had their turns. What is left belongs to chunks that do not tick:
    /// the circuit goes on there while they are loaded, but for pistons and
    /// observers, which wait (L2 of the same document).
    pub(crate) fn finish(&mut self, registry: &BlockRegistry, world: &mut (impl Circuit + ?Sized)) {
        let Some(table) = self.table.clone() else {
            return;
        };
        for work in self.turn.take(None) {
            match work {
                // Pistons and observers wait there.
                Work::Pulse(pos, begins) => {
                    let queue = if begins {
                        &mut self.observer_on
                    } else {
                        &mut self.observer_off
                    };
                    queue.entry(self.now + 1).or_default().push(pos);
                }
                work => self.do_work(registry, world, &table, work),
            }
        }
        self.pistons.put_off(self.now);
        // A burnt-out torch takes the change near it like any other: from the
        // next update on.
        for (pos, _) in std::mem::take(&mut self.turn.changed) {
            self.unburn_near(world, &table, pos);
        }
        self.read_containers(world, &table);
    }

    /// One game tick with every chunk at once.
    #[cfg(test)]
    pub(crate) fn step(&mut self, registry: &BlockRegistry, world: &mut (impl Circuit + ?Sized)) {
        self.begin(world);
        self.go_through(registry, world);
        self.decide(registry, world);
    }

    /// The turns of every chunk at once.
    #[cfg(test)]
    pub(super) fn go_through(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
    ) {
        self.land(registry, world, None);
        let mut starting = self.starting(None);
        if let Some(table) = self.table.clone() {
            super::pistons::Pistons::draw_first(world, &table, &mut starting);
        }
        for piston in starting {
            self.start_piston(registry, world, piston);
        }
        self.carry_out(registry, world, None);
        self.finish(registry, world);
    }

    /// The end of a tick: decide what the update of the next one does, if it has one.
    pub(crate) fn decide(&mut self, registry: &BlockRegistry, world: &(impl Circuit + ?Sized)) {
        self.decided.powered.clone_from(&self.powered);
        let Some(table) = self.table.clone() else {
            return;
        };
        if !Self::update_tick(self.now + 1) {
            return;
        }
        let before = std::mem::take(&mut self.written);
        // The next tick compares what changed with what was there; the update sees
        // the world as it is.
        let pending = std::mem::take(&mut self.pending);
        let mut overlay = Overlay {
            world,
            blocks: HashMap::new(),
            acts: Vec::new(),
        };
        self.now += 1;
        self.update(registry, &mut overlay, &table);
        self.now -= 1;
        self.pending = pending;
        self.decided.acts = overlay.acts;
        self.decided.met = std::mem::take(&mut self.met);
        self.decided.written = std::mem::replace(&mut self.written, before);
    }
}
