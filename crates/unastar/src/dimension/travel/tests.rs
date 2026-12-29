//! Players going from one dimension to another, on a server whose dimensions
//! are platforms in the void.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::network::outbound::Receiver;
use bevy_ecs::prelude::*;
use bytes::BytesMut;
use glam::DVec3;
use jolyne::valentine::types::{
    EnumsPlayerActionType, EnumsServerboundLoadingScreenPacketType as Screen, Vec2, Vec3,
};
use jolyne::valentine::{
    ChangeDimensionPacket, McpePacket, McpePacketArgs, McpePacketData, PlayerActionPacket,
    PlayerAuthInputPacket, ServerboundLoadingScreenPacket,
};

use super::exchange::{Arriving, Landing};
use super::*;
use crate::command::Operator;
use crate::config::{PlayerDataStore, SpawnRule, UnastarConfig};
use crate::dimension::tests::{HOME, command, inbound, server, succeed};
use crate::dimension::{ActorRef, OnlinePlayers, worlds};
use crate::ecs::events::PluginAction;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ArmourInventory, ContainerWindows, Health, ItemEntityStack, MainInventory, OffhandSlot,
    PlayerUi, Position, Rotation, RuntimeEntityId, ScreenKind,
};
use crate::entity::mob::components::{RideableConfig, riding::Seat};
use crate::entity::mob::life::pets::LastPetHit;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::anchor_spawn::AnchorSpawn;
use crate::entity::player_life::respawn::{WorldSpawn, standing_in};
use crate::entity::player_life::sleep;
use crate::entity::projectile::wind::{ThrownUp, throw_up};
use crate::entity::riding::{Boarding, Riding, Seated, mount};
use crate::entity::spawning::insomnia::TimeSinceRest;
use crate::item::ItemStack;
use crate::server::connect::resolve_join_place;
use crate::server::game::blocks::{block_at, chunk_loaded};
use crate::server::game::capture_replay::decode;
use crate::server::game::respawn_anchor::{self, charge_at};
use crate::server::game::types::{ItemRegistryResource, PlayerDataStoreResource};
use crate::server::game::{
    command_container_slots, containers, player_record, queue_actions, record_of_leaver,
};
use crate::server::{GameServer, PlayerSpawnData, ServerConfig};
use crate::storage::{
    ChunkColumn, LevelDBWorldProvider, PlayerData, StorageError, StorageResult, WorldProvider,
};
use crate::world::chunk::blocks;
use crate::world::ecs::{ChunkLoadConfig, ChunkLoader};
use crate::world::scoreboard::{ScoreHolder, Scoreboard};
use crate::world::{ChunkManager, ChunkPos, OtherDimensionConfig, WorldConfig};

use super::Dimension::{Nether, Overworld, TheEnd};

mod across;
mod the_end;

struct Client {
    session: u64,
    name: &'static str,
    rx: Receiver,
    /// Answers a change of dimension at once, as a client does.
    answers: bool,
    /// What it was sent, with the turn.
    got: Vec<(u64, McpePacketData)>,
}

/// A server and its clients.
struct Room {
    server: GameServer,
    clients: Vec<Client>,
    turns: u64,
}

impl Room {
    fn new() -> Self {
        Self::of(server())
    }

    fn of(mut server: GameServer) -> Self {
        succeed(&mut server, Overworld, "gamerule domobspawning false");
        succeed(&mut server, Overworld, "gamerule naturalregeneration false");
        // Who respawns without a point does so at the world spawn itself.
        succeed(&mut server, Overworld, "gamerule spawnradius 0");
        Self {
            server,
            clients: Vec::new(),
            turns: 0,
        }
    }

    /// `name` joins with its feet at `feet` in the Overworld.
    fn join(&mut self, session: u64, name: &'static str, feet: DVec3) {
        let eyes = feet + DVec3::Y * PLAYER_EYE_HEIGHT;
        self.join_in(session, name, Overworld, eyes, None);
    }

    /// `name` joins where its record or a spawn rule says.
    fn join_in(
        &mut self,
        session: u64,
        name: &'static str,
        dimension: Dimension,
        position: DVec3,
        saved_data: Option<PlayerData>,
    ) {
        let (outbound_tx, rx) = crate::network::outbound::channel(1 << 16);
        let data = PlayerSpawnData {
            session_id: session,
            display_name: name.into(),
            xuid: None,
            uuid: Some(format!("00000000-0000-0000-0000-{session:012}")),
            runtime_id: session as i64,
            position,
            outbound_tx,
            saved_data,
            chunk_radius: 2,
        };
        self.server
            .in_dimension(dimension, |server| server.spawn_player(data))
            .expect("the server runs it")
            .expect("valid player spawn");
        self.clients.push(Client {
            session,
            name,
            rx,
            answers: true,
            got: Vec::new(),
        });
        self.settle();
    }

    /// A tick as the server runs it: the game's, then whoever changes
    /// dimension. The clients read what they were sent and may answer.
    fn turn(&mut self) {
        self.server.tick();
        self.server.travel();
        self.turns += 1;
        for index in 0..self.clients.len() {
            while let Ok(packet) = self.clients[index].rx.try_recv() {
                let client = &mut self.clients[index];
                let screen = match &packet.data {
                    McpePacketData::ChangeDimensionPacket(change) if client.answers => {
                        Some(change.loading_screen_id)
                    }
                    _ => None,
                };
                let session = client.session;
                client.got.push((self.turns, packet.data));
                if let Some(screen) = screen {
                    self.say(session, loading_screen(Screen::StartLoadingScreen, screen));
                    self.say(session, acknowledgement());
                    self.say(session, loading_screen(Screen::EndLoadingScreen, screen));
                }
            }
        }
    }

    /// Runs turns until `done`.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(self) {
            assert!(Instant::now() < deadline, "{what} never happened");
            self.turn();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Runs turns until everybody is where it wants to be and sees its view.
    fn settle(&mut self) {
        self.until("everybody's arrival", |room| {
            let world = room.server.ecs.world();
            room.clients.iter().all(|client| {
                let online = world.resource::<OnlinePlayers>().get(client.session);
                online.is_none_or(|actor| {
                    let player = actor.get(world).expect("who is online is somewhere");
                    let loader = player.get::<ChunkLoader>().expect("a player's view");
                    !player.contains::<Departing>()
                        && !player.contains::<Arriving>()
                        && !player.contains::<Landing>()
                        && loader.queue_len() == 0
                })
            })
        });
        // What the last of it told somebody is out.
        self.turn();
        self.turn();
    }

    fn client(&mut self, session: u64) -> &mut Client {
        self.clients
            .iter_mut()
            .find(|client| client.session == session)
            .expect("it joined")
    }

    /// What the client was sent since the last time.
    fn got(&mut self, session: u64) -> Vec<(u64, McpePacketData)> {
        std::mem::take(&mut self.client(session).got)
    }

    fn say(&mut self, session: u64, packet: impl Into<McpePacket>) {
        self.server.route_packets(vec![(session, inbound(packet))]);
    }

    /// Runs a console command, which has to succeed.
    fn run(&mut self, line: &str) {
        succeed(&mut self.server, Overworld, line);
    }

    fn actor(&self, session: u64) -> ActorRef {
        let online = self.server.ecs.world().resource::<OnlinePlayers>();
        online.get(session).expect("it is online")
    }

    fn with<R>(&mut self, session: u64, f: impl FnOnce(&mut World, Entity) -> R) -> R {
        let actor = self.actor(session);
        actor
            .within(self.server.ecs.world_mut(), f)
            .expect("who is online is somewhere")
    }

    fn get<T: Component + Clone>(&self, session: u64) -> Option<T> {
        let player = self.actor(session).get(self.server.ecs.world())?;
        player.get::<T>().cloned()
    }

    /// The feet of a player.
    fn feet(&self, session: u64) -> DVec3 {
        let position: Position = self.get(session).expect("a player's position");
        position.0 - DVec3::Y * PLAYER_EYE_HEIGHT
    }

    /// Sends a player to the platform of `dimension` and waits until it left.
    fn go(&mut self, session: u64, dimension: Dimension) {
        let name = self.client(session).name;
        self.run(&format!(
            "execute as {name} in {dimension} run tp @s {} {} {}",
            HOME.x, HOME.y, HOME.z
        ));
        self.until("the change of dimension", |room| {
            room.actor(session).dimension() == dimension
        });
    }

    /// How many of `item` there are, on players and on the ground of every
    /// dimension.
    fn count(&self, item: &str) -> u32 {
        fn all<T: Component>(
            world: &World,
            stacks: impl Fn(&T) -> Vec<ItemStack>,
        ) -> Vec<ItemStack> {
            world
                .try_query::<&T>()
                .into_iter()
                .flat_map(|mut query| query.iter(world).flat_map(&stacks).collect::<Vec<_>>())
                .collect()
        }
        worlds(self.server.ecs.world())
            .flat_map(|world| {
                [
                    all::<MainInventory>(world, |main| main.0.slots().to_vec()),
                    all::<PlayerUi>(world, |ui| ui.0.slots().to_vec()),
                    all::<ArmourInventory>(world, |armour| armour.slots().to_vec()),
                    all::<OffhandSlot>(world, |hand| vec![hand.0.clone()]),
                    all::<ItemEntityStack>(world, |dropped| vec![dropped.0.clone()]),
                ]
            })
            .flatten()
            .filter(|stack| !stack.is_empty() && stack.item_id() == item)
            .map(|stack| u32::from(stack.count))
            .sum()
    }

    /// The change of dimension a client was told last.
    fn change(&mut self, session: u64) -> Option<ChangeDimensionPacket> {
        let got = &self.client(session).got;
        got.iter().rev().find_map(|(_, packet)| match packet {
            McpePacketData::ChangeDimensionPacket(change) => Some(change.clone()),
            _ => None,
        })
    }
}

fn acknowledgement() -> PlayerActionPacket {
    PlayerActionPacket {
        action: EnumsPlayerActionType::ChangeDimensionAck,
        ..Default::default()
    }
}

fn loading_screen(kind: Screen, id: Option<u32>) -> ServerboundLoadingScreenPacket {
    ServerboundLoadingScreenPacket {
        loading_screen_packet_type: kind,
        loading_screen_id: id,
    }
}

// ── What the clients are told ───────────────────────────────────────────

/// Three clients of BDS 1.26.51 (`docs/research/dimensions-bds-1.26.51.md`, Q1).
const TRAVEL: &str = include_str!("testdata/bds-travel.jsonl");

/// Left out of the comparison:
/// - the moves of the others: BDS relays the inputs its clients send while they
///   stand, ours send none;
/// - `PlayerLocation` and `LocatorBar`, whose handles are drawn at random
///   (`server::game::locator` has their own comparison), and
///   `CurrentStructureFeature`, sent to everybody every 80 ticks;
/// - the clock, sent to everybody every 256 ticks;
/// - answers to the sub-chunk requests of BDS's clients;
/// - `MobEquipment`: BDS names the held item again after the `AddPlayer` that
///   has it.
const NOT_COMPARED: [&str; 7] = [
    "CurrentStructureFeature",
    "MovePlayer",
    "PlayerLocation",
    "LocatorBar",
    "SyncWorldClocks",
    "SubChunk",
    "MobEquipment",
];

#[derive(serde::Deserialize)]
struct Row {
    trip: String,
    who: String,
    dir: String,
    name: String,
    /// Not on every chunk.
    hex: Option<String>,
}

/// What is compared of a packet. A unique id of BDS is the runtime id less
/// 2³²; ours are the same number.
fn told(packet: &McpePacketData) -> Option<String> {
    use McpePacketData as P;
    let name = format!("{:?}", packet.packet_id());
    let name = name.trim_end_matches("Packet");
    if NOT_COMPARED.contains(&name) {
        return None;
    }
    Some(match packet {
        P::RemoveActorPacket(gone) => {
            let id = gone.target_actor_id.actor_unique_id.rem_euclid(1 << 32);
            format!("{name} {id}")
        }
        P::AddPlayerPacket(add) => {
            let id = add.target_runtime_id.actor_runtime_id;
            format!("{name} {id} {:?}", add.position)
        }
        P::MobArmorEquipmentPacket(worn) => {
            format!("{name} {}", worn.target_runtime_id.actor_runtime_id)
        }
        // Our clients have a smaller view.
        P::NetworkChunkPublisherUpdatePacket(view) => {
            format!("{name} {:?}", view.newpositionforview)
        }
        P::LevelChunkPacket(_) => name.to_owned(),
        packet => format!("{packet:?}"),
    })
}

/// `lines` with only the first chunk: how many follow in a tick is another
/// matter.
fn first_terrain<T>(lines: impl Iterator<Item = (T, String)>) -> Vec<(T, String)> {
    let mut seen = false;
    lines
        .filter(|(_, line)| line != "LevelChunk" || !std::mem::replace(&mut seen, true))
        .collect()
}

/// `packet` as a client reads it.
fn as_sent(packet: &McpePacketData) -> McpePacketData {
    let mut buf = BytesMut::new();
    packet.encode_inner(&mut buf, 0, 0).unwrap();
    McpePacketData::decode_inner_bytes(&mut buf.freeze(), McpePacketArgs)
        .unwrap()
        .1
}

/// The exchange with the player and with those it leaves and joins, packet by
/// packet and tick by tick, from the Overworld to the Nether, the End and back.
#[test]
fn the_exchange_is_the_one_bds_has() {
    // With BDS's runtime ids.
    const ROLES: [(u64, &str); 3] = [(1, "start"), (2, "target"), (3, "player")];
    let rows: Vec<Row> = TRAVEL
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let mut room = Room::new();
    room.join(1, "BDSObserver", DVec3::new(5.5, -60.0, 0.5));
    room.join(2, "BDSWatcher", HOME);
    room.join(3, "BDSSweep", DVec3::new(0.5, -60.0, 0.5));
    // Things BDS could repeat, and does not.
    for line in [
        "spawnpoint BDSSweep 10 -60 10",
        "effect BDSSweep speed 600 1",
        "replaceitem entity BDSSweep slot.armor.head 0 iron_helmet",
        "give BDSSweep diamond_sword",
        "damage BDSSweep 7 void",
        // Takes the loading screen 0, as in the recording.
        "execute as BDSWatcher in nether run tp @s 5.5 100 0.5 90 0",
    ] {
        room.run(line);
    }
    room.settle();

    for (trip, place) in [
        ("ow-nether-1", "nether run tp @s 0.5 100 0.5 0 0"),
        ("nether-end-1", "the_end run tp @s 500.5 100 500.5 0 0"),
        ("end-ow-1", "overworld run tp @s 0.5 -60 0.5 0 0"),
    ] {
        for (session, _) in ROLES {
            room.got(session);
        }
        room.run(&format!("execute as BDSSweep in {place}"));
        room.settle();
        let changed = room.client(3).got.iter().find_map(|(turn, packet)| {
            matches!(packet, McpePacketData::ChangeDimensionPacket(_)).then_some(*turn)
        });
        let changed = changed.expect("the player is told to follow") as i64;

        for (session, role) in ROLES {
            let recorded = rows
                .iter()
                .filter(|row| (&*row.trip, &*row.who, &*row.dir) == (trip, role, "s2c"))
                .filter(|row| !NOT_COMPARED.contains(&&*row.name))
                .filter_map(|row| told(&decode(row.hex.as_deref()?)));
            // The recording has times, not ticks: these end the first two.
            let mut tick = 0;
            let recorded = recorded.map(|line| {
                let now = tick;
                let last = match role {
                    "player" => ["Text", "PlayerAction"]
                        .iter()
                        .any(|end| line.starts_with(end)),
                    _ => line.starts_with("LevelEventGeneric"),
                };
                tick += i64::from(last);
                (now, line)
            });
            let ours = room.got(session);
            let ours = ours.iter().filter_map(|(turn, packet)| {
                Some((*turn as i64 - changed, told(&as_sent(packet))?))
            });
            assert_eq!(
                first_terrain(ours),
                first_terrain(recorded),
                "{trip}, {role}"
            );
        }
    }
}

// ── What a player takes along ───────────────────────────────────────────

/// What a player is and has, but for its place: its record and the names of
/// its components.
fn own(room: &mut Room, session: u64) -> (serde_json::Value, BTreeSet<String>) {
    room.with(session, |world, player| {
        let (_, mut record) = player_record(world, player).expect("a player with a record");
        record.position = [0.0; 3];
        record.dimension = 0;
        // Counts on.
        record.time_since_rest = 0;
        let components = world.inspect_entity(player).expect("it is here");
        let components = components.map(|component| component.name().to_string());
        (serde_json::to_value(record).unwrap(), components.collect())
    })
}

/// Through all dimensions and back: whatever was on the player is, under the
/// same ids, and nothing of it stays in a world it left.
#[test]
fn a_travelling_player_loses_nothing() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    for line in [
        "give Steve diamond 5",
        "replaceitem entity Steve slot.armor.chest 0 iron_chestplate",
        "replaceitem entity Steve slot.weapon.offhand 0 shield",
        "replaceitem entity Steve slot.enderchest 3 emerald 7",
        "xp 100 Steve",
        "effect Steve absorption 600 1",
        "effect Steve night_vision 600",
        "tag Steve add marked",
        "spawnpoint Steve 10 16 10",
        "scoreboard objectives add o dummy",
        "scoreboard players set Steve o 7",
        "inputpermission set Steve camera disabled",
        "recipe give Steve *",
        "op Steve",
        "gamemode adventure Steve",
    ] {
        room.run(line);
    }
    room.with(1, |world, player| {
        world.get_mut::<Health>(player).unwrap().current = 9.0;
        world.entity_mut(player).insert(TimeSinceRest(50_000));
    });
    room.settle();
    let before = own(&mut room, 1);
    let left = room.actor(1);
    for dimension in [Nether, TheEnd, Overworld] {
        room.go(1, dimension);
        room.settle();
        assert_eq!(own(&mut room, 1), before, "in {dimension}");
        let world = room.server.ecs.world();
        let score = world
            .resource::<Scoreboard>()
            .score(&ScoreHolder::Entity(room.actor(1)), "o");
        assert_eq!(score, Some(7), "in {dimension}");
        let rest = room.get::<TimeSinceRest>(1).map_or(0, |rest| rest.0);
        assert!(rest > 50_000, "{rest} in {dimension}");
        assert!(room.get::<RuntimeEntityId>(1).is_some_and(|id| id.0 == 1));
        let players: usize = worlds(world)
            .filter_map(|world| Some(world.try_query::<&Player>()?.iter(world).count()))
            .sum();
        assert_eq!(players, 1, "it is in one world");
    }
    assert!(left.get(room.server.ecs.world()).is_none());
}

/// A client forgets its movement attribute with the dimension: `/speed` is told again
/// behind each change, and nobody else's, as BDS repeats none of it.
#[test]
fn a_speed_is_told_again_in_every_dimension() {
    for (multiplier, told) in [("10", vec![(1.0, 1)]), ("reset", vec![])] {
        let mut room = Room::new();
        room.join(1, "Steve", HOME);
        room.run("op Steve");
        room.run("execute as Steve run speed 2");
        room.run(&format!("execute as Steve run speed {multiplier}"));
        room.settle();
        for dimension in [Nether, TheEnd, Overworld] {
            room.got(1);
            room.go(1, dimension);
            room.settle();
            let got = room.got(1);
            let change =
                |(_, packet): &_| matches!(packet, McpePacketData::ChangeDimensionPacket(_));
            let change = got.iter().position(change).expect("told to follow");
            let rows = |got: &[(u64, McpePacketData)]| -> Vec<(f32, usize)> {
                got.iter()
                    .filter_map(|(_, packet)| match packet {
                        McpePacketData::UpdateAttributesPacket(update) => Some(update),
                        _ => None,
                    })
                    .flat_map(|update| &update.attribute_list)
                    .filter(|row| &*row.name == "minecraft:movement")
                    .map(|row| (row.current_value, row.modifiers.len()))
                    .collect()
            };
            assert_eq!(rows(&got[..change]), [], "{multiplier}, to {dimension}");
            assert_eq!(rows(&got[change..]), told, "{multiplier}, to {dimension}");
        }
    }
}

/// What is about the place a player leaves stays there, and who rides it gets
/// off, whatever it was doing.
#[test]
fn a_player_leaves_its_riders_and_what_happened_to_it() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    // With somebody there the Nether is in memory: the crossing takes no tick.
    room.join(2, "Alex", HOME);
    room.go(2, Nether);
    room.settle();
    let rider = room.with(1, |world, player| {
        let shoulder = Seat {
            position: DVec3::Y,
            lock_degrees: None,
            min_riders: 0,
            max_riders: 1,
            turn: None,
        };
        world.entity_mut(player).insert((
            LastPetHit { tick: 0 },
            RideableConfig {
                seats: [shoulder].into(),
                turns: [].into(),
                seat_count: 1,
                families: [].into(),
                crouching_skip_interact: false,
                pulls_in: false,
                passenger_max_width: None,
                interact_text: "".into(),
                on_enter: None,
                on_exit: None,
                off_on_top: false,
            },
        ));
        throw_up(world, player, HOME.y);
        let cause = SpawnCause::Spawned;
        let chicken = spawn_mob(world, "minecraft:chicken", HOME, 0.0, cause).unwrap();
        mount(world, chicken, player, Boarding::Placed).expect("room on the shoulder");
        ActorRef::of(world, chicken)
    });
    room.run("execute as Steve in nether run tp @s 4 16 8");
    room.server.travel();
    assert_eq!(room.actor(1).dimension(), Nether, "at once");
    let rider = rider.get(room.server.ecs.world()).expect("it stays");
    assert!(!rider.contains::<Riding>() && !rider.contains::<Seated>());
    assert!(room.get::<RideableConfig>(1).is_some());
    assert!(room.get::<LastPetHit>(1).is_none());
    assert!(room.get::<ThrownUp>(1).is_none());
}

/// What a plugin asked for in the tick a player leaves reaches it, but for a
/// place, which was one of the old dimension.
#[test]
fn a_plugins_actions_follow_the_player() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.join(2, "Alex", HOME);
    room.go(2, Nether);
    room.settle();
    room.got(1);
    room.run("execute as Steve in nether run tp @s 4 16 8");
    room.with(1, |world, entity| {
        let actions = vec![
            PluginAction::GiveItem {
                entity,
                item_id: "minecraft:diamond".into(),
                count: 3,
            },
            PluginAction::Teleport {
                entity,
                position: (90.0, 90.0, 90.0),
            },
            PluginAction::Kick {
                entity,
                reason: "over".into(),
            },
        ];
        queue_actions(world, actions);
    });
    room.server.travel();
    assert_eq!(room.actor(1).dimension(), Nether, "at once");
    room.turn();
    assert!(room.feet(1).distance(DVec3::new(4.5, 16.0, 8.5)) < 1.0);
    assert_eq!(room.count("minecraft:diamond"), 3);
    let told = room
        .got(1)
        .into_iter()
        .any(|(_, packet)| matches!(packet, McpePacketData::DisconnectPacket(_)));
    assert!(told, "it hears that it was kicked");
}

/// A window closes before the player leaves. What was in the cursor and the
/// crafting grid goes to its inventory, or to the ground it leaves when that is
/// full; no item is lost or there twice.
#[test]
fn a_crossing_neither_loses_nor_doubles_what_a_window_held() {
    for full in [false, true] {
        let mut room = Room::new();
        room.join(1, "Steve", HOME);
        room.with(1, |world, player| {
            let items = world.resource::<ItemRegistryResource>().0.clone();
            let stack = |name, count| items.stack(name, count).expect("a vanilla item");
            if full {
                let mut main = world.get_mut::<MainInventory>(player).unwrap();
                for slot in 0..main.0.slots().len() {
                    main.0.set_item(slot, stack("minecraft:stone", 64)).unwrap();
                }
            }
            let mut ui = world.get_mut::<PlayerUi>(player).unwrap();
            ui.set_cursor(stack("minecraft:diamond", 5));
            // The first slot of the crafting grid.
            ui.0.set_item(28, stack("minecraft:diamond", 3)).unwrap();
            // Left in a table and in a trade that were closed before.
            ui.0.set_item(36, stack("minecraft:diamond", 2)).unwrap();
            ui.0.set_item(4, stack("minecraft:diamond", 1)).unwrap();
            let mut windows = world.get_mut::<ContainerWindows>(player).unwrap();
            windows.open(ScreenKind::Workbench);
        });
        room.got(1);
        room.go(1, Nether);
        room.settle();

        assert_eq!(room.count("minecraft:diamond"), 11, "full: {full}");
        let main: MainInventory = room.get(1).unwrap();
        let kept: u32 = main
            .0
            .slots()
            .iter()
            .filter(|stack| !stack.is_empty() && stack.item_id() == "minecraft:diamond")
            .map(|stack| u32::from(stack.count))
            .sum();
        assert_eq!(kept, if full { 0 } else { 11 }, "the rest lies at home");
        let ui: PlayerUi = room.get(1).unwrap();
        assert!(ui.0.slots().iter().all(ItemStack::is_empty));
        let windows: ContainerWindows = room.get(1).unwrap();
        assert_eq!(windows.open_id(), None);
        let got = room.got(1);
        let order: Vec<_> = got
            .iter()
            .filter_map(|(_, packet)| match packet {
                McpePacketData::ContainerClosePacket(_) => Some("close"),
                McpePacketData::ChangeDimensionPacket(_) => Some("change"),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["close", "change"]);
    }
}

/// A window means a place, and that place is another block in the next
/// dimension: an open chest closes behind the player, which has no window onto
/// the chest at the same place there.
#[test]
fn an_open_chest_stays_behind() {
    let at = glam::IVec3::new(5, 16, 8);
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.join(2, "Alex", HOME);
    room.go(2, Nether);
    room.settle();
    for line in [
        "setblock 5 16 8 chest",
        "replaceitem block 5 16 8 slot.container 0 diamond 5",
        "execute in nether run setblock 5 16 8 chest",
        "execute in nether run replaceitem block 5 16 8 slot.container 0 emerald 7",
    ] {
        room.run(line);
    }
    assert!(room.with(1, |world, player| containers::open(world, player, at)));
    let windows = |room: &Room| room.get::<ContainerWindows>(1).expect("a player's windows");
    assert!(matches!(windows(&room).screen(), ScreenKind::Block(_)));
    room.got(1);

    room.go(1, Nether);
    assert_eq!(windows(&room).screen(), ScreenKind::None);
    let got = room.got(1);
    let closed = |(_, packet): &(u64, McpePacketData)| {
        matches!(packet, McpePacketData::ContainerClosePacket(_))
    };
    let left = |(_, packet): &(u64, McpePacketData)| {
        matches!(packet, McpePacketData::ChangeDimensionPacket(_))
    };
    let closed = got.iter().position(closed).expect("the chest closes");
    let left = got.iter().position(left).expect("told to follow");
    assert!(closed < left);
    room.settle();
    assert_eq!(windows(&room).screen(), ScreenKind::None);
    let first = |room: &mut Room, dimension| {
        let slots = within(room.server.ecs.world_mut(), dimension, |world| {
            command_container_slots(world, at).expect("a chest")
        });
        let slots = slots.expect("the server runs it");
        (slots[0].item_id().to_owned(), slots[0].count)
    };
    assert_eq!(
        [Overworld, Nether].map(|dimension| first(&mut room, dimension)),
        [
            ("minecraft:diamond".into(), 5),
            ("minecraft:emerald".into(), 7)
        ]
    );
}

/// A level is on the player and in the operators' list, and a journey changes
/// neither: taken on the way it is gone at the target, given there it holds.
#[test]
fn a_journey_neither_gives_nor_keeps_a_level() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.join(2, "Alex", HOME);
    room.client(2).answers = false;
    let operator = |room: &Room, session| {
        let player = room.actor(session).get(room.server.ecs.world()).unwrap();
        player.contains::<Operator>()
    };
    room.run("op Steve");
    room.run("execute as Steve in nether run tp @s 4 16 8");
    assert_eq!(room.actor(1).dimension(), Overworld, "not yet");
    room.run("deop Steve");
    room.go(2, Nether);
    room.run("op Alex");
    room.until("Steve's change", |room| room.actor(1).dimension() == Nether);
    assert!(!operator(&room, 1), "taken before it left");
    assert!(operator(&room, 2), "given on the loading screen");
    room.run("deop Alex");
    assert!(!operator(&room, 2));
}

// ── The client's answers ────────────────────────────────────────────────

/// The player turned to `yaw` where it stands.
fn turned(room: &Room, session: u64, yaw: f32) -> PlayerAuthInputPacket {
    let eyes = room.get::<Position>(session).unwrap().0.as_vec3();
    PlayerAuthInputPacket {
        position: Vec3 {
            x: eyes.x,
            y: eyes.y,
            z: eyes.z,
        },
        player_rotation: Vec2 { x: 0.0, y: yaw },
        ..Default::default()
    }
}

/// Whether the inputs of a client count, and whether its player can be hurt.
fn moves_and_is_hurt(room: &mut Room, session: u64) -> (bool, bool) {
    let yaw = |room: &Room| room.get::<Rotation>(session).unwrap().yaw;
    let health = |room: &Room| room.get::<Health>(session).unwrap().current;
    let before = (yaw(room), health(room));
    let packet = turned(room, session, before.0 + 30.0);
    room.say(session, packet);
    // It fails when nothing is hurt.
    let line = format!("damage {} 1 entity_attack", room.client(session).name);
    let _ = command(&mut room.server, Overworld, &line);
    room.turn();
    room.turn();
    (yaw(room) != before.0, health(room) < before.1)
}

/// How many view updates a client gets in five turns.
fn views(room: &mut Room, session: u64) -> usize {
    room.got(session);
    for _ in 0..5 {
        room.turn();
    }
    let view = |(_, packet): &(u64, McpePacketData)| {
        matches!(packet, McpePacketData::NetworkChunkPublisherUpdatePacket(_))
    };
    room.got(session).iter().filter(|got| view(got)).count()
}

/// The table of Q3 (`testdata/bds-travel-answers.jsonl`): the acknowledgement
/// frees the player, the end of the loading screen only lets it be hurt, and
/// without the acknowledgement the view comes every tick.
#[test]
fn only_the_acknowledgement_frees_a_player() {
    use Screen::{EndLoadingScreen as End, StartLoadingScreen as Start};
    for (says, frees, hurts) in [
        ("SE", false, true),
        ("A", true, true),
        ("SAE", true, true),
        ("S", false, false),
    ] {
        let mut room = Room::new();
        room.join(1, "Steve", HOME);
        room.client(1).answers = false;
        room.go(1, Nether);
        let screen = room.change(1).expect("told to follow").loading_screen_id;
        assert_eq!(screen, Some(0));
        for word in says.chars() {
            match word {
                'S' => room.say(1, loading_screen(Start, screen)),
                'E' => room.say(1, loading_screen(End, screen)),
                _ => room.say(1, acknowledgement()),
            }
        }
        for _ in 0..4 {
            room.turn();
        }
        assert_eq!(moves_and_is_hurt(&mut room, 1), (frees, hurts), "{says}");
        assert_eq!(views(&mut room, 1), if frees { 0 } else { 5 }, "{says}");
        // There is no limit, and it is never too late.
        room.say(1, acknowledgement());
        room.turn();
        assert!(moves_and_is_hurt(&mut room, 1).0, "{says}, then A");
        room.settle();
        assert_eq!(views(&mut room, 1), 0, "{says}, then A");
    }
}

/// The end of another loading screen answers nothing.
#[test]
fn a_client_cannot_answer_for_another_loading_screen() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.client(1).answers = false;
    room.go(1, Nether);
    for id in [None, Some(1), Some(u32::MAX)] {
        room.say(1, loading_screen(Screen::EndLoadingScreen, id));
    }
    room.turn();
    assert_eq!(moves_and_is_hurt(&mut room, 1), (false, false));
}

/// A second change needs no answer to the first, and one answer is enough for
/// both. The loading screens are numbered over the whole server.
#[test]
fn one_acknowledgement_is_enough_for_two_changes() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.join(2, "Alex", HOME);
    room.client(1).answers = false;
    room.go(1, Nether);
    room.go(2, Nether);
    room.go(1, TheEnd);
    let screens = [1, 2].map(|session| room.change(session).unwrap().loading_screen_id);
    assert_eq!(screens, [Some(2), Some(1)]);
    room.say(1, acknowledgement());
    room.settle();
    assert_eq!(moves_and_is_hurt(&mut room, 1), (true, true));
}

/// Answers nobody asked for do nothing, however many.
#[test]
fn answers_to_no_change_do_nothing() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    let before = own(&mut room, 1);
    room.got(1);
    for id in 0..1000 {
        room.say(1, acknowledgement());
        room.say(1, loading_screen(Screen::StartLoadingScreen, Some(id)));
        room.say(1, loading_screen(Screen::EndLoadingScreen, None));
    }
    for _ in 0..5 {
        room.turn();
    }
    let got = room.got(1);
    let told: Vec<_> = got.iter().filter_map(|(_, packet)| told(packet)).collect();
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(room.actor(1).dimension(), Overworld);
    assert_eq!(own(&mut room, 1), before);
    assert_eq!(moves_and_is_hurt(&mut room, 1), (true, true));
}

// ── Journeys that do not happen, and where they leave the player ────────

/// Who dies while the destination loads stays, dead, and goes nowhere later.
#[test]
fn a_death_ends_the_journey() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.run("execute as Steve in nether run tp @s 4 16 8");
    room.run("kill Steve");
    for _ in 0..20 {
        room.turn();
    }
    assert_eq!(room.actor(1).dimension(), Overworld);
    assert!(room.with(1, |world, player| world.get::<Dead>(player).is_some()));
    assert!(room.with(1, |world, player| world.get::<Departing>(player).is_none()));
    assert!(room.change(1).is_none());
}

/// Storage without a column, that in the Nether fails to say so or never does.
struct NoNether {
    hangs: bool,
}

#[async_trait::async_trait]
impl WorldProvider for NoNether {
    async fn load_column(&self, _: ChunkPos, dimension: i32) -> StorageResult<Option<ChunkColumn>> {
        if dimension != Nether.wire() {
            return Ok(None);
        }
        if self.hangs {
            std::future::pending::<()>().await;
        }
        Err(StorageError::Database("unreadable".into()))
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

/// A destination that cannot be read, or not in time, keeps the player where
/// it is: its client hears of nothing, and it may go somewhere else.
#[test]
fn a_player_stays_when_the_destination_does_not_load() {
    for hangs in [false, true] {
        let mut server = server();
        server
            .ecs
            .world_mut()
            .resource_mut::<ChunkManager>()
            .set_provider(Arc::new(NoNether { hangs }));
        let mut room = Room::of(server);
        room.join(1, "Steve", HOME);
        room.got(1);
        room.run("execute as Steve in nether run tp @s 4 16 8");
        room.until("the end of the wait", |room| {
            let player = room.actor(1).get(room.server.ecs.world()).unwrap();
            !player.contains::<Departing>()
        });
        assert_eq!(room.actor(1).dimension(), Overworld);
        let got = room.got(1);
        let told: Vec<_> = got.iter().filter_map(|(_, packet)| told(packet)).collect();
        assert!(told.is_empty(), "{told:?}");
        assert_eq!(moves_and_is_hurt(&mut room, 1), (true, true));
        room.go(1, TheEnd);
    }
}

/// One journey at a time, and none to where the server is not.
#[test]
fn a_journey_can_be_refused() {
    let mut room = Room::of(GameServer::with_config(ServerConfig {
        world: WorldConfig {
            the_end: Some(OtherDimensionConfig {
                enabled: false,
                ..Default::default()
            }),
            ..WorldConfig::void_spawn_platform(1)
        },
        ..Default::default()
    }));
    room.join(1, "Steve", HOME);
    let to = Arrival::At {
        feet: HOME,
        yaw: 0.0,
        pitch: 0.0,
    };
    let mut ask =
        |dimension, arrival| room.with(1, |world, player| begin(world, player, dimension, arrival));
    assert_eq!(ask(TheEnd, to), Err(Refusal::NotRun));
    assert_eq!(ask(Nether, Arrival::Respawn), Err(Refusal::Dead));
    assert_eq!(ask(Nether, to), Ok(()));
    assert_eq!(ask(Nether, to), Err(Refusal::OnTheWay));
    room.settle();
    assert_eq!(room.actor(1).dimension(), Nether);
}

/// Where a connection that ends during a journey leaves the player: the old
/// place while the destination loads, the new one on the loading screen, with
/// everything it has either way.
#[test]
fn who_disconnects_on_the_way_is_saved_on_one_side() {
    for changed in [false, true] {
        let mut room = Room::new();
        room.join(1, "Steve", HOME);
        room.run("give Steve diamond 5");
        room.client(1).answers = false;
        let there = DVec3::new(6.5, 16.0, 3.5);
        room.run("execute as Steve in nether run tp @s 6.5 16 3.5");
        if changed {
            room.until("the change", |room| room.actor(1).dimension() == Nether);
        }
        let record = room.with(1, |world, player| player_record(world, player));
        let (_, record) = record.expect("a player with a record");
        let (dimension, feet) = if changed { (1, there) } else { (0, HOME) };
        assert_eq!(record.dimension, dimension);
        let eyes = feet + DVec3::Y * PLAYER_EYE_HEIGHT;
        assert!(DVec3::from_array(record.position).distance(eyes) < 1e-9);
        let count = |record: &PlayerData| -> u32 {
            let stacks = record.inventory.iter();
            let diamonds = stacks.filter(|stack| stack.item_id == "minecraft:diamond");
            diamonds.map(|stack| u32::from(stack.count)).sum()
        };
        assert_eq!(count(&record), 5);

        room.server.despawn_player(1);
        for _ in 0..5 {
            room.turn();
        }
        assert_eq!(room.count("minecraft:diamond"), 0, "nothing stays behind");
        assert!(
            room.server
                .ecs
                .world()
                .resource::<OnlinePlayers>()
                .is_empty()
        );
    }
}

// ── Coming back ─────────────────────────────────────────────────────────

/// A player that dies in the Nether comes back at its spawn point, or the
/// world's, in the Overworld (Q10), and what it had lies where it died.
#[test]
fn a_death_in_the_nether_ends_in_the_overworld() {
    for point in [None, Some(glam::IVec3::new(8, 16, 8))] {
        let mut room = Room::new();
        room.join(1, "Steve", HOME);
        room.run("give Steve diamond 5");
        if let Some(point) = point {
            room.run(&format!(
                "spawnpoint Steve {} {} {}",
                point.x, point.y, point.z
            ));
        }
        room.go(1, Nether);
        room.settle();
        room.run("kill Steve");
        room.turn();
        assert_eq!(
            room.actor(1).dimension(),
            Nether,
            "it lies there until it asks"
        );
        room.got(1);

        room.say(
            1,
            PlayerActionPacket {
                action: EnumsPlayerActionType::Respawn,
                ..Default::default()
            },
        );
        room.until("the respawn", |room| {
            let player = room.actor(1).get(room.server.ecs.world()).unwrap();
            room.actor(1).dimension() == Overworld && !player.contains::<Dead>()
        });
        let change = room.change(1).expect("told to follow");
        assert_eq!(change.dimension_id.value, 0);
        assert_eq!((change.respawn, change.loading_screen_id), (false, None));
        let world_spawn = room.server.ecs.world().resource::<WorldSpawn>().0;
        let eyes = point.map_or(world_spawn, standing_in);
        if let Some(point) = point {
            let corner = Vec3 {
                x: point.x as f32,
                y: point.y as f32,
                z: point.z as f32,
            };
            assert_eq!(change.position, corner);
        }
        assert_eq!(room.get::<Position>(1).unwrap().0, eyes);
        let health: Health = room.get(1).unwrap();
        assert_eq!(health.current, health.max);
        room.settle();
        assert_eq!(moves_and_is_hurt(&mut room, 1), (true, true));
        let main: MainInventory = room.get(1).unwrap();
        assert!(main.0.slots().iter().all(ItemStack::is_empty));
        assert_eq!(room.count("minecraft:diamond"), 5);
    }
}

const ANCHOR: IVec3 = IVec3::new(7, 16, 8);

/// Respawn anchors of the Nether.
impl Room {
    /// The block at [`ANCHOR`] in the Nether.
    fn set_anchor(&mut self, block: &str) {
        self.run(&format!("execute in nether run setblock 7 16 8 {block}"));
    }

    fn charged(&mut self, charge: i32) {
        self.set_anchor(&format!(
            "respawn_anchor [\"respawn_anchor_charge\"={charge}]"
        ));
    }

    fn charge(&mut self) -> Option<i32> {
        let charge = |world: &mut World| charge_at(world, ANCHOR);
        within(self.server.ecs.world_mut(), Nether, charge).flatten()
    }

    /// The player goes to the Nether and clicks an anchor with `charge` there.
    fn use_anchor(&mut self, charge: i32) {
        self.go(1, Nether);
        self.settle();
        self.charged(charge);
        let used = self.with(1, |world, player| {
            respawn_anchor::used(world, player, ANCHOR)
        });
        assert_eq!(used, Some(true));
        assert!(self.get::<AnchorSpawn>(1).is_some());
    }

    /// The dead player asks to come back and does, in `dimension`. What it was
    /// sent.
    fn comes_back(&mut self, dimension: Dimension) -> Vec<McpePacketData> {
        self.turn();
        self.got(1);
        let action = EnumsPlayerActionType::Respawn;
        self.say(
            1,
            PlayerActionPacket {
                action,
                ..Default::default()
            },
        );
        self.until("the respawn", |room| room.get::<Dead>(1).is_none());
        assert_eq!(self.actor(1).dimension(), dimension);
        self.settle();
        self.got(1).into_iter().map(|(_, packet)| packet).collect()
    }
}

/// The dimensions a client was sent to.
fn changes(packets: &[McpePacketData]) -> Vec<i32> {
    let change = |packet: &McpePacketData| match packet {
        McpePacketData::ChangeDimensionPacket(change) => Some(change.dimension_id.value),
        _ => None,
    };
    packets.iter().filter_map(change).collect()
}

/// How often a client heard that its anchor is not there, and that it has no
/// spawn point any more.
fn lost(packets: &[McpePacketData]) -> (usize, usize) {
    let told = |packet: &&McpePacketData| {
        matches!(packet, McpePacketData::TextPacket(_))
            && format!("{packet:?}").contains("tile.respawn_anchor.notValid")
    };
    let cleared = |packet: &&McpePacketData| {
        matches!(packet, McpePacketData::SetSpawnPositionPacket(set)
            if set.dimensiontype.value == 3 && set.block_position.x == i32::MIN)
    };
    let packets = packets.iter();
    (
        packets.clone().filter(told).count(),
        packets.filter(cleared).count(),
    )
}

/// Who dies in the Overworld with a charged anchor in the Nether comes back
/// there (Q9), and the next death, with the anchor empty, ends in the Overworld
/// (Q10). Each time the client changes dimension once.
#[test]
fn a_nether_anchor_brings_back_who_dies_in_the_overworld() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.use_anchor(1);
    room.go(1, Overworld);
    room.settle();
    room.run("kill Steve");
    let packets = room.comes_back(Nether);
    assert_eq!((changes(&packets), lost(&packets)), (vec![1], (0, 0)));
    assert!(room.feet(1).distance(HOME) < 1e-5);
    assert_eq!(room.charge(), Some(0));

    room.run("kill Steve");
    let packets = room.comes_back(Overworld);
    assert_eq!((changes(&packets), lost(&packets)), (vec![0], (1, 1)));
    assert!(room.get::<PlayerSpawnPoint>(1).is_none());
    let world_spawn = room.server.ecs.world().resource::<WorldSpawn>().0;
    assert_eq!(room.get::<Position>(1).unwrap().0, world_spawn);

    // Told once.
    room.run("kill Steve");
    let packets = room.comes_back(Overworld);
    assert_eq!((changes(&packets), lost(&packets)), (vec![], (0, 0)));
}

/// An anchor that is gone is found out before anybody is sent to the Nether.
#[test]
fn nobody_is_sent_to_an_anchor_that_is_gone() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.use_anchor(4);
    room.set_anchor("air");
    room.go(1, Overworld);
    room.settle();
    room.run("kill Steve");
    let packets = room.comes_back(Overworld);
    assert_eq!((changes(&packets), lost(&packets)), (vec![], (1, 1)));
}

/// A bed of the Overworld is where its player comes back after a bed of the
/// Nether blew it up, and it takes the place of an anchor.
#[test]
fn an_overworld_bed_brings_back_who_dies_in_the_nether() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.use_anchor(1);
    room.set_anchor("air");
    room.go(1, Overworld);
    room.settle();
    let foot = IVec3::new(6, 16, 8);
    let click = |room: &mut Room| {
        let used = room.with(1, |world, player| sleep::used(world, player, foot));
        assert_eq!(used, Some(false), "it is a bed");
    };
    let bed = |room: &mut Room, dimension: Dimension| {
        for (x, head) in [(6, false), (7, true)] {
            room.run(&format!(
                "execute in {dimension} run setblock {x} 16 8 bed \
                 [\"direction\"=3,\"head_piece_bit\"={head}]"
            ));
        }
    };
    room.run("time set noon");
    bed(&mut room, Overworld);
    click(&mut room);
    let point = room.get::<PlayerSpawnPoint>(1).expect("the bed's point");
    assert_eq!(point.bed, Some(foot + IVec3::X));
    assert!(room.get::<AnchorSpawn>(1).is_none());

    room.go(1, Nether);
    room.settle();
    bed(&mut room, Nether);
    click(&mut room);
    assert!(room.get::<Dead>(1).is_some(), "the bed blew up");
    assert_eq!(room.get::<PlayerSpawnPoint>(1), Some(point));
    let packets = room.comes_back(Overworld);
    assert_eq!((changes(&packets), lost(&packets)), (vec![0], (0, 0)));
    assert_eq!(room.get::<Position>(1).unwrap().0, point.position);
}

/// The record keeps an anchor's point as what it is: after a rejoin the anchor
/// still brings its player back, and a player that leaves dead has paid for it.
#[test]
fn an_anchors_point_survives_a_rejoin() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.use_anchor(2);
    let point = room.get::<PlayerSpawnPoint>(1);
    let record = |room: &mut Room| {
        let (uuid, record) = room.with(1, |world, player| player_record(world, player).unwrap());
        let stored = serde_json::to_value(&record).unwrap();
        let record: PlayerData = serde_json::from_value(stored).unwrap();
        record.validate(uuid).expect("a valid record");
        record
    };
    let saved = record(&mut room);
    assert_eq!((saved.spawn_bed, saved.spawn_dimension), (None, 1));
    assert_eq!(saved.spawn_anchor, Some(ANCHOR.to_array()));
    let mut nowhere = saved.clone();
    nowhere.spawn_dimension = 7;
    let uuid = uuid::Uuid::parse_str(&saved.uuid).unwrap();
    assert!(nowhere.validate(uuid).is_err());

    // It leaves dead: one charge for the respawn it is saved as.
    room.run("kill Steve");
    room.turn();
    let unpaid = record(&mut room);
    assert_eq!(unpaid.dimension, 0, "an autosave gives nothing for nothing");
    for _ in 0..2 {
        room.with(1, record_of_leaver);
        assert_eq!(room.charge(), Some(1), "paid once");
    }
    let dead = record(&mut room);
    assert_eq!(dead.dimension, 1);
    assert_eq!(DVec3::from_array(dead.position), point.unwrap().position);

    let mut room = Room::new();
    let eyes = HOME + DVec3::Y * PLAYER_EYE_HEIGHT;
    room.join_in(1, "Steve", Nether, eyes, Some(saved.clone()));
    assert_eq!(room.get::<PlayerSpawnPoint>(1), point);
    room.charged(1);
    room.run("kill Steve");
    let packets = room.comes_back(Nether);
    assert_eq!((changes(&packets), lost(&packets)), (vec![], (0, 0)));
    assert_eq!(room.charge(), Some(0));

    // A record from before anchors has none.
    let mut old = serde_json::to_value(&saved).unwrap();
    for field in ["spawn_anchor", "spawn_dimension"] {
        old.as_object_mut().unwrap().remove(field);
    }
    let old: PlayerData = serde_json::from_value(old).unwrap();
    assert_eq!((old.spawn_anchor, old.spawn_dimension), (None, 0));
}

/// Who leaves dead while its anchor is not in memory is saved at the world spawn
/// and keeps the point: it did not pay, and may not find the anchor there. The
/// next death goes to the anchor, for a charge.
#[test]
fn leaving_dead_far_from_the_anchor_is_no_free_respawn() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.use_anchor(1);
    let point = room.get::<PlayerSpawnPoint>(1);
    room.go(1, Overworld);
    room.settle();
    within(room.server.ecs.world_mut(), Nether, |world| {
        world.resource_mut::<ChunkLoadConfig>().unload_grace_ticks = 1;
    });
    let loaded = |room: &Room| {
        worlds(room.server.ecs.world())
            .any(|world| Dimension::of(world) == Nether && chunk_loaded(world, ANCHOR))
    };
    room.until("the anchor's column unloads", |room| !loaded(room));
    room.run("kill Steve");
    room.turn();
    let left = room.with(1, record_of_leaver);
    let (_, saved) = left.expect("a player with a record");
    let spawn = room.server.ecs.world().resource::<WorldSpawn>().0;
    assert_eq!(saved.dimension, 0);
    assert_eq!(DVec3::from_array(saved.position), spawn);
    assert_eq!(saved.spawn_anchor, Some(ANCHOR.to_array()));

    let mut room = Room::new();
    room.join_in(1, "Steve", Overworld, spawn, Some(saved));
    assert_eq!(room.get::<PlayerSpawnPoint>(1), point);
    room.go(1, Nether);
    room.settle();
    room.charged(1);
    room.go(1, Overworld);
    room.settle();
    room.run("kill Steve");
    assert_eq!(changes(&room.comes_back(Nether)), [1]);
    assert_eq!(room.charge(), Some(0));
}

/// A server that stops takes the charge of who lies dead, before it writes the
/// chunks. With one charge for two, the second is saved at the world spawn.
#[test]
fn the_dead_pay_their_anchor_when_the_server_stops() {
    let mut room = Room::new();
    room.join(1, "Steve", HOME);
    room.join(2, "Alex", HOME);
    room.use_anchor(1);
    room.go(2, Nether);
    room.settle();
    let used = room.with(2, |world, player| {
        respawn_anchor::used(world, player, ANCHOR)
    });
    assert_eq!(used, Some(true));
    room.run("kill @a");
    room.turn();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(room.server.save_and_close_storage());
    assert_eq!(room.charge(), Some(0));
    let mut places = [1, 2].map(|session| {
        let record = room.with(session, |world, player| player_record(world, player));
        record.unwrap().1.dimension
    });
    places.sort_unstable();
    assert_eq!(places, [0, 1]);
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The last save covers the Nether, its players and its blocks, and the server
/// that starts from it puts the player back there.
#[test]
fn a_player_joins_again_in_the_nether_of_the_saved_world() {
    let name = format!("unastar-travel-{}", uuid::Uuid::new_v4());
    let dir = TempDir(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&dir.0).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let stored = || {
        let provider = LevelDBWorldProvider::open(dir.0.join("db")).expect("open leveldb");
        let mut server = server();
        let world = server.ecs.world_mut();
        world
            .resource_mut::<ChunkManager>()
            .set_provider(Arc::new(provider));
        let positions = PlayerDataStore::new(dir.0.join("players"));
        world.insert_resource(PlayerDataStoreResource(Arc::new(positions)));
        server
    };
    // The block in the Nether.
    let block = |room: &mut Room| {
        let block = |world: &mut World| block_at(world, (5, 16, 5));
        within(room.server.ecs.world_mut(), Nether, block).flatten()
    };

    let mut room = Room::of(stored());
    room.join(1, "Steve", HOME);
    room.join(2, "Alex", HOME);
    room.run("give Steve diamond 5");
    room.go(1, Nether);
    room.settle();
    room.run("execute in nether run setblock 5 16 5 diamond_ore");
    assert_eq!(block(&mut room), Some(*blocks::DIAMOND_ORE));
    let record = room.with(1, |world, player| player_record(world, player));
    let (uuid, record) = record.expect("a player with a record");
    let saved = runtime.block_on(room.server.save_and_close_storage());
    assert_eq!((saved.players_saved, saved.players_failed), (2, 0));
    assert_eq!(saved.chunks_failed, 0);
    assert!(saved.closed);
    drop(room);

    let config = UnastarConfig {
        world: WorldConfig::void_spawn_platform(1),
        spawn_rules: vec![SpawnRule {
            previous_position: true,
            ..SpawnRule::default()
        }],
        ..UnastarConfig::default()
    };
    // From the record, and without one from the last-position file.
    for saved in [Some(record), None] {
        let place = runtime.block_on(resolve_join_place(
            &config,
            Some(&uuid.to_string()),
            &jolyne::WorldTemplate::default(),
            &PlayerDataStore::new(dir.0.join("players")),
            saved.as_ref(),
            None,
            None,
        ));
        assert_eq!(place.dimension, Nether);
        let position = DVec3::new(
            f64::from(place.location.x),
            f64::from(place.location.y),
            f64::from(place.location.z),
        );
        let has = if saved.is_some() { 5 } else { 0 };
        let mut room = Room::of(stored());
        room.join_in(1, "Steve", place.dimension, position, saved);
        assert_eq!(room.actor(1).dimension(), Nether);
        assert!(room.feet(1).distance(HOME) < 1e-5);
        assert_eq!(room.count("minecraft:diamond"), has);
        assert_eq!(block(&mut room), Some(*blocks::DIAMOND_ORE));
        runtime.block_on(room.server.save_and_close_storage());
    }
}

/// Blocks that a full queue kept from a player stay in the dimension they are in: nothing
/// is told at their places in the one it goes to.
#[test]
fn blocks_it_was_not_told_of_stay_behind() {
    use bevy_ecs::system::RunSystemOnce;
    use jolyne::valentine::types::BlockPos;
    use jolyne::valentine::{ChunkRadiusUpdatedPacket, UpdateBlockPacket};

    use crate::entity::components::PlayerSession;
    use crate::world::ecs::ChunkViewers;
    let mut room = Room::new();
    room.join(1, "Walker", HOME);
    // Keeps the place loaded in the Nether.
    room.join(2, "Dweller", HOME);
    room.go(2, Nether);
    room.settle();
    let at = (HOME - DVec3::Y).floor().as_ivec3();
    let filler = || McpePacket::from(ChunkRadiusUpdatedPacket { chunk_radius: 1 });
    room.with(1, |world, player| {
        let session = world.get::<PlayerSession>(player).unwrap();
        while session.send(filler()) {}
        let block = UpdateBlockPacket {
            block_position: BlockPos {
                x: at.x,
                y: at.y,
                z: at.z,
            },
            ..Default::default()
        };
        assert!(!session.send(block.into()));
    });
    // Its queue has room for the journey, but not for what can wait.
    let crowd = 4_096;
    while room.client(1).rx.try_recv().is_ok() {}
    room.run(&format!(
        "execute as Walker in nether run tp @s {} {} {}",
        HOME.x, HOME.y, HOME.z
    ));
    for turn in 0.. {
        assert!(turn < 1_000, "it never left");
        room.with(1, |world, player| {
            let session = world.get::<PlayerSession>(player).unwrap();
            for _ in 0..crowd {
                assert!(session.send(filler()));
            }
        });
        room.turn();
        if room.actor(1).dimension() == Nether {
            break;
        }
    }
    room.got(1);
    // As soon as it sees the place there.
    room.with(1, |world, player| {
        let (x, z) = world_to_chunk_coords(at.x, at.z);
        let chunk = world.resource::<ChunkManager>().get_by_coords(x, z);
        let mut viewers = world.get_mut::<ChunkViewers>(chunk.unwrap()).unwrap();
        viewers.insert(player);
        world
            .run_system_once(crate::server::broadcast::send_owed_blocks)
            .unwrap();
    });
    let told = std::iter::from_fn(|| room.client(1).rx.try_recv().ok());
    let blocks = told.filter(|packet| {
        matches!(
            packet.data,
            McpePacketData::UpdateSubChunkBlocksPacket(_) | McpePacketData::UpdateBlockPacket(_)
        )
    });
    assert_eq!(blocks.count(), 0);
}
