//! Gravity-affected blocks (sand, gravel, concrete powder, ...).
//!
//! In the second turn of its chunk after a block was set, and in the first after the
//! block below it changed ([`chunk_work`]), a block with the native `falling` flag
//! whose block below is free (air, fire, liquids, replaceable plants) turns
//! into a `minecraft:falling_block` entity. The entity falls under block
//! physics (gravity 0.04, 0.98 drag) and, on landing, re-places its block if
//! the landing cell is replaceable or drops the block as an item otherwise.
//! An entity still falling after 600 ticks also drops as an item. This is
//! the vanilla behaviour dragonfly implements in `block.gravityAffected` and
//! `entity.FallingBlockBehaviour`.
//!
//! Concrete powder hardens at its gravity check when water is above or beside
//! it, and falling through water it stops, as concrete, in the first cell its
//! middle reaches that has water above or beside it: the surface of a pool, the
//! second cell of a shaft one block wide (BDS 1.26.51,
//! `measured/liquids/liquids_powder_sink.json`).
//!
//! Scaffolding and spikes carry the flag too but fall by rules of their own
//! (`block_update::scaffold`, `block_update::spikes`). Anvils and the tips of
//! hanging spikes hurt what they land on ([`impact`]).

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::chunk_work::{self, ChunkWaits, Column, Due};
use super::liquids::live::SyncMessage;
use super::placement::is_replaceable;
use super::types::BlockRegistryResource;
use crate::entity::components::{
    ActorViewers, Age, FallingBlock, OnGround, PhysicsBody, Position, Rotation, RuntimeId, Velocity,
};
use crate::entity::item_drop::next_actor_id;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId};
use impact::Impact;

pub(crate) mod impact;
pub(crate) mod sync;

/// The turn of its chunk in which a block looks down after it was set (BDS 1.26.51,
/// `technical/order.json`), and after the block below it changed
/// (`technical/order_rest.json`).
const LOOK_WHEN_SET: u64 = 2;
const LOOK_WHEN_GROUND_CHANGED: u64 = 1;

/// Falling blocks still in the air after this many ticks drop as items.
pub const MAX_FALL_TICKS: u64 = 600;

/// Positions to check for unsupported falling blocks. A position waits once, in the
/// order it was first asked for.
#[derive(Resource, Debug, Default)]
pub struct GravityChecks {
    pub(super) waits: ChunkWaits,
    /// The positions of `waits`: every block write asks, and one command can
    /// write half a million blocks in a tick.
    waiting: HashSet<IVec3>,
}

impl GravityChecks {
    fn schedule(&mut self, pos: IVec3, due: u64) {
        if self.waiting.insert(pos) {
            self.waits.add(pos, due);
        }
    }

    /// Remove and return the positions of `chunk` due at `now`, before `until`.
    fn take_due(&mut self, chunk: Column, now: u64, until: Due) -> Vec<IVec3> {
        let due = self.waits.take(chunk, now, until);
        for pos in &due {
            self.waiting.remove(pos);
        }
        due
    }

    pub(super) fn unloaded(&mut self, chunk: Column) {
        for pos in self.waits.unloaded(chunk) {
            self.waiting.remove(&pos);
        }
    }
}

/// Schedule gravity checks for `pos` and the block above it.
pub(super) fn schedule_gravity_checks(world: &mut World, pos: IVec3) {
    let now = chunk_work::time_at(world, pos);
    let mut checks = world.get_resource_or_init::<GravityChecks>();
    checks.schedule(pos, now + LOOK_WHEN_SET);
    checks.schedule(pos + IVec3::Y, now + LOOK_WHEN_GROUND_CHANGED);
}

/// The blocks that wait for their look, and the ticks until it (`super::waits`). Every
/// block write asks for looks; only those at a block that may fall are worth keeping.
pub(super) fn left(world: &World) -> Vec<(IVec3, u64)> {
    let may_fall = |pos: IVec3| {
        let registry = &world.get_resource::<BlockRegistryResource>()?.0;
        registry.get_by_runtime_id(world.block_at(pos)?).map(falls)
    };
    let mut left = world
        .get_resource::<GravityChecks>()
        .map_or_else(Vec::new, |checks| checks.waits.left(world));
    left.retain(|(pos, _)| may_fall(*pos) == Some(true));
    left
}

/// Look at the blocks of a chunk that loaded once those ticks are over.
pub(super) fn resume(world: &mut World, waiting: &[(IVec3, u64)]) {
    for &(pos, ticks) in waiting {
        let due = chunk_work::time_at(world, pos) + ticks;
        let mut checks = world.get_resource_or_init::<GravityChecks>();
        checks.schedule(pos, due);
    }
}

/// Whether a falling block can fall into `pos` (the cell is replaceable).
pub(crate) fn is_free(world: &World, pos: IVec3) -> bool {
    let Some(state) = world.block_at(pos) else {
        return false;
    };
    world
        .get_resource::<BlockRegistryResource>()
        .and_then(|registry| {
            registry
                .0
                .get_by_runtime_id(state)
                .map(|e| is_replaceable(e, state))
        })
        .unwrap_or(false)
}

/// Whether nothing but the lack of a block below makes `entry` fall.
pub(super) fn falls(entry: &BlockEntry) -> bool {
    entry.data.falling
        && !matches!(
            entry.block_id(),
            BlockId::SCAFFOLDING | BlockId::POINTED_DRIPSTONE | BlockId::SULFUR_SPIKE
        )
}

/// The first gravity check of `chunk` that is due.
pub(super) fn first(world: &World, chunk: Column, now: u64) -> Option<Due> {
    world
        .get_resource::<GravityChecks>()?
        .waits
        .first(chunk, now)
}

/// Start the falling blocks of `chunk` whose gravity check is due before `until`.
pub(super) fn check_chunk(world: &mut World, chunk: Column, now: u64, until: Due) {
    let Some(mut checks) = world.get_resource_mut::<GravityChecks>() else {
        return;
    };
    let due = checks.take_due(chunk, now, until);
    for pos in due {
        let Some(state) = world.block_at(pos) else {
            continue;
        };
        let block = world
            .get_resource::<BlockRegistryResource>()
            .and_then(|registry| registry.0.get_by_runtime_id(state))
            .filter(|entry| falls(entry));
        let Some(impact) = block.map(|entry| Impact::of_anvil(entry, pos)) else {
            continue;
        };
        if is_free(world, pos - IVec3::Y) {
            start_falling(world, pos, state, impact);
        } else {
            super::liquids::soak_powder(world, pos);
        }
    }
}

/// The block `state` leaves `pos` as a falling block, which does `impact`
/// where it lands.
pub(crate) fn start_falling(world: &mut World, pos: IVec3, state: u32, impact: Option<Impact>) {
    let_go(world, pos, state, impact);
    super::block_update::world_changed(world, pos, true);
}

/// [`start_falling`] without the block updates of the change.
pub(crate) fn let_go(world: &mut World, pos: IVec3, state: u32, impact: Option<Impact>) {
    let falling = spawn_falling(world, pos, state, impact);
    let air = *crate::world::chunk::blocks::AIR;
    sync::write_block_synced(world, pos, air, falling, SyncMessage::BecameActor);
}

/// The falling block of [`start_falling`], which leaves the block to its caller.
pub(crate) fn spawn_falling(
    world: &mut World,
    pos: IVec3,
    state: u32,
    impact: Option<Impact>,
) -> Entity {
    let runtime_id = next_actor_id(world);
    let mut falling = world.spawn((
        FallingBlock { state },
        Position(DVec3::new(
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        )),
        Velocity::default(),
        Rotation::default(),
        OnGround(false),
        PhysicsBody::FALLING_BLOCK,
        RuntimeId(runtime_id),
        Age(0),
        ActorViewers::default(),
    ));
    if let Some(impact) = impact {
        falling.insert(impact);
    }
    falling.id()
}

/// What a falling block does where it stops.
struct Landing {
    entity: Entity,
    position: DVec3,
    state: u32,
    on_ground: bool,
    impact: Option<Impact>,
}

/// Falling concrete powder in water that hardens it stops there.
fn stop_in_water(world: &mut World) {
    let middle = DVec3::Y * PhysicsBody::FALLING_BLOCK.height / 2.0;
    let falling: Vec<(Entity, IVec3, u32)> = world
        .query::<(Entity, &Position, &FallingBlock)>()
        .iter(world)
        .map(|(entity, position, block)| {
            let cell = (position.0 + middle).floor().as_ivec3();
            (entity, cell, block.state)
        })
        .collect();
    for (entity, cell, state) in falling {
        if let Some(concrete) = super::liquids::stops_falling(world, cell, state) {
            sync::land(world, cell, concrete, entity);
        }
    }
}

/// Exclusive system: land falling blocks that stopped on the ground, or in the
/// water that hardens them.
pub fn land_falling_blocks(world: &mut World) {
    sync::remove_landed(world);
    stop_in_water(world);
    let landed: Vec<Landing> = {
        let mut query = world.query::<(
            Entity,
            &Position,
            &OnGround,
            &FallingBlock,
            &Age,
            Option<&Impact>,
        )>();
        query
            .iter(world)
            .filter(|(_, _, on_ground, _, age, _)| on_ground.0 || age.0 > MAX_FALL_TICKS)
            .map(|(entity, position, on_ground, block, _, impact)| Landing {
                entity,
                position: position.0,
                state: block.state,
                on_ground: on_ground.0,
                impact: impact.copied(),
            })
            .collect()
    };
    for landing in landed {
        let cell = landing.position.floor().as_ivec3();
        let mut state = landing.state;
        if landing.on_ground
            && let Some(impact) = landing.impact
        {
            match impact::land(world, impact, landing.position, state) {
                Some(left) => state = left,
                None => {
                    world.despawn(landing.entity);
                    continue;
                }
            }
        }
        // A spike that fell never stands again: it breaks. So does suspicious sand.
        let breaks = world
            .get_resource::<BlockRegistryResource>()
            .and_then(|registry| registry.0.get_by_runtime_id(state))
            .is_some_and(|entry| {
                super::block_update::spikes::is_spike(entry) || super::utility::is_suspicious(entry)
            });
        if landing.on_ground && !breaks && is_free(world, cell) {
            sync::land(world, cell, state, landing.entity);
            continue;
        }
        world.despawn(landing.entity);
        let drops = if !world
            .get_resource::<crate::world::rules::GameRules>()
            .is_none_or(crate::world::rules::GameRules::drops_entities)
        {
            Vec::new()
        } else if breaks {
            super::block_drops::popped_drops(world, state)
        } else {
            super::block_drops::block_drops(world, state, None)
        };
        for stack in drops {
            super::block_drops::pop_resource(world, cell, stack);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resources::TickCounter;
    use crate::entity::components::DroppedItem;
    use crate::entity::systems::tick_physics;
    use crate::registry::{BlockRegistry, ItemRegistry};
    use crate::server::game::blocks::set_block;
    use crate::server::game::types::{ItemRegistryResource, ServerConfigResource};
    use crate::world::chunk::blocks;
    use crate::world::ecs::{BlockBroadcastEvent, ChunkData, ChunkManager, ChunkPosition};
    use std::sync::Arc;

    /// A world whose chunk (0, 0) has stone at y 60, and that chunk.
    pub(super) fn world() -> (World, Entity) {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        world.insert_resource(BlockRegistryResource(Arc::new(
            BlockRegistry::vanilla().clone(),
        )));
        let mut items = ItemRegistry::new();
        items.load_vanilla();
        world.insert_resource(ItemRegistryResource(Arc::new(items)));
        world.insert_resource(ServerConfigResource(Default::default()));
        world.insert_resource(TickCounter::default());
        world.insert_resource(bevy_ecs::message::Messages::<BlockBroadcastEvent>::default());
        let mut chunk = crate::world::chunk::Chunk::new(0, 0);
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 60, z, *blocks::STONE);
            }
        }
        let chunk = world.spawn(ChunkData::new(chunk)).id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        (world, chunk)
    }

    pub(super) fn run(world: &mut World, ticks: usize) {
        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                chunk_work::tick_chunks,
                tick_physics,
                |mut ages: Query<&mut Age>| ages.iter_mut().for_each(|mut a| a.tick()),
                land_falling_blocks,
            )
                .chain(),
        );
        for _ in 0..ticks {
            schedule.run(world);
            world.resource_mut::<TickCounter>().current += 1;
        }
    }

    fn block(world: &World, chunk: Entity, y: i16) -> u32 {
        world
            .get::<ChunkData>(chunk)
            .unwrap()
            .inner
            .get_block(8, y, 8)
    }

    #[test]
    fn a_position_waits_once_until_its_first_tick() {
        let mut checks = GravityChecks::default();
        let [a, b] = [IVec3::ZERO, IVec3::Y];
        checks.schedule(b, 2);
        checks.schedule(a, 2);
        checks.schedule(b, 3);
        assert!(checks.take_due((0, 0), 1, (9, 0)).is_empty());
        assert_eq!(checks.take_due((0, 0), 2, (9, 0)), [b, a]);
        checks.schedule(b, 4);
        assert_eq!(checks.take_due((0, 0), 4, (9, 0)), [b]);
    }

    #[test]
    fn unsupported_sand_falls_and_lands_on_the_floor() {
        let (mut world, chunk) = world();
        set_block(&mut world, IVec3::new(8, 70, 8), *blocks::SAND, true);
        run(&mut world, 1);
        assert_eq!(block(&world, chunk, 70), *blocks::SAND, "waits two ticks");
        run(&mut world, 2);
        assert_eq!(block(&world, chunk, 70), *blocks::AIR);
        assert_eq!(
            world.query::<&FallingBlock>().iter(&world).count(),
            1,
            "the block became an entity"
        );
        run(&mut world, 60);
        assert_eq!(world.query::<&FallingBlock>().iter(&world).count(), 0);
        assert_eq!(
            block(&world, chunk, 61),
            *blocks::SAND,
            "landed on the stone floor"
        );
    }

    /// Suspicious sand breaks where it lands, and nothing drops.
    #[test]
    fn suspicious_sand_breaks_where_it_lands() {
        let (mut world, chunk) = world();
        let sand = BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:suspicious_sand")
            .unwrap();
        set_block(&mut world, IVec3::new(8, 66, 8), sand, false);
        run(&mut world, 60);
        for y in 61..=66 {
            assert_eq!(block(&world, chunk, y), *blocks::AIR, "{y}");
        }
        assert_eq!(world.query::<&FallingBlock>().iter(&world).count(), 0);
        let mut items = world.query_filtered::<(), With<DroppedItem>>();
        assert_eq!(items.iter(&world).count(), 0);
    }

    #[test]
    fn supported_sand_stays_and_breaking_its_support_drops_it() {
        let (mut world, chunk) = world();
        set_block(&mut world, IVec3::new(8, 61, 8), *blocks::STONE, false);
        set_block(&mut world, IVec3::new(8, 62, 8), *blocks::GRAVEL, false);
        run(&mut world, 5);
        assert_eq!(block(&world, chunk, 62), *blocks::GRAVEL);
        set_block(&mut world, IVec3::new(8, 61, 8), *blocks::AIR, false);
        run(&mut world, 40);
        assert_eq!(block(&world, chunk, 62), *blocks::AIR);
        assert_eq!(block(&world, chunk, 61), *blocks::GRAVEL);
    }

    #[test]
    fn blocks_landing_on_a_torch_drop_as_items() {
        for (entity_drops, expected) in
            [(true, vec!["minecraft:sand".to_string()]), (false, vec![])]
        {
            let (mut world, chunk) = world();
            let mut rules = crate::world::rules::GameRules::default();
            let value = unastar_data::game_rules::GameRuleValue::Bool(entity_drops);
            rules.set_value("doEntityDrops", value).unwrap();
            world.insert_resource(rules);
            let torch = BlockRegistry::vanilla()
                .default_state_id_by_name("minecraft:torch")
                .unwrap();
            set_block(&mut world, IVec3::new(8, 61, 8), torch, false);
            set_block(&mut world, IVec3::new(8, 66, 8), *blocks::SAND, false);
            run(&mut world, 60);
            assert_eq!(block(&world, chunk, 61), torch, "the torch stays");
            assert_eq!(world.query::<&FallingBlock>().iter(&world).count(), 0);
            let items: Vec<String> = world
                .query_filtered::<&crate::entity::components::ItemEntityStack, With<DroppedItem>>()
                .iter(&world)
                .map(|s| s.0.item_id().to_owned())
                .collect();
            assert_eq!(items, expected);
        }
    }
}
