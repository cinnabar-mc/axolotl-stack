//! What applying packets in order costs: tick time with many players.
//!
//! Ignored by default; run in release:
//!
//! ```sh
//! cargo test -p unastar --release --lib packet_order_bench -- --ignored --nocapture
//! ```
//!
//! Every tick each player sends one `PlayerAuthInput`, routed like the network task routes
//! it, and before it what its [`Load`] says. Reported per load and player count: the
//! median and the slowest tick (routing included), the median packet stage
//! (`PacketApplySet`), and per tick the packets sent and what the players did.

use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use bytes::BytesMut;
use glam::DVec3;
use jolyne::valentine::types::{
    EnumsItemUseInventoryTransactionActionType as Used,
    EnumsItemUseOnActorInventoryTransactionActionType as OnActor,
    InventoryTransactionPacketTransaction as Transaction, ItemUseInventoryTransaction,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{
    ActorRuntimeId, BorrowedMcpePacket, CerealizerNetworkItemStackDescriptorSerializedData,
    EnumsClientPlayMode, EnumsInputMode, EnumsNewInteractionModel,
    EnumsPlayerAuthInputPacketPayloadInputData as Flag, InventoryTransactionPacket, McpePacket,
    McpePacketArgs, McpePacketData, MobEquipmentPacket, PlayerAuthInputPacket, PlayerInputTick,
    Vec2, Vec3,
};

use crate::ecs::PacketApplySet;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{GameMode, Health, MainInventory};
use crate::item::test_support::stack;
use crate::network::inbound::MAX_PACKETS_PER_SESSION_PER_TICK;
use crate::registry::block::BlockNetworkIds;
use crate::server::game::inventory::wire_item;
use crate::server::game::{GameServer, PlayerSpawnData, ServerConfig};

const WARMUP_TICKS: usize = 40;
const MEASURED_TICKS: usize = 200;

/// Start and end of this tick's packet stage.
#[derive(Resource, Default)]
struct StageClock {
    start: Option<Instant>,
    spent: Duration,
}

fn stage_start(mut clock: ResMut<StageClock>) {
    clock.start = Some(Instant::now());
}

fn stage_end(mut clock: ResMut<StageClock>) {
    if let Some(start) = clock.start.take() {
        clock.spent = start.elapsed();
    }
}

/// What the players of a run do besides their inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Load {
    /// Nothing: they stand.
    Stand,
    /// They walk to and fro.
    Walk,
    /// They walk and switch the hotbar slot before every input, so that no two players'
    /// moves can share a run of the movement system.
    Switch,
    /// They walk and scroll over eight slots before every input: more switches than their
    /// viewers are told of one by one.
    Scroll,
    /// They walk, and each attacks its neighbour, switches away and back and clicks on a
    /// block before every input.
    Fight,
    /// They walk; every tenth sends as many packets as a session may in a tick, switches
    /// and inputs in turn: each pair costs a pass of its own.
    Hostile,
}

struct Players {
    server: GameServer,
    sessions: Vec<(u64, glam::DVec3)>,
    receivers: Vec<tokio::sync::mpsc::Receiver<McpePacket>>,
}

fn players(count: usize) -> Players {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(4),
        max_players: count.max(1) as u32,
        ..ServerConfig::default()
    });
    let mut sessions = Vec::new();
    let mut receivers = Vec::new();
    for i in 0..count {
        let session = 1000 + i as u64;
        let (outbound_tx, rx) = tokio::sync::mpsc::channel(1 << 16);
        // A grid of players two blocks apart on the platform.
        let feet = DVec3::new(
            (i % 16) as f64 * 2.0 + 0.5,
            -60.0,
            (i / 16) as f64 * 2.0 + 0.5,
        );
        let player = server
            .spawn_player(PlayerSpawnData {
                session_id: session,
                display_name: format!("Bench{i}"),
                xuid: None,
                uuid: Some(format!("00000000-0000-0000-0000-{session:012}")),
                runtime_id: session as i64,
                position: feet + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT,
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            })
            .expect("bench player spawns");
        let world = server.ecs.world_mut();
        world.entity_mut(player).insert((
            GameMode::Survival,
            // Nobody dies in the measured time.
            Health {
                current: 1e6,
                max: 1e6,
            },
        ));
        let mut main = world.get_mut::<MainInventory>(player).unwrap();
        let blocks = stack("minecraft:cobblestone", 64);
        main.0.set_item(0, blocks).unwrap();
        sessions.push((session, feet + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT));
        receivers.push(rx);
    }
    let world = server.ecs.world_mut();
    world.init_resource::<StageClock>();
    let schedule = server.ecs.schedule_mut();
    schedule.add_systems(stage_start.before(PacketApplySet));
    schedule.add_systems(
        stage_end
            .after(PacketApplySet)
            .before(crate::ecs::PhysicsSet),
    );
    Players {
        server,
        sessions,
        receivers,
    }
}

fn input(position: DVec3, tick: u64) -> McpePacket {
    McpePacket::from(PlayerAuthInputPacket {
        player_rotation: Vec2 { x: 0.0, y: -90.0 },
        player_head_rotation: -90.0,
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        move_vector: Vec2 { x: 0.0, y: 0.0 },
        input_data: vec![Flag::Verticalcollision],
        input_mode: EnumsInputMode::Mouse,
        play_mode: EnumsClientPlayMode::Normal,
        new_interaction_model: EnumsNewInteractionModel::Crosshair,
        client_tick: PlayerInputTick { inputtick: tick },
        ..Default::default()
    })
}

fn hotbar(runtime_id: u64, slot: u8) -> McpePacket {
    McpePacket::from(MobEquipmentPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id,
        },
        slot,
        selected_slot: slot,
        container_id: 0,
        ..Default::default()
    })
}

fn attack(target: u64, eye: DVec3) -> McpePacket {
    let mut attack = ItemUseOnActorInventoryTransaction {
        action_type: OnActor::Attack,
        slot: 0,
        item: cobblestone(),
        from_position: Vec3 {
            x: eye.x as f32,
            y: eye.y as f32,
            z: eye.z as f32,
        },
        ..Default::default()
    };
    attack.runtime_id.actor_runtime_id = target;
    transaction(Transaction::ItemUseOnActorInventoryTransaction(attack))
}

/// A block on the floor beside the player: placed, as far as the packet stage goes.
fn click(eye: DVec3) -> McpePacket {
    let mut click = ItemUseInventoryTransaction {
        action_type: Used::Place,
        face: 1,
        slot: 0,
        item: cobblestone(),
        ..Default::default()
    };
    click.position.x = eye.x.floor() as i32 + 1;
    click.position.y = -61;
    click.position.z = eye.z.floor() as i32;
    transaction(Transaction::ItemUseInventoryTransaction(Box::new(click)))
}

fn cobblestone() -> CerealizerNetworkItemStackDescriptorSerializedData {
    wire_item(&stack("minecraft:cobblestone", 64), BlockNetworkIds::Hashed).unwrap()
}

fn transaction(transaction: Transaction) -> McpePacket {
    McpePacket::from(InventoryTransactionPacket {
        transaction,
        ..Default::default()
    })
}

/// What player `i` of `sessions` sends in `tick`.
fn sends(load: Load, sessions: &[(u64, DVec3)], i: usize, tick: u64) -> Vec<McpePacketData> {
    let (session, at) = sessions[i];
    // A step of 0.08 blocks to and fro.
    let step = if load == Load::Stand || tick.is_multiple_of(2) {
        0.0
    } else {
        0.08
    };
    let position = at + DVec3::X * step;
    let input = || input(position, tick);
    let packets = match load {
        Load::Stand | Load::Walk => vec![input()],
        Load::Switch => vec![hotbar(session, (tick % 9) as u8), input()],
        Load::Scroll => (0..8)
            .map(|step| hotbar(session, ((tick + step) % 9) as u8))
            .chain([input()])
            .collect(),
        Load::Fight => {
            let (target, _) = sessions[if i.is_multiple_of(2) && i + 1 < sessions.len() {
                i + 1
            } else {
                i.saturating_sub(1)
            }];
            vec![
                attack(target, position),
                hotbar(session, 1),
                hotbar(session, 0),
                click(at),
                input(),
            ]
        }
        Load::Hostile if i.is_multiple_of(10) => (0..MAX_PACKETS_PER_SESSION_PER_TICK / 2)
            .flat_map(|pair| [hotbar(session, (pair % 9) as u8), input()])
            .collect(),
        Load::Hostile => vec![input()],
    };
    packets.into_iter().map(|packet| packet.data).collect()
}

fn borrowed(packet: &McpePacketData) -> BorrowedMcpePacket {
    let mut buf = BytesMut::new();
    packet.encode_inner(&mut buf, 0, 0).unwrap();
    BorrowedMcpePacket::decode_inner(&mut buf.freeze()).unwrap()
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

/// What a run took, in microseconds, and what came of a tick.
struct Measured {
    median: f64,
    slowest: f64,
    stage: f64,
    /// Packets to all players, those of them that show a hand, hurt events, and
    /// placements handed to the plugins, a tick.
    sent: [usize; 4],
}

fn measure(count: usize, load: Load) -> Measured {
    let mut bench = players(count);
    let mut ticks = Vec::new();
    let mut stages = Vec::new();
    let mut sent = [0; 4];
    for tick in 0..(WARMUP_TICKS + MEASURED_TICKS) as u64 {
        let packets: Vec<(u64, BorrowedMcpePacket)> = (0..count)
            .flat_map(|i| {
                let session = bench.sessions[i].0;
                sends(load, &bench.sessions, i, tick)
                    .into_iter()
                    .map(move |packet| (session, borrowed(&packet)))
            })
            .collect();
        let start = Instant::now();
        for (session, packet) in packets {
            bench.server.route_packet(session, McpePacketArgs, packet);
        }
        bench.server.tick();
        let elapsed = start.elapsed();
        // No plugin stage follows here, so the block clicked at stays free.
        let world = bench.server.ecs.world_mut();
        let events = world.resource_mut::<EventBuffer>().drain();
        let placed = events
            .iter()
            .filter(|event| matches!(event, ServerEvent::BlockPlace { .. }));
        let mut now = [0, 0, 0, placed.count()];
        for rx in &mut bench.receivers {
            while let Ok(packet) = rx.try_recv() {
                now[0] += 1;
                match packet.data {
                    McpePacketData::MobEquipmentPacket(_) => now[1] += 1,
                    McpePacketData::ActorEventPacket(_) => now[2] += 1,
                    _ => {}
                }
            }
        }
        if tick as usize >= WARMUP_TICKS {
            for (all, now) in sent.iter_mut().zip(now) {
                *all += now;
            }
            ticks.push(elapsed);
            stages.push(bench.server.ecs.world().resource::<StageClock>().spent);
        }
    }
    let slowest = *ticks.iter().max().unwrap();
    let us = |time: Duration| time.as_secs_f64() * 1e6;
    Measured {
        median: us(median(ticks)),
        slowest: us(slowest),
        stage: us(median(stages)),
        sent: sent.map(|all| all / MEASURED_TICKS),
    }
}

#[test]
#[ignore = "benchmark: run in release with --ignored --nocapture"]
fn packet_order_bench() {
    println!("players load     tick_us  slowest_us  stage_us  packets   hands  hurt  placed");
    for count in [10, 100, 200] {
        for load in [
            Load::Stand,
            Load::Walk,
            Load::Switch,
            Load::Scroll,
            Load::Fight,
            Load::Hostile,
        ] {
            let Measured {
                median,
                slowest,
                stage,
                sent: [packets, hands, hurt, placed],
            } = measure(count, load);
            let load = format!("{load:?}");
            println!(
                "{count:7} {load:8} {median:7.0} {slowest:11.0} {stage:9.0} {packets:8} {hands:7} {hurt:5} {placed:7}"
            );
        }
    }
}
