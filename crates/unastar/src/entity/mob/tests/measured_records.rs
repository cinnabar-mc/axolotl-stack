//! Every mob against the actor records BDS 1.26.51 saved
//! (`unastar-data/data/measured/mobs/records.json`), what its spawns draw by
//! lot (`draws.json`) and how often its viewers hear of it (`cadence.json`),
//! made by `tools/bds-sweep/census_tables.py`.
//!
//! A record says which component groups the actor had, and which attributes
//! and looks came of them. Loaded here, the same groups have to give the same.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use serde::Deserialize;
use serde_json::{Map, Value};
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::facets::{Arena, SURFACE, arena_of, floor};
use super::hostile::native;
use crate::entity::components::{GameMode, Health, Position, RuntimeId, Velocity};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::attributes::{FollowRange, KnockbackResistance};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{AttackConfig, TeleportConfig};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::world::rules::Difficulty;

/// `<record>: <what>` of every difference that waits for its lane; see
/// `docs/research/differences-found.md`.
const OPEN: &[&str] = &[
    // The records are of 1.26.51; the pack of 1.26.70 lets both hit harder.
    "elder_guardian, plain: groups, attack Some(8.0), BDS Some(5.0)",
    "elder_guardian, young: groups, attack Some(8.0), BDS Some(5.0)",
    "guardian, plain: groups, attack Some(6.0), BDS Some(5.0)",
    "guardian, young: groups, attack Some(6.0), BDS Some(5.0)",
    // BDS saves both, ours takes the pack's boundless health for its own.
    "npc, named: groups, health Some(3.4028234663852886e38), BDS Some(20.0)",
    "npc, plain: groups, health Some(3.4028234663852886e38), BDS Some(20.0)",
    "npc, young: groups, health Some(3.4028234663852886e38), BDS Some(20.0)",
    // The small cube counts as a young one.
    "sulfur_cube, young: groups, IsBaby Some(0.0), BDS Some(1.0)",
    "sulfur_cube, young: back, IsBaby Byte(Byte(0)), BDS Byte(Byte(1))",
    // BDS keeps the same group twice, we once.
    "a bee that left its hive: back, definitions, 6 entries, BDS 7",
    "cat, young: back, definitions, 4 entries, BDS 3",
    "cave_spider, plain: back, definitions, 4 entries, BDS 5",
    // An empty box is saved slot by slot here.
    "command_block_minecart, plain: back, ChestItems, 5 entries, BDS 1",
    "command_block_minecart, young: back, ChestItems, 5 entries, BDS 1",
    // BDS gives it a size by itself when no group does. None is without one in a world:
    // these were summoned with an event they do not have.
    "magma_cube, young: back, Size Byte(Byte(0)), BDS Byte(Byte(1))",
    "magma_cube, young: back, Variant Int(Int(0)), BDS Int(Int(1))",
    "slime, young: back, Size Byte(Byte(0)), BDS Byte(Byte(1))",
    "slime, young: back, Variant Int(Int(0)), BDS Int(Int(1))",
    // One that spawns nothing more.
    "ocelot, plain: back, entries.SpawnTimer Int(Int(0)), BDS Int(Int(-1))",
    "wandering_trader, plain: back, entries.SpawnTimer Int(Int(0)), BDS Int(Int(-1))",
    "wandering_trader, young: back, entries.SpawnTimer Int(Int(0)), BDS Int(Int(-1))",
];

/// Tags of ours no record of BDS has, by what we keep in them.
const OUR_TAGS: &[&str] = &[
    // The dimension of the world the record is in.
    "DimensionId",
    // The rabbit's appetite: no rabbit BDS saved says anything of it.
    "CarrotsEaten",
    "MoreCarrotTicks",
    // Where in a vehicle its place is meant.
    "UnastarAtOrigin",
    // A projectile's flight, and a crossbow's enchantment.
    "Critical",
    "FlightTicks",
    "enchantPiercing",
    // Empty on an NPC nobody edited, where BDS leaves them out.
    "Actions",
    "InteractiveText",
];

/// Tags of BDS a record of ours goes without when they say nothing: 0, nobody, an empty
/// hand or list. BDS takes one that is missing for the same. With anything in them they
/// have to be there.
const EMPTY: &[&str] = &[
    "AllayDuplicationCooldown",
    "Anger",
    "Armor",
    "AttackCooldownActors",
    "BatFlags",
    "Chested",
    "Color",
    "Color2",
    "Command",
    "CurrentTickCount",
    "CustomName",
    "Dead",
    "DeathTime",
    "ExecuteOnFirstTick",
    "FallDistance",
    "GrowthPaused",
    "HasExecuted",
    "HighTierCuredDiscount",
    "HomeDimensionId",
    "HomePos",
    "Invulnerable",
    "IsAngry",
    "IsAutonomous",
    "IsBaby",
    "IsEating",
    "IsGliding",
    "IsGlobal",
    "IsIllagerCaptain",
    "IsInRaid",
    "IsOrphaned",
    "IsOutOfControl",
    "IsScared",
    "IsStunned",
    "IsSwimming",
    "IsTamed",
    "IsTrusting",
    "LastExecution",
    "LastOutput",
    "LastOutputParams",
    "LeasherID",
    "LootDropped",
    "LowTierCuredDiscount",
    "Mainhand",
    "MarkVariant",
    "NearbyCuredDiscount",
    "NearbyCuredDiscountTimeStamp",
    "Offhand",
    "PortalCooldown",
    "Pose",
    "ReactToBell",
    "Riches",
    "Saddled",
    "Sheared",
    "ShowBottom",
    "Sitting",
    "SkinID",
    "SlotDropChances",
    "SpawnedByNight",
    "SpawnedFromVillage",
    "State",
    "Strength",
    "StrengthMax",
    "SuccessCount",
    "Tags",
    "TargetID",
    "TickDelay",
    "Ticking",
    "TradeExperience",
    "TradeTier",
    "TrustedPlayersAmount",
    "Variant",
    "Willing",
    "auxValue",
    "boundX",
    "boundY",
    "boundZ",
    "enchantFlame",
    "enchantInfinity",
    "enchantPower",
    "enchantPunch",
    "hasBoundOrigin",
    "isCreative",
    "mobEffects",
    "properties",
];

/// Tags of BDS no record of ours has, whatever they say, and why.
const LEFT_OUT: &[(&str, &str)] = &[
    // The moment it was saved in, over a second later.
    ("Cooldown", "the ticks until the warden listens again"),
    ("HurtTime", "the red of its last hit"),
    ("IsRoaring", "the warden roars again"),
    ("TargetID", "it looks for a target again"),
    ("VibrationListener", "a vibration on its way to it"),
    // Said elsewhere in the record.
    ("ItemInHand", "`Mainhand` once more"),
    ("PersistSit", "`Sitting` once more"),
    // Drawn anew by both servers where it is missing.
    (
        "canPickupItems",
        "drawn by lot for every mob, ours for those that go by it",
    ),
    ("hasSetCanPickupItems", "the same"),
    // A villager's or a cat's without a village; `village/record.rs` writes one it has.
    ("DwellingUniqueID", "no village"),
    ("PreferredProfession", "what it would like to be"),
    (
        "RewardPlayersOnFirstFounding",
        "of a village it has none of",
    ),
    // Gaps, in the row `world.persistence`.
    (
        "Lifetime",
        "an endermite's age: its two minutes begin again",
    ),
    (
        "SkipBodySlotUpgrade",
        "what BDS does without it was not looked at",
    ),
    ("AllowUnderwater", "of a wind charge in the air"),
];

/// Whether a tag says nothing ([`EMPTY`]).
fn says_nothing(tag: &NBTTag) -> bool {
    match tag {
        NBTTag::Byte(value) => value.0 == 0,
        NBTTag::Short(value) => value.0 == 0,
        NBTTag::Int(value) => value.0 == 0,
        NBTTag::Long(value) => matches!(value.0, 0 | -1),
        // The least an `i32` can be is where nobody's home is.
        NBTTag::Float(value) => value.0 == 0.0 || value.0 == i32::MIN as f32,
        NBTTag::String(value) => value.0.is_empty(),
        NBTTag::List(values) => values.0.iter().all(says_nothing),
        NBTTag::Compound(fields) => fields.0.values().all(says_nothing),
        _ => false,
    }
}

/// Written by us with another value on purpose: who picked an item up is not
/// known of what a script put there, and a load gives a new look to the rest.
const NOT_COMPARED: &[&str] = &[
    "WasPickedUp",
    "InventoryVersion",
    // The table leaves out what tells the place and the moment.
    "Motion",
    "OnGround",
    "CollisionPos",
    "StuckToBlockPos",
];

#[derive(Deserialize)]
struct Records {
    common: Map<String, Value>,
    records: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
struct Entry {
    is: Map<String, Value>,
    #[serde(default)]
    lacks: Vec<String>,
}

impl Records {
    fn read() -> Self {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/records.json"
        )))
        .expect("the records read")
    }

    /// The tags of one record as BDS saved them, without its place.
    fn of(&self, name: &str) -> Map<String, Value> {
        let entry = &self.records[name];
        let mut tags = self.common.clone();
        for name in &entry.lacks {
            tags.remove(name);
        }
        tags.extend(entry.is.clone());
        tags
    }
}

/// A `[type, value]` of the table, or a compound, as a tag.
fn nbt(value: &Value) -> NBTTag {
    match value {
        Value::Object(fields) => compound(fields),
        Value::Array(pair) => typed(pair[0].as_str().expect("a type"), &pair[1]),
        other => panic!("no tag: {other}"),
    }
}

fn typed(kind: &str, value: &Value) -> NBTTag {
    let int = || value.as_i64().expect("a whole number");
    match kind {
        "byte" => NBTTag::Byte(tag::Byte(int() as u8)),
        "short" => NBTTag::Short(tag::Short(int() as i16)),
        "int" => NBTTag::Int(tag::Int(int() as i32)),
        "long" => NBTTag::Long(tag::Long(int())),
        "float" => NBTTag::Float(tag::Float(value.as_f64().expect("a number") as f32)),
        "string" => NBTTag::String(tag::String(value.as_str().expect("a text").to_owned())),
        "compound" => compound(value.as_object().expect("a compound")),
        "list" => {
            let kind = value[0].as_str().expect("the type of its items");
            let items = value[1].as_array().expect("a list");
            NBTTag::List(tag::List(
                items.iter().map(|item| typed(kind, item)).collect(),
            ))
        }
        other => panic!("no tag type: {other}"),
    }
}

fn compound(fields: &Map<String, Value>) -> NBTTag {
    let fields: HashMap<String, NBTTag> = fields
        .iter()
        .map(|(name, value)| (name.clone(), nbt(value)))
        .collect();
    NBTTag::Compound(fields.into())
}

const FIELDS: [&str; 6] = ["Base", "Current", "DefaultMax", "DefaultMin", "Max", "Min"];

/// `{name: [its six numbers, the rest]}` as the list BDS saves.
fn attributes(table: &Map<String, Value>) -> NBTTag {
    let list = table.iter().map(|(name, numbers)| {
        let numbers = numbers.as_array().expect("six numbers");
        let mut fields: HashMap<String, NBTTag> = FIELDS
            .iter()
            .zip(numbers)
            .map(|(field, number)| ((*field).to_owned(), typed("float", number)))
            .collect();
        fields.insert("Name".to_owned(), NBTTag::String(name.as_str().into()));
        if let Some(Value::Object(more)) = numbers.get(FIELDS.len()) {
            fields.extend(more.iter().map(|(name, value)| (name.clone(), nbt(value))));
        }
        NBTTag::Compound(fields.into())
    });
    NBTTag::List(tag::List(list.collect()))
}

/// The bytes of the record `tags`, of an actor on the arena's floor.
fn bytes(tags: &Map<String, Value>, id: i64) -> Vec<u8> {
    let mut fields: HashMap<String, NBTTag> = tags
        .iter()
        .filter(|(name, _)| *name != "Attributes")
        .map(|(name, value)| (name.clone(), nbt(value)))
        .collect();
    if let Some(Value::Object(table)) = tags.get("Attributes") {
        fields.insert("Attributes".to_owned(), attributes(table));
    }
    let floats = |values: &[f64]| {
        let list = values
            .iter()
            .map(|value| NBTTag::Float(tag::Float(*value as f32)));
        NBTTag::List(tag::List(list.collect()))
    };
    fields.insert("Pos".to_owned(), floats(&[0.5, SURFACE, 0.5]));
    // The table leaves it out too; it tells whose record a vehicle's is.
    let fallen = NBTTag::Float(tag::Float(0.0));
    fields.insert("FallDistance".to_owned(), fallen);
    fields.insert("Rotation".to_owned(), floats(&[0.0, 0.0]));
    fields.insert("UniqueID".to_owned(), NBTTag::Long(tag::Long(id)));
    let mut out = Vec::new();
    NBTTag::Compound(fields.into())
        .write(&mut out, LittleEndian)
        .expect("a record writes");
    out
}

/// The differences found against [`OPEN`], those about `what`.
fn settle(found: Vec<String>, what: &str) {
    let found: BTreeSet<String> = found.into_iter().collect();
    let known: BTreeSet<String> = OPEN
        .iter()
        .filter(|line| line.contains(what))
        .map(ToString::to_string)
        .collect();
    let new: Vec<_> = found.difference(&known).collect();
    let mended: Vec<_> = known.difference(&found).collect();
    assert!(new.is_empty(), "differ from BDS: {new:#?}");
    assert!(
        mended.is_empty(),
        "no longer differ, take them out: {mended:#?}"
    );
}

/// What a record's groups give the actor, as BDS saved it: `health`,
/// `movement`, `follow_range`, `knockback_resistance`, `attack`, `variant`,
/// `mark_variant`, `skin_id`, `color`, `strength` and the marker components.
#[test]
fn the_groups_of_a_record_make_the_mob_bds_saved() {
    let table = Records::read();
    let mut a = floor(311, Difficulty::Normal, GameMode::Creative);
    let mut found = Vec::new();
    let mut compared = 0;
    for (id, name) in (1000i64..).zip(table.records.keys()) {
        // They have no birth event: what BDS made of it has no size at all.
        if matches!(name.as_str(), "slime, young" | "magma_cube, young") {
            continue;
        }
        let tags = table.of(name);
        let Some(Value::Object(bds)) = tags.get("Attributes") else {
            continue;
        };
        let world = a.world();
        // What the groups give, not what the record says over them.
        let mut bare = tags.clone();
        for tag in [
            "Attributes",
            "Color",
            "Color2",
            "Variant",
            "MarkVariant",
            "SkinID",
            "Strength",
        ] {
            bare.remove(tag);
        }
        let mob = match restore_mob(world, &bytes(&bare, id)) {
            Ok(mob) => mob,
            Err(error) => {
                found.push(format!("{name}: groups, refused: {error}"));
                continue;
            }
        };
        compared += 1;
        let base = |attribute: &str| {
            bds.get(&format!("minecraft:{attribute}"))
                .and_then(|numbers| numbers[0].as_f64())
        };
        let mut check = |what: &str, ours: Option<f64>, bds: Option<f64>| {
            let same = match (ours, bds) {
                (Some(ours), Some(bds)) => (ours - bds).abs() < 1e-4,
                (None, None) => true,
                _ => false,
            };
            if !same {
                found.push(format!("{name}: groups, {what} {ours:?}, BDS {bds:?}"));
            }
        };
        // Drawn over a range, or by size: `draws.json` has those.
        if let Some(health) = world.get::<Health>(mob)
            && !matches!(
                kind_of(&tags),
                "horse" | "donkey" | "mule" | "llama" | "trader_llama"
            )
        {
            check("health", Some(f64::from(health.max)), base("health"));
        }
        if let Some(movement) = world.get::<MovementConfig>(mob)
            && !matches!(kind_of(&tags), "horse" | "zombie_horse")
        {
            check(
                "movement",
                Some(f64::from(movement.value)),
                base("movement"),
            );
        }
        // The warden's is saved as the most an attribute of its name can be.
        if kind_of(&tags) != "warden" {
            let range = world
                .get::<FollowRange>(mob)
                .unwrap_or(&FollowRange::DEFAULT);
            check(
                "follow range",
                Some(f64::from(range.base)),
                base("follow_range"),
            );
        }
        let resistance = world
            .get::<KnockbackResistance>(mob)
            .unwrap_or(&KnockbackResistance::NONE);
        check(
            "knockback resistance",
            Some(f64::from(resistance.base)),
            base("knockback_resistance"),
        );
        // BDS keeps the least of a range.
        if let Some(attack) = world.get::<AttackConfig>(mob) {
            check(
                "attack",
                Some(f64::from(attack.damage_min)),
                base("attack_damage"),
            );
        }
        let whole = |tag: &str| tags.get(tag).and_then(|value| value[1].as_f64());
        let metadata = world
            .get::<EntityMetadata>(mob)
            .expect("every mob has data");
        for (tag, key) in [
            ("Variant", ids::VARIANT),
            ("MarkVariant", ids::MARK_VARIANT),
            ("SkinID", ids::SKIN_ID),
            ("Strength", ids::STRENGTH),
        ] {
            let ours = appearance_id(metadata, key).unwrap_or(0);
            check(tag, Some(f64::from(ours)), whole(tag));
        }
        let flags = world.get::<ActorFlags>(mob).expect("every mob has flags");
        for (tag, flag) in [
            ("IsBaby", actor_flags::BABY),
            ("IsTamed", actor_flags::TAMED),
            ("Saddled", actor_flags::SADDLED),
            ("Sheared", actor_flags::SHEARED),
            ("Chested", actor_flags::CHESTED),
            ("IsIllagerCaptain", actor_flags::IS_ILLAGER_CAPTAIN),
        ] {
            let ours = flags.get(flag).expect("a known flag");
            check(tag, Some(f64::from(u8::from(ours))), whole(tag));
        }
        world.despawn(mob);
    }
    assert!(compared > 200, "{compared} records");
    settle(found, "groups,");
}

fn kind_of(tags: &Map<String, Value>) -> &str {
    let identifier = tags["identifier"][1].as_str().expect("an identifier");
    identifier.trim_start_matches("minecraft:")
}

/// Where two tags differ, as `path: ours, BDS`. Only what both have is looked
/// at below a compound; `found` gets the rest at the top.
fn compare(path: &str, ours: &NBTTag, bds: &NBTTag, found: &mut Vec<String>) {
    match (ours, bds) {
        (NBTTag::Compound(ours), NBTTag::Compound(bds)) => {
            for (name, value) in &ours.0 {
                if NOT_COMPARED.contains(&name.as_str()) {
                    continue;
                }
                match bds.0.get(name) {
                    Some(other) => compare(&format!("{path}.{name}"), value, other, found),
                    None => found.push(format!("{path}.{name}, not in BDS's")),
                }
            }
        }
        (NBTTag::List(ours), NBTTag::List(bds)) => {
            if ours.0.len() != bds.0.len() {
                found.push(format!(
                    "{path}, {} entries, BDS {}",
                    ours.0.len(),
                    bds.0.len()
                ));
                return;
            }
            for (ours, bds) in ours.0.iter().zip(&bds.0) {
                compare(path, ours, bds, found);
            }
        }
        (NBTTag::Float(ours), NBTTag::Float(bds)) if (ours.0 - bds.0).abs() < 1e-4 => {}
        _ if ours == bds => {}
        _ => found.push(format!("{path} {ours:?}, BDS {bds:?}")),
    }
}

/// Where two lists of attributes differ: every one BDS has is there, no other, and each
/// has the same fields with the same numbers. BDS gives a mob a bare default for one that
/// is missing.
fn attributes_differ(ours: &NBTTag, bds: &NBTTag) -> Vec<String> {
    let by_name = |list: &NBTTag| -> BTreeMap<String, tag::Compound> {
        let NBTTag::List(list) = list else {
            panic!("no list: {list:?}");
        };
        let row = |row: &NBTTag| match row {
            NBTTag::Compound(row) => match row.0.get("Name") {
                Some(NBTTag::String(name)) => (name.0.clone(), row.clone()),
                other => panic!("an attribute named {other:?}"),
            },
            other => panic!("no compound: {other:?}"),
        };
        list.0.iter().map(row).collect()
    };
    let (ours, bds) = (by_name(ours), by_name(bds));
    let mut found = Vec::new();
    for name in ours.keys().chain(bds.keys()).collect::<BTreeSet<_>>() {
        let path = format!("Attributes.{name}");
        match (ours.get(name), bds.get(name)) {
            (Some(ours), Some(bds)) => {
                for field in bds.0.keys().filter(|field| !ours.0.contains_key(*field)) {
                    found.push(format!("{path}, no {field}"));
                }
                let (ours, bds) = (ours.clone(), bds.clone());
                compare(
                    &path,
                    &NBTTag::Compound(ours),
                    &NBTTag::Compound(bds),
                    &mut found,
                );
            }
            (Some(_), None) => found.push(format!("{path}, which BDS does not have")),
            (None, _) => found.push(format!("{path} is missing")),
        }
    }
    found
}

/// A record BDS wrote loads here and is written back with the same names,
/// types and values: homes, riders, chests, what a mob wears and holds, genes,
/// grudges, trades, tempers, timers of eggs.
#[test]
fn a_record_of_bds_is_written_back_as_it_came() {
    let table = Records::read();
    let mut a = floor(312, Difficulty::Normal, GameMode::Creative);
    let mut found = Vec::new();
    let mut compared = 0;
    for (id, name) in (2000i64..).zip(table.records.keys()) {
        let bytes = bytes(&table.of(name), id);
        let world = a.world();
        let mob = match restore_mob(world, &bytes) {
            Ok(mob) => mob,
            Err(error) => {
                found.push(format!("{name}: back, refused: {error}"));
                continue;
            }
        };
        compared += 1;
        let read = |bytes: &[u8]| match NBTTag::read(&mut &bytes[..], LittleEndian) {
            Ok(NBTTag::Compound(record)) => record,
            other => panic!("{name}: no record: {other:?}"),
        };
        let (ours, bds) = (read(&encode_for_tests(world, mob)), read(&bytes));
        for (tag, value) in &ours.0 {
            if NOT_COMPARED.contains(&tag.as_str()) || OUR_TAGS.contains(&tag.as_str()) {
                continue;
            }
            // Said here also where there is nothing to say.
            let nothing = match value {
                NBTTag::Compound(properties) => properties.0.is_empty(),
                NBTTag::Byte(persistent) => tag == "Persistent" && persistent.0 == 0,
                _ => false,
            };
            if nothing && !bds.0.contains_key(tag) {
                continue;
            }
            match bds.0.get(tag) {
                Some(other) if tag == "Attributes" => {
                    let mut wrong = attributes_differ(value, other);
                    // The pack of 1.26.70 lets both hit harder than the records of 1.26.51
                    // ([`OPEN`] has by how much).
                    if name.contains("guardian") {
                        wrong.retain(|line| !line.contains("minecraft:attack_damage"));
                    }
                    found.extend(wrong.iter().map(|wrong| format!("{name}: back, {wrong}")));
                }
                Some(other) => {
                    let mut wrong = Vec::new();
                    compare(tag, value, other, &mut wrong);
                    found.extend(wrong.iter().map(|wrong| format!("{name}: back, {wrong}")));
                }
                // One without the thing says so by leaving it out, as BDS does.
                None => found.push(format!("{name}: back, {tag}, which BDS does not write")),
            }
        }
        for (tag, value) in &bds.0 {
            let tag = tag.as_str();
            let known = ours.0.contains_key(tag)
                || NOT_COMPARED.contains(&tag)
                || LEFT_OUT.iter().any(|(name, _)| *name == tag)
                || EMPTY.contains(&tag) && says_nothing(value);
            if !known {
                found.push(format!("{name}: back, no {tag}, BDS {value:?}"));
            }
        }
        world.despawn(mob);
    }
    assert!(compared > 200, "{compared} records");
    settle(found, "back,");
}

/// `collision_box` and `scale`: what a summon tells its viewers of its size, for
/// every actor `/summon` makes (`bds-extractor/captures/1.26.71/operator/summons`).
/// Where a spawn draws a baby or a size, one of a few is the captured one.
#[test]
fn summons_are_as_large_as_on_bds() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../bds-extractor/captures/1.26.71/operator/"
    );
    let manifest: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../bds-extractor/captures/1.26.71/operator/manifest.json"
    )))
    .expect("the manifest reads");
    let mut files: Vec<String> = manifest["files"]
        .as_array()
        .expect("files")
        .iter()
        .filter_map(|file| file["path"].as_str())
        .filter(|path| path.starts_with("summons/") && path.ends_with(".bin"))
        .map(|path| format!("{folder}{path}"))
        .collect();
    files.sort();
    let mut a = floor(315, Difficulty::Normal, GameMode::Creative);
    let mut found = Vec::new();
    let mut compared = 0;
    for path in &files {
        let bytes = std::fs::read(path).expect("a summon");
        let summon = native(&bytes);
        let identifier = &*summon.actor_type;
        let size = [ids::RESERVED_038, ids::RESERVED_053, ids::RESERVED_054];
        let bds: Vec<_> = size
            .iter()
            .map(|key| summon.actor_data.data.iter().find(|entry| entry.id == *key))
            .map(|entry| entry.map(|entry| &entry.payload))
            .collect();
        let mut seen = BTreeSet::new();
        for _ in 0..400 {
            let world = a.world();
            let feet = DVec3::new(0.5, SURFACE + 2.0, 0.5);
            let Ok(actor) = spawn_mob(world, identifier, feet, 0.0, SpawnCause::Spawned) else {
                break;
            };
            apply_pending_definitions(world);
            let metadata = world
                .get::<EntityMetadata>(actor)
                .expect("actors have data");
            let ours: Vec<_> = size.iter().map(|key| metadata.get(*key)).collect();
            let same = ours == bds;
            seen.insert(format!("{ours:?}"));
            world.despawn(actor);
            if same {
                seen.clear();
                compared += 1;
                break;
            }
        }
        if !seen.is_empty() {
            found.push(format!("{identifier}: sized {seen:?}, BDS {bds:?}"));
        }
    }
    assert!(compared > 90, "{compared} summons");
    settle(found, "sized");
}

/// Whether `ours` of `of_ours` and `bds` of `of_bds` can be the same share:
/// 5.5 deviations apart at most (two proportions). Of the 700 shares below a
/// right server fails one in some 30,000 runs, and one that never gives a
/// thing BDS gives in 7 of 100 always fails.
fn alike(ours: u32, of_ours: u32, bds: u32, of_bds: u32) -> bool {
    let (ours, bds) = (f64::from(ours), f64::from(bds));
    let (n, m) = (f64::from(of_ours), f64::from(of_bds));
    let whole = (ours + bds) / (n + m);
    let deviation = (whole * (1.0 - whole) * (1.0 / n + 1.0 / m)).sqrt();
    (ours / n - bds / m).abs() <= 5.5 * deviation + 1e-9
}

/// What a spawn draws comes as often as on BDS: babies, coats, patterns,
/// strength, size, health, speed and the gear of its equipment table.
#[test]
fn spawns_draw_what_they_draw_on_bds() {
    const SPAWNS: u32 = 500;
    let table: BTreeMap<String, Map<String, Value>> = serde_json::from_str::<
        BTreeMap<String, BTreeMap<String, Map<String, Value>>>,
    >(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/draws.json"
    )))
    .expect("the draws read")
    .remove("mobs")
    .expect("mobs");
    let mut a = floor(313, Difficulty::Normal, GameMode::Creative);
    let mut found = Vec::new();
    for (kind, bds) in &table {
        let many = bds["many"].as_u64().expect("a number") as u32;
        let mut ours: BTreeMap<&str, BTreeMap<String, u32>> = BTreeMap::new();
        let mut spawned = 0;
        for _ in 0..SPAWNS {
            let world = a.world();
            let feet = DVec3::new(0.5, SURFACE, 0.5);
            let identifier = format!("minecraft:{kind}");
            let Ok(mob) = spawn_mob(world, &identifier, feet, 0.0, SpawnCause::Spawned) else {
                break;
            };
            apply_pending_definitions(world);
            spawned += 1;
            let mut count = |what: &'static str, value: String| {
                *ours.entry(what).or_default().entry(value).or_default() += 1;
            };
            let flags = world.get::<ActorFlags>(mob).expect("every mob has flags");
            let baby = flags.get(actor_flags::BABY).expect("a known flag");
            count("IsBaby", u8::from(baby).to_string());
            let metadata = world
                .get::<EntityMetadata>(mob)
                .expect("every mob has data");
            for (tag, key) in [
                ("Variant", ids::VARIANT),
                ("MarkVariant", ids::MARK_VARIANT),
                ("Strength", ids::STRENGTH),
            ] {
                let value = appearance_id(metadata, key).unwrap_or(0);
                count(tag, value.to_string());
            }
            if let Some(colour) = crate::entity::mob::components::color::color_of(world, mob) {
                count("Color", colour.to_string());
            }
            if let Some(health) = world.get::<Health>(mob) {
                count("health", health.max.to_string());
            }
            if let Some(movement) = world.get::<MovementConfig>(mob) {
                count("movement", movement.value.to_string());
            }
            if let Some(gear) = world.get::<MobEquipment>(mob) {
                for (what, slot) in [
                    ("Mainhand", GearSlot::Mainhand),
                    ("Offhand", GearSlot::Offhand),
                    ("Armor 0", GearSlot::Head),
                    ("Armor 1", GearSlot::Chest),
                    ("Armor 2", GearSlot::Legs),
                    ("Armor 3", GearSlot::Feet),
                ] {
                    let stack = &gear.item(slot).stack;
                    let item = if stack.is_empty() {
                        "nothing"
                    } else {
                        stack.item_id().trim_start_matches("minecraft:")
                    };
                    count(what, item.to_owned());
                }
            }
            world.despawn(mob);
        }
        if spawned == 0 {
            continue;
        }
        for (what, ours) in &ours {
            // BDS's foxes had picked up what the chickens beside them left.
            if (kind.as_str(), *what) == ("fox", "Mainhand") {
                continue;
            }
            // Always the same on BDS: the census compares it.
            let Some(Value::Object(bds)) = bds.get(*what) else {
                continue;
            };
            // With and without an enchantment it is the same item.
            let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
            for (value, n) in bds {
                *counts
                    .entry(value.trim_end_matches(" enchanted"))
                    .or_default() += n.as_u64().expect("a count") as u32;
            }
            let bds = counts;
            let values: BTreeSet<&str> = ours
                .keys()
                .map(String::as_str)
                .chain(bds.keys().copied())
                .collect();
            for value in values {
                let (mine, theirs) = (
                    ours.get(value).copied().unwrap_or(0),
                    bds.get(value).copied().unwrap_or(0),
                );
                if !alike(mine, spawned, theirs, many) {
                    found.push(format!(
                        "{kind}: draws {what} {value} {mine} in {spawned}, BDS {theirs} in {many}"
                    ));
                }
            }
        }
    }
    settle(found, "draws");
}

/// `ticks` of each position update a still viewer gets of `actor`, `distance`
/// blocks from its eye, while it drifts on the spot.
fn updates(a: &mut Arena, actor: Entity, distance: f64) -> Vec<(u64, u64)> {
    let start = DVec3::new(-10.5, SURFACE + 20.0, -3.5);
    let player = a.player;
    let world = a.world();
    world.get_mut::<Position>(player).expect("a player").0 = start + DVec3::X * distance;
    let id = world.get::<RuntimeId>(actor).expect("an id").0 as u64;
    let mut updates = Vec::new();
    for tick in 0..46 {
        let world = a.world();
        let Some(mut place) = world.get_mut::<Position>(actor) else {
            break;
        };
        place.0 = start + DVec3::Z * 0.05 * tick as f64;
        if let Some(mut velocity) = world.get_mut::<Velocity>(actor) {
            velocity.0 = DVec3::ZERO;
        }
        a.ticks(1);
        updates.extend(a.packets().into_iter().filter_map(|packet| match packet {
            McpePacketData::MoveActorDeltaPacket(moved)
                if moved.move_data.actor_runtime_id.actor_runtime_id == id =>
            {
                Some((tick, moved.move_data.ticks))
            }
            _ => None,
        }));
    }
    // The first ones follow its `AddActor`.
    updates.retain(|(tick, _)| *tick > 12);
    updates
}

/// `conditional_bandwidth_optimization`: in the middle of the distances at
/// which BDS sent every so many ticks, ours sends as often and says so.
#[test]
fn viewers_hear_of_every_actor_as_often_as_on_bds() {
    type Bands = BTreeMap<String, (f64, f64, u32)>;
    let table: BTreeMap<String, Bands> =
        serde_json::from_str::<BTreeMap<String, BTreeMap<String, Bands>>>(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/cadence.json"
        )))
        .expect("the cadence reads")
        .remove("mobs")
        .expect("mobs");
    let mut found = Vec::new();
    let mut compared = 0;
    for (kind, bands) in &table {
        // These are gone before they are heard of three times:
        // `super::mob_facets` has them.
        if matches!(kind.as_str(), "eye_of_ender_signal" | "fireworks_rocket") {
            continue;
        }
        // An enderman that teleports is told of at once.
        let teleports = kind == "enderman";
        // Two of its bands are enough to tell its two numbers.
        let near = bands
            .iter()
            .filter(|(band, _)| !(teleports && band.as_str() == "0"))
            .filter(|(_, (least, most, seen))| *seen > 1 && (least + most) / 2.0 < 58.0)
            .map(|(band, (least, most, _))| (band, (least + most) / 2.0));
        for (band, distance) in near.take(2) {
            let band: u64 = band.parse().expect("ticks");
            // The viewer stands up to 58 blocks away.
            let mut a = arena_of(314, Difficulty::Normal, GameMode::Creative, 3, |_| None);
            let at = DVec3::new(0.5, SURFACE + 20.0, 0.5);
            let identifier = format!("minecraft:{kind}");
            let Ok(actor) = spawn_mob(a.world(), &identifier, at, 0.0, SpawnCause::Spawned) else {
                continue;
            };
            a.world()
                .entity_mut(actor)
                .insert(Persistent)
                .remove::<(MobBrain, TeleportConfig)>();
            compared += 1;
            let updates = updates(&mut a, actor, distance);
            let steady = updates.iter().all(|(_, ticks)| *ticks == band)
                && updates
                    .windows(2)
                    .all(|pair| pair[1].0 - pair[0].0 == band.max(1));
            if updates.len() < 3 || !steady {
                found.push(format!(
                    "{kind}: heard of at {distance:.1} at {updates:?}, BDS every {band}"
                ));
            }
        }
    }
    assert!(compared > 120, "{compared} actors and distances");
    settle(found, "heard of");
}
