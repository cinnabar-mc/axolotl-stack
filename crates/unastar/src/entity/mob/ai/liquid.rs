//! The goals of a mob at home in a liquid (the strider).
//!
//! - `minecraft:behavior.rise_to_liquid_level`: in a liquid the feet go to
//!   [`AFLOAT_DEPTH`] below its surface, by the authored step a tick less a
//!   fall's drag, without gravity (BDS 1.26.71,
//!   `mob/testdata/bds-1.26.71-nether.json`). At that depth lava carries a mob whose navigation
//!   walks in it (`systems::physics::contact`): its paths cross the surface
//!   as they cross ground, and it steps up to the shore.
//! - `minecraft:behavior.move_to_liquid`: out of its liquid a mob looks at the
//!   authored number of blocks a tick, the nearest columns first, and walks
//!   to the first surface it finds a way to. The strider's never starts
//!   ([`GoalContext::go_to_liquid_can_start`]).
//!
//! Provisional: the order of the search and the wait after a lake without a
//! way to it.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::goals::{Goal, GoalContext};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::{MoveToLiquidGoal, RiseToLiquidLevelGoal};
use crate::entity::mob::constants::AFLOAT_DEPTH;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::contact::surface_above;
use crate::registry::block::LiquidKind;

/// Ticks until the next path to a liquid after one that was not found.
const RETRY_TICKS: u64 = 20;
/// The share of the authored step it moves by (BDS 1.26.71: 0.0098 a tick for
/// 0.01), the drag of every fall.
const STEP_SHARE: f64 = 0.98;
/// The feet are where they belong when they are this close.
const LEVEL: f64 = 1.0e-6;

/// Runtime state of `behavior.move_to_liquid`.
#[derive(Debug, Default)]
pub struct LiquidState {
    search: Search,
    /// No path before this tick.
    next_path: u64,
    /// The surface it walks to, at the middle of its block.
    target: Option<DVec3>,
}

/// A search around a mob, in rings of columns from its own outwards; each
/// column from the mob's height to ever farther below and above it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Search {
    ring: i32,
    step: i32,
}

impl Search {
    /// The next block to look at, from the mob's; `None` once at the end, and
    /// from the start again after that.
    fn advance(&mut self, range: i32, height: i32) -> Option<IVec3> {
        let layers = 2 * height + 1;
        if self.step >= (8 * self.ring).max(1) * layers {
            self.skip_ring();
        }
        if self.ring > range {
            *self = Self::default();
            return None;
        }
        let (column, layer) = (self.step / layers, self.step % layers);
        self.step += 1;
        let ring = self.ring;
        let (x, z) = match (ring, column / (2 * ring).max(1)) {
            (0, _) => (0, 0),
            (_, 0) => (column - ring, -ring),
            (_, 1) => (ring, column % (2 * ring) - ring),
            (_, 2) => (ring - column % (2 * ring), ring),
            _ => (-ring, ring - column % (2 * ring)),
        };
        let y = if layer % 2 == 1 {
            -(layer + 1) / 2
        } else {
            layer / 2
        };
        Some(IVec3::new(x, y, z))
    }

    fn skip_ring(&mut self) {
        self.ring += 1;
        self.step = 0;
    }
}

/// The goals of this module that `entity` has.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let authored = [
        (
            Goal::RiseToLiquidLevel,
            entity
                .get::<RiseToLiquidLevelGoal>()
                .map(|goal| (goal.priority, goal.controls)),
        ),
        (
            Goal::MoveToLiquid,
            entity
                .get::<MoveToLiquidGoal>()
                .map(|goal| (goal.base.priority, goal.controls)),
        ),
    ];
    out.extend(authored.into_iter().filter_map(|(goal, authored)| {
        let (priority, controls) = authored?;
        Some(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Normal,
            priority,
            controls,
        })
    }));
}

impl GoalContext<'_> {
    /// How far the feet are below (above when negative) where
    /// `behavior.rise_to_liquid_level` keeps them; `None` out of a liquid and
    /// in one that is too shallow.
    fn below_level(&self, goal: &RiseToLiquidLevelGoal) -> Option<f64> {
        let feet = self.body.feet;
        let surface = surface_above(self.world, feet.floor().as_ivec3())?;
        Some(surface.feet(goal.depth.max(AFLOAT_DEPTH))? - feet.y)
    }

    pub(super) fn rise_can_run(&self) -> bool {
        self.config::<RiseToLiquidLevelGoal>()
            .is_some_and(|goal| self.below_level(goal).is_some())
    }

    pub(super) fn rise_tick(&mut self) {
        let Some(goal) = self.config::<RiseToLiquidLevelGoal>() else {
            return;
        };
        self.effects.float = self
            .below_level(goal)
            .filter(|gap| gap.abs() > LEVEL)
            .map(|gap| gap.clamp(-goal.sink * STEP_SHARE, goal.rise * STEP_SHARE));
    }

    /// Whether the feet are in `wanted` (`None`: any liquid).
    fn feet_in(&self, wanted: Option<LiquidKind>) -> bool {
        let world = self.world;
        world
            .block_at(self.body.feet.floor().as_ivec3())
            .and_then(|state| world.registry().liquid_state(state))
            .is_some_and(|liquid| wanted.is_none_or(|wanted| liquid.kind == wanted))
    }

    pub(super) fn go_to_liquid_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<MoveToLiquidGoal>() else {
            return false;
        };
        // The one vanilla mob with the goal is the strider, for lava, and BDS
        // 1.26.71's never went: in 33 runs of 500 to 900 ticks with lava 1 to 18
        // blocks away, level with the ground, below it and in a pool, no strider
        // took a step at the goal's speed; they got to the lava by strolling
        // (`docs/quirks/bds.md`).
        if goal.liquid == Some(LiquidKind::Lava) {
            return false;
        }
        if self.tick < self.states.liquid.next_path || self.feet_in(goal.liquid) {
            return false;
        }
        let origin = self.body.feet.floor().as_ivec3();
        for _ in 0..goal.looks {
            let Some(offset) = self.states.liquid.search.advance(goal.range, goal.height) else {
                return false;
            };
            let cell = origin + offset;
            let open = surface_above(self.world, cell).is_some_and(|surface| {
                surface.cell == cell && goal.liquid.is_none_or(|wanted| surface.kind == wanted)
            });
            if !open {
                continue;
            }
            let target = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
            if self.path_toward(target) {
                self.states.liquid.search = Search::default();
                self.states.liquid.target = Some(target);
                return true;
            }
            // The rest of a lake is no easier to get to: look farther away.
            self.states.liquid.search.skip_ring();
            self.states.liquid.next_path = self.tick + RETRY_TICKS;
            return false;
        }
        false
    }

    pub(super) fn go_to_liquid_start(&mut self) {
        let speed = self
            .config::<MoveToLiquidGoal>()
            .map_or(1.0, |goal| goal.base.speed_multiplier);
        self.follow_staged(speed);
    }

    pub(super) fn go_to_liquid_can_continue(&self) -> bool {
        let (Some(goal), Some(target)) =
            (self.config::<MoveToLiquidGoal>(), self.states.liquid.target)
        else {
            return false;
        };
        let across = (target - self.body.feet).with_y(0.0).length();
        !(self.nav.is_done() || self.feet_in(goal.liquid) && across <= goal.goal_radius)
    }

    pub(super) fn go_to_liquid_stop(&mut self) {
        self.states.liquid.target = None;
        self.nav.stop(self.movement);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// Every block of the box once, no ring before a nearer one, then the end
    /// and the same again.
    #[test]
    fn a_search_looks_at_every_block_of_its_box_once_nearest_first() {
        for (range, height) in [(0, 0), (1, 0), (3, 2), (16, 10)] {
            let mut search = Search::default();
            for _ in 0..2 {
                let mut seen = HashSet::new();
                let mut ring = 0;
                while let Some(at) = search.advance(range, height) {
                    let distance = at.x.abs().max(at.z.abs());
                    assert!(distance >= ring && distance <= range, "{at}");
                    ring = distance;
                    assert!(at.y.abs() <= height, "{at}");
                    assert!(seen.insert(at), "{at} twice");
                }
                let side = 2 * range + 1;
                assert_eq!(seen.len() as i32, side * side * (2 * height + 1));
            }
        }
    }
}
