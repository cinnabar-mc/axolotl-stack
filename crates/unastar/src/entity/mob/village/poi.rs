//! Points of interest: the beds, bells and job sites villagers look for, and
//! which mob holds which (decision 0103).
//!
//! The blocks are the truth. A column's points are read from its blocks the
//! first time a villager looks near it, at most [`COLUMNS_PER_TICK`] columns a
//! tick for the whole server, and then follow its block changes; a server
//! without villagers reads nothing. A section is only read when its palette
//! lists such a block. A column that was unloaded is read again.
//!
//! A bed and a job site belong to one mob, a bell to everyone. The holder
//! keeps its claims itself ([`Claims`], saved with it); the index of who holds
//! what and the villages ([`Villages`]) follow that component, so a mob that
//! dies, leaves or is unloaded gives its places up.

use std::collections::HashMap;

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use glam::IVec3;

use super::settlement::{VillageId, Villages, unloading};
use crate::ecs::resources::TickCounter;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::registry::collision::block_collision_boxes;
use crate::world::ecs::{BlockChanged, ChunkData, ChunkManager, world_to_chunk_coords};

/// Columns read for points in one tick.
pub const COLUMNS_PER_TICK: usize = 8;
/// The most points kept of one column: a bound on what a search costs in a
/// column somebody filled with bells.
const POINTS_PER_COLUMN: usize = 256;
/// Ticks between two looks for columns that were unloaded.
const FORGET_INTERVAL_TICKS: u64 = 1200;

/// The blocks a villager works at and the profession each gives, named as the
/// packs' `preferred_profession` does. The packs do not say which block is
/// whose: this is the Minecraft Wiki's list, not compared with BDS.
pub const JOB_SITES: [(&str, &str); 15] = [
    ("minecraft:blast_furnace", "armorer"),
    ("minecraft:lit_blast_furnace", "armorer"),
    ("minecraft:smoker", "butcher"),
    ("minecraft:lit_smoker", "butcher"),
    ("minecraft:cartography_table", "cartographer"),
    ("minecraft:brewing_stand", "cleric"),
    ("minecraft:composter", "farmer"),
    ("minecraft:barrel", "fisherman"),
    ("minecraft:fletching_table", "fletcher"),
    ("minecraft:cauldron", "leatherworker"),
    ("minecraft:lectern", "librarian"),
    ("minecraft:stonecutter_block", "mason"),
    ("minecraft:loom", "shepherd"),
    ("minecraft:smithing_table", "toolsmith"),
    ("minecraft:grindstone", "weaponsmith"),
];
const BED: &str = "minecraft:bed";
const BED_HEAD: &str = "head_piece_bit";
const BELL: &str = "minecraft:bell";

/// A kind of point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poi {
    /// The head of a bed.
    Bed,
    Bell,
    /// A job site, by the profession it gives.
    Job(&'static str),
}

/// The places a mob holds, each the position of its block.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[component(storage = "SparseSet", on_insert = claimed, on_replace = released)]
pub struct Claims {
    pub bed: Option<IVec3>,
    pub job: Option<IVec3>,
    /// The bell it meets others at; others may meet there too.
    pub bell: Option<IVec3>,
}

impl Claims {
    /// The middle of the mob's life in its village: it stays near it.
    pub fn home(&self) -> Option<IVec3> {
        self.bed.or(self.bell).or(self.job)
    }

    /// The places nobody else may hold.
    pub(super) fn owned(self) -> impl Iterator<Item = IVec3> {
        [self.bed, self.job].into_iter().flatten()
    }

    /// Every place, the bed first: it is what founds a village.
    fn places(self) -> [Option<IVec3>; 3] {
        [self.bed, self.job, self.bell]
    }
}

fn claimed(mut world: DeferredWorld<'_>, context: HookContext) {
    if let Some(claims) = world.get::<Claims>(context.entity).copied() {
        hold(&mut world, context.entity, Claims::default(), claims);
    }
}

fn released(mut world: DeferredWorld<'_>, context: HookContext) {
    if let Some(claims) = world.get::<Claims>(context.entity).copied() {
        hold(&mut world, context.entity, claims, Claims::default());
    }
}

/// `mob` held `before` and holds `after` now. Returns the village it founded
/// by that. New places are taken before old ones are given up, so a villager
/// that moves keeps its village.
fn hold(
    world: &mut DeferredWorld<'_>,
    mob: Entity,
    before: Claims,
    after: Claims,
) -> Option<VillageId> {
    if let Some(mut points) = world.get_resource_mut::<PointsOfInterest>() {
        for place in before.owned() {
            if points.held.get(&place) == Some(&mob) {
                points.held.remove(&place);
            }
        }
        for place in after.owned() {
            points.held.entry(place).or_insert(mob);
        }
    }
    let (old, new) = (before.places(), after.places());
    let unloaded = unloading(world, mob).is_some();
    let mut villages = world.get_resource_mut::<Villages>()?;
    let mut founded = None;
    for place in new
        .into_iter()
        .filter(|place| !old.contains(place))
        .flatten()
    {
        villages.claim(place, after.bed == Some(place));
        if after.bed == Some(place) {
            founded = villages.found(place);
        }
    }
    for place in old
        .into_iter()
        .filter(|place| !new.contains(place))
        .flatten()
    {
        villages.release(place, unloaded);
    }
    founded
}

/// Change what `mob` claims. Returns the village it founded by that.
pub fn set_claims(world: &mut World, mob: Entity, claims: Claims) -> Option<VillageId> {
    if world.get::<Claims>(mob).is_none() {
        world.entity_mut(mob).insert(Claims::default());
    }
    let mut held = world.get_mut::<Claims>(mob)?;
    let before = std::mem::replace(&mut *held, claims);
    hold(&mut DeferredWorld::from(world), mob, before, claims)
}

/// Places of `claims` that no village had room for get one if there is room by
/// now. Returns the village they found by that.
pub fn settle(world: &mut World, claims: Claims) -> Option<VillageId> {
    let mut villages = world.resource_mut::<Villages>();
    for place in claims.places().into_iter().flatten() {
        villages.join(place);
    }
    villages.found(claims.bed?)
}

/// A column's points while its chunk is `chunk`.
#[derive(Debug)]
struct Column {
    chunk: Entity,
    points: Vec<(IVec3, Poi)>,
}

/// The index of the points around villagers.
#[derive(Resource, Debug)]
pub struct PointsOfInterest {
    /// The kind of each block state, by runtime id.
    kinds: Vec<Option<Poi>>,
    columns: HashMap<(i32, i32), Column>,
    held: HashMap<IVec3, Entity>,
    /// The tick `columns_read` counts for.
    tick: u64,
    columns_read: usize,
}

/// What a search found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    Found(IVec3, Poi),
    Nothing,
    /// Not every column was read yet: ask again.
    Later,
}

impl PointsOfInterest {
    pub fn new(registry: &BlockRegistry) -> Self {
        let mut kinds = Vec::new();
        for entry in registry.iter() {
            let name = entry.string_id.as_str();
            let job = JOB_SITES
                .iter()
                .find(|(block, _)| *block == name)
                .map(|(_, profession)| Poi::Job(profession));
            let kind = match name {
                BED => Some(Poi::Bed),
                BELL => Some(Poi::Bell),
                _ => job,
            };
            let Some(kind) = kind else {
                continue;
            };
            for state in entry.min_state_id..=entry.max_state_id {
                let foot = kind == Poi::Bed
                    && entry.state_value(state, BED_HEAD) != Some(StateValue::Byte(1));
                let index = state as usize;
                if kinds.len() <= index {
                    kinds.resize(index + 1, None);
                }
                kinds[index] = (!foot).then_some(kind);
            }
        }
        Self {
            kinds,
            columns: HashMap::new(),
            held: HashMap::new(),
            tick: 0,
            columns_read: 0,
        }
    }

    pub fn kind(&self, state: u32) -> Option<Poi> {
        self.kinds.get(state as usize).copied().flatten()
    }

    /// The mob that holds the bed or job site at `place`.
    pub fn holder(&self, place: IVec3) -> Option<Entity> {
        self.held.get(&place).copied()
    }

    /// Whether nobody holds a bed or job site of `claims`, not even the mob
    /// that claims it.
    pub fn lacks(&self, claims: Claims) -> bool {
        claims.owned().any(|place| self.holder(place).is_none())
    }

    /// The nearest point within `reach` (sideways, up and down) of `from` that
    /// `wanted` accepts: so many blocks west, north and down, and one less east, south
    /// and up.
    pub fn nearest(
        &mut self,
        world: &World,
        from: IVec3,
        reach: (i32, i32),
        wanted: impl Fn(&Self, IVec3, Poi) -> bool,
    ) -> Search {
        let xz = reach.0;
        let first = world_to_chunk_coords(from.x - xz, from.z - xz);
        let last = world_to_chunk_coords(from.x + xz - 1, from.z + xz - 1);
        let mut complete = true;
        for x in first.0..=last.0 {
            for z in first.1..=last.1 {
                complete &= self.read(world, (x, z));
            }
        }
        if !complete {
            return Search::Later;
        }
        let mut nearest: Option<(i32, IVec3, Poi)> = None;
        for (place, kind) in self.within(from, reach) {
            let distance = place.distance_squared(from);
            if nearest.is_none_or(|(best, ..)| distance < best) && wanted(self, place, kind) {
                nearest = Some((distance, place, kind));
            }
        }
        nearest.map_or(Search::Nothing, |(_, place, kind)| {
            Search::Found(place, kind)
        })
    }

    /// The points within `reach` of `from`, as [`Self::nearest`] counts it, in the
    /// columns that were read.
    fn within(&self, from: IVec3, reach: (i32, i32)) -> impl Iterator<Item = (IVec3, Poi)> {
        let (xz, y) = reach;
        let first = world_to_chunk_coords(from.x - xz, from.z - xz);
        let last = world_to_chunk_coords(from.x + xz - 1, from.z + xz - 1);
        let near = |way: i32, reach: i32| (-reach..reach).contains(&way);
        let columns = &self.columns;
        (first.0..=last.0)
            .flat_map(move |x| (first.1..=last.1).map(move |z| (x, z)))
            .filter_map(move |column| columns.get(&column))
            .flat_map(|column| column.points.iter().copied())
            .filter(move |(place, _)| {
                let way = *place - from;
                near(way.x, xz) && near(way.z, xz) && near(way.y, y)
            })
    }

    /// The points within `reach` of `from`, those of columns this tick cannot read
    /// any more left out.
    pub fn seen(&mut self, world: &World, from: IVec3, reach: (i32, i32)) -> Vec<IVec3> {
        let xz = reach.0;
        let first = world_to_chunk_coords(from.x - xz, from.z - xz);
        let last = world_to_chunk_coords(from.x + xz - 1, from.z + xz - 1);
        for x in first.0..=last.0 {
            for z in first.1..=last.1 {
                self.read(world, (x, z));
            }
        }
        self.within(from, reach).map(|(place, _)| place).collect()
    }

    /// How many points between `min` and `max` `wanted` accepts; `None` while
    /// not every column was read yet.
    pub fn count(
        &mut self,
        world: &World,
        (min, max): (IVec3, IVec3),
        wanted: impl Fn(IVec3, Poi) -> bool,
    ) -> Option<usize> {
        let first = world_to_chunk_coords(min.x, min.z);
        let last = world_to_chunk_coords(max.x, max.z);
        let mut found = Some(0);
        for x in first.0..=last.0 {
            for z in first.1..=last.1 {
                if !self.read(world, (x, z)) {
                    found = None;
                    continue;
                }
                let points = self.columns.get(&(x, z)).map(|column| &column.points);
                let here = points.into_iter().flatten().filter(|&&(place, kind)| {
                    place.cmpge(min).all() && place.cmple(max).all() && wanted(place, kind)
                });
                found = found.map(|sum| sum + here.count());
            }
        }
        found
    }

    /// Have the column's points, reading its blocks when this tick may still;
    /// whether it is done. A column that is not loaded has none.
    fn read(&mut self, world: &World, column: (i32, i32)) -> bool {
        let chunk = world
            .get_resource::<ChunkManager>()
            .and_then(|chunks| chunks.get_by_coords(column.0, column.1));
        let Some((chunk, data)) = chunk.and_then(|c| Some((c, world.get::<ChunkData>(c)?))) else {
            self.columns.remove(&column);
            return true;
        };
        if self
            .columns
            .get(&column)
            .is_some_and(|known| known.chunk == chunk)
        {
            return true;
        }
        let now = world
            .get_resource::<TickCounter>()
            .map_or(0, |tick| tick.current);
        if self.tick != now {
            self.tick = now;
            self.columns_read = 0;
        }
        if self.columns_read >= COLUMNS_PER_TICK {
            return false;
        }
        self.columns_read += 1;
        let mut points = Vec::new();
        'column: for bottom in data.inner.block_bounds().step_by(16) {
            if !data
                .inner
                .section_may_contain(bottom, |state| self.kind(state).is_some())
            {
                continue;
            }
            for y in bottom..bottom + 16 {
                for x in 0..16u8 {
                    for z in 0..16u8 {
                        let state = data.inner.get_block(x, y as i16, z);
                        let Some(kind) = self.kind(state) else {
                            continue;
                        };
                        let place = IVec3::new(
                            column.0 * 16 + i32::from(x),
                            y,
                            column.1 * 16 + i32::from(z),
                        );
                        points.push((place, kind));
                        if points.len() == POINTS_PER_COLUMN {
                            break 'column;
                        }
                    }
                }
            }
        }
        self.columns.insert(column, Column { chunk, points });
        true
    }

    fn change(&mut self, place: IVec3, old: Option<Poi>, new: Option<Poi>) {
        let key = world_to_chunk_coords(place.x, place.z);
        let Some(column) = self.columns.get_mut(&key) else {
            return;
        };
        if old.is_some() && column.points.len() == POINTS_PER_COLUMN {
            // There may be points beyond the ones kept: read it again.
            self.columns.remove(&key);
            return;
        }
        column.points.retain(|(known, _)| *known != place);
        if let Some(kind) = new
            && column.points.len() < POINTS_PER_COLUMN
        {
            column.points.push((place, kind));
        }
    }
}

/// The point at `place`; `None` while its column is not loaded.
pub fn at(world: &World, points: &PointsOfInterest, place: IVec3) -> Option<Option<Poi>> {
    world.block_at(place).map(|state| points.kind(state))
}

/// Whether the bed with its head at `head` has two free blocks above it.
pub fn has_headroom(world: &World, head: IVec3) -> bool {
    let mut boxes = Vec::new();
    (1..=2).all(|up| {
        let above = world.block_at(head + IVec3::Y * up);
        above.is_none_or(|state| {
            boxes.clear();
            block_collision_boxes(state, &mut boxes);
            boxes.is_empty()
        })
    })
}

/// Observer: points placed and removed in the columns read so far.
pub fn note_change(changed: On<BlockChanged>, mut points: ResMut<PointsOfInterest>) {
    let event = changed.event();
    let (old, new) = (points.kind(event.old_block), points.kind(event.new_block));
    if old != new {
        points.change(event.block_pos, old, new);
    }
}

/// System (`CleanupSet`): drop the points of unloaded columns now and then.
/// Searches do not depend on it.
pub fn forget_unloaded_columns(
    tick: Res<TickCounter>,
    chunks: Res<ChunkManager>,
    mut points: ResMut<PointsOfInterest>,
) {
    if tick.current.is_multiple_of(FORGET_INTERVAL_TICKS) && !points.columns.is_empty() {
        points
            .columns
            .retain(|&(x, z), column| chunks.get_by_coords(x, z) == Some(column.chunk));
    }
}
