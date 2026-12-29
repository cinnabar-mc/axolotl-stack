//! UDP ports that the connections of one listener share, as those of the dedicated server do
//! (`server-udp-ports`), so that a firewall has to open few.
//!
//! One socket per local address and port; a task of its own reads each and hands every
//! datagram to the connection it is for, whose driver works on it. So whoever sends much, or
//! something that takes long, delays nobody else. A connectivity check names its connection
//! by the ICE user name. Everything else goes by the address it comes from: to the
//! connection that chose that address, or, until one has, to those that sent there.
//! An address is chosen only once it answered a check, so nobody takes over the address of
//! somebody else by naming it.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use bytes::BytesMut;
use parking_lot::{Mutex, RwLock};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use super::config::TransportConfig;
use super::{RECV_BUFFER, bind, local_addresses};
use crate::error::NetherNetError;

/// How long the addresses of the machine are believed: a laptop changes its network.
const REFRESH: Duration = Duration::from_secs(10);
/// Datagrams that wait for a connection; more are lost, as on a full socket.
const INBOX: usize = 256;
/// Receive errors in a row that are no longer those of single datagrams.
const ERRORS_IN_A_ROW: u32 = 16;
/// The largest datagram taken. ICE, DTLS and SCTP all stay under the path's MTU.
const MAX_DATAGRAM: usize = 4096;
/// Connections that wait for answers from one address at a time.
const MAX_INTERESTED: usize = 8;
/// Addresses one connection waits for answers from.
const MAX_EXPECTED: usize = 32;

/// The ports of [`SharedPorts`]: `count` of them from `local` on, which clients reach from
/// `public` on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpPorts {
    pub local: u16,
    pub public: u16,
    pub count: u16,
}

impl UdpPorts {
    /// One port, the same from everywhere.
    pub fn single(port: u16) -> Self {
        Self {
            local: port,
            public: port,
            count: 1,
        }
    }
}

/// As `server-udp-ports` of the dedicated server has them: `19132`, `19400-19500`, and with
/// the ports clients see first, `29132:19132` or `21200-21300:19400-19500`.
impl std::str::FromStr for UdpPorts {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        const EXPECTED: &str =
            "a port, a range like 19400-19500, or public:local of either with the same length";
        let range = |text: &str| {
            let (first, last) = text.split_once('-').unwrap_or((text, text));
            let port = |text: &str| text.trim().parse::<u16>().ok().filter(|port| *port > 0);
            let (first, last) = (port(first)?, port(last)?);
            // From 1 on, so there are no more than fit.
            Some((first, last.checked_sub(first)? + 1))
        };
        let (public, local) = text.split_once(':').unwrap_or((text, text));
        match (range(public), range(local)) {
            (Some((public, count)), Some((local, same))) if count == same => Ok(Self {
                local,
                public,
                count,
            }),
            _ => Err(EXPECTED),
        }
    }
}

/// UDP ports for all connections of a listener ([`TransportConfig::shared`]). They are bound
/// as long as this or a clone of it is kept.
#[derive(Clone)]
pub struct SharedPorts(Arc<Shared>);

struct Shared {
    ports: UdpPorts,
    public_ip: Option<IpAddr>,
    policy: TransportConfig,
    /// The machine's own addresses, if only what comes from them counts.
    here: Option<Here>,
    bound: Mutex<Bound>,
    next_id: AtomicU64,
}

/// The addresses of this machine, as they were read last.
type Here = Arc<RwLock<HashSet<IpAddr>>>;

#[derive(Default)]
struct Bound {
    addresses: Vec<IpAddr>,
    read_at: Option<Instant>,
    sockets: HashMap<SocketAddr, (Arc<SharedSocket>, tokio::task::AbortHandle)>,
    /// Where a port could not be bound last time, which was said then.
    failed: HashSet<SocketAddr>,
}

impl Drop for Bound {
    fn drop(&mut self) {
        for (_, reader) in self.sockets.values() {
            reader.abort();
        }
    }
}

/// One bound socket and whom its datagrams are for.
pub(super) struct SharedSocket {
    pub(super) socket: Arc<UdpSocket>,
    local: SocketAddr,
    routes: Mutex<Routes>,
}

#[derive(Default)]
struct Routes {
    by_name: HashMap<String, Route>,
    by_peer: HashMap<SocketAddr, Peer>,
}

#[derive(Clone)]
struct Route {
    id: u64,
    /// The socket's place among those of the connection.
    index: usize,
    inbox: mpsc::Sender<Inbound>,
}

#[derive(Default)]
struct Peer {
    chosen: Option<Route>,
    interested: Vec<Route>,
}

/// A datagram for a connection.
pub(super) struct Inbound {
    pub(super) socket: usize,
    pub(super) from: SocketAddr,
    pub(super) data: BytesMut,
}

/// Sockets, and which of them clients reach at another address too.
type Opened = (Vec<Arc<SharedSocket>>, Vec<(usize, SocketAddr)>);

impl SharedPorts {
    /// Binds the first of `ports` on the addresses `policy` allows; fails if it can on none.
    /// `public_ip` is where clients reach the ports from outside. With `here_only` they hear
    /// this machine alone; clients do not use its loopback address, so that one is not enough
    /// if it has others.
    pub fn bind(
        ports: UdpPorts,
        public_ip: Option<IpAddr>,
        policy: TransportConfig,
        here_only: bool,
    ) -> Result<Self, NetherNetError> {
        let last = |first: u16| u32::from(first) + u32::from(ports.count) - 1;
        if ports.count == 0
            || ports.local == 0
            || ports.public == 0
            || last(ports.local) > u32::from(u16::MAX)
            || last(ports.public) > u32::from(u16::MAX)
        {
            return Err(NetherNetError::InvalidConfiguration(
                "UDP ports must be 1..=65535",
            ));
        }
        let shared = Self(Arc::new(Shared {
            ports,
            public_ip: public_ip.map(|ip| ip.to_canonical()),
            policy,
            here: here_only.then(Here::default),
            bound: Mutex::default(),
            next_id: AtomicU64::new(1),
        }));
        shared.0.sockets(0)?;
        let loopback = |ip: IpAddr| ip.is_loopback();
        let bound = shared.local_addrs();
        if here_only
            && bound.iter().all(|address| loopback(address.ip()))
            && !shared
                .0
                .bound
                .lock()
                .addresses
                .iter()
                .copied()
                .all(loopback)
        {
            return Err(NetherNetError::Transport(format!(
                "UDP port {} is free on the loopback address alone",
                ports.local
            )));
        }
        tokio::spawn(follow(Arc::downgrade(&shared.0)));
        Ok(shared)
    }

    /// Where the ports are bound now.
    pub fn local_addrs(&self) -> Vec<SocketAddr> {
        let mut addresses: Vec<_> = self.0.bound.lock().sockets.keys().copied().collect();
        addresses.sort();
        addresses
    }

    /// The sockets for a new connection, on the port with the fewest of them, and where else
    /// clients reach them.
    pub(super) fn open(&self) -> Result<Opened, NetherNetError> {
        let shared = &self.0;
        let step = {
            let bound = shared.bound.lock();
            let mut load = vec![0usize; usize::from(shared.ports.count)];
            for (address, (socket, _)) in &bound.sockets {
                let at = usize::from(address.port() - shared.ports.local);
                load[at] = load[at].max(socket.routes.lock().by_name.len());
            }
            let least = load.iter().enumerate().min_by_key(|(_, load)| **load);
            least.map_or(0, |(at, _)| at as u16)
        };
        // A port somebody else took meanwhile must not keep players out.
        let mut ports = std::iter::once(step).chain(0..shared.ports.count);
        let (step, sockets) = ports
            .find_map(|step| shared.sockets(step).ok().map(|sockets| (step, sockets)))
            .ok_or_else(|| NetherNetError::Transport("no UDP port can be bound".into()))?;
        let port = shared.ports.public + step;
        let mut public = Vec::new();
        for (index, socket) in sockets.iter().enumerate() {
            let outside = match shared.public_ip {
                // One for its family is enough: it is one address.
                Some(ip) => sockets
                    .iter()
                    .position(|socket| socket.local.is_ipv4() == ip.is_ipv4())
                    .filter(|first| *first == index)
                    .map(|_| ip),
                None => (port != socket.local.port()).then(|| socket.local.ip()),
            };
            public.extend(outside.map(|ip| (index, SocketAddr::new(ip, port))));
        }
        Ok((sockets, public))
    }

    /// Makes the connection called `name` known on `sockets`.
    pub(super) fn register(
        &self,
        sockets: &[Arc<SharedSocket>],
        name: &str,
    ) -> (Vec<Lease>, mpsc::Receiver<Inbound>) {
        let (inbox, inbound) = mpsc::channel(INBOX);
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
        let leases = sockets.iter().enumerate().map(|(index, socket)| {
            let route = Route {
                id,
                index,
                inbox: inbox.clone(),
            };
            let mut routes = socket.routes.lock();
            routes.by_name.insert(name.to_owned(), route.clone());
            Lease {
                socket: socket.clone(),
                route,
                name: name.to_owned(),
                expected: Mutex::default(),
            }
        });
        (leases.collect(), inbound)
    }
}

impl Shared {
    /// Reads the machine's addresses if that is some time ago.
    fn read_addresses(&self, bound: &mut Bound) -> Result<(), NetherNetError> {
        if bound.read_at.is_some_and(|at| at.elapsed() < REFRESH) {
            return Ok(());
        }
        bound.addresses = local_addresses(&self.policy)?;
        bound.read_at = Some(Instant::now());
        self.keep(bound);
        Ok(())
    }

    /// Lets go of sockets whose address is gone, unless somebody plays there: one that comes
    /// back needs a new one.
    fn keep(&self, bound: &mut Bound) {
        let mut addresses: HashSet<IpAddr> = bound.addresses.iter().copied().collect();
        bound
            .failed
            .retain(|address| addresses.contains(&address.ip()));
        let there = addresses.clone();
        bound.sockets.retain(|address, (socket, reader)| {
            // An address may be missing for a moment. Who plays there is still read.
            let used = !socket.routes.lock().by_name.is_empty();
            let stays = there.contains(&address.ip()) || used;
            if stays {
                addresses.insert(address.ip());
            } else {
                reader.abort();
            }
            stays
        });
        if let Some(here) = &self.here
            && *here.read() != addresses
        {
            *here.write() = addresses;
        }
    }

    /// The sockets of the port `step` after the first, one for each address of the machine;
    /// binds those there are not yet.
    fn sockets(&self, step: u16) -> Result<Vec<Arc<SharedSocket>>, NetherNetError> {
        let mut bound = self.bound.lock();
        self.read_addresses(&mut bound)?;
        let port = self.ports.local + step;
        let addresses = bound.addresses.clone();
        let mut sockets = Vec::with_capacity(addresses.len());
        let mut failed = None;
        for ip in &addresses {
            let local = SocketAddr::new(*ip, port);
            if let Some((socket, _)) = bound.sockets.get(&local) {
                sockets.push(socket.clone());
                continue;
            }
            // An address may be unusable, as that of a disconnected adapter is.
            match bind(local) {
                Ok(socket) => {
                    let socket = Arc::new(SharedSocket {
                        socket: Arc::new(socket),
                        local,
                        routes: Mutex::default(),
                    });
                    let reader = tokio::spawn(read(socket.clone(), self.here.clone()));
                    let reader = reader.abort_handle();
                    bound.sockets.insert(local, (socket.clone(), reader));
                    bound.failed.remove(&local);
                    sockets.push(socket);
                }
                Err(error) => {
                    if bound.failed.insert(local) {
                        tracing::warn!(address = %local, %error, "No player can use a UDP port");
                    }
                    failed = Some(error);
                }
            }
        }
        match failed {
            _ if !sockets.is_empty() => Ok(sockets),
            Some(error) => Err(NetherNetError::Io(io::Error::new(
                error.kind(),
                format!("UDP port {port}: {error}"),
            ))),
            None => Err(NetherNetError::Transport(
                "no local address allowed by the transport configuration".into(),
            )),
        }
    }
}

/// Keeps up with the machine's network, also while nobody joins: who is `here` has to be
/// right for those who play.
async fn follow(shared: Weak<Shared>) {
    let mut interval = tokio::time::interval(REFRESH);
    loop {
        interval.tick().await;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let read = shared.read_addresses(&mut shared.bound.lock());
        if let Err(error) = read {
            tracing::warn!(%error, "The addresses of this machine cannot be read");
        }
    }
}

/// The wait after so many receive errors in a row. Few are those of single datagrams, which
/// anybody can bring about: whoever waited for them would let them stop everybody else's.
fn pause_after(failures: u32) -> Option<Duration> {
    let more = failures.checked_sub(ERRORS_IN_A_ROW)?;
    Some(Duration::from_millis(10 << more.min(6)))
}

/// Reads `socket` for as long as it is bound. With `here`, a datagram from elsewhere is
/// dropped before anything looks at it.
async fn read(socket: Arc<SharedSocket>, here: Option<Here>) {
    let mut buffer = vec![0u8; RECV_BUFFER];
    let mut failures = 0;
    loop {
        match socket.socket.recv_from(&mut buffer).await {
            Ok((len, from)) => {
                failures = 0;
                let near = here
                    .as_ref()
                    .is_none_or(|here| here.read().contains(&from.ip()));
                if near && len <= MAX_DATAGRAM {
                    socket.deliver(&buffer[..len], from);
                }
            }
            // An unreachable destination of an earlier send; nothing is wrong here.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(error) => {
                failures += 1;
                if failures == ERRORS_IN_A_ROW {
                    tracing::warn!(address = %socket.local, %error, "A UDP port keeps failing");
                }
                if let Some(pause) = pause_after(failures) {
                    tokio::time::sleep(pause).await;
                }
            }
        }
    }
}

impl SharedSocket {
    pub(super) fn local(&self) -> SocketAddr {
        self.local
    }

    fn deliver(&self, data: &[u8], from: SocketAddr) {
        let send = |route: &Route| {
            let _ = route.inbox.try_send(Inbound {
                socket: route.index,
                from,
                data: BytesMut::from(data),
            });
        };
        let routes = self.routes.lock();
        if let Some(name) = checked_name(data) {
            routes.by_name.get(name).into_iter().for_each(send);
            return;
        }
        let Some(peer) = routes.by_peer.get(&from) else {
            return;
        };
        match &peer.chosen {
            // An answer to a check may be for one that has not chosen yet.
            Some(chosen) if !rtc_stun::message::is_stun_message(data) => send(chosen),
            _ => peer.interested.iter().for_each(send),
        }
    }
}

/// The ICE name of the side a connectivity check is for, if `data` is one: the part of its
/// USERNAME before the colon (RFC 8445 §7.2.2). Whether the check is genuine is for that
/// connection to find out.
fn checked_name(data: &[u8]) -> Option<&str> {
    const BINDING_REQUEST: [u8; 2] = [0, 1];
    const MAGIC: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
    const HEADER: usize = 20;
    const USERNAME: u16 = 6;
    if data.get(..2)? != BINDING_REQUEST || data.get(4..8)? != MAGIC {
        return None;
    }
    let mut attributes = data.get(HEADER..)?;
    while let Some((head, rest)) = attributes.split_first_chunk::<4>() {
        let kind = u16::from_be_bytes([head[0], head[1]]);
        let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let value = rest.get(..len)?;
        if kind == USERNAME {
            let name = std::str::from_utf8(value).ok()?;
            return name.split_once(':').map(|(ours, _)| ours);
        }
        attributes = rest.get(len.next_multiple_of(4)..)?;
    }
    None
}

/// A connection's part in a shared socket; given back when dropped.
pub(crate) struct Lease {
    socket: Arc<SharedSocket>,
    route: Route,
    name: String,
    expected: Mutex<Vec<SocketAddr>>,
}

impl Lease {
    pub(super) fn local(&self) -> SocketAddr {
        self.socket.local
    }

    /// The connection sends to `peer`: what comes from there may be for it.
    pub(super) fn expect(&self, peer: SocketAddr) {
        let mut expected = self.expected.lock();
        if expected.contains(&peer) || expected.len() >= MAX_EXPECTED {
            return;
        }
        let mut routes = self.socket.routes.lock();
        let interested = &mut routes.by_peer.entry(peer).or_default().interested;
        if interested.len() < MAX_INTERESTED {
            interested.push(self.route.clone());
            expected.push(peer);
        }
    }

    /// `peer` answered the connection's check and is where it goes on.
    pub(super) fn choose(&self, peer: SocketAddr) {
        self.expect(peer);
        let mut routes = self.socket.routes.lock();
        if let Some(peer) = routes.by_peer.get_mut(&peer) {
            peer.chosen = Some(self.route.clone());
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut routes = self.socket.routes.lock();
        let ours = |route: &Route| route.id == self.route.id;
        if routes.by_name.get(&self.name).is_some_and(ours) {
            routes.by_name.remove(&self.name);
        }
        for address in self.expected.get_mut().iter() {
            let Some(peer) = routes.by_peer.get_mut(address) else {
                continue;
            };
            peer.interested.retain(|route| !ours(route));
            if peer.chosen.as_ref().is_some_and(ours) {
                peer.chosen = None;
            }
            if peer.interested.is_empty() && peer.chosen.is_none() {
                routes.by_peer.remove(address);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(username: &str) -> Vec<u8> {
        let mut data = vec![0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42];
        data.extend([7; 12]);
        // PRIORITY first, then the name, filled up to four bytes.
        data.extend([0, 0x24, 0, 4, 1, 2, 3, 4]);
        data.extend([0, 6, 0, username.len() as u8]);
        data.extend(username.as_bytes());
        data.resize(data.len().next_multiple_of(4), 0);
        data
    }

    #[test]
    fn a_check_names_the_side_it_is_for() {
        assert_eq!(checked_name(&check("ours:theirs")), Some("ours"));
        assert_eq!(checked_name(&check("nobody")), None);
        let whole = check("ours:theirs");
        for cut in 0..whole.len() - 3 {
            assert_eq!(checked_name(&whole[..cut]), None, "{cut}");
        }
        let mut answer = whole.clone();
        answer[0] = 1;
        assert_eq!(checked_name(&answer), None);
        assert_eq!(
            checked_name(b"\x16\xfe\xfd not STUN at all, longer than 20"),
            None
        );
    }

    fn free_port() -> u16 {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.local_addr().unwrap().port()
    }

    fn shared() -> SharedPorts {
        // Another program may take the port that was free a moment ago.
        for _ in 0..20 {
            let ports = UdpPorts::single(free_port());
            let bound = SharedPorts::bind(ports, None, TransportConfig::loopback_v4(), false);
            if let Ok(bound) = bound {
                return bound;
            }
        }
        panic!("no port");
    }

    #[test]
    fn a_few_errors_make_nobody_wait() {
        assert_eq!(pause_after(1), None);
        assert_eq!(pause_after(ERRORS_IN_A_ROW - 1), None);
        assert_eq!(
            pause_after(ERRORS_IN_A_ROW),
            Some(Duration::from_millis(10))
        );
        assert_eq!(pause_after(u32::MAX), Some(Duration::from_millis(640)));
    }

    /// An address the system does not name for a moment is still read while somebody plays
    /// there, and counts as this machine's.
    #[tokio::test]
    async fn an_address_that_is_missing_for_a_moment_is_still_read() {
        let shared = shared();
        let (sockets, _) = shared.open().unwrap();
        let (leases, mut inbound) = shared.register(&sockets, "ours");
        let forget = || {
            let mut bound = shared.0.bound.lock();
            bound.read_at = Some(Instant::now());
            let gone = std::mem::take(&mut bound.addresses);
            assert_eq!(gone.len(), 1);
            // As a poll that names no address does.
            shared.0.keep(&mut bound);
        };
        forget();
        let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let to = sockets[0].local();
        sender.send_to(&check("ours:theirs"), to).await.unwrap();
        let heard = tokio::time::timeout(Duration::from_secs(5), inbound.recv()).await;
        assert!(heard.expect("it is read").is_some());
        // Once nobody uses it, it goes.
        drop(leases);
        shared.0.keep(&mut shared.0.bound.lock());
        assert!(shared.local_addrs().is_empty());
    }

    /// A server for this machine alone is none if only its loopback address has the port.
    #[tokio::test]
    async fn a_server_for_this_machine_needs_more_than_loopback() {
        let policy = |addresses: &[&str]| TransportConfig {
            addresses: Some(addresses.iter().map(|ip| ip.parse().unwrap()).collect()),
            include_loopback: true,
            resolve_mdns: false,
            ..TransportConfig::default()
        };
        let bind = |addresses: &[&str]| {
            let ports = UdpPorts::single(free_port());
            SharedPorts::bind(ports, None, policy(addresses), true)
        };
        // Nobody has an address of the documentation, so it cannot be bound.
        let error = bind(&["127.0.0.1", "192.0.2.1"]).err().expect("refused");
        assert!(error.to_string().contains("loopback"), "{error}");
        assert!(bind(&["127.0.0.1"]).is_ok(), "this machine has no other");
    }

    #[test]
    fn ports_are_written_as_on_the_dedicated_server() {
        let ports = |text: &str| text.parse::<UdpPorts>().ok();
        let of = |public, local, count| {
            Some(UdpPorts {
                local,
                public,
                count,
            })
        };
        assert_eq!(ports("19489"), of(19489, 19489, 1));
        assert_eq!(ports("29489:19489"), of(29489, 19489, 1));
        assert_eq!(ports("19400-19500"), of(19400, 19400, 101));
        assert_eq!(ports("21200-21300:19400-19500"), of(21200, 19400, 101));
        assert_eq!(ports("1-65535"), of(1, 1, 65535));
        for wrong in [
            "",
            "0",
            "65536",
            "19500-19400",
            "1-2:5",
            "a",
            "1:2:3",
            "1-2-3",
            "-5",
            "5-",
        ] {
            assert_eq!(ports(wrong), None, "{wrong}");
        }
    }

    /// Who gets what comes from one address: first both that sent there, and once one of
    /// them has chosen it, that one alone, but for answers to checks.
    #[tokio::test]
    async fn an_address_belongs_to_who_chose_it() {
        let ports = shared();
        let (sockets, _) = ports.open().unwrap();
        let (first, mut to_first) = ports.register(&sockets, "first");
        let (second, mut to_second) = ports.register(&sockets, "second");
        let from = "127.0.0.1:9".parse().unwrap();
        let record = b"\x16\xfe\xfd record";
        let mut answer = check("x:y");
        answer[0] = 1;
        let deliver = |data: &[u8]| sockets[0].deliver(data, from);

        deliver(record);
        assert!(to_first.try_recv().is_err(), "nobody sent there");
        first[0].expect(from);
        second[0].expect(from);
        deliver(record);
        assert!(to_first.try_recv().is_ok() && to_second.try_recv().is_ok());
        first[0].choose(from);
        deliver(record);
        assert!(to_first.try_recv().is_ok() && to_second.try_recv().is_err());
        deliver(&answer);
        assert!(to_first.try_recv().is_ok() && to_second.try_recv().is_ok());
        // A check goes by its name, wherever it comes from.
        deliver(&check("second:peer"));
        assert!(to_first.try_recv().is_err() && to_second.try_recv().is_ok());

        drop(first);
        deliver(record);
        assert!(to_second.try_recv().is_ok(), "it is free again");
        drop(second);
        let routes = sockets[0].routes.lock();
        assert!(routes.by_name.is_empty() && routes.by_peer.is_empty());
    }

    /// What anybody can send to the port without a session: it is answered with nothing and
    /// remembered nowhere, also when it seems to come from this machine.
    #[tokio::test]
    async fn without_a_session_nothing_is_answered_or_kept() {
        for here_only in [false, true] {
            let mut ports = None;
            for _ in 0..20 {
                let port = UdpPorts::single(free_port());
                let policy = TransportConfig::loopback_v4();
                ports = SharedPorts::bind(port, None, policy, here_only).ok();
                if ports.is_some() {
                    break;
                }
            }
            let ports = ports.expect("a port");
            let (sockets, _) = ports.open().unwrap();
            let (_session, mut inbox) = ports.register(&sockets, "somebody");
            let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let to = ports.local_addrs()[0];
            let mut answer = check("ours:theirs");
            answer[0] = 1;
            for data in [
                check("nobody:theirs"),
                answer,
                b"\x16\xfe\xfd a record".to_vec(),
                vec![0xff; 1200],
                Vec::new(),
            ] {
                sender.send_to(&data, to).await.unwrap();
            }
            // This one is for the session, so the others were read before it.
            let named = check("somebody:theirs");
            sender.send_to(&named, to).await.unwrap();
            let first = inbox.recv().await.unwrap();
            assert_eq!(&first.data[..], &named[..], "nothing else reached it");
            assert!(sender.try_recv(&mut [0; 2048]).is_err(), "no answer");
            let routes = sockets[0].routes.lock();
            assert_eq!((routes.by_name.len(), routes.by_peer.len()), (1, 0));
        }
    }

    /// With `here_only`, somebody else is not even heard when it names a session.
    #[tokio::test]
    async fn strangers_are_dropped_before_they_are_looked_at() {
        let socket = Arc::new(SharedSocket {
            socket: Arc::new(bind("127.0.0.1:0".parse().unwrap()).unwrap()),
            local: "127.0.0.1:0".parse().unwrap(),
            routes: Mutex::default(),
        });
        let (inbox, mut heard) = mpsc::channel(4);
        let route = Route {
            id: 1,
            index: 0,
            inbox,
        };
        socket.routes.lock().by_name.insert("ours".into(), route);
        let here = Here::default();
        let reader = tokio::spawn(read(socket.clone(), Some(here.clone())));
        let to = socket.socket.local_addr().unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // The machine has another address now, so 127.0.0.1 is somebody else.
        here.write().insert("192.0.2.1".parse().unwrap());
        sender.send_to(&check("ours:stranger"), to).await.unwrap();
        let nothing = tokio::time::timeout(Duration::from_millis(300), heard.recv()).await;
        assert!(nothing.is_err());
        here.write().insert("127.0.0.1".parse().unwrap());
        sender.send_to(&check("ours:friend"), to).await.unwrap();
        let friend = heard.recv().await.unwrap();
        assert_eq!(&friend.data[..], &check("ours:friend")[..]);
        reader.abort();
    }

    /// What clients are told beside the machine's own addresses.
    #[tokio::test]
    async fn outside_addresses_follow_the_mapping() {
        let open = |public: u16, ip: Option<&str>| {
            let local = free_port();
            let ports = UdpPorts {
                local,
                public: if public == 0 { local } else { public },
                count: 1,
            };
            let ip = ip.map(|ip| ip.parse().unwrap());
            let policy = TransportConfig::loopback_v4();
            let ports = SharedPorts::bind(ports, ip, policy, false).unwrap();
            let (_, public) = ports.open().unwrap();
            let public = public.into_iter().map(|(_, address)| address.to_string());
            public.collect::<Vec<_>>()
        };
        assert_eq!(open(0, None), [""; 0]);
        assert_eq!(open(29489, None), ["127.0.0.1:29489"]);
        assert_eq!(open(29489, Some("203.0.113.10")), ["203.0.113.10:29489"]);
        assert_eq!(
            open(29489, Some("::ffff:203.0.113.10")),
            ["203.0.113.10:29489"]
        );
        assert_eq!(open(29489, Some("2001:db8::1")), [""; 0], "no IPv6 here");
    }

    #[tokio::test]
    async fn ports_that_cannot_be_are_refused() {
        let bind = |local, public, count| {
            let ports = UdpPorts {
                local,
                public,
                count,
            };
            SharedPorts::bind(ports, None, TransportConfig::loopback_v4(), false).is_ok()
        };
        assert!(!bind(0, 1, 1) && !bind(1, 0, 1) && !bind(9000, 9000, 0));
        assert!(!bind(65535, 1000, 2) && !bind(1000, 65535, 2));
        let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        assert!(!bind(port, port, 1), "taken");
    }
}
