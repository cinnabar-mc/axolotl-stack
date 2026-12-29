//! The tick log of a benchmark (`--bench-out`): a JSON line per tick, saying what the tick
//! cost and what the players were sent, and the summary of such a file (`--bench-summary`).
//!
//! A line is made and written after the tick was timed, so it is in no `mspt_ms`.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use serde::{Deserialize, Serialize};

use super::runtime::TICK_DURATION;
use crate::dimension::{OnlinePlayers, worlds};
use crate::ecs::TickStages;
use crate::entity::components::{PlayerSession, RuntimeId};
use crate::network::{SessionId, Traffic};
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
    /// `LevelChunk`s given to the connections.
    pub chunks_sent: u64,
    /// Bytes of the batches sent to players in play, compressed and encrypted, without what
    /// the transport adds.
    pub wire_bytes_out: u64,
    /// Packets that found a player's outbound queue full.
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

/// The file a running server writes its ticks to.
pub(super) struct TickLog {
    file: File,
    line: Vec<u8>,
    traffic: Arc<Traffic>,
    /// When the last tick should have begun.
    due: Option<tokio::time::Instant>,
    /// What each session had dropped by the last line.
    dropped: HashMap<SessionId, u32>,
}

impl TickLog {
    /// Replaces the file at `path`.
    pub fn create(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: File::create(path)?,
            line: Vec::new(),
            traffic: Arc::default(),
            due: None,
            dropped: HashMap::new(),
        })
    }

    /// Where the connections count what they send.
    pub fn traffic(&self) -> Arc<Traffic> {
        self.traffic.clone()
    }

    /// Writes the line of `tick`, whole: a server that is killed leaves no half of one.
    pub fn record(&mut self, tick: u64, times: &TickTimes, world: &World) -> io::Result<()> {
        let (chunks_sent, wire_bytes_out) = self.traffic.take();
        let actors = |world: &World| {
            let query = world.try_query_filtered::<(), With<RuntimeId>>();
            query.map_or(0, |mut actors| actors.iter(world).count())
        };
        let chunks = |world: &World| world.get_resource().map_or(0, ChunkManager::len);
        let record = TickRecord {
            tick,
            mspt_ms: ms(times.took),
            stages_ms: stages(times, world),
            entities_total: worlds(world).map(actors).sum(),
            players_online: world.get_resource().map_or(0, OnlinePlayers::len),
            chunks_loaded: worlds(world).map(chunks).sum(),
            chunks_sent,
            wire_bytes_out,
            packets_dropped: self.dropped(world),
            skipped_ticks: self.skipped(times.due),
        };
        self.line.clear();
        serde_json::to_writer(&mut self.line, &record)?;
        self.line.push(b'\n');
        self.file.write_all(&self.line)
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

/// Milliseconds, to the microsecond.
fn ms(time: Duration) -> f64 {
    (time.as_secs_f64() * 1e6).round() / 1e3
}

/// Where the time of a tick went. The dimensions tick one after the other, so their marks
/// follow each other too; a dimension that rested still has those of an earlier tick.
fn stages(times: &TickTimes, world: &World) -> BTreeMap<Cow<'static, str>, f64> {
    let mut marks = TickStages::default();
    marks.mark_at("network events", times.start);
    // Until the first stage: long when a dimension ticks for the first time.
    marks.mark_at("schedule start", times.game);
    for world in worlds(world) {
        marks.extend_since(world.resource::<TickStages>(), times.game);
    }
    marks.mark_at("plugins", times.plugins);
    marks.mark_at("saving", times.saving);
    let mut stages: BTreeMap<_, Duration> = BTreeMap::new();
    for (name, time) in marks.durations(times.start + times.took) {
        *stages.entry(Cow::Borrowed(name)).or_default() += time;
    }
    let stages = stages.into_iter();
    stages.map(|(name, time)| (name, ms(time))).collect()
}

/// What a tick log says as a whole.
#[derive(Debug, PartialEq, Serialize)]
pub struct TickSummary {
    pub ticks: usize,
    pub skipped_ticks: u64,
    pub mspt_mean_ms: f64,
    pub mspt_p50_ms: f64,
    pub mspt_p99_ms: f64,
    pub mspt_max_ms: f64,
    pub chunks_per_s: f64,
    pub wire_bytes_per_s: f64,
    pub packets_dropped: u64,
}

impl TickSummary {
    /// Sums up the tick log at `path`.
    pub fn read(path: &Path) -> Result<Self, String> {
        let at = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
        let file = File::open(path).map_err(|error| at(&error))?;
        let mut records = Vec::new();
        for (index, line) in BufReader::new(file).lines().enumerate() {
            let record = line
                .map_err(|error| error.to_string())
                .and_then(|line| serde_json::from_str(&line).map_err(|error| error.to_string()))
                .map_err(|error| at(&format!("line {}: {error}", index + 1)))?;
            records.push(record);
        }
        Self::of(&records).ok_or_else(|| at(&"no ticks"))
    }

    /// `None` without a tick. The rates are over the time the ticks and the skipped ones
    /// were due in.
    pub fn of(records: &[TickRecord]) -> Option<Self> {
        let mut mspt: Vec<f64> = records.iter().map(|record| record.mspt_ms).collect();
        mspt.sort_by(f64::total_cmp);
        let max = *mspt.last()?;
        let percentile = |share: f64| mspt[((mspt.len() - 1) as f64 * share).round() as usize];
        let sum = |count: fn(&TickRecord) -> u64| records.iter().map(count).sum::<u64>();
        let skipped_ticks = sum(|record| record.skipped_ticks);
        let seconds = (mspt.len() as u64 + skipped_ticks) as f64 * TICK_DURATION.as_secs_f64();
        Some(Self {
            ticks: mspt.len(),
            skipped_ticks,
            mspt_mean_ms: mspt.iter().sum::<f64>() / mspt.len() as f64,
            mspt_p50_ms: percentile(0.5),
            mspt_p99_ms: percentile(0.99),
            mspt_max_ms: max,
            chunks_per_s: sum(|record| record.chunks_sent) as f64 / seconds,
            wire_bytes_per_s: sum(|record| record.wire_bytes_out) as f64 / seconds,
            packets_dropped: sum(|record| record.packets_dropped),
        })
    }
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::{McpePacket, TextPacket};
    use tokio::sync::mpsc;

    use super::*;
    use crate::dimension::{Dimension, within};
    use crate::server::{GameServer, ServerConfig};
    use crate::world::WorldConfig;

    fn server() -> GameServer {
        GameServer::with_config(ServerConfig {
            world: WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        })
    }

    const EVENTS: Duration = Duration::from_millis(20);

    struct Written {
        log: TickLog,
        path: tempfile::TempPath,
    }

    impl Written {
        fn new() -> Self {
            let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
            Self {
                log: TickLog::create(&path).unwrap(),
                path,
            }
        }

        /// Runs a tick of `server` as the server loop does, after [`EVENTS`] of network
        /// events, and returns its line.
        fn tick(&mut self, server: &mut GameServer) -> TickRecord {
            let game = Instant::now();
            let start = game - EVENTS;
            server.tick();
            let plugins = Instant::now();
            let times = TickTimes {
                due: start.into(),
                start,
                game,
                plugins,
                saving: Instant::now(),
                took: start.elapsed(),
            };
            self.log.record(7, &times, server.ecs.world()).unwrap();
            let text = std::fs::read_to_string(&self.path).unwrap();
            assert!(text.ends_with('\n'));
            serde_json::from_str(text.lines().last().unwrap()).unwrap()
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
        let mut written = Written::new();
        for _ in 0..2 {
            let record = written.tick(&mut server);
            assert_eq!(record.tick, 7);
            assert_eq!(record.stages_ms["network events"], ms(EVENTS));
            for stage in ["schedule start", "packets", "chunks", "plugins", "saving"] {
                assert!(record.stages_ms.contains_key(stage), "{stage}: {record:?}");
            }
            let sum: f64 = record.stages_ms.values().sum();
            let rounding = 0.001 * record.stages_ms.len() as f64;
            assert!((sum - record.mspt_ms).abs() <= rounding, "{record:?}");
        }
        let text = std::fs::read_to_string(&written.path).unwrap();
        assert_eq!(text.lines().count(), 2);
    }

    #[test]
    fn actors_and_chunks_of_every_dimension_count() {
        let mut server = server();
        let mut written = Written::new();
        let before = written.tick(&mut server);
        let spawn = |world: &mut World| {
            world.spawn(RuntimeId(900));
            let chunk = world.spawn_empty().id();
            let far = crate::world::ecs::ChunkPosition::new(500, 500);
            world.resource_mut::<ChunkManager>().insert(far, chunk);
        };
        let times = TickTimes {
            due: Instant::now().into(),
            start: Instant::now(),
            game: Instant::now(),
            plugins: Instant::now(),
            saving: Instant::now(),
            took: Duration::ZERO,
        };
        spawn(server.ecs.world_mut());
        within(server.ecs.world_mut(), Dimension::Nether, spawn).unwrap();
        written.log.record(8, &times, server.ecs.world()).unwrap();
        let text = std::fs::read_to_string(&written.path).unwrap();
        let after: TickRecord = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!(after.entities_total, before.entities_total + 2);
        assert_eq!(after.chunks_loaded, before.chunks_loaded + 2);
    }

    #[test]
    fn ticks_the_loop_left_out_are_counted_once() {
        let mut log = Written::new().log;
        let start = tokio::time::Instant::now();
        let skipped =
            [0, 50, 100, 300, 350].map(|at| log.skipped(start + Duration::from_millis(at)));
        assert_eq!(skipped, [0, 0, 0, 3, 0]);
    }

    /// Each line has the drops since the one before, whoever joins and leaves meanwhile.
    #[test]
    fn dropped_packets_are_counted_once() {
        let mut log = Written::new().log;
        let mut world = World::new();
        let join = |world: &mut World, id| {
            let (tx, rx) = mpsc::channel(1);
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

    #[test]
    fn a_log_is_summed_up() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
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
        let lines = records
            .iter()
            .map(|r| serde_json::to_string(r).unwrap() + "\n");
        std::fs::write(&path, lines.collect::<String>()).unwrap();
        // 99 ticks and a skipped one are 5 seconds.
        assert_eq!(
            TickSummary::read(&path).unwrap(),
            TickSummary {
                ticks: 99,
                skipped_ticks: 1,
                mspt_mean_ms: 50.0,
                mspt_p50_ms: 50.0,
                mspt_p99_ms: 98.0,
                mspt_max_ms: 99.0,
                chunks_per_s: 198.0 / 5.0,
                wire_bytes_per_s: 99_000.0 / 5.0,
                packets_dropped: 1,
            }
        );
    }

    #[test]
    fn a_log_that_is_none_is_refused() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        assert!(TickSummary::read(&path).unwrap_err().ends_with("no ticks"));
        std::fs::write(&path, "{\"tick\":1}\n").unwrap();
        let error = TickSummary::read(&path).unwrap_err();
        assert!(error.contains("line 1: missing field"), "{error}");
    }
}
