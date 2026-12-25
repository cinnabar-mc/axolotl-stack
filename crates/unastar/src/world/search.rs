//! Searches for places in the world that run beside the ticks.
//!
//! One thread works on one search after the other, from what the generator
//! knows of places it has not made ([`crate::world::generator::Finder`]); no
//! chunk is generated and no tick waits. [`run`] takes any such work and calls
//! back with its result in a later tick; [`nearest_structure`] is what gameplay
//! wants most of the time:
//!
//! ```ignore
//! search::nearest_structure(world, Some(ActorRef::of(world, player)), "stronghold", from, move |world, found| {
//!     // Some((x, z)), or None: nothing within reach.
//! })?;
//! ```
//!
//! The thread is not one of the generation pool: see
//! [`crate::world::generator::locate`]. A player has one search at a time and
//! each dimension [`MOST`], each with an end of its own; those of a player who left
//! or changed dimension are dropped.
//!
//! In a world whose chunks are made in the tick anyway (flat, void) a search is
//! as cheap, so it is done at once.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use bevy_ecs::prelude::*;
use parking_lot::Mutex;

use super::generator::ChunkPipeline;
use super::generator::locate::{self, Conditions, Finder, Place};
use super::{ChunkPos, WorldBounds};
use crate::dimension::ActorRef;
use crate::storage::WorldProvider;
use crate::world::ecs::ChunkManager;
use crate::world::ecs::manager::block_on_storage;

/// Searches of one dimension that run or wait.
const MOST: usize = 32;
/// Java structures are assembled with deep recursion, as on the generation
/// pool.
const STACK_SIZE: usize = 16 * 1024 * 1024;

/// No search can start: the player has one already, or the server too many.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("another search is still running")]
pub struct Busy;

/// The world as a search sees it.
pub struct Survey {
    pipeline: Arc<ChunkPipeline>,
    bounds: WorldBounds,
    provider: Option<Arc<dyn WorldProvider>>,
    dimension: i32,
    /// The chunks that were loaded when the search began, if it asked for them.
    loaded: Vec<(i32, i32)>,
    stop: Arc<AtomicBool>,
}

impl Survey {
    fn of(chunks: &ChunkManager, with_loaded: bool, stop: Arc<AtomicBool>) -> Self {
        Self {
            pipeline: chunks.pipeline().clone(),
            bounds: chunks.world_config().bounds,
            provider: chunks.provider(),
            dimension: chunks.dimension(),
            loaded: if with_loaded {
                chunks.positions().collect()
            } else {
                Vec::new()
            },
            stop,
        }
    }

    pub fn finder(&self) -> Option<&dyn Finder> {
        self.pipeline.generator().finder()
    }

    /// Whether the search is still wanted.
    fn go_on(&self) -> bool {
        !self.stop.load(Ordering::Relaxed)
    }

    /// Whether a chunk was loaded when the search began or is saved.
    fn exists(&self, pos: ChunkPos) -> bool {
        if self.loaded.contains(&(pos.x, pos.z)) {
            return true;
        }
        let Some(provider) = self.provider.clone() else {
            return false;
        };
        let dimension = self.dimension;
        // A chunk that cannot be read is there.
        !matches!(
            block_on_storage(async move { provider.load_column(pos, dimension).await }),
            Ok(None)
        )
    }

    /// The nearest structure called `name` to the block column `from`; with
    /// `unexplored`, the nearest in a chunk that does not exist yet (the search
    /// must have been started with [`Reach::Unexplored`]).
    pub fn structure(&self, name: &str, from: (i32, i32), reach: Reach) -> Option<(i32, i32)> {
        let mut accept = |pos: ChunkPos| {
            self.bounds.contains(pos) && (reach == Reach::Everywhere || !self.exists(pos))
        };
        let conditions = Conditions {
            accept: &mut accept,
            go_on: &|| self.go_on(),
        };
        let found = self.finder()?.nearest_structure(name, from, conditions)?;
        Some(named_at(name, found))
    }

    /// The biome of a block column at its surface.
    pub fn surface_biome(&self, x: i32, z: i32) -> Option<u32> {
        // High above the ground every column has the biome of its surface.
        let top = self.pipeline.generator().world_bounds().end - 1;
        Some(self.finder()?.biome_at(x, top, z))
    }

    /// The nearest place with the biome `id`.
    pub fn biome(&self, id: u32, from: (i32, i32)) -> Option<Place> {
        let world = (self.pipeline.generator().world_bounds(), self.bounds);
        locate::nearest_biome(self.finder()?, id, from, world, &|| self.go_on())
    }
}

/// Where BDS says a structure stands that starts at the block column `start`: these in the
/// middle of their chunk, a fortress at its corner (every answer of
/// `bds_1_26_51_seed_12345_structures.json`). The others are named where the generator
/// has them.
fn named_at(name: &str, (x, z): (i32, i32)) -> (i32, i32) {
    let corner = |at: i32| at & !15;
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "bastion_remnant" | "ruined_portal" | "end_city" => (corner(x) + 8, corner(z) + 8),
        "fortress" => (corner(x), corner(z)),
        _ => (x, z),
    }
}

/// Where a structure may be found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Everywhere,
    /// Only in chunks nobody was in yet.
    Unexplored,
}

/// What a search does once the tick has its result.
type Then = Box<dyn FnOnce(&mut World) + Send>;

struct Job {
    id: u64,
    survey: Survey,
    work: Box<dyn FnOnce(&Survey) -> Then + Send>,
}

struct Running {
    id: u64,
    who: Option<ActorRef>,
    stop: Arc<AtomicBool>,
}

/// The searches of one dimension. The player one is for may be in another
/// (`/execute in`).
#[derive(Resource)]
pub struct Searches {
    /// To the thread, which starts with the first search.
    jobs: Option<Sender<Job>>,
    finished: Mutex<Receiver<(u64, Option<Then>)>>,
    report: Sender<(u64, Option<Then>)>,
    running: Vec<Running>,
    next: u64,
}

impl Default for Searches {
    fn default() -> Self {
        let (report, finished) = channel();
        Self {
            jobs: None,
            finished: Mutex::new(finished),
            report,
            running: Vec::new(),
            next: 0,
        }
    }
}

impl Drop for Searches {
    /// The thread ends with the search it is at.
    fn drop(&mut self) {
        for search in &self.running {
            search.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Searches {
    /// Whether nothing is searched: a dimension that searches goes on ticking
    /// to give the answer.
    pub(crate) fn is_idle(&self) -> bool {
        self.running.is_empty()
    }

    fn admit(&self, who: Option<ActorRef>) -> Result<(), Busy> {
        let has_one = who.is_some() && self.running.iter().any(|search| search.who == who);
        if has_one || self.running.len() >= MOST {
            return Err(Busy);
        }
        Ok(())
    }

    /// Hand `job` to the thread.
    fn send(&mut self, job: Job) -> Result<(), Busy> {
        if self.jobs.is_none() {
            let (sender, jobs) = channel::<Job>();
            let report = self.report.clone();
            std::thread::Builder::new()
                .name("unastar-search".into())
                .stack_size(STACK_SIZE)
                .spawn(move || work_off(&jobs, &report))
                .map_err(|error| {
                    tracing::error!(%error, "no thread for searches");
                    Busy
                })?;
            self.jobs = Some(sender);
        }
        let jobs = self.jobs.as_ref().ok_or(Busy)?;
        jobs.send(job).map_err(|_| Busy)
    }
}

/// Do one search after the other until the world is gone.
fn work_off(jobs: &Receiver<Job>, report: &Sender<(u64, Option<Then>)>) {
    for Job { id, survey, work } in jobs {
        // One search that panics must not end all later ones.
        let work = std::panic::AssertUnwindSafe(|| survey.go_on().then(|| work(&survey)));
        let then = std::panic::catch_unwind(work).unwrap_or_else(|_| {
            tracing::error!("a search of the world panicked");
            None
        });
        if report.send((id, then)).is_err() {
            return;
        }
    }
}

/// Do `work` beside the ticks and call `then` with its result in a later one.
///
/// `who` is the player it is for: one at a time, and none after it
/// left its world. `reach`
/// says whether `work` asks for unexplored places. Where chunks are made in the
/// tick, `work` is done at once and its result comes back with `then`, which is
/// the caller's to use.
pub fn run<T, F>(
    world: &mut World,
    who: Option<ActorRef>,
    reach: Reach,
    work: impl FnOnce(&Survey) -> T + Send + 'static,
    then: F,
) -> Result<Option<(T, F)>, Busy>
where
    T: Send + 'static,
    F: FnOnce(&mut World, T) + Send + 'static,
{
    let mut searches = world.get_resource_or_init::<Searches>();
    searches.admit(who)?;
    let id = searches.next;
    searches.next += 1;
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return Err(Busy);
    };
    let stop = Arc::new(AtomicBool::new(false));
    let survey = Survey::of(chunks, reach == Reach::Unexplored, stop.clone());
    if !chunks.world_config().generator.uses_generation_pool() {
        return Ok(Some((work(&survey), then)));
    }
    let job = Job {
        id,
        survey,
        work: Box::new(move |survey: &Survey| -> Then {
            let result = work(survey);
            Box::new(move |world: &mut World| then(world, result))
        }),
    };
    let mut searches = world.resource_mut::<Searches>();
    searches.send(job)?;
    searches.running.push(Running { id, who, stop });
    Ok(None)
}

/// Find the nearest structure called `name` (as `/locate structure` and
/// explorer maps name them) and call `then` with its block column, at once or in
/// a later tick.
pub fn nearest_structure(
    world: &mut World,
    who: Option<ActorRef>,
    name: &str,
    from: glam::IVec3,
    then: impl FnOnce(&mut World, Option<(i32, i32)>) + Send + 'static,
) -> Result<(), Busy> {
    let name = name.to_owned();
    let work = move |survey: &Survey| survey.structure(&name, (from.x, from.z), Reach::Everywhere);
    if let Some((found, then)) = run(world, who, Reach::Everywhere, work, then)? {
        then(world, found);
    }
    Ok(())
}

/// Whether the generator of `world` makes a structure called `name` at all.
pub fn makes(world: &World, name: &str) -> bool {
    world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.pipeline().generator().finder())
        .is_some_and(|finder| finder.makes(name))
}

/// System (exclusive: what follows a search changes the world): finish the
/// searches that are done, in the order they were.
pub fn finish(world: &mut World) {
    let Some(mut searches) = world.get_resource_mut::<Searches>() else {
        return;
    };
    if searches.running.is_empty() {
        return;
    }
    let done: Vec<_> = searches.finished.get_mut().try_iter().collect();
    let mut follow = Vec::new();
    for (id, then) in done {
        if let Some(at) = searches.running.iter().position(|search| search.id == id) {
            follow.push((searches.running.remove(at).who, then));
        }
    }
    let gone =
        |world: &World, who: Option<ActorRef>| who.is_some_and(|who| who.get(world).is_none());
    for (who, then) in follow {
        if let Some(then) = then
            && !gone(world, who)
        {
            then(world);
        }
    }
    let searches = world.resource::<Searches>();
    for search in &searches.running {
        if gone(world, search.who) {
            search.stop.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
