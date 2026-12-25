//! The respawn screen replayed against BDS 1.26.51: every death of
//! `testdata/bds-1.26.51-respawn.json` set up as `respawn.txt` had it, the
//! `Respawn` packets our server sends compared with BDS's.

use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsPlayerActionType, EnumsPlayerPositionModeComponentPositionMode,
    EnumsPlayerRespawnState, Vec3,
};
use jolyne::valentine::{McpePacket, McpePacketData, PlayerActionPacket, RespawnPacket};
use serde::Deserialize;

use super::OneColumn;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::Position;
use crate::entity::player_life::Dead;
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::player_life::respawn::{PlayerSpawnPoint, standing_in};
use crate::server::game::capture_replay::{Replay, SESSION};
use crate::storage::ChunkColumn;
use crate::world::ecs::{ChunkManager, world_to_chunk_coords};

const FIXTURE: &str = include_str!("../testdata/bds-1.26.51-respawn.json");

#[derive(Debug, Deserialize)]
struct Fixture {
    deaths: Vec<Death>,
}

#[derive(Debug, Deserialize)]
struct Death {
    line: u32,
    feet: [f64; 3],
    point: Option<[i32; 3]>,
    blocked: bool,
    immediate: bool,
    respawns: Vec<Sent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
struct Sent {
    state: State,
    position: [f32; 3],
}

/// The `Respawn` states the server sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
enum State {
    Searchingforspawn,
    Readytospawn,
}

impl State {
    fn of(state: EnumsPlayerRespawnState) -> Option<Self> {
        match state {
            EnumsPlayerRespawnState::Searchingforspawn => Some(Self::Searchingforspawn),
            EnumsPlayerRespawnState::Readytospawn => Some(Self::Readytospawn),
            _ => None,
        }
    }
}

fn sent(packets: &[McpePacketData]) -> Vec<Sent> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::RespawnPacket(respawn) => Some(Sent {
                state: State::of(respawn.state)?,
                position: [respawn.position.x, respawn.position.y, respawn.position.z],
            }),
            _ => None,
        })
        .collect()
}

/// `Respawn` client-ready-to-spawn.
fn client_ready() -> McpePacket {
    RespawnPacket {
        position: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        state: EnumsPlayerRespawnState::Clientreadytospawn,
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: SESSION,
        },
    }
    .into()
}

/// `PlayerAction` respawn.
fn respawn_action() -> McpePacket {
    PlayerActionPacket {
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: SESSION,
        },
        action: EnumsPlayerActionType::Respawn,
        face: -1,
        ..Default::default()
    }
    .into()
}

#[test]
fn the_respawn_screen_answers_like_bds() {
    let fixture: Fixture = serde_json::from_str(FIXTURE).expect("the respawn fixture parses");
    let mut checked = 0;
    for death in &fixture.deaths {
        let mut h = Replay::new();
        let player = h.player;
        h.world()
            .resource_mut::<crate::world::rules::GameRules>()
            .do_immediate_respawn = death.immediate;
        let eye = DVec3::from_array(death.feet) + DVec3::Y * PLAYER_EYE_HEIGHT;
        h.world().get_mut::<Position>(player).unwrap().0 = eye;
        if let Some(mut motion) = h.world().get_mut::<PlayerMotion>(player) {
            motion.placed(eye);
        }
        if let Some(point) = death.point {
            let block = IVec3::from_array(point);
            h.world()
                .entity_mut(player)
                .insert(PlayerSpawnPoint::at(standing_in(block)));
            if death.blocked {
                h.set(block, "minecraft:stone");
                h.set(block + IVec3::Y, "minecraft:stone");
            }
        }
        h.drain();
        crate::entity::player_life::kill_player(h.world(), player);
        h.tick();
        let at_death = sent(&h.drain());
        assert_eq!(
            at_death,
            death.respawns[..1],
            "line {} at the death",
            death.line
        );
        h.route(client_ready());
        h.tick();
        let answer = sent(&h.drain());
        assert_eq!(answer.len(), 2, "line {}", death.line);
        assert_eq!(
            answer[0], death.respawns[1],
            "line {} searching",
            death.line
        );
        // BDS spreads world spawns around the spawn (`spawnRadius`); only a
        // player's own point is compared.
        if death.point.is_some() {
            assert_eq!(answer[1], death.respawns[2], "line {} ready", death.line);
        } else {
            assert_eq!(answer[1].state, State::Readytospawn, "line {}", death.line);
        }
        assert!(h.world().get::<Dead>(player).is_none());
        checked += 1;
    }
    assert_eq!(checked, 6);
}

/// Whichever request comes first is answered, once, however often and on
/// however many ticks the client asks.
#[test]
fn either_request_is_answered_once() {
    type Requests<'a> = &'a [fn() -> McpePacket];
    let requests: [(&str, Requests<'_>); 6] = [
        ("ready", &[client_ready]),
        ("action", &[respawn_action]),
        ("ready, action", &[client_ready, respawn_action]),
        ("action, ready", &[respawn_action, client_ready]),
        ("ready twice", &[client_ready, client_ready]),
        ("action twice", &[respawn_action, respawn_action]),
    ];
    for (name, requests) in requests {
        for same_tick in [true, false] {
            let mut h = Replay::new();
            let player = h.player;
            crate::entity::player_life::kill_player(h.world(), player);
            h.tick();
            h.drain();
            for request in requests {
                h.route(request());
                if !same_tick {
                    h.tick();
                }
            }
            h.tick();
            let packets = h.drain();
            let answer: Vec<State> = sent(&packets).iter().map(|sent| sent.state).collect();
            assert_eq!(
                answer,
                [State::Searchingforspawn, State::Readytospawn],
                "{name}, in one tick: {same_tick}"
            );
            let moved = packets
                .iter()
                .filter(|packet| {
                    matches!(packet, McpePacketData::MovePlayerPacket(moved)
                        if moved.position_mode
                            == EnumsPlayerPositionModeComponentPositionMode::Respawn)
                })
                .count();
            assert_eq!(moved, 1, "{name}, in one tick: {same_tick}");
            assert!(h.world().get::<Dead>(player).is_none());
        }
    }
}

/// A point in a column no player sees is looked at once the column is
/// loaded: the player never comes back inside its blocks.
#[test]
fn a_blocked_point_far_away_moves_the_player_up_too() {
    let block = IVec3::new(1000, -60, 1000);
    let pos = world_to_chunk_coords(block.x, block.z);
    let stone = crate::registry::BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:stone")
        .unwrap();
    let mut chunk = crate::world::Chunk::new(pos.0, pos.1);
    chunk.set_block(8, -60, 8, stone);
    chunk.set_block(8, -59, 8, stone);
    let mut h = Replay::new();
    h.world()
        .resource_mut::<ChunkManager>()
        .set_provider(Arc::new(OneColumn {
            pos,
            column: Some(ChunkColumn::new(chunk)),
        }));
    let player = h.player;
    h.world()
        .entity_mut(player)
        .insert(PlayerSpawnPoint::at(standing_in(block)));
    crate::entity::player_life::kill_player(h.world(), player);
    h.tick();
    h.drain();
    h.route(client_ready());
    // The column loads on background workers.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut packets = Vec::new();
    while h.world().get::<Dead>(player).is_some() {
        assert!(Instant::now() < deadline, "the player never respawned");
        h.tick();
        packets.extend(h.drain());
        std::thread::sleep(Duration::from_millis(1));
    }
    let room = standing_in(block + IVec3::Y * 2);
    assert_eq!(h.world().get::<Position>(player).unwrap().0, room);
    let answer = sent(&packets);
    assert_eq!(answer.len(), 2, "{answer:?}");
    // Searching names the point's own block.
    assert_eq!(answer[0].position, block.as_vec3().to_array());
    assert_eq!(answer[1].position[0], room.x as f32);
    assert!((answer[1].position[1] - room.y as f32).abs() < 1.0e-3);
}

/// A player whose bed is gone hears of a search at the bed's point, then of one for
/// the world spawn.
#[test]
fn a_respawn_at_a_lost_bed_searches_there_first() {
    let point = IVec3::new(5, -60, -4);
    let mut h = Replay::new();
    let player = h.player;
    h.world().entity_mut(player).insert(PlayerSpawnPoint {
        position: standing_in(point),
        bed: Some(point + IVec3::X),
    });
    crate::entity::player_life::kill_player(h.world(), player);
    h.tick();
    h.drain();
    h.route(client_ready());
    h.tick();
    let answer = sent(&h.drain());
    let search = |position: [f32; 3]| Sent {
        state: State::Searchingforspawn,
        position,
    };
    assert_eq!(answer.len(), 3, "{answer:?}");
    assert_eq!(answer[0], search(point.as_vec3().to_array()));
    assert_eq!(answer[1], search([0.0, 32767.0, 0.0]));
    assert_eq!(answer[2].state, State::Readytospawn);
    assert!(h.world().get::<Dead>(player).is_none());
}
