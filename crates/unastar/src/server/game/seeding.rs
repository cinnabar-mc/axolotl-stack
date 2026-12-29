//! One seed for every random source the tick draws from (`--bench-seed`), so that two runs
//! of a scenario roll the same craters, drops, spawns and weather. Without it each source
//! starts from entropy.
//!
//! Ids that only have to differ (saved actors, maps, lodestones, scoreboards) stay random.

use bevy_ecs::prelude::*;
use rand::SeedableRng;
use rand::rngs::StdRng;

use super::chunk_work::ChunkOrder;
use super::crackle::Fires;
use super::explosion::ExplosionRandom;
use super::fire::FireRandom;
use super::random_ticks::RandomTickRandom;
use crate::entity::EntityRandom;
use crate::entity::mob::net::flair::Flair;
use crate::world::weather::cycle::WeatherRandom;

/// Starts the server-wide random sources from `seed`.
pub(super) fn seed_server(world: &mut World, seed: u64) {
    world.insert_resource(WeatherRandom(StdRng::seed_from_u64(seed)));
}

/// Starts the random sources one dimension has for itself from `seed`.
pub(super) fn seed_dimension(world: &mut World, seed: u64) {
    world.insert_resource(EntityRandom::seeded(seed));
    world.insert_resource(ExplosionRandom::seeded(seed));
    world.insert_resource(FireRandom::seeded(seed));
    world.insert_resource(RandomTickRandom(StdRng::seed_from_u64(seed)));
    world.insert_resource(ChunkOrder::seeded(seed));
    world.insert_resource(Flair::seeded(seed));
    world.insert_resource(Fires::seeded(seed));
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, IVec3};
    use rand::RngCore;

    use super::*;
    use crate::dimension::{Dimension, within};
    use crate::entity::components::{
        GameMode, ItemEntityStack, Player, PlayerSession, Position, RuntimeId,
    };
    use crate::item::ItemStack;
    use crate::registry::BlockRegistry;
    use crate::server::game::blocks::{block_at, set_block};
    use crate::server::game::{GameServer, ServerConfig};
    use crate::world::WorldConfig;
    use crate::world::chunk::Chunk;
    use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkViewers};

    fn server(bench_seed: Option<u64>) -> GameServer {
        GameServer::with_config(ServerConfig {
            world: WorldConfig::void_spawn_platform(1),
            bench_seed,
            ..ServerConfig::default()
        })
    }

    /// The first draw of every source, in the Overworld and in the Nether.
    fn draws(bench_seed: Option<u64>) -> Vec<u64> {
        let mut server = server(bench_seed);
        let mut draws = Vec::new();
        for dimension in [Dimension::Overworld, Dimension::Nether] {
            let own = within(server.ecs.world_mut(), dimension, |world| {
                [
                    world.get_resource_or_init::<EntityRandom>().0.next_u64(),
                    world.get_resource_or_init::<ExplosionRandom>().0.next_u64(),
                    world.get_resource_or_init::<FireRandom>().0.next_u64(),
                    world
                        .get_resource_or_init::<RandomTickRandom>()
                        .0
                        .next_u64(),
                    world.get_resource_or_init::<Flair>().0.next_u64(),
                    world.get_resource_or_init::<WeatherRandom>().0.next_u64(),
                ]
            });
            draws.extend(own.unwrap());
        }
        draws
    }

    #[test]
    fn a_seeded_server_draws_the_same_in_every_dimension() {
        let seeded = draws(Some(7));
        assert_eq!(seeded, draws(Some(7)));
        let differs = |other: Vec<u64>| seeded.iter().zip(&other).all(|(a, b)| a != b);
        assert!(differs(draws(Some(8))));
        assert!(
            differs(draws(None)),
            "without a seed the sources start from entropy"
        );
    }

    /// Every cell from `min` to `max`.
    fn cells(min: IVec3, max: IVec3) -> impl Iterator<Item = IVec3> {
        let row = move |x, y| (min.z..=max.z).map(move |z| IVec3::new(x, y, z));
        let layer = move |y| (min.x..=max.x).flat_map(move |x| row(x, y));
        (min.y..=max.y).flat_map(layer)
    }

    fn state(name: &str) -> u32 {
        let blocks = BlockRegistry::vanilla();
        blocks.default_state_id_by_name(name).unwrap()
    }

    /// The blocks nine TNT in a field of dirt leave after going off in a chain, and the stacks
    /// they throw out, where they came to lie.
    fn blown_up(bench_seed: u64) -> (Vec<Option<u32>>, Vec<(ItemStack, DVec3)>) {
        const FLOOR: i32 = 56;
        const TOP: i32 = 63;
        let mut server = server(Some(bench_seed));
        let (tx, mut rx) = tokio::sync::mpsc::channel(1 << 16);
        let world = server.ecs.world_mut();
        // The field ticks for it. It is out of the blasts' reach.
        let watcher = world.spawn((
            Player,
            Position(DVec3::new(-30.0, 90.0, -30.0)),
            GameMode::Creative,
            PlayerSession::new(1, "watcher".into(), None, None, tx),
        ));
        let watcher = watcher.id();
        for chunk in cells(IVec3::new(-2, 0, -2), IVec3::new(2, 0, 2)) {
            let mut column = Chunk::new(chunk.x, chunk.z);
            for at in cells(IVec3::new(0, FLOOR, 0), IVec3::new(15, TOP, 15)) {
                column.set_block(at.x as u8, at.y as i16, at.z as u8, state("minecraft:dirt"));
            }
            let mut viewers = ChunkViewers::default();
            viewers.insert(watcher);
            let column = world.spawn((ChunkData::new(column), viewers)).id();
            let mut chunks = world.resource_mut::<ChunkManager>();
            chunks.insert(ChunkPosition::new(chunk.x, chunk.z), column);
        }
        for at in cells(IVec3::ZERO, IVec3::new(2, 0, 2)) {
            let at = IVec3::new(at.x * 3, TOP, at.z * 3);
            set_block(world, at, state("minecraft:tnt"), false);
        }
        let power = IVec3::new(3, TOP + 1, 3);
        set_block(world, power, state("minecraft:redstone_block"), false);
        for _ in 0..200 {
            server.tick();
            while rx.try_recv().is_ok() {}
        }
        let world = server.ecs.world_mut();
        let field = cells(IVec3::new(-16, FLOOR, -16), IVec3::new(24, TOP, 24));
        let left = field.map(|at| block_at(world, at.into())).collect();
        let mut stacks = world.query::<(&RuntimeId, &ItemEntityStack, &Position)>();
        let mut stacks: Vec<_> = stacks.iter(world).collect();
        stacks.sort_by_key(|(id, ..)| id.0);
        let stacks = stacks
            .into_iter()
            .map(|(_, stack, at)| (stack.0.clone(), at.0));
        (left, stacks.collect())
    }

    #[test]
    fn explosions_of_one_seed_leave_the_same_craters_and_drops() {
        let (left, stacks) = blown_up(7);
        let air = Some(state("minecraft:air"));
        let gone = left.iter().filter(|state| **state == air).count();
        assert!(gone > 200, "the TNT went off: {gone} blocks are gone");
        assert!(!stacks.is_empty());
        assert_eq!((left, stacks), blown_up(7));
        assert_ne!(blown_up(7).0, blown_up(8).0);
    }
}
