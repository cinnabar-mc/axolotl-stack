//! One seed for every random source the tick draws from (`--bench-seed`), so that two runs
//! of a scenario roll the same craters, drops, spawns and weather. Without it each source
//! starts from entropy.
//!
//! What draws from them goes through hash maps in a sorted order, or the same numbers would
//! fall to other blocks and actors.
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
    use jolyne::valentine::{McpePacket, McpePacketData};
    use rand::RngCore;
    use tokio::sync::mpsc::{Receiver, channel};

    use super::*;
    use crate::dimension::{Dimension, within};
    use crate::ecs::TickCounter;
    use crate::entity::components::{
        GameMode, ItemEntityStack, Player, PlayerSession, Position, RuntimeId, Velocity,
    };
    use crate::entity::mob::MobKind;
    use crate::entity::mob::components::Home;
    use crate::item::ItemStack;
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    use crate::server::game::blocks::{block_at, set_block};
    use crate::server::game::explosion::PRIMED_TNT;
    use crate::server::game::{GameServer, PlayerEnchanting, PlayerSpawnData, ServerConfig};
    use crate::world::WorldConfig;
    use crate::world::chunk::Chunk;
    use crate::world::ecs::{
        ChunkData, ChunkManager, ChunkPosition, ChunkStateFlags, ChunkViewers,
    };
    use crate::world::rules::GameRules;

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

    const FLOOR: i32 = 56;
    const TOP: i32 = 63;

    /// [`field_with`] nothing on it.
    fn field(bench_seed: u64, eyes: DVec3) -> (GameServer, Receiver<McpePacket>) {
        field_with(bench_seed, eyes, &[])
    }

    /// A server started with `bench_seed`, with a field of dirt up to [`TOP`] that ticks for
    /// a watcher at `eyes`, and what the watcher is sent. The chunks load with `blocks` in
    /// them, which nobody was told of.
    fn field_with(
        bench_seed: u64,
        eyes: DVec3,
        blocks: &[(IVec3, u32)],
    ) -> (GameServer, Receiver<McpePacket>) {
        let mut server = server(Some(bench_seed));
        let (tx, sent) = channel(1 << 16);
        let world = server.ecs.world_mut();
        let watcher = world.spawn((
            Player,
            Position(eyes),
            GameMode::Creative,
            PlayerSession::new(1, "watcher".into(), None, None, tx),
        ));
        let watcher = watcher.id();
        let dirt = state("minecraft:dirt");
        for chunk in cells(IVec3::new(-2, 0, -2), IVec3::new(2, 0, 2)) {
            let mut column = Chunk::new(chunk.x, chunk.z);
            let mut lay = |at: IVec3, state| {
                let (x, z) = ((at.x & 15) as u8, (at.z & 15) as u8);
                column.set_block(x, at.y as i16, z, state);
            };
            for at in cells(IVec3::new(0, FLOOR, 0), IVec3::new(15, TOP, 15)) {
                lay(at, dirt);
            }
            for &(at, state) in blocks {
                if (at.x >> 4, at.z >> 4) == (chunk.x, chunk.z) {
                    lay(at, state);
                }
            }
            let mut viewers = ChunkViewers::default();
            viewers.insert(watcher);
            let column = world.spawn((ChunkData::new(column), viewers)).id();
            let mut chunks = world.resource_mut::<ChunkManager>();
            chunks.insert(ChunkPosition::new(chunk.x, chunk.z), column);
        }
        (server, sent)
    }

    fn put(server: &mut GameServer, at: IVec3, name: &str) {
        set_block(server.ecs.world_mut(), at, state(name), false);
    }

    fn ticks(server: &mut GameServer, sent: &mut Receiver<McpePacket>, ticks: usize) {
        for _ in 0..ticks {
            server.tick();
            while sent.try_recv().is_ok() {}
        }
    }

    /// Out of reach of what explodes on the field.
    const AWAY: DVec3 = DVec3::new(-30.0, 90.0, -30.0);

    /// Asserts that `run` gives the same for a seed every time, and something else for
    /// another. A set that iterates in an order of its own gets several chances to show it.
    fn assert_repeats<T: PartialEq + std::fmt::Debug>(run: impl Fn(u64) -> Vec<T>) {
        let first = run(7);
        assert!(first.len() > 1, "{first:?}");
        for _ in 0..3 {
            assert_eq!(first, run(7));
        }
        assert_ne!(first, run(8));
    }

    /// The blocks nine TNT in a field of dirt leave after going off in a chain, and the
    /// stacks they throw out, where they came to lie.
    fn blown_up(bench_seed: u64) -> (Vec<Option<u32>>, Vec<(ItemStack, DVec3)>) {
        let (mut server, mut sent) = field(bench_seed, AWAY);
        for at in cells(IVec3::ZERO, IVec3::new(2, 0, 2)) {
            let at = IVec3::new(at.x * 3, TOP, at.z * 3);
            put(&mut server, at, "minecraft:tnt");
        }
        let power = IVec3::new(3, TOP + 1, 3);
        put(&mut server, power, "minecraft:redstone_block");
        ticks(&mut server, &mut sent, 200);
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

    /// Power reaches six TNT in one update of the circuit.
    #[test]
    fn tnt_lit_at_once_goes_off_the_same_way() {
        assert_repeats(|seed| {
            let (mut server, mut sent) = field(seed, AWAY);
            let power = IVec3::new(4, TOP + 6, 4);
            for side in [IVec3::X, IVec3::Y, IVec3::Z] {
                put(&mut server, power + side, "minecraft:tnt");
                put(&mut server, power - side, "minecraft:tnt");
            }
            put(&mut server, power, "minecraft:redstone_block");
            ticks(&mut server, &mut sent, 8);
            let world = server.ecs.world_mut();
            let mut lit = world.query::<(&RuntimeId, &MobKind, &Position, &Velocity)>();
            let mut lit: Vec<_> = lit
                .iter(world)
                .filter(|(_, kind, ..)| kind.0.actor_type == Some(PRIMED_TNT))
                .map(|(id, _, at, velocity)| (id.0, at.0, velocity.0))
                .collect();
            lit.sort_by_key(|(id, ..)| *id);
            assert_eq!(lit.len(), 6);
            lit
        });
    }

    /// Six places on the field, and one beside each.
    fn spots() -> [(IVec3, IVec3); 6] {
        [0, 1, 2, 3, 4, 5].map(|n| {
            let at = IVec3::new(n * 3 - 8, TOP + 1, 0);
            (at, at + IVec3::Z)
        })
    }

    /// `state` at the first of each of `spots` and coral at the second.
    fn beside_coral(state_there: u32, spots: &[(IVec3, IVec3)]) -> Vec<(IVec3, u32)> {
        let coral = state(CORAL);
        let pairs = spots.iter();
        pairs
            .flat_map(|(at, beside)| [(*at, state_there), (*beside, coral)])
            .collect()
    }

    const CORAL: &str = "minecraft:tube_coral_block";

    /// The tick in which the coral of each of `spots` dies. Coral out of water draws its time
    /// when a block beside it changes.
    fn deaths(
        server: &mut GameServer,
        sent: &mut Receiver<McpePacket>,
        spots: &[(IVec3, IVec3)],
    ) -> Vec<usize> {
        let alive = Some(state(CORAL));
        let mut deaths = vec![0; spots.len()];
        for tick in 1..=220 {
            ticks(server, sent, 1);
            for (death, (_, coral)) in deaths.iter_mut().zip(spots) {
                let now = block_at(server.ecs.world_mut(), (*coral).into());
                if *death == 0 && now != alive {
                    *death = tick;
                }
            }
        }
        assert!(!deaths.contains(&0), "each of them dies: {deaths:?}");
        deaths
    }

    #[test]
    fn plates_pressed_at_once_draw_in_the_same_order() {
        assert_repeats(|seed| {
            let plates = beside_coral(state("minecraft:wooden_pressure_plate"), &spots());
            let (mut server, mut sent) = field_with(seed, AWAY, &plates);
            for (plate, _) in spots() {
                let world = server.ecs.world_mut();
                let above = plate.as_dvec3() + DVec3::new(0.5, 0.1, 0.5);
                let stone = crate::item::test_support::stack("minecraft:stone", 1);
                let item = crate::entity::spawn_item_drop(world, above, stone, None).unwrap();
                world.get_mut::<Velocity>(item).unwrap().0 = DVec3::ZERO;
            }
            deaths(&mut server, &mut sent, &spots())
        });
    }

    /// Their chunks load with a pulse that nobody remembers.
    #[test]
    fn observers_that_load_powered_end_in_the_same_order() {
        assert_repeats(|seed| {
            let observer = state("minecraft:observer");
            let entry = BlockRegistry::vanilla().get_by_runtime_id(observer);
            let powered = StateValue::Byte(1);
            let powered = entry
                .unwrap()
                .with_state_value(observer, "powered_bit", powered);
            let observers = beside_coral(powered.unwrap(), &spots());
            let (mut server, mut sent) = field_with(seed, AWAY, &observers);
            deaths(&mut server, &mut sent, &spots())
        });
    }

    #[test]
    fn a_portal_goes_out_in_the_same_order() {
        assert_repeats(|seed| {
            let cells = cells(IVec3::new(0, TOP + 2, 0), IVec3::new(1, TOP + 4, 0));
            let cells: Vec<_> = cells.map(|cell| (cell, cell + IVec3::Z)).collect();
            let portal = beside_coral(state("minecraft:portal"), &cells);
            let (mut server, mut sent) = field_with(seed, AWAY, &portal);
            // It has no frame, which shows when something changes beside it.
            put(&mut server, IVec3::new(0, TOP + 1, 0), "minecraft:stone");
            deaths(&mut server, &mut sent, &cells)
        });
    }

    #[test]
    fn creaking_hearts_call_to_the_same_places() {
        assert_repeats(|seed| {
            let (mut server, mut sent) = field(seed, DVec3::new(8.0, 66.0, 8.0));
            let world = server.ecs.world_mut();
            crate::world::clock::set_time(world, 18_000);
            world.resource_mut::<GameRules>().do_daylight_cycle = false;
            for at in cells(IVec3::ZERO, IVec3::new(2, 0, 2)) {
                let heart = IVec3::new(at.x * 8, TOP + 2, at.z * 8);
                put(&mut server, heart - IVec3::Y, "minecraft:pale_oak_log");
                put(&mut server, heart + IVec3::Y, "minecraft:pale_oak_log");
                put(&mut server, heart, "minecraft:creaking_heart");
            }
            ticks(&mut server, &mut sent, 3);
            let world = server.ecs.world_mut();
            let mut called = world.query::<(&RuntimeId, &Home, &Position)>();
            let called = called.iter(world);
            let mut called: Vec<_> = called.map(|(id, home, at)| (id.0, home.0, at.0)).collect();
            called.sort_by_key(|(id, ..)| *id);
            called
        });
    }

    /// Nine fires, each in a chunk of its own.
    #[test]
    fn campfires_crackle_in_the_same_ticks() {
        assert_repeats(|seed| {
            let (mut server, mut sent) = field(seed, AWAY);
            for at in cells(IVec3::new(-1, 0, -1), IVec3::new(1, 0, 1)) {
                let fire = IVec3::new(at.x * 16 + 5, TOP + 1, at.z * 16 + 5);
                put(&mut server, fire, "minecraft:campfire");
            }
            let world = server.ecs.world_mut();
            let mut chunks = world.query_filtered::<Entity, With<ChunkData>>();
            for chunk in chunks.iter(world).collect::<Vec<_>>() {
                let mut flags = ChunkStateFlags::default();
                flags.set_ticking(true);
                world.entity_mut(chunk).insert(flags);
            }
            while sent.try_recv().is_ok() {}
            let mut heard = Vec::new();
            for tick in 0..200 {
                crate::server::game::crackle::crackle(world);
                world.resource_mut::<TickCounter>().increment();
                while let Ok(packet) = sent.try_recv() {
                    if let McpePacketData::LevelSoundEventPacket(sound) = packet.data {
                        let at = sound.position;
                        heard.push((tick, [at.x, at.y, at.z]));
                    }
                }
            }
            heard
        });
    }

    #[test]
    fn new_players_get_the_same_enchanting_seeds() {
        let seeds = |bench_seed| {
            let mut server = server(bench_seed);
            [1, 2, 3].map(|session| {
                let (outbound_tx, _client) = channel(1 << 16);
                let player = PlayerSpawnData {
                    session_id: session,
                    display_name: format!("player {session}"),
                    xuid: None,
                    uuid: None,
                    runtime_id: session as i64,
                    position: DVec3::new(0.5, 70.0, 0.5),
                    saved_data: None,
                    outbound_tx,
                    chunk_radius: 1,
                };
                let player = server.spawn_player(player).unwrap();
                let world = server.ecs.world();
                world.get::<PlayerEnchanting>(player).unwrap().seed
            })
        };
        let test = move || {
            let seeded = seeds(Some(7));
            assert_eq!(seeded, seeds(Some(7)));
            assert!(seeded[0] != seeded[1] && seeded[1] != seeded[2]);
            assert_ne!(seeded, seeds(Some(8)));
            assert_ne!(seeds(None), seeds(None));
        };
        let thread = std::thread::Builder::new().stack_size(64 << 20);
        thread.spawn(test).unwrap().join().unwrap();
    }
}
