//! Whoever comes in by the second door meets what the first one asks: the same player
//! limit, one session an account, a sign-in that is proven. Each test would let somebody
//! in if a listener had a gate, a roster or a configuration of its own.

use std::net::SocketAddr;

use jolyne::BedrockStream;
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::stream::{Client, Handshake, RakNetTransport};
use jolyne::valentine::EnumsConnectionDisconnectFailReason as Reason;

use super::*;
use crate::config::{SpawnLocation, SpawnRule};
use crate::server::listeners::tests::has_v6;

const TIMEOUT: Duration = Duration::from_secs(20);

/// The network side of a server; the tests take the place of its tick loop.
struct Net {
    /// The first door and the one for IPv6.
    doors: [SocketAddr; 2],
    events: mpsc::Receiver<NetworkEvent>,
    state: Arc<AcceptLoopState>,
    /// What the state points into.
    _server: GameServer,
}

/// A server `server` is configured as, whose listeners go by `listening`.
async fn net(
    server: impl FnOnce(&mut UnastarConfig),
    listening: impl FnOnce(&mut BedrockListenerConfig),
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
    server(&mut config);
    let config = Arc::new(config);
    let mut listener_config =
        listener_config(&config.server, Default::default(), Duration::from_secs(30));
    listening(&mut listener_config);
    let listeners = listeners::bind(&config.server, listener_config)
        .await
        .unwrap();
    let doors: Vec<SocketAddr> = listeners
        .iter()
        .map(|listener| listener.local_addr().unwrap())
        .collect();
    let game = GameServer::with_config(config.server_config());
    let (event_tx, events) = mpsc::channel(16);
    let state = Arc::new(AcceptLoopState::new(
        &game,
        config.clone(),
        SecretKey::random(&mut thread_rng()),
        Arc::new(PlayerDataStore::new(config.players.data_dir.clone())),
        event_tx,
        broadcast::channel(16).0,
        Arc::new(Semaphore::new(config.server.max_players as usize)),
    ));
    for listener in listeners {
        spawn_accept_loop(listener, state.clone());
    }
    Net {
        doors: doors.try_into().expect("two doors"),
        events,
        state,
        _server: game,
    }
}

/// How a login at `door` ends for the client. One that is let in waits for the world,
/// which nobody runs here.
fn login(
    door: SocketAddr,
    name: &str,
    account: uuid::Uuid,
) -> tokio::task::JoinHandle<Result<(), JolyneError>> {
    let mut handshake = ClientHandshakeConfig::random(door, name);
    handshake.uuid = account;
    tokio::spawn(async move {
        let client = BedrockStream::<Handshake, Client, RakNetTransport>::connect(door).await?;
        client.join(handshake).await.map(|_| ())
    })
}

impl Net {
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
        let ended = tokio::time::timeout(TIMEOUT, login(door, name, account));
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

/// Runs `test` where a world has the stack it needs, if there is IPv6 for a second door.
fn with_two_doors(test: impl Future<Output = ()> + Send + 'static) {
    if !has_v6() {
        eprintln!("no IPv6 on this machine: not tested");
        return;
    }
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
fn a_full_server_is_full_at_every_door() {
    with_two_doors(async {
        let one = |config: &mut UnastarConfig| config.server.max_players = 1;
        let mut net = net(one, |_| {}).await;
        let [v4, v6] = net.doors;
        let _first = login(v4, "First", uuid::Uuid::new_v4());
        let _stays = net.joined().await;
        net.refused(v6, "Second", uuid::Uuid::new_v4()).await;
        net.refused(v4, "Third", uuid::Uuid::new_v4()).await;
    });
}

#[test]
fn an_account_plays_once_whatever_door_it_takes() {
    with_two_doors(async {
        let mut net = net(|_| {}, |_| {}).await;
        let [v4, v6] = net.doors;
        let account = uuid::Uuid::new_v4();
        let _first = login(v6, "Twice", account);
        let (first, _stays) = net.joined().await;
        let again = net.refused(v4, "Twice", account).await;
        assert_eq!(reason(again), Reason::Loggedinotherlocation);
        // Somebody else plays with it, in one list and under a number of its own.
        let _other = login(v4, "Other", uuid::Uuid::new_v4());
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
        for door in asking.doors {
            asking.refused(door, "Nobody", uuid::Uuid::new_v4()).await;
        }
        // A listener that let a login pass without a proof does not open the server.
        let mut careless = net(online, |listener| listener.online_mode = false).await;
        for door in careless.doors {
            let refused = careless.refused(door, "Nobody", uuid::Uuid::new_v4()).await;
            assert_eq!(reason(refused), Reason::Notauthenticated);
        }
    });
}
