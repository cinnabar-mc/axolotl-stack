//! How many inputs of a client the server plays: one for each twentieth of a
//! second that went by, as a game tick is one input.
//!
//! BDS 1.26.51 does not hold inputs to its own time: 15 sent at once were all
//! answered within about 60 ms (`docs/quirks/bds.md`, Blocks / mining). Whether it
//! stops a client that goes on like that is not measured. As every input is a tick
//! of movement, one that sends 400 a second would sprint 112 blocks in it. So
//! the limit is ours, one on what a client may send, and no setting turns it off.
//!
//! A client that was silent for a moment (a lag spike, lost packets, a frame that
//! took long) sends what it played meanwhile at once, and all of that counts:
//! up to [`BURST`] inputs are kept for it. It may catch up, never get ahead. An
//! input past that is not played: the player stays where it is
//! ([`Motion::hold`]) and its client is corrected, never disconnected.
//!
//! [`Motion::hold`]: super::server::Motion::hold

use std::time::Duration;

/// Inputs in a second.
const A_SECOND: f64 = 20.0;

/// The inputs a client can be behind by and still catch up on: five seconds, after
/// which RakNet gives up on a connection that is silent.
pub const BURST: f64 = 100.0;

/// How much faster than the server's a client's clock may run: a thousandth, many
/// times what the clocks of two devices differ by.
const DRIFT: f64 = 1.001;

/// The server's time in inputs. It goes on with the clock and with the server's
/// ticks, whichever is ahead: a slow server takes the inputs of the time that
/// went by, and one that ticks as fast as it can (a test) one a tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InputClock {
    ticks: u64,
    /// The inputs of the time so far.
    now: f64,
}

impl InputClock {
    /// The next server tick, `running` after the first one: the inputs of the
    /// time since the last.
    pub fn tick(&mut self, running: Duration) -> f64 {
        self.ticks += 1;
        let now = (self.ticks as f64).max(running.as_secs_f64() * A_SECOND);
        let step = (now - self.now).max(0.0);
        self.now = now;
        step
    }
}

/// The inputs a client may still send.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    left: f64,
}

impl Default for Pace {
    fn default() -> Self {
        Self { left: BURST }
    }
}

impl Pace {
    /// A server tick went by, in which a client plays `step` inputs
    /// ([`InputClock::tick`]). What the server itself was too slow for is kept
    /// past [`BURST`] for as long as it takes to work it off: the inputs of
    /// that time wait here, however many they are.
    pub fn tick(&mut self, step: f64) {
        let kept = self.left.min((self.left - 1.0).max(BURST - 1.0));
        let on_time = step.min(1.0) * DRIFT;
        self.left = (kept + on_time).min(BURST.max(kept)) + (step - 1.0).max(0.0) * DRIFT;
    }

    /// Whether the client's next input is played; counts it if so.
    pub fn take(&mut self) -> bool {
        let plays = self.left >= 1.0;
        if plays {
            self.left -= 1.0;
        }
        plays
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Inputs taken of `sent` each tick for `ticks` ticks of 50 ms.
    fn taken(pace: &mut Pace, sent: usize, ticks: usize) -> usize {
        (0..ticks)
            .map(|_| {
                pace.tick(1.0);
                (0..sent).filter(|_| pace.take()).count()
            })
            .sum()
    }

    /// However many a second a client sends, 20 of them are played, and what it
    /// could be behind by once.
    #[test]
    fn a_fast_client_plays_no_more_than_the_time_that_went_by() {
        for sent in [2, 3, 20, 400] {
            let mut pace = Pace::default();
            let minute = taken(&mut pace, sent, 1200);
            assert!((1300..=1302).contains(&minute), "{sent}: {minute}");
            let next = taken(&mut pace, sent, 1200);
            assert!((1200..=1202).contains(&next), "{sent}: {next}");
        }
    }

    /// A client that plays as fast as the time goes by is never held, for a day,
    /// its clock a little fast; nor one that is silent for up to five seconds, again
    /// and again, and then sends what it played.
    #[test]
    fn an_honest_client_is_never_held() {
        let mut pace = Pace::default();
        let mut sent = 0.0f64;
        for tick in 0..20 * 60 * 60 * 24 {
            pace.tick(1.0);
            while sent <= f64::from(tick) * 1.0005 {
                assert!(pace.take(), "tick {tick}");
                sent += 1.0;
            }
        }
        for silent in [2, 7, 40, 100] {
            for burst in 0..200 {
                for _ in 0..silent {
                    pace.tick(1.0);
                }
                assert!((0..silent).all(|_| pace.take()), "{silent}, {burst}");
            }
        }
    }

    /// Longer silence is not caught up on, but the player goes on after it.
    #[test]
    fn a_long_silence_counts_for_five_seconds() {
        let mut pace = Pace::default();
        assert_eq!(taken(&mut pace, 0, 400), 0);
        assert_eq!((0..400).filter(|_| pace.take()).count(), 100);
        assert_eq!(taken(&mut pace, 1, 200), 200);
    }

    /// Ten seconds in which the server stood still are the server's: every input a
    /// client played meanwhile counts, though only 64 are read a tick; and it is
    /// no store for later.
    #[test]
    fn a_server_that_stood_still_plays_what_came_meanwhile() {
        let mut clock = InputClock::default();
        let mut pace = Pace::default();
        let mut at = 0.0;
        let mut tick = |pace: &mut Pace, after: f64| {
            at += after;
            pace.tick(clock.tick(Duration::from_secs_f64(at)));
        };
        for _ in 0..100 {
            tick(&mut pace, 0.05);
            assert!(pace.take());
        }
        tick(&mut pace, 10.0);
        let mut waiting = 200;
        while waiting > 0 {
            for _ in 0..waiting.min(64) {
                assert!(pace.take(), "{waiting} waiting");
            }
            waiting -= waiting.min(64);
            // The ticks it missed come one after the other.
            tick(&mut pace, 0.001);
        }
        tick(&mut pace, 10.0);
        for _ in 0..400 {
            tick(&mut pace, 0.05);
        }
        assert!((0..400).filter(|_| pace.take()).count() <= 101);
    }

    /// Slow ticks and fast ones: the time counts, by the clock or by the ticks.
    #[test]
    fn a_clock_goes_with_the_time_or_the_ticks() {
        let total = |each: f64| {
            let mut clock = InputClock::default();
            (1..=100)
                .map(|tick| clock.tick(Duration::from_secs_f64(each * f64::from(tick))))
                .sum::<f64>()
        };
        assert!((total(0.05) - 100.0).abs() < 1.0e-6);
        assert!((total(0.1) - 200.0).abs() < 1.0e-6);
        assert!((total(0.0001) - 100.0).abs() < 1.0e-6);
    }
}
