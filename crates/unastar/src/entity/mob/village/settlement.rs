//! Villages: their bounds and the villagers and golems that belong to them
//! (decision 0129).
//!
//! A village is founded by a claimed bed and is gone with its last claim. It is
//! 65 blocks wide and 25 high around that bed and grows by just enough to hold
//! every further place its villagers claim. When one is given up it is the room around
//! its oldest bed and the places left. A place at most [`JOIN`] outside a
//! village joins it, the one with the nearest middle if there are several: 96 blocks from
//! an only bed. A bed farther off founds a village if the new one's border would be more
//! than [`TOO_CLOSE`] from every other: 98 blocks from bed to bed sideways, 77 up.
//! One 97 blocks off does neither and belongs to no village until one grows near it
//! or another ends.
//!
//! That distance is asked for when a village is founded only: villages that
//! grow may come nearer and overlap. A bed counts for one of them only
//! ([`Villages::owner_of_bed`]).
//!
//! Nothing here looks at blocks. Places come and go with the
//! [`Claims`](super::poi::Claims) of loaded villagers, people with their
//! [`Member`] component, both through component hooks, so what is unloaded,
//! dies or turns into something else is out of its village at once. Only a
//! golem or cat that unloads stays counted, by its unique id, until it is back
//! or the village ends: or a village would replace every one it lost sight of.
//!
//! The size, the growth, which of two villages a bed joins and both distances sideways
//! are those of the villages BDS 1.26.51 saved (`measured/technical/village_bounds.json`).
//! There the room is around the bed of whoever its list of villagers begins with, which
//! may be another one when somebody moves in or the server starts: 85 of 90 saved villages
//! fit that. Ours stays with the oldest. The heights are public
//! accounts of Bedrock (the Minecraft Wiki and the `village_bounding_boxes` pack).
//! [`MAX_SPAN`] and [`MAX_AWAY`] are ours: they bound what one census reads
//! and what is remembered, whatever players build.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use glam::IVec3;

use super::census::Census;
use super::saved::SavedVillages;
use super::standing::{Aggressor, Fades, Standing, Standings};
use crate::entity::components::Position;
use crate::entity::mob::persistence::MobUniqueId;
use crate::entity::mob::state::Dead;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};

/// How far a new village reaches from its first bed.
const HALF_SIZE: IVec3 = IVec3::new(32, 12, 32);
/// How far outside a village a place may lie and still join it.
const JOIN: IVec3 = IVec3::new(64, 52, 64);
/// The most there may be between two borders for no new village to fit.
const TOO_CLOSE: IVec3 = IVec3::new(33, 52, 33);
/// The widest a village grows.
const MAX_SPAN: i32 = 256;
/// No block lies farther out.
const FARTHEST: i32 = 40_000_000;
/// The most places a village knows. Its villagers still find those in their own reach.
const MOST_SEEN: usize = 512;
/// The most unloaded golems and cats remembered.
const MAX_AWAY: usize = 1024;

/// A box of blocks, both corners included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub min: IVec3,
    pub max: IVec3,
}

impl Bounds {
    fn around(place: IVec3) -> Self {
        Self {
            min: place - HALF_SIZE,
            max: place + HALF_SIZE,
        }
    }

    pub(super) fn including(self, place: IVec3) -> Self {
        self.union(Self {
            min: place,
            max: place,
        })
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    pub fn grown(self, by: i32) -> Self {
        Self {
            min: self.min - IVec3::splat(by),
            max: self.max + IVec3::splat(by),
        }
    }

    pub fn contains(self, block: IVec3) -> bool {
        self.gap(block) == IVec3::ZERO
    }

    /// How far outside the box `block` is on each axis.
    fn gap(self, block: IVec3) -> IVec3 {
        self.gap_to(Self {
            min: block,
            max: block,
        })
    }

    /// How far two boxes are apart on each axis.
    fn gap_to(self, other: Self) -> IVec3 {
        (self.min - other.max)
            .max(other.min - self.max)
            .max(IVec3::ZERO)
    }

    /// Whether no corner is on the wrong side of the other.
    pub fn ordered(self) -> bool {
        self.min.cmple(self.max).all()
    }

    /// Whether a village can have these bounds (a saved raid's).
    pub fn plausible(self) -> bool {
        let span = |min: i32, max: i32, most: i32| {
            max.checked_sub(min)
                .is_some_and(|span| (0..=most).contains(&span))
        };
        let far = |at: IVec3| at.abs().max_element() > FARTHEST;
        span(self.min.x, self.max.x, MAX_SPAN)
            && span(self.min.y, self.max.y, 2 * MAX_SPAN)
            && span(self.min.z, self.max.z, MAX_SPAN)
            && !far(self.min)
            && !far(self.max)
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.gap_to(other) == IVec3::ZERO
    }

    pub fn centre(self) -> IVec3 {
        let sum = self.min + self.max;
        IVec3::new(
            sum.x.div_euclid(2),
            sum.y.div_euclid(2),
            sum.z.div_euclid(2),
        )
    }
}

/// Names a village while it lasts; never used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VillageId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Villager,
    /// An iron golem of the village.
    Defender,
    /// A cat in the village.
    Cat,
}

/// The mob belongs to a village. One that is gone counts as none.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet", on_insert = joined, on_replace = left)]
pub struct Member {
    pub village: VillageId,
    pub role: Role,
}

fn joined(mut world: DeferredWorld<'_>, context: HookContext) {
    let member = world.get::<Member>(context.entity).copied();
    if let Some(member) = member
        && let Some(mut villages) = world.get_resource_mut::<Villages>()
        && let Some(village) = villages.get_mut(member.village)
    {
        village.people(member.role).push(context.entity);
    }
}

fn left(mut world: DeferredWorld<'_>, context: HookContext) {
    let Some(member) = world.get::<Member>(context.entity).copied() else {
        return;
    };
    let unloaded = unloading(&world, context.entity);
    if member.role == Role::Villager
        && let Some(id) = unloaded
    {
        crate::entity::mob::raid::villager_unloaded(&mut world, member.village, id);
    }
    // Its village's records keep who unloads, and what the village thinks by then.
    let id = world.get::<MobUniqueId>(context.entity).map(|id| id.0);
    if let Some(id) = id {
        if unloaded.is_some() {
            super::saved::keep(&mut world, context.entity, id, member.village);
        } else if let Some(mut saved) = world.get_resource_mut::<SavedVillages>() {
            saved.forget(id);
        }
    }
    let away = unloaded.filter(|_| member.role != Role::Villager);
    let Some(mut villages) = world.get_resource_mut::<Villages>() else {
        return;
    };
    if let Some(village) = villages.get_mut(member.village) {
        let people = village.people(member.role);
        people.retain(|&other| other != context.entity);
    }
    if let Some(id) = away
        && villages.away.len() < MAX_AWAY
    {
        villages.away.insert(id, member);
    }
}

/// The unique id of `mob` if it is unloaded with its chunk, whose blocks an
/// unload takes out before the mobs.
pub(in crate::entity::mob) fn unloading(world: &DeferredWorld<'_>, mob: Entity) -> Option<i64> {
    let feet = world.get::<Position>(mob)?.0.floor().as_ivec3();
    let (x, z) = world_to_chunk_coords(feet.x, feet.z);
    let chunk = world.get_resource::<ChunkManager>()?.get_by_coords(x, z)?;
    let goes = world.get::<ChunkData>(chunk).is_none() && world.get::<Dead>(mob).is_none();
    world
        .get::<MobUniqueId>(mob)
        .filter(|_| goes)
        .map(|id| id.0)
}

/// Put `mob` in the village of `member`, or in none.
pub fn enrol(world: &mut World, mob: Entity, member: Option<Member>) {
    if world.get::<Member>(mob).copied() == member {
        return;
    }
    let mut entity = world.entity_mut(mob);
    match member {
        Some(member) => entity.insert(member),
        None => entity.remove::<Member>(),
    };
    // It is here, whatever its chunk looks like.
    let id = world.get::<MobUniqueId>(mob).map(|id| id.0);
    if let Some(id) = id
        && let Some(mut villages) = world.get_resource_mut::<Villages>()
    {
        villages.away.remove(&id);
    }
}

/// The golem or cat `mob`, whose record names it `id`, is loaded again: it
/// belongs to the village that still counts it.
pub(super) fn returned(world: &mut World, mob: Entity, id: i64) {
    let member = world
        .get_resource_mut::<Villages>()
        .and_then(|mut villages| villages.away.remove(&id));
    if member.is_some() {
        enrol(world, mob, member);
    }
}

#[derive(Debug)]
pub struct Village {
    /// The places its villagers claimed, in the order they first did, but the beds
    /// before the others.
    places: Vec<IVec3>,
    /// How many of them are beds.
    beds: usize,
    bounds: Bounds,
    /// The beds, job sites and bells its villagers ever looked at, claimed or not.
    seen: HashSet<IVec3>,
    villagers: Vec<Entity>,
    defenders: Vec<Entity>,
    cats: Vec<Entity>,
    pub standings: Standings,
    /// Who hurt its villagers a moment ago.
    pub aggressors: Vec<Aggressor>,
    pub census: Census,
    /// The tick it may get its next cat; `None` before its first tick.
    pub(super) next_cat: Option<u64>,
    /// When its standings fade next.
    pub(super) fades: Option<Fades>,
    /// Its records, once it has any.
    pub(super) record: Option<Arc<str>>,
}

impl Village {
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    /// The villagers that live here, children and those without a bed too.
    pub fn villagers(&self) -> &[Entity] {
        &self.villagers
    }

    /// The beds, job sites and bells its villagers claim.
    pub fn places(&self) -> &[IVec3] {
        &self.places
    }

    /// The beds, job sites and bells its villagers know of; some may be gone.
    pub(super) fn known(&self) -> impl Iterator<Item = IVec3> {
        self.seen.iter().copied()
    }

    /// One of its villagers saw `places`.
    pub(super) fn learn(&mut self, places: impl IntoIterator<Item = IVec3>) {
        for place in places {
            if self.seen.len() >= MOST_SEEN {
                return;
            }
            if self.bounds.gap(place).cmple(JOIN).all() {
                self.seen.insert(place);
            }
        }
    }

    /// There is nothing at `places` any more.
    pub(super) fn forget(&mut self, places: &[IVec3]) {
        for place in places {
            self.seen.remove(place);
        }
    }

    pub fn defenders(&self) -> &[Entity] {
        &self.defenders
    }

    fn people(&mut self, role: Role) -> &mut Vec<Entity> {
        match role {
            Role::Villager => &mut self.villagers,
            Role::Defender => &mut self.defenders,
            Role::Cat => &mut self.cats,
        }
    }

    /// The smallest bounds for the places left. The room around the oldest bed gives way
    /// where the village would be too wide with it.
    fn fit(&mut self) {
        let Some((&first, others)) = self.places.split_first() else {
            return;
        };
        let alone = Bounds {
            min: first,
            max: first,
        };
        let held = others
            .iter()
            .fold(alone, |bounds, &place| bounds.including(place));
        let whole = held.union(Bounds::around(first));
        let over = (whole.max - whole.min - IVec3::splat(MAX_SPAN)).with_y(0);
        // At most one side of the places has room beyond them then.
        let min = (whole.min + over.max(IVec3::ZERO)).min(held.min);
        let widest = (min + IVec3::splat(MAX_SPAN)).with_y(whole.max.y);
        self.bounds = Bounds {
            min,
            max: whole.max.min(widest).max(held.max),
        };
    }
}

/// A place that villagers claim.
#[derive(Debug, Clone, Copy)]
struct Claimed {
    /// The village it is part of, if any.
    of: Option<VillageId>,
    /// How many claim it (a bell is everyone's).
    claims: u32,
    bed: bool,
}

/// The villages of this world.
#[derive(Resource, Debug, Default)]
pub struct Villages {
    villages: BTreeMap<VillageId, Village>,
    /// The claimed places.
    places: HashMap<IVec3, Claimed>,
    /// The golems and cats that are unloaded, by unique id.
    away: HashMap<i64, Member>,
    next: u32,
}

/// The one of `villages` that `block` lies in; the one with the nearest middle
/// where some overlap.
fn nearest(villages: impl Iterator<Item = (VillageId, Bounds)>, block: IVec3) -> Option<VillageId> {
    villages
        .filter(|(_, bounds)| bounds.contains(block))
        .min_by_key(|(id, bounds)| (bounds.centre().distance_squared(block), *id))
        .map(|(id, _)| id)
}

impl Villages {
    pub fn get(&self, id: VillageId) -> Option<&Village> {
        self.villages.get(&id)
    }

    pub fn get_mut(&mut self, id: VillageId) -> Option<&mut Village> {
        self.villages.get_mut(&id)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (VillageId, &mut Village)> {
        self.villages.iter_mut().map(|(id, village)| (*id, village))
    }

    /// The village one of whose villagers claimed `place`.
    pub fn of_place(&self, place: IVec3) -> Option<VillageId> {
        self.places.get(&place)?.of
    }

    /// The village `block` lies in; the one with the nearest middle where some
    /// overlap.
    pub fn at(&self, block: IVec3) -> Option<VillageId> {
        nearest(self.bounds(), block)
    }

    /// The village a villager without a bed that stands at `block` belongs to: the one it
    /// is in, else of those at most as far off as a bed may be to join the one with the
    /// nearest middle.
    pub(super) fn around(&self, block: IVec3) -> Option<VillageId> {
        self.at(block).or_else(|| {
            self.bounds()
                .filter(|(_, bounds)| bounds.gap(block).cmple(JOIN).all())
                .min_by_key(|(id, bounds)| (bounds.centre().distance_squared(block), *id))
                .map(|(id, _)| id)
        })
    }

    /// Whether `block` is in a village or at most `margin` blocks outside one.
    pub fn is_near(&self, block: IVec3, margin: i32) -> bool {
        self.bounds()
            .any(|(_, bounds)| bounds.grown(margin).contains(block))
    }

    /// The village with the border nearest to `block`, at most `range` blocks
    /// off if that is given.
    pub fn closest(&self, block: IVec3, range: Option<f64>) -> Option<&Village> {
        self.villages
            .values()
            .map(|village| (village.bounds.gap(block).as_dvec3().length(), village))
            .filter(|(gap, _)| range.is_none_or(|range| *gap <= range))
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, village)| village)
    }

    fn bounds(&self) -> impl Iterator<Item = (VillageId, Bounds)> {
        self.villages
            .iter()
            .map(|(id, village)| (*id, village.bounds))
    }

    /// The villages that reach into `bounds`.
    pub fn overlapping(&self, bounds: Bounds) -> Vec<(VillageId, Bounds)> {
        self.bounds()
            .filter(|(_, other)| other.overlaps(bounds))
            .collect()
    }

    /// The one village `bed` counts for: its owner's, or for a free bed the
    /// one of `around` ([`Self::overlapping`]) with the nearest middle.
    pub fn owner_of_bed(&self, bed: IVec3, around: &[(VillageId, Bounds)]) -> Option<VillageId> {
        self.of_place(bed)
            .or_else(|| nearest(around.iter().copied(), bed))
    }

    /// How many iron golems the village has, unloaded ones too.
    pub fn golems(&self, id: VillageId) -> usize {
        let here = self.get(id).map_or(0, |village| village.defenders.len());
        here + self.unloaded(id, Role::Defender)
    }

    /// How many cats are in the village, tamed ones and unloaded ones too.
    pub fn cats(&self, id: VillageId) -> usize {
        let here = self.get(id).map_or(0, |village| village.cats.len());
        here + self.unloaded(id, Role::Cat)
    }

    fn unloaded(&self, village: VillageId, role: Role) -> usize {
        let member = Member { village, role };
        self.away.values().filter(|&&away| away == member).count()
    }

    /// A villager claims `place`, which joins a village in reach.
    pub(super) fn claim(&mut self, place: IVec3, bed: bool) {
        let new = Claimed {
            of: None,
            claims: 0,
            bed,
        };
        self.places.entry(place).or_insert(new).claims += 1;
        self.join(place);
    }

    /// The claimed `place` joins the village in reach with the nearest middle, unless it
    /// belongs to one.
    pub(super) fn join(&mut self, place: IVec3) {
        if self
            .places
            .get(&place)
            .is_some_and(|claimed| claimed.of.is_none())
            && let Some(id) = self.joins(place)
        {
            self.add(id, place);
        }
    }

    /// The claimed `bed` founds a village if it belongs to none and there is
    /// room for one. Returns the new village.
    pub(super) fn found(&mut self, bed: IVec3) -> Option<VillageId> {
        let of = self.places.get(&bed)?.of;
        let bounds = Bounds::around(bed);
        let crowded = |(_, other): (VillageId, Bounds)| other.gap_to(bounds).cmple(TOO_CLOSE).all();
        if of.is_some() || self.bounds().any(crowded) {
            return None;
        }
        let id = VillageId(self.next);
        self.next = self.next.wrapping_add(1);
        let village = Village {
            places: Vec::new(),
            beds: 0,
            bounds,
            seen: HashSet::new(),
            villagers: Vec::new(),
            defenders: Vec::new(),
            cats: Vec::new(),
            standings: Standings::default(),
            aggressors: Vec::new(),
            census: Census::default(),
            next_cat: None,
            fades: None,
            record: None,
        };
        self.villages.insert(id, village);
        self.add(id, bed);
        Some(id)
    }

    fn add(&mut self, id: VillageId, place: IVec3) {
        if let (Some(village), Some(claimed)) =
            (self.villages.get_mut(&id), self.places.get_mut(&place))
        {
            claimed.of = Some(id);
            if claimed.bed {
                village.places.insert(village.beds, place);
                village.beds += 1;
            } else {
                village.places.push(place);
            }
            village.bounds = village.bounds.including(place);
        }
    }

    /// The village a new place becomes part of.
    fn joins(&self, place: IVec3) -> Option<VillageId> {
        self.villages
            .iter()
            .filter_map(|(id, village)| {
                let gap = village.bounds.gap(place);
                let grown = village.bounds.including(place);
                let span = grown.max - grown.min;
                let fits = gap.cmple(JOIN).all() && span.x <= MAX_SPAN && span.z <= MAX_SPAN;
                let middle = village.bounds.centre();
                fits.then_some((middle.distance_squared(place), *id))
            })
            .min()
            .map(|(_, id)| id)
    }

    /// A villager gives `place` up. A village without places goes with the
    /// next [`Self::forget_empty`]: one villager that swaps its only bed for
    /// another keeps its village. One that is `unloaded` with its chunk has not given
    /// the place up: the village stays as large.
    pub(super) fn release(&mut self, place: IVec3, unloaded: bool) {
        let Some(claimed) = self.places.get_mut(&place) else {
            return;
        };
        claimed.claims -= 1;
        if claimed.claims > 0 {
            return;
        }
        let Claimed { of, bed, .. } = *claimed;
        self.places.remove(&place);
        if let Some(village) = of.and_then(|id| self.villages.get_mut(&id)) {
            village.places.retain(|&other| other != place);
            village.beds -= usize::from(bed);
            if !unloaded {
                village.fit();
            }
        }
    }

    /// The villages that have records, with those.
    pub(super) fn recorded(&self) -> impl Iterator<Item = (&Arc<str>, &Village)> {
        let villages = self.villages.values();
        villages.filter_map(|village| Some((village.record.as_ref()?, village)))
    }

    /// The village `id` is the one of the records `record`, which have these bounds,
    /// standings and unloaded golems and cats, unless it or another has records.
    pub(super) fn recognise(
        &mut self,
        id: VillageId,
        record: &Arc<str>,
        bounds: Option<Bounds>,
        fades: Option<Fades>,
        standings: Vec<Standing>,
        away: Vec<(i64, Role)>,
    ) {
        if self.recorded().any(|(known, _)| known == record) {
            return;
        }
        let Some(village) = self.villages.get_mut(&id) else {
            return;
        };
        if village.record.is_some() {
            return;
        }
        village.record = Some(record.clone());
        village.fades = fades.or(village.fades);
        // Not with the room around the bed that founded it again: that is another one
        // every time, and the village would grow with each start.
        let places = village.places.iter().copied();
        let whole = bounds.map(|bounds| places.fold(bounds, Bounds::including));
        if let Some(whole) = whole.filter(|whole| whole.plausible()) {
            village.bounds = whole;
        }
        for memory in standings {
            village.standings.learn(memory);
        }
        for (mob, role) in away {
            if self.away.len() < MAX_AWAY {
                self.away.insert(mob, Member { village: id, role });
            }
        }
    }

    /// `dwellers` of the village `id` are not coming back, and `places` are all that is
    /// claimed there, by the ones that are not loaded too.
    pub(super) fn lose(&mut self, id: VillageId, dwellers: &[i64], places: &[IVec3]) {
        for dweller in dwellers {
            self.away.remove(dweller);
        }
        if let Some(village) = self.villages.get_mut(&id) {
            village.fit();
            let held = places.iter().copied();
            let whole = held.fold(village.bounds, Bounds::including);
            if whole.plausible() {
                village.bounds = whole;
            }
        }
    }

    pub(super) fn forget_empty(&mut self) {
        let before = self.villages.len();
        self.villages
            .retain(|_, village| !village.places.is_empty());
        if self.villages.len() != before {
            let villages = &self.villages;
            self.away
                .retain(|_, member| villages.contains_key(&member.village));
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> (usize, usize) {
        (self.villages.len(), self.places.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bed(x: i32, y: i32) -> IVec3 {
        IVec3::new(x, y, 0)
    }

    /// A villager claims the bed at `place`; the village it founds by that.
    fn settle(villages: &mut Villages, place: IVec3) -> Option<VillageId> {
        villages.claim(place, true);
        villages.found(place)
    }

    fn size(villages: &Villages, id: VillageId) -> [i32; 3] {
        let bounds = villages.get(id).unwrap().bounds();
        (bounds.max - bounds.min + IVec3::ONE).to_array()
    }

    #[test]
    fn a_village_starts_around_its_first_bed_and_grows_just_enough() {
        let mut villages = Villages::default();
        let id = settle(&mut villages, bed(0, 64)).expect("founded");
        assert_eq!(size(&villages, id), [65, 25, 65]);
        assert_eq!(settle(&mut villages, bed(20, 70)), None, "inside");
        assert_eq!(size(&villages, id), [65, 25, 65]);
        assert_eq!(settle(&mut villages, bed(64, 64)), None);
        assert_eq!(size(&villages, id), [97, 25, 65]);
        assert_eq!(villages.get(id).unwrap().bounds().centre(), bed(16, 64));
        villages.release(bed(64, 64), false);
        assert_eq!(size(&villages, id), [65, 25, 65]);
    }

    /// The villages BDS 1.26.51 saved after another villager had got a bed so many
    /// blocks from the first one or two: their bounds, and the beds they own.
    #[test]
    fn villages_are_as_wide_as_bds_saves_them() {
        use serde_json::Value;
        let recording: Value = serde_json::from_str(include_str!(
            "../../../../../unastar-data/data/measured/technical/village_bounds.json"
        ))
        .unwrap();
        let cases = recording["last bed"].as_object().unwrap();
        assert_eq!(cases.len(), 14);
        for (name, sessions) in cases {
            for session in sessions.as_array().unwrap() {
                // What each villager owned in the end: its bed first, then its table.
                let owned: Vec<(IVec3, bool)> = session
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|village| {
                        let people = village["by villager, in the order of the record"].as_array();
                        people
                            .unwrap()
                            .iter()
                            .flat_map(|own| own.as_array().unwrap())
                    })
                    .map(|place| {
                        let at = |axis: usize| place[axis].as_i64().unwrap() as i32;
                        (IVec3::new(at(1), 64, at(2)), place[0] == "villager")
                    })
                    .collect();
                assert_eq!(played(name, &owned), saved(session), "{name}");
            }
        }

        /// The bounds of each village and the places its villagers own there.
        type Village = [Vec<i32>; 4];

        fn sorted(mut villages: Vec<Village>) -> Vec<Village> {
            villages.sort();
            villages
        }

        fn saved(session: &Value) -> Vec<Village> {
            let numbers = |value: &Value| -> Vec<i32> {
                let numbers = value.as_array().unwrap().iter();
                numbers.map(|n| n.as_i64().unwrap() as i32).collect()
            };
            let villages = session.as_array().unwrap().iter();
            let villages = villages.map(|village| {
                let mut beds = numbers(&village["claimed beds at"]);
                beds.sort_unstable();
                [
                    numbers(&village["west to east"]),
                    numbers(&village["down to up"]),
                    numbers(&village["north to south"]),
                    beds,
                ]
            });
            sorted(villages.collect())
        }

        /// The scene `name`, whose people have only what they `owned` when it ended.
        fn played(name: &str, owned: &[(IVec3, bool)]) -> Vec<Village> {
            let (far, first) = name.split_once(" from the ").unwrap();
            let (first, later) = first.split_once(", then ").unwrap_or((first, ""));
            let mut villages = Villages::default();
            settle(&mut villages, bed(0, 64));
            for (table, _) in owned.iter().filter(|(_, bed)| !bed) {
                villages.claim(*table, false);
            }
            let mut beds = vec![bed(0, 64)];
            if first == "first of two beds" {
                beds.push(IVec3::new(0, 64, 3));
                settle(&mut villages, beds[1]);
            }
            let later = later.split(", ").filter(|x| !x.is_empty());
            for x in [far].into_iter().chain(later) {
                let place = bed(x.parse().unwrap(), 64);
                beds.push(place);
                settle(&mut villages, place);
                // Whoever lives in none looks again.
                for place in &beds {
                    villages.join(*place);
                }
            }
            for left in beds
                .into_iter()
                .filter(|bed| !owned.contains(&(*bed, true)))
            {
                villages.release(left, false);
            }
            villages.forget_empty();
            let all = villages.villages.values().map(|village| {
                let Bounds { min, max } = village.bounds;
                let beds = village.places[..village.beds].iter();
                let mut beds: Vec<i32> = beds.map(|bed| bed.x).collect();
                beds.sort_unstable();
                [
                    vec![min.x, max.x],
                    vec![min.y - 64, max.y - 64],
                    vec![min.z, max.z],
                    beds,
                ]
            });
            sorted(all.collect())
        }
    }

    /// Beds between two villages, 110 blocks from bed to bed, as BDS 1.26.51 gave them
    /// away in two sessions: to the one with the nearer middle, though the other's border
    /// had come nearer. The room is around the oldest bed left, whatever else is older.
    #[test]
    fn a_bed_between_two_villages_joins_the_one_with_the_nearer_middle() {
        for (order, west, east) in [
            ([50, 60].as_slice(), [-32, 50], [60, 142]),
            ([60, 50].as_slice(), [-32, 50], [60, 142]),
            ([55, 40, 70].as_slice(), [-32, 55], [70, 142]),
        ] {
            let mut villages = Villages::default();
            settle(&mut villages, bed(0, 64));
            settle(&mut villages, bed(110, 64)).expect("room for both");
            for x in order {
                assert_eq!(settle(&mut villages, bed(*x, 64)), None);
            }
            let wide: Vec<[i32; 2]> = villages
                .villages
                .values()
                .map(|village| [village.bounds.min.x, village.bounds.max.x])
                .collect();
            assert_eq!(wide, [west, east], "{order:?}");
        }
        // One bed at 0 and a table, one at 97 in no village, one at 48 that joins them;
        // then the first one was left.
        let mut villages = Villages::default();
        let id = settle(&mut villages, bed(0, 64)).unwrap();
        villages.claim(bed(2, 64), false);
        settle(&mut villages, bed(97, 64));
        assert_eq!(villages.of_place(bed(97, 64)), None);
        settle(&mut villages, bed(48, 64));
        villages.join(bed(97, 64));
        villages.release(bed(0, 64), false);
        let bounds = villages.get(id).unwrap().bounds();
        assert_eq!([bounds.min.x, bounds.max.x], [2, 97]);
    }

    #[test]
    fn a_place_joins_the_nearest_village_in_reach() {
        let mut villages = Villages::default();
        let west = settle(&mut villages, bed(0, 64)).unwrap();
        let apart = 2 * HALF_SIZE.x + TOO_CLOSE.x + 1;
        let east = settle(&mut villages, bed(apart, 64)).expect("room between borders");
        assert_ne!(west, east);
        // Between the two borders, nearer to the one and to the other.
        let (by_west, by_east) = (HALF_SIZE.x + 2, apart - HALF_SIZE.x - 2);
        villages.claim(bed(by_west, 64), true);
        villages.claim(bed(by_east, 64), true);
        assert_eq!(villages.of_place(bed(by_west, 64)), Some(west));
        assert_eq!(villages.of_place(bed(by_east, 64)), Some(east));
        assert_eq!(villages.at(bed(-10, 64)), Some(west));
        assert_eq!(villages.at(bed(-60, 64)), None);
    }

    /// Neither a bed too far off to join nor one 65 to 76 above founds a second
    /// village while the two would come too close; it gets one when the first is
    /// gone.
    #[test]
    fn two_villages_keep_their_distance() {
        let mut villages = Villages::default();
        let first = settle(&mut villages, bed(0, 64)).unwrap();
        let joins = HALF_SIZE.x + JOIN.x;
        for near in [bed(joins + 1, 64), bed(0, 129), bed(0, 140)] {
            assert_eq!(settle(&mut villages, near), None, "{near}");
            assert_eq!(villages.of_place(near), None, "{near}");
            villages.release(near, false);
        }
        assert!(settle(&mut villages, bed(0, 141)).is_some(), "53 above");
        let off = joins + 1;
        assert_eq!(settle(&mut villages, bed(off, 64)), None);
        villages.release(bed(0, 64), false);
        villages.forget_empty();
        assert!(villages.get(first).is_none());
        let second = villages.found(bed(off, 64)).expect("room now");
        assert_eq!(villages.of_place(bed(off, 64)), Some(second));
        // A job site founds nothing, but joins what came near it.
        let far = off + joins + 10;
        villages.claim(bed(far, 64), true);
        assert_eq!(villages.of_place(bed(far, 64)), None);
        villages.claim(bed(off + joins - 10, 64), false);
        villages.join(bed(far, 64));
        assert_eq!(villages.of_place(bed(far, 64)), Some(second));
    }

    /// Where two villages overlap a claimed bed counts for its owner's and a
    /// free one for the nearer.
    #[test]
    fn a_bed_counts_for_one_village() {
        let at = |x, z| IVec3::new(x, 64, z);
        let mut villages = Villages::default();
        let west = settle(&mut villages, at(0, 0)).unwrap();
        let east = settle(&mut villages, at(2 * HALF_SIZE.x + TOO_CLOSE.x + 1, 60)).unwrap();
        // The west village grows below the east one, takes a bed beside it, and then grows
        // the other way: by now the east one's middle is nearer to that bed.
        villages.claim(at(64, -10), true);
        villages.claim(at(95, -30), true);
        let (free, claimed) = (at(70, 30), at(66, 28));
        villages.claim(claimed, true);
        villages.claim(at(-60, 0), true);
        let bounds = [west, east].map(|id| villages.get(id).unwrap().bounds());
        for bed in [free, claimed] {
            assert!(bounds.iter().all(|bounds| bounds.contains(bed)), "{bed}");
            assert_eq!(villages.at(bed), Some(east));
        }
        assert_eq!(villages.of_place(claimed), Some(west));
        for bounds in bounds {
            let around = villages.overlapping(bounds);
            assert_eq!(around.len(), 2);
            assert_eq!(villages.owner_of_bed(free, &around), Some(east));
            assert_eq!(villages.owner_of_bed(claimed, &around), Some(west));
        }
    }

    #[test]
    fn a_village_ends_with_its_last_claim_and_leaves_nothing() {
        let mut villages = Villages::default();
        let id = settle(&mut villages, bed(0, 64)).unwrap();
        let role = Role::Defender;
        villages.away.insert(7, Member { village: id, role });
        assert_eq!(villages.golems(id), 1);
        // A bell two villagers claim.
        villages.claim(bed(5, 64), false);
        villages.claim(bed(5, 64), false);
        villages.release(bed(0, 64), false);
        villages.release(bed(5, 64), false);
        villages.forget_empty();
        assert_eq!(villages.len(), (1, 1));
        villages.release(bed(5, 64), false);
        villages.release(bed(5, 64), false);
        villages.forget_empty();
        assert_eq!(villages.len(), (0, 0));
        assert!(villages.away.is_empty());
    }

    #[test]
    fn a_chain_of_beds_does_not_make_an_endless_village() {
        let mut villages = Villages::default();
        for step in 0..100 {
            settle(&mut villages, bed(step * 30, 64));
        }
        assert!(villages.len().0 > 5);
        for (_, village) in villages.iter_mut() {
            let bounds = village.bounds();
            assert!((bounds.max - bounds.min).x <= MAX_SPAN);
        }
    }

    /// The room around the oldest place left does not make a village wider
    /// than it may be, on either side.
    #[test]
    fn a_village_that_loses_its_first_beds_stays_within_its_limit() {
        for side in [1, -1] {
            let mut villages = Villages::default();
            let id = settle(&mut villages, bed(0, 64)).unwrap();
            for x in [-64, -96, -128, 64, 96, 128] {
                villages.claim(bed(x * side, 64), true);
            }
            assert_eq!(size(&villages, id)[0], MAX_SPAN + 1);
            for x in [0, -64, -96] {
                villages.release(bed(x * side, 64), false);
            }
            assert_eq!(size(&villages, id), [MAX_SPAN + 1, 25, 65]);
            let bounds = villages.get(id).unwrap().bounds();
            assert!(bounds.contains(bed(-128, 64)) && bounds.contains(bed(128, 64)));
        }
    }
}
