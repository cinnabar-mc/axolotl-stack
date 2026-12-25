//! What clients did that only a modified one does, for `on_violation`.
//!
//! The answer to a violation is given where it happens and is always the same:
//! the right result. Here it is only counted ([`report`], or [`Guard::report`] in a
//! system), and once a tick [`settle_violations`] logs it and kicks who went on
//! for too long. With `on_violation = "correct"`, the default, nothing is counted.

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;
use jolyne::valentine::types::{DisconnectPacketMessages, EnumsConnectionDisconnectFailReason};
use tracing::warn;

use super::register::{Exploit, Tolerance};
use super::{OnViolation, Protection};
use crate::command::exec::{Kicked, kick_player};
use crate::ecs::resources::TickCounter;
use crate::entity::components::PlayerName;
use crate::server::game::ServerConfigResource;

/// A player's violations are logged at most once in so many ticks, for each entry.
const LOG_EVERY: u64 = 100;

/// What a player did, by entry of the register: at most one line for each.
#[derive(Component, Debug, Clone, Default)]
pub struct Violations(Vec<Strikes>);

/// The violations of one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Strikes {
    exploit: Exploit,
    /// Since the last tick's end.
    new: u32,
    /// Not forgiven yet, as of tick `at`.
    standing: u32,
    at: u64,
    /// When the last line was logged, and how many came since.
    logged: Option<u64>,
    unlogged: u32,
}

impl Strikes {
    /// Takes in the new ones at tick `now`: whether that is more than
    /// `tolerance` bears.
    fn settle(&mut self, now: u64, tolerance: Tolerance) -> bool {
        if self.standing == 0 {
            // The time to the first forgiven one runs from the first.
            self.at = now;
        }
        let every = u64::from(tolerance.forgiven_every);
        let forgiven = now.saturating_sub(self.at) / every;
        self.at += forgiven * every;
        self.standing = self
            .standing
            .saturating_sub(u32::try_from(forgiven).unwrap_or(u32::MAX))
            .saturating_add(self.new);
        self.unlogged = self.unlogged.saturating_add(self.new);
        self.new = 0;
        self.standing > tolerance.strikes
    }

    /// How many to log at tick `now`; `None` while the last line is recent.
    fn take_unlogged(&mut self, now: u64) -> Option<u32> {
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
        match self.0.iter_mut().find(|line| line.exploit == exploit) {
            Some(line) => line.new = line.new.saturating_add(1),
            None => self.0.push(Strikes {
                exploit,
                new: 1,
                standing: 0,
                at: 0,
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

/// The register, and [`report`], for a system.
#[derive(SystemParam)]
pub struct Guard<'w, 's> {
    config: Option<Res<'w, ServerConfigResource>>,
    violations: Query<'w, 's, &'static mut Violations>,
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

    pub fn report(&mut self, player: Entity, exploit: Exploit) {
        if self.protection().watches(exploit)
            && let Ok(mut violations) = self.violations.get_mut(player)
        {
            violations.add(exploit);
        }
    }
}

/// The players that did something this tick.
type Watched = QueryState<
    (Entity, &'static PlayerName, &'static mut Violations),
    (Changed<Violations>, Without<Kicked>),
>;

/// Exclusive system at the end of a tick: logs what was reported in it, and
/// with `on_violation = "kick"` kicks who has more standing than the entry's
/// [`Tolerance`] bears.
pub fn settle_violations(world: &mut World, watched: &mut Watched) {
    let on_violation = Protection::of(world).on_violation;
    if on_violation == OnViolation::Correct {
        return;
    }
    let now = world.resource::<TickCounter>().current;
    let mut over = Vec::new();
    for (player, name, mut violations) in watched.iter_mut(world) {
        for strikes in violations.0.iter_mut().filter(|line| line.new > 0) {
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
        forgiven_every: 20,
    };

    fn strikes() -> Strikes {
        let mut violations = Violations::default();
        violations.add(Exploit::FalsePosition);
        Strikes {
            new: 0,
            ..violations.0[0]
        }
    }

    /// As many as the tolerance, all at once, are borne; one more is not.
    #[test]
    fn more_strikes_than_the_tolerance_are_too_many() {
        let mut strikes = strikes();
        strikes.new = TOLERANCE.strikes;
        assert!(!strikes.settle(1000, TOLERANCE));
        strikes.new = 1;
        assert!(strikes.settle(1001, TOLERANCE));
    }

    /// A client that does it now and then is never over, however long it
    /// plays; one twice as fast as it is forgiven is, in the end.
    #[test]
    fn strikes_are_forgiven_with_time() {
        let after = |every: u64| {
            let mut strikes = strikes();
            (0..100_000).step_by(every as usize).any(|now| {
                strikes.new = 1;
                strikes.settle(now, TOLERANCE)
            })
        };
        assert!(!after(u64::from(TOLERANCE.forgiven_every)));
        assert!(after(u64::from(TOLERANCE.forgiven_every) / 2));
    }

    /// The first strike stands for a whole interval, whenever it comes.
    #[test]
    fn forgiving_starts_with_the_first_strike() {
        for start in [0, 7, 19, 20, 1234] {
            let mut strikes = strikes();
            let mut settle = |now, new| {
                strikes.new = new;
                strikes.settle(now, TOLERANCE)
            };
            let every = u64::from(TOLERANCE.forgiven_every);
            assert!(!settle(start, TOLERANCE.strikes));
            assert!(settle(start + every - 1, 1), "from tick {start}");
            assert!(!settle(start + every, 0), "from tick {start}");
        }
    }

    /// A client that floods fills no log: one line in [`LOG_EVERY`] ticks, and
    /// the line has them all.
    #[test]
    fn a_flood_is_one_line_with_its_count() {
        let mut strikes = strikes();
        let mut logged = Vec::new();
        for now in 0..=LOG_EVERY {
            strikes.new = 3;
            strikes.settle(now, TOLERANCE);
            logged.extend(strikes.take_unlogged(now));
        }
        assert_eq!(logged, [3, 3 * LOG_EVERY as u32]);
    }
}
