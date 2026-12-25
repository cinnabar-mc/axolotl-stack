//! `/tickingarea add|remove|remove_all|list|preload`: the world's named
//! ticking areas.
//!
//! Measured on BDS 1.26.51 (command capture, `tickingarea` segment):
//!
//! - a box covers whole chunks and is reported from its first to its last
//!   block at y 0 (`0 0 0 1000 0 0` is `0, 0, 0` to `1007, 0, 15`); a circle
//!   is centred on the middle of its centre block's chunk at y 0 (`circle
//!   100 70 100 2` is centred at `104, 0, 104`; level-data capture) with a
//!   radius of at most 4 chunks (`commands.tickingarea-add.radiusfailure
//!   [4]`); at most 10 areas over all dimensions
//!   (`commands.tickingarea.inuse [n, 10]` follows every change); unnamed
//!   areas are `Area0`, `Area1`, …; names must be unique;
//! - lists and the areas a `remove`/`preload` touched are one message of
//!   literal lines (`- name: x y z %commands.tickingarea-list.to x y z`,
//!   circles `- name (%…type.circle): x y z %…circle.radius: r %…chunks`,
//!   ` %…preload` for preloaded areas) that the client translates; `list`
//!   prefixes a `§a` title and `all-dimensions` the dimension name;
//! - `remove <position>` removes every area containing the block,
//!   `preload` without a value only reports how many matching areas are
//!   marked.
//!
//! Areas are saved with the world, one `tickingarea_<uuid>` record each
//! (`crate::world::level_data`); after a restart BDS lists them in the order
//! of those keys, and so does unastar. A command manages the areas of the
//! dimension it runs in; the others count towards the limit and are listed
//! with `all-dimensions`. An area keeps its dimension running with nobody
//! there; one of a dimension this server does not run is kept, and loads
//! nothing.
//!
//! The chunks of the world's areas load without a player, stay loaded and
//! tick like chunks near a player ([`TickingAreas::kept_chunks`];
//! `crate::world::ecs::systems::update_ticking_areas`). Not measured, so our
//! own choices: a circle covers the chunks whose distance from its centre
//! chunk is at most the radius, a negative radius is refused, every area
//! loads as soon as it exists (or the server starts) whether or not it is
//! marked for preloading, and a saved area beyond the limits is kept and
//! listed but loads nothing.

use crate::command::prelude::*;
use crate::storage::level::records::StoredTickingArea;
use crate::world::ecs::ChunkManager;
use bevy_ecs::prelude::Resource;
use std::ops::RangeInclusive;

/// At most this many areas over all dimensions.
const MAX_AREAS: usize = 10;
/// A circle's largest radius, in chunks.
const MAX_RADIUS: i32 = 4;
/// [INFERENCE] A box's largest size, in chunks (the lang's
/// `chunkfailure` limit; 63 chunks were accepted).
const MAX_CHUNKS: i64 = 100;

/// The first and last chunk of the box between two blocks.
pub(super) fn chunk_bounds(from: IVec3, to: IVec3) -> ((i32, i32), (i32, i32)) {
    (
        (from.x.min(to.x) >> 4, from.z.min(to.z) >> 4),
        (from.x.max(to.x) >> 4, from.z.max(to.z) >> 4),
    )
}

/// The chunks an area covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Shape {
    /// Chunk coordinates, inclusive.
    Box { min: (i32, i32), max: (i32, i32) },
    /// The centre chunk and a radius in chunks, not negative.
    Circle { center: (i32, i32), radius: i32 },
}

impl Shape {
    /// The circle around `center`'s chunk. BDS's answer to a negative radius
    /// is not measured; it is refused as other numbers below their minimum.
    pub(super) fn circle(center: IVec3, radius: i32) -> Result<Self, CommandOutput> {
        if radius < 0 {
            return failure!("commands.generic.num.tooSmall", radius, 0);
        }
        Ok(Self::Circle {
            center: (center.x >> 4, center.z >> 4),
            radius,
        })
    }

    /// The chunk x coordinates the shape spans.
    fn columns(&self) -> RangeInclusive<i32> {
        match *self {
            Self::Box { min, max } => min.0..=max.0,
            Self::Circle { center, radius } => {
                center.0.saturating_sub(radius)..=center.0.saturating_add(radius)
            }
        }
    }

    /// The chunk z coordinates the shape covers at `x`, one of its columns.
    fn rows(&self, x: i32) -> RangeInclusive<i32> {
        match *self {
            Self::Box { min, max } => min.1..=max.1,
            Self::Circle { center, radius } => {
                let (dx, r) = (i64::from(x) - i64::from(center.0), i64::from(radius));
                // dx² + dz² <= r², so at most `radius`.
                let reach = (r * r - dx * dx).max(0).isqrt() as i32;
                center.1.saturating_sub(reach)..=center.1.saturating_add(reach)
            }
        }
    }

    fn contains(&self, (x, z): (i32, i32)) -> bool {
        self.columns().contains(&x) && self.rows(x).contains(&z)
    }

    /// Every chunk of the shape.
    pub(super) fn chunks(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.columns()
            .flat_map(move |x| self.rows(x).map(move |z| (x, z)))
    }

    /// Whether `add` accepts an area of this size.
    fn within_limits(&self) -> bool {
        match *self {
            Self::Box { min, max } => {
                let side = |min: i32, max: i32| i64::from(max) - i64::from(min) + 1;
                side(min.0, max.0) * side(min.1, max.1) <= MAX_CHUNKS
            }
            Self::Circle { radius, .. } => radius <= MAX_RADIUS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickingArea {
    name: String,
    shape: Shape,
    preload: bool,
    /// 0 overworld, 1 nether, 2 the End.
    dimension: i32,
    /// The uuid of its `tickingarea_<uuid>` record.
    uuid: String,
}

/// The block a circle is reported centred on: its chunk's middle, at y 0.
fn circle_center(chunk: (i32, i32)) -> (i32, i32, i32) {
    (chunk.0 * 16 + 8, 0, chunk.1 * 16 + 8)
}

impl TickingArea {
    fn contains(&self, block: IVec3) -> bool {
        self.shape.contains((block.x >> 4, block.z >> 4))
    }

    /// The area as its `tickingarea_<uuid>` record stores it: the block
    /// corners of its first and last chunk (a circle's square around it).
    pub fn to_stored(&self) -> (String, StoredTickingArea) {
        let (circle, min, max) = match self.shape {
            Shape::Box { min, max } => (false, min, max),
            Shape::Circle { center, radius } => (
                true,
                (center.0 - radius, center.1 - radius),
                (center.0 + radius, center.1 + radius),
            ),
        };
        (
            self.uuid.clone(),
            StoredTickingArea {
                dimension: self.dimension,
                circle,
                min: (min.0 * 16, min.1 * 16),
                max: (max.0 * 16, max.1 * 16),
                name: self.name.clone(),
                preload: self.preload,
            },
        )
    }

    /// The area a record holds (the record checked it covers whole chunks).
    pub fn from_stored(uuid: &str, stored: &StoredTickingArea) -> Self {
        let min = (stored.min.0 >> 4, stored.min.1 >> 4);
        let max = (stored.max.0 >> 4, stored.max.1 >> 4);
        let shape = if stored.circle {
            let radius = (max.0 - min.0) / 2;
            Shape::Circle {
                center: (min.0 + radius, min.1 + radius),
                radius,
            }
        } else {
            Shape::Box { min, max }
        };
        Self {
            name: stored.name.clone(),
            shape,
            preload: stored.preload,
            dimension: stored.dimension,
            uuid: uuid.to_owned(),
        }
    }

    /// The area's line in a list.
    fn line(&self) -> String {
        let preload = if self.preload {
            " %commands.tickingarea-list.preload"
        } else {
            ""
        };
        match self.shape {
            Shape::Box { min, max } => format!(
                "- {}: {} 0 {} %commands.tickingarea-list.to {} 0 {}{preload}",
                self.name,
                min.0 * 16,
                min.1 * 16,
                max.0 * 16 + 15,
                max.1 * 16 + 15
            ),
            Shape::Circle { center, radius } => {
                let (x, y, z) = circle_center(center);
                format!(
                    "- {} (%commands.tickingarea-list.type.circle): {x} {y} {z} %commands.tickingarea-list.circle.radius: {radius} %commands.tickingarea-list.chunks{preload}",
                    self.name
                )
            }
        }
    }
}

/// The world's ticking areas: in creation order, then (after a restart) in
/// the order of their records' keys.
#[derive(Resource, Debug, Clone, Default)]
pub struct TickingAreas {
    areas: Vec<TickingArea>,
    next_unnamed: usize,
}

impl TickingAreas {
    /// Areas loaded from their records, in key order.
    pub fn from_stored(areas: Vec<TickingArea>) -> Self {
        for area in areas.iter().filter(|a| !a.shape.within_limits()) {
            tracing::warn!(
                area = %area.name,
                "Saved ticking area is larger than /tickingarea allows; keeping it without loading its chunks"
            );
        }
        Self {
            areas,
            next_unnamed: 0,
        }
    }

    /// Every area, all dimensions.
    pub fn areas(&self) -> &[TickingArea] {
        &self.areas
    }

    /// The chunks the areas of `dimension` keep loaded and ticking. However
    /// many areas a world's records hold, and however large, these are at
    /// most the ten areas of 100 chunks the command allows.
    pub fn kept_chunks(&self, dimension: i32) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.areas
            .iter()
            .filter(move |a| a.dimension == dimension && a.shape.within_limits())
            .take(MAX_AREAS)
            .flat_map(|a| a.shape.chunks())
    }

    /// [`Self::kept_chunks`] of the areas with `preload`: a player that joins
    /// while they load is told so.
    pub fn preloaded_chunks(&self, dimension: i32) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.areas
            .iter()
            .filter(move |a| a.dimension == dimension && a.shape.within_limits())
            .take(MAX_AREAS)
            .filter(|a| a.preload)
            .flat_map(|a| a.shape.chunks())
    }

    /// The chunks of the area called `name` in `dimension`.
    pub(super) fn named(&self, name: &str, dimension: i32) -> Option<&Shape> {
        self.areas
            .iter()
            .find(|a| a.dimension == dimension && a.name == name)
            .map(|a| &a.shape)
    }

    fn in_use(&self) -> CommandMessageParams {
        (
            "commands.tickingarea.inuse",
            vec![self.areas.len().to_string(), MAX_AREAS.to_string()],
        )
    }
}

type CommandMessageParams = (&'static str, Vec<String>);

/// Lines of `areas`, each ending in a newline (as `remove` and `preload`
/// report them).
fn lines(areas: &[&TickingArea]) -> String {
    areas.iter().map(|a| format!("{}\n", a.line())).collect()
}

overloads! {
    pub enum TickingAreaArgs for "tickingarea" {
        0 => AddBox {
            mode: EnumValue,
            from: BlockPosition,
            to: BlockPosition,
            name: Option<Text>,
            preload: Option<bool>,
        },
        1 => AddCircle {
            mode: EnumValue,
            circle: EnumValue,
            center: BlockPosition,
            radius: i32,
            name: Option<Text>,
            preload: Option<bool>,
        },
        2 => RemoveAt { mode: EnumValue, position: BlockPosition },
        3 => RemoveNamed { mode: EnumValue, name: Text },
        4 => RemoveAll { mode: EnumValue },
        5 => List { mode: EnumValue, all_dimensions: Option<EnumValue> = "all-dimensions" },
        6 => PreloadAt { mode: EnumValue, position: BlockPosition, preload: Option<bool> },
        7 => PreloadNamed { mode: EnumValue, name: Text, preload: Option<bool> },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: TickingAreaArgs) -> CommandResult {
    // The dimension the command runs in.
    let dimension = ctx.world.resource::<ChunkManager>().dimension();
    let here = move |area: &TickingArea| area.dimension == dimension;
    let mut areas = ctx
        .world
        .get_resource_or_insert_with(TickingAreas::default)
        .clone();
    let output = match args {
        TickingAreaArgs::AddBox {
            from,
            to,
            name,
            preload,
            ..
        } => {
            let (from, to) = (ctx.block_position(Some(from)), ctx.block_position(Some(to)));
            let (min, max) = chunk_bounds(from, to);
            let shape = Shape::Box { min, max };
            if !shape.within_limits() {
                return failure!("commands.tickingarea-add.chunkfailure", MAX_CHUNKS);
            }
            let preload = preload.unwrap_or(false);
            let key = if preload {
                "commands.tickingarea-add-bounds.preload.success"
            } else {
                "commands.tickingarea-add-bounds.success"
            };
            let params = vec![
                format!("{}, 0, {}", min.0 * 16, min.1 * 16),
                format!("{}, 0, {}", max.0 * 16 + 15, max.1 * 16 + 15),
            ];
            add(&mut areas, name, shape, preload, dimension, key, params)?
        }
        TickingAreaArgs::AddCircle {
            center,
            radius,
            name,
            preload,
            ..
        } => {
            if radius > MAX_RADIUS {
                return failure!("commands.tickingarea-add.radiusfailure", MAX_RADIUS);
            }
            let block = ctx.block_position(Some(center));
            let shape = Shape::circle(block, radius)?;
            let preload = preload.unwrap_or(false);
            let key = if preload {
                "commands.tickingarea-add-circle.preload.success"
            } else {
                "commands.tickingarea-add-circle.success"
            };
            let (x, y, z) = circle_center((block.x >> 4, block.z >> 4));
            let params = vec![format!("{x}, {y}, {z}"), radius.to_string()];
            add(&mut areas, name, shape, preload, dimension, key, params)?
        }
        TickingAreaArgs::RemoveAt { position, .. } => {
            let block = ctx.block_position(Some(position));
            if !areas.areas.iter().any(here) {
                return failure!("commands.tickingarea.noneExist.currentDimension");
            }
            let (removed, kept): (Vec<_>, Vec<_>) = areas
                .areas
                .iter()
                .cloned()
                .partition(|a| here(a) && a.contains(block));
            if removed.is_empty() {
                return failure!(
                    "commands.tickingarea-remove.failure",
                    format!("{}, {}, {}", block.x, block.y, block.z)
                );
            }
            areas.areas = kept;
            removal(&areas, &removed)
        }
        TickingAreaArgs::RemoveNamed { name, .. } => {
            if !areas.areas.iter().any(here) {
                return failure!("commands.tickingarea.noneExist.currentDimension");
            }
            let (removed, kept): (Vec<_>, Vec<_>) = areas
                .areas
                .iter()
                .cloned()
                .partition(|a| here(a) && a.name == *name);
            if removed.is_empty() {
                return failure!("commands.tickingarea-remove.byname.failure", &*name);
            }
            areas.areas = kept;
            removal(&areas, &removed)
        }
        TickingAreaArgs::RemoveAll { .. } => {
            if !areas.areas.iter().any(here) {
                return failure!("commands.tickingarea.noneExist.currentDimension");
            }
            let (removed, kept): (Vec<_>, Vec<_>) =
                std::mem::take(&mut areas.areas).into_iter().partition(here);
            areas.areas = kept;
            let refs: Vec<&TickingArea> = removed.iter().collect();
            let mut output =
                CommandOutput::success("commands.tickingarea-remove_all.success", vec![]);
            output.add_success(lines(&refs), vec![]);
            let (key, params) = areas.in_use();
            output.add_success(key, params);
            output
        }
        TickingAreaArgs::List { all_dimensions, .. } => {
            let listed = |dimension: i32| {
                areas
                    .areas
                    .iter()
                    .filter(|a| a.dimension == dimension)
                    .map(TickingArea::line)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let mut output = if all_dimensions.is_some() {
                if areas.areas.is_empty() {
                    return failure!("commands.tickingarea.noneExist.currentDimension");
                }
                let mut output = CommandOutput::success(
                    "\u{a7}a%commands.tickingarea-list.success.allDimensions",
                    vec![],
                );
                // Measured (console): the areas of each dimension under its
                // name, overworld first. [INFERENCE] One message per dimension.
                for dimension in 0..=2 {
                    if areas.areas.iter().any(|a| a.dimension == dimension) {
                        output.add_success(
                            format!(
                                "%dimension.dimensionName{dimension}: \n{}",
                                listed(dimension)
                            ),
                            vec![],
                        );
                    }
                }
                output
            } else {
                if !areas.areas.iter().any(here) {
                    return failure!("commands.tickingarea.noneExist.currentDimension");
                }
                let list = listed(dimension);
                let mut output = CommandOutput::success(
                    "\u{a7}a%commands.tickingarea-list.success.currentDimension",
                    vec![],
                );
                output.add_success(list, vec![]);
                output
            };
            let (key, params) = areas.in_use();
            output.add_success(key, params);
            output
        }
        TickingAreaArgs::PreloadAt {
            position, preload, ..
        } => {
            let block = ctx.block_position(Some(position));
            let indices: Vec<usize> = (0..areas.areas.len())
                .filter(|&i| here(&areas.areas[i]) && areas.areas[i].contains(block))
                .collect();
            if indices.is_empty() {
                return failure!(
                    "commands.tickingarea-preload.byposition.failure",
                    format!("{}, {}, {}", block.x, block.y, block.z)
                );
            }
            preload_report(&mut areas, &indices, preload)
        }
        TickingAreaArgs::PreloadNamed { name, preload, .. } => {
            let indices: Vec<usize> = (0..areas.areas.len())
                .filter(|&i| here(&areas.areas[i]) && areas.areas[i].name == *name)
                .collect();
            if indices.is_empty() {
                return failure!("commands.tickingarea-preload.byname.failure", &*name);
            }
            preload_report(&mut areas, &indices, preload)
        }
    };
    ctx.world.insert_resource(areas);
    // Measured: one success whatever the number of lines.
    Ok(output.with_count(1))
}

fn add(
    areas: &mut TickingAreas,
    name: Option<Text>,
    shape: Shape,
    preload: bool,
    dimension: i32,
    key: &'static str,
    params: Vec<String>,
) -> Result<CommandOutput, CommandOutput> {
    if areas.areas.len() >= MAX_AREAS {
        return Err(CommandOutput::failure(
            "commands.tickingarea-add.failure",
            vec![MAX_AREAS.to_string()],
        ));
    }
    let name = match name {
        Some(name) => {
            if areas.areas.iter().any(|a| a.name == *name) {
                return Err(CommandOutput::failure(
                    "commands.tickingarea-add.conflictingname",
                    vec![name.0],
                ));
            }
            name.0
        }
        // [INFERENCE] After a restart the counter starts again and skips the
        // names of loaded areas.
        None => loop {
            let name = format!("Area{}", areas.next_unnamed);
            areas.next_unnamed += 1;
            if !areas.areas.iter().any(|a| a.name == name) {
                break name;
            }
        },
    };
    areas.areas.push(TickingArea {
        name,
        shape,
        preload,
        dimension,
        uuid: uuid::Uuid::new_v4().to_string(),
    });
    let mut output = CommandOutput::success(key, params);
    let (key, params) = areas.in_use();
    output.add_success(key, params);
    Ok(output)
}

fn removal(areas: &TickingAreas, removed: &[TickingArea]) -> CommandOutput {
    let refs: Vec<&TickingArea> = removed.iter().collect();
    let mut output = CommandOutput::success("commands.tickingarea-remove.success", vec![]);
    output.add_success(lines(&refs), vec![]);
    let (key, params) = areas.in_use();
    output.add_success(key, params);
    output
}

/// `preload`: sets the matching areas' flag when a value is given, then
/// lists them and counts the preloaded ones.
fn preload_report(
    areas: &mut TickingAreas,
    indices: &[usize],
    preload: Option<bool>,
) -> CommandOutput {
    let mut output = CommandOutput::default();
    if let Some(preload) = preload {
        for &i in indices {
            areas.areas[i].preload = preload;
        }
        output.add_success("commands.tickingarea-preload.success", vec![]);
    }
    let matching: Vec<&TickingArea> = indices.iter().map(|&i| &areas.areas[i]).collect();
    let count = matching.iter().filter(|a| a.preload).count();
    output.add_success(lines(&matching), vec![]);
    output.add_success(
        "commands.tickingarea-preload.count",
        vec![count.to_string()],
    );
    output
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::Replay;

    #[test]
    fn tickingarea_matches_the_bds_capture() {
        Replay::new().assert_segment("tickingarea", &[]);
    }
}

/// Areas on a running server: loading, ticking, limits, restarts.
#[cfg(test)]
mod tests;
