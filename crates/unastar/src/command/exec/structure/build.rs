//! Loads that take longer than the command: into chunks that are not loaded yet, which
//! BDS answers with `commands.structure.load.queued` ("it will be executed when the
//! specified area is fully loaded"), and animated ones.
//!
//! What an animation looks like on BDS was not recorded. Here it goes from the bottom
//! up, evenly over its time; what holds something (a chest) and the actors come with
//! its last step. No block looks at its neighbours before the last step: a torch may
//! come before its wall. Both end with the server.

use bevy_ecs::prelude::*;
use glam::IVec3;

use super::template::StructureTemplate;
use super::world::{Placement, chosen, place_actors, place_cells, settle};
use crate::world::ecs::{
    ChunkLoadConfig, ChunkManager, ColumnLoads, ColumnRequest, request_column,
};

/// Loads of one dimension that wait or are being built; one more is placed at once, or
/// refused if some of its chunks are not loaded. Ours: a command block can ask in every tick.
const MOST: usize = 16;
/// Ticks a load waits for its chunks (5 minutes); then it goes where they are.
const LONGEST_WAIT: u32 = 6000;
/// No chunk is farther out.
const FARTHEST: i32 = 30_000_000;

/// How the blocks of an animated load appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Steps {
    Layers,
    Blocks,
}

/// An animation and how many ticks it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Animation {
    pub steps: Steps,
    pub ticks: u32,
}

/// What became of a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Begun {
    /// It stands, or its animation runs.
    Placed,
    /// Its chunks are being loaded.
    Queued,
    /// Nothing is placed: its chunks are not loaded, and too many loads wait already.
    Refused,
}

struct Build {
    template: StructureTemplate,
    origin: IVec3,
    placement: Placement,
    columns: Vec<(i32, i32)>,
    waited: u32,
    going: Option<Going>,
}

/// An animation that runs.
struct Going {
    /// The places of the box, in the order they appear in; those that hold something
    /// last.
    cells: Vec<IVec3>,
    /// How many of `cells` there are after each step.
    steps: Vec<usize>,
    done: usize,
    ticks: u32,
    written: Vec<IVec3>,
}

/// The loads of one dimension that are not done.
#[derive(Resource, Default)]
pub struct Builds(Vec<Build>);

impl Builds {
    /// Whether there is none: a dimension with one goes on ticking.
    pub(crate) fn is_idle(&self) -> bool {
        self.0.is_empty()
    }
}

/// Loads `template` with its lowest corner at `origin`: now, or from the next tick on if
/// it is animated or some of its chunks are not there.
pub(super) fn begin(
    world: &mut World,
    template: &StructureTemplate,
    origin: IVec3,
    placement: &Placement,
) -> Begun {
    let columns = columns(template, origin, placement);
    let missing = world
        .get_resource::<ChunkManager>()
        .is_some_and(|chunks| columns.iter().any(|&(x, z)| !chunks.contains_coords(x, z)));
    // Only a server that loads chunks can wait for one.
    let missing = missing
        && world.contains_resource::<ColumnLoads>()
        && world.contains_resource::<ChunkLoadConfig>();
    let animated = placement
        .animation
        .is_some_and(|animation| animation.ticks > 0);
    let mut builds = world.get_resource_or_init::<Builds>();
    let full = builds.0.len() >= MOST;
    if missing && full {
        return Begun::Refused;
    }
    if full || (!missing && !animated) {
        super::world::place(world, template, origin, placement);
        return Begun::Placed;
    }
    builds.0.push(Build {
        template: template.clone(),
        origin,
        placement: placement.clone(),
        columns,
        waited: 0,
        going: None,
    });
    if missing {
        Begun::Queued
    } else {
        Begun::Placed
    }
}

/// The chunks the turned box touches; none for one at the edge of the numbers.
fn columns(template: &StructureTemplate, origin: IVec3, placement: &Placement) -> Vec<(i32, i32)> {
    let near = |at: IVec3| at.x.abs().max(at.z.abs()) < FARTHEST;
    if origin.x == i32::MIN || origin.z == i32::MIN || !near(origin) {
        return Vec::new();
    }
    let turned = |at| placement.turn.cell(template.size, at);
    let (a, b) = (turned(IVec3::ZERO), turned(template.size - IVec3::ONE));
    let (min, max) = (origin + a.min(b), origin + a.max(b));
    (min.x >> 4..=max.x >> 4)
        .flat_map(|x| (min.z >> 4..=max.z >> 4).map(move |z| (x, z)))
        .collect()
}

/// System (exclusive): goes on with the loads whose chunks are there.
pub(crate) fn tick_builds(world: &mut World) {
    if world.get_resource::<Builds>().is_none_or(Builds::is_idle) {
        return;
    }
    let builds = std::mem::take(&mut world.resource_mut::<Builds>().0);
    let mut left = Vec::with_capacity(builds.len());
    for mut build in builds {
        if !go_on(world, &mut build) {
            left.push(build);
        }
    }
    // Before those a block of a finished one asked for meanwhile.
    let mut builds = world.resource_mut::<Builds>();
    left.append(&mut builds.0);
    builds.0 = left;
}

/// One tick of `build`; whether it is done.
fn go_on(world: &mut World, build: &mut Build) -> bool {
    let mut there = ColumnRequest::Loaded;
    for &column in &build.columns {
        // One that cannot be read stays away; the others need not wait for it.
        let state = request_column(world, column);
        if state == ColumnRequest::Loading {
            there = state;
        }
    }
    if there == ColumnRequest::Loading && build.waited < LONGEST_WAIT {
        build.waited += 1;
        return false;
    }
    let Some(animation) = build
        .placement
        .animation
        .filter(|animation| animation.ticks > 0)
    else {
        super::world::place(world, &build.template, build.origin, &build.placement);
        return true;
    };
    let (template, origin, placement) = (&build.template, build.origin, &build.placement);
    let going = build
        .going
        .get_or_insert_with(|| Going::new(chosen(world, template, placement), template, animation));
    going.ticks += 1;
    let over = going.ticks >= animation.ticks;
    let count = going.steps.len() as u64;
    let due = (count * u64::from(going.ticks) / u64::from(animation.ticks)) as usize;
    let until = match due {
        _ if over => going.cells.len(),
        0 => 0,
        step => going.steps[step - 1],
    };
    if until > going.done {
        let cells = &going.cells[going.done..until];
        going
            .written
            .extend(place_cells(world, template, origin, placement, cells));
        going.done = until;
    }
    if over {
        settle(world, std::mem::take(&mut going.written));
        if placement.contents.actors {
            place_actors(world, template, origin, placement.turn);
        }
    }
    over
}

impl Going {
    fn new(cells: Vec<IVec3>, template: &StructureTemplate, animation: Animation) -> Self {
        let holds = |at: &IVec3| {
            template
                .block_actor(template.index(at.x, at.y, at.z))
                .is_some()
        };
        let (last, mut cells): (Vec<IVec3>, Vec<IVec3>) = cells.into_iter().partition(holds);
        cells.sort_by_key(|at| (at.y, at.x, at.z));
        let steps = match animation.steps {
            Steps::Blocks => (1..=cells.len()).collect(),
            Steps::Layers => (1..=cells.len())
                .filter(|&n| cells.get(n).is_none_or(|next| next.y != cells[n - 1].y))
                .collect(),
        };
        cells.extend(last);
        Self {
            cells,
            steps,
            done: 0,
            ticks: 0,
            written: Vec::new(),
        }
    }
}
