//! Into the End, out of it and through its gateways
//! (`docs/research/dimensions-bds-1.26.51.md`, Q20 and Q22).

use glam::IVec3;
use jolyne::valentine::ShowCreditsPacket;
use jolyne::valentine::types::EnumsLegacyTelemetryEventPacketPayloadType as EventType;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::*;
use crate::dimension::portal::end::{SeenCredits, WatchingCredits};
use crate::dimension::portal::gateway::Gateways;
use crate::entity::components::Velocity;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::persistence::{MobUniqueId, unique_id};
use crate::entity::projectile::launch;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::block_actors;
use crate::server::game::blocks::set_block;

/// A place on the platform every dimension of the test has, and where the feet
/// are in it.
const DOOR: IVec3 = IVec3::new(4, 16, 4);
const GATE: IVec3 = IVec3::new(8, 16, 4);

fn feet_in(cell: IVec3) -> DVec3 {
    cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

fn answer(state: i32) -> ShowCreditsPacket {
    ShowCreditsPacket {
        credits_state: state,
        ..Default::default()
    }
}

impl Room {
    fn set(&mut self, dimension: Dimension, at: IVec3, block: &str) {
        let IVec3 { x, y, z } = at;
        self.run(&format!(
            "execute in {dimension} run setblock {x} {y} {z} {block}"
        ));
    }

    /// A gateway at [`GATE`], without its actor. No command names the block: it is
    /// not in the `Block` enum BDS sends.
    fn gateway(&mut self) {
        self.end(|world| {
            let gateway = world.registry().get(BlockId::END_GATEWAY.0).unwrap();
            let state = gateway.default_state_id;
            set_block(world, GATE, state, false);
        });
    }

    /// Puts the player's feet somewhere in its world, without a journey.
    fn put(&mut self, session: u64, feet: DVec3) {
        self.with(session, |world, player| {
            world.get_mut::<Position>(player).unwrap().0 = feet + DVec3::Y * PLAYER_EYE_HEIGHT;
        });
    }

    fn end<R>(&mut self, f: impl FnOnce(&mut World) -> R) -> R {
        within(self.server.ecs.world_mut(), TheEnd, f).expect("the server runs it")
    }

    /// A cow with its feet at `feet`, and the id it is stored under.
    fn cow(&mut self, dimension: Dimension, feet: DVec3) -> i64 {
        let cow = within(self.server.ecs.world_mut(), dimension, |world| {
            let cow = "minecraft:cow";
            let cow = spawn_mob(world, cow, feet, 0.0, SpawnCause::Spawned).unwrap();
            // It stays where it was put.
            world.entity_mut(cow).remove::<MobBrain>();
            unique_id(world, cow)
        });
        cow.expect("the server runs it")
    }

    /// Where the mobs stored under `id` are.
    fn found(&self, id: i64) -> Vec<(Dimension, DVec3)> {
        worlds(self.server.ecs.world())
            .flat_map(|world| {
                let here = Dimension::of(world);
                let mobs = world.try_query_filtered::<(&Position, &MobUniqueId), With<MobKind>>();
                mobs.map_or_else(Vec::new, |mut mobs| {
                    mobs.iter(world)
                        .filter(|(_, stored)| stored.0 == id)
                        .map(|(at, _)| (here, at.0))
                        .collect()
                })
            })
            .collect()
    }

    /// Has the gateway at [`GATE`] lead somewhere, by its block actor.
    fn lead(&mut self, place: [i32; 3]) {
        self.end(|world| {
            let mut fields = block_actors::header("EndGateway", GATE);
            let place = place.map(block_actors::int);
            fields.insert("ExitPortal".into(), NBTTag::List(tag::List(place.into())));
            block_actors::write(world, GATE, tag::Compound(fields)).unwrap();
        });
    }

    /// How often the client was shown the credits since the last time.
    fn credits(&mut self, session: u64) -> usize {
        let got = self.got(session);
        let shown = |packet: &McpePacketData| matches!(packet, McpePacketData::ShowCreditsPacket(pk) if pk.credits_state == 0);
        got.iter().filter(|(_, packet)| shown(packet)).count()
    }
}

/// An End portal takes a player at once, to the corner of (100, 50, 0) with its
/// yaw, onto a platform; and a cow, once. Every arrival makes the platform new,
/// and what a chest on it held is still there.
#[test]
fn an_end_portal_leads_to_a_platform_that_is_made_new() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.join(2, "Alex", HOME);
    room.set(Overworld, DOOR, "end_portal");
    room.with(1, |world, player| {
        world.entity_mut(player).insert(Rotation::new(45.0, 20.0));
    });
    room.got(1);
    room.put(1, feet_in(DOOR));
    room.until("the way into the End", |room| {
        room.actor(1).dimension() == TheEnd
    });
    let arrived = DVec3::new(100.0, 50.0, 0.0);
    assert!(room.feet(1).distance(arrived) < 1e-9, "{}", room.feet(1));
    let look: Rotation = room.get(1).unwrap();
    assert_eq!((look.yaw, look.pitch), (45.0, 0.0));
    let got = room.got(1);
    // Its client hears of the portal before it is told to follow.
    let place =
        |wanted: fn(&McpePacketData) -> bool| got.iter().position(|(_, packet)| wanted(packet));
    let portal = place(|packet| {
        matches!(packet, McpePacketData::LegacyTelemetryEventPacket(event)
            if event.event_type == EventType::Portalused)
    });
    let follow = place(|packet| matches!(packet, McpePacketData::ChangeDimensionPacket(_)));
    assert!(
        portal.is_some() && portal < follow,
        "{portal:?}, {follow:?}"
    );
    let packets: Vec<_> = got.into_iter().map(|(_, packet)| packet).collect();
    let told = crate::server::game::telemetry::tests::told_as_bds(&packets);
    assert_eq!(told, ["Portalused"]);
    let change = packets.iter().find_map(|packet| match packet {
        McpePacketData::ChangeDimensionPacket(change) => Some(change),
        _ => None,
    });
    let change = change.expect("told to follow");
    let place = &change.position;
    assert_eq!((place.x, place.y, place.z), (100.0, 50.0, 0.0));
    assert!(!change.respawn);
    room.settle();

    // As in the recording: a stone in the obsidian and one over it, a chest, and
    // dirt below, which stays.
    room.set(TheEnd, IVec3::new(98, 49, 0), "stone");
    room.set(TheEnd, IVec3::new(98, 52, 0), "stone");
    room.set(TheEnd, IVec3::new(102, 48, 2), "dirt");
    room.set(TheEnd, IVec3::new(99, 49, 2), "chest");
    room.run("execute in the_end run replaceitem block 99 49 2 slot.container 0 diamond 5");
    assert_eq!(room.count("minecraft:diamond"), 0, "in the chest");
    let id = room.cow(Overworld, feet_in(DOOR));
    room.until("the cow's way", |room| {
        room.found(id).iter().any(|(there, _)| *there == TheEnd)
    });
    assert_eq!(room.found(id).len(), 1, "one cow");
    assert_eq!(room.count("minecraft:diamond"), 5, "what the chest held");
    let blocks = room.end(|world| {
        let name = |x, y, z| {
            let state = world.block_at(IVec3::new(x, y, z)).unwrap();
            world.registry().block_id(state).unwrap()
        };
        [
            name(98, 49, 0),
            name(98, 52, 0),
            name(99, 49, 2),
            name(102, 48, 2),
        ]
    });
    let expected = [
        BlockId::OBSIDIAN,
        BlockId::AIR,
        BlockId::OBSIDIAN,
        BlockId::DIRT,
    ];
    assert_eq!(blocks, expected);
    assert_eq!(
        room.actor(2).dimension(),
        Overworld,
        "who stands beside stays"
    );
}

/// What is compared of the way home: the packets that say so, in their order.
/// Places are the server's own.
fn way_home(packet: &McpePacketData) -> Option<String> {
    use McpePacketData as P;
    Some(match packet {
        P::ShowCreditsPacket(credits) => format!("credits {}", credits.credits_state),
        P::RespawnPacket(respawn) => format!("respawn {:?}", respawn.state),
        P::ChangeDimensionPacket(change) => format!(
            "change {} {} {}",
            change.dimension_id.value,
            change.respawn,
            change.loading_screen_id.is_some()
        ),
        P::PlayerActionPacket(done) => format!("action {:?}", done.action),
        P::SetHealthPacket(_) => "health".into(),
        P::MovePlayerPacket(moved) => format!("move {:?}", moved.position_mode),
        _ => return None,
    })
}

/// The exchange of the first way out of the End, from the change on, is BDS's.
#[test]
fn the_way_home_is_told_as_on_bds() {
    let recorded = include_str!("../testdata/bds-end-exit.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Row>(line).unwrap())
        .filter(|row| row.trip == "first" && row.dir == "s2c")
        .filter_map(|row| way_home(&decode(row.hex.as_deref()?)));
    let from_the_change = |lines: Vec<String>| {
        let start = lines.iter().position(|line| line.starts_with("change"));
        // `Respawn` comes directly before it.
        lines[start.expect("a change of dimension") - 1..].to_vec()
    };
    let recorded = from_the_change(recorded.collect());

    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.set(TheEnd, DOOR, "end_portal");
    room.put(1, feet_in(DOOR));
    room.turn();
    room.got(1);
    room.say(1, answer(1));
    room.until("the way home", |room| {
        room.actor(1).dimension() == Overworld
    });
    room.settle();
    let ours = room.got(1);
    let ours = ours.iter().filter_map(|(_, packet)| way_home(packet));
    let mut ours = from_the_change(ours.collect());
    ours.truncate(recorded.len());
    assert_eq!(ours, recorded);
}

/// Nobody leaves the End before its client is done with the credits, which are
/// shown once in a life; and what a client says of credits it was not shown
/// counts for nothing. The player comes home as it is, at its spawn point's corner.
#[test]
fn the_credits_are_shown_once_and_waited_for() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.run("spawnpoint Steve 6 16 7");
    // In the Overworld and in the End: said without having been shown any.
    room.say(1, answer(1));
    room.go(1, TheEnd);
    room.settle();
    room.set(TheEnd, DOOR, "end_portal");
    room.say(1, answer(1));
    for _ in 0..5 {
        room.turn();
    }
    assert_eq!(room.actor(1).dimension(), TheEnd);
    assert!(room.get::<SeenCredits>(1).is_none());

    room.with(1, |world, player| {
        world.get_mut::<Health>(player).unwrap().current = 13.0;
    });
    room.got(1);
    room.put(1, feet_in(DOOR));
    for _ in 0..200 {
        room.turn();
    }
    assert_eq!(room.credits(1), 1, "however long it stands there");
    assert_eq!(room.actor(1).dimension(), TheEnd);
    // Only "over" is an answer.
    room.say(1, answer(0));
    room.turn();
    assert!(room.get::<WatchingCredits>(1).is_some());
    room.say(1, answer(1));
    room.say(1, answer(1));
    room.until("the way home", |room| {
        room.actor(1).dimension() == Overworld
    });
    room.settle();
    let corner = DVec3::new(6.0, 16.0, 7.0);
    assert!(room.feet(1).distance(corner) < 1e-6, "{}", room.feet(1));
    let health: Health = room.get(1).unwrap();
    assert!((health.current - 13.0).abs() < f32::EPSILON);
    let seen = room.with(1, |world, player| {
        player_record(world, player).unwrap().1.seen_credits
    });
    assert!(seen, "it is saved");

    room.go(1, TheEnd);
    room.settle();
    room.got(1);
    room.put(1, feet_in(DOOR));
    room.until("the second way home", |room| {
        room.actor(1).dimension() == Overworld
    });
    assert_eq!(room.credits(1), 0);
}

/// Credits that were shown are no ticket for later: an answer from somebody who
/// left the portal long ago does nothing, and the next time they are shown again.
#[test]
fn a_late_answer_takes_nobody_home() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.set(TheEnd, DOOR, "end_portal");
    room.got(1);
    room.put(1, feet_in(DOOR));
    room.turn();
    assert_eq!(room.credits(1), 1);
    room.put(1, HOME);
    for _ in 0..110 {
        room.turn();
    }
    room.say(1, answer(1));
    for _ in 0..5 {
        room.turn();
    }
    assert_eq!(room.actor(1).dimension(), TheEnd);
    assert!(room.get::<SeenCredits>(1).is_none());

    room.got(1);
    room.put(1, feet_in(DOOR));
    room.turn();
    assert_eq!(room.credits(1), 1, "again");
    // Pushed out just before the answer.
    room.put(1, HOME);
    room.turn();
    room.say(1, answer(1));
    room.until("the way home", |room| {
        room.actor(1).dimension() == Overworld
    });
}

fn exit(world: &World, gate: IVec3) -> Option<IVec3> {
    let actor = block_actors::read(world, gate)?;
    let Some(NBTTag::List(place)) = actor.0.get("ExitPortal") else {
        return None;
    };
    let number = |tag: &NBTTag| match tag {
        NBTTag::Int(value) => value.0,
        other => panic!("{other:?}"),
    };
    let place: Vec<i32> = place.0.iter().map(number).collect();
    Some(IVec3::new(place[0], place[1], place[2]))
}

/// A gateway without an exit finds one far out, over nothing on an island of its
/// own, with a gateway back 10 blocks over the ground. Who goes in comes out
/// there on its feet, and a cow is one cow afterwards.
#[test]
fn a_gateway_makes_its_exit_and_the_way_back() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.gateway();
    room.put(1, feet_in(GATE));
    room.got(1);
    room.until("the way through the gateway", |room| room.feet(1).x > 500.0);
    assert_eq!(room.actor(1).dimension(), TheEnd);
    let feet = room.feet(1);
    let far = feet.with_y(0.0).length();
    assert!((1000.0..1400.0).contains(&far), "{feet}");
    let cell = feet.floor().as_ivec3();
    let back = cell + IVec3::Y * 9;
    let (out, home, under, partner) = room.end(|world| {
        let is = |at, block| {
            let state = world.block_at(at).unwrap();
            world.registry().is(state, block)
        };
        (
            exit(world, GATE),
            exit(world, back),
            is(cell - IVec3::Y, BlockId::END_STONE),
            is(back, BlockId::END_GATEWAY),
        )
    });
    assert_eq!(out, Some(cell), "the gateway knows it from now on");
    assert!(
        under && partner,
        "it stands on the island under the way back"
    );
    let home = home.expect("the way back leads somewhere");
    assert!((home - GATE).abs().max_element() <= 6, "{home}");
    let took = room.got(1).iter().any(|(_, packet)| {
        matches!(packet, McpePacketData::BlockEventPacket(event)
            if (event.event_type, event.event_value) == (1, 0))
    });
    assert!(took, "those who see the gateway are told");

    // The cow goes in once the gateway has rested, and the way back works.
    room.put(1, feet_in(back));
    room.until("the way back", |room| room.feet(1).x < 500.0);
    room.settle();
    let id = room.cow(TheEnd, feet_in(GATE));
    room.until("the cow's way", |room| {
        room.found(id).iter().any(|(_, at)| at.x > 500.0)
    });
    assert_eq!(room.found(id).len(), 1, "one cow");
}

/// A gateway the dragon leaves has its exit and the way back before anybody goes in,
/// and once its beam is over nobody is shown one again.
#[test]
fn a_gateway_of_the_dragon_has_its_exit_at_once() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.gateway();
    assert_eq!(room.end(|world| exit(world, GATE)), None);
    room.end(|world| crate::dimension::portal::gateway::opened(world, GATE));
    room.until("the exit", |room| {
        let end = worlds(room.server.ecs.world()).find(|world| Dimension::of(world) == TheEnd);
        exit(end.unwrap(), GATE).is_some()
    });
    // Nobody is there, so its chunk goes again.
    let out = room.end(|world| exit(world, GATE)).unwrap();
    assert!(room.end(|world| {
        let back = out + IVec3::Y * 9;
        let state = world.block_at(back).unwrap();
        world.registry().is(state, BlockId::END_GATEWAY)
    }));
    let age = |room: &mut Room| {
        room.end(|world| {
            let actor = block_actors::read(world, GATE).unwrap();
            match actor.0.get("Age") {
                Some(NBTTag::Int(age)) => age.0,
                other => panic!("{other:?}"),
            }
        })
    };
    assert_eq!(age(&mut room), 0);
    for _ in 0..205 {
        room.turn();
    }
    assert_eq!(age(&mut room), 200);
}

/// A gateway saved while its beam showed, or by a server that never counted, is grown up
/// 200 ticks after its chunk loaded, used or not.
#[test]
fn a_saved_gateway_shows_its_beam_once_more_at_most() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.gateway();
    // Without an `Age`, as it stands in the room.
    room.lead([2, 16, 2]);
    room.end(|world| {
        let chunk = block_actors::chunk_entity(world, GATE).unwrap();
        let mut chunk = world.entity_mut(chunk);
        let data = chunk.take::<crate::world::ecs::ChunkData>().unwrap();
        chunk.insert(data);
    });
    for _ in 0..205 {
        room.turn();
    }
    let age = room.end(|world| {
        let actor = block_actors::read(world, GATE).unwrap();
        actor.0.get("Age").cloned()
    });
    assert_eq!(age, Some(block_actors::int(200)));
}

/// A pearl that hits a gateway does not go through. It pulls its thrower half
/// into it, and the gateway takes the thrower.
#[test]
fn a_pearl_pulls_its_thrower_into_a_gateway() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.gateway();
    room.lead([2, 16, 2]);
    // East of the gateway, so that only the way through brings it west.
    room.put(1, DVec3::new(12.5, 16.0, 8.5));
    room.turn();
    let pearl = room.with(1, |world, player| {
        let pearl = launch(world, player, ActorType::EnderPearl, None).unwrap();
        let from = GATE.as_dvec3() + DVec3::new(2.0, 0.5, 0.5);
        let straight = Velocity(DVec3::new(-1.5, 0.0, 0.0));
        world.entity_mut(pearl).insert((Position(from), straight));
        ActorRef::of(world, pearl)
    });
    room.got(1);
    room.until("the way through", |room| room.feet(1).x < 5.0);
    assert!(pearl.get(room.server.ecs.world()).is_none(), "it is gone");
    let there = DVec3::new(2.5, 16.0, 2.5);
    assert!(room.feet(1).distance(there) < 1e-9, "{}", room.feet(1));
    let places: Vec<f32> = room
        .got(1)
        .iter()
        .filter_map(|(_, packet)| match packet {
            McpePacketData::MovePlayerPacket(moved) => Some(moved.position.x),
            _ => None,
        })
        .collect();
    assert_eq!(places, [9.0, 2.5], "to its side, then through");
}

/// Storage without a column, that cannot read the End from chunk 72 on in the east.
struct NoFarEast;

#[async_trait::async_trait]
impl WorldProvider for NoFarEast {
    async fn load_column(
        &self,
        at: ChunkPos,
        dimension: i32,
    ) -> StorageResult<Option<ChunkColumn>> {
        if dimension == TheEnd.wire() && at.x >= 72 {
            return Err(StorageError::Database("unreadable".into()));
        }
        Ok(None)
    }
    async fn save_column(&self, _: ChunkPos, _: i32, _: &ChunkColumn) -> StorageResult<()> {
        Ok(())
    }
    async fn flush(&self) -> StorageResult<()> {
        Ok(())
    }
    async fn close(&self) -> StorageResult<()> {
        Ok(())
    }
}

/// The last place a search from [`GATE`] looks at is in chunk (71, 35), and the
/// exit there needs the chunk beside, which cannot be read: the search ends and
/// frees its place, and who waits in the gateway stays there.
#[test]
fn a_gateway_gives_up_where_the_terrain_cannot_be_read() {
    let mut server = server();
    server
        .ecs
        .world_mut()
        .resource_mut::<ChunkManager>()
        .set_provider(Arc::new(NoFarEast));
    let mut room = Room::of(server);
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.gateway();
    room.put(1, feet_in(GATE));
    let searching = |room: &Room| {
        let end = worlds(room.server.ecs.world()).find(|world| Dimension::of(world) == TheEnd);
        end.unwrap().resource::<Gateways>().is_searching(GATE)
    };
    room.until("the search", searching);
    room.until("the end of the search", |room| !searching(room));
    for _ in 0..20 {
        room.turn();
        assert!(!searching(&room), "it rests");
    }
    assert!(room.feet(1).distance(feet_in(GATE)) < 1e-9);
}

/// A saved exit that is outside of every world is none, and one over a block
/// leads on top of it: BDS names the block once a gateway was used.
#[test]
fn a_saved_exit_is_read_as_bds_means_it() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.go(1, TheEnd);
    room.settle();
    room.gateway();
    // The floor of the platform is under y 16.
    room.lead([2, 15, 2]);
    room.put(1, feet_in(GATE));
    room.until("the way through", |room| room.feet(1).x < 5.0);
    let there = DVec3::new(2.5, 16.0, 2.5);
    assert!(room.feet(1).distance(there) < 1e-9, "{}", room.feet(1));

    room.lead([i32::MIN, 60, i32::MAX]);
    for _ in 0..50 {
        room.turn();
    }
    room.put(1, feet_in(GATE));
    room.until("another exit", |room| {
        room.feet(1).with_y(0.0).length() > 900.0
    });
    let far = room.feet(1).with_y(0.0).length();
    assert!(far < 1400.0, "one of ours: {far}");
}
