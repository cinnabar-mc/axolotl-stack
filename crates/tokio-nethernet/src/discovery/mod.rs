//! LAN Discovery for NetherNet.
//!
//! This module implements the encrypted UDP-based LAN discovery protocol
//! used by Minecraft: Bedrock Edition for local network games.
//!
//! # Overview
//!
//! LAN discovery uses UDP port 7551 with encrypted packets:
//! - **RequestPacket** - Broadcast by clients to find servers
//! - **ResponsePacket** - Sent by servers with game info
//! - **MessagePacket** - Used to exchange NetherNet signals over LAN
//! - **ReliablePacket**, **AcknowledgementPacket** - A message that is repeated until the
//!   peer has it, between peers since 1.26.70
//!
//! Wire behavior follows upstream `discovery/packet.go:Marshal/Unmarshal`,
//! `discovery/crypto.go:encrypt/decrypt`, and the version 7
//! `discovery/server_data.go:ServerData.MarshalBinary` layout. Timing and
//! addressing follow the real client's LAN discovery (see
//! `PARITY.md`, rows L9-L13): requests every 2 s to every interface's directed
//! broadcast, only while not announcing; peer addresses are learned from
//! responses and messages and expire after 60 s; discovered servers after 5 s.
//! Locally, at most 1024 peer identities and their responses are retained.
//! A full 128-signal queue drops new signals, and a full UDP send queue drops
//! discovery replies, so spam cannot suspend reception while awaiting a consumer.

mod crypto;
mod fit;
mod on_link;
/// Public encrypted/HMAC packet codec (`encode_*` / `decode`), usable without
/// a socket, e.g. by custom transports and benchmarks.
pub mod packet;
mod reliable;

pub use packet::{ServerData, ServerDataBuilder, TransportLayer};

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::net::UdpSocket;
use tokio::sync::{RwLock, mpsc};
use tracing::{debug, trace, warn};

use crate::peers::{MAX_OFFERS_PER_ADDRESS, Peers};
use crate::signaling::{OfferSource, Signal, SignalType, Signaling, SignalingChannel, holder};
use on_link::OnLink;
use reliable::Reliable;

/// Upstream `discovery/listener.go:ListenConfig.Listen` (`DefaultPort`).
pub const DEFAULT_PORT: u16 = 7551;

/// Receive capacity from upstream `discovery/listener.go:Listener.listen` (`maxUDPPacketSize`).
const MAX_UDP_PACKET_SIZE: usize = 65_535;
/// Local resource policy, not a wire constant. Responses share the admitted address set.
const MAX_DISCOVERY_PEERS: usize = 1024;

/// First delay after a non-benign receive error; doubles per consecutive error.
const RECV_ERROR_INITIAL_BACKOFF: Duration = Duration::from_millis(10);
/// Longest delay between receive attempts while the socket keeps failing.
const RECV_ERROR_MAX_BACKOFF: Duration = Duration::from_secs(1);

/// What the receive loop does after `recv_from` fails. It never stops: the
/// socket stays bound for the listener's lifetime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecvErrorAction {
    /// Expected noise for broadcast UDP; receive again at once.
    Ignore,
    /// Log, wait, and receive again.
    Backoff,
}

fn recv_error_action(error: &std::io::Error) -> RecvErrorAction {
    use std::io::ErrorKind;
    match error.kind() {
        // ICMP port unreachable for an earlier send (WSAECONNRESET on
        // Windows, ECONNREFUSED elsewhere) and interrupted calls.
        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused | ErrorKind::Interrupted => {
            return RecvErrorAction::Ignore;
        }
        _ => {}
    }
    // WSAEMSGSIZE: Windows reports a truncated datagram as an error.
    #[cfg(windows)]
    if error.raw_os_error() == Some(10040) {
        return RecvErrorAction::Ignore;
    }
    RecvErrorAction::Backoff
}

/// Configuration for discovery listener.
#[derive(Clone)]
pub struct DiscoveryListenerConfig {
    /// Network ID for this listener. Randomly generated if zero.
    pub network_id: u64,
    /// Destination of discovery requests. The default limited broadcast
    /// `255.255.255.255:7551` is expanded like the client's network
    /// discovery: the directed broadcast of every non-loopback,
    /// non-link-local IPv4 interface plus `ff02::1` from an IPv6 socket, all
    /// on this port, falling back to the limited broadcast when no interface
    /// qualifies (Windows sends a limited broadcast on one interface only).
    /// Any other address, e.g. `127.0.0.1:7551`, is used as given.
    pub broadcast_addr: SocketAddr,
    /// Broadcast interval; default 2 s (the client's 2000 ms, upstream
    /// `discovery/listener.go:Listener.background`).
    pub broadcast_interval: Duration,
    /// Peer address expiry; default 60 s, the client's LAN peer database
    /// (go-nethernet uses 15 s).
    pub address_timeout: Duration,
    /// Discovered-server expiry; default 5 s, the client's server list.
    pub response_timeout: Duration,
    /// Whom a server listens to; `None` for anybody. The source of a datagram can be
    /// forged, and what answers it goes to that address, so a server that others than its
    /// neighbours can reach sets this.
    pub guard: Option<LanGuard>,
}

/// Takes datagrams from the machine's own networks alone, and from each address (an IPv6
/// /64) at most 120 requests and `max_offers` offers in 30 s. Local resource policy.
#[derive(Debug, Clone)]
pub struct LanGuard {
    /// The address of the one interface whose network counts; `None` for all of them.
    pub interface: Option<IpAddr>,
    pub max_offers: usize,
}

impl Default for LanGuard {
    fn default() -> Self {
        Self {
            interface: None,
            max_offers: MAX_OFFERS_PER_ADDRESS,
        }
    }
}

/// A [`LanGuard`] at work.
struct Guard {
    on_link: OnLink,
    peers: Arc<Peers>,
}

impl Guard {
    fn new(guard: &LanGuard) -> Self {
        Self {
            on_link: OnLink::new(guard.interface),
            peers: Peers::new(guard.max_offers),
        }
    }
}

impl Default for DiscoveryListenerConfig {
    fn default() -> Self {
        Self {
            network_id: rand::random(),
            broadcast_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), DEFAULT_PORT),
            broadcast_interval: Duration::from_secs(2),
            address_timeout: Duration::from_secs(60),
            response_timeout: Duration::from_secs(5),
            guard: None,
        }
    }
}

/// Address mapping with timestamp for expiration.
struct AddressEntry {
    addr: SocketAddr,
    /// The discovery version the peer speaks.
    version: u64,
    last_seen: Instant,
}

/// Decoded server data with the time it was last received.
struct ResponseEntry {
    data: Vec<u8>,
    last_seen: Instant,
}

/// Request destinations for a configured limited broadcast on `port`, as the
/// client computes them: `ip | !netmask` for every IPv4 network that is not
/// loopback, link-local (169.254/16) or a single host, deduplicated; `ff02::1`
/// when sending from an IPv6 socket; the limited broadcast if no IPv4 network
/// qualifies.
pub(crate) fn request_destinations(
    networks: impl IntoIterator<Item = (Ipv4Addr, Ipv4Addr)>,
    port: u16,
    ipv6_socket: bool,
) -> Vec<SocketAddr> {
    let mut destinations: Vec<SocketAddr> = Vec::new();
    for (ip, netmask) in networks {
        if ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || netmask == Ipv4Addr::BROADCAST
        {
            continue;
        }
        let broadcast = Ipv4Addr::from(ip.to_bits() | !netmask.to_bits());
        let destination = SocketAddr::new(IpAddr::V4(broadcast), port);
        if !destinations.contains(&destination) {
            destinations.push(destination);
        }
    }
    if destinations.is_empty() {
        destinations.push(SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port));
    }
    if ipv6_socket {
        // IPv4 destinations travel as v4-mapped addresses on a dual-stack socket.
        for destination in &mut destinations {
            if let IpAddr::V4(v4) = destination.ip() {
                destination.set_ip(IpAddr::V6(v4.to_ipv6_mapped()));
            }
        }
        destinations.push(SocketAddr::new(IpAddr::V6(ALL_NODES), port));
    }
    destinations
}

/// IPv4 networks of the local interfaces, `(address, netmask)`.
fn local_ipv4_networks() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces
            .into_iter()
            .filter_map(|interface| match interface.addr {
                if_addrs::IfAddr::V4(v4) => Some((v4.ip, v4.netmask)),
                if_addrs::IfAddr::V6(_) => None,
            })
            .collect(),
        Err(error) => {
            trace!(%error, "Interface enumeration failed; using the limited broadcast");
            Vec::new()
        }
    }
}

/// LAN Discovery listener implementing the `Signaling` trait.
pub struct DiscoveryListener {
    socket: Arc<UdpSocket>,
    config: DiscoveryListenerConfig,
    addresses: RwLock<HashMap<u64, AddressEntry>>,
    responses: RwLock<HashMap<u64, ResponseEntry>>,
    /// Encoded server data. A synchronous lock: `Signaling::set_pong_data`
    /// is not async and must never drop an update, and no guard is held
    /// across an await.
    pong_data: parking_lot::RwLock<Option<Vec<u8>>>,
    signal_tx: mpsc::Sender<Signal>,
    signal_rx: RwLock<Option<mpsc::Receiver<Signal>>>,
    /// Reused wire-text buffer for outgoing signals; held only while encoding.
    signal_text: parking_lot::Mutex<String>,
    guard: Option<Guard>,
    reliable: Arc<Reliable>,
}

/// The group that requests over IPv6 go to.
const ALL_NODES: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1);

impl DiscoveryListener {
    /// Bind to the specified address for LAN discovery.
    /// `[::]` takes IPv4 peers as well, on every system.
    pub async fn bind(
        addr: &str,
        mut config: DiscoveryListenerConfig,
    ) -> std::io::Result<Arc<Self>> {
        if config.network_id == 0 {
            config.network_id = rand::random();
        }
        if config.broadcast_interval.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "broadcast interval must be nonzero",
            ));
        }
        let socket = Arc::new(match addr.parse() {
            Ok(addr) => crate::dual_stack::udp(addr)?,
            Err(_) => UdpSocket::bind(addr).await?,
        });
        socket.set_broadcast(true)?;

        let (signal_tx, signal_rx) = mpsc::channel(128);

        let listener = Arc::new(Self {
            socket,
            guard: config.guard.as_ref().map(Guard::new),
            config,
            addresses: RwLock::new(HashMap::new()),
            responses: RwLock::new(HashMap::new()),
            pong_data: parking_lot::RwLock::new(None),
            signal_tx,
            signal_rx: RwLock::new(Some(signal_rx)),
            signal_text: parking_lot::Mutex::new(String::new()),
            reliable: Reliable::new(),
        });

        let l = listener.clone();
        tokio::spawn(async move { l.listen_loop().await });

        let l = listener.clone();
        tokio::spawn(async move { l.background_loop().await });

        Ok(listener)
    }

    /// Actual UDP bind address, including an OS-assigned ephemeral port.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Take the signal receiver for routing to nethernet.
    pub async fn take_signal_receiver(&self) -> Option<mpsc::Receiver<Signal>> {
        self.signal_rx.write().await.take()
    }

    /// Set server data for responding to discovery requests. While server
    /// data is set, this listener announces and stops sending requests (the
    /// client only broadcasts while browsing).
    ///
    /// Names that are too long for one datagram are cut: consoles do not get the fragments
    /// of a longer one.
    pub async fn set_server_data(&self, data: ServerData) {
        self.announce(data);
    }

    fn announce(&self, mut data: ServerData) {
        data.fit();
        *self.pong_data.write() = Some(data.encode());
    }

    /// Send the current server data to `addr` without a request. The client
    /// lists any response it receives while browsing (it keeps no pending
    /// request state), so this makes a server visible to a client whose
    /// broadcasts cannot reach this socket, e.g. a loopback-only one.
    pub async fn send_server_data_to(&self, addr: SocketAddr) -> std::io::Result<()> {
        let response = match self.pong_data.read().as_ref() {
            Some(data) => packet::encode_response(self.config.network_id, data),
            None => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "no server data set",
                ));
            }
        };
        self.socket.send_to(&response, addr).await.map(|_| ())
    }

    /// Get discovered servers and their decoded application data (not ASCII
    /// hex), excluding servers silent for longer than `response_timeout`.
    pub async fn responses(&self) -> HashMap<u64, Vec<u8>> {
        let timeout = self.config.response_timeout;
        self.responses
            .read()
            .await
            .iter()
            .filter(|(_, entry)| entry.last_seen.elapsed() <= timeout)
            .map(|(id, entry)| (*id, entry.data.clone()))
            .collect()
    }

    async fn listen_loop(&self) {
        // Full UDP-sized storage prevents OS-level truncation of ordinary datagrams.
        let mut buf = vec![0u8; MAX_UDP_PACKET_SIZE];
        let mut backoff = RECV_ERROR_INITIAL_BACKOFF;
        debug!("Discovery listener started, waiting for packets...");
        loop {
            match self.socket.recv_from(&mut buf).await {
                Ok((len, addr)) => {
                    backoff = RECV_ERROR_INITIAL_BACKOFF;
                    // A capacity-sized read may be truncated (e.g. a jumbogram).
                    if len == buf.len() {
                        continue;
                    }
                    trace!(
                        from = %addr,
                        len = len,
                        "Received UDP packet"
                    );

                    if let Err(e) = self.handle_packet(&buf[..len], addr).await {
                        debug!(error = %e, from = %addr, "Error handling discovery packet");
                    }
                }
                Err(e) => match recv_error_action(&e) {
                    RecvErrorAction::Ignore => {
                        trace!(error = %e, "Ignoring discovery receive error");
                    }
                    RecvErrorAction::Backoff => {
                        // A receive error is a property of one datagram or a
                        // momentary socket condition (ICMP unreachable, no
                        // buffers, an interface going down), never a reason
                        // to stop serving LAN discovery. Back off so a
                        // persistent error cannot spin the task.
                        warn!(
                            error = %e,
                            retry_ms = backoff.as_millis() as u64,
                            "Discovery socket receive error"
                        );
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(RECV_ERROR_MAX_BACKOFF);
                    }
                },
            }
        }
    }

    async fn background_loop(&self) {
        let mut interval = tokio::time::interval(self.config.broadcast_interval);
        let mut joined = HashSet::new();
        let mut joined_at = None::<Instant>;
        loop {
            interval.tick().await;

            if joined_at.is_none_or(|at| at.elapsed() >= on_link::REFRESH) {
                joined_at = Some(Instant::now());
                self.join_all_nodes(&mut joined);
            }

            self.expire_peers(Instant::now()).await;
            if let Some(guard) = &self.guard {
                guard.on_link.refresh();
            }

            if self.pong_data.read().is_some() {
                continue;
            }
            let request = packet::encode_request(self.config.network_id);
            for destination in self.request_destinations() {
                if let Err(e) = self.socket.send_to(&request, destination).await {
                    trace!(error = %e, to = %destination, "Failed to send discovery request");
                }
            }
        }
    }

    /// Hears the requests that come over IPv6, on every interface that has it. `joined` are
    /// those where it does already. Without it peers are still found over IPv4.
    fn join_all_nodes(&self, joined: &mut HashSet<u32>) {
        let every = |local: SocketAddr| local.is_ipv6() && local.ip().is_unspecified();
        if !self.socket.local_addr().is_ok_and(every) {
            return;
        }
        if joined.is_empty() {
            let _ = self.socket.set_multicast_loop_v6(false);
        }
        let only = self.config.guard.as_ref().and_then(|guard| guard.interface);
        let interfaces = on_link::ipv6_interfaces(only);
        // One that went away and comes back is joined again.
        joined.retain(|index| interfaces.contains(index));
        for index in interfaces {
            if joined.insert(index)
                && let Err(error) = self.socket.join_multicast_v6(&ALL_NODES, index)
            {
                debug!(%error, index, "No LAN discovery over IPv6 on an interface");
            }
        }
    }

    fn request_destinations(&self) -> Vec<SocketAddr> {
        let configured = self.config.broadcast_addr;
        if configured.ip() != IpAddr::V4(Ipv4Addr::BROADCAST) {
            return vec![configured];
        }
        let ipv6_socket = self.socket.local_addr().is_ok_and(|local| local.is_ipv6());
        request_destinations(local_ipv4_networks(), configured.port(), ipv6_socket)
    }

    async fn expire_peers(&self, now: Instant) {
        let mut addrs = self.addresses.write().await;
        addrs.retain(|_, entry| {
            now.saturating_duration_since(entry.last_seen) <= self.config.address_timeout
        });
        self.responses.write().await.retain(|id, entry| {
            addrs.contains_key(id)
                && now.saturating_duration_since(entry.last_seen) <= self.config.response_timeout
        });
    }

    /// Record `sender_id` as `entry`; false when a new identity would exceed
    /// the peer budget (existing peers stay usable during a flood).
    fn learn_address(
        addrs: &mut HashMap<u64, AddressEntry>,
        sender_id: u64,
        entry: AddressEntry,
    ) -> bool {
        // Nobody is called zero; vanilla keeps no address for it either.
        if sender_id == 0 || !addrs.contains_key(&sender_id) && addrs.len() >= MAX_DISCOVERY_PEERS {
            return false;
        }
        addrs.insert(sender_id, entry);
        true
    }

    /// Whether a guarded server hears the signal of `sender_id` from where `new` says: only
    /// one that `offers` gets a place, and the place is that address's. A full table takes
    /// one from the address that has the most, so that nobody can keep others out.
    fn may_signal(
        addrs: &mut HashMap<u64, AddressEntry>,
        sender_id: u64,
        new: AddressEntry,
        offers: bool,
    ) -> bool {
        if let Some(entry) = addrs.get_mut(&sender_id) {
            let same = holder(entry.addr.ip()) == holder(new.addr.ip());
            if same {
                *entry = new;
            }
            return same;
        }
        if !offers || sender_id == 0 {
            return false;
        }
        if addrs.len() >= MAX_DISCOVERY_PEERS {
            let mut held: HashMap<IpAddr, usize> = HashMap::new();
            for entry in addrs.values() {
                *held.entry(holder(entry.addr.ip())).or_default() += 1;
            }
            let least_needed = addrs.iter().max_by_key(|(_, entry)| {
                let held = held[&holder(entry.addr.ip())];
                (held, std::cmp::Reverse(entry.last_seen))
            });
            if let Some(id) = least_needed.map(|(id, _)| *id) {
                addrs.remove(&id);
            }
        }
        addrs.insert(sender_id, new);
        true
    }

    /// A saturated UDP send queue must not stall inbound signaling.
    fn answer(&self, packet: &[u8], addr: SocketAddr) -> std::io::Result<()> {
        match self.socket.try_send_to(packet, addr) {
            Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => Err(e),
            _ => Ok(()),
        }
    }

    async fn handle_packet(&self, data: &[u8], addr: SocketAddr) -> anyhow::Result<()> {
        if let Some(guard) = &self.guard
            && !guard.on_link.contains(addr)
        {
            return Ok(());
        }
        let (pkt, sender) = packet::decode_from(data).map_err(|e| anyhow::anyhow!("{}", e))?;
        let sender_id = sender.id;

        if sender_id == self.config.network_id {
            return Ok(());
        }
        let (pkt, delivery) = match pkt {
            packet::Packet::Reliable(reliable) => {
                if reliable.delivery.recipient_id != self.config.network_id {
                    return Ok(());
                }
                // Vanilla neither handles nor acknowledges such a packet.
                if sender.version == 0
                    || reliable.delivery.sequence == 0
                    || reliable.sender_id != sender_id
                {
                    anyhow::bail!("invalid reliable packet");
                }
                let message = packet::Packet::Message(reliable.message);
                (message, Some(reliable.delivery))
            }
            other => (other, None),
        };
        // A copy is no second offer.
        let repeated = delivery.is_some_and(|delivery| self.reliable.knows(sender_id, &delivery));
        if let Some(guard) = &self.guard {
            let offer = !repeated
                && matches!(&pkt, packet::Packet::Message(message)
                    if message.data.starts_with("CONNECTREQUEST"));
            let allowed = if offer {
                guard.peers.may_offer(addr.ip())
            } else {
                guard.peers.may_ask(addr.ip())
            };
            if !allowed {
                return Ok(());
            }
        }
        let now = Instant::now();
        if let Some(delivery) = delivery {
            self.reliable.remember(sender_id, &delivery, now);
            let has_it = packet::encode_acknowledgement(
                self.config.network_id,
                &packet::Delivery {
                    recipient_id: sender_id,
                    ..delivery
                },
            );
            if let Err(error) = self.answer(&has_it, addr) {
                // The message still counts: its copies are only acknowledged.
                debug!(%error, to = %addr, "Failed to acknowledge a signal");
            }
            if repeated {
                return Ok(());
            }
        }
        let entry = AddressEntry {
            addr,
            version: sender.version,
            last_seen: now,
        };

        match pkt {
            packet::Packet::Acknowledgement(delivery) => {
                if delivery.recipient_id == self.config.network_id {
                    self.reliable.acknowledged(sender_id, addr.ip(), &delivery);
                }
            }
            packet::Packet::Reliable(_) => unreachable!("its message was taken out above"),
            // Whoever announces looks for nobody.
            packet::Packet::Response(_) if self.pong_data.read().is_some() => {}
            // Requests are answered at their source but teach no address
            // (the client's peer database learns from responses and messages).
            packet::Packet::Request => {
                if let Some(data) = self.pong_data.read().as_ref() {
                    trace!(to = %addr, len = data.len(), "Sending discovery response");
                    let response = packet::encode_response(self.config.network_id, data);
                    self.answer(&response, addr)?;
                }
            }
            packet::Packet::Response(data) => {
                // Same lock ordering as expiry: never retain responses for expired peers.
                let mut addrs = self.addresses.write().await;
                if Self::learn_address(&mut addrs, sender_id, entry) {
                    self.responses.write().await.insert(
                        sender_id,
                        ResponseEntry {
                            data,
                            last_seen: now,
                        },
                    );
                }
            }
            packet::Packet::Message(msg) if self.guard.is_some() => {
                if msg.recipient_id != self.config.network_id
                    || msg.data == "Ping"
                    || msg.data.is_empty()
                {
                    return Ok(());
                }
                let signal = Signal::parse_owned(msg.data, sender_id.to_string())?;
                let offers = signal.typ == SignalType::Offer;
                let mut addrs = self.addresses.write().await;
                if Self::may_signal(&mut addrs, sender_id, entry, offers) {
                    let _ = self.signal_tx.try_send(signal);
                }
            }
            packet::Packet::Message(msg) => {
                let learned =
                    Self::learn_address(&mut *self.addresses.write().await, sender_id, entry);
                if !learned
                    || msg.recipient_id != self.config.network_id
                    || msg.data == "Ping"
                    || msg.data.is_empty()
                {
                    return Ok(());
                }
                let signal = Signal::parse_owned(msg.data, sender_id.to_string())?;
                // Bounded overload policy: drop newest signal rather than block UDP reception.
                let _ = self.signal_tx.try_send(signal);
            }
        }

        Ok(())
    }
}

#[async_trait]
impl Signaling for DiscoveryListener {
    async fn signal(&self, signal: Signal) -> anyhow::Result<()> {
        let network_id: u64 = signal
            .network_id
            .parse()
            .map_err(|_| anyhow::anyhow!("Invalid network ID"))?;

        let (addr, version) = self
            .addresses
            .read()
            .await
            .get(&network_id)
            .map(|entry| (entry.addr, entry.version))
            .ok_or_else(|| anyhow::anyhow!("No address for network ID {}", network_id))?;
        let own_id = self.config.network_id;
        if version == 0 {
            let packet = {
                let mut text = self.signal_text.lock();
                text.clear();
                signal.write_wire(&mut text);
                packet::encode_message(own_id, network_id, &text)
            };
            self.socket.send_to(&packet, addr).await?;
            return Ok(());
        }
        let mut text = String::new();
        signal.write_wire(&mut text);
        fit::to_one_datagram(&mut text, addr.ip());
        self.reliable
            .send(&self.socket, own_id, (network_id, addr), &text)
            .await?;
        Ok(())
    }

    fn network_id(&self) -> String {
        self.config.network_id.to_string()
    }

    /// LAN negotiation is non-trickle in both directions: the client's LAN
    /// host answers LAN offers without trickle, and the 1.26.52 client's LAN
    /// offer carries all its
    /// host candidates inline and is never followed by `CANDIDATEADD`
    /// (real-client capture, PARITY.md N1/N7).
    fn disable_trickle_ice(&self) -> bool {
        true
    }

    async fn offer_source(&self, offer: &Signal) -> OfferSource {
        let Ok(id) = offer.network_id.parse::<u64>() else {
            return OfferSource::Gone;
        };
        let addresses = self.addresses.read().await;
        let from = addresses.get(&id).map(|entry| entry.addr.ip());
        from.map_or(OfferSource::Gone, OfferSource::Address)
    }

    /// Vanilla LAN peers need no `a=identity`: BDS 1.26.51 answers LAN offers
    /// without one and accepts identityless LAN offers (its HTTP signaling
    /// rejects them with 37). Present identities are still verified.
    fn requires_identity(&self) -> bool {
        false
    }

    fn set_pong_data(&self, data: &[u8]) {
        let s = String::from_utf8_lossy(data);
        let parts: Vec<&str> = s.split(';').collect();
        if parts.len() >= 9 {
            let server_data = ServerData {
                server_name: parts.get(1).unwrap_or(&"").to_string(),
                level_name: parts.get(7).unwrap_or(&"").to_string(),
                player_count: parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(0),
                max_player_count: parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(0),
                game_type: match parts[8].trim().to_ascii_lowercase().as_str() {
                    "creative" => 1,
                    "adventure" => 2,
                    _ => 0,
                },
                editor_world: false,
                hardcore: false,
                transport_layer: TransportLayer::NetherNet,
                connection_type: 4,
                ..Default::default()
            };
            self.announce(server_data);
        }
    }
}

#[async_trait]
impl SignalingChannel for DiscoveryListener {
    async fn take_signal_receiver(&self) -> Option<mpsc::Receiver<Signal>> {
        self.signal_rx.write().await.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn listener() -> DiscoveryListener {
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let (signal_tx, signal_rx) = mpsc::channel(128);
        DiscoveryListener {
            socket,
            config: DiscoveryListenerConfig {
                network_id: 42,
                ..Default::default()
            },
            addresses: RwLock::new(HashMap::new()),
            responses: RwLock::new(HashMap::new()),
            pong_data: parking_lot::RwLock::new(None),
            signal_tx,
            signal_rx: RwLock::new(Some(signal_rx)),
            signal_text: parking_lot::Mutex::new(String::new()),
            guard: None,
            reliable: Reliable::new(),
        }
    }

    /// A server with an open port hears strangers too. It keeps nothing of them, answers
    /// nothing, and a neighbour has a number of offers.
    #[tokio::test]
    async fn a_guarded_server_takes_a_number_of_offers_from_neighbours() {
        let mut listener = listener().await;
        listener.guard = Some(Guard::new(&LanGuard {
            interface: Some("127.0.0.1".parse().unwrap()),
            max_offers: 2,
        }));
        let mut signals = listener.take_signal_receiver().await.unwrap();
        let offer = |id| packet::encode_message(id, 42, "CONNECTREQUEST 1 v=0");
        let stranger = "192.0.2.1:7551".parse().unwrap();
        listener.handle_packet(&offer(1), stranger).await.unwrap();
        assert!(signals.try_recv().is_err());
        assert!(listener.addresses.read().await.is_empty());
        // Another name each time, from one address.
        let neighbour = "127.0.0.1:12345".parse().unwrap();
        for id in 1..=5 {
            listener.handle_packet(&offer(id), neighbour).await.unwrap();
        }
        let first = signals.try_recv().unwrap();
        assert_eq!(
            listener.offer_source(&first).await,
            OfferSource::Address("127.0.0.1".parse().unwrap())
        );
        assert!(signals.try_recv().is_ok());
        assert!(signals.try_recv().is_err());
        assert_eq!(listener.addresses.read().await.len(), 2);
    }

    /// A peer of 1.26.70 repeats its offer until it hears that we have it: every copy is
    /// acknowledged, one is an offer, and the answer to it comes the same way.
    #[tokio::test]
    async fn a_repeated_offer_is_one_offer() {
        let mut listener = listener().await;
        listener.guard = Some(Guard::new(&LanGuard {
            interface: Some("127.0.0.1".parse().unwrap()),
            max_offers: 1,
        }));
        listener.socket.writable().await.unwrap();
        let mut signals = listener.take_signal_receiver().await.unwrap();
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let from = peer.local_addr().unwrap();
        let mut buf = vec![0; MAX_UDP_PACKET_SIZE];
        let mut heard = async || {
            let len = tokio::time::timeout(Duration::from_secs(5), peer.recv(&mut buf))
                .await
                .unwrap()
                .unwrap();
            packet::decode_from(&buf[..len]).unwrap()
        };
        let delivery = packet::Delivery {
            recipient_id: 42,
            nonce: 9,
            sequence: 3,
        };
        let offer = packet::encode_reliable(7, &delivery, "CONNECTREQUEST 1 v=0");
        for _ in 0..3 {
            listener.handle_packet(&offer, from).await.unwrap();
            let (packet::Packet::Acknowledgement(answer), sender) = heard().await else {
                panic!("no acknowledgement");
            };
            assert_eq!((sender.id, sender.version), (42, 1));
            let to_peer = packet::Delivery {
                recipient_id: 7,
                ..delivery
            };
            assert_eq!(answer, to_peer);
        }
        let offer = signals.try_recv().unwrap();
        assert!(signals.try_recv().is_err());

        let refusal = Signal::error(1, "7".into(), crate::SignalErrorCode::InactivityTimeout);
        assert_eq!(offer.network_id, refusal.network_id);
        listener.signal(refusal.clone()).await.unwrap();
        let (packet::Packet::Reliable(answer), _) = heard().await else {
            panic!("the answer is not a reliable packet");
        };
        assert_eq!(answer.message.recipient_id, 7);
        let has_it = packet::Delivery {
            recipient_id: 42,
            ..answer.delivery
        };
        let has_it = packet::encode_acknowledgement(7, &has_it);
        listener.handle_packet(&has_it, from).await.unwrap();

        // One of before 1.26.70 would not know such a packet.
        let entry = |version| AddressEntry {
            addr: from,
            version,
            last_seen: Instant::now(),
        };
        listener.addresses.write().await.insert(7, entry(0));
        listener.signal(refusal).await.unwrap();
        while let (answer, _) = heard().await
            && !matches!(answer, packet::Packet::Message(_))
        {}
    }

    /// Nothing answers a reliable packet that vanilla would not take, or one for others.
    #[tokio::test]
    async fn an_invalid_reliable_packet_gets_no_answer() {
        let listener = listener().await;
        listener.socket.writable().await.unwrap();
        let mut signals = listener.take_signal_receiver().await.unwrap();
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let from = peer.local_addr().unwrap();
        for (recipient_id, sequence, sender) in [(42, 0, 7), (43, 1, 7), (42, 1, 42)] {
            let delivery = packet::Delivery {
                recipient_id,
                nonce: 9,
                sequence,
            };
            let offer = packet::encode_reliable(sender, &delivery, "CONNECTREQUEST 1 v=0");
            let _ = listener.handle_packet(&offer, from).await;
        }
        assert!(signals.try_recv().is_err());
        assert!(listener.addresses.read().await.is_empty());
        let mut buf = [0; 2048];
        let answer = tokio::time::timeout(Duration::from_millis(200), peer.recv(&mut buf));
        assert!(answer.await.is_err());
    }

    /// Only an offer to this server gets its sender a place, and nobody else can use it.
    #[tokio::test]
    async fn a_guarded_server_keeps_only_who_offers_to_it() {
        let mut listener = listener().await;
        listener.guard = Some(Guard::new(&LanGuard::default()));
        let mut signals = listener.take_signal_receiver().await.unwrap();
        let from = "127.0.0.1:12345".parse().unwrap();
        for message in [
            packet::encode_message(7, 99, "CONNECTREQUEST 1 v=0"),
            packet::encode_message(7, 42, "Ping"),
            packet::encode_message(7, 42, "CANDIDATEADD 1 candidate:x"),
            packet::encode_message(7, 42, "CONNECTERROR 1 14"),
        ] {
            listener.handle_packet(&message, from).await.unwrap();
        }
        let nonsense = packet::encode_message(7, 42, "CONNECTREQUEST nonsense");
        assert!(listener.handle_packet(&nonsense, from).await.is_err());
        assert!(listener.addresses.read().await.is_empty());
        assert!(signals.try_recv().is_err());

        let offer = packet::encode_message(7, 42, "CONNECTREQUEST 1 v=0");
        listener.handle_packet(&offer, from).await.unwrap();
        let end = packet::encode_message(7, 42, "CONNECTERROR 1 14");
        let other = "127.0.0.2:12345".parse().unwrap();
        listener.handle_packet(&end, other).await.unwrap();
        assert_eq!(signals.try_recv().unwrap().typ, SignalType::Offer);
        assert!(signals.try_recv().is_err(), "not in another's name");
        listener.handle_packet(&end, from).await.unwrap();
        assert_eq!(signals.try_recv().unwrap().typ, SignalType::Error);
    }

    /// A full table has room for a newcomer, at the cost of whoever has the most.
    #[test]
    fn a_full_table_turns_away_who_holds_the_most() {
        let now = Instant::now();
        let from = |host: u8| SocketAddr::from(([192, 0, 2, host], 7551));
        let mut addrs = HashMap::new();
        let offer = |addrs: &mut HashMap<_, _>, id: u64, host: u8| {
            let entry = AddressEntry {
                addr: from(host),
                version: 1,
                last_seen: now + Duration::from_millis(id),
            };
            assert!(DiscoveryListener::may_signal(addrs, id, entry, true));
        };
        offer(&mut addrs, 1, 1);
        for id in 2..=MAX_DISCOVERY_PEERS as u64 {
            offer(&mut addrs, id, 2);
        }
        offer(&mut addrs, 5000, 3);
        offer(&mut addrs, 5001, 2);
        assert_eq!(addrs.len(), MAX_DISCOVERY_PEERS);
        for (id, there) in [(1, true), (2, false), (3, false), (4, true), (5000, true)] {
            assert_eq!(addrs.contains_key(&id), there, "{id}");
        }
    }

    /// 200 requests in a moment get 120 answers.
    #[tokio::test]
    async fn a_guarded_server_answers_a_number_of_requests() {
        let mut listener = listener().await;
        listener.guard = Some(Guard::new(&LanGuard::default()));
        listener.set_server_data(ServerData::default()).await;
        listener.socket.writable().await.unwrap();
        let requester = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let from = requester.local_addr().unwrap();
        let mut reply = vec![0; MAX_UDP_PACKET_SIZE];
        for asked in 1..=200 {
            let request = packet::encode_request(7);
            listener.handle_packet(&request, from).await.unwrap();
            if asked <= 120 {
                let answer = requester.recv(&mut reply);
                let answer = tokio::time::timeout(Duration::from_secs(5), answer).await;
                answer.expect("an answer").unwrap();
            }
        }
        // It would have been sent before this one.
        listener.send_server_data_to(from).await.unwrap();
        requester.recv(&mut reply).await.unwrap();
        assert!(requester.try_recv(&mut reply).is_err(), "no other answer");
    }

    #[tokio::test]
    async fn an_announcing_server_keeps_no_responses() {
        let listener = listener().await;
        listener.set_server_data(ServerData::default()).await;
        let from = "127.0.0.1:12345".parse().unwrap();
        let response = packet::encode_response(7, b"data");
        listener.handle_packet(&response, from).await.unwrap();
        assert!(listener.addresses.read().await.is_empty());
        assert!(listener.responses.read().await.is_empty());
    }

    #[tokio::test]
    async fn large_sdp_survives_udp_receive() {
        let listener = Arc::new(listener().await);
        let mut signals = listener.take_signal_receiver().await.unwrap();
        let receiver = listener.clone();
        let task = tokio::spawn(async move { receiver.listen_loop().await });
        let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let sdp = format!("v=0\r\n{}", "a=candidate:test\r\n".repeat(256));
        let wire = packet::encode_message(
            u64::MAX,
            42,
            &format!("CONNECTREQUEST 18446744073709551615 {sdp}"),
        );
        for malformed in [&wire[..16], &wire[..1024], &wire[..wire.len() - 1]] {
            sender
                .send_to(malformed, listener.socket.local_addr().unwrap())
                .await
                .unwrap();
        }
        sender
            .send_to(&wire, listener.socket.local_addr().unwrap())
            .await
            .unwrap();
        let result = tokio::time::timeout(Duration::from_secs(2), signals.recv()).await;
        task.abort();
        let signal = result.unwrap().unwrap();
        assert_eq!(
            signal.to_string(),
            format!("CONNECTREQUEST 18446744073709551615 {sdp}")
        );
        assert_eq!(signal.network_id, u64::MAX.to_string());
    }

    #[tokio::test]
    async fn bounded_state_and_full_signal_queue_do_not_block() {
        let listener = listener().await;
        let addr = "127.0.0.1:12345".parse().unwrap();
        for id in 100..1300 {
            listener
                .handle_packet(&packet::encode_response(id, b"data"), addr)
                .await
                .unwrap();
        }
        assert!(listener.addresses.read().await.len() <= 1024);
        assert!(listener.responses.read().await.len() <= 1024);
        let message = packet::encode_message(100, 42, "CONNECTREQUEST 1 v=0");
        tokio::time::timeout(Duration::from_secs(2), async {
            for _ in 0..256 {
                listener.handle_packet(&message, addr).await.unwrap();
            }
        })
        .await
        .expect("full signal queue blocked receive processing");
        listener
            .handle_packet(&packet::encode_response(100, b"updated"), addr)
            .await
            .unwrap();
        assert_eq!(listener.responses().await.get(&100).unwrap(), b"updated");
    }

    #[tokio::test]
    async fn recipient_filter_and_response_expiry() {
        let listener = listener().await;
        let mut signals = listener.take_signal_receiver().await.unwrap();
        let addr = "127.0.0.1:12345".parse().unwrap();
        listener
            .handle_packet(&packet::encode_message(1, 99, "CONNECTREQUEST 1 v=0"), addr)
            .await
            .unwrap();
        assert!(signals.try_recv().is_err());
        listener
            .handle_packet(&packet::encode_message(1, 42, ""), addr)
            .await
            .unwrap();
        listener
            .handle_packet(&packet::encode_response(1, b"data"), addr)
            .await
            .unwrap();
        listener
            .expire_peers(Instant::now() + Duration::from_secs(61))
            .await;
        assert!(listener.addresses.read().await.is_empty());
        assert!(listener.responses().await.is_empty());
    }

    /// The client keeps a peer's address 60 s after its last response or
    /// message but lists a server only 5 s (PARITY.md L12/L13); both used to
    /// share 15 s.
    #[tokio::test]
    async fn expiry_keeps_addresses_60s_and_servers_5s() {
        let listener = listener().await;
        let addr = "127.0.0.1:12345".parse().unwrap();
        listener
            .handle_packet(&packet::encode_response(1, b"data"), addr)
            .await
            .unwrap();
        let start = Instant::now();
        listener.expire_peers(start + Duration::from_secs(4)).await;
        assert!(listener.responses.read().await.contains_key(&1));
        listener.expire_peers(start + Duration::from_secs(20)).await;
        assert!(!listener.responses.read().await.contains_key(&1));
        assert!(listener.addresses.read().await.contains_key(&1));
        listener.expire_peers(start + Duration::from_secs(59)).await;
        assert!(listener.addresses.read().await.contains_key(&1));
        listener.expire_peers(start + Duration::from_secs(61)).await;
        assert!(listener.addresses.read().await.is_empty());
    }

    /// Only responses and messages teach the client a peer's address; a
    /// request (which anyone can send) is answered but leaves no route.
    #[tokio::test]
    async fn requests_do_not_make_a_peer_addressable() {
        let listener = listener().await;
        listener.set_server_data(ServerData::default()).await;
        let requester = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // Replies use `try_send_to`; let the reactor report the fresh socket writable.
        listener.socket.writable().await.unwrap();
        listener
            .handle_packet(&packet::encode_request(7), requester.local_addr().unwrap())
            .await
            .unwrap();
        let mut reply = vec![0; MAX_UDP_PACKET_SIZE];
        let len = tokio::time::timeout(Duration::from_secs(2), requester.recv(&mut reply))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            packet::decode(&reply[..len]).unwrap(),
            (packet::Packet::Response(_), 42)
        ));
        assert!(listener.addresses.read().await.is_empty());
        assert!(
            listener
                .signal(Signal::error(
                    1,
                    "7".into(),
                    crate::SignalErrorCode::InactivityTimeout
                ))
                .await
                .is_err()
        );
        listener
            .handle_packet(
                &packet::encode_message(7, 42, "CANDIDATEADD 1 candidate:x"),
                requester.local_addr().unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            listener.addresses.read().await.get(&7).unwrap().addr,
            requester.local_addr().unwrap()
        );
    }

    /// Requests go to every interface's directed broadcast, as the client's
    /// network discovery computes them; the limited broadcast only when no
    /// interface qualifies; IPv6 sockets add `ff02::1`.
    #[test]
    fn directed_broadcasts_follow_interfaces() {
        let net = |ip: &str, mask: &str| (ip.parse().unwrap(), mask.parse().unwrap());
        let addr = |text: &str| -> SocketAddr { text.parse().unwrap() };
        assert_eq!(
            request_destinations(
                [
                    net("192.168.1.20", "255.255.255.0"),
                    net("10.4.0.7", "255.255.0.0"),
                    net("192.168.1.21", "255.255.255.0"),
                    net("127.0.0.1", "255.0.0.0"),
                    net("169.254.3.4", "255.255.0.0"),
                    net("172.16.0.9", "255.255.255.255"),
                ],
                7551,
                false,
            ),
            [addr("192.168.1.255:7551"), addr("10.4.255.255:7551")]
        );
        assert_eq!(
            request_destinations([net("127.0.0.1", "255.0.0.0")], 7551, false),
            [addr("255.255.255.255:7551")]
        );
        assert_eq!(
            request_destinations([net("192.168.1.20", "255.255.255.0")], 7551, true),
            [addr("[::ffff:192.168.1.255]:7551"), addr("[ff02::1]:7551")]
        );
    }

    /// Receive errors used to end the listen loop on every platform but
    /// Windows, silently stopping LAN discovery for the listener's lifetime.
    #[test]
    fn receive_errors_never_stop_listening() {
        use std::io::{Error, ErrorKind};
        for kind in [
            ErrorKind::ConnectionRefused,
            ErrorKind::ConnectionReset,
            ErrorKind::Interrupted,
        ] {
            assert_eq!(
                recv_error_action(&Error::from(kind)),
                RecvErrorAction::Ignore
            );
        }
        for kind in [
            ErrorKind::Other,
            ErrorKind::OutOfMemory,
            ErrorKind::NetworkDown,
            ErrorKind::AddrNotAvailable,
            ErrorKind::PermissionDenied,
        ] {
            assert_eq!(
                recv_error_action(&Error::from(kind)),
                RecvErrorAction::Backoff
            );
        }
    }

    /// `set_pong_data` used to `try_write` and drop the update whenever a
    /// discovery reply was reading the current data at the same moment.
    #[tokio::test]
    async fn contended_pong_data_update_is_not_dropped() {
        let listener = Arc::new(listener().await);
        let (held, release) = std::sync::mpsc::channel::<()>();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel::<()>();
        let reader = listener.clone();
        let holder = std::thread::spawn(move || {
            let _guard = reader.pong_data.read();
            locked_tx.send(()).unwrap();
            let _ = release.recv_timeout(Duration::from_millis(100));
        });
        locked_rx.recv().unwrap();
        listener.set_pong_data(b"MCPE;Server;1;1.0;2;10;1;Level;Survival;");
        drop(held);
        holder.join().unwrap();
        let encoded = listener.pong_data.read().clone().expect("update dropped");
        let expected = ServerData {
            server_name: "Server".into(),
            level_name: "Level".into(),
            player_count: 2,
            max_player_count: 10,
            game_type: 0,
            editor_world: false,
            hardcore: false,
            transport_layer: TransportLayer::NetherNet,
            connection_type: 4,
            ..Default::default()
        };
        assert_eq!(encoded, expected.encode());
    }
}
