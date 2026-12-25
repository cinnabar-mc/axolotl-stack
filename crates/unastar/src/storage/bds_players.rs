//! The players' records BDS keeps in the database of a world, for
//! [`crate::server::bds_players`] (decision 0162).
//!
//! BDS 1.26.51 finds a player by a link, `player_<id>`, whose `ServerId` is the key of
//! the record, `player_server_<uuid>`. For a client without an account the id is the
//! `SelfSignedId` it sends. A record that was taken over is not deleted: it moves,
//! byte for byte and with its link, to keys of ours that BDS does not look at.

use async_trait::async_trait;
use bleveldb::WriteBatch;
use tokio::task;
use uuid::Uuid;

use super::LevelDBWorldProvider;
use super::level::nbt::{CompoundExt, read_record};
use super::leveldb::Database;
use super::provider::{StorageError, StorageResult};

const LINK: &str = "player_";
const RECORD: &str = "player_server_";
/// Before the keys of what was taken over. Several of one player are told apart by a
/// number behind the key.
const TAKEN: &str = "unastar_taken_";
/// The most records of one player set aside: a world that goes to BDS and back makes
/// one each time.
const MOST_TAKEN: u32 = 1_000;
/// Before the key of a record that is being taken over, with the account it goes to.
const TAKING: &str = "unastar_taking_";

/// Whose record is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// The id the client signed for itself. Any client can send any: this is for
    /// servers without `online_mode`, where BDS goes by it too.
    SelfSigned(Uuid),
    /// The account the login proved, with the self-signed id only to say that there
    /// is a record which cannot be given out by it.
    Account {
        proven: Uuid,
        self_signed: Option<Uuid>,
    },
}

/// A record of BDS and where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundPlayer {
    link_key: Vec<u8>,
    link: Vec<u8>,
    record_key: Vec<u8>,
    /// The record as BDS wrote it, unless the link names one that is not there.
    pub record: Option<Vec<u8>>,
    /// The account whose takeover of it began and did not end: the server stopped.
    pub begun_by: Option<Uuid>,
}

impl FoundPlayer {
    /// The key of the record, for the log.
    pub fn name(&self) -> String {
        String::from_utf8_lossy(&self.record_key).into_owned()
    }
}

/// What is there for a [`Claim`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerOfBds {
    None,
    Found(FoundPlayer),
    /// There is a record under the self-signed id, which proves nothing here.
    Unproven,
}

/// A world that may have players' records of BDS.
#[async_trait]
pub trait BdsPlayers: Send + Sync + 'static {
    async fn find(&self, claim: Claim) -> StorageResult<PlayerOfBds>;

    /// Says that `account` takes the record over, before it has anything of it. It is on
    /// the disk when this returns; until [`Self::set_aside`] no other account gets it.
    async fn begin(&self, found: &FoundPlayer, account: Uuid) -> StorageResult<()>;

    /// Moves the record and its link out of the way of BDS, in one write that is on
    /// the disk when this returns. An error when they are not what was `found` any more.
    async fn set_aside(&self, found: FoundPlayer) -> StorageResult<()>;
}

/// The key of the link of an account the login proved. Not known yet: no record of a
/// player who was signed in was seen (`openspec/changes/players-of-bds`, task 1.2).
/// Until then nobody gets a record with `online_mode`.
fn account_link(_proven: Uuid) -> Option<Vec<u8>> {
    None
}

fn self_signed_link(id: Uuid) -> Vec<u8> {
    format!("{LINK}{}", id.hyphenated()).into_bytes()
}

fn read(db: &Database, claim: Claim) -> StorageResult<PlayerOfBds> {
    let link_key = match claim {
        Claim::SelfSigned(id) => Some(self_signed_link(id)),
        Claim::Account { proven, .. } => account_link(proven),
    };
    if let Some(link_key) = link_key
        && let Some(link) = db.get(&link_key)?
    {
        let damaged = |why: String| {
            StorageError::Deserialization(format!("{}: {why}", String::from_utf8_lossy(&link_key)))
        };
        let fields = read_record(&link).map_err(|error| damaged(error.to_string()))?;
        let record_key = fields
            .string("ServerId")
            .map_err(|error| damaged(error.to_string()))?;
        // Only ever a player's record: the link is read from a file anybody may
        // have made.
        if !record_key.starts_with(RECORD) {
            return Err(damaged(format!("names {record_key:?}, no player")));
        }
        let record_key = record_key.as_bytes().to_vec();
        let begun_by = match db.get(&taking_key(&record_key))? {
            None => None,
            Some(account) => {
                let account = std::str::from_utf8(&account).ok();
                let account = account.and_then(|text| Uuid::parse_str(text).ok());
                Some(
                    account
                        .ok_or_else(|| damaged("an account that is none took it over".into()))?,
                )
            }
        };
        return Ok(PlayerOfBds::Found(FoundPlayer {
            record: db.get(&record_key)?,
            begun_by,
            link_key,
            link,
            record_key,
        }));
    }
    if let Claim::Account {
        self_signed: Some(id),
        ..
    } = claim
        && db.get(&self_signed_link(id))?.is_some()
    {
        return Ok(PlayerOfBds::Unproven);
    }
    Ok(PlayerOfBds::None)
}

fn taking_key(record_key: &[u8]) -> Vec<u8> {
    [TAKING.as_bytes(), record_key].concat()
}

/// Whether both still stand as they were read.
fn unchanged(db: &Database, found: &FoundPlayer) -> StorageResult<()> {
    let link = db.get(&found.link_key)?;
    if link.as_ref() == Some(&found.link) && db.get(&found.record_key)? == found.record {
        return Ok(());
    }
    let name = found.name();
    Err(StorageError::Database(format!(
        "{name} is not what it was when it was read"
    )))
}

fn begin(db: &Database, found: &FoundPlayer, account: Uuid) -> StorageResult<()> {
    unchanged(db, found)?;
    let mut batch = WriteBatch::new();
    let account = account.hyphenated().to_string();
    batch.put(&taking_key(&found.record_key), account.as_bytes());
    db.write_to_disk(&batch)
}

fn aside(db: &Database, found: &FoundPlayer) -> StorageResult<()> {
    unchanged(db, found)?;
    let key = |key: &[u8], number: u32| {
        let mut out = TAKEN.as_bytes().to_vec();
        out.extend(key);
        if number > 0 {
            out.extend(format!("_{number}").into_bytes());
        }
        out
    };
    let mut number = 0;
    while db.get(&key(&found.link_key, number))?.is_some()
        || db.get(&key(&found.record_key, number))?.is_some()
    {
        number += 1;
        if number >= MOST_TAKEN {
            return Err(StorageError::Database(format!(
                "{} was set aside {MOST_TAKEN} times already",
                found.name()
            )));
        }
    }
    let mut batch = WriteBatch::new();
    batch.put(&key(&found.link_key, number), &found.link);
    batch.delete(&found.link_key);
    if let Some(record) = &found.record {
        batch.put(&key(&found.record_key, number), record);
        batch.delete(&found.record_key);
    }
    batch.delete(&taking_key(&found.record_key));
    db.write_to_disk(&batch)
}

#[async_trait]
impl BdsPlayers for LevelDBWorldProvider {
    async fn find(&self, claim: Claim) -> StorageResult<PlayerOfBds> {
        let db = self.database();
        task::spawn_blocking(move || read(&db, claim))
            .await
            .map_err(|error| StorageError::Database(format!("Join error: {error}")))?
    }

    async fn begin(&self, found: &FoundPlayer, account: Uuid) -> StorageResult<()> {
        let (db, found) = (self.database(), found.clone());
        task::spawn_blocking(move || begin(&db, &found, account))
            .await
            .map_err(|error| StorageError::Database(format!("Join error: {error}")))?
    }

    async fn set_aside(&self, found: FoundPlayer) -> StorageResult<()> {
        let db = self.database();
        task::spawn_blocking(move || aside(&db, &found))
            .await
            .map_err(|error| StorageError::Database(format!("Join error: {error}")))?
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A player as BDS 1.26.51 saved it: its self-signed id, the link and the record.
    pub(crate) type Recorded = (Uuid, Vec<u8>, Vec<u8>);

    #[derive(serde::Deserialize)]
    struct Hex {
        self_signed_id: String,
        link: String,
        record: String,
    }

    impl Hex {
        fn read(&self) -> Recorded {
            let unhex = |text: &str| {
                (0..text.len())
                    .step_by(2)
                    .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
                    .collect::<Vec<u8>>()
            };
            (
                self.self_signed_id.parse().unwrap(),
                unhex(&self.link),
                unhex(&self.record),
            )
        }
    }

    /// An operator in creative mode with nine sticks.
    pub(crate) fn recorded() -> Recorded {
        let bds: Hex =
            serde_json::from_str(include_str!("testdata/bds-1.26.51-player.json")).unwrap();
        bds.read()
    }

    /// One who carries everything and has slept in a bed, one with little and a
    /// `/spawnpoint`, and one with a respawn anchor.
    pub(crate) fn three() -> [Recorded; 3] {
        #[derive(serde::Deserialize)]
        struct Three {
            full: Hex,
            guest: Hex,
            anchor: Hex,
        }
        let bds: Three =
            serde_json::from_str(include_str!("testdata/bds-1.26.51-players.json")).unwrap();
        [bds.full, bds.guest, bds.anchor].map(|player| player.read())
    }

    /// The key of the record the recorded link names.
    pub(crate) fn record_key(link: &[u8]) -> Vec<u8> {
        let link = read_record(link).unwrap();
        link.string("ServerId").unwrap().as_bytes().to_vec()
    }

    /// Puts `player` into `world` as BDS has it.
    pub(crate) fn put(world: &LevelDBWorldProvider, player: Recorded) -> Uuid {
        let (id, link, record) = player;
        let mut batch = WriteBatch::new();
        batch.put(&self_signed_link(id), &link);
        batch.put(&record_key(&link), &record);
        world.database().write(&batch).unwrap();
        id
    }

    #[tokio::test]
    async fn a_record_is_set_aside_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let world = LevelDBWorldProvider::open(dir.path()).unwrap();
        let (id, link, record) = recorded();
        // Twice, as a world does that goes to BDS and back.
        for number in ["", "_1"] {
            put(&world, recorded());
            let PlayerOfBds::Found(found) = world.find(Claim::SelfSigned(id)).await.unwrap() else {
                panic!("it is there");
            };
            assert_eq!(found.record.as_ref(), Some(&record));
            world.set_aside(found).await.unwrap();
            let gone = world.find(Claim::SelfSigned(id)).await.unwrap();
            assert_eq!(gone, PlayerOfBds::None);
            let db = world.database();
            let key = |key: Vec<u8>| {
                [TAKEN.as_bytes().to_vec(), key, number.as_bytes().to_vec()].concat()
            };
            assert_eq!(
                db.get(&key(self_signed_link(id))).unwrap(),
                Some(link.clone())
            );
            assert_eq!(
                db.get(&key(record_key(&link))).unwrap(),
                Some(record.clone())
            );
        }
    }

    /// What was read before somebody else set it aside, or changed it, is not set aside
    /// once more, and nobody begins with it.
    #[tokio::test]
    async fn what_is_not_there_any_more_is_not_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let world = LevelDBWorldProvider::open(dir.path()).unwrap();
        let id = put(&world, recorded());
        let read = async || match world.find(Claim::SelfSigned(id)).await.unwrap() {
            PlayerOfBds::Found(found) => found,
            other => panic!("{other:?}"),
        };
        let (first, second) = (read().await, read().await);
        world.set_aside(first).await.unwrap();
        assert!(world.begin(&second, Uuid::from_u128(1)).await.is_err());
        assert!(world.set_aside(second).await.is_err());

        put(&world, recorded());
        let found = read().await;
        let mut batch = WriteBatch::new();
        batch.put(&found.record_key, b"another");
        world.database().write(&batch).unwrap();
        assert!(world.set_aside(found).await.is_err());
        assert_eq!(read().await.record.as_deref(), Some(&b"another"[..]));
    }

    /// Whose takeover began is known after a stop, until the record is set aside.
    #[tokio::test]
    async fn a_takeover_that_began_names_its_account() {
        let dir = tempfile::tempdir().unwrap();
        let (id, account) = (recorded().0, Uuid::from_u128(9));
        let begun = async |world: &LevelDBWorldProvider| match world
            .find(Claim::SelfSigned(id))
            .await
            .unwrap()
        {
            PlayerOfBds::Found(found) => found,
            other => panic!("{other:?}"),
        };
        {
            let world = LevelDBWorldProvider::open(dir.path()).unwrap();
            put(&world, recorded());
            let found = begun(&world).await;
            assert_eq!(found.begun_by, None);
            world.begin(&found, account).await.unwrap();
        }
        let world = LevelDBWorldProvider::open(dir.path()).unwrap();
        let found = begun(&world).await;
        assert_eq!(found.begun_by, Some(account));
        world.set_aside(found).await.unwrap();
        put(&world, recorded());
        assert_eq!(begun(&world).await.begun_by, None);
    }

    /// With `online_mode` the id a client signs for itself opens nothing, whoever
    /// sends it.
    #[tokio::test]
    async fn a_self_signed_id_proves_nothing_with_online_mode() {
        let dir = tempfile::tempdir().unwrap();
        let world = LevelDBWorldProvider::open(dir.path()).unwrap();
        let id = put(&world, recorded());
        for proven in [Uuid::from_u128(1), id] {
            let claim = Claim::Account {
                proven,
                self_signed: Some(id),
            };
            assert_eq!(world.find(claim).await.unwrap(), PlayerOfBds::Unproven);
        }
        let stranger = Claim::SelfSigned(Uuid::from_u128(2));
        assert_eq!(world.find(stranger).await.unwrap(), PlayerOfBds::None);
    }

    /// A link is read from a file: it names a player's record or nothing.
    #[tokio::test]
    async fn a_link_to_something_else_is_refused() {
        use crate::storage::level::nbt::{Compound, Tag, write_record};
        let dir = tempfile::tempdir().unwrap();
        let world = LevelDBWorldProvider::open(dir.path()).unwrap();
        let id = Uuid::from_u128(3);
        let mut link = Compound::new();
        link.insert("ServerId".into(), Tag::String("scoreboard".into()));
        let mut batch = WriteBatch::new();
        batch.put(&self_signed_link(id), &write_record(&link));
        world.database().write(&batch).unwrap();
        assert!(world.find(Claim::SelfSigned(id)).await.is_err());
    }
}
