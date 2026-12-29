//! Takes over the records BDS kept of its players, when a world of BDS is played on
//! here (decision 0162; how an owner does it: `docs/guides/worlds-of-bds.md`).
//!
//! A player who joins without a record of ours gets what BDS saved. Nothing may be
//! there twice, although two databases are written:
//!
//! 1. a mark in the world says which account takes the record over;
//! 2. our record is saved, with the key of BDS's in `taken_from_bds`;
//! 3. BDS's record and its link are set aside in the world, byte for byte, and the mark
//!    goes with them.
//!
//! The join waits until all three are on the disk, before `StartGame`: so nobody sees an
//! empty inventory, and the world has nothing of the player's before 3. After a stop
//! between two of them the same account goes on where it was, and no other gets the
//! record. If one fails the join is refused, and the next one tries again. One takeover
//! runs at a time: without `online_mode` anybody can come under many accounts at once and
//! say the same id each time.
//!
//! A record that cannot be read whole, or that has an item or an effect nobody knows
//! here, stays where it is and gives nothing. The player joins without it, and gets its
//! things at a later join, once it can be read, unless there is something in our record by
//! then ([`has_something`]). What else our record says stays: only items and levels
//! come from BDS's then.
//!
//! What the fields of the record are (BDS 1.26.51, `storage/testdata/
//! bds-1.26.51-player.json`):
//!
//! | Field | Here |
//! |---|---|
//! | `Inventory`, `Armor` (4), `Offhand`, `EnderChestInventory`, `PlayerUIItems`, `SelectedInventorySlot` | taken |
//! | `Pos` (the eyes), `Rotation`, `DimensionId` | taken; of a dead player the respawn point |
//! | `SpawnX/Y/Z`, `SpawnBlockPositionX/Y/Z`, `SpawnDimension` | taken as `SetSpawnPosition` has them |
//! | `PlayerLevel`, `PlayerLevelProgress`, `EnchantmentSeed`, `TimeSinceRest`, `Air`, `HasSeenCredits`, `Tags`, `UniqueID` | taken |
//! | `Attributes`: health, hunger, saturation, exhaustion, absorption | taken; the others follow from rules and effects |
//! | `ActiveEffects`, `recipe_unlocking.unlocked_recipes` | taken |
//! | the layouts and tabs of the inventory and furnace screens | taken |
//! | `PlayerGameMode` | taken, through the server's own rules |
//! | `permissionsLevel`, `playerPermissionsLevel`, `abilities` | **never**: rights are in `permissions.json` (decision 0112) |
//! | `Mainhand` | left: the held stack once more |
//! | the fifth of `Armor` | no player has a place for it: with something in it the record is not taken |
//! | `recipe_unlocking.used_contexts`, `fogCommandStack`, `PortalCooldown`, `SleepTimer`, `FallDistance`, `HurtTime`, `WardenThreat…`, and what every actor has | left; they stay in what is set aside |

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy_ecs::prelude::Component;
use glam::IVec3;
use jolyne::auth::ClientData;
use parking_lot::Mutex;
use tracing::{info, warn};
use uuid::Uuid;
use zuri_nbt::{NBTTag, tag};

use crate::block_entity::{is_no_item, item_from_nbt};
use crate::entity::components::{ENDER_CHEST_SIZE, PLAYER_UI_SIZE};
use crate::entity::mob::persistence::effects;
use crate::entity::player_life::respawn::standing_in;
use crate::item::nbt::{read_world, without_storage_keys};
use crate::registry::{BlockRegistry, ItemRegistry};
use crate::server::game::client_packets::screens::ScreenOptions;
use crate::storage::bds_players::{BdsPlayers, Claim, FoundPlayer, PlayerOfBds};
use crate::storage::{
    LOWEST_AIR, PlayerData, PlayerProvider, StorageResult, StoredItemStack, default_air, nowhere,
};

/// How far out a player can have been.
const FARTHEST: f64 = 30_000_000.0;
/// The most levels of experience, the maximum of `player.level`.
const MOST_LEVELS: i32 = 24_791;
/// `PlayerGameMode` that follows the world's.
const DEFAULT_MODE: u8 = 5;

type Fields = HashMap<String, NBTTag>;

/// What the joins need to take records over.
pub struct Takeover {
    store: Arc<dyn BdsPlayers>,
    items: Arc<ItemRegistry>,
    blocks: Arc<BlockRegistry>,
    /// Held from the look at a record until it is set aside.
    turn: tokio::sync::Mutex<()>,
    /// The self-signed ids whose record nobody could prove to be theirs, which the
    /// log had already. Only ids that have a record come here.
    unproven: Mutex<HashSet<Uuid>>,
}

/// Whose record a login may ask for: with `online_mode` only that of the account it
/// proved, `account`. Without, that of the id the client says, as on BDS.
pub fn claim(online_mode: bool, account: Uuid, client: &ClientData) -> Option<Claim> {
    let self_signed = Uuid::parse_str(&client.self_signed_id).ok();
    if online_mode {
        Some(Claim::Account {
            proven: account,
            self_signed,
        })
    } else {
        self_signed.map(Claim::SelfSigned)
    }
}

/// The keys of the records of BDS a player was given; saved with it.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct TakenFromBds(pub Vec<String>);

/// Whether `record` has anything a player earns: something in any slot, or experience.
fn has_something(record: &PlayerData) -> bool {
    let one = [&record.offhand, &record.cursor];
    record.experience > 0
        || record.experience_progress > 0.0
        || (record.inventory.iter())
            .chain(&record.armour)
            .chain(&record.ender_chest)
            .chain(&record.ui)
            .chain(one)
            .any(|stack| stack.count > 0 && !stack.item_id.is_empty())
}

/// `ours`, which has nothing ([`has_something`]), with the things and levels of `bds`.
fn with_things_of(ours: PlayerData, bds: PlayerData) -> PlayerData {
    PlayerData {
        inventory: bds.inventory,
        armour: bds.armour,
        offhand: bds.offhand,
        cursor: bds.cursor,
        ui: bds.ui,
        ender_chest: bds.ender_chest,
        experience: bds.experience,
        experience_progress: bds.experience_progress,
        ..ours
    }
}

/// An id a client signs for itself, short: who has it whole can come as that player.
fn short(id: Uuid) -> String {
    let id = id.hyphenated().to_string();
    format!("{}...", &id[..8])
}

impl Takeover {
    pub fn new(
        store: Arc<dyn BdsPlayers>,
        items: Arc<ItemRegistry>,
        blocks: Arc<BlockRegistry>,
    ) -> Self {
        Self {
            store,
            items,
            blocks,
            turn: tokio::sync::Mutex::new(()),
            unproven: Mutex::default(),
        }
    }

    /// The record `uuid` joins with: `ours`, or what BDS has of `claim`. An error
    /// means that BDS's record may still stand although ours was made from it: the
    /// join must not go on.
    pub async fn at_join(
        &self,
        ours: Option<PlayerData>,
        provider: &dyn PlayerProvider,
        uuid: Uuid,
        claim: Claim,
    ) -> StorageResult<Option<PlayerData>> {
        // Most have none, and wait for nobody.
        if !matches!(self.find(uuid, claim).await, Some(PlayerOfBds::Found(_))) {
            return Ok(ours);
        }
        // Read again: whoever had the turn before may have taken it.
        let _turn = self.turn.lock().await;
        let Some(PlayerOfBds::Found(found)) = self.find(uuid, claim).await else {
            return Ok(ours);
        };
        let key = found.name();
        if let Some(ours) = ours
            .as_ref()
            .filter(|ours| ours.taken_from_bds.contains(&key))
        {
            info!(%uuid, key, "The player was given this record of BDS before; setting it aside");
            self.store.set_aside(found).await?;
            return Ok(Some(ours.clone()));
        }
        if let Some(account) = found.begun_by.filter(|account| *account != uuid) {
            warn!(
                %uuid,
                %account,
                key,
                "BDS's record of the player goes to another account, whose takeover the \
                 server's stop broke off: nobody else gets it"
            );
            return Ok(ours);
        }
        if ours.as_ref().is_some_and(has_something) {
            warn!(
                %uuid,
                key,
                "BDS has a record of the player in this world that was not taken over, and the \
                 player has things or levels here already: those count. To get BDS's instead, \
                 the player leaves with nothing in inventory and ender chest and without \
                 experience, and joins again"
            );
            return Ok(ours);
        }
        let record = match self.read(&found, uuid) {
            Ok(record) => record,
            Err(why) => {
                warn!(
                    %uuid,
                    key,
                    "BDS's record of the player is not taken over: {why}. It stays as it is, and \
                     the player joins without it. Once this is mended, the player gets its things \
                     at the next join, if it has nothing here then"
                );
                return Ok(ours);
            }
        };
        let had_one = ours.is_some();
        let mut record = match ours {
            Some(ours) => with_things_of(ours, record),
            None => record,
        };
        record.taken_from_bds.push(key.clone());
        self.store.begin(&found, uuid).await?;
        provider.save_to_disk(uuid, &record).await?;
        self.store.set_aside(found).await?;
        if had_one {
            info!(
                %uuid,
                key,
                "Took the things and levels of BDS's record of the player over, and set it \
                 aside in the world. The player was here before: its place, spawn point, tags, \
                 recipes, scores, health and effects stay those of here"
            );
        } else {
            info!(%uuid, key, "Took over BDS's record of the player, and set it aside in the world");
        }
        Ok(Some(record))
    }

    /// What there is of `claim`; `None` when that cannot be said, which costs the player
    /// what it was to get and nothing it has.
    async fn find(&self, uuid: Uuid, claim: Claim) -> Option<PlayerOfBds> {
        match self.store.find(claim).await {
            Ok(PlayerOfBds::Unproven) => {
                self.say_unproven(claim);
                Some(PlayerOfBds::Unproven)
            }
            Ok(found) => Some(found),
            Err(error) => {
                warn!(%uuid, %error, "BDS's record of the player cannot be looked up; it stays as it is");
                None
            }
        }
    }

    fn say_unproven(&self, claim: Claim) {
        let Claim::Account {
            self_signed: Some(id),
            ..
        } = claim
        else {
            return;
        };
        if self.unproven.lock().insert(id) {
            warn!(
                id = short(id),
                "The world has a record of BDS under an id that a client signs for itself. With \
                 `online_mode` that proves nothing, so nobody gets it"
            );
        }
    }

    /// `found` as a record of ours, or why it is none.
    fn read(&self, found: &FoundPlayer, uuid: Uuid) -> Result<PlayerData, String> {
        let bytes = found.record.as_ref().ok_or("it is not there")?;
        let bytes: Cow<'_, [u8]> = without_storage_keys(bytes);
        let mut rest = &bytes[..];
        let NBTTag::Compound(tag::Compound(fields)) =
            read_world(&mut rest).map_err(|error| error.to_string())?
        else {
            return Err("it is no compound".into());
        };
        if !rest.is_empty() {
            return Err("something follows it".into());
        }
        let mut record = self.record(&Reader(&fields))?;
        record.uuid = uuid.to_string();
        if let Some(unknown) = record.effects.iter().find(|effect| !effect.is_known()) {
            return Err(format!(
                "it has effect {}, which this server does not know",
                unknown.id
            ));
        }
        record.mend();
        record.validate(uuid).map_err(|error| error.to_string())?;
        Ok(record)
    }

    fn record(&self, fields: &Reader<'_>) -> Result<PlayerData, String> {
        let attributes = fields.attributes()?;
        let attribute = |name: &str, new: f32| {
            let value = attributes.get(name).map_or(new, |(current, _)| *current);
            if value.is_finite() { value } else { new }
        };
        let max_health = attributes
            .get("minecraft:health")
            .map_or(20.0, |(_, max)| *max)
            .clamp(1.0, 1024.0);
        let health = attribute("minecraft:health", max_health);
        let dead = fields.flag("Dead")? || health <= 0.0;
        let spawn = fields.spawn()?;
        let position = if dead { None } else { Some(fields.position()?) };
        let mut armour = self.stacks(fields, "Armor", Slots::InOrder(5))?;
        let body = armour.pop().expect("five slots");
        if body.count > 0 {
            return Err(format!("it wears {} where no player can", body.item_id));
        }
        let mode = fields.int("PlayerGameMode")?.map(u8::try_from);
        let held = fields.int("SelectedInventorySlot")?.map(u8::try_from);
        let new = PlayerData::default();
        Ok(PlayerData {
            // One who died comes back at its respawn point, as one that leaves us does.
            position: match (position, spawn.point) {
                (Some(position), _) => position,
                (None, Some(point)) => point,
                (None, None) => nowhere(),
            },
            dimension: if dead {
                spawn.dimension
            } else {
                fields.int("DimensionId")?.unwrap_or(0)
            },
            rotation: fields.rotation()?,
            game_mode: match mode {
                Some(Ok(mode @ (0 | 1 | 2 | 6))) => mode,
                _ => DEFAULT_MODE,
            },
            max_health,
            health: if dead {
                max_health
            } else {
                health.min(max_health)
            },
            food: if dead {
                new.food
            } else {
                attribute("minecraft:player.hunger", 20.0).clamp(0.0, 20.0) as i32
            },
            saturation: if dead {
                new.saturation
            } else {
                attribute("minecraft:player.saturation", new.saturation).clamp(0.0, 20.0)
            },
            exhaustion: if dead {
                0.0
            } else {
                attribute("minecraft:player.exhaustion", 0.0).clamp(0.0, 20.0)
            },
            absorption: if dead {
                0.0
            } else {
                attribute("minecraft:absorption", 0.0)
            },
            effects: if dead {
                Vec::new()
            } else {
                effects::read(fields.0).map_err(|error| error.to_string())?
            },
            experience: fields
                .int("PlayerLevel")?
                .unwrap_or(0)
                .clamp(0, MOST_LEVELS),
            experience_progress: fields
                .float("PlayerLevelProgress")?
                .filter(|progress| progress.is_finite())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0),
            inventory: self.stacks(fields, "Inventory", Slots::Numbered(36))?,
            armour: armour.try_into().expect("four of five slots"),
            offhand: self.stacks(fields, "Offhand", Slots::InOrder(1))?.remove(0),
            // The cursor is a slot of its own in our record.
            cursor: StoredItemStack::default(),
            ui: Vec::new(),
            ender_chest: self.stacks(
                fields,
                "EnderChestInventory",
                Slots::Numbered(ENDER_CHEST_SIZE),
            )?,
            held_slot: match held {
                Some(Ok(slot @ 0..=8)) => slot,
                _ => 0,
            },
            spawn_point: spawn.point,
            spawn_bed: spawn.bed,
            spawn_anchor: spawn.anchor,
            spawn_dimension: if spawn.anchor.is_some() {
                spawn.dimension
            } else {
                0
            },
            tags: fields.strings("Tags")?,
            unlocked_recipes: match fields.compound("recipe_unlocking")? {
                Some(unlocking) => Some(unlocking.strings("unlocked_recipes")?),
                None => None,
            },
            unique_id: fields.long("UniqueID")?.filter(|id| !matches!(id, 0 | -1)),
            air: match fields.short("Air")? {
                Some(air) if !dead => air.clamp(LOWEST_AIR, default_air()),
                _ => default_air(),
            },
            enchanting_seed: fields.int("EnchantmentSeed")?.map(|seed| seed as u32),
            time_since_rest: match fields.int("TimeSinceRest")? {
                Some(ticks) if !dead => ticks.max(0) as u32,
                _ => 0,
            },
            screens: fields.screens()?,
            seen_credits: fields.flag("HasSeenCredits")?,
            ..new
        }
        .with_ui(self.stacks(fields, "PlayerUIItems", Slots::Numbered(PLAYER_UI_SIZE))?))
    }

    /// The stacks of the list `name`, one for each of its slots.
    fn stacks(
        &self,
        fields: &Reader<'_>,
        name: &str,
        slots: Slots,
    ) -> Result<Vec<StoredItemStack>, String> {
        let (Slots::Numbered(size) | Slots::InOrder(size)) = slots;
        let mut out = vec![StoredItemStack::default(); size];
        for (at, entry) in fields.list(name)?.iter().enumerate() {
            let NBTTag::Compound(entry) = entry else {
                return Err(format!("{name} is no list of items"));
            };
            let entry_fields = Reader(&entry.0);
            let slot = match slots {
                Slots::InOrder(_) => at,
                Slots::Numbered(_) => usize::from(
                    entry_fields
                        .byte("Slot")?
                        .ok_or_else(|| format!("an item of {name} has no slot"))?,
                ),
            };
            let count = entry_fields.byte("Count")?.unwrap_or(0);
            let item = entry_fields.string("Name")?.unwrap_or_default();
            if count == 0 || is_no_item(&entry.0) || item == "minecraft:air" {
                continue;
            }
            // Before 1.6 an item had a number for its name.
            let item = match entry.0.get("id") {
                Some(NBTTag::Short(number)) if item.is_empty() => number.0.to_string(),
                _ => item.to_owned(),
            };
            // An item inside another one, in a shulker box, stays in that one's data
            // with its name, known or not.
            let stack = item_from_nbt(entry, &self.items, &self.blocks)
                .filter(|stack| stack.item().is_some_and(|item| !item.is_only_kept()))
                .ok_or_else(|| {
                    format!("its {name} has {item:?}, which this server does not know")
                })?;
            let stack = StoredItemStack::from(&stack);
            // What our own record could not give back must not get into one.
            stack
                .clone()
                .restore(&self.items)
                .map_err(|error| error.to_string())?;
            match out.get_mut(slot) {
                Some(free) if free.count == 0 => *free = stack,
                _ => {
                    return Err(format!(
                        "its {name} has {item:?} in slot {slot}, which is taken or none"
                    ));
                }
            }
        }
        Ok(out)
    }
}

/// How the stacks of a list name their slots, and how many there are.
#[derive(Clone, Copy)]
enum Slots {
    /// By their `Slot`.
    Numbered(usize),
    InOrder(usize),
}

impl PlayerData {
    /// With the stacks of BDS's UI container; the cursor is its first.
    fn with_ui(mut self, mut ui: Vec<StoredItemStack>) -> Self {
        self.cursor = std::mem::take(&mut ui[crate::entity::components::CURSOR_SLOT]);
        if ui.iter().any(|stack| stack.count > 0) {
            self.ui = ui;
        }
        self
    }
}

/// Where a player comes back.
#[derive(Default)]
struct Spawn {
    point: Option<[f64; 3]>,
    bed: Option<[i32; 3]>,
    anchor: Option<[i32; 3]>,
    dimension: i32,
}

/// Fields of a record: one that is missing is `None`, one of another type an error.
struct Reader<'a>(&'a Fields);

macro_rules! numbers {
    ($($name:ident: $tag:ident -> $number:ty),+ $(,)?) => {$(
        fn $name(&self, name: &str) -> Result<Option<$number>, String> {
            match self.0.get(name) {
                None => Ok(None),
                Some(NBTTag::$tag(value)) => Ok(Some(value.0)),
                Some(_) => Err(wrong(name)),
            }
        }
    )+};
}

fn wrong(name: &str) -> String {
    format!("its {name} has another type than in the records of BDS 1.26.51")
}

impl<'a> Reader<'a> {
    numbers!(byte: Byte -> u8, short: Short -> i16, int: Int -> i32, long: Long -> i64, float: Float -> f32);

    fn flag(&self, name: &str) -> Result<bool, String> {
        Ok(self.byte(name)?.unwrap_or(0) != 0)
    }

    fn string(&self, name: &str) -> Result<Option<&'a str>, String> {
        match self.0.get(name) {
            None => Ok(None),
            Some(NBTTag::String(value)) => Ok(Some(&value.0)),
            Some(_) => Err(wrong(name)),
        }
    }

    fn compound(&self, name: &str) -> Result<Option<Reader<'a>>, String> {
        match self.0.get(name) {
            None => Ok(None),
            Some(NBTTag::Compound(value)) => Ok(Some(Reader(&value.0))),
            Some(_) => Err(wrong(name)),
        }
    }

    /// Every record has its lists, also empty ones.
    fn list(&self, name: &str) -> Result<&'a [NBTTag], String> {
        match self.0.get(name) {
            None => Err(format!("it has no {name}")),
            Some(NBTTag::List(value)) => Ok(&value.0),
            Some(_) => Err(wrong(name)),
        }
    }

    fn strings(&self, name: &str) -> Result<Vec<String>, String> {
        self.list(name)?
            .iter()
            .map(|value| match value {
                NBTTag::String(value) => Ok(value.0.to_string()),
                _ => Err(wrong(name)),
            })
            .collect()
    }

    fn floats<const N: usize>(&self, name: &str) -> Result<[f32; N], String> {
        let list = self.list(name)?;
        let mut out = [0.0; N];
        if list.len() != N {
            return Err(wrong(name));
        }
        for (out, value) in out.iter_mut().zip(list) {
            match value {
                NBTTag::Float(value) => *out = value.0,
                _ => return Err(wrong(name)),
            }
        }
        Ok(out)
    }

    fn position(&self) -> Result<[f64; 3], String> {
        let at = self.floats::<3>("Pos")?.map(f64::from);
        let there = at.iter().all(|n| n.abs() <= FARTHEST);
        Ok(if there { at } else { nowhere() })
    }

    /// Yaw and pitch, in BDS's record as in ours.
    fn rotation(&self) -> Result<[f32; 2], String> {
        self.floats("Rotation")
    }

    /// The current value and the maximum of each attribute.
    fn attributes(&self) -> Result<HashMap<&'a str, (f32, f32)>, String> {
        let mut out = HashMap::new();
        for attribute in self.list("Attributes")? {
            let NBTTag::Compound(attribute) = attribute else {
                return Err(wrong("Attributes"));
            };
            let attribute = Reader(&attribute.0);
            let value = (
                attribute.string("Name")?,
                attribute.float("Current")?,
                attribute.float("Max")?,
            );
            let (Some(name), Some(current), Some(max)) = value else {
                return Err(wrong("Attributes"));
            };
            if max.is_finite() {
                out.insert(name, (current, max));
            }
        }
        Ok(out)
    }

    /// `i32::MIN` stands for no block, as in `SetSpawnPosition`, whose fields these
    /// are: where the player stands, and the bed or respawn anchor that set it. A bed
    /// sets a point in the overworld only, an anchor in the nether only.
    fn spawn(&self) -> Result<Spawn, String> {
        let block = |names: [&str; 3]| -> Result<Option<IVec3>, String> {
            let mut at = [i32::MIN; 3];
            for (at, name) in at.iter_mut().zip(names) {
                *at = self.int(name)?.unwrap_or(i32::MIN);
            }
            let there = at.iter().all(|n| f64::from(*n).abs() <= FARTHEST);
            Ok(there.then(|| IVec3::from_array(at)))
        };
        let stands = block(["SpawnX", "SpawnY", "SpawnZ"])?;
        let set_by = block([
            "SpawnBlockPositionX",
            "SpawnBlockPositionY",
            "SpawnBlockPositionZ",
        ])?
        .map(|block| block.to_array());
        let point = stands.map(|block| standing_in(block).to_array());
        Ok(match (point, self.int("SpawnDimension")?, set_by) {
            (Some(_), Some(0), bed) => Spawn {
                point,
                bed,
                ..Spawn::default()
            },
            (Some(_), Some(1), Some(_)) => Spawn {
                point,
                anchor: set_by,
                dimension: 1,
                bed: None,
            },
            _ => Spawn::default(),
        })
    }

    fn screens(&self) -> Result<ScreenOptions, String> {
        let number = |name: &str| Ok::<_, String>(self.int(name)?.unwrap_or(0));
        let furnace = |kind: &str| {
            Ok::<_, String>((
                number(&format!("Left{kind}TabSelection"))?,
                self.flag(&format!("{kind}Filtering"))?,
                number(&format!("{kind}Layout"))?,
            ))
        };
        Ok(ScreenOptions::from_record(
            (
                number("LeftInventoryTabSelection")?,
                number("RightInventoryTabSelection")?,
                self.flag("InventoryFiltering")?,
                number("InventoryLayout")?,
                number("CraftingLayout")?,
            ),
            [
                furnace("Furnace")?,
                furnace("BlastFurnace")?,
                furnace("Smoker")?,
            ],
        ))
    }
}

#[cfg(test)]
mod tests;
