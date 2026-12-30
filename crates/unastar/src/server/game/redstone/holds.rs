//! Whether a command or structure block has really lost its power.
//!
//! These blocks act when power comes, and remember it across a restart. A
//! circuit can reach into a chunk that is not loaded, where its source cannot
//! be seen: taken for "no power", that would run the block again when the
//! chunk comes back. So a loss is held back while a known part of the block's
//! circuit is not loaded and, once all of it is there, for the time its
//! repeaters and torches can need to carry the power through again.
//!
//! A block that got no power yet since the server started may be saved as
//! powered by a source nobody has seen. Until its first power any border of the
//! loaded world its circuit comes near counts as a missing part. Later it does
//! not: a circuit at the edge of a lone ticking area works like any other.
//!
//! Since then a part that reads a chunk that is not loaded keeps its state
//! ([`super::power::cut_off`]) and what is unloaded is no known part any more, so
//! such a loss hardly comes up; the hold is left for what that rule does not see.
//!
//! What BDS does with such a circuit is not measured.

use std::collections::HashSet;

use glam::IVec3;

use super::kinds::{FACES, Kind, Table};
use super::{Circuit, Redstone};

/// Ticks between two looks whether the missing chunks are back.
const LOOK_TICKS: u64 = 20;
/// The most ticks one component holds a signal back: a repeater at its longest
/// setting, and the update that sees it.
const DELAY_TICKS: u64 = 10;

/// Why a loss of power is not told yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hold {
    /// Part of the circuit is not loaded; the tick to look again.
    Open(u64),
    /// All of it is loaded; the tick by which the power would be back.
    Settling(u64),
    /// Another block was put here: the next look is told as it is.
    Told,
}

/// The components with a missing part and everything connected to them, each
/// worked out once an update when it is asked for.
#[derive(Debug, Default)]
pub(super) struct Open {
    /// A known component beside them is not loaded.
    known: Option<HashSet<IVec3>>,
    /// Something beside them is not loaded.
    border: Option<HashSet<IVec3>>,
}

impl Redstone {
    /// Another block (or its actor) was put at `pos`: forget whether it was
    /// powered and look at it again.
    pub(crate) fn look_again(&mut self, pos: IVec3) {
        self.powered.remove(&pos);
        self.lit.remove(&pos);
        self.held.insert(pos, Hold::Told);
        self.frontier.push(pos);
        self.components.stir(pos);
    }

    /// Whether the block at `pos`, which gets no power now, may only have lost
    /// sight of it.
    pub(super) fn holds(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        open: &mut Open,
    ) -> bool {
        let held = self.held.get(&pos).copied();
        match held {
            Some(Hold::Told) => return false,
            Some(Hold::Open(until) | Hold::Settling(until)) if self.now < until => return true,
            _ => {}
        }
        let lit = self.lit.contains(&pos);
        let open = if lit {
            &mut open.known
        } else {
            &mut open.border
        };
        let open = open.get_or_insert_with(|| {
            let edge = |at: &IVec3| {
                world.block_at(*at).is_some()
                    && beside_unloaded(world, *at)
                    && (!lit || self.beside_missing(world, table, *at))
            };
            let edges = self.components.iter().filter(edge).collect();
            self.connected(world, table, edges)
        });
        let hold = if open.contains(&pos) {
            Hold::Open(self.now + LOOK_TICKS)
        } else if matches!(held, Some(Hold::Open(_))) {
            // What was not loaded may hold parts the circuit does not know.
            let circuit = self.connected(world, table, vec![pos]);
            let delays = circuit.iter().filter(|at| {
                let state = world.block_at(**at);
                state.is_some_and(|state| {
                    matches!(
                        table.get(state).kind,
                        Kind::Repeater { .. }
                            | Kind::Comparator { .. }
                            | Kind::Torch { .. }
                            | Kind::Observer { .. }
                    )
                })
            });
            let delays = delays.count() as u64;
            self.frontier.extend(circuit);
            Hold::Settling(self.now + DELAY_TICKS * (delays + 2))
        } else {
            return false;
        };
        self.held.insert(pos, hold);
        true
    }

    /// Whether a known component one of [`Redstone::discover`]'s steps from the
    /// one at `from` is not loaded.
    fn beside_missing(&self, world: &(impl Circuit + ?Sized), table: &Table, from: IVec3) -> bool {
        let missing = |at: IVec3| self.components.contains(at) && world.block_at(at).is_none();
        let steps = (-1..=1)
            .flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| IVec3::new(x, y, z))));
        steps.map(|step| from + step).any(|at| {
            // A block that is not loaded may have carried the power.
            let carries = world
                .block_at(at)
                .is_none_or(|state| table.get(state).conductor);
            missing(at) || carries && FACES.iter().any(|face| missing(at + face.offset()))
        })
    }

    /// The known, loaded components connected to those in `from`, themselves
    /// included: the steps [`Redstone::discover`] takes.
    fn connected(
        &self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        mut from: Vec<IVec3>,
    ) -> HashSet<IVec3> {
        let mut seen: HashSet<IVec3> = from.iter().copied().collect();
        while let Some(pos) = from.pop() {
            let mut reach = |at: IVec3| {
                if self.components.contains(at) && seen.insert(at) {
                    from.push(at);
                }
            };
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let at = pos + IVec3::new(dx, dy, dz);
                        let Some(state) = world.block_at(at) else {
                            continue;
                        };
                        let facts = table.get(state);
                        if facts.kind != Kind::None {
                            reach(at);
                        } else if facts.conductor {
                            for face in FACES {
                                reach(at + face.offset());
                            }
                        }
                    }
                }
            }
        }
        seen
    }
}

/// Whether a column a component at `at` can get power from, through one block
/// at most, is not loaded.
fn beside_unloaded(world: &(impl Circuit + ?Sized), at: IVec3) -> bool {
    [
        (2, 0),
        (-2, 0),
        (0, 2),
        (0, -2),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
    ]
    .into_iter()
    .any(|(x, z)| world.block_at(at + IVec3::new(x, 0, z)).is_none())
}
