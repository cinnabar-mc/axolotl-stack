//! The world's weather: rain and thunder that start, last and end by
//! themselves ([`cycle`]), what falls where ([`sky`]), what it does to the
//! ground ([`ground`]) and lightning ([`lightning`]).
//!
//! Rain and thunder are two switches with a countdown each. While
//! `doWeatherCycle` is on both countdowns run, and one that ends flips its
//! switch. Measured on BDS 1.26.51: `/weather <state> <duration>` gives both
//! countdowns the duration (level.dat's `rainTime` and `lightningTime`), so
//! after `/weather rain 1` the rain stops one tick later and thunder without
//! rain starts; while the rule is off neither moves.
//!
//! Clients draw the weather from the `LevelEvent`s they are sent, all at the
//! origin. Commands send [`command_events`], a change of the cycle
//! [`cycle_events`], a join [`join_packets`].

use bevy_ecs::prelude::*;
use jolyne::valentine::LevelEventPacket;
use jolyne::valentine::types::Vec3;

pub mod cycle;
pub mod ground;
pub mod lightning;
pub mod sky;

/// `LevelEvent` ids BDS sends when the weather changes.
pub const LEVEL_EVENT_START_RAIN: i32 = 3001;
pub const LEVEL_EVENT_START_THUNDER: i32 = 3002;
pub const LEVEL_EVENT_STOP_RAIN: i32 = 3003;
pub const LEVEL_EVENT_STOP_THUNDER: i32 = 3004;

/// Rain/lightning level BDS sends with a start event (full intensity).
const FULL_LEVEL: i32 = 65_535;

/// What BDS 1.26.51 sends with the event of rain that ends by itself; a
/// command that stops it sends 0 (the `weathercycle` segment of the command
/// capture).
const ENDED_BY_ITSELF: i32 = i32::MIN;

/// The three weather states `/weather` sets and queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WeatherState {
    #[default]
    Clear,
    Rain,
    Thunder,
}

/// Current world weather. A countdown at 0 takes a natural duration the next
/// time the cycle runs.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Weather {
    pub raining: bool,
    pub thundering: bool,
    /// Ticks until the rain starts or stops.
    pub rain_time: i32,
    /// Ticks until the thunder starts or stops.
    pub thunder_time: i32,
}

impl Weather {
    /// The weather `/weather` sets: `state` for `duration` ticks.
    pub fn lasting(state: WeatherState, duration: i32) -> Self {
        Self {
            raining: state != WeatherState::Clear,
            thundering: state == WeatherState::Thunder,
            rain_time: duration,
            thunder_time: duration,
        }
    }
}

fn event(event_id: i32, data: i32) -> LevelEventPacket {
    LevelEventPacket {
        event_id,
        position: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        data,
    }
}

/// The events of a command that turns the weather `before` into `state`
/// (BDS 1.26.51): rain starts with 3001, thunder adds 3002, both at full
/// level and whatever the weather was; clearing sends 3003 if it rained and
/// 3004 if it rained or thundered, nothing in clear weather. Provisional:
/// rain replacing a thunderstorm also stops the thunder.
pub fn command_events(before: Weather, state: WeatherState) -> Vec<LevelEventPacket> {
    let mut events = Vec::with_capacity(2);
    match state {
        WeatherState::Clear => {
            if before.raining {
                events.push(event(LEVEL_EVENT_STOP_RAIN, 0));
            }
            if before.raining || before.thundering {
                events.push(event(LEVEL_EVENT_STOP_THUNDER, 0));
            }
        }
        WeatherState::Rain => {
            events.push(event(LEVEL_EVENT_START_RAIN, FULL_LEVEL));
            if before.thundering {
                events.push(event(LEVEL_EVENT_STOP_THUNDER, 0));
            }
        }
        WeatherState::Thunder => {
            events.push(event(LEVEL_EVENT_START_RAIN, FULL_LEVEL));
            events.push(event(LEVEL_EVENT_START_THUNDER, FULL_LEVEL));
        }
    }
    events
}

/// The events of a change the cycle made. Captured on BDS 1.26.51: rain that
/// ends sends 3003 with [`ENDED_BY_ITSELF`], and thunder that starts without
/// rain sends nothing. Provisional: rain that starts and thunder that starts
/// in rain send what the command sends (rain starting under a thunder that is
/// already on sends both), and thunder that ends sends 3004.
pub fn cycle_events(before: Weather, after: Weather) -> Vec<LevelEventPacket> {
    let mut events = Vec::with_capacity(2);
    match (before.raining, after.raining) {
        (false, true) => events.push(event(LEVEL_EVENT_START_RAIN, FULL_LEVEL)),
        (true, false) => events.push(event(LEVEL_EVENT_STOP_RAIN, ENDED_BY_ITSELF)),
        _ => {}
    }
    let storm = |weather: Weather| weather.raining && weather.thundering;
    if storm(after) && !storm(before) {
        events.push(event(LEVEL_EVENT_START_THUNDER, FULL_LEVEL));
    } else if before.thundering && !after.thundering {
        events.push(event(LEVEL_EVENT_STOP_THUNDER, 0));
    }
    events
}

/// Weather events for a joining player: none in clear weather (the client
/// starts clear), 3001 in rain and only 3002 in a thunderstorm (BDS 1.26.51,
/// the `rain-join` and `thunder-join-leave` captures).
pub fn join_packets(world: &World) -> Vec<LevelEventPacket> {
    match world.get_resource::<Weather>() {
        Some(weather) if weather.thundering => {
            vec![event(LEVEL_EVENT_START_THUNDER, FULL_LEVEL)]
        }
        Some(weather) if weather.raining => vec![event(LEVEL_EVENT_START_RAIN, FULL_LEVEL)],
        _ => Vec::new(),
    }
}

/// Sets the weather and starts its levels fading towards it.
pub fn set_weather(world: &mut World, weather: Weather) {
    let now = world
        .get_resource::<crate::ecs::TickCounter>()
        .map_or(0, |tick| tick.current);
    world.insert_resource(weather);
    world
        .get_resource_or_insert_with(WeatherLevels::default)
        .retarget(now, weather);
}

/// The rain level from which rain falls on actors. BDS 1.26.51 first hurt an
/// enderman 19 ticks after `/weather rain` (`sweep.py enderman --items rain`),
/// so the bound lies between the levels 18 and 19 ticks after it.
/// Provisional while rain fades out: BDS still hurt 29 ticks after
/// `/weather clear`, and when it stops is not measured.
const RAIN_FALLS_LEVEL: f32 = 0.185;

/// The lightning level from which lightning strikes, while rain falls.
/// Provisional: Java Edition's 0.9.
const LIGHTNING_STRIKES_LEVEL: f32 = 0.9;

/// How far rain and lightning have faded in or out.
///
/// Measured on BDS 1.26.51: `/weather query` reports these levels, not the
/// weather last set: 12 ticks after `/weather clear` ends a thunderstorm it
/// still answers thunder, and 12 ticks after `/toggledownfall` stops rain it
/// still answers rain, while a thunderstorm started and stopped 12 ticks
/// apart has faded out 12 ticks later. Both levels move a fixed step per
/// tick towards 1 while it rains (thunders) and 0 otherwise. [INFERENCE] The
/// step is 0.01, as in Java Edition; the captures only show that fading in
/// and out take equally long.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct WeatherLevels {
    rain: f32,
    lightning: f32,
    since_tick: u64,
    rain_target: f32,
    lightning_target: f32,
}

impl WeatherLevels {
    const STEP_PER_TICK: f32 = 0.01;

    /// `(rain, lightning)` at `tick`.
    pub fn at(&self, tick: u64) -> (f32, f32) {
        let moved = tick.saturating_sub(self.since_tick) as f32 * Self::STEP_PER_TICK;
        let toward = |from: f32, to: f32| {
            if from < to {
                (from + moved).min(to)
            } else {
                (from - moved).max(to)
            }
        };
        (
            toward(self.rain, self.rain_target),
            toward(self.lightning, self.lightning_target),
        )
    }

    /// Whether rain falls at `tick` (see [`RAIN_FALLS_LEVEL`]).
    pub fn rain_falls(&self, tick: u64) -> bool {
        self.at(tick).0 >= RAIN_FALLS_LEVEL
    }

    /// Whether lightning strikes at `tick`: a thunderstorm at nearly full
    /// strength. Thunder without rain strikes nowhere.
    pub fn lightning_strikes(&self, tick: u64) -> bool {
        let (rain, lightning) = self.at(tick);
        rain * lightning > LIGHTNING_STRIKES_LEVEL
    }

    /// Starts fading towards `weather` at `tick`.
    pub fn retarget(&mut self, tick: u64, weather: Weather) {
        let (rain, lightning) = self.at(tick);
        let full = |on: bool| if on { 1.0 } else { 0.0 };
        *self = Self {
            rain,
            lightning,
            since_tick: tick,
            rain_target: full(weather.raining),
            lightning_target: full(weather.thundering),
        };
    }

    /// Levels held at `rain` and `lightning` from `tick` on (tests that
    /// recreate a capture's weather mid-fade).
    #[cfg(test)]
    pub(crate) fn holding(tick: u64, rain: f32, lightning: f32) -> Self {
        Self {
            rain,
            lightning,
            since_tick: tick,
            rain_target: rain,
            lightning_target: lightning,
        }
    }

    /// Levels a saved world had (`rainLevel`, `lightningLevel`), moving from
    /// `tick` on towards `weather`.
    pub fn restored(rain: f32, lightning: f32, tick: u64, weather: Weather) -> Self {
        let mut levels = Self {
            rain,
            lightning,
            since_tick: tick,
            ..Self::default()
        };
        levels.retarget(tick, weather);
        levels
    }

    /// The levels to save at `tick`. level.dat has no other word for whether
    /// it rains or thunders than a level above 0, so rain on its way out is
    /// saved as gone and rain that has just begun as its first step.
    pub fn saved(&self, tick: u64) -> (f32, f32) {
        let (rain, lightning) = self.at(tick);
        let kept = |level: f32, target: f32| {
            if target > 0.0 {
                level.max(Self::STEP_PER_TICK)
            } else {
                0.0
            }
        };
        (
            kept(rain, self.rain_target),
            kept(lightning, self.lightning_target),
        )
    }

    /// What `/weather query` answers at `tick`.
    pub fn reported(&self, tick: u64) -> WeatherState {
        match self.at(tick) {
            (_, lightning) if lightning > 0.0 => WeatherState::Thunder,
            (rain, _) if rain > 0.0 => WeatherState::Rain,
            _ => WeatherState::Clear,
        }
    }
}

/// The levels now; clear skies in a world without weather.
pub fn levels(world: &World) -> (WeatherLevels, u64) {
    (
        world
            .get_resource::<WeatherLevels>()
            .copied()
            .unwrap_or_default(),
        world
            .get_resource::<crate::ecs::TickCounter>()
            .map_or(0, |tick| tick.current),
    )
}

/// Whether the game rule `name` is on (on in a world without rules, as BDS's
/// defaults for the rules asked about here).
pub(crate) fn rule_on(world: &World, name: &str) -> bool {
    use unastar_data::game_rules::GameRuleValue;
    !matches!(
        world
            .get_resource::<crate::world::rules::GameRules>()
            .and_then(|rules| rules.value(name)),
        Some((_, GameRuleValue::Bool(false)))
    )
}
