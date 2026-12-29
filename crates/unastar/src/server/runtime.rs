//! Server runtime - orchestrates the main server loop.
//!
//! Provides the `UnastarServer` struct that ties together configuration,
//! networking, and the game server tick loop.

use jolyne::listener::RawListener;
use jolyne::proto::packs::ResourcePack;
use jolyne::status::StaticStatus;
use jolyne::{BedrockListener, BedrockListenerConfig, FlushMode, JolyneError};
use p384::SecretKey;
use rand::thread_rng;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{Semaphore, broadcast, mpsc};
use tracing::{error, info, trace, warn};
use unastar_packs::cache::Cache;

use crate::config::{PlayerDataStore, UnastarConfig};
use crate::network::inbound::{self, InboundBudget, session_inbound};
use crate::network::{InboundQueues, NetworkEvent, Traffic, run_network_loop};
use crate::plugin::PluginManager;
use crate::server::connect::{accept_join_sequence, search_spawn_ahead, spawn_to_dvec3};
use crate::server::listeners;
use crate::server::stop_signal::StopSignals;
use crate::server::tick_log::{TickLog, TickTimes};
use crate::server::{GameServer, PlayerSpawnData};
use crate::storage::LevelDBPlayerProvider;
use crate::world::generator::ahead::{Helper, ReadAhead};

/// Tick rate (20 TPS = 50ms per tick).
pub(super) const TICK_DURATION: Duration = Duration::from_millis(50);
/// Join and disconnect events buffered before network tasks wait for the tick loop.
/// Client packets use per-session queues instead (`network::inbound`).
const SESSION_EVENT_CAPACITY: usize = 256;

/// The main server runtime.
///
/// Orchestrates:
/// - Network listener and accept loop
/// - Game server tick loop
/// - Event routing between network and game
pub struct UnastarServer {
    config: Arc<UnastarConfig>,
    player_data_store: Arc<PlayerDataStore>,
    server: GameServer,
    server_key: SecretKey,
    plugin_manager: PluginManager,
    /// The resource packs of the world, for the listener.
    packs: Vec<Arc<ResourcePack>>,
    /// Holds what this start derived until it has succeeded.
    cache: Option<Arc<Cache>>,
    /// Ends with the server, also when it never runs.
    _spawn_search: Helper,
    tick_log: Option<TickLog>,
}

/// Where a start leaves what the next one need not derive again: `UNASTAR_CACHE_DIR`, by default
/// beside the world. An empty variable turns it off.
fn cache_folder(world_directory: &Path) -> Option<PathBuf> {
    match std::env::var_os("UNASTAR_CACHE_DIR") {
        Some(folder) => (!folder.is_empty()).then(|| folder.into()),
        None => Some(world_directory.parent()?.join(".unastar-cache")),
    }
}

impl UnastarServer {
    /// Create a new server instance from config.
    pub async fn new(config: Arc<UnastarConfig>) -> Result<Self, Box<dyn std::error::Error>> {
        let tick_log = match &config.bench.out {
            Some(path) => {
                let log = TickLog::create(path);
                let log = log.map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                info!(path = %path.display(), "Writing a line per tick");
                Some(log)
            }
            None => None,
        };
        if let Some(seed) = config.bench.seed {
            info!(
                seed,
                "The ticks' random sources start from the benchmark's seed"
            );
        }
        let root = std::env::var_os("UNASTAR_DATA_DIR")
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                config
                    .server
                    .data_dir
                    .clone()
                    .filter(|p| !p.as_os_str().is_empty())
            });
        if let Some(path) = &root
            && !path.try_exists()?
        {
            warn!(path = %path.display(), "Base data directory does not exist, using minimal registries");
        }
        // Everything the world has is in a folder of its name.
        let worlds = std::path::PathBuf::from("worlds");
        let world_directory = worlds.join(&config.server.level_name);
        let cache = cache_folder(&world_directory).map(|folder| Arc::new(Cache::new(folder)));
        let read_ahead = ReadAhead::start(&config, cache.as_ref());
        super::game::join_data::install(root.as_deref())?;
        let player_data_store = Arc::new(PlayerDataStore::new(config.players.data_dir.clone()));
        if let Some(radius) = config.server.default_chunk_radius {
            warn!(
                default_chunk_radius = radius,
                max_chunk_radius = config.server.max_chunk_radius,
                "`server.default_chunk_radius` is ignored: each player gets the view distance it requests, up to `server.max_chunk_radius`"
            );
        }
        info!("{}", config.gameplay.summary());
        for notice in config.gameplay.notices() {
            warn!("{notice}");
        }

        if !config.players.save_on_disconnect {
            warn!(
                "`players.save_on_disconnect` is ignored: a player who leaves is saved with the \
                 next save of the world, or what it put into chests before would double"
            );
        }

        let level_files = crate::storage::level::LevelFiles::new(&world_directory);
        let mut config = Arc::unwrap_or_clone(config);
        let seed_drawn = crate::server::world_seed::settle(&mut config, &level_files)
            .map_err(|e| format!("cannot load the world's level data: {e}"))?;

        // Without its world database the server can't load or save terrain,
        // so a database that won't open (e.g. locked by another instance)
        // stops startup instead of running with persistence off.
        let world_db_path = world_directory.join("db");
        let (provider, level_records) = open_world_provider(&world_db_path, &config.world)
            .map_err(|e| {
                format!(
                    "Failed to open world storage at {}: {e}",
                    world_db_path.display()
                )
            })?;
        // Which generators the world has is settled before anything asks for its terrain.
        let runtime = crate::world::made_by::settle_server(
            &mut config,
            &level_files,
            &*level_records,
            &*provider,
            cache.as_deref(),
        )
        .await
        .map_err(|e| format!("cannot load the world's level data: {e}"))?;
        drop(read_ahead);
        let config = Arc::new(config);
        // An unreadable level.dat is an error once the level is opened.
        let saved = level_files.read().ok().flatten();
        let spawn_search = search_spawn_ahead(&config, saved.as_ref(), cache.clone());

        // The packs of the world: read once, before anything else knows its data.
        let world = world_directory.clone();
        let (offer, addons, left_out) = tokio::task::spawn_blocking(move || {
            use crate::server::packs::{Offer, behaviour};
            let root = std::path::Path::new("");
            let (offer, mut left_out) = Offer::read(root, &world);
            let (addons, problems) = behaviour(root, &world);
            left_out.extend(problems);
            (offer, addons, left_out)
        })
        .await?;
        crate::server::packs::log_left_out(&left_out);

        // Create ECS-based game server
        let mut server = GameServer::try_with_addons(config.server_config(), addons)?;
        drop(runtime);
        server.ecs.world_mut().insert_resource(offer.active);
        if config.players.save_previous_position {
            server.ecs.world_mut().insert_resource(
                crate::server::game::types::PlayerDataStoreResource(player_data_store.clone()),
            );
        }

        // A configured player database that won't open (e.g. locked by
        // another instance) stops startup, like the world database: running
        // without it would let everyone join with first-join state while their
        // saved data sits on disk.
        if config.players.leveldb_enabled {
            let player_db_path = config.players.data_dir.join("db");
            let provider = LevelDBPlayerProvider::open(&player_db_path).map_err(|e| {
                format!(
                    "Failed to open player storage at {}: {e}",
                    player_db_path.display()
                )
            })?;
            info!(path = %player_db_path.display(), "Opened player LevelDB");
            server.ecs.world_mut().insert_resource(
                crate::server::game::types::PlayerProviderResource(Arc::new(provider)),
            );
        }

        // The world's level.dat and level records (clock, game rules, spawn,
        // scoreboard, ...). Data that cannot be read stops the start rather
        // than being replaced.
        let new_world = crate::world::level_data::new_world(&config.server_config());
        let level = crate::world::level_data::open(level_files.clone(), level_records, &new_world)
            .await
            .map_err(|e| format!("cannot load the world's level data: {e}"))?;
        // A drawn seed is on disk before the first chunk of it can be: after a crash
        // the world would go on with another one.
        if seed_drawn {
            let dat = crate::storage::level::dat::LevelDat::fresh(&new_world);
            level_files
                .write(&dat, &new_world.level_name)
                .map_err(|e| format!("cannot save the new world's seed: {e}"))?;
        }
        level
            .apply(server.ecs.world_mut())
            .map_err(|e| format!("cannot load the world's level data: {e}"))?;
        info!("Loaded level data");
        server
            .ecs
            .world_mut()
            .resource_mut::<crate::world::ecs::ChunkManager>()
            .set_provider(provider);

        crate::server::autosave::install(server.ecs.world_mut(), config.autosave);

        // BDS keeps its server files (allowlist, permissions, identity key)
        // next to the executable; unastar keeps them in its working directory.
        let files = crate::command::exec::ServerFiles(std::env::current_dir().ok());
        {
            let world = server.ecs.world_mut();
            let mut operators = world.resource_mut::<crate::command::exec::OperatorList>();
            operators.load_permissions(&files)?;
            for (xuid, level) in operators.overruled() {
                warn!(
                    "`server.operators` lists {xuid}, but permissions.json makes it a {level}, \
                     which counts: `/deop`, `/permission set` or an operator in the pause screen \
                     did that. Type `op <name>` here while the player is online to undo it"
                );
            }
            world.insert_resource(crate::command::exec::Allowlist {
                enabled: config.server.allow_list,
                entries: crate::command::exec::Allowlist::load(&files)?,
            });
            world.insert_resource(crate::command::exec::WorldFiles {
                root: worlds,
                world: world_directory.clone(),
            });
            // `/function` files of the world's behaviour packs (BDS's layout).
            let behavior_packs = world_directory.join("behavior_packs");
            world.insert_resource(crate::command::exec::FunctionRegistry::load(
                &behavior_packs,
            ));
            world.insert_resource(crate::entity::mob::npc::scenes::DialogueScenes::load(
                &behavior_packs,
            ));
            world.insert_resource(files.clone());
        }

        // The server identity key (also the encryption key): the saved one
        // in `keys/server_identity_key.pem` when present, as BDS does.
        let server_key = crate::command::exec::load_identity(&files)
            .unwrap_or_else(|| SecretKey::random(&mut thread_rng()));
        server
            .ecs
            .world_mut()
            .insert_resource(crate::command::exec::ServerIdentity(server_key.clone()));

        // Initialize Plugin Manager
        let mut plugin_manager = PluginManager::new()
            .map_err(|e| format!("Failed to initialize plugin manager: {}", e))?;

        // Load plugins from "plugins" directory relative to CWD
        let plugins_dir = std::env::current_dir()?.join("plugins");
        info!(path = %plugins_dir.display(), "Loading plugins from directory");
        if let Err(e) = plugin_manager.load_plugins(&plugins_dir) {
            warn!(error = %e, "Failed to load plugins");
        }

        if !config.server.online_mode && !config.server.operators.is_empty() {
            warn!(
                "`operators` give nobody rights while `online_mode` is off: no login proves its \
                 XUID. Type `op <name>` here once the player is online"
            );
        }

        info!("Plugin manager initialized, creating server struct");
        Ok(Self {
            config,
            player_data_store,
            server,
            server_key,
            plugin_manager,
            packs: offer.packs,
            cache,
            _spawn_search: spawn_search,
            tick_log,
        })
    }

    /// Takes the server console's lines from `console` instead of stdin, for
    /// a program that runs the server itself. They run with the console's
    /// rights. Call it before [`Self::run`].
    pub fn set_console(&mut self, console: crate::server::game::ConsoleCommands) {
        self.server.ecs.world_mut().insert_resource(console);
    }

    /// Run the server main loop.
    ///
    /// This binds the listener, spawns the accept loop, and runs the tick loop until shutdown.
    pub async fn run(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        info!("run() called, starting server initialization");

        let (resource_packs, resource_pack_timeout) =
            crate::server::packs::listener_packs(self.packs.clone(), &self.config.server);
        let listener_config =
            listener_config(&self.config.server, resource_packs, resource_pack_timeout);
        let doors = listeners::bind(&self.config.server, &self.server_key, listener_config).await?;
        self.run_at(doors).await
    }

    /// Runs the server for whoever comes in by `doors`.
    async fn run_at(&mut self, doors: listeners::Doors) -> Result<(), Box<dyn std::error::Error>> {
        info!("Listening on {}", doors.address);

        // Where dead players respawn: the world spawn the level data holds,
        // else the configured or generated one (no player's previous
        // position).
        let level_spawn = self
            .server
            .ecs
            .world()
            .get_resource::<crate::world::level_data::LevelSpawn>()
            .and_then(|spawn| spawn.0);
        let world_spawn = {
            let template = self
                .server
                .ecs
                .world()
                .resource::<crate::server::game::types::ServerWorldTemplate>()
                .0
                .clone();
            crate::server::connect::resolve_join_place(
                &self.config,
                None,
                &template,
                &self.player_data_store,
                None,
                level_spawn,
                self.cache.clone(),
            )
            .await
            .location
        };
        if !self
            .config
            .world
            .bounds
            .contains_block(world_spawn.x, world_spawn.z)
        {
            return Err(format!(
                "the world spawn ({}, {}, {}) is outside `world.bounds`; set a spawn rule \
                 `location` inside the bounds",
                world_spawn.x, world_spawn.y, world_spawn.z
            )
            .into());
        }
        self.server.ecs.world_mut().insert_resource(
            crate::entity::player_life::respawn::WorldSpawn(glam::DVec3::new(
                f64::from(world_spawn.x),
                f64::from(world_spawn.y),
                f64::from(world_spawn.z),
            )),
        );

        // Session lifecycle events. Each session's packets arrive on its own
        // bounded queue, registered here when its `Joined` event is applied.
        let (event_tx, mut event_rx) = mpsc::channel::<NetworkEvent>(SESSION_EVENT_CAPACITY);
        let mut inbound = InboundQueues::default();

        // Tick signal channel - signals network tasks to flush their buffers
        let (tick_tx, _) = broadcast::channel::<()>(16);

        // Gate handshaking + joined players before expensive auth/join work.
        let connection_gate = Arc::new(Semaphore::new(
            self.config.server.max_players.max(1) as usize
        ));
        // `/setmaxplayers` resizes the gate and the listener's own limit.
        self.server
            .ecs
            .world_mut()
            .insert_resource(crate::command::exec::PlayerLimit::new(
                connection_gate.clone(),
                doors.slots.clone(),
            ));

        // Before any player can join and before the server is reported ready: a
        // stop signal nobody listens for would end the process unsaved. Alive
        // until the shutdown ends (see `StopSignals`).
        let mut stop_signals = StopSignals::listen()?;

        // Everybody comes into the same server, whatever door they take.
        let state = Arc::new(AcceptLoopState {
            traffic: self.tick_log.as_ref().map(TickLog::traffic),
            ..AcceptLoopState::new(
                &self.server,
                self.config.clone(),
                self.server_key.clone(),
                self.player_data_store.clone(),
                event_tx,
                tick_tx.clone(),
                connection_gate,
            )
        });
        let mut first_door = spawn_accept_loops(doors, state);

        // Main tick loop
        let mut interval = tokio::time::interval(TICK_DURATION);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        // Server console: stdin lines run as commands with server permission.
        if !self
            .server
            .ecs
            .world()
            .contains_resource::<crate::server::game::ConsoleCommands>()
        {
            self.set_console(crate::server::game::ConsoleCommands::stdin());
        }

        info!("Server ready, entering tick loop");
        if let Some(cache) = &self.cache
            && let Err(error) = cache.write()
        {
            warn!(
                %error,
                "Cannot keep startup data for the next start. Name a writable folder in \
                 UNASTAR_CACHE_DIR, or set it to nothing to turn this off"
            );
        }

        let mut tick_count: u64 = 0;
        let started = std::time::Instant::now();

        // TPS tracking
        let mut tps_tick_count: u32 = 0;
        let mut tps_start = std::time::Instant::now();
        let mut last_tps_log = std::time::Instant::now();
        let mut current_tps: f32 = 20.0;

        loop {
            tokio::select! {
                due = interval.tick() => {
                    tick_count += 1;
                    tps_tick_count += 1;

                    // Calculate TPS every second
                    let tps_elapsed = tps_start.elapsed();
                    if tps_elapsed.as_secs_f32() >= 1.0 {
                        current_tps = tps_tick_count as f32 / tps_elapsed.as_secs_f32();
                        tps_tick_count = 0;
                        tps_start = std::time::Instant::now();
                    }

                    // Log TPS every 5 seconds
                    if last_tps_log.elapsed().as_secs() >= 5 {
                        let player_count = self
                            .server
                            .ecs
                            .world()
                            .get_resource::<crate::OnlinePlayers>()
                            .map(|m| m.len())
                            .unwrap_or(0);
                        info!(
                            tps = format!("{:.1}", current_tps),
                            players = player_count,
                            tick = tick_count,
                            "Server TPS"
                        );
                        last_tps_log = std::time::Instant::now();
                    }

                    let tick_start = std::time::Instant::now();

                    let tick_logic_start = std::time::Instant::now();
                    let plugin_manager = &mut self.plugin_manager;
                    // When the game tick started and ended, and the plugins ended.
                    let mut stages = (tick_logic_start, tick_logic_start, tick_logic_start);
                    self.server
                        .ecs
                        .world_mut()
                        .resource_mut::<crate::ecs::resources::RealTime>()
                        .measure(started.elapsed());
                    let events_processed = network_tick(
                        &mut self.server,
                        &mut event_rx,
                        &mut inbound,
                        |server| {
                            // Game tick (queues packets to broadcast systems), then plugins,
                            // then whoever changes dimension.
                            let ecs_start = std::time::Instant::now();
                            server.tick();
                            let ecs_end = std::time::Instant::now();
                            plugin_manager.tick(server.ecs.world_mut());
                            server.travel();
                            stages = (ecs_start, ecs_end, std::time::Instant::now());
                        },
                    )
                    .await;
                    let (ecs_start, ecs_end, plugins_end) = stages;
                    let events_elapsed = ecs_start.saturating_duration_since(tick_logic_start);
                    let tick_logic_elapsed = tick_logic_start.elapsed();
                    let plugins_elapsed = plugins_end.saturating_duration_since(ecs_end);
                    // The autosave's copies and the saves of leaving players.
                    let saving_elapsed = plugins_end.elapsed();

                    // Signal all network tasks to flush their buffers
                    let _ = tick_tx.send(());

                    let total_elapsed = tick_start.elapsed();

                    if total_elapsed.as_millis() > 20 || tick_count.is_multiple_of(200) {
                        trace!(
                            tick = tick_count,
                            events = events_processed,
                            tick_ms = tick_logic_elapsed.as_millis(),
                            total_ms = total_elapsed.as_millis(),
                            "Tick timing"
                        );
                    }
                    // Over the 50 ms tick budget: name the slow stages.
                    if total_elapsed > TICK_DURATION {
                        let stages = self
                            .server
                            .ecs
                            .world()
                            .resource::<crate::ecs::TickStages>()
                            .slowest(ecs_end, 4);
                        warn!(
                            tick = tick_count,
                            total_ms = total_elapsed.as_millis(),
                            network_events_ms = events_elapsed.as_millis(),
                            plugins_ms = plugins_elapsed.as_millis(),
                            saving_ms = saving_elapsed.as_millis(),
                            slowest_stages_ms = %stages,
                            "SLOW TICK detected"
                        );
                    }
                    if let Some(log) = &mut self.tick_log {
                        let times = TickTimes {
                            due,
                            start: tick_start,
                            game: ecs_start,
                            plugins: ecs_end,
                            saving: plugins_end,
                            took: total_elapsed,
                        };
                        if let Err(error) = log.record(tick_count, &times, self.server.ecs.world()) {
                            error!(%error, "Cannot write the tick log, it ends here");
                            self.tick_log = None;
                        }
                    }
                    if self.server.ecs.world().contains_resource::<crate::command::exec::StopRequested>() {
                        info!("Stop requested by command, saving data...");
                        return self.shutdown().await;
                    }
                }
                _ = &mut first_door => {
                    error!("The server's own port is closed: nobody can join any more, stopping");
                    self.shutdown().await?;
                    return Err("the server's own port closed".into());
                }
                signal = stop_signals.recv() => {
                    info!(signal, "Shutdown signal received, saving data...");
                    return self.shutdown().await;
                }
            }
        }
    }

    /// Unloads plugins, then saves players and chunks and flushes and closes
    /// storage, before the process exits.
    async fn shutdown(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        // Plugins see every online player quit, then unload, before saving, so
        // `on-player-quit` and `on-unload` still see the live world, and storage is
        // still open while they run.
        let online = self.server.queue_quit_for_online_players();
        self.plugin_manager.shutdown(self.server.ecs.world_mut());
        info!(players = online, "Plugins unloaded");
        crate::server::autosave::before_final_save(self.server.ecs.world_mut()).await;
        let result = self.server.save_and_close_storage().await;
        info!(
            players = result.players_saved,
            chunks = result.chunks_saved,
            "Player and chunk data saved"
        );
        if !result.is_clean() {
            return Err(format!(
                "shutdown lost data: {} player saves and {} chunk saves failed{}{}",
                result.players_failed,
                result.chunks_failed,
                if result.level_saved {
                    ""
                } else {
                    ", the level data was not saved"
                },
                if result.closed {
                    ""
                } else {
                    ", and storage did not close cleanly"
                }
            )
            .into());
        }
        info!("Server shutdown complete");
        Ok(())
    }
}

/// Open the world provider `world.storage_provider` selects at `path`.
/// The world database: it serves the chunks and the level records.
type WorldStores = (
    Arc<dyn crate::storage::WorldProvider>,
    Arc<dyn crate::storage::level::LevelRecordStore>,
);

fn open_world_provider(
    path: &std::path::Path,
    world: &crate::world::WorldConfig,
) -> crate::storage::StorageResult<WorldStores> {
    match world.storage_provider {
        crate::world::StorageProvider::LevelDb => {
            let provider = Arc::new(crate::storage::LevelDBWorldProvider::open(path)?);
            info!(path = %path.display(), "Opened world LevelDB");
            Ok((provider.clone(), provider))
        }
        crate::world::StorageProvider::BlazeDb => {
            let cache_capacity = world.blazedb_cache_chunks;
            let blaze_config = crate::storage::blazedb::BlazeConfig {
                cache_capacity,
                ..Default::default()
            };
            let provider = crate::storage::BlazeDBProvider::open(path, Some(blaze_config))?;
            info!(path = %path.display(), cache_capacity, "Opened world BlazeDB");
            Ok((provider.clone(), provider))
        }
    }
}

/// One tick of the server loop as far as the network is concerned, in this order:
/// apply join events, route each session's packets within its per-tick budget, drop
/// what leaving sessions still had queued, run `game_tick` (which applies the routed
/// packets), then the autosave's share of the tick, then take the leaving players out of
/// the world ([`GameServer::player_leaves`]). Doing that after the game tick is what makes
/// their last routed packets part of the state they are saved with. Returns how many
/// events and packets were taken.
pub(super) async fn network_tick(
    server: &mut GameServer,
    event_rx: &mut mpsc::Receiver<NetworkEvent>,
    inbound: &mut InboundQueues,
    game_tick: impl FnOnce(&mut GameServer),
) -> usize {
    let mut events_processed = 0usize;
    let mut disconnected = Vec::new();
    while let Ok(event) = event_rx.try_recv() {
        events_processed += 1;
        match event {
            NetworkEvent::Joined {
                session_id,
                display_name,
                xuid,
                uuid,
                runtime_id,
                dimension,
                initial_position,
                saved_data,
                enchanting_seed,
                roster_entry,
                chunk_radius,
                outbound_tx,
                inbound_rx,
                send_queue,
            } => {
                // Registered even when the spawn is refused: the router drops packets
                // of sessions without a player.
                inbound.register(session_id, inbound_rx);
                let data = PlayerSpawnData {
                    session_id,
                    display_name,
                    xuid,
                    uuid,
                    runtime_id,
                    position: initial_position,
                    saved_data: saved_data.map(|data| *data),
                    outbound_tx,
                    chunk_radius,
                };
                server
                    .in_dimension(dimension, |server| {
                        if let Some(player) = spawn_or_reject(server, roster_entry, data) {
                            server.set_enchanting_seed(player, enchanting_seed);
                            if let Some(probe) = send_queue {
                                server.attach_send_queue(player, probe);
                            }
                        }
                    })
                    .expect("the join chose a dimension the server runs");
            }
            NetworkEvent::Disconnected { session_id, place } => {
                disconnected.push((session_id, place));
            }
        }
    }
    let mut packets = Vec::new();
    events_processed += inbound.drain_tick(|session_id, packet| packets.push((session_id, packet)));
    server.route_packets(packets);
    for (session_id, _) in &disconnected {
        inbound.close(*session_id);
    }
    game_tick(server);
    inbound.release_routed();
    crate::server::autosave::tick(server.ecs.world_mut());
    for (session_id, place) in disconnected {
        server.player_leaves(session_id).await;
        // Nothing of the session is left: another connection may take its place.
        drop(place);
    }
    events_processed
}

/// Message of the `Disconnect` sent to a player the allowlist does not list
/// (the client's `disconnectionScreen.notAllowed` text).
const NOT_ALLOWED_MESSAGE: &str = "You're not invited to play on this server.";

/// Message of the `Disconnect` sent to a player whose saved data cannot be restored.
const UNRESTORABLE_PLAYER_MESSAGE: &str = "Unable to restore player inventory.";

/// Spawn a joined player, or refuse the join with a `Disconnect` when its saved data
/// cannot be restored (for example an item the registry does not know). A refused
/// player never enters the world, so its stored record is left untouched.
fn spawn_or_reject(
    server: &mut GameServer,
    roster_entry: Option<Box<crate::server::game::roster::RosterEntry>>,
    data: PlayerSpawnData,
) -> Option<bevy_ecs::entity::Entity> {
    use jolyne::valentine::{
        DisconnectPacket, DisconnectPacketMessages, DisconnectPacketMessagesUnion,
        EnumsConnectionDisconnectFailReason, McpePacket,
    };
    let session_id = data.session_id;
    let reject_tx = data.outbound_tx.clone();
    // The allowlist, while it is on, admits only the players it lists.
    let admitted = server
        .ecs
        .world()
        .get_resource::<crate::command::exec::Allowlist>()
        .is_none_or(|list| list.admits(&data.display_name, data.xuid.as_deref()));
    // Nobody, while the owner keeps the server closed (`allow-player-joining`).
    let admitted = admitted
        && crate::server::house_rules::HouseRules::of(server.ecs.world()).allow_player_joining;
    if !admitted {
        warn!(session_id, name = %data.display_name, "Rejecting player who may not join");
        let _ = reject_tx.try_send(McpePacket::from(DisconnectPacket {
            reason: EnumsConnectionDisconnectFailReason::NotAllowed,
            messages: DisconnectPacketMessagesUnion::DisconnectPacketMessages(
                DisconnectPacketMessages {
                    message: NOT_ALLOWED_MESSAGE.into(),
                    filtered_message: NOT_ALLOWED_MESSAGE.into(),
                },
            ),
        }));
        return None;
    }
    let error = match server.spawn_player_with_entry(data, roster_entry.map(|entry| *entry)) {
        Ok(player) => return Some(player),
        Err(error) => error,
    };
    warn!(session_id, %error, "Rejecting player with invalid saved data");
    // The refused player no longer counts as online; the later
    // `Disconnected` finds the place already given back.
    server
        .ecs
        .world()
        .resource::<crate::server::game::roster::OnlineRoster>()
        .leave(session_id);
    let _ = reject_tx.try_send(McpePacket::from(DisconnectPacket {
        reason: EnumsConnectionDisconnectFailReason::Disconnected,
        messages: DisconnectPacketMessagesUnion::DisconnectPacketMessages(
            DisconnectPacketMessages {
                message: UNRESTORABLE_PLAYER_MESSAGE.into(),
                filtered_message: UNRESTORABLE_PLAYER_MESSAGE.into(),
            },
        ),
    }));
    None
}

/// What the accept loops of all listeners share.
struct AcceptLoopState {
    template: Arc<jolyne::WorldTemplate>,
    world_state: crate::world::rules::StartGameWorldState,
    roster: crate::server::game::roster::OnlineRoster,
    key: SecretKey,
    config: Arc<UnastarConfig>,
    player_data_store: Arc<PlayerDataStore>,
    player_provider: Option<Arc<dyn crate::storage::PlayerProvider>>,
    event_tx: mpsc::Sender<NetworkEvent>,
    tick_tx: broadcast::Sender<()>,
    connection_gate: Arc<Semaphore>,
    inbound_budget: InboundBudget,
    /// How many connections had a turn; the number of one is its session's.
    sessions: AtomicU64,
    /// Where a tick log counts what the sessions are sent.
    traffic: Option<Arc<Traffic>>,
}

impl AcceptLoopState {
    fn new(
        server: &GameServer,
        config: Arc<UnastarConfig>,
        key: SecretKey,
        player_data_store: Arc<PlayerDataStore>,
        event_tx: mpsc::Sender<NetworkEvent>,
        tick_tx: broadcast::Sender<()>,
        connection_gate: Arc<Semaphore>,
    ) -> Self {
        use crate::server::game::roster::OnlineRoster;
        use crate::server::game::types::{PlayerProviderResource, ServerWorldTemplate};
        let world = server.ecs.world();
        Self {
            template: world.resource::<ServerWorldTemplate>().0.clone(),
            world_state: world
                .resource::<crate::world::rules::StartGameWorldState>()
                .clone(),
            roster: world.resource::<OnlineRoster>().clone(),
            key,
            config,
            player_data_store,
            player_provider: world
                .get_resource::<PlayerProviderResource>()
                .map(|resource| resource.0.clone()),
            event_tx,
            tick_tx,
            connection_gate,
            inbound_budget: InboundBudget::default(),
            sessions: AtomicU64::new(0),
            traffic: None,
        }
    }
}

/// What every listener asks of a client and offers it.
fn listener_config(
    server: &crate::config::ServerConfigFile,
    resource_packs: jolyne::proto::packs::ServerPacks,
    resource_pack_timeout: Duration,
) -> BedrockListenerConfig {
    BedrockListenerConfig {
        online_mode: server.online_mode,
        allow_legacy_auth: server.allow_legacy_auth,
        encryption_enabled: server.encryption_enabled,
        compression: jolyne::config::CompressionConfig {
            algorithm: server.compression_algorithm.into(),
            level: server.compression_level,
            threshold: server.compression_threshold,
        },
        resource_packs: Arc::new(resource_packs),
        resource_pack_timeout,
        // Advertise the configured MOTD, live player count and limit
        // (protocol and game version come from jolyne's pinned surface).
        max_players: server.max_players as usize,
        status: Some(Arc::new(StaticStatus::new(server.motd.clone(), "Unastar"))),
        connection: inbound::connection_options(),
        ..Default::default()
    }
}

/// Spawn the accept loop of each open door. What is returned ends with the first one's.
fn spawn_accept_loops(
    doors: listeners::Doors,
    state: Arc<AcceptLoopState>,
) -> tokio::task::JoinHandle<()> {
    let raknet = doors.raknet.into_iter();
    let nethernet = doors.nethernet.into_iter();
    let raknet = raknet.map(|listener| spawn_accept_loop(listener, state.clone()));
    let mut loops: Vec<_> = raknet.collect();
    loops.extend(nethernet.map(|listener| spawn_accept_loop(listener, state.clone())));
    loops.swap_remove(0)
}

/// Spawn the accept loop of one listener as a background task.
fn spawn_accept_loop<L>(
    mut listener: BedrockListener<L>,
    state: Arc<AcceptLoopState>,
) -> tokio::task::JoinHandle<()>
where
    L: RawListener + Sync + 'static,
    L::Transport: Send + 'static,
{
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok(handshake_stream) => {
                    let addr = handshake_stream.peer_addr();
                    info!(%addr, "Connection accepted");

                    let permit = match state.connection_gate.clone().try_acquire_owned() {
                        Ok(permit) => permit,
                        Err(_) => {
                            warn!(
                                %addr,
                                max_players = state.config.server.max_players,
                                "Rejecting connection because server is at capacity"
                            );
                            continue;
                        }
                    };

                    let state = state.clone();
                    let tick_rx = state.tick_tx.subscribe();
                    let budget = state.inbound_budget.session();
                    let session_id = 1 + state.sessions.fetch_add(1, Ordering::Relaxed);

                    tokio::spawn(async move {
                        match accept_join_sequence(
                            crate::server::connect::JoinWorld {
                                template: &state.template,
                                state: &state.world_state,
                                roster: &state.roster,
                            },
                            &state.key,
                            &state.config,
                            &state.player_data_store,
                            state.player_provider.as_deref(),
                            session_id,
                            handshake_stream,
                        )
                        .await
                        {
                            Ok(crate::server::connect::AcceptedJoin {
                                play: mut play_stream,
                                identity,
                                dimension,
                                position: initial_position,
                                saved_data,
                                enchanting_seed,
                                roster_entry,
                                reservation,
                                lease,
                            }) => {
                                let display_name = identity.display_name().to_string();

                                info!(%addr, name = %display_name, "Player joined");

                                // The streamed spawn ends at the radius request.
                                let Some(chunk_radius) = play_stream.chunk_radius() else {
                                    error!(%addr, "Streamed spawn ended without a chunk radius");
                                    return;
                                };

                                // Packets are batched per tick; the network loop flushes.
                                if let Err(e) = play_stream.set_flush_mode(FlushMode::Manual).await
                                {
                                    error!(%addr, "Switching to manual flush failed: {e}");
                                    return;
                                }

                                // Create bounded outbound channel to prevent memory explosion.
                                // Bound to ~50MB worth of packets (assuming average 50KB per packet = 1024 packets).
                                // This prevents memory explosion while allowing reasonable buffering.
                                const OUTBOUND_CHANNEL_CAPACITY: usize = 1024;
                                let (outbound_tx, outbound_rx) =
                                    mpsc::channel(OUTBOUND_CHANNEL_CAPACITY);
                                let (inbound_tx, inbound_rx) = session_inbound();

                                // Send joined event
                                if state
                                    .event_tx
                                    .send(NetworkEvent::Joined {
                                        session_id,
                                        display_name: display_name.clone(),
                                        xuid: identity.xuid().map(str::to_owned),
                                        uuid: Some(identity.uuid().to_string()),
                                        runtime_id: session_id as i64,
                                        dimension,
                                        initial_position: spawn_to_dvec3(&initial_position),
                                        saved_data: saved_data.map(Box::new),
                                        enchanting_seed,
                                        roster_entry: Some(Box::new(roster_entry)),
                                        chunk_radius,
                                        outbound_tx: outbound_tx.clone(),
                                        inbound_rx,
                                        send_queue: play_stream.send_queue_probe(),
                                    })
                                    .await
                                    .is_err()
                                {
                                    return; // Server shutting down
                                }
                                // The game loop frees the place and the
                                // account when the session's Disconnected
                                // arrives.
                                reservation.keep();
                                lease.keep();

                                let event_tx = state.event_tx.clone();
                                let traffic = state.traffic.clone();
                                drop(state);
                                run_network_loop(
                                    play_stream,
                                    session_id,
                                    event_tx,
                                    inbound_tx,
                                    budget,
                                    outbound_rx,
                                    tick_rx,
                                    Some(permit),
                                    traffic,
                                )
                                .await;
                            }
                            Err(e) => {
                                error!(%addr, "Handshake failed: {:?}", e);
                            }
                        }
                    });
                }
                Err(JolyneError::ConnectionClosed) => {
                    error!("A listener has shut down");
                    return;
                }
                Err(e) => {
                    error!("Accept failed: {:?}", e);
                }
            }
        }
    })
}

#[cfg(test)]
#[path = "listeners/joins.rs"]
mod joins;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{StorageProvider, WorldConfig};

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("unastar-{name}-{}", uuid::Uuid::new_v4()))
    }

    /// A held world database is an error, not a server running with
    /// persistence off. This holds it from the same process at the same path,
    /// which LevelDB's in-process lock table refuses on every platform (a
    /// different spelling of the path would get past it on Linux).
    /// `tests/startup_storage.rs` covers the failure through `UnastarServer::new`.
    #[test]
    fn a_locked_world_leveldb_fails_to_open() {
        let path = temp_path("locked-world");
        let world = WorldConfig::default();
        let first = open_world_provider(&path, &world).expect("first open");
        assert!(open_world_provider(&path, &world).is_err());
        drop(first);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn an_unopenable_world_blazedb_fails_to_open() {
        // A regular file where the database directory should be.
        let path = temp_path("file-not-dir");
        std::fs::write(&path, b"not a database").unwrap();
        let world = WorldConfig {
            storage_provider: StorageProvider::BlazeDb,
            ..WorldConfig::default()
        };
        assert!(open_world_provider(&path, &world).is_err());
        let _ = std::fs::remove_file(&path);
    }

    use crate::storage::{PlayerData, StoredItemStack};
    use jolyne::valentine::{DisconnectPacketMessagesUnion, McpePacketData};

    /// A saved item that cannot be one refuses the join with a `Disconnect`
    /// instead of spawning a player with a silently emptied inventory.
    #[test]
    fn join_with_broken_saved_items_is_rejected() {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let _guard = runtime.enter();
                let mut server = GameServer::with_config(crate::ServerConfig {
                    world: crate::world::WorldConfig::void_spawn_platform(1),
                    ..Default::default()
                });
                let uuid = uuid::Uuid::from_u128(77).to_string();
                let join = |session_id, damage: i16| {
                    let (tx, rx) = mpsc::channel(256);
                    let mut saved = PlayerData {
                        uuid: uuid.clone(),
                        ..PlayerData::default()
                    };
                    saved.inventory = vec![StoredItemStack {
                        item_id: "minecraft:stone".into(),
                        count: 1,
                        damage,
                        ..StoredItemStack::default()
                    }];
                    let data = PlayerSpawnData {
                        session_id,
                        display_name: "restored".into(),
                        xuid: None,
                        uuid: Some(uuid.clone()),
                        runtime_id: session_id as i64,
                        position: glam::DVec3::new(0.5, 17.0, 0.5),
                        saved_data: Some(saved),
                        outbound_tx: tx,
                        chunk_radius: 0,
                    };
                    (data, rx)
                };

                let (data, mut rx) = join(1, -1);
                // The connection task reserved the place before StartGame.
                let roster = server
                    .ecs
                    .world()
                    .resource::<crate::server::game::roster::OnlineRoster>()
                    .clone();
                roster.reserve(1).keep();
                assert!(spawn_or_reject(&mut server, None, data).is_none());
                assert!(roster.is_empty(), "a refused player no longer counts");
                assert!(
                    server
                        .ecs
                        .world()
                        .resource::<crate::OnlinePlayers>()
                        .get(1)
                        .is_none()
                );
                let packets: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
                let [packet] = packets.as_slice() else {
                    panic!("expected only a Disconnect, got {packets:?}");
                };
                let McpePacketData::DisconnectPacket(disconnect) = &packet.data else {
                    panic!("expected a Disconnect, got {packet:?}");
                };
                let DisconnectPacketMessagesUnion::DisconnectPacketMessages(messages) =
                    &disconnect.messages
                else {
                    panic!("Disconnect without a message: {disconnect:?}");
                };
                assert_eq!(messages.message, UNRESTORABLE_PLAYER_MESSAGE);

                let (data, _rx) = join(2, 0);
                assert!(spawn_or_reject(&mut server, None, data).is_some());

                // A closed server takes nobody.
                server
                    .ecs
                    .world_mut()
                    .resource_mut::<crate::server::game::types::ServerConfigResource>()
                    .0
                    .house
                    .allow_player_joining = false;
                let (data, mut rx) = join(3, 0);
                assert!(spawn_or_reject(&mut server, None, data).is_none());
                let answer = rx.try_recv().expect("told why");
                let McpePacketData::DisconnectPacket(told) = &answer.data else {
                    panic!("expected a Disconnect, got {answer:?}");
                };
                assert_eq!(
                    told.reason,
                    jolyne::valentine::EnumsConnectionDisconnectFailReason::NotAllowed
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

/// The tick loop's handling of joins, packets and leaves, driven through
/// [`network_tick`] exactly as `run()` drives it.
#[cfg(test)]
pub(super) mod network_tick_tests {
    use super::*;
    use crate::network::InboundPacket;
    use crate::network::inbound::{InboundSender, SessionBudget, admit, session_inbound};
    use crate::server::game::roster::OnlineRoster;
    use crate::storage::{PlayerData, PlayerProvider, StorageResult};
    use bytes::BytesMut;
    use jolyne::valentine::types::Vec3;
    use jolyne::valentine::{
        BorrowedMcpePacket, McpePacket, McpePacketArgs, PlayerAuthInputPacket,
    };
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};

    const SESSION: u64 = 5;
    const START_X: f64 = 0.5;

    /// Player records kept in memory.
    #[derive(Default)]
    struct MemoryPlayers(parking_lot::Mutex<HashMap<uuid::Uuid, PlayerData>>);

    #[async_trait::async_trait]
    impl PlayerProvider for MemoryPlayers {
        async fn load(&self, uuid: uuid::Uuid) -> StorageResult<Option<PlayerData>> {
            Ok(self.0.lock().get(&uuid).cloned())
        }
        async fn save(&self, uuid: uuid::Uuid, data: &PlayerData) -> StorageResult<()> {
            self.0.lock().insert(uuid, data.clone());
            Ok(())
        }
        async fn close(&self) -> StorageResult<()> {
            Ok(())
        }
    }

    /// A packet as the network task hands it over: encoded, then decoded borrowed.
    fn inbound(packet: impl Into<McpePacket>) -> InboundPacket {
        let packet: McpePacket = packet.into();
        let mut buf = BytesMut::new();
        packet.data.encode_inner(&mut buf, 0, 0).unwrap();
        let borrowed = BorrowedMcpePacket::decode_inner(&mut buf.freeze()).unwrap();
        (McpePacketArgs, Box::new(borrowed))
    }

    /// One `PlayerAuthInput` turning the player to `yaw` where it stands (a
    /// count of the inputs applied that the movement rules leave alone).
    fn turn_to(yaw: f32) -> InboundPacket {
        inbound(PlayerAuthInputPacket {
            position: Vec3 {
                x: START_X as f32,
                y: 17.0,
                z: 0.5,
            },
            player_rotation: jolyne::valentine::types::Vec2 { x: 0.0, y: yaw },
            ..Default::default()
        })
    }

    struct Harness {
        server: GameServer,
        players: Arc<MemoryPlayers>,
        events: mpsc::Sender<NetworkEvent>,
        event_rx: mpsc::Receiver<NetworkEvent>,
        inbound: InboundQueues,
        packets: InboundSender,
        budget: SessionBudget,
        /// Keeps the session's outbound queue open.
        _outbound: mpsc::Receiver<McpePacket>,
    }

    fn uuid() -> uuid::Uuid {
        uuid::Uuid::from_u128(u128::from(SESSION))
    }

    /// A server with in-memory player storage and one session's `Joined` queued.
    fn harness() -> Harness {
        let mut server = GameServer::with_config(crate::ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..Default::default()
        });
        let players = Arc::new(MemoryPlayers::default());
        server
            .ecs
            .world_mut()
            .insert_resource(crate::server::game::types::PlayerProviderResource(
                players.clone(),
            ));
        let (events, event_rx) = mpsc::channel(16);
        let (outbound_tx, outbound) = mpsc::channel(4096);
        let (packets, inbound_rx) = session_inbound();
        events
            .try_send(NetworkEvent::Joined {
                session_id: SESSION,
                display_name: "leaver".into(),
                xuid: None,
                uuid: Some(uuid().to_string()),
                runtime_id: SESSION as i64,
                dimension: crate::dimension::Dimension::Overworld,
                initial_position: glam::DVec3::new(START_X, 17.0, 0.5),
                saved_data: None,
                enchanting_seed: 7,
                roster_entry: None,
                chunk_radius: 0,
                outbound_tx,
                inbound_rx,
                send_queue: None,
            })
            .unwrap();
        Harness {
            server,
            players,
            events,
            event_rx,
            inbound: InboundQueues::default(),
            packets,
            budget: InboundBudget::default().session(),
            _outbound: outbound,
        }
    }

    impl Harness {
        /// The network task queues a packet.
        async fn send(&self, packet: InboundPacket) {
            self.frame(packet, true).await;
        }

        /// Queues a turn at a specified position in a wire batch.
        async fn frame(&self, packet: InboundPacket, batch_end: bool) {
            admit(self.packets.clone(), self.budget.clone(), 1, batch_end)
                .await
                .expect("the tick loop holds the queue")
                .queue(packet);
        }

        async fn tick(&mut self) -> usize {
            network_tick(
                &mut self.server,
                &mut self.event_rx,
                &mut self.inbound,
                |server| {
                    server.tick();
                    server.travel();
                },
            )
            .await
        }

        /// The network task ends: its queue closes, then `Disconnected` follows.
        fn leave(&mut self) {
            self.leave_place(None);
        }

        /// [`Self::leave`], handing over the connection's place.
        fn leave_place(&mut self, place: Option<tokio::sync::OwnedSemaphorePermit>) {
            let (closed, _) = session_inbound();
            drop(std::mem::replace(&mut self.packets, closed));
            self.events
                .try_send(NetworkEvent::Disconnected {
                    session_id: SESSION,
                    place,
                })
                .unwrap();
        }

        fn saved_yaw(&self) -> Option<f32> {
            self.players
                .0
                .lock()
                .get(&uuid())
                .map(|data| data.rotation[0])
        }

        fn joined(&self) -> bool {
            self.server
                .ecs
                .world()
                .resource::<crate::OnlinePlayers>()
                .get(SESSION)
                .is_some()
        }
    }

    /// Runs `test` on a current-thread runtime on a thread with a large stack (the
    /// server's join packets need it in debug builds).
    pub(in crate::server) fn on_big_stack<F, Fut>(test: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()>,
    {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(test());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// register -> drain -> close -> save -> despawn: the packets routed in the
    /// leaving tick are applied before the save, and the rest of the queue is dropped
    /// rather than routed past the per-tick budget.
    #[test]
    fn a_leaving_session_is_saved_after_its_budgeted_packets_and_the_rest_are_dropped() {
        on_big_stack(|| async {
            let mut h = harness();
            // The second batch crosses the budget. The third must stay out of the save.
            for step in 1..=301 {
                h.frame(turn_to(step as f32 / 10.0), matches!(step, 200 | 300 | 301))
                    .await;
            }
            h.leave();
            assert_eq!(h.tick().await, 2 + 300);
            assert!(!h.joined(), "the leaver is despawned");
            assert_eq!(h.saved_yaw(), Some(30.0));
            assert!(h.inbound.is_empty());
        });
    }

    /// A player that leaves on its way to another dimension is saved where it is by
    /// then, by the pass after the one that is still writing an older copy. Its account
    /// is free before that, with what it left with.
    #[test]
    fn a_leaver_is_saved_last_and_where_its_journey_brought_it() {
        /// Holds the first save back until it is let go.
        struct Slow {
            gate: Semaphore,
            began: AtomicBool,
            /// The dimension of each saved record.
            saved: parking_lot::Mutex<Vec<i32>>,
        }

        #[async_trait::async_trait]
        impl PlayerProvider for Slow {
            async fn load(&self, _: uuid::Uuid) -> StorageResult<Option<PlayerData>> {
                Ok(None)
            }
            async fn save(&self, _: uuid::Uuid, data: &PlayerData) -> StorageResult<()> {
                if !self.began.swap(true, Ordering::SeqCst) {
                    self.gate.acquire().await.expect("never closed").forget();
                }
                self.saved.lock().push(data.dimension);
                Ok(())
            }
            async fn close(&self) -> StorageResult<()> {
                Ok(())
            }
        }

        async fn tick_until(h: &mut Harness, mut done: impl FnMut(&Harness) -> bool) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !done(h) {
                assert!(std::time::Instant::now() < deadline, "never happened");
                h.tick().await;
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        }

        on_big_stack(|| async {
            // It leaves while the Nether still loads, or once it is there.
            for (arrives, dimension) in [(false, 0), (true, 1)] {
                let mut h = harness();
                let slow = Arc::new(Slow {
                    gate: Semaphore::new(0),
                    began: Default::default(),
                    saved: Default::default(),
                });
                let world = h.server.ecs.world_mut();
                let roster = world.resource::<OnlineRoster>().clone();
                world.insert_resource(crate::server::game::types::PlayerProviderResource(
                    slow.clone(),
                ));
                let every_second = crate::config::AutosaveConfig {
                    interval_seconds: 1,
                    ..Default::default()
                };
                crate::server::autosave::install(world, every_second);
                roster.lease(SESSION, uuid()).expect("free").keep();
                h.tick().await;
                tick_until(&mut h, |_| slow.began.load(Ordering::SeqCst)).await;

                let output = crate::command::execute(
                    h.server.ecs.world_mut(),
                    crate::command::CommandSource::server(),
                    "execute in nether run tp leaver 1.5 17 2.5",
                );
                assert!(output.is_success(), "{output:?}");
                if arrives {
                    tick_until(&mut h, |h| {
                        let online = h.server.ecs.world().resource::<crate::OnlinePlayers>();
                        let player = online.get(SESSION).expect("it is online");
                        player.dimension() == crate::dimension::Dimension::Nether
                    })
                    .await;
                }
                assert!(roster.lease(SESSION + 1, uuid()).is_none(), "it plays");

                h.leave();
                h.tick().await;
                assert!(!h.joined());
                assert!(slow.saved.lock().is_empty(), "the older copy is on its way");
                // The next join reads what it left with, not that copy.
                let lease = roster.lease(SESSION + 1, uuid()).expect("it left");
                let left = lease.left_behind().expect("it is not saved yet");
                assert_eq!(left.dimension, dimension);
                drop(lease);

                slow.gate.add_permits(1);
                tick_until(&mut h, |_| slow.saved.lock().len() == 2).await;
                assert_eq!(*slow.saved.lock(), [0, dimension]);
            }
        });
    }

    /// The account of a leaving player joins again only after its save is written: a
    /// record read before that is the old one, and what the player carries doubles.
    #[test]
    fn a_leavers_account_stays_taken_until_its_save_is_written() {
        /// Asks at every save whether the account could join now.
        struct Asking {
            roster: OnlineRoster,
            free: parking_lot::Mutex<Vec<bool>>,
        }

        #[async_trait::async_trait]
        impl PlayerProvider for Asking {
            async fn load(&self, _: uuid::Uuid) -> StorageResult<Option<PlayerData>> {
                Ok(None)
            }
            async fn save(&self, uuid: uuid::Uuid, _: &PlayerData) -> StorageResult<()> {
                let free = self.roster.lease(u64::MAX, uuid).is_some();
                self.free.lock().push(free);
                Ok(())
            }
            async fn close(&self) -> StorageResult<()> {
                Ok(())
            }
        }

        on_big_stack(|| async {
            let mut h = harness();
            let world = h.server.ecs.world_mut();
            let roster = world.resource::<OnlineRoster>().clone();
            let asking = Arc::new(Asking {
                roster: roster.clone(),
                free: parking_lot::Mutex::default(),
            });
            world.insert_resource(crate::server::game::types::PlayerProviderResource(
                asking.clone(),
            ));
            // The connection task leased the account before it read the record.
            roster.lease(SESSION, uuid()).expect("free").keep();
            h.tick().await;
            assert!(h.joined());
            assert!(roster.lease(SESSION + 1, uuid()).is_none(), "it plays");

            h.leave();
            h.tick().await;
            assert_eq!(*asking.free.lock(), [false]);
            assert!(roster.lease(SESSION + 1, uuid()).is_some(), "it was saved");
        });
    }

    /// While ticks stall, a connection that ended still counts against the player limit:
    /// the tick loop holds what it sent until it has despawned the player.
    #[test]
    fn a_leaving_session_keeps_its_place_until_it_is_despawned() {
        on_big_stack(|| async {
            let mut h = harness();
            let gate = Arc::new(Semaphore::new(1));
            h.send(turn_to(3.0)).await;
            h.leave_place(gate.clone().try_acquire_owned().ok());
            assert_eq!(gate.available_permits(), 0, "no tick has run");

            let during = gate.clone();
            network_tick(
                &mut h.server,
                &mut h.event_rx,
                &mut h.inbound,
                move |server| {
                    server.tick();
                    assert_eq!(during.available_permits(), 0, "the player is not saved yet");
                },
            )
            .await;
            assert!(!h.joined());
            assert_eq!(gate.available_permits(), 1);
        });
    }

    /// A client that says goodbye with its own `Disconnect` is saved like any other
    /// leaver; the packet used to despawn it at once, so the save found no player.
    #[test]
    fn a_client_disconnect_packet_still_saves_the_player() {
        on_big_stack(|| async {
            let mut h = harness();
            h.send(turn_to(3.0)).await;
            h.send(inbound(jolyne::valentine::DisconnectPacket::default()))
                .await;
            h.leave();
            h.tick().await;

            assert!(!h.joined(), "the leaver is despawned");
            assert_eq!(h.saved_yaw(), Some(3.0), "the leaver is saved");
        });
    }
}
