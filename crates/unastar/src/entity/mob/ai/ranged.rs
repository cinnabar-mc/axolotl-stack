//! `minecraft:behavior.ranged_attack`: hold position in range of the target
//! and shoot it on a reload timer.
//!
//! The goal runs while the mob has a target and a `minecraft:shooter`. It
//! sets `FACING_TARGET_TO_RANGE_ATTACK` while it runs (BDS 1.26.51 sets the
//! flag in the batch of the `TARGET` actor data and clears it with the
//! target). Each tick it looks at the target and counts how long it has
//! seen it; once the target is in range and seen for `target_in_sight_time`
//! it stops walking, else it walks toward it. The reload is the authored
//! interval (scaled between its bounds by the target's distance over the
//! range) plus [`RANGED_RELOAD_EXTRA_TICKS`]; the first shot waits one tick
//! more, or [`LOADED_CROSSBOW_FEWER_TICKS`] less with a crossbow that was just
//! loaded. When the timer runs out the mob shoots if it sees the target in
//! range, else it restarts the reload. The shot itself is made after the
//! mob's tick (`mob::combat::ranged`).
//!
//! A goal with a charged attack ([`ChargedAttack`]: the blaze, the ghast)
//! has no reload. Its charge grows by one on each tick the target is seen in
//! range and falls by one on any other, not below nothing; from `shown_ticks`
//! on the mob is `CHARGED`, until two ticks before its burst. That comes a
//! tick past `full_ticks`, one shot every `shot_interval_ticks`, and the
//! charge starts again from minus `full_ticks`. A shot whose target hid is
//! lost. A mob that flies by the float control holds no position: it
//! keeps wandering and only turns to the target.

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::mob::components::{
    ChargeHeldItemGoal, ChargedAttack, FloatNavigation, RangedAttackGoal, ShooterConfig,
};
use crate::entity::mob::constants::{LOADED_CROSSBOW_FEWER_TICKS, RANGED_RELOAD_EXTRA_TICKS};
use crate::entity::mob::life::shulker::Shell;

/// Runtime state of the ranged goal.
#[derive(Debug, Default)]
pub struct RangedState {
    /// Ticks until the next shot; `None` until the first tick of a run.
    cooldown: Option<i32>,
    /// Consecutive ticks the target has been in sight.
    seen_ticks: i32,
    burst: BurstState,
}

/// Where a charged attack stands.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BurstState {
    /// `None` before the first tick, which has the charge at nothing.
    charge: Option<i32>,
    /// Shots left of the burst being fired.
    shots_left: i32,
    /// Ticks until the next of them.
    wait: i32,
    /// The mob shows its charge.
    shown: bool,
}

/// What one tick of a charged attack does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BurstStep {
    pub shoot: bool,
    /// The charge starts (`true`) or stops being shown.
    pub shown: Option<bool>,
}

impl BurstState {
    /// One tick, with the target seen in range (`ready`) or not.
    pub fn step(&mut self, attack: &ChargedAttack, ready: bool) -> BurstStep {
        let mut charge = self.charge.map_or(0, |charge| match (ready, charge) {
            _ if self.shots_left > 0 => charge,
            (false, 1..) => charge - 1,
            (false, 0) => 0,
            // It rests after a burst whether it sees the target or not.
            _ => charge + 1,
        });
        if self.shots_left > 0 {
            self.wait -= 1;
        } else if charge > attack.full_ticks {
            self.shots_left = attack.shots;
            self.wait = 0;
        }
        let due = self.shots_left > 0 && self.wait <= 0;
        if due {
            self.shots_left -= 1;
            self.wait = attack.shot_interval_ticks;
            if self.shots_left == 0 {
                charge = -attack.full_ticks;
            }
        }
        self.charge = Some(charge);
        let shown =
            self.shots_left == 0 && (attack.shown_ticks..attack.full_ticks - 1).contains(&charge);
        let changed = shown != self.shown;
        self.shown = shown;
        BurstStep {
            shoot: due && ready,
            shown: changed.then_some(shown),
        }
    }
}

impl GoalContext<'_> {
    fn ranged_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    pub(super) fn ranged_can_start(&mut self) -> bool {
        self.config::<RangedAttackGoal>().is_some()
            && self.config::<ShooterConfig>().is_some()
            && self.weapon_ready()
            && self.ranged_target().is_some()
    }

    pub(super) fn ranged_start(&mut self) {
        self.states.ranged = RangedState::default();
        self.effects.ranged_facing = Some(true);
    }

    pub(super) fn ranged_stop(&mut self) {
        if std::mem::take(&mut self.states.ranged).burst.shown {
            self.effects.charged = Some(false);
        }
        self.effects.ranged_facing = Some(false);
        self.nav.stop(self.movement);
    }

    /// Reload ticks at `distance` from the target.
    fn ranged_reload(goal: &RangedAttackGoal, distance: f64) -> i32 {
        let range = f64::from(goal.range_max);
        let t = if range > 0.0 { distance / range } else { 0.0 };
        let min = f64::from(goal.interval_min_ticks);
        let max = f64::from(goal.interval_max_ticks);
        (min + t * (max - min)).floor() as i32 + RANGED_RELOAD_EXTRA_TICKS
    }

    pub(super) fn ranged_tick(&mut self) {
        let Some(goal) = self.config::<RangedAttackGoal>() else {
            return;
        };
        // A witch's reload waits while it drinks (`super::potion`).
        if self.states.potion.drinking() && self.config::<ShooterConfig>().is_some_and(|s| s.magic)
        {
            return;
        }
        let Some(target) = self.ranged_target() else {
            return;
        };
        let distance = self.body.feet.distance(target_feet(&target));
        let seen = self.sees(&target);
        let ranged = &mut self.states.ranged;
        ranged.seen_ticks = if seen { ranged.seen_ticks + 1 } else { 0 };
        let in_range =
            distance <= f64::from(goal.range_max) && distance >= f64::from(goal.range_min);
        // A float flyer never paths; its flight turns to the look target. A
        // shulker stays where it is.
        let walks = self.config::<FloatNavigation>().is_none() && self.config::<Shell>().is_none();
        if in_range && self.states.ranged.seen_ticks >= goal.sight_ticks {
            self.nav.stop(self.movement);
        } else if walks && self.nav.is_done() && self.path_toward(target_feet(&target)) {
            self.follow_staged(goal.speed_multiplier);
        }
        self.look.look_at(target.eye, goal.y_max_head_rotation);
        if let Some(attack) = &goal.charged {
            let step = self.states.ranged.burst.step(attack, seen && in_range);
            if step.shoot {
                self.effects.shoot = Some(target.entity);
            }
            self.effects.charged = step.shown.or(self.effects.charged);
            return;
        }
        let reload = Self::ranged_reload(goal, distance);
        let first = if self.config::<ChargeHeldItemGoal>().is_some() {
            reload - LOADED_CROSSBOW_FEWER_TICKS
        } else {
            reload + 1
        };
        let ranged = &mut self.states.ranged;
        let Some(cooldown) = ranged.cooldown else {
            ranged.cooldown = Some(first);
            return;
        };
        let cooldown = cooldown - 1;
        if cooldown > 0 {
            ranged.cooldown = Some(cooldown);
            return;
        }
        if seen && in_range {
            ranged.cooldown = Some(reload);
            self.effects.shoot = Some(target.entity);
        } else {
            ranged.cooldown = Some(reload);
        }
    }
}

/// The bottom centre of the target's box (a player's position is its eye).
pub(crate) fn target_feet(target: &Candidate) -> glam::DVec3 {
    glam::DVec3::new(
        (target.aabb.min.x + target.aabb.max.x) / 2.0,
        target.aabb.min.y,
        (target.aabb.min.z + target.aabb.max.z) / 2.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ticks a charged attack shoots on, and the ticks its charge starts
    /// and stops showing, over `ticks` ticks; `ready` says on which the
    /// target is seen in range.
    fn run(
        attack: ChargedAttack,
        ticks: i32,
        ready: impl Fn(i32) -> bool,
    ) -> (Vec<i32>, Vec<(i32, bool)>) {
        let mut state = BurstState::default();
        let (mut shots, mut shown) = (Vec::new(), Vec::new());
        for tick in 1..=ticks {
            let step = state.step(&attack, ready(tick));
            if step.shoot {
                shots.push(tick);
            }
            shown.extend(step.shown.map(|on| (tick, on)));
        }
        (shots, shown)
    }

    const BLAZE: ChargedAttack = ChargedAttack {
        shown_ticks: 0,
        full_ticks: 80,
        shots: 3,
        shot_interval_ticks: 6,
    };

    #[test]
    fn a_full_charge_fires_its_burst_and_starts_over() {
        // BDS's shot 81, 87 and 93 ticks after their charge showed first, and
        // again 161 after the last of them; the ghast 41 and then every 81.
        let (shots, shown) = run(BLAZE, 260, |_| true);
        assert_eq!(shots, [82, 88, 94, 255]);
        assert_eq!(shown, [(1, true), (80, false), (174, true), (253, false)]);
        let ghast = ChargedAttack {
            shown_ticks: 20,
            full_ticks: 40,
            shots: 1,
            shot_interval_ticks: 1,
        };
        let (shots, shown) = run(ghast, 210, |_| true);
        assert_eq!(shots, [42, 123, 204]);
        assert_eq!(
            shown[..4],
            [(21, true), (40, false), (102, true), (121, false)]
        );
    }

    #[test]
    fn a_hidden_target_drains_the_charge_and_loses_shots() {
        // Out of sight on ticks 61 to 80: 59 up, 20 down, 42 up again.
        let (shots, _) = run(BLAZE, 130, |tick| !(61..=80).contains(&tick));
        assert_eq!(shots.first(), Some(&122));
        // The second shot of the burst has no target to fly at.
        let (shots, _) = run(BLAZE, 100, |tick| tick != 88);
        assert_eq!(shots, [82, 94]);
        // Never seen, never charged.
        assert_eq!(run(BLAZE, 400, |_| false), (vec![], vec![]));
    }
}
