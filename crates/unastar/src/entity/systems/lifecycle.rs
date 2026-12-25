//! Entity lifecycle systems.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use crate::dimension::DimensionRules;
use crate::entity::births::Newborn;
use crate::entity::components::*;
use crate::item::ItemStack;
use crate::registry::collision::Aabb;
use crate::world::Chunk;

/// System: Tick entity age.
pub fn tick_age(mut query: Query<&mut Age, Without<Newborn>>) {
    for mut age in query.iter_mut() {
        age.tick();
    }
}

/// System: remove dead living entities that are not mobs. Mobs die through
/// `entity::mob::combat::death` (death animation, loot, experience).
#[allow(clippy::type_complexity)]
pub fn despawn_dead(
    mut commands: Commands,
    query: Query<(Entity, &Health), (With<Living>, Without<Mob>)>,
) {
    for (entity, health) in query.iter() {
        if health.is_dead() {
            commands.entity(entity).despawn();
        }
    }
}

/// System: Tick item pickup delay.
pub fn tick_item_pickup_delay(
    mut query: Query<&mut PickupDelay, (With<DroppedItem>, Without<Newborn>)>,
) {
    for mut delay in query.iter_mut() {
        delay.tick();
    }
}

/// System: Tick item despawn timer. The item registry names what stays for ever
/// (the nether star).
#[allow(clippy::type_complexity)]
pub fn tick_item_despawn(
    mut commands: Commands,
    mut query: Query<
        (Entity, &mut DespawnTimer, Option<&ItemEntityStack>),
        (With<DroppedItem>, Without<Newborn>),
    >,
) {
    for (entity, mut timer, stack) in query.iter_mut() {
        let item = stack.and_then(|stack| stack.0.item());
        if item.is_some_and(|item| !item.data().should_despawn) {
            continue;
        }
        timer.tick();
        if timer.should_despawn() {
            commands.entity(entity).despawn();
        }
    }
}

/// How often (in ticks of age) an item looks for neighbours to merge with.
pub const ITEM_MERGE_INTERVAL: u64 = 25;

/// The search reaches 0.75 blocks sideways from an item's middle and 0.25 up and
/// down, so it ends in the cells of a block around it.
const MERGE_CELL: f64 = 1.0;
/// Stacks of its kind an item looks at in one search at most. More only lie so
/// close when none of them fits another, or while a pile merges.
const MAX_MERGE_LOOKS: usize = 64;

/// The items that could merge, by cell and [`merge_kind`].
type MergeCells = HashMap<(IVec3, u64), Vec<Entity>>;

type MergeItems<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Position,
        &'static mut ItemEntityStack,
        &'static mut PickupDelay,
        &'static mut DespawnTimer,
        &'static Age,
    ),
    With<DroppedItem>,
>;

fn merge_cell(position: DVec3) -> IVec3 {
    (position / MERGE_CELL).floor().as_ivec3()
}

/// The same for stacks that may merge, and rarely for others. `None` for a stack
/// that cannot take or join any: a full one, or of an item that does not stack.
fn merge_kind(stack: &ItemStack, delay: &PickupDelay) -> Option<u64> {
    if delay.is_never() || stack.is_empty() || stack.count >= stack.max_stack_size() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    stack.item().map(|item| item.id).hash(&mut hasher);
    (stack.runtime_id, stack.damage).hash(&mut hasher);
    if let Some(data) = stack.nbt() {
        // Books are long. Where they differ further on, the stacks are compared.
        data.len().hash(&mut hasher);
        data[..data.len().min(64)].hash(&mut hasher);
    }
    Some(hasher.finish())
}

/// System: merge nearby identical item stacks.
///
/// Every 25 ticks of age an item searches the items around it (its box grown
/// by 0.5 horizontally); for each other item with the same item, aux value
/// and user data whose pickup delay is not "never", the smaller stack merges
/// into the larger one if their sum fits a stack. The survivor keeps the
/// larger pickup delay and the longer remaining lifetime; the absorbed item
/// is removed and viewers see the new count (`ActorEvent` stack-size
/// update). Behaviour to be confirmed by a BDS capture (see the entities
/// research doc).
pub fn merge_item_entities(mut commands: Commands, mut items: MergeItems) {
    merge_items(&mut commands, &mut items);
}

/// [`merge_item_entities`]; returns how many pairs of stacks it looked at.
fn merge_items(commands: &mut Commands, items: &mut MergeItems) -> usize {
    let mut searchers: Vec<(Entity, DVec3, u64)> = Vec::new();
    for (entity, position, stack, delay, _, age) in items.iter() {
        if age.0 > 0
            && age.0.is_multiple_of(ITEM_MERGE_INTERVAL)
            && let Some(kind) = merge_kind(&stack.0, delay)
        {
            searchers.push((entity, position.0, kind));
        }
    }
    if searchers.is_empty() {
        return 0;
    }
    let mut cells = MergeCells::new();
    for (entity, position, stack, delay, ..) in items.iter() {
        if let Some(kind) = merge_kind(&stack.0, delay) {
            let cell = (merge_cell(position.0), kind);
            cells.entry(cell).or_default().push(entity);
        }
    }
    let mut removed: HashSet<Entity> = HashSet::new();
    let mut compared = 0;
    for (searcher, position, kind) in searchers {
        if removed.contains(&searcher) {
            continue;
        }
        let area = Aabb::from_feet(position, PhysicsBody::ITEM.width, PhysicsBody::ITEM.height)
            .inflate(DVec3::new(0.5, 0.0, 0.5));
        let mut looks = 0;
        'search: for offset in 0..27 {
            let beside = IVec3::new(offset % 3, offset / 3 % 3, offset / 9) - IVec3::ONE;
            let Some(around) = cells.get_mut(&(merge_cell(position).wrapping_add(beside), kind))
            else {
                continue;
            };
            let mut index = 0;
            while let Some(&other) = around.get(index) {
                if removed.contains(&other) || is_full(items, other) {
                    around.swap_remove(index);
                    continue;
                }
                index += 1;
                if other == searcher {
                    continue;
                }
                looks += 1;
                compared += 1;
                if let Some(absorbed) = merge_pair(items, searcher, other, &area) {
                    commands.entity(absorbed).despawn();
                    removed.insert(absorbed);
                    // One it absorbed is no look at a stack that does not fit.
                    looks -= 1;
                    if absorbed == searcher || is_full(items, searcher) {
                        break 'search;
                    }
                }
                if looks >= MAX_MERGE_LOOKS {
                    break 'search;
                }
            }
        }
    }
    compared
}

fn is_full(items: &MergeItems, item: Entity) -> bool {
    items
        .get(item)
        .is_ok_and(|(_, _, stack, ..)| stack.0.count >= stack.0.max_stack_size())
}

/// Merges `searcher` with `other` if that one lies in `area` and both fit one
/// stack. Returns the one that is gone.
fn merge_pair(
    items: &mut MergeItems,
    searcher: Entity,
    other: Entity,
    area: &Aabb,
) -> Option<Entity> {
    let [a, b] = items.get_many_mut([searcher, other]).ok()?;
    let body = PhysicsBody::ITEM;
    if !Aabb::from_feet(b.1.0, body.width, body.height).intersects(area) {
        return None;
    }
    let (mut keep, mut absorb) = if a.2.0.count >= b.2.0.count {
        (a, b)
    } else {
        (b, a)
    };
    let (keep_stack, absorb_stack) = (&keep.2.0, &absorb.2.0);
    let total = u16::from(keep_stack.count) + u16::from(absorb_stack.count);
    if !keep_stack.comparable(absorb_stack)
        || keep_stack.runtime_id != absorb_stack.runtime_id
        || total > u16::from(keep_stack.max_stack_size())
    {
        return None;
    }
    keep.2.0.count = total as u8;
    keep.3.merge(*absorb.3);
    keep.4.ticks_remaining = keep.4.ticks_remaining.max(absorb.4.ticks_remaining);
    absorb.2.0.count = 0;
    Some(absorb.0)
}

/// Entities this far below the world floor are removed (64 blocks under the
/// minimum build height, as dragonfly does).
pub const OUT_OF_WORLD_DEPTH: f64 = 64.0;

/// System: remove physics bodies that fell out of the world.
pub fn despawn_out_of_world(
    mut commands: Commands,
    query: Query<(Entity, &Position), With<PhysicsBody>>,
    rules: Option<Res<DimensionRules>>,
) {
    let bottom = rules.map_or(Chunk::STORAGE.start, |rules| rules.build.start);
    let floor = f64::from(bottom) - OUT_OF_WORLD_DEPTH;
    for (entity, position) in query.iter() {
        if position.0.y < floor {
            commands.entity(entity).despawn();
        }
    }
}

/// System: Tick projectile age and despawn old projectiles.
pub fn tick_projectile_lifetime(
    mut commands: Commands,
    query: Query<(Entity, &Age, &ProjectileHit), With<Projectile>>,
) {
    const MAX_PROJECTILE_AGE: u64 = 1200; // 1 minute
    const MAX_STUCK_TICKS: u32 = 1200; // 1 minute stuck in block

    for (entity, age, hit) in query.iter() {
        // Despawn if too old or stuck too long
        if age.0 > MAX_PROJECTILE_AGE || hit.stuck_ticks > MAX_STUCK_TICKS {
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{EntityRandom, spawn_item_drop};

    fn item(world: &mut World, x: f64, id: &str, count: u8, age: u64) -> Entity {
        let entity = spawn_item_drop(
            world,
            DVec3::new(x, 64.0, 0.5),
            crate::item::test_support::stack(id, count),
            None,
        )
        .unwrap();
        world.get_mut::<Age>(entity).unwrap().0 = age;
        entity
    }

    fn run_merge(world: &mut World) {
        let mut schedule = Schedule::default();
        schedule.add_systems(merge_item_entities);
        schedule.run(world);
    }

    #[test]
    fn nearby_identical_stacks_merge_into_the_larger_one_every_25_ticks() {
        let mut world = World::new();
        world.insert_resource(EntityRandom::seeded(1));
        let small = item(&mut world, 0.5, "minecraft:dirt", 3, 25);
        let large = item(&mut world, 1.2, "minecraft:dirt", 10, 7);
        world.get_mut::<PickupDelay>(small).unwrap().0 = 30;
        world
            .get_mut::<DespawnTimer>(small)
            .unwrap()
            .ticks_remaining = 5900;
        world
            .get_mut::<DespawnTimer>(large)
            .unwrap()
            .ticks_remaining = 100;

        run_merge(&mut world);

        assert!(
            world.get_entity(small).is_err(),
            "the smaller stack is absorbed"
        );
        assert_eq!(world.get::<ItemEntityStack>(large).unwrap().0.count, 13);
        assert_eq!(world.get::<PickupDelay>(large).unwrap().0, 30);
        assert_eq!(
            world.get::<DespawnTimer>(large).unwrap().ticks_remaining,
            5900
        );
    }

    /// Counts what [`merge_items`] looks at when every item searches at once.
    fn compared_in_a_pile(items: impl IntoIterator<Item = (f64, u8)>) -> (World, usize) {
        #[derive(Resource)]
        struct Compared(usize);
        let mut world = World::new();
        world.insert_resource(EntityRandom::seeded(1));
        for (x, count) in items {
            item(&mut world, x, "minecraft:dirt", count, 25);
        }
        world.insert_resource(Compared(0));
        let mut schedule = Schedule::default();
        schedule.add_systems(
            |mut commands: Commands, mut items: MergeItems, mut compared: ResMut<Compared>| {
                compared.0 = merge_items(&mut commands, &mut items);
            },
        );
        schedule.run(&mut world);
        let compared = world.resource::<Compared>().0;
        (world, compared)
    }

    #[test]
    fn a_pile_merges_without_each_item_looking_at_all_others() {
        // Two thousand single items in one block space.
        let (mut world, compared) = compared_in_a_pile((0..2000).map(|_| (0.5, 1)));
        let mut stacks = world.query::<&ItemEntityStack>();
        let counts: Vec<u8> = stacks.iter(&world).map(|stack| stack.0.count).collect();
        assert_eq!(
            counts.iter().map(|&count| u32::from(count)).sum::<u32>(),
            2000
        );
        assert_eq!(counts.len(), 2000usize.div_ceil(64));
        assert!(compared < 2 * 2000, "{compared}");

        // As many that fit no other, close together and far apart.
        for apart in [0.0, 5.0] {
            let pile = (0..2000).map(|index| (f64::from(index) * apart, 40));
            let (mut world, compared) = compared_in_a_pile(pile);
            let mut stacks = world.query::<&ItemEntityStack>();
            assert_eq!(stacks.iter(&world).count(), 2000);
            let most = if apart > 0.0 {
                0
            } else {
                2000 * MAX_MERGE_LOOKS
            };
            assert!(compared <= most, "{apart}: {compared}");
        }
    }

    /// Items on both sides of a cell's border are found.
    #[test]
    fn items_in_neighbouring_cells_merge() {
        for (x, z, y) in [
            (0.7, 0.0, 0.0),
            (-0.7, 0.0, 0.0),
            (0.0, 0.7, 0.0),
            (0.0, 0.0, 0.2),
        ] {
            let mut world = World::new();
            world.insert_resource(EntityRandom::seeded(1));
            let one = item(&mut world, 0.0, "minecraft:dirt", 1, 25);
            let other = item(&mut world, 0.0, "minecraft:dirt", 2, 3);
            let at = world.get::<Position>(one).unwrap().0.with_y(63.9);
            world.get_mut::<Position>(one).unwrap().0 = at;
            world.get_mut::<Position>(other).unwrap().0 = at + DVec3::new(x, y, z);
            run_merge(&mut world);
            assert!(world.get_entity(one).is_err(), "{x} {y} {z}");
            assert_eq!(world.get::<ItemEntityStack>(other).unwrap().0.count, 3);
        }
    }

    #[test]
    fn merging_respects_cadence_distance_item_and_stack_limit() {
        let mut world = World::new();
        world.insert_resource(EntityRandom::seeded(1));
        let off_cadence = item(&mut world, 0.5, "minecraft:dirt", 1, 24);
        let _neighbour = item(&mut world, 0.6, "minecraft:dirt", 1, 3);
        run_merge(&mut world);
        assert!(world.get_entity(off_cadence).is_ok());

        let mut world = World::new();
        let a = item(&mut world, 0.5, "minecraft:dirt", 1, 25);
        let far = item(&mut world, 2.0, "minecraft:dirt", 1, 3);
        let other = item(&mut world, 0.6, "minecraft:stone", 1, 3);
        run_merge(&mut world);
        assert!(world.get_entity(far).is_ok() && world.get_entity(other).is_ok());
        assert_eq!(world.get::<ItemEntityStack>(a).unwrap().0.count, 1);

        let mut world = World::new();
        let a = item(&mut world, 0.5, "minecraft:dirt", 40, 25);
        let b = item(&mut world, 0.6, "minecraft:dirt", 30, 3);
        run_merge(&mut world);
        assert!(world.get_entity(a).is_ok() && world.get_entity(b).is_ok());

        let mut world = World::new();
        let a = item(&mut world, 0.5, "minecraft:dirt", 1, 25);
        let never = item(&mut world, 0.6, "minecraft:dirt", 1, 3);
        world.get_mut::<PickupDelay>(never).unwrap().0 = PickupDelay::NEVER;
        run_merge(&mut world);
        assert!(world.get_entity(a).is_ok() && world.get_entity(never).is_ok());
    }

    #[test]
    fn items_despawn_after_five_minutes_and_below_the_world() {
        let mut world = World::new();
        let old = item(&mut world, 0.5, "minecraft:dirt", 1, 0);
        world.get_mut::<DespawnTimer>(old).unwrap().ticks_remaining = 1;
        let fresh = item(&mut world, 0.5, "minecraft:dirt", 1, 0);
        let fallen = item(&mut world, 5.0, "minecraft:dirt", 1, 0);
        world.get_mut::<Position>(fallen).unwrap().0.y = -128.5;
        let mut schedule = Schedule::default();
        schedule.add_systems((tick_item_despawn, despawn_out_of_world));
        schedule.run(&mut world);
        assert!(world.get_entity(old).is_err());
        assert!(world.get_entity(fallen).is_err());
        assert!(world.get_entity(fresh).is_ok());
        assert_eq!(
            world.get::<DespawnTimer>(fresh).unwrap().ticks_remaining,
            DespawnTimer::ITEM_LIFETIME - 1
        );
    }
}
