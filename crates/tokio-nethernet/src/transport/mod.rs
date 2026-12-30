//! Transport core over the sans-IO `rtc` crates; see `DESIGN.md`.

pub(crate) mod certificate;
mod config;
pub(crate) mod ice;
pub(crate) mod sdp;
pub(crate) mod session;
mod shared;

pub use config::{IpFilter, TransportConfig};
pub use shared::{SharedPorts, UdpPorts};

use std::future::poll_fn;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::task::Poll;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use parking_lot::Mutex;
use tokio::io::ReadBuf;
use tokio::net::UdpSocket;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::error::{NetherNetError, panic_message};
use session::Session;
use shared::{Inbound, Lease};

/// Socket buffers sized for a 1 MiB in-flight window without drops on the
/// default (64 KiB on Windows) buffers; RTO-driven recovery costs >= 1 s.
const SOCKET_BUFFER: usize = 4 * 1024 * 1024;
/// Datagrams handled per readiness wakeup before flushing.
const RECV_BATCH: usize = 64;
/// Large enough for any UDP payload (TURN data indications included).
const RECV_BUFFER: usize = 64 * 1024;

/// Read-only SCTP measurements that do not keep a connection alive.
#[derive(Clone)]
pub struct ConnectionMonitor(std::sync::Weak<Connection>);

impl ConnectionMonitor {
    /// Observes the session without driving its timers or socket.
    pub(crate) fn new(connection: &Arc<Connection>) -> Self {
        Self(Arc::downgrade(connection))
    }

    /// Bytes awaiting acknowledgement on both data channels.
    pub fn queued_bytes(&self) -> usize {
        self.0.upgrade().map_or(0, |connection| {
            connection.queued_bytes.load(Ordering::Relaxed)
        })
    }

    /// Smoothed SCTP round trip once measured.
    pub fn rtt(&self) -> Option<std::time::Duration> {
        self.0.upgrade()?.rtt()
    }
}

/// Route changes and session output share a lock so a send cannot overtake registration.
struct ConnectionState {
    session: Session,
    leases: Vec<Lease>,
    chosen: Option<ice::Pair>,
}

/// One NetherNet connection shared by its stream, negotiation and driver.
pub(crate) struct Connection {
    session: Mutex<ConnectionState>,
    queued_bytes: AtomicUsize,
    rtt_millis: AtomicU64,
    finished: CancellationToken,
    sockets: Vec<Arc<UdpSocket>>,
    /// Shared mDNS socket, bound on the first query (`None` if binding failed).
    mdns: std::sync::OnceLock<Option<UdpSocket>>,
    driver: Notify,
}

impl Connection {
    pub(crate) fn new(
        session: Session,
        sockets: Vec<Arc<UdpSocket>>,
        leases: Vec<Lease>,
    ) -> Arc<Self> {
        Arc::new(Self {
            session: Mutex::new(ConnectionState {
                session,
                leases,
                chosen: None,
            }),
            queued_bytes: AtomicUsize::new(0),
            rtt_millis: AtomicU64::new(0),
            finished: CancellationToken::new(),
            sockets,
            mdns: std::sync::OnceLock::new(),
            driver: Notify::new(),
        })
    }

    /// Zero denotes an unavailable measurement.
    pub(crate) fn rtt(&self) -> Option<Duration> {
        let millis = self.rtt_millis.load(Ordering::Relaxed);
        (millis != 0).then(|| Duration::from_millis(millis))
    }

    /// Wake signaling cleanup even if the stream closed before the waiter started.
    fn finish(&self) {
        self.queued_bytes.store(0, Ordering::Relaxed);
        self.rtt_millis.store(0, Ordering::Relaxed);
        self.finished.cancel();
    }

    /// Wait for termination without keeping this connection alive.
    pub(crate) fn finished(&self) -> impl Future<Output = ()> + use<> {
        self.finished.clone().cancelled_owned()
    }

    /// Run `f` on the session with panic containment, then send every datagram
    /// it produced inline and wake the driver if its timer moved earlier.
    pub(crate) fn with<R>(
        &self,
        context: &'static str,
        f: impl FnOnce(&mut Session, Instant) -> R,
    ) -> Result<R, NetherNetError> {
        let mut state = self.session.lock();
        let session = &mut state.session;
        let now = Instant::now();
        let result = guarded(session, context, |session| f(session, now));
        // Timers made due by this call (e.g. ICE checks after `start`) run
        // here rather than waiting for the driver to be scheduled.
        let wake = guarded(session, "timer", |session| {
            for _ in 0..4 {
                if session.poll_timeout().is_none_or(|due| due > now) {
                    break;
                }
                session.handle_timeout(now);
            }
            if !session.is_finished() {
                self.queued_bytes
                    .store(session.buffered(), Ordering::Relaxed);
                let rtt = session.rtt().unwrap_or_default().as_millis();
                self.rtt_millis.store(rtt as u64, Ordering::Relaxed);
            }
            session.driver_needs_wake()
        })
        .unwrap_or(true);
        let finished = session.is_finished();
        let pair = if finished {
            None
        } else {
            session.chosen_pair()
        };
        state.tell_chosen(pair);
        let blocked = self.send_transmits(&mut state);
        if finished {
            self.finish();
        }
        if blocked || wake || finished {
            self.driver.notify_one();
        }
        result
    }

    /// Send queued datagrams in order; returns whether the socket blocked.
    fn send_transmits(&self, state: &mut ConnectionState) -> bool {
        let transmits = state.session.transmits_mut();
        let mut sent = 0;
        for transmit in transmits.iter() {
            let socket = if transmit.socket == ice::MDNS_SOCKET {
                // A query without a socket is lost like any UDP datagram;
                // rtc-ice times the query out.
                let Some(socket) = self.mdns_socket() else {
                    sent += 1;
                    continue;
                };
                socket
            } else {
                if let Some(lease) = state.leases.get_mut(transmit.socket) {
                    lease.expect(transmit.to);
                }
                &*self.sockets[transmit.socket]
            };
            match socket.try_send_to(&transmit.data, transmit.to) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                // Unreachable destinations are UDP loss; ICE/SCTP recover.
                _ => sent += 1,
            }
        }
        transmits.drain(..sent);
        !transmits.is_empty()
    }

    pub(crate) fn close(&self) {
        let _ = self.with("close", |session, now| session.close(now));
    }

    /// A concurrent failure leaves unread messages for the stream to drain.
    pub(crate) fn close_if_open(&self) {
        let _ = self.with("close", |session, now| {
            if !session.is_finished() {
                session.close(now);
            }
        });
    }

    fn mdns_socket(&self) -> Option<&UdpSocket> {
        self.mdns
            .get_or_init(|| {
                let socket = bind_mdns().ok();
                // The driver starts receiving on it.
                self.driver.notify_one();
                socket
            })
            .as_ref()
    }

    /// The socket a datagram was received on (`ice::MDNS_SOCKET` included).
    fn socket(&self, index: usize) -> Option<&UdpSocket> {
        if index == ice::MDNS_SOCKET {
            self.mdns.get().and_then(Option::as_ref)
        } else {
            self.sockets.get(index).map(|socket| &**socket)
        }
    }
}

impl ConnectionState {
    /// Relinquish only this lease's old route. Its STUN and fallback subscriptions stay.
    fn tell_chosen(&mut self, pair: Option<ice::Pair>) {
        if self.leases.is_empty() || pair == self.chosen {
            return;
        }
        if let Some((local, remote)) = self.chosen
            && let Some(lease) = self.leases.iter().find(|lease| lease.local() == local)
        {
            lease.retire(remote);
        }
        if let Some((local, remote)) = pair
            && let Some(lease) = self.leases.iter_mut().find(|lease| lease.local() == local)
        {
            lease.choose(remote);
        }
        self.chosen = pair;
    }
}

/// 0.0.0.0:5353 shared with other responders, joined to 224.0.0.251, as
/// pion's mDNS conn: answers are multicast to the group.
fn bind_mdns() -> io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddr::from(([0, 0, 0, 0], 5353)).into())?;
    socket.join_multicast_v4(
        &std::net::Ipv4Addr::new(224, 0, 0, 251),
        &std::net::Ipv4Addr::UNSPECIFIED,
    )?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

/// Run `f` with panic containment; a panic poisons the session (see
/// `Session::poison`) and is returned as `DependencyPanic`.
fn guarded<R>(
    session: &mut Session,
    context: &'static str,
    f: impl FnOnce(&mut Session) -> R,
) -> Result<R, NetherNetError> {
    std::panic::catch_unwind(AssertUnwindSafe(|| f(session))).map_err(|payload| {
        let message = panic_message(payload.as_ref());
        tracing::error!(context, %message, "dependency panic contained");
        session.poison(NetherNetError::DependencyPanic {
            context,
            message: message.clone(),
        });
        NetherNetError::DependencyPanic { context, message }
    })
}

/// The local addresses allowed by `config`.
fn local_addresses(config: &TransportConfig) -> Result<Vec<IpAddr>, NetherNetError> {
    let candidates: Vec<IpAddr> = match &config.addresses {
        Some(addresses) => addresses.clone(),
        None => rtc_shared::ifaces::ifaces()
            .map_err(NetherNetError::Io)?
            .into_iter()
            .filter_map(|interface| interface.addr.map(|addr| addr.ip()))
            .collect(),
    };
    let mut addresses: Vec<IpAddr> = candidates
        .into_iter()
        .filter(|&ip| config.allows(ip))
        .collect();
    addresses.sort();
    addresses.dedup();
    Ok(addresses)
}

/// Bind one UDP socket per local address allowed by `config`.
pub(crate) fn bind_sockets(
    config: &TransportConfig,
) -> Result<(Vec<Arc<UdpSocket>>, Vec<SocketAddr>), NetherNetError> {
    let addresses = local_addresses(config)?;
    let mut sockets = Vec::with_capacity(addresses.len());
    let mut bound = Vec::with_capacity(addresses.len());
    for ip in addresses {
        // An address may vanish or be unusable (e.g. a disconnected adapter).
        let Ok(socket) = bind(SocketAddr::new(ip, 0)) else {
            continue;
        };
        let Ok(addr) = socket.local_addr() else {
            continue;
        };
        sockets.push(Arc::new(socket));
        bound.push(addr);
    }
    if sockets.is_empty() {
        return Err(NetherNetError::Transport(
            "no local address allowed by the transport configuration".into(),
        ));
    }
    Ok((sockets, bound))
}

fn bind(address: SocketAddr) -> io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(
        Domain::for_address(address),
        Type::DGRAM,
        Some(Protocol::UDP),
    )?;
    if address.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    let _ = socket.set_recv_buffer_size(SOCKET_BUFFER);
    let _ = socket.set_send_buffer_size(SOCKET_BUFFER);
    socket.bind(&address.into())?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

/// Receive on whichever socket is ready. Windows reports ICMP port
/// unreachable as `ConnectionReset` on the next receive; that is skipped.
/// A socket returning more consecutive errors than this in one poll is
/// skipped until the next wake, so a persistent error cannot spin the driver.
const MAX_RECV_ERRORS: usize = 16;

async fn recv_any(
    connection: &Connection,
    shared: bool,
    buf: &mut Vec<u8>,
) -> (usize, usize, SocketAddr) {
    poll_fn(|cx| {
        let mut errored = false;
        let mdns = connection
            .mdns
            .get()
            .and_then(Option::as_ref)
            .map(|socket| (ice::MDNS_SOCKET, socket));
        // Shared sockets are read by their own tasks.
        let own = if !shared {
            &connection.sockets[..]
        } else {
            &[]
        };
        let own = own.iter().map(|socket| &**socket).enumerate();
        for (index, socket) in own.chain(mdns) {
            if buf.is_empty() {
                buf.resize(RECV_BUFFER, 0);
            }
            for _ in 0..MAX_RECV_ERRORS {
                let mut read = ReadBuf::new(buf);
                match socket.poll_recv_from(cx, &mut read) {
                    Poll::Ready(Ok(from)) => {
                        return Poll::Ready((index, read.filled().len(), from));
                    }
                    Poll::Ready(Err(_)) => errored = true,
                    Poll::Pending => break,
                }
            }
        }
        if errored {
            // An erroring socket registered no waker: retry on the next tick
            // of the scheduler rather than never.
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}

/// The per-connection driver: socket input, timers and blocked output. Exits
/// once the session closes or fails.
async fn drive(connection: Arc<Connection>, mut inbox: Option<mpsc::Receiver<Inbound>>) {
    let mut buf = Vec::new();
    let shared = inbox.is_some();
    let sleep = tokio::time::sleep(std::time::Duration::from_secs(3600));
    let mut last_due = None;
    tokio::pin!(sleep);
    loop {
        let (deadline, blocked_socket) = {
            let mut state = connection.session.lock();
            let session = &mut state.session;
            if session.is_finished() {
                return;
            }
            let Ok(deadline) = guarded(session, "timer", |session| session.poll_timeout()) else {
                state.tell_chosen(None);
                connection.finish();
                return;
            };
            session.set_driver_deadline(deadline);
            // The head datagram blocks the queue: wait for its socket only (another
            // writable socket would wake this loop forever).
            (deadline, session.transmits_mut().first().map(|t| t.socket))
        };
        if let Some(deadline) = deadline {
            // A Tokio sleep that is already due still waits for the timer
            // driver's next tick (~15.6 ms on Windows); run it now instead,
            // unless handling it did not move the deadline (no busy loop).
            if deadline <= Instant::now() && last_due != Some(deadline) {
                last_due = Some(deadline);
                let _ = connection.with("timer", |session, now| session.handle_timeout(now));
                continue;
            }
            sleep
                .as_mut()
                .reset(tokio::time::Instant::from_std(deadline));
        }
        tokio::select! {
            biased;
            (index, len, from) = recv_any(&connection, shared, &mut buf) => {
                let Some(socket) = connection.socket(index) else { continue };
                let mut first = Some((len, from));
                let _ = connection.with("receive", |session, now| {
                    for _ in 0..RECV_BATCH {
                        let (len, from) = match first.take() {
                            Some(datagram) => datagram,
                            None => match socket.try_recv_from(&mut buf) {
                                Ok(datagram) => datagram,
                                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                                Err(_) => continue,
                            },
                        };
                        session.handle_datagram(now, index, from, BytesMut::from(&buf[..len]));
                    }
                    session.after_input(now);
                });
            }
            Some(inbound) = next_inbound(&mut inbox) => {
                let _ = connection.with("receive", |session, now| {
                    let mut next = Some(inbound);
                    for _ in 0..RECV_BATCH {
                        let Some(Inbound { socket, from, data }) = next.take() else {
                            break;
                        };
                        session.handle_datagram(now, socket, from, data);
                        next = inbox.as_mut().and_then(|inbox| inbox.try_recv().ok());
                    }
                    if let Some(Inbound { socket, from, data }) = next {
                        session.handle_datagram(now, socket, from, data);
                    }
                    session.after_input(now);
                });
            }
            () = &mut sleep, if deadline.is_some() => {
                let _ = connection.with("timer", |session, now| session.handle_timeout(now));
            }
            () = connection.driver.notified() => {}
            Ok(()) = connection.sockets[blocked_socket.unwrap_or(0)].writable(), if blocked_socket.is_some() => {
                let _ = connection.with("flush", |_, _| ());
            }
        }
    }
}

/// The next datagram of a shared socket for a connection that has any.
async fn next_inbound(inbox: &mut Option<mpsc::Receiver<Inbound>>) -> Option<Inbound> {
    match inbox {
        Some(inbox) => inbox.recv().await,
        None => std::future::pending().await,
    }
}

/// Per dialer/listener crypto state: one certificate reused across its
/// connections (see `certificate.rs`).
#[derive(Clone)]
pub(crate) struct LocalIdentity {
    provider: Arc<dyn rtc_crypto::RTCCryptoProvider>,
    certificate: certificate::LocalCertificate,
}

impl LocalIdentity {
    pub(crate) fn generate() -> Result<Self, NetherNetError> {
        let provider = rtc_crypto::default_provider().map_err(certificate::transport_error)?;
        let certificate = certificate::LocalCertificate::generate(&provider)?;
        Ok(Self {
            provider,
            certificate,
        })
    }
}

/// A connection being negotiated; closed on drop unless handed to a stream.
pub(crate) struct Pending {
    connection: Arc<Connection>,
    driver: Option<tokio::task::JoinHandle<()>>,
}

impl Pending {
    /// Bind sockets, gather host candidates and start the driver. ICE
    /// servers are added separately (`Connection::add_ice_servers`).
    pub(crate) fn open(
        role: session::Role,
        local: &LocalIdentity,
        transport: &TransportConfig,
        stream: &crate::stream::NetherNetStreamConfig,
    ) -> Result<Self, NetherNetError> {
        let (sockets, hosts, shared, public) = match &transport.shared {
            None => {
                let (sockets, hosts) = bind_sockets(transport)?;
                (sockets, hosts, Vec::new(), Vec::new())
            }
            Some(ports) => {
                let (shared, public) = ports.open()?;
                let sockets = shared.iter().map(|shared| shared.socket.clone());
                let hosts = shared.iter().map(|shared| shared.local());
                (sockets.collect(), hosts.collect(), shared, public)
            }
        };
        let session = Session::new(
            Instant::now(),
            session::SessionParams {
                role,
                hosts,
                public,
                relay_only: transport.relay_only,
                resolve_mdns: transport.resolve_mdns,
                certificate: local.certificate.clone(),
                provider: local.provider.clone(),
                max_segment_payload: stream.max_message_size,
                max_reassembly_size: stream.max_reassembly_size,
                reassembly_timeout: stream.reassembly_timeout,
                inbound_capacity: stream.incoming_channel_capacity,
            },
        )?;
        let (leases, inbox) = match &transport.shared {
            None => (Vec::new(), None),
            Some(ports) => {
                let (name, _) = session.local_credentials();
                let (leases, inbox) = ports.register(&shared, &name);
                (leases, Some(inbox))
            }
        };
        let connection = Connection::new(session, sockets, leases);
        let driver = tokio::spawn(drive(connection.clone(), inbox));
        Ok(Self {
            connection,
            driver: Some(driver),
        })
    }

    pub(crate) fn connection(&self) -> &Arc<Connection> {
        &self.connection
    }

    /// Wait until srflx/relay gathering completed (non-trickle descriptions).
    pub(crate) async fn gathered(&self) -> Result<(), NetherNetError> {
        poll_fn(
            |cx| match self.connection.with("gather", |s, _| s.poll_gathered(cx)) {
                Ok(poll) => poll.map(Ok),
                Err(error) => Poll::Ready(Err(error)),
            },
        )
        .await
    }

    /// Local description; candidates are inline only for non-trickle signaling.
    pub(crate) fn describe(
        &self,
        setup: sdp::Setup,
        inline_candidates: bool,
    ) -> Result<String, NetherNetError> {
        self.connection.with("describe", |s, _| {
            let (ufrag, pwd) = s.local_credentials();
            sdp::encode(&sdp::LocalDescription {
                ufrag: &ufrag,
                pwd: &pwd,
                fingerprint: s.fingerprint(),
                setup,
                candidates: if inline_candidates {
                    s.local_candidates()
                } else {
                    &[]
                },
            })
        })
    }

    /// Wait until both data channels are open or the session failed.
    pub(crate) async fn opened(&self) -> Result<(), NetherNetError> {
        poll_fn(
            |cx| match self.connection.with("open", |s, _| s.poll_open(cx)) {
                Ok(poll) => poll,
                Err(error) => Poll::Ready(Err(error)),
            },
        )
        .await
    }

    pub(crate) fn into_stream(
        mut self,
        remote_identity: Option<crate::identity::VerifiedIdentity>,
    ) -> crate::stream::NetherNetStream {
        let driver = self.driver.take().expect("driver present until handed off");
        crate::stream::NetherNetStream::new(self.connection.clone(), driver, remote_identity)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(driver) = self.driver.take() {
            self.connection.close();
            driver.abort();
        }
    }
}

impl Connection {
    /// Resolve `servers` (concurrently, bounded) and start srflx/relay gathering.
    pub(crate) async fn add_ice_servers(
        &self,
        servers: &[crate::signaling::IceServer],
    ) -> Result<(), NetherNetError> {
        if servers.is_empty() {
            return Ok(());
        }
        let resolved = ice::resolve_servers(servers).await;
        self.with("servers", |s, now| s.add_servers(now, &resolved))
    }

    pub(crate) fn add_remote_candidate(&self, line: &str) -> Result<(), NetherNetError> {
        self.with("candidate", |s, now| s.add_remote_candidate(now, line))?
    }

    /// New local candidates for trickle signaling; `None` once gathering is
    /// complete and every candidate was taken, or the connection ended.
    pub(crate) async fn next_candidates(&self) -> Option<Vec<sdp::LocalCandidate>> {
        poll_fn(
            |cx| match self.with("gather", |s, _| s.poll_candidates(cx)) {
                Ok(poll) => poll,
                Err(_) => Poll::Ready(None),
            },
        )
        .await
    }

    pub(crate) fn local_ufrag(&self) -> String {
        self.with("describe", |s, _| s.local_credentials().0)
            .unwrap_or_default()
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.finished.is_cancelled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_reads_while_session_is_locked() {
        let connection = crate::test_support::idle_connection();
        let monitor = ConnectionMonitor::new(&connection);
        let (tx, rx) = std::sync::mpsc::channel();
        let guard = connection.session.lock();
        let reader = std::thread::spawn(move || {
            tx.send((monitor.queued_bytes(), monitor.rtt())).unwrap();
        });
        let result = rx.recv_timeout(std::time::Duration::from_secs(2));
        drop(guard);
        reader.join().unwrap();
        assert_eq!(result.unwrap(), (0, None));
    }

    #[tokio::test]
    async fn signaling_waiters_observe_early_and_late_termination() {
        for failed in [false, true] {
            let connection = crate::test_support::idle_connection();
            let before = connection.finished();
            tokio::pin!(before);
            assert!(futures::poll!(&mut before).is_pending());
            if failed {
                connection
                    .with("fail", |session, _| {
                        session.fail(NetherNetError::ConnectionClosed)
                    })
                    .unwrap();
            } else {
                connection.close();
            }
            assert!(futures::poll!(&mut before).is_ready());
            assert!(futures::poll!(std::pin::pin!(connection.finished())).is_ready());
        }
    }
}
