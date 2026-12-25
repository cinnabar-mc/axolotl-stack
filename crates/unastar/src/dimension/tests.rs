//! A server with players in several dimensions, and what the crate's sources
//! say about the server-wide state.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use bytes::BytesMut;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    TextPacketBody, TextPacketPayloadAuthorAndMessage, TextPacketPayloadAuthorAndMessageMessageType,
};
use jolyne::valentine::{
    BorrowedMcpePacket, McpePacket, McpePacketArgs, McpePacketData, RequestChunkRadiusPacket,
    TextPacket,
};
use tokio::sync::mpsc::Receiver;

use super::*;
use crate::command::{CommandOutput, CommandSource};
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{Age, ChunkRadius, Health, Position, Rotation};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::kill_player;
use crate::entity::systems::{BlockSource, LayeredBlocks};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::network::InboundPacket;
use crate::server::game::blocks::{block_at, set_block};
use crate::server::game::command_container_slots;
use crate::server::game::explosion::prime_tnt;
use crate::server::game::test_support::{tick_until_loaded, tick_until_viewed};
use crate::server::{GameServer, PlayerSpawnData, ServerConfig};
use crate::world::chunk::blocks;
use crate::world::rules::WorldTime;
use crate::world::scoreboard::{ScoreHolder, Scoreboard};
use crate::world::weather::{LEVEL_EVENT_START_RAIN, Weather};
use crate::world::{ChunkManager, WorldConfig};

use super::Dimension::{Nether, Overworld, TheEnd};

/// Where players stand on the void platform, stone up to y 15.
const HOME: DVec3 = DVec3::new(4.5, 16.0, 8.5);

struct Joined {
    actor: ActorRef,
    rx: Receiver<McpePacket>,
}

impl Joined {
    fn drain(&mut self) -> Vec<McpePacketData> {
        std::iter::from_fn(|| self.rx.try_recv().ok().map(|packet| packet.data)).collect()
    }

    /// How many packets `is` what it is asked about were sent since.
    fn count(&mut self, is: impl Fn(&McpePacketData) -> bool) -> usize {
        self.drain().iter().filter(|packet| is(packet)).count()
    }
}

/// A server whose dimensions are platforms in the void.
fn server() -> GameServer {
    GameServer::with_config(ServerConfig {
        world: WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    })
}

/// A player joins in `dimension`, sees the platform and heard of its join.
fn join(server: &mut GameServer, session: u64, dimension: Dimension) -> Joined {
    let (outbound_tx, rx) = tokio::sync::mpsc::channel(1 << 16);
    let ground = HOME.floor().as_ivec3() - IVec3::Y;
    let entity = server
        .in_dimension(dimension, |server| {
            let world = server.ecs.world_mut();
            world.insert_resource(EntityRandom::seeded(session));
            let entity = server
                .spawn_player(PlayerSpawnData {
                    session_id: session,
                    display_name: format!("Player{session}"),
                    xuid: None,
                    uuid: Some(format!("00000000-0000-0000-0000-{session:012}")),
                    runtime_id: session as i64,
                    position: HOME + DVec3::Y * PLAYER_EYE_HEIGHT,
                    outbound_tx,
                    saved_data: None,
                    chunk_radius: 2,
                })
                .expect("valid player spawn");
            tick_until_loaded(server, &[ground], GameServer::tick);
            tick_until_viewed(server, entity, &[ground], GameServer::tick);
            entity
        })
        .expect("the server runs it");
    let mut joined = Joined {
        actor: ActorRef::new(dimension, entity),
        rx,
    };
    joined.drain();
    joined
}

/// Runs a console command in `dimension`.
fn command(server: &mut GameServer, dimension: Dimension, line: &str) -> CommandOutput {
    within(server.ecs.world_mut(), dimension, |world| {
        crate::command::execute(world, CommandSource::server(), line)
    })
    .expect("the server runs it")
}

/// [`command`], which has to succeed.
fn succeed(server: &mut GameServer, dimension: Dimension, line: &str) {
    let output = command(server, dimension, line);
    assert!(output.is_success(), "{dimension} {line}: {output:?}");
}

/// `packet` as the network hands it over: encoded, then decoded borrowed.
fn inbound(packet: impl Into<McpePacket>) -> InboundPacket {
    let packet: McpePacket = packet.into();
    let mut buf = BytesMut::new();
    packet.data.encode_inner(&mut buf, 0, 0).unwrap();
    let borrowed = BorrowedMcpePacket::decode_inner(&mut buf.freeze()).unwrap();
    (McpePacketArgs, Box::new(borrowed))
}

fn height(server: &GameServer, actor: ActorRef) -> Option<f64> {
    let position = actor.get(server.ecs.world())?.get::<Position>()?;
    Some(position.0.y)
}

fn health(server: &GameServer, actor: ActorRef) -> Option<f32> {
    let health = actor.get(server.ecs.world())?.get::<Health>()?;
    Some(health.current)
}

/// Runs ticks until `done`.
fn tick_until(server: &mut GameServer, what: &str, mut done: impl FnMut(&mut GameServer) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(server) {
        assert!(Instant::now() < deadline, "{what} never happened");
        server.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn dimensions_are_what_packets_and_commands_call_them() {
    for dimension in Dimension::ALL {
        assert_eq!(Dimension::try_from(dimension.wire()), Ok(dimension));
        assert_eq!(dimension.to_string().parse::<Dimension>(), Ok(dimension));
    }
    for wire in [3, -1] {
        let error = Dimension::try_from(wire).unwrap_err().to_string();
        assert!(error.contains(&format!("`{wire}`")), "{error}");
    }
    assert!("the end".parse::<Dimension>().is_err());
}

/// What a test left in a dimension's world.
#[derive(Resource)]
struct Mark(Dimension);

#[test]
fn nested_dimensions_keep_their_own_things_and_share_the_servers() {
    let mut server = server();
    let world = server.ecs.world_mut();
    let shared = scope::count(world);
    let mut actors = HashMap::new();
    for dimension in Dimension::ALL {
        let actor = within(world, dimension, |world| {
            world.insert_resource(Mark(dimension));
            let entity = world.spawn(Name::new(dimension.name())).id();
            ActorRef::of(world, entity)
        });
        actors.insert(dimension, actor.expect("an Overworld server runs all"));
    }
    let check = |world: &World, dimension: Dimension| {
        assert_eq!(Dimension::of(world), dimension);
        assert_eq!(world.resource::<Mark>().0, dimension);
        assert_eq!(is_home(world), dimension == Overworld);
        // The others are parked, and nothing of the server is with them.
        assert_eq!(scope::count(world), shared);
        let others: Vec<&World> = worlds(world).skip(1).collect();
        assert_eq!(others.len(), 2);
        assert!(others.iter().all(|other| scope::count(other) == 0));
        // An actor is found from everywhere, but only its own world has it.
        for (of, actor) in &actors {
            let name = actor.get(world).and_then(|actor| actor.get::<Name>());
            assert_eq!(name.map(Name::as_str), Some(of.name()));
            assert_eq!(actor.entity_in(world).is_some(), *of == dimension);
        }
    };
    check(world, Overworld);
    within(world, Nether, |world| {
        check(world, Nether);
        within(world, Overworld, |world| {
            check(world, Overworld);
            within(world, TheEnd, |world| {
                check(world, TheEnd);
                world.resource_mut::<WorldTime>().ticks = 5_000;
            });
            check(world, Overworld);
        });
        check(world, Nether);
        assert_eq!(world.resource::<WorldTime>().ticks, 5_000);
    });
    check(world, Overworld);
    assert_eq!(world.resource::<WorldTime>().ticks, 5_000);
}

/// A server configured to run the Nether runs that alone, as it always did.
#[test]
fn a_server_of_another_dimension_runs_only_that() {
    let mut server = GameServer::with_config(ServerConfig {
        world: WorldConfig {
            dimension: Nether.wire(),
            ..WorldConfig::void_spawn_platform(1)
        },
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    assert_eq!(Dimension::of(world), Nether);
    assert!(is_home(world));
    assert_eq!(build_range(world), crate::world::Chunk::STORAGE);
    for dimension in [Overworld, TheEnd] {
        assert_eq!(within(world, dimension, |_| ()), None);
        assert_eq!(Dimension::of(world), Nether);
    }
    assert_eq!(awake(world), [Nether]);
}

/// Chat, the clock, the weather, the difficulty, a command's chat line and a
/// death reach a player in the Nether, once.
#[test]
fn what_everyone_hears_reaches_the_other_dimensions_once() {
    let mut server = server();
    let mut plugins = crate::plugin::PluginManager::new().unwrap();
    let mut here = join(&mut server, 1, Overworld);
    let mut there = join(&mut server, 2, Nether);
    here.drain();
    let victim = there.actor.entity();
    let mut hear = |what: &str, is: fn(&McpePacketData) -> bool| {
        assert_eq!(here.count(is), 1, "{what} in the Overworld");
        assert_eq!(there.count(is), 1, "{what} in the Nether");
    };
    let text = |packet: &McpePacketData| matches!(packet, McpePacketData::TextPacket(_));

    let line = |name: &str| TextPacket {
        localize: false,
        body: TextPacketBody::AuthorAndMessage(TextPacketPayloadAuthorAndMessage {
            message_type: TextPacketPayloadAuthorAndMessageMessageType::Chat,
            player_name: name.into(),
            message: "hello".into(),
        }),
        senders_xuid: "".into(),
        platform_id: "".into(),
        filtered_message: None,
    };
    for (session, name) in [(1, "Player1"), (2, "Player2")] {
        server.route_packets(vec![(session, inbound(line(name)))]);
        server.tick();
        plugins.tick(server.ecs.world_mut());
        hear(&format!("chat of {name}"), text);
    }

    crate::world::clock::jump_to(server.ecs.world_mut(), 6_000);
    hear("a new time", |packet| {
        matches!(packet, McpePacketData::SyncWorldClocksPacket(_))
    });

    // The clock's own turn comes every 256 ticks.
    server.ecs.world_mut().resource_mut::<TickCounter>().current += 10_000;
    server.tick();
    hear("the clock", |packet| {
        matches!(packet, McpePacketData::SyncWorldClocksPacket(_))
    });

    server.ecs.world_mut().insert_resource(Weather {
        raining: false,
        thundering: false,
        rain_time: 1,
        thunder_time: 100_000,
    });
    tick_until(&mut server, "rain", |server| {
        server.ecs.world().resource::<Weather>().raining
    });
    hear("rain", |packet| {
        matches!(packet, McpePacketData::LevelEventPacket(event)
            if event.event_id == LEVEL_EVENT_START_RAIN)
    });

    succeed(&mut server, Nether, "difficulty easy");
    hear("the difficulty", |packet| {
        matches!(packet, McpePacketData::SetDifficultyPacket(_))
    });

    succeed(&mut server, Overworld, "say hello");
    hear("/say", text);

    server.in_dimension(Nether, |server| {
        assert!(kill_player(server.ecs.world_mut(), victim));
    });
    hear("a death", text);
}

/// Three dimensions tick, the server's clock and tick counter once.
#[test]
fn a_tick_runs_every_awake_dimension_and_counts_once() {
    let mut server = server();
    let _players: Vec<Joined> = (1..)
        .zip(Dimension::ALL)
        .map(|(session, dimension)| join(&mut server, session, dimension))
        .collect();
    let world = server.ecs.world_mut();
    assert_eq!(awake(world), Dimension::ALL);
    let ageing = Dimension::ALL
        .map(|dimension| within(world, dimension, |world| world.spawn(Age(0)).id()).unwrap());
    let clock = world.resource::<WorldTime>().ticks;
    let tick = world.resource::<TickCounter>().current;
    for _ in 0..100 {
        server.tick();
    }
    let world = server.ecs.world();
    assert_eq!(world.resource::<WorldTime>().ticks, clock + 100);
    assert_eq!(world.resource::<TickCounter>().current, tick + 100);
    for (dimension, entity) in Dimension::ALL.into_iter().zip(ageing) {
        let entity = ActorRef::new(dimension, entity).get(world).unwrap();
        assert_eq!(entity.get::<Age>().unwrap().0, 100, "{dimension}");
    }
}

/// Nobody is left in the Nether: it ticks until its last chunk is unloaded and
/// stored, then costs nothing.
#[test]
fn a_dimension_without_players_and_chunks_sleeps() {
    let mut server = server();
    join(&mut server, 1, Nether);
    assert_eq!(awake(server.ecs.world()), [Overworld, Nether]);
    server.despawn_player(1);
    tick_until(&mut server, "the Nether's sleep", |server| {
        awake(server.ecs.world()) == [Overworld]
    });
    let world = server.ecs.world_mut();
    let still = within(world, Nether, |world| {
        assert!(world.resource::<ChunkManager>().is_empty());
        let entity = world.spawn(Age(0)).id();
        ActorRef::of(world, entity)
    })
    .unwrap();
    for _ in 0..5 {
        server.tick();
    }
    let age = still.get(server.ecs.world()).unwrap().get::<Age>();
    assert_eq!(age.unwrap().0, 0);
}

/// The Nether has no blocks from y 128 on, and its players see none.
#[test]
fn no_block_goes_above_the_nethers_128() {
    let mut server = server();
    let mut there = join(&mut server, 1, Nether);
    let line = "setblock 4 200 4 stone";
    succeed(&mut server, Nether, "setblock 4 127 4 stone");
    assert!(!command(&mut server, Nether, line).is_success());
    let top = IVec3::new(4, 200, 4);
    let world = server.ecs.world_mut();
    within(world, Nether, |world| {
        set_block(world, top, *blocks::STONE, false);
        assert_eq!(block_at(world, (4, 127, 4)), Some(*blocks::STONE));
        assert_eq!(block_at(world, (4, 128, 4)), None);
        assert_eq!(block_at(world, top.into()), None);
        assert_eq!(world.block_at(top), Some(*blocks::AIR), "air to physics");
    });
    server.tick();
    let updated: Vec<i32> = there
        .drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::UpdateBlockPacket(update) => Some(update.block_position.y),
            _ => None,
        })
        .collect();
    assert!(!updated.is_empty() && updated.iter().all(|y| *y == 127));

    let _here = join(&mut server, 2, Overworld);
    succeed(&mut server, Overworld, line);
    assert_eq!(server.ecs.world().block_at(top), Some(*blocks::STONE));
}

/// A mob that falls into the void is gone 64 blocks below the End's lowest
/// block, y 0; in the Overworld it still falls there.
#[test]
fn a_mob_falls_out_of_the_end_below_its_lowest_block() {
    let mut server = server();
    let beside = DVec3::new(36.5, -50.0, 4.5);
    let _players = [TheEnd, Overworld].map(|dimension| {
        let joined = join(&mut server, 1 + dimension.wire() as u64, dimension);
        server.in_dimension(dimension, |server| {
            let column = [beside.floor().as_ivec3()];
            tick_until_loaded(server, &column, GameServer::tick);
        });
        joined
    });
    let cows = [TheEnd, Overworld].map(|dimension| {
        within(server.ecs.world_mut(), dimension, |world| {
            let cow = spawn_mob(world, "minecraft:cow", beside, 0.0, SpawnCause::Spawned);
            ActorRef::of(world, cow.expect("a cow"))
        })
        .unwrap()
    });
    let mut lowest = beside.y;
    for _ in 0..200 {
        let Some(y) = height(&server, cows[0]) else {
            break;
        };
        lowest = y;
        server.tick();
    }
    assert_eq!(height(&server, cows[0]), None, "gone");
    assert!((-68.0..-55.0).contains(&lowest), "last seen at {lowest}");
    let other = height(&server, cows[1]).expect("still falling");
    assert!(other < -64.0, "{other}");
}

/// What stands at the same place in two dimensions; the pen is a cow's, so
/// that it stays out of the fire.
const SCENE: [&str; 8] = [
    "fill 5 16 9 7 19 11 glass hollow",
    "setblock 4 16 4 chest",
    "replaceitem block 4 16 4 slot.container 3 diamond 5",
    "setblock 6 15 4 water",
    "setblock 8 15 4 netherrack",
    "setblock 8 16 4 fire",
    "setblock 10 16 4 unpowered_repeater",
    "setblock 12 16 4 sand",
];
const CHEST: IVec3 = IVec3::new(4, 16, 4);

/// The blocks and liquids of the scene's chunk, and what is in its chest.
fn scene(server: &mut GameServer, dimension: Dimension) -> (Vec<Option<u32>>, Vec<String>) {
    within(server.ecs.world_mut(), dimension, |world| {
        let cells = (0..16 * 16 * 16).map(|i| IVec3::new(i & 15, 10 + (i >> 8), (i >> 4) & 15));
        let states: Vec<Option<u32>> = cells
            .flat_map(|at| [world.block_at(at), world.second_layer_at(at)])
            .collect();
        let items: Vec<String> = command_container_slots(world, CHEST)
            .into_iter()
            .flatten()
            .filter(|slot| !slot.is_empty())
            .map(|slot| format!("{} {}", slot.count, slot.item_id()))
            .collect();
        (states, items)
    })
    .unwrap()
}

/// The same scene stands at the same coordinates of the Overworld and the
/// Nether. What explodes, splashes, falls and is filled in the Nether leaves
/// the Overworld's blocks, chest and actors as they are, and its player is
/// told nothing of it.
#[test]
fn block_code_never_leaves_its_dimension() {
    let mut server = server();
    let mut here = join(&mut server, 1, Overworld);
    let there = join(&mut server, 2, Nether);
    // Nothing may change by itself.
    for rule in [
        "dofiretick false",
        "domobspawning false",
        "randomtickspeed 0",
    ] {
        succeed(&mut server, Overworld, &format!("gamerule {rule}"));
    }
    let pen = DVec3::new(6.5, 17.0, 10.5);
    let cows = [Overworld, Nether].map(|dimension| {
        for line in SCENE {
            succeed(&mut server, dimension, line);
        }
        within(server.ecs.world_mut(), dimension, |world| {
            let cow = spawn_mob(world, "minecraft:cow", pen, 0.0, SpawnCause::Spawned);
            ActorRef::of(world, cow.expect("a cow"))
        })
        .unwrap()
    });
    for _ in 0..20 {
        server.tick();
    }
    let before = scene(&mut server, Overworld);
    assert_eq!(before, scene(&mut server, Nether), "the scenes are equal");
    assert_eq!(before.1, ["5 minecraft:diamond"]);
    here.drain();
    let full = health(&server, cows[0]);
    assert!(full.is_some());

    // A potion of harming at the feet of the Nether's player, its cow beside it.
    let cow = cows[1];
    within(server.ecs.world_mut(), Nether, |world| {
        use crate::entity::projectile::{ProjectilePotion, launch};
        let player = there.actor.entity();
        world.entity_mut(player).insert(Rotation::new(0.0, 90.0));
        world.get_mut::<Position>(cow.entity()).unwrap().0 = HOME + DVec3::X;
        let potion = unastar_data::actor_identifiers::ActorType::SplashPotion;
        let potion = launch(world, player, potion, None).expect("thrown");
        world.entity_mut(potion).insert(ProjectilePotion(23));
    });
    tick_until(&mut server, "the splash", |server| {
        health(server, cow) != full
    });
    // Sand with nothing under it, a filled box and a blast in the middle.
    succeed(&mut server, Nether, "setblock 12 20 6 sand");
    succeed(&mut server, Nether, "fill 2 18 2 3 19 3 glass");
    let tnt = within(server.ecs.world_mut(), Nether, |world| {
        prime_tnt(world, IVec3::new(7, 16, 4), None).map(|tnt| ActorRef::of(world, tnt))
    });
    let tnt = tnt.flatten().expect("primed");
    tick_until(&mut server, "the blast", |server| {
        tnt.get(server.ecs.world()).is_none()
    });
    for _ in 0..20 {
        server.tick();
    }

    let after = scene(&mut server, Nether);
    assert_ne!(after.0, before.0);
    assert!(after.1.is_empty(), "the Nether's chest is blown up");
    assert_eq!(scene(&mut server, Overworld), before);
    assert_eq!(health(&server, cows[0]), full);
    assert_eq!(health(&server, here.actor), Some(20.0));
    let told: Vec<McpePacketData> = here
        .drain()
        .into_iter()
        .filter(|packet| {
            matches!(
                packet,
                McpePacketData::UpdateBlockPacket(_)
                    | McpePacketData::UpdateSubChunkBlocksPacket(_)
                    | McpePacketData::LevelEventPacket(_)
                    | McpePacketData::BlockEventPacket(_)
                    | McpePacketData::AddActorPacket(_)
                    | McpePacketData::AddItemActorPacket(_)
                    | McpePacketData::RemoveActorPacket(_)
            )
        })
        .collect();
    assert!(told.is_empty(), "{told:?}");
}

/// Two dimensions hand out equal entities; their scores are not one.
#[test]
fn equal_entities_of_two_dimensions_have_their_own_scores() {
    let mut server = server();
    let world = server.ecs.world_mut();
    let entity = world.spawn_empty().id();
    let holders =
        [Overworld, Nether].map(|dimension| ScoreHolder::Entity(ActorRef::new(dimension, entity)));
    let mut board = Scoreboard::default();
    board.add_objective("o", "o", "dummy");
    let ids = [5, 7].map(|score| {
        let holder = &holders[usize::from(score == 7)];
        board.set_score(holder, "o", score)
    });
    assert_ne!(ids[0], ids[1]);
    // The one in the Nether leaves; the other keeps its score.
    let away = ScoreHolder::OfflinePlayer(77);
    board.unbind(ActorRef::new(Nether, entity), away.clone());
    assert_eq!(board.score(&holders[0], "o"), Some(5));
    assert_eq!(board.score(&holders[1], "o"), None);
    // It comes back somewhere else.
    board.bind(&away, ActorRef::new(TheEnd, entity));
    let back = ScoreHolder::Entity(ActorRef::new(TheEnd, entity));
    assert_eq!(board.score(&back, "o"), Some(7));
}

/// A connection that ends in the Nether ends there.
#[test]
fn a_player_leaves_from_the_dimension_it_is_in() {
    let mut server = server();
    let mut here = join(&mut server, 1, Overworld);
    let there = join(&mut server, 2, Nether);
    here.drain();
    server.despawn_player(2);
    assert!(there.actor.get(server.ecs.world()).is_none());
    assert!(here.actor.get(server.ecs.world()).is_some());
    assert_eq!(server.ecs.world().resource::<OnlinePlayers>().len(), 1);
    let removed = here.count(|packet| matches!(packet, McpePacketData::PlayerListPacket(_)));
    assert_eq!(removed, 1, "gone from the list of the other dimension's");
    let quits = within(server.ecs.world_mut(), Nether, |world| {
        let events = world.resource_mut::<EventBuffer>().drain();
        let quit = |event: &&ServerEvent| {
            matches!(event, ServerEvent::PlayerQuit { entity }
                if *entity == there.actor.entity())
        };
        events.iter().filter(quit).count()
    });
    assert_eq!(quits, Some(1), "plugins hear of it");
}

/// A player's packets go to the queues of its dimension, in the order sent.
#[test]
fn packets_reach_the_dimension_of_their_player() {
    let mut server = server();
    let here = join(&mut server, 1, Overworld);
    let there = join(&mut server, 2, Nether);
    let ask = |radius| {
        inbound(RequestChunkRadiusPacket {
            chunk_radius: radius,
            max_chunk_radius: 32,
        })
    };
    server.route_packets(vec![(2, ask(3)), (1, ask(4)), (2, ask(5)), (9, ask(6))]);
    assert_eq!(Dimension::of(server.ecs.world()), Overworld);
    server.tick();
    let radius = |player: &Joined| {
        let player = player.actor.get(server.ecs.world()).unwrap();
        player.get::<ChunkRadius>().unwrap().0
    };
    assert_eq!(radius(&here), 4);
    assert_eq!(radius(&there), 5, "the last one wins");
}

/// A Rust source file without its comments and its unit tests.
struct Source {
    path: String,
    text: String,
}

/// The crate's sources that are part of the server.
fn sources() -> Vec<Source> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let test_only = |path: &str| {
        path.split('/').any(|part| {
            part == "tests"
                || part.ends_with("tests.rs")
                || part.contains("bench")
                || part.starts_with("bds_")
                || part.contains("test_support")
                || part == "evidence.rs"
        })
    };
    let mut folders: Vec<PathBuf> = vec![root.clone()];
    let mut sources = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(&root).unwrap().to_string_lossy();
            let name = name.replace('\\', "/");
            if !name.ends_with(".rs") || test_only(&name) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap().replace('\r', "");
            let end = text.find("#[cfg(test)]\nmod tests {").unwrap_or(text.len());
            let code = text[..end].lines().map(|line| {
                let comment = line.find("//").unwrap_or(line.len());
                &line[..comment]
            });
            sources.push(Source {
                path: name,
                text: code.collect::<Vec<_>>().join("\n"),
            });
        }
    }
    sources
}

/// The identifiers of `code`.
fn words(code: &str) -> impl Iterator<Item = &str> {
    code.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
}

/// Whether a definition names bevy's `Entity`. `Entity(..)` is a variant.
fn holds_entity(definition: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    definition.match_indices("Entity").any(|(at, word)| {
        let before = definition[..at].chars().next_back();
        let after = definition[at + word.len()..].chars().next();
        !before.is_some_and(part) && !after.is_some_and(|c| part(c) || c == '(')
    })
}

/// The types `source` defines, with what their definition says after the name.
fn types(source: &Source) -> Vec<(&str, &str)> {
    let mut types = Vec::new();
    for keyword in ["struct ", "enum "] {
        for (at, _) in source.text.match_indices(keyword) {
            let before = source.text[..at].chars().next_back();
            if before.is_some_and(|c| !c.is_whitespace()) {
                continue;
            }
            let rest = &source.text[at + keyword.len()..];
            let Some(name) = words(rest).next().filter(|name| rest.starts_with(*name)) else {
                continue;
            };
            types.push((name, body(&rest[name.len()..])));
        }
    }
    types
}

/// The definition at the start of `code`: up to its `;` or closing brace.
fn body(code: &str) -> &str {
    let mut depth = 0;
    for (at, c) in code.char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && matches!(c, ';' | '}') {
            return &code[..at];
        }
    }
    code
}

/// The names of the types `source` makes resources.
fn resources(source: &Source) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in source.text.match_indices("#[derive(") {
        let rest = &source.text[at..];
        let (derives, item) = rest.split_once(")]").expect("a derive ends");
        if !words(derives).any(|word| word == "Resource") {
            continue;
        }
        let mut words = words(item);
        words
            .by_ref()
            .find(|word| matches!(*word, "struct" | "enum"))
            .expect("a derive is on a type");
        found.extend(words.next().map(str::to_owned));
    }
    for after in source.text.split("Resource for ").skip(1) {
        found.extend(words(after).next().map(str::to_owned));
    }
    found
}

/// A resource is the server's or a dimension's: `scope.rs` says which, for
/// every one the crate has. Forgetting one would give each dimension its own
/// without anybody having decided that.
#[test]
fn every_resource_has_a_scope() {
    let mut defined: BTreeMap<String, String> = BTreeMap::new();
    for source in sources() {
        for name in resources(&source) {
            defined.insert(name, source.path.clone());
        }
    }
    assert!(defined.len() > 100, "the sources are read: {defined:?}");
    let mut listed = BTreeSet::new();
    for name in scope::SERVER_WIDE.iter().chain(scope::PER_DIMENSION) {
        assert!(listed.insert(*name), "`{name}` is listed twice");
        assert!(defined.contains_key(*name), "`{name}` is no resource");
    }
    let unlisted: Vec<_> = defined
        .iter()
        .filter(|(name, _)| !listed.contains(name.as_str()))
        .collect();
    assert!(
        unlisted.is_empty(),
        "say in dimension/scope.rs whether these are the server's or a dimension's: {unlisted:?}"
    );
}

/// An `Entity` names nothing outside its world, so what goes from world to
/// world holds none, however deep: an [`ActorRef`] says which world it means.
#[test]
fn server_wide_state_holds_no_bare_entity() {
    let sources = sources();
    let mut defined: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for source in &sources {
        for (name, definition) in types(source) {
            defined
                .entry(name)
                .or_default()
                .push((&source.path, definition));
        }
    }
    // A type is the one of the same file, or the only one of that name.
    let find = |name: &str, from: &str| {
        let named = defined.get(name)?;
        let here = named.iter().find(|(path, _)| *path == from);
        here.or_else(|| named.first().filter(|_| named.len() == 1))
            .copied()
    };
    for resource in scope::SERVER_WIDE {
        let mut seen = BTreeSet::from([*resource]);
        let mut open: Vec<(&str, &str)> = defined[resource].clone();
        while let Some((path, definition)) = open.pop() {
            assert!(
                !holds_entity(definition),
                "`{resource}` holds an entity in {path}: {definition}"
            );
            for word in words(definition) {
                if word != "ActorRef"
                    && let Some(found) = find(word, path)
                    && seen.insert(word)
                {
                    open.push(found);
                }
            }
        }
    }
}
