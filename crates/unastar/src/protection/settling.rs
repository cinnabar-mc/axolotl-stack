//! When a client's reports say nothing about the client.
//!
//! What the server does to a player reaches its copy of the player at once and the
//! client half a round trip later, and the client's answer takes the other half.
//! Until then an honest client is corrected, and somebody else can cause that:
//! by hits, wind charges, potions or pistons. [`Settling`] notices such a cause
//! before each input and gives the client time. It is still corrected
//! meanwhile; it only gets no strikes.
//!
//! [`Pace`] compares a client's inputs with real time, not with ticks: a server
//! that falls behind skips ticks while its clients go on sending 20 inputs a second.

use std::time::Duration;

use glam::{DVec3, IVec3};

use crate::entity::player_life::authority::MovementEffects;
use crate::entity::systems::BlockSource;

/// The longest round trip a client is given time for, and what one that was not
/// measured counts as. A client can answer late on purpose.
const LONGEST_ROUND_TRIP: Duration = Duration::from_secs(1);
/// Beyond the round trips: ticks on both sides, jitter, and a lost datagram.
const MARGIN: Duration = Duration::from_millis(500);

/// How long after a cause a client is given: a round trip until its inputs know
/// of it, and one more for the corrections sent before that.
fn grace(round_trip: Option<Duration>) -> Duration {
    2 * round_trip
        .unwrap_or(LONGEST_ROUND_TRIP)
        .min(LONGEST_ROUND_TRIP)
        + MARGIN
}

/// A player as an input finds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
    pub eye: DVec3,
    /// The server gave it a velocity or a teleport that no input has met yet.
    pub pushed: bool,
    pub riding: bool,
    pub effects: MovementEffects,
    pub blocks: Nearby,
}

/// The blocks around a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nearby {
    corner: IVec3,
    blocks: Vec<Option<u32>>,
}

impl Nearby {
    /// Two blocks to each side of the feet, one below and three above.
    const SIZE: IVec3 = IVec3::new(5, 5, 5);

    pub fn around(blocks: &impl BlockSource, eye: DVec3) -> Self {
        let feet = (eye - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT)
            .floor()
            .as_ivec3();
        let corner = feet - IVec3::new(2, 1, 2);
        Self {
            corner,
            blocks: cells().map(|cell| blocks.block_at(corner + cell)).collect(),
        }
    }

    /// Nothing around, for a player without a world.
    pub fn none() -> Self {
        Self {
            corner: IVec3::ZERO,
            blocks: Vec::new(),
        }
    }

    /// Whether a block that both saw is another one now.
    fn changed_since(&self, before: &Self) -> bool {
        cells().zip(&self.blocks).any(|(cell, now)| {
            before
                .at(self.corner + cell)
                .is_some_and(|then| then != *now)
        })
    }

    fn at(&self, position: IVec3) -> Option<Option<u32>> {
        let cell = position - self.corner;
        if cell.cmplt(IVec3::ZERO).any() || cell.cmpge(Self::SIZE).any() {
            return None;
        }
        let index = (cell.x * Self::SIZE.y + cell.y) * Self::SIZE.z + cell.z;
        self.blocks.get(index as usize).copied()
    }
}

fn cells() -> impl Iterator<Item = IVec3> {
    let size = Nearby::SIZE;
    (0..size.x).flat_map(move |x| {
        (0..size.y).flat_map(move |y| (0..size.z).map(move |z| IVec3::new(x, y, z)))
    })
}

/// Whether a player's client has had time to follow what the server did to it.
#[derive(Debug, Clone, Default)]
pub struct Settling {
    /// The player after its last input.
    last: Option<Moment>,
    /// Until when (server time) its reports count for nothing.
    until: Duration,
}

impl Settling {
    /// Before an input at `now`: anything that changed since the last one and
    /// was not the client's doing begins the time anew.
    pub fn before(&mut self, now: Duration, moment: Moment, round_trip: Option<Duration>) {
        let same = !moment.pushed
            && self.last.as_ref().is_some_and(|last| {
                last.eye == moment.eye
                    && last.riding == moment.riding
                    && last.effects == moment.effects
                    && !moment.blocks.changed_since(&last.blocks)
            });
        if !same {
            self.until = self.until.max(now + grace(round_trip));
        }
        self.last = Some(moment);
    }

    /// After the input, which left the player at `eye`.
    pub fn after(&mut self, eye: DVec3) {
        if let Some(last) = &mut self.last {
            last.eye = eye;
        }
    }

    pub fn is_over(&self, now: Duration) -> bool {
        now >= self.until
    }
}

/// How many inputs a client is ahead of real time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pace {
    /// Below zero: inputs it may still catch up on.
    ahead: f64,
    at: Duration,
}

impl Pace {
    const PER_SECOND: f64 = 20.0;
    /// Inputs a client or a server that stood still may catch up on: 5 seconds.
    const CREDIT: f64 = 100.0;
    /// Inputs ahead that are jitter.
    const SLACK: f64 = 20.0;

    pub fn input(&mut self, now: Duration) {
        let passed = now.saturating_sub(self.at).as_secs_f64();
        self.ahead = (self.ahead - passed * Self::PER_SECOND).max(-Self::CREDIT) + 1.0;
        self.at = now;
    }

    /// Takes one input that real time had no room for, if there is one.
    pub fn take_excess(&mut self) -> bool {
        let excess = self.ahead > Self::SLACK;
        if excess {
            self.ahead -= 1.0;
        }
        excess
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_millis(50);

    fn moment() -> Moment {
        Moment {
            eye: DVec3::new(0.5, 65.62, 0.5),
            pushed: false,
            riding: false,
            effects: MovementEffects::default(),
            blocks: Nearby {
                corner: IVec3::new(-2, 63, -2),
                blocks: vec![Some(0); 125],
            },
        }
    }

    /// A push, a move of the server's, mounting, a potion and a piston each give
    /// the client two round trips and the margin. Standing still does not.
    #[test]
    fn what_the_server_does_gives_the_client_time() {
        type Cause = (&'static str, fn(&mut Moment));
        let causes: [Cause; 5] = [
            ("push", |moment| moment.pushed = true),
            ("teleport", |moment| moment.eye.x += 0.5),
            ("mount", |moment| moment.riding = true),
            ("potion", |moment| moment.effects.slowness = 1),
            ("piston", |moment| moment.blocks.blocks[62] = Some(1)),
        ];
        let round_trip = Some(Duration::from_millis(200));
        for (cause, change) in causes {
            let mut settling = Settling::default();
            settling.before(Duration::ZERO, moment(), round_trip);
            let start = Duration::from_secs(10);
            settling.before(start, moment(), round_trip);
            assert!(settling.is_over(start), "nothing happened");
            let mut changed = moment();
            change(&mut changed);
            settling.before(start, changed, round_trip);
            let end = start + Duration::from_millis(900);
            assert!(!settling.is_over(end - TICK), "{cause}");
            assert!(settling.is_over(end), "{cause}");
        }
    }

    /// Walking changes which blocks are around, not the blocks.
    #[test]
    fn walking_past_blocks_changes_none() {
        let before = moment().blocks;
        let mut after = before.clone();
        after.corner.x += 1;
        assert!(!after.changed_since(&before));
        after.blocks[0] = Some(1);
        assert!(after.changed_since(&before));
        after.corner.x += 10;
        assert!(!after.changed_since(&before));
    }

    /// A client that answers late on purpose gains a bounded time.
    #[test]
    fn a_slow_answer_buys_a_bounded_time() {
        assert_eq!(grace(Some(Duration::from_secs(60))), grace(None));
        assert_eq!(grace(None), Duration::from_millis(2500));
    }

    /// Excess of a client sending `inputs` every `tick` for a minute.
    fn excess(inputs: u32, tick: Duration) -> u32 {
        let mut pace = Pace::default();
        let mut excess = 0;
        let mut now = Duration::ZERO;
        while now < Duration::from_secs(60) {
            now += tick;
            for _ in 0..inputs {
                pace.input(now);
            }
            for _ in 0..inputs {
                excess += u32::from(pace.take_excess());
            }
        }
        excess
    }

    /// 20 inputs a second are none too many however slow the ticks are; a
    /// client twice as fast has about 20 a second.
    #[test]
    fn inputs_are_compared_with_real_time() {
        assert_eq!(excess(1, TICK), 0);
        assert_eq!(excess(2, 2 * TICK), 0);
        assert_eq!(excess(100, 100 * TICK), 0, "a server that stood still");
        assert!(excess(2, TICK) > 1000);
    }
}
