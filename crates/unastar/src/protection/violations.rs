//! What clients did that only a modified one does, for `on_violation`.
//!
//! The answer to a violation is given where it happens and is always the same:
//! the right result. Here it is only counted ([`report`]; movement and breaking have
//! ways of their own, which leave out what [`super::settling`] says is not the
//! client's doing), and once a tick [`settle_violations`] logs it and kicks who went on
//! for too long. With `on_violation = "correct"`, the default, nothing is counted.

use std::time::Duration;

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;
use glam::DVec3;
use jolyne::valentine::types::{DisconnectPacketMessages, EnumsConnectionDisconnectFailReason};
use tracing::warn;

use super::register::{Exploit, Tolerance};
use super::settling::{Moment, Pace, Settling};
use super::{OnViolation, Protection};
use crate::command::exec::{Kicked, kick_player};
use crate::ecs::resources::RealTime;
use crate::entity::components::PlayerName;
use crate::server::game::ServerConfigResource;

/// A player's violations are logged at most once in so long, for each entry.
const LOG_EVERY: Duration = Duration::from_secs(5);

/// What a player did, by entry of the register (at most one line for each), and
/// what decides whether that is its own doing.
#[derive(Component, Debug, Clone, Default)]
pub struct Violations {
    strikes: Vec<Strikes>,
    settling: Settling,
    pace: Pace,
}

/// The violations of one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Strikes {
    exploit: Exploit,
    /// Since the last tick's end.
    new: u32,
    /// Not forgiven yet, as of `at` (real time).
    standing: u32,
    at: Duration,
    /// When the last line was logged, and how many came since.
    logged: Option<Duration>,
    unlogged: u32,
}

impl Strikes {
    /// Takes in the new ones at `now`: whether that is more than
    /// `tolerance` bears.
    fn settle(&mut self, now: Duration, tolerance: Tolerance) -> bool {
        if self.standing == 0 {
            // The time to the first forgiven one runs from the first.
            self.at = now;
        }
        let passed = now.saturating_sub(self.at).as_millis();
        let forgiven = passed / u128::from(tolerance.forgiven_every);
        let forgiven = u32::try_from(forgiven).unwrap_or(u32::MAX);
        self.at += Duration::from_millis(tolerance.forgiven_every.into()) * forgiven;
        self.standing = self
            .standing
            .saturating_sub(forgiven)
            .saturating_add(self.new);
        self.unlogged = self.unlogged.saturating_add(self.new);
        self.new = 0;
        self.standing > tolerance.strikes
    }

    /// How many to log at `now`; `None` while the last line is recent.
    fn take_unlogged(&mut self, now: Duration) -> Option<u32> {
        if self
            .logged
            .is_some_and(|last| now.saturating_sub(last) < LOG_EVERY)
        {
            return None;
        }
        self.logged = Some(now);
        Some(std::mem::take(&mut self.unlogged))
    }
}

impl Violations {
    fn add(&mut self, exploit: Exploit) {
        match self.strikes.iter_mut().find(|line| line.exploit == exploit) {
            Some(line) => line.new = line.new.saturating_add(1),
            None => self.strikes.push(Strikes {
                exploit,
                new: 1,
                standing: 0,
                at: Duration::ZERO,
                logged: None,
                unlogged: 0,
            }),
        }
    }
}

/// `player` tried `exploit` and got the right result instead.
pub fn report(world: &mut World, player: Entity, exploit: Exploit) {
    if Protection::of(world).watches(exploit)
        && let Some(mut violations) = world.get_mut::<Violations>(player)
    {
        violations.add(exploit);
    }
}

/// [`report`]s one of `player`'s inputs that the per-tick budget of breaking had
/// no room for, unless real time had: a server that skips ticks refuses honest
/// inputs too.
pub fn report_fast_breaking(world: &mut World, player: Entity) {
    if Protection::of(world).watches(Exploit::FastBreaking)
        && let Some(mut violations) = world.get_mut::<Violations>(player)
        && violations.pace.take_excess()
    {
        violations.add(Exploit::FastBreaking);
    }
}

/// The register and the counting, for the movement system.
#[derive(SystemParam)]
pub struct Guard<'w, 's> {
    config: Option<Res<'w, ServerConfigResource>>,
    violations: Query<'w, 's, &'static mut Violations>,
    time: Option<Res<'w, RealTime>>,
}

impl Guard<'_, '_> {
    fn protection(&self) -> Protection {
        self.config
            .as_ref()
            .map(|config| config.0.protection)
            .unwrap_or_default()
    }

    /// [`Protection::allows`].
    pub fn allows(&self, exploit: Exploit) -> bool {
        self.protection().allows(exploit)
    }

    /// Whether anything is counted, so that [`Self::before_input`] is needed.
    pub fn counts(&self) -> bool {
        self.protection().on_violation != OnViolation::Correct
    }

    fn now(&self) -> Duration {
        self.time.as_ref().map_or(Duration::ZERO, |time| time.now())
    }

    /// `player`'s next input is about to be judged.
    pub fn before_input(&mut self, player: Entity, moment: Moment, round_trip: Option<Duration>) {
        let now = self.now();
        if let Ok(mut violations) = self.violations.get_mut(player) {
            violations.pace.input(now);
            violations.settling.before(now, moment, round_trip);
        }
    }

    /// It was judged and left the player at `eye`.
    pub fn after_input(&mut self, player: Entity, eye: DVec3) {
        if let Ok(mut violations) = self.violations.get_mut(player) {
            violations.settling.after(eye);
        }
    }

    /// `player` reported a false position. While its client settles after
    /// something the server did, that is no violation.
    pub fn report_false_position(&mut self, player: Entity) {
        let now = self.now();
        if self.protection().watches(Exploit::FalsePosition)
            && let Ok(mut violations) = self.violations.get_mut(player)
            && violations.settling.is_over(now)
        {
            violations.add(Exploit::FalsePosition);
        }
    }
}

/// The players whose violations are settled.
type Watched = QueryState<(Entity, &'static PlayerName, &'static mut Violations), Without<Kicked>>;

/// Exclusive system at the end of a tick: logs what was reported in it, and
/// with `on_violation = "kick"` kicks who has more standing than the entry's
/// [`Tolerance`] bears.
pub fn settle_violations(world: &mut World, watched: &mut Watched) {
    let on_violation = Protection::of(world).on_violation;
    if on_violation == OnViolation::Correct {
        return;
    }
    let now = world.resource::<RealTime>().now();
    let mut over = Vec::new();
    for (player, name, mut violations) in watched.iter_mut(world) {
        for strikes in violations.strikes.iter_mut().filter(|line| line.new > 0) {
            let entry = strikes.exploit.entry();
            let Some(tolerance) = entry.tolerance else {
                continue;
            };
            let too_many = strikes.settle(now, tolerance);
            if let Some(count) = strikes.take_unlogged(now) {
                warn!(
                    player = %name.0,
                    violation = entry.name,
                    count,
                    standing = strikes.standing,
                    "A client did what an unmodified one does not"
                );
            }
            if too_many && on_violation == OnViolation::Kick {
                over.push((player, entry.name));
            }
        }
    }
    for (player, violation) in over {
        if world.get::<Kicked>(player).is_some() {
            continue;
        }
        let name = world.get::<PlayerName>(player).map(|name| name.0.as_str());
        warn!(player = name, violation, "Kicked by the protection");
        kick_player(
            world,
            player,
            EnumsConnectionDisconnectFailReason::Kicked,
            DisconnectPacketMessages {
                // Not which check it was: that only helps to get around it.
                message: "Your client does things an unmodified one does not.".into(),
                filtered_message: "".into(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: Tolerance = Tolerance {
        strikes: 10,
        forgiven_every: 1000,
    };
    const EVERY: Duration = Duration::from_millis(1000);
    const TICK: Duration = Duration::from_millis(50);

    fn strikes() -> Strikes {
        let mut violations = Violations::default();
        violations.add(Exploit::FalsePosition);
        Strikes {
            new: 0,
            ..violations.strikes[0]
        }
    }

    /// The tolerance is borne at once and for a whole interval, whenever the
    /// first strike comes; one more is not.
    #[test]
    fn forgiving_starts_with_the_first_strike() {
        for start in [Duration::ZERO, 7 * TICK, 1234 * TICK] {
            let mut strikes = strikes();
            let mut settle = |now, new| {
                strikes.new = new;
                strikes.settle(now, TOLERANCE)
            };
            assert!(!settle(start, TOLERANCE.strikes));
            assert!(settle(start + EVERY - TICK, 1), "from {start:?}");
            assert!(!settle(start + EVERY, 0), "from {start:?}");
        }
    }

    /// A client that does it now and then is never over, however long it
    /// plays; one twice as fast as it is forgiven is, in the end.
    #[test]
    fn strikes_are_forgiven_with_time() {
        let after = |every: Duration| {
            let mut strikes = strikes();
            (0..5_000u32).any(|count| {
                strikes.new = 1;
                strikes.settle(every * count, TOLERANCE)
            })
        };
        assert!(!after(EVERY));
        assert!(after(EVERY / 2));
    }

    /// A client that floods fills no log: one line in [`LOG_EVERY`], and the
    /// line has them all.
    #[test]
    fn a_flood_is_one_line_with_its_count() {
        let mut strikes = strikes();
        let mut logged = Vec::new();
        for tick in 0..=100 {
            strikes.new = 3;
            strikes.settle(TICK * tick, TOLERANCE);
            logged.extend(strikes.take_unlogged(TICK * tick));
        }
        assert_eq!(TICK * 100, LOG_EVERY);
        assert_eq!(logged, [3, 300]);
    }
}
