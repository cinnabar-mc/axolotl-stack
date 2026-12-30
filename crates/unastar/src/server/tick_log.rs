//! The tick log of a benchmark (`--bench-out`): a JSON line per tick, saying what the tick
//! cost and what the players were sent, and the summary of such a file (`--bench-summary`).
//!
//! A line is made after the tick was timed, so it is in no `mspt_ms`, and written by a
//! thread of its own, so no tick waits for the disk.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use serde::{Deserialize, Serialize};

use super::runtime::TICK_DURATION;
use crate::dimension::{Dimension, OnlinePlayers, worlds};
use crate::ecs::TickStages;
use crate::entity::components::{PlayerSession, RuntimeId};
use crate::network::{Sent, SessionId, Traffic};
use crate::world::ecs::ChunkManager;

/// One line. What was sent, dropped or skipped counts from the line before.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TickRecord {
    pub tick: u64,
    /// The whole tick of the server loop.
    pub mspt_ms: f64,
    /// `mspt_ms` by stage, a stage of several dimensions together.
    pub stages_ms: BTreeMap<Cow<'static, str>, f64>,
    /// Loaded actors that are no players.
    pub entities_total: usize,
    pub players_online: usize,
    pub chunks_loaded: usize,
    /// `LevelChunk`s in the batches of `wire_bytes_out`.
    pub chunks_sent: u64,
    /// Bytes of the batches the transport took, joins included, compressed and encrypted,
    /// without what the transport adds.
    pub wire_bytes_out: u64,
    /// Packets a full outbound queue lost. Those that are sent again by themselves, such as
    /// changed blocks, are not among them.
    pub packets_dropped: u64,
    /// Ticks the loop left out before this one, because it was late.
    pub skipped_ticks: u64,
}

/// When the parts of one tick of the server loop began.
pub(super) struct TickTimes {
    /// When the tick should have begun.
    pub due: tokio::time::Instant,
    pub start: Instant,
    /// The dimensions' schedules.
    pub game: Instant,
    pub plugins: Instant,
    pub saving: Instant,
    /// From `start` to the end.
    pub took: Duration,
}

/// Lines that may wait for the disk: a minute of them. A log that falls further behind ends,
/// because one with holes would be summed up wrong.
const WAITING: usize = 1200;

/// The log of a running server. Dropping it waits until every line it took is in the file.
pub(super) struct TickLog {
    /// `None` once the log ended.
    lines: Option<SyncSender<TickRecord>>,
    writer: Option<JoinHandle<()>>,
    traffic: Arc<Traffic>,
    /// When the last tick should have begun.
    due: Option<tokio::time::Instant>,
    /// What each session had dropped by the last line.
    dropped: HashMap<SessionId, u32>,
}

impl Drop for TickLog {
    fn drop(&mut self) {
        self.lines = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

impl TickLog {
    /// Replaces the file at `path`.
    pub fn create(path: &Path) -> io::Result<Self> {
        let file = File::create(path)?;
        Self::start(WAITING, move |records| {
            let cut = |file: &mut File, len| file.set_len(len);
            if let Err(error) = write_lines(file, cut, records) {
                tracing::error!(%error, "Cannot write the tick log");
            }
        })
    }

    /// A log whose lines `write` takes in a thread of its own; `waiting` of them may wait.
    fn start(
        waiting: usize,
        write: impl FnOnce(Receiver<TickRecord>) + Send + 'static,
    ) -> io::Result<Self> {
        let (lines, records) = sync_channel(waiting);
        let writer = std::thread::Builder::new().name("tick log".into());
        Ok(Self {
            lines: Some(lines),
            writer: Some(writer.spawn(move || write(records))?),
            traffic: Arc::default(),
            due: None,
            dropped: HashMap::new(),
        })
    }

    /// Where the connections count what they send.
    pub fn traffic(&self) -> Arc<Traffic> {
        self.traffic.clone()
    }

    /// Hands the line of `tick` to the writer, unless the log ended.
    pub fn record(&mut self, tick: u64, times: &TickTimes, world: &World) {
        if self.lines.is_some() {
            let record = self.measure(tick, times, world);
            self.send(record);
        }
    }

    /// The log ends with the first line that finds no room. Nobody waits for the writer
    /// here: it goes on with what it was given, until the log is dropped.
    fn send(&mut self, record: TickRecord) {
        let Some(lines) = &self.lines else {
            return;
        };
        let why = match lines.try_send(record) {
            Ok(()) => return,
            Err(TrySendError::Full(_)) => "the disk is too slow for it",
            Err(TrySendError::Disconnected(_)) => "it could not be written",
        };
        tracing::error!(why, "The tick log ends here");
        self.lines = None;
    }

    fn measure(&mut self, tick: u64, times: &TickTimes, world: &World) -> TickRecord {
        let Sent { chunks, wire_bytes } = self.traffic.take();
        let actors = |world: &World| {
            let query = world.try_query_filtered::<(), With<RuntimeId>>();
            query.map_or(0, |mut actors| actors.iter(world).count())
        };
        let loaded = |world: &World| world.get_resource().map_or(0, ChunkManager::len);
        TickRecord {
            tick,
            mspt_ms: ms(times.took),
            stages_ms: stages(times, world),
            entities_total: worlds(world).map(actors).sum(),
            players_online: world.get_resource().map_or(0, OnlinePlayers::len),
            chunks_loaded: worlds(world).map(loaded).sum(),
            chunks_sent: chunks,
            wire_bytes_out: wire_bytes,
            packets_dropped: self.dropped(world),
            skipped_ticks: self.skipped(times.due),
        }
    }

    fn dropped(&mut self, world: &World) -> u64 {
        let mut dropped = HashMap::new();
        for world in worlds(world) {
            if let Some(mut sessions) = world.try_query::<&PlayerSession>() {
                let sessions = sessions.iter(world);
                dropped.extend(sessions.map(|one| (one.session_id, one.packets_dropped())));
            }
        }
        let before = std::mem::replace(&mut self.dropped, dropped);
        let since = |(id, now): (&SessionId, &u32)| {
            u64::from(now.wrapping_sub(before.get(id).copied().unwrap_or(0)))
        };
        self.dropped.iter().map(since).sum()
    }

    fn skipped(&mut self, due: tokio::time::Instant) -> u64 {
        let Some(last) = self.due.replace(due) else {
            return 0;
        };
        let ticks = due.duration_since(last).div_duration_f64(TICK_DURATION);
        (ticks.round() as u64).saturating_sub(1)
    }
}

/// Writes each record as a line, whole or not at all: after a failed write `cut` shortens
/// `out` to the lines before it.
fn write_lines<W: Write>(
    mut out: W,
    cut: impl Fn(&mut W, u64) -> io::Result<()>,
    records: impl IntoIterator<Item = TickRecord>,
) -> io::Result<()> {
    let mut line = Vec::new();
    let mut whole = 0;
    for record in records {
        line.clear();
        serde_json::to_writer(&mut line, &record)?;
        line.push(b'\n');
        if let Err(error) = out.write_all(&line) {
            // Where that fails too, the first error says more.
            let _ = cut(&mut out, whole);
            return Err(error);
        }
        whole += line.len() as u64;
    }
    out.flush()
}

/// Milliseconds, to the microsecond.
fn ms(time: Duration) -> f64 {
    (time.as_secs_f64() * 1e6).round() / 1e3
}

/// The dimensions tick in order. A resting dimension still has marks from an older tick.
pub(super) fn game_stages(world: &World, start: Instant) -> TickStages {
    let mut marks = TickStages::default();
    marks.mark_at("schedule start", start);
    let mut ticked: Vec<&World> = worlds(world).collect();
    ticked.sort_unstable_by_key(|world| Dimension::of(world));
    for world in ticked {
        marks.extend_since(world.resource::<TickStages>(), start);
    }
    marks
}

/// Round only after adding all intervals of a stage.
fn stages(times: &TickTimes, world: &World) -> BTreeMap<Cow<'static, str>, f64> {
    let mut marks = game_stages(world, times.game);
    marks.mark_at("plugins", times.plugins);
    marks.mark_at("saving", times.saving);
    let mut totals = marks.totals(times.start + times.took);
    totals.insert(
        "network events",
        times.game.saturating_duration_since(times.start),
    );
    totals
        .into_iter()
        .map(|(name, time)| (Cow::Borrowed(name), ms(time)))
        .collect()
}

/// Nearest rank for a non-empty sorted series and a percentage from 1 to 100.
fn nearest_rank<T: Copy>(sorted: &[T], percent: usize) -> T {
    sorted[(sorted.len() * percent).div_ceil(100) - 1]
}

/// The lower median of a non-empty series of benchmark durations.
pub fn median(mut samples: Vec<Duration>) -> Duration {
    assert!(!samples.is_empty(), "median requires at least one sample");
    samples.sort_unstable();
    nearest_rank(&samples, 50)
}

/// Nearest-rank timings in milliseconds.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct TimingSummary {
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

impl TimingSummary {
    /// Sorts the samples in place and returns `None` for an empty series.
    pub fn of(samples: &mut [f64]) -> Option<Self> {
        samples.sort_unstable_by(f64::total_cmp);
        let max = *samples.last()?;
        Some(Self {
            p50: nearest_rank(samples, 50),
            p95: nearest_rank(samples, 95),
            p99: nearest_rank(samples, 99),
            max,
        })
    }
}

/// What a tick log says as a whole.
#[derive(Debug, PartialEq, Serialize)]
pub struct TickSummary {
    pub ticks: usize,
    pub skipped_ticks: u128,
    pub mspt_mean_ms: f64,
    pub mspt_p50_ms: f64,
    pub mspt_p95_ms: f64,
    pub mspt_p99_ms: f64,
    pub mspt_max_ms: f64,
    pub ticks_over_50ms: usize,
    /// A missing stage contributes no sample.
    pub stages_ms: BTreeMap<String, TimingSummary>,
    pub chunks_per_s: f64,
    pub wire_bytes_per_s: f64,
    pub packets_dropped: u128,
}

impl TickSummary {
    /// Sums up the tick log at `path`. A last line without its end does not count: the server
    /// was killed while it wrote it.
    pub fn read(path: &Path) -> Result<Self, String> {
        let at = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
        let mut file = BufReader::new(File::open(path).map_err(|error| at(&error))?);
        let mut records = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            let wrong = |error: String| at(&format!("line {}: {error}", records.len() + 1));
            let read = file.read_line(&mut line);
            read.map_err(|error| wrong(error.to_string()))?;
            if !line.ends_with('\n') {
                break;
            }
            let record = serde_json::from_str(&line);
            records.push(record.map_err(|error| wrong(error.to_string()))?);
        }
        Self::of(&records).ok_or_else(|| at(&"no ticks"))
    }

    /// `None` without a tick. The rates are over the time the ticks and the skipped ones
    /// were due in.
    pub fn of(records: &[TickRecord]) -> Option<Self> {
        let mut mspt: Vec<f64> = records.iter().map(|record| record.mspt_ms).collect();
        let times = TimingSummary::of(&mut mspt)?;
        let mut stages: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for record in records {
            for (name, &time) in &record.stages_ms {
                stages.entry(name).or_default().push(time);
            }
        }
        let stages_ms = stages
            .into_iter()
            .filter_map(|(name, mut samples)| {
                Some((name.to_owned(), TimingSummary::of(&mut samples)?))
            })
            .collect();
        // Wide enough for whatever a log says.
        let sum = |count: fn(&TickRecord) -> u64| -> u128 {
            records.iter().map(|record| u128::from(count(record))).sum()
        };
        let skipped_ticks = sum(|record| record.skipped_ticks);
        let seconds = (mspt.len() as u128 + skipped_ticks) as f64 * TICK_DURATION.as_secs_f64();
        Some(Self {
            ticks: mspt.len(),
            skipped_ticks,
            mspt_mean_ms: mspt.iter().sum::<f64>() / mspt.len() as f64,
            mspt_p50_ms: times.p50,
            mspt_p95_ms: times.p95,
            mspt_p99_ms: times.p99,
            mspt_max_ms: times.max,
            ticks_over_50ms: mspt
                .iter()
                .filter(|&&time| time > ms(TICK_DURATION))
                .count(),
            stages_ms,
            chunks_per_s: sum(|record| record.chunks_sent) as f64 / seconds,
            wire_bytes_per_s: sum(|record| record.wire_bytes_out) as f64 / seconds,
            packets_dropped: sum(|record| record.packets_dropped),
        })
    }
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::{McpePacket, TextPacket};

    use super::*;
    use crate::dimension::within;
    use crate::network::outbound;
    use crate::server::{GameServer, PlayerSpawnData, ServerConfig};
    use crate::world::WorldConfig;
    use crate::world::ecs::ChunkPosition;

    fn server() -> GameServer {
        GameServer::with_config(ServerConfig {
            world: WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        })
    }

    /// A log at a path of its own.
    fn log() -> (TickLog, tempfile::TempPath) {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        (TickLog::create(&path).unwrap(), path)
    }

    const EVENTS: Duration = Duration::from_millis(20);

    /// Runs a tick of `server` as the server loop does, after [`EVENTS`] of network events
    /// and before `leaving`, and returns its record.
    fn tick(
        log: &mut TickLog,
        server: &mut GameServer,
        leaving: impl FnOnce(&mut GameServer),
    ) -> TickRecord {
        let game = Instant::now();
        let start = game - EVENTS;
        server.tick();
        let plugins = Instant::now();
        let saving = Instant::now();
        leaving(server);
        let times = TickTimes {
            due: start.into(),
            start,
            game,
            plugins,
            saving,
            took: start.elapsed(),
        };
        log.measure(7, &times, server.ecs.world())
    }

    fn assert_adds_up(record: &TickRecord) {
        let sum: f64 = record.stages_ms.values().sum();
        let rounding = 0.001 * record.stages_ms.len() as f64;
        assert!(
            (sum - record.mspt_ms).abs() <= rounding,
            "{sum}: {record:?}"
        );
        assert_eq!(record.stages_ms["network events"], ms(EVENTS));
        for stage in ["schedule start", "packets", "chunks", "plugins", "saving"] {
            assert!(record.stages_ms.contains_key(stage), "{stage}: {record:?}");
        }
    }

    /// Every part of the tick is in one stage, and an earlier tick of a dimension that
    /// rests now is in none.
    #[test]
    fn the_stages_add_up_to_the_tick() {
        let mut server = server();
        within(server.ecs.world_mut(), Dimension::Nether, |world| {
            world.run_schedule(crate::ecs::DimensionTick);
        })
        .unwrap();
        let (mut log, _path) = log();
        for _ in 0..2 {
            assert_adds_up(&tick(&mut log, &mut server, |_| ()));
        }
    }

    /// Whoever leaves the Nether after the tick makes the worlds lie in another order than
    /// they ticked in.
    #[test]
    fn the_stages_add_up_when_a_player_leaves_the_nether() {
        let test = || {
            let runtime = tokio::runtime::Builder::new_current_thread().build();
            let runtime = runtime.unwrap();
            let _guard = runtime.enter();
            let mut server = server();
            let mut clients = Vec::new();
            for (session, dimension) in [(1, Dimension::Nether), (2, Dimension::TheEnd)] {
                let (outbound_tx, client) = outbound::channel(1 << 16);
                clients.push(client);
                let player = PlayerSpawnData {
                    session_id: session,
                    display_name: format!("player {session}"),
                    xuid: None,
                    uuid: None,
                    runtime_id: session as i64,
                    position: glam::DVec3::new(0.5, 70.0, 0.5),
                    saved_data: None,
                    outbound_tx,
                    chunk_radius: 1,
                };
                let spawned = server.in_dimension(dimension, |server| server.spawn_player(player));
                spawned.expect("it runs").expect("it spawns");
            }
            let (mut log, _path) = log();
            assert_adds_up(&tick(&mut log, &mut server, |_| ()));
            let record = tick(&mut log, &mut server, |server| {
                runtime.block_on(server.player_leaves(1));
            });
            let lie = worlds(server.ecs.world()).map(Dimension::of);
            assert!(!lie.is_sorted(), "the order the test is about");
            assert_eq!(record.players_online, 1);
            assert_adds_up(&record);
        };
        let thread = std::thread::Builder::new().stack_size(64 << 20);
        thread.spawn(test).unwrap().join().unwrap();
    }

    #[test]
    fn actors_and_chunks_of_every_dimension_count() {
        let mut server = server();
        let (mut log, _path) = log();
        let before = tick(&mut log, &mut server, |_| ());
        let after = tick(&mut log, &mut server, |server| {
            let spawn = |world: &mut World| {
                world.spawn(RuntimeId(900));
                let chunk = world.spawn_empty().id();
                let far = ChunkPosition::new(500, 500);
                world.resource_mut::<ChunkManager>().insert(far, chunk);
            };
            spawn(server.ecs.world_mut());
            within(server.ecs.world_mut(), Dimension::Nether, spawn).unwrap();
        });
        assert_eq!(after.entities_total, before.entities_total + 2);
        assert_eq!(after.chunks_loaded, before.chunks_loaded + 2);
    }

    #[test]
    fn ticks_the_loop_left_out_are_counted_once() {
        let (mut log, _path) = log();
        let start = tokio::time::Instant::now();
        let skipped =
            [0, 50, 100, 300, 350].map(|at| log.skipped(start + Duration::from_millis(at)));
        assert_eq!(skipped, [0, 0, 0, 3, 0]);
    }

    /// Each line has the drops since the one before, whoever joins and leaves meanwhile.
    #[test]
    fn dropped_packets_are_counted_once() {
        let (mut log, _path) = log();
        let mut world = World::new();
        let join = |world: &mut World, id| {
            let (tx, rx) = outbound::channel(1);
            let session = PlayerSession::new(id, "slow".into(), None, None, tx);
            (world.spawn(session).id(), rx)
        };
        let send = |world: &World, player, count| {
            for _ in 0..count {
                let packet = McpePacket::from(TextPacket::default());
                let _ = world.get::<PlayerSession>(player).unwrap().send(packet);
            }
        };
        let (first, _rx) = join(&mut world, 1);
        send(&world, first, 4);
        assert_eq!(log.dropped(&world), 3);
        assert_eq!(log.dropped(&world), 0);
        send(&world, first, 2);
        let (second, _rx) = join(&mut world, 2);
        send(&world, second, 2);
        assert_eq!(log.dropped(&world), 3);
        world.despawn(first);
        assert_eq!(log.dropped(&world), 0);
    }

    fn records(ticks: std::ops::RangeInclusive<u64>) -> Vec<TickRecord> {
        let record = |tick| TickRecord {
            tick,
            ..TickRecord::default()
        };
        ticks.map(record).collect()
    }

    fn read(text: &[u8]) -> Vec<TickRecord> {
        let text = std::str::from_utf8(text).unwrap();
        assert!(text.is_empty() || text.ends_with('\n'), "{text}");
        let lines = text.lines().map(serde_json::from_str);
        lines.collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn a_closed_log_has_every_line() {
        let (mut log, path) = log();
        for record in records(1..=1000) {
            log.send(record);
        }
        drop(log);
        assert_eq!(read(&std::fs::read(&path).unwrap()), records(1..=1000));
    }

    /// A disk that takes a few bytes at a time and is full after `room`.
    struct Disk {
        bytes: Vec<u8>,
        room: usize,
    }

    impl Write for Disk {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let taken = bytes.len().min(7).min(self.room - self.bytes.len());
            self.bytes.extend_from_slice(&bytes[..taken]);
            if taken == 0 {
                return Err(io::ErrorKind::StorageFull.into());
            }
            Ok(taken)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_full_disk_leaves_whole_lines() {
        let line = serde_json::to_vec(&records(1..=1)[0]).unwrap().len() + 1;
        for (room, lines) in [(0, 0), (line - 1, 0), (line * 3, 3), (line * 3 + 20, 3)] {
            let mut disk = Disk {
                bytes: Vec::new(),
                room,
            };
            let cut = |disk: &mut &mut Disk, len| {
                disk.bytes.truncate(len as usize);
                Ok(())
            };
            let error = write_lines(&mut disk, cut, records(1..=9)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::StorageFull);
            assert_eq!(read(&disk.bytes), records(1..=lines));
        }
    }

    /// A disk that falls behind ends the log and not the tick. What was taken before is still
    /// written when the server stops.
    #[test]
    fn a_disk_that_falls_behind_ends_the_log_after_what_it_took() {
        let (go_on, hangs) = std::sync::mpsc::channel::<()>();
        let written = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let disk = written.clone();
        let mut log = TickLog::start(2, move |records| {
            hangs.recv().unwrap();
            disk.lock().extend(records);
        })
        .unwrap();
        for record in records(1..=5) {
            log.send(record);
        }
        assert!(log.lines.is_none(), "the third line found no room");
        assert!(written.lock().is_empty(), "no line waited for the disk");
        // The disk goes on only once the server is stopping.
        let recovers = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            go_on.send(()).unwrap();
        });
        drop(log);
        assert_eq!(*written.lock(), records(1..=2));
        recovers.join().unwrap();
    }

    fn written(text: &str) -> tempfile::TempPath {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn lines(records: &[TickRecord]) -> String {
        let lines = records.iter().map(|r| serde_json::to_string(r).unwrap());
        lines.map(|line| line + "\n").collect()
    }

    #[test]
    fn a_log_is_summed_up() {
        let records: Vec<TickRecord> = (1..=99)
            .map(|tick| TickRecord {
                tick,
                mspt_ms: (100 - tick) as f64,
                chunks_sent: 2,
                wire_bytes_out: 1000,
                packets_dropped: u64::from(tick == 5),
                skipped_ticks: u64::from(tick == 9),
                ..TickRecord::default()
            })
            .collect();
        // 99 ticks and a skipped one are 5 seconds.
        let summary = TickSummary {
            ticks: 99,
            skipped_ticks: 1,
            mspt_mean_ms: 50.0,
            mspt_p50_ms: 50.0,
            mspt_p95_ms: 95.0,
            mspt_p99_ms: 99.0,
            mspt_max_ms: 99.0,
            ticks_over_50ms: 49,
            stages_ms: BTreeMap::new(),
            chunks_per_s: 198.0 / 5.0,
            wire_bytes_per_s: 99_000.0 / 5.0,
            packets_dropped: 1,
        };
        let whole = lines(&records);
        assert_eq!(TickSummary::read(&written(&whole)).unwrap(), summary);
        // The server was killed in the middle of the next line.
        let cut = whole + "{\"tick\":100,\"mspt";
        assert_eq!(TickSummary::read(&written(&cut)).unwrap(), summary);
    }

    #[test]
    fn huge_counts_are_summed_up() {
        let most = TickRecord {
            mspt_ms: 1.0,
            chunks_sent: u64::MAX,
            wire_bytes_out: u64::MAX,
            packets_dropped: u64::MAX,
            skipped_ticks: u64::MAX,
            ..TickRecord::default()
        };
        let path = written(&lines(&[most.clone(), most]));
        let summary = TickSummary::read(&path).unwrap();
        assert_eq!(summary.skipped_ticks, 2 * u128::from(u64::MAX));
        assert_eq!(summary.packets_dropped, 2 * u128::from(u64::MAX));
        assert!((summary.chunks_per_s - 20.0).abs() < 1e-9, "{summary:?}");
        let json = serde_json::to_string(&summary).unwrap();
        assert!(!json.contains("null"), "{json}");
    }

    #[test]
    fn a_log_that_is_none_is_refused() {
        for text in ["", "{\"tick\":1}"] {
            let error = TickSummary::read(&written(text)).unwrap_err();
            assert!(error.ends_with("no ticks"), "{error}");
        }
        let good = lines(&records(1..=1));
        let error = TickSummary::read(&written(&(good + "{\"tick\":2}\n"))).unwrap_err();
        assert!(error.contains("line 2: missing field"), "{error}");
    }
}
