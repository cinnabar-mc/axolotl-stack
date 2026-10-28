//! Real loopback RakNet peers exercise the production play-state network loop.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use jolyne::config::ClientConfig;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::transport::RakNetTransport;
use jolyne::stream::{Client, Handshake, Play, Server};
use jolyne::valentine::*;
use jolyne::{BedrockListener, BedrockListenerConfig, BedrockStream, FlushMode, JolyneError};
use tokio::sync::{broadcast, mpsc};
use tokio_raknet::transport::{RaknetListener, RaknetStream, RaknetStreamConfig};

use super::{NetworkEvent, run_network_loop};

type ServerPlay = BedrockStream<Play, Server, RakNetTransport>;
type ClientPlay = BedrockStream<Play, Client, RakNetTransport>;

async fn joined() -> (BedrockListener<RaknetListener>, ServerPlay, ClientPlay) {
    let mut listener = BedrockListener::raknet()
        .addr("127.0.0.1:0")
        .config(BedrockListenerConfig {
            online_mode: false,
            ..Default::default()
        })
        .bind()
        .await
        .unwrap();
    let address = listener
        .local_addr()
        .expect("RakNet listener has a UDP address");
    assert!(address.ip().is_loopback());
    let accepted = tokio::spawn(async move {
        let handshake = listener.accept().await.unwrap();
        let key = p384::SecretKey::random(&mut rand::thread_rng());
        let (mut server, _) = handshake
            .accept_join_sequence(&jolyne::WorldTemplate::default(), &key)
            .await
            .unwrap();
        server.set_flush_mode(FlushMode::Manual).await.unwrap();
        (listener, server)
    });
    let socket = RaknetStream::connect_with_config(
        address,
        RaknetStreamConfig {
            local_addr: Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(socket.local_addr().ip().is_loopback());
    let client = BedrockStream::<Handshake, Client, _>::from_transport(
        RakNetTransport::new(socket),
        ClientConfig::default(),
    )
    .await
    .unwrap();
    let (mut client, _) = client
        .join(ClientHandshakeConfig::random(address, "network-close"))
        .await
        .unwrap();
    let (listener, mut server) = accepted.await.unwrap();
    // Join can leave ordinary play packets queued. An ordered marker separates
    // those from this test's output without depending on incidental join order.
    server.send_packet(time(1_048_576)).await.unwrap();
    server.flush().await.unwrap();
    loop {
        let packet = client.recv_packet().await.unwrap();
        if matches!(
            packet.data,
            McpePacketData::SetTimePacket(SetTimePacket { time: 1_048_576 })
        ) {
            break;
        }
    }
    client.send_packet(time(1_048_577)).await.unwrap();
    loop {
        let packet = server.recv_packet().await.unwrap();
        if matches!(
            packet.data,
            McpePacketData::SetTimePacket(SetTimePacket { time: 1_048_577 })
        ) {
            break;
        }
    }
    (listener, server, client)
}

fn time(time: i32) -> McpePacket {
    McpePacket::from(SetTimePacket { time })
}

fn terminating_warning() -> McpePacket {
    McpePacket::from(PacketViolationWarningPacket {
        violation_type: EnumsPacketViolationType::Packetmalformed,
        violation_severity: EnumsPacketViolationSeverity::Terminatingconnection,
        violation_packet_id: 147,
        violation_context:
            "expected a valid ItemStackRequestId\nreadNoHeader failed! packetId: 147".into(),
    })
}

async fn exactly_one_cleanup(mut events: mpsc::Receiver<NetworkEvent>) {
    let mut closed = false;
    while let Some(event) = events.recv().await {
        assert!(
            !closed,
            "no network events may follow the disconnect notification"
        );
        if let NetworkEvent::Disconnected { session_id } = event {
            assert_eq!(session_id, 9);
            closed = true;
        }
    }
    assert!(
        closed,
        "every exit path must notify the game loop exactly once"
    );
}

#[derive(Clone, Copy, Debug)]
enum QueuePath {
    ReceiveFirst,
    ReceiveDrain,
    TickDrain,
}

#[tokio::test]
async fn terminal_warning_flushes_then_closes_from_every_outbound_queue_path() {
    for path in [
        QueuePath::ReceiveFirst,
        QueuePath::ReceiveDrain,
        QueuePath::TickDrain,
    ] {
        tokio::time::timeout(Duration::from_secs(15), async {
            let (_listener, server, mut client) = joined().await;
            let (outbound, outbound_rx) = mpsc::channel(8);
            let (events, event_rx) = mpsc::channel(32);
            let (ticks, tick_rx) = broadcast::channel(2);
            let prelude = !matches!(path, QueuePath::ReceiveFirst);
            if prelude {
                outbound.send(time(7)).await.unwrap();
            }
            outbound.send(terminating_warning()).await.unwrap();
            // This must never be drained or sent after the terminating warning.
            outbound.send(time(99)).await.unwrap();
            if matches!(path, QueuePath::TickDrain) {
                ticks.send(()).unwrap();
            }
            let network = tokio::spawn(run_network_loop(server, 9, events, outbound_rx, tick_rx));
            if prelude {
                let packet = client.recv_packet().await.unwrap();
                assert!(matches!(
                    packet.data,
                    McpePacketData::SetTimePacket(SetTimePacket { time: 7 })
                ));
            }
            let warning = tokio::time::timeout(Duration::from_secs(3), client.recv_packet())
                .await
                .expect("terminating warning was not delivered")
                .unwrap();
            assert!(matches!(
                warning.data,
                McpePacketData::PacketViolationWarningPacket(_)
            ));
            assert!(
                matches!(
                    tokio::time::timeout(Duration::from_secs(3), client.recv_packet())
                        .await
                        .expect("RakNet peer did not close after the delivered warning"),
                    Err(JolyneError::ConnectionClosed)
                ),
                "the warning must be followed by RakNet closure, not packet5 or later game data"
            );
            network.await.unwrap();
            exactly_one_cleanup(event_rx).await;
            drop((outbound, ticks));
        })
        .await
        .unwrap_or_else(|_| panic!("terminal warning did not close via {path:?}"));
    }
}

#[tokio::test]
async fn explicit_disconnect_uses_the_same_flush_close_cleanup_epilogue() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let (_listener, server, mut client) = joined().await;
        let (outbound, outbound_rx) = mpsc::channel(8);
        let (events, event_rx) = mpsc::channel(32);
        let (_ticks, tick_rx) = broadcast::channel(2);
        outbound
            .send(McpePacket::from(DisconnectPacket {
                reason: EnumsConnectionDisconnectFailReason::Disconnected,
                messages: DisconnectPacketMessagesUnion::DisconnectPacketMessages(
                    DisconnectPacketMessages {
                        message: "server shutdown".into(),
                        filtered_message: "server shutdown".into(),
                    },
                ),
            }))
            .await
            .unwrap();
        let network = tokio::spawn(run_network_loop(server, 9, events, outbound_rx, tick_rx));
        assert!(matches!(
            client.recv_packet().await,
            Err(JolyneError::Disconnected(_))
        ));
        network.await.unwrap();
        exactly_one_cleanup(event_rx).await;
        drop(outbound);
    })
    .await
    .expect("explicit disconnect must not wait for the next game tick");
}

mod faults {
    use super::*;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::task::{Context, Poll};
    use jolyne::stream::transport::{Datagram, Framing, Transmit, Transport};

    struct FaultControl {
        writes: AtomicUsize,
        fail_after: AtomicUsize,
        fail_flush: AtomicBool,
        closes: AtomicUsize,
    }

    impl Default for FaultControl {
        fn default() -> Self {
            Self {
                writes: AtomicUsize::new(0),
                fail_after: AtomicUsize::new(usize::MAX),
                fail_flush: AtomicBool::new(false),
                closes: AtomicUsize::new(0),
            }
        }
    }

    struct Memory {
        tx: Option<mpsc::UnboundedSender<Transmit>>,
        rx: mpsc::UnboundedReceiver<Transmit>,
        control: Arc<FaultControl>,
    }

    fn broken_pipe() -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::BrokenPipe, "injected transport failure")
    }

    impl Transport for Memory {
        type Error = std::io::Error;
        const FRAMING: Framing = Framing::RakNet;

        fn poll_send_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            if self.control.writes.load(Ordering::Relaxed)
                >= self.control.fail_after.load(Ordering::Relaxed) {
                Poll::Ready(Err(broken_pipe()))
            } else {
                Poll::Ready(Ok(()))
            }
        }

        fn start_send(self: Pin<&mut Self>, message: Transmit) -> Result<(), Self::Error> {
            self.tx.as_ref().ok_or_else(broken_pipe)?
                .send(message).map_err(|_| broken_pipe())?;
            self.control.writes.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(if self.control.fail_flush.load(Ordering::Relaxed) {
                Err(broken_pipe())
            } else { Ok(()) })
        }

        fn poll_close(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            self.control.closes.fetch_add(1, Ordering::Relaxed);
            drop(self.tx.take());
            Poll::Ready(Ok(()))
        }

        fn poll_recv(mut self: Pin<&mut Self>, cx: &mut Context<'_>)
            -> Poll<Option<Result<Datagram, Self::Error>>> {
            self.rx.poll_recv(cx)
                .map(|message| message.map(|message| Ok(Datagram::Contiguous(message.payload))))
        }

        fn peer_addr(&self) -> SocketAddr {
            SocketAddr::from((Ipv4Addr::LOCALHOST, 19132))
        }
    }

    async fn joined() -> (BedrockStream<Play, Server, Memory>, BedrockStream<Play, Client, Memory>, Arc<FaultControl>) {
        let (server_tx, client_rx) = mpsc::unbounded_channel();
        let (client_tx, server_rx) = mpsc::unbounded_channel();
        let control = Arc::new(FaultControl::default());
        let server_io = Memory { tx: Some(server_tx), rx: server_rx, control: control.clone() };
        let client_io = Memory { tx: Some(client_tx), rx: client_rx, control: Arc::default() };
        let server = tokio::spawn(async move {
            let key = p384::SecretKey::random(&mut rand::thread_rng());
            BedrockStream::<Handshake, Server, _>::from_transport(
                server_io, Arc::new(BedrockListenerConfig { online_mode: false, ..Default::default() })
            ).accept_join_sequence(&jolyne::WorldTemplate::default(), &key).await.unwrap().0
        });
        let client = BedrockStream::<Handshake, Client, _>::from_transport(client_io, ClientConfig::default())
            .await.unwrap();
        let (client, _) = client.join(ClientHandshakeConfig::random(
            SocketAddr::from((Ipv4Addr::LOCALHOST, 19132)), "fault-close"
        )).await.unwrap();
        (server.await.unwrap(), client, control)
    }

    #[derive(Clone, Copy, Debug)]
    enum FailurePath { TickFlush, ReceiveDrain, TickDrain }

    #[tokio::test]
    async fn write_and_flush_failures_cannot_skip_transport_close_or_disconnect_cleanup() {
        for path in [FailurePath::TickFlush, FailurePath::ReceiveDrain, FailurePath::TickDrain] {
            tokio::time::timeout(Duration::from_secs(10), async {
                let (mut server, _client, control) = joined().await;
                let (outbound, outbound_rx) = mpsc::channel(8);
                let (events, event_rx) = mpsc::channel(32);
                let (ticks, tick_rx) = broadcast::channel(2);
                match path {
                    FailurePath::TickFlush => {
                        server.set_flush_mode(FlushMode::Manual).await.unwrap();
                        server.send_packet(time(7)).await.unwrap();
                        control.fail_flush.store(true, Ordering::Relaxed);
                        ticks.send(()).unwrap();
                    }
                    FailurePath::ReceiveDrain | FailurePath::TickDrain => {
                        server.set_flush_mode(FlushMode::Immediate).await.unwrap();
                        control.fail_after.store(control.writes.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
                        outbound.send(time(7)).await.unwrap();
                        outbound.send(time(99)).await.unwrap();
                        if matches!(path, FailurePath::TickDrain) { ticks.send(()).unwrap(); }
                    }
                }
                run_network_loop(server, 9, events, outbound_rx, tick_rx).await;
                assert_eq!(control.closes.load(Ordering::Relaxed), 1,
                    "failed output must still attempt transport close via {path:?}");
                exactly_one_cleanup(event_rx).await;
                drop((outbound, ticks));
            }).await.unwrap_or_else(|_| panic!("failure cleanup stalled via {path:?}"));
        }
    }
}
