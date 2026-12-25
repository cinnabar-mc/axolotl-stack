//! The register of glitches and checks (`crate::protection`) through real
//! packets: each check in every tier and with its exception, and what
//! `on_violation` does to a client that goes on.

use super::authority::copy_feet;
use super::pvp::{attack_packet, input, route_from};
use super::*;
use crate::command::exec::Kicked;
use crate::command::{CommandSource, execute};
use crate::entity::components::MainInventory;
use crate::protection::{Exception, Exploit, OnViolation, Protection, Tier};
use crate::server::game::ServerConfigResource;
use crate::server::game::client_packets::limits;
use jolyne::valentine::types::EnumsConnectionDisconnectFailReason;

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
