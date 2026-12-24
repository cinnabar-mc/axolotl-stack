//! The autosave in a running server: every test drives [`network_tick`], the
//! tick `UnastarServer::run` runs, and drops the server without a shutdown.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use glam::{DVec3, IVec3};
use parking_lot::Mutex;

use super::*;
use crate::command::{CommandOutput, CommandSource, execute};
use crate::entity::EntityRandom;
use crate::entity::components::HeldSlot;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::network::inbound::session_inbound;
use crate::network::{InboundQueues, NetworkEvent};
use crate::server::game::{blocks, command_container_slots};
use crate::server::runtime::network_tick;
use crate::server::runtime::network_tick_tests::on_big_stack;
use crate::server::{GameServer, ServerConfig};
use crate::storage::level::LevelFiles;
use crate::storage::{
    LevelDBPlayerProvider, LevelDBWorldProvider, PlayerData, PlayerProvider, StorageError,
    StorageResult, StoredActor,
};
use crate::world::ecs::{ChunkLoadConfig, ChunkManagerWorldExt, ChunkPendingUnload};

const SESSION: SessionId = 5;
const DEADLINE: Duration = Duration::from_secs(60);

fn player_uuid() -> Uuid {
    Uuid::from_u128(77)
}

/// Columns kept in memory, with a storage that can stall and refuse.
#[derive(Default)]
struct TestWorld {
    columns: Mutex<HashMap<(i32, i32), ChunkColumn>>,
    /// Writes wait while this is set.
    stalled: AtomicBool,
    /// Writes fail while this is set.
    refusing: AtomicBool,
    started: AtomicUsize,
    writing: Mutex<HashSet<(i32, i32)>>,
    /// Two writes of one column ran at once.
    overlapped: AtomicBool,
}

impl TestWorld {
    fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    fn stall(&self, stalled: bool) {
        self.stalled.store(stalled, Ordering::SeqCst);
    }

    fn refuse(&self, refusing: bool) {
        self.refusing.store(refusing, Ordering::SeqCst);
    }

    /// The stored block at (x, 20, 1).
    fn block(&self, x: i32) -> Option<u32> {
        let columns = self.columns.lock();
        let column = columns.get(&(x.div_euclid(16), 0))?;
        Some(column.chunk.get_block(x.rem_euclid(16) as u8, 20, 1))
    }

    fn actors(&self, pos: (i32, i32)) -> Vec<StoredActor> {
        let columns = self.columns.lock();
        columns
            .get(&pos)
            .map(|column| column.actors.clone())
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl WorldProvider for TestWorld {
    async fn load_column(&self, pos: ChunkPos, _: i32) -> StorageResult<Option<ChunkColumn>> {
        Ok(self.columns.lock().get(&(pos.x, pos.z)).cloned())
    }

    async fn save_column(&self, pos: ChunkPos, _: i32, column: &ChunkColumn) -> StorageResult<()> {
        let key = (pos.x, pos.z);
        self.started.fetch_add(1, Ordering::SeqCst);
        if !self.writing.lock().insert(key) {
            self.overlapped.store(true, Ordering::SeqCst);
        }
        while self.stalled.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let refusing = self.refusing.load(Ordering::SeqCst);
        if !refusing {
            self.columns.lock().insert(key, column.clone());
        }
        self.writing.lock().remove(&key);
        if refusing {
            Err(StorageError::Database("disk full".into()))
        } else {
            Ok(())
        }
    }

    async fn flush(&self) -> StorageResult<()> {
        Ok(())
    }

    async fn close(&self) -> StorageResult<()> {
        Ok(())
    }
}

/// Player records in memory; the save that finds `slow` set lands late.
#[derive(Default)]
struct TestPlayers {
    records: Mutex<HashMap<Uuid, PlayerData>>,
    slow: AtomicBool,
}

const SLOW_SAVE: Duration = Duration::from_millis(100);

#[async_trait::async_trait]
impl PlayerProvider for TestPlayers {
    async fn load(&self, uuid: Uuid) -> StorageResult<Option<PlayerData>> {
        Ok(self.records.lock().get(&uuid).cloned())
    }

    async fn save(&self, uuid: Uuid, data: &PlayerData) -> StorageResult<()> {
        if self.slow.swap(false, Ordering::SeqCst) {
            tokio::time::sleep(SLOW_SAVE).await;
        }
        self.records.lock().insert(uuid, data.clone());
        Ok(())
    }

    async fn close(&self) -> StorageResult<()> {
        Ok(())
    }
}

/// A running server without its sockets.
struct Live {
    server: GameServer,
    events: mpsc::Sender<NetworkEvent>,
    event_rx: mpsc::Receiver<NetworkEvent>,
    inbound: InboundQueues,
    /// Keeps the player's outbound queue open.
    outbound: Vec<mpsc::Receiver<jolyne::valentine::McpePacket>>,
}

impl Live {
    fn new(provider: Arc<dyn WorldProvider>) -> Self {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let world = server.ecs.world_mut();
        world.insert_resource(EntityRandom::seeded(7));
        world.resource_mut::<ChunkManager>().set_provider(provider);
        // Nothing unloads by itself, so only the autosave writes chunks.
        world.resource_mut::<ChunkLoadConfig>().unload_grace_ticks = u32::MAX;
        install(
            world,
            AutosaveConfig {
                interval_seconds: 1,
                ..AutosaveConfig::default()
            },
        );
        let (events, event_rx) = mpsc::channel(16);
        Self {
            server,
            events,
            event_rx,
            inbound: InboundQueues::default(),
            outbound: Vec::new(),
        }
    }

    /// A server with its world, level data and players on disk, opened as
    /// `UnastarServer::new` opens them.
    async fn on_disk(directory: &Path) -> Self {
        let provider = Arc::new(when_released(|| {
            LevelDBWorldProvider::open(directory.join("db"))
        }));
        let players = when_released(|| LevelDBPlayerProvider::open(directory.join("players")));
        let mut live = Self::new(provider.clone());
        let new_world = level_data::new_world(&ServerConfig::default());
        level_data::open(LevelFiles::new(directory), provider, &new_world)
            .await
            .expect("level data opens")
            .apply(live.world())
            .expect("level data applies");
        live.world()
            .insert_resource(PlayerProviderResource(Arc::new(players)));
        live
    }

    fn world(&mut self) -> &mut World {
        self.server.ecs.world_mut()
    }

    fn autosave(&mut self) -> Mut<'_, Autosave> {
        self.world().resource_mut::<Autosave>()
    }

    fn load_chunk(&mut self, x: i32, z: i32) -> Entity {
        self.world().get_or_create_chunk(x, z).expect("chunk loads")
    }

    fn is_dirty(&mut self, chunk: Entity) -> bool {
        self.world()
            .get::<ChunkStateFlags>(chunk)
            .expect("chunk in the world")
            .is_dirty()
    }

    fn console(&mut self, line: &str) -> CommandOutput {
        execute(self.world(), CommandSource::server(), line)
    }

    /// Runs a console command that must work.
    fn run(&mut self, line: &str) {
        assert!(self.console(line).is_success(), "{line}");
    }

    /// Sets the block at (x, 20, 1).
    fn set_block(&mut self, x: i32, name: &str) {
        self.run(&format!("setblock {x} 20 1 {name}"));
    }

    /// The block at (x, 20, 1).
    fn block(&mut self, x: i32) -> u32 {
        blocks::block_at(self.world(), (x, 20, 1)).expect("loaded chunk")
    }

    async fn tick(&mut self) {
        network_tick(
            &mut self.server,
            &mut self.event_rx,
            &mut self.inbound,
            true,
            GameServer::tick,
        )
        .await;
    }

    /// Ticks until `done`, leaving the background writes time to run.
    async fn tick_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(started.elapsed() < DEADLINE, "never happened: {what}");
            self.tick().await;
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Starts a pass on the next tick instead of after the interval.
    async fn begin_pass(&mut self) {
        assert!(self.autosave().pass.is_none(), "a pass is running");
        self.autosave().wait = Some(0);
        self.tick().await;
    }

    async fn finish_pass(&mut self) {
        self.tick_until("the pass ends", |live| live.autosave().pass.is_none())
            .await;
    }

    async fn pass(&mut self) {
        self.begin_pass().await;
        self.finish_pass().await;
    }

    async fn join(&mut self) -> Entity {
        let (outbound_tx, outbound) = mpsc::channel(4096);
        let (_, inbound_rx) = session_inbound();
        self.outbound.push(outbound);
        self.events
            .try_send(NetworkEvent::Joined {
                session_id: SESSION,
                display_name: "builder".into(),
                xuid: None,
                uuid: Some(player_uuid().to_string()),
                runtime_id: SESSION as i64,
                initial_position: DVec3::new(0.5, 17.7, 0.5),
                saved_data: None,
                client_data: None,
                chunk_radius: 0,
                outbound_tx,
                inbound_rx,
                send_queue: None,
            })
            .unwrap();
        self.tick().await;
        self.world()
            .resource::<SessionEntityMap>()
            .get(SESSION)
            .expect("the player joined")
    }

    fn spawn_cow(&mut self) -> Entity {
        let at = DVec3::new(8.5, 16.0, 8.5);
        spawn_mob(self.world(), "minecraft:cow", at, 0.0, SpawnCause::Spawned).unwrap()
    }
}

/// Opens a database whose previous owner was dropped: its last background
/// job may hold it a moment longer.
fn when_released<T>(open: impl Fn() -> StorageResult<T>) -> T {
    let started = Instant::now();
    loop {
        match open() {
            Ok(opened) => return opened,
            Err(error) if started.elapsed() >= DEADLINE => panic!("{error}"),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// Nothing but the autosave runs between the edits and the crash.
#[test]
fn a_crash_after_an_autosave_loses_nothing_saved_by_it() {
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let mut live = Live::on_disk(directory.path()).await;
        live.load_chunk(0, 0);
        let player = live.join().await;
        live.world().get_mut::<HeldSlot>(player).unwrap().0 = 6;
        live.set_block(1, "diamond_block");
        live.set_block(2, "chest");
        live.run("replaceitem block 2 20 1 slot.container 4 diamond 3");
        live.run("gamerule keepinventory true");
        let placed = live.block(1);
        // The interval starts the pass.
        live.tick_until("a pass starts", |live| live.autosave().pass.is_some())
            .await;
        live.finish_pass().await;
        drop(live);

        let mut live = Live::on_disk(directory.path()).await;
        live.load_chunk(0, 0);
        assert_eq!(live.block(1), placed);
        let slots = command_container_slots(live.world(), IVec3::new(2, 20, 1)).expect("a chest");
        assert_eq!(
            (slots[4].item_id(), slots[4].count),
            ("minecraft:diamond", 3)
        );
        let rules = live.world().resource::<crate::world::rules::GameRules>();
        assert_eq!(
            rules
                .iter()
                .find(|(rule, _)| rule.name.eq_ignore_ascii_case("keepinventory"))
                .map(|(_, value)| value),
            Some(unastar_data::game_rules::GameRuleValue::Bool(true))
        );
        let players = live.world().resource::<PlayerProviderResource>().0.clone();
        let saved = players.load(player_uuid()).await.unwrap().expect("saved");
        assert_eq!(saved.held_slot, 6);
    });
}

#[test]
fn an_edit_during_a_save_is_written_by_the_next_pass() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunk = live.load_chunk(0, 0);
        live.pass().await;
        let air = live.block(2);

        live.set_block(1, "diamond_block");
        store.stall(true);
        let started = store.started() + 1;
        live.begin_pass().await;
        live.tick_until("the write starts", |_| store.started() == started)
            .await;
        live.set_block(2, "gold_block");
        for _ in 0..40 {
            live.tick().await;
        }
        assert_eq!(store.started(), started, "one write of the chunk at a time");
        store.stall(false);
        live.finish_pass().await;
        assert_eq!(store.block(1), Some(live.block(1)));
        assert_eq!(store.block(2), Some(air), "copied before the edit");
        assert!(live.is_dirty(chunk), "the edit is still to be saved");

        live.pass().await;
        assert_eq!(store.block(2), Some(live.block(2)));
        assert_ne!(live.block(2), air);
        assert!(!live.is_dirty(chunk));
        assert!(!store.overlapped.load(Ordering::SeqCst));
    });
}

/// Were it to unload during the write, a failed write would find no chunk to
/// mark unsaved, and the unload's own write could land first.
#[test]
fn a_chunk_being_saved_unloads_only_after_the_write() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunk = live.load_chunk(0, 0);
        live.pass().await;
        live.set_block(1, "diamond_block");
        let placed = live.block(1);
        store.stall(true);
        store.refuse(true);
        live.begin_pass().await;
        live.world()
            .get_mut::<ChunkPendingUnload>(chunk)
            .expect("a chunk nobody sees waits to unload")
            .ticks_remaining = 1;
        for _ in 0..20 {
            live.tick().await;
        }
        assert!(live.world().get::<SaveInFlight>(chunk).is_some());
        store.stall(false);
        live.tick_until("the write fails", |live| {
            live.world().get::<SaveInFlight>(chunk).is_none()
        })
        .await;
        assert!(live.is_dirty(chunk), "a failed write leaves it unsaved");

        store.refuse(false);
        live.tick_until("the chunk unloads", |live| {
            live.world().get_entity(chunk).is_err()
        })
        .await;
        live.tick_until("the unload writes it", |_| store.block(1) == Some(placed))
            .await;
        assert!(!store.overlapped.load(Ordering::SeqCst));
    });
}

#[test]
fn a_hold_saves_what_changed_then_blocks_writes_until_the_resume() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.load_chunk(0, 0);
        live.set_block(1, "diamond_block");
        live.run("save hold");
        assert!(!live.console("save hold").is_success(), "already held");
        assert!(!live.console("save query").is_success(), "not saved yet");
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        assert_eq!(store.block(1), Some(live.block(1)));

        live.set_block(2, "gold_block");
        let started = store.started();
        // Five intervals.
        for _ in 0..100 {
            live.tick().await;
        }
        assert_eq!(store.started(), started, "nothing is written while held");
        live.run("save resume");
        assert!(!live.console("save resume").is_success(), "not held");
        live.tick_until("the resume writes the change", |live| {
            store.block(2) == Some(live.block(2))
        })
        .await;
    });
}

#[test]
fn without_an_interval_only_a_hold_and_a_resume_save() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        install(
            live.world(),
            AutosaveConfig {
                interval_seconds: 0,
                ..AutosaveConfig::default()
            },
        );
        live.load_chunk(0, 0);
        for _ in 0..100 {
            live.tick().await;
        }
        assert_eq!(store.started(), 0);
        live.run("save hold");
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        live.set_block(1, "diamond_block");
        live.run("save resume");
        live.tick_until("the resume writes the change", |live| {
            store.block(1) == Some(live.block(1))
        })
        .await;
        live.finish_pass().await;
        live.set_block(1, "gold_block");
        let started = store.started();
        for _ in 0..100 {
            live.tick().await;
        }
        assert_eq!(store.started(), started);
    });
}

/// A hold during a pass waits for a pass of its own: the running one may have
/// copied a chunk before its last change.
#[test]
fn a_hold_covers_a_change_the_running_pass_missed() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.load_chunk(0, 0);
        store.stall(true);
        live.begin_pass().await;
        live.set_block(1, "diamond_block");
        live.run("save hold");
        live.tick().await;
        store.stall(false);
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        assert_eq!(store.block(1), Some(live.block(1)));
    });
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn lines_with(&self, text: &str) -> usize {
        String::from_utf8_lossy(&self.0.lock())
            .lines()
            .filter(|line| line.contains(text))
            .count()
    }
}

#[test]
fn a_failed_write_is_logged_once_kept_and_retried() {
    on_big_stack(|| async {
        let log = Log::default();
        let writer = log.clone();
        let _logging = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .with_writer(move || writer.clone())
                .finish(),
        );
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunks = [live.load_chunk(0, 0), live.load_chunk(1, 0)];
        live.pass().await;
        let stored = store.block(1);

        store.refuse(true);
        live.set_block(1, "diamond_block");
        live.set_block(17, "gold_block");
        for _ in 0..3 {
            live.pass().await;
            assert!(chunks.iter().all(|&chunk| live.is_dirty(chunk)));
            assert_eq!(store.block(1), stored, "storage keeps what it had");
        }
        assert_eq!(log.lines_with("disk full"), 1, "one line for one cause");
        live.run("save hold");
        for _ in 0..40 {
            live.tick().await;
        }
        assert!(
            !live.console("save query").is_success(),
            "files missing a change are not ready"
        );
        live.run("save resume");
        live.finish_pass().await;

        store.refuse(false);
        live.pass().await;
        assert_eq!(store.block(1), Some(live.block(1)));
        assert_eq!(store.block(17), Some(live.block(17)));
        assert!(!chunks.iter().any(|&chunk| live.is_dirty(chunk)));
        assert_eq!(log.lines_with("disk full"), 1);
        assert_eq!(log.lines_with("Autosave works again"), 1);
    });
}

#[test]
fn a_tick_copies_no_more_than_the_budget() {
    on_big_stack(|| async {
        const PER_TICK: usize = 3;
        const CHUNKS: i32 = 40;
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        install(
            live.world(),
            AutosaveConfig {
                interval_seconds: 1,
                saves_per_tick: PER_TICK as u32,
            },
        );
        for x in 0..CHUNKS {
            live.load_chunk(x, 5);
        }
        // No write ends, so the writes in flight count the copies made.
        store.stall(true);
        live.autosave().wait = Some(0);
        let mut copied = 0;
        for _ in 0..30 {
            live.tick().await;
            let now = live.autosave().writes;
            assert!(now - copied <= PER_TICK, "{} in one tick", now - copied);
            copied = now;
        }
        assert_eq!(copied, MAX_WRITES_IN_FLIGHT, "slow storage holds it back");
        store.stall(false);
        live.finish_pass().await;
        assert_eq!(store.started(), CHUNKS as usize, "each chunk once");
    });
}

/// The autosave's older copy of a leaving player must not land after the save
/// made when it leaves.
#[test]
fn a_leaving_players_last_state_is_what_storage_keeps() {
    on_big_stack(|| async {
        let players = Arc::new(TestPlayers::default());
        let mut live = Live::new(Arc::new(TestWorld::default()));
        live.world()
            .insert_resource(PlayerProviderResource(players.clone()));
        let player = live.join().await;
        players.slow.store(true, Ordering::SeqCst);
        live.begin_pass().await;
        assert!(live.autosave().players.contains(&player_uuid()));

        live.world().get_mut::<HeldSlot>(player).unwrap().0 = 5;
        live.events
            .try_send(NetworkEvent::Disconnected {
                session_id: SESSION,
            })
            .unwrap();
        live.tick().await;
        std::thread::sleep(SLOW_SAVE * 3);
        let records = players.records.lock();
        assert_eq!(records[&player_uuid()].held_slot, 5);
    });
}

/// A chunk saved without a mob that just left it is followed at once by the
/// chunk the mob is in.
#[test]
fn a_mob_that_crossed_a_border_is_saved_where_it_went_next() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let [from, other, to] = [(0, 0), (0, 1), (1, 0)].map(|(x, z)| live.load_chunk(x, z));
        let cow = live.spawn_cow();
        live.pass().await;
        assert_eq!(store.actors((0, 0)).len(), 1);

        // The pass wrote `to` before the cow walked into it.
        live.world().get_mut::<Position>(cow).unwrap().0.x += 16.0;
        live.set_block(1, "diamond_block");
        let mut autosave = live.autosave();
        autosave.saves_per_tick = 1;
        autosave.pass = Some(Pass {
            queue: VecDeque::from([Item::Chunk(from), Item::Chunk(other)]),
            stage: Stage::PlayersAndChunks,
            hold: false,
            saved: 0,
            failed: 0,
        });
        live.tick().await;
        let next = live
            .autosave()
            .pass
            .as_ref()
            .unwrap()
            .queue
            .front()
            .copied();
        assert_eq!(next, Some(Item::Chunk(to)));
        live.finish_pass().await;
        assert!(store.actors((0, 0)).is_empty());
        assert_eq!(store.actors((1, 0)).len(), 1);
    });
}

#[test]
fn a_chunk_whose_mobs_stood_still_is_not_written_again() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.load_chunk(0, 0);
        let cow = live.spawn_cow();
        // Only the autosave runs, so the cow does not move.
        for expected in [1, 1, 2] {
            if expected == 2 {
                live.world().get_mut::<Position>(cow).unwrap().0.x += 0.5;
            }
            only_autosave(live.world());
            assert_eq!(store.started(), expected);
        }
    });
}

/// Runs a pass without ticking the game.
fn only_autosave(world: &mut World) {
    world.resource_mut::<Autosave>().wait = Some(0);
    let started = Instant::now();
    loop {
        tick(world);
        if world.resource::<Autosave>().pass.is_none() {
            return;
        }
        assert!(started.elapsed() < DEADLINE, "the pass never ends");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A chunk's stored mobs come into the world a little after the chunk. Until
/// then a save would take them for dead and delete their records.
#[test]
fn stored_mobs_waiting_to_be_restored_are_not_deleted() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunk = live.load_chunk(0, 0);
        let cow = live.spawn_cow();
        only_autosave(live.world());
        let stored = store.actors((0, 0));
        assert_eq!(stored.len(), 1);

        live.world().despawn(cow);
        live.world()
            .entity_mut(chunk)
            .insert(PendingActorRestore(stored.clone()));
        only_autosave(live.world());
        assert_eq!(store.actors((0, 0)), stored);

        // The save at shutdown brings them into the world first.
        before_final_save(live.world()).await;
        live.server.save_all_chunks().await;
        let ids = |actors: Vec<StoredActor>| -> Vec<i64> {
            actors.iter().map(|actor| actor.unique_id).collect()
        };
        assert_eq!(ids(store.actors((0, 0))), ids(stored));
    });
}

/// Water put into a block's liquid layer changes the chunk without a block
/// change.
#[test]
fn water_put_into_a_block_is_saved() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.load_chunk(0, 0);
        live.set_block(1, "oak_fence");
        live.pass().await;
        let water = *crate::world::chunk::blocks::WATER;
        blocks::store_layer(live.world(), IVec3::new(1, 20, 1), water).expect("loaded chunk");
        only_autosave(live.world());
        let columns = store.columns.lock();
        assert_eq!(columns[&(0, 0)].chunk.get_block_layer(1, 20, 1, 1), water);
    });
}
