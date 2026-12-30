//! ICE for one NetherNet connection: an rtc-ice agent over one UDP socket per
//! local address, plus server-reflexive discovery and TURN relaying through
//! rtc-turn clients. Sans-IO: inbound datagrams are fed in, outbound
//! datagrams are appended to a transmit list the caller sends.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use rtc_crypto::RTCCryptoProvider;
use rtc_dtls::content::ContentType;
use rtc_dtls::record_layer::record_layer_header::{RECORD_LAYER_HEADER_SIZE, RecordLayerHeader};
use rtc_ice::candidate::candidate_host::CandidateHostConfig;
use rtc_ice::candidate::candidate_pair::CandidatePairState;
use rtc_ice::candidate::candidate_relay::CandidateRelayConfig;
use rtc_ice::candidate::candidate_server_reflexive::CandidateServerReflexiveConfig;
use rtc_ice::candidate::{Candidate, CandidateConfig, CandidateType, unmarshal_candidate};
use rtc_ice::mdns::MulticastDnsMode;
use rtc_ice::network_type::NetworkType;
use rtc_ice::state::ConnectionState;
use rtc_ice::{Agent, AgentConfig, Event as AgentEvent};
use rtc_shared::{TaggedBytesMut, TransportContext, TransportProtocol};
use rtc_stun::integrity::MessageIntegrity;
use rtc_stun::message::{
    BINDING_REQUEST, BINDING_SUCCESS, MESSAGE_HEADER_SIZE, Message as StunMessage,
    TRANSACTION_ID_SIZE, TransactionId,
};
use rtc_turn::client::{Client as TurnClient, ClientConfig as TurnConfig, Event as TurnEvent};
use sansio::Protocol;

use super::sdp::LocalCandidate;
use crate::error::NetherNetError;

/// `Transmit::socket` of the shared mDNS socket (0.0.0.0:5353 joined to
/// 224.0.0.251), bound only once a `.local` candidate needs resolving.
pub(crate) const MDNS_SOCKET: usize = usize::MAX;
const MDNS_PORT: u16 = 5353;
const MDNS_GROUP: SocketAddr = SocketAddr::new(
    IpAddr::V4(std::net::Ipv4Addr::new(224, 0, 0, 251)),
    MDNS_PORT,
);

/// One outbound UDP datagram.
#[derive(Debug)]
pub(crate) struct Transmit {
    pub(crate) socket: usize,
    pub(crate) to: SocketAddr,
    pub(crate) data: BytesMut,
}

/// A resolved `stun:`/`turn:` server from signaling credentials or configuration.
#[derive(Clone, Debug)]
pub(crate) enum IceServerAddr {
    Stun(SocketAddr),
    Turn {
        addr: SocketAddr,
        username: String,
        password: String,
    },
}

/// Bound for packets held while a TURN permission is created (webrtc 0.21
/// `turn_relayer.rs` uses 64); ICE retransmits anything dropped here.
const MAX_QUEUED_PER_PEER: usize = 64;
/// srflx/relay gathering deadline (pion `SetSTUNGatherTimeout` default 5 s).
const GATHER_TIMEOUT: Duration = Duration::from_secs(5);
/// The agent's default 5 s disconnected plus 25 s failed.
const ICE_TIMEOUT: Duration = Duration::from_secs(30);
/// Match rtc-ice's binding request lifetime and bound outstanding check storage.
const CHECK_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_PENDING_CHECKS: usize = 4096;
/// Bound for DTLS records held until pair selection (one flight fits).
const MAX_EARLY_DTLS: usize = 16;

/// Addresses of the peer that are learned from its checks, beside those it was described
/// with. A peer behind a NAT has one for each network it has. Each is sent checks until a
/// pair is chosen, whoever is there, so this bounds to how many a session sends.
const MAX_LEARNED: usize = 4;
/// Checks for a pair from the side that dials: enough to cover a slow answer.
const DIALER_CHECKS: u16 = 300;
/// And from the side that listens, 3 s of them. The dialer's own checks come later than
/// that when its answer is slow, and each is answered with one of ours.
const LISTENER_CHECKS: u16 = 60;

/// Agent timing tuned so nomination never waits on a timer once the first
/// pair succeeds: zero acceptance waits (rtc defaults are 0.5-2 s for
/// srflx/prflx/relay) and a 50 ms check interval with enough attempts to cover
/// a slow answer.
fn agent_config(controlling: bool, resolve_mdns: bool) -> AgentConfig {
    AgentConfig {
        // pion/webrtc-rs default: resolve peers' `.local` host candidates,
        // never publish ours. Disabled, rtc-ice ignores `.local` candidates
        // without querying (the real client never sends them).
        multicast_dns_mode: if resolve_mdns {
            MulticastDnsMode::QueryOnly
        } else {
            MulticastDnsMode::Disabled
        },
        network_types: vec![NetworkType::Udp4, NetworkType::Udp6],
        check_interval: Duration::from_millis(50),
        max_binding_requests: Some(if controlling {
            DIALER_CHECKS
        } else {
            LISTENER_CHECKS
        }),
        // The agent only times its first nomination. Expiry here would delete every pair.
        failed_timeout: Some(Duration::ZERO),
        is_controlling: controlling,
        host_acceptance_min_wait: Some(Duration::ZERO),
        srflx_acceptance_min_wait: Some(Duration::ZERO),
        prflx_acceptance_min_wait: Some(Duration::ZERO),
        relay_acceptance_min_wait: Some(Duration::ZERO),
        ..Default::default()
    }
}

struct TurnServer {
    server: SocketAddr,
    socket: usize,
    client: TurnClient,
    srflx: Option<TransactionId>,
    /// rtc-turn reports stage-1 failures under the original transaction id and
    /// later events under that id with the last byte incremented.
    allocate: Option<[TransactionId; 2]>,
    relayed: Option<SocketAddr>,
    pending_permissions: HashSet<SocketAddr>,
    queued: HashMap<SocketAddr, VecDeque<BytesMut>>,
}

impl TurnServer {
    fn gathering(&self) -> bool {
        self.srflx.is_some() || self.allocate.is_some()
    }
}

pub(crate) enum IceEvent {
    /// A pair was selected; DTLS may start.
    Selected,
    /// ICE failed or closed.
    Failed,
}

pub(super) type Pair = (SocketAddr, SocketAddr);

/// Keep the source until DTLS authenticates the record.
pub(super) struct DtlsDatagram {
    pub(super) pair: Pair,
    data: BytesMut,
}

pub(super) type RecordNumber = (u16, u64);

/// Complete DTLS record headers and the corresponding wire lengths.
fn headers(mut data: &[u8]) -> impl Iterator<Item = (RecordLayerHeader, usize)> + '_ {
    std::iter::from_fn(move || {
        let header = RecordLayerHeader::unmarshal(&mut &data[..]).ok()?;
        let len = RECORD_LAYER_HEADER_SIZE + usize::from(header.content_len);
        data = data.get(len..)?;
        Some((header, len))
    })
}

impl DtlsDatagram {
    /// DTLS counts a repeated handshake once per read. Only established application
    /// records need separate reads to identify which header authenticated.
    pub(super) fn reads(
        mut self,
        established: bool,
    ) -> impl Iterator<Item = (Option<RecordNumber>, BytesMut)> {
        std::iter::from_fn(move || {
            if self.data.is_empty() {
                return None;
            }
            let mut size = self.data.len();
            let mut number = None;
            if established {
                let mut offset = 0;
                for (header, len) in headers(&self.data) {
                    if header.content_type == ContentType::ApplicationData {
                        if offset == 0 {
                            number = Some((header.epoch, header.sequence_number));
                            size = len;
                        } else {
                            size = offset;
                        }
                        break;
                    }
                    offset += len;
                }
            }
            let data = if size == self.data.len() {
                std::mem::take(&mut self.data)
            } else {
                self.data.split_to(size)
            };
            Some((number, data))
        })
    }
}

/// rtc-ice tracks the remote endpoint only. The response must also return to the sending socket.
struct PendingCheck {
    pair: Pair,
    expires: Instant,
    agent_managed: bool,
}

/// The last 12 bytes of the STUN header identify the transaction.
fn transaction_id(data: &[u8]) -> Option<TransactionId> {
    let id = data.get(MESSAGE_HEADER_SIZE - TRANSACTION_ID_SIZE..MESSAGE_HEADER_SIZE)?;
    Some(TransactionId(id.try_into().ok()?))
}

/// Only a matched binding success grants another 30 seconds of outbound consent.
struct CheckedPair {
    responses_received: u64,
    consent_until: Instant,
    probe_after: Instant,
}

pub(super) struct IceLayer {
    agent: Agent,
    provider: Arc<dyn RTCCryptoProvider>,
    pending: HashMap<TransactionId, PendingCheck>,
    hosts: Vec<SocketAddr>,
    servers: Vec<TurnServer>,
    /// ICE transport policy "relay": only relayed candidates and traffic.
    relay_only: bool,
    local_candidates: Vec<LocalCandidate>,
    /// Candidates not yet handed to trickle signaling.
    new_candidates: Vec<LocalCandidate>,
    gather_deadline: Option<Instant>,
    selected: Option<Pair>,
    validated: HashMap<Pair, CheckedPair>,
    newest_application: Option<(RecordNumber, Pair)>,
    dropped_unvalidated: u64,
    fail_at: Option<Instant>, // Inbound silence, independent of outbound consent.
    events: VecDeque<IceEvent>,
    early_dtls: Vec<DtlsDatagram>,
}

fn context(local_addr: SocketAddr, peer_addr: SocketAddr) -> TransportContext {
    TransportContext {
        local_addr,
        peer_addr,
        transport_protocol: TransportProtocol::UDP,
        ecn: None,
    }
}

fn transport(error: impl std::fmt::Display) -> NetherNetError {
    NetherNetError::Transport(error.to_string())
}

fn base_config(addr: SocketAddr) -> CandidateConfig {
    CandidateConfig {
        network: "udp".to_owned(),
        address: addr.ip().to_string(),
        port: addr.port(),
        component: 1,
        ..Default::default()
    }
}

fn describe(
    candidate: &Candidate,
    typ: &'static str,
    related: Option<SocketAddr>,
) -> LocalCandidate {
    let addr = candidate.addr();
    LocalCandidate {
        foundation: candidate.foundation(),
        priority: candidate.priority(),
        address: addr.ip(),
        port: addr.port(),
        typ,
        related: related.map(|r| (r.ip(), r.port())),
    }
}

impl IceLayer {
    /// `hosts[i]` is the bound address of socket `i`.
    pub(crate) fn new(
        now: Instant,
        controlling: bool,
        relay_only: bool,
        resolve_mdns: bool,
        hosts: Vec<SocketAddr>,
        provider: &Arc<dyn RTCCryptoProvider>,
    ) -> Result<Self, NetherNetError> {
        let config = agent_config(controlling, resolve_mdns);
        let mut agent = Agent::new(now, Arc::new(config), provider.clone()).map_err(transport)?;
        let mut local_candidates = Vec::with_capacity(hosts.len());
        if !relay_only {
            for &host in &hosts {
                let candidate = CandidateHostConfig {
                    base_config: base_config(host),
                    ..Default::default()
                }
                .new_candidate_host()
                .map_err(transport)?;
                local_candidates.push(describe(&candidate, "host", None));
                agent.add_local_candidate(candidate).map_err(transport)?;
            }
        }
        Ok(Self {
            agent,
            provider: provider.clone(),
            pending: HashMap::new(),
            new_candidates: local_candidates.clone(),
            local_candidates,
            hosts,
            servers: Vec::new(),
            relay_only,
            gather_deadline: None,
            selected: None,
            events: VecDeque::new(),
            validated: HashMap::new(),
            newest_application: None,
            dropped_unvalidated: 0,
            fail_at: None,
            early_dtls: Vec::new(),
        })
    }

    /// Start srflx/relay gathering against resolved ICE servers. Only one
    /// client exists per (server address, socket): datagrams are routed by
    /// source address, and Xbox credentials list `stun:` and `turn:` for the
    /// same host:port. TURN clients come first and also run the srflx binding,
    /// so a same-address `stun:` adds nothing.
    pub(crate) fn add_servers(
        &mut self,
        now: Instant,
        servers: &[IceServerAddr],
        provider: &Arc<dyn RTCCryptoProvider>,
    ) {
        let turn = servers
            .iter()
            .filter(|server| matches!(server, IceServerAddr::Turn { .. }));
        // Relay-only gathering needs only TURN allocations.
        let stun = servers
            .iter()
            .filter(|server| !self.relay_only && matches!(server, IceServerAddr::Stun(_)));
        let ordered: Vec<&IceServerAddr> = turn.chain(stun).collect();
        for server in ordered {
            self.add_server(now, server, provider);
        }
        if self.servers.iter().any(TurnServer::gathering) && self.gather_deadline.is_none() {
            self.gather_deadline = Some(now + GATHER_TIMEOUT);
        }
    }

    /// One rtc-turn client per (server, same-family socket); failures to start
    /// a query only lose that candidate, as in pion's gatherer.
    fn add_server(
        &mut self,
        now: Instant,
        server: &IceServerAddr,
        provider: &Arc<dyn RTCCryptoProvider>,
    ) {
        let (addr, turn) = match server {
            IceServerAddr::Stun(addr) => (*addr, None),
            IceServerAddr::Turn {
                addr,
                username,
                password,
            } => (*addr, Some((username.clone(), password.clone()))),
        };
        for (socket, &host) in self.hosts.iter().enumerate() {
            if host.is_ipv4() != addr.is_ipv4()
                || self
                    .servers
                    .iter()
                    .any(|server| server.server == addr && server.socket == socket)
            {
                continue;
            }
            let config = TurnConfig {
                stun_serv_addr: addr.to_string(),
                turn_serv_addr: if turn.is_some() {
                    addr.to_string()
                } else {
                    String::new()
                },
                local_addr: host,
                transport_protocol: TransportProtocol::UDP,
                username: turn.as_ref().map(|t| t.0.clone()).unwrap_or_default(),
                password: turn.as_ref().map(|t| t.1.clone()).unwrap_or_default(),
                ..Default::default()
            };
            let Ok(mut client) = TurnClient::new(config, provider.clone()) else {
                continue;
            };
            let srflx = if self.relay_only {
                None
            } else {
                client.send_binding_request(now).ok()
            };
            let allocate = turn
                .as_ref()
                .and_then(|_| client.allocate(now).ok())
                .map(|second| {
                    let mut first = second;
                    first.0[first.0.len() - 1] = first.0[first.0.len() - 1].wrapping_sub(1);
                    [first, second]
                });
            self.servers.push(TurnServer {
                server: addr,
                socket,
                client,
                srflx,
                allocate,
                relayed: None,
                pending_permissions: HashSet::new(),
                queued: HashMap::new(),
            });
        }
    }

    pub(crate) fn local_credentials(&self) -> (String, String) {
        let credentials = self.agent.get_local_credentials();
        (credentials.ufrag.clone(), credentials.pwd.clone())
    }

    /// The pair ICE chose: our address and the peer's.
    pub(crate) fn chosen_pair(&self) -> Option<(SocketAddr, SocketAddr)> {
        self.selected
    }

    /// Tells the peer that `public` leads to the socket `host`: a router forwards it.
    pub(crate) fn add_public_address(&mut self, host: usize, public: SocketAddr) {
        if let Some(&host) = self.hosts.get(host)
            && !self.relay_only
        {
            self.advertise(public, host);
        }
    }

    /// Offers `mapped`, where the peer reaches the socket `host` from outside. What comes
    /// there arrives at that socket, so the agent needs no candidate for it.
    fn advertise(&mut self, mapped: SocketAddr, host: SocketAddr) {
        let config = CandidateServerReflexiveConfig {
            base_config: base_config(mapped),
            rel_addr: host.ip().to_string(),
            rel_port: host.port(),
            url: None,
        };
        let Ok(candidate) = config.new_candidate_server_reflexive() else {
            return;
        };
        let described = describe(&candidate, "srflx", Some(host));
        let known = self
            .local_candidates
            .iter()
            .any(|c| c.address == described.address && c.port == described.port);
        if !known {
            self.local_candidates.push(described.clone());
            self.new_candidates.push(described);
        }
    }

    /// All local candidates gathered so far (for non-trickle descriptions).
    pub(crate) fn local_candidates(&self) -> &[LocalCandidate] {
        &self.local_candidates
    }

    pub(crate) fn take_new_candidates(&mut self) -> Vec<LocalCandidate> {
        std::mem::take(&mut self.new_candidates)
    }

    pub(crate) fn has_new_candidates(&self) -> bool {
        !self.new_candidates.is_empty()
    }

    pub(crate) fn gathering_complete(&self) -> bool {
        self.gather_deadline.is_none()
    }

    pub(crate) fn start(
        &mut self,
        now: Instant,
        controlling: bool,
        remote_ufrag: String,
        remote_pwd: String,
    ) -> Result<(), NetherNetError> {
        self.agent
            .start_connectivity_checks(now, controlling, remote_ufrag, remote_pwd)
            .map_err(transport)?;
        self.fail_at = Some(now + ICE_TIMEOUT);
        Ok(())
    }

    /// Add a `candidate:` / `a=candidate:` line. Filtered candidates (e.g.
    /// mDNS names, TCP) are ignored like pion's agent.
    pub(crate) fn add_remote_candidate(&mut self, line: &str) -> Result<(), NetherNetError> {
        let line = line.trim();
        let line = line.strip_prefix("a=").unwrap_or(line);
        let raw = line.strip_prefix("candidate:").unwrap_or(line);
        let candidate =
            unmarshal_candidate(raw).map_err(|_| NetherNetError::InvalidIceCandidate)?;
        self.agent
            .add_remote_candidate(candidate)
            .map_err(transport)?;
        Ok(())
    }

    pub(crate) fn poll_event(&mut self) -> Option<IceEvent> {
        self.events.pop_front()
    }

    /// Feed one datagram received on `socket` from `from`. DTLS records for the
    /// checked pairs are appended to `dtls`.
    pub(crate) fn handle_datagram(
        &mut self,
        now: Instant,
        socket: usize,
        from: SocketAddr,
        data: BytesMut,
        dtls: &mut Vec<DtlsDatagram>,
        out: &mut Vec<Transmit>,
    ) {
        if socket == MDNS_SOCKET {
            // rtc-ice demuxes mDNS by the peer port and resolves pending
            // `.local` candidates from the answers.
            if from.port() == MDNS_PORT {
                let _ = self.agent.handle_read(TaggedBytesMut {
                    now,
                    transport: context(
                        SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), MDNS_PORT),
                        from,
                    ),
                    message: data,
                });
                self.drain_agent_events(dtls);
            }
            return;
        }
        let Some(&host) = self.hosts.get(socket) else {
            return;
        };
        if let Some(index) = self
            .servers
            .iter()
            .position(|server| server.server == from && server.socket == socket)
        {
            let _ = self.servers[index].client.handle_read(TaggedBytesMut {
                now,
                transport: context(host, from),
                message: data,
            });
            self.drain_server(now, index, dtls, out);
        } else if !self.relay_only {
            // Relay-only drops direct traffic: rtc-ice would otherwise match it
            // to the relay candidate through its related (host) address.
            self.deliver(now, host, from, data, dtls);
        }
        self.drain_agent_events(dtls);
    }

    /// Whether `from` is an address nobody described and there are enough such. The agent
    /// learns one only from a check with the session's password, so nobody else can take
    /// the places.
    fn is_one_too_many(&self, from: SocketAddr) -> bool {
        let known = self.agent.get_remote_candidates();
        let learned = known
            .iter()
            .filter(|candidate| candidate.candidate_type() == CandidateType::PeerReflexive);
        learned.count() >= MAX_LEARNED && !known.iter().any(|candidate| candidate.addr() == from)
    }

    /// Inbound traffic can prove reachability in only one direction (RFC 7675 §5.1).
    fn deadline(&self) -> Option<Instant> {
        let silence = self.fail_at?;
        Some(match self.selected {
            Some(pair) => silence.min(self.validated[&pair].consent_until),
            None => silence,
        })
    }

    fn has_consent(&self, now: Instant, pair: Pair) -> bool {
        self.validated
            .get(&pair)
            .is_some_and(|check| now < check.consent_until)
    }

    /// Route a direct or relayed datagram to the agent (STUN) or DTLS.
    fn deliver(
        &mut self,
        now: Instant,
        local: SocketAddr,
        from: SocketAddr,
        data: BytesMut,
        dtls: &mut Vec<DtlsDatagram>,
    ) {
        // A readiness wake may win the race with the expiry timer.
        if self.deadline().is_none_or(|deadline| now >= deadline) {
            return;
        }
        let pair = (local, from);
        if rtc_stun::message::is_stun_message(&data) {
            if self.is_one_too_many(from) || from.port() == MDNS_PORT {
                return;
            }
            let authenticated = if data.starts_with(&BINDING_SUCCESS.value().to_be_bytes()) {
                self.accept_response(now, pair, data)
            } else {
                data.starts_with(&BINDING_REQUEST.value().to_be_bytes())
                    && self
                        .agent
                        .handle_read(TaggedBytesMut {
                            now,
                            transport: context(local, from),
                            message: data,
                        })
                        .is_ok()
                    && self.validated.contains_key(&pair)
            };
            if authenticated && self.selected.is_none_or(|active| active == pair) {
                self.fail_at = Some(now + ICE_TIMEOUT);
            }
        } else if matches!(data.first(), Some(20..=63)) {
            let datagram = DtlsDatagram { pair, data };
            if !self.validated.contains_key(&pair) {
                let dropped = headers(&datagram.data).count().max(1) as u64;
                self.dropped_unvalidated = self.dropped_unvalidated.saturating_add(dropped);
                if self.dropped_unvalidated.is_power_of_two() {
                    tracing::debug!(
                        dropped = self.dropped_unvalidated,
                        "DTLS from unchecked ICE pair"
                    );
                }
                return;
            }
            if self.selected.is_some() {
                dtls.push(datagram);
            } else if self.early_dtls.len() < MAX_EARLY_DTLS {
                self.early_dtls.push(datagram);
            }
        }
    }

    /// Reject asymmetric and unsolicited responses before they can consume an agent check.
    fn accept_response(&mut self, now: Instant, pair: Pair, data: BytesMut) -> bool {
        let Some(id) = transaction_id(&data) else {
            return false;
        };
        let Some(check) = self.pending.get(&id) else {
            return false;
        };
        if check.pair != pair || now >= check.expires {
            return false;
        }
        if !check.agent_managed {
            // The agent only knows its original nomination. Check other probes here.
            let Some(peer) = self.agent.get_remote_credentials() else {
                return false;
            };
            let Some(path) = self.validated.get_mut(&pair) else {
                return false;
            };
            let mut response = StunMessage::new();
            if response.unmarshal_binary(&data).is_err()
                || MessageIntegrity::check(
                    &mut response,
                    peer.pwd.as_bytes(),
                    self.provider.crypto(),
                )
                .is_err()
            {
                return false;
            }
            path.consent_until = now + ICE_TIMEOUT;
        } else if self
            .agent
            .handle_read(TaggedBytesMut {
                now,
                transport: context(pair.0, pair.1),
                message: data,
            })
            .is_err()
            || !self.checked_response(now, pair)
        {
            return false;
        }
        self.pending.remove(&id);
        // A newer record on another path supersedes an outstanding migration.
        if self
            .newest_application
            .is_some_and(|(_, latest)| latest == pair)
        {
            self.selected = Some(pair);
        }
        true
    }

    /// Cache a pair only when ICE matched a response to our authenticated check.
    fn checked_response(&mut self, now: Instant, pair: Pair) -> bool {
        let Some(local) = self
            .agent
            .get_local_candidates()
            .iter()
            .find(|c| c.base_addr() == pair.0)
        else {
            return false;
        };
        let Some(remote) = self
            .agent
            .get_remote_candidates()
            .iter()
            .find(|c| c.addr() == pair.1)
        else {
            return false;
        };
        let Some(stat) = self
            .agent
            .get_candidate_pairs_stats(now)
            .into_iter()
            .find(|stat| {
                stat.local_candidate_id == local.id()
                    && stat.remote_candidate_id == remote.id()
                    && stat.state == CandidatePairState::Succeeded
            })
        else {
            return false;
        };
        let previous = self.validated.get(&pair);
        if previous.is_some_and(|path| path.responses_received == stat.responses_received) {
            return false;
        }
        self.validated.insert(
            pair,
            CheckedPair {
                responses_received: stat.responses_received,
                consent_until: now + ICE_TIMEOUT,
                probe_after: previous.map_or(now, |path| path.probe_after),
            },
        );
        true
    }

    /// Order records even while the latest path is waiting for outbound consent.
    pub(super) fn authenticated(
        &mut self,
        now: Instant,
        pair: Pair,
        number: RecordNumber,
        out: &mut Vec<Transmit>,
    ) {
        let Some(path) = self.validated.get_mut(&pair) else {
            return;
        };
        if self
            .newest_application
            .is_none_or(|(last, _)| number > last)
        {
            self.newest_application = Some((number, pair));
            if self.selected != Some(pair) {
                if now < path.consent_until {
                    self.selected = Some(pair);
                }
                // A near-expiry path may not last until the next periodic check.
                if now >= path.probe_after {
                    path.probe_after = now + CHECK_TIMEOUT;
                    self.probe(now, pair, out);
                }
            }
        }
        if self.selected == Some(pair) {
            self.fail_at = Some(now + ICE_TIMEOUT);
        }
    }

    /// Ask for consent on a previously checked pair without changing the agent's nomination.
    fn probe(&mut self, now: Instant, pair: Pair, out: &mut Vec<Transmit>) {
        use rtc_stun::attributes::ATTR_USERNAME;
        use rtc_stun::fingerprint::FINGERPRINT;
        use rtc_stun::textattrs::Username;
        let Some(peer) = self.agent.get_remote_credentials() else {
            return;
        };
        let local = self.agent.get_local_credentials();
        let username = format!("{}:{}", peer.ufrag, local.ufrag);
        let mut request = StunMessage::new();
        if request
            .build(&[
                Box::new(BINDING_REQUEST),
                Box::new(TransactionId::new()),
                Box::new(Username::new(ATTR_USERNAME, username)),
                Box::new(MessageIntegrity::new_short_term_integrity_with_provider(
                    peer.pwd.clone(),
                    self.provider.crypto(),
                )),
                Box::new(FINGERPRINT),
            ])
            .is_ok()
            && self.track_check(now, request.transaction_id, pair, false)
        {
            self.route(now, pair.0, pair.1, BytesMut::from(&request.raw[..]), out);
        }
    }

    fn drain_server(
        &mut self,
        now: Instant,
        index: usize,
        dtls: &mut Vec<DtlsDatagram>,
        out: &mut Vec<Transmit>,
    ) {
        while let Some(event) = self.servers[index].client.poll_event() {
            self.handle_turn_event(now, index, event, dtls);
        }
        self.update_gathering();
        self.flush_server(index, out);
    }

    fn handle_turn_event(
        &mut self,
        now: Instant,
        index: usize,
        event: TurnEvent,
        dtls: &mut Vec<DtlsDatagram>,
    ) {
        let host = self.hosts[self.servers[index].socket];
        let server = &mut self.servers[index];
        match event {
            TurnEvent::BindingResponse(id, mapped) if server.srflx == Some(id) => {
                server.srflx = None;
                self.advertise(mapped, host);
            }
            TurnEvent::BindingError(id, _) | TurnEvent::TransactionTimeout(id)
                if server.srflx == Some(id) =>
            {
                server.srflx = None;
            }
            TurnEvent::AllocateResponse(id, relayed)
                if server.allocate.is_some_and(|ids| ids.contains(&id)) =>
            {
                server.allocate = None;
                server.relayed = Some(relayed);
                let config = CandidateRelayConfig {
                    base_config: base_config(relayed),
                    rel_addr: host.ip().to_string(),
                    rel_port: host.port(),
                    url: None,
                };
                if let Ok(candidate) = config.new_candidate_relay() {
                    let described = describe(&candidate, "relay", Some(host));
                    if matches!(self.agent.add_local_candidate(candidate), Ok(true)) {
                        self.local_candidates.push(described.clone());
                        self.new_candidates.push(described);
                    }
                }
            }
            TurnEvent::AllocateError(id, _) | TurnEvent::TransactionTimeout(id)
                if server.allocate.is_some_and(|ids| ids.contains(&id)) =>
            {
                server.allocate = None;
            }
            TurnEvent::CreatePermissionResponse(_, peer) => {
                server.pending_permissions.remove(&peer);
                if let (Some(relayed), Some(queue)) = (server.relayed, server.queued.remove(&peer))
                    && let Ok(mut relay) = server.client.relay(relayed)
                {
                    for packet in queue {
                        let _ = relay.send_to(now, &packet, peer);
                    }
                }
            }
            TurnEvent::CreatePermissionError(_, _) => {
                // rtc-turn dropped the permission entry; the next send retries it.
                server.pending_permissions.clear();
            }
            TurnEvent::DataIndicationOrChannelData(_, peer, data) => {
                if let Some(relayed) = server.relayed {
                    self.deliver(now, relayed, peer, data, dtls);
                }
            }
            _ => {}
        }
    }

    fn update_gathering(&mut self) {
        if self.gather_deadline.is_some() && !self.servers.iter().any(TurnServer::gathering) {
            self.gather_deadline = None;
        }
    }

    fn flush_server(&mut self, index: usize, out: &mut Vec<Transmit>) {
        let server = &mut self.servers[index];
        while let Some(transmit) = server.client.poll_write() {
            out.push(Transmit {
                socket: server.socket,
                to: transmit.transport.peer_addr,
                data: transmit.message,
            });
        }
    }

    fn drain_agent_events(&mut self, dtls: &mut Vec<DtlsDatagram>) {
        while let Some(event) = self.agent.poll_event() {
            match event.event {
                AgentEvent::SelectedCandidatePairChange(local, remote) => {
                    let pair = (local.base_addr(), remote.addr());
                    if self.selected.is_none() && self.has_consent(event.now, pair) {
                        self.selected = Some(pair);
                        dtls.append(&mut self.early_dtls);
                        self.events.push_back(IceEvent::Selected);
                    }
                }
                AgentEvent::ConnectionStateChange(
                    ConnectionState::Failed | ConnectionState::Closed,
                ) => {
                    self.events.push_back(IceEvent::Failed);
                }
                _ => {}
            }
        }
    }

    /// Send a DTLS record over the selected pair (dropped before selection,
    /// like rtc's ICE handler).
    pub(crate) fn send(&mut self, now: Instant, data: BytesMut, out: &mut Vec<Transmit>) {
        if let Some((local, remote)) = self.selected
            && self.has_consent(now, (local, remote))
        {
            self.route(now, local, remote, data, out);
        }
    }

    /// Host-socket or TURN-relay routing by the local candidate's base address.
    fn route(
        &mut self,
        now: Instant,
        local: SocketAddr,
        to: SocketAddr,
        data: BytesMut,
        out: &mut Vec<Transmit>,
    ) {
        if to == MDNS_GROUP {
            out.push(Transmit {
                socket: MDNS_SOCKET,
                to,
                data,
            });
        } else if let Some(index) = self.servers.iter().position(|s| s.relayed == Some(local)) {
            let server = &mut self.servers[index];
            let sent = server
                .client
                .relay(local)
                .and_then(|mut relay| relay.send_to(now, &data, to));
            if matches!(sent, Err(rtc_shared::error::Error::ErrNoPermission)) {
                if server.pending_permissions.insert(to) {
                    let created = server
                        .client
                        .relay(local)
                        .and_then(|mut relay| relay.create_permission(now, to));
                    if created.is_err() {
                        server.pending_permissions.remove(&to);
                    }
                }
                let queue = server.queued.entry(to).or_default();
                if queue.len() == MAX_QUEUED_PER_PEER {
                    queue.pop_front();
                }
                queue.push_back(data);
            }
            self.flush_server(index, out);
        } else if let Some(socket) = self.hosts.iter().position(|&host| host == local) {
            out.push(Transmit { socket, to, data });
        }
    }

    /// Drain agent STUN and every TURN client's transmits.
    pub(crate) fn flush(&mut self, now: Instant, out: &mut Vec<Transmit>) {
        self.flush_agent(now, None, out);
        for index in 0..self.servers.len() {
            self.flush_server(index, out);
        }
    }

    /// A late response to a pre-expiry check cannot renew an idle pair.
    fn track_check(
        &mut self,
        sent: Instant,
        id: TransactionId,
        pair: Pair,
        agent_managed: bool,
    ) -> bool {
        if self.pending.len() == MAX_PENDING_CHECKS {
            return false;
        }
        let mut expires = sent + CHECK_TIMEOUT;
        if let Some(path) = self.validated.get(&pair)
            && sent < path.consent_until
        {
            expires = expires.min(path.consent_until);
        }
        self.pending.insert(
            id,
            PendingCheck {
                pair,
                expires,
                agent_managed,
            },
        );
        true
    }

    /// Only timer-driven consent checks follow a migration. Triggered checks keep their addresses.
    fn flush_agent(&mut self, now: Instant, consent: Option<Pair>, out: &mut Vec<Transmit>) {
        while let Some(transmit) = self.agent.poll_write() {
            let TaggedBytesMut {
                now: sent,
                transport,
                message,
            } = transmit;
            let mut pair = (transport.local_addr, transport.peer_addr);
            if message.starts_with(&BINDING_REQUEST.value().to_be_bytes())
                && rtc_stun::message::is_stun_message(&message)
                && let Some(id) = transaction_id(&message)
            {
                let original = pair;
                pair = consent.unwrap_or(pair);
                if !self.track_check(sent, id, pair, pair == original) {
                    continue;
                }
            }
            self.route(now, pair.0, pair.1, message, out);
        }
    }

    pub(crate) fn poll_timeout(&mut self) -> Option<Instant> {
        let mut deadline = if let Some(expires) = self.deadline() {
            min_instant(self.agent.poll_timeout(), Some(expires))
        } else {
            None
        };
        for server in &mut self.servers {
            deadline = min_instant(deadline, server.client.poll_timeout());
        }
        min_instant(deadline, self.gather_deadline)
    }

    pub(crate) fn handle_timeout(
        &mut self,
        now: Instant,
        dtls: &mut Vec<DtlsDatagram>,
        out: &mut Vec<Transmit>,
    ) {
        if let Some(deadline) = self.deadline() {
            if now >= deadline {
                self.fail_at = None;
                self.selected = None;
                self.pending.clear();
                self.events.push_back(IceEvent::Failed);
                return;
            }
            self.pending.retain(|_, check| now < check.expires);
            // Once nominated, the agent's timer emits only authenticated consent checks.
            if self.selected.is_some() {
                self.flush_agent(now, None, out);
            }
            let _ = self.agent.handle_timeout(now);
            self.flush_agent(now, self.selected, out);
        }
        for index in 0..self.servers.len() {
            let _ = self.servers[index].client.handle_timeout(now);
            self.drain_server(now, index, dtls, out);
        }
        if self.gather_deadline.is_some_and(|deadline| deadline <= now) {
            for server in &mut self.servers {
                server.srflx = None;
                server.allocate = None;
            }
            self.gather_deadline = None;
        }
        self.drain_agent_events(dtls);
        self.flush(now, out);
    }

    /// Release TURN allocations and stop the agent.
    pub(crate) fn close(&mut self, now: Instant, out: &mut Vec<Transmit>) {
        for index in 0..self.servers.len() {
            if let Some(relayed) = self.servers[index].relayed.take()
                && let Ok(mut relay) = self.servers[index].client.relay(relayed)
            {
                let _ = relay.close(now);
            }
            self.flush_server(index, out);
        }
        let _ = self.agent.close();
    }
}

pub(crate) fn min_instant(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Bound on resolving every ICE server host (below `GATHER_TIMEOUT`); hosts
/// still unresolved by then are skipped like unreachable servers.
const DNS_TIMEOUT: Duration = Duration::from_secs(3);

/// Parse and resolve configured or signaled ICE servers. Unparsable or
/// unsupported URLs (TCP/TLS TURN) are skipped like pion's gatherer. Hosts
/// resolve concurrently under one `DNS_TIMEOUT`.
pub(crate) async fn resolve_servers(servers: &[crate::signaling::IceServer]) -> Vec<IceServerAddr> {
    use rtc_ice::url::{ProtoType, SchemeType, Url};
    let mut queries = Vec::new();
    for server in servers {
        for raw in &server.urls {
            // `stun:` rejects any query; pion and webrtc strip it.
            let parsed = match raw.split_once('?') {
                Some((base, _)) if raw.starts_with("stun:") => Url::parse_url(base),
                _ => Url::parse_url(raw),
            };
            let Ok(url) = parsed else { continue };
            let turn = match (url.scheme, url.proto) {
                (SchemeType::Stun, _) => None,
                (SchemeType::Turn, ProtoType::Udp) => {
                    Some((server.username.clone(), server.password.clone()))
                }
                _ => continue,
            };
            let host = if url.host.contains(':') {
                format!("[{}]:{}", url.host, url.port)
            } else {
                format!("{}:{}", url.host, url.port)
            };
            queries.push((host, turn));
        }
    }
    let lookups =
        futures::future::join_all(queries.iter().map(|(host, _)| {
            tokio::time::timeout(DNS_TIMEOUT, tokio::net::lookup_host(host.clone()))
        }))
        .await;
    let mut resolved = Vec::new();
    for ((_, turn), lookup) in queries.into_iter().zip(lookups) {
        let Ok(Ok(addrs)) = lookup else { continue };
        let mut families = HashSet::new();
        for addr in addrs {
            // One address per family, as each needs its own allocation.
            if !families.insert(matches!(addr.ip(), IpAddr::V4(_))) {
                continue;
            }
            resolved.push(match &turn {
                Some((username, password)) => IceServerAddr::Turn {
                    addr,
                    username: username.clone(),
                    password: password.clone(),
                },
                None => IceServerAddr::Stun(addr),
            });
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::super::certificate::{FingerprintAlgorithm, LocalCertificate};
    use super::super::sdp::{MAX_MESSAGE_SIZE, RemoteDescription, Setup};
    use super::super::session::{Role, Session, SessionParams};
    use super::*;
    use std::task::{Context, Poll, Waker};

    /// DNS response carrying one A record `name` -> `ip` (RFC 6762 §6).
    fn mdns_answer(name: &str, ip: [u8; 4]) -> BytesMut {
        let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        for label in name.split('.') {
            packet.push(label.len() as u8);
            packet.extend_from_slice(label.as_bytes());
        }
        packet.extend_from_slice(&[0, 0, 1, 0, 1, 0, 0, 0, 120, 0, 4]);
        packet.extend_from_slice(&ip);
        BytesMut::from(&packet[..])
    }

    /// Query-only mDNS (pion's default): a `.local` remote candidate is
    /// queried on the shared mDNS socket and, once answered, checked at the
    /// resolved address.
    #[test]
    fn mdns_candidates_are_queried_and_resolved() {
        let provider = rtc_crypto::default_provider().unwrap();
        let now = Instant::now();
        let host: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let mut ice = IceLayer::new(now, true, false, true, vec![host], &provider).unwrap();
        ice.start(now, true, "abcd".into(), "0123456789abcdef0123".into())
            .unwrap();
        ice.add_remote_candidate(
            "candidate:1 1 udp 2113937151 nethernet-test.local 61163 typ host",
        )
        .unwrap();
        let (mut dtls, mut out) = (Vec::new(), Vec::new());
        ice.handle_timeout(now, &mut dtls, &mut out);
        ice.flush(now, &mut out);
        let query = out
            .iter()
            .find(|transmit| transmit.socket == MDNS_SOCKET)
            .expect("mDNS query");
        assert_eq!(query.to, MDNS_GROUP);
        assert!(
            query
                .data
                .windows(14)
                .any(|window| window == b"nethernet-test")
        );
        out.clear();
        ice.handle_datagram(
            now,
            MDNS_SOCKET,
            "127.0.0.1:5353".parse().unwrap(),
            mdns_answer("nethernet-test.local", [127, 0, 0, 1]),
            &mut dtls,
            &mut out,
        );
        let later = now + Duration::from_millis(100);
        ice.handle_timeout(later, &mut dtls, &mut out);
        ice.flush(later, &mut out);
        let resolved: SocketAddr = "127.0.0.1:61163".parse().unwrap();
        assert!(
            out.iter().any(|transmit| transmit.socket == 0
                && transmit.to == resolved
                && rtc_stun::message::is_stun_message(&transmit.data)),
            "{out:?}"
        );
    }

    const PEER: (&str, &str) = ("peer", "peerpeerpeerpeerpeer");

    fn layer(now: Instant, controlling: bool, host: &str) -> IceLayer {
        let provider = rtc_crypto::default_provider().unwrap();
        let hosts = vec![host.parse().unwrap()];
        IceLayer::new(now, controlling, false, false, hosts, &provider).unwrap()
    }

    /// Sign a peer's check with or without USE-CANDIDATE.
    fn check(local: &str, peer: &str, password: &str, nominate: bool) -> BytesMut {
        use rtc_ice::attributes::use_candidate::UseCandidateAttr;
        use rtc_stun::attributes::ATTR_USERNAME;
        use rtc_stun::fingerprint::FINGERPRINT;
        use rtc_stun::message::Setter;
        use rtc_stun::textattrs::Username;
        let provider = rtc_crypto::default_provider().unwrap();
        let mut attrs: Vec<Box<dyn Setter>> = vec![
            Box::new(BINDING_REQUEST),
            Box::new(TransactionId::new()),
            Box::new(Username::new(ATTR_USERNAME, format!("{local}:{peer}"))),
        ];
        if nominate {
            attrs.push(Box::new(UseCandidateAttr::new()));
        }
        attrs.push(Box::new(
            MessageIntegrity::new_short_term_integrity_with_provider(
                password.to_owned(),
                provider.crypto(),
            ),
        ));
        attrs.push(Box::new(FINGERPRINT));
        let mut message = StunMessage::new();
        message.build(&attrs).unwrap();
        BytesMut::from(&message.raw[..])
    }

    /// Lets `ice` run for `time`, collecting what it sends.
    fn run(ice: &mut IceLayer, from: Instant, time: Duration, out: &mut Vec<Transmit>) {
        let mut dtls = Vec::new();
        let step = Duration::from_millis(50);
        for tick in 1..=(time.as_millis() / step.as_millis()) as u32 {
            let at = from + step * tick;
            ice.handle_timeout(at, &mut dtls, out);
            ice.flush(at, out);
        }
    }

    /// A peer may be reachable at addresses its description did not name, and is checked
    /// there once it was heard from them: at a few, and a number of times. Checks without
    /// the session's password teach nothing and take nobody's place.
    #[test]
    fn a_session_sends_to_few_learned_addresses_and_not_for_long() {
        let now = Instant::now();
        let mut ice = layer(now, false, "192.0.2.1:40000");
        ice.start(now, false, PEER.0.into(), PEER.1.into()).unwrap();
        let (mut dtls, mut out) = (Vec::new(), Vec::new());
        let (_, password) = ice.local_credentials();
        let mut hear = |ice: &mut IceLayer, from: SocketAddr, password: &str| {
            let data = check(&ice.local_credentials().0, PEER.0, password, false);
            ice.handle_datagram(now, 0, from, data, &mut dtls, &mut out);
        };
        for stranger in 1..=100 {
            let from = SocketAddr::from(([203, 0, 113, stranger], 9));
            hear(&mut ice, from, "not the session's password");
        }
        for place in 1..=40 {
            let from = SocketAddr::from(([198, 51, 100, place], 9));
            hear(&mut ice, from, &password);
        }
        run(&mut ice, now, Duration::from_secs(16), &mut out);
        let mut sent: HashMap<SocketAddr, usize> = HashMap::new();
        for transmit in &out {
            *sent.entry(transmit.to).or_default() += 1;
        }
        assert_eq!(sent.len(), MAX_LEARNED, "{sent:?}");
        // Its check is answered and returned, and the agent counts one more than its limit.
        let most = usize::from(LISTENER_CHECKS) + 3;
        assert!(sent.values().all(|packets| *packets <= most), "{sent:?}");
        let first = SocketAddr::from(([198, 51, 100, 1], 9));
        assert!(sent.contains_key(&first), "the first ones: {sent:?}");
    }

    /// The dialer hears of the answer long after the listener has stopped to check.
    #[test]
    fn a_dialer_that_starts_late_still_connects() {
        let begin = Instant::now();
        let (here, there) = ("192.0.2.1:40000", "192.0.2.2:50000");
        let mut listener = layer(begin, false, here);
        let mut dialer = layer(begin, true, there);
        let credentials = dialer.local_credentials();
        listener
            .start(begin, false, credentials.0, credentials.1)
            .unwrap();
        listener
            .add_remote_candidate("candidate:1 1 udp 2113937151 192.0.2.2 50000 typ host")
            .unwrap();
        let mut out = Vec::new();
        run(&mut listener, begin, Duration::from_secs(8), &mut out);
        assert!(out.len() <= usize::from(LISTENER_CHECKS) + 1);
        out.clear();

        let late = begin + Duration::from_secs(8);
        let credentials = listener.local_credentials();
        dialer
            .start(late, true, credentials.0, credentials.1)
            .unwrap();
        dialer
            .add_remote_candidate("candidate:1 1 udp 2113937151 192.0.2.1 40000 typ host")
            .unwrap();
        let (here, there) = (here.parse().unwrap(), there.parse().unwrap());
        let (mut dtls, mut back) = (Vec::new(), Vec::new());
        for tick in 1..=100 {
            let now = late + Duration::from_millis(20) * tick;
            listener.handle_timeout(now, &mut dtls, &mut out);
            dialer.handle_timeout(now, &mut dtls, &mut back);
            for transmit in std::mem::take(&mut back) {
                listener.handle_datagram(now, 0, there, transmit.data, &mut dtls, &mut out);
                listener.flush(now, &mut out);
            }
            for transmit in std::mem::take(&mut out) {
                dialer.handle_datagram(now, 0, here, transmit.data, &mut dtls, &mut back);
                dialer.flush(now, &mut back);
            }
        }
        for (name, ice) in [("listener", &mut listener), ("dialer", &mut dialer)] {
            let chosen = matches!(ice.poll_event(), Some(IceEvent::Selected));
            assert!(chosen, "the {name} has a pair");
        }
    }

    /// With resolution off (`TransportConfig::loopback_v4`), a `.local`
    /// candidate is ignored: no query is ever routed to the wildcard mDNS
    /// socket, so loopback configurations bind nothing beyond 127.0.0.1.
    #[test]
    fn disabled_mdns_ignores_local_candidates() {
        let provider = rtc_crypto::default_provider().unwrap();
        let now = Instant::now();
        let host: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let mut ice = IceLayer::new(now, true, false, false, vec![host], &provider).unwrap();
        ice.start(now, true, "abcd".into(), "0123456789abcdef0123".into())
            .unwrap();
        ice.add_remote_candidate(
            "candidate:1 1 udp 2113937151 nethernet-test.local 61163 typ host",
        )
        .unwrap();
        let (mut dtls, mut out) = (Vec::new(), Vec::new());
        for step in 0..5 {
            let at = now + Duration::from_millis(100 * step);
            ice.handle_timeout(at, &mut dtls, &mut out);
            ice.flush(at, &mut out);
        }
        assert!(
            out.iter().all(|transmit| transmit.socket != MDNS_SOCKET),
            "{out:?}"
        );
    }

    /// Two real transports exchanging datagrams without sockets or a wall clock.
    fn connected(begin: Instant, check_v6: bool) -> (Session, Session) {
        connect_losing_replies(begin, check_v6, 0)
    }

    /// Drop whole DTLS server replies to the compacted client flight.
    fn connect_losing_replies(
        begin: Instant,
        check_v6: bool,
        mut losses: usize,
    ) -> (Session, Session) {
        let provider = rtc_crypto::default_provider().unwrap();
        let make = |role, port| {
            Session::new(
                begin,
                SessionParams {
                    role,
                    hosts: addresses(port).to_vec(),
                    public: Vec::new(),
                    relay_only: false,
                    resolve_mdns: false,
                    certificate: LocalCertificate::generate(&provider).unwrap(),
                    provider: provider.clone(),
                    max_segment_payload: crate::framing::MAX_SEGMENT_PAYLOAD,
                    max_reassembly_size: 1024,
                    reassembly_timeout: Duration::from_secs(1),
                    inbound_capacity: 16,
                },
            )
            .unwrap()
        };
        let describe = |session: &Session, setup| {
            let (ufrag, pwd) = session.local_credentials();
            let candidates = session
                .local_candidates()
                .iter()
                .map(|c| c.format(1, &ufrag))
                .collect();
            RemoteDescription {
                ufrag,
                pwd,
                setup,
                candidates,
                fingerprint_algorithm: FingerprintAlgorithm::Sha256,
                fingerprint: session.fingerprint().into(),
                max_message_size: MAX_MESSAGE_SIZE,
            }
        };
        let mut dialer = make(Role::Dialer, 41000);
        let mut listener = make(Role::Listener, 42000);
        let offer = describe(&dialer, Setup::ActPass);
        let answer = describe(&listener, Setup::Active);
        listener.start(begin, &offer, Setup::Active).unwrap();
        dialer.start(begin, &answer, Setup::ActPass).unwrap();
        let ticks = 100 + 150 * losses as u32;
        for tick in 0..ticks {
            let now = begin + Duration::from_millis(10) * tick;
            let mut deliver = |sender: &mut Session, port, receiver: &mut Session| {
                sender.handle_timeout(now);
                let mut packets = std::mem::take(sender.transmits_mut());
                packets.sort_by_key(|p| p.socket);
                if port == 41000
                    && losses > 0
                    && packets.iter().any(|p| p.data.first() == Some(&20))
                {
                    losses -= 1;
                    packets.retain(|p| !matches!(p.data.first(), Some(20 | 22)));
                }
                for packet in packets {
                    if packet.socket == 0 || check_v6 {
                        let from = addresses(port)[packet.socket];
                        receiver.handle_datagram(now, packet.socket, from, packet.data);
                    }
                }
                receiver.after_input(now);
            };
            deliver(&mut dialer, 41000, &mut listener);
            deliver(&mut listener, 42000, &mut dialer);
        }
        assert_eq!(losses, 0);
        for session in [&mut dialer, &mut listener] {
            assert!(matches!(
                session.poll_open(&mut Context::from_waker(Waker::noop())),
                Poll::Ready(Ok(()))
            ));
            session.transmits_mut().clear();
        }
        assert_eq!(
            listener.chosen_pair(),
            Some((addresses(42000)[0], addresses(41000)[0]))
        );
        (dialer, listener)
    }

    /// Endpoints in the same order as the simulated sockets.
    fn addresses(port: u16) -> [SocketAddr; 2] {
        [
            SocketAddr::from(([127, 0, 0, 1], port)),
            SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)),
        ]
    }

    /// Sends one single-segment message and captures its encrypted application record.
    fn encrypted(sender: &mut Session, now: Instant, byte: u8) -> BytesMut {
        sender.write_raw_segment(now, true, &[0, byte]);
        std::mem::take(sender.transmits_mut())
            .into_iter()
            .find(|p| p.data.first() == Some(&23))
            .expect("DTLS application record")
            .data
    }

    #[test]
    fn compacted_client_flights_survive_three_lost_server_replies() {
        connect_losing_replies(Instant::now(), false, 3);
    }

    #[test]
    fn close_notify_ends_the_datagram_and_the_association() {
        let begin = Instant::now();
        let (mut server, mut client) = connected(begin, false);
        let now = begin + Duration::from_secs(1);
        let trailing = encrypted(&mut client, now, 1);
        client.close(now);
        let mut alert = std::mem::take(client.transmits_mut())
            .into_iter()
            .find(|p| p.data.first() == Some(&21))
            .unwrap()
            .data;
        alert.extend_from_slice(&trailing);
        let from = addresses(42000)[0];
        server.handle_datagram(now, 0, from, alert);
        assert!(server.is_finished());
        assert!(!server.has_dtls_connection());
        server.handle_datagram(now, 0, from, trailing);
        assert!(!server.has_dtls_connection());
    }

    /// Answer a captured connectivity check using the simulated peer's password.
    fn success(request: &[u8], password: &str) -> BytesMut {
        use rtc_stun::fingerprint::FINGERPRINT;
        use rtc_stun::integrity::MessageIntegrity;
        use rtc_stun::message::Message;
        let provider = rtc_crypto::default_provider().unwrap();
        let mut check = Message::new();
        check.unmarshal_binary(request).unwrap();
        assert_eq!(check.typ, BINDING_REQUEST);
        let mut response = Message::new();
        response
            .build(&[
                Box::new(BINDING_SUCCESS),
                Box::new(check.transaction_id),
                Box::new(MessageIntegrity::new_short_term_integrity_with_provider(
                    password.to_owned(),
                    provider.crypto(),
                )),
                Box::new(FINGERPRINT),
            ])
            .unwrap();
        BytesMut::from(&response.raw[..])
    }

    #[test]
    fn a_response_only_validates_the_local_socket_that_sent_the_check() {
        use rtc_stun::message::{CLASS_INDICATION, METHOD_BINDING, Message, MessageType};
        let begin = Instant::now();
        let provider = rtc_crypto::default_provider().unwrap();
        let hosts = vec![addresses(40000)[0], addresses(40001)[0]];
        let from = addresses(41000)[0];
        let pair = (hosts[0], from);
        let mut ice = IceLayer::new(begin, false, false, false, hosts, &provider).unwrap();
        ice.start(begin, false, PEER.0.into(), PEER.1.into())
            .unwrap();
        ice.add_remote_candidate("candidate:1 1 udp 2113937151 127.0.0.1 41000 typ host")
            .unwrap();
        let (mut dtls, mut out) = (Vec::new(), Vec::new());
        ice.handle_timeout(begin, &mut dtls, &mut out);
        let second = success(&out.iter().find(|p| p.socket == 1).unwrap().data, PEER.1);
        let request = &out.iter().find(|p| p.socket == 0).unwrap().data;
        let reply = success(request, PEER.1);
        let bad = success(request, "wrong password");
        let now = begin + Duration::from_millis(30);
        ice.handle_datagram(now, 1, from, reply.clone(), &mut dtls, &mut out);
        ice.handle_datagram(
            now,
            0,
            addresses(41001)[0],
            reply.clone(),
            &mut dtls,
            &mut out,
        );
        ice.handle_datagram(now, 0, from, bad, &mut dtls, &mut out);
        assert!(ice.validated.is_empty());
        ice.handle_datagram(now, 0, from, reply.clone(), &mut dtls, &mut out);
        assert!(ice.validated.contains_key(&pair));
        assert_eq!(ice.fail_at, Some(now + ICE_TIMEOUT));

        let mut indication = Message::new();
        indication
            .build(&[
                Box::new(MessageType::new(METHOD_BINDING, CLASS_INDICATION)),
                Box::new(TransactionId::new()),
            ])
            .unwrap();
        let wrong = check(&ice.local_credentials().0, PEER.0, "wrong password", false);
        let unknown = success(&wrong, PEER.1);
        let later = now + Duration::from_secs(1);
        for packet in [wrong, BytesMut::from(&indication.raw[..]), unknown, reply] {
            ice.handle_datagram(later, 0, from, packet, &mut dtls, &mut out);
            assert_eq!(ice.fail_at, Some(now + ICE_TIMEOUT));
        }
        let expired = begin + CHECK_TIMEOUT;
        ice.handle_datagram(expired, 1, from, second, &mut dtls, &mut out);
        assert_eq!(ice.validated.len(), 1);
        assert_eq!(ice.fail_at, Some(now + ICE_TIMEOUT));
    }

    /// Exchange one real keepalive, optionally losing the authenticated reply.
    fn keepalive(now: Instant, sender: &mut Session, peer: &mut Session, deliver_reply: bool) {
        let (local, remote) = sender.chosen_pair().unwrap();
        sender.handle_timeout(now);
        let probe = std::mem::take(sender.transmits_mut())
            .into_iter()
            .rev()
            .find(|p| p.data.starts_with(&BINDING_REQUEST.value().to_be_bytes()))
            .expect("missing keepalive");
        assert_eq!(probe.to, remote);
        assert_eq!(probe.socket, usize::from(local.is_ipv6()));
        let socket = probe.socket;
        let response = answer(now, peer, local, probe);
        if deliver_reply {
            sender.handle_datagram(now, socket, remote, response);
            sender.after_input(now);
        }
    }

    fn answer(now: Instant, peer: &mut Session, local: SocketAddr, probe: Transmit) -> BytesMut {
        let id = transaction_id(&probe.data);
        peer.handle_datagram(now, probe.socket, local, probe.data);
        peer.after_input(now);
        let response = std::mem::take(peer.transmits_mut())
            .into_iter()
            .find(|p| p.data.starts_with(&BINDING_SUCCESS.value().to_be_bytes()))
            .expect("peer rejected the keepalive");
        assert_eq!((response.socket, response.to), (probe.socket, local));
        assert_eq!(transaction_id(&response.data), id);
        response.data
    }

    /// Keep the selected path alive while the alternate goes idle.
    fn keep_active(begin: Instant, seconds: u64, dialer: &mut Session, listener: &mut Session) {
        for second in (2..=seconds).step_by(2) {
            let now = begin + Duration::from_secs(second);
            keepalive(now, dialer, listener, true);
            keepalive(now, listener, dialer, true);
        }
    }

    /// A burst of fresh records must produce one authenticated check on the new pair.
    fn migration_probe(sender: &mut Session, socket: usize, to: SocketAddr) -> Transmit {
        let mut probes = std::mem::take(sender.transmits_mut())
            .into_iter()
            .filter(|p| p.data.starts_with(&BINDING_REQUEST.value().to_be_bytes()));
        let probe = probes.next().expect("missing migration check");
        assert_eq!((probe.socket, probe.to), (socket, to));
        assert!(probes.next().is_none(), "duplicate migration check");
        probe
    }

    #[test]
    fn migration_rechecks_idle_pairs_before_sending_on_them() {
        let mut now = Instant::now();
        let (mut dialer, mut listener) = connected(now, true);
        let (local, password) = listener.local_credentials();
        for socket in [1, 0] {
            keep_active(now, 32, &mut dialer, &mut listener);
            now += Duration::from_secs(32);
            let old = listener.chosen_pair();
            let from = addresses(41000)[socket];
            let to = addresses(42000)[socket];
            let nomination = check(&local, &dialer.local_credentials().0, &password, true);
            listener.handle_datagram(now, socket, from, nomination);
            listener.after_input(now);
            let packets = std::mem::take(listener.transmits_mut());
            assert!(
                packets
                    .iter()
                    .any(|p| p.data.starts_with(&BINDING_SUCCESS.value().to_be_bytes()))
            );
            assert!(
                !packets
                    .iter()
                    .any(|p| p.data.starts_with(&BINDING_REQUEST.value().to_be_bytes()))
            );
            for byte in [1, 2] {
                listener.handle_datagram(now, socket, from, encrypted(&mut dialer, now, byte));
                listener.after_input(now);
            }
            assert_eq!(listener.chosen_pair(), old);
            assert!(
                !listener
                    .transmits_mut()
                    .iter()
                    .any(|p| p.socket == socket && p.data[0] == 23)
            );
            let probe = migration_probe(&mut listener, socket, from);
            listener.handle_datagram(now, socket, from, success(&probe.data, "wrong password"));
            let reply = answer(now, &mut dialer, to, probe);
            listener.handle_datagram(now, 1 - socket, from, reply.clone());
            assert_eq!(listener.chosen_pair(), old);
            listener.handle_datagram(now, socket, from, reply);
            assert_eq!(listener.chosen_pair(), Some((to, from)));

            listener.write_raw_segment(now, true, &[0, 3]);
            let data = std::mem::take(listener.transmits_mut())
                .into_iter()
                .find(|p| p.data[0] == 23)
                .unwrap();
            assert_eq!((data.socket, data.to), (socket, from));
            dialer.handle_datagram(now, socket, to, data.data);
            dialer.after_input(now);
            let probe = migration_probe(&mut dialer, socket, to);
            let reply = answer(now, &mut listener, from, probe);
            dialer.handle_datagram(now, socket, to, reply);
            assert_eq!(dialer.chosen_pair(), Some((from, to)));
        }
    }

    #[test]
    fn migration_probes_immediately_before_consent_expires() {
        for deliver in [true, false] {
            let begin = Instant::now();
            let (mut dialer, mut listener) = connected(begin, true);
            keep_active(begin, 28, &mut dialer, &mut listener);
            let now = begin + Duration::from_secs(29);
            let (local, from) = (addresses(42000)[1], addresses(41000)[1]);
            listener.handle_datagram(now, 1, from, encrypted(&mut dialer, now, 1));
            listener.after_input(now);
            assert_eq!(listener.chosen_pair(), Some((local, from)));
            let probe = migration_probe(&mut listener, 1, from);
            let reply = answer(now, &mut dialer, local, probe);
            if deliver {
                listener.handle_datagram(now, 1, from, reply);
            }
            listener.handle_timeout(now + Duration::from_secs(2));
            assert_eq!(listener.is_finished(), !deliver);
        }
    }

    #[test]
    fn migration_orders_records_even_while_awaiting_consent() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, true);
        keep_active(begin, 32, &mut dialer, &mut listener);
        let now = begin + Duration::from_secs(32);
        let old = listener.chosen_pair();
        let [v4, v6] = addresses(41000);

        // Establish a third, consenting path for the delayed record.
        let other = addresses(41001)[0];
        let (local, password) = listener.local_credentials();
        let request = check(&local, &dialer.local_credentials().0, &password, false);
        listener.handle_datagram(now, 0, other, request);
        listener.after_input(now);
        let check = migration_probe(&mut listener, 0, other);
        listener.handle_datagram(
            now,
            0,
            other,
            success(&check.data, &dialer.local_credentials().1),
        );

        let delayed = encrypted(&mut dialer, now, 1);
        listener.handle_datagram(now, 1, v6, encrypted(&mut dialer, now, 2));
        listener.handle_datagram(now, 0, other, delayed);
        listener.after_input(now);
        assert_eq!(listener.chosen_pair(), old);
        let probe = migration_probe(&mut listener, 1, v6);
        listener.handle_datagram(now, 0, v4, encrypted(&mut dialer, now, 3));
        listener.handle_datagram(
            now,
            1,
            v6,
            success(&probe.data, &dialer.local_credentials().1),
        );
        assert_eq!(
            listener.chosen_pair(),
            old,
            "superseded check redirected replies"
        );
    }

    #[test]
    fn migrated_idle_path_stays_alive_on_authenticated_keepalive_replies() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, true);
        let at = begin + Duration::from_secs(1);
        dialer.handle_datagram(at, 1, addresses(42000)[1], encrypted(&mut listener, at, 1));
        dialer.after_input(at);
        listener.handle_datagram(at, 1, addresses(41000)[1], encrypted(&mut dialer, at, 1));
        listener.after_input(at);
        for tick in 1..=30 {
            let now = at + Duration::from_secs(2 * tick);
            keepalive(now, &mut listener, &mut dialer, true);
            keepalive(now, &mut dialer, &mut listener, true);
            assert_eq!(listener.chosen_pair().unwrap().1, addresses(41000)[1]);
            assert!(!listener.is_finished() && !dialer.is_finished());
        }
    }

    #[test]
    fn inbound_data_and_checks_cannot_renew_outbound_consent() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, false);
        let from = addresses(41000)[0];
        let renewed = begin + Duration::from_secs(2);
        keepalive(renewed, &mut listener, &mut dialer, true);
        for tick in 1..=14 {
            let now = renewed + Duration::from_secs(2 * tick);
            keepalive(now, &mut dialer, &mut listener, true);
            keepalive(now, &mut listener, &mut dialer, false);
            listener.handle_datagram(now, 0, from, encrypted(&mut dialer, now, tick as u8));
            listener.after_input(now);
            let Poll::Ready(Some(Ok(message))) =
                listener.poll_recv(now, &mut Context::from_waker(Waker::noop()))
            else {
                panic!("missing message {tick}")
            };
            assert_eq!(message.buffer[..], [tick as u8]);
        }
        let end = renewed + ICE_TIMEOUT;
        listener.handle_timeout(end - Duration::from_millis(1));
        assert!(!listener.is_finished());
        listener.handle_timeout(end);
        assert!(listener.is_finished());
        assert!(listener.transmits_mut().is_empty());
        let later = end + Duration::from_secs(1);
        listener.handle_datagram(later, 0, from, encrypted(&mut dialer, later, 15));
        listener.after_input(later);
        assert!(!listener.has_unread());
        assert!(listener.transmits_mut().is_empty());
    }

    #[test]
    fn late_candidates_leave_the_last_received_message_for_the_reader() {
        use crate::dialer::{CandidateBudget, add_candidate};
        use crate::transport::Connection;
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, false);
        let at = begin + Duration::from_secs(1);
        listener.handle_datagram(at, 0, addresses(41000)[0], encrypted(&mut dialer, at, 42));
        listener.after_input(at);
        listener.transmits_mut().clear();
        let connection = Connection::new(listener, Vec::new(), Vec::new());
        connection
            .with("fail", |s, _| s.fail(NetherNetError::ConnectionClosed))
            .unwrap();
        let candidate = "candidate:1 1 udp 2113937151 127.0.0.1 41001 typ host";
        // The driver failed between the candidate budget error and signaling cleanup.
        connection.close_if_open();
        connection.add_remote_candidate(candidate).unwrap();
        for budget in [CandidateBudget::default(), CandidateBudget::new(0)] {
            assert!(add_candidate(&connection, candidate, &budget).is_ok());
        }
        let message = connection
            .with("read", |s, now| {
                s.poll_recv(now, &mut Context::from_waker(Waker::noop()))
            })
            .unwrap();
        assert!(matches!(message, Poll::Ready(Some(Ok(m))) if m.buffer[..] == [42]));
    }

    #[test]
    fn expired_path_discards_sends_but_preserves_received_messages() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, true);
        let at = begin + Duration::from_secs(1);
        let [v4, v6] = addresses(41000);
        let stale = encrypted(&mut dialer, at, 1);
        listener.handle_datagram(at, 1, v6, encrypted(&mut dialer, at, 2));
        listener.after_input(at);
        listener.transmits_mut().clear();
        let later = at + Duration::from_secs(20);
        // An authenticated request on the old path and a bad answer on the new path prove no consent.
        dialer.handle_timeout(later);
        let old_check = std::mem::take(dialer.transmits_mut())
            .into_iter()
            .find(|p| p.socket == 0 && p.data.starts_with(&BINDING_REQUEST.value().to_be_bytes()))
            .unwrap();
        listener.handle_timeout(later);
        let probe = std::mem::take(listener.transmits_mut())
            .into_iter()
            .find(|p| p.socket == 1 && p.data.starts_with(&BINDING_REQUEST.value().to_be_bytes()))
            .unwrap();
        listener.handle_datagram(later, 1, v6, success(&probe.data, "wrong password"));
        listener.handle_datagram(later, 0, v4, old_check.data);
        listener.handle_datagram(later, 0, v4, stale);
        listener.after_input(later);
        listener.write_raw_segment(later, true, &[0, 1]);
        assert!(!listener.transmits_mut().is_empty());
        let end = at + ICE_TIMEOUT;
        listener.handle_timeout(end);
        assert!(listener.is_finished());
        assert_eq!(listener.chosen_pair(), None);
        assert_eq!(listener.poll_timeout(), None);
        listener.handle_timeout(end + ICE_TIMEOUT);
        for expected in [1, 2] {
            let Poll::Ready(Some(Ok(message))) =
                listener.poll_recv(end, &mut Context::from_waker(Waker::noop()))
            else {
                panic!("missing message {expected}");
            };
            assert_eq!(message.buffer[..], [expected]);
        }
        assert!(listener.transmits_mut().is_empty());
    }

    #[test]
    fn fresh_application_data_moves_replies_to_checked_ipv6() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, true);
        let now = begin + Duration::from_secs(1);
        let delayed = encrypted(&mut dialer, now, 1);
        let fresh = encrypted(&mut dialer, now, 2);
        let [v4, v6] = addresses(41000);
        let new_pair = Some((addresses(42000)[1], v6));
        listener.handle_datagram(now, 1, v6, fresh);
        assert_eq!(listener.chosen_pair(), new_pair);
        listener.handle_datagram(now, 0, v4, delayed);
        listener.after_input(now);
        assert_eq!(listener.chosen_pair(), new_pair);
        for expected in [1, 2] {
            let Poll::Ready(Some(Ok(message))) =
                listener.poll_recv(now, &mut Context::from_waker(Waker::noop()))
            else {
                panic!("missing message {expected}");
            };
            assert_eq!(message.buffer[..], [expected]);
        }
        listener.write_raw_segment(now, true, &[0, 3]);
        assert!(
            listener
                .transmits_mut()
                .iter()
                .any(|p| p.socket == 1 && p.to == v6 && p.data[0] == 23)
        );
    }

    #[test]
    fn unchecked_addresses_cannot_consume_an_authenticated_record() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, false);
        let now = begin + Duration::from_secs(1);
        let record = encrypted(&mut dialer, now, 7);
        let [v4, v6] = addresses(41000);
        let original = listener.chosen_pair();
        // IPv6 was in SDP but received no checks. The other port was never described.
        listener.handle_datagram(now, 1, v6, record.clone());
        listener.handle_datagram(now, 0, addresses(41001)[0], record.clone());
        listener.after_input(now);
        assert!(!listener.has_unread());
        assert_eq!(listener.chosen_pair(), original);
        listener.handle_datagram(now, 0, v4, record);
        listener.after_input(now);
        assert!(listener.has_unread(), "the valid path can still deliver it");
    }

    #[test]
    fn a_wrong_password_nomination_does_not_validate_or_extend_the_path() {
        let now = Instant::now();
        let mut ice = layer(now, false, "[::1]:42000");
        ice.start(now, false, PEER.0.into(), PEER.1.into()).unwrap();
        ice.add_remote_candidate("candidate:1 1 udp 2113937151 ::1 41000 typ host")
            .unwrap();
        let nomination = check(&ice.local_credentials().0, PEER.0, "wrong password", true);
        let (mut dtls, mut out) = (Vec::new(), Vec::new());
        let later = now + Duration::from_secs(29);
        let from = addresses(41000)[1];
        let record = [23, 0xfe, 0xfd, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, b'a'];
        let records = BytesMut::from(&record.repeat(2)[..]);
        for data in [nomination, records] {
            ice.handle_datagram(later, 0, from, data, &mut dtls, &mut out);
        }
        ice.flush(later, &mut out);
        assert!(out.is_empty());
        assert!(dtls.is_empty() && ice.early_dtls.is_empty());
        assert_eq!(ice.dropped_unvalidated, 2);
        assert_eq!(ice.chosen_pair(), None);
        ice.handle_timeout(now + ICE_TIMEOUT, &mut dtls, &mut out);
        assert!(matches!(ice.poll_event(), Some(IceEvent::Failed)));
    }

    #[test]
    fn rejected_and_replayed_records_cannot_steer_a_checked_pair() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, true);
        let now = begin + Duration::from_secs(1);
        let [v4, v6] = addresses(41000);
        let original = listener.chosen_pair();
        let mut delayed = encrypted(&mut dialer, now, 1);
        let current = encrypted(&mut dialer, now, 2);
        let fresh = encrypted(&mut dialer, now, 3);
        let mut invalid = fresh.clone();
        *invalid.last_mut().unwrap() ^= 1;
        listener.handle_datagram(now, 0, v4, current.clone());
        listener.handle_datagram(now, 1, v6, current);
        assert_eq!(listener.chosen_pair(), original);
        delayed.extend_from_slice(&invalid);
        listener.handle_datagram(now, 1, v6, delayed);
        assert_eq!(listener.chosen_pair(), original);
        listener.handle_datagram(now, 1, v6, fresh);
        assert_eq!(listener.chosen_pair(), Some((addresses(42000)[1], v6)));
        let newer = encrypted(&mut dialer, now, 4);
        listener.handle_datagram(now, 0, v4, newer);
        assert_eq!(listener.chosen_pair(), original);
    }

    #[test]
    fn silence_expires_only_after_thirty_seconds_on_all_checked_pairs() {
        let begin = Instant::now();
        let (mut dialer, mut listener) = connected(begin, true);
        let v6 = addresses(41000)[1];
        for second in 1..=60 {
            let now = begin + Duration::from_secs(second);
            if second % 15 == 0 {
                let record = encrypted(&mut dialer, now, second as u8);
                listener.handle_datagram(now, 1, v6, record);
                listener.after_input(now);
            }
            if second % 2 == 0 {
                keepalive(now, &mut dialer, &mut listener, true);
                keepalive(now, &mut listener, &mut dialer, true);
            } else {
                listener.handle_timeout(now);
            }
            assert!(!listener.is_finished(), "disconnected after {second}s");
        }
        let end = begin + Duration::from_secs(90);
        let before = end - Duration::from_millis(1);
        let mut invalid = encrypted(&mut dialer, before, 5);
        *invalid.last_mut().unwrap() ^= 1;
        listener.handle_datagram(before, 1, v6, invalid);
        listener.handle_timeout(before);
        assert!(!listener.is_finished());
        assert!(listener.poll_timeout().is_some_and(|due| due <= end));
        let too_late = encrypted(&mut dialer, before, 6);
        listener.handle_datagram(end, 1, v6, too_late);
        listener.handle_timeout(end);
        assert!(listener.is_finished());
    }
}
