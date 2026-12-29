//! `/time add|set|query`, on the world clock (`world::clock`, replicated
//! with `SyncWorldClocks` like BDS).
//!
//! Measured (BDS 1.26.71): `set day` answers `commands.time.clock.set [minecraft:overworld,
//! 1000]` (the value asked for) and moves the clock to the next time it reads 1000;
//! `add 100` answers `commands.time.clock.added [100, minecraft:overworld, 6100]`, the last
//! the new time; `set -5` is refused; queries answer
//! `commands.time.query.daytime|gametime|day`.
//!
//! The syntax of the rest is recorded and its answers are the texts of the 1.26.70 pack, but
//! what they do is not measured: `pause` stops the clock and `resume` lets it go on,
//! `query time` tells the whole clock, `of <clock>` is the same for a clock by its name, and
//! a marker is a time of day by name, whose occurrence is the `next` one (or now), the
//! `previous` one, or with `stay` the one of this day.

use crate::command::prelude::*;
use crate::ecs::resources::TickCounter;
use crate::world::clock::{self, OVERWORLD_CLOCK_NAME as CLOCK, OVERWORLD_TIME_MARKERS};
use crate::world::rules::WorldTime;

arg_enum! {
    /// Captured `TimeQuery2`.
    pub enum TimeQuery in "TimeQuery2" {
        Time = "time",
        Daytime = "daytime",
        Gametime = "gametime",
        Day = "day",
    }
}

arg_enum! {
    /// Captured `TimeMarkerOccurrence`.
    pub enum Occurrence in "TimeMarkerOccurrence" {
        Next = "next",
        Previous = "previous",
        Stay = "stay",
    }
}

overloads! {
    pub enum TimeArgs for "time" {
        0 => Add { mode: EnumValue, amount: i32 },
        1 => Set { mode: EnumValue, amount: i32 },
        2 => SetMarker {
            mode: EnumValue,
            marker: Text = "timeMarkerName",
            occurrence: Option<Occurrence> = "timeMarkerOccurrence",
        },
        3 => Query { mode: EnumValue, time: TimeQuery },
        4 => Pause { mode: EnumValue },
        5 => Resume { mode: EnumValue },
        6 => OfAdd {
            command: EnumValue,
            clock: SoftEnumValue = "clockName",
            mode: EnumValue,
            amount: i32,
        },
        7 => OfSet {
            command: EnumValue,
            clock: SoftEnumValue = "clockName",
            mode: EnumValue,
            amount: i32,
        },
        8 => OfSetMarker {
            command: EnumValue,
            clock: SoftEnumValue = "clockName",
            mode: EnumValue,
            marker: Text = "timeMarkerName",
            occurrence: Option<Occurrence> = "timeMarkerOccurrence",
        },
        9 => OfQuery {
            command: EnumValue,
            clock: SoftEnumValue = "clockName",
            mode: EnumValue,
            query: EnumValue = "clockQuery",
        },
        10 => OfPause { command: EnumValue, clock: SoftEnumValue = "clockName", mode: EnumValue },
        11 => OfResume { command: EnumValue, clock: SoftEnumValue = "clockName", mode: EnumValue },
    }
}

/// What to do with a clock.
enum Order {
    Add(i32),
    Set(i32),
    Marker(String, Occurrence),
    Tell,
    Pause(bool),
}

pub fn run(ctx: &mut CommandContext<'_>, args: TimeArgs) -> CommandResult {
    use TimeArgs as A;
    let marker = |name: Text, occurrence: Option<Occurrence>| {
        Order::Marker(name.0, occurrence.unwrap_or(Occurrence::Next))
    };
    let (name, order) = match args {
        A::Query { time, .. } => return query(ctx, time),
        A::Add { amount, .. } => (None, Order::Add(amount)),
        A::Set { amount, .. } => (None, Order::Set(amount)),
        A::SetMarker {
            marker: name,
            occurrence,
            ..
        } => (None, marker(name, occurrence)),
        A::Pause { .. } => (None, Order::Pause(true)),
        A::Resume { .. } => (None, Order::Pause(false)),
        A::OfAdd { clock, amount, .. } => (Some(clock), Order::Add(amount)),
        A::OfSet { clock, amount, .. } => (Some(clock), Order::Set(amount)),
        A::OfSetMarker {
            clock,
            marker: name,
            occurrence,
            ..
        } => (Some(clock), marker(name, occurrence)),
        A::OfQuery { clock, .. } => (Some(clock), Order::Tell),
        A::OfPause { clock, .. } => (Some(clock), Order::Pause(true)),
        A::OfResume { clock, .. } => (Some(clock), Order::Pause(false)),
    };
    if let Some(name) = name
        && unastar_data::item_identity::qualify(&name) != CLOCK
    {
        return failure!("commands.time.clock.failed", &*name);
    }
    act(ctx, order)
}

fn query(ctx: &mut CommandContext<'_>, asked: TimeQuery) -> CommandResult {
    let now = *ctx.world.resource::<WorldTime>();
    let (key, value) = match asked {
        TimeQuery::Time => return act(ctx, Order::Tell),
        TimeQuery::Daytime => ("commands.time.query.daytime", now.time_of_day()),
        TimeQuery::Gametime => (
            "commands.time.query.gametime",
            ctx.world.resource::<TickCounter>().current as i64,
        ),
        // [INFERENCE] whole days, rounded toward zero (not captured
        // for a negative clock).
        TimeQuery::Day => ("commands.time.query.day", now.ticks / WorldTime::DAY_TICKS),
    };
    success!(key, value)
}

fn act(ctx: &mut CommandContext<'_>, order: Order) -> CommandResult {
    let now = *ctx.world.resource::<WorldTime>();
    match order {
        Order::Tell => success!("commands.time.clock.query.time", CLOCK, now.ticks),
        Order::Pause(pause) => {
            clock::set_paused(ctx.world, pause);
            let key = if pause {
                "commands.time.clock.paused"
            } else {
                "commands.time.clock.resumed"
            };
            success!(key, CLOCK, now.ticks)
        }
        Order::Add(amount) => {
            let time = now.ticks + i64::from(amount);
            set_clock(ctx, time, i64::from(amount))?;
            success!("commands.time.clock.added", amount, CLOCK, time)
        }
        Order::Set(amount) => {
            if amount < 0 {
                return failure!("commands.time.clock.num.tooSmall", 0);
            }
            set_clock(ctx, i64::from(amount), i64::from(amount))?;
            success!("commands.time.clock.set", CLOCK, amount)
        }
        Order::Marker(name, occurrence) => {
            let full = unastar_data::item_identity::qualify(&name);
            let marker = OVERWORLD_TIME_MARKERS
                .iter()
                .find(|(_, marker, _)| *marker == full);
            let Some(&(_, _, target)) = marker else {
                return failure!("commands.time.clock.timemarker.failed", name, CLOCK);
            };
            let target = i64::from(target);
            let of_day = now.time_of_day();
            let this_day = now.ticks - of_day + target;
            let ticks = match occurrence {
                Occurrence::Next if of_day > target => this_day + WorldTime::DAY_TICKS,
                Occurrence::Previous if of_day <= target => this_day - WorldTime::DAY_TICKS,
                _ => this_day,
            };
            if occurrence == Occurrence::Previous && ticks < 0 {
                return failure!(
                    "commands.time.clock.timemarker.previous.failed",
                    name,
                    CLOCK
                );
            }
            set_clock(ctx, ticks, target)?;
            success!("commands.time.clock.set", CLOCK, target)
        }
    }
}

fn set_clock(ctx: &mut CommandContext<'_>, ticks: i64, shown: i64) -> Result<(), CommandOutput> {
    if !(WorldTime::MIN..=WorldTime::MAX).contains(&ticks) {
        return Err(out_of_range(shown));
    }
    clock::set_time(ctx.world, ticks);
    Ok(())
}

/// The clock is an `i32`, as in BDS.
fn out_of_range(value: i64) -> CommandOutput {
    if value < 0 {
        CommandOutput::failure(
            "commands.generic.num.tooSmall",
            vec![value.to_string(), WorldTime::MIN.to_string()],
        )
    } else {
        CommandOutput::failure(
            "commands.generic.num.tooBig",
            vec![value.to_string(), WorldTime::MAX.to_string()],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::args::assert_covers;
    use crate::command::exec::test_support::Harness;

    #[test]
    fn enums_cover_the_captured_values() {
        assert_covers::<TimeQuery>();
        assert_covers::<Occurrence>();
    }

    #[test]
    fn set_add_and_query_answer_like_bds() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        h.world().resource_mut::<WorldTime>().ticks = 263;
        assert_eq!(
            h.run(op, "/time set day"),
            CommandOutput::success("commands.time.clock.set", vec![CLOCK.into(), "1000".into()])
        );
        assert_eq!(h.world().resource::<WorldTime>().ticks, 1000);
        assert_eq!(
            h.run(op, "/time set 6000"),
            CommandOutput::success("commands.time.clock.set", vec![CLOCK.into(), "6000".into()])
        );
        assert_eq!(
            h.run(op, "/time add 100"),
            CommandOutput::success(
                "commands.time.clock.added",
                vec!["100".into(), CLOCK.into(), "6100".into()]
            )
        );
        assert_eq!(
            h.run(op, "/time query daytime"),
            CommandOutput::success("commands.time.query.daytime", vec!["6100".into()])
        );
        assert_eq!(
            h.run(op, "/time query day"),
            CommandOutput::success("commands.time.query.day", vec!["0".into()])
        );
        // A preset already passed today moves to tomorrow.
        h.run(op, "/time set day");
        assert_eq!(h.world().resource::<WorldTime>().ticks, 25_000);
        assert_eq!(
            h.run(op, "/time set -5"),
            CommandOutput::failure("commands.time.clock.num.tooSmall", vec!["0".into()])
        );
        assert_eq!(h.world().resource::<WorldTime>().ticks, 25_000);
        // A clock below zero, which an old world can have, is kept.
        h.world().resource_mut::<WorldTime>().ticks = -5;
        assert_eq!(
            h.run(op, "/time query daytime"),
            CommandOutput::success("commands.time.query.daytime", vec!["23995".into()])
        );
        h.run(op, "/time set night");
        assert_eq!(h.world().resource::<WorldTime>().ticks, 13_000);
    }

    #[test]
    fn a_named_clock_is_set_to_a_marker_and_stopped() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let clock = |h: &mut Harness| *h.world().resource::<WorldTime>();
        h.world().resource_mut::<WorldTime>().ticks = 30_000;
        for (line, ticks) in [
            ("/time of overworld set noon", 30_000),
            ("/time set noon previous", 6_000),
            ("/time set midnight", 18_000),
            ("/time set noon next", 30_000),
            ("/time set night stay", 37_000),
        ] {
            assert!(h.run(op, line).is_success(), "{line}");
            assert_eq!(clock(&mut h).ticks, ticks, "{line}");
        }
        assert!(h.run(op, "/time pause").is_success());
        assert!(clock(&mut h).paused);
        assert!(
            h.run(op, "/time of minecraft:overworld resume")
                .is_success()
        );
        assert!(!clock(&mut h).paused);
        assert_eq!(
            h.run(op, "/time of the_nether pause"),
            CommandOutput::failure("commands.time.clock.failed", vec!["the_nether".into()])
        );
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::Replay;

    #[test]
    fn time_matches_the_bds_capture() {
        // `add` answers with the new time too since 1.26.71, and a time below zero is refused,
        // which the clock after it shows (the test above).
        let differ = ["/time add 100", "/time set -5", "/time query daytime"];
        Replay::new().assert_segment("time", &differ);
    }
}
