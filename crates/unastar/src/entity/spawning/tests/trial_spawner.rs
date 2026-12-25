//! Trial spawners, and spawn eggs on spawners of both kinds. The numbers are those
//! of `block_update::trial_spawner`, no recording of BDS.

use super::*;
use crate::entity::components::ItemEntityStack;
use crate::entity::mob::interaction::interact::use_spawn_egg_on_spawner;
use crate::item::test_support::stack;
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::server::game::block_update::trial_spawner::hold;
use crate::server::game::blocks::{block_at, set_block};
use crate::world::rules::GameRules;
use crate::world::scoreboard::PlayerUniqueId;
use zuri_nbt::NBTTag;

/// Nothing comes riding on one.
const BLAZE: &str = "minecraft:blaze";
/// Eight blocks from the player, on the ground.
const CAGE: IVec3 = IVec3::new(16, GROUND_Y as i32 + 1, 8);

/// A stone floor at midnight without natural spawns, a trial spawner of blazes, and
/// `players` players near it.
fn trial(players: i64, seed: u64) -> TestServer {
    let terrain = Terrain {
        ground: *blocks::STONE,
        ..Terrain::plains(3)
    };
    let (mut server, rx) = build_server(&terrain, seed);
    let world = server.ecs.world_mut();
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    world.resource_mut::<WorldTime>().ticks = MIDNIGHT;
    let mut first = world.query_filtered::<(Entity, &Position), With<Player>>();
    let (player, at) = first.single(world).unwrap();
    let at = at.0;
    world.entity_mut(player).insert(PlayerUniqueId(1));
    for id in 2..=players {
        let (tx, _) = mpsc::channel(1 << 10);
        let session = PlayerSession::new(id as u64, format!("p{id}"), None, None, tx);
        world.spawn((
            Player,
            Position(at),
            Rotation::default(),
            GameMode::Survival,
            MainInventory::default(),
            HeldSlot(0),
            RuntimeEntityId(id),
            PlayerUniqueId(id),
            session,
        ));
    }
    let cage = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:trial_spawner")
        .unwrap();
    set_block(world, CAGE, cage, false);
    hold(world, CAGE, BLAZE);
    (server, rx)
}

fn state(server: &mut GameServer) -> i32 {
    let state = block_at(server.ecs.world(), CAGE.into()).unwrap();
    let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    match block.state_value(state, "trial_spawner_state") {
        Some(StateValue::Int(state)) => state,
        other => panic!("{other:?}"),
    }
}

/// How many mobs came until the fight was won, each gone the tick it came.
fn wave((server, rx): &mut TestServer) -> usize {
    let mut came = 0;
    for _ in 0..4000 {
        tick(server, rx, 1);
        for (mob, name, ..) in mobs(server) {
            assert_eq!(name, BLAZE);
            server.ecs.world_mut().despawn(mob);
            came += 1;
        }
        if state(server) > 2 {
            return came;
        }
    }
    panic!("never won: {came} came");
}

fn until((server, rx): &mut TestServer, wanted: i32) {
    for _ in 0..1000 {
        if state(server) == wanted {
            return;
        }
        tick(server, rx, 1);
    }
    panic!("state {} for {wanted}", state(server));
}

/// Six blazes, and two more for a second player; then a reward, and rest until half
/// an hour later.
#[test]
fn a_trial_is_won_rewarded_and_rests() {
    for (players, blazes) in [(1, 6), (2, 8)] {
        let mut server = trial(players, 90);
        assert_eq!(wave(&mut server), blazes, "{players} players");
        until(&mut server, 5);
        let world = server.0.ecs.world_mut();
        let mut items = world.query::<&ItemEntityStack>();
        assert!(items.iter(world).count() > 0, "a reward");
        let (server, rx) = &mut server;
        tick(server, rx, 300);
        assert!(mobs(server).is_empty(), "it rests");
        assert_eq!(state(server), 5);
        server.ecs.world_mut().resource_mut::<TickCounter>().current += 36_000;
        tick(server, rx, 60);
        assert_eq!(state(server), 2, "and starts again");
    }
}

/// While nobody beats them two blazes are there at once, three for two players.
#[test]
fn a_trial_brings_so_many_at_once() {
    for (players, at_once) in [(1, 2), (2, 3)] {
        let (mut server, mut rx) = trial(players, 91);
        // They stay where they are.
        let mut most = 0;
        for _ in 0..600 {
            tick(&mut server, &mut rx, 1);
            let here = mobs(&mut server);
            most = most.max(here.len());
            for (mob, ..) in here {
                let world = server.ecs.world_mut();
                world
                    .entity_mut(mob)
                    .remove::<crate::entity::mob::ai::MobBrain>();
            }
        }
        assert_eq!(most, at_once, "{players} players");
        assert_eq!(state(&mut server), 2);
    }
}

/// Nobody fights who is in creative or watches, and on peaceful no monster comes.
#[test]
fn a_trial_waits_for_a_player_who_fights() {
    let quiet: [&dyn Fn(&mut World); 3] = [
        &|world| set_mode(world, GameMode::Creative),
        &|world| set_mode(world, GameMode::Spectator),
        &|world| world.insert_resource(Difficulty::Peaceful),
    ];
    for change in quiet {
        let (mut server, mut rx) = trial(1, 92);
        change(server.ecs.world_mut());
        tick(&mut server, &mut rx, 200);
        assert_eq!(state(&mut server), 1);
        assert!(mobs(&mut server).is_empty());
    }
}

fn set_mode(world: &mut World, to: GameMode) {
    let mut modes = world.query::<&mut GameMode>();
    for mut mode in modes.iter_mut(world) {
        *mode = to;
    }
}

/// A spawn egg gives a spawner of either kind its mob and is used up; any other block
/// leaves it to spawn beside it.
#[test]
fn a_spawn_egg_changes_a_spawners_mob() {
    let (mut server, _rx) = trial(1, 93);
    let world = server.ecs.world_mut();
    let mut players = world.query_filtered::<Entity, With<Player>>();
    let player = players.single(world).unwrap();
    let eggs = |world: &World| {
        let main = world.get::<MainInventory>(player).unwrap();
        main.0.item(0).map_or(0, |stack| stack.count)
    };
    for (block, changes) in [
        ("minecraft:mob_spawner", true),
        ("minecraft:trial_spawner", true),
        ("minecraft:stone", false),
    ] {
        let mut main = world.get_mut::<MainInventory>(player).unwrap();
        main.0
            .set_item(0, stack("minecraft:cow_spawn_egg", 2))
            .unwrap();
        let state = BlockRegistry::vanilla().default_state_id_by_name(block);
        set_block(world, CAGE, state.unwrap(), false);
        assert_eq!(use_spawn_egg_on_spawner(world, player, CAGE), changes);
        assert_eq!(eggs(world), if changes { 1 } else { 2 }, "{block}");
        let actor = block_actors::read(world, CAGE);
        let mob = actor.as_ref().and_then(|a| a.0.get("EntityIdentifier"));
        let holds = matches!(mob, Some(NBTTag::String(mob)) if mob.0 == "minecraft:cow");
        assert_eq!(holds, changes, "{block}");
    }
}
