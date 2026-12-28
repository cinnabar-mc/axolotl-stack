//! `/speed [multiplier]` and `/speed reset`: how fast the player that runs it walks and
//! flies. Ours, no command of BDS: it is for tests, such as how fast chunks load.
//!
//! - A **walk** is as fast as the movement attribute says, which gets one more modifier.
//! - A **flight** is a velocity (`SetActorMotion`) for every input that is played, from its
//!   keys and yaw, while the client's own flying speeds are 0. By those it would speed up
//!   and drift for as long as at the normal speed, over many times the way.
//! - The **server's copy** takes such a player at its word, as a flying one
//!   ([`PlayerSpeed::reach`]).
//!
//! The speed lasts until the player leaves. It gives nobody a flight: that is the game
//! mode's.

use crate::command::prelude::*;
use crate::entity::components::{GameMode, Player, PlayerSession, PlayerState, RuntimeEntityId};
use crate::entity::definition::attributes::WireModifier;
use crate::entity::player_life::authority::MAX_TRUSTED_MOVE;
use crate::server::game::client_packets::permissions::Ability;
use crate::server::game::join::player_abilities;
use bevy_ecs::prelude::Component;
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsPlayerAuthInputPacketPayloadInputData as Flag, PlayerInputTick,
    SerializedAbilitiesDataSerializedLayer, Vec3,
};
use jolyne::valentine::{McpePacket, PlayerAuthInputPacket, SetActorMotionPacket};

/// Blocks a second at the normal speed: a flight at the ability's 0.05 and a walk at the
/// attribute's 0.1, once neither gets faster.
const FLIGHT: f32 = 10.89;
const WALK: f32 = 4.317;
const TICKS_PER_SECOND: f32 = 20.0;

/// The inputs a client may be behind by when its speed changes: a second.
const LATE: u8 = 20;

overloads! {
    pub enum SpeedArgs for "speed" {
        0 => Reset { reset: EnumValue },
        1 => Set { multiplier: Option<f32> },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: SpeedArgs) -> CommandResult {
    let multiplier = match args {
        SpeedArgs::Reset { .. } => 1.0,
        SpeedArgs::Set { multiplier } => multiplier.unwrap_or(1.0),
    };
    // The parser takes no number that is not finite, and a step is shorter than the
    // multiplier, so every other one fits a motion packet.
    if multiplier <= 0.0 {
        return failure!("The speed multiplier must be above 0");
    }
    let player = ctx.source.actor();
    let Some(player) = player.filter(|actor| ctx.get::<Player>(*actor).is_some()) else {
        return failure!("Only players can change their speed");
    };
    ctx.at(player, |world, player| {
        set_speed(world, player, multiplier);
    });
    if multiplier == 1.0 {
        return success!("Speed reset to normal walking and flight");
    }
    success!(format!(
        "Speed x{multiplier}: flying {:.1} blocks/s, walking about {:.1} blocks/s",
        FLIGHT * multiplier,
        WALK * multiplier
    ))
}

/// Gives `player` the speed and tells its client. The attribute follows at the end of the
/// tick (`attributes::sync_player_attributes`).
fn set_speed(world: &mut World, player: Entity, multiplier: f32) {
    let mut speed = world
        .get::<PlayerSpeed>(player)
        .copied()
        .unwrap_or_default();
    let was = speed.multiplier;
    speed.change(multiplier);
    world.entity_mut(player).insert(speed);
    let (Some(session), Some(id), Some(abilities)) = (
        world.get::<PlayerSession>(player),
        world.get::<RuntimeEntityId>(player),
        player_abilities(world, player),
    ) else {
        return;
    };
    let _ = session.send(McpePacket::from(abilities));
    let flies = is_flying(world.get(player), world.get(player));
    if flies && multiplier == 1.0 && was != 1.0 {
        // The last velocity would carry it on.
        let _ = session.send(motion_packet(id.0, [0.0; 3]));
    }
}

/// Whether a player flies: a spectator always does.
pub(crate) fn is_flying(state: Option<&PlayerState>, mode: Option<&GameMode>) -> bool {
    state.is_some_and(|state| state.flying) || mode == Some(&GameMode::Spectator)
}

/// How many times faster than normal a player walks and flies.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct PlayerSpeed {
    multiplier: f32,
    /// The fastest its client may still go by, 1 or more, and the inputs left in which it
    /// may do so after a change.
    fastest: f32,
    late: u8,
}

impl Default for PlayerSpeed {
    fn default() -> Self {
        Self {
            multiplier: 1.0,
            fastest: 1.0,
            late: 0,
        }
    }
}

impl PlayerSpeed {
    fn change(&mut self, multiplier: f32) {
        if multiplier != self.multiplier {
            self.late = LATE;
        }
        self.multiplier = multiplier;
        self.fastest = self.fastest.max(multiplier);
    }

    /// An input was played.
    pub(crate) fn played(&mut self) {
        self.late = self.late.saturating_sub(1);
        if self.late == 0 {
            self.fastest = self.multiplier.max(1.0);
        }
    }

    /// How far an input may move the player, which is taken at its word; `None` at the
    /// normal speed, once its client goes by it.
    pub(crate) fn reach(&self) -> Option<f32> {
        (self.multiplier != 1.0 || self.late > 0).then_some(MAX_TRUSTED_MOVE * self.fastest)
    }

    /// What the speed does to the movement attribute. A client that starts or ends a sprint
    /// works its speed out from the modifiers, so the bare value would not last.
    pub(crate) fn modifier(&self) -> Option<WireModifier> {
        (self.multiplier != 1.0).then_some(WireModifier {
            id: "7d0f1f0e-5b0c-4c55-9d3a-6f2f0a6b7a11",
            name: "Speed command",
            amount: self.multiplier - 1.0,
            operation: 2,
            operand: 2,
            serializable: false,
        })
    }

    /// Puts the speed in the player's `UpdateAbilities`, whose last layer is the base. A
    /// player that flies is told that it does, or the packet would land it.
    pub(crate) fn show(&self, layers: &mut [SerializedAbilitiesDataSerializedLayer], flying: bool) {
        let Some(base) = layers.last_mut() else {
            return;
        };
        if flying {
            base.ability_values |= Ability::Flying.bit();
        }
        if self.multiplier != 1.0 {
            base.fly_speed = 0.0;
            base.vertical_fly_speed = 0.0;
        }
    }

    /// The velocity `input` gives a flying player; `None` at the normal speed.
    pub(crate) fn flight(&self, input: &PlayerAuthInputPacket) -> Option<[f32; 3]> {
        (self.multiplier != 1.0).then(|| velocity(input, flight_step(self.multiplier)))
    }
}

/// How far a flight goes in a tick.
fn flight_step(multiplier: f32) -> f32 {
    FLIGHT / TICKS_PER_SECOND * multiplier
}

/// The keys of `input` as a velocity: sideways up to `step` a tick, a stick pushed halfway
/// half of it, and as fast up or down with jump or sneak, not with both.
fn velocity(input: &PlayerAuthInputPacket, step: f32) -> [f32; 3] {
    let has = |flags: [Flag; 5]| flags.iter().any(|flag| input.input_data.contains(flag));
    let up = has([
        Flag::Jumping,
        Flag::JumpDown,
        Flag::JumpCurrentRaw,
        Flag::Ascend,
        Flag::WantUp,
    ]);
    let down = has([
        Flag::Sneaking,
        Flag::SneakDown,
        Flag::SneakCurrentRaw,
        Flag::Descend,
        Flag::WantDown,
    ]);
    let keys = &input.raw_move_vector;
    let share = step / keys.x.hypot(keys.y).max(1.0);
    let (strafe, forward) = (keys.x * share, keys.y * share);
    let (sin, cos) = input.player_rotation.y.to_radians().sin_cos();
    [
        cos * strafe - sin * forward,
        step * f32::from(i8::from(up) - i8::from(down)),
        sin * strafe + cos * forward,
    ]
}

/// The packet that gives the player `id` a velocity from now on, so it names no input
/// of the past that it would belong to.
pub(crate) fn motion_packet(id: i64, [x, y, z]: [f32; 3]) -> McpePacket {
    McpePacket::from(SetActorMotionPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: id as u64,
        },
        motion: Vec3 { x, y, z },
        tick: PlayerInputTick { inputtick: 0 },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::command::{CommandSource, execute};
    use jolyne::valentine::McpePacketData;
    use jolyne::valentine::types::Vec2;

    fn speed(h: &mut Harness, player: Entity) -> f32 {
        h.world()
            .get::<PlayerSpeed>(player)
            .map_or(1.0, |speed| speed.multiplier)
    }

    /// The flying speeds and the flying bit of the abilities sent, in order.
    fn abilities(sent: &[McpePacketData]) -> Vec<(f32, f32, bool)> {
        let layers = sent.iter().filter_map(|packet| match packet {
            McpePacketData::UpdateAbilitiesPacket(update) => update.data.layers.last(),
            _ => None,
        });
        layers
            .map(|base| {
                let flying = base.ability_values & Ability::Flying.bit() != 0;
                (base.fly_speed, base.vertical_fly_speed, flying)
            })
            .collect()
    }

    fn motions(sent: &[McpePacketData]) -> Vec<[f32; 3]> {
        sent.iter()
            .filter_map(|packet| match packet {
                McpePacketData::SetActorMotionPacket(p) => {
                    Some([p.motion.x, p.motion.y, p.motion.z])
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_speed_is_set_and_reset() {
        for reset in ["/speed", "/speed reset", "/speed 1"] {
            let mut h = Harness::new();
            let alice = h.player("Alice", true);
            let output = h.run(alice, "/speed 10");
            assert_eq!(
                output.messages[0].key,
                "Speed x10: flying 108.9 blocks/s, walking about 43.2 blocks/s"
            );
            assert!(output.is_success());
            assert_eq!(speed(&mut h, alice), 10.0);
            assert_eq!(abilities(&h.sent(alice)), [(0.0, 0.0, false)]);

            let output = h.run(alice, reset);
            assert_eq!(
                output,
                CommandOutput::success("Speed reset to normal walking and flight", vec![]),
                "{reset}"
            );
            assert_eq!(speed(&mut h, alice), 1.0, "{reset}");
            let sent = h.sent(alice);
            assert_eq!(abilities(&sent), [(0.05, 1.0, false)], "{reset}");
            assert_eq!(motions(&sent), [[0.0; 3]; 0], "it does not fly");
        }
    }

    /// Neither the command nor its reset lands who flies, and a reset ends the last velocity.
    #[test]
    fn a_flight_goes_on() {
        let mut h = Harness::new();
        let alice = h.player("Alice", true);
        h.world().entity_mut(alice).insert((
            GameMode::Creative,
            PlayerState {
                flying: true,
                ..Default::default()
            },
        ));
        h.run(alice, "/speed 4");
        let sent = h.sent(alice);
        assert_eq!(abilities(&sent), [(0.0, 0.0, true)]);
        assert_eq!(motions(&sent), [[0.0; 3]; 0]);
        h.run(alice, "/speed reset");
        let sent = h.sent(alice);
        assert_eq!(abilities(&sent), [(0.05, 1.0, true)]);
        assert_eq!(motions(&sent), [[0.0; 3]]);
    }

    #[test]
    fn what_is_no_speed_changes_nothing() {
        let mut h = Harness::new();
        let alice = h.player("Alice", true);
        h.run(alice, "/speed 12.5");
        h.sent(alice);
        // No `f32` is as small, nor as large.
        let least = format!("/speed 0.{}1", "0".repeat(46));
        let most = format!("/speed 1{}", "0".repeat(39));
        for line in [
            "/speed 0",
            "/speed -1",
            "/speed abc",
            "/speed NaN",
            "/speed inf",
            "/speed 5 more",
            "/speed reset more",
            &least,
            &most,
        ] {
            assert!(!h.run(alice, line).is_success(), "{line}");
            assert_eq!(speed(&mut h, alice), 12.5, "{line}");
            assert_eq!(h.sent(alice).len(), 0, "{line}");
        }
        for line in ["/speed 0.01", "/speed 500", "/speed 5000"] {
            assert!(h.run(alice, line).is_success(), "{line}");
        }
    }

    /// Operators only, with cheats only, and only somebody who can walk and fly.
    #[test]
    fn who_may_not_cheat_gets_no_speed() {
        let mut h = Harness::new();
        let [alice, bob] = [("Alice", true), ("Bob", false)].map(|(name, op)| h.player(name, op));
        let refused = h.run(bob, "/speed 10");
        assert_eq!(
            refused.messages[0].key,
            "commands.generic.error.permissions"
        );
        assert_eq!(speed(&mut h, bob), 1.0);
        // An operator may give it to another player, as with any command.
        assert!(h.run(alice, "/execute as Bob run speed 3").is_success());
        assert_eq!(speed(&mut h, bob), 3.0);
        assert_eq!(speed(&mut h, alice), 1.0);

        let console = execute(h.world(), CommandSource::server(), "speed 10");
        assert_eq!(
            console.messages[0].key,
            "Only players can change their speed"
        );

        let forbid = "changesetting allow-cheats false";
        assert!(execute(h.world(), CommandSource::server(), forbid).is_success());
        let refused = h.run(alice, "/speed 10");
        assert_eq!(refused.messages[0].key, "commands.generic.disabled");
        assert_eq!(speed(&mut h, alice), 1.0);
    }

    #[test]
    fn keys_and_yaw_steer_a_flight() {
        const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let none: &[Flag] = &[];
        for (keys, yaw, flags, expected) in [
            ([0.0, 1.0], 0.0, none, [0.0, 0.0, 1.0]),
            ([0.0, 1.0], -90.0, none, [1.0, 0.0, 0.0]),
            ([0.0, 1.0], 90.0, none, [-1.0, 0.0, 0.0]),
            ([1.0, 0.0], 90.0, none, [0.0, 0.0, 1.0]),
            ([0.0, -1.0], 180.0, none, [0.0, 0.0, 1.0]),
            ([0.25, 0.5], 0.0, none, [0.25, 0.0, 0.5]),
            ([1.0, 1.0], 0.0, none, [HALF, 0.0, HALF]),
            ([0.0, 0.0], 0.0, &[Flag::Jumping], [0.0, 1.0, 0.0]),
            ([0.0, 0.0], 0.0, &[Flag::SneakDown], [0.0, -1.0, 0.0]),
            ([0.0, 1.0], 0.0, &[Flag::WantUp], [0.0, 1.0, 1.0]),
            ([0.0, 0.0], 0.0, &[Flag::Jumping, Flag::Sneaking], [0.0; 3]),
            ([0.0, 0.0], 0.0, none, [0.0; 3]),
        ] {
            let input = PlayerAuthInputPacket {
                raw_move_vector: Vec2 {
                    x: keys[0],
                    y: keys[1],
                },
                player_rotation: Vec2 { x: 0.0, y: yaw },
                input_data: flags.to_vec(),
                ..Default::default()
            };
            let mut speed = PlayerSpeed::default();
            assert_eq!(speed.flight(&input), None, "the client flies by itself");
            for multiplier in [0.5, 10.0, 500.0] {
                speed.change(multiplier);
                let step = 0.5445 * multiplier;
                let went = speed.flight(&input).unwrap();
                for (went, expected) in went.into_iter().zip(expected) {
                    assert!(
                        (went - expected * step).abs() < 1.0e-5 * step,
                        "{keys:?} at {yaw}, {flags:?}: {went} is not {expected} x {step}"
                    );
                }
            }
        }
    }

    /// A client still flies at the speed it had when the server has changed it: it is
    /// followed for a second, then no farther than anybody.
    #[test]
    fn a_slower_speed_waits_for_the_client() {
        let mut speed = PlayerSpeed::default();
        assert_eq!(speed.reach(), None);
        speed.change(500.0);
        assert_eq!(speed.reach(), Some(32_000.0));
        for next in [2.0, 1.0] {
            speed.change(next);
            for _ in 0..LATE {
                assert_eq!(speed.reach(), Some(32_000.0), "x{next}");
                speed.played();
            }
            let after = (next != 1.0).then_some(64.0 * next);
            assert_eq!(speed.reach(), after, "x{next}");
            speed.change(500.0);
        }
        // Slower than normal is no reason to refuse what anybody may do.
        let mut slow = PlayerSpeed::default();
        slow.change(0.1);
        for _ in 0..LATE {
            slow.played();
        }
        assert_eq!(slow.reach(), Some(64.0));
    }
}
