//! In tests a tick waits for the terrain that is being generated.
//!
//! On a server a column that is not ready comes with a later tick. A test counts
//! ticks, and those run ahead of the threads that make the terrain as soon as the
//! machine is busy: blocks are set in columns that are not there yet, and a player is
//! not told of what happens in them. So in test builds
//! [`apply_loaded_columns`](super::super::systems::apply_loaded_columns) waits here for
//! every column the ticks before it asked for, and spawns all of them.
//!
//! It waits for generation and encoding only. They run on threads of their own, or on
//! the workers of a multi-threaded runtime ([`ChunkManager`] keeps no other), so a tick
//! never waits for itself. A read of a stored column is not waited for: a test may
//! hold it back on purpose.
//!
//! Tests of a server that does not wait switch it off with [`do_not_wait`].

use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;

use super::{ColumnLoads, LoadEvent, LoadState};

use super::super::blob_cache::HASHES;
use std::sync::atomic::{AtomicU64, Ordering};

/// Only count hashes performed by this world's synchronous worker job.
struct HashCount<'a>(&'a AtomicU64, u64);

impl Drop for HashCount<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(HASHES.get() - self.1, Ordering::Relaxed);
    }
}

impl super::StreamStats {
    /// Excludes work from other tests sharing the same runtime.
    pub(super) fn count_hashes(&self) -> impl Drop + '_ {
        HashCount(&self.hashes, HASHES.get())
    }
}

/// Longer than any generation takes on a machine that runs several suites.
const DEADLINE: Duration = Duration::from_secs(60);

/// What the ticks of one dimension wait for.
#[derive(Debug, Default)]
pub(crate) struct TickWaits {
    off: bool,
    /// Re-encodings started and not received yet.
    reencoding: usize,
}

impl TickWaits {
    pub(super) fn reencoding(&mut self) {
        self.reencoding += 1;
    }

    /// Whether ticks wait, and spawn whatever is ready.
    pub(crate) fn on(&self) -> bool {
        !self.off
    }
}

/// From now on the ticks of `world`'s dimension run ahead of its terrain, and spawn it
/// within their budget, as a server's do.
pub(crate) fn do_not_wait(world: &mut World) {
    world.resource_mut::<ColumnLoads>().waits.off = true;
}

impl ColumnLoads {
    /// Waits until the columns being generated, and the edited ones being encoded, are
    /// here. What arrives meanwhile is left for the next [`Self::drain`].
    ///
    /// # Panics
    /// When something is still missing after [`DEADLINE`].
    pub(crate) fn wait_for_terrain(&mut self, has_storage: bool) {
        // Without a storage a read is a generation from its start.
        let made = |state: LoadState| {
            state == LoadState::Generating || (!has_storage && state == LoadState::Reading)
        };
        for event in std::mem::take(&mut self.deferred) {
            self.keep(event);
        }
        let deadline = Instant::now() + DEADLINE;
        loop {
            while let Ok(event) = self.rx.try_recv() {
                self.keep(event);
            }
            if self.waits.off {
                return;
            }
            let arrived = |pos: &(i32, i32)| {
                self.deferred.iter().any(|event| match event {
                    LoadEvent::Ready { pos: at, .. }
                    | LoadEvent::Missing(at)
                    | LoadEvent::Failed(at, _) => at == pos,
                    LoadEvent::Saved(..) | LoadEvent::Reencoded(..) => false,
                })
            };
            let missing = self
                .state
                .iter()
                .filter(|(pos, state)| made(**state) && !arrived(pos))
                .count();
            // A read that found nothing generates under its own state.
            let generating = self.generations_in_flight();
            if missing == 0 && generating == 0 && self.waits.reencoding == 0 {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "a tick waited {DEADLINE:?} for {missing} columns, {generating} generations and \
                 {} encodings",
                self.waits.reencoding
            );
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    fn keep(&mut self, event: LoadEvent) {
        if matches!(event, LoadEvent::Reencoded(..)) {
            self.waits.reencoding = self.waits.reencoding.saturating_sub(1);
        }
        self.deferred.push(event);
    }
}

mod tests {
    use super::*;
    use crate::server::game::{GameServer, ServerConfig};
    use crate::world::ecs::systems::apply_loaded_columns;
    use crate::world::ecs::{ChunkLoadConfig, ChunkManager, StreamStats};

    fn server() -> GameServer {
        GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        })
    }

    #[test]
    fn a_tick_has_all_the_terrain_asked_for_before_it() {
        const COLUMNS: i32 = 144;
        let mut server = server();
        let world = server.ecs.world_mut();
        let ids = world.resource::<ChunkLoadConfig>().block_network_ids;
        let stats = world.resource::<StreamStats>().clone();
        world.resource_scope(|world, mut loads: Mut<ColumnLoads>| {
            let manager = world.resource::<ChunkManager>();
            for x in 0..COLUMNS {
                loads.start_read((x, 100), manager, ids, &stats);
            }
        });
        // The system alone: nobody views these, and a whole tick may unload them.
        world.run_system_cached(apply_loaded_columns).unwrap();
        let manager = world.resource::<ChunkManager>();
        let missing: Vec<_> = (0..COLUMNS)
            .filter(|&x| !manager.contains_coords(x, 100))
            .collect();
        assert!(missing.is_empty(), "not there after one tick: {missing:?}");
    }

    /// Nobody makes this column, so a tick that waited would end in the panic.
    #[test]
    fn a_tick_told_not_to_wait_leaves_what_is_not_ready() {
        let mut server = server();
        let world = server.ecs.world_mut();
        do_not_wait(world);
        let mut loads = world.resource_mut::<ColumnLoads>();
        loads.state.insert((100, 100), LoadState::Generating);
        world.run_system_cached(apply_loaded_columns).unwrap();
        assert_eq!(
            world.resource::<ColumnLoads>().state((100, 100)),
            Some(LoadState::Generating)
        );
    }
}
