//! Monster spawners and zombified piglins from portals. The values are Java
//! Edition's (the module docs of `spawner.rs` and `portal.rs`): these tests
//! hold ours, no recording of BDS.

use super::*;
use crate::entity::mob::ai::MobBrain;
use crate::entity::spawning::portal::emerge;
use crate::world::block_entity::BlockEntity;
use crate::world::rules::GameRules;
use jolyne::valentine::McpePacketData;
use zuri_nbt::{NBTTag, tag};

const BLAZE: &str = "minecraft:blaze";
const ZOMBIE: &str = "minecraft:zombie";
/// Eight blocks from the player, two above the ground.
const CAGE: IVec3 = IVec3::new(16, GROUND_Y as i32 + 2, 8);

/// A stone floor at midnight without natural spawns, and at [`CAGE`] a
/// spawner whose actor has `fields`.
fn caged(dimension: Dimension, fields: &[(&str, NBTTag)], seed: u64) -> TestServer {
    let terrain = Terrain {
        ground: *blocks::STONE,
        dimension,
        ..Terrain::plains(3)
    };
    let (mut server, rx) = build_server(&terrain, seed);
    let world = server.ecs.world_mut();
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    world.resource_mut::<WorldTime>().ticks = MIDNIGHT;
    let mut actor = tag::Compound::default();
    let at = |value: i32| NBTTag::Int(value.into());
    for (key, value) in [
        ("id", NBTTag::String("MobSpawner".to_owned().into())),
        ("x", at(CAGE.x)),
        ("y", at(CAGE.y)),
        ("z", at(CAGE.z)),
    ] {
        actor.0.insert(key.to_owned(), value);
    }
    for (key, value) in fields {
        actor.0.insert((*key).to_owned(), value.clone());
    }
    let chunks = world.resource::<ChunkManager>();
    let column = chunks.get_by_coords(CAGE.x.div_euclid(16), CAGE.z.div_euclid(16));
    let mut chunk = world.get_mut::<ChunkData>(column.unwrap()).unwrap();
    let cage = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:mob_spawner")
        .unwrap();
    let (x, z) = (CAGE.x.rem_euclid(16) as u8, CAGE.z.rem_euclid(16) as u8);
    chunk.inner.set_block(x, CAGE.y as i16, z, cage);
    let actor = BlockEntity::from_bedrock_compound(actor).unwrap();
    assert!(chunk.inner.set_block_entity(actor));
    (server, rx)
}

fn holding(mob: &str) -> [(&'static str, NBTTag); 1] {
    [("EntityIdentifier", NBTTag::String(mob.to_owned().into()))]
}

/// A tick at which mobs came, and which came where.
type Batch = (usize, Vec<(String, DVec3)>);

/// The ticks at which mobs came in `ticks` ticks, how many, and where. Every
/// mob is taken away at once.
fn batches((server, rx): &mut TestServer, ticks: usize) -> Vec<Batch> {
    let mut batches = Vec::new();
    for now in 0..ticks {
        tick(server, rx, 1);
        let came: Vec<_> = mobs(server);
        for (mob, ..) in &came {
            server.ecs.world_mut().despawn(*mob);
        }
        if !came.is_empty() {
            let came = came.into_iter().map(|(_, mob, at, _)| (mob, at));
            batches.push((now, came.collect()));
        }
    }
    batches
}

/// Up to four blazes come within four blocks of the cage, then none for 200 to
/// 800 ticks, although nothing spawns by itself here; without a player near,
/// for a spectator and on peaceful nothing comes.
#[test]
fn a_blaze_spawner_brings_blazes_to_a_player_near() {
    for dimension in [Dimension::Nether, Dimension::Overworld] {
        let batches = batches(&mut caged(dimension, &holding(BLAZE), 80), 2500);
        assert!(batches.len() >= 3, "{} times", batches.len());
        for (_, came) in &batches {
            assert!(came.len() <= 4, "{came:?}");
            for (mob, at) in came {
                let away = (*at - CAGE.as_dvec3() - DVec3::new(0.5, 0.0, 0.5)).abs();
                assert_eq!(mob, BLAZE);
                assert!(away.x <= 4.1 && away.z <= 4.1 && away.y <= 1.1, "{at}");
            }
        }
        assert!(batches.iter().any(|(_, came)| came.len() > 1));
        for pair in batches.windows(2) {
            let wait = pair[1].0 - pair[0].0;
            assert!((200..=820).contains(&wait), "{wait} ticks");
        }
    }
    let changed = |change: &dyn Fn(&mut World)| {
        let mut server = caged(Dimension::Nether, &holding(BLAZE), 81);
        change(server.0.ecs.world_mut());
        batches(&mut server, 200)
    };
    assert_eq!(changed(&|_| ()).len(), 1);
    let quiet: [&dyn Fn(&mut World); 3] = [
        &|world| {
            let mut players = world.query_filtered::<&mut Position, With<Player>>();
            players.single_mut(world).unwrap().0.x -= 9.0;
        },
        &|world| {
            let mut players = world.query_filtered::<&mut GameMode, With<Player>>();
            *players.single_mut(world).unwrap() = GameMode::Spectator;
        },
        &|world| *world.resource_mut::<Difficulty>() = Difficulty::Peaceful,
    ];
    for (case, change) in quiet.into_iter().enumerate() {
        assert!(changed(change).is_empty(), "case {case}");
    }
}

/// The clients near hear of the cage each time mobs came out of it, with flames at its
/// corner for each mob, and of nothing while none come.
#[test]
fn a_spawner_that_brought_mobs_says_so() {
    let (mut server, mut rx) = caged(Dimension::Nether, &holding(BLAZE), 82);
    let (mut told, mut brought) = (0, 0);
    for _ in 0..2000 {
        server.tick();
        let packets: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        let flames = packets.iter().filter(|packet| {
            matches!(&packet.data, McpePacketData::LevelEventPacket(event)
                if (event.event_id, event.data) == (2004, 513)
                    && event.position.x == CAGE.x as f32
                    && event.position.y == CAGE.y as f32
                    && event.position.z == CAGE.z as f32)
        });
        let flames = flames.count();
        let events = packets
            .iter()
            .filter(|packet| {
                matches!(&packet.data, McpePacketData::BlockEventPacket(event)
                    if (event.event_type, event.event_value) == (1, 0)
                        && event.block_position.x == CAGE.x
                        && event.block_position.y == CAGE.y
                        && event.block_position.z == CAGE.z)
            })
            .count();
        let came = mobs(&mut server);
        for (mob, ..) in &came {
            server.ecs.world_mut().despawn(*mob);
        }
        assert_eq!(events, usize::from(!came.is_empty()));
        assert_eq!(flames, came.len());
        told += events;
        brought += came.len();
    }
    assert!(told >= 2, "{told} times, {brought} mobs");
}

/// The countdown is in the actor, so a restart does not begin it anew.
#[test]
fn a_spawner_keeps_its_countdown_in_its_actor() {
    let delay = |server: &mut TestServer| {
        let actor = crate::server::game::block_actors::read(server.0.ecs.world_mut(), CAGE);
        match actor.unwrap().0.get("Delay") {
            Some(NBTTag::Short(delay)) => i32::from(delay.0),
            other => panic!("{other:?}"),
        }
    };
    let [mob] = holding(BLAZE);
    let fields = [mob, ("Delay", NBTTag::Short(tag::Short(350)))];
    let mut server = caged(Dimension::Nether, &fields, 83);
    assert!(batches(&mut server, 240).is_empty());
    let left = delay(&mut server);
    assert!((100..=200).contains(&left), "{left}");
    // Another server goes on from there.
    let fields = [
        holding(BLAZE)[0].clone(),
        ("Delay", NBTTag::Short(tag::Short(left as i16))),
    ];
    let mut server = caged(Dimension::Nether, &fields, 84);
    assert!(batches(&mut server, left as usize - 5).is_empty());
    assert!(!batches(&mut server, 60).is_empty());
    let next = delay(&mut server);
    assert!((100..=800).contains(&next), "{next}");
}

/// It stops at six around it. (The mobs are kept where they are.)
#[test]
fn a_spawner_stops_at_six() {
    let (mut server, mut rx) = caged(Dimension::Nether, &holding(BLAZE), 82);
    let mut most = 0;
    for _ in 0..4000 {
        tick(&mut server, &mut rx, 1);
        let there = mobs(&mut server);
        most = most.max(there.len());
        for (mob, ..) in there {
            let world = server.ecs.world_mut();
            world.entity_mut(mob).remove::<MobBrain>();
        }
    }
    assert_eq!(most, 6);
}

/// Light keeps zombies away from their spawner in the Overworld, not blazes.
#[test]
fn a_lit_spawner_brings_blazes_and_no_zombies() {
    let came = |mob: &str, lit: bool| {
        let mut server = caged(Dimension::Overworld, &holding(mob), 83);
        if lit {
            let world = server.0.ecs.world_mut();
            let glow = BlockRegistry::vanilla()
                .default_state_id_by_name("minecraft:glowstone")
                .unwrap();
            let mut chunks = world.query::<&mut ChunkData>();
            for mut chunk in chunks.iter_mut(world) {
                for x in 0..16 {
                    for z in 0..16 {
                        chunk.inner.set_block(x, GROUND_Y, z, glow);
                    }
                }
            }
        }
        !batches(&mut server, 200).is_empty()
    };
    assert!(came(ZOMBIE, false) && !came(ZOMBIE, true));
    assert!(came(BLAZE, true));
}

/// What a block actor asks for is bounded, and one that names no mob is empty.
#[test]
fn a_spawner_does_not_do_what_any_block_actor_says() {
    let short = |value: i16| NBTTag::Short(value.into());
    let [mob] = holding(BLAZE);
    let greedy = [
        mob,
        ("SpawnCount", short(i16::MAX)),
        ("SpawnRange", short(i16::MAX)),
        ("MaxNearbyEntities", short(i16::MAX)),
        ("RequiredPlayerRange", short(i16::MAX)),
        ("MinSpawnDelay", short(-5)),
        ("MaxSpawnDelay", short(i16::MIN)),
        ("Delay", short(-1)),
    ];
    let (mut server, mut rx) = caged(Dimension::Nether, &greedy, 84);
    for now in 1..=40 {
        let before = mobs(&mut server).len();
        tick(&mut server, &mut rx, 1);
        let there = mobs(&mut server);
        assert!(
            there.len() <= before + 16 && there.len() <= 64,
            "tick {now}"
        );
    }
    for empty in [
        &[][..],
        &holding(""),
        &holding("minecraft:nobody"),
        &[("EntityIdentifier", short(3))],
    ] {
        let mut server = caged(Dimension::Nether, empty, 85);
        assert!(batches(&mut server, 60).is_empty());
    }
}

/// A portal's random ticks bring a zombified piglin now and then, more often on
/// hard, to its bottom; none on peaceful, without mob spawning or in the
/// Nether.
#[test]
fn zombified_piglins_come_through_portals_of_the_overworld() {
    let portal = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:portal")
        .unwrap();
    let come = |dimension, difficulty, spawning: bool| {
        let (mut server, _rx) = caged(dimension, &[], 86);
        let world = server.ecs.world_mut();
        *world.resource_mut::<Difficulty>() = difficulty;
        world.resource_mut::<GameRules>().do_mob_spawning = spawning;
        let bottom = IVec3::new(4, i32::from(GROUND_Y) + 1, 4);
        for up in 0..3 {
            let at = bottom + IVec3::Y * up;
            crate::server::game::blocks::set_block(world, at, portal, false);
        }
        let mut came = 0;
        for _ in 0..20_000 {
            if let Some(piglin) = emerge(world, bottom + IVec3::Y * 2) {
                let feet = world.get::<Position>(piglin).unwrap().0;
                assert_eq!(feet, bottom.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
                world.despawn(piglin);
                came += 1;
            }
        }
        came
    };
    let over = Dimension::Overworld;
    // Expected 10 and 30.
    assert!((3..=20).contains(&come(over, Difficulty::Easy, true)));
    assert!((17..=45).contains(&come(over, Difficulty::Hard, true)));
    assert_eq!(come(over, Difficulty::Peaceful, true), 0);
    assert_eq!(come(over, Difficulty::Hard, false), 0);
    assert_eq!(come(Dimension::Nether, Difficulty::Hard, true), 0);
}
