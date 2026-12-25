//! `/weather <clear|rain|thunder> [duration]` and `/weather query`, on the
//! world's [`Weather`] resource. The duration goes to both countdowns of the
//! weather cycle (`world::weather::cycle`).
//!
//! Measured (BDS 1.26.51): `rain` broadcasts `LevelEvent 3001` (data 65535)
//! and answers `commands.weather.rain`; `thunder 100` broadcasts 3001 and
//! 3002 (data 65535) and answers `commands.weather.thunder`; `clear`
//! broadcasts what stops ([`command_events`]) and answers
//! `commands.weather.clear`; all events at (0, 0, 0). `query` answers
//! `commands.weather.query [%commands.weather.query.<state>]` for the fading
//! rain and lightning levels ([`WeatherLevels`]), which trail the weather set.

use crate::command::prelude::*;
use crate::ecs::resources::TickCounter;
use crate::world::weather::cycle::lasting_a_while;
use crate::world::weather::{Weather, WeatherLevels, WeatherState, command_events, set_weather};

arg_enum! {
    /// Captured `WeatherType`.
    pub enum WeatherKind in "WeatherType" {
        Clear = "clear",
        Rain = "rain",
        Thunder = "thunder",
    }
}

overloads! {
    pub enum WeatherArgs for "weather" {
        0 => Set { kind: WeatherKind = "type", duration: Option<i32> },
        1 => Query { query: EnumValue },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: WeatherArgs) -> CommandResult {
    match args {
        WeatherArgs::Query { .. } => {
            let now = tick(ctx.world);
            let state = ctx
                .world
                .get_resource::<WeatherLevels>()
                .copied()
                .unwrap_or_default()
                .reported(now);
            let name = match state {
                WeatherState::Clear => "clear",
                WeatherState::Rain => "rain",
                WeatherState::Thunder => "thunder",
            };
            success!(
                "commands.weather.query",
                format!("%commands.weather.query.{name}")
            )
        }
        WeatherArgs::Set { kind, duration } => {
            let (state, key) = match kind {
                WeatherKind::Clear => (WeatherState::Clear, "commands.weather.clear"),
                WeatherKind::Rain => (WeatherState::Rain, "commands.weather.rain"),
                WeatherKind::Thunder => (WeatherState::Thunder, "commands.weather.thunder"),
            };
            set(ctx, state, duration);
            success!(key)
        }
    }
}

/// Set the weather to `state` for `duration` ticks (a while without one) and
/// tell every player.
fn set(ctx: &mut CommandContext<'_>, state: WeatherState, duration: Option<i32>) {
    let before = ctx
        .world
        .get_resource::<Weather>()
        .copied()
        .unwrap_or_default();
    let weather = match duration {
        Some(duration) => Weather::lasting(state, duration),
        None => lasting_a_while(ctx.world, state),
    };
    set_weather(ctx.world, weather);
    for event in command_events(before, state) {
        ctx.broadcast(event);
    }
}

overloads! {
    pub enum ToggleDownfallArgs for "toggledownfall" {
        0 => Toggle {},
    }
}

/// `/toggledownfall`: rain stops when it rains (or thunders), else starts.
/// Measured on BDS 1.26.51: the same `LevelEvent`s as `/weather`, and the
/// answer `commands.downfall.success`.
pub fn run_toggledownfall(ctx: &mut CommandContext<'_>, args: ToggleDownfallArgs) -> CommandResult {
    let ToggleDownfallArgs::Toggle {} = args;
    let raining = ctx
        .world
        .get_resource::<Weather>()
        .is_some_and(|weather| weather.raining);
    let state = if raining {
        WeatherState::Clear
    } else {
        WeatherState::Rain
    };
    set(ctx, state, None);
    success!("commands.downfall.success")
}

fn tick(world: &World) -> u64 {
    world.get_resource::<TickCounter>().map_or(0, |t| t.current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::args::assert_covers;
    use crate::command::exec::test_support::Harness;
    use jolyne::valentine::McpePacketData;

    #[test]
    fn levels_fade_towards_the_weather_and_the_query_reads_them() {
        let mut levels = WeatherLevels::default();
        assert_eq!(levels.reported(0), WeatherState::Clear);
        levels.retarget(0, Weather::lasting(WeatherState::Thunder, 1));
        assert_eq!(levels.reported(0), WeatherState::Clear);
        assert_eq!(levels.reported(12), WeatherState::Thunder);
        levels.retarget(24, Weather::default());
        // Still fading out 12 ticks later, gone once both levels are back.
        assert_eq!(levels.reported(36), WeatherState::Thunder);
        assert_eq!(levels.reported(48), WeatherState::Clear);
        levels.retarget(48, Weather::lasting(WeatherState::Rain, 1));
        assert_eq!(levels.reported(60), WeatherState::Rain);
        assert_eq!(levels.at(200), (1.0, 0.0));
    }

    #[test]
    fn enum_covers_the_captured_values() {
        assert_covers::<WeatherKind>();
    }

    /// `(event_id, data)` of the LevelEvents sent to `player`; all at the origin.
    fn level_events(h: &mut Harness, player: Entity) -> Vec<(i32, i32)> {
        h.sent(player)
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelEventPacket(event) => {
                    assert_eq!(
                        (event.position.x, event.position.y, event.position.z),
                        (0.0, 0.0, 0.0)
                    );
                    Some((event.event_id, event.data))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn set_and_query_answer_like_bds() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let other = h.player("Other", false);
        assert_eq!(
            h.run(op, "/weather query"),
            CommandOutput::success(
                "commands.weather.query",
                vec!["%commands.weather.query.clear".into()]
            )
        );

        assert_eq!(
            h.run(op, "/weather rain"),
            CommandOutput::success("commands.weather.rain", vec![])
        );
        assert_eq!(level_events(&mut h, other), [(3001, 65535)]);
        let weather = *h.world().resource::<Weather>();
        assert!(weather.raining && !weather.thundering && weather.rain_time > 0);

        assert_eq!(
            h.run(op, "/weather thunder 100"),
            CommandOutput::success("commands.weather.thunder", vec![])
        );
        assert_eq!(
            level_events(&mut h, op),
            [(3001, 65535), (3001, 65535), (3002, 65535)]
        );
        assert_eq!(
            *h.world().resource::<Weather>(),
            Weather::lasting(WeatherState::Thunder, 100)
        );
        // The query reports the levels, which need a tick to move.
        h.world().resource_mut::<TickCounter>().current += 1;
        assert_eq!(
            h.run(op, "/weather query"),
            CommandOutput::success(
                "commands.weather.query",
                vec!["%commands.weather.query.thunder".into()]
            )
        );

        assert_eq!(
            h.run(op, "/weather clear"),
            CommandOutput::success("commands.weather.clear", vec![])
        );
        assert_eq!(
            level_events(&mut h, other),
            [(3001, 65535), (3002, 65535), (3003, 0), (3004, 0)]
        );
        let weather = *h.world().resource::<Weather>();
        assert!(!weather.raining && !weather.thundering);
        // Clear weather made clear sends nothing.
        h.run(op, "/weather clear");
        assert!(level_events(&mut h, other).is_empty());
    }

    /// The joins of two BDS 1.26.51 captures: rain is announced as rain, a
    /// thunderstorm by its thunder alone.
    #[test]
    fn joining_players_get_the_ongoing_weather() {
        use crate::command::exec::evidence::decode_file;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let joined = |h: &mut Harness| crate::world::weather::join_packets(h.world());
        assert!(joined(&mut h).is_empty());
        for (command, capture) in [
            ("/weather rain", "roster/rain-join/guest"),
            ("/weather thunder", "roster/thunder-join-leave/guest"),
        ] {
            h.run(op, command);
            let events: Vec<McpePacketData> = joined(&mut h)
                .into_iter()
                .map(McpePacketData::from)
                .collect();
            let bds = decode_file(&format!("{capture}/00035-LevelEventPacket.bin"));
            assert_eq!(events, [bds], "{command}");
        }
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::{Replay, assert_same_packets};

    #[test]
    fn weather_matches_the_bds_capture() {
        let steps = Replay::new().assert_segment("weather", &[]);
        assert_same_packets(&steps, &["LevelEventPacket"], &[]);
    }
}
