//! `player_idle_timeout`: who does nothing for so long is kicked.

use super::*;
use crate::command::exec::Kicked;
use crate::ecs::resources::RealTime;
use crate::server::game::ServerConfigResource;
use jolyne::valentine::types::{EnumsConnectionDisconnectFailReason, Vec2};
use std::time::Duration;

fn input(yaw: f32) -> PlayerAuthInputPacket {
    let position = reported(HOME);
    PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        player_rotation: Vec2 { x: 0.0, y: yaw },
        ..Default::default()
    }
}

/// A second of ticks at `minute`, the client sending the same input in each.
fn second(h: &mut Harness, minute: u64, yaw: f32) {
    for _ in 0..20 {
        let time = Duration::from_secs(minute * 60);
        h.world().resource_mut::<RealTime>().measure(time);
        h.route(input(yaw));
        h.tick();
    }
}

fn kicked(h: &mut Harness) -> bool {
    let player = h.player;
    h.world().get::<Kicked>(player).is_some()
}

#[test]
fn who_does_nothing_for_the_timeout_is_kicked() {
    let mut h = harness(Difficulty::Peaceful);
    // Without a timeout nobody is.
    second(&mut h, 10, 0.0);
    second(&mut h, 1000, 0.0);
    assert!(!kicked(&mut h));

    h.world()
        .resource_mut::<ServerConfigResource>()
        .0
        .player_idle_timeout = 5;
    second(&mut h, 1010, 0.0);
    second(&mut h, 1014, 0.0);
    assert!(!kicked(&mut h), "four minutes");
    // Looking around starts the time anew.
    second(&mut h, 1014, 30.0);
    second(&mut h, 1018, 30.0);
    assert!(!kicked(&mut h), "four minutes after it turned");
    h.drain();
    second(&mut h, 1020, 30.0);
    assert!(kicked(&mut h), "six minutes after it turned");
    let reasons: Vec<_> = h
        .drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::DisconnectPacket(goodbye) => Some(goodbye.reason),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasons,
        [EnumsConnectionDisconnectFailReason::Kickedforidle]
    );
}
