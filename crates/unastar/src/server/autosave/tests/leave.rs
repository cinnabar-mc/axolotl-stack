//! Players who leave: what they carry is written in one tick with the chunks
//! they gave it to or took it from, however they left and wherever their
//! account goes meanwhile.

use super::*;
use crate::server::connect::player_data;
use crate::server::game::roster::AccountLease;

/// A server with a player whose first save has it on hotbar slot 0.
async fn with_player() -> (Live, Arc<TestWorld>, Arc<TestPlayers>, Entity) {
    let store = Arc::new(TestWorld::default());
    let players = Arc::new(TestPlayers::default());
    let mut live = Live::new(store.clone());
    live.world()
        .insert_resource(PlayerProviderResource(players.clone()));
    for x in [0, 1] {
        live.load_chunk(x, 0);
    }
    let player = live.join().await;
    live.pass().await;
    (live, store, players, player)
}

fn leave(live: &mut Live) {
    let left = NetworkEvent::Disconnected {
        session_id: SESSION,
        place: None,
    };
    live.events.try_send(left).unwrap();
}

/// Selects `slot`, which its record shows, and leaves.
async fn leave_with_slot(live: &mut Live, slot: u8) {
    let online = live.world().resource::<OnlinePlayers>();
    let player = online.get(SESSION).expect("it plays").entity();
    live.world().get_mut::<HeldSlot>(player).unwrap().0 = slot;
    leave(live);
    live.tick().await;
    assert!(
        live.world()
            .resource::<OnlinePlayers>()
            .get(SESSION)
            .is_none()
    );
}

fn stored_slot(players: &TestPlayers) -> Option<u8> {
    let records = players.records.lock();
    records.get(&player_uuid()).map(|record| record.held_slot)
}

fn left_behind(live: &mut Live) -> usize {
    live.world().resource::<OnlineRoster>().left_behind_count()
}

/// The account logs in with session `session`: its lease and the slot its record
/// shows.
async fn log_in(live: &mut Live, players: &TestPlayers, session: SessionId) -> (AccountLease, u8) {
    let roster = live.world().resource::<OnlineRoster>().clone();
    let lease = roster.lease(session, player_uuid()).expect("it left");
    let left = lease.left_behind();
    let record = player_data(left.as_deref(), Some(players), player_uuid()).await;
    let slot = record.unwrap().expect("a record").held_slot;
    (lease, slot)
}

/// The record waits for the pass, and a login finds it there and then in
/// storage.
#[test]
fn a_leaver_is_written_by_the_next_pass_and_found_before_it() {
    on_big_stack(|| async {
        let (mut live, _, players, _) = with_player().await;
        leave_with_slot(&mut live, 5).await;
        assert_eq!(stored_slot(&players), Some(0), "as of the last pass");
        let (lease, slot) = log_in(&mut live, &players, 6).await;
        assert_eq!(slot, 5);

        // The login takes its time.
        live.pass().await;
        assert_eq!(stored_slot(&players), Some(5));
        assert_eq!(left_behind(&mut live), 0);
        drop(lease);
        assert_eq!(log_in(&mut live, &players, 7).await.1, 5);
    });
}

/// Until storage has it, the record is all there is.
#[test]
fn a_leaver_the_disk_has_no_room_for_is_kept() {
    on_big_stack(|| async {
        let (mut live, _, players, _) = with_player().await;
        players.refusing.store(true, Ordering::SeqCst);
        leave_with_slot(&mut live, 5).await;
        for _ in 0..2 {
            live.pass().await;
            assert_eq!(stored_slot(&players), Some(0));
            assert_eq!(log_in(&mut live, &players, 6).await.1, 5);
        }
        players.refusing.store(false, Ordering::SeqCst);
        live.pass().await;
        assert_eq!(stored_slot(&players), Some(5));
        assert_eq!(left_behind(&mut live), 0);
    });
}

/// It joins again and leaves again before a slow write of what it left with
/// first ends. That write must not make the server forget the second record.
#[test]
fn a_second_leave_outlives_the_write_of_the_first() {
    on_big_stack(|| async {
        let (mut live, _, players, _) = with_player().await;
        leave_with_slot(&mut live, 5).await;
        players.slow.store(true, Ordering::SeqCst);
        live.begin_pass().await;
        live.tick_until("the leaver is being written", |_| {
            !players.slow.load(Ordering::SeqCst)
        })
        .await;
        live.join().await;
        assert_eq!(left_behind(&mut live), 0, "it plays");
        leave_with_slot(&mut live, 7).await;
        live.finish_pass().await;
        assert_eq!(stored_slot(&players), Some(5));
        assert_eq!(log_in(&mut live, &players, 6).await.1, 7);
        live.pass().await;
        assert_eq!(stored_slot(&players), Some(7));
    });
}

/// A backup may copy the players as well: they stay as the world is.
#[test]
fn a_leaver_waits_for_the_end_of_a_hold() {
    on_big_stack(|| async {
        let (mut live, _, players, _) = with_player().await;
        hold(&mut live).await;
        leave_with_slot(&mut live, 5).await;
        for _ in 0..60 {
            live.tick().await;
        }
        assert_eq!(stored_slot(&players), Some(0), "nothing is written");
        assert_eq!(log_in(&mut live, &players, 6).await.1, 5);
        live.run("save resume");
        live.tick_until("the resume writes it", |_| stored_slot(&players) == Some(5))
            .await;
        live.finish_pass().await;

        // Those who leave during a hold take memory, like chunks.
        live.join().await;
        live.pass().await;
        hold(&mut live).await;
        live.autosave().max_waiting = 1;
        for _ in 0..5 {
            live.tick().await;
        }
        assert!(live.console("save query").is_success(), "still held");
        leave_with_slot(&mut live, 3).await;
        live.tick_until("the hold ends and writes it", |_| {
            stored_slot(&players) == Some(3)
        })
        .await;
    });
}

#[test]
fn a_stop_writes_who_left_before_it() {
    on_big_stack(|| async {
        let (mut live, _, players, _) = with_player().await;
        leave_with_slot(&mut live, 5).await;
        before_final_save(live.world()).await;
        let stopped = live.server.save_and_close_storage().await;
        assert!(stopped.is_clean());
        assert_eq!(stopped.players_saved, 1);
        assert_eq!(stored_slot(&players), Some(5));
    });
}

/// Without an interval no pass would come: the leaver asks for one, and while
/// storage fails for more.
#[test]
fn a_leaver_asks_for_a_pass_when_none_is_due() {
    on_big_stack(|| async {
        let (mut live, _, players, _) = with_player().await;
        live.autosave().interval = None;
        live.autosave().wait = None;
        players.refusing.store(true, Ordering::SeqCst);
        leave_with_slot(&mut live, 5).await;
        live.tick_until("a pass fails", |live| {
            let autosave = live.autosave();
            autosave.pass.is_none() && !autosave.reported.is_empty()
        })
        .await;
        assert_eq!(live.autosave().wait, Some(HOLD_RETRY_TICKS));
        players.refusing.store(false, Ordering::SeqCst);
        live.autosave().wait = Some(0);
        live.tick_until("it is written", |_| stored_slot(&players) == Some(5))
            .await;
        live.finish_pass().await;
        assert_eq!(live.autosave().wait, None, "nobody waits any more");
    });
}

/// The connection ends before the first tick that knows of it.
#[test]
fn a_player_who_joins_and_leaves_in_one_tick_is_kept() {
    on_big_stack(|| async {
        let players = Arc::new(TestPlayers::default());
        let mut live = Live::new(Arc::new(TestWorld::default()));
        live.world()
            .insert_resource(PlayerProviderResource(players.clone()));
        live.load_chunk(0, 0);
        live.queue_join();
        leave(&mut live);
        live.tick().await;
        assert_eq!(left_behind(&mut live), 1);
        live.pass().await;
        assert_eq!(stored_slot(&players), Some(0));
    });
}

/// Nobody keeps the chest's chunk loaded any more, and its own write would have
/// the chest without the player.
#[test]
fn a_chest_a_leaver_used_waits_for_the_pass() {
    on_big_stack(|| async {
        for into_chest in [true, false] {
            let (mut live, store, players, _) = with_player().await;
            live.set_block(18, "chest");
            put_diamonds(&mut live, !into_chest);
            live.pass().await;
            put_diamonds(&mut live, into_chest);
            leave(&mut live);
            live.tick().await;
            let chunk = live.load_chunk(1, 0);
            live.expire(chunk);
            for _ in 0..20 {
                process_chunk_unloads(live.world());
            }
            live.world().resource_mut::<ColumnLoads>().wait_for_saves();
            let stored = || {
                let (chest, player) = stored_diamonds(&store, &players);
                chest + player
            };
            assert!(live.world().get_entity(chunk).is_ok(), "it waits");
            assert_eq!(stored(), 3, "after a crash now, into: {into_chest}");
            live.pass().await;
            assert_eq!(stored(), 3, "after the pass, into: {into_chest}");
            live.tick_until("the chunk unloads", |live| {
                live.world().get_entity(chunk).is_err()
            })
            .await;
            live.world().resource_mut::<ColumnLoads>().wait_for_saves();
            assert_eq!(stored(), 3, "after the unload, into: {into_chest}");
        }
    });
}

/// Every player who travels leaves chunks behind in which grass grew or water
/// flowed. They unload with a write of their own.
#[test]
fn a_chunk_that_changed_by_itself_does_not_wait() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        let chunk = live.load_chunk(0, 0);
        live.world()
            .get_mut::<ChunkStateFlags>(chunk)
            .unwrap()
            .set_ticking(true);
        // The liquids start with the first tick; water set before it stands still.
        crate::server::game::chunk_work::tick_chunks(live.world());
        // Water a command sets stays until something beside it changes.
        live.run("setblock 8 16 8 water");
        live.run("setblock 8 17 8 stone");
        let is_exchanged = |live: &mut Live| {
            let flags = live.world().get::<ChunkStateFlags>(chunk).unwrap();
            flags.is_exchanged()
        };
        assert!(is_exchanged(&mut live), "somebody put it there");
        only_autosave(live.world());
        let started = Instant::now();
        while !live.is_dirty(chunk) {
            assert!(started.elapsed() < DEADLINE, "the water never flows");
            let world = live.world();
            world
                .resource_mut::<crate::ecs::resources::TickCounter>()
                .current += 1;
            crate::server::game::chunk_work::tick_chunks(world);
        }
        assert!(!is_exchanged(&mut live));
        let writes = store.started();
        live.unload(chunk);
        live.world().resource_mut::<ColumnLoads>().wait_for_saves();
        assert_eq!(store.started(), writes + 1);
    });
}
