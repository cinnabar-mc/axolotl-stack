//! Villages through a real server: who belongs to one, what it remembers of
//! players, the golems it makes and whom they attack, the children its
//! villagers have, the food they share and the fields they work. Single
//! villagers are in [`villager`](super::villager).

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::game_rules::GameRuleValue;
use uuid::Uuid;
use zuri_nbt::NBTTag;

use super::drowned::summon;
use super::facets::{Arena, SURFACE};
use super::pets::{decode, encode, flag, wait};
use super::raiders::{GROUND, data, hit, target, tough_player};
use super::villager::{
    UNSKILLED, VILLAGER, WORK, claims, family, fire, look, put, put_bed, village, villager,
    wide_village,
};
use crate::dimension::Dimension;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    DroppedItem, GameMode, Health, ItemEntityStack, PlayerUuid, Position, RuntimeId,
};
use crate::entity::mob::ai::flower::Offers;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::RandomStrollGoal;
use crate::entity::mob::components::copper_golem::{OfferFlowerGoal, TakeFlowerGoal};
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::persistence::{MobUniqueId, encode_for_tests, restore_mob};
use crate::entity::mob::state::Dead;
use crate::entity::mob::trade::Trades;
use crate::entity::mob::village::NextLook;
use crate::entity::mob::village::census::{LastWorked, tick_villages};
use crate::entity::mob::village::poi::{Claims, set_claims};
use crate::entity::mob::village::saved;
use crate::entity::mob::village::settlement::{Member, Role, VillageId, Villages};
use crate::entity::mob::village::standing::{HOSTILE, Who};
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::farming::{self, FarmWork};
use crate::server::game::world_stack;
use crate::storage::level::RawRecord;
use crate::world::ecs::{ChunkData, ChunkManager, PendingActorRestore, world_to_chunk_coords};
use crate::world::rules::{Difficulty, GameRules};
use crate::world::scoreboard::PlayerUniqueId;

const GOLEM: &str = "minecraft:iron_golem";
const FROM_VILLAGE: &str = "minecraft:from_village";
const FARMER: &str = "minecraft:become_farmer";
const FARM_WORK: &str = "minecraft:schedule_work_farmer";
const STEVE: Uuid = Uuid::from_u128(1);
const BED: IVec3 = IVec3::new(-4, 64, 1);

/// A player the village can tell apart, able to outlive a golem.
fn steve(a: &mut Arena) -> Entity {
    let player = tough_player(a);
    let mut player = a.world().entity_mut(player);
    player.insert((PlayerUuid(STEVE), GameMode::Survival));
    player.id()
}

fn village_of(a: &mut Arena, mob: Entity) -> Option<VillageId> {
    a.world().get::<Member>(mob).map(|member| member.village)
}

/// What the village `id` thinks of Steve.
fn standing(a: &mut Arena, id: VillageId) -> i32 {
    let villages = a.world().resource::<Villages>();
    villages.get(id).unwrap().standings.of(STEVE)
}

fn give(a: &mut Arena, mob: Entity, item: &str, count: u8) {
    let stack = world_stack(a.world(), item, count).unwrap();
    let mut inventory = a.world().get_mut::<MobInventory>(mob).unwrap();
    assert!(inventory.add(stack).is_empty());
}

fn has(a: &mut Arena, mob: Entity, item: &str) -> u32 {
    a.world().get::<MobInventory>(mob).unwrap().count(item)
}

/// How many of `item` lie on the ground.
fn dropped(a: &mut Arena, item: &str) -> u32 {
    let world = a.world();
    let mut items = world.query_filtered::<&ItemEntityStack, With<DroppedItem>>();
    items
        .iter(world)
        .filter(|stack| stack.0.item_id() == item)
        .map(|stack| u32::from(stack.0.count))
        .sum()
}

fn count_of(a: &mut Arena, identifier: &str) -> usize {
    let world = a.world();
    let mut mobs = world.query_filtered::<&MobKind, Without<Dead>>();
    mobs.iter(world)
        .filter(|kind| &*kind.0.identifier == identifier)
        .count()
}

fn blow(attacker: Entity) -> combat::Hit {
    hit(1.0, ActorDamageCause::EntityAttack, Some(attacker))
}

/// The first villager to claim a bed founds a village; the next joins it, a golem of a village standing there too.
/// With its last claim it is gone and nothing of it is left.
#[test]
fn a_village_lives_as_long_as_somebody_claims_a_place_in_it() {
    let mut a = village(41, WORK);
    steve(&mut a);
    put_bed(&mut a, BED);
    put_bed(&mut a, BED + IVec3::X * 20);
    let founder = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, founder);
    let id = village_of(&mut a, founder).expect("a village");
    let villages = a.world().resource::<Villages>();
    let known = villages.get(id).unwrap().standings.iter().count();
    assert_eq!(known, 0, "founding it earns nobody anything");
    let other = villager(&mut a, UNSKILLED, GROUND + DVec3::X * 3.0);
    look(&mut a, other);
    assert!(claims(&mut a, other).bed.is_some());
    assert_eq!(village_of(&mut a, other), Some(id));
    // A homeless villager counts as well: it needs a bed there.
    let homeless = villager(&mut a, UNSKILLED, GROUND + DVec3::Z * 3.0);
    look(&mut a, homeless);
    let golem = summon(&mut a, GOLEM, FROM_VILLAGE, GROUND - DVec3::Z * 6.0, 0.0);
    a.world().entity_mut(golem).insert(NextLook(0));
    a.ticks(2);
    let village = a.world().resource::<Villages>().get(id).unwrap();
    assert_eq!(village.villagers(), [founder, other, homeless]);
    assert_eq!(village.defenders(), [golem]);
    assert!(village.bounds().contains(BED));

    a.world().despawn(founder);
    a.ticks(1);
    let villages = a.world().resource::<Villages>();
    assert!(villages.get(id).is_some(), "it goes on with the other bed");
    a.world().despawn(other);
    a.ticks(1);
    assert_eq!(a.world().resource::<Villages>().len(), (0, 0));
    // The golem belongs to nothing any more, and looks without harm.
    a.world().entity_mut(golem).insert(NextLook(0));
    a.ticks(2);
    assert_eq!(village_of(&mut a, golem), None);
}

/// A villager with a bed and a fletching table takes the job only while a player is near,
/// also in chunks that tick without one: as in each of BDS 1.26.51's recorded rooms,
/// which have both beside it.
#[test]
fn a_villager_takes_a_job_only_near_a_player_as_on_bds() {
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/village_player.json"
    ))
    .unwrap();
    let mut rooms = [0, 0];
    for (room, seen) in recorded["cases"].as_object().unwrap() {
        let away = room.split(' ').nth(1).unwrap().parse::<f64>().unwrap();
        let took = |entry: &serde_json::Value| {
            entry[1] == "profession 0" && entry[2].as_i64().is_some_and(|job| job != 0)
        };
        let runs = seen["only"].as_array().unwrap();
        let on_bds = runs
            .iter()
            .all(|run| run.as_array().unwrap().iter().any(took));
        let mut a = village(43, WORK);
        a.move_player(GROUND + DVec3::X * away);
        let site = IVec3::new(4, 64, 0);
        put(&mut a, site, "minecraft:fletching_table");
        put_bed(&mut a, BED);
        let mob = villager(&mut a, UNSKILLED, GROUND);
        look(&mut a, mob);
        assert_eq!(claims(&mut a, mob).bed, Some(BED), "{room}");
        let ours = claims(&mut a, mob).job;
        assert_eq!(ours, on_bds.then_some(site), "{room}");
        rooms[usize::from(on_bds)] += 1;
    }
    assert_eq!(rooms, [5, 7]);
}

/// Hurting and killing villagers costs a player its standing, which one of the
/// villagers takes along when it unloads and gives back when it returns.
#[test]
fn a_village_remembers_a_player_over_a_reload() {
    let mut a = village(42, WORK);
    let player = steve(&mut a);
    put_bed(&mut a, BED);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    let id = village_of(&mut a, mob).unwrap();
    let before = standing(&mut a, id);
    let victim = villager(&mut a, UNSKILLED, GROUND + DVec3::X * 4.0);
    look(&mut a, victim);
    for _ in 0..4 {
        hurt_mob(a.world(), mob, blow(player));
        a.ticks(11);
    }
    assert_eq!(standing(&mut a, id), before - 4);
    let saves_standings = |a: &mut Arena, mob: Entity| {
        let name = b"UnastarStandings";
        let record = encode_for_tests(a.world(), mob);
        record.windows(name.len()).any(|bytes| bytes == name)
    };
    assert!(saves_standings(&mut a, mob));
    assert!(!saves_standings(&mut a, victim), "one of them is enough");
    let deadly = combat::Hit {
        damage: 1000.0,
        ..blow(player)
    };
    hurt_mob(a.world(), victim, deadly);
    assert_eq!(standing(&mut a, id), before - 6);
    // A cow is nobody the village knows.
    let cow = a.adult("minecraft:cow", GROUND + DVec3::X * 6.0);
    a.ticks(11);
    hurt_mob(a.world(), mob, blow(cow));
    assert_eq!(standing(&mut a, id), before - 6);

    let record = encode_for_tests(a.world(), mob);
    a.world().despawn(mob);
    a.ticks(30);
    assert_eq!(a.world().resource::<Villages>().len(), (0, 0));
    let back = restore_mob(a.world(), &record).unwrap();
    let id = village_of(&mut a, back).expect("its bed is there");
    assert_eq!(standing(&mut a, id), before - 6);
}

/// Who joins its first village is worth 5 to each player it has an opinion of, the
/// others get nothing, and it is worth nothing in a second one or when it comes back.
#[test]
fn a_newcomer_speaks_for_the_players_a_village_knows() {
    let mut a = village(63, WORK);
    let player = steve(&mut a);
    put_bed(&mut a, BED);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    let id = village_of(&mut a, mob).unwrap();
    let other = villager(&mut a, UNSKILLED, GROUND + DVec3::X * 3.0);
    look(&mut a, other);
    let villages = a.world().resource::<Villages>();
    let known = villages.get(id).unwrap().standings.iter().count();
    assert_eq!(known, 0, "nobody did anything yet");
    hurt_mob(a.world(), mob, blow(player));
    assert_eq!(standing(&mut a, id), -1);
    let newcomer = villager(&mut a, UNSKILLED, GROUND + DVec3::Z * 3.0);
    look(&mut a, newcomer);
    assert_eq!(standing(&mut a, id), 4);
    look(&mut a, newcomer);
    let record = encode_for_tests(a.world(), newcomer);
    a.world().despawn(newcomer);
    let back = restore_mob(a.world(), &record).unwrap();
    look(&mut a, back);
    assert_eq!(standing(&mut a, id), 4, "once");
    for z in [4.0, 5.0] {
        let newcomer = villager(&mut a, UNSKILLED, GROUND + DVec3::Z * z);
        look(&mut a, newcomer);
    }
    assert_eq!(standing(&mut a, id), 10, "it thinks no better of anyone");
}

/// The people of a village BDS 1.26.51 founded, and those of a world of ours that it
/// opened and saved: each is loaded with
/// its places, its village, its trade and when it last worked, and is saved with every
/// tag of its village and trade that BDS writes, in the same types.
#[test]
fn the_people_bds_saved_come_back() {
    let native =
        include_str!("../../../../../unastar-data/data/measured/technical/village_native.json");
    let taken_over =
        include_str!("../../../../../unastar-data/data/measured/technical/village_world.json");
    come_back(native, 11, [10, 0, 1], true);
    come_back(taken_over, 13, [10, 1, 11], false);
}

/// Loads the `people` of a recording, whose first village has so many villagers, golems
/// and players it knows.
fn come_back(recording: &str, count: usize, first: [usize; 3], native: bool) {
    use crate::entity::mob::persistence::bds_zombie::nbt;
    let recording: serde_json::Value = serde_json::from_str(recording).unwrap();
    // `nbt` reads a bare text; the fixture names every type.
    fn bare(value: &serde_json::Value) -> serde_json::Value {
        use serde_json::Value;
        match value {
            Value::Object(fields) => match fields.get("String").filter(|_| fields.len() == 1) {
                Some(text) => text.clone(),
                None => {
                    let fields = fields.iter().map(|(name, one)| (name.clone(), bare(one)));
                    Value::Object(fields.collect())
                }
            },
            Value::Array(items) => items.iter().map(bare).collect(),
            other => other.clone(),
        }
    }
    let bytes = |value: &serde_json::Value| {
        let NBTTag::Compound(fields) = nbt(&bare(value)) else {
            panic!("a record");
        };
        encode(fields.0)
    };
    let villages = recording["villages"].as_object().unwrap();
    let records: Vec<RawRecord> = villages
        .iter()
        .flat_map(|(key, parts)| {
            let parts = parts.as_object().unwrap().iter();
            parts.map(move |(part, record)| (format!("{key}_{part}").into_bytes(), bytes(record)))
        })
        .collect();
    let mut a = village(64, WORK);
    let known = saved::read(&records).remove(&Dimension::Overworld).unwrap();
    a.world().insert_resource(known);
    let people = recording["people"].as_array().unwrap();
    assert_eq!(people.len(), count);
    let mut home = std::collections::HashMap::new();
    for person in people {
        let (record, bds) = (bytes(person), decode(&bytes(person)));
        let NBTTag::String(village) = &bds["DwellingUniqueID"] else {
            panic!("a text");
        };
        let mob = restore_mob(a.world(), &record).unwrap();
        let villager = bds.contains_key("ReactToBell");
        if villager {
            let id = village_of(&mut a, mob).expect("it has a bed");
            assert_eq!(*home.entry(village.0.clone()).or_insert(id), id);
            assert!(claims(&mut a, mob).bed.is_some());
            let trades = a
                .world()
                .get::<Trades>(mob)
                .map(|trades| trades.offers.len());
            assert_eq!(trades.is_some(), bds.contains_key("Offers"));
            assert_eq!(claims(&mut a, mob).job.is_some(), trades.is_some());
            let worked = a.world().get::<LastWorked>(mob).is_some();
            assert_eq!(worked, bds.contains_key("HasResupplied"));
        }
        let ours = decode(&encode_for_tests(a.world(), mob));
        for (name, theirs) in &bds {
            // Common to all actors, and not of a village.
            if ["IsBaby", "Pos", "properties", "definitions"].contains(&name.as_str())
                || (!villager && ["TradeTier", "TradeExperience", "Variant"].contains(&&**name))
            {
                continue;
            }
            let saved = ours
                .get(name)
                .unwrap_or_else(|| panic!("{name} is missing"));
            let kind = std::mem::discriminant::<NBTTag>;
            assert_eq!(kind(saved), kind(theirs), "{name}");
            // Those of this world had not been given ours: it has joined a village.
            if name == "RewardPlayersOnFirstFounding" && !native {
                continue;
            }
            assert_eq!(saved, theirs, "{name}");
        }
    }
    assert_eq!(home.len(), villages.len());
    let (key, parts) = villages.iter().next().unwrap();
    let id = home[key.rsplit_once('_').unwrap().1];
    let village = a.world().resource::<Villages>().get(id).unwrap();
    let bounds = village.bounds();
    let corner = |axis: &str| parts["INFO"][axis]["Int"].as_i64().unwrap() as i32;
    let min = IVec3::new(corner("X0"), corner("Y0"), corner("Z0"));
    let max = IVec3::new(corner("X1"), corner("Y1"), corner("Z1"));
    assert_eq!((bounds.min, bounds.max), (min, max));
    let known = village.standings.iter().count();
    let people = [village.villagers().len(), village.defenders().len(), known];
    assert_eq!(people, first);
}

/// A villager BDS saved has none of our tags: its bed, its job site, its village and
/// what that thinks of a player are in the village's records, and so is the golem
/// that is not loaded. The village is saved under the same name again.
#[test]
fn a_village_bds_saved_goes_on() {
    let mut a = village(60, WORK);
    let player = steve(&mut a);
    a.world().entity_mut(player).insert(PlayerUniqueId(-5));
    put_bed(&mut a, BED);
    put(&mut a, BED + IVec3::Z * 2, "minecraft:fletching_table");
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    let golem = summon(&mut a, GOLEM, FROM_VILLAGE, GROUND + DVec3::X * 6.0, 0.0);
    a.world().entity_mut(golem).insert(NextLook(0));
    a.ticks(2);
    let id = village_of(&mut a, mob).unwrap();
    let places = claims(&mut a, mob);
    assert!(places.bed.is_some() && places.job.is_some());
    let bounds = a.world().resource::<Villages>().get(id).unwrap().bounds();
    {
        let mut villages = a.world().resource_mut::<Villages>();
        let village = villages.get_mut(id).unwrap();
        let met = Who {
            uuid: Some(STEVE),
            id: Some(-5),
        };
        village.standings.change(met, -4);
    }
    let records = saved::save(a.world()).expect("the world has its villages");
    assert_eq!(records.len(), 4);

    let bds = |a: &mut Arena, mob: Entity| {
        let mut fields = decode(&encode_for_tests(a.world(), mob));
        fields.retain(|name, _| !name.starts_with("Unastar"));
        encode(fields)
    };
    let (person, guard) = (bds(&mut a, mob), bds(&mut a, golem));
    for mob in [mob, golem] {
        a.world().despawn(mob);
    }
    a.ticks(2);
    assert_eq!(a.world().resource::<Villages>().len(), (0, 0));
    let gone = saved::save(a.world()).unwrap();
    assert!(gone.is_empty(), "both died");

    let known = saved::read(&records).remove(&Dimension::Overworld).unwrap();
    a.world().insert_resource(known);
    let mob = restore_mob(a.world(), &person).unwrap();
    // There is no bell.
    assert_eq!(claims(&mut a, mob), places);
    let id = village_of(&mut a, mob).expect("its bed founds it again");
    let villages = a.world().resource::<Villages>();
    let village = villages.get(id).unwrap();
    assert_eq!(village.bounds(), bounds);
    assert_eq!(village.standings.of(Who::by_id(-5)), -4);
    assert_eq!(village.standings.of(STEVE), 0, "not met yet");
    assert_eq!(villages.golems(id), 1, "it is somewhere");
    let known = Who::of(a.world(), player).unwrap();
    let villages = a.world().resource::<Villages>();
    assert_eq!(villages.get(id).unwrap().standings.of(known), -4);
    let golem = restore_mob(a.world(), &guard).unwrap();
    assert_eq!(village_of(&mut a, golem), Some(id));
    assert_eq!(a.world().resource::<Villages>().golems(id), 1);
    look(&mut a, mob);
    let keys = |records: Vec<RawRecord>| records.into_iter().map(|(key, _)| key);
    let again = saved::save(a.world()).unwrap();
    assert!(keys(again).eq(keys(records)));
}

/// A golem that dies before it ever looked for its village is forgotten too, and so is
/// one, and a villager with its bed, whose death was saved with their chunk and not in the
/// village's records: once the chunk is there without them. Until its actors are, they
/// count.
#[test]
fn the_dead_do_not_count_for_ever() {
    let mut a = village(62, WORK);
    put_bed(&mut a, BED);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    let id = village_of(&mut a, mob).unwrap();
    let bounds = |a: &mut Arena, id| {
        let villages = a.world().resource::<Villages>();
        villages.get(id).unwrap().bounds()
    };
    let small = bounds(&mut a, id);
    // Another one whose bed is where no chunk is loaded.
    let far = villager(&mut a, UNSKILLED, GROUND + DVec3::X * 3.0);
    let bed = Some(BED + IVec3::X * 60);
    let away = Claims {
        bed,
        ..Claims::default()
    };
    set_claims(a.world(), far, away);
    look(&mut a, far);
    let wide = bounds(&mut a, id);
    assert_eq!(wide.max.x, BED.x + 60);
    let golem = summon(&mut a, GOLEM, FROM_VILLAGE, GROUND + DVec3::X * 6.0, 0.0);
    a.world().entity_mut(golem).insert(NextLook(0));
    a.ticks(2);
    let records = saved::save(a.world()).unwrap();
    let person = encode_for_tests(a.world(), mob);
    let guard = encode_for_tests(a.world(), golem);
    for mob in [mob, far, golem] {
        a.world().despawn(mob);
    }
    a.ticks(2);
    let golems = |a: &mut Arena, id| a.world().resource::<Villages>().golems(id);
    for dies_here in [true, false] {
        let known = saved::read(&records).remove(&Dimension::Overworld).unwrap();
        a.world().insert_resource(known);
        if dies_here {
            let golem = restore_mob(a.world(), &guard).unwrap();
            assert_eq!(village_of(&mut a, golem), None, "it has not looked yet");
            a.world().despawn(golem);
        }
        // Its chunk still has actors to bring.
        let (x, z) = world_to_chunk_coords(GROUND.x as i32, GROUND.z as i32);
        let chunks = a.world().resource::<ChunkManager>();
        let chunk = chunks.get_by_coords(x, z).unwrap();
        let mob = restore_mob(a.world(), &person).unwrap();
        let id = village_of(&mut a, mob).unwrap();
        assert_eq!(golems(&mut a, id), usize::from(!dies_here));
        assert_eq!(bounds(&mut a, id), wide);
        if !dies_here {
            let world = a.world();
            world
                .entity_mut(chunk)
                .insert(PendingActorRestore(Vec::new()));
            saved::drop_missing(world, id);
            assert_eq!(golems(&mut a, id), 1, "it may be among them");
            a.world().entity_mut(chunk).remove::<PendingActorRestore>();
        }
        wait(&mut a, 400, "the village is counted", |a| {
            let villages = a.world().resource::<Villages>();
            villages.get(id).unwrap().bounds() == small
        });
        assert_eq!(golems(&mut a, id), 0);
        let left = saved::save(a.world()).unwrap();
        assert_eq!(left.len(), 4, "the one that lives is still there");
        a.world().despawn(mob);
        a.ticks(2);
        assert!(saved::save(a.world()).unwrap().is_empty());
    }
}

/// A village stays as large as it was saved whoever of it is loaded first, over any
/// number of starts, and its golem names it though it unloads after it.
#[test]
fn a_village_does_not_grow_with_restarts() {
    let mut a = village(65, WORK);
    let beds = [BED, BED + IVec3::X * 12, BED - IVec3::X * 8];
    let mut people = Vec::new();
    for (bed, x) in beds.into_iter().zip([-3.0, 7.0, -11.0]) {
        put_bed(&mut a, bed);
        let mob = villager(&mut a, UNSKILLED, GROUND + DVec3::X * x);
        look(&mut a, mob);
        assert_eq!(claims(&mut a, mob).bed, Some(bed));
        people.push(mob);
    }
    let bounds = |a: &mut Arena, mob: Entity| {
        let id = village_of(a, mob).unwrap();
        a.world().resource::<Villages>().get(id).unwrap().bounds()
    };
    let first = bounds(&mut a, people[0]);
    for _ in 0..3 {
        let records = saved::save(a.world()).unwrap();
        let bytes: Vec<Vec<u8>> = people
            .iter()
            .map(|mob| encode_for_tests(a.world(), *mob))
            .collect();
        for mob in people.drain(..) {
            a.world().despawn(mob);
        }
        a.ticks(2);
        let known = saved::read(&records).remove(&Dimension::Overworld).unwrap();
        a.world().insert_resource(known);
        // The one that came last founds it again.
        for record in bytes.iter().rev() {
            let mob = restore_mob(a.world(), record).unwrap();
            assert_eq!(bounds(&mut a, mob), first);
            people.push(mob);
        }
    }
    let golem = summon(&mut a, GOLEM, FROM_VILLAGE, GROUND + DVec3::Z * 6.0, 0.0);
    a.world().entity_mut(golem).insert(NextLook(0));
    a.ticks(2);
    let named = |a: &mut Arena| {
        let record = decode(&encode_for_tests(a.world(), golem));
        record["DwellingUniqueID"].clone()
    };
    let village = named(&mut a);
    a.world().insert_resource(Villages::default());
    assert_eq!(named(&mut a), village);
}

/// A cow that a village's records name is no villager for it.
#[test]
fn a_records_word_makes_nobody_a_villager() {
    let mut a = village(61, WORK);
    put_bed(&mut a, BED);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    let records = saved::save(a.world()).unwrap();
    let cow = a.adult("minecraft:cow", GROUND + DVec3::X * 4.0);
    let named = a.world().get::<MobUniqueId>(mob).unwrap().0;
    let mut fields = decode(&encode_for_tests(a.world(), cow));
    fields.insert("UniqueID".into(), NBTTag::Long(named.into()));
    for mob in [mob, cow] {
        a.world().despawn(mob);
    }
    a.ticks(2);
    let known = saved::read(&records).remove(&Dimension::Overworld).unwrap();
    a.world().insert_resource(known);
    let cow = restore_mob(a.world(), &encode(fields)).unwrap();
    assert_eq!(village_of(&mut a, cow), None);
    assert!(a.world().get::<Claims>(cow).is_none());
}

/// What the village BDS 1.26.51 saved thought of players who each did one thing to a
/// villager, a child or a summoned golem, or nothing.
#[test]
fn a_village_thinks_of_players_as_on_bds() {
    use serde_json::Value;
    let recording: Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/village_standings.json"
    ))
    .unwrap();
    let mut a = village(59, WORK);
    let player = steve(&mut a);
    put_bed(&mut a, BED);
    let founder = villager(&mut a, UNSKILLED, GROUND - DVec3::X * 3.0);
    look(&mut a, founder);
    let id = village_of(&mut a, founder).unwrap();
    let cases = recording["standings"].as_object().unwrap();
    assert!(cases.len() >= 16);
    for (number, (deed, seen)) in (100..).zip(cases) {
        let uuid = Uuid::from_u128(number);
        a.world().entity_mut(player).insert(PlayerUuid(uuid));
        if deed != "nothing" {
            let (blows, whom) = deed.split_once(" at a ").unwrap();
            let blows: u32 = blows.parse().unwrap();
            let (whom, last) = whom.split_once(", ").unwrap_or((whom, ""));
            let feet = GROUND + DVec3::X * 4.0;
            let victim = match whom {
                "summoned golem" => summon(&mut a, GOLEM, "minecraft:from_player", feet, 0.0),
                _ => a.spawn(VILLAGER, feet, whom == "child"),
            };
            a.world().entity_mut(victim).insert(NextLook(0));
            a.ticks(3);
            for number in 1..=blows {
                let deadly = number == blows && last == "the last one deadly";
                let damage = if deadly { 1000.0 } else { 1.0 };
                let hit = combat::Hit {
                    damage,
                    ..blow(player)
                };
                hurt_mob(a.world(), victim, hit);
                assert_eq!(a.world().get::<Dead>(victim).is_some(), deadly);
                if !deadly {
                    a.world().get_mut::<Health>(victim).unwrap().current = 20.0;
                    a.ticks(11);
                }
            }
            a.world().despawn(victim);
        }
        let villages = a.world().resource::<Villages>();
        let mut standings = villages.get(id).unwrap().standings.iter();
        let ours = standings.find(|one| one.who.uuid == Some(uuid));
        let ours = ours.map(|one| i64::from(one.value));
        // The same 40 seconds and more than four minutes later.
        for later in seen.as_object().unwrap().values() {
            for value in later.as_array().unwrap() {
                assert_eq!(ours, value.as_i64(), "{deed}");
            }
        }
    }
}

/// `behavior.defend_village_target`: the golem a village made turns on a
/// player in bad standing once a villager is hurt; one a player built and one
/// whose village thinks better of the player do not. No golem attacks a creative
/// player, nor any player on Peaceful.
#[test]
fn village_golems_defend_their_village() {
    const SURVIVAL: (GameMode, Difficulty) = (GameMode::Survival, Difficulty::Normal);
    const CREATIVE: (GameMode, Difficulty) = (GameMode::Creative, Difficulty::Normal);
    const PEACEFUL: (GameMode, Difficulty) = (GameMode::Survival, Difficulty::Peaceful);
    for (event, hurts, standing_change, (mode, difficulty), attacks) in [
        // BDS: who hurts a villager before its eyes is let be, if the village thinks
        // no worse of them, and who is in bad standing while nobody is hurt.
        // The blow itself costs one.
        (FROM_VILLAGE, true, 0, SURVIVAL, false),
        (FROM_VILLAGE, true, HOSTILE + 2, SURVIVAL, false),
        ("minecraft:from_player", true, 0, SURVIVAL, false),
        (FROM_VILLAGE, true, HOSTILE + 1, SURVIVAL, true),
        (FROM_VILLAGE, false, HOSTILE, SURVIVAL, false),
        // BDS: a golem nobody's village made goes for no one, not even at -30.
        ("minecraft:from_player", false, -60, SURVIVAL, false),
        (FROM_VILLAGE, true, HOSTILE, CREATIVE, false),
        (FROM_VILLAGE, true, HOSTILE, PEACEFUL, false),
    ] {
        let mut a = village(43, WORK);
        let player = steve(&mut a);
        a.world().entity_mut(player).insert(mode);
        a.world().insert_resource(difficulty);
        a.move_player(GROUND + DVec3::X * 7.0);
        put_bed(&mut a, BED);
        let mob = villager(&mut a, UNSKILLED, GROUND);
        look(&mut a, mob);
        let id = village_of(&mut a, mob).unwrap();
        let villages = &mut a.world().resource_mut::<Villages>();
        let standings = &mut villages.get_mut(id).unwrap().standings;
        standings.change(STEVE, standing_change);
        let golem = summon(&mut a, GOLEM, event, GROUND + DVec3::X * 3.0, 0.0);
        a.world().entity_mut(golem).insert(NextLook(0));
        a.ticks(2);
        if hurts {
            hurt_mob(a.world(), mob, blow(player));
        }
        let mut turned = false;
        for _ in 0..280 {
            a.ticks(1);
            turned |= target(&mut a, golem) == Some(player);
        }
        assert_eq!(
            turned, attacks,
            "{event} {hurts} {standing_change} {mode:?} {difficulty:?}"
        );
    }
}

/// `behavior.move_towards_dwelling_restriction`: a golem outside its village
/// walks back into it.
#[test]
fn a_golem_that_left_its_village_walks_back() {
    let mut a = village(51, WORK);
    let bed = IVec3::new(-14, 64, 1);
    put_bed(&mut a, bed);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    let feet = GROUND + DVec3::X * 5.0;
    let golem = summon(&mut a, GOLEM, FROM_VILLAGE, feet, 0.0);
    a.world().entity_mut(golem).insert(NextLook(0));
    a.ticks(2);
    assert_eq!(village_of(&mut a, golem), village_of(&mut a, mob));
    // The village ends 32 blocks east of its bed.
    let outside = DVec3::new(28.5, SURFACE, 0.5);
    a.world().get_mut::<Position>(golem).unwrap().0 = outside;
    wait(&mut a, 900, "it walks back", |a| a.feet(golem).x < 19.0);
}

/// `behavior.take_flower`: a villager's child walks up to the poppy an iron
/// golem holds out to it. An adult does not care.
#[test]
fn a_child_goes_to_the_golems_poppy() {
    let mut a = village(54, WORK);
    let child = a.spawn(VILLAGER, GROUND + DVec3::X * 5.0, true);
    a.adult(VILLAGER, GROUND - DVec3::X * 2.0);
    let golem = a.adult(GOLEM, GROUND);
    for mob in [child, golem] {
        a.world().entity_mut(mob).remove::<RandomStrollGoal>();
    }
    a.ticks(1);
    a.world().get_mut::<OfferFlowerGoal>(golem).unwrap().chance = 1.0;
    a.world().get_mut::<TakeFlowerGoal>(child).unwrap().wait = (5, 10);
    let shown = |a: &mut Arena, event: EnumsActorEvent| {
        let id = a.world().get::<RuntimeId>(golem).unwrap().0;
        let packets = a.packets();
        packets.iter().any(|packet| {
            matches!(packet, McpePacketData::ActorEventPacket(sent)
                if sent.event_id == event && sent.target_runtime_id.actor_runtime_id == id as u64)
        })
    };
    a.packets();
    wait(&mut a, 40, "it offers the child one", |a| {
        a.world().get::<Offers>(golem).is_some()
    });
    assert!(shown(&mut a, EnumsActorEvent::StartOfferFlower));
    a.world().get_mut::<OfferFlowerGoal>(golem).unwrap().chance = 0.0;
    wait(&mut a, 600, "the child is there", |a| {
        a.feet(child).distance(a.feet(golem)) < 3.0
    });
    wait(&mut a, 600, "it takes the flower", |a| {
        a.world().get::<Offers>(golem).is_none()
    });
    assert!(shown(&mut a, EnumsActorEvent::StopOfferFlower));
}

/// A golem whose chunk is unloaded still counts for its village, and belongs to
/// it when it is back. One that is gone for good does not.
#[test]
fn an_unloaded_golem_still_counts() {
    let mut a = village(53, WORK);
    put_bed(&mut a, BED);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    let id = village_of(&mut a, mob).unwrap();
    let golem = summon(&mut a, GOLEM, FROM_VILLAGE, GROUND + DVec3::X * 6.0, 0.0);
    a.world().entity_mut(golem).insert(NextLook(0));
    a.ticks(2);
    let golems = |a: &mut Arena| a.world().resource::<Villages>().golems(id);
    assert_eq!(golems(&mut a), 1);

    let record = encode_for_tests(a.world(), golem);
    let feet = a.feet(golem).floor().as_ivec3();
    let (x, z) = world_to_chunk_coords(feet.x, feet.z);
    let world = a.world();
    let chunks = world.resource::<ChunkManager>();
    let chunk = chunks.get_by_coords(x, z).unwrap();
    // An unload takes out the blocks and then the mobs.
    let blocks = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    world.despawn(golem);
    world.entity_mut(chunk).insert(blocks);
    assert_eq!(golems(&mut a), 1, "unloaded");
    let back = restore_mob(a.world(), &record).unwrap();
    assert_eq!(village_of(&mut a, back), Some(id));
    assert_eq!(golems(&mut a), 1, "loaded again");
    a.world().despawn(back);
    assert_eq!(golems(&mut a), 0, "gone for good");
}

/// A village with 20 beds and 10 housed villagers makes one iron golem once
/// three in four of them worked, and no second one, not even before the
/// village is counted again.
#[test]
fn a_working_village_makes_one_golem() {
    let mut a = village(44, WORK);
    let beds = (0..20).map(|index| IVec3::new(index % 10 * 2 - 10, 64, index / 10 * 4 + 1));
    for bed in beds {
        put_bed(&mut a, bed);
    }
    let villagers: Vec<Entity> = (0..10_i32)
        .map(|index| {
            let feet = DVec3::new(f64::from(index * 2) - 9.5, SURFACE, -3.5);
            let mob = villager(&mut a, UNSKILLED, feet);
            look(&mut a, mob);
            assert!(claims(&mut a, mob).bed.is_some(), "villager {index}");
            mob
        })
        .collect();
    let id = village_of(&mut a, villagers[0]).unwrap();
    let wants = |a: &mut Arena| {
        // Longer than from one census to the next.
        a.ticks(120);
        let village = a.world().resource::<Villages>().get(id).unwrap();
        assert_eq!(village.census.beds, Some(20));
        village.census.wants_golem
    };
    let work = |a: &mut Arena, mobs: &[Entity]| {
        let now = a.world().resource::<TickCounter>().current;
        for &mob in mobs {
            a.world().entity_mut(mob).insert(LastWorked(now));
        }
    };
    work(&mut a, &villagers[..7]);
    assert!(!wants(&mut a), "seven of ten worked");
    work(&mut a, &villagers[..8]);
    assert!(wants(&mut a), "eight of ten worked");

    // One tick in 700 tries: run the village alone. Only here may mobs
    // appear by themselves.
    a.world().resource_mut::<GameRules>().do_mob_spawning = true;
    let mut tries = 0;
    while count_of(&mut a, GOLEM) == 0 {
        a.world().run_system_once(tick_villages).unwrap();
        tries += 1;
        assert!(tries < 40_000, "no golem");
    }
    for _ in 0..5_000 {
        a.world().run_system_once(tick_villages).unwrap();
    }
    assert_eq!(count_of(&mut a, GOLEM), 1, "one at a time");
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    assert!(!wants(&mut a), "it has its golem");
    let village = a.world().resource::<Villages>().get(id).unwrap();
    let golem = village.defenders()[0];
    let bounds = village.bounds();
    let feet = a.feet(golem);
    assert!(bounds.contains(feet.floor().as_ivec3()), "at {feet}");
    let member = a.world().get::<Member>(golem).unwrap();
    assert_eq!(member.role, Role::Defender);
    assert_eq!(count_of(&mut a, GOLEM), 1);
}

/// A village deals out the places its villagers ever had in reach, as BDS 1.26.51's: a bed,
/// work and the bell to one that stands up to 64 blocks outside it, a bed whose finder died or
/// went off too, but none that nobody saw, inside its bounds or not. One without a bed
/// belongs to the village all the same.
#[test]
fn a_village_deals_out_the_places_it_knows_as_on_bds() {
    #[derive(serde::Deserialize)]
    struct Recording {
        villages: std::collections::BTreeMap<String, Vec<std::collections::BTreeMap<String, One>>>,
        known: std::collections::BTreeMap<String, Vec<Known>>,
    }
    #[derive(serde::Deserialize)]
    struct One {
        beds: Option<[i32; 2]>,
        bells: Option<[i32; 2]>,
        work: Option<[i32; 2]>,
        #[serde(rename = "profession from tick")]
        profession: Option<[i64; 2]>,
    }
    #[derive(serde::Deserialize)]
    struct Known {
        #[serde(rename = "members at")]
        members: Vec<[i32; 2]>,
        #[serde(rename = "beds: villager at, head at")]
        beds: Vec<[[i32; 2]; 2]>,
    }
    const NITWIT: i64 = 14;
    let recording: Recording = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/village_pool.json"
    ))
    .unwrap();
    assert_eq!((recording.villages.len(), recording.known.len()), (6, 4));
    // The founder, so far west that everybody has ground to stand on.
    let base = IVec3::new(-30, 64, 0);
    let at = |x: i32, z: i32| (base + IVec3::new(x, 0, z)).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);

    for (scene, sessions) in recording.villages {
        let away = scene
            .split(' ')
            .find_map(|word| word.parse::<i32>().ok())
            .unwrap();
        let mut a = wide_village(48, WORK, 4);
        for z in [2, 4, 6] {
            put_bed(&mut a, base + IVec3::new(1, 0, z));
            let table = base + IVec3::new(-3, 0, z);
            put(&mut a, table, "minecraft:fletching_table");
        }
        put(&mut a, base - IVec3::X * 3, "minecraft:bell");
        let other = villager(&mut a, UNSKILLED, at(away, 0));
        look(&mut a, other);
        assert_eq!(claims(&mut a, other), Claims::default(), "{scene}: alone");
        let founder = villager(&mut a, UNSKILLED, at(0, 0));
        look(&mut a, founder);
        look(&mut a, other);
        let id = village_of(&mut a, founder);
        // At 98 blocks it stands 65 outside the bounds, at 96 it is 63.
        let belongs = sessions[0]["other"].beds.is_some();
        assert!(id.is_some(), "{scene}");
        assert_eq!(village_of(&mut a, other), id.filter(|_| belongs), "{scene}");
        let [own, far] = [founder, other].map(|mob| claims(&mut a, mob));
        assert!(own.bed != far.bed && own.job != far.job, "{scene}");
        if !belongs {
            assert_eq!(far, Claims::default(), "{scene}");
        }
        for ours in [Some(own), belongs.then_some(far)].into_iter().flatten() {
            assert!(
                ours.bed.is_some() && ours.job.is_some(),
                "{scene}: {ours:?}"
            );
            assert_eq!(ours.bell, Some(base - IVec3::X * 3), "{scene}");
        }
        for (who, theirs) in sessions.iter().flatten() {
            let has = who == "founder" || belongs;
            assert_eq!(theirs.beds.is_some(), has, "{scene}: {who}");
            assert_eq!(theirs.bells.is_some(), has, "{scene}: {who}");
            let nitwit = theirs.profession.is_some_and(|of| of[1] == NITWIT);
            assert_eq!(theirs.work.is_some(), has && !nitwit, "{scene}: {who}");
        }
    }

    for (scene, sessions) in recording.known {
        let seen = scene.contains("one that saw it");
        let far = if scene.starts_with("outside") { 45 } else { 27 };
        let mut a = wide_village(49, WORK, 3);
        put_bed(&mut a, base + IVec3::new(1, 0, 2));
        let mut hidden = vec![base + IVec3::X * far];
        if seen {
            hidden.push(base + IVec3::new(far, 0, 3));
        }
        for bed in &hidden {
            put_bed(&mut a, *bed);
        }
        let founder = villager(&mut a, UNSKILLED, at(0, 0));
        look(&mut a, founder);
        let mut people = vec![founder];
        if seen {
            let finder = villager(&mut a, UNSKILLED, at(far + 1, 1));
            look(&mut a, finder);
            assert!(claims(&mut a, finder).bed.is_some(), "{scene}");
            if scene.ends_with("killed") {
                a.world().despawn(finder);
                a.ticks(1);
            } else {
                a.world().get_mut::<Position>(finder).unwrap().0 = at(0, -4);
                people.push(finder);
            }
        }
        let other = villager(&mut a, UNSKILLED, at(far + 20, 0));
        people.push(other);
        for &mob in &people {
            look(&mut a, mob);
        }
        let id = village_of(&mut a, founder);
        let members = people.iter().filter(|&&mob| village_of(&mut a, mob) == id);
        let members = members.count();
        let beds: Vec<IVec3> = people
            .iter()
            .filter_map(|&mob| claims(&mut a, mob).bed)
            .collect();
        for theirs in &sessions {
            assert_eq!(members, theirs.members.len(), "{scene}");
            assert_eq!(beds.len(), theirs.beds.len(), "{scene}: {beds:?}");
            let taken = theirs.beds.iter().filter(|[_, head]| head[0] == far);
            let ours = beds.iter().filter(|bed| hidden.contains(bed)).count();
            assert_eq!(ours, taken.count(), "{scene}");
        }
    }
}

/// Golems and cats come to the villages they come to on BDS 1.26.51, each taken away at
/// once: golems to twenty beds and ten villagers when three in four of all worked, nitwits
/// and children counted, and a cat every 1,200 ticks to the tick from four beds on.
#[test]
fn golems_and_cats_come_to_a_village_as_on_bds() {
    #[derive(serde::Deserialize)]
    struct Recording {
        villages: std::collections::BTreeMap<String, Vec<Session>>,
    }
    /// When and where each came.
    #[derive(serde::Deserialize)]
    struct Session {
        iron_golems: Vec<(u64, f64, f64, f64)>,
        cats: Vec<(u64, f64, f64, f64)>,
    }
    const CAT: &str = "minecraft:cat";
    const BEAT: u64 = 1200;
    let recording: Recording = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/village_newcomers.json"
    ))
    .unwrap();
    assert_eq!(recording.villages.len(), 12);
    for (scene, sessions) in recording.villages {
        let numbers: Vec<i32> = scene
            .split([' ', ','])
            .filter_map(|word| word.parse().ok())
            .collect();
        let [beds, people, working] = numbers[..] else {
            panic!("{scene}");
        };
        let mut a = village(47, WORK);
        for index in 0..beds {
            put_bed(
                &mut a,
                IVec3::new(index % 10 * 2 - 10, 64, index / 10 * 4 + 1),
            );
        }
        let mobs: Vec<Entity> = (0..people)
            .map(|index| {
                let row = f64::from(index / 10);
                let feet = DVec3::new(f64::from(index % 10 * 2) - 9.5, SURFACE, -3.5 - row);
                let mob = if index == 9 && scene.contains("one child") {
                    a.spawn(VILLAGER, feet, true)
                } else {
                    villager(&mut a, UNSKILLED, feet)
                };
                look(&mut a, mob);
                assert!(claims(&mut a, mob).bed.is_some(), "{scene}: {index}");
                mob
            })
            .collect();
        if scene.contains(" 7 at work, ") {
            // One of the three without work was a nitwit.
            let world = a.world();
            let kind = world.get::<MobKind>(mobs[9]).unwrap().0.clone();
            let group = kind.definition.group("nitwit").unwrap();
            let change = crate::entity::definition::GroupChange::Add(group);
            crate::entity::definition::queue_group_change(world, mobs[9], change).unwrap();
            apply_pending_definitions(world);
        }
        let id = village_of(&mut a, mobs[0]).unwrap();
        let now = a.world().resource::<TickCounter>().current;
        for &mob in &mobs[..working as usize] {
            a.world().entity_mut(mob).insert(LastWorked(now));
        }
        let middle = {
            let villages = a.world().resource::<Villages>();
            villages.get(id).unwrap().bounds().centre()
        };
        // The village alone. Only here may mobs appear by themselves.
        a.world().resource_mut::<GameRules>().do_mob_spawning = true;
        let mut came = [Vec::new(), Vec::new()];
        for tick in 1..=8000u64 {
            a.world().resource_mut::<TickCounter>().current += 1;
            a.world().run_system_once(tick_villages).unwrap();
            for (kind, came) in [GOLEM, CAT].into_iter().zip(&mut came) {
                let world = a.world();
                let mut there = world.query::<(Entity, &MobKind, &Position)>();
                let one = there
                    .iter(world)
                    .find(|(_, of, _)| &*of.0.identifier == kind)
                    .map(|(mob, _, position)| (mob, position.0));
                let Some((mob, feet)) = one else { continue };
                let aside = (feet.floor().as_ivec3() - middle).with_y(0).abs();
                assert!(aside.max_element() <= 8, "{scene}: {kind} at {feet}");
                came.push(tick);
                world.despawn(mob);
            }
        }
        let [golems, cats] = came;
        for session in &sessions {
            // When one comes is chance: one tick in 700, by the Minecraft Wiki.
            assert_eq!(golems.is_empty(), session.iron_golems.is_empty(), "{scene}");
            assert_eq!(cats.is_empty(), session.cats.is_empty(), "{scene}");
            // Where they were left, once the only cat it may have was still there.
            let mut beats = session.cats.windows(2).map(|two| two[1].0 - two[0].0);
            assert!(beats.all(|gap| gap % BEAT == 0), "{scene}");
        }
        assert!(
            cats.windows(2).all(|two| two[1] - two[0] == BEAT),
            "{scene}"
        );
        assert!(cats.is_empty() || cats.len() >= 6, "{scene}: {cats:?}");
    }
}

/// Two villagers have as many children as there are free beds and bread for, no sooner
/// one after the other than on BDS, and each child costs both three loaves: as many as on BDS
/// 1.26.51 with the same beds and bread, in every session.
#[test]
fn villagers_have_the_children_they_have_on_bds() {
    #[derive(serde::Deserialize)]
    struct Recording {
        scenes: std::collections::BTreeMap<String, Vec<Session>>,
    }
    #[derive(serde::Deserialize)]
    struct Session {
        #[serde(rename = "children at")]
        children: Vec<u64>,
        #[serde(rename = "loaves left")]
        loaves: Vec<u32>,
    }
    const BREAD: &str = "minecraft:bread";
    let recording: Recording = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/village_children.json"
    ))
    .unwrap();
    assert_eq!(recording.scenes.len(), 4);
    for (scene, sessions) in recording.scenes {
        let (_, beds) = scene.split_once(", ").unwrap();
        let beds: i32 = beds.split_once(' ').unwrap().0.parse().unwrap();
        let mut a = village(45, WORK);
        for index in 0..beds {
            put_bed(&mut a, BED - IVec3::X * index * 2);
        }
        let pair = [0.0, 2.0].map(|x| villager(&mut a, UNSKILLED, GROUND + DVec3::X * x));
        for mob in pair {
            if !scene.ends_with("no bread") {
                give(&mut a, mob, BREAD, 12);
            }
            look(&mut a, mob);
        }
        let children = sessions[0].children.len();
        let mut births = Vec::new();
        for born in 1..=children {
            wait(&mut a, 6000, "a child", |a| {
                count_of(a, VILLAGER) == 2 + born
            });
            births.push(a.world().resource::<TickCounter>().current);
        }
        // Never sooner than BDS's, whose birth was seen up to 10 ticks late: a breeder
        // here is no faster. The bread came at 100.
        let gaps = |times: &[u64]| times.windows(2).map(|two| two[1] - two[0]).min();
        let seen = sessions
            .iter()
            .filter_map(|session| gaps(&[&[100][..], session.children.as_slice()].concat()));
        if let (Some(ours), Some(least)) = (gaps(&births), seen.min()) {
            assert!(ours + 10 >= least, "{scene}: {ours} after {least}");
        }
        // There is no bed for another one.
        a.ticks(1500);
        assert_eq!(count_of(&mut a, VILLAGER), 2 + children, "{scene}");
        let left = pair.map(|mob| has(&mut a, mob, BREAD));
        for session in &sessions {
            assert_eq!(session.children.len(), children, "{scene}");
            // The children were born with nothing.
            let theirs = session.loaves.iter().sum::<u32>() + dropped(&mut a, BREAD);
            assert_eq!(left.iter().sum::<u32>(), theirs, "{scene}");
        }
        let world = a.world();
        let mut mobs = world.query_filtered::<Entity, With<MobKind>>();
        let born: Vec<Entity> = mobs.iter(world).filter(|mob| !pair.contains(mob)).collect();
        for child in born {
            assert!(flag(&mut a, child, actor_flags::BABY));
            assert!(family(&mut a, child, "villager"));
            assert_eq!(village_of(&mut a, child), village_of(&mut a, pair[0]));
            assert_eq!(has(&mut a, child, BREAD), 0);
        }
    }
}

/// `behavior.share_items`: a villager throws half of what it has too much of to
/// one without, a farmer bakes its wheat first; at no time is there more or
/// less food than before.
#[test]
fn villagers_share_their_food() {
    const BREAD: &str = "minecraft:bread";
    const WHEAT: &str = "minecraft:wheat";
    // The baker has the three loaves it wants itself, or it would get them
    // back from the other one, whose six are more than that one needs.
    for (item, count, loaves, left, given) in [(BREAD, 10, 0, 5, 5), (WHEAT, 36, 3, 18, 6)] {
        let mut a = village(46, WORK);
        let farmer = villager(&mut a, FARMER, GROUND);
        fire(&mut a, farmer, FARM_WORK);
        let hungry = villager(&mut a, UNSKILLED, GROUND + DVec3::X * 2.5);
        give(&mut a, farmer, item, count);
        if loaves > 0 {
            give(&mut a, farmer, BREAD, loaves);
        }
        let food = |a: &mut Arena| {
            let bread = has(a, farmer, BREAD) + has(a, hungry, BREAD) + dropped(a, BREAD);
            let wheat = has(a, farmer, WHEAT) + has(a, hungry, WHEAT) + dropped(a, WHEAT);
            if item == BREAD {
                bread
            } else {
                bread * 3 + wheat
            }
        };
        let whole = food(&mut a);
        for _ in 0..600 {
            a.ticks(1);
            assert_eq!(food(&mut a), whole, "{item}");
        }
        assert_eq!(has(&mut a, farmer, item), left, "{item}: the farmer");
        assert_eq!(has(&mut a, hungry, BREAD), given, "{item}: the other");
    }
}

fn crop(growth: i32) -> u32 {
    let wheat = BlockRegistry::vanilla()
        .get_by_name("minecraft:wheat")
        .unwrap();
    let state = wheat.default_state_id;
    let grown = wheat.with_state_value(state, "growth", StateValue::Int(growth));
    grown.unwrap()
}

/// A field with wheat at `growth` that does not change by itself.
fn field(seed: u64, growth: i32) -> (Arena, IVec3) {
    let mut a = village(seed, WORK);
    a.world()
        .resource_mut::<GameRules>()
        .set_value("randomtickspeed", GameRuleValue::Int(0))
        .expect("randomtickspeed is a game rule");
    let at = IVec3::new(4, 64, 0);
    put(&mut a, at - IVec3::Y, "minecraft:farmland");
    set_block(a.world(), at, crop(growth), false);
    (a, at)
}

/// `behavior.harvest_farm_block`: a farmer reaps the ripe crop, picks up what
/// it gave and sows again with one of its seeds. `mobGriefing` off stops it,
/// and it leaves a crop that is not ripe.
#[test]
fn a_farmer_reaps_and_sows_its_field() {
    let (mut a, at) = field(47, 7);
    let farmer = villager(&mut a, FARMER, GROUND);
    fire(&mut a, farmer, FARM_WORK);
    give(&mut a, farmer, "minecraft:wheat_seeds", 1);
    a.world().resource_mut::<GameRules>().mob_griefing = false;
    a.ticks(400);
    assert_eq!(a.world().block_at(at), Some(crop(7)), "mobGriefing is off");
    a.world().resource_mut::<GameRules>().mob_griefing = true;
    wait(&mut a, 600, "it sows again", |a| {
        a.world().block_at(at) == Some(crop(0))
    });
    wait(&mut a, 400, "it has the wheat", |a| {
        has(a, farmer, "minecraft:wheat") == 1 && dropped(a, "minecraft:wheat_seeds") == 0
    });
    // One seed went into the ground; a ripe crop gives up to three.
    assert!(has(&mut a, farmer, "minecraft:wheat_seeds") <= 3);

    let (mut a, at) = field(48, 6);
    let farmer = villager(&mut a, FARMER, GROUND);
    fire(&mut a, farmer, FARM_WORK);
    a.ticks(400);
    assert_eq!(a.world().block_at(at), Some(crop(6)), "not ripe");
}

/// A ripe crop behind a wall does not keep a farmer from one farther off.
#[test]
fn a_farmer_leaves_a_crop_out_of_its_reach() {
    let (mut a, walled) = field(52, 7);
    for x in -1..=1 {
        for z in -1..=1 {
            for y in 0..2 {
                if (x, z) != (0, 0) {
                    put(&mut a, walled + IVec3::new(x, y, z), "minecraft:stone");
                }
            }
        }
    }
    let open = IVec3::new(-7, 64, 0);
    put(&mut a, open - IVec3::Y, "minecraft:farmland");
    set_block(a.world(), open, crop(7), false);
    let farmer = villager(&mut a, FARMER, GROUND);
    fire(&mut a, farmer, FARM_WORK);
    wait(&mut a, 1200, "it reaps the open crop", |a| {
        a.world().block_at(open) != Some(crop(7))
    });
    assert_eq!(a.world().block_at(walled), Some(crop(7)));
}

/// `behavior.fertilize_farm_block`: a farmer beside a young crop uses its bone
/// meal on it, one for each time it grows.
#[test]
fn a_farmer_uses_bone_meal_on_a_young_crop() {
    let (mut a, at) = field(49, 0);
    let farmer = villager(&mut a, FARMER, at.as_dvec3() + DVec3::new(-0.5, 0.0, 0.5));
    fire(&mut a, farmer, FARM_WORK);
    give(&mut a, farmer, "minecraft:bone_meal", 5);
    wait(&mut a, 4000, "the crop grows", |a| {
        a.world().block_at(at) != Some(crop(0))
    });
    assert_eq!(has(&mut a, farmer, "minecraft:bone_meal"), 4);
}

/// `behavior.work_composter`: a farmer at its composter bakes bread and puts
/// in the seeds it has too many of; full, it gives the bone meal back.
#[test]
fn a_farmer_composts_the_seeds_it_does_not_need() {
    const SEEDS: &str = "minecraft:wheat_seeds";
    let mut a = village(50, WORK);
    let site = IVec3::new(4, 64, 0);
    put_bed(&mut a, BED);
    put(&mut a, site, "minecraft:composter");
    let farmer = villager(&mut a, FARMER, GROUND);
    look(&mut a, farmer);
    assert_eq!(claims(&mut a, farmer).job, Some(site));
    give(&mut a, farmer, SEEDS, 40);
    give(&mut a, farmer, "minecraft:wheat", 10);
    wait(&mut a, 900, "it uses the composter", |a| {
        has(a, farmer, SEEDS) < 40
    });
    let used = 40 - has(&mut a, farmer, SEEDS);
    assert!((1..=20).contains(&used), "{used} at once");
    assert_eq!(has(&mut a, farmer, "minecraft:bread"), 3);
    assert_eq!(has(&mut a, farmer, "minecraft:wheat"), 1);
    let level = |a: &mut Arena| {
        let state = a.world().block_at(site).unwrap();
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        entry.state_value(state, "composter_fill_level")
    };
    assert_ne!(level(&mut a), Some(StateValue::Int(0)));

    // Ten of each kind stay with it, however often it composts.
    for _ in 0..40 {
        farming::finish(a.world(), farmer, FarmWork::Compost(site));
        a.ticks(25);
    }
    assert_eq!(has(&mut a, farmer, SEEDS), 10);

    let full = BlockRegistry::vanilla()
        .get_by_name("minecraft:composter")
        .unwrap();
    let state = full.default_state_id;
    let ready = full.with_state_value(state, "composter_fill_level", StateValue::Int(8));
    set_block(a.world(), site, ready.unwrap(), false);
    let meal =
        |a: &mut Arena| has(a, farmer, "minecraft:bone_meal") + dropped(a, "minecraft:bone_meal");
    let before = meal(&mut a);
    farming::finish(a.world(), farmer, FarmWork::Compost(site));
    assert_eq!(meal(&mut a), before + 1);
    assert_eq!(level(&mut a), Some(StateValue::Int(0)));
}

/// The people of the 20 villages BDS 1.26.51 generated in two worlds: none has work yet, a
/// tenth are nitwits, a twentieth children, and no cat is black. The events ours are
/// generated with draw the same.
#[test]
fn generated_villages_have_the_people_bds_gives_them() {
    use std::collections::BTreeSet;
    let recording: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/village_natives.json"
    ))
    .unwrap();
    let seeds = recording.as_object().unwrap().iter();
    let villages: Vec<&serde_json::Value> = seeds
        .filter(|(name, _)| name.starts_with("seed"))
        .flat_map(|(_, villages)| villages.as_array().unwrap())
        .collect();
    assert_eq!(villages.len(), 20);
    const NITWIT: i64 = 14;
    // Everybody, the children and the grown nitwits.
    let mut theirs = [0.0; 3];
    let mut their_cats = BTreeSet::new();
    for village in villages {
        for one in village["villagers, by variant, skin, child"]
            .as_array()
            .unwrap()
        {
            let (variant, child) = (one[0].as_i64().unwrap(), one[2] == 1);
            assert!(variant == 0 || variant == NITWIT, "nobody has work");
            theirs[0] += 1.0;
            theirs[1] += f64::from(u8::from(child));
            theirs[2] += f64::from(u8::from(!child && variant == NITWIT));
        }
        let cats = village["cats, by variant"].as_array().unwrap().iter();
        their_cats.extend(cats.map(|cat| cat.as_i64().unwrap()));
    }

    let mut a = village(66, WORK);
    let mut draw = |identifier: &str, count: usize| -> Vec<(i64, bool)> {
        let drawn = (0..count).map(|_| {
            let event = "minecraft:spawn_from_village";
            let mob = summon(&mut a, identifier, event, GROUND, 0.0);
            let variant = data(&mut a, mob, ids::VARIANT).unwrap();
            let child = flag(&mut a, mob, actor_flags::BABY);
            a.world().despawn(mob);
            (variant, child)
        });
        drawn.collect()
    };
    let people = draw(VILLAGER, 3_000);
    assert!(
        people
            .iter()
            .all(|(variant, _)| [0, NITWIT].contains(variant))
    );
    let share = |is: &dyn Fn(&(i64, bool)) -> bool| {
        people.iter().filter(|one| is(one)).count() as f64 / people.len() as f64
    };
    let ours = [share(&|one| one.1), share(&|one| !one.1 && one.0 == NITWIT)];
    for (ours, seen) in ours.into_iter().zip([theirs[1], theirs[2]]) {
        let deviation = (theirs[0] * ours * (1.0 - ours)).sqrt();
        assert!(
            (seen - theirs[0] * ours).abs() < 3.0 * deviation,
            "{seen}: {ours}"
        );
    }
    let cats = draw("minecraft:cat", 400).into_iter();
    assert_eq!(
        cats.map(|(variant, _)| variant).collect::<BTreeSet<_>>(),
        their_cats
    );
}

/// Who is generated with a village comes with its chunk, once, never despawns, and
/// the chunk is saved from then on: made again it would bring them again. What is
/// no mob here is left out.
#[test]
fn a_generated_village_has_its_people_once() {
    use crate::world::ecs::ChunkStateFlags;
    use crate::world::inhabitants::{Inhabitant, MovingIn};
    let mut a = village(58, WORK);
    let one = |identifier, event, x: f64| Inhabitant {
        identifier,
        event,
        feet: GROUND + DVec3::X * x,
        yaw: 90.0,
    };
    let people = vec![
        one(VILLAGER, Some("minecraft:spawn_from_village"), 1.0),
        one(VILLAGER, Some("minecraft:entity_born"), 3.0),
        one("minecraft:cat", Some("minecraft:spawn_from_village"), 5.0),
        one(GOLEM, Some(FROM_VILLAGE), 8.0),
        one("minecraft:pig", None, 11.0),
        one("minecraft:item_frame", None, 2.0),
    ];
    let world = a.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let flags = ChunkStateFlags::new_generated();
    assert!(flags.is_untouched());
    world.entity_mut(chunk).insert((flags, MovingIn(people)));
    a.ticks(3);
    for (kind, count) in [
        (VILLAGER, 2),
        ("minecraft:cat", 1),
        (GOLEM, 1),
        ("minecraft:pig", 1),
    ] {
        assert_eq!(count_of(&mut a, kind), count, "{kind}");
    }
    let world = a.world();
    let mut mobs = world.query::<(&MobKind, Option<&state::Persistent>)>();
    assert!(mobs.iter(world).all(|(_, stays)| stays.is_some()));
    assert!(world.get::<MovingIn>(chunk).is_none());
    let flags = world.get::<ChunkStateFlags>(chunk).unwrap();
    assert!(flags.is_dirty() && !flags.is_untouched());
}
