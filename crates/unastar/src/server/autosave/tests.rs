//! The autosave in a running server: every test drives [`network_tick`], the
//! tick `UnastarServer::run` runs, and drops the server without a shutdown.

mod leave;
mod loose;
mod old_worlds;
mod restarts;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use glam::{DVec3, IVec3};
use parking_lot::Mutex;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use tokio::sync::oneshot;
use zuri_nbt::NBTTag;

use super::*;
use crate::command::{CommandOutput, CommandSource, execute};
use crate::dimension::OnlinePlayers;
use crate::entity::EntityRandom;
use crate::entity::components::{HeldSlot, Tags};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::leash::knot;
use crate::entity::mob::npc::Npc;
use crate::entity::mob::persistence::unload_mob;
use crate::entity::mob::raid;
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::network::inbound::session_inbound;
use crate::network::{InboundQueues, NetworkEvent, SessionId};
use crate::registry::BlockRegistry;
use crate::server::game::maps::Maps;
use crate::server::game::maps::data::MapData;
use crate::server::game::types::PlayerProviderResource;
use crate::server::game::{blocks, command_container_slots};
use crate::server::runtime::network_tick;
use crate::server::runtime::network_tick_tests::on_big_stack;
use crate::server::{GameServer, ServerConfig};
use crate::storage::level::LevelFiles;
use crate::storage::maps::MapStore;
use crate::storage::{
    BlazeDBProvider, LevelDBPlayerProvider, LevelDBWorldProvider, PlayerData, PlayerProvider,
    StorageError, StorageResult, StoredActor,
};
use crate::world::Chunk;
use crate::world::ecs::streaming::LoadState;
use crate::world::ecs::systems::process_chunk_unloads;
use crate::world::ecs::{
    ChunkLoadConfig, ChunkManagerWorldExt, ChunkPendingUnload, PendingActorRestore, by_itself,
    restore_held_columns,
};

const SESSION: SessionId = 5;
const DEADLINE: Duration = Duration::from_secs(60);

fn player_uuid() -> Uuid {
    Uuid::from_u128(77)
}

/// What [`TestWorld`] keeps, as the LevelDB provider lays it out: a chunk
/// lists the ids of its actors, and an actor has one record however many
/// chunks list it.
#[derive(Default)]
struct Stored {
    chunks: HashMap<(i32, i32), (Chunk, Vec<i64>)>,
    records: HashMap<i64, Vec<u8>>,
}

impl Stored {
    /// The actors `pos` lists that have a record.
    fn actors(&self, pos: (i32, i32)) -> Vec<StoredActor> {
        let ids = self.chunks.get(&pos).map(|(_, ids)| ids.as_slice());
        ids.unwrap_or_default()
            .iter()
            .filter_map(|&unique_id| {
                let nbt = self.records.get(&unique_id)?.clone();
                Some(StoredActor { unique_id, nbt })
            })
            .collect()
    }
}

/// A column whose write waits, and what tells it whether it lands. Dropping
/// that is the end of the server: the write never lands.
type GatedWrite = ((i32, i32), oneshot::Sender<bool>);

/// Columns kept in memory, with a storage that can stall and refuse.
#[derive(Default)]
struct TestWorld {
    stored: Mutex<Stored>,
    /// Writes wait while this is set.
    stalled: AtomicBool,
    /// Writes fail while this is set.
    refusing: AtomicBool,
    /// Writes wait in `gate` while this is set, and are ended one by one.
    gated: AtomicBool,
    gate: Mutex<Vec<GatedWrite>>,
    /// How many more writes land before the server is killed.
    lands_before_kill: Mutex<Option<usize>>,
    /// The server asked for the files to be left alone, and how often it did.
    held: AtomicBool,
    holds: AtomicUsize,
    started: AtomicUsize,
    writing: Mutex<HashSet<(i32, i32)>>,
    /// Two writes of one column ran at once.
    overlapped: AtomicBool,
    /// Whether each write was told that storage has the ground.
    told_stored: Mutex<Vec<bool>>,
    /// One was told so of ground that is not as it is stored.
    misled: AtomicBool,
}

impl Drop for TestWorld {
    fn drop(&mut self) {
        let misled = self.misled.load(Ordering::SeqCst);
        assert!(
            !misled || std::thread::panicking(),
            "changed ground was not written"
        );
    }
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
        let stored = self.stored.lock();
        let (chunk, _) = stored.chunks.get(&(x.div_euclid(16), 0))?;
        Some(chunk.get_block(x.rem_euclid(16) as u8, 20, 1))
    }

    fn actors(&self, pos: (i32, i32)) -> Vec<StoredActor> {
        self.stored.lock().actors(pos)
    }
}

#[async_trait::async_trait]
impl WorldProvider for TestWorld {
    async fn load_column(&self, pos: ChunkPos, _: i32) -> StorageResult<Option<ChunkColumn>> {
        let key = (pos.x, pos.z);
        let stored = self.stored.lock();
        Ok(stored.chunks.get(&key).map(|(chunk, _)| ChunkColumn {
            actors: stored.actors(key),
            ..ChunkColumn::new(chunk.clone())
        }))
    }

    async fn save_column(&self, pos: ChunkPos, _: i32, column: &ChunkColumn) -> StorageResult<()> {
        let key = (pos.x, pos.z);
        self.started.fetch_add(1, Ordering::SeqCst);
        if !self.writing.lock().insert(key) {
            self.overlapped.store(true, Ordering::SeqCst);
        }
        let refusing = if self.gated.load(Ordering::SeqCst) {
            let (open, opened) = oneshot::channel();
            self.gate.lock().push((key, open));
            !opened.await.unwrap_or(false)
        } else {
            while self.stalled.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            self.refusing.load(Ordering::SeqCst)
        };
        let killed = match self.lands_before_kill.lock().as_mut() {
            Some(0) => true,
            Some(left) => {
                *left -= 1;
                false
            }
            None => false,
        };
        let refusing = refusing || killed;
        self.told_stored.lock().push(column.terrain_stored);
        if !refusing {
            let mut stored = self.stored.lock();
            let ground = |chunk: &Chunk| {
                (
                    chunk.stored_sections().collect::<Vec<_>>(),
                    chunk.encode_biomes_disk(),
                )
            };
            if column.terrain_stored
                && stored
                    .chunks
                    .get(&key)
                    .is_none_or(|(old, _)| ground(old) != ground(&column.chunk))
            {
                self.misled.store(true, Ordering::SeqCst);
            }
            for id in &column.removed_actors {
                stored.records.remove(id);
            }
            for actor in &column.actors {
                stored.records.insert(actor.unique_id, actor.nbt.clone());
            }
            let ids = column.actors.iter().map(|actor| actor.unique_id).collect();
            stored.chunks.insert(key, (column.chunk.clone(), ids));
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

    /// Stalls and fails as writes do. A failed one may have had its effect.
    async fn hold_files(&self) -> StorageResult<()> {
        while self.stalled.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        self.held.store(true, Ordering::SeqCst);
        self.holds.fetch_add(1, Ordering::SeqCst);
        if self.refusing.load(Ordering::SeqCst) {
            Err(StorageError::Database("disk full".into()))
        } else {
            Ok(())
        }
    }

    async fn release_files(&self) -> StorageResult<()> {
        self.held.store(false, Ordering::SeqCst);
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
    /// Saves fail while this is set.
    refusing: AtomicBool,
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
        if self.refusing.load(Ordering::SeqCst) {
            return Err(StorageError::Database("disk full".into()));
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

    /// Marks the chunk as changed since it was last saved.
    fn touch(&mut self, chunk: Entity) {
        self.world()
            .get_mut::<ChunkStateFlags>(chunk)
            .expect("chunk in the world")
            .mark_dirty();
    }

    /// Sets the block at (x, 20, 1) as if it had grown there.
    fn grow(&mut self, x: i32, name: &str) {
        let state = BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .expect("a vanilla block");
        by_itself(self.world(), |world| {
            blocks::set_block(world, IVec3::new(x, 20, 1), state, false);
        });
    }

    /// Lets the chunk's grace period run out.
    fn expire(&mut self, chunk: Entity) {
        self.world()
            .entity_mut(chunk)
            .insert(ChunkPendingUnload::new(1));
    }

    /// Unloads the chunk without ticking the game.
    fn unload(&mut self, chunk: Entity) {
        self.expire(chunk);
        let started = Instant::now();
        while self.world().get_entity(chunk).is_ok() {
            assert!(started.elapsed() < DEADLINE, "the chunk never unloads");
            process_chunk_unloads(self.world());
        }
    }

    /// Moves the mob to the middle of the chunk `to`.
    fn walk(&mut self, mob: Entity, to: (i32, i32)) {
        self.world().get_mut::<Position>(mob).unwrap().0 = middle(to);
    }

    fn mobs(&mut self) -> Vec<Entity> {
        let mut mobs = self.world().query_filtered::<Entity, With<MobKind>>();
        mobs.iter(self.world()).collect()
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
            // BlazeDB writes in a task of this runtime.
            tokio::task::yield_now().await;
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

    /// Waits for a pass that starts after now, and for its end.
    async fn next_pass(&mut self) {
        self.finish_pass().await;
        self.tick_until("a pass starts", |live| live.autosave().pass.is_some())
            .await;
        self.finish_pass().await;
    }

    /// The network task has let the player in.
    fn queue_join(&mut self) {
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
                dimension: Dimension::Overworld,
                initial_position: DVec3::new(0.5, 17.7, 0.5),
                saved_data: None,
                enchanting_seed: 7,
                roster_entry: None,
                chunk_radius: 0,
                outbound_tx,
                inbound_rx,
                send_queue: None,
            })
            .unwrap();
    }

    async fn join(&mut self) -> Entity {
        self.queue_join();
        self.tick().await;
        let player = self.world().resource::<OnlinePlayers>().get(SESSION);
        player.expect("the player joined").entity()
    }

    fn spawn_cow(&mut self) -> Entity {
        spawn_mob(
            self.world(),
            "minecraft:cow",
            middle((0, 0)),
            0.0,
            SpawnCause::Spawned,
        )
        .unwrap()
    }
}

fn at_home(entity: Entity) -> ActorRef {
    ActorRef::new(Dimension::Overworld, entity)
}

/// On the floor in the middle of a chunk.
fn middle((x, z): (i32, i32)) -> DVec3 {
    DVec3::new(f64::from(x * 16) + 8.5, 16.0, f64::from(z * 16) + 8.5)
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

/// A pass and the save that ends the server cover every dimension: its edits,
/// its mobs and its players, and leave nothing waiting for a write.
#[test]
fn every_dimension_is_saved() {
    use Dimension::{Nether, Overworld};
    let at = IVec3::new(3, 20, 1);
    on_big_stack(move || async move {
        for final_save in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let mut live = Live::on_disk(directory.path()).await;
            let block = *crate::world::chunk::blocks::DIAMOND_ORE;
            let (outbound_tx, outbound) = mpsc::channel(4096);
            live.outbound.push(outbound);
            let player = crate::server::PlayerSpawnData {
                session_id: SESSION,
                display_name: "builder".into(),
                xuid: None,
                uuid: Some(player_uuid().to_string()),
                runtime_id: SESSION as i64,
                position: DVec3::new(0.5, 17.7, 0.5),
                saved_data: None,
                outbound_tx,
                chunk_radius: 0,
            };
            let there = live.server.in_dimension(Nether, |server| {
                server.spawn_player(player).expect("a valid player");
                let world = server.ecs.world_mut();
                let chunk = world.get_or_create_chunk(0, 0).expect("chunk loads");
                blocks::set_block(world, at, block, false);
                let cause = SpawnCause::Spawned;
                let cow = spawn_mob(world, "minecraft:cow", middle((0, 0)), 0.0, cause);
                [chunk, cow.unwrap()].map(|saved| ActorRef::new(Nether, saved))
            });
            if final_save {
                before_final_save(live.world()).await;
                let saved = live.server.save_and_close_storage().await;
                assert!(saved.is_clean(), "{saved:?}");
                assert_eq!(saved.players_saved, 1);
            } else {
                live.pass().await;
                for saved in there.unwrap() {
                    let saved = saved.get(live.world()).expect("it is still there");
                    assert!(!saved.contains::<SaveInFlight>());
                }
            }
            drop(live);

            let mut live = Live::on_disk(directory.path()).await;
            let stored = [Overworld, Nether].map(|dimension| {
                dimension::within(live.world(), dimension, |world| {
                    let chunk = world.get_or_create_chunk(0, 0).expect("chunk loads");
                    crate::entity::mob::persistence::restore_actors_of_chunk(world, chunk);
                    let mut cows = world.query_filtered::<(), With<MobKind>>();
                    let ore = blocks::block_at(world, (at.x, at.y, at.z)) == Some(block);
                    (ore, cows.iter(world).count())
                })
            });
            assert_eq!(stored, [Some((false, 0)), Some((true, 1))]);
            let players = live.world().resource::<PlayerProviderResource>().0.clone();
            let saved = players.load(player_uuid()).await.unwrap().expect("saved");
            assert_eq!(saved.dimension, Nether.wire());
        }
    });
}

/// BlazeDB finds a column through its index, which a pass has to write. A
/// power cut can leave that file empty: then the data file has to do.
#[test]
fn a_crash_after_an_autosave_loses_nothing_on_blazedb() {
    on_big_stack(|| async {
        for power_cut in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let open = || BlazeDBProvider::open(directory.path(), None).unwrap();
            let crashed = open();
            let mut live = Live::new(crashed.clone());
            live.load_chunk(0, 0);
            live.set_block(1, "diamond_block");
            let placed = live.block(1);
            live.pass().await;
            drop(live);
            let index = directory.path().join("index.dat");
            assert!(std::fs::metadata(&index).unwrap().len() > 8, "one column");
            if power_cut {
                std::fs::write(&index, []).unwrap();
            }

            let reopened = open();
            let mut live = Live::new(reopened.clone());
            live.load_chunk(0, 0);
            assert_eq!(live.block(1), placed, "power cut: {power_cut}");
            drop(live);
            // Only to let go of the files.
            crashed.close().await.unwrap();
            reopened.close().await.unwrap();
        }
    });
}

/// An NPC with what an operator made of it: the first edit, and one that
/// changes nothing else in the chunk.
#[test]
fn a_crash_after_an_autosave_keeps_an_npc_and_its_actions() {
    const ACTIONS: &str = r#"[{"button_name":"Go","data":[{"cmd_line":"say hi","cmd_ver":1}],"mode":0,"text":"say hi","type":1}]"#;
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let mut live = Live::on_disk(directory.path()).await;
        live.load_chunk(0, 0);
        let world = live.world();
        let at = middle((0, 0));
        let npc = spawn_mob(world, "minecraft:npc", at, 0.0, SpawnCause::Spawned).unwrap();
        world.get_mut::<Npc>(npc).unwrap().name = "Guide".to_owned();
        live.pass().await;
        let mut state = live.world().get_mut::<Npc>(npc).unwrap();
        state.set_actions(ACTIONS.parse().unwrap());
        let edited = state.clone();
        live.pass().await;
        drop(live);

        let mut live = Live::on_disk(directory.path()).await;
        live.load_chunk(0, 0);
        live.tick_until("the NPC is back", |live| !live.mobs().is_empty())
            .await;
        let npc = live.mobs()[0];
        assert_eq!(live.world().get::<Npc>(npc), Some(&edited));
    });
}

/// A wave of a raid that comes at any tick of a pass, also when its chunk was
/// already copied: a crash after the pass leaves no raid that waits for raiders
/// storage does not have.
#[test]
fn a_crash_leaves_no_raid_without_its_raiders() {
    on_big_stack(|| async {
        let mut saved = 0;
        for ticks in 0..8 {
            let directory = tempfile::tempdir().unwrap();
            let mut live = Live::on_disk(directory.path()).await;
            let chunks = [0, 1, 2].map(|x| live.load_chunk(x, 0));
            live.autosave().saves_per_tick = 1;
            live.pass().await;
            for chunk in chunks {
                live.touch(chunk);
            }
            live.begin_pass().await;
            for _ in 0..ticks {
                live.tick().await;
            }
            raid::wave_at(live.world(), middle((0, 0)));
            // It is in the world for the passes to come, but the crash is now.
            live.finish_pass().await;
            drop(live);

            let mut live = Live::on_disk(directory.path()).await;
            live.load_chunk(0, 0);
            let Some(raids) = live.world().get_resource::<raid::Raids>() else {
                continue;
            };
            // Some may be back already.
            let (here, away) = raid::raiders_here_and_away(raids);
            assert_eq!(here + away, 4, "{ticks}");
            saved += 1;
            live.tick_until("the raiders are back", |live| {
                let raids = live.world().resource::<raid::Raids>();
                raid::raiders_here_and_away(raids) == (4, 0)
            })
            .await;
        }
        assert!(saved > 0, "no pass had the raid");
    });
}

/// A cat drops its morning present at any tick of a pass: after a crash there is
/// the present or a cat that still has one to give, never both and never none.
#[test]
fn a_crash_leaves_one_present_of_a_cat() {
    use crate::entity::components::{DroppedItem, ItemEntityStack};
    use crate::entity::definition::apply_pending_definitions;
    use crate::entity::mob::ai::{MobBrain, pet_night};
    use crate::entity::mob::components::SelfEvent;
    use crate::entity::mob::components::pet_night::DropItemForGoal;
    use crate::entity::mob::events::fire_named;
    on_big_stack(|| async {
        for ticks in 0..6 {
            let directory = tempfile::tempdir().unwrap();
            let mut live = Live::on_disk(directory.path()).await;
            let chunks = [0, 1, 2].map(|x| live.load_chunk(x, 0));
            let player = live.join().await;
            let world = live.world();
            let at = middle((0, 0));
            let cat = spawn_mob(world, "minecraft:cat", at, 0.0, SpawnCause::Spawned).unwrap();
            let slept = SelfEvent("minecraft:pet_slept_with_owner".into());
            fire_named(world, cat, &slept, None, "test");
            apply_pending_definitions(world);
            // Only the test has it give.
            world.entity_mut(cat).remove::<MobBrain>();
            live.autosave().saves_per_tick = 1;
            live.pass().await;
            for chunk in chunks {
                live.touch(chunk);
            }
            live.begin_pass().await;
            for _ in 0..ticks {
                live.tick().await;
            }
            let world = live.world();
            world.get_mut::<DropItemForGoal>(cat).unwrap().chance = 1.0;
            pet_night::give(world, cat, player);
            live.finish_pass().await;
            drop(live);

            let mut live = Live::on_disk(directory.path()).await;
            live.load_chunk(0, 0);
            live.tick_until("the cat is back", |live| !live.mobs().is_empty())
                .await;
            let world = live.world();
            let gives = world.query::<&DropItemForGoal>().iter(world).count();
            let mut items = world.query_filtered::<&ItemEntityStack, With<DroppedItem>>();
            let presents: usize = items.iter(world).count();
            assert_eq!(gives + presents, 1, "{ticks}: {gives} to give");
        }
    });
}

/// Somebody generated with one chunk walks into the next before either was saved,
/// and the server crashes at some tick of the pass: a chunk that is generated again
/// and brings them again must not find them stored next door.
#[test]
fn a_crash_does_not_bring_generated_people_twice() {
    use crate::entity::components::Position;
    use crate::world::inhabitants::{Inhabitant, settle};
    on_big_stack(|| async {
        let mut kept = 0;
        for ticks in 0..12 {
            let directory = tempfile::tempdir().unwrap();
            let mut live = Live::on_disk(directory.path()).await;
            // The chunk next door is the older one, and somebody built there.
            let next = live.load_chunk(1, 0);
            let home = live.load_chunk(0, 0);
            live.touch(next);
            let cow = Inhabitant {
                identifier: "minecraft:cow",
                event: None,
                feet: middle((0, 0)),
                yaw: 0.0,
            };
            settle(live.world(), home, vec![cow]);
            let cow = live.mobs()[0];
            live.world().get_mut::<Position>(cow).unwrap().0 = middle((1, 0));
            live.autosave().saves_per_tick = 1;
            live.begin_pass().await;
            for _ in 0..ticks {
                live.tick().await;
            }
            drop(live);

            let mut live = Live::on_disk(directory.path()).await;
            let home = live.load_chunk(0, 0);
            live.load_chunk(1, 0);
            for _ in 0..3 {
                live.tick().await;
            }
            let flags = live.world().get::<ChunkStateFlags>(home).unwrap();
            let again = usize::from(flags.is_untouched());
            let stored = live.mobs().len();
            assert!(
                stored + again <= 1,
                "after {ticks} ticks: {stored}, {again}"
            );
            kept += stored;
        }
        assert!(kept > 0, "no pass got that far");
    });
}

/// With more changed chunks than the closing tick copies, the chunk somebody was
/// generated with is the first of a catch-up round, and among those the last tick
/// copies.
#[test]
fn a_first_home_is_not_left_out_of_a_full_closing_tick() {
    use crate::world::inhabitants::{Inhabitant, settle};
    on_big_stack(|| async {
        for catches_up in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let mut live = Live::on_disk(directory.path()).await;
            let most = MAX_CLOSING_CHUNKS as i32 + 8;
            let chunks: Vec<Entity> = (0..most).map(|x| live.load_chunk(x % 9, x / 9)).collect();
            let home = *chunks.last().unwrap();
            for &chunk in &chunks {
                live.touch(chunk);
            }
            let cow = Inhabitant {
                identifier: "minecraft:cow",
                event: None,
                feet: middle(((most - 1) % 9, (most - 1) / 9)),
                yaw: 0.0,
            };
            settle(live.world(), home, vec![cow]);
            // As in a round after the first.
            live.world()
                .resource_scope(|world, mut autosave: Mut<Autosave>| {
                    autosave.begin(world);
                    let pass = autosave.pass.as_mut().unwrap();
                    pass.queue.clear();
                    pass.last = true;
                    pass.catch_ups = if catches_up { 0 } else { MAX_CATCH_UPS };
                    autosave.close(world);
                });
            if catches_up {
                let autosave = live.autosave();
                let queue = &autosave.pass.as_ref().unwrap().queue;
                assert!(queue.len() > MAX_CLOSING_CHUNKS);
                assert_eq!(queue.front(), Some(&at_home(home)));
            } else {
                assert!(!live.is_dirty(home), "the last tick left it out");
                let left = chunks.iter().filter(|&&chunk| live.is_dirty(chunk)).count();
                assert!(left > 0, "all of them fitted");
            }
        }
    });
}

/// The chunks of a ticking area never unload, and no player looks at them: the
/// autosave alone keeps what happens there.
#[test]
fn a_crash_keeps_a_ticking_area_nobody_visits() {
    const AREA: (i32, i32) = (40, 40);
    /// The first `edits` blocks of a row in the area are gold.
    async fn open(directory: &Path, edits: i32) -> Live {
        let mut live = Live::on_disk(directory).await;
        live.tick_until("the area loads", |live| {
            blocks::block_at(live.world(), (641, 20, 641)).is_some()
        })
        .await;
        let gold = |live: &mut Live, z| {
            let state = blocks::block_at(live.world(), (641, 20, 641 + z)).unwrap();
            BlockRegistry::vanilla()
                .get_by_runtime_id(state)
                .is_some_and(|block| block.string_id == "minecraft:gold_block")
        };
        for z in 0..3 {
            assert_eq!(gold(&mut live, z), z < edits, "edit {z}");
        }
        live
    }
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let mut live = Live::on_disk(directory.path()).await;
        live.run("tickingarea add 640 0 640 640 0 640 farm");
        live.tick_until("the area loads", |live| {
            blocks::block_at(live.world(), (641, 20, 641)).is_some()
        })
        .await;
        // A cell the cow cannot leave.
        live.run("fill 647 15 647 649 17 649 stone");
        live.run("fill 648 16 648 648 17 648 air");
        live.run("setblock 641 20 641 gold_block");
        spawn_mob(
            live.world(),
            "minecraft:cow",
            middle(AREA),
            0.0,
            SpawnCause::Spawned,
        )
        .unwrap();
        live.next_pass().await;
        drop(live);

        // Now the cow comes from storage, and is saved again beside an edit.
        let mut live = open(directory.path(), 1).await;
        live.tick_until("the cow is back", |live| live.mobs().len() == 1)
            .await;
        live.run("setblock 641 20 642 gold_block");
        live.next_pass().await;
        drop(live);

        let mut live = open(directory.path(), 2).await;
        live.tick_until("the cow is back", |live| live.mobs().len() == 1)
            .await;
        for _ in 0..20 {
            live.tick().await;
        }
        assert_eq!(live.mobs().len(), 1, "one cow, once");
    });
}

#[test]
fn an_edit_during_a_save_is_written_after_it() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunk = live.load_chunk(0, 0);
        live.set_block(1, "diamond_block");
        store.stall(true);
        live.begin_pass().await;
        live.tick_until("the write starts", |_| store.started() == 1)
            .await;
        live.set_block(2, "gold_block");
        for _ in 0..40 {
            live.tick().await;
        }
        assert_eq!(store.started(), 1, "one write of the chunk at a time");
        assert!(live.is_dirty(chunk), "the edit is still to be saved");
        store.stall(false);
        live.finish_pass().await;
        assert_eq!(store.started(), 2);
        assert_eq!(store.block(1), Some(live.block(1)));
        assert_eq!(store.block(2), Some(live.block(2)));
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
        assert_eq!(store.block(1), Some(placed), "another write saved it first");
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
        live.set_block(2, "gold_block");
        store.stall(true);
        live.begin_pass().await;
        live.tick_until("the chunk is copied", |_| store.started() == 1)
            .await;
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
        live.set_block(1, "stone");
        live.set_block(17, "stone");
        live.pass().await;
        let stored = store.block(1);
        assert!(stored.is_some());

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
            let chunk = live.load_chunk(x, 5);
            live.touch(chunk);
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

/// A player who leaves while the autosave still writes an older copy of it is
/// saved again by the next pass, as it left.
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
        // The save that finds it set takes it.
        live.tick_until("the player is being written", |_| {
            !players.slow.load(Ordering::SeqCst)
        })
        .await;

        live.world().get_mut::<HeldSlot>(player).unwrap().0 = 5;
        live.events
            .try_send(NetworkEvent::Disconnected {
                session_id: SESSION,
                place: None,
            })
            .unwrap();
        live.tick().await;
        let held = || players.records.lock()[&player_uuid()].held_slot;
        live.finish_pass().await;
        assert_eq!(held(), 0, "the older copy");
        live.pass().await;
        assert_eq!(held(), 5);
    });
}

/// Ids of the maps written; a write takes a while.
#[derive(Default)]
struct TestMaps(Mutex<HashSet<i64>>);

#[async_trait::async_trait]
impl MapStore for TestMaps {
    async fn load_map(&self, _: i64) -> StorageResult<Option<Vec<u8>>> {
        Ok(None)
    }

    async fn save_maps(&self, maps: Vec<(i64, Vec<u8>)>) -> StorageResult<()> {
        tokio::time::sleep(SLOW_SAVE).await;
        self.0.lock().extend(maps.into_iter().map(|(id, _)| id));
        Ok(())
    }
}

/// A crash must leave no item whose map has no record: it would stay blank.
#[test]
fn a_new_map_is_stored_before_the_chunks_and_players_that_may_hold_it() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let players = Arc::new(TestPlayers::default());
        let maps = Arc::new(TestMaps::default());
        let mut live = Live::new(store.clone());
        // No pass but the one below.
        live.autosave().wait = None;
        live.world()
            .insert_resource(PlayerProviderResource(players.clone()));
        live.world().resource_mut::<Maps>().keep_in(maps.clone());
        let start = |live: &mut Live, id| {
            let map = MapData::around(0, 0, 0, 0);
            live.world().resource_mut::<Maps>().insert(id, map, 0);
        };
        let chunk = live.load_chunk(2, 0);
        live.join().await;

        start(&mut live, 1);
        // What somebody changed would wait for a pass.
        live.grow(33, "minecraft:stone");
        live.unload(chunk);
        live.tick_until("the chunk is written", |_| {
            store.stored.lock().chunks.contains_key(&(2, 0))
        })
        .await;
        assert!(maps.0.lock().contains(&1), "an unloading chunk");

        start(&mut live, 2);
        live.begin_pass().await;
        live.tick_until("the player is written", |_| {
            players.records.lock().contains_key(&player_uuid())
        })
        .await;
        assert!(maps.0.lock().contains(&2), "a pass");
        live.finish_pass().await;

        players.records.lock().clear();
        live.autosave().wait = None;
        start(&mut live, 3);
        live.events
            .try_send(NetworkEvent::Disconnected {
                session_id: SESSION,
                place: None,
            })
            .unwrap();
        live.tick().await;
        if players.records.lock().is_empty() {
            // Left to the next pass.
            live.pass().await;
        }
        assert!(players.records.lock().contains_key(&player_uuid()));
        assert!(maps.0.lock().contains(&3), "a leaving player");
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
            queue: VecDeque::from([from, other].map(at_home)),
            stage: Stage::Chunks,
            catch_ups: 0,
            last: true,
            later: Vec::new(),
            ahead: 0,
            ages: Ages::Kept,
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
        assert_eq!(next, Some(at_home(to)));
        live.finish_pass().await;
        assert!(store.actors((0, 0)).is_empty());
        assert_eq!(store.actors((1, 0)).len(), 1);
    });
}

/// A mob that dies after the chunk it left was written without it, and before the chunk
/// it went to was: no list names its record, and the next write takes it away. The same
/// when the chunk it left unloaded. Mobs that cross and live leave nothing to remember.
#[test]
fn a_mob_that_dies_between_two_lists_leaves_no_record() {
    use crate::entity::mob::persistence::unlisted;
    for unload in [false, true] {
        on_big_stack(move || async move {
            let store = Arc::new(TestWorld::default());
            let mut live = Live::new(store.clone());
            let [from, to] = [(0, 0), (1, 0)].map(|(x, z)| live.load_chunk(x, z));
            let cow = live.spawn_cow();
            live.pass().await;
            assert_eq!(store.stored.lock().records.len(), 1);
            live.walk(cow, (1, 0));
            if unload {
                live.unload(from);
                live.tick_until("the unload is written", |_| store.actors((0, 0)).is_empty())
                    .await;
                live.tick().await;
            } else {
                // The write of `to` waits, and the cow dies before it is copied.
                let mut autosave = live.autosave();
                autosave.saves_per_tick = 1;
                autosave.pass = Some(Pass {
                    queue: VecDeque::from([at_home(from)]),
                    stage: Stage::Chunks,
                    catch_ups: 0,
                    last: true,
                    later: Vec::new(),
                    ahead: 0,
                    ages: Ages::Kept,
                    hold: false,
                    saved: 0,
                    failed: 0,
                });
                live.tick().await;
            }
            live.world().despawn(cow);
            live.touch(to);
            if live.autosave().pass.is_some() {
                live.finish_pass().await;
            }
            live.touch(to);
            live.pass().await;
            assert_eq!(store.stored.lock().records.len(), 0, "unload: {unload}");
            assert_eq!(unlisted(live.world()), 0, "unload: {unload}");

            // To and fro, saved each time.
            for (x, z) in [(0, 0), (1, 0)] {
                live.load_chunk(x, z);
            }
            let cow = live.spawn_cow();
            for step in 0..6 {
                live.pass().await;
                live.walk(cow, (step % 2, 0));
            }
            live.pass().await;
            live.pass().await;
            assert_eq!(unlisted(live.world()), 0, "nothing piles up");
            assert_eq!(store.stored.lock().records.len(), 1);
        });
    }
}

/// While hundreds of other chunks are copied, a crash must not find a chest newer
/// than its player. So what changed hands goes last, also in a chunk that was
/// queued for its mobs.
#[test]
fn what_changed_hands_is_copied_right_before_the_players() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.autosave().saves_per_tick = 1;
        live.load_chunk(0, 0);
        for x in 0..6 {
            live.load_chunk(x, 5);
            let cow = live.spawn_cow();
            live.walk(cow, (x, 5));
        }
        live.set_block(1, "diamond_block");
        live.begin_pass().await;
        let pass = live.autosave();
        let queued = pass.pass.as_ref().and_then(|pass| pass.queue.back());
        let queued = queued.expect("a chunk with a cow waits").entity();
        live.touch(queued);
        let queued = live
            .world()
            .get::<ChunkPosition>(queued)
            .unwrap()
            .as_tuple();
        let stored = |store: &TestWorld| -> Vec<(i32, i32)> {
            store.stored.lock().chunks.keys().copied().collect()
        };
        live.tick_until("the first of the two is written", |_| {
            let stored = stored(&store);
            stored.contains(&(0, 0)) || stored.contains(&queued)
        })
        .await;
        let others = stored(&store).into_iter();
        let others = others.filter(|&pos| pos != (0, 0) && pos != queued);
        assert_eq!(others.count(), 5, "all others went before");
        live.finish_pass().await;
        assert_eq!(stored(&store).len(), 7);
    });
}

/// The chunk a mob left is not written without it long before the one it is in.
#[test]
fn a_chunk_a_mob_left_waits_for_the_one_it_went_into() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let [from, to] = [(0, 0), (1, 0)].map(|(x, z)| live.load_chunk(x, z));
        let cow = live.spawn_cow();
        only_autosave(live.world());
        live.walk(cow, (1, 0));
        live.touch(to);
        live.autosave().wait = Some(0);
        tick(live.world());
        let later = live.autosave().pass.as_ref().unwrap().later.clone();
        assert_eq!(later, [ActorRef::of(live.world(), from)]);
        assert_eq!(live.autosave().writes, 0);
        finish_only_autosave(&mut live);
        assert!(store.actors((0, 0)).is_empty());
        assert_eq!(store.actors((1, 0)).len(), 1);
    });
}

/// Neither the maps a mob is encoded from nor the order the world keeps mobs
/// in, which saving the mobs of another chunk changes, count as a change.
#[test]
fn a_chunk_whose_mobs_stood_still_is_not_written_again() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let cows = [(0, 0), (0, 0), (1, 0), (1, 0)].map(|at| {
            live.load_chunk(at.0, at.1);
            let cow = live.spawn_cow();
            live.walk(cow, at);
            cow
        });
        only_autosave(live.world());
        let mut written = 2;
        assert_eq!(store.started(), written);
        // Only the autosave runs, so no other cow moves.
        for moves in [None, Some(cows[0]), None, Some(cows[2]), None] {
            if let Some(cow) = moves {
                live.world().get_mut::<Position>(cow).unwrap().0.x += 0.5;
                written += 1;
            }
            only_autosave(live.world());
            assert_eq!(store.started(), written, "{moves:?} moved");
        }
    });
}

/// The ground a mob walks on is written once, and a placed block takes its section with
/// it, not the column. A server started after a crash has all of it.
#[test]
fn a_mobs_step_does_not_write_the_ground_again() {
    use crate::storage::{keys, logged_writes};
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("db");
        let pos = ChunkPos::new(0, 0);
        let sections = |written: &[(Vec<u8>, Option<usize>)]| -> Vec<i8> {
            let has = |y: &i8| {
                let key = keys::subchunk_key(pos, 0, *y);
                written.iter().any(|(written, _)| *written == key)
            };
            (-4..20).filter(has).collect()
        };
        let mut live = Live::on_disk(directory.path()).await;
        live.load_chunk(0, 0);
        for y in [20, 70, 100] {
            live.run(&format!("setblock 1 {y} 1 stone"));
        }
        let cow = live.spawn_cow();
        only_autosave(live.world());
        let whole = logged_writes(&db);
        let written = sections(&whole);
        assert!([1, 4, 6].iter().all(|y| written.contains(y)), "{written:?}");

        live.world().get_mut::<Position>(cow).unwrap().0.x += 0.5;
        only_autosave(live.world());
        let step = logged_writes(&db).split_off(whole.len());
        let id = live.world().get::<MobUniqueId>(cow).unwrap().0;
        let record = keys::entity_data_key(keys::actor_key(id));
        assert!(step.iter().any(|(key, _)| *key == record), "the cow moved");
        assert!(sections(&step).is_empty(), "the ground is written again");
        assert!(step.iter().all(|(key, _)| *key != keys::biome_key(pos, 0)));

        live.run("setblock 2 70 1 dirt");
        only_autosave(live.world());
        let block = logged_writes(&db).split_off(whole.len() + step.len());
        assert_eq!(sections(&block), [4]);

        let at = live.world().get::<Position>(cow).unwrap().0;
        let placed = [(1, 20), (1, 70), (2, 70), (1, 100)].map(|(x, y)| (x, y, 1));
        let blocks = placed.map(|at| blocks::block_at(live.world(), at));
        drop(live);
        let mut live = Live::on_disk(directory.path()).await;
        live.load_chunk(0, 0);
        assert_eq!(placed.map(|at| blocks::block_at(live.world(), at)), blocks);
        let [cow] = live.mobs()[..] else {
            panic!("one cow");
        };
        assert_eq!(live.world().get::<Position>(cow).unwrap().0, at);
    });
}

/// A write leaves the ground out only while storage has it: not before the first write,
/// after an edit, or after a write that failed.
#[test]
fn a_write_knows_whether_storage_has_the_ground() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.load_chunk(0, 0);
        let cow = live.spawn_cow();
        for (step, (edited, refusing, stored)) in [
            (false, false, false),
            (false, false, true),
            (true, false, false),
            (false, false, true),
            (false, true, true),
            (false, false, false),
            (false, false, true),
        ]
        .into_iter()
        .enumerate()
        {
            live.world().get_mut::<Position>(cow).unwrap().0.x += 0.125;
            if edited {
                live.set_block(1, "stone");
            }
            store.refuse(refusing);
            only_autosave(live.world());
            let told = std::mem::take(&mut *store.told_stored.lock());
            assert_eq!(told.first(), Some(&stored), "step {step}");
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
/// then a save has to store them as they were.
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

        // As the chunk is when it was just loaded.
        unload_mob(live.world(), cow);
        live.world()
            .entity_mut(chunk)
            .insert(PendingActorRestore(stored.clone()));
        live.set_block(1, "diamond_block");
        only_autosave(live.world());
        assert_eq!(store.block(1), Some(live.block(1)), "a pass skips no edit");
        assert_eq!(store.actors((0, 0)), stored);

        before_final_save(live.world()).await;
        live.server.save_all_chunks().await;
        assert_eq!(store.actors((0, 0)), stored);

        live.unload(chunk);
        live.load_chunk(0, 0);
        assert_eq!(live.mobs().len(), 1);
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
        let stored = store.stored.lock();
        let (chunk, _) = &stored.chunks[&(0, 0)];
        assert_eq!(chunk.get_block_layer(1, 20, 1, 1), water);
    });
}

/// Runs the pass under way to its end without ticking the game.
fn finish_only_autosave(live: &mut Live) {
    let started = Instant::now();
    while live.autosave().pass.is_some() || live.autosave().writes > 0 {
        assert!(started.elapsed() < DEADLINE, "the pass never ends");
        tick(live.world());
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The chunk that listed the mob is saved while the mob is in no loaded
/// chunk, which says nothing about whether it lives.
#[test]
fn a_mob_unloaded_with_another_chunk_keeps_its_record() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let [_, to] = [(0, 0), (1, 0)].map(|(x, z)| live.load_chunk(x, z));
        let cow = live.spawn_cow();
        only_autosave(live.world());
        assert_eq!(store.actors((0, 0)).len(), 1);

        live.walk(cow, (1, 0));
        live.unload(to);
        assert!(live.mobs().is_empty());
        live.world().resource_mut::<ColumnLoads>().wait_for_saves();
        only_autosave(live.world());
        assert!(store.actors((0, 0)).is_empty(), "it left that chunk");
        live.load_chunk(1, 0);
        let [cow] = live.mobs()[..] else {
            panic!("the cow is back with its chunk");
        };

        // Dead is dead, wherever it was listed before.
        live.world().despawn(cow);
        only_autosave(live.world());
        assert!(store.stored.lock().records.is_empty());
    });
}

/// Two chunks hold copies of one mob: were both written at once, the older
/// one could land last.
#[test]
fn a_mob_is_written_again_only_after_its_older_copy() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let [_, to] = [(0, 0), (1, 0)].map(|(x, z)| live.load_chunk(x, z));
        let cow = live.spawn_cow();
        store.stall(true);
        live.autosave().wait = Some(0);
        tick(live.world());
        assert!(live.world().get::<SaveInFlight>(cow).is_some());

        live.walk(cow, (1, 0));
        live.expire(to);
        for _ in 0..20 {
            process_chunk_unloads(live.world());
        }
        assert!(live.world().get_entity(to).is_ok(), "it waits");
        store.stall(false);
        finish_only_autosave(&mut live);
        assert!(live.world().get::<SaveInFlight>(cow).is_none());
        live.unload(to);
        live.load_chunk(1, 0);
        let [cow] = live.mobs()[..] else {
            panic!("the cow is back with its chunk");
        };
        assert_eq!(live.world().get::<Position>(cow).unwrap().0, middle((1, 0)));
    });
}

/// Cows with a name each, on a few chunks, and the names that must survive.
/// The random choices include which write ends next, and whether it lands.
struct Herd {
    live: Live,
    store: Arc<TestWorld>,
    random: StdRng,
    alive: BTreeSet<String>,
    born: usize,
    /// Steps and ticks so far.
    now: u64,
    /// When each living cow was born or last walked.
    walked: BTreeMap<String, u64>,
    /// When each other cow died, or was lost in a crash.
    died: BTreeMap<String, u64>,
    /// When the pass under way began. `None` without one, or when it cannot
    /// save everything: a write failed, or an older one was still under way.
    pass: Option<u64>,
    /// A crash changes nothing that was done until then: when the last pass
    /// that saved everything began, or the server last started after a stop.
    saved: Option<u64>,
}

impl Herd {
    const CHUNKS: [(i32, i32); 4] = [(0, 0), (1, 0), (0, 1), (1, 1)];
    const MOST: usize = 6;

    fn new(seed: u64) -> Self {
        let store = Arc::new(TestWorld::default());
        store.gated.store(true, Ordering::SeqCst);
        Self {
            live: Live::new(store.clone()),
            store,
            random: StdRng::seed_from_u64(seed),
            alive: BTreeSet::new(),
            born: 0,
            now: 0,
            walked: BTreeMap::new(),
            died: BTreeMap::new(),
            pass: None,
            saved: None,
        }
    }

    fn one_of<T: Copy>(&mut self, of: &[T]) -> Option<T> {
        of.choose(&mut self.random).copied()
    }

    /// The chunks that are (not) in the world.
    fn chunks(&mut self, loaded: bool) -> Vec<(i32, i32)> {
        let manager = self.live.world().resource::<ChunkManager>();
        let mut chunks = Self::CHUNKS.to_vec();
        chunks.retain(|&(x, z)| manager.contains_coords(x, z) == loaded);
        chunks
    }

    /// The cows in the world that are not dying.
    fn cows(&mut self) -> Vec<(String, Entity)> {
        let world = self.live.world();
        let mut cows = world.query_filtered::<(Entity, &Tags), (With<MobKind>, Without<Dead>)>();
        let mut cows: Vec<_> = cows
            .iter(world)
            .map(|(cow, tags)| (tags.0[0].clone(), cow))
            .collect();
        cows.sort();
        cows
    }

    fn random_cow(&mut self) -> Option<(String, Entity)> {
        let cows = self.cows();
        cows.choose(&mut self.random).cloned()
    }

    async fn step(&mut self) {
        self.now += 1;
        let loaded = self.chunks(true);
        match self.random.gen_range(0..100) {
            0..15 if self.alive.len() < Self::MOST => {
                if let Some(at) = self.one_of(&loaded) {
                    let cow = self.live.spawn_cow();
                    self.live.walk(cow, at);
                    let name = format!("cow-{:04}", self.born);
                    self.born += 1;
                    let world = self.live.world();
                    world.entity_mut(cow).insert(Tags(vec![name.clone()]));
                    self.walked.insert(name.clone(), self.now);
                    self.alive.insert(name);
                }
            }
            0..45 => {
                if let (Some((name, cow)), Some(to)) = (self.random_cow(), self.one_of(&loaded)) {
                    self.live.walk(cow, to);
                    self.walked.insert(name, self.now);
                }
            }
            45..51 => {
                if let Some((name, cow)) = self.random_cow() {
                    self.alive.remove(&name);
                    self.died.insert(name, self.now);
                    if self.random.gen_bool(0.5) {
                        self.live.world().entity_mut(cow).insert(Dead);
                    } else {
                        self.live.world().despawn(cow);
                    }
                }
            }
            51..71 => {
                let unloaded = self.chunks(false);
                if let Some(at) = self.one_of(&unloaded) {
                    // Loading waits for the chunk's write.
                    let loads = self.live.world().resource::<ColumnLoads>();
                    if loads.state(at) == Some(LoadState::Saving) {
                        self.end_write(at).await;
                    }
                    self.live.load_chunk(at.0, at.1);
                }
            }
            71..78 => {
                // Up to two chunks in one tick.
                for _ in 0..2 {
                    if let Some((x, z)) = self.one_of(&loaded) {
                        let chunk = self.live.load_chunk(x, z);
                        self.live.expire(chunk);
                    }
                }
            }
            78..86 => self.ask_for_pass(),
            _ => {}
        }
        self.tick().await;
    }

    fn ask_for_pass(&mut self) {
        let mut autosave = self.live.autosave();
        if autosave.pass.is_none() {
            autosave.wait = Some(0);
        }
    }

    /// What a server tick does with chunks and their mobs, without the game:
    /// cows that walk or starve by themselves would not be in the model. Then
    /// up to two writes end.
    async fn tick(&mut self) {
        let world = self.live.world();
        let held = world.resource_mut::<ColumnLoads>().drain(0).held;
        restore_held_columns(world, held);
        process_chunk_unloads(world);
        let before = world.resource::<Autosave>();
        let (ran, writes) = (before.pass.is_some(), before.writes);
        tick(world);
        let runs = world.resource::<Autosave>().pass.is_some();
        if runs && !ran {
            self.pass = (writes == 0).then_some(self.now);
        } else if ran && !runs {
            let began = self.pass.take();
            if world.resource::<ColumnLoads>().unloads_settled() {
                self.saved = began.or(self.saved);
            }
        }
        // The checkpoint, which does not wait at the gate.
        let pass = world.resource::<Autosave>().pass.as_ref();
        if pass.is_some_and(|pass| pass.stage == Stage::Checkpoint) {
            settle(world, |autosave| autosave.writes > 0).await;
        }
        let mut dying = world.query_filtered::<Entity, With<Dead>>();
        let dying: Vec<Entity> = dying.iter(world).collect();
        for cow in dying {
            if self.random.gen_bool(0.3) {
                self.live.world().despawn(cow);
            }
        }
        for _ in 0..self.random.gen_range(0..3) {
            let waiting = self.waiting();
            if let Some(at) = self.one_of(&waiting) {
                self.end_write(at).await;
            }
        }
        // So that the next step finds the same writes whatever the threads do.
        self.waiting();
    }

    /// The columns whose writes are under way, once all of them wait at the
    /// gate.
    fn waiting(&mut self) -> Vec<(i32, i32)> {
        let world = self.live.world();
        let writes =
            world.resource::<ColumnLoads>().saves_in_flight() + world.resource::<Autosave>().writes;
        let started = Instant::now();
        loop {
            let mut waiting: Vec<_> = self.store.gate.lock().iter().map(|write| write.0).collect();
            if waiting.len() == writes {
                waiting.sort_unstable();
                return waiting;
            }
            assert!(started.elapsed() < DEADLINE, "{waiting:?} of {writes}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Ends the write of the column at `at`, now and then with a failure, and
    /// hands the server the result.
    async fn end_write(&mut self, at: (i32, i32)) {
        let lands = self.random.gen_bool(0.94);
        self.end_write_with(at, lands).await;
    }

    async fn end_write_with(&mut self, at: (i32, i32), lands: bool) {
        let (_, open) = {
            let mut gate = self.store.gate.lock();
            let index = gate.iter().position(|write| write.0 == at);
            gate.swap_remove(index.expect("a waiting write"))
        };
        open.send(lands).expect("the write waits for it");
        if !lands {
            self.pass = None;
        }
        let world = self.live.world();
        if world.resource::<ColumnLoads>().state(at) == Some(LoadState::Saving) {
            world.resource_mut::<ColumnLoads>().wait_for_save(at);
        } else {
            let writes = world.resource::<Autosave>().writes;
            settle(world, |autosave| autosave.writes >= writes).await;
        }
    }

    /// No cow is twice in the world, none came back from the dead, and every
    /// cow that is not in the world is stored where a load will find it.
    fn check(&mut self) {
        let mut missing = self.alive.clone();
        for (name, _) in self.cows() {
            assert!(missing.remove(&name), "{name} is dead or here twice");
        }
        if !self
            .live
            .world()
            .resource::<ColumnLoads>()
            .unloads_settled()
        {
            return;
        }
        for pos in self.chunks(false) {
            for name in self.stored(pos) {
                assert!(self.alive.contains(&name), "{name} died but is stored");
                missing.remove(&name);
            }
        }
        assert!(missing.is_empty(), "lost: {missing:?}");
    }

    fn stored(&self, pos: (i32, i32)) -> Vec<String> {
        let name = |actor: StoredActor| {
            let at = actor.nbt.windows(4).position(|bytes| bytes == b"cow-");
            let at = at.expect("a cow's name");
            String::from_utf8(actor.nbt[at..at + 8].to_vec()).unwrap()
        };
        self.store.actors(pos).into_iter().map(name).collect()
    }

    /// Lets every write land and waits as the server does before its final
    /// save.
    async fn stop(&mut self) {
        for at in self.waiting() {
            self.end_write_with(at, true).await;
        }
        before_final_save(self.live.world()).await;
        self.store.gated.store(false, Ordering::SeqCst);
    }

    /// Another server on what the last one left in storage.
    fn start(&mut self) {
        self.live = Live::new(self.store.clone());
        self.store.gated.store(true, Ordering::SeqCst);
        self.pass = None;
    }

    /// Stops the server as `UnastarServer::shutdown` does and starts another
    /// one on its storage.
    async fn restart(&mut self) {
        self.stop().await;
        let saved = self.live.server.save_all_chunks().await;
        assert_eq!(saved.failed, 0);
        let mut stored: Vec<String> = Vec::new();
        for pos in Self::CHUNKS {
            stored.extend(self.stored(pos));
        }
        stored.sort();
        assert!(stored.iter().eq(&self.alive), "{stored:?} is stored");
        self.start();
        self.saved = Some(self.now);
    }

    /// Kills the server anywhere, during a pass or during its final save, and
    /// starts another one. A cow that did not walk since the last finished
    /// pass began is still there, and one that had died by then stays dead.
    /// Decision 0073 promises no more than that.
    async fn crash(&mut self) {
        match self.random.gen_range(0..3) {
            0 => {}
            1 => {
                self.ask_for_pass();
                for _ in 0..self.random.gen_range(1..8) {
                    self.now += 1;
                    self.tick().await;
                }
            }
            _ => {
                self.stop().await;
                let lands = self.random.gen_range(0..4);
                *self.store.lands_before_kill.lock() = Some(lands);
                self.live.server.save_all_chunks().await;
                *self.store.lands_before_kill.lock() = None;
            }
        }
        self.waiting();
        self.store.gate.lock().clear();
        let started = Instant::now();
        while !self.store.writing.lock().is_empty() {
            assert!(started.elapsed() < DEADLINE, "a write never ends");
            std::thread::sleep(Duration::from_millis(1));
        }
        self.start();
        for (x, z) in Self::CHUNKS {
            self.live.load_chunk(x, z);
        }

        let mut back = BTreeSet::new();
        for (name, _) in self.cows() {
            assert!(back.insert(name.clone()), "{name} is here twice");
        }
        for name in &self.alive {
            let saved = self.saved.is_some_and(|saved| self.walked[name] <= saved);
            assert!(
                !saved || back.contains(name),
                "{name} was saved and is gone"
            );
            if !back.contains(name) {
                self.died.insert(name.clone(), self.now);
            }
        }
        for name in back.difference(&self.alive) {
            let died = self.died.remove(name).expect("a cow that lived");
            let dead = self.saved.is_some_and(|saved| died <= saved);
            assert!(!dead, "{name} had died before the last pass and is back");
        }
        self.walked = back.iter().map(|name| (name.clone(), self.now)).collect();
        self.alive = back;
        // Two chunks may list a cow now, or not the one it is in.
        self.saved = None;
    }
}

/// Mobs walk between chunks and die while chunks unload and load, saves run and
/// fail, and the server stops or crashes. After every step the mobs left are
/// the ones that did not die, and a crash loses only what decision 0073 says.
/// A failure prints its seed. The same seed replays it, unless a step took so
/// long that the time budget of the unloads ran out.
#[test]
fn mobs_survive_every_order_of_walks_saves_and_unloads() {
    const STEPS: usize = 400;
    const STOP_EVERY: usize = 50;
    let herd = |seed: u64| {
        move || {
            on_big_stack(move || async move {
                let mut herd = Herd::new(seed);
                for step in 1..=STEPS {
                    println!("seed {seed}, step {step}: {:?}", herd.alive);
                    herd.step().await;
                    herd.check();
                    // A crash and a clean stop in turns.
                    if step % (2 * STOP_EVERY) == 0 {
                        herd.restart().await;
                    } else if step % STOP_EVERY == 0 {
                        herd.crash().await;
                        herd.check();
                    }
                }
                for (x, z) in Herd::CHUNKS {
                    herd.live.load_chunk(x, z);
                }
                let names = herd.cows().into_iter().map(|(name, _)| name);
                assert!(names.eq(herd.alive.clone()));
                assert!(herd.born > Herd::MOST, "cows were born and died");
                assert!(!herd.store.overlapped.load(Ordering::SeqCst));
            });
        }
    };
    let herds: Vec<_> = (0..3).map(|seed| std::thread::spawn(herd(seed))).collect();
    for herd in herds {
        herd.join()
            .expect("a herd was damaged; its output has the seed");
    }
}

/// The diamonds storage holds, in the chest at (18, 20, 1) and with the player.
fn stored_diamonds(store: &TestWorld, players: &TestPlayers) -> (u8, u8) {
    const DIAMOND: &str = "minecraft:diamond";
    let stored = store.stored.lock();
    let (chunk, _) = &stored.chunks[&(1, 0)];
    let chest = chunk
        .block_entities()
        .iter()
        .find(|actor| actor.position() == [18, 20, 1])
        .and_then(|actor| actor.bedrock_compound()?.ok())
        .expect("a stored chest");
    let mut in_chest = 0;
    if let Some(NBTTag::List(items)) = chest.0.get("Items") {
        for item in &items.0 {
            let NBTTag::Compound(item) = item else {
                panic!("an item compound");
            };
            let name = item.0.get("Name");
            if matches!(name, Some(NBTTag::String(name)) if name.0 == DIAMOND)
                && let Some(NBTTag::Byte(count)) = item.0.get("Count")
            {
                in_chest += count.0;
            }
        }
    }
    let records = players.records.lock();
    let inventory = &records[&player_uuid()].inventory;
    let diamonds = inventory.iter().filter(|item| item.item_id == DIAMOND);
    (in_chest, diamonds.map(|item| item.count).sum())
}

/// Has the player's three diamonds in the chest at (18, 20, 1) or in its hand.
fn put_diamonds(live: &mut Live, in_chest: bool) {
    let (chest, player) = if in_chest {
        ("diamond 3", "stone 1")
    } else {
        ("stone 1", "diamond 3")
    };
    live.run(&format!(
        "replaceitem block 18 20 1 slot.container 4 {chest}"
    ));
    live.run(&format!("replaceitem entity @a slot.hotbar 0 {player}"));
}

/// The diamonds storage has when a player puts its three into a chest, or takes them
/// out, and leaves, and the server is killed: at once, or after the next `pass`.
async fn diamonds_after_a_leave_and_a_kill(into_chest: bool, pass: bool) -> u8 {
    let store = Arc::new(TestWorld::default());
    let players = Arc::new(TestPlayers::default());
    let mut live = Live::new(store.clone());
    live.world()
        .insert_resource(PlayerProviderResource(players.clone()));
    for x in [0, 1] {
        live.load_chunk(x, 0);
    }
    live.join().await;
    live.set_block(18, "chest");
    put_diamonds(&mut live, !into_chest);
    live.pass().await;
    let before = if into_chest { (0, 3) } else { (3, 0) };
    assert_eq!(stored_diamonds(&store, &players), before);

    put_diamonds(&mut live, into_chest);
    live.events
        .try_send(NetworkEvent::Disconnected {
            session_id: SESSION,
            place: None,
        })
        .unwrap();
    live.tick().await;
    if pass {
        live.pass().await;
    }
    let (chest, player) = stored_diamonds(&store, &players);
    chest + player
}

/// The next pass saves the leaver and the chest in one tick.
#[test]
fn what_a_leaver_put_away_or_took_is_stored_once_after_the_next_pass() {
    on_big_stack(|| async {
        for into_chest in [true, false] {
            let stored = diamonds_after_a_leave_and_a_kill(into_chest, true).await;
            assert_eq!(stored, 3, "into the chest: {into_chest}");
        }
    });
}

/// Until then storage has both as the last pass left them.
#[test]
fn what_a_leaver_put_away_or_took_is_stored_once_after_a_kill_at_once() {
    on_big_stack(|| async {
        for into_chest in [true, false] {
            let stored = diamonds_after_a_leave_and_a_kill(into_chest, false).await;
            assert_eq!(stored, 3, "into the chest: {into_chest}");
        }
    });
}

/// Players and chunks are copied on different ticks, so an item may move from
/// one to the other in between.
#[test]
fn an_item_moved_during_a_pass_is_stored_once() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let players = Arc::new(TestPlayers::default());
        let mut live = Live::new(store.clone());
        live.world()
            .insert_resource(PlayerProviderResource(players.clone()));
        let chunks = [0, 1, 2].map(|x| live.load_chunk(x, 0));
        live.join().await;
        live.autosave().saves_per_tick = 1;
        live.set_block(18, "chest");
        for in_chest in [true, false] {
            let before = if in_chest { (3, 0) } else { (0, 3) };
            for ticks in 0..9 {
                put_diamonds(&mut live, in_chest);
                live.pass().await;
                assert_eq!(stored_diamonds(&store, &players), before);

                for chunk in chunks {
                    live.touch(chunk);
                }
                live.begin_pass().await;
                for _ in 0..ticks {
                    live.tick().await;
                }
                put_diamonds(&mut live, !in_chest);
                live.finish_pass().await;
                // The move may have come after the pass's closing tick.
                let (chest, player) = stored_diamonds(&store, &players);
                assert_eq!(chest + player, 3, "{ticks} ticks into the pass");
            }
        }
    });
}

/// Runs `change` in a pass at each of its first ticks: before the chunks that
/// changed hands are copied, between them, and after the players are.
async fn at_every_tick_of_a_pass(
    live: &mut Live,
    mut before: impl FnMut(&mut Live),
    mut change: impl FnMut(&mut Live),
    mut check: impl FnMut(&mut Live, usize),
) {
    let others = [1, 2].map(|x| live.load_chunk(x, 0));
    for ticks in 0..10 {
        before(live);
        live.pass().await;
        // These two have their turn with it, one a tick.
        for chunk in others {
            live.touch(chunk);
        }
        live.begin_pass().await;
        for _ in 0..ticks {
            live.tick().await;
        }
        change(live);
        live.finish_pass().await;
        check(live, ticks);
    }
}

/// How many of the stored mobs hold a diamond.
fn diamonds_with_mobs(store: &TestWorld) -> usize {
    const DIAMOND: &[u8] = b"minecraft:diamond";
    let stored = store.stored.lock();
    let holds = |nbt: &&Vec<u8>| nbt.windows(DIAMOND.len()).any(|bytes| bytes == DIAMOND);
    stored.records.values().filter(holds).count()
}

/// A mob is copied with its chunk, and players some ticks later. What passes
/// between them meanwhile has to be stored once.
#[test]
fn an_item_passed_between_a_player_and_a_mob_is_stored_once() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let players = Arc::new(TestPlayers::default());
        let mut live = Live::new(store.clone());
        live.world()
            .insert_resource(PlayerProviderResource(players.clone()));
        live.load_chunk(0, 0);
        live.join().await;
        live.autosave().saves_per_tick = 1;
        let cow = live.spawn_cow();
        let give = |live: &mut Live, to_mob: bool| {
            let (player, mob) = if to_mob {
                ("stone", "diamond")
            } else {
                ("diamond", "stone")
            };
            live.run(&format!("replaceitem entity @a slot.hotbar 0 {player} 1"));
            let item = format!("minecraft:{mob}");
            let item = crate::server::game::world_stack(live.world(), &item, 1).unwrap();
            let mut gear = MobEquipment::default();
            gear.set(GearSlot::Offhand, item, true);
            live.world().entity_mut(cow).insert(gear);
        };
        for to_mob in [true, false] {
            at_every_tick_of_a_pass(
                &mut live,
                |live| give(live, !to_mob),
                |live| give(live, to_mob),
                |_, ticks| {
                    let records = players.records.lock();
                    let inventory = &records[&player_uuid()].inventory;
                    let with_player = inventory
                        .iter()
                        .filter(|item| item.item_id == "minecraft:diamond")
                        .count();
                    assert_eq!(
                        with_player + diamonds_with_mobs(&store),
                        1,
                        "to the mob: {to_mob}, {ticks} ticks into the pass"
                    );
                },
            )
            .await;
        }
    });
}

/// Its loot may be with a player when the players are saved.
#[test]
fn a_mob_killed_during_a_pass_is_not_stored_beside_its_loot() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.load_chunk(0, 0);
        live.autosave().saves_per_tick = 1;
        let kill = |live: &mut Live| {
            for cow in live.mobs() {
                live.world().entity_mut(cow).insert(Dead);
            }
        };
        // A kill after the closing tick is for the next pass.
        let too_late = std::cell::Cell::new(false);
        at_every_tick_of_a_pass(
            &mut live,
            |live| {
                kill(live);
                live.spawn_cow();
            },
            |live| {
                let pass = &live.autosave().pass;
                let copying = pass
                    .as_ref()
                    .is_some_and(|pass| pass.stage == Stage::Chunks);
                too_late.set(!copying);
                kill(live);
            },
            |_, ticks| {
                // Its loot may lie beside it.
                let stored = store.stored.lock();
                let cow = |nbt: &&Vec<u8>| nbt.windows(13).any(|bytes| bytes == b"minecraft:cow");
                let stored = stored.records.values().filter(cow).count();
                let expected = usize::from(too_late.get());
                assert_eq!(stored, expected, "{ticks} ticks into the pass");
            },
        )
        .await;
    });
}

/// A knot is no mob, stands still, and is all there is in its chunk.
#[test]
fn a_leash_knot_is_saved_once() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunk = live.load_chunk(0, 0);
        live.touch(chunk);
        only_autosave(live.world());
        assert_eq!(store.started(), 1);
        let knot = knot::tie(live.world(), IVec3::new(1, 20, 1));
        for _ in 0..3 {
            only_autosave(live.world());
            assert_eq!(store.actors((0, 0)).len(), 1);
            assert_eq!(store.started(), 2, "it did not change");
        }
        live.world().despawn(knot);
        only_autosave(live.world());
        assert!(store.stored.lock().records.is_empty());
    });
}

/// Chunks that never stop changing neither make one tick copy all of them nor
/// keep the pass from ending.
#[test]
fn the_closing_tick_of_a_pass_is_bounded() {
    on_big_stack(|| async {
        const CHUNKS: usize = MAX_CLOSING_CHUNKS + 6;
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunks: Vec<Entity> = (0..CHUNKS as i32).map(|x| live.load_chunk(x, 5)).collect();
        live.autosave().saves_per_tick = MAX_WRITES_IN_FLIGHT;
        live.autosave().wait = Some(0);
        let mut most = 0;
        let started = Instant::now();
        loop {
            for &chunk in &chunks {
                live.touch(chunk);
            }
            live.tick().await;
            // Copied this tick: every chunk was touched before it.
            let copied = chunks.iter().filter(|&&chunk| !live.is_dirty(chunk));
            most = most.max(copied.count());
            if live.autosave().pass.is_none() {
                break;
            }
            assert!(started.elapsed() < DEADLINE, "the pass never ends");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(most, MAX_CLOSING_CHUNKS);
        assert!(!store.overlapped.load(Ordering::SeqCst));
    });
}

/// A view full of freshly generated terrain must not make edits wait.
#[test]
fn generated_chunks_nobody_touched_are_saved_after_the_edits() {
    on_big_stack(|| async {
        const GENERATED: usize = 60;
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.autosave().saves_per_tick = 1;
        for x in 0..GENERATED as i32 {
            live.load_chunk(x, 5);
        }
        live.load_chunk(0, 0);
        let chunks = |store: &TestWorld| store.stored.lock().chunks.len();
        live.set_block(1, "diamond_block");
        live.pass().await;
        assert_eq!(store.block(1), Some(live.block(1)));
        assert_eq!(chunks(&store), 1, "the pass is over without the others");

        // They follow until the next pass, which comes on time.
        live.set_block(1, "gold_block");
        live.tick_until("the next pass saves the edit", |live| {
            store.block(1) == Some(live.block(1))
        })
        .await;
        let after_one_interval = chunks(&store);
        assert!((2..GENERATED).contains(&after_one_interval));
        live.tick_until("all are saved", |_| chunks(&store) == GENERATED + 1)
            .await;
        assert_eq!(store.started(), GENERATED + 2, "each once");
    });
}

/// The files are ready to copy only when nothing writes to them any more, and
/// stay as they are until the resume.
#[test]
fn a_hold_waits_for_unload_writes_and_then_stops_them() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunk = live.load_chunk(0, 0);
        // What somebody placed would not be written by an unload.
        live.grow(1, "minecraft:diamond_block");
        let placed = live.block(1);
        store.stall(true);
        live.unload(chunk);
        live.run("save hold");
        for _ in 0..40 {
            live.tick().await;
        }
        assert!(
            !live.console("save query").is_success(),
            "a write is in flight"
        );
        store.stall(false);
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        assert_eq!(store.block(1), Some(placed));

        let [clean, edited] = [(0, 0), (1, 0)].map(|(x, z)| live.load_chunk(x, z));
        live.set_block(17, "gold_block");
        let placed = live.block(17);
        let started = store.started();
        live.expire(clean);
        live.expire(edited);
        for _ in 0..40 {
            live.tick().await;
        }
        assert_eq!(store.started(), started, "nothing is written while held");
        assert!(live.world().get_entity(edited).is_ok());
        assert!(
            live.world().get_entity(clean).is_err(),
            "a chunk that needs no write unloads"
        );
        live.run("save resume");
        live.tick_until("the chunk unloads", |live| {
            live.world().get_entity(edited).is_err()
        })
        .await;
        live.tick_until("and is written", |_| store.block(17) == Some(placed))
            .await;
    });
}

/// Holds the save and ticks until the files are ready to be copied.
async fn hold(live: &mut Live) {
    live.run("save hold");
    live.tick_until("the files are ready", |live| {
        live.console("save query").is_success()
    })
    .await;
}

/// While its files are held a database does not tidy up, so a hold that is
/// never ended would make it grow and slow down until the server stops.
#[test]
fn every_way_out_of_a_hold_releases_the_files() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let held = || store.held.load(Ordering::SeqCst);
        let mut live = Live::new(store.clone());
        hold(&mut live).await;
        assert!(held(), "the files are ready only once they rest");
        live.run("save resume");
        live.tick_until("the resume releases them", |_| !held())
            .await;

        // Held again before the last hold was released.
        hold(&mut live).await;
        live.run("save resume");
        live.run("save hold");
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        assert!(held());
        // It ends by itself.
        live.autosave().max_waiting = 0;
        live.tick_until("its end releases them", |_| !held()).await;
        live.autosave().max_waiting = MAX_WAITING_CHUNKS;
        live.finish_pass().await;

        // Resumed while the database still finishes its work.
        store.stall(true);
        live.run("save hold");
        live.tick_until("the files come to rest", |live| {
            let pass = &live.autosave().pass;
            pass.as_ref().is_some_and(|pass| pass.stage == Stage::Rest)
        })
        .await;
        live.run("save resume");
        for _ in 0..5 {
            live.tick().await;
        }
        let holds = store.holds.load(Ordering::SeqCst);
        store.stall(false);
        let undone = |live: &mut Live| {
            store.holds.load(Ordering::SeqCst) > holds && live.autosave().writes == 0
        };
        live.tick_until("the files are held, too late", undone)
            .await;
        live.finish_pass().await;
        live.tick_until("and released", |_| !held()).await;

        // The database fails.
        let holds = store.holds.load(Ordering::SeqCst);
        store.refuse(true);
        live.run("save hold");
        live.tick_until("the hold fails and is undone", |live| {
            let tried = store.holds.load(Ordering::SeqCst) > holds;
            let ended = live.autosave().pass.is_none() && live.autosave().writes == 0;
            tried && ended && !held()
        })
        .await;
        assert!(!live.console("save query").is_success(), "not ready");
        store.refuse(false);
        live.tick_until("the hold is tried again", |live| {
            live.console("save query").is_success()
        })
        .await;
        assert!(held());

        // The server stops. Its last writes are no longer part of the hold.
        live.load_chunk(0, 0);
        live.set_block(1, "diamond_block");
        before_final_save(live.world()).await;
        assert!(!held());
        assert_eq!(live.server.save_all_chunks().await.failed, 0);
    });
}

/// A backup copies the listed files while players load chunks, which makes
/// LevelDB merge files and delete the old ones.
#[test]
fn a_leveldb_world_does_not_change_on_disk_during_a_hold() {
    const COLUMNS: i32 = 64;
    on_big_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        // Saved and merged by a clean stop, then two columns once more: the
        // next start makes a table of them that spans all the others.
        for columns in [(0..COLUMNS).collect(), vec![0, COLUMNS - 1]] {
            let stops = columns.len() > 2;
            let mut live = Live::on_disk(directory.path()).await;
            for x in columns {
                let chunk = live.load_chunk(x, 5);
                live.touch(chunk);
            }
            live.pass().await;
            if stops {
                before_final_save(live.world()).await;
                assert!(live.server.save_and_close_storage().await.is_clean());
            }
        }
        let mut live = Live::on_disk(directory.path()).await;
        hold(&mut live).await;
        let files = || {
            let database = std::fs::read_dir(directory.path().join("db")).unwrap();
            let database = database.map(|entry| entry.unwrap().path());
            let files = database.filter(|path| !path.ends_with("LOCK"));
            files
                .chain([directory.path().join("level.dat")])
                .map(|path| (path.clone(), std::fs::read(path).unwrap()))
                .collect::<BTreeMap<_, _>>()
        };
        let before = files();
        let provider = live.world().resource::<ChunkManager>().provider().unwrap();
        for _ in 0..3 {
            for x in 0..COLUMNS {
                let column = provider.load_column(ChunkPos::new(x, 5), 0).await;
                assert!(column.unwrap().is_some());
            }
            for _ in 0..20 {
                live.tick().await;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(files() == before, "a file changed");

        // A stop during a hold waits for nothing.
        before_final_save(live.world()).await;
        assert!(live.server.save_and_close_storage().await.is_clean());
    });
}

/// Players who explore during a backup leave thousands of generated chunks
/// behind in a minute. They are neither written nor worth ending the hold for.
#[test]
fn generated_chunks_nobody_touched_unload_during_a_hold_without_a_write() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.autosave().max_waiting = 2;
        live.run("save hold");
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        let untouched: Vec<Entity> = (0..20).map(|x| live.load_chunk(x, 5)).collect();
        let edited = live.load_chunk(0, 0);
        live.set_block(1, "diamond_block");
        let placed = live.block(1);
        for &chunk in untouched.iter().chain([&edited]) {
            live.expire(chunk);
        }
        live.tick_until("the untouched ones unload", |live| {
            let world = live.world();
            untouched
                .iter()
                .all(|&chunk| world.get_entity(chunk).is_err())
        })
        .await;
        for _ in 0..20 {
            live.tick().await;
        }
        assert!(live.world().get_entity(edited).is_ok());
        assert_eq!(live.world().resource::<UnloadWritesPaused>().waiting, 1);
        assert!(live.console("save query").is_success(), "still held");
        assert_eq!(store.started(), 0, "nothing is written while held");

        live.run("save resume");
        live.tick_until("the edit is written", |_| store.block(1) == Some(placed))
            .await;
        assert_eq!(store.stored.lock().chunks.len(), 1);
    });
}

/// Nobody is told by the world itself that it is not being saved, and memory
/// is not endless.
#[test]
fn a_forgotten_hold_is_reported_and_ends_before_memory_does() {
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
        live.autosave().max_waiting = 2;
        live.run("save hold");
        live.tick_until("the files are ready", |live| {
            live.console("save query").is_success()
        })
        .await;
        live.autosave().held_for = HOLD_WARNING_TICKS - 1;
        live.tick().await;
        assert_eq!(log.lines_with("`/save hold` is on for 5 minutes"), 1);

        let chunks = [0, 1].map(|x| live.load_chunk(x, 0));
        for (chunk, x) in chunks.into_iter().zip([1, 17]) {
            live.set_block(x, "diamond_block");
            live.expire(chunk);
            live.tick().await;
        }
        live.tick_until("both are written", |_| {
            store.block(1).is_some() && store.block(17).is_some()
        })
        .await;
        assert_eq!(log.lines_with("`/save hold` ended by itself"), 1);
        assert!(!live.console("save query").is_success(), "no longer held");
        assert!(!live.console("save resume").is_success());
    });
}
