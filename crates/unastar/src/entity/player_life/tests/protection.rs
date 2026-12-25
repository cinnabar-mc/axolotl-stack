//! The register of glitches and checks (`crate::protection`) through real
//! packets: each check in every tier and with its exception, and what
//! `on_violation` does to a client that goes on.

use super::authority::copy_feet;
use super::pvp::{attack_packet, input, route_from};
use super::*;
use crate::command::exec::Kicked;
use crate::command::{CommandSource, execute};
use crate::ecs::resources::RealTime;
use crate::entity::components::MainInventory;
use crate::protection::{Exception, Exploit, OnViolation, Protection, Tier};
use crate::server::game::ServerConfigResource;
use crate::server::game::client_packets::limits;
use jolyne::stream::transport::SendQueueProbe;
use jolyne::valentine::types::EnumsConnectionDisconnectFailReason;
use std::collections::VecDeque;
use std::time::Duration;

const ON_VIOLATION: [OnViolation; 3] = [OnViolation::Correct, OnViolation::Log, OnViolation::Kick];

fn protect(h: &mut Harness, protection: Protection) {
    h.world()
        .resource_mut::<ServerConfigResource>()
        .0
        .protection = protection;
}

fn allowing(exploit: Exploit) -> Protection {
    Protection::default().with([Exception {
        exploit,
        allowed: true,
    }])
}

fn kicked(h: &mut Harness) -> bool {
    let player = h.player;
    h.world().get::<Kicked>(player).is_some()
}

fn claim(feet: DVec3) -> PlayerAuthInputPacket {
    let position = reported(feet);
    PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        ..Default::default()
    }
}

/// One input claiming to stand at `feet`; whether the client is corrected.
fn corrected(h: &mut Harness, feet: DVec3) -> bool {
    h.route(claim(feet));
    h.tick();
    h.drain()
        .iter()
        .any(|packet| matches!(packet, McpePacketData::CorrectPlayerMovePredictionPacket(_)))
}

/// A client that says it is ten blocks up is corrected in every tier, as BDS
/// corrects it. With the exception it is believed like a flying player: not
/// 100 blocks away, not a position that is no number, and not after a
/// teleport, which it must follow.
#[test]
fn a_false_position_is_believed_only_by_exception() {
    let mut h = harness(Difficulty::Easy);
    let home = h.feet();
    let up = home + DVec3::Y * 10.0;
    for tier in Tier::ALL {
        protect(&mut h, Protection::of_tier(tier));
        h.put(home);
        // BDS corrects at most every sixth input.
        assert!((0..10).any(|_| corrected(&mut h, up)), "{tier}");
        assert!(h.feet().distance(up) > 9.0, "{tier}: at {}", h.feet());
    }

    protect(&mut h, allowing(Exploit::FalsePosition));
    h.put(home);
    assert!(!corrected(&mut h, up));
    assert!(h.feet().distance(up) < 1.0e-4, "at {}", h.feet());
    assert!(copy_feet(&mut h).distance(up) < 1.0e-4);
    for refused in [up + DVec3::X * 100.0, DVec3::new(f64::NAN, up.y, up.z)] {
        corrected(&mut h, refused);
        assert!(h.feet().distance(up) < 1.0e-4, "{refused}: at {}", h.feet());
    }
    let answer = execute(h.world(), CommandSource::server(), "tp Steve 4.5 16 8.5");
    assert!(answer.is_success(), "{answer:?}");
    let destination = h.feet();
    assert!(corrected(&mut h, up), "it has to follow the teleport");
    assert!(h.feet().distance(destination) < 1.0e-4, "at {}", h.feet());
}

/// Whatever follows, the client is corrected. It is kicked only if that is
/// configured and it goes on, and a client that stands still never is.
#[test]
fn a_client_that_goes_on_is_kicked_if_configured() {
    for on_violation in ON_VIOLATION {
        let mut h = harness(Difficulty::Easy);
        protect(&mut h, Protection::default().on_violation(on_violation));
        let home = h.feet();
        h.put(home);
        for _ in 0..100 {
            assert!(!corrected(&mut h, home), "{on_violation}: an honest client");
        }
        assert!(!kicked(&mut h), "{on_violation}: an honest client");

        let mut corrections = 0;
        let mut goodbyes = Vec::new();
        for _ in 0..60 {
            for _ in 0..12 {
                h.route(claim(home + DVec3::Y * 10.0));
            }
            h.tick();
            for packet in h.drain() {
                match packet {
                    McpePacketData::CorrectPlayerMovePredictionPacket(_) => corrections += 1,
                    McpePacketData::DisconnectPacket(goodbye) => goodbyes.push(goodbye.reason),
                    _ => {}
                }
            }
        }
        let borne = Exploit::FalsePosition.entry().tolerance.unwrap().strikes;
        assert!(corrections > borne, "{on_violation}: {corrections}");
        let expected: &[_] = if on_violation == OnViolation::Kick {
            &[EnumsConnectionDisconnectFailReason::Kicked]
        } else {
            &[]
        };
        assert_eq!(goodbyes, expected, "{on_violation}");
        assert_eq!(kicked(&mut h), on_violation == OnViolation::Kick);
    }
}

/// BDS hits nobody 8 blocks away (its reach is 6.7), so no tier does, and only
/// the exception does. Without it, a client that goes on trying is kicked.
#[test]
fn a_distant_hit_lands_only_by_exception() {
    let far = HOME + DVec3::Z * 8.0;
    let mut h = harness(Difficulty::Normal);
    h.rules().natural_regeneration = false;
    let victim = join(&mut h.server, VIEWER, "Alex", far, None).entity;
    for (session, feet) in [(SESSION, HOME), (VIEWER, far)] {
        route_from(&mut h, session, input(feet, false, &[]));
    }
    h.ticks(2);
    let attack = |h: &mut Harness| {
        let attacker = h.player;
        let packet = attack_packet(h, attacker, VIEWER);
        route_from(h, SESSION, packet);
        route_from(h, SESSION, input(HOME, false, &[]));
        h.tick();
        h.world().get::<Health>(victim).unwrap().current
    };
    for tier in Tier::ALL {
        protect(&mut h, Protection::of_tier(tier));
        assert_eq!(attack(&mut h), 20.0, "{tier}");
    }
    protect(&mut h, allowing(Exploit::DistantHits));
    let hurt = attack(&mut h);
    assert!(hurt < 20.0);
    protect(
        &mut h,
        Protection::default().on_violation(OnViolation::Kick),
    );
    let borne = Exploit::DistantHits.entry().tolerance.unwrap().strikes;
    for _ in 0..borne {
        assert_eq!(attack(&mut h), hurt);
    }
    assert!(!kicked(&mut h));
    attack(&mut h);
    assert!(kicked(&mut h));
}

/// A survival player that asks for items of the creative menu.
fn creative_request() -> jolyne::valentine::ItemStackRequestPacket {
    use jolyne::valentine::*;
    type Action = ItemStackRequestPacketDataRequestDataActionsItem;
    ItemStackRequestPacket {
        requests: vec![ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id: -1 },
            actions: vec![Action::CraftCreativeActionData(
                ItemStackRequestCerealCraftCreativeActionData {
                    actiontype: EnumsItemStackRequestActionType::Craftcreative,
                    creative_item_net_id: 1,
                    numberofrequestedcrafts: 1,
                    ..Default::default()
                },
            )],
            ..Default::default()
        }],
    }
}

/// Requests for items the player may not have have no switch: with everything
/// open that can be open they are refused too. They only count.
#[test]
fn no_setting_grants_a_false_item_request() {
    use jolyne::valentine::EnumsItemStackNetResult as Answer;
    let mut h = harness(Difficulty::Easy);
    let open = Protection::loosest();
    for protection in Tier::ALL.map(Protection::of_tier).into_iter().chain([open]) {
        protect(&mut h, protection);
        h.route(creative_request());
        h.tick();
        let answers: Vec<Answer> = h
            .drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::ItemStackResponsePacket(answer) => Some(answer.responses),
                _ => None,
            })
            .flatten()
            .map(|answer| answer.result)
            .collect();
        assert_eq!(answers.len(), 1, "{protection:?}");
        assert_ne!(answers[0], Answer::Success, "{protection:?}");
        let player = h.player;
        let inventory = &h.world().get::<MainInventory>(player).unwrap().0;
        assert!((0..36).all(|slot| inventory.item(slot).is_none_or(|stack| stack.is_empty())));
    }

    protect(&mut h, open.on_violation(OnViolation::Kick));
    let borne = Exploit::FalseItemRequests
        .entry()
        .tolerance
        .unwrap()
        .strikes;
    for _ in 0..=borne {
        h.route(creative_request());
    }
    h.tick();
    assert!(kicked(&mut h));
}

/// Picks of blocks out of reach pick nothing whatever is configured, and count.
#[test]
fn picks_from_afar_are_counted() {
    use jolyne::valentine::BlockPickRequestPacket;
    use jolyne::valentine::types::BlockPos;
    let mut h = harness(Difficulty::Easy);
    let kick = Protection::loosest().on_violation(OnViolation::Kick);
    protect(&mut h, kick);
    let borne = Exploit::DistantUse.entry().tolerance.unwrap().strikes;
    let mut picks = |away: i32| {
        for _ in 0..=borne {
            h.route(BlockPickRequestPacket {
                position: BlockPos {
                    x: HOME.x as i32 + away,
                    y: HOME.y as i32 - 1,
                    z: HOME.z as i32,
                },
                with_data: false,
                max_slots: 9,
            });
        }
        h.tick();
        kicked(&mut h)
    };
    assert!(!picks(2), "a pick in reach");
    assert!(picks(40));
}

/// How much of a client the others hear is the same whatever is configured.
/// One that floods them is kicked if that is.
#[test]
fn no_setting_lifts_the_relay_budget() {
    let mut h = harness(Difficulty::Easy);
    let player = h.player;
    let flood = |h: &mut Harness| {
        (0..1000)
            .filter(|_| limits::take(h.world(), player, 0))
            .count() as i64
    };
    let open = Protection::loosest();
    for protection in Tier::ALL.map(Protection::of_tier).into_iter().chain([open]) {
        protect(&mut h, protection);
        assert_eq!(flood(&mut h), limits::RELAY_BURST, "{protection:?}");
        // Until the budget is full again.
        h.ticks((limits::RELAY_BURST / limits::RELAY_PER_TICK) as usize + 1);
        assert!(!kicked(&mut h));
    }
    protect(&mut h, open.on_violation(OnViolation::Kick));
    flood(&mut h);
    h.tick();
    assert!(kicked(&mut h));
}

/// The client of [`Harness::player`], half a round trip away: it moves by the
/// simulation a vanilla client's movement matches, does what the server tells it
/// when that arrives, and its inputs arrive later still.
struct Delayed {
    body: unastar_rules::movement::Body,
    tick: u64,
    inputs: VecDeque<(u64, PlayerAuthInputPacket)>,
    packets: VecDeque<(u64, McpePacketData)>,
    corrections: u32,
}

impl Delayed {
    /// Ticks one way: 100 ms.
    const WAY: u64 = 2;

    fn of(h: &mut Harness) -> Self {
        let player = h.player;
        h.server.attach_send_queue(
            player,
            SendQueueProbe::new(|| 0).with_round_trip(|| Some(Duration::from_millis(200))),
        );
        let motion = h
            .world()
            .get::<crate::entity::player_life::authority::PlayerMotion>(player)
            .unwrap();
        Self {
            body: motion.body,
            tick: 0,
            inputs: VecDeque::new(),
            packets: VecDeque::new(),
            corrections: 0,
        }
    }

    fn step(&mut self, h: &mut Harness) -> PlayerAuthInputPacket {
        let still = unastar_rules::movement::Controls::default();
        h.predict(&mut self.body, &still, self.tick)
    }

    /// One tick of the client and of the server.
    fn tick(&mut self, h: &mut Harness) {
        self.tick += 1;
        while let Some((_, packet)) = self.packets.pop_front_if(|(due, _)| *due <= self.tick) {
            match packet {
                McpePacketData::SetActorMotionPacket(push)
                    if push.target_runtime_id.actor_runtime_id == SESSION =>
                {
                    self.body.velocity = [push.motion.x, push.motion.y, push.motion.z];
                }
                McpePacketData::CorrectPlayerMovePredictionPacket(to) => {
                    self.corrections += 1;
                    self.body.feet = [
                        to.pos.x,
                        to.pos.y - unastar_rules::movement::NETWORK_OFFSET,
                        to.pos.z,
                    ];
                    self.body.velocity = [to.pos_delta.x, to.pos_delta.y, to.pos_delta.z];
                    self.body.on_ground = to.on_ground;
                    // It goes through its inputs since then again.
                    for _ in to.tick.inputtick + 1..self.tick {
                        self.step(h);
                    }
                }
                _ => {}
            }
        }
        let input = self.step(h);
        self.inputs.push_back((self.tick + Self::WAY, input));
        while let Some((_, input)) = self.inputs.pop_front_if(|(due, _)| *due <= self.tick) {
            h.route(input);
        }
        h.tick();
        let due = self.tick + Self::WAY;
        self.packets
            .extend(h.drain().into_iter().map(|packet| (due, packet)));
    }
}

/// What an attacker does to the player, from one side and then the other.
type Attack = fn(&mut Harness, f64);

fn punch(h: &mut Harness, side: f64) {
    let player = h.player;
    let from = h.world().get::<Position>(player).unwrap().0 + DVec3::X * side;
    h.world().get_mut::<Health>(player).unwrap().current = 20.0;
    crate::entity::player_life::hurt::hurt_player(
        h.world(),
        player,
        &Hit {
            damage: 1.0,
            cause: ActorDamageCause::EntityAttack,
            attacker: None,
            by_player: true,
            knockback_from: Some(from),
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
}

/// The push of a wind charge.
fn blow(h: &mut Harness, side: f64) {
    let player = h.player;
    let push = DVec3::new(0.8 * side, 0.6, 0.0);
    crate::entity::player_life::hurt::push_player(h.world(), player, push);
}

/// Pistons fill the player's place, and the next time they clear it.
fn shove(h: &mut Harness, _: f64) {
    around_feet(h, 1, *blocks::STONE);
}

fn clear(h: &mut Harness, _: f64) {
    around_feet(h, 3, *blocks::AIR);
}

fn around_feet(h: &mut Harness, reach: i32, block: u32) {
    let feet = h.feet().floor().as_ivec3();
    for x in -reach..=reach {
        let at = feet + IVec3::X * x;
        if (-15..=30).contains(&at.x) && at.y >= GROUND as i32 {
            h.set_block(at, block);
        }
    }
}

/// Nobody gets another player kicked: an honest client 200 ms away that is
/// attacked every 10 ticks, for a minute at least and until it was corrected more
/// often than a cheater is borne, stays.
#[test]
fn an_attacked_player_is_not_kicked() {
    let attacks: [(&str, &[Attack]); 2] =
        [("hits", &[punch]), ("all", &[punch, blow, shove, clear])];
    for (name, attacks) in attacks {
        let mut h = harness(Difficulty::Easy);
        h.rules().natural_regeneration = false;
        protect(
            &mut h,
            Protection::default().on_violation(OnViolation::Kick),
        );
        let borne = Exploit::FalsePosition.entry().tolerance.unwrap().strikes;
        let mut client = Delayed::of(&mut h);
        for tick in 0..6000 {
            if tick >= 1200 && client.corrections > borne {
                break;
            }
            if tick % 10 == 0 {
                let turn = tick / 10;
                let side = if turn / attacks.len() % 2 == 0 {
                    1.0
                } else {
                    -1.0
                };
                attacks[turn % attacks.len()](&mut h, side);
            }
            client.tick(&mut h);
            assert!(!kicked(&mut h), "{name}: tick {tick}");
        }
        assert!(client.corrections > borne, "{name}: {}", client.corrections);
    }
}

/// Ticks for a minute of a break that takes longer, `inputs` arriving in every
/// tick of `length`; whether the miner is kicked.
fn mines(inputs: usize, length: Duration) -> bool {
    use crate::entity::components::BreakingState;
    let mut h = harness(Difficulty::Easy);
    protect(
        &mut h,
        Protection::default().on_violation(OnViolation::Kick),
    );
    let home = h.feet();
    let ore = home.floor().as_ivec3() + IVec3::X * 2;
    let obsidian = blocks::get_block_id("minecraft:obsidian");
    h.set_block(ore, obsidian);
    let player = h.player;
    h.world()
        .get_mut::<BreakingState>(player)
        .unwrap()
        .start(ore.into(), obsidian, 1, 0.001);
    let start = h.world().resource::<RealTime>().now();
    for tick in 1..=(60_000 / length.as_millis() as u32) {
        for _ in 0..inputs {
            h.route(claim(home));
        }
        h.world()
            .resource_mut::<RealTime>()
            .measure(start + length * tick);
        h.tick();
        h.drain();
        if kicked(&mut h) {
            return true;
        }
    }
    let state = h.world().get::<BreakingState>(player).unwrap();
    assert!(state.is_breaking(), "it mined all the time");
    false
}

/// A server that skips ticks refuses inputs of honest miners, 20 a second
/// each, and blames none. A client four times as fast is kicked.
#[test]
fn a_slow_server_kicks_no_miner() {
    assert!(!mines(1, Duration::from_millis(50)));
    assert!(!mines(2, Duration::from_millis(100)));
    assert!(!mines(4, Duration::from_millis(200)));
    assert!(mines(4, Duration::from_millis(50)));
}
