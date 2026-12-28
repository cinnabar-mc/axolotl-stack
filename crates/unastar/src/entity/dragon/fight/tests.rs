//! Whole fights in the End of a server whose dimensions are platforms in the
//! void, on a floor of end stone the test lays, with real stops and starts over
//! one database. What is built is compared with BDS 1.26.51 block for block.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{McpePacket, McpePacketData, actor_data_i_ds as ids};
use serde_json::{Value as Json, json};
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use unastar_data::actor_components::body::ActorDamageCause;

use super::places::{self, Tower};
use super::*;
use crate::dimension::within;
use crate::entity::EntityRandom;
use crate::entity::components::{
    Experience, GameMode, Health, HeldSlot, ItemEntityStack, MainInventory, PlayerSession,
    Rotation, RuntimeEntityId,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::dragon::{Phase, crystal_destroyed};
use crate::entity::end_crystal::burst;
use crate::entity::mob::combat::{Hit, HurtTimer, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::XpOrb;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::capture_replay::then;
use crate::server::game::containers::command_set_container_slot;
use crate::server::game::world_stack;
use crate::server::{GameServer, ServerConfig};
use crate::storage::level::records::THE_END_KEY;
use crate::storage::level::{LevelFiles, LevelRecordStore};
use crate::storage::{LevelDBWorldProvider, WorldProvider};
use crate::world::WorldConfig;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{
    ChunkData, ChunkLoadConfig, ChunkManagerWorldExt, ChunkStateFlags, ChunkViewers,
};
use crate::world::level_data;
use crate::world::rules::Difficulty;

const SEED: i64 = 12345;
/// The highest block of the floor, as at the middle of BDS's island of this seed.
const FLOOR: i32 = 65;
const ORIGIN: IVec3 = IVec3::new(0, FLOOR + 1, 0);
/// Ticks in which the towers and then everything else is there.
const ARRIVAL: u32 = 12;
/// Ticks from a death to the open portal, with the tick that sees it.
const DEATH: u32 = 201;
/// Ticks of a whole respawn.
const RETURN: u32 = 604;
const CRYSTAL: &str = "minecraft:ender_crystal";

fn fixture(text: &str) -> Json {
    serde_json::from_str(text).unwrap()
}

fn blocks() -> Json {
    fixture(include_str!("../testdata/bds-1.26.51-end-blocks.json"))
}

struct End {
    server: GameServer,
    runtime: Runtime,
    /// Keeps the player's connection open.
    clients: Vec<mpsc::Receiver<McpePacket>>,
    orbs: HashSet<Entity>,
}

impl End {
    /// Start a server on the world in `dir`; the End is opened, and has its floor.
    fn open(dir: &Path) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let config = ServerConfig {
            world: WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        };
        let provider = Arc::new(LevelDBWorldProvider::open(dir.join("db")).unwrap());
        let new = level_data::new_world(&config);
        let level = runtime
            .block_on(level_data::open(
                LevelFiles::new(dir),
                provider.clone(),
                &new,
            ))
            .unwrap();
        let mut server = GameServer::with_config(config);
        let world = server.ecs.world_mut();
        level.apply(world).unwrap();
        *world.resource_mut::<Difficulty>() = Difficulty::Peaceful;
        world.resource_mut::<ChunkManager>().set_provider(provider);
        let mut end = Self {
            server,
            runtime,
            clients: Vec::new(),
            orbs: HashSet::new(),
        };
        end.world(|world| {
            world.insert_resource(DragonFight::new(SEED));
            world.insert_resource(EntityRandom::seeded(7));
            lay_floor(world);
        });
        end
    }

    fn world<R>(&mut self, f: impl FnOnce(&mut World) -> R) -> R {
        within(self.server.ecs.world_mut(), Dimension::TheEnd, f).expect("the End runs")
    }

    fn ticks(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.server.tick();
        }
    }

    /// A player appears in the End, out of the dragon's way.
    fn enter(&mut self) -> Entity {
        let session = self.clients.len() as u64 + 1;
        let (tx, rx) = mpsc::channel(1 << 16);
        self.clients.push(rx);
        let eyes = f64::from(FLOOR + 1) + crate::entity::PLAYER_EYE_HEIGHT;
        self.world(|world| {
            world
                .spawn((
                    Player,
                    Position(DVec3::new(70.5, eyes, 70.5)),
                    Rotation::default(),
                    GameMode::Creative,
                    MainInventory::default(),
                    HeldSlot(0),
                    Health::default(),
                    Experience::default(),
                    RuntimeEntityId(session as i64),
                    PlayerSession::new(session, format!("p{session}"), None, None, tx),
                ))
                .id()
        })
    }

    /// The first player sees every column of the arena.
    fn watch(&mut self) {
        self.world(|world| {
            let mut players = world.query_filtered::<Entity, With<Player>>();
            let player = players.single(world).unwrap();
            let mut columns = world.query::<&mut ChunkViewers>();
            for mut viewers in columns.iter_mut(world) {
                viewers.insert(player);
            }
        });
    }

    fn packets(&mut self) -> Vec<McpePacketData> {
        let client = &mut self.clients[0];
        std::iter::from_fn(|| client.try_recv().ok().map(|packet| packet.data)).collect()
    }

    /// Everything is there for the first player.
    fn arrive(&mut self) {
        self.enter();
        self.ticks(ARRIVAL);
        assert!(self.saved().spawned);
    }

    fn saved(&mut self) -> StoredEnd {
        self.world(|world| world.resource::<DragonFight>().saved().clone())
    }

    fn dragons(&mut self) -> Vec<Entity> {
        self.world(|world| {
            let mut dragons = world.query_filtered::<Entity, With<Dragon>>();
            dragons.iter(world).collect()
        })
    }

    fn crystals(&mut self) -> Vec<(Entity, DVec3)> {
        self.world(crystals::all)
    }

    /// The fight's one dragon.
    fn dragon(&mut self) -> Entity {
        let dragons = self.dragons();
        let [dragon] = dragons[..] else {
            panic!("{} dragons", dragons.len());
        };
        dragon
    }

    fn kill(&mut self, dragon: Entity) {
        let hit = Hit {
            damage: 1000.0,
            cause: ActorDamageCause::Override,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        self.world(|world| {
            hurt_mob(world, dragon, hit);
            assert!(world.get::<Dead>(dragon).is_some());
        });
    }

    /// The first dragon dies, and is gone.
    fn win(&mut self) {
        let dragon = self.dragon();
        self.kill(dragon);
        self.ticks(DEATH);
        assert!(self.saved().killed && self.dragons().is_empty());
    }

    /// The experience that appeared since the last call.
    fn paid(&mut self) -> u32 {
        let orbs: Vec<(Entity, u32)> = self.world(|world| {
            let mut orbs = world.query::<(Entity, &XpOrb)>();
            orbs.iter(world).map(|(orb, xp)| (orb, xp.value)).collect()
        });
        orbs.into_iter()
            .filter(|(orb, _)| self.orbs.insert(*orb))
            .map(|(_, value)| value)
            .sum()
    }

    /// Ticks, and the experience that appears in them, before it is collected.
    fn paid_in(&mut self, ticks: u32) -> u32 {
        (0..ticks)
            .map(|_| {
                self.ticks(1);
                self.paid()
            })
            .sum()
    }

    /// A crystal on `side` of the exit portal, as the item leaves one.
    fn place(&mut self, side: IVec3) -> Entity {
        let feet = (ORIGIN + side * 3 + IVec3::Y).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        self.world(|world| {
            let crystal = spawn_mob(world, CRYSTAL, feet, 0.0, SpawnCause::Spawned).unwrap();
            crystal_placed(world);
            crystal
        })
    }

    fn place_all(&mut self) -> Vec<Entity> {
        SIDES.map(|side| self.place(side)).to_vec()
    }

    /// The block at `pos`, written as the fixtures do.
    fn block(&mut self, pos: IVec3) -> (String, BTreeMap<String, String>) {
        self.world(|world| {
            let state = world.block_at(pos).expect("a loaded chunk");
            let entry = world.registry().get_by_runtime_id(state).unwrap();
            // The fixtures are of 1.26.51.
            let known = entry.data.properties.iter();
            let known = known.filter(|p| !then::shows_more(&entry.string_id, p.name));
            let states = known.map(|property| {
                let value = match entry.state_value(state, property.name).unwrap() {
                    StateValue::Byte(value) => value.to_string(),
                    StateValue::Int(value) => value.to_string(),
                    StateValue::Str(value) => value.to_owned(),
                };
                (property.name.to_owned(), value)
            });
            (entry.string_id.clone(), states.collect())
        })
    }

    /// Every cell of `cells` (x, y, z, block), moved by `by`, is as there. The
    /// fixture of the dimension measurements is `typed`: it writes a letter for the
    /// type before each value.
    fn assert_built(&mut self, cells: &Json, by: IVec3, typed: bool) {
        let cells = cells.as_array().unwrap();
        assert!(!cells.is_empty());
        for cell in cells {
            let at = |axis: usize| cell[axis].as_i64().unwrap() as i32;
            let pos = by + IVec3::new(at(0), at(1), at(2));
            let mut parts = cell[3].as_str().unwrap().split('|');
            let name = parts.next().unwrap().to_owned();
            let states = parts
                .filter_map(|part| part.split_once('='))
                .map(|(key, value)| (key.to_owned(), value[usize::from(typed)..].to_owned()))
                .collect();
            assert_eq!(self.block(pos), (name, states), "at {pos}");
        }
    }

    fn is(&mut self, pos: IVec3, name: &str) -> bool {
        self.block(pos).0 == name
    }

    fn portal_open(&mut self) -> bool {
        self.world(|world| exit_portal(world)).unwrap().1
    }

    /// Stop the server: everything is saved, and the database closed.
    fn stop(mut self) {
        let shutdown = self.runtime.block_on(self.server.save_and_close_storage());
        assert!(shutdown.is_clean(), "{shutdown:?}");
    }
}

/// The last of some rows, and the others.
fn split((last, rest): (&(u32, Json), &[(u32, Json)])) -> ((u32, Json), Vec<(u32, Json)>) {
    (last.clone(), rest.to_vec())
}

const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// The columns of the arena, with a floor two blocks thick where none was saved.
fn lay_floor(world: &mut World) {
    let end_stone = world
        .registry()
        .default_state_id_by_name("minecraft:end_stone")
        .unwrap();
    for (x, z) in columns(ARENA) {
        let chunk = world.get_or_create_chunk(x, z).unwrap();
        if !world.get::<ChunkStateFlags>(chunk).unwrap().is_dirty() {
            // It came from the database.
            continue;
        }
        let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
        for cell in 0..16 * 16u32 {
            let (lx, lz) = ((cell & 15) as u8, (cell >> 4) as u8);
            for y in FLOOR - 1..=FLOOR {
                data.inner.set_block(lx, y as i16, lz, end_stone);
            }
        }
        world
            .get_mut::<ChunkStateFlags>(chunk)
            .unwrap()
            .mark_dirty();
    }
}

/// Change the fight's record in the database of a stopped server.
fn rewrite(dir: &Path, change: impl FnOnce(&mut StoredEnd)) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let provider = LevelDBWorldProvider::open(dir.join("db")).unwrap();
        let records = provider.load_level_records().await.unwrap();
        let (_, bytes) = records
            .into_iter()
            .find(|(key, _)| key == THE_END_KEY)
            .expect("a saved fight");
        let mut end = StoredEnd::decode(&bytes).unwrap();
        change(&mut end);
        let puts = vec![(THE_END_KEY.to_vec(), end.encode())];
        provider.save_level_records(puts, Vec::new()).await.unwrap();
        provider.close().await.unwrap();
    });
}

/// The first player finds the dragon, a crystal on each tower and the closed
/// portal, built as BDS builds them; a second one changes nothing, and an End
/// nobody entered has none of it.
#[test]
fn the_first_arrival_finds_one_dragon_ten_crystals_and_a_closed_portal() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.ticks(5);
    assert!(!end.saved().spawned && end.dragons().is_empty());

    end.arrive();
    let dragon = end.dragon();
    let saved = end.saved();
    let id = end.world(|world| world.get::<MobUniqueId>(dragon).unwrap().0);
    assert_eq!((saved.dragon, saved.killed), (id, false));
    assert_eq!(saved.exit_portal, Some(ORIGIN.to_array()));
    let feet = end.world(|world| world.get::<Position>(dragon).unwrap().0);
    assert!(feet.distance(places::DRAGON) < 10.0, "{feet}");
    assert!(!end.portal_open());

    let measured = blocks();
    end.assert_built(&measured["closed"], IVec3::ZERO, false);
    let towers = places::towers(SEED);
    let low = towers.into_iter().find(|tower| tower.rank == 1).unwrap();
    end.assert_built(&measured["tower"], low.at(low.top()), false);
    let places: Vec<DVec3> = end.crystals().into_iter().map(|(_, at)| at).collect();
    assert_eq!(places.len(), towers.len());
    for tower in towers {
        assert!(places.contains(&tower.crystal()), "{tower:?}");
        assert!(end.is(tower.at(0), "minecraft:obsidian"), "{tower:?}");
    }

    end.enter();
    end.ticks(40);
    assert_eq!(end.dragon(), dragon);
    assert_eq!(end.crystals().len(), 10);
}

/// `/mobevent minecraft:ender_dragon_event false` keeps the fight away;
/// `doMobSpawning` off only the crystals, as on BDS.
#[test]
fn a_switched_off_dragon_does_not_come_and_without_mob_spawning_no_crystals_do() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    let world = end.server.ecs.world_mut();
    world.get_resource_or_init::<MobEvents>().ender_dragon = false;
    end.enter();
    end.ticks(ARRIVAL);
    assert!(!end.saved().spawned && end.dragons().is_empty());

    let world = end.server.ecs.world_mut();
    world.resource_mut::<MobEvents>().ender_dragon = true;
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    end.ticks(ARRIVAL);
    end.dragon();
    assert!(end.crystals().is_empty());
}

/// A death opens the portal and the next gateway, as BDS does; the first one pays
/// 12,000 and leaves the egg, a later one 500 and none.
#[test]
fn deaths_open_the_portal_and_gateways_and_leave_one_egg() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    let dragon = end.dragon();
    end.kill(dragon);
    assert_eq!(end.paid_in(DEATH), FIRST_EXPERIENCE);
    let saved = end.saved();
    assert!(saved.killed && saved.killed_before && !saved.respawning);
    assert_eq!(saved.gateways, places::gateways(SEED)[..19]);
    let open = fixture(include_str!(
        "../../../../tests/fixtures/bds_1_26_51_end_fight.json"
    ));
    end.assert_built(&open["exit_portal"], IVec3::ZERO, true);
    end.assert_built(&blocks()["gateway"], IVec3::ZERO, false);

    // Somebody takes the egg.
    let egg = ORIGIN + IVec3::Y * 4;
    assert!(end.is(egg, "minecraft:dragon_egg"));
    end.world(|world| set_block(world, egg, *AIR, false));

    end.place_all();
    assert!(end.saved().respawning && !end.portal_open());
    end.ticks(RETURN);
    let dragon = end.dragon();
    assert!(!end.saved().killed && end.saved().killed_before);
    end.paid();
    end.kill(dragon);
    assert_eq!(end.paid_in(DEATH), LATER_EXPERIENCE);
    assert!(end.portal_open());
    assert!(end.is(egg, "minecraft:air"), "no second egg");
    let second = places::gateway(places::gateways(SEED)[18]);
    assert!(end.is(second, "minecraft:end_gateway"));
    assert_eq!(end.saved().gateways.len(), 18);
}

/// A dragon of a command or an egg is nothing to the fight.
#[test]
fn another_dragons_death_opens_nothing() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    let ours = end.dragon();
    let other = end.world(|world| {
        let name = ActorType::EnderDragon.name();
        let feet = DVec3::new(20.5, 90.0, 20.5);
        spawn_mob(world, name, feet, 0.0, SpawnCause::Spawned).unwrap()
    });
    // It does nothing in the tick it appears in, not even die.
    end.ticks(1);
    end.kill(other);
    assert_eq!(end.paid_in(DEATH), LATER_EXPERIENCE);
    assert_eq!(end.dragon(), ours);
    let saved = end.saved();
    assert!(!saved.killed && !end.portal_open());
    assert_eq!(saved.gateways.len(), places::GATEWAYS);
}

/// Four crystals bring the dragon back; not three, nor four while the last dragon
/// still fades. A destroyed one ends it, however often somebody tries.
#[test]
fn four_crystals_bring_the_dragon_back_unless_one_is_destroyed() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    let dragon = end.dragon();
    end.kill(dragon);
    end.ticks(100);
    let early = end.place_all();
    assert!(!end.saved().respawning, "the dragon still fades");
    end.ticks(DEATH);
    assert!(end.saved().killed && end.portal_open());
    end.world(|world| {
        world.despawn(early[0]);
        crystal_placed(world);
    });
    assert!(!end.saved().respawning, "three are not enough");

    for _ in 0..20 {
        let last = end.place(IVec3::X);
        assert!(end.saved().respawning && !end.portal_open());
        end.ticks(1);
        // One more does not start another.
        end.world(crystal_placed);
        end.world(|world| {
            crystal_destroyed(world, last);
            world.despawn(last);
        });
        assert!(!end.saved().respawning && end.portal_open());
        end.ticks(1);
    }

    // The crystals of the towers are gone, as after a fight.
    for (crystal, _) in end.crystals() {
        if !early.contains(&crystal) {
            end.world(|world| world.despawn(crystal));
        }
    }
    end.place(IVec3::X);
    let gateway = places::gateway(places::gateways(SEED)[19]);
    end.ticks(RETURN);
    end.dragon();
    let saved = end.saved();
    assert!(!saved.killed && !saved.respawning && !end.portal_open());
    let crystals = end.crystals();
    assert_eq!(crystals.len(), 10, "on the towers, and none on the portal");
    let towers = places::towers(SEED).map(Tower::crystal);
    assert!(crystals.iter().all(|(_, at)| towers.contains(at)));
    assert!(end.is(gateway, "minecraft:end_gateway"));
}

/// The respawn shows what BDS's did, tick by tick: where the crystals point, when
/// the dragon is heard, the tower that goes off and the crystals at the end.
#[test]
fn a_respawn_shows_what_the_recorded_one_does() {
    let native = fixture(include_str!("../testdata/bds-1.26.51-end-respawn.json"));
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    end.win();
    // As in the recording, no tower has one left.
    for (crystal, _) in end.crystals() {
        end.world(|world| world.despawn(crystal));
    }
    end.watch();
    let four = end.place_all();
    end.packets();
    let beam = |end: &mut End, crystal: Entity| -> Option<Json> {
        end.world(|world| {
            let metadata = world.get::<EntityMetadata>(crystal)?;
            match metadata.get(ids::BLOCK_TARGET)? {
                DataItemEntryPayload::DataItemPosPayload(at) => {
                    Some(json!([at.value.x, at.value.y, at.value.z]))
                }
                other => panic!("{other:?}"),
            }
        })
    };
    let mut beams = vec![(0, beam(&mut end, four[0]).unwrap())];
    let (mut growls, mut explosions) = (Vec::new(), Vec::new());
    for tick in 1..RETURN {
        end.ticks(1);
        if let Some(target) = beam(&mut end, four[0])
            && beams.last().unwrap().1 != target
        {
            beams.push((tick, target));
        }
        for packet in end.packets() {
            match packet {
                McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "mad" => {
                    growls.push(tick);
                }
                McpePacketData::LevelEventPacket(event) if event.event_id == 2025 => {
                    let at = [event.position.x, event.position.y, event.position.z];
                    explosions.push((tick, json!([at.map(f64::from), event.data])));
                }
                _ => {}
            }
        }
    }

    let measured = |what: &str| -> Vec<(u32, Json)> {
        let rows = native[what].as_array().unwrap().iter();
        let row = |row: &Json| (row[0].as_u64().unwrap() as u32, row[1].clone());
        rows.map(row).collect()
    };
    // The last beams of the recording are the ones the towers' crystals put out.
    let (last, native_beams) = measured("beams").split_last().map(split).unwrap();
    assert_eq!(last, (RETURN - 1, json!([0, 0, 0])));
    assert_eq!(beams, native_beams);
    let native_growls: Vec<u32> = serde_json::from_value(native["growls"].clone()).unwrap();
    let before = native_growls.iter().filter(|&&tick| tick < RETURN);
    assert!(growls.iter().eq(before), "{growls:?}");
    let mut native_explosions: Vec<(u32, Json)> = native["explosions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row[0].as_u64().unwrap() as u32, json!([row[1], row[2]])))
        .collect();
    let order = |row: &(u32, Json)| (row.0, row.1.to_string());
    native_explosions.sort_by_key(order);
    explosions.sort_by_key(order);
    assert_eq!(explosions.len(), native_explosions.len());
    for (ours, theirs) in explosions.iter().zip(&native_explosions) {
        assert_eq!(ours.1, theirs.1);
        // BDS sends the event at the start of its tick, the rest at the end.
        assert!(
            (theirs.0..=theirs.0 + 1).contains(&ours.0),
            "{ours:?}, {theirs:?}"
        );
    }

    end.dragon();
    for (crystal, _) in end.crystals() {
        assert_eq!(beam(&mut end, crystal), Some(json!([0, 0, 0])));
    }
}

/// A crystal of a tower that goes off takes from the dragon what it did on BDS, by
/// how far off it is, what of it the tower hides, and through the quarter that
/// counts. One of the nine is not compared: that crystal stood inside the dragon's
/// box, and took about 20 where ours takes 11.
#[test]
fn a_lost_crystal_hurts_the_dragon_as_on_bds() {
    const INSIDE: usize = 3;
    let native = fixture(include_str!("../testdata/bds-1.26.51-crystal-loss.json"));
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    let dragon = end.dragon();
    let point =
        |at: &Json| DVec3::from_array([0usize, 1, 2].map(|axis| at[axis].as_f64().unwrap()));
    let rows = native["losses"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    for (index, row) in rows.iter().enumerate() {
        let (place, feet) = (point(&row["crystal"]), point(&row["feet"]));
        let standing = end.crystals().into_iter();
        let mut standing = standing.filter(|(_, at)| at.distance(place) < 0.1);
        let (crystal, _) = standing.next().expect("the crystal of its tower");
        let lost = end.world(|world| {
            world
                .entity_mut(dragon)
                .remove::<HurtTimer>()
                .insert(Position(feet));
            world.get_mut::<Health>(dragon).unwrap().current = 150.0;
            let hit = Hit {
                damage: 1.0,
                cause: ActorDamageCause::EntityAttack,
                attacker: None,
                by_player: false,
                knockback_from: None,
                knockback_power: KnockbackPower::DEFAULT,
            };
            burst(world, crystal, &hit);
            assert!(world.get_entity(crystal).is_err());
            f64::from(150.0 - world.get::<Health>(dragon).unwrap().current)
        });
        if index == INSIDE {
            continue;
        }
        let (least, most) = match &row["lost"] {
            Json::Null => (0.0, 0.0),
            lost => (lost[0].as_f64().unwrap(), lost[1].as_f64().unwrap()),
        };
        let fits = lost >= least - 1.0e-3 && lost <= most + 1.0e-3;
        assert!(fits, "{lost} for {row}");
    }
}

/// In the End a crystal lights the air it stands in, as on BDS.
#[test]
fn a_crystal_sets_fire_to_the_air_around_it() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    let cell = ORIGIN + IVec3::new(3, 1, 0);
    assert!(end.is(cell, "minecraft:air"));
    end.place(IVec3::X);
    end.ticks(1);
    assert!(end.is(cell, "minecraft:fire"));
}

/// A stop and a start leave one dragon, the same, with its health; one that was
/// dying dies on, and pays only what it had not paid.
#[test]
fn a_dragon_survives_a_stop_and_so_does_its_death() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    let dragon = end.dragon();
    end.world(|world| world.get_mut::<Health>(dragon).unwrap().current = 55.0);
    let id = end.saved().dragon;
    end.stop();

    let mut end = End::open(dir.path());
    end.enter();
    end.ticks(3);
    let dragon = end.dragon();
    assert_eq!((end.saved().dragon, end.saved().version), (id, 1));
    assert_eq!(end.crystals().len(), 10);
    let health = end.world(|world| world.get::<Health>(dragon).unwrap().current);
    assert!((55.0..=57.0).contains(&health), "{health}");
    end.kill(dragon);
    let before = end.paid_in(172);
    assert_eq!(before, FIRST_EXPERIENCE / 100 * 8 * 4, "155, 160, 165, 170");
    end.stop();

    let mut end = End::open(dir.path());
    end.enter();
    end.ticks(1);
    let dragon = end.dragon();
    let phase = end.world(|world| world.get::<Dragon>(dragon).unwrap().phase());
    assert!(matches!(phase, Phase::Fading(171..=173)), "{phase:?}");
    assert!(!end.saved().killed && !end.portal_open());
    // What it had paid came back with its chunk; nothing is lost or paid again.
    assert_eq!(end.paid() + end.paid_in(40), FIRST_EXPERIENCE);
    assert!(end.dragons().is_empty() && end.portal_open());
    assert!(end.is(ORIGIN + IVec3::Y * 4, "minecraft:dragon_egg"));
    end.stop();

    let mut end = End::open(dir.path());
    end.enter();
    end.ticks(50);
    assert!(end.dragons().is_empty() && end.portal_open());
    assert_eq!(end.saved().gateways.len(), 19);
}

/// Whichever step it is in, a crystal that is hit ends a respawn and opens the portal,
/// and for as long as nobody is in the End it stands still, as BDS's did while a ticking
/// area kept the arena loaded.
#[test]
fn a_respawn_ends_and_waits_as_on_bds() {
    let native = fixture(include_str!("../testdata/bds-1.26.71-respawn.json"));
    let runs = native["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 5);
    let seen = |run: &Json, what: &str, value: Json| -> Option<u32> {
        let rows = run["seen"].as_array().unwrap();
        let row = rows
            .iter()
            .find(|row| row[1] == what && row.get(2) == Some(&value));
        row.map(|row| row[0].as_u64().unwrap() as u32)
    };
    for run in runs {
        let dir = TempDir::new().unwrap();
        let mut end = End::open(dir.path());
        let player = end.enter();
        end.ticks(ARRIVAL);
        end.win();
        let four = end.place_all();
        assert!(!end.portal_open());
        if let Some(hit) = run["hit"].as_u64() {
            end.ticks(hit as u32);
            assert!(end.saved().respawning && !end.portal_open(), "{run}");
            let blow = Hit {
                damage: 1.0,
                cause: ActorDamageCause::EntityAttack,
                attacker: None,
                by_player: false,
                knockback_from: None,
                knockback_power: KnockbackPower::DEFAULT,
            };
            end.world(|world| hurt_mob(world, four[0], blow));
            end.ticks(1);
            let opens = seen(run, "portal", json!("end_portal")).unwrap();
            assert_eq!(opens, hit as u32 + 1);
            assert!(end.portal_open(), "{run}");
            end.ticks(RETURN);
            assert!(end.dragons().is_empty() && !end.saved().respawning);
            assert_eq!(seen(run, "dragons", json!(1)), None);
            continue;
        }
        let mut gone = 0;
        if let Some(away) = run["away"].as_array() {
            let [leaves, returns] = [0, 1].map(|end| away[end].as_u64().unwrap() as u32);
            end.ticks(leaves);
            end.world(|world| {
                world.resource_mut::<ChunkLoadConfig>().unload_grace_ticks = u32::MAX;
                world.despawn(player);
            });
            end.ticks(returns - leaves);
            assert!(end.dragons().is_empty() && end.saved().respawning);
            end.enter();
            gone = returns;
        }
        let comes = seen(run, "dragons", json!(1)).unwrap();
        let came = (gone + 1..comes + 20).find(|_| {
            end.ticks(1);
            !end.dragons().is_empty()
        });
        let late = i64::from(came.expect("a dragon")) - i64::from(comes);
        assert!((0..=2).contains(&late), "{late} ticks late for {run}");
    }
}

/// A respawn that ran when the server stopped starts over while its crystals
/// stand, else the portal opens.
#[test]
fn a_respawn_starts_over_after_a_stop() {
    for standing in [true, false] {
        let dir = TempDir::new().unwrap();
        let mut end = End::open(dir.path());
        end.arrive();
        end.win();
        let four = end.place_all();
        end.ticks(150);
        if !standing {
            // Gone without a word, as a crash can leave it.
            end.world(|world| world.despawn(four[0]));
        }
        end.stop();

        let mut end = End::open(dir.path());
        end.enter();
        end.ticks(5);
        assert_eq!(end.saved().respawning, standing);
        assert_eq!(end.portal_open(), !standing);
        end.ticks(RETURN);
        assert_eq!(end.dragons().len(), usize::from(standing));
        assert_eq!(end.saved().killed, !standing);
        assert_eq!(end.portal_open(), !standing);
    }
}

/// A crash can leave a record from before the death beside chunks from after it:
/// the open portal counts. No dragon, no second egg and no second gateway.
#[test]
fn an_open_portal_ends_a_fight_the_record_has_running() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    end.arrive();
    end.win();
    let egg = ORIGIN + IVec3::Y * 4;
    end.world(|world| set_block(world, egg, *AIR, false));
    end.stop();
    rewrite(dir.path(), |end| {
        end.killed = false;
        end.killed_before = false;
        end.gateways = places::gateways(SEED).to_vec();
    });

    let mut end = End::open(dir.path());
    end.enter();
    end.ticks(MISSING_TICKS + 20);
    let saved = end.saved();
    assert!(saved.killed && saved.killed_before);
    assert_eq!(saved.gateways.len(), 19);
    assert!(end.dragons().is_empty() && end.portal_open());
    assert!(end.is(egg, "minecraft:air"));
}

/// Or a record from after the death beside chunks from before it: what the death
/// left is built again, and the dragon in the chunks goes. The egg comes with it
/// only if the chunks had no part of the death.
#[test]
fn a_won_fight_whose_chunks_are_older_gets_its_portal_and_egg() {
    for (dragon_saved, egg) in [(true, true), (false, false)] {
        let dir = TempDir::new().unwrap();
        let mut end = End::open(dir.path());
        end.arrive();
        if !dragon_saved {
            let dragon = end.dragon();
            end.world(|world| world.despawn(dragon));
        }
        end.stop();
        rewrite(dir.path(), |end| {
            end.killed = true;
            end.killed_before = true;
            end.gateways.pop();
        });

        let mut end = End::open(dir.path());
        end.enter();
        end.ticks(20);
        assert!(end.saved().killed && end.portal_open());
        assert!(end.dragons().is_empty());
        assert_eq!(end.is(ORIGIN + IVec3::Y * 4, "minecraft:dragon_egg"), egg);
        let first = places::gateway(places::gateways(SEED)[19]);
        assert!(end.is(first, "minecraft:end_gateway"));
        assert_eq!(end.saved().gateways.len(), 19);
    }
}

/// A crash before the End's first record is written leaves one from before the
/// arrival beside what was built and saved since: the same portal and dragon go on,
/// or the fight is won, without a second egg.
#[test]
fn a_record_from_before_the_arrival_takes_over_what_is_built() {
    for won in [false, true] {
        let dir = TempDir::new().unwrap();
        let mut end = End::open(dir.path());
        end.arrive();
        let id = end.saved().dragon;
        let egg = ORIGIN + IVec3::Y * 4;
        if won {
            end.win();
            end.world(|world| set_block(world, egg, *AIR, false));
        }
        end.stop();
        rewrite(dir.path(), |end| {
            *end = StoredEnd {
                gateways: places::gateways(SEED).to_vec(),
                ..StoredEnd::default()
            };
        });

        let mut end = End::open(dir.path());
        end.enter();
        end.ticks(MISSING_TICKS + 20);
        let saved = end.saved();
        assert!(saved.spawned);
        assert_eq!(saved.exit_portal, Some(ORIGIN.to_array()));
        assert_eq!((saved.killed, saved.killed_before), (won, won));
        assert_eq!(saved.gateways.len(), places::GATEWAYS - usize::from(won));
        assert_eq!(end.portal_open(), won);
        assert!(end.is(egg, "minecraft:air"), "no portal on the portal");
        assert_eq!(end.crystals().len(), 10);
        if won {
            assert!(end.dragons().is_empty());
        } else {
            let dragon = end.dragon();
            let named = end.world(|world| world.get::<MobUniqueId>(dragon).unwrap().0);
            assert_eq!((named, saved.dragon), (id, id));
        }
    }
}

/// A crash can also leave a record from before a respawn, or even from before the
/// death it followed, beside the dragon that came: it is the fight's, and its death
/// opens the second gateway for 500 experience.
#[test]
fn a_respawned_dragon_the_record_does_not_know_is_the_fights() {
    for death_known in [true, false] {
        let dir = TempDir::new().unwrap();
        let mut end = End::open(dir.path());
        end.arrive();
        let first = end.saved().dragon;
        end.win();
        end.place_all();
        end.ticks(RETURN);
        let id = end.saved().dragon;
        assert_ne!(first, id);
        // The orbs of the first dragon that the blasts of the crystals left.
        let left = end.paid();
        end.stop();
        rewrite(dir.path(), |end| {
            end.dragon = first;
            end.killed = death_known;
            end.killed_before = death_known;
            if !death_known {
                end.gateways = places::gateways(SEED).to_vec();
            }
        });

        let mut end = End::open(dir.path());
        end.enter();
        end.ticks(20);
        let dragon = end.dragon();
        let saved = end.saved();
        assert_eq!(saved.dragon, id);
        assert!(!saved.killed && saved.killed_before && !end.portal_open());
        assert_eq!(saved.gateways.len(), 19);
        // The orbs were saved, and are back.
        end.kill(dragon);
        let paid = end.paid() + end.paid_in(DEATH);
        assert_eq!(paid, left + LATER_EXPERIENCE);
        assert!(end.portal_open() && end.dragons().is_empty());
        assert_eq!(end.saved().gateways.len(), 18);
    }
}

/// What stands in the way of the portal or of a tower that comes back goes, but
/// what it holds falls as items.
#[test]
fn a_chest_in_the_way_spills_what_it_holds() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    let tower = places::towers(SEED)[0];
    let chests = [ORIGIN + IVec3::X, tower.at(tower.top() + 5)];
    end.world(|world| {
        let registry = world.registry();
        let chest = registry.default_state_id_by_name("minecraft:chest");
        let chest = chest.unwrap();
        for at in chests {
            set_block(world, at, chest, false);
            let diamonds = world_stack(world, "minecraft:diamond", 5).unwrap();
            assert!(command_set_container_slot(world, at, 3, diamonds));
        }
    });
    let diamonds = |end: &mut End| -> u32 {
        end.world(|world| {
            let mut items = world.query::<&ItemEntityStack>();
            items
                .iter(world)
                .filter(|stack| stack.0.item_id() == "minecraft:diamond")
                .map(|stack| u32::from(stack.0.count))
                .sum()
        })
    };
    end.arrive();
    assert!(end.is(chests[0], "minecraft:air"));
    assert_eq!(diamonds(&mut end), 5);
    assert!(end.is(chests[1], "minecraft:chest"));
    end.world(|world| build::clear_around(world, tower, 10));
    assert!(end.is(chests[1], "minecraft:air"));
    assert_eq!(diamonds(&mut end), 10);
}

/// A dragon that is lost comes back after a minute under its id, and one that
/// followed somebody out is in the middle again once nobody is there.
#[test]
fn a_lost_dragon_is_replaced_and_a_far_one_brought_back() {
    let dir = TempDir::new().unwrap();
    let mut end = End::open(dir.path());
    let player = end.enter();
    end.ticks(ARRIVAL);
    let (dragon, id) = (end.dragon(), end.saved().dragon);
    end.world(|world| world.despawn(dragon));
    end.ticks(MISSING_TICKS - 5);
    assert!(end.dragons().is_empty());
    end.ticks(10);
    let dragon = end.dragon();
    let named = end.world(|world| world.get::<MobUniqueId>(dragon).unwrap().0);
    assert_eq!((named, end.saved().dragon), (id, id));

    end.world(|world| {
        world
            .entity_mut(dragon)
            .insert(Position(DVec3::new(100.0, 90.0, 0.0)));
        world.despawn(player);
    });
    end.ticks(2);
    let feet = end.world(|world| world.get::<Position>(dragon).unwrap().0);
    assert!(feet.distance(places::DRAGON) < 5.0, "{feet}");
}
