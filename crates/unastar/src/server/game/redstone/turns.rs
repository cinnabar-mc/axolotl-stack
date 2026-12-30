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
//!
//! Between the two anybody may change a block that was decided about. Each [`Act`]
//! therefore knows what it was decided for and does nothing to another block, and what
//! belongs together (TNT that goes and the lit one that comes) is one act: half of it
//! would leave a player with the TNT it broke and a lit one beside it.

use std::collections::HashMap;

use glam::IVec3;
use rustc_hash::FxHashMap;

#[cfg(test)]
pub(super) use self::whole::without as without_whole_updates;
use super::kinds::{Consumer, Kind, Table};
use super::{Circuit, OBSERVER_PULSE, PowerSource, Redstone, renamed, with_byte};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::server::game::chunk_work::{Column, column_of};

/// One thing an update does to the world.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    /// `old` becomes `new`.
    Write { pos: IVec3, old: u32, new: u32 },
    /// The TNT `old` becomes `air` and a lit one.
    PrimeTnt { pos: IVec3, old: u32, air: u32 },
    /// The block `on` at `pos`, as the acts before this one leave it, does something.
    Effect { pos: IVec3, on: u32, what: Effect },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Effect {
    Head(bool),
    NoteBlock,
    Bell,
    OperatorBlock(bool),
    Triggered,
    Shelf(bool),
}

impl Act {
    fn pos(&self) -> IVec3 {
        match *self {
            Self::Write { pos, .. } | Self::PrimeTnt { pos, .. } | Self::Effect { pos, .. } => pos,
        }
    }

    /// Whether it changed the block.
    fn carry_out(self, world: &mut (impl Circuit + ?Sized)) -> bool {
        let Some(there) = world.block_at(self.pos()) else {
            return false;
        };
        match self {
            // Something else came there since: there is nothing to change.
            Self::Write { pos, old, new } => {
                if there == old {
                    world.write(pos, new);
                }
                return there == old;
            }
            Self::PrimeTnt { pos, old, air } => {
                if there == old {
                    world.write(pos, air);
                    world.prime_tnt(pos);
                }
                return there == old;
            }
            Self::Effect { pos, on, what } => match what {
                // These follow a state the update wrote. Without it the next one
                // writes it, and they come then.
                Effect::Triggered if there == on => world.triggered(pos),
                Effect::Shelf(powered) if there == on => world.shelf(pos, powered),
                Effect::Triggered | Effect::Shelf(_) => {}
                // Their state does not show their power.
                _ if !same_block(world.registry(), there, on) => {}
                Effect::Head(powered) => world.head(pos, powered),
                Effect::NoteBlock => world.note_block(pos),
                Effect::Bell => world.bell(pos),
                Effect::OperatorBlock(powered) => world.operator_block(pos, powered),
            },
        }
        false
    }
}

fn same_block(registry: &BlockRegistry, one: u32, other: u32) -> bool {
    let block = |state| registry.get_by_runtime_id(state).map(|entry| entry.id);
    one == other || block(one).is_some() && block(one) == block(other)
}

/// What an update decided, for the next tick.
#[derive(Debug, Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Decided {
    acts: Vec<Act>,
    /// Positions the acts write, whose block updates come a tick after them.
    written: Vec<IVec3>,
    /// What had power before the update.
    powered: HashMap<IVec3, bool>,
    /// The power last acted on by what the update found with another, and the strength
    /// comparators gave until it. A chunk that is saved before the next tick has to
    /// say so ([`Redstone::left`]): nothing of the update is in its blocks yet, and a
    /// circuit that loads decides it again.
    pub(super) acted_on: HashMap<IVec3, bool>,
    pub(super) gave: HashMap<IVec3, u8>,
}

impl Decided {
    /// Drop what was decided for unloaded chunks. Their blocks were saved without it,
    /// so it is decided anew when they are back.
    pub(super) fn forget(&mut self, stays: impl Fn(&IVec3) -> bool) {
        self.acts.retain(|act| stays(&act.pos()));
        self.written.retain(&stays);
        self.powered.retain(|pos, _| stays(pos));
        self.acted_on.retain(|pos, _| stays(pos));
        self.gave.retain(|pos, _| stays(pos));
    }
}

/// A world an update reads and only notes its changes of.
struct Overlay<'w, W: ?Sized> {
    world: &'w W,
    blocks: HashMap<IVec3, u32>,
    acts: Vec<Act>,
}

impl<W: Circuit + ?Sized> Overlay<'_, W> {
    fn effect(&mut self, pos: IVec3, what: Effect) {
        if let Some(on) = self.block_at(pos) {
            self.acts.push(Act::Effect { pos, on, what });
        }
    }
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
        self.effect(pos, Effect::Head(powered));
    }

    fn note_block(&mut self, pos: IVec3) {
        self.effect(pos, Effect::NoteBlock);
    }

    fn bell(&mut self, pos: IVec3) {
        self.effect(pos, Effect::Bell);
    }

    fn operator_block(&mut self, pos: IVec3, powered: bool) {
        self.effect(pos, Effect::OperatorBlock(powered));
    }

    fn triggered(&mut self, pos: IVec3) {
        self.effect(pos, Effect::Triggered);
    }

    fn shelf(&mut self, pos: IVec3, powered: bool) {
        self.effect(pos, Effect::Shelf(powered));
    }

    fn break_block(&mut self, _: IVec3) {
        unreachable!("only pistons break blocks, and not in an update")
    }

    fn tnt_explodes(&self) -> bool {
        self.world.tnt_explodes()
    }

    /// The write before it, of the air in place of the TNT, becomes a part of this.
    fn prime_tnt(&mut self, pos: IVec3) {
        match self.acts.pop() {
            Some(Act::Write { pos: at, old, new }) if at == pos => {
                self.acts.push(Act::PrimeTnt { pos, old, air: new });
            }
            other => {
                debug_assert!(false, "TNT is lit without its block going: {other:?}");
                self.acts.extend(other);
            }
        }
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

/// Things to do in a tick, for each chunk in its turn, numbered in the order they came
/// up.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct ByChunk<T>(FxHashMap<Column, Vec<(usize, T)>>);

impl<T> Default for ByChunk<T> {
    fn default() -> Self {
        Self(FxHashMap::default())
    }
}

impl<T> ByChunk<T> {
    pub(super) fn new(all: Vec<T>, pos: impl Fn(&T) -> IVec3) -> Self {
        let mut chunks: FxHashMap<Column, Vec<(usize, T)>> = FxHashMap::default();
        for (number, one) in all.into_iter().enumerate() {
            let chunk = chunks.entry(column_of(pos(&one))).or_default();
            chunk.push((number, one));
        }
        Self(chunks)
    }

    pub(super) fn has(&self, chunk: Column) -> bool {
        self.0.contains_key(&chunk)
    }

    /// Take what is there for `chunk`, all there is without one.
    pub(super) fn take(&mut self, chunk: Option<Column>) -> Vec<T> {
        let mut these: Vec<_> = match chunk {
            Some(chunk) => self.0.remove(&chunk).unwrap_or_default(),
            None => std::mem::take(&mut self.0)
                .into_values()
                .flatten()
                .collect(),
        };
        these.sort_unstable_by_key(|(number, _)| *number);
        these.into_iter().map(|(_, one)| one).collect()
    }
}

/// What is left to do in the running tick.
#[derive(Debug, Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Turn {
    work: ByChunk<Work>,
    changed: Vec<(IVec3, u64, u8)>,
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
            work: ByChunk::new(work, Work::pos),
        };
    }

    /// Whether the circuit has something to do in the turn of `chunk`.
    pub(crate) fn is_busy(&self, chunk: Column) -> bool {
        self.turn.work.has(chunk) || self.pistons.move_in(chunk)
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
        let written = self.pistons.end_due(registry, world, &table, chunk);
        self.pistons_wrote(world, &table, written);
    }

    /// The pistons in `chunk` that start to move now, everywhere without one.
    pub(crate) fn starting(&mut self, chunk: Option<Column>) -> Vec<(IVec3, bool)> {
        self.pistons.take_starting(chunk)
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
            self.track(world, table, pos, now, world.late_watchers(pos));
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
        for work in self.turn.work.take(chunk) {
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
            (Work::Act(act), _) => {
                if act.carry_out(world) {
                    let (pos, late) = (act.pos(), world.late_watchers(act.pos()));
                    self.components.stir(pos);
                    self.wake_watchers(world, table, pos, self.now, late);
                }
            }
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
        for work in self.turn.work.take(None) {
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
        for (pos, ..) in std::mem::take(&mut self.turn.changed) {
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
        // Only the lamps that are to go out in the next tick ask for it.
        let lamps = self.lamps_off.get(&(self.now + 1)).into_iter().flatten();
        self.decided.powered = lamps
            .filter_map(|pos| Some((*pos, *self.powered.get(pos)?)))
            .collect();
        self.decided.acted_on.clear();
        self.decided.gave.clear();
        if !Self::update_tick(self.now + 1) {
            return;
        }
        #[cfg(test)]
        let whole = self.with_all_stirred();
        self.decide_stirred(registry, world);
        #[cfg(test)]
        if let Some(mut whole) = whole {
            whole.decide_stirred(registry, world);
            self.assert_decided_like(&whole);
        }
    }

    /// The update of the next tick, in the circuits that something stirred.
    fn decide_stirred(&mut self, registry: &BlockRegistry, world: &(impl Circuit + ?Sized)) {
        let Some(table) = self.table.clone() else {
            return;
        };
        self.now += 1;
        self.stir_waiting(world, &table);
        self.now -= 1;
        let stirred = self.components.take_stirred();
        self.decided.acts.clear();
        self.decided.written.clear();
        if stirred.is_empty() {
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
        self.deciding = true;
        self.update(registry, &mut overlay, &table, &stirred);
        self.deciding = false;
        self.now -= 1;
        self.pending = pending;
        self.decided.acts = overlay.acts;
        self.decided.written = std::mem::replace(&mut self.written, before);
    }
}

/// Every update a test runs is decided a second time with all circuits stirred, as if each
/// were looked at in every update: nothing may come of what was left out. What both share,
/// the readings of containers, is taken a second time from every part.
#[cfg(test)]
mod whole {
    use std::cell::Cell;
    use std::collections::HashMap;

    use glam::IVec3;

    use super::{Circuit, Redstone, Table};

    thread_local! {
        static COMPARES: Cell<bool> = const { Cell::new(true) };
    }

    /// Run `measured` without the second update, for its work to be counted.
    pub(in crate::server::game::redstone) fn without<R>(measured: impl FnOnce() -> R) -> R {
        COMPARES.set(false);
        let done = measured();
        COMPARES.set(true);
        done
    }

    impl Redstone {
        pub(in crate::server::game::redstone) fn assert_all_read(
            &self,
            world: &mut (impl Circuit + ?Sized),
            table: &Table,
            readings: &HashMap<IVec3, u8>,
        ) {
            if COMPARES.get() {
                let all = Self::readings(world, table, self.components.iter());
                assert_eq!(*readings, all);
            }
        }

        pub(super) fn with_all_stirred(&self) -> Option<Self> {
            COMPARES.get().then(|| {
                let mut whole = self.clone();
                whole.components.stir_all();
                whole
            })
        }

        pub(super) fn assert_decided_like(&self, whole: &Self) {
            assert_eq!(self.decided.acts, whole.decided.acts);
            assert_eq!(self.decided.written, whole.decided.written);
            assert_eq!(self.decided.acted_on, whole.decided.acted_on);
            assert_eq!(self.decided.gave, whole.decided.gave);
            assert_eq!(self.powered, whole.powered);
            assert_eq!(self.comparators, whole.comparators);
            assert_eq!(self.observers, whole.observers);
            assert_eq!(self.repeaters, whole.repeaters);
            assert_eq!(self.fresh, whole.fresh);
            assert_eq!(self.lamps_off, whole.lamps_off);
            assert_eq!(self.bulbs, whole.bulbs);
            assert_eq!(self.bells, whole.bells);
            assert_eq!(self.burnt, whole.burnt);
            assert_eq!(self.torch_offs, whole.torch_offs);
            assert_eq!(self.held, whole.held);
            assert_eq!(self.lit, whole.lit);
            assert_eq!(self.unseen, whole.unseen);
            assert_eq!(self.was, whole.was);
            self.pistons.assert_like(&whole.pistons);
        }
    }
}
