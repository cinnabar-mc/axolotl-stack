use std::time::Duration;

use jolyne::valentine::types::{
    SerializedSkinRef, SkinImage, SubChunkPacketPayloadSubChunkPosOffset,
};
use jolyne::valentine::{
    McpePacket, PlayerSkinPacket, SubChunkRequestPacket, SubClientLoginPacket,
};
use tokio::task::yield_now;

use super::*;

/// What an ordinary movement input costs: about 110 bytes on the wire.
const INPUT_BYTES: usize = PACKET_BYTES + 110 * DECODED_BYTES_PER_BYTE;

/// One session's network side, sending numbers for packets.
struct Client {
    queue: InboundSender<u32>,
    budget: SessionBudget,
}

impl Client {
    fn join(server: &InboundBudget, queues: &mut InboundQueues<u32>, session: SessionId) -> Self {
        let (queue, receiver) = session_inbound();
        queues.register(session, receiver);
        Self {
            queue,
            budget: server.session(),
        }
    }

    /// Queues `packet`, or gives up when it finds no room.
    async fn send(&self, packet: u32, bytes: usize) -> bool {
        self.frame(packet, bytes, true).await
    }

    /// Queues one frame, optionally finishing the batch.
    async fn frame(&self, packet: u32, bytes: usize, batch_end: bool) -> bool {
        let room = admit(self.queue.clone(), self.budget.clone(), bytes, batch_end);
        match tokio::time::timeout(Duration::from_millis(50), room).await {
            Ok(room) => {
                room.expect("the tick loop holds the queue").queue(packet);
                true
            }
            Err(_) => false,
        }
    }
}

/// One tick: what it routed, and the room given back after it.
fn routed(queues: &mut InboundQueues<u32>) -> Vec<(SessionId, u32)> {
    let mut out = Vec::new();
    queues.drain_tick(|session, packet| out.push((session, packet)));
    queues.release_routed();
    out
}

#[tokio::test]
async fn a_burst_over_the_tick_budget_is_deferred_in_order_not_dropped() {
    let mut queues = InboundQueues::default();
    let client = Client::join(&InboundBudget::default(), &mut queues, 7);
    for packet in 1..=1801 {
        assert!(
            client
                .frame(packet, INPUT_BYTES, matches!(packet, 200 | 1800 | 1801))
                .await
        );
    }

    assert_eq!(
        routed(&mut queues),
        (1..=1800).map(|p| (7, p)).collect::<Vec<_>>()
    );
    assert_eq!(routed(&mut queues), [(7, 1801)]);
    assert_eq!(routed(&mut queues), []);
}

#[tokio::test]
async fn a_tick_during_enqueue_sees_only_complete_batches() {
    let mut queues = InboundQueues::default();
    let client = Client::join(&InboundBudget::default(), &mut queues, 7);
    assert!(client.send(1, INPUT_BYTES).await);
    assert!(client.frame(2, INPUT_BYTES, false).await);
    assert_eq!(routed(&mut queues), [(7, 1)]);
    assert_eq!(routed(&mut queues), []);
    assert_eq!(client.budget.held(), INPUT_BYTES);
    assert!(client.send(3, INPUT_BYTES).await);
    assert_eq!(routed(&mut queues), [(7, 2), (7, 3)]);
    assert_eq!(client.budget.held(), 0);
}

/// The tick must see the first frame only once the second actually needs its bytes.
async fn finish_blocked_batch(
    server: &InboundBudget,
    queues: &mut InboundQueues<u32>,
    bytes: usize,
) {
    let client = Client::join(server, queues, 7);
    assert!(client.frame(1, bytes, false).await);
    assert!(routed(queues).is_empty());
    let next = admit(client.queue.clone(), client.budget.clone(), bytes, true);
    tokio::pin!(next);
    assert!(
        next.as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
            .is_pending()
    );
    assert_eq!(routed(queues), [(7, 1)]);
    tokio::time::timeout(Duration::from_secs(1), next)
        .await
        .unwrap()
        .unwrap()
        .queue(2);
    assert_eq!(routed(queues), [(7, 2)]);
    assert_eq!(client.budget.held(), 0);
}

#[tokio::test]
async fn a_batch_can_release_the_bytes_its_next_frame_needs() {
    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    finish_blocked_batch(&server, &mut queues, SESSION_BURST_BYTES / 2 + 1).await;
    assert_eq!(server.shared.available_permits(), SHARED_BURST_BYTES);
}

#[tokio::test]
async fn unfinished_batches_can_release_a_full_shared_pool() {
    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    let others = [1, 2, 3].map(|id| Client::join(&server, &mut queues, id));
    // Both frames fit the session burst. Only one fits in the remaining pool.
    let bytes = SHARED_BURST_BYTES / 16;
    let held = (SHARED_BURST_BYTES - bytes) / others.len();
    for other in &others {
        assert!(other.frame(1, held, false).await);
    }
    assert_eq!(server.shared.available_permits(), bytes);
    finish_blocked_batch(&server, &mut queues, bytes).await;
    assert_eq!(server.shared.available_permits(), bytes);

    for other in &others {
        assert!(other.send(2, INPUT_BYTES).await);
    }
    assert_eq!(routed(&mut queues).len(), 2 * others.len());
    assert!(others.iter().all(|other| other.budget.held() == 0));
    assert_eq!(server.shared.available_permits(), SHARED_BURST_BYTES);
}

#[tokio::test]
async fn each_session_gets_its_own_budget() {
    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    let busy = Client::join(&server, &mut queues, 1);
    let quiet = Client::join(&server, &mut queues, 2);
    for packet in 0..300 {
        assert!(busy.send(packet, INPUT_BYTES).await);
    }
    for packet in 0..3 {
        assert!(quiet.send(packet, INPUT_BYTES).await);
    }

    let tick = routed(&mut queues);
    assert_eq!(
        tick.iter().filter(|(s, _)| *s == 1).count(),
        PACKETS_PER_SESSION_PER_TICK
    );
    assert_eq!(tick.iter().filter(|(s, _)| *s == 2).count(), 3);
}

/// No session always goes first: within a tick, the earliest packets win races
/// (a shared chest slot, a contested block), so the starting session rotates.
#[tokio::test]
async fn the_first_session_of_a_tick_rotates() {
    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    let clients = [4, 9, 12].map(|session| Client::join(&server, &mut queues, session));

    let mut firsts = Vec::new();
    for _ in 0..4 {
        for client in &clients {
            assert!(client.send(0, INPUT_BYTES).await);
        }
        let tick = routed(&mut queues);
        assert_eq!(tick.len(), 3, "one packet per session per tick");
        firsts.push(tick.iter().map(|(session, _)| *session).collect::<Vec<_>>());
    }
    assert_eq!(
        firsts,
        [
            vec![4, 9, 12],
            vec![9, 12, 4],
            vec![12, 4, 9],
            vec![4, 9, 12]
        ]
    );
}

/// The queue that fills is the busy session's own: it waits for the tick, and other
/// sessions keep sending.
#[tokio::test]
async fn a_full_queue_holds_back_its_own_session_only() {
    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    let busy = Client::join(&server, &mut queues, 1);
    let other = Client::join(&server, &mut queues, 2);
    for packet in 0..INBOUND_PACKETS_PER_SESSION as u32 {
        assert!(busy.send(packet, 1).await);
    }
    assert!(!busy.send(0, 1).await);
    assert!(other.send(0, 1).await);

    routed(&mut queues);
    assert!(busy.send(0, 1).await, "the tick made room");
}

#[tokio::test]
async fn closing_a_session_drops_its_remaining_packets_then_forgets_it() {
    let mut queues = InboundQueues::default();
    let client = Client::join(&InboundBudget::default(), &mut queues, 3);
    for packet in 0..300 {
        assert!(client.send(packet, INPUT_BYTES).await);
    }
    assert_eq!(routed(&mut queues).len(), PACKETS_PER_SESSION_PER_TICK);

    assert_eq!(queues.close(3), 300 - PACKETS_PER_SESSION_PER_TICK);
    assert!(queues.is_empty());
    assert_eq!(routed(&mut queues), []);
    assert_eq!(queues.close(3), 0);
    assert_eq!(client.budget.held(), 0);
}

/// Clients that send the largest packets as fast as they are read hold no more than
/// their limits, all together no more than the server's, and a player sending ordinary
/// packets still has every one routed in the tick it was sent for.
#[tokio::test]
async fn floods_stay_within_the_budget_and_other_sessions_are_routed_each_tick() {
    const PLAYER: SessionId = 1;
    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    let player = Client::join(&server, &mut queues, PLAYER);
    let flooders: Vec<Client> = (2..8)
        .map(|session| Client::join(&server, &mut queues, session))
        .collect();
    let floods: Vec<_> = flooders
        .iter()
        .flat_map(|client| {
            // The largest packet, and ones small enough for the reserve too.
            [SESSION_BURST_BYTES, SESSION_RESERVE_BYTES / 2]
                .map(|bytes| (client.queue.clone(), client.budget.clone(), bytes))
        })
        .map(|(queue, budget, bytes)| {
            tokio::spawn(async move {
                while let Some(room) = admit(queue.clone(), budget.clone(), bytes, true).await {
                    room.queue(0);
                }
            })
        })
        .collect();

    for tick in 0..40 {
        for packet in 0..3 {
            assert!(
                player.send(tick * 3 + packet, INPUT_BYTES).await,
                "tick {tick}: the player's packet found no room"
            );
        }
        for _ in 0..32 {
            yield_now().await;
        }
        for flooder in &flooders {
            assert!(flooder.budget.held() <= SESSION_RESERVE_BYTES + SESSION_BURST_BYTES);
        }
        let mut from_player = Vec::new();
        let mut from_flooders = 0;
        queues.drain_tick(|session, packet| {
            if session == PLAYER {
                from_player.push(packet);
            } else {
                from_flooders += 1;
            }
        });
        assert_eq!(from_player, [tick * 3, tick * 3 + 1, tick * 3 + 2]);
        assert!(from_flooders > 0, "tick {tick}: the floods are not starved");
        // The routed packets still count while the game tick runs.
        assert!(player.budget.held() >= 3 * INPUT_BYTES);
        queues.release_routed();
    }
    for flood in floods {
        flood.abort();
    }
}

#[tokio::test]
async fn a_session_that_ends_gives_back_its_room() {
    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    let client = Client::join(&server, &mut queues, 1);
    for packet in 0..300 {
        assert!(client.send(packet, INPUT_BYTES).await);
    }
    assert!(client.send(300, SESSION_BURST_BYTES).await);
    assert!(!client.send(301, SESSION_BURST_BYTES).await);
    assert_eq!(
        server.shared.available_permits(),
        SHARED_BURST_BYTES - SESSION_BURST_BYTES
    );

    // The last, large packet is still queued at close.
    assert_eq!(queues.drain_tick(|_, _| {}), PACKETS_PER_SESSION_PER_TICK);
    assert_eq!(queues.close(1), 301 - PACKETS_PER_SESSION_PER_TICK);
    assert_eq!(server.shared.available_permits(), SHARED_BURST_BYTES);
    assert_eq!(
        client.budget.held(),
        PACKETS_PER_SESSION_PER_TICK * INPUT_BYTES
    );
    queues.release_routed();
    assert_eq!(server.shared.available_permits(), SHARED_BURST_BYTES);
    assert_eq!(client.budget.held(), 0);
}

/// Three packets every 50 ms, whether or not the server ticks: never a flood. When the
/// queue is full the client waits, and what it sent is routed in order afterwards.
#[tokio::test]
async fn a_slow_tick_holds_an_honest_client_back_without_a_flood() {
    let start = Instant::now();
    let mut gauge = FloodGauge::new(0, start);
    for tick in 1..=1200u32 {
        assert!(!gauge.received(
            u64::from(tick) * 3,
            start + Duration::from_millis(50) * tick
        ));
    }

    let server = InboundBudget::default();
    let mut queues = InboundQueues::default();
    let client = Client::join(&server, &mut queues, 1);
    let mut next = 0;
    while client.send(next, INPUT_BYTES).await {
        next += 1;
    }
    assert_eq!(next as usize, INBOUND_PACKETS_PER_SESSION);
    assert_eq!(
        client.budget.held(),
        INBOUND_PACKETS_PER_SESSION * INPUT_BYTES
    );
    assert!(server.shared.available_permits() < SHARED_BURST_BYTES);
    let mut arrived = Vec::new();
    loop {
        let tick = routed(&mut queues);
        if tick.is_empty() {
            break;
        }
        arrived.extend(tick.into_iter().map(|(_, packet)| packet));
    }
    assert_eq!(arrived, (0..next).collect::<Vec<_>>());
    assert_eq!(server.shared.available_permits(), SHARED_BURST_BYTES);
    assert!(client.send(next, INPUT_BYTES).await);
}

#[test]
fn a_flood_is_judged_by_the_clock() {
    let start = Instant::now();
    let later = |millis| start + Duration::from_millis(millis);

    // A lag spike of five seconds arriving at once.
    let mut gauge = FloodGauge::new(10, start);
    assert!(!gauge.received(10 + 300, later(5000)));
    // Two full batches fit. Another 50 ms earns exactly 64 packets.
    let mut gauge = FloodGauge::new(0, start);
    assert!(!gauge.received(1_600, start));
    assert!(!gauge.received(3_200, start));
    assert!(!gauge.received(3_264, later(50)));
    assert!(gauge.received(3_265, later(50)));
    // The budget's own rate can go on forever, twice that cannot.
    let mut gauge = FloodGauge::new(0, start);
    assert!((1..=1000).all(|tick| !gauge.received(tick * 64, later(tick * 50))));
    let mut gauge = FloodGauge::new(0, start);
    assert!((1..=1000).any(|tick| gauge.received(tick * 128, later(tick * 50))));
}

/// The largest things an honest client sends find room in one session's budget, and in a
/// batch.
#[test]
fn honest_large_packets_fit() {
    let image = |side: u32| SkinImage {
        width: side,
        height: side,
        image_bytes: vec![7; (side * side * 4) as usize].into(),
    };
    let skin = PlayerSkinPacket {
        serialized_skin: SerializedSkinRef {
            image_data: image(512),
            cape_image_data: image(64),
            animation_data: "a".repeat(300 * 1024).into(),
            ..Default::default()
        },
        ..Default::default()
    };
    // Every sub-chunk of every column at render distance 32, asked for at once.
    let view = SubChunkRequestPacket {
        sub_chunk_position_offset_list: vec![
            SubChunkPacketPayloadSubChunkPosOffset::default();
            65 * 65 * 24
        ],
        ..Default::default()
    };
    // A split-screen guest's login: a 512x512 skin with a cape, geometry and animations.
    let guest = SubClientLoginPacket {
        sub_client_connection_request: vec![b'A'; 3_000_000].into(),
    };
    for (name, packet, largest) in [
        ("skin", McpePacket::from(skin), LARGEST_PACKET_BYTES),
        ("view", McpePacket::from(view), LARGEST_PACKET_BYTES),
        ("guest", McpePacket::from(guest), BATCH_BYTES),
    ] {
        let packet = RawPacket::from_packet(&packet).unwrap();
        let size = packet.inner_frame().len();
        assert!(size <= largest, "{name}: {size} bytes on the wire");
        let cost = packet_cost(&packet);
        assert!(cost <= SESSION_BURST_BYTES, "{name}: costs {cost}");
    }
    let options = connection_options();
    assert_eq!(
        options.max_login_decompressed, options.limits.max_decompressed,
        "a guest's login is as large as a host's"
    );
}
