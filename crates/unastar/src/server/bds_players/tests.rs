use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::entity::effects::saved::StoredEffect;
use crate::storage::bds_players::tests::put_recorded;
use crate::storage::level::nbt::{Compound, Tag, read_record, write_record};
use crate::storage::{LevelDBPlayerProvider, LevelDBWorldProvider, StorageError};

/// The account that joins; it has no part in finding a record without `online_mode`.
const UUID: Uuid = Uuid::from_u128(0x51);

/// A world of BDS with the recorded player in it, and our players' database. The
/// writes of either can be made to fail, which leaves what a stop there leaves.
struct Server {
    world: Arc<LevelDBWorldProvider>,
    players: Arc<LevelDBPlayerProvider>,
    takeover: Takeover,
    aside_fails: Arc<AtomicBool>,
    ours_fails: AtomicBool,
    id: Uuid,
    _dir: tempfile::TempDir,
}

struct Failing(Arc<LevelDBWorldProvider>, Arc<AtomicBool>);

#[async_trait]
impl BdsPlayers for Failing {
    async fn find(&self, claim: Claim) -> StorageResult<PlayerOfBds> {
        self.0.find(claim).await
    }

    async fn set_aside(&self, found: FoundPlayer) -> StorageResult<()> {
        if self.1.load(Ordering::Relaxed) {
            return Err(StorageError::Database("the disk is full".into()));
        }
        self.0.set_aside(found).await
    }
}

#[async_trait]
impl PlayerProvider for Server {
    async fn load(&self, uuid: Uuid) -> StorageResult<Option<PlayerData>> {
        self.players.load(uuid).await
    }

    async fn save(&self, uuid: Uuid, data: &PlayerData) -> StorageResult<()> {
        if self.ours_fails.load(Ordering::Relaxed) {
            return Err(StorageError::Database("the disk is full".into()));
        }
        self.players.save(uuid, data).await
    }

    async fn close(&self) -> StorageResult<()> {
        Ok(())
    }
}

impl Server {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let world = Arc::new(LevelDBWorldProvider::open(dir.path().join("world")).unwrap());
        let players = LevelDBPlayerProvider::open(dir.path().join("players")).unwrap();
        let id = put_recorded(&world);
        let aside_fails = Arc::new(AtomicBool::new(false));
        Self {
            takeover: Takeover::new(
                Arc::new(Failing(world.clone(), aside_fails.clone())),
                Arc::new(crate::item::test_support::VANILLA.clone()),
                Arc::new(BlockRegistry::vanilla().clone()),
            ),
            world,
            players: Arc::new(players),
            aside_fails,
            ours_fails: AtomicBool::new(false),
            id,
            _dir: dir,
        }
    }

    /// The player joins, as `accept_join_sequence` does it.
    async fn joins(&self) -> StorageResult<Option<PlayerData>> {
        let ours = self.players.load(UUID).await?;
        let claim = Claim::SelfSigned(self.id);
        self.takeover.at_join(ours, self, UUID, claim).await
    }

    /// Whether BDS would find its player.
    async fn bds_has_it(&self) -> bool {
        let found = self.world.find(Claim::SelfSigned(self.id)).await.unwrap();
        matches!(found, PlayerOfBds::Found(_))
    }

    /// The player leaves with nothing but what `change` makes of `record`.
    async fn leaves(&self, mut record: PlayerData, change: impl FnOnce(&mut PlayerData)) {
        // The record of one who played does not say what it was made from.
        record.from_bds = None;
        change(&mut record);
        self.players.save(UUID, &record).await.unwrap();
    }

    /// Changes the fields of BDS's record.
    fn change(&self, change: impl FnOnce(&mut Compound)) {
        let (_, link, record) = crate::storage::bds_players::tests::recorded();
        let mut fields = fields_of(&record);
        change(&mut fields);
        self.write(&link, &write_record(&fields));
    }

    fn write(&self, link: &[u8], record: &[u8]) {
        let mut batch = bleveldb::WriteBatch::new();
        batch.put(
            &crate::storage::bds_players::tests::record_key(link),
            record,
        );
        self.world.database().write(&batch).unwrap();
    }
}

fn fields_of(record: &[u8]) -> Compound {
    read_record(&without_storage_keys(record)).unwrap()
}

fn sticks(record: &PlayerData) -> u32 {
    record
        .inventory
        .iter()
        .filter(|stack| stack.item_id == "minecraft:stick")
        .map(|stack| u32::from(stack.count))
        .sum()
}

fn item(name: &str, count: i8, slot: i8) -> Tag {
    let mut item = Compound::new();
    item.insert("Name".into(), Tag::String(name.into()));
    item.insert("Count".into(), Tag::Byte(count));
    item.insert("Damage".into(), Tag::Short(0));
    item.insert("Slot".into(), Tag::Byte(slot));
    item.insert("WasPickedUp".into(), Tag::Byte(0));
    Tag::Compound(item)
}

fn put(fields: &mut Compound, list: &str, at: usize, value: Tag) {
    let Some(Tag::List(items)) = fields.get_mut(list) else {
        panic!("{list} is a list");
    };
    if at < items.len() {
        items[at] = value;
    } else {
        items.push(value);
    }
}

/// What BDS 1.26.51 saved of a player is what it joins with here, and BDS's record
/// is out of its place.
#[tokio::test]
async fn a_player_of_bds_joins_with_what_bds_saved() {
    let server = Server::new();
    let record = server.joins().await.unwrap().expect("taken over");
    assert_eq!(sticks(&record), 9);
    assert_eq!(record.inventory[0].count, 9, "in the slot it was in");
    let y = f64::from(-58.379_99_f32);
    assert!(
        (record.position[1] - y).abs() < 1e-4,
        "{:?}",
        record.position
    );
    assert_eq!((record.position[0], record.position[2]), (85.5, 15.5));
    assert_eq!((record.dimension, record.game_mode), (0, 1));
    assert_eq!(
        (record.health, record.max_health, record.food),
        (20.0, 20.0, 20)
    );
    assert_eq!((record.saturation, record.exhaustion), (5.0, 0.0));
    assert_eq!(record.experience, 0);
    assert!((record.experience_progress - 2.0 / 7.0).abs() < 1e-6);
    assert_eq!(record.enchanting_seed, Some(1_574_850_390));
    assert_eq!(record.time_since_rest, 2271);
    assert_eq!(record.unique_id, Some(-4_294_967_295));
    assert_eq!(record.unlocked_recipes.as_ref().map(Vec::len), Some(220));
    assert_eq!(record.screens, ScreenOptions::default());
    assert_eq!((record.spawn_point, record.spawn_bed), (None, None));
    assert_eq!((record.air, record.held_slot), (300, 0));
    assert!(record.effects.is_empty() && record.tags.is_empty());
    assert!(!server.bds_has_it().await);
    // And that is what our database has.
    let stored = server.players.load(UUID).await.unwrap().unwrap();
    assert_eq!(sticks(&stored), 9);
}

/// Taken over once: what the player does with it afterwards is what counts.
#[tokio::test]
async fn a_record_is_taken_over_once() {
    let server = Server::new();
    let record = server.joins().await.unwrap().unwrap();
    server
        .leaves(record, |record| record.inventory.clear())
        .await;
    let again = server.joins().await.unwrap().unwrap();
    assert_eq!(sticks(&again), 0, "the sticks are in a chest now");
}

/// The server stops before our record is on the disk: nothing has happened, and the
/// next join takes everything over.
#[tokio::test]
async fn a_stop_before_ours_is_saved_leaves_bdss_whole() {
    let server = Server::new();
    server.ours_fails.store(true, Ordering::Relaxed);
    assert!(server.joins().await.is_err(), "nobody plays with it");
    assert!(server.bds_has_it().await);
    assert!(server.players.load(UUID).await.unwrap().is_none());

    server.ours_fails.store(false, Ordering::Relaxed);
    assert_eq!(sticks(&server.joins().await.unwrap().unwrap()), 9);
    assert!(!server.bds_has_it().await);
}

/// The server stops between the two writes: the join was not let through, and the
/// next one goes by our record and sets BDS's aside, without reading it again.
#[tokio::test]
async fn a_stop_after_ours_is_saved_doubles_nothing() {
    let server = Server::new();
    server.aside_fails.store(true, Ordering::Relaxed);
    assert!(
        server.joins().await.is_err(),
        "nobody plays while both stand"
    );
    assert!(server.bds_has_it().await);
    let ours = server.players.load(UUID).await.unwrap().unwrap();
    assert_eq!(sticks(&ours), 9);
    // Again and again, it is one record.
    assert!(server.joins().await.is_err());

    server.aside_fails.store(false, Ordering::Relaxed);
    // Not even read: it could say anything by now.
    server.change(|fields| put(fields, "Inventory", 0, item("minecraft:stick", 64, 0)));
    assert_eq!(sticks(&server.joins().await.unwrap().unwrap()), 9);
    assert!(!server.bds_has_it().await);
}

/// The other way round: in the moment after both writes BDS finds nobody, and in
/// every moment before it finds the record as it was. So whichever server opens the
/// world after a stop, one of them has the things.
#[tokio::test]
async fn bds_finds_its_record_whole_or_not_at_all() {
    let server = Server::new();
    let (_, _, record) = crate::storage::bds_players::tests::recorded();
    let stands = async || match server.world.find(Claim::SelfSigned(server.id)).await {
        Ok(PlayerOfBds::Found(found)) => found.record,
        _ => None,
    };
    server.aside_fails.store(true, Ordering::Relaxed);
    let _ = server.joins().await;
    assert_eq!(stands().await.as_ref(), Some(&record));
    server.aside_fails.store(false, Ordering::Relaxed);
    server.joins().await.unwrap();
    assert_eq!(stands().await, None);
}

/// An item nobody knows here stops the whole takeover. The player joins without
/// anything; once the item is known, an empty-handed player gets all of it.
#[tokio::test]
async fn an_unknown_item_stops_the_takeover_until_it_is_known() {
    let server = Server::new();
    server.change(|fields| put(fields, "Inventory", 5, item("pack:ruby", 3, 5)));
    let PlayerOfBds::Found(found) = server
        .world
        .find(Claim::SelfSigned(server.id))
        .await
        .unwrap()
    else {
        panic!("it stands");
    };
    let why = server.takeover.read(&found, UUID).unwrap_err();
    assert!(why.contains("pack:ruby"), "the log names it: {why}");
    assert!(server.joins().await.unwrap().is_none());
    assert!(server.bds_has_it().await);

    // It found something meanwhile: that counts, and BDS's still stands.
    let here = PlayerData {
        uuid: UUID.to_string(),
        ..PlayerData::default()
    };
    let dirt = StoredItemStack {
        item_id: "minecraft:dirt".into(),
        count: 1,
        ..StoredItemStack::default()
    };
    server
        .leaves(here.clone(), |record| record.offhand = dirt)
        .await;
    server.change(|_| ());
    let kept = server.joins().await.unwrap().unwrap();
    assert_eq!((sticks(&kept), kept.offhand.count), (0, 1));
    assert!(server.bds_has_it().await);

    server.leaves(here, |_| ()).await;
    assert_eq!(sticks(&server.joins().await.unwrap().unwrap()), 9);
    assert!(!server.bds_has_it().await);
}

/// A damaged record gives nothing, refuses nobody and stays as it is.
#[tokio::test]
async fn a_damaged_record_is_left_as_it_is() {
    let (_, link, record) = crate::storage::bds_players::tests::recorded();
    let slot = |slot| {
        let mut fields = fields_of(&record);
        put(&mut fields, "Inventory", 1, item("minecraft:dirt", 1, slot));
        write_record(&fields)
    };
    let armour = {
        let mut fields = fields_of(&record);
        put(&mut fields, "Armor", 4, item("minecraft:wolf_armor", 1, 0));
        write_record(&fields)
    };
    let without = {
        let mut fields = fields_of(&record);
        fields.remove("Inventory");
        write_record(&fields)
    };
    let damaged = [
        record[..record.len() / 2].to_vec(),
        [&record[..], b"more"].concat(),
        Vec::new(),
        // Two items in one slot, and one in a slot that is not there.
        slot(0),
        slot(36),
        armour,
        without,
    ];
    for (case, bytes) in damaged.into_iter().enumerate() {
        let server = Server::new();
        server.write(&link, &bytes);
        assert!(server.joins().await.unwrap().is_none(), "case {case}");
        assert!(server.players.load(UUID).await.unwrap().is_none());
        let found = server.world.find(Claim::SelfSigned(server.id)).await;
        let Ok(PlayerOfBds::Found(found)) = found else {
            panic!("case {case}: {found:?}");
        };
        assert_eq!(found.record, Some(bytes), "case {case}");
    }
}

/// With `online_mode` the id of somebody else opens nothing.
#[tokio::test]
async fn nobody_gets_a_record_by_a_self_signed_id_with_online_mode() {
    let server = Server::new();
    let client = ClientData {
        self_signed_id: server.id.to_string(),
        ..ClientData::default()
    };
    let online = claim(true, UUID, &client).unwrap();
    let joined = server.takeover.at_join(None, &server, UUID, online).await;
    assert!(joined.unwrap().is_none());
    assert!(server.bds_has_it().await);
    let offline = claim(false, UUID, &client);
    assert_eq!(offline, Some(Claim::SelfSigned(server.id)));
    assert_eq!(claim(false, UUID, &ClientData::default()), None);
}

/// The numbers of a record are those of a file: they stay within what a player can
/// have. A record that says `operator` gives no rights, for ours has no field for it.
#[tokio::test]
async fn numbers_out_of_bounds_are_brought_into_them() {
    let server = Server::new();
    server.change(|fields| {
        for (name, value) in [
            ("PlayerLevel", Tag::Int(i32::MAX)),
            ("PlayerLevelProgress", Tag::Float(f32::INFINITY)),
            ("SelectedInventorySlot", Tag::Int(-3)),
            ("PlayerGameMode", Tag::Int(77)),
            ("Air", Tag::Short(i16::MIN)),
            ("TimeSinceRest", Tag::Int(-1)),
            ("UniqueID", Tag::Long(0)),
            ("LeftInventoryTabSelection", Tag::Int(-1)),
            (
                "Pos",
                Tag::List(vec![Tag::Float(1e30), Tag::Float(0.0), Tag::Float(0.0)]),
            ),
        ] {
            assert!(fields.insert(name.into(), value).is_some(), "{name}");
        }
    });
    let record = server.joins().await.unwrap().unwrap();
    assert_eq!(
        (record.experience, record.experience_progress),
        (24_791, 0.0)
    );
    assert_eq!((record.held_slot, record.game_mode), (0, 5));
    assert_eq!((record.air, record.time_since_rest), (LOWEST_AIR, 0));
    assert_eq!((record.unique_id, record.place()), (None, None));
    assert_eq!(sticks(&record), 9);
    let stored = serde_json::to_value(&record).unwrap().to_string();
    assert!(!stored.contains("ermission") && !stored.contains("bilities"));
}

/// Armour, offhand, ender chest, cursor and grid each come back in their place; a bed
/// is the respawn point, and one who died comes back there, healthy.
#[tokio::test]
async fn every_place_of_a_player_is_read() {
    let server = Server::new();
    server.change(|fields| {
        put(fields, "Armor", 0, item("minecraft:iron_helmet", 1, 0));
        put(fields, "Armor", 3, item("minecraft:iron_boots", 1, 0));
        put(fields, "Offhand", 0, item("minecraft:shield", 1, 0));
        put(
            fields,
            "EnderChestInventory",
            26,
            item("minecraft:diamond", 64, 26),
        );
        put(fields, "PlayerUIItems", 0, item("minecraft:apple", 2, 0));
        put(
            fields,
            "PlayerUIItems",
            1,
            item("minecraft:oak_planks", 4, 28),
        );
        for (axis, stands, bed) in [("X", 10, 11), ("Y", 64, 64), ("Z", -5, -6)] {
            fields.insert(format!("Spawn{axis}"), Tag::Int(stands));
            fields.insert(format!("SpawnBlockPosition{axis}"), Tag::Int(bed));
        }
        fields.insert("SpawnDimension".into(), Tag::Int(0));
        fields.insert("DimensionId".into(), Tag::Int(1));
        fields.insert("Dead".into(), Tag::Byte(1));
    });
    let record = server.joins().await.unwrap().unwrap();
    let ids = record.armour.each_ref().map(|stack| stack.item_id.as_str());
    assert_eq!(
        ids,
        ["minecraft:iron_helmet", "", "", "minecraft:iron_boots"]
    );
    assert_eq!(record.offhand.item_id, "minecraft:shield");
    assert_eq!(record.ender_chest[26].count, 64);
    assert_eq!(
        (record.cursor.item_id.as_str(), record.cursor.count),
        ("minecraft:apple", 2)
    );
    assert_eq!((record.ui[0].count, record.ui[28].count), (0, 4));
    let bed = standing_in(IVec3::new(10, 64, -5)).to_array();
    assert_eq!(record.spawn_point, Some(bed));
    assert_eq!(record.spawn_bed, Some([11, 64, -6]));
    assert_eq!((record.position, record.dimension), (bed, 0));
    assert_eq!(record.health, 20.0);
}

/// The effects of a record, in the form the mobs of the menagerie have them.
#[tokio::test]
async fn effects_come_over() {
    let server = Server::new();
    server.change(|fields| {
        let mut speed = Compound::new();
        speed.insert("Id".into(), Tag::Byte(1));
        speed.insert("Amplifier".into(), Tag::Byte(1));
        speed.insert("Duration".into(), Tag::Int(400));
        speed.insert("Ambient".into(), Tag::Byte(0));
        speed.insert("ShowParticles".into(), Tag::Byte(1));
        let list = Tag::List(vec![Tag::Compound(speed)]);
        fields.insert("ActiveEffects".into(), list);
    });
    let record = server.joins().await.unwrap().unwrap();
    let speed = StoredEffect {
        id: 1,
        level: 1,
        ticks: 400,
        ambient: false,
        particles: true,
    };
    assert_eq!(record.effects, [speed]);
}
