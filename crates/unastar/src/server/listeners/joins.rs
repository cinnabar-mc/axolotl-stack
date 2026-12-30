//! The HTTP endpoint and LAN discovery enforce the same limits and login checks.

use std::net::SocketAddr;

use jolyne::BedrockStream;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::{Client, Handshake, NetherNetTransport};
use jolyne::valentine::EnumsConnectionDisconnectFailReason as Reason;
use tokio_nethernet::{NetherNetDialer, NetherNetDialerConfig, TransportConfig};

use super::*;
use crate::config::{SpawnLocation, SpawnRule};
use crate::server::listeners::tests::on_loopback;

const TIMEOUT: Duration = Duration::from_secs(20);

/// The network side of a server; the tests take the place of its tick loop.
struct Net {
    /// HTTP and, if requested, LAN.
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
    let open = listeners::bind_nethernet(&config.server, on_loopback(lan), &key, listener_config)
        .await
        .unwrap();
    let mut doors = vec![open.address];
    doors.extend(open.lan.as_ref().and_then(BedrockListener::lan_addr));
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

/// An unsigned offer to the HTTP endpoint.
async fn unsigned_offer(
    door: SocketAddr,
) -> Result<BedrockStream<Handshake, Client, NetherNetTransport>, JolyneError> {
    let config = NetherNetDialerConfig {
        transport: TransportConfig::loopback_v4(),
        ..NetherNetDialerConfig::default()
    };
    let signaling = tokio_nethernet::endpoint::Client::new();
    let dialer = NetherNetDialer::connect_with_signaling(signaling, config);
    let stream = dialer.dial(format!("http://{door}")).await;
    let stream = stream.map_err(|error| JolyneError::Transport(Box::new(error)))?;
    BedrockStream::<Handshake, Client, _>::from_transport(
        NetherNetTransport::new(stream),
        jolyne::ClientConfig::default(),
    )
    .await
}

impl Net {
    fn login(
        &self,
        door: SocketAddr,
        name: &str,
        account: uuid::Uuid,
    ) -> tokio::task::JoinHandle<Result<(), JolyneError>> {
        let mut handshake = ClientHandshakeConfig::random(door, name);
        handshake.uuid = account;
        tokio::spawn(async move {
            BedrockStream::connect(&handshake)
                .await?
                .join(handshake)
                .await
                .map(|_| ())
        })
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

#[test]
fn an_account_plays_once_whatever_door_it_takes() {
    with_stack(async {
        let mut net = net_at(|_| {}, |_| {}, true).await;
        let [http, lan] = net.doors[..] else {
            panic!("two doors");
        };
        let account = uuid::Uuid::new_v4();
        let _first = tokio::spawn(login_lan(lan, "Twice", account));
        let (first, _stays) = net.joined().await;
        let again = net.refused(http, "Twice", account).await;
        assert_eq!(reason(again), Reason::LoggedInOtherLocation);
        let _other = net.login(http, "Other", uuid::Uuid::new_v4());
        let (other, _stays_too) = net.joined().await;
        assert_ne!(first, other);
        assert_eq!(net.state.roster.len(), 2);
    });
}

#[test]
fn nethernet_players_meet_the_same_limits() {
    with_stack(async {
        let two = |config: &mut UnastarConfig| {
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
        assert!(unsigned_offer(door).await.is_err());
        assert_eq!(careless.state.sessions.load(Ordering::Relaxed), 1);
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
        assert!(
            told.message
                .as_deref()
                .unwrap_or_default()
                .contains("by its address")
        );
        assert!(careless.events.try_recv().is_err());
    });
}

/// A listener that has shut down.
struct Shut;

impl RawListener for Shut {
    type Transport = NetherNetTransport;

    fn poll_accept(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<NetherNetTransport>> {
        std::task::Poll::Ready(None)
    }

    fn local_addr(&self) -> Option<SocketAddr> {
        None
    }
}

/// `StartGame` and the player's record have one seed, and a benchmark's gives the same one in
/// every run.
#[test]
fn a_benchmarks_seed_decides_a_new_players_enchantments() {
    async fn joins(bench_seed: Option<u64>) -> u32 {
        let mut net = net(|config| config.bench.seed = bench_seed, |_| {}).await;
        let _login = net.login(net.doors[0], "New", uuid::Uuid::new_v4());
        match net.joined().await {
            (
                _,
                NetworkEvent::Joined {
                    enchanting_seed, ..
                },
            ) => enchanting_seed,
            _ => unreachable!("`joined` waits for one"),
        }
    }
    with_stack(async {
        let seeded = joins(Some(7)).await;
        assert_eq!(seeded, joins(Some(7)).await);
        assert_ne!(seeded, joins(Some(8)).await);
        assert_ne!(joins(None).await, joins(None).await);
    });
}

/// A server whose own port is gone does not run on for nobody.
#[test]
fn a_server_stops_when_its_first_door_closes() {
    with_stack(async {
        let data = tempfile::tempdir().unwrap();
        let mut config = UnastarConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..Default::default()
        };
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
            tick_log: None,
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
            endpoint: door,
            lan: None,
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
