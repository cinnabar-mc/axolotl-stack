//! When stored commands run, and as whom.
//!
//! - An **impulse** block runs once when power reaches it, after its delay (a
//!   tick at least); an always active one once after each edit.
//! - A **repeating** block runs while it is active: every tick, or every
//!   `tick_delay` ticks.
//! - After a block ran, or did not because its condition failed, the **chain**
//!   block its arrow points at is reached, and so on ([`run_from`]). A chain
//!   block that needs power and has none is passed over; one with a delay
//!   waits, and the chain goes on from it later.
//! - A **conditional** block runs only when the block behind it succeeded.
//!
//! A chain is walked in a loop, never by recursion: commands change blocks,
//! and what that sets off is seen by a later tick. All chains of a tick share
//! `maxCommandChainLength` steps, and a block is reached once a tick at most,
//! so a chain that bites its own tail ends.
//!
//! **In its chunk's turn** ([`crate::server::game::chunk_work`]), after the random ticks
//! and before everything that waits there, as BDS 1.26.51 runs them
//! (`measured/technical/order.json`: a block sees what the chunks before its own did in
//! the tick, and what scheduled ticks did in its own a tick later). An impulse block does
//! so a tick after the circuit gave it power (`order_commands_power.json`). A block whose
//! chunk does not tick runs once it does. The chain goes on at once, whatever chunk it
//! leads to (`order_commands_border.json`).
//!
//! At most [`MAX_STARTS`] blocks start in a tick; the others wait for the next, in
//! which those that have waited longest go first, whatever chunk they are in.
//!
//! The delays are measured (`order_commands_shifted.json`, [`CommandBlock`]). That a
//! failed condition passes the chain on follows minecraft.wiki ("Command Block"), and
//! the place a command runs from (the block's centre) is ours.
//!
//! Blocks of a chunk that are due in one tick run in the order in which they were asked
//! for, which for repeating blocks is the one they were set in. So do up to four
//! repeating blocks without a delay that are alone in a chunk on BDS
//! (`order_commands_few.json`); more of them BDS reorders in every tick, by a step that
//! is measured. Of two impulse blocks due together, in a chunk with over 56 command
//! blocks, now one and now the other comes first there (`order_commands_power.json`,
//! `order_commands_shifted.json`). The rule is not known, and none of that is copied.

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rustc_hash::FxHashMap;
use unastar_data::commands::CommandPermission;

use super::command_block::{CommandBlock, Mode, Output};
use super::{OperatorBlock, at};
use crate::command::{CommandSource, SourceKind, execute, tell_operators};
use crate::ecs::resources::TickCounter;
use crate::registry::block::StateValue;
use crate::server::game::block_update::support::Face;
use crate::server::game::chunk_work::{Column, column_of};
use crate::server::game::types::BlockRegistryResource;
use crate::server::game::{block_actors, block_update, blocks, commands};
use crate::world::block_entity::BlockEntity;
use crate::world::rules::GameRules;

/// Ticks between two looks for blocks whose chunk is gone.
const EVICT_TICKS: u64 = 200;
/// Ticks in which the circuit has surely said whether a changed block has power: it
/// decides at the end of every other tick, and says so in the next, after the block's
/// turn.
pub(super) const CIRCUIT_TICKS: u64 = 3;
/// The most blocks that start in one tick; the rest go first in the next. Ours,
/// as many as the commands a function may run (`functionCommandLimit`).
pub(super) const MAX_STARTS: usize = 10_000;
/// The longest text and the most parameters kept of an answer: a selector's
/// names can be longer than a saved string may be.
const MAX_OUTPUT_BYTES: usize = 4096;
const MAX_OUTPUT_PARAMS: usize = 16;

/// The command blocks used in loaded chunks and the ticks they wait for.
/// Every change is written to the chunk at once ([`save`]).
#[derive(Resource, Debug, Default)]
pub(crate) struct CommandBlocks {
    /// The last tick that began.
    now: u64,
    /// It is not over: what is asked for counts from it.
    running: bool,
    /// The chain blocks that are left in it.
    steps: u32,
    /// How many blocks may still start in it, by the tick they were due in.
    starts: BTreeMap<u64, usize>,
    live: HashMap<IVec3, CommandBlock>,
    /// By chunk, then by tick, then in the order they were asked for.
    due: FxHashMap<Column, BTreeMap<u64, BTreeMap<u64, IVec3>>>,
    /// The tick each waiting block is due in, one at most, and its place there.
    waiting: HashMap<IVec3, (u64, u64)>,
    /// How often a block was asked for.
    asked: u64,
}

impl CommandBlocks {
    /// Run the block at `pos` `after` ticks from the running tick on, or from the next
    /// one between two, unless it waits already. In a chunk that had its turn it runs
    /// in the next at the earliest.
    fn schedule(&mut self, pos: IVec3, after: u64) {
        if self.waiting.contains_key(&pos) {
            return;
        }
        let from = self.now.saturating_add(u64::from(!self.running));
        let due = from.saturating_add(after);
        self.asked += 1;
        self.waiting.insert(pos, (due, self.asked));
        let chunk = self.due.entry(column_of(pos)).or_default();
        chunk.entry(due).or_default().insert(self.asked, pos);
    }

    fn cancel(&mut self, pos: IVec3) {
        let Some((due, asked)) = self.waiting.remove(&pos) else {
            return;
        };
        let column = column_of(pos);
        let Some(chunk) = self.due.get_mut(&column) else {
            return;
        };
        if let Some(positions) = chunk.get_mut(&due) {
            positions.remove(&asked);
            if positions.is_empty() {
                chunk.remove(&due);
            }
        }
        if chunk.is_empty() {
            self.due.remove(&column);
        }
    }

    pub(super) fn knows(&self, pos: IVec3) -> bool {
        self.live.contains_key(&pos) || self.waiting.contains_key(&pos)
    }

    pub(super) fn forget(&mut self, pos: IVec3) {
        self.live.remove(&pos);
        self.cancel(pos);
    }

    /// The saved block at `pos` is new to the server: a repeating one that is
    /// active goes on, `wait` ticks from now at the earliest.
    pub(super) fn adopt(
        &mut self,
        pos: IVec3,
        mode: Mode,
        block: Option<&CommandBlock>,
        wait: u64,
    ) {
        self.forget(pos);
        if let Some(block) = block.filter(|block| mode == Mode::Repeating && block.active()) {
            self.schedule(pos, (block.period() - 1).max(wait));
        }
    }

    /// Tick `now` + 1 begins, in which chains have `steps` and `most` blocks start in
    /// `chunks`, those that have a turn. Who has waited longest has the first claim,
    /// whatever chunk it is in: no chunk starves another that comes later in the order.
    fn begin(&mut self, steps: u32, most: usize, chunks: &[Column]) {
        self.now += 1;
        self.running = true;
        self.steps = steps;
        self.starts.clear();
        if !self.due.is_empty() {
            for ticks in chunks.iter().filter_map(|chunk| self.due.get(chunk)) {
                for (&due, positions) in ticks.range(..self.now) {
                    *self.starts.entry(due).or_default() += positions.len();
                }
            }
        }
        let mut left = most;
        for starts in self.starts.values_mut() {
            *starts = left.min(*starts);
            left -= *starts;
        }
        // Not counted: more may be asked for while the tick runs.
        self.starts.insert(self.now, left);
    }

    /// Takes the blocks of `chunk` due by now, in the order of their ticks and in each as
    /// they were asked for, as many as may still start; the others stay due.
    fn take_due(&mut self, chunk: Column) -> Vec<IVec3> {
        let mut out = Vec::new();
        let Some(ticks) = self.due.get_mut(&chunk) else {
            return out;
        };
        while let Some(mut tick) = ticks.first_entry()
            && let Some(starts) = self.starts.get_mut(tick.key())
            && *starts > 0
        {
            if let Some((_, pos)) = tick.get_mut().pop_first() {
                *starts -= 1;
                out.push(pos);
            }
            if tick.get().is_empty() {
                tick.remove();
            }
        }
        if ticks.is_empty() {
            self.due.remove(&chunk);
        }
        for pos in &out {
            self.waiting.remove(pos);
        }
        out
    }

    /// Marks the block at `pos` as reached; `false` when it was in this tick
    /// already.
    fn reach(&mut self, pos: IVec3) -> bool {
        let now = Some(self.now);
        self.live
            .get_mut(&pos)
            .is_some_and(|block| std::mem::replace(&mut block.reached, now) != now)
    }
}

/// How a stored command went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ran {
    /// The targets it succeeded for: what a comparator reads and what a
    /// conditional block asks for.
    pub success_count: i32,
    /// Its last message, cut to what a block keeps.
    pub last_output: Option<Output>,
}

pub(super) fn enabled(world: &World) -> bool {
    world
        .get_resource::<GameRules>()
        .is_none_or(GameRules::command_blocks_enabled)
}

/// Runs `command` for `source` ([`CommandSource::stored_command`]), a command
/// block or the minecart that carries one. Whatever source it is given, the
/// command has the rights that are left to it when it runs
/// ([`CommandSource::resumed`]) and never more than `gamedirectors`: `/op`,
/// `/deop`, `/permission`, `/stop` and everything else BDS gives a higher level
/// is refused like an operator's. Nothing runs while `commandBlocksEnabled` is
/// off. Operators are told of a success while `commandBlockOutput` is on.
pub(crate) fn run_stored(world: &mut World, source: CommandSource, command: &str) -> Ran {
    if !enabled(world) || command.trim().is_empty() {
        return Ran::default();
    }
    let mut source = source.resumed(world);
    source.permission = source.permission.min(CommandPermission::GameDirectors);
    let name = source.name.clone();
    let output = execute(world, source, command);
    commands::print_console_notes(world);
    if world
        .get_resource::<GameRules>()
        .is_none_or(GameRules::command_block_output)
    {
        tell_operators(world, &name, &output, None);
    }
    // `/say` and `/me` answer nothing when they worked.
    let success_count = if output.messages.is_empty() {
        output.success_count.max(1)
    } else {
        output.success_count
    };
    Ran {
        success_count: i32::try_from(success_count).unwrap_or(i32::MAX),
        last_output: output.messages.last().map(|message| {
            let params = message.params.iter().take(MAX_OUTPUT_PARAMS);
            (cut(&message.key), params.map(|param| cut(param)).collect())
        }),
    }
}

/// `text` up to [`MAX_OUTPUT_BYTES`].
fn cut(text: &str) -> String {
    let mut end = text.len().min(MAX_OUTPUT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Reads the command block at `pos` from its chunk unless it is known. Its
/// mode and state; `None` when there is none.
pub(super) fn load(world: &mut World, pos: IVec3) -> Option<(Mode, u32)> {
    let (OperatorBlock::Command(mode), state) = at(world, pos)? else {
        return None;
    };
    if !world
        .get_resource::<CommandBlocks>()?
        .live
        .contains_key(&pos)
    {
        let block = match block_actors::read(world, pos) {
            Some(actor) => CommandBlock::decode(mode, actor),
            None => CommandBlock::new(mode),
        };
        world
            .resource_mut::<CommandBlocks>()
            .live
            .insert(pos, block);
    }
    Some((mode, state))
}

/// Writes the known command block at `pos`, whose state is `state`, into its
/// chunk.
pub(super) fn save(world: &mut World, pos: IVec3, state: u32) -> Option<BlockEntity> {
    let conditional = conditional(world, state);
    let blocks = world.get_resource::<CommandBlocks>()?;
    let actor = blocks.live.get(&pos)?.encode(pos, conditional);
    block_actors::write(world, pos, actor)
}

fn property(world: &World, state: u32, name: &str) -> Option<StateValue> {
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    registry.get_by_runtime_id(state)?.state_value(state, name)
}

fn conditional(world: &World, state: u32) -> bool {
    property(world, state, "conditional_bit") == Some(StateValue::Byte(1))
}

/// The step the arrow of a command block points along.
fn arrow(world: &World, state: u32) -> IVec3 {
    match property(world, state, "facing_direction") {
        Some(StateValue::Int(facing)) => Face::from_facing(facing).map_or(IVec3::Y, Face::offset),
        _ => IVec3::Y,
    }
}

/// How many targets the last run of the command block at `pos` succeeded for.
pub(super) fn success_count(world: &mut World, pos: IVec3) -> Option<i32> {
    load(world, pos)?;
    let blocks = world.resource::<CommandBlocks>();
    blocks.live.get(&pos).map(|block| block.success_count)
}

/// What an operator sets in the editor, read and bounded.
pub(super) struct Edit {
    pub mode: Mode,
    pub conditional: bool,
    pub always_active: bool,
    pub command: String,
    pub name: String,
    pub track_output: bool,
    pub tick_delay: i32,
    pub execute_on_first_tick: bool,
}

/// Applies `edit` to the command block at `pos`, whose state is `state`: the
/// block takes the edit's mode, forgets its last run and starts over.
pub(super) fn edit(world: &mut World, pos: IVec3, state: u32, edit: Edit) {
    if load(world, pos).is_none() {
        return;
    }
    let Some(next) = edited_state(world, state, &edit) else {
        return;
    };
    let Some(mut block) = world.resource_mut::<CommandBlocks>().live.remove(&pos) else {
        return;
    };
    if next != state {
        blocks::write_block(world, pos, next, false);
    }
    block.auto = edit.always_active;
    block.command = edit.command;
    block.custom_name = edit.name;
    block.track_output = edit.track_output;
    block.tick_delay = edit.tick_delay;
    block.execute_on_first_tick = edit.execute_on_first_tick;
    block.condition_met = false;
    block.success_count = 0;
    block.last_output = None;
    let runs = enabled(world);
    let mut known = world.resource_mut::<CommandBlocks>();
    known.forget(pos);
    match edit.mode {
        Mode::Impulse if block.auto && runs => known.schedule(pos, block.impulse_wait()),
        Mode::Repeating if block.active() => known.schedule(pos, block.first_wait()),
        Mode::Impulse | Mode::Repeating | Mode::Chain => {}
    }
    known.live.insert(pos, block);
    if let Some(stored) = save(world, pos, next) {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
    if next != state {
        block_update::world_changed(world, pos, false);
    }
}

/// The block of the edit's mode, turned like `state`.
fn edited_state(world: &World, state: u32, edit: &Edit) -> Option<u32> {
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    let from = registry.get_by_runtime_id(state)?;
    let to = registry.require(edit.mode.block()).ok()?;
    to.with_state_value(
        to.state_like(from, state),
        "conditional_bit",
        StateValue::Byte(u8::from(edit.conditional)),
    )
}

/// Power reached (`on`) or left the command block at `pos`. The circuit also
/// says so when it first finds a block: the block's own memory decides what is
/// new, so a world that loads with its power on sets nothing off.
pub(super) fn powered(world: &mut World, pos: IVec3, on: bool) {
    let Some((mode, state)) = load(world, pos) else {
        return;
    };
    let runs = enabled(world);
    let mut known = world.resource_mut::<CommandBlocks>();
    let Some(block) = known.live.get_mut(&pos) else {
        return;
    };
    if block.powered == on {
        return;
    }
    block.powered = on;
    let wait = match mode {
        Mode::Impulse => runs.then(|| block.impulse_wait()),
        Mode::Repeating => Some(block.first_wait()),
        Mode::Chain => None,
    };
    if let Some(wait) = wait.filter(|_| on && !block.auto) {
        known.schedule(pos, wait);
    }
    save(world, pos, state);
}

/// A tick begins, before the first turn of `chunks`.
pub(super) fn begin(world: &mut World, chunks: &[Column]) {
    let steps = world
        .get_resource::<GameRules>()
        .map_or(0, GameRules::max_command_chain_length);
    let Some(mut known) = world.get_resource_mut::<CommandBlocks>() else {
        return;
    };
    known.begin(steps, MAX_STARTS, chunks);
    if known.now.is_multiple_of(EVICT_TICKS) {
        evict_unloaded(world);
    }
}

/// Runs the blocks of `chunk` due this tick. While `commandBlocksEnabled` is off they
/// wait.
///
/// A command may do anything a tick has to stand: change or replace the blocks that are
/// still to run, move, kill or kick players, let a chunk go. Every block is looked for
/// again when its turn comes.
pub(super) fn tick_chunk(world: &mut World, chunk: Column) {
    let waits = world
        .get_resource::<CommandBlocks>()
        .is_some_and(|known| known.due.contains_key(&chunk));
    if !waits || !enabled(world) {
        return;
    }
    let due = world.resource_mut::<CommandBlocks>().take_due(chunk);
    for pos in due {
        let mut steps = world.resource::<CommandBlocks>().steps;
        run_from(world, pos, &mut steps);
        world.resource_mut::<CommandBlocks>().steps = steps;
    }
}

/// The tick is over: what is asked for from here on counts from the next.
pub(super) fn end(world: &mut World) {
    world.resource_mut::<CommandBlocks>().running = false;
}

fn evict_unloaded(world: &mut World) {
    let known = world.resource::<CommandBlocks>();
    let gone: Vec<IVec3> = known
        .live
        .keys()
        .chain(known.waiting.keys())
        .copied()
        .filter(|&pos| block_actors::chunk_entity(world, pos).is_none())
        .collect();
    let mut known = world.resource_mut::<CommandBlocks>();
    for pos in gone {
        known.forget(pos);
    }
}

/// Runs the block at `head`, which is due, then the chain it points at, taking
/// a step from `steps` for every chain block reached.
fn run_from(world: &mut World, head: IVec3, steps: &mut u32) {
    let Some((mode, state)) = load(world, head) else {
        return;
    };
    let mut known = world.resource_mut::<CommandBlocks>();
    if mode == Mode::Repeating {
        let period = known.live.get(&head).filter(|block| block.active());
        let Some(period) = period.map(CommandBlock::period) else {
            return;
        };
        known.schedule(head, period);
    }
    if !known.reach(head) {
        return;
    }
    // The arrow is read before the command runs, which may replace its block.
    let mut next = head + arrow(world, state);
    run_block(world, head, state);
    while *steps > 0 {
        let at = next;
        let Some((Mode::Chain, state)) = load(world, at) else {
            return;
        };
        let mut known = world.resource_mut::<CommandBlocks>();
        if !known.reach(at) {
            return;
        }
        *steps -= 1;
        let Some((active, delay)) = known
            .live
            .get(&at)
            .map(|block| (block.active(), block.delay()))
        else {
            return;
        };
        if active && delay > 0 {
            known.schedule(at, delay);
            return;
        }
        next = at + arrow(world, state);
        if active {
            run_block(world, at, state);
        }
    }
}

/// Runs the command of the known block at `pos` if its condition holds, and
/// keeps how it went.
fn run_block(world: &mut World, pos: IVec3, state: u32) {
    let met = !conditional(world, state) || {
        let behind = pos - arrow(world, state);
        success_count(world, behind).is_some_and(|count| count > 0)
    };
    let Some(block) = world.resource::<CommandBlocks>().live.get(&pos) else {
        return;
    };
    let before = kept(block);
    let ran = if met {
        let source = CommandSource::stored_command(
            world,
            SourceKind::CommandBlock,
            pos.as_dvec3() + DVec3::splat(0.5),
            block.name().to_owned(),
        );
        let command = block.command.clone();
        run_stored(world, source, &command)
    } else {
        Ran::default()
    };
    // The command may have replaced the block it came from.
    if !matches!(at(world, pos), Some((_, now)) if now == state) {
        return;
    }
    let level_tick = world
        .get_resource::<TickCounter>()
        .map_or(0, TickCounter::get);
    let mut known = world.resource_mut::<CommandBlocks>();
    let Some(block) = known.live.get_mut(&pos) else {
        return;
    };
    block.condition_met = met;
    block.success_count = ran.success_count;
    block.last_execution = i64::try_from(level_tick).unwrap_or(i64::MAX);
    if met && block.track_output {
        block.last_output = ran.last_output;
    }
    if kept(block) != before {
        save(world, pos, state);
    }
}

/// What of a block's last run is saved when it changes.
fn kept(block: &CommandBlock) -> (bool, i32, Option<Output>) {
    (
        block.condition_met,
        block.success_count,
        block.last_output.clone(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blocks over a tick's budget are carried over, run before those due
    /// later, and none is lost or doubled.
    #[test]
    fn blocks_over_the_budget_run_first_in_the_next_tick() {
        let at = |x| IVec3::new(x, 0, 0);
        let mut blocks = CommandBlocks::default();
        for x in 0..5 {
            blocks.schedule(at(x), 0);
        }
        blocks.schedule(at(5), 1);
        let (chunk, next) = ((0, 0), (1, 0));
        blocks.schedule(at(16), 0);
        // Overdue where nothing ticks: it takes nothing from the others.
        let away = IVec3::new(160, 0, 0);
        blocks.schedule(away, 0);
        let begin = |blocks: &mut CommandBlocks| blocks.begin(0, 3, &[chunk, next]);
        begin(&mut blocks);
        assert_eq!(blocks.take_due(chunk), [at(0), at(1), at(2)]);
        // Nothing is left for another chunk in this tick.
        assert!(blocks.take_due(next).is_empty());
        // Repeating ones come after what still waits, in later chunks too.
        blocks.schedule(at(0), 1);
        begin(&mut blocks);
        assert_eq!(blocks.take_due(chunk), [at(3), at(4)]);
        assert_eq!(blocks.take_due(next), [at(16)]);
        begin(&mut blocks);
        // In one tick, who was asked for first.
        assert_eq!(blocks.take_due(chunk), [at(5), at(0)]);
        assert!(blocks.take_due(next).is_empty());
        blocks.cancel(away);
        assert!(blocks.due.is_empty() && blocks.waiting.is_empty());
    }
}
