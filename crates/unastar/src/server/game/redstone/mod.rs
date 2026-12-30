//! Redstone: power, dust, torches, repeaters, comparators, observers and the
//! blocks power acts on, timed like BDS 1.26.51.
//!
//! Measured with the circuit sweeps in
//! `crates/unastar-data/data/measured/redstone/` (`tools/bds-sweep/circuits.py`);
//! this module's tests replay every circuit tick by tick. What BDS does, as
//! seen from outside:
//!
//! - The circuit is worked every other game tick (an *update*), in the order
//!   [`turns`] describes. A block
//!   changed in a tick is first seen by the update of a later tick, so a
//!   redstone block set at tick t lights dust at the first update at or
//!   after t + 1.
//! - An update first takes every dust's level from the components as they
//!   stand and shows it on the dust; then repeaters, comparators, torches and
//!   observers take their new output from what they read; then the blocks
//!   power acts on (lamps, doors, rails, ...) react to the new outputs. So a
//!   lamp behind a repeater and a dust lights in the update the repeater
//!   turns on, while the dust between them shows its level an update later,
//!   and each repeater, comparator, torch or observer in a chain adds an
//!   update.
//! - A repeater's output follows its input `delay` updates later (0 for the
//!   shortest setting) and stays on for at least `delay` + 1 updates; a
//!   powered repeater or comparator facing its side locks it.
//! - A lamp lights in the update it is powered and goes out two updates
//!   after it loses power; a copper bulb follows a tick after the update and
//!   toggles on each rising edge.
//! - An observer pulses for two ticks, starting at the first tick between
//!   updates at least two ticks after the change it saw (one when a block
//!   was set at the start of a tick).
//! - A torch that turns off for the eighth time within 60 ticks burns out
//!   and stays off until a block near it changes.
//! - A comparator reads a container's contents an update later than other
//!   changes.

pub(crate) mod daylight;
#[cfg(test)]
mod fliers_tests;
mod holds;
pub(crate) mod kinds;
mod live;
mod parts;
#[cfg(test)]
mod parts_tests;
pub(crate) mod piston_actors;
#[cfg(test)]
mod piston_packets;
pub(crate) mod pistons;
pub(crate) mod plates;
pub(crate) mod power;
pub(crate) mod target;
#[cfg(test)]
mod tests;
pub(crate) mod tripwire;
mod turns;
#[cfg(test)]
mod work_tests;

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use bevy_ecs::prelude::Resource;
use glam::{IVec3, Vec3};
use rustc_hash::FxHashSet;
use zuri_nbt::tag;

use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::block_update::support::Face;
use crate::server::game::chunk_work::{Column, column_of};
use crate::server::game::waits::{Wait, Waiting};
use kinds::{Consumer, FACES, Kind, Table};
#[cfg(test)]
pub(crate) use live::tick_redstone;
pub(crate) use live::{
    begin, carry_out, decide, door_placed, finish, give_out, hook_gone, hopper_tick, install,
    is_busy, land_pistons, left, look_again, note_change, press_plates, push_actors, resume,
    signal_at, signal_into, start_piston, starting_pistons, strength_at, string_cut,
};
use parts::Parts;
use power::View;

/// Turn-offs within [`BURNOUT_TICKS`] that burn a torch out.
const BURNOUT_OFFS: usize = 8;
const BURNOUT_TICKS: u64 = 60;
/// Ticks a lamp stays lit after losing power.
const LAMP_OFF_TICKS: u64 = 4;
/// Ticks of an observer pulse.
const OBSERVER_PULSE: u64 = 2;

/// Blocks, and the power that none of them shows.
pub(crate) trait PowerSource: BlockSource {
    /// The power of the active sculk sensor at `pos`.
    fn sensor_power(&self, _pos: IVec3) -> u8 {
        0
    }
}

/// A world the circuit can read and change.
pub(crate) trait Circuit: PowerSource {
    /// Store `state` at `pos` as the circuit's own change, without block
    /// updates: BDS runs the block updates of a circuit change in the next
    /// tick ([`Redstone::take_written`]), so dust on a trapdoor the circuit
    /// opens pops a tick later.
    fn write(&mut self, pos: IVec3, state: u32);
    /// [`Self::write`] for a moved block that comes to rest at `pos`.
    fn land(&mut self, pos: IVec3, state: u32) {
        self.write(pos, state);
    }
    /// The comparator reading of the container at `pos` from its contents
    /// ([`container_reading`]).
    fn container_signal(&mut self, pos: IVec3) -> Option<u8>;
    /// Power reached or left the dragon or piglin head at `pos`.
    fn head(&mut self, _pos: IVec3, _powered: bool) {}
    /// A note block at `pos` was powered.
    fn note_block(&mut self, _pos: IVec3) {}
    /// Power rings the bell at `pos` (its `toggle_bit` was just written).
    fn bell(&mut self, _pos: IVec3) {}
    /// Power reached or left the command or structure block at `pos`, or the
    /// circuit has just found it so.
    fn operator_block(&mut self, _pos: IVec3, _powered: bool) {}
    /// The `triggered_bit` of the block at `pos` was set.
    fn triggered(&mut self, _pos: IVec3) {}
    /// The shelf at `pos` was powered (its `powered_bit` was just written), or is
    /// about to lose its power.
    fn shelf(&mut self, _pos: IVec3, _powered: bool) {}
    /// Break the block at `pos` as a piston does: its drops fall and it
    /// becomes air (a circuit change, block updates a tick later).
    fn break_block(&mut self, pos: IVec3);
    /// Remove the block actor at `pos` and return it.
    fn take_actor(&mut self, _pos: IVec3) -> Option<tag::Compound> {
        None
    }
    /// Store `actor` at `pos` and send it to the players that see it.
    fn put_actor(&mut self, _pos: IVec3, _actor: tag::Compound) {}
    /// An even chance; `false` where nothing is left to chance.
    #[cfg(test)]
    fn coin(&mut self) -> bool {
        false
    }
    /// Play `sound` at `pos` for the players near it.
    fn sound(&mut self, _sound: &str, _pos: Vec3) {}
    /// The observers that may watch `pos`, by the face they watch with in the order of
    /// [`FACES`], whose chunk has yet to have its turn in the running tick: its clock
    /// is a tick behind, and what they wait for comes a tick sooner.
    fn late_watchers(&self, _pos: IVec3) -> u8 {
        0
    }
    /// Whether power primes TNT (the `tntExplodes` game rule).
    fn tnt_explodes(&self) -> bool {
        true
    }
    /// Spawn a primed TNT at `pos`. Its block was just written as air: only where it
    /// was, or there are two.
    fn prime_tnt(&mut self, _pos: IVec3) {}
}

/// The scheduled tick due at `pos`, where `state` of `entry` stands. Whether the
/// block is a part that has some: a target, a daylight detector, a hook.
pub(crate) fn check_due(
    world: &mut bevy_ecs::prelude::World,
    pos: IVec3,
    entry: &crate::registry::block::BlockEntry,
    state: u32,
) -> bool {
    target::check(world, pos, entry)
        || daylight::check(world, pos, entry, state)
        || live::hook_due(world, pos, entry)
}

/// The circuit table of the server's block registry, built when the server
/// loads ([`Table::build`] fails there on a registry without a block the
/// circuit writes).
#[derive(Resource, Debug, Clone)]
pub(crate) struct CircuitTable(pub Arc<Table>);

/// The circuit's state between ticks.
#[derive(Resource, Debug, Default)]
#[cfg_attr(test, derive(Clone))]
pub(crate) struct Redstone {
    /// The tick of the last step.
    now: u64,
    table: Option<Arc<Table>>,
    /// The blocks that take part in a circuit (anything a comparator reads is
    /// found through its comparator).
    components: Parts,
    /// Positions to look around for components not known yet: outside
    /// changes and newly found components. A circuit the world had before
    /// the server knew it (generated, loaded) is found from the first change
    /// next to it.
    frontier: Vec<IVec3>,
    /// The state before an outside change since the last step: hidden from
    /// the update of the tick it was made in.
    pending: HashMap<IVec3, u32>,
    /// Outside changes since the last step, with the tick they count from and the
    /// observers a tick behind ([`Circuit::late_watchers`]).
    changed: Vec<(IVec3, u64, u8)>,
    /// While an update decides: observers see what it does when it is done.
    deciding: bool,
    comparators: HashMap<IVec3, u8>,
    /// Observer outputs as the circuit sees them (taken from the observer's
    /// state with the other outputs of an update).
    observers: HashMap<IVec3, bool>,
    /// What targets and trapped chests give ([`Self::give_out`]); none that
    /// give nothing.
    told: HashMap<IVec3, u8>,
    /// Parts of circuits that loaded and that no update has acted on yet.
    unseen: HashSet<IVec3>,
    /// Of those, what was saved with a power it had not acted on yet: the power it
    /// had acted on.
    was: HashMap<IVec3, bool>,
    /// While [`Self::go_on`] searches.
    loading: bool,
    observer_busy: HashSet<IVec3>,
    observer_on: BTreeMap<u64, Vec<IVec3>>,
    observer_off: BTreeMap<u64, Vec<IVec3>>,
    /// The tick of each repeater's pending output change.
    repeaters: HashMap<IVec3, u64>,
    /// Repeaters placed since the last update: BDS takes their first
    /// change an update later.
    fresh: HashSet<IVec3>,
    /// Positions the circuit changed in the last step, whose block updates
    /// run at the start of the next tick.
    written: Vec<IVec3>,
    /// Whether each block power acts on was powered at the last update.
    powered: HashMap<IVec3, bool>,
    /// Command and structure blocks whose loss of power is not told ([`holds`]).
    held: HashMap<IVec3, holds::Hold>,
    /// Command and structure blocks that got power since they are known.
    lit: HashSet<IVec3>,
    lamps_off: BTreeMap<u64, Vec<IVec3>>,
    /// Copper bulbs due a tick after an update: (pos, powered, rising).
    bulbs: BTreeMap<u64, Vec<(IVec3, bool, bool)>>,
    /// Bells ringing a tick after an update.
    bells: BTreeMap<u64, Vec<IVec3>>,
    torch_offs: HashMap<IVec3, VecDeque<u64>>,
    burnt: HashSet<IVec3>,
    /// Container readings: (two steps ago, last step).
    containers: HashMap<IVec3, (u8, u8)>,
    pistons: pistons::Pistons,
    /// What the update at the end of the last tick decided.
    decided: turns::Decided,
    /// What is left to do in this tick.
    turn: turns::Turn,
}

/// The update's view: outside changes of this tick hidden.
struct Seen<'a, W: PowerSource + ?Sized> {
    world: &'a W,
    pending: &'a HashMap<IVec3, u32>,
    table: &'a Table,
    comparators: &'a HashMap<IVec3, u8>,
    observers: &'a HashMap<IVec3, bool>,
    told: &'a HashMap<IVec3, u8>,
}

impl<W: PowerSource + ?Sized> View for Seen<'_, W> {
    fn state(&self, pos: IVec3) -> Option<u32> {
        self.pending
            .get(&pos)
            .copied()
            .or_else(|| self.world.block_at(pos))
    }

    fn registry(&self) -> &BlockRegistry {
        self.world.registry()
    }

    fn table(&self) -> &Table {
        self.table
    }

    fn comparator(&self, pos: IVec3) -> u8 {
        self.comparators.get(&pos).copied().unwrap_or(0)
    }

    fn observer(&self, pos: IVec3) -> bool {
        self.observers.get(&pos).copied().unwrap_or(false)
    }

    fn sensor(&self, pos: IVec3) -> u8 {
        self.world.sensor_power(pos)
    }

    fn told(&self, pos: IVec3) -> u8 {
        self.told.get(&pos).copied().unwrap_or(0)
    }
}

fn with(registry: &BlockRegistry, state: u32, property: &str, value: StateValue) -> u32 {
    registry
        .get_by_runtime_id(state)
        .and_then(|entry| entry.with_state_value(state, property, value))
        .unwrap_or(state)
}

fn with_byte(registry: &BlockRegistry, state: u32, property: &str, value: bool) -> u32 {
    with(registry, state, property, StateValue::Byte(u8::from(value)))
}

/// The same block state as block `target` (a registry id from
/// [`kinds::CircuitBlocks`]: `powered_repeater` / `unpowered_repeater`, lit
/// and unlit torches and lamps).
fn renamed(registry: &BlockRegistry, state: u32, target: u32) -> Option<u32> {
    let entry = registry.get_by_runtime_id(state)?;
    let target = registry.get(target)?;
    let mut out = target.default_state_id;
    for property in entry.data.properties {
        if let Some(value) = entry.state_value(state, property.name) {
            out = target
                .with_state_value(out, property.name, value)
                .unwrap_or(out);
        }
    }
    Some(out)
}

/// What an update decided for one producer.
enum Change {
    Torch(IVec3, bool),
    Repeater(IVec3, bool),
    Comparator(IVec3, u8),
    Observer(IVec3, bool),
}

impl Redstone {
    /// A circuit over the blocks of `table` ([`CircuitTable`]).
    pub(crate) fn new(table: Arc<Table>) -> Self {
        Self {
            table: Some(table),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn has_bell_waiting(&self) -> bool {
        !self.bells.is_empty()
    }

    /// How many blocks take part in circuits.
    #[cfg(test)]
    pub(crate) fn parts(&self) -> usize {
        self.components.len()
    }

    /// The tick of the last step; even ones update.
    #[cfg(test)]
    pub(crate) fn ticks(&self) -> u64 {
        self.now
    }

    /// A circuit whose next step is tick `now + 1`.
    #[cfg(test)]
    pub(crate) fn starting_at(now: u64, table: Arc<Table>) -> Self {
        Self {
            now,
            ..Self::new(table)
        }
    }

    fn update_tick(tick: u64) -> bool {
        tick.is_multiple_of(2)
    }

    /// A block changed outside the circuit (a player, a command, a block
    /// update): `old` stays what the update of this tick sees, a dust that
    /// went included ([`Self::dust`]).
    pub(crate) fn outside_change(&mut self, pos: IVec3, old: u32, late_watchers: u8) {
        self.pending.entry(pos).or_insert(old);
        self.changed.push((pos, self.now, late_watchers));
        self.components.stir(pos);
    }

    /// The target or trapped chest at `pos` gives `power` from the next update
    /// on.
    pub(crate) fn give_out(&mut self, pos: IVec3, power: u8) {
        if power > 0 {
            self.told.insert(pos, power);
        } else {
            self.told.remove(&pos);
        }
        self.frontier.push(pos);
        self.components.stir(pos);
    }

    /// The next update looks at the circuits in `chunks`: their blocks may be others.
    pub(crate) fn stir(&mut self, chunks: impl IntoIterator<Item = Column>) {
        self.components.stir_chunks(chunks);
    }

    /// Find the components connected to the frontier: every block within
    /// one step, diagonals included, of a known component or a change, and
    /// every block beside a conductor there (power reaches through one solid
    /// block: lever, stone, lamp).
    fn discover(&mut self, world: &(impl BlockSource + ?Sized), table: &Table) {
        /// Positions one step may add (a runaway search stops here).
        const BUDGET: usize = 65_536;
        let mut budget = BUDGET;
        while let Some(pos) = self.frontier.pop() {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let at = pos + IVec3::new(dx, dy, dz);
                        let Some(state) = world.block_at(at) else {
                            continue;
                        };
                        let facts = table.get(state);
                        if facts.kind == Kind::None {
                            if facts.conductor {
                                for face in FACES {
                                    self.found(world, table, at + face.offset(), &mut budget);
                                }
                            }
                            continue;
                        }
                        self.found(world, table, at, &mut budget);
                    }
                }
            }
        }
    }

    /// Add `at` to the circuit when it is a component not known yet, and
    /// search around it while the budget lasts.
    fn found(
        &mut self,
        world: &(impl BlockSource + ?Sized),
        table: &Table,
        at: IVec3,
        budget: &mut usize,
    ) {
        if self.components.contains(at) {
            return;
        }
        let Some(state) = world.block_at(at) else {
            return;
        };
        let kind = table.get(state).kind;
        if kind == Kind::None {
            return;
        }
        self.components.insert(at, kind);
        self.components.stir(at);
        if self.loading {
            self.unseen.insert(at);
        }
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        self.frontier.push(at);
    }

    /// Track a changed block's part in circuits and wake the observers
    /// watching it; `from` is the tick the change counts from.
    fn track(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        from: u64,
        late: u8,
    ) {
        let kind = world
            .block_at(pos)
            .map_or(Kind::None, |state| table.get(state).kind);
        self.components.stir(pos);
        if kind == Kind::None {
            self.components.remove(pos);
        } else if self.components.insert(pos, kind) {
            self.frontier.push(pos);
        }
        if !matches!(kind, Kind::Comparator { .. }) {
            self.comparators.remove(&pos);
        }
        if !matches!(kind, Kind::Observer { .. }) {
            self.observers.remove(&pos);
        }
        if !matches!(kind, Kind::Told { .. }) {
            self.told.remove(&pos);
        }
        if !matches!(kind, Kind::Repeater { .. }) {
            self.repeaters.remove(&pos);
            self.fresh.remove(&pos);
        }
        if !matches!(kind, Kind::Consumer(_)) {
            self.powered.remove(&pos);
            self.held.remove(&pos);
            self.lit.remove(&pos);
        }
        if !matches!(kind, Kind::Consumer(Consumer::Piston { .. })) {
            self.pistons.removed(pos);
        }
        if !self.deciding {
            self.wake_watchers(world, table, pos, from, late);
        }
    }

    /// The observers that watch `pos` see its change in tick `from`; the `late` ones
    /// ([`Circuit::late_watchers`]) by the clock of their chunk, a tick earlier.
    fn wake_watchers(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        from: u64,
        late: u8,
    ) {
        for (bit, face) in FACES.into_iter().enumerate() {
            let watcher = pos - face.offset();
            if let Some(state) = world.block_at(watcher)
                && let Kind::Observer { facing, .. } = table.get(state).kind
                && facing == face
            {
                self.wake_observer(watcher, from.saturating_sub(u64::from(late >> bit & 1)));
            }
        }
    }

    fn wake_observer(&mut self, pos: IVec3, from: u64) {
        if !self.observer_busy.insert(pos) {
            return;
        }
        let mut at = from + 2;
        if Self::update_tick(at) {
            at += 1;
        }
        self.observer_on.entry(at).or_default().push(pos);
    }

    /// Recover burnt-out torches next to an outside change or next to the
    /// block they hang on.
    fn unburn_near(&mut self, world: &(impl Circuit + ?Sized), table: &Table, pos: IVec3) {
        if self.burnt.is_empty() {
            return;
        }
        let near: Vec<IVec3> = self
            .burnt
            .iter()
            .copied()
            .filter(|torch| {
                let attached =
                    world
                        .block_at(*torch)
                        .and_then(|state| match table.get(state).kind {
                            Kind::Torch { attached, .. } => Some(*torch + attached.offset()),
                            _ => None,
                        });
                (*torch - pos).abs().element_sum() <= 1
                    || attached.is_some_and(|block| (block - pos).abs().element_sum() <= 1)
            })
            .collect();
        for torch in near {
            self.burnt.remove(&torch);
            self.torch_offs.remove(&torch);
        }
    }

    /// The circuit's own change of `pos` to `state`.
    fn write(
        &mut self,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        state: u32,
    ) {
        if world.block_at(pos) == Some(state) {
            return;
        }
        world.write(pos, state);
        self.written.push(pos);
        self.track(world, table, pos, self.now, world.late_watchers(pos));
    }

    /// The positions the circuit changed in its last step; the caller runs
    /// their block updates (as outside changes) before the next step.
    pub(crate) fn take_written(&mut self) -> Vec<IVec3> {
        let mut written = std::mem::take(&mut self.written);
        written.dedup();
        written
    }

    /// The next step ends the `unfinished` moves of a chunk that loaded.
    pub(crate) fn finish_moves(&mut self, unfinished: Vec<pistons::Unfinished>) {
        self.pistons.finish(unfinished, self.now + 1);
    }

    /// Chunks with the circuit `parts` loaded: find what belongs to them. Their first
    /// update takes each part as it stands ([`Self::meet`]), as nothing has changed.
    /// An observer whose pulse nobody remembers ends it.
    pub(crate) fn go_on(&mut self, world: &mut (impl Circuit + ?Sized), parts: Vec<IVec3>) {
        let Some(table) = self.table.clone() else {
            return;
        };
        // What was changed before waits for its own search.
        let frontier = std::mem::replace(&mut self.frontier, parts);
        self.loading = true;
        self.discover(world, &table);
        self.loading = false;
        self.frontier = frontier;
        // Their pulses end one after the other, in the same order in every run of a seed.
        let mut unseen: Vec<IVec3> = self.unseen.iter().copied().collect();
        unseen.sort_unstable_by_key(IVec3::to_array);
        for pos in unseen {
            let Some(Kind::Observer { powered, .. }) =
                world.block_at(pos).map(|state| table.get(state).kind)
            else {
                continue;
            };
            self.observers.entry(pos).or_insert(powered);
            if powered && self.observer_busy.insert(pos) {
                let off = self.now + 1 + OBSERVER_PULSE;
                self.observer_off.entry(off).or_default().push(pos);
            }
        }
        for (at, reading) in self.behind_comparators(world, &table) {
            if let Entry::Vacant(new) = self.containers.entry(at) {
                new.insert((reading, reading));
                self.components.stir(at);
            }
        }
    }

    /// Before an update: the parts of circuits that loaded, once all they read is
    /// loaded too. BDS 1.26.51 lets a repeater that is to turn on wait an update and
    /// its whole delay after a start (`technical/restart.json`). A comparator whose
    /// strength was not saved gives what its inputs make it give now.
    fn meet(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        stirred: &FxHashSet<Column>,
    ) {
        /// Comparators in a row whose strength is found.
        const CHAIN: usize = 16;
        let unseen = |all: &HashSet<IVec3>| -> Vec<IVec3> {
            let here = all.iter().filter(|pos| stirred.contains(&column_of(**pos)));
            here.copied().collect()
        };
        let loaded = unseen(&self.unseen);
        if loaded.is_empty() {
            return;
        }
        let mut met = Vec::new();
        let mut comparators = Vec::new();
        {
            let view = self.seen(world, table);
            for pos in loaded {
                let kind = view.kind(pos);
                // What takes power is met when it is acted on, an upper half never is.
                let acted_on = matches!(kind, Kind::Consumer(consumer)
                    if !matches!(consumer, Consumer::Door { upper: true, .. }));
                if acted_on || power::cut_off(&view, pos) {
                    continue;
                }
                met.push((pos, kind));
                if let Kind::Comparator {
                    input,
                    subtract,
                    lit: true,
                } = kind
                    && !self.comparators.contains_key(&pos)
                {
                    comparators.push((pos, (input, subtract)));
                }
            }
        }
        for (pos, kind) in met {
            self.unseen.remove(&pos);
            if matches!(kind, Kind::Repeater { powered: false, .. }) {
                self.fresh.insert(pos);
            }
        }
        let positions = self.components.in_order(stirred);
        let rounds = if comparators.is_empty() { 0 } else { CHAIN };
        for _ in 0..rounds {
            let given: Vec<(IVec3, u8)> = {
                let view = self.seen(world, table);
                let dust = self.dust(&view, &positions);
                let container = |pos: IVec3| self.containers.get(&pos).map(|(old, _)| *old);
                comparators
                    .iter()
                    .map(|&(pos, sides)| {
                        let given = power::comparator(&view, &dust, pos, sides, &container);
                        // It is lit, so it gave something; the update takes it away.
                        (pos, given.max(1))
                    })
                    .collect()
            };
            let mut settled = true;
            for (pos, given) in given {
                settled &= self.comparators.insert(pos, given) == Some(given);
            }
            if settled {
                break;
            }
        }
        // Who has power now had it before the stop; what this update is about to change
        // is news.
        let loaded = unseen(&self.unseen);
        if loaded.is_empty() {
            return;
        }
        let had = {
            let view = self.seen(world, table);
            let dust = self.dust(&view, &positions);
            consumers(&view, &dust, &loaded)
        };
        for (pos, _, powered) in had {
            self.was.entry(pos).or_insert(powered);
        }
    }

    fn seen<'a, W: PowerSource + ?Sized>(&'a self, world: &'a W, table: &'a Table) -> Seen<'a, W> {
        Seen {
            world,
            pending: &self.pending,
            table,
            comparators: &self.comparators,
            observers: &self.observers,
            told: &self.told,
        }
    }

    /// What of the circuit is saved with its chunks: the pulses of observers to begin
    /// and to end, also of those whose change the next step would see first, and the
    /// strength of comparators.
    pub(crate) fn left(&self, world: &impl PowerSource) -> Vec<Waiting> {
        let mut out = Vec::new();
        for (queue, wait) in [
            (&self.observer_on, Wait::PulseOn),
            (&self.observer_off, Wait::PulseOff),
        ] {
            for (at, these) in queue {
                let ticks = at.saturating_sub(self.now);
                out.extend(these.iter().map(|pos| (*pos, wait, ticks)));
            }
        }
        if let Some(table) = &self.table {
            for (pos, from, late) in &self.changed {
                for (bit, face) in FACES.into_iter().enumerate() {
                    let watcher = *pos - face.offset();
                    let kind = world.block_at(watcher).map(|state| table.get(state).kind);
                    if matches!(kind, Some(Kind::Observer { facing, .. }) if facing == face)
                        && !self.observer_busy.contains(&watcher)
                    {
                        let from = from.saturating_sub(u64::from(late >> bit & 1));
                        let ticks = (from + 2).saturating_sub(self.now);
                        out.push((watcher, Wait::PulseOn, ticks));
                    }
                }
            }
        }
        self.news(world, &mut out);
        // One that is to ring in the next tick has not heard of its power yet.
        let bells = self.bells.values().flatten();
        out.extend(bells.map(|pos| (*pos, Wait::Power, 0)));
        let given = self.comparators.iter().map(|(pos, given)| {
            let shown = self.decided.gave.get(pos).unwrap_or(given);
            (*pos, Wait::Output, u64::from(*shown))
        });
        out.extend(given.filter(|(.., given)| *given > 0));
        out
    }

    /// Doors, bells, note blocks, heads and TNT that got or lost their power and have
    /// not acted on it, also by a change that the next step would see first. Their
    /// state does not show it.
    fn news(&self, world: &impl PowerSource, out: &mut Vec<Waiting>) {
        let Some(table) = self
            .table
            .clone()
            .filter(|_| self.components.iter().next().is_some() || !self.changed.is_empty())
        else {
            return;
        };
        let mut all = Self {
            frontier: self.changed.iter().map(|(pos, ..)| *pos).collect(),
            ..Self::default()
        };
        // TNT that is to be lit is no part of the circuit any more.
        let known = (self.components.iter()).chain(self.decided.acted_on.keys().copied());
        for pos in known {
            // Which of them are comparators is not asked for.
            all.components.insert(pos, Kind::None);
        }
        all.discover(world, &table);
        let positions: Vec<IVec3> = all.components.iter().collect();
        // An observer's pulse as its state shows it: what a circuit that loads takes.
        let observers = positions
            .iter()
            .filter_map(|&pos| match table.get(world.block_at(pos)?).kind {
                Kind::Observer { powered, .. } => Some((pos, powered)),
                _ => None,
            })
            .collect();
        let pending = HashMap::new();
        let view = Seen {
            observers: &observers,
            pending: &pending,
            ..self.seen(world, &table)
        };
        let dust = power::dust(&view, positions.iter().copied());
        for (pos, consumer, powered) in consumers(&view, &dust, &positions) {
            let shows_nothing = matches!(
                consumer,
                Consumer::Door { .. }
                    | Consumer::Opens { .. }
                    | Consumer::Head
                    | Consumer::NoteBlock
                    | Consumer::Bell { .. }
                    | Consumer::Tnt
            );
            if !shows_nothing {
                continue;
            }
            let last = self.decided.acted_on.get(&pos);
            let acted_on = match last.or_else(|| self.powered.get(&pos)) {
                Some(acted_on) => *acted_on,
                // It loaded and still waits for its first update.
                None if self.unseen.contains(&pos) => match self.was.get(&pos) {
                    Some(was) => *was,
                    None => continue,
                },
                None => false,
            };
            if acted_on != powered {
                out.push((pos, Wait::Power, u64::from(acted_on)));
            }
        }
    }

    /// Chunks were unloaded: nothing in them is part of a circuit any more. What of it
    /// was not over is saved with them.
    pub(crate) fn forget(&mut self, chunks: &HashSet<(i32, i32)>) {
        let stays = |pos: &IVec3| !chunks.contains(&(pos.x >> 4, pos.z >> 4));
        self.components.forget(chunks);
        self.unseen.retain(stays);
        self.was.retain(|pos, _| stays(pos));
        self.comparators.retain(|pos, _| stays(pos));
        self.observers.retain(|pos, _| stays(pos));
        self.told.retain(|pos, _| stays(pos));
        self.observer_busy.retain(stays);
        for queue in [
            &mut self.observer_on,
            &mut self.observer_off,
            &mut self.lamps_off,
            &mut self.bells,
        ] {
            queue.retain(|_, these| {
                these.retain(stays);
                !these.is_empty()
            });
        }
        self.bulbs.retain(|_, these| {
            these.retain(|(pos, ..)| stays(pos));
            !these.is_empty()
        });
        self.repeaters.retain(|pos, _| stays(pos));
        self.fresh.retain(stays);
        self.powered.retain(|pos, _| stays(pos));
        self.held.retain(|pos, _| stays(pos));
        self.lit.retain(stays);
        self.torch_offs.retain(|pos, _| stays(pos));
        self.burnt.retain(stays);
        self.containers.retain(|pos, _| stays(pos));
        self.decided.forget(stays);
        self.pistons.forget(stays);
    }

    /// What was saved of the circuit in a chunk that loaded ([`Self::left`]).
    pub(crate) fn resume(&mut self, world: &impl BlockSource, waiting: &[Waiting]) {
        let Some(table) = self.table.clone() else {
            return;
        };
        for &(pos, wait, ticks) in waiting {
            self.components.stir(pos);
            let kind = world.block_at(pos).map(|state| table.get(state).kind);
            match (wait, kind) {
                (Wait::Power, Some(Kind::Consumer(_))) => {
                    self.was.insert(pos, ticks > 0);
                }
                (Wait::Output, Some(Kind::Comparator { .. })) => {
                    let given = ticks.min(15) as u8;
                    self.comparators.entry(pos).or_insert(given);
                }
                (Wait::PulseOn | Wait::PulseOff, Some(Kind::Observer { .. }))
                    if self.observer_busy.insert(pos) =>
                {
                    let mut at = self.now + ticks.max(1);
                    if Self::update_tick(at) {
                        at += 1;
                    }
                    let queue = if wait == Wait::PulseOn {
                        &mut self.observer_on
                    } else {
                        &mut self.observer_off
                    };
                    queue.entry(at).or_default().push(pos);
                }
                _ => {}
            }
        }
    }

    /// How many piston moves are yet to start and yet to end.
    #[cfg(test)]
    pub(crate) fn queued_moves(&self) -> [usize; 2] {
        self.pistons.queued()
    }

    /// What is solid to players of the piston moves under way, and whether only its top
    /// is.
    pub(crate) fn moving_solids(&self) -> Vec<(crate::registry::collision::Aabb, bool)> {
        self.pistons.solids(self.now)
    }

    /// Where the heads of the piston moves under way come to stand.
    pub(crate) fn moving_heads(&self) -> Vec<IVec3> {
        self.pistons.moving_heads()
    }

    /// What the piston moves of the last step do to actors.
    pub(crate) fn actor_pushes(&self) -> Vec<piston_actors::ActorPush> {
        self.pistons.actor_pushes(self.now)
    }

    /// The signal the block on side `from` of `pos` gives it, as the blocks
    /// stand between two updates: what a calibrated sculk sensor has at its
    /// input. Dust counts with the level it shows, whichever way it points,
    /// and through a conductor only from its top.
    fn signal_into(&self, world: &(impl Circuit + ?Sized), pos: IVec3, from: Face) -> u8 {
        let Some(table) = self.table.as_deref() else {
            return 0;
        };
        let view = Seen {
            world,
            pending: &self.pending,
            table,
            comparators: &self.comparators,
            observers: &self.observers,
            told: &self.told,
        };
        let dust = |pos| match view.kind(pos) {
            Kind::Dust { signal } => signal,
            _ => 0,
        };
        let behind = pos + from.offset();
        let through = if view.facts(behind).conductor {
            power::strong(&view, behind).max(dust(behind + IVec3::Y))
        } else {
            0
        };
        let (given, _) = power::emits(&view, behind, from.opposite());
        given.max(dust(behind)).max(through)
    }

    /// Take note of the outside changes since the last tick.
    fn look_at(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        changed: &[(IVec3, u64, u8)],
    ) {
        for (pos, from, late) in changed {
            self.frontier.push(*pos);
            // A change of the block itself is news.
            self.unseen.remove(pos);
            self.track(world, table, *pos, *from, *late);
            let is_repeater = |state: Option<u32>| {
                state.is_some_and(|state| matches!(table.get(state).kind, Kind::Repeater { .. }))
            };
            if is_repeater(world.block_at(*pos)) && !is_repeater(self.pending.get(pos).copied()) {
                self.fresh.insert(*pos);
            }
        }
    }

    /// The dust of an update that looks through `view` at the components
    /// `positions`. Dust that went earlier in the tick is no component any
    /// more but still carries power, so the dust beyond it goes dark an update
    /// later (BDS 1.26.51: dust that falls off a ringing bell or an amethyst
    /// bud, `redstone_dust_blocks.json`, all six cells where it goes in the
    /// tick of an update).
    fn dust(&self, view: &impl power::View, positions: &[IVec3]) -> power::Dust {
        power::dust(view, positions.iter().chain(self.pending.keys()).copied())
    }

    /// Remember what each comparator's container reads, so the next updates
    /// see it a step late.
    fn read_containers(&mut self, world: &mut (impl Circuit + ?Sized), table: &Table) {
        let readings = self.behind_comparators(world, table);
        #[cfg(test)]
        self.assert_all_read(world, table, &readings);
        self.containers.retain(|at, _| readings.contains_key(at));
        for (at, now) in readings {
            let before = self.containers.get(&at).copied();
            let last = before.map_or(now, |(_, last)| last);
            if before.is_none_or(|(seen, _)| seen != last) {
                self.components.stir(at);
            }
            self.containers.insert(at, (last, now));
        }
    }

    /// What the containers that comparators read give now. A part that changed since the
    /// tick began may be a comparator that is not listed as one yet.
    fn behind_comparators(
        &self,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
    ) -> HashMap<IVec3, u8> {
        let changed = self.changed.iter().map(|(pos, ..)| *pos);
        let changed = changed.filter(|pos| self.components.contains(*pos));
        Self::readings(world, table, self.components.comparators().chain(changed))
    }

    /// What the containers behind the comparators among `parts` give now.
    fn readings(
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        parts: impl Iterator<Item = IVec3>,
    ) -> HashMap<IVec3, u8> {
        let mut readings = HashMap::new();
        for pos in parts {
            let Some(state) = world.block_at(pos) else {
                continue;
            };
            let Kind::Comparator { input, .. } = table.get(state).kind else {
                continue;
            };
            let behind = pos + input.offset();
            for at in [behind, behind + input.offset()] {
                if let Some(state) = world.block_at(at)
                    && table.get(state).analog == kinds::Analog::Container
                {
                    readings.insert(at, world.container_signal(at).unwrap_or(0));
                }
            }
        }
        readings
    }

    /// Stir what an update acts on though nothing changed near it: repeaters whose wait is
    /// over, and blocks whose loss of power is held back. The rest that goes on by itself
    /// is stirred when an update has looked at it. What waits where its block went without
    /// the circuit being told, or is not loaded, wakes nothing.
    fn stir_waiting(&mut self, world: &(impl BlockSource + ?Sized), table: &Table) {
        let kind = |pos: IVec3| world.block_at(pos).map(|state| table.get(state).kind);
        let due = self.repeaters.iter().filter(|(_, at)| **at <= self.now);
        let repeaters = due
            .map(|(pos, _)| *pos)
            .filter(|pos| matches!(kind(*pos), Some(Kind::Repeater { .. })));
        let held = self
            .held
            .keys()
            .copied()
            .filter(|pos| matches!(kind(*pos), Some(Kind::Consumer(Consumer::OperatorBlock))));
        for pos in repeaters.chain(held) {
            self.components.stir(pos);
        }
    }

    /// An update of the circuits in the chunks `stirred` ([`Parts::take_stirred`]).
    fn update(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        stirred: &FxHashSet<Column>,
    ) {
        let now = self.now;
        self.meet(world, table, stirred);
        let positions = self.components.in_order(stirred);
        let containers = &self.containers;
        let container = |pos: IVec3| containers.get(&pos).map(|(old, _)| *old);

        // Dust levels and producer inputs, from the outputs as they stand.
        let (levels, changes) = {
            let view = Seen {
                world: &*world,
                pending: &self.pending,
                table,
                comparators: &self.comparators,
                observers: &self.observers,
                told: &self.told,
            };
            let dust = self.dust(&view, &positions);
            let mut changes = Vec::new();
            for &pos in &positions {
                let kind = view.kind(pos);
                // Its power is in no block state.
                if matches!(kind, Kind::Sensor { active: true, .. }) {
                    self.components.stir(pos);
                }
                if power::cut_off(&view, pos) {
                    continue;
                }
                match kind {
                    Kind::Torch { attached, lit } => {
                        let block = pos + attached.offset();
                        let facts = view.facts(block);
                        let powered = if facts.conductor {
                            power::strong(&view, block).max(dust.weak(block)) > 0
                        } else {
                            power::emits(&view, block, attached.opposite()).0 > 0
                        };
                        let want = !powered && !self.burnt.contains(&pos);
                        if want != lit {
                            changes.push(Change::Torch(pos, want));
                        }
                    }
                    Kind::Repeater {
                        input,
                        delay,
                        powered,
                    } => {
                        // A repeater placed since the last update waits one.
                        if self.fresh.remove(&pos) {
                            self.components.stir(pos);
                            continue;
                        }
                        let locked = beside(input).into_iter().any(|side| {
                            let neighbour = pos + side.offset();
                            matches!(
                                view.kind(neighbour),
                                Kind::Repeater { .. } | Kind::Comparator { .. }
                            ) && power::emits(&view, neighbour, side.opposite()).0 > 0
                        });
                        if locked {
                            continue;
                        }
                        let on = power::signal_from(&view, &dust, pos, input) > 0;
                        let due = self.repeaters.get(&pos).copied();
                        let fire = match due {
                            Some(at) => at <= now,
                            None if on != powered => {
                                if delay == 0 {
                                    true
                                } else {
                                    self.repeaters.insert(pos, now + 2 * u64::from(delay));
                                    false
                                }
                            }
                            None => false,
                        };
                        if fire {
                            self.repeaters.remove(&pos);
                            if powered && !on {
                                changes.push(Change::Repeater(pos, false));
                            } else if !powered {
                                changes.push(Change::Repeater(pos, true));
                                if !on {
                                    self.repeaters.insert(pos, now + 2 * (u64::from(delay) + 1));
                                }
                            }
                        }
                    }
                    Kind::Comparator {
                        input, subtract, ..
                    } => {
                        let out =
                            power::comparator(&view, &dust, pos, (input, subtract), &container);
                        // BDS rewrites a comparator only when its output
                        // changes: one set powered with nothing to read
                        // keeps its powered look.
                        if out != view.comparator(pos) {
                            changes.push(Change::Comparator(pos, out));
                        }
                    }
                    Kind::Observer { powered, .. } if powered != view.observer(pos) => {
                        changes.push(Change::Observer(pos, powered));
                    }
                    _ => {}
                }
            }
            (dust.levels, changes)
        };

        // Dust shows the levels the update started from.
        let mut levels: Vec<(IVec3, u8)> = levels.into_iter().collect();
        levels.sort_unstable_by_key(|(pos, _)| pos.to_array());
        for (pos, level) in levels {
            if let Some(state) = world.block_at(pos)
                && let Kind::Dust { signal } = table.get(state).kind
                && signal != level
                && !self.pending.contains_key(&pos)
            {
                let next = with(
                    registry,
                    state,
                    "redstone_signal",
                    StateValue::Int(i32::from(level)),
                );
                self.write(world, table, pos, next);
            }
        }

        // New outputs.
        for change in changes {
            match change {
                Change::Torch(pos, lit) => {
                    if !lit {
                        let offs = self.torch_offs.entry(pos).or_default();
                        offs.push_back(now);
                        while offs.front().is_some_and(|t| *t + BURNOUT_TICKS <= now) {
                            offs.pop_front();
                        }
                        if offs.len() >= BURNOUT_OFFS {
                            self.burnt.insert(pos);
                        }
                    }
                    let name = if lit {
                        table.blocks.redstone_torch
                    } else {
                        table.blocks.unlit_redstone_torch
                    };
                    if let Some(state) = world.block_at(pos)
                        && let Some(next) = renamed(registry, state, name)
                    {
                        self.write(world, table, pos, next);
                    }
                }
                Change::Repeater(pos, powered) => {
                    let name = if powered {
                        table.blocks.powered_repeater
                    } else {
                        table.blocks.unpowered_repeater
                    };
                    if let Some(state) = world.block_at(pos)
                        && let Some(next) = renamed(registry, state, name)
                    {
                        self.write(world, table, pos, next);
                    }
                }
                Change::Comparator(pos, out) => {
                    self.components.stir(pos);
                    let gave = self.comparators.insert(pos, out).unwrap_or(0);
                    self.decided.gave.insert(pos, gave);
                    let name = if out > 0 {
                        table.blocks.powered_comparator
                    } else {
                        table.blocks.unpowered_comparator
                    };
                    if let Some(state) = world.block_at(pos)
                        && let Some(next) = renamed(registry, state, name)
                    {
                        let next = with_byte(registry, next, "output_lit_bit", out > 0);
                        self.write(world, table, pos, next);
                    }
                }
                Change::Observer(pos, on) => {
                    self.components.stir(pos);
                    self.observers.insert(pos, on);
                }
            }
        }

        // The blocks power acts on, with the new outputs.
        let positions = self.components.in_order(stirred);
        let acts = {
            let view = Seen {
                world: &*world,
                pending: &self.pending,
                table,
                comparators: &self.comparators,
                observers: &self.observers,
                told: &self.told,
            };
            let dust = self.dust(&view, &positions);
            consumers(&view, &dust, &positions)
        };
        let mut open = holds::Open::default();
        for (pos, consumer, powered) in acts {
            let mut before = self.powered.insert(pos, powered);
            if self.unseen.remove(&pos) {
                // It loaded like this: having power is no news to it.
                let had = self.was.remove(&pos).unwrap_or(powered);
                before = before.or(match consumer {
                    Consumer::Bulb { powered, .. } => Some(powered),
                    // Command blocks remember it themselves.
                    Consumer::OperatorBlock => None,
                    _ => Some(had),
                });
            }
            let was = before.unwrap_or(false);
            if was != powered {
                self.decided.acted_on.insert(pos, was);
                self.components.stir(pos);
            }
            let Some(state) = world.block_at(pos) else {
                continue;
            };
            match consumer {
                Consumer::Lamp { lit } => {
                    if powered && !lit {
                        if let Some(next) = renamed(registry, state, table.blocks.lit_redstone_lamp)
                        {
                            self.write(world, table, pos, next);
                        }
                    } else if !powered && lit {
                        // Until it is out: what puts it out may pass it over.
                        self.components.stir(pos);
                        if was || !self.lamp_scheduled(pos) {
                            let off = self.lamps_off.entry(now + LAMP_OFF_TICKS);
                            off.or_default().push(pos);
                        }
                    }
                }
                Consumer::Door { open, .. } => {
                    if powered != was && powered != open {
                        let next = with_byte(registry, state, "open_bit", powered);
                        self.write(world, table, pos, next);
                    }
                }
                Consumer::Opens { open } => {
                    if powered != was && powered != open {
                        let next = with_byte(registry, state, "open_bit", powered);
                        self.write(world, table, pos, next);
                    }
                }
                Consumer::Bulb { .. } => {
                    if powered != was {
                        self.bulbs
                            .entry(now + 1)
                            .or_default()
                            .push((pos, powered, powered));
                    }
                }
                Consumer::Hopper { locked } => {
                    if powered != locked {
                        let next = with_byte(registry, state, "toggle_bit", powered);
                        self.write(world, table, pos, next);
                    }
                }
                Consumer::Triggered { triggered } => {
                    if powered != triggered {
                        let next = with_byte(registry, state, "triggered_bit", powered);
                        self.write(world, table, pos, next);
                        if powered {
                            world.triggered(pos);
                        }
                    }
                }
                Consumer::Rail {
                    powered: was_on, ..
                } => {
                    if powered != was_on {
                        let next = with_byte(registry, state, "rail_data_bit", powered);
                        self.write(world, table, pos, next);
                    }
                }
                Consumer::Shelf {
                    powered: was_powered,
                } => {
                    if powered != was_powered {
                        if !powered {
                            world.shelf(pos, false);
                        }
                        let mut next = with_byte(registry, state, "powered_bit", powered);
                        if !powered {
                            // Joined with nothing any more.
                            next = with(registry, next, "powered_shelf_type", StateValue::Int(0));
                        }
                        self.write(world, table, pos, next);
                        if powered {
                            world.shelf(pos, true);
                        }
                    }
                }
                Consumer::Head => {
                    if powered != was {
                        world.head(pos, powered);
                    }
                }
                Consumer::NoteBlock => {
                    if powered && !was {
                        world.note_block(pos);
                    }
                }
                Consumer::OperatorBlock => {
                    let held = self.held.contains_key(&pos);
                    if powered {
                        self.lit.insert(pos);
                        self.held.remove(&pos);
                        if before != Some(true) {
                            world.operator_block(pos, true);
                        }
                    } else if (before != Some(false) || held)
                        && !self.holds(&*world, table, pos, &mut open)
                    {
                        self.held.remove(&pos);
                        world.operator_block(pos, false);
                    }
                }
                Consumer::Bell { .. } => {
                    if powered && !was {
                        self.bells.entry(now + 1).or_default().push(pos);
                    }
                }
                // Power reaching TNT primes it in the update (BDS 1.26.51,
                // `explosions/tnt_prime.json`).
                Consumer::Tnt => {
                    if powered && !was && world.tnt_explodes() {
                        let air = table.blocks.air;
                        self.write(world, table, pos, air);
                        world.prime_tnt(pos);
                    }
                }
                Consumer::Piston { facing, .. } => {
                    // One that moves, or cannot, is asked again.
                    if !(self.pistons).powered(&*world, table, pos, facing, powered, now) {
                        self.components.stir(pos);
                    }
                }
            }
        }
    }

    fn lamp_scheduled(&self, pos: IVec3) -> bool {
        self.lamps_off.values().any(|list| list.contains(&pos))
    }
}

/// What a comparator reads from a container of `slots` slots holding stacks
/// of (count, maximum stack size): 0 when empty, else 1 + 14 x the average
/// fullness of the slots, rounded down.
pub(crate) fn container_reading(slots: usize, stacks: impl Iterator<Item = (u32, u32)>) -> u8 {
    let mut fullness = 0.0f64;
    let mut any = false;
    for (count, max) in stacks {
        if count == 0 {
            continue;
        }
        any = true;
        fullness += f64::from(count) / f64::from(max.max(1));
    }
    if !any || slots == 0 {
        return 0;
    }
    (1.0 + fullness / slots as f64 * 14.0).floor().min(15.0) as u8
}

/// What takes power among `positions`, and whether it has some. A part that reads a
/// chunk that is not loaded is left out.
fn consumers(
    view: &impl View,
    dust: &power::Dust,
    positions: &[IVec3],
) -> Vec<(IVec3, Consumer, bool)> {
    let mut acts = Vec::new();
    let mut rails = Vec::new();
    for &pos in positions {
        let Kind::Consumer(consumer) = view.kind(pos) else {
            continue;
        };
        let cut_off = power::cut_off(view, pos);
        if cut_off && !matches!(consumer, Consumer::Rail { .. }) {
            continue;
        }
        let powered = match consumer {
            Consumer::Door { upper: true, .. } => continue,
            Consumer::Door { upper: false, .. } => {
                power::power(view, dust, pos) > 0
                    || (matches!(
                        view.kind(pos + IVec3::Y),
                        Kind::Consumer(Consumer::Door { upper: true, .. })
                    ) && power::power(view, dust, pos + IVec3::Y) > 0)
            }
            Consumer::Rail { powered, .. } => {
                let given = power::power(view, dust, pos) > 0;
                rails.push((pos, given || cut_off && powered));
                continue;
            }
            Consumer::Piston { facing, .. } => kinds::FACES
                .iter()
                .filter(|face| **face != facing)
                .any(|face| power::signal_from(view, dust, pos, *face) > 0),
            _ => power::power(view, dust, pos) > 0,
        };
        acts.push((pos, consumer, powered));
    }
    for (pos, powered) in rail_power(view, &rails) {
        if let Kind::Consumer(consumer) = view.kind(pos) {
            acts.push((pos, consumer, powered));
        }
    }
    acts
}

/// Powered and activator rails: a rail with power, and the rails of the same
/// kind joined to it along the track, up to 8 rails away.
fn rail_power(view: &impl View, rails: &[(IVec3, bool)]) -> Vec<(IVec3, bool)> {
    let kind_of = |pos: IVec3| match view.kind(pos) {
        Kind::Consumer(Consumer::Rail { activator, .. }) => Some(activator),
        _ => None,
    };
    let mut out: HashMap<IVec3, bool> = rails.iter().map(|(pos, _)| (*pos, false)).collect();
    let mut queue: VecDeque<(IVec3, u8)> = rails
        .iter()
        .filter(|(_, powered)| *powered)
        .map(|(pos, _)| (*pos, 0))
        .collect();
    while let Some((pos, distance)) = queue.pop_front() {
        if out.get(&pos) == Some(&true) {
            continue;
        }
        out.insert(pos, true);
        if distance >= 8 {
            continue;
        }
        let Some(kind) = kind_of(pos) else {
            continue;
        };
        for next in rail_neighbours(view, pos) {
            if kind_of(next) == Some(kind) && out.get(&next) == Some(&false) {
                queue.push_back((next, distance + 1));
            }
        }
    }
    // In the order they came in.
    rails.iter().map(|(pos, _)| (*pos, out[pos])).collect()
}

/// The rails a rail's track runs on to: both ends of its direction, one block
/// up the way it rises.
fn rail_neighbours(view: &impl View, pos: IVec3) -> Vec<IVec3> {
    let direction = view
        .state(pos)
        .and_then(|state| {
            view.registry()
                .get_by_runtime_id(state)
                .and_then(|entry| entry.state_value(state, "rail_direction"))
        })
        .and_then(|value| match value {
            StateValue::Int(value) => Some(value),
            _ => None,
        })
        .unwrap_or(0);
    let (a, b, rise) = match direction {
        1 => (IVec3::NEG_X, IVec3::X, None),
        2 => (IVec3::NEG_X, IVec3::X, Some(IVec3::X)),
        3 => (IVec3::NEG_X, IVec3::X, Some(IVec3::NEG_X)),
        4 => (IVec3::NEG_Z, IVec3::Z, Some(IVec3::NEG_Z)),
        5 => (IVec3::NEG_Z, IVec3::Z, Some(IVec3::Z)),
        _ => (IVec3::NEG_Z, IVec3::Z, None),
    };
    let mut out = Vec::with_capacity(4);
    for end in [a, b] {
        let up = rise == Some(end);
        let next = pos + end + if up { IVec3::Y } else { IVec3::ZERO };
        out.push(next);
        // A rail the track goes down to.
        out.push(pos + end - IVec3::Y);
    }
    out
}

/// The two horizontal faces beside a horizontal `face` (a diode's sides).
fn beside(face: Face) -> [Face; 2] {
    match face {
        Face::North | Face::South => [Face::West, Face::East],
        _ => [Face::North, Face::South],
    }
}
