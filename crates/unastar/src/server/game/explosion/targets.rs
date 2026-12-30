//! Simultaneous fuses or crystals share a spatial index. Damage, spawns and despawns still take
//! effect between blasts, and the next pass starts from the actors' live positions.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rustc_hash::FxHashMap;

use super::{Blast, Dead, MobKind, PhysicsBody, Player, Position, Target};
use crate::entity::components::{DroppedItem, GameMode};
use crate::entity::player_life::sleep::Sleeping;
use crate::entity::xp_orb::XpOrb;
use crate::registry::collision::Aabb;

type Actors = QueryState<(Entity, &'static Position, Option<&'static PhysicsBody>)>;

#[derive(Resource)]
pub(crate) struct BlastIndex {
    actors: Actors,
    buckets: Buckets,
    batching: bool,
    inserted: Vec<Entity>,
}

impl FromWorld for BlastIndex {
    fn from_world(world: &mut World) -> Self {
        world.add_observer(index_insert);
        Self {
            actors: world.query(),
            buckets: Buckets::default(),
            batching: false,
            inserted: Vec::new(),
        }
    }
}

/// Drops, new fuses and riders or sleepers moved by an earlier hit enter the next query.
fn index_insert(event: On<Insert, (Position, PhysicsBody)>, mut index: ResMut<BlastIndex>) {
    if index.batching {
        // New TNT starts with a zero-sized body until its definition applies.
        index.inserted.push(event.entity);
    }
}

#[derive(Default)]
struct Buckets {
    heads: FxHashMap<IVec3, usize>,
    entries: Vec<(Entity, Option<usize>)>,
    half_width: f64,
    visits: Vec<(Entity, u32)>,
    stamp: u32,
    #[cfg(test)]
    candidates_visited: usize,
}

/// Four-block buckets round down across zero.
fn bucket(at: DVec3) -> IVec3 {
    at.floor().as_ivec3() >> 2
}

impl Buckets {
    /// Retain only a conservative search margin. Hits always read the current body.
    fn insert(&mut self, entity: Entity, at: &Position, body: Option<&PhysicsBody>) {
        if let Some(body) = body {
            self.half_width = self.half_width.max(body.width * 0.5);
        }
        let slot = entity.index() as usize;
        if slot >= self.visits.len() {
            self.visits.resize(slot + 1, (Entity::PLACEHOLDER, 0));
        }
        self.visits[slot] = (entity, 0);
        let next = self.heads.insert(bucket(at.0), self.entries.len());
        self.entries.push((entity, next));
    }

    /// Distance is to feet less half the width. A player's indexed position is at eye height.
    fn around(&mut self, area: &Aabb, near: &mut Vec<Entity>) {
        near.clear();
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            for (_, stamp) in &mut self.visits {
                *stamp = 0;
            }
            self.stamp = 1;
        }
        let grow = DVec3::splat(self.half_width);
        let low = bucket(area.min - grow);
        let high = bucket(area.max + grow + DVec3::Y * super::PLAYER_EYE_HEIGHT);
        #[cfg(test)]
        {
            self.candidates_visited = 0;
        }
        let mut visit = |head: usize| {
            let mut next = Some(head);
            while let Some(i) = next {
                #[cfg(test)]
                {
                    self.candidates_visited += 1;
                }
                let (entity, previous) = self.entries[i];
                let (current, stamp) = &mut self.visits[entity.index() as usize];
                if *current == entity && *stamp != self.stamp {
                    *stamp = self.stamp;
                    near.push(entity);
                }
                next = previous;
            }
        };
        let size = (high - low + IVec3::ONE).as_i64vec3();
        let count = size.x.saturating_mul(size.y).saturating_mul(size.z);
        if count > self.heads.len() as i64 {
            for (&pos, &head) in &self.heads {
                if pos.cmpge(low).all() && pos.cmple(high).all() {
                    visit(head);
                }
            }
        } else {
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    for z in low.z..=high.z {
                        if let Some(&head) = self.heads.get(&IVec3::new(x, y, z)) {
                            visit(head);
                        }
                    }
                }
            }
        }
    }
}

impl BlastIndex {
    /// Take one snapshot for all the actors going off in this exclusive system.
    pub(crate) fn begin(world: &mut World) {
        world.init_resource::<Self>();
        world.resource_scope(|world, mut index: Mut<Self>| {
            let Self {
                actors,
                buckets,
                batching,
                inserted,
            } = &mut *index;
            inserted.clear();
            buckets.heads.clear();
            buckets.entries.clear();
            buckets.half_width = 0.0;
            for (entity, at, body) in actors.iter(world) {
                buckets.insert(entity, at, body);
            }
            *batching = true;
        });
    }

    /// Movements outside the exclusive pass can invalidate any bucket.
    pub(crate) fn end(world: &mut World) {
        world.resource_mut::<Self>().batching = false;
    }

    /// Keep the original player, living mob and loose-item damage order.
    pub(super) fn targets(
        world: &mut World,
        blast: &Blast,
        near: &mut Vec<Entity>,
        out: &mut Vec<Target>,
    ) {
        let single = !world
            .get_resource::<Self>()
            .is_some_and(|index| index.batching);
        if single {
            Self::begin(world);
        }
        let reach = DVec3::splat(blast.reach() + 1.0);
        let area = Aabb::new(blast.damage_centre - reach, blast.damage_centre + reach);
        world.resource_scope(|world, mut index: Mut<Self>| {
            let Self {
                buckets, inserted, ..
            } = &mut *index;
            for entity in inserted.drain(..) {
                if let Some(at) = world.get::<Position>(entity) {
                    buckets.insert(entity, at, world.get::<PhysicsBody>(entity));
                }
            }
            buckets.around(&area, near);
        });
        if single {
            Self::end(world);
        }
        out.clear();
        for &entity in near.iter() {
            if blast.source.is_some_and(|source| source.entity == entity) {
                continue;
            }
            let Ok(actor) = world.get_entity(entity) else {
                continue;
            };
            let Some(at) = actor.get::<Position>() else {
                continue;
            };
            let target = if actor.contains::<Player>() {
                if actor
                    .get::<GameMode>()
                    .is_some_and(|mode| !mode.allows_damage())
                {
                    continue;
                }
                if actor.contains::<Sleeping>() {
                    Target::sleeper(entity, at.0)
                } else {
                    Target::player(entity, at.0)
                }
            } else if let Some(body) = actor.get::<PhysicsBody>() {
                if actor.contains::<MobKind>() && !actor.contains::<Dead>() {
                    Target::mob(entity, at.0, body)
                } else if actor.contains::<DroppedItem>() || actor.contains::<XpOrb>() {
                    Target::loose(entity, at.0, body)
                } else {
                    continue;
                }
            } else {
                continue;
            };
            // A dragon can be within reach by width but entirely above the cube.
            if target.feet.is_finite()
                && area.intersects(&target.aabb)
                && target.distance(blast.damage_centre) <= blast.reach()
            {
                out.push(target);
            }
        }
        out.sort_by_cached_key(|target| {
            let at = world.entity(target.entity).location();
            if target.player || target.loose {
                (
                    if target.player { 0 } else { 2 },
                    at.table_id.as_usize(),
                    at.table_row.index(),
                )
            } else {
                // Dead is sparse, so the living mob query iterates archetypes.
                (1, at.archetype_id.index(), at.archetype_row.index())
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::game::respawn_anchor::anchor_blast;

    #[test]
    fn vertical_buckets_skip_distant_actors_and_visit_reinserted_bodies_once() {
        let mut world = World::new();
        let mut blast = anchor_blast(IVec3::ZERO);
        blast.damage_centre = DVec3::new(0.5, 2.5, 0.5);
        blast.power = 4.0;
        // Feet within reach but eyes in the bucket above the search cube.
        let player = world.spawn((Player, Position::new(0.5, 12.1, 0.5))).id();
        for i in 0..1024 {
            world.spawn((
                DroppedItem,
                Position::new(0.5, 50.0 + f64::from(i), 0.5),
                PhysicsBody::ITEM,
            ));
        }
        let (mut near, mut targets) = (Vec::new(), Vec::new());
        BlastIndex::begin(&mut world);
        let item = world
            .spawn((DroppedItem, Position::new(0.5, 2.5, 0.5), PhysicsBody::ITEM))
            .id();
        world.entity_mut(item).insert(Position::new(0.5, 2.5, 0.5));
        for _ in 0..2 {
            BlastIndex::targets(&mut world, &blast, &mut near, &mut targets);
            assert_eq!(near.len(), 2);
            assert!(world.resource::<BlastIndex>().buckets.candidates_visited <= 4);
            assert_eq!(
                targets.iter().map(|t| t.entity).collect::<Vec<_>>(),
                [player, item]
            );
        }
        BlastIndex::end(&mut world);
    }

    #[test]
    fn blasts_find_wide_bodies_and_new_drops_but_skip_distant_columns() {
        let mut world = World::new();
        let mut blast = anchor_blast(glam::IVec3::ZERO);
        blast.damage_centre = DVec3::new(6.0, 1.0, -0.5);
        blast.power = 4.0;
        let wide = world
            .spawn((
                DroppedItem,
                Position::new(16.5, 1.0, -0.5),
                PhysicsBody::living(6.0, 1.0),
            ))
            .id();
        let player = world.spawn((Player, Position::new(6.0, 2.0, -0.5))).id();
        world.spawn((Player, Position::new(5.0, 2.0, -0.5), GameMode::Creative));
        for i in 0..1000 {
            world.spawn((
                DroppedItem,
                Position::new(500.0 + f64::from(i), 1.0, 0.0),
                PhysicsBody::ITEM,
            ));
        }
        let (mut near, mut targets) = (Vec::new(), Vec::new());
        BlastIndex::begin(&mut world);
        BlastIndex::targets(&mut world, &blast, &mut near, &mut targets);
        assert_eq!(near.len(), 3);
        assert_eq!(
            targets.iter().map(|t| t.entity).collect::<Vec<_>>(),
            [player, wide]
        );
        world.despawn(wide);
        let drop = world
            .spawn((DroppedItem, Position::new(6.0, 1.0, 0.5), PhysicsBody::ITEM))
            .id();
        BlastIndex::targets(&mut world, &blast, &mut near, &mut targets);
        assert_eq!(
            targets.iter().map(|t| t.entity).collect::<Vec<_>>(),
            [player, drop]
        );
        BlastIndex::end(&mut world);
        world.get_mut::<Position>(player).unwrap().0.x = -128.0;
        BlastIndex::targets(&mut world, &blast, &mut near, &mut targets);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].entity, drop);
    }
}
