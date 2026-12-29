use std::path::{Path, PathBuf};
use std::sync::Arc;

use jolyne::valentine::actor_flags;

use bevy_ecs::prelude::*;
use glam::DVec3;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::save::list;
use super::*;
use crate::entity::EntityRandom;
use crate::entity::components::{Health, Position, Rotation};
use crate::entity::definition::DefinitionState;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::state::{BreedCooldown, InLove, Persistent};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::server::game::{GameServer, ServerConfig};
use crate::storage::LevelDBWorldProvider;
use crate::world::ChunkManager;
use crate::world::ecs::{ChunkLoadConfig, ChunkManagerWorldExt};

/// Feet position in the middle of chunk (0, 0), on the void world's
/// stone platform (top at y = 16).
const COW_FEET: DVec3 = DVec3::new(8.5, 16.0, 8.5);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("unastar-mob-persistence-{}", uuid::Uuid::new_v4())))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A server whose world is stored by the LevelDB provider in `dir`.
fn stored_server(dir: &Path) -> GameServer {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    world.insert_resource(EntityRandom::seeded(7));
    let provider = LevelDBWorldProvider::open(dir).expect("open leveldb");
    world
        .resource_mut::<ChunkManager>()
        .set_provider(Arc::new(provider));
    server
}

fn is_baby(world: &World, mob: Entity) -> bool {
    world
        .get::<ActorFlags>(mob)
        .unwrap()
        .get(actor_flags::BABY)
        .unwrap()
}

/// Spawn cows until the spawn event picks the given age.
fn spawn_cow(world: &mut World, baby: bool) -> Entity {
    for _ in 0..200 {
        let cow = spawn_mob(world, "minecraft:cow", COW_FEET, 0.0, SpawnCause::Spawned).unwrap();
        if is_baby(world, cow) == baby {
            return cow;
        }
        world.despawn(cow);
    }
    panic!("no cow of the requested age in 200 spawns");
}

fn cows(world: &mut World) -> Vec<Entity> {
    let mut query = world.query_filtered::<Entity, With<MobKind>>();
    query.iter(world).collect()
}

/// Everything persistence must carry, comparable across worlds.
#[derive(Debug, PartialEq)]
struct Saved {
    identifier: String,
    position: DVec3,
    yaw: f32,
    health: (f32, f32),
    baby: bool,
    groups: Vec<(String, bool)>,
    properties: Vec<(String, String)>,
    persistent: bool,
    tags: Vec<String>,
    growth: Option<BabyAge>,
    love: Option<u64>,
    cooldown: Option<u64>,
}

fn saved(world: &World, mob: Entity) -> Saved {
    let health = world.get::<Health>(mob).unwrap();
    Saved {
        identifier: world.get::<MobKind>(mob).unwrap().0.identifier.to_string(),
        position: world.get::<Position>(mob).unwrap().0,
        yaw: world.get::<Rotation>(mob).unwrap().yaw,
        health: (health.current, health.max),
        baby: is_baby(world, mob),
        groups: world
            .get::<DefinitionState>(mob)
            .unwrap()
            .group_history()
            .map(|(group, added)| (group.to_owned(), added))
            .collect(),
        properties: world
            .get::<ActorProperties>(mob)
            .unwrap()
            .named_values()
            .map(|(name, value)| (name.to_owned(), format!("{value:?}")))
            .collect(),
        persistent: world.get::<Persistent>(mob).is_some(),
        tags: world
            .get::<crate::entity::components::Tags>(mob)
            .map(|tags| tags.0.clone())
            .unwrap_or_default(),
        growth: world.get::<BabyAge>(mob).copied(),
        love: world.get::<InLove>(mob).map(|love| love.until_tick),
        cooldown: world.get::<BreedCooldown>(mob).map(|c| c.until_tick),
    }
}

fn save_all_chunks(server: &mut GameServer) -> usize {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(server.save_all_chunks())
        .saved
}

#[test]
fn cows_round_trip_through_leveldb_across_a_restart() {
    let dir = TempDir::new();
    let (adult, baby) = {
        let mut server = stored_server(&dir.0);
        let world = server.ecs.world_mut();
        world.get_or_create_chunk(0, 0).unwrap();
        let adult = spawn_cow(world, false);
        let baby = spawn_cow(world, true);
        world.get_mut::<Health>(adult).unwrap().current = 7.0;
        world.get_mut::<Rotation>(adult).unwrap().yaw = 33.0;
        world
            .get_mut::<ActorProperties>(adult)
            .unwrap()
            .set_named(
                "minecraft:climate_variant",
                NamedPropertyValue::Enum("cold"),
            )
            .unwrap();
        assert!(
            matches!(world.get::<BabyAge>(baby), Some(BabyAge::Growing { .. })),
            "a spawned baby cow is growing"
        );
        world
            .entity_mut(baby)
            .insert((Persistent, BabyAge::Paused { remaining: 1234 }));
        world.entity_mut(adult).insert((
            InLove {
                until_tick: 300,
                player: None,
            },
            BreedCooldown { until_tick: 900 },
            // `/tag` tags, in the order they were added.
            crate::entity::components::Tags(vec!["herd".into(), "a b".into()]),
        ));
        let saved = (saved(world, adult), saved(world, baby));
        assert_eq!(save_all_chunks(&mut server), 1);
        saved
    };
    assert!(
        adult
            .groups
            .contains(&("minecraft:cow_adult".to_owned(), true)),
        "{adult:?}"
    );
    assert_eq!(adult.tags, ["herd", "a b"]);
    assert!(
        baby.groups
            .contains(&("minecraft:cow_baby".to_owned(), true)),
        "{baby:?}"
    );

    // A new server over the same storage.
    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    world.get_or_create_chunk(0, 0).unwrap();
    let mut restored: Vec<Saved> = cows(world)
        .into_iter()
        .map(|cow| saved(world, cow))
        .collect();
    restored.sort_by_key(|cow| cow.baby);
    assert_eq!(restored, [adult, baby]);
}

#[test]
fn unloading_saves_and_removes_the_cow_and_reloading_restores_it() {
    let dir = TempDir::new();
    let mut server = stored_server(&dir.0);
    server
        .ecs
        .world_mut()
        .resource_mut::<ChunkLoadConfig>()
        .unload_grace_ticks = 1;
    let world = server.ecs.world_mut();
    world.get_or_create_chunk(0, 0).unwrap();
    let cow = spawn_cow(world, false);
    let unique_id = unique_id(world, cow);

    let mut last_position = COW_FEET;
    for _ in 0..5 {
        if let Some(position) = server.ecs.world().get::<Position>(cow) {
            last_position = position.0;
        }
        server.tick();
        if !server
            .ecs
            .world()
            .resource::<ChunkManager>()
            .contains_coords(0, 0)
        {
            break;
        }
    }
    let world = server.ecs.world_mut();
    assert!(
        !world.resource::<ChunkManager>().contains_coords(0, 0),
        "chunk without viewers unloads after its grace period"
    );
    assert!(world.get_entity(cow).is_err());
    assert!(cows(world).is_empty());

    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    let [restored] = cows(world)[..] else {
        panic!("exactly one cow restored");
    };
    assert_eq!(
        &*world.get::<MobKind>(restored).unwrap().0.identifier,
        "minecraft:cow"
    );
    assert_eq!(
        world.get::<MobUniqueId>(restored),
        Some(&MobUniqueId(unique_id))
    );
    let position = world.get::<Position>(restored).unwrap().0;
    assert!(
        position.distance(last_position) < 0.5,
        "{position} vs {last_position}"
    );
    assert_eq!(
        world.get::<ChunkActorStore>(chunk).unwrap().stored,
        [unique_id]
    );
}

/// Storage that reads as empty and refuses every write, counting the attempts.
#[derive(Default)]
struct UnwritableWorld(std::sync::atomic::AtomicUsize);

#[async_trait::async_trait]
impl crate::storage::WorldProvider for UnwritableWorld {
    async fn load_column(
        &self,
        _: crate::world::ChunkPos,
        _: i32,
    ) -> crate::storage::StorageResult<Option<crate::storage::ChunkColumn>> {
        Ok(None)
    }
    async fn save_column(
        &self,
        _: crate::world::ChunkPos,
        _: i32,
        _: &crate::storage::ChunkColumn,
    ) -> crate::storage::StorageResult<()> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err(crate::storage::StorageError::Database("disk full".into()))
    }
    async fn flush(&self) -> crate::storage::StorageResult<()> {
        Ok(())
    }
    async fn close(&self) -> crate::storage::StorageResult<()> {
        Ok(())
    }
}

/// One tick, then wait until the unload writes it started have finished, so
/// the next tick sees their outcome.
fn tick_and_settle_saves(server: &mut GameServer) {
    server.tick();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while server
        .ecs
        .world()
        .resource::<crate::world::ecs::ColumnLoads>()
        .saves_in_flight()
        > 0
    {
        server
            .ecs
            .world_mut()
            .resource_mut::<crate::world::ecs::ColumnLoads>()
            .wait_for_saves();
        assert!(
            std::time::Instant::now() < deadline,
            "unload writes never finished"
        );
    }
    // What the next tick does first: take back the columns whose write failed.
    let world = server.ecs.world_mut();
    let held = world
        .resource_mut::<crate::world::ecs::ColumnLoads>()
        .take_held();
    crate::world::ecs::restore_held_columns(world, held);
}

/// A chunk whose background save before unload fails comes back with its
/// edits and its mobs, stays dirty, and unloads (saved) once storage accepts
/// the write.
#[test]
fn a_chunk_whose_unload_save_fails_stays_loaded_with_its_edits() {
    let dir = TempDir::new();
    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    world.resource_mut::<ChunkLoadConfig>().unload_grace_ticks = 1;
    let working = world.resource::<ChunkManager>().provider().unwrap();
    world
        .resource_mut::<ChunkManager>()
        .set_provider(Arc::new(UnwritableWorld::default()));
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    let diamond = *crate::world::chunk::blocks::DIAMOND_ORE;
    world
        .get_mut::<crate::world::ecs::ChunkData>(chunk)
        .unwrap()
        .inner
        .set_block(3, 40, 3, diamond);
    world
        .get_mut::<crate::world::ecs::ChunkStateFlags>(chunk)
        .unwrap()
        .mark_dirty();
    let cow = spawn_cow(world, false);
    let cow_id = unique_id(world, cow);

    for _ in 0..5 {
        tick_and_settle_saves(&mut server);
    }
    let world = server.ecs.world_mut();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .expect("a chunk that could not be saved is back in the world");
    let data = world
        .get::<crate::world::ecs::ChunkData>(chunk)
        .expect("its terrain is back after the failed save");
    assert_eq!(data.inner.get_block(3, 40, 3), diamond);
    assert!(
        world
            .get::<crate::world::ecs::ChunkStateFlags>(chunk)
            .unwrap()
            .is_dirty()
    );
    assert!(
        world
            .get::<crate::world::ecs::ChunkPendingUnload>(chunk)
            .unwrap()
            .is_held()
    );
    let [restored] = cows(world)[..] else {
        panic!("its cow is back too");
    };
    assert_eq!(unique_id(world, restored), cow_id);

    // Once storage works again the retried unload saves and removes it.
    world.resource_mut::<ChunkManager>().set_provider(working);
    for _ in 0..8 {
        tick_and_settle_saves(&mut server);
    }
    let world = server.ecs.world_mut();
    assert!(!world.resource::<ChunkManager>().contains_coords(0, 0));
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    assert_eq!(
        world
            .get::<crate::world::ecs::ChunkData>(chunk)
            .unwrap()
            .inner
            .get_block(3, 40, 3),
        diamond
    );
    assert_eq!(cows(world).len(), 1);
}

/// While storage keeps refusing writes, a held chunk retries with an
/// exponential backoff instead of a write every grace period.
#[test]
fn a_held_chunk_backs_off_between_save_attempts() {
    let dir = TempDir::new();
    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    world.resource_mut::<ChunkLoadConfig>().unload_grace_ticks = 1;
    let storage = Arc::new(UnwritableWorld::default());
    world
        .resource_mut::<ChunkManager>()
        .set_provider(storage.clone());
    // A generated chunk is dirty, so every unload attempt tries to save it.
    world.get_or_create_chunk(0, 0).unwrap();

    for _ in 0..64 {
        tick_and_settle_saves(&mut server);
    }
    // Waits of 2, 4, 8, 16 and 32 ticks, each plus the tick that takes the
    // column back: about 5 attempts. Without the backoff it would be one
    // attempt every other tick.
    let attempts = storage.0.load(std::sync::atomic::Ordering::Relaxed);
    assert!(
        (4..=7).contains(&attempts),
        "{attempts} save attempts in 64 ticks"
    );
    let world = server.ecs.world_mut();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .expect("held, not dropped");
    let pending = world
        .get::<crate::world::ecs::ChunkPendingUnload>(chunk)
        .unwrap();
    assert!(pending.is_held());
    assert_eq!(pending.failed_saves as usize, attempts);
}

/// Two copies of a mob that did not change are the same bytes, although every
/// copy goes through new hash maps, which order their keys differently.
#[test]
fn a_mob_that_did_not_change_is_encoded_to_the_same_bytes() {
    use crate::entity::components::Tags;
    use crate::entity::mob::gear::{GearSlot, MobEquipment};
    use crate::item::enchant::{with_custom_name, with_durability_damage, with_repair_cost};
    use crate::server::game::world_stack;

    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    let guard = spawn_mob(
        world,
        "minecraft:zombie",
        COW_FEET,
        0.0,
        SpawnCause::Spawned,
    )
    .unwrap();
    let sword = world_stack(world, "minecraft:diamond_sword", 1).unwrap();
    let sword = with_custom_name(&sword, Some("Doorkeeper"));
    let sword = with_repair_cost(&with_durability_damage(&sword, 7), 3);
    let helmet = world_stack(world, "minecraft:iron_helmet", 1).unwrap();
    let mut gear = MobEquipment::default();
    gear.set(GearSlot::Mainhand, sword, true);
    gear.set(GearSlot::Head, helmet, false);
    gear.set_drop_chance(GearSlot::Mainhand, Some(1.0));
    world
        .entity_mut(guard)
        .insert((gear, Persistent, Tags(vec!["guard".into()])));

    let first = encode_for_tests(world, guard);
    for _ in 0..8 {
        assert_eq!(encode_for_tests(world, guard), first);
    }
}

/// What the record of a crystal or a shulker says that this server does not know
/// comes through a load and a save, always in the same bytes.
#[test]
fn crystals_and_shulkers_keep_the_tags_of_their_records() {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    let fields = |record: &[u8]| match NBTTag::read(&mut &record[..], LittleEndian).unwrap() {
        NBTTag::Compound(compound) => compound.0,
        other => panic!("{other:?}"),
    };
    // No tag of BDS's: whatever it calls them.
    let inner =
        ["a", "b", "c", "d", "e", "f"].map(|key| (key.to_owned(), NBTTag::Int(7i32.into())));
    let unknown = [
        ("UnknownFlag", NBTTag::Byte(1u8.into())),
        ("UnknownPlace", list([1i32, -2, 3].map(tag::Int))),
        (
            "UnknownGroup",
            NBTTag::Compound(std::collections::HashMap::from(inner).into()),
        ),
    ];
    for identifier in ["minecraft:ender_crystal", "minecraft:shulker"] {
        let mob = spawn_mob(world, identifier, COW_FEET, 0.0, SpawnCause::Spawned).unwrap();
        let mut record = fields(&encode_for_tests(world, mob));
        world.despawn(mob);
        for (name, value) in &unknown {
            record.insert((*name).to_owned(), value.clone());
        }
        let mut bytes = Vec::new();
        NBTTag::Compound(record.into())
            .write(&mut bytes, LittleEndian)
            .unwrap();

        let mob = restore_mob(world, &bytes).unwrap();
        let first = encode_for_tests(world, mob);
        for _ in 0..8 {
            assert_eq!(encode_for_tests(world, mob), first, "{identifier}");
        }
        let saved = fields(&first);
        for (name, value) in &unknown {
            assert_eq!(saved.get(*name), Some(value), "{identifier}: {name}");
        }
        // And once more from the bytes of the save.
        world.despawn(mob);
        let mob = restore_mob(world, &first).unwrap();
        assert_eq!(encode_for_tests(world, mob), first, "{identifier}");
    }
}

/// Between taking an item and putting it on or paying for it, a mob has the
/// item nowhere else.
#[test]
fn an_item_in_a_mobs_care_survives_a_reload() {
    use crate::entity::mob::ai::admire::OwesTrade;
    use crate::entity::mob::gear::PendingEquip;
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    let cause = SpawnCause::Spawned;
    // The second is of a pack that was taken out.
    for name in ["minecraft:golden_helmet", "addon:gone"] {
        // A grown one: a young piglin trades nothing.
        let piglin = loop {
            let piglin = spawn_mob(world, "minecraft:piglin", COW_FEET, 0.0, cause).unwrap();
            if !is_baby(world, piglin) {
                break piglin;
            }
            world.despawn(piglin);
        };
        let helmet = crate::server::game::saved_stack(world, name, 1).unwrap();
        world
            .entity_mut(piglin)
            .insert((PendingEquip(helmet), OwesTrade));
        let nbt = encode_for_tests(world, piglin);
        world.despawn(piglin);

        let piglin = restore_mob(world, &nbt).expect("restores");
        let PendingEquip(item) = world.get::<PendingEquip>(piglin).expect("the helmet");
        assert_eq!((item.item_id(), item.count), (name, 1));
        assert!(world.get::<OwesTrade>(piglin).is_some());
        world.despawn(piglin);
    }
}

#[test]
fn a_dead_cow_is_deleted_from_storage_on_the_next_save() {
    let dir = TempDir::new();
    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    world.get_or_create_chunk(0, 0).unwrap();
    let cow = spawn_cow(world, false);
    save_all_chunks(&mut server);
    server.ecs.world_mut().despawn(cow);
    save_all_chunks(&mut server);
    drop(server);

    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    world.get_or_create_chunk(0, 0).unwrap();
    assert!(cows(world).is_empty());
}

#[test]
fn unknown_stored_actors_are_kept_and_written_back() {
    let dir = TempDir::new();
    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    let mut nbt = Vec::new();
    NBTTag::Compound(
        tag::Compound::builder()
            .with_string("identifier", "minecraft:unknown_mob")
            .with_long("UniqueID", 42i64)
            .with("Pos", list([1.0f32, 16.0, 1.0].map(tag::Float)))
            .build(),
    )
    .write(&mut nbt, LittleEndian)
    .unwrap();
    world
        .entity_mut(chunk)
        .insert(PendingActorRestore(vec![StoredActor {
            unique_id: 42,
            nbt: nbt.clone(),
        }]));
    restore_actors_of_chunk(world, chunk);
    assert!(cows(world).is_empty());
    save_all_chunks(&mut server);
    drop(server);

    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    assert_eq!(
        world.get::<ChunkActorStore>(chunk).unwrap().foreign,
        [StoredActor { unique_id: 42, nbt }]
    );
}

/// What a piglin carries comes back after a restart, each stack in its slot
/// with its data, wear and enchantments, saved as `ChestItems` with a `Slot`
/// Byte.
#[test]
fn a_piglins_inventory_round_trips_through_leveldb_across_a_restart() {
    use crate::entity::mob::gear::inventory::MobInventory;
    use crate::item::enchant::{with_durability_damage, with_enchantments};
    use crate::server::game::world_stack;
    use unastar_rules::ids::Enchantment;

    let piglins = |world: &mut World| -> Vec<Entity> {
        world
            .query::<(Entity, &MobKind)>()
            .iter(world)
            .filter(|(_, kind)| &*kind.0.identifier == "minecraft:piglin")
            .map(|(mob, _)| mob)
            .collect()
    };
    let dir = TempDir::new();
    let carried = {
        let mut server = stored_server(&dir.0);
        let world = server.ecs.world_mut();
        world.get_or_create_chunk(0, 0).unwrap();
        let cause = SpawnCause::Spawned;
        let piglin = spawn_mob(world, "minecraft:piglin", COW_FEET, 0.0, cause).unwrap();
        let nuggets = world_stack(world, "minecraft:gold_nugget", 20).unwrap();
        let sword = world_stack(world, "minecraft:golden_sword", 1).unwrap();
        let sword = with_enchantments(
            &with_durability_damage(&sword, 5),
            [(Enchantment::Sharpness, 2)],
        );
        let mut inventory = world.get_mut::<MobInventory>(piglin).unwrap();
        assert!(inventory.set(0, nuggets) && inventory.set(7, sword.clone()));
        assert!(!inventory.set(8, sword), "a piglin has eight slots");
        let carried = inventory.slots().to_vec();

        let record = encode_mob(world, piglin, 1);
        let NBTTag::Compound(record) = NBTTag::read(&mut &record[..], LittleEndian).unwrap() else {
            panic!("the record is a compound");
        };
        let Some(NBTTag::List(items)) = record.0.get("ChestItems") else {
            panic!("no ChestItems");
        };
        let slots: Vec<Option<u8>> = items
            .0
            .iter()
            .map(|item| match item {
                NBTTag::Compound(item) => match item.0.get("Slot") {
                    Some(NBTTag::Byte(slot)) => Some(slot.0),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(slots, (0..8).map(Some).collect::<Vec<_>>());
        assert_eq!(save_all_chunks(&mut server), 1);
        carried
    };
    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    world.get_or_create_chunk(0, 0).unwrap();
    let [piglin] = piglins(world)[..] else {
        panic!("exactly one piglin restored");
    };
    let inventory = world.get::<MobInventory>(piglin).unwrap();
    assert_eq!(inventory.slots(), carried);
}

/// Five chunks of a village as BDS 1.26.51 saved them, after this server had made
/// it (`testdata/bds-1.26.51-stored-actors.json`): actors with keys that are text and
/// with keys that are none, and what this server had left of them under its former
/// keys.
#[derive(serde::Deserialize)]
struct StoredByBds {
    chunks: Vec<ListOfBds>,
    records: HashMap<String, String>,
    left_behind: HashMap<String, String>,
}

#[derive(serde::Deserialize)]
struct ListOfBds {
    at: (i32, i32),
    list: Vec<String>,
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

impl StoredByBds {
    /// Makes a world in `dir` that has these chunks with their actors.
    fn put_into(&self, dir: &Path) {
        let mut server = stored_server(dir);
        for chunk in &self.chunks {
            let world = server.ecs.world_mut();
            world.get_or_create_chunk(chunk.at.0, chunk.at.1).unwrap();
        }
        save_all_chunks(&mut server);
        drop(server);
        self.put_actors_into(dir);
    }

    /// Makes a world in `dir` that has these actors in its lists, and adds no chunk.
    fn put_actors_into(&self, dir: &Path) {
        use crate::storage::{entity_data_key, entity_ids_key};
        use crate::world::ChunkPos;
        let provider = LevelDBWorldProvider::open(dir).unwrap();
        let mut batch = bleveldb::WriteBatch::new();
        for (key, record) in self.records.iter().chain(&self.left_behind) {
            let key = unhex(key).try_into().unwrap();
            batch.put(&entity_data_key(key), &unhex(record));
        }
        for chunk in &self.chunks {
            let at = ChunkPos::new(chunk.at.0, chunk.at.1);
            let list = unhex(&chunk.list.concat());
            batch.put(&entity_ids_key(at, 0), &list);
        }
        provider.database().write(&batch).unwrap();
    }
}

type Records = HashMap<Vec<u8>, Vec<u8>>;

/// Every actor record and actor list of the world in `dir`.
fn actors_on_disk(dir: &Path) -> (Records, Records) {
    use crate::storage::{KEY_ENTITY_DATA, KEY_ENTITY_IDS};
    let provider = LevelDBWorldProvider::open(dir).unwrap();
    let read = |prefix: &[u8]| {
        let mut found = HashMap::new();
        provider
            .database()
            .read(|db| {
                let options = bleveldb::ReadOptions::new();
                let mut iter = db.iter(&options);
                iter.seek(prefix);
                while let Some(key) = iter.key().filter(|key| key.starts_with(prefix)) {
                    let rest = key[prefix.len()..].to_vec();
                    found.insert(rest, iter.value().unwrap_or_default().to_vec());
                    iter.next_native();
                }
                Ok(())
            })
            .unwrap();
        found
    };
    (read(KEY_ENTITY_DATA), read(KEY_ENTITY_IDS))
}

/// A village of BDS comes into the game whole, and goes back to disk with each actor
/// once, under the key BDS has for it.
#[test]
fn a_village_bds_saved_comes_and_goes_whole() {
    use crate::item::nbt::unique_id_of;
    use crate::storage::actor_key;
    let bds: StoredByBds =
        serde_json::from_str(include_str!("testdata/bds-1.26.51-stored-actors.json")).unwrap();
    let no_text = |key: &&String| std::str::from_utf8(&unhex(key)).is_err();
    let raw = bds.records.keys().filter(no_text).count();
    assert!(raw >= 5 && raw < bds.records.len(), "both kinds: {raw}");
    assert!(!bds.left_behind.is_empty());
    // One BDS made itself: it counts its actors from 1 in each start of the world.
    let made_by_bds = |key: &String| {
        let key = unhex(key);
        key[..3] == [0, 0, 0] && key[4..7] == [0, 0, 0] && key[7] > 127
    };
    assert!(bds.records.keys().any(made_by_bds));

    let dir = TempDir::new();
    bds.put_into(&dir.0);

    let mut ids: Vec<i64> = bds
        .records
        .values()
        .map(|record| unique_id_of(&unhex(record)).expect("a record of BDS has one"))
        .collect();
    ids.sort_unstable();
    // Twice: what the first save wrote is read again.
    for round in 0..2 {
        let mut server = stored_server(&dir.0);
        let world = server.ecs.world_mut();
        for chunk in &bds.chunks {
            let chunk = world.get_or_create_chunk(chunk.at.0, chunk.at.1).unwrap();
            let store = world.get::<ChunkActorStore>(chunk).unwrap();
            assert!(store.foreign.is_empty(), "round {round}: all can be read");
        }
        let mut here: Vec<i64> = world
            .query::<&MobUniqueId>()
            .iter(world)
            .map(|id| id.0)
            .collect();
        here.sort_unstable();
        assert_eq!(here, ids, "round {round}");
        save_all_chunks(&mut server);
        drop(server);

        let (records, lists) = actors_on_disk(&dir.0);
        let mut stored: Vec<i64> = records
            .iter()
            .map(|(key, record)| {
                let id = unique_id_of(record).unwrap();
                assert_eq!(*key, actor_key(id), "round {round}: {id}");
                id
            })
            .collect();
        stored.sort_unstable();
        assert_eq!(stored, ids, "round {round}: each once");
        let mut listed: Vec<&[u8]> = lists.values().flat_map(|list| list.chunks(8)).collect();
        let mut keys: Vec<&[u8]> = records.keys().map(Vec::as_slice).collect();
        listed.sort_unstable();
        keys.sort_unstable();
        assert_eq!(listed, keys, "round {round}: the lists name all, once");
    }
}

/// Actors BDS saved that are tied to one another find each other again: both sides
/// are known by their unique IDs, whatever keys they are stored under.
#[test]
fn leads_and_riders_bds_saved_hold_again() {
    use crate::entity::mob::leash::Leashed;
    use crate::entity::riding::mount_of;
    let bds: StoredByBds =
        serde_json::from_str(include_str!("testdata/bds-1.26.51-tied-actors.json")).unwrap();
    let dir = TempDir::new();
    bds.put_into(&dir.0);
    // Twice: from the records of BDS, then from ours.
    for round in 0..2 {
        let mut server = stored_server(&dir.0);
        let world = server.ecs.world_mut();
        for chunk in &bds.chunks {
            let chunk = world.get_or_create_chunk(chunk.at.0, chunk.at.1).unwrap();
            let store = world.get::<ChunkActorStore>(chunk).unwrap();
            assert!(store.foreign.is_empty(), "round {round}");
        }
        // A knot needs its fence.
        let fence = crate::registry::BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:oak_fence")
            .unwrap();
        let knots: Vec<DVec3> = world
            .query_filtered::<&Position, With<LeashKnot>>()
            .iter(world)
            .map(|position| position.0)
            .collect();
        for knot in knots {
            let at = knot.floor().as_ivec3();
            crate::server::game::blocks::write_block(world, at, fence, false);
        }
        server.tick();
        let world = server.ecs.world_mut();
        let holders: Vec<Entity> = world
            .query::<&Leashed>()
            .iter(world)
            .map(|lead| lead.holder.expect("its holder is here"))
            .collect();
        assert_eq!(holders.len(), 2, "round {round}: two cows on leads");
        for holder in holders {
            assert!(world.get::<LeashKnot>(holder).is_some());
        }
        let kinds: Vec<(Entity, String)> = world
            .query::<(Entity, &MobKind)>()
            .iter(world)
            .map(|(mob, kind)| (mob, kind.0.identifier.to_string()))
            .collect();
        let the = |name: &str| {
            let mut found = kinds.iter().filter(|(_, kind)| kind == name);
            let (mob, _) = found.next().unwrap_or_else(|| panic!("no {name}"));
            *mob
        };
        let (pig, boat) = (the("minecraft:pig"), the("minecraft:boat"));
        assert_eq!(mount_of(world, pig), Some(boat), "round {round}");
        save_all_chunks(&mut server);
    }
}

/// Actors of the menagerie BDS 1.26.51 saved come in as they were and go back with
/// the same tags: a painting that looks north, slimes of three sizes, a zombie with
/// Speed, a shorn sheep, the timer of a copper golem, names that show from afar.
#[test]
fn a_menagerie_of_bds_is_written_back_as_it_came() {
    use crate::item::nbt::{DiskNbt, without_storage_keys};
    #[derive(serde::Deserialize)]
    struct Menagerie {
        records: HashMap<String, String>,
    }
    let bds: Menagerie =
        serde_json::from_str(include_str!("testdata/bds-1.26.51-menagerie.json")).unwrap();
    let read = |record: &[u8]| {
        let record = without_storage_keys(record);
        match NBTTag::read(&mut &record[..], DiskNbt).unwrap() {
            NBTTag::Compound(fields) => fields.0,
            other => panic!("no compound: {other:?}"),
        }
    };
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    let mut wrong = Vec::new();
    for (name, record) in &bds.records {
        let record = unhex(record);
        let actor = restore_mob(world, &record).unwrap_or_else(|error| panic!("{name}: {error}"));
        let (came, went) = (read(&record), read(&encode_for_tests(world, actor)));
        // `Attributes`: `every_attribute_goes_back_to_bds`.
        for tag in [
            "ActiveEffects",
            "CustomName",
            "CustomNameVisible",
            "Dir",
            "Direction",
            "HasExecuted",
            "Motif",
            "Sheared",
            "Size",
            "TimeStamp",
            "Variant",
        ] {
            // BDS says of a painting that it is not shorn, and no variant.
            let nothing = [NBTTag::Byte(0.into()), NBTTag::Int(0.into())];
            if came.contains_key("Motif")
                && ["Sheared", "Variant"].contains(&tag)
                && !went.contains_key(tag)
                && came.get(tag).is_some_and(|value| nothing.contains(value))
            {
                continue;
            }
            if came.contains_key(tag) && came.get(tag) != went.get(tag) {
                wrong.push(format!(
                    "{name}: {tag} {:?}, BDS {:?}",
                    went.get(tag),
                    came.get(tag)
                ));
            }
        }
        if came.get("CustomNameVisible") == Some(&NBTTag::Byte(1.into())) {
            let always = jolyne::valentine::actor_data_i_ds::NAMETAG_ALWAYS_SHOW;
            let shown = world.get::<EntityMetadata>(actor).unwrap();
            let mut told = EntityMetadata::living_base();
            told.set_byte(always, 1);
            assert_eq!(
                shown.get(always),
                told.get(always),
                "{name}: viewers see it"
            );
        }
        if name == "cow with Health Boost" {
            use crate::entity::components::EffectType;
            let health = |world: &World| {
                let health = world.get::<Health>(actor).unwrap();
                (health.current, health.max)
            };
            assert_eq!(health(world), (7.0, 22.0));
            let own = |fields: &HashMap<String, NBTTag>| {
                let Some(NBTTag::List(attributes)) = fields.get("Attributes") else {
                    panic!("no attributes");
                };
                let found = attributes.0.iter().find_map(|attribute| match attribute {
                    NBTTag::Compound(fields)
                        if fields.0.get("Name")
                            == Some(&NBTTag::String("minecraft:health".into())) =>
                    {
                        let of = |name: &str| fields.0.get(name).cloned();
                        Some(["Base", "Current", "Max", "DefaultMax"].map(of))
                    }
                    _ => None,
                });
                found.expect("its health")
            };
            assert_eq!(own(&went), own(&came));
            crate::entity::effects::take(world, actor, EffectType::HEALTH_BOOST).unwrap();
            assert_eq!(health(world), (7.0, 10.0));
        }
        if name.starts_with("zombie") {
            let speed = world
                .get::<crate::entity::components::Effects>(actor)
                .unwrap();
            let speed = speed.get(crate::entity::components::EffectType::SPEED);
            assert_eq!(speed.expect("it runs").level, 1);
        }
        if ["boat", "minecart", "hopper_minecart"].contains(&name.as_str()) {
            assert_eq!(came["Pos"], went["Pos"], "{name}");
            // On the floor, not as high above it as BDS saves it.
            let feet = world.get::<Position>(actor).unwrap().0;
            assert!((feet.y + 60.0).abs() < 1e-5, "{name}: {feet}");
            // As this server saved it before: its feet.
            let mut ours = came.clone();
            assert!(ours.remove("FallDistance").is_some());
            world.despawn(actor);
            let mut bytes = Vec::new();
            NBTTag::Compound(ours.into())
                .write(&mut bytes, DiskNbt)
                .unwrap();
            let actor = restore_mob(world, &bytes).unwrap();
            let above = world.get::<Position>(actor).unwrap().0.y - feet.y;
            assert!((0.34..0.38).contains(&above), "{name}: {above}");
            world.despawn(actor);
            // As it saved one that BDS had saved before: its feet, with the tags of BDS
            // it did not know, and `Persistent`, which BDS has for none of them.
            assert!(!came.contains_key("Persistent"), "{name}");
            let mut mixed = came.clone();
            mixed.insert("Persistent".into(), NBTTag::Byte(0.into()));
            let mut bytes = Vec::new();
            NBTTag::Compound(mixed.into())
                .write(&mut bytes, DiskNbt)
                .unwrap();
            let actor = restore_mob(world, &bytes).unwrap();
            let above = world.get::<Position>(actor).unwrap().0.y - feet.y;
            assert!((0.34..0.38).contains(&above), "{name}: {above}");
            // Saved now, it is where it is, however often.
            for _ in 0..2 {
                let at = world.get::<Position>(actor).unwrap().0.y;
                let bytes = encode_for_tests(world, actor);
                let copy = fields_of(&bytes);
                assert!(
                    copy.contains_key("FallDistance"),
                    "{name}: BDS's tags are kept"
                );
                let mut copy = copy;
                copy.insert("UniqueID".into(), NBTTag::Long(77.into()));
                let again = restore_mob(world, &bytes_of(copy)).unwrap();
                let there = world.get::<Position>(again).unwrap().0.y;
                assert!((there - at).abs() < 1e-5, "{name}: {there}, was {at}");
                world.despawn(again);
            }
            world.despawn(actor);
            continue;
        }
        // The records are of two worlds, which used an ID each.
        world.despawn(actor);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(bds.records.len(), 15);
}

/// A mob that walked into another chunk, which was not saved since, and died there:
/// the first chunk was saved without it, and no list names it. Its record goes with the
/// next save, whichever chunk that is of.
#[test]
fn a_mob_that_dies_between_two_lists_leaves_no_record() {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    let left = world.get_or_create_chunk(0, 0).unwrap();
    let entered = world.get_or_create_chunk(1, 0).unwrap();
    let feet = glam::DVec3::new(14.0, 30.0, 8.0);
    let cause = crate::entity::mob::SpawnCause::Spawned;
    let mob = crate::entity::mob::spawn_mob(world, "minecraft:chicken", feet, 0.0, cause).unwrap();
    let save = |world: &mut World, chunk| {
        let snapshot = snapshot_chunks(world, &[chunk], false).remove(0);
        mark_saved(world, &snapshot);
        let column = snapshot.column.expect("something to save");
        (column.actors.len(), column.removed_actors)
    };
    assert_eq!(save(world, left), (1, vec![]));
    let id = world.get::<MobUniqueId>(mob).unwrap().0;
    world.get_mut::<Position>(mob).unwrap().0.x = 18.0;
    assert_eq!(save(world, left), (0, vec![]), "it lives");
    world.despawn(mob);
    assert_eq!(save(world, entered), (0, vec![id]));
    let after = snapshot_chunks(world, &[entered], false).remove(0);
    let after = after.column.map(|column| column.removed_actors);
    assert_eq!(after.unwrap_or_default(), Vec::<i64>::new(), "once");
    assert_eq!(unlisted(world), 0);

    // One that is listed where it died is its own chunk's to delete, in one write with
    // what it left: no other write does it.
    let mob = crate::entity::mob::spawn_mob(world, "minecraft:chicken", feet, 0.0, cause).unwrap();
    save(world, left);
    world.get_mut::<Position>(mob).unwrap().0.x = 18.0;
    save(world, left);
    assert_eq!(unlisted(world), 1);
    save(world, entered);
    assert_eq!(unlisted(world), 0, "listed again");
    let id = world.get::<MobUniqueId>(mob).unwrap().0;
    world.despawn(mob);
    world.get_mut::<ChunkStateFlags>(left).unwrap().mark_dirty();
    assert_eq!(save(world, left), (0, vec![]));
    assert_eq!(save(world, entered), (0, vec![id]));
}

fn fields_of(record: &[u8]) -> HashMap<String, NBTTag> {
    use crate::item::nbt::DiskNbt;
    match NBTTag::read(&mut &record[..], DiskNbt).unwrap() {
        NBTTag::Compound(fields) => fields.0,
        other => panic!("no compound: {other:?}"),
    }
}

fn bytes_of(fields: HashMap<String, NBTTag>) -> Vec<u8> {
    let mut bytes = Vec::new();
    NBTTag::Compound(fields.into())
        .write(&mut bytes, crate::item::nbt::DiskNbt)
        .unwrap();
    bytes
}

fn void_server() -> GameServer {
    GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    })
}

/// However often a mob is saved and loaded, its Health Boost counts once, what was left
/// of its Absorption is what it has, and both go when they run out.
#[test]
fn health_boost_and_absorption_count_once_over_reloads() {
    use crate::entity::components::{ActiveEffect, EffectType};
    use crate::entity::effects::{absorption, give, set_absorption, take};
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let mut cow = spawn_cow(world, false);
    let max = |world: &World, cow| world.get::<Health>(cow).unwrap().max;
    let plain = max(world, cow);
    for effect in [EffectType::HEALTH_BOOST, EffectType::ABSORPTION] {
        give(world, cow, effect, ActiveEffect::new(1, 1000)).unwrap();
    }
    assert_eq!(
        (max(world, cow), absorption(world, cow)),
        (plain + 8.0, 8.0)
    );
    set_absorption(world, cow, 3.0);
    for round in 0..3 {
        let record = encode_for_tests(world, cow);
        world.despawn(cow);
        cow = restore_mob(world, &record).unwrap();
        assert_eq!(max(world, cow), plain + 8.0, "round {round}");
        assert_eq!(absorption(world, cow), 3.0, "round {round}");
    }
    for effect in [EffectType::HEALTH_BOOST, EffectType::ABSORPTION] {
        take(world, cow, effect).unwrap();
    }
    assert_eq!((max(world, cow), absorption(world, cow)), (plain, 0.0));
}

/// A horse drew its health, and a load holds it within what it can draw: the boost is on
/// top of that, however often it is loaded, and gone when it ends.
#[test]
fn a_horse_keeps_what_it_drew_under_a_health_boost() {
    use crate::entity::components::{ActiveEffect, EffectType};
    use crate::entity::effects::{give, take};
    let mut server = void_server();
    let world = server.ecs.world_mut();
    for drawn in [15.0, 30.0] {
        let cause = SpawnCause::Spawned;
        let mut horse = spawn_mob(world, "minecraft:horse", COW_FEET, 0.0, cause).unwrap();
        *world.get_mut::<Health>(horse).unwrap() = Health {
            current: drawn,
            max: drawn,
        };
        give(
            world,
            horse,
            EffectType::HEALTH_BOOST,
            ActiveEffect::new(2, 1000),
        )
        .unwrap();
        for round in 0..3 {
            let record = encode_for_tests(world, horse);
            let (rows, _) = &attributes_of(&fields_of(&record))["minecraft:health"];
            assert_eq!((rows[0], rows[3], rows[5]), (drawn, drawn + 12.0, drawn));
            world.despawn(horse);
            horse = restore_mob(world, &record).unwrap();
            let health = world.get::<Health>(horse).unwrap();
            assert_eq!(
                (health.current, health.max),
                (drawn, drawn + 12.0),
                "{round}"
            );
        }
        take(world, horse, EffectType::HEALTH_BOOST).unwrap();
        assert_eq!(world.get::<Health>(horse).unwrap().max, drawn);
        world.despawn(horse);
    }
}

/// A health no mob can have is not taken from a record: it would stand in every one from
/// then on.
#[test]
fn a_health_that_is_none_is_not_taken() {
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let cow = spawn_cow(world, false);
    let plain = world.get::<Health>(cow).unwrap().max;
    let record = fields_of(&encode_for_tests(world, cow));
    world.despawn(cow);
    let with = |current: f32, max: f32| {
        let mut fields = record.clone();
        let Some(NBTTag::List(rows)) = fields.get_mut("Attributes") else {
            panic!("no attributes");
        };
        for row in &mut rows.0 {
            let NBTTag::Compound(row) = row else {
                panic!("no compound");
            };
            if row.0["Name"] == NBTTag::String("minecraft:health".into()) {
                row.0
                    .insert("Current".into(), NBTTag::Float(current.into()));
                row.0.insert("Max".into(), NBTTag::Float(max.into()));
            }
        }
        bytes_of(fields)
    };
    for (current, max, back) in [
        (f32::NAN, f32::NAN, (plain, plain)),
        (f32::INFINITY, f32::INFINITY, (plain, plain)),
        (3.0, -5.0, (3.0, plain)),
        (3.0, 0.0, (3.0, plain)),
        (99.0, 12.0, (12.0, 12.0)),
        (-7.0, 12.0, (0.0, 12.0)),
    ] {
        let cow = restore_mob(world, &with(current, max)).unwrap();
        let health = world.get::<Health>(cow).unwrap();
        assert_eq!((health.current, health.max), back, "{current} of {max}");
        world.despawn(cow);
    }
}

/// The cold that slows a mob is in its record as the modifier it is, so that the number
/// it is slowed to does not stand there unexplained; and a mob read back is as fast as
/// before.
#[test]
fn a_freezing_mob_is_saved_with_what_slows_it() {
    use crate::entity::definition::components::MovementConfig;
    use crate::entity::mob::environment::exposure::Freezing;
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let cow = spawn_cow(world, false);
    let own = world.get::<MovementConfig>(cow).unwrap().value;
    let cold = Freezing(0.5);
    world.entity_mut(cow).insert(cold);
    crate::entity::mob::derive_entity(world, cow);
    let record = encode_for_tests(world, cow);
    let (rows, given) = &attributes_of(&fields_of(&record))["minecraft:movement"];
    let slowed = cold.slowdown().amount;
    assert_eq!(given.as_deref(), Some(&[slowed][..]));
    assert_eq!(rows[0], own);
    assert!((rows[1] - (own + slowed)).abs() < 1e-6, "{rows:?}");
    world.despawn(cow);
    let cow = restore_mob(world, &record).unwrap();
    assert_eq!(world.get::<MovementConfig>(cow).unwrap().value, own);
}

/// A bribed dolphin is still bribed, for as long as it was to be, and no longer than a
/// bribe lasts.
#[test]
fn a_bribe_goes_on_after_a_reload() {
    use crate::entity::mob::components::BribeableConfig;
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let cause = SpawnCause::Spawned;
    // Only a grown one takes a bribe.
    let dolphin = (0..200)
        .find_map(|_| {
            let mob = spawn_mob(world, "minecraft:dolphin", COW_FEET, 0.0, cause).unwrap();
            crate::entity::definition::apply_pending_definitions(world);
            if world.get::<BribeableConfig>(mob).is_some() {
                return Some(mob);
            }
            world.despawn(mob);
            None
        })
        .expect("a grown dolphin in 200");
    let whole = world
        .get::<BribeableConfig>(dolphin)
        .unwrap()
        .cooldown_ticks as i32;
    let record = fields_of(&encode_for_tests(world, dolphin));
    assert_eq!(record["BribeTime"], NBTTag::Int(0.into()));
    world.despawn(dolphin);
    for (saved, back) in [
        (0, 0),
        (40.min(whole), 40.min(whole)),
        (i32::MAX, whole),
        (-1, 0),
    ] {
        let mut fields = record.clone();
        fields.insert("BribeTime".into(), NBTTag::Int(saved.into()));
        let dolphin = restore_mob(world, &bytes_of(fields)).unwrap();
        let flags = world.get::<ActorFlags>(dolphin).unwrap();
        assert_eq!(flags.get(actor_flags::BRIBED), Ok(back > 0), "{saved}");
        let again = fields_of(&encode_for_tests(world, dolphin));
        assert_eq!(again["BribeTime"], NBTTag::Int(back.into()), "{saved}");
        world.despawn(dolphin);
    }
}

/// A value of another type costs a mob that value. Its composition and its items it
/// keeps, or it stays in storage as it is.
#[test]
fn a_bad_value_costs_the_value_and_not_the_mob() {
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let cow = spawn_cow(world, false);
    world.entity_mut(cow).insert(Persistent);
    let whole = fields_of(&encode_for_tests(world, cow));
    world.despawn(cow);
    let bad = || NBTTag::String("nonsense".into());
    let with = |tags: &[&str]| {
        let mut fields = whole.clone();
        fields.extend(tags.iter().map(|tag| ((*tag).to_owned(), bad())));
        bytes_of(fields)
    };
    let harmless = [
        "ActiveEffects",
        "Age",
        "Air",
        "Attributes",
        "BreedCooldown",
        "Color",
        "CustomNameVisible",
        "GrowthPaused",
        "HasExecuted",
        "InLove",
        "LeasherID",
        "LinksTag",
        "Motion",
        "OnGround",
        "Rotation",
        "Sheared",
        "Tags",
        "TimeStamp",
        "TimerRemaining",
        "properties",
    ];
    for tag in harmless {
        let cow =
            restore_mob(world, &with(&[tag])).unwrap_or_else(|error| panic!("{tag}: {error}"));
        assert!(
            world.get::<Persistent>(cow).is_some(),
            "{tag}: the rest holds"
        );
        world.despawn(cow);
    }
    // All of them at once.
    let cow = restore_mob(world, &with(&harmless)).unwrap();
    assert!(world.get::<Persistent>(cow).is_some());
    world.despawn(cow);
    let count = |world: &mut World| world.query::<&MobKind>().iter(world).count();
    let before = count(world);
    for tag in ["Pos", "UniqueID", "definitions", "ChestItems", "OwnerNew"] {
        assert!(restore_mob(world, &with(&[tag])).is_err(), "{tag}");
    }
    assert_eq!(count(world), before, "nothing is left of a refused one");
}

/// A mob comes back with the air it had left, and its viewers are told of it. A number no
/// mob of its kind can have is brought to one it can; without one it has all its air.
#[test]
fn a_mob_comes_back_with_the_air_it_had() {
    use crate::entity::components::AirSupply;
    use crate::entity::mob::components::BreathableConfig;
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let cow = spawn_cow(world, false);
    let hurt_at = world.get::<BreathableConfig>(cow).unwrap().hurt_at;
    world.get_mut::<AirSupply>(cow).unwrap().current_ticks = 42;
    let record = fields_of(&encode_for_tests(world, cow));
    assert_eq!(record["Air"], NBTTag::Short(42.into()));
    world.despawn(cow);
    for (saved, back) in [
        (Some(42i16), 42),
        (Some(i16::MAX), 300),
        (Some(i16::MIN), hurt_at),
        (None, 300),
    ] {
        let mut fields = record.clone();
        match saved {
            Some(air) => fields.insert("Air".into(), NBTTag::Short(air.into())),
            None => fields.remove("Air"),
        };
        let cow = restore_mob(world, &bytes_of(fields)).unwrap();
        assert_eq!(world.get::<AirSupply>(cow).unwrap().current_ticks, back);
        let key = jolyne::valentine::actor_data_i_ds::AIR_SUPPLY;
        let mut told = EntityMetadata::living_base();
        told.set_short(key, back as i16);
        let shown = world.get::<EntityMetadata>(cow).unwrap();
        assert_eq!(shown.get(key), told.get(key), "{saved:?}");
        world.despawn(cow);
    }
}

/// The tick a `minecraft:timer` runs out in is one of the world, also in a structure, as
/// on BDS 1.26.51: loaded later it is over at once, and in a younger world it waits for
/// that tick. A record of ours from before has what is left.
#[test]
fn a_timer_runs_out_in_its_tick_of_the_world() {
    use crate::ecs::resources::TickCounter;
    use crate::entity::mob::components::Timer;
    let bds: serde_json::Value =
        serde_json::from_str(include_str!("testdata/bds-1.26.51-menagerie.json")).unwrap();
    let golem = unhex(bds["records"]["copper_golem"].as_str().unwrap());
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let at = |world: &mut World, tick| world.resource_mut::<TickCounter>().current = tick;
    let deadline = |world: &World, mob| world.get::<Timer>(mob).unwrap().deadline;

    at(world, 1_000);
    let mob = restore_mob(world, &golem).unwrap();
    assert_eq!(
        deadline(world, mob),
        506_208,
        "the `TimeStamp` of its record"
    );
    let copy = copy_record(world, mob).unwrap();
    world.despawn(mob);
    for now in [1_000_000, 10] {
        at(world, now);
        let mob = spawn_copy(world, &copy, COW_FEET, 0.0).unwrap();
        assert_eq!(deadline(world, mob), 506_208);
        world.despawn(mob);
    }

    let mut old = fields_of(&crate::item::nbt::without_storage_keys(&golem));
    old.remove("TimeStamp").expect("BDS has it");
    old.insert("TimerRemaining".into(), NBTTag::Int(70.into()));
    old.insert("TimerSpan".into(), NBTTag::Int(900.into()));
    at(world, 2_000);
    let mob = restore_mob(world, &bytes_of(old)).unwrap();
    assert_eq!(deadline(world, mob), 2_070);
    assert_eq!(world.get::<Timer>(mob).unwrap().span_ticks, 900);
}

/// The attributes in the record `fields`: by name `Base`, `Current`, `Min`, `Max`,
/// `DefaultMin`, `DefaultMax`, and the amounts of its modifiers, if it lists any.
fn attributes_of(
    fields: &HashMap<String, NBTTag>,
) -> std::collections::BTreeMap<String, ([f32; 6], Option<Vec<f32>>)> {
    let Some(NBTTag::List(rows)) = fields.get("Attributes") else {
        return Default::default();
    };
    let number = |fields: &HashMap<String, NBTTag>, name: &str| match fields.get(name) {
        Some(NBTTag::Float(value)) => value.0,
        other => panic!("{name}: {other:?}"),
    };
    let row = |row: &NBTTag| {
        let NBTTag::Compound(row) = row else {
            panic!("no compound: {row:?}");
        };
        let Some(NBTTag::String(name)) = row.0.get("Name") else {
            panic!("an attribute without a name");
        };
        let numbers = ["Base", "Current", "Min", "Max", "DefaultMin", "DefaultMax"];
        let modifiers = match row.0.get("Modifiers") {
            Some(NBTTag::List(list)) => Some(
                list.0
                    .iter()
                    .map(|modifier| match modifier {
                        NBTTag::Compound(modifier) => number(&modifier.0, "Amount"),
                        other => panic!("{other:?}"),
                    })
                    .collect(),
            ),
            _ => None,
        };
        (
            name.0.clone(),
            (numbers.map(|name| number(&row.0, name)), modifiers),
        )
    };
    rows.0.iter().map(row).collect()
}

/// BDS writes every attribute of a mob, and takes one that is missing for a bare
/// default: a sheep without its movement runs at 0.7 there. Of every kind it was seen to
/// save, ours go back as they came; and whether the mob appeared by itself, on the
/// surface or below, and that nobody owns it.
#[test]
fn every_attribute_goes_back_to_bds() {
    #[derive(serde::Deserialize)]
    struct Mobs {
        records: std::collections::BTreeMap<String, String>,
    }
    let read = |text: &str| serde_json::from_str::<Mobs>(text).unwrap().records;
    let mut mobs = read(include_str!("testdata/bds-1.26.51-attributes.json"));
    mobs.extend(read(include_str!("testdata/bds-1.26.51-menagerie.json")));
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let mut wrong = Vec::new();
    let mut kinds = 0;
    for (name, record) in &mobs {
        let record = unhex(record);
        let came = fields_of(&crate::item::nbt::without_storage_keys(&record));
        let mob = restore_mob(world, &record).unwrap_or_else(|error| panic!("{name}: {error}"));
        let went = fields_of(&encode_for_tests(world, mob));
        world.despawn(mob);
        let (theirs, ours) = (attributes_of(&came), attributes_of(&went));
        if theirs.is_empty() {
            continue;
        }
        kinds += 1;
        for tag in ["NaturalSpawn", "Surface", "OwnerNew"] {
            if came.get(tag) != went.get(tag) {
                wrong.push(format!(
                    "{name}: {tag} {:?}, BDS {:?}",
                    went.get(tag),
                    came.get(tag)
                ));
            }
        }
        let near = |a: f32, b: f32| (a - b).abs() <= 1e-5 * b.abs().max(1.0);
        for (attribute, (numbers, modifiers)) in &theirs {
            let Some((here, given)) = ours.get(attribute) else {
                wrong.push(format!("{name}: no {attribute}, BDS {numbers:?}"));
                continue;
            };
            let same = here.iter().zip(numbers).all(|(a, b)| near(*a, *b));
            if !same || given != modifiers {
                wrong.push(format!(
                    "{name}: {attribute} {here:?} {given:?}, BDS {numbers:?} {modifiers:?}"
                ));
            }
        }
        for attribute in ours.keys().filter(|name| !theirs.contains_key(*name)) {
            wrong.push(format!("{name}: {attribute}, which BDS does not have"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(kinds >= 20, "{kinds}");
}

/// BDS 1.26.51 lists the actors of a chunk that nobody changed and does not save its
/// ground. They are in the chunk that is made in its place, which gets no animals of its
/// own, and in its list afterwards.
#[test]
fn actors_of_a_chunk_without_its_ground_are_in_the_new_one() {
    let bds: StoredByBds =
        serde_json::from_str(include_str!("testdata/bds-1.26.51-groundless-actors.json")).unwrap();
    assert!(bds.records.len() >= 7);
    let dir = TempDir::new();
    bds.put_actors_into(&dir.0);
    // Twice: the second time the chunks have their ground.
    for round in 0..2 {
        let mut server = stored_server(&dir.0);
        let world = server.ecs.world_mut();
        for chunk in &bds.chunks {
            let chunk = world.get_or_create_chunk(chunk.at.0, chunk.at.1).unwrap();
            let flags = world
                .get::<crate::world::ecs::ChunkStateFlags>(chunk)
                .unwrap();
            assert!(!flags.needs_population(), "round {round}");
        }
        let here = world.query::<&MobUniqueId>().iter(world).count();
        assert_eq!(here, bds.records.len(), "round {round}");
        save_all_chunks(&mut server);
        drop(server);
        let (records, lists) = actors_on_disk(&dir.0);
        let listed: usize = lists.values().map(|list| list.len() / 8).sum();
        let all = bds.records.len();
        assert_eq!((records.len(), listed), (all, all), "round {round}");
    }
}

/// The same on the way the chunks around a player take.
#[test]
fn a_chunk_without_its_ground_streams_with_its_actors() {
    use crate::world::ecs::streaming::ColumnLoads;
    use crate::world::ecs::systems::apply_loaded_columns;
    use crate::world::ecs::{ChunkStateFlags, StreamStats};
    let bds: StoredByBds =
        serde_json::from_str(include_str!("testdata/bds-1.26.51-groundless-actors.json")).unwrap();
    let dir = TempDir::new();
    bds.put_actors_into(&dir.0);
    let mut server = stored_server(&dir.0);
    let world = server.ecs.world_mut();
    let ids = world.resource::<ChunkLoadConfig>().block_network_ids;
    let stats = world.resource::<StreamStats>().clone();
    world.resource_scope(|world, mut loads: Mut<ColumnLoads>| {
        let manager = world.resource::<ChunkManager>();
        for chunk in &bds.chunks {
            loads.start_read(chunk.at, manager, ids, &stats);
        }
    });
    // A tick does not wait for what is read from storage.
    let started = std::time::Instant::now();
    let missing = |world: &World| {
        let manager = world.resource::<ChunkManager>();
        let mut chunks = bds.chunks.iter();
        chunks.any(|chunk| manager.get_by_coords(chunk.at.0, chunk.at.1).is_none())
    };
    while missing(world) {
        assert!(started.elapsed().as_secs() < 60, "they never come");
        world.run_system_cached(apply_loaded_columns).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let mut waiting = 0;
    for chunk in &bds.chunks {
        let manager = world.resource::<ChunkManager>();
        let chunk = manager
            .get_by_coords(chunk.at.0, chunk.at.1)
            .expect("it is there");
        let flags = world.get::<ChunkStateFlags>(chunk).unwrap();
        assert!(!flags.needs_population());
        waiting += world.get::<PendingActorRestore>(chunk).unwrap().0.len();
    }
    assert_eq!(waiting, bds.records.len());
}
