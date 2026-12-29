//! The villages of a world as BDS saves them: four records a village, under
//! `VILLAGE_<dimension>_<id>_` and
//!
//! | Name | Holds |
//! |---|---|
//! | `INFO` | its bounds (`X0`..`Z1`, both ends inside), `Tick`, the tick it was saved at, and `BDTime` and `GDTime`, when bad and good standings fade next (`super::standing`) |
//! | `DWELLERS` | four lists of who lives in it: `ID`, `TS`, the tick it last looked around, `last_saved_pos`, where it stood then, and `last_worked`, the tick of its last work once it did any. Villagers are in the first list, iron golems in the second and cats in the fourth |
//! | `PLAYERS` | what it thinks of players: `ID` and `S`, the standing |
//! | `POI` | what each villager (`VillagerID`) claims, in three `instances`: bed, bell, job site. One it lacks is `Skip` 1 and nothing more. A bell's `OwnerCount` is how many claim it |
//!
//! The fields and their values are those of the villages BDS 1.26.51 saved
//! (`measured/technical/village_records.json`, `village_native.json` and
//! `village_world.json`: with the types of the tags). A record of BDS is changed field by field, each keeping the type it had, and
//! what is not known here stays in it.
//!
//! Every dweller names its village too, by the id in the keys, in `DwellingUniqueID` of
//! its own record (`super::record`); without that BDS takes a village apart: it hands the
//! beds out anew, forgets every job site and deletes a village of one bed.
//!
//! A village with a record that cannot be read is left alone, all of it: it is
//! neither used, written nor deleted. A villager BDS saved finds its places, its
//! village and what that thinks of players here (`super::record`), one this server
//! saved has them in its own record as well.
//!
//! A record is written as long as somebody it names may come back: who unloads stays in
//! it, who dies or moves away is struck out, and with the last one the record goes. So
//! there are never more than there are villagers. A crash can leave the name of one whose
//! death was saved with its chunk: it is struck out once the chunks around its last place
//! are loaded without it ([`drop_missing`]).
//!
//! Provisional: `PDTick` is 0, as in a village BDS has not loaded from disk, where it is
//! some 1,200 ticks ahead; and the weights of the librarian's, leatherworker's and
//! weaponsmith's job sites.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::DeferredWorld;
use glam::IVec3;
use uuid::Uuid;

use super::poi::Claims;
use super::settlement::{Bounds, Role, VillageId, Villages};
use super::standing::{Fades, Standing, Who};
use crate::dimension::Dimension;
use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::mob::persistence::{is_loaded, unique_id};
use crate::storage::level::RawRecord;
use crate::storage::level::nbt::{Compound, Tag, read_record, write_record};
use crate::storage::level::records::VILLAGE_PREFIX;
use crate::world::ecs::{
    ChunkActorStore, ChunkData, ChunkManager, PendingActorRestore, world_to_chunk_coords,
};
use crate::world::level_data::LevelStorage;

const PARTS: [&str; 4] = ["INFO", "DWELLERS", "PLAYERS", "POI"];
/// More than a village has: what is kept of each player that touched it.
const MOST_PLAYERS: usize = 1024;
/// Ticks after which a new village's bad and good standings fade.
const BAD_TIME: i64 = 12_000;
const GOOD_TIME: i64 = 120_000;
/// The village of a dweller that has none.
pub const NOWHERE: &str = "00000000-0000-0000-0000-000000000000";
/// How far a dweller may have walked since its place was noted, sideways: the look
/// before was some 100 ticks ago.
const STRAYED: i32 = 16;
/// A job site as BDS saves those of ten trades.
const SITE_RADIUS: f32 = 2.0;
const SITE_WEIGHT: i64 = 5;
const BED_RADIUS: f32 = 0.75;
/// A bell, which many claim.
const BELL_RADIUS: f32 = 7.0;
const BELL_CAPACITY: i64 = 20;

/// The list of `DWELLERS` a role is in.
const fn list_of(role: Role) -> usize {
    match role {
        Role::Villager => 0,
        Role::Defender => 1,
        Role::Cat => 3,
    }
}

/// The records of one village.
#[derive(Debug, Clone, PartialEq)]
struct Saved {
    parts: [Compound; 4],
    /// The bytes of `parts` until they change.
    bytes: Option<[Vec<u8>; 4]>,
}

/// The saved villages of one dimension.
#[derive(Resource, Debug, Default, Clone)]
pub struct SavedVillages {
    /// By the start of their keys.
    villages: BTreeMap<Arc<str>, Saved>,
    dwellers: HashMap<i64, Arc<str>>,
    /// Whose bed or job site a place is, by the claims in the records.
    owners: HashMap<IVec3, i64>,
}

/// What the records say of a villager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dweller {
    pub village: Arc<str>,
    pub claims: Claims,
    /// The tick it last worked.
    pub worked: Option<u64>,
}

fn whole(tag: Option<&Tag>) -> Option<i64> {
    match tag? {
        Tag::Byte(value) => Some(i64::from(*value)),
        Tag::Short(value) => Some(i64::from(*value)),
        Tag::Int(value) => Some(i64::from(*value)),
        Tag::Long(value) => Some(*value),
        _ => None,
    }
}

fn small(tag: Option<&Tag>) -> Option<i32> {
    i32::try_from(whole(tag)?).ok()
}

/// Set the whole number `name`, in the type it has, or else that of `new`.
fn set(fields: &mut Compound, name: &str, new: Tag) {
    let value = whole(Some(&new)).unwrap_or(0);
    let tag = match fields.get(name) {
        Some(Tag::Byte(_)) => i8::try_from(value).map_or(new, Tag::Byte),
        Some(Tag::Short(_)) => i16::try_from(value).map_or(new, Tag::Short),
        Some(Tag::Int(_)) => i32::try_from(value).map_or(new, Tag::Int),
        Some(Tag::Long(_)) => Tag::Long(value),
        _ => new,
    };
    fields.insert(name.to_owned(), tag);
}

fn compound<const N: usize>(fields: [(&str, Tag); N]) -> Compound {
    fields
        .into_iter()
        .map(|(name, tag)| (name.to_owned(), tag))
        .collect()
}

fn items<'a>(fields: &'a Compound, name: &str) -> Option<&'a [Tag]> {
    match fields.get(name) {
        Some(Tag::List(_, items)) => Some(items),
        _ => None,
    }
}

/// Change the list `name` of `fields`, which keeps the type of what is in it.
fn edit(fields: &mut Compound, name: &str, change: impl FnOnce(&mut Vec<Tag>)) {
    let mut items = match fields.remove(name) {
        Some(Tag::List(_, items)) => items,
        _ => Vec::new(),
    };
    change(&mut items);
    fields.insert(name.to_owned(), Tag::list(items));
}

/// The entry of `items` whose `name` is `id`, made if there is none.
fn entry<'a>(items: &'a mut Vec<Tag>, name: &str, id: i64) -> &'a mut Compound {
    let is = |tag: &Tag| tag.as_compound().and_then(|one| whole(one.get(name))) == Some(id);
    let index = items.iter().position(is).unwrap_or_else(|| {
        items.push(Tag::Compound(compound([(name, Tag::Long(id))])));
        items.len() - 1
    });
    match &mut items[index] {
        Tag::Compound(entry) => entry,
        _ => unreachable!("an entry that was found or made is a compound"),
    }
}

fn strike(items: &mut Vec<Tag>, name: &str, id: i64) {
    items.retain(|tag| tag.as_compound().and_then(|one| whole(one.get(name))) != Some(id));
}

fn block(instance: &Tag) -> Option<IVec3> {
    let instance = instance.as_compound()?;
    if whole(instance.get("Skip")) == Some(1) {
        return None;
    }
    let at = |axis| small(instance.get(axis));
    Some(IVec3::new(at("X")?, at("Y")?, at("Z")?))
}

fn no_instance() -> Tag {
    Tag::Compound(compound([("Skip", Tag::Byte(1))]))
}

/// A place somebody claims.
#[derive(Debug, Clone, Copy)]
enum Place<'a> {
    Bed,
    Bell,
    Site(&'a Trade),
}

/// What BDS saves of the claimed `place` at `at`.
fn instance(at: IVec3, place: Place<'_>) -> Tag {
    let text = |text: &str| Tag::String(text.to_owned());
    let (name, event, sound) = match place {
        Place::Site(trade) => (trade.name, trade.event.as_str(), trade.sound),
        Place::Bed | Place::Bell => ("villager", "", "undefined"),
    };
    let (kind, capacity, radius, weight) = match place {
        Place::Bed => (0, 1, BED_RADIUS, 1),
        Place::Bell => (1, BELL_CAPACITY, BELL_RADIUS, 1),
        Place::Site(trade) => (2, 1, SITE_RADIUS, trade.weight),
    };
    Tag::Compound(compound([
        ("Capacity", Tag::Long(capacity)),
        ("InitEvent", text(event)),
        ("Name", text(name)),
        ("OwnerCount", Tag::Long(1)),
        ("Radius", Tag::Float(radius)),
        ("Skip", Tag::Byte(0)),
        ("SoundEvent", text(sound)),
        ("Type", Tag::Int(kind)),
        ("UseAABB", Tag::Byte(i8::from(kind == 0))),
        ("Weight", Tag::Long(weight)),
        ("X", Tag::Int(at.x)),
        ("Y", Tag::Int(at.y)),
        ("Z", Tag::Int(at.z)),
    ]))
}

/// The trade of a job site: its profession, the event that gives it and the sound of
/// work.
#[derive(Debug, Clone)]
pub struct Trade {
    pub name: &'static str,
    pub event: String,
    pub sound: &'static str,
    pub weight: i64,
}

/// How much BDS weighs the job site of a trade against others; 5 for those not seen.
pub fn weight_of(trade: &str) -> i64 {
    match trade {
        "cleric" => 8,
        "cartographer" => 6,
        "fisherman" | "mason" | "shepherd" => 3,
        "farmer" => 1,
        _ => SITE_WEIGHT,
    }
}

/// A dweller that looked around.
#[derive(Debug)]
pub struct Look<'a> {
    pub role: Role,
    pub feet: IVec3,
    pub claims: Claims,
    pub trade: Option<&'a Trade>,
    /// The tick it last worked.
    pub worked: Option<u64>,
}

impl Saved {
    fn new(now: i64) -> Self {
        let info = compound([
            ("BDTime", Tag::Long(now + BAD_TIME)),
            ("GDTime", Tag::Long(now + GOOD_TIME)),
            ("Initialized", Tag::Byte(1)),
            ("MTick", Tag::Long(0)),
            ("PDTick", Tag::Long(0)),
            ("RX0", Tag::Int(0)),
            ("RX1", Tag::Int(1)),
            ("RY0", Tag::Int(0)),
            ("RY1", Tag::Int(1)),
            ("RZ0", Tag::Int(0)),
            ("RZ1", Tag::Int(1)),
            ("Tick", Tag::Long(now)),
            ("Version", Tag::Byte(1)),
        ]);
        let nobody = || Tag::Compound(compound([("actors", Tag::list(Vec::new()))]));
        let dwellers = Tag::list(vec![nobody(), nobody(), nobody(), nobody()]);
        Self {
            parts: [
                info,
                compound([("Dwellers", dwellers)]),
                compound([("Players", Tag::list(Vec::new()))]),
                compound([("POI", Tag::list(Vec::new()))]),
            ],
            bytes: None,
        }
    }

    /// The records of a village if every one is there and is what this server
    /// takes it for.
    fn read(records: &HashMap<&str, &[u8]>) -> Option<Self> {
        let mut parts = Vec::new();
        for part in PARTS {
            parts.push(read_record(records.get(part)?).ok()?);
        }
        let parts: [Compound; 4] = parts.try_into().ok()?;
        let saved = Self { parts, bytes: None };
        let [_, dwellers, players, poi] = &saved.parts;
        let known = |items: &[Tag], id: &str| {
            items.iter().all(|item| {
                item.as_compound()
                    .is_some_and(|c| whole(c.get(id)).is_some())
            })
        };
        let lists = items(dwellers, "Dwellers")?;
        let sound = saved.bounds().is_some_and(Bounds::ordered)
            && lists.len() == 4
            && lists.iter().all(|list| {
                let actors = list.as_compound().and_then(|list| items(list, "actors"));
                actors.is_some_and(|actors| known(actors, "ID"))
            })
            && known(items(players, "Players")?, "ID")
            && known(items(players, "Players")?, "S")
            && known(items(poi, "POI")?, "VillagerID")
            && items(poi, "POI")?.iter().all(|one| {
                let of = one.as_compound().and_then(|one| items(one, "instances"));
                of.is_some_and(|of| of.len() == 3)
            });
        sound.then_some(saved)
    }

    fn bounds(&self) -> Option<Bounds> {
        let at = |axis| small(self.parts[0].get(axis));
        Some(Bounds {
            min: IVec3::new(at("X0")?, at("Y0")?, at("Z0")?),
            max: IVec3::new(at("X1")?, at("Y1")?, at("Z1")?),
        })
    }

    /// The unique ids in the list of `role`.
    fn dwellers(&self, role: Role) -> impl Iterator<Item = i64> {
        items(&self.parts[1], "Dwellers")
            .and_then(|lists| items(lists.get(list_of(role))?.as_compound()?, "actors"))
            .into_iter()
            .flatten()
            .filter_map(|one| whole(one.as_compound()?.get("ID")))
    }

    fn all_dwellers(&self) -> Vec<i64> {
        let lists = items(&self.parts[1], "Dwellers").into_iter().flatten();
        lists
            .filter_map(|list| items(list.as_compound()?, "actors"))
            .flatten()
            .filter_map(|one| whole(one.as_compound()?.get("ID")))
            .collect()
    }

    /// Everybody in it, with the place each last stood at.
    fn last_places(&self) -> impl Iterator<Item = (i64, IVec3)> {
        let lists = items(&self.parts[1], "Dwellers").into_iter().flatten();
        lists
            .filter_map(|list| items(list.as_compound()?, "actors"))
            .flatten()
            .filter_map(|one| {
                let one = one.as_compound()?;
                let [x, y, z] = items(one, "last_saved_pos")? else {
                    return None;
                };
                let at = |axis| small(Some(axis));
                let place = IVec3::new(at(x)?, at(y)?, at(z)?);
                Some((whole(one.get("ID"))?, place))
            })
    }

    /// `id` stands at `feet` now.
    fn stands(&mut self, id: i64, feet: IVec3) {
        self.bytes = None;
        edit(&mut self.parts[1], "Dwellers", |lists| {
            for list in lists {
                let Tag::Compound(list) = list else { continue };
                edit(list, "actors", |actors| {
                    for one in actors {
                        if let Tag::Compound(one) = one
                            && whole(one.get("ID")) == Some(id)
                        {
                            let feet = feet.to_array().map(Tag::Int).to_vec();
                            one.insert("last_saved_pos".into(), Tag::list(feet));
                        }
                    }
                });
            }
        });
    }

    fn standings(&self) -> impl Iterator<Item = (i64, i32)> {
        items(&self.parts[2], "Players")
            .into_iter()
            .flatten()
            .filter_map(|one| {
                let one = one.as_compound()?;
                Some((whole(one.get("ID"))?, small(one.get("S"))?))
            })
    }

    fn claims(&self, villager: i64) -> Claims {
        let owners = items(&self.parts[3], "POI").into_iter().flatten();
        let mut own = owners.filter_map(Tag::as_compound);
        let own = own.find(|one| whole(one.get("VillagerID")) == Some(villager));
        let places = own.and_then(|own| items(own, "instances")).unwrap_or(&[]);
        let place = |index: usize| places.get(index).and_then(block);
        Claims {
            bed: place(0),
            bell: place(1),
            job: place(2),
        }
    }

    /// Every place in `POI`.
    fn places(&self) -> impl Iterator<Item = IVec3> {
        let owners = items(&self.parts[3], "POI").into_iter().flatten();
        owners
            .filter_map(|one| items(one.as_compound()?, "instances"))
            .flatten()
            .filter_map(block)
    }

    fn note(&mut self, id: i64, look: &Look<'_>, now: i64) {
        self.bytes = None;
        edit(&mut self.parts[1], "Dwellers", |lists| {
            for (index, list) in lists.iter_mut().enumerate() {
                let Tag::Compound(list) = list else { continue };
                edit(list, "actors", |actors| {
                    if index != list_of(look.role) {
                        strike(actors, "ID", id);
                        return;
                    }
                    let one = entry(actors, "ID", id);
                    set(one, "TS", Tag::Long(now));
                    if let Some(worked) = look.worked {
                        set(one, "last_worked", Tag::Long(tick(worked)));
                    }
                    let feet = look.feet.to_array().map(Tag::Int).to_vec();
                    one.insert("last_saved_pos".into(), Tag::list(feet));
                });
            }
        });
        if look.role != Role::Villager || self.claims(id) == look.claims {
            return;
        }
        edit(&mut self.parts[3], "POI", |owners| {
            let own = entry(owners, "VillagerID", id);
            edit(own, "instances", |instances| {
                instances.resize_with(3, no_instance);
                let mut put = |index: usize, at: Option<IVec3>, new: Option<Tag>| {
                    if block(&instances[index]) != at {
                        instances[index] = new.unwrap_or_else(no_instance);
                    }
                };
                let claims = look.claims;
                let bed = claims.bed.map(|bed| instance(bed, Place::Bed));
                put(0, claims.bed, bed);
                let bell = claims.bell.map(|bell| instance(bell, Place::Bell));
                put(1, claims.bell, bell);
                let site = claims.job.zip(look.trade);
                let site = site.map(|(job, trade)| instance(job, Place::Site(trade)));
                put(2, claims.job, site);
            });
        });
    }

    fn strike_out(&mut self, id: i64) {
        self.bytes = None;
        edit(&mut self.parts[1], "Dwellers", |lists| {
            for list in lists {
                if let Tag::Compound(list) = list {
                    edit(list, "actors", |actors| strike(actors, "ID", id));
                }
            }
        });
        edit(&mut self.parts[3], "POI", |owners| {
            strike(owners, "VillagerID", id)
        });
    }

    fn update<'a>(
        &mut self,
        bounds: Bounds,
        fades: Option<Fades>,
        standings: impl Iterator<Item = &'a Standing>,
        now: i64,
    ) {
        self.bytes = None;
        self.count_bells();
        // The places of those that are not loaded are part of it.
        let whole = self.places().fold(bounds, Bounds::including);
        let bounds = if whole.plausible() { whole } else { bounds };
        let info = &mut self.parts[0];
        for (name, value) in [
            ("X0", bounds.min.x),
            ("Y0", bounds.min.y),
            ("Z0", bounds.min.z),
            ("X1", bounds.max.x),
            ("Y1", bounds.max.y),
            ("Z1", bounds.max.z),
        ] {
            set(info, name, Tag::Int(value));
        }
        set(info, "Tick", Tag::Long(now));
        if let Some(Fades([bad, good])) = fades {
            set(info, "BDTime", Tag::Long(tick(bad)));
            set(info, "GDTime", Tag::Long(tick(good)));
        }
        edit(&mut self.parts[2], "Players", |players| {
            for standing in standings {
                let Some(id) = standing.who.id else { continue };
                let one = entry(players, "ID", id);
                set(one, "S", Tag::Int(standing.value));
            }
            players.truncate(MOST_PLAYERS);
        });
    }

    /// Every villager that claims a bell has how many do so.
    fn count_bells(&mut self) {
        let mut owners: HashMap<IVec3, i64> = HashMap::new();
        for one in items(&self.parts[3], "POI").into_iter().flatten() {
            let places = one.as_compound().and_then(|one| items(one, "instances"));
            if let Some(bell) = places.and_then(|places| block(places.get(1)?)) {
                *owners.entry(bell).or_default() += 1;
            }
        }
        edit(&mut self.parts[3], "POI", |all| {
            for one in all {
                let Tag::Compound(one) = one else { continue };
                edit(one, "instances", |places| {
                    let Some(count) = places.get(1).and_then(block).and_then(|at| owners.get(&at))
                    else {
                        return;
                    };
                    if let Tag::Compound(bell) = &mut places[1] {
                        set(bell, "OwnerCount", Tag::Long(*count));
                    }
                });
            }
        });
    }

    /// When its standings fade next.
    fn fades(&self) -> Option<Fades> {
        // 0 while the village has nobody yet.
        let at = |name| {
            let tick = u64::try_from(whole(self.parts[0].get(name))?).ok()?;
            (tick > 0).then_some(tick)
        };
        Some(Fades([at("BDTime")?, at("GDTime")?]))
    }

    /// The tick `id` last worked.
    fn worked(&self, id: i64) -> Option<u64> {
        let lists = items(&self.parts[1], "Dwellers").into_iter().flatten();
        let mut all = lists
            .filter_map(|list| items(list.as_compound()?, "actors"))
            .flatten()
            .filter_map(Tag::as_compound);
        let own = all.find(|one| whole(one.get("ID")) == Some(id))?;
        u64::try_from(whole(own.get("last_worked"))?).ok()
    }

    fn bytes(&mut self) -> &[Vec<u8>; 4] {
        let parts = &self.parts;
        self.bytes
            .get_or_insert_with(|| std::array::from_fn(|part| write_record(&parts[part])))
    }
}

/// The dimension, the village (the start of its keys) and the part a key names.
fn parse(key: &[u8]) -> Option<(Dimension, &str, &str)> {
    let key = std::str::from_utf8(key).ok()?;
    let prefix = std::str::from_utf8(VILLAGE_PREFIX).ok()?;
    let (village, part) = key.rsplit_once('_')?;
    let named = village.strip_prefix(prefix)?;
    // Older worlds name no dimension.
    let (dimension, id) = named.split_once('_').unwrap_or(("Overworld", named));
    let dimension = Dimension::ALL
        .into_iter()
        .find(|known| name_of(*known) == dimension)?;
    let is_id = !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    is_id.then_some((dimension, village, part))
}

const fn name_of(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Overworld => "Overworld",
        Dimension::Nether => "Nether",
        Dimension::TheEnd => "TheEnd",
    }
}

/// The villages among a world's records. A village one of whose records is not
/// readable is left out with a warning.
pub fn read(records: &[RawRecord]) -> BTreeMap<Dimension, SavedVillages> {
    let mut villages: BTreeMap<(Dimension, &str), HashMap<&str, &[u8]>> = BTreeMap::new();
    for (key, value) in records {
        match parse(key) {
            Some((dimension, village, part)) if PARTS.contains(&part) => {
                let parts = villages.entry((dimension, village)).or_default();
                parts.insert(part, value);
            }
            _ => tracing::warn!(
                key = %String::from_utf8_lossy(key),
                "A village record of an unknown kind; leaving it as it is"
            ),
        }
    }
    let mut out: BTreeMap<Dimension, SavedVillages> = BTreeMap::new();
    for ((dimension, village), parts) in villages {
        match Saved::read(&parts) {
            Some(saved) => out.entry(dimension).or_default().add(village.into(), saved),
            None => tracing::warn!(
                village,
                "A village's records are unreadable; leaving them as they are"
            ),
        }
    }
    out
}

impl SavedVillages {
    fn add(&mut self, village: Arc<str>, saved: Saved) {
        for dweller in saved.all_dwellers() {
            self.dwellers.insert(dweller, village.clone());
            self.own(dweller, Claims::default(), saved.claims(dweller));
        }
        self.villages.insert(village, saved);
    }

    /// The villager `id` claimed `before` and claims `after` now.
    fn own(&mut self, id: i64, before: Claims, after: Claims) {
        for place in before.owned() {
            if self.owners.get(&place) == Some(&id) {
                self.owners.remove(&place);
            }
        }
        self.owners.extend(after.owned().map(|place| (place, id)));
    }

    /// Whose bed or job site `place` is, also when that villager is not loaded.
    pub fn owner(&self, place: IVec3) -> Option<i64> {
        self.owners.get(&place).copied()
    }

    /// What is saved of the villager `id`.
    pub fn villager(&self, id: i64) -> Option<Dweller> {
        let village = self.dwellers.get(&id)?;
        let saved = self.villages.get(village)?;
        saved
            .dwellers(Role::Villager)
            .any(|one| one == id)
            .then(|| Dweller {
                village: village.clone(),
                claims: saved.claims(id),
                worked: saved.worked(id),
            })
    }

    /// The village whose records name `id`.
    pub fn of(&self, id: i64) -> Option<&str> {
        self.dwellers.get(&id).map(|village| &**village)
    }

    /// The village a dweller names by its id (`DwellingUniqueID`), which does not name it.
    pub fn named(&self, id: &str) -> Option<Dweller> {
        let mut villages = self.villages.keys();
        let village = villages.find(|village| id_of(village) == id)?;
        Some(Dweller {
            village: village.clone(),
            claims: Claims::default(),
            worked: None,
        })
    }

    /// The dweller `id` is gone, or lives in no village.
    pub fn forget(&mut self, id: i64) {
        let Some(village) = self.dwellers.remove(&id) else {
            return;
        };
        let claims = self.villages.get(&village).map(|saved| saved.claims(id));
        self.own(id, claims.unwrap_or_default(), Claims::default());
        if let Some(saved) = self.villages.get_mut(&village) {
            saved.strike_out(id);
            if saved.all_dwellers().is_empty() {
                self.villages.remove(&village);
            }
        }
    }

    /// `id` looked around in `village`.
    fn note(&mut self, village: &Arc<str>, id: i64, look: &Look<'_>, now: i64) {
        if self.dwellers.get(&id).is_some_and(|old| old != village) {
            self.forget(id);
        }
        let saved = self.villages.entry(village.clone());
        let saved = saved.or_insert_with(|| Saved::new(now));
        let before = saved.claims(id);
        saved.note(id, look, now);
        let after = saved.claims(id);
        if before != after {
            self.own(id, before, after);
        }
        self.dwellers.insert(id, village.clone());
    }

    /// Take over the bounds and standings of a village.
    pub fn update<'a>(
        &mut self,
        village: &str,
        bounds: Bounds,
        fades: Option<Fades>,
        standings: impl Iterator<Item = &'a Standing>,
        now: u64,
    ) {
        if let Some(saved) = self.villages.get_mut(village) {
            saved.update(bounds, fades, standings, tick(now));
        }
    }

    /// Every record as it is written.
    pub fn records(&mut self) -> Vec<RawRecord> {
        let mut out = Vec::with_capacity(self.villages.len() * PARTS.len());
        for (village, saved) in &mut self.villages {
            for (part, bytes) in PARTS.into_iter().zip(saved.bytes()) {
                out.push((format!("{village}_{part}").into_bytes(), bytes.clone()));
            }
        }
        out
    }
}

/// The id of the village whose keys begin with `village`.
pub fn id_of(village: &str) -> &str {
    village.rsplit_once('_').map_or(village, |(_, id)| id)
}

fn tick(now: u64) -> i64 {
    i64::try_from(now).unwrap_or(i64::MAX - GOOD_TIME)
}

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |ticks| ticks.current)
}

/// The villages saved with the current dimension are its world's from now on,
/// unless they are already.
pub fn adopt(world: &mut World) {
    if world.contains_resource::<SavedVillages>() {
        return;
    }
    let dimension = Dimension::of(world);
    let saved = world
        .get_resource_mut::<LevelStorage>()
        .and_then(|mut storage| storage.take_villages(dimension));
    world.insert_resource(saved.unwrap_or_default());
}

/// The records of the villages of the current dimension as they are now; `None`
/// if its world has not taken them over yet.
pub fn save(world: &mut World) -> Option<Vec<RawRecord>> {
    let now = now(world);
    world.try_resource_scope(|world, mut saved: Mut<SavedVillages>| {
        if let Some(villages) = world.get_resource::<Villages>() {
            for (record, village) in villages.recorded() {
                let standings = village.standings.iter();
                saved.update(record, village.bounds(), village.fades, standings, now);
            }
        }
        saved.records()
    })
}

/// `mob`, whose record names it `id`, unloads and lives in `village`, whose records say
/// where it stood and what the village thinks by now.
pub(super) fn keep(world: &mut DeferredWorld<'_>, mob: Entity, id: i64, village: VillageId) {
    let now = now(world);
    let feet = world.get::<Position>(mob);
    let feet = feet.map(|feet| feet.0.floor().as_ivec3());
    let kept = world.get_resource::<Villages>().and_then(|villages| {
        let village = villages.get(village)?;
        let standings: Vec<Standing> = village.standings.iter().copied().collect();
        let bounds = (village.bounds(), village.fades);
        Some((village.record.clone()?, bounds, standings))
    });
    if let Some((record, (bounds, fades), standings)) = kept
        && let Some(mut saved) = world.get_resource_mut::<SavedVillages>()
    {
        saved.update(&record, bounds, fades, standings.iter(), now);
        if let Some((saved, feet)) = saved.villages.get_mut(&record).zip(feet) {
            saved.stands(id, feet);
        }
    }
}

/// Strike out of the records of `village` whoever is not here although the chunks around
/// its last place are, with everyone in them.
pub(in crate::entity::mob) fn drop_missing(world: &mut World, village: VillageId) {
    let missing: Vec<i64> = {
        let world = &*world;
        let Some(record) = world
            .get_resource::<Villages>()
            .and_then(|villages| villages.get(village)?.record.as_ref())
        else {
            return;
        };
        let Some(saved) = world
            .get_resource::<SavedVillages>()
            .and_then(|all| all.villages.get(record))
        else {
            return;
        };
        let away = saved.last_places().filter(|(id, _)| !is_loaded(world, *id));
        away.filter(|(id, last)| should_be_here(world, *id, *last))
            .map(|(id, _)| id)
            .collect()
    };
    if missing.is_empty() {
        return;
    }
    let mut places = Vec::new();
    world.resource_scope(|world, mut all: Mut<SavedVillages>| {
        for id in &missing {
            all.forget(*id);
        }
        let villages = world.resource::<Villages>();
        let record = villages
            .get(village)
            .and_then(|village| village.record.as_ref());
        if let Some(saved) = record.and_then(|record| all.villages.get(record)) {
            places.extend(saved.places());
        }
    });
    world
        .resource_mut::<Villages>()
        .lose(village, &missing, &places);
}

/// Whether the dweller `id` that last stood at `last` would be in the world by now: every
/// chunk it can have walked to is loaded, with all its actors, and none keeps it as one
/// this server cannot run.
fn should_be_here(world: &World, id: i64, last: IVec3) -> bool {
    let Some(chunks) = world.get_resource::<ChunkManager>() else {
        return false;
    };
    let corner =
        |by: i32| world_to_chunk_coords(last.x.saturating_add(by), last.z.saturating_add(by));
    let ((x0, z0), (x1, z1)) = (corner(-STRAYED), corner(STRAYED));
    (x0..=x1).all(|x| {
        (z0..=z1).all(|z| {
            chunks.get_by_coords(x, z).is_some_and(|chunk| {
                world.get::<ChunkData>(chunk).is_some()
                    && world.get::<PendingActorRestore>(chunk).is_none()
                    && world
                        .get::<ChunkActorStore>(chunk)
                        .is_none_or(|store| store.foreign.iter().all(|actor| actor.unique_id != id))
            })
        })
    })
}

/// Whether `place` is the bed or job site of a villager that is not loaded: it is taken
/// although nobody here holds it.
pub(super) fn is_kept(world: &World, place: IVec3) -> bool {
    world
        .get_resource::<SavedVillages>()
        .and_then(|saved| saved.owner(place))
        .is_some_and(|owner| !is_loaded(world, owner))
}

/// `mob` looked around and lives in `village`, or in none.
pub(super) fn note(world: &mut World, mob: Entity, village: Option<VillageId>, look: &Look<'_>) {
    adopt(world);
    let id = unique_id(world, mob);
    let now = tick(now(world));
    let dimension = Dimension::of(world);
    let record = world
        .get_resource_mut::<Villages>()
        .and_then(|mut villages| {
            let record = &mut villages.get_mut(village?)?.record;
            let new = || format!("VILLAGE_{}_{}", name_of(dimension), Uuid::new_v4()).into();
            Some(record.get_or_insert_with(new).clone())
        });
    let mut saved = world.resource_mut::<SavedVillages>();
    match record {
        Some(record) => saved.note(&record, id, look, now),
        None => saved.forget(id),
    }
}

/// `village` is the one with the saved records `record`, unless another one is: it
/// is as large as that, knows its players, and its golems and cats that are not here.
pub(super) fn recognise(world: &mut World, village: VillageId, record: &Arc<str>) {
    let Some(saved) = world
        .get_resource::<SavedVillages>()
        .and_then(|all| all.villages.get(record))
    else {
        return;
    };
    let bounds = saved.bounds().filter(|bounds| bounds.plausible());
    let fades = saved.fades();
    let standings: Vec<Standing> = saved
        .standings()
        .map(|(player, value)| Standing::remembered(Who::by_id(player), value, 1))
        .collect();
    let away: Vec<(i64, Role)> = [Role::Defender, Role::Cat]
        .into_iter()
        .flat_map(|role| saved.dwellers(role).map(move |id| (id, role)))
        .filter(|(id, _)| !is_loaded(world, *id))
        .collect();
    if let Some(mut villages) = world.get_resource_mut::<Villages>() {
        villages.recognise(village, record, bounds, fades, standings, away);
    }
}

#[cfg(test)]
mod tests;
