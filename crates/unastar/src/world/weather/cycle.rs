//! The weather cycle: rain and thunder counting down to their next change.

use bevy_ecs::prelude::*;
use jolyne::valentine::McpePacket;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::ops::RangeInclusive;

use super::{Weather, WeatherState, cycle_events, rule_on, set_weather};
use crate::entity::components::PlayerSession;

/// How long clear skies, and a time without thunder, last. Provisional: Java
/// Edition's range. The two countdowns of a new BDS 1.26.51 world, 162686 and
/// 21377, lie in it.
const PAUSE: RangeInclusive<i32> = 12_000..=180_000;
/// How long natural rain lasts. Provisional: Java Edition's range.
const RAIN: RangeInclusive<i32> = 12_000..=24_000;
/// How long natural thunder lasts. Provisional: Java Edition's range.
const THUNDER: RangeInclusive<i32> = 3_600..=15_600;
/// How long `/weather` lasts without a duration. Provisional: the 5 to 15
/// minutes published for Bedrock Edition.
const COMMAND: RangeInclusive<i32> = 6_000..=18_000;

/// The random source of the weather, its own: the cycle must not move the
/// draws other systems compare with captures.
#[derive(Resource)]
pub struct WeatherRandom(pub(crate) StdRng);

impl Default for WeatherRandom {
    fn default() -> Self {
        Self(StdRng::from_entropy())
    }
}

impl WeatherRandom {
    #[cfg(test)]
    pub(crate) fn seeded(seed: u64) -> Self {
        Self(StdRng::seed_from_u64(seed))
    }
}

/// The weather a command without a duration sets.
pub fn lasting_a_while(world: &mut World, state: WeatherState) -> Weather {
    let duration = world
        .get_resource_or_init::<WeatherRandom>()
        .0
        .gen_range(COMMAND);
    Weather::lasting(state, duration)
}

/// One tick of a switch and its countdown: a countdown that ends flips the
/// switch, one that has ended takes the duration of what the switch is now.
fn count(on: &mut bool, left: &mut i32, lasts: RangeInclusive<i32>, rng: &mut impl Rng) {
    if *left <= 0 {
        *left = rng.gen_range(if *on { lasts } else { PAUSE });
        return;
    }
    *left -= 1;
    if *left == 0 {
        *on = !*on;
    }
}

impl Weather {
    /// The weather a tick later.
    fn step(mut self, rng: &mut impl Rng) -> Self {
        count(&mut self.raining, &mut self.rain_time, RAIN, rng);
        count(&mut self.thundering, &mut self.thunder_time, THUNDER, rng);
        self
    }
}

/// System (exclusive): run the cycle one tick and tell every player what
/// changed.
pub fn tick_weather(world: &mut World) {
    if !rule_on(world, "doWeatherCycle") {
        return;
    }
    let before = world.get_resource::<Weather>().copied().unwrap_or_default();
    let after = before.step(&mut world.get_resource_or_init::<WeatherRandom>().0);
    if (after.raining, after.thundering) == (before.raining, before.thundering) {
        world.insert_resource(after);
        return;
    }
    set_weather(world, after);
    let packets: Vec<McpePacket> = cycle_events(before, after)
        .into_iter()
        .map(McpePacket::from)
        .collect();
    let mut sessions = world.query::<&PlayerSession>();
    for session in sessions.iter(world) {
        for packet in &packets {
            let _ = session.send(packet.clone());
        }
    }
}

/// The night was slept through: with `doWeatherCycle` on, rain and thunder
/// end with it. Provisional: published for Bedrock Edition; the sleeping
/// captures ran with the rule off, where the weather goes on.
pub fn night_passed(world: &mut World) {
    let weather = world.get_resource::<Weather>().copied().unwrap_or_default();
    if !(weather.raining || weather.thundering) || !rule_on(world, "doWeatherCycle") {
        return;
    }
    // A countdown of 1 ends in this tick's or the next tick's step.
    let ending = |on: bool, left: i32| if on { 1 } else { left };
    world.insert_resource(Weather {
        rain_time: ending(weather.raining, weather.rain_time),
        thunder_time: ending(weather.thundering, weather.thunder_time),
        ..weather
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::evidence::segment;
    use crate::command::exec::test_support::Harness;
    use jolyne::valentine::McpePacketData;

    fn events(packets: &[McpePacketData]) -> Vec<(i32, i32)> {
        packets
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelEventPacket(event) => Some((event.event_id, event.data)),
                _ => None,
            })
            .collect()
    }

    /// The `weathercycle` segment of the BDS 1.26.51 command capture: rain
    /// for one tick, then a while of queries, then `/weather clear`.
    #[test]
    fn rain_ends_by_itself_and_thunder_starts_alone_like_bds() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        for step in segment("weathercycle") {
            let output = h.run(op, &step.command);
            assert_eq!(output, step.output().unwrap(), "{}", step.command);
            for _ in 0..12 {
                tick_weather(h.world());
                h.world().resource_mut::<crate::ecs::TickCounter>().current += 1;
            }
            assert_eq!(
                events(&h.sent(op)),
                events(&step.packets),
                "{}",
                step.command
            );
        }
    }

    /// Rain and thunder both come and go within the longest pause and the
    /// longest rain.
    #[test]
    fn rain_and_thunder_come_and_go() {
        let mut rng = StdRng::seed_from_u64(7);
        let mut weather = Weather::default();
        let (mut rains, mut thunders) = (Vec::new(), Vec::new());
        for _ in 0..PAUSE.end() + RAIN.end() + 4 {
            weather = weather.step(&mut rng);
            for (seen, on) in [
                (&mut rains, weather.raining),
                (&mut thunders, weather.thundering),
            ] {
                if seen.last() != Some(&on) {
                    seen.push(on);
                }
            }
        }
        assert!(rains.starts_with(&[false, true, false]), "{rains:?}");
        assert!(thunders.starts_with(&[false, true, false]), "{thunders:?}");
    }

    #[test]
    fn the_countdown_stands_still_while_the_rule_is_off() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        h.run(op, "/gamerule doweathercycle false");
        h.run(op, "/weather rain 3");
        for _ in 0..10 {
            tick_weather(h.world());
        }
        assert_eq!(
            *h.world().resource::<Weather>(),
            Weather::lasting(WeatherState::Rain, 3)
        );
        h.sent(op);
        h.run(op, "/gamerule doweathercycle true");
        for _ in 0..3 {
            assert!(h.world().resource::<Weather>().raining);
            tick_weather(h.world());
        }
        assert!(!h.world().resource::<Weather>().raining);
        assert_eq!(events(&h.sent(op)), [(3003, i32::MIN)]);
    }

    #[test]
    fn a_slept_through_night_ends_the_storm_unless_the_cycle_is_off() {
        for (rule, still) in [("true", false), ("false", true)] {
            let mut h = Harness::new();
            let op = h.player("Op", true);
            h.run(op, &format!("/gamerule doweathercycle {rule}"));
            h.run(op, "/weather thunder");
            night_passed(h.world());
            tick_weather(h.world());
            let weather = *h.world().resource::<Weather>();
            assert_eq!((weather.raining, weather.thundering), (still, still));
        }
    }
}
