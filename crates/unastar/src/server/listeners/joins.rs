//! Whoever comes in by the second door, or over NetherNet, meets what the first one asks: the same player
//! limit, one session an account, a sign-in that is proven. Each test would let somebody
//! in if a listener had a gate, a roster or a configuration of its own.

use std::net::SocketAddr;

use jolyne::BedrockStream;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::{Client, Handshake, NetherNetTransport, RakNetTransport};
use jolyne::valentine::EnumsConnectionDisconnectFailReason as Reason;
use tokio_nethernet::identity::Identity;
use tokio_nethernet::{NetherNetDialer, NetherNetDialerConfig, TransportConfig};

use super::*;
use crate::config::{ServerTransport, SpawnLocation, SpawnRule};
use crate::server::listeners::tests::{has_v6, on_loopback};

const TIMEOUT: Duration = Duration::from_secs(20);

/// The network side of a server; the tests take the place of its tick loop.
struct Net {
    /// The first door and the one for IPv6; over NetherNet the HTTP port, and the one for
    /// the local network if asked for.
    doors: Vec<SocketAddr>,
    events: mpsc::Receiver<NetworkEvent>,
    state: Arc<AcceptLoopState>,
    /// What the state points into.
    _server: GameServer,
    /// Players' files.
    _data: tempfile::TempDir,
}

/// A server `server` is configured as, whose listeners go by `listening`.
async fn net(
    server: impl FnOnce(&mut UnastarConfig),
    listening: impl FnOnce(&mut BedrockListenerConfig),
) -> Net {
    net_at(server, listening, false).await
}

/// `lan`: over NetherNet, also with the port for the local network, on this machine.
async fn net_at(
    server: impl FnOnce(&mut UnastarConfig),
    listening: impl FnOnce(&mut BedrockListenerConfig),
    lan: bool,
) -> Net {
    let mut config = UnastarConfig::default();
    config.server.transport = ServerTransport::RakNet;
    config.server.bind_address = "127.0.0.1:0".into();
    config.server.bind_address_v6 = "[::1]:0".into();
    config.server.online_mode = false;
    config.world = crate::world::WorldConfig::void_spawn_platform(1);
    config.spawn_rules = vec![SpawnRule {
        always_at_location: true,
        location: Some(SpawnLocation::default()),
        ..SpawnRule::default()
    }];
    let data = tempfile::tempdir().unwrap();
    config.players.data_dir = data.path().to_owned();
    server(&mut config);
    let config = Arc::new(config);
    let mut listener_config =
        listener_config(&config.server, Default::default(), Duration::from_secs(30));
    listening(&mut listener_config);
    let key = SecretKey::random(&mut thread_rng());
    let open = if config.server.transport == ServerTransport::NetherNet {
        listeners::bind_nethernet(&config.server, on_loopback(lan), &key, listener_config).await
    } else {
        listeners::bind(&config.server, &key, listener_config).await
    };
    let open = open.unwrap();
    let mut doors = vec![open.address];
    doors.extend(open.nethernet.iter().filter_map(BedrockListener::lan_addr));
    let further = open.raknet.iter().skip(1);
    doors.extend(further.map(|listener| listener.local_addr().unwrap()));
    let game = GameServer::with_config(config.server_config());
    let (event_tx, events) = mpsc::channel(16);
    let state = Arc::new(AcceptLoopState::new(
        &game,
        config.clone(),
        key,
        Arc::new(PlayerDataStore::new(config.players.data_dir.clone())),
        event_tx,
        broadcast::channel(16).0,
        Arc::new(Semaphore::new(config.server.max_players as usize)),
    ));
    drop(spawn_accept_loops(open, state.clone()));
    Net {
        doors,
        events,
        state,
        _server: game,
        _data: data,
    }
}

/// How a login at `door` ends for the client. One that is let in waits for the world,
/// which nobody runs here.
fn login_over(
    transport: ServerTransport,
    door: SocketAddr,
    name: &str,
    account: uuid::Uuid,
) -> tokio::task::JoinHandle<Result<(), JolyneError>> {
    let mut handshake = ClientHandshakeConfig::random(door, name);
    handshake.uuid = account;
    tokio::spawn(async move {
        if transport == ServerTransport::RakNet {
            let client = BedrockStream::<Handshake, Client, RakNetTransport>::connect(door);
            return client.await?.join(handshake).await.map(|_| ());
        }
        // The offer is signed with the key of the login.
        let key = handshake.identity_key.clone().into();
        let identity = Identity::generate_client(key).unwrap();
        let client = dial(door, Some(identity)).await?;
        client.join(handshake).await.map(|_| ())
    })
}

/// A NetherNet connection to `door`, offered by `identity`.
async fn dial(
    door: SocketAddr,
    identity: Option<Identity>,
) -> Result<BedrockStream<Handshake, Client, NetherNetTransport>, JolyneError> {
    BedrockStream::<Handshake, Client, _>::from_transport(
        NetherNetTransport::new(connection(door, identity).await?),
        jolyne::ClientConfig::default(),
    )
    .await
}

/// [`dial`] without the game's client, which asks for the settings as it connects.
async fn connection(
    door: SocketAddr,
    identity: Option<Identity>,
) -> Result<tokio_nethernet::NetherNetStream, JolyneError> {
    let config = NetherNetDialerConfig {
        transport: TransportConfig::loopback_v4(),
        identity: identity.map(Arc::new),
        ..NetherNetDialerConfig::default()
    };
    let signaling = tokio_nethernet::endpoint::Client::new();
    let dialer = NetherNetDialer::connect_with_signaling(signaling, config);
    let stream = dialer.dial(format!("http://{door}")).await;
    stream.map_err(|error| JolyneError::Transport(Box::new(error)))
}

impl Net {
    fn login(
        &self,
        door: SocketAddr,
        name: &str,
        account: uuid::Uuid,
    ) -> tokio::task::JoinHandle<Result<(), JolyneError>> {
        login_over(self.state.config.server.transport, door, name, account)
    }

    /// The number of the session the next login that is let in has; its event has to
    /// stay, or the session ends.
    async fn joined(&mut self) -> (u64, NetworkEvent) {
        let event = tokio::time::timeout(TIMEOUT, self.events.recv());
        let event = event.await.expect("a login in time").expect("events come");
        match &event {
            NetworkEvent::Joined { session_id, .. } => (*session_id, event),
            NetworkEvent::Disconnected { session_id, .. } => {
                panic!("session {session_id} ended")
            }
        }
    }

    /// Why a login at `door` is refused.
    async fn refused(&mut self, door: SocketAddr, name: &str, account: uuid::Uuid) -> JolyneError {
        let ended = tokio::time::timeout(TIMEOUT, self.login(door, name, account));
        let error = match ended.await.expect("an answer in time").unwrap() {
            Err(error) => error,
            Ok(()) => panic!("{name} is let in"),
        };
        assert!(self.events.try_recv().is_err(), "{name} has a session");
        error
    }
}

fn reason(error: JolyneError) -> Reason {
    match error {
        JolyneError::Disconnected(told) => told.reason,
        other => panic!("refused without a word: {other}"),
    }
}

/// Runs `test` where a world has the stack it needs.
fn with_stack(test: impl Future<Output = ()> + Send + 'static) {
    let run = move || {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(64 * 1024 * 1024)
            .enable_all()
            .build()
            .unwrap()
            .block_on(test);
    };
    let thread = std::thread::Builder::new().stack_size(64 * 1024 * 1024);
    thread.spawn(run).unwrap().join().unwrap();
}

/// Runs `test` if there is IPv6 for a second door.
fn with_two_doors(test: impl Future<Output = ()> + Send + 'static) {
    if has_v6() {
        with_stack(test);
    } else {
        eprintln!("no IPv6 on this machine: not tested");
    }
}

#[test]
fn a_full_server_is_full_at_every_door() {
    with_two_doors(async {
        let one = |config: &mut UnastarConfig| config.server.max_players = 1;
        let mut net = net(one, |_| {}).await;
        let [v4, v6] = net.doors[..] else {
            panic!("two doors");
        };
        let _first = net.login(v4, "First", uuid::Uuid::new_v4());
        let _stays = net.joined().await;
        net.refused(v6, "Second", uuid::Uuid::new_v4()).await;
        net.refused(v4, "Third", uuid::Uuid::new_v4()).await;
    });
}

#[test]
fn an_account_plays_once_whatever_door_it_takes() {
    with_two_doors(async {
        let mut net = net(|_| {}, |_| {}).await;
        let [v4, v6] = net.doors[..] else {
            panic!("two doors");
        };
        let account = uuid::Uuid::new_v4();
        let _first = net.login(v6, "Twice", account);
        let (first, _stays) = net.joined().await;
        let again = net.refused(v4, "Twice", account).await;
        assert_eq!(reason(again), Reason::LoggedInOtherLocation);
        // Somebody else plays with it, in one list and under a number of its own.
        let _other = net.login(v4, "Other", uuid::Uuid::new_v4());
        let (other, _stays_too) = net.joined().await;
        assert_ne!(first, other);
        assert_eq!(net.state.roster.len(), 2);
    });
}

#[test]
fn a_server_for_signed_in_players_is_one_at_every_door() {
    with_two_doors(async {
        let online = |config: &mut UnastarConfig| config.server.online_mode = true;
        let mut asking = net(online, |_| {}).await;
        for door in asking.doors.clone() {
            asking.refused(door, "Nobody", uuid::Uuid::new_v4()).await;
        }
        // A listener that let a login pass without a proof does not open the server.
        let mut careless = net(online, |listener| listener.online_mode = false).await;
        for door in careless.doors.clone() {
            let refused = careless.refused(door, "Nobody", uuid::Uuid::new_v4()).await;
            assert_eq!(reason(refused), Reason::NotAuthenticated);
        }
    });
}

fn over_nethernet(config: &mut UnastarConfig) {
    config.server.transport = ServerTransport::NetherNet;
}

#[test]
fn nethernet_players_meet_the_same_limits() {
    with_stack(async {
        let two = |config: &mut UnastarConfig| {
            over_nethernet(config);
            config.server.max_players = 2;
        };
        let mut net = net(two, |_| {}).await;
        let door = net.doors[0];
        let account = uuid::Uuid::new_v4();
        let _first = net.login(door, "First", account);
        let (first, _stays) = net.joined().await;
        let again = net.refused(door, "First", account).await;
        assert_eq!(reason(again), Reason::LoggedInOtherLocation);
        // The refused one gives its place back when its connection is gone.
        let gate = net.state.connection_gate.clone();
        let free = tokio::time::timeout(TIMEOUT, gate.acquire());
        drop(free.await.expect("a free place in time").unwrap());
        let _second = net.login(door, "Second", uuid::Uuid::new_v4());
        let (second, _stays_too) = net.joined().await;
        assert_ne!(first, second);
        net.refused(door, "Third", uuid::Uuid::new_v4()).await;
    });
}

#[test]
fn nethernet_logins_are_proven_as_well() {
    with_stack(async {
        let online = |config: &mut UnastarConfig| {
            over_nethernet(config);
            config.server.online_mode = true;
        };
        let mut asking = net(online, |_| {}).await;
        let door = asking.doors[0];
        asking.refused(door, "Nobody", uuid::Uuid::new_v4()).await;
        // Its key is proven, but not whose it is.
        let mut careless = net(online, |listener| listener.online_mode = false).await;
        let door = careless.doors[0];
        let refused = careless.refused(door, "Nobody", uuid::Uuid::new_v4()).await;
        assert_eq!(reason(refused), Reason::NotAuthenticated);
        // An offer nobody signed gets no connection.
        assert!(dial(door, None).await.is_err());
        assert_eq!(careless.state.sessions.load(Ordering::Relaxed), 1);
    });
}

/// A stranger that connects and says nothing, as often as it may, keeps nobody out: not of
/// a server for one player, and at neither transport.
#[test]
fn silent_connections_take_no_players_place() {
    with_stack(async {
        for transport in [ServerTransport::NetherNet, ServerTransport::RakNet] {
            let one = |config: &mut UnastarConfig| {
                config.server.transport = transport;
                config.server.max_players = 1;
            };
            let mut net = net(one, |_| {}).await;
            let door = net.doors[0];
            // Of another address for the server: one place less for the player is enough
            // to fail, were it counted with them.
            let mut silent = Vec::new();
            for _ in 0..6 {
                if transport == ServerTransport::RakNet {
                    let client = tokio_raknet::RaknetStream::connect(door);
                    silent.push(Err(client.await.unwrap()));
                } else {
                    let key = SecretKey::random(&mut thread_rng()).into();
                    let identity = Identity::generate_client(key).unwrap();
                    silent.push(Ok(connection(door, Some(identity)).await.unwrap()));
                }
            }
            let places = net.state.connection_gate.clone();
            assert_eq!(places.available_permits(), 1, "{transport:?}");
            let _player = net.login(door, "Player", uuid::Uuid::new_v4());
            let _stays = net.joined().await;
            assert_eq!(places.available_permits(), 0, "{transport:?}");
            // They are gone long before a login has to be done.
            let quiet = async {
                while net.state.newcomers.waiting() > 0 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            };
            let gone = tokio::time::timeout(Duration::from_secs(10), quiet);
            gone.await.expect("nobody waits for them");
            drop(silent);
        }
    });
}

/// The server knows where a player of either transport comes from.
#[test]
fn a_connection_has_the_address_its_offer_came_from() {
    with_stack(async {
        let listener_config = BedrockListenerConfig {
            online_mode: false,
            ..Default::default()
        };
        let server = crate::config::ServerConfigFile::default();
        let key = SecretKey::random(&mut thread_rng());
        let doors = listeners::bind_nethernet(&server, on_loopback(false), &key, listener_config);
        let mut doors = doors.await.unwrap();
        let identity = Identity::generate_client(key.into()).unwrap();
        let client = tokio::spawn(dial(doors.address, Some(identity)));
        let accepted = tokio::time::timeout(TIMEOUT, doors.nethernet[0].accept());
        let accepted = accepted.await.expect("a connection").unwrap();
        assert_eq!(accepted.peer_addr().ip(), doors.address.ip());
        let _client = client.await.unwrap().unwrap();
    });
}

/// Asks at `door` as a client that looks for servers, and offers without an identity.
async fn dial_lan(
    door: SocketAddr,
) -> Result<BedrockStream<Handshake, Client, NetherNetTransport>, JolyneError> {
    use tokio_nethernet::discovery::{DiscoveryListener, DiscoveryListenerConfig};
    let config = DiscoveryListenerConfig {
        broadcast_addr: door,
        broadcast_interval: Duration::from_millis(50),
        ..DiscoveryListenerConfig::default()
    };
    let discovery = DiscoveryListener::bind("127.0.0.1:0", config)
        .await
        .unwrap();
    let found = async {
        loop {
            if let Some(id) = discovery.responses().await.keys().next() {
                return *id;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let server = tokio::time::timeout(TIMEOUT, found)
        .await
        .expect("an answer");
    let config = NetherNetDialerConfig {
        transport: TransportConfig::loopback_v4(),
        ..NetherNetDialerConfig::default()
    };
    let dialer = NetherNetDialer::connect_with_signaling(discovery, config);
    let stream = dialer.dial(server.to_string()).await;
    let stream = stream.map_err(|error| JolyneError::Transport(Box::new(error)))?;
    BedrockStream::<Handshake, Client, _>::from_transport(
        NetherNetTransport::new(stream),
        jolyne::ClientConfig::default(),
    )
    .await
}

async fn login_lan(door: SocketAddr, name: &str, account: uuid::Uuid) -> Result<(), JolyneError> {
    let mut handshake = ClientHandshakeConfig::random(door, name);
    handshake.uuid = account;
    let client = dial_lan(door).await?;
    client.join(handshake).await.map(|_| ())
}

/// A client on the local network is found by nobody's word but the server's, comes in
/// without an identity, and is counted with those of the HTTP port.
#[test]
fn players_from_the_local_network_meet_the_same_limits() {
    with_stack(async {
        let one = |config: &mut UnastarConfig| {
            over_nethernet(config);
            config.server.max_players = 1;
        };
        let mut net = net_at(one, |_| {}, true).await;
        let [http, lan] = net.doors[..] else {
            panic!("two doors");
        };
        let _first = tokio::spawn(login_lan(lan, "First", uuid::Uuid::new_v4()));
        let _stays = net.joined().await;
        net.refused(http, "Second", uuid::Uuid::new_v4()).await;
        let third = login_lan(lan, "Third", uuid::Uuid::new_v4());
        let third = tokio::time::timeout(TIMEOUT, third).await;
        assert!(third.expect("an answer in time").is_err());
        assert!(net.events.try_recv().is_err(), "nobody else has a session");
    });
}

/// Nothing proves the key of a login that comes by the list of local games: a server for
/// signed-in players says how else to come, and takes nobody that way.
#[test]
fn the_local_network_has_to_sign_in_as_well() {
    with_stack(async {
        let online = |config: &mut UnastarConfig| {
            over_nethernet(config);
            config.server.online_mode = true;
        };
        let mut asking = net_at(online, |_| {}, true).await;
        let refused = login_lan(asking.doors[1], "Nobody", uuid::Uuid::new_v4());
        let refused = tokio::time::timeout(TIMEOUT, refused).await;
        assert!(refused.expect("an answer in time").is_err());
        assert!(asking.events.try_recv().is_err());
        // And one that a careless listener lets pass is refused behind it.
        let mut careless = net_at(online, |listener| listener.online_mode = false, true).await;
        let refused = login_lan(careless.doors[1], "Nobody", uuid::Uuid::new_v4());
        let refused = tokio::time::timeout(TIMEOUT, refused).await;
        let JolyneError::Disconnected(told) = refused.expect("an answer in time").unwrap_err()
        else {
            panic!("refused without a word");
        };
        assert_eq!(told.reason, Reason::NotAuthenticated);
        assert!(careless.events.try_recv().is_err());
    });
}

/// A listener that has shut down.
struct Shut;

impl RawListener for Shut {
    type Transport = RakNetTransport;

    fn poll_accept(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<RakNetTransport>> {
        std::task::Poll::Ready(None)
    }

    fn local_addr(&self) -> Option<SocketAddr> {
        None
    }
}

/// A server whose own port is gone does not run on for nobody.
#[test]
fn a_server_stops_when_its_first_door_closes() {
    with_stack(async {
        let data = tempfile::tempdir().unwrap();
        let mut config = UnastarConfig::default();
        over_nethernet(&mut config);
        config.world = crate::world::WorldConfig::void_spawn_platform(1);
        config.players.data_dir = data.path().to_owned();
        config.spawn_rules = vec![SpawnRule {
            always_at_location: true,
            location: Some(SpawnLocation::default()),
            ..SpawnRule::default()
        }];
        let config = Arc::new(config);
        let mut game = GameServer::with_config(config.server_config());
        let (_lines, console) = crate::server::game::ConsoleCommands::channel();
        game.ecs.world_mut().insert_resource(console);
        let mut server = UnastarServer {
            player_data_store: Arc::new(PlayerDataStore::new(config.players.data_dir.clone())),
            server: game,
            server_key: SecretKey::random(&mut thread_rng()),
            plugin_manager: PluginManager::new().unwrap(),
            packs: Vec::new(),
            cache: None,
            _spawn_search: Default::default(),
            bds_players: None,
            config,
        };
        let port = tokio_nethernet::endpoint::HandlerConfig::default();
        let port = port.serve_at("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let door = BedrockListener::nethernet()
            .endpoint(port.clone(), Default::default())
            .bind()
            .await
            .unwrap();
        let doors = listeners::Doors {
            address: port.local_addr().unwrap(),
            slots: door.player_slots(),
            raknet: Vec::new(),
            nethernet: vec![door],
        };
        let closes = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            port.close();
            std::future::pending::<()>().await;
        };
        let runs = async {
            server
                .run_at(doors)
                .await
                .map_err(|error| error.to_string())
        };
        let ended = tokio::select! {
            ended = tokio::time::timeout(TIMEOUT, runs) => ended.expect("it stops"),
            () = closes => unreachable!(),
        };
        assert_eq!(ended.unwrap_err(), "the server's own port closed");
    });
}

/// The tick loop waits for the end of the first door's loop: it must have one.
#[test]
fn the_loop_of_a_shut_door_ends() {
    with_stack(async {
        let net = net(|_| {}, |_| {}).await;
        let shut = BedrockListener::from_listener(Shut, BedrockListenerConfig::default());
        let ended = tokio::time::timeout(TIMEOUT, spawn_accept_loop(shut, net.state.clone()));
        ended.await.expect("it ends").unwrap();
    });
}
