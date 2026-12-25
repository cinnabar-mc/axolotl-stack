//! Villages: their bounds and the villagers and golems that belong to them
//! (decision 0129).
//!
//! A village is founded by the first bed claimed away from every other one and
//! is gone with its last claim. It is 65 blocks wide and 25 high around that
//! bed and grows by just enough to hold every further place its villagers
//! claim. A place at most [`JOIN`] outside a village joins it, the nearest one
//! if there are several; one farther away founds its own.
//!
//! Nothing here looks at blocks or at the world. Places come and go with the
//! [`Claims`](super::poi::Claims) of loaded villagers, people with their
//! [`Member`] component, both through component hooks, so what is unloaded,
//! dies or turns into something else is out of its village at once.
//!
//! The numbers are public accounts of Bedrock (the Minecraft Wiki and the
//! `village_bounding_boxes` pack). [`MAX_SPAN`] is ours: it bounds what one
//! census reads, whatever players build.

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use glam::IVec3;

use super::census::Census;
use super::standing::{Aggressor, Standings};

/// How far a new village reaches from its first bed.
const HALF_SIZE: IVec3 = IVec3::new(32, 12, 32);
/// How far outside a village a place may lie and still join it.
const JOIN: IVec3 = IVec3::new(32, 52, 32);
/// The widest a village grows.
const MAX_SPAN: i32 = 256;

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

    fn including(self, place: IVec3) -> Self {
        Self {
            min: self.min.min(place),
            max: self.max.max(place),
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
        (self.min - block).max(block - self.max).max(IVec3::ZERO)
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
    let member = world.get::<Member>(context.entity).copied();
    if let Some(member) = member
        && let Some(mut villages) = world.get_resource_mut::<Villages>()
        && let Some(village) = villages.get_mut(member.village)
    {
        let people = village.people(member.role);
        people.retain(|&other| other != context.entity);
    }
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
}

#[derive(Debug)]
pub struct Village {
    /// The places its villagers claimed, in the order they first did.
    places: Vec<IVec3>,
    bounds: Bounds,
    villagers: Vec<Entity>,
    defenders: Vec<Entity>,
    pub standings: Standings,
    /// Who hurt its villagers a moment ago.
    pub aggressors: Vec<Aggressor>,
    pub census: Census,
}

impl Village {
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    /// The villagers that live here, children and those without a bed too.
    pub fn villagers(&self) -> &[Entity] {
        &self.villagers
    }

    pub fn defenders(&self) -> &[Entity] {
        &self.defenders
    }

    fn people(&mut self, role: Role) -> &mut Vec<Entity> {
        match role {
            Role::Villager => &mut self.villagers,
            Role::Defender => &mut self.defenders,
        }
    }

    /// The smallest bounds for the places left.
    fn fit(&mut self) {
        if let Some((first, others)) = self.places.split_first() {
            self.bounds = others
                .iter()
                .fold(Bounds::around(*first), |bounds, &place| {
                    bounds.including(place)
                });
        }
    }
}

/// The villages of this world.
#[derive(Resource, Debug, Default)]
pub struct Villages {
    villages: BTreeMap<VillageId, Village>,
    /// The village of each claimed place, and how many villagers claim it (a
    /// bell is everyone's).
    places: HashMap<IVec3, (VillageId, u32)>,
    next: u32,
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
        self.places.get(&place).map(|(id, _)| *id)
    }

    /// The village `block` lies in; the one with the nearest centre where two
    /// overlap.
    pub fn at(&self, block: IVec3) -> Option<VillageId> {
        self.villages
            .iter()
            .filter(|(_, village)| village.bounds.contains(block))
            .min_by_key(|(_, village)| village.bounds.centre().distance_squared(block))
            .map(|(id, _)| *id)
    }

    /// A villager claims `place`. Returns the village it founded by that.
    pub(super) fn claim(&mut self, place: IVec3) -> Option<VillageId> {
        if let Some((_, claims)) = self.places.get_mut(&place) {
            *claims += 1;
            return None;
        }
        let joined = self.joins(place);
        let id = joined.unwrap_or_else(|| self.found(place));
        self.places.insert(place, (id, 1));
        if let Some(village) = self.villages.get_mut(&id) {
            village.places.push(place);
            village.bounds = village.bounds.including(place);
        }
        joined.is_none().then_some(id)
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
                fits.then_some((gap.length_squared(), *id))
            })
            .min()
            .map(|(_, id)| id)
    }

    fn found(&mut self, place: IVec3) -> VillageId {
        let id = VillageId(self.next);
        self.next = self.next.wrapping_add(1);
        let village = Village {
            places: Vec::new(),
            bounds: Bounds::around(place),
            villagers: Vec::new(),
            defenders: Vec::new(),
            standings: Standings::default(),
            aggressors: Vec::new(),
            census: Census::default(),
        };
        self.villages.insert(id, village);
        id
    }

    /// A villager gives `place` up. A village without places goes with the
    /// next [`Self::forget_empty`]: one villager that swaps its only bed for
    /// another keeps its village.
    pub(super) fn release(&mut self, place: IVec3) {
        let Some((id, claims)) = self.places.get_mut(&place) else {
            return;
        };
        *claims -= 1;
        if *claims > 0 {
            return;
        }
        let id = *id;
        self.places.remove(&place);
        if let Some(village) = self.villages.get_mut(&id) {
            village.places.retain(|&other| other != place);
            village.fit();
        }
    }

    pub(super) fn forget_empty(&mut self) {
        self.villages
            .retain(|_, village| !village.places.is_empty());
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

    #[test]
    fn a_village_starts_around_its_first_bed_and_grows_just_enough() {
        let mut villages = Villages::default();
        let id = villages.claim(bed(0, 64)).expect("founded");
        let size = |villages: &Villages| {
            let bounds = villages.get(id).unwrap().bounds();
            (bounds.max - bounds.min + IVec3::ONE).to_array()
        };
        assert_eq!(size(&villages), [65, 25, 65]);
        assert_eq!(villages.claim(bed(20, 70)), None, "inside");
        assert_eq!(size(&villages), [65, 25, 65]);
        // Its border is at 32: 64 is the last place that joins.
        assert_eq!(villages.claim(bed(64, 64)), None);
        assert_eq!(size(&villages), [97, 25, 65]);
        assert_eq!(villages.get(id).unwrap().bounds().centre(), bed(16, 64));
        villages.release(bed(64, 64));
        assert_eq!(size(&villages), [65, 25, 65]);
    }

    #[test]
    fn a_place_joins_the_nearest_village_in_reach_or_founds_one() {
        let mut villages = Villages::default();
        let west = villages.claim(bed(0, 64)).unwrap();
        let east = villages.claim(bed(97, 64)).expect("33 blocks off");
        assert_ne!(west, east);
        // Between the borders at 32 and 65.
        villages.claim(bed(45, 64));
        villages.claim(bed(60, 64));
        assert_eq!(villages.of_place(bed(45, 64)), Some(west));
        assert_eq!(villages.of_place(bed(60, 64)), Some(east));
        assert!(villages.claim(bed(0, 64 + 12 + 53)).is_some(), "too high");
        assert_eq!(villages.at(bed(-10, 64)), Some(west));
        assert_eq!(villages.at(bed(-60, 64)), None);
    }

    #[test]
    fn a_village_ends_with_its_last_claim_and_leaves_nothing() {
        let mut villages = Villages::default();
        villages.claim(bed(0, 64));
        // A bell two villagers claim.
        villages.claim(bed(5, 64));
        villages.claim(bed(5, 64));
        villages.release(bed(0, 64));
        villages.release(bed(5, 64));
        villages.forget_empty();
        assert_eq!(villages.len(), (1, 1));
        villages.release(bed(5, 64));
        villages.release(bed(5, 64));
        villages.forget_empty();
        assert_eq!(villages.len(), (0, 0));
    }

    #[test]
    fn a_chain_of_beds_does_not_make_an_endless_village() {
        let mut villages = Villages::default();
        for step in 0..100 {
            villages.claim(bed(step * 30, 64));
        }
        assert!(villages.len().0 > 5);
        for (_, village) in villages.iter_mut() {
            let bounds = village.bounds();
            assert!((bounds.max - bounds.min).x <= MAX_SPAN);
        }
    }
}
