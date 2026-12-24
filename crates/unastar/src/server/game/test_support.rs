//! What the headless servers of the replay tests share.

use std::time::{Duration, Instant};

use glam::IVec3;

use super::GameServer;
use crate::entity::systems::BlockSource;
use crate::world::rules::WorldTime;

/// Far longer than a column takes to load, on a busy machine too.
const LOAD_DEADLINE: Duration = Duration::from_secs(30);

/// Runs `tick` until the columns of all `blocks` are loaded. Columns load on
/// background threads, so this waits for them, not for a number of ticks.
///
/// How many ticks that takes differs from run to run: the time of day is put
/// back afterwards, and a test that compares random outcomes seeds
/// [`crate::entity::EntityRandom`] after this, not before.
///
/// # Panics
/// When a column has not loaded after 30 seconds.
pub(super) fn tick_until_loaded(
    server: &mut GameServer,
    blocks: &[IVec3],
    mut tick: impl FnMut(&mut GameServer),
) {
    let time = *server.ecs.world().resource::<WorldTime>();
    let deadline = Instant::now() + LOAD_DEADLINE;
    while !blocks
        .iter()
        .all(|&pos| server.ecs.world().block_at(pos).is_some())
    {
        assert!(
            Instant::now() < deadline,
            "the columns of {blocks:?} never loaded"
        );
        tick(server);
        std::thread::sleep(Duration::from_millis(2));
    }
    *server.ecs.world_mut().resource_mut::<WorldTime>() = time;
}
