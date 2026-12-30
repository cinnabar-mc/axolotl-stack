//! Per-player chunk loader component.
//!
//! Manages which chunks are loaded for a player, including:
//! - Load ordering: nearest first, with look-ahead in the direction the
//!   player moves
//! - Efficient eviction of out-of-range chunks when moving
//! - The player's [`SendWindow`] of columns sent but not yet acknowledged
//! - Integration with chunk viewer tracking
//!
//! ## Component Hook
//!
//! `ChunkLoader` implements a custom `on_remove` hook that automatically
//! cleans up chunk viewers when the component is removed. This ensures
//! that when a player entity is despawned, they are removed from all
//! `ChunkViewers` components without needing a separate cleanup system.

mod queue;

use bevy_ecs::component::{Mutable, StorageType};
use bevy_ecs::lifecycle::{ComponentHook, HookContext};
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use std::collections::HashSet;

use crate::world::ecs::generation_worker::{Need, Rank};
use crate::world::ecs::streaming::SendWindow;
use crate::world::ecs::{ChunkManager, ChunkViewers};

/// How far ahead (in ticks of the current velocity) the load order looks.
const LOOKAHEAD_TICKS: f32 = 40.0;
/// How far ahead (in ticks of the current velocity) columns are loaded before
/// they enter the view: two seconds. Measured with eight players flying apart
/// at 30 blocks/s, three seconds removed no more holes, and a shorter horizon
/// wastes less when a player turns. Prefetched columns enter the view well
/// within the unload grace of columns nobody views (5 s).
const PREFETCH_TICKS: f32 = 40.0;
/// How many chunks farther than its radius a view reaches towards its corners.
const CORNERS: f32 = 1.25;
/// Weight of the newest movement sample in the velocity estimate.
const VELOCITY_SMOOTHING: f32 = 0.25;
/// A move longer than this in one tick is a teleport, not motion.
const TELEPORT_STEP: f32 = 8.0;

/// Per-player chunk loader component.
///
/// This component manages chunk loading for a single player, providing:
/// - A load queue in priority order (see [`ChunkLoader::priority`])
/// - Tracking of which chunks have been sent to this viewer
/// - The send window that paces terrain to the client
/// - Efficient updates when the player moves or radius changes
///
/// ## Automatic Cleanup
///
/// When this component is removed (e.g., player despawn), an `on_remove` hook
/// automatically removes the player from all `ChunkViewers` they were viewing.
/// This eliminates the need for a separate cleanup system or marker component.
#[derive(Debug)]
pub struct ChunkLoader {
    /// Current chunk position (center of view).
    position: (i32, i32),
    /// View radius in chunks.
    radius: i32,
    /// Chunks of the view not sent yet, highest priority first.
    pub(super) load_queue: queue::LoadQueue,
    /// Chunks sent to this viewer.
    loaded: HashSet<(i32, i32)>,
    /// Snapshots still outstanding, including across view changes.
    encoding: HashSet<(i32, i32)>,
    /// Columns sent and not yet acknowledged.
    window: SendWindow,
    /// Last observed position (blocks) and smoothed velocity (blocks/tick).
    last_block_position: Option<(f32, f32)>,
    velocity: (f32, f32),
}

impl Default for ChunkLoader {
    fn default() -> Self {
        Self::new(8)
    }
}

impl ChunkLoader {
    /// Create a new chunk loader with the given radius, centered on chunk
    /// (0, 0) with an empty queue.
    pub fn new(radius: i32) -> Self {
        Self {
            position: (0, 0),
            radius: radius.max(1),
            load_queue: queue::LoadQueue::default(),
            loaded: HashSet::new(),
            encoding: HashSet::new(),
            window: SendWindow::default(),
            last_block_position: None,
            velocity: (0.0, 0.0),
        }
    }

    /// A loader centered on `chunk` with its whole view queued.
    pub fn new_at(radius: i32, chunk: (i32, i32)) -> Self {
        let mut loader = Self::new(radius);
        loader.position = chunk;
        loader.rebuild_queue_and_evict();
        loader
    }

    /// Get current position.
    pub fn position(&self) -> (i32, i32) {
        self.position
    }

    /// Get current radius.
    pub fn radius(&self) -> i32 {
        self.radius
    }

    /// Whether `column` is in this viewer's view (the shape its columns are
    /// sent from). `column` may be any column a client names.
    pub fn in_view(&self, column: (i32, i32)) -> bool {
        Self::is_in_view_range(
            i64::from(column.0) - i64::from(self.position.0),
            i64::from(column.1) - i64::from(self.position.1),
            self.radius,
        )
    }

    /// Check if a chunk is currently loaded for this viewer.
    pub fn is_loaded(&self, x: i32, z: i32) -> bool {
        self.loaded.contains(&(x, z))
    }

    /// Get the set of loaded chunks.
    pub fn loaded_chunks(&self) -> &HashSet<(i32, i32)> {
        &self.loaded
    }

    /// Get the number of loaded chunks.
    pub fn loaded_count(&self) -> usize {
        self.loaded.len()
    }

    /// Get the number of chunks in the load queue.
    pub fn queue_len(&self) -> usize {
        self.load_queue.len
    }

    /// Check if there are chunks waiting to be loaded.
    pub fn has_pending(&self) -> bool {
        self.queue_len() != 0
    }

    /// Mark a chunk as loaded.
    pub fn mark_loaded(&mut self, x: i32, z: i32) {
        self.loaded.insert((x, z));
        self.dequeue((x, z));
    }

    pub fn window(&self) -> &SendWindow {
        &self.window
    }

    pub fn window_mut(&mut self) -> &mut SendWindow {
        &mut self.window
    }

    /// Feeds the player's position (blocks) once per tick to estimate the
    /// movement the load order looks ahead along.
    pub fn observe_position(&mut self, x: f64, z: f64) {
        let now = (x as f32, z as f32);
        if let Some(last) = self.last_block_position.replace(now) {
            let step = (now.0 - last.0, now.1 - last.1);
            if step.0.hypot(step.1) > TELEPORT_STEP {
                self.velocity = (0.0, 0.0);
            } else {
                self.velocity = (
                    self.velocity.0 + (step.0 - self.velocity.0) * VELOCITY_SMOOTHING,
                    self.velocity.1 + (step.1 - self.velocity.1) * VELOCITY_SMOOTHING,
                );
            }
        }
    }

    /// Where the load order looks ahead to, in chunks from the view center:
    /// [`LOOKAHEAD_TICKS`] of the current velocity, at most half the radius.
    pub fn lookahead(&self) -> (f32, f32) {
        let ahead = (
            self.velocity.0 * LOOKAHEAD_TICKS / 16.0,
            self.velocity.1 * LOOKAHEAD_TICKS / 16.0,
        );
        let length = ahead.0.hypot(ahead.1);
        let max = self.radius as f32 / 2.0;
        if length > max {
            (ahead.0 * max / length, ahead.1 * max / length)
        } else {
            ahead
        }
    }

    /// Load priority of the chunk at `(dx, dz)` from the view center (lower
    /// loads first): the squared distance to the player, or to the point the
    /// player is heading for, whichever is nearer; ties go to the chunk nearer
    /// that point. Standing still this is plain nearest first; moving, the
    /// terrain ahead comes before the terrain behind.
    pub fn priority(dx: i32, dz: i32, lookahead: (f32, f32)) -> (f32, f32) {
        let (dx, dz) = (dx as f32, dz as f32);
        let here = dx * dx + dz * dz;
        let ahead = (dx - lookahead.0).powi(2) + (dz - lookahead.1).powi(2);
        (here.min(ahead), ahead)
    }

    /// The chunk position the player reaches in [`PREFETCH_TICKS`] at its current
    /// velocity, or `None` while standing still.
    fn future(&self) -> Option<(f32, f32)> {
        let ahead = (
            self.velocity.0 * PREFETCH_TICKS / 16.0,
            self.velocity.1 * PREFETCH_TICKS / 16.0,
        );
        let (x, z) = self.position;
        (ahead.0.hypot(ahead.1) >= 0.5).then_some((x as f32 + ahead.0, z as f32 + ahead.1))
    }

    /// Whether `column` is in the view around `future`.
    fn in_future_view(&self, (x, z): (i32, i32), future: (f32, f32)) -> bool {
        let reach = self.radius as f32;
        let (fx, fz) = (x as f32 - future.0, z as f32 - future.1);
        fx.abs().max(fz.abs()) <= reach && fx.hypot(fz) <= reach + CORNERS
    }

    /// Where a column that is still to be generated comes among those this player
    /// wants, or `None` once it is neither in view nor about to be.
    pub(super) fn rank(&self, column: (i32, i32)) -> Option<Rank> {
        let need = if self.in_view(column) {
            Need::InView
        } else if self.in_future_view(column, self.future()?) {
            Need::Ahead
        } else {
            return None;
        };
        let (dx, dz) = (column.0 - self.position.0, column.1 - self.position.1);
        let distance = Self::priority(dx, dz, self.lookahead());
        Some(Rank::new(need, distance, column))
    }

    /// Columns to load before they enter the view: the view around the point
    /// the player reaches in [`PREFETCH_TICKS`] at its current velocity,
    /// minus the current view, nearest to the player first (roughly the order
    /// they enter the view in). Empty while standing still. These are only
    /// loaded, never sent, until they are in the view.
    pub fn prefetch(&self) -> Vec<(i32, i32)> {
        let Some(future) = self.future() else {
            return Vec::new();
        };
        let (cx, cz) = self.position;
        let reach = self.radius;
        let mut columns = Vec::new();
        for x in (future.0 - reach as f32).floor() as i32..=(future.0 + reach as f32).ceil() as i32
        {
            for z in
                (future.1 - reach as f32).floor() as i32..=(future.1 + reach as f32).ceil() as i32
            {
                let (dx, dz) = (x - cx, z - cz);
                if Self::is_in_view_range(dx, dz, self.radius) {
                    continue;
                }
                if self.in_future_view((x, z), future) {
                    columns.push((dx * dx + dz * dz, (x, z)));
                }
            }
        }
        columns.sort_unstable();
        columns.into_iter().map(|(_, column)| column).collect()
    }

    /// Whether a load belongs to the queue or to the moving view's prefetch.
    pub(super) fn wants_load(&self, pos: (i32, i32)) -> bool {
        self.wants(pos)
            || (!self.in_view(pos)
                && self
                    .future()
                    .is_some_and(|future| self.in_future_view(pos, future)))
    }

    /// Update position, evicting out-of-range chunks and repopulating queue.
    /// Returns chunks that were evicted (no longer in range).
    pub fn move_to(&mut self, x: i32, z: i32) -> Vec<(i32, i32)> {
        self.set_view((x, z), self.radius)
    }

    /// Evict against the final view so a simultaneous move and expansion keep shared columns.
    pub(super) fn set_view(&mut self, position: (i32, i32), radius: i32) -> Vec<(i32, i32)> {
        if self.position == position {
            return self.set_radius(radius);
        }

        self.position = position;
        self.radius = radius.max(1);
        self.rebuild_queue_and_evict()
    }

    /// Change radius, evicting out-of-range chunks and repopulating queue.
    /// Returns chunks that were evicted.
    pub fn set_radius(&mut self, radius: i32) -> Vec<(i32, i32)> {
        let new_radius = radius.max(1);
        if self.radius == new_radius {
            return Vec::new();
        }

        self.radius = new_radius;
        self.rebuild_queue_and_evict()
    }

    /// Rebuild the load queue and evict out-of-range chunks.
    /// Returns evicted chunk positions.
    fn rebuild_queue_and_evict(&mut self) -> Vec<(i32, i32)> {
        let (cx, cz) = self.position;
        let r = self.radius;

        // Evict chunks that left the view.
        let mut evicted = Vec::new();
        self.loaded.retain(|&(lx, lz)| {
            let dx = i64::from(lx) - i64::from(cx);
            let dz = i64::from(lz) - i64::from(cz);
            let in_range = Self::is_in_view_range(dx, dz, r);
            if !in_range {
                evicted.push((lx, lz));
            }
            in_range
        });
        for &pos in &evicted {
            self.window.forget(pos);
        }

        let lookahead = self.lookahead();
        let reach = r;
        let mut to_load = Vec::with_capacity(((2 * reach + 1) * (2 * reach + 1)) as usize);
        for dx in -reach..=reach {
            let Some(x) = cx.checked_add(dx) else {
                continue;
            };
            for dz in -reach..=reach {
                let Some(z) = cz.checked_add(dz) else {
                    continue;
                };
                let chunk = (x, z);
                if Self::is_in_view_range(dx, dz, r) && !self.loaded.contains(&chunk) {
                    to_load.push((Self::priority(dx, dz, lookahead), chunk));
                }
            }
        }
        to_load.sort_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
        self.reset_queue(to_load.iter().map(|&(_, chunk)| chunk).collect(), lookahead);

        evicted
    }

    /// Whether the chunk at `(dx, dz)` from the view center is in a view of
    /// `radius`: no farther than that along either axis, with the corners cut off
    /// [`CORNERS`] beyond it. BDS 1.26.51 sends such views
    /// (`testdata/bds-view-shapes.json`); how much it cuts off differs from session to
    /// session (153 to 161 columns at radius 6), here it is always 157.
    #[inline]
    pub fn is_in_view_range(dx: impl Into<i64>, dz: impl Into<i64>, radius: i32) -> bool {
        let (dx, dz, reach) = (dx.into(), dz.into(), i64::from(radius));
        // Columns a client names can be 2^32 apart, whose square is over an
        // i64 too: only offsets within reach are squared. In quarters of a chunk.
        let corner = 4 * reach + (4.0 * CORNERS) as i64;
        dx.abs() <= reach && dz.abs() <= reach && 16 * (dx * dx + dz * dz) <= corner * corner
    }
}

// Manual Component implementation with on_remove hook for automatic cleanup.
impl Component for ChunkLoader {
    const STORAGE_TYPE: StorageType = StorageType::Table;
    type Mutability = Mutable;

    fn on_remove() -> Option<ComponentHook> {
        Some(|mut world: DeferredWorld<'_>, context: HookContext| {
            let player_entity = context.entity;

            // Collect the loaded chunks before accessing other components
            let loaded_chunks: Vec<(i32, i32)> = world
                .get::<ChunkLoader>(player_entity)
                .map(|loader| loader.loaded.iter().copied().collect())
                .unwrap_or_default();

            if loaded_chunks.is_empty() {
                return;
            }

            // Get chunk entities from ChunkManager
            let chunk_entities: Vec<bevy_ecs::entity::Entity> = {
                let Some(chunk_manager) = world.get_resource::<ChunkManager>() else {
                    tracing::warn!(
                        player = ?player_entity,
                        "ChunkManager not available during ChunkLoader cleanup"
                    );
                    return;
                };

                loaded_chunks
                    .iter()
                    .filter_map(|(cx, cz)| chunk_manager.get_by_coords(*cx, *cz))
                    .collect()
            };

            // Remove player from each chunk's viewers
            let mut cleaned = 0;
            for chunk_entity in chunk_entities {
                if let Some(mut viewers) = world.get_mut::<ChunkViewers>(chunk_entity)
                    && viewers.remove(player_entity)
                {
                    cleaned += 1;
                }
            }

            tracing::trace!(
                player = ?player_entity,
                chunks_cleaned = cleaned,
                "ChunkLoader on_remove: cleaned up chunk viewers"
            );
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn distance_sq(center: (i32, i32), chunk: (i32, i32)) -> i32 {
        (chunk.0 - center.0).pow(2) + (chunk.1 - center.1).pow(2)
    }

    /// Sends everything queued, like a client that took the whole view.
    fn load_all(loader: &mut ChunkLoader) {
        for (x, z) in loader.queue().to_vec() {
            loader.mark_loaded(x, z);
        }
    }

    /// The ranking agrees with the queue and the prefetch it is to reorder, and
    /// lets go of what is in neither.
    #[test]
    fn ranks_follow_the_view_then_the_way_ahead() {
        let mut loader = ChunkLoader::new_at(6, (0, 0));
        for step in 0..60 {
            loader.observe_position(f64::from(step) * 1.5, 0.0);
        }
        // The queue is as old as the last move; one makes it look ahead.
        loader.move_to(5, 0);
        let ranks = |columns: &[(i32, i32)]| -> Vec<Rank> {
            columns.iter().map(|&at| loader.rank(at).unwrap()).collect()
        };
        let view = ranks(loader.queue());
        assert!(view.is_sorted_by_key(|rank| rank.distance()));
        let ahead = ranks(&loader.prefetch());
        assert!(!ahead.is_empty());
        assert!(view.iter().max() < ahead.iter().min());
        let wanted: HashSet<_> = loader
            .queue()
            .iter()
            .copied()
            .chain(loader.prefetch())
            .collect();
        for x in -40..40 {
            for z in -40..40 {
                assert_eq!(loader.rank((x, z)).is_some(), wanted.contains(&(x, z)));
            }
        }
    }

    #[test]
    fn new_at_queues_the_whole_view_disk() {
        let loader = ChunkLoader::new_at(2, (5, 5));
        assert_eq!(loader.position(), (5, 5));
        // The corners of so small a view are near enough.
        assert_eq!(loader.queue_len(), 25);
        assert_eq!(loader.loaded_count(), 0);
    }

    /// Crossing the coordinate limits evicts the old view without wrapping new columns.
    #[test]
    fn view_at_coordinate_limits() {
        let mut loader = ChunkLoader::new(1);
        for center in [(i32::MAX, 0), (i32::MIN, 0), (0, i32::MAX), (0, i32::MIN)] {
            let old = loader.position();
            loader.mark_loaded(old.0, old.1);
            assert_eq!(loader.move_to(center.0, center.1), [old]);
            assert_eq!(loader.queue_len(), 6);
            assert_eq!(loader.queue()[0], center);
            for &pos in loader.queue() {
                assert!(loader.in_view(pos) && loader.wants(pos));
            }
        }
    }

    /// Client input names columns at any distance: none far away wraps into
    /// the view (65,536 columns squared is 0 in an `i32`) or overflows.
    #[test]
    fn no_far_column_is_in_view() {
        for center in [(0, 0), (1_875_000, -1_875_000)] {
            let loader = ChunkLoader::new_at(4, center);
            assert!(loader.in_view(center));
            assert!(loader.in_view((center.0 + 4, center.1)));
            assert!(!loader.in_view((center.0 + 5, center.1)));
            for far in [46_341, 65_536, 1 << 24] {
                for (dx, dz) in [(far, 0), (0, -far), (-far, far)] {
                    let column = (center.0 + dx, center.1 + dz);
                    assert!(!loader.in_view(column), "{column:?} from {center:?}");
                }
            }
            for x in [i32::MIN, i32::MAX] {
                for z in [i32::MIN, center.1, i32::MAX] {
                    assert!(!loader.in_view((x, z)), "({x}, {z}) from {center:?}");
                }
            }
        }
    }

    #[test]
    fn standing_still_loads_nearest_first() {
        let loader = ChunkLoader::new_at(4, (10, -3));
        let queue = loader.queue();
        assert_eq!(queue[0], (10, -3));
        for pair in queue.windows(2) {
            assert!(
                distance_sq((10, -3), pair[0]) <= distance_sq((10, -3), pair[1]),
                "{pair:?} out of nearest-first order"
            );
        }
    }

    #[test]
    fn moving_loads_the_terrain_ahead_before_the_terrain_behind() {
        let mut loader = ChunkLoader::new(8);
        // 1.5 blocks per tick east (30 blocks per second, elytra speed).
        for tick in 0..40 {
            loader.observe_position(f64::from(tick) * 1.5, 0.0);
        }
        let (ahead_x, ahead_z) = loader.lookahead();
        assert!(
            ahead_x > 3.0 && ahead_z.abs() < 1e-3,
            "{:?}",
            loader.lookahead()
        );
        loader.move_to(1, 0);
        let rank = |chunk| loader.queue().iter().position(|c| *c == chunk).unwrap();
        // The player's own chunk still comes first.
        assert_eq!(loader.queue()[0], (1, 0));
        // Same distance from the player, opposite sides.
        for d in 1..=8 {
            assert!(rank((1 + d, 0)) < rank((1 - d, 0)), "distance {d}");
        }
        // The view edge ahead (8 chunks) comes before terrain 5 chunks behind.
        assert!(rank((9, 0)) < rank((-4, 0)));
    }

    #[test]
    fn lookahead_is_capped_at_half_the_radius() {
        let mut loader = ChunkLoader::new(4);
        for tick in 0..100 {
            loader.observe_position(f64::from(tick) * 7.0, 0.0);
        }
        let (x, z) = loader.lookahead();
        assert!((x - 2.0).abs() < 1e-3 && z.abs() < 1e-3, "{x} {z}");
    }

    #[test]
    fn flying_prefetches_the_columns_about_to_enter_the_view() {
        let mut loader = ChunkLoader::new_at(12, (0, 0));
        assert!(loader.prefetch().is_empty(), "standing still");
        // 1.5 blocks per tick east; 40 ticks of it reach 3.75 chunks ahead.
        for tick in 0..40 {
            loader.observe_position(f64::from(tick) * 1.5, 0.0);
        }
        let prefetch = loader.prefetch();
        let view = |(x, z): (i32, i32)| ChunkLoader::is_in_view_range(x, z, 12);
        assert!(
            prefetch.iter().all(|&c| !view(c)),
            "only columns outside the view"
        );
        assert!(prefetch.iter().all(|&(x, _)| x > 0), "only columns ahead");
        // The next columns straight ahead, up to the prefetch distance.
        for x in 13..=15 {
            assert!(prefetch.contains(&(x, 0)), "{x} chunks ahead");
        }
        assert!(!prefetch.contains(&(16, 0)));
        // Nearest first: the columns just outside the view's edge lead.
        let d = |(x, z): (i32, i32)| x * x + z * z;
        assert!(prefetch.windows(2).all(|w| d(w[0]) <= d(w[1])));
        assert_eq!(prefetch[0], (13, 0));
    }

    #[test]
    fn a_teleport_is_not_movement() {
        let mut loader = ChunkLoader::new(8);
        loader.observe_position(0.0, 0.0);
        loader.observe_position(500.0, 0.0);
        assert_eq!(loader.lookahead(), (0.0, 0.0));
    }

    #[test]
    fn moving_away_evicts_every_sent_chunk_and_forgets_its_window_slot() {
        let mut loader = ChunkLoader::new_at(1, (0, 0));
        let now = std::time::Instant::now();
        loader.window_mut().sent((1, 1), true, now);
        load_all(&mut loader);
        assert_eq!(loader.loaded_count(), 9);

        let evicted = loader.move_to(10, 10);
        assert_eq!(evicted.len(), 9);
        assert_eq!(loader.loaded_count(), 0);
        assert_eq!(loader.window().in_flight(), 0);
        assert_eq!(loader.queue_len(), 9);
    }

    #[test]
    fn moving_one_chunk_queues_only_the_new_edge() {
        let mut loader = ChunkLoader::new_at(1, (0, 0));
        load_all(&mut loader);
        let mut evicted = loader.move_to(1, 0);
        evicted.sort();
        assert_eq!(evicted, vec![(-1, -1), (-1, 0), (-1, 1)]);
        let mut queued = loader.queue().to_vec();
        queued.sort();
        assert_eq!(queued, vec![(2, -1), (2, 0), (2, 1)]);
    }

    #[test]
    fn shrinking_the_radius_evicts_the_outer_ring() {
        let mut loader = ChunkLoader::new_at(2, (0, 0));
        load_all(&mut loader);
        assert_eq!(loader.loaded_count(), 25);
        let evicted = loader.set_radius(1);
        assert_eq!(evicted.len(), 16);
        assert_eq!(loader.loaded_count(), 9);
    }

    /// Every column BDS 1.26.51 sent in all of its recorded views of a radius is in
    /// ours, none that it never sent is, and there are as many. (Of the radii seen in
    /// one shape alone only the number and the reach are compared: a few corner columns
    /// are others there.)
    #[test]
    fn the_view_has_the_shape_bds_streams() {
        let recorded: serde_json::Value =
            serde_json::from_str(include_str!("testdata/bds-view-shapes.json")).unwrap();
        let mut views: HashMap<i32, Vec<HashSet<(i32, i32)>>> = HashMap::new();
        for view in recorded["views"].as_array().unwrap() {
            let radius = view["radius"].as_i64().unwrap() as i32;
            let mut columns = HashSet::new();
            for (row, z) in view["rows"].as_array().unwrap().iter().zip(-radius..) {
                let row = row.as_str().unwrap().chars().zip(-radius..);
                columns.extend(row.filter(|(sign, _)| *sign == '#').map(|(_, x)| (x, z)));
            }
            assert_eq!(columns.len() as u64, view["columns"].as_u64().unwrap());
            views.entry(radius).or_default().push(columns);
        }
        assert_eq!(views.len(), 4);
        for (radius, views) in views {
            let ours: HashSet<_> = ChunkLoader::new_at(radius, (0, 0))
                .queue()
                .iter()
                .copied()
                .collect();
            let counts = views.iter().map(HashSet::len);
            let (fewest, most) = (counts.clone().min().unwrap(), counts.max().unwrap());
            let some = ours.len() / 80;
            assert!(
                (fewest - some..=most + some).contains(&ours.len()),
                "{radius}: {} columns, BDS {fewest} to {most}",
                ours.len()
            );
            assert!(ours.contains(&(radius, 0)) && !ours.contains(&(radius + 1, 0)));
            if views.len() < 2 {
                continue;
            }
            let sent =
                |column: &(i32, i32)| views.iter().filter(|view| view.contains(column)).count();
            assert!(ours.iter().all(|column| sent(column) > 0), "{radius}");
            let always = views[0].iter().filter(|column| sent(column) == views.len());
            let lacking: Vec<_> = always.filter(|column| !ours.contains(*column)).collect();
            assert!(lacking.is_empty(), "{radius}: {lacking:?}");
        }
    }
}
