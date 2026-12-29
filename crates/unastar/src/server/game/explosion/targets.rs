//! Simultaneous fuses or crystals share a column index. Damage, spawns and despawns still take
//! effect between blasts, and the next pass starts from the actors' live positions.

use bevy_ecs::prelude::*;
use glam::DVec3;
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
    columns: Columns,
    batching: bool,
}

impl FromWorld for BlastIndex {
    fn from_world(world: &mut World) -> Self {
        world.add_observer(index_spawn);
        Self {
            actors: world.query(),
            columns: Columns::default(),
            batching: false,
        }
    }
}

/// Include drops and newly primed actors in the next query of this pass.
fn index_spawn(
    event: On<Insert, (Position, PhysicsBody)>,
    actors: Query<(&Position, Option<&PhysicsBody>)>,
    mut index: ResMut<BlastIndex>,
) {
    if index.batching
        && let Ok((at, body)) = actors.get(event.entity)
    {
        index.columns.insert(event.entity, at, body);
    }
}

#[derive(Default)]
struct Columns {
    // Linked buckets keep a single allocation for the actors across all columns.
    heads: FxHashMap<(i32, i32), usize>,
    entries: Vec<(Entity, Option<usize>)>,
    half_width: f64,
}

/// Negative coordinates round down, as for block lookups.
fn column(at: DVec3) -> (i32, i32) {
    ((at.x.floor() as i32) >> 4, (at.z.floor() as i32) >> 4)
}

impl Columns {
    /// Expand the search by the widest body, including actors spanning a border.
    fn insert(&mut self, entity: Entity, at: &Position, body: Option<&PhysicsBody>) {
        if let Some(body) = body {
            self.half_width = self.half_width.max(body.width * 0.5);
        }
        let next = self.heads.insert(column(at.0), self.entries.len());
        self.entries.push((entity, next));
    }

    /// Visit occupied columns directly if the search covers more columns than exist.
    fn around(&self, area: &Aabb, near: &mut Vec<Entity>) {
        near.clear();
        let grow = DVec3::splat(self.half_width);
        let (west, north) = column(area.min - grow);
        let (east, south) = column(area.max + grow);
        let mut visit = |head: usize| {
            let mut next = Some(head);
            while let Some(i) = next {
                let (entity, previous) = self.entries[i];
                near.push(entity);
                next = previous;
            }
        };
        let count = i64::from(east - west + 1) * i64::from(south - north + 1);
        if count > self.heads.len() as i64 {
            for (&(x, z), &head) in &self.heads {
                if (west..=east).contains(&x) && (north..=south).contains(&z) {
                    visit(head);
                }
            }
        } else {
            for x in west..=east {
                for z in north..=south {
                    if let Some(&head) = self.heads.get(&(x, z)) {
                        visit(head);
                    }
                }
            }
        }
        // An actor may have acquired a new body or position since the pass began.
        near.sort_unstable();
        near.dedup();
    }
}

impl BlastIndex {
    /// Take one snapshot for all the actors going off in this exclusive system.
    pub(crate) fn begin(world: &mut World) {
        world.init_resource::<Self>();
        world.resource_scope(|world, mut index: Mut<Self>| {
            let Self {
                actors,
                columns,
                batching,
            } = &mut *index;
            columns.heads.clear();
            columns.entries.clear();
            columns.half_width = 0.0;
            for (entity, at, body) in actors.iter(world) {
                columns.insert(entity, at, body);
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
        world.resource::<Self>().columns.around(&area, near);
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
        out.sort_unstable_by_key(|target| {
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
