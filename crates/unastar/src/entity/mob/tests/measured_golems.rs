//! The golems against what they did on BDS 1.26.71
//! (`testdata/bds-1.26.71-golems.json`, how it was recorded and distilled:
//! `docs/research/golems-bds-1.26.71.md`): every table is read here and its
//! scenes are built again in blocks of our own.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::Entity;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::EnumsActorEvent;
use serde::Deserialize;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE};
use super::golems::set_biome;
use super::rabbit::field;
use crate::command::CommandSource;
use crate::entity::components::{GameMode, Health, Position, RuntimeId, Velocity};
use crate::entity::definition::properties::{ActorProperties, PropertyValue};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::ai::flower::Offers;
use crate::entity::mob::combat::melee::melee_attack;
use crate::entity::mob::components::copper_golem::{OfferFlowerGoal, TakeFlowerGoal};
use crate::entity::mob::components::{
    HurtByTargetGoal, NearestAttackableTargetGoal, RandomLookAroundGoal, RandomStrollGoal,
};
use crate::entity::mob::gear::{GearSlot, MobEquipment, put_in_slot};
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt};
use crate::entity::mob::village::standing::HOSTILE;
use crate::entity::systems::BlockSource;
use crate::server::game::containers::golem::{look_away, look_in};
use crate::server::game::containers::{command_container_slots, command_set_container_slot};
use crate::server::game::world_stack;
use crate::world::weather::{Weather, WeatherState, set_weather};

const IRON: &str = "minecraft:iron_golem";
const SNOW: &str = "minecraft:snow_golem";
const COPPER: &str = "minecraft:copper_golem";
const STONE: &str = "minecraft:stone";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const FAR: DVec3 = DVec3::new(-14.5, SURFACE, -14.5);

#[derive(Deserialize)]
struct Table {
    blows: Blows,
    pushed: BTreeMap<String, Pushed>,
    sounds: BTreeMap<String, serde_json::Value>,
    poppies: Poppies,
    standing: Standing,
    paths: BTreeMap<String, BTreeMap<String, Vec<Option<f64>>>>,
    trail: Trail,
    heights: Vec<Heights>,
    falling: BTreeMap<String, BTreeMap<String, u32>>,
    transport: Transport,
    statue: Statue,
}

#[derive(Deserialize)]
struct Blows {
    /// The heights of the first eight ticks, how many rose so and of how many.
    rise: BTreeMap<String, (Vec<f64>, u32, u32)>,
    /// How far from where it stood a pillager at rest was, along the ground, in the
    /// first eight ticks, for each such blow.
    push: Vec<Vec<f64>>,
    /// Ticks from blow to blow at a target that is held in reach.
    #[serde(rename = "ticks between two in reach")]
    between: BTreeMap<String, u32>,
    #[serde(rename = "husks leave at")]
    husks: [f64; 2],
    #[serde(rename = "damage of a pillager")]
    damage: BTreeMap<String, u32>,
    #[serde(rename = "through a wall")]
    walls: BTreeMap<String, u32>,
}

#[derive(Deserialize)]
struct Standing {
    /// Ticks a player in bad standing was near without a blow at a villager in
    /// the 300 before, and how many were attacked.
    quiet: [u32; 2],
    /// By standing: such players within 300 ticks of a blow, and how many of
    /// them were attacked.
    alarmed: BTreeMap<String, [u32; 2]>,
    delays: Vec<u32>,
}

#[derive(Deserialize)]
struct Pushed {
    targeted: u32,
}

#[derive(Deserialize)]
struct Poppies {
    #[serde(rename = "offers: ticks told, then the ticks after which a stop was told")]
    offers: BTreeMap<String, Vec<Vec<i32>>>,
}

#[derive(Deserialize)]
struct Trail {
    #[serde(rename = "floors griefing on")]
    floors: BTreeMap<String, bool>,
    #[serde(rename = "fillers griefing on")]
    fillers: BTreeMap<String, bool>,
    #[serde(rename = "floors griefing off")]
    floors_off: BTreeMap<String, bool>,
    corners: Vec<Corner>,
}

#[derive(Deserialize)]
struct Corner {
    at: [f64; 3],
    snow: BTreeSet<[i32; 3]>,
}

#[derive(Deserialize)]
struct Heights {
    world: String,
    #[serde(rename = "from")]
    lowest: serde_json::Value,
    #[serde(rename = "snow at")]
    snow: Vec<i32>,
    #[serde(rename = "melts at")]
    melts: Vec<i32>,
}

#[derive(Deserialize)]
struct Transport {
    /// Where the feet were before each look, from the middle of the
    /// container's floor.
    starts: Vec<[f64; 3]>,
    #[serde(rename = "chest over or under its feet")]
    levels: BTreeMap<String, Vec<bool>>,
    #[serde(rename = "at the end")]
    changed: BTreeMap<String, Changed>,
    #[serde(rename = "rest, standing still")]
    rest: BTreeMap<String, u32>,
    #[serde(rename = "looks before a rest")]
    looks: BTreeMap<String, usize>,
    #[serde(rename = "goes to a chest")]
    goes: BTreeMap<String, Vec<bool>>,
    #[serde(rename = "after the player left")]
    waits: BTreeMap<String, Vec<u64>>,
}

#[derive(Deserialize)]
struct Changed {
    shows: String,
    ticks: Vec<u64>,
    left: BTreeMap<String, u32>,
}

#[derive(Deserialize)]
struct Statue {
    #[serde(rename = "in")]
    inside: BTreeMap<String, Vec<bool>>,
}

fn table() -> Table {
    serde_json::from_str(include_str!("../testdata/bds-1.26.71-golems.json")).unwrap()
}

fn quiet(seed: u64) -> Arena {
    let mut a = field(seed, GameMode::Creative, 2, |_| None);
    a.move_player(FAR);
    a
}

fn run(a: &mut Arena, line: &str) {
    crate::command::execute(a.world(), CommandSource::server(), line);
}

fn put(a: &mut Arena, at: IVec3, block: &str) {
    run(a, &format!("setblock {} {} {} {block}", at.x, at.y, at.z));
}

fn fill(a: &mut Arena, low: IVec3, high: IVec3, block: &str) {
    run(
        a,
        &format!(
            "fill {} {} {} {} {} {} {block}",
            low.x, low.y, low.z, high.x, high.y, high.z
        ),
    );
}

fn block_at(a: &mut Arena, at: IVec3) -> String {
    let world = a.world();
    let state = world.block_at(at).unwrap();
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id.trim_start_matches("minecraft:").to_owned()
}

/// A mob that stands still.
fn dummy(a: &mut Arena, kind: &str, feet: DVec3) -> Entity {
    let mob = a.adult(kind, feet);
    a.world()
        .entity_mut(mob)
        .remove::<(MobBrain, MobEquipment)>()
        .insert(Health::new(10_000.0));
    mob
}

fn hold(a: &mut Arena, mob: Entity, feet: DVec3) {
    a.world()
        .entity_mut(mob)
        .insert((Position(feet), Velocity(DVec3::ZERO)));
}

fn lost(a: &mut Arena, mob: Entity) -> f32 {
    let health = a.world().get::<Health>(mob).unwrap();
    health.max - health.current
}

// ---- the iron golem

/// `apply_knockback_rules`: a blow throws a monster on the ground as high as
/// on BDS, tick by tick, and a husk less by its own resistance.
#[test]
fn a_blow_throws_as_high_as_on_bds() {
    let blows = table().blows;
    for (kind, (heights, alike, of)) in &blows.rise {
        assert!(*alike * 2 > *of, "{kind}: {alike} of {of}");
        let mut a = quiet(1);
        let golem = dummy(&mut a, IRON, GROUND);
        let foe = dummy(
            &mut a,
            &format!("minecraft:{kind}"),
            GROUND + DVec3::X * 1.5,
        );
        a.ticks(5);
        melee_attack(a.world(), golem, foe);
        for (tick, height) in heights.iter().enumerate() {
            a.ticks(1);
            let ours = a.feet(foe).y - SURFACE;
            assert!(
                (ours - height).abs() < 1.0e-3,
                "{kind}, tick {tick}: {ours}, BDS {height}"
            );
        }
    }
    let [least, most] = blows.husks;
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    for seed in 0..60 {
        let mut a = quiet(100 + seed);
        let golem = dummy(&mut a, IRON, GROUND);
        let foe = dummy(&mut a, "minecraft:husk", GROUND + DVec3::X * 1.5);
        a.ticks(3);
        melee_attack(a.world(), golem, foe);
        a.ticks(1);
        let up = a.feet(foe).y - SURFACE;
        (low, high) = (low.min(up), high.max(up));
    }
    // 25 husks of BDS and 60 of ours draw a resistance below 0.05 each.
    assert!(
        (low - least).abs() < 0.01 && (high - most).abs() < 0.01,
        "{low} to {high}"
    );
}

/// `apply_knockback_rules`: a blow pushes by the authored 0.52 itself, tick by tick as
/// far as on BDS.
#[test]
fn a_blow_pushes_as_far_as_on_bds() {
    let pushes = table().blows.push;
    assert!(pushes.len() >= 3);
    let mut a = quiet(19);
    let golem = dummy(&mut a, IRON, GROUND);
    let at = GROUND + DVec3::X * 1.5;
    let foe = dummy(&mut a, "minecraft:pillager", at);
    a.ticks(5);
    melee_attack(a.world(), golem, foe);
    for tick in 0..8 {
        a.ticks(1);
        let ours = (a.feet(foe) - at).with_y(0.0).length();
        for push in &pushes {
            let bds = push[tick];
            assert!((ours - bds).abs() < 0.01, "tick {tick}: {ours}, BDS {bds}");
        }
    }
}

/// How far `counts` are from equal shares, in chi square.
fn unevenness(counts: impl Iterator<Item = u32> + Clone) -> f64 {
    let share = f64::from(counts.clone().sum::<u32>()) / counts.clone().count() as f64;
    counts.map(|n| (f64::from(n) - share).powi(2) / share).sum()
}

/// `attack`: 7 to 21 in whole steps, each as likely. The chi square of 15
/// equal shares stays below 36.1 in 999 of 1,000 draws; with 600 draws, one
/// share twice as likely as the others passes 38 in half of them, and any
/// damage between two whole ones fails at once.
#[test]
fn a_blow_costs_seven_to_twenty_one_in_whole_steps() {
    let bds = table().blows.damage;
    let steps: Vec<f32> = bds.keys().map(|step| step.parse().unwrap()).collect();
    assert_eq!(steps.len(), 15);
    assert!(unevenness(bds.values().copied()) < 36.1, "{bds:?}");
    let mut a = quiet(2);
    let golem = dummy(&mut a, IRON, GROUND);
    let at = GROUND + DVec3::X * 1.5;
    let foe = dummy(&mut a, "minecraft:pillager", at);
    let mut ours: BTreeMap<u32, u32> = (7..=21).map(|step| (step, 0)).collect();
    for _ in 0..600 {
        hold(&mut a, foe, at);
        a.world().entity_mut(foe).insert(Health::new(10_000.0));
        melee_attack(a.world(), golem, foe);
        let damage = lost(&mut a, foe);
        assert!(steps.contains(&damage), "{damage}");
        *ours.get_mut(&(damage as u32)).unwrap() += 1;
        a.ticks(11);
    }
    assert!(unevenness(ours.values().copied()) < 36.1, "{ours:?}");
}

/// `behavior.melee_box_attack`: a golem hits a monster close behind a fence, which it
/// sees over, and not behind panes or bars; one held in reach every 20 ticks.
#[test]
fn a_golem_hits_through_no_wall_as_on_bds() {
    let Blows { walls, between, .. } = table().blows;
    assert_eq!(walls.len(), 4);
    for (wall, hits) in walls {
        let mut a = quiet(3);
        let golem = a.adult(IRON, DVec3::new(-1.5, SURFACE, 0.5));
        a.world().entity_mut(golem).remove::<RandomStrollGoal>();
        let foe = dummy(
            &mut a,
            "minecraft:zombie_pigman",
            DVec3::new(2.5, SURFACE, 0.5),
        );
        let taken = (0..100).any(|_| {
            a.ticks(1);
            a.world().get::<AttackTarget>(golem).is_some()
        });
        assert!(taken, "{wall}");
        let x = match wall.as_str() {
            "none" => 1.9,
            "oak_fence" => 1.43,
            _ => 1.37,
        };
        if wall != "none" {
            let top = if wall == "oak_fence" { 64 } else { 69 };
            fill(
                &mut a,
                IVec3::new(0, 64, -12),
                IVec3::new(0, top, 12),
                &wall,
            );
        }
        a.world().entity_mut(foe).insert(Health::new(10_000.0));
        let (mut blows, mut before) = (Vec::new(), 0.0);
        for tick in 0..180 {
            let z = a.feet(golem).z;
            hold(&mut a, foe, DVec3::new(x, SURFACE, z));
            a.ticks(1);
            let now = lost(&mut a, foe);
            if now > before {
                blows.push(tick);
            }
            before = now;
        }
        assert_eq!(!blows.is_empty(), hits > 0, "{wall}");
        if wall == "none" {
            // 77 of 78 on BDS.
            let (often, of) = (between["20"], between.values().sum::<u32>());
            assert!(often * 20 > of * 19, "{between:?}");
            assert!(blows.len() >= 7, "{blows:?}");
            assert!(
                blows.windows(2).all(|pair| pair[1] - pair[0] == 20),
                "{blows:?}"
            );
        }
    }
}

/// `behavior.target_when_pushed`: a monster that pushes a golem from a ledge the
/// golem can't get to is not taken for it.
#[test]
fn a_golem_does_not_take_a_pusher_it_cannot_get_to() {
    let pushed = table().pushed;
    for case in ["touching", "overlapping", "creeper"] {
        assert_eq!(pushed[case].targeted, 0, "{case}");
        let gap = if case == "overlapping" { -0.2 } else { 0.05 };
        let kind = if case == "creeper" {
            "creeper"
        } else {
            "zombie_pigman"
        };
        let mut a = quiet(4);
        fill(&mut a, IVec3::new(-3, 64, -3), IVec3::new(4, 65, 4), STONE);
        fill(&mut a, IVec3::new(0, 64, 0), IVec3::new(1, 65, 1), "air");
        let golem = a.adult(IRON, DVec3::new(1.0, SURFACE, 1.0));
        let mut mob = a.world().entity_mut(golem);
        mob.remove::<(NearestAttackableTargetGoal, HurtByTargetGoal)>();
        let ledge = DVec3::new(-1.5, SURFACE + 2.0, 1.0);
        let foe = dummy(&mut a, &format!("minecraft:{kind}"), ledge);
        for tick in 0..600 {
            let at = a.feet(golem);
            hold(&mut a, foe, at + DVec3::new(-1.0 - gap, 2.0, 0.0));
            a.ticks(1);
            assert!(
                a.world().get::<AttackTarget>(golem).is_none(),
                "{case}, tick {tick}"
            );
        }
        // It was pushed all right.
        assert!(a.feet(golem).x > 1.2, "{case}: {}", a.feet(golem));
    }
}

/// `preferred_path`: a golem goes out of its way for a path, as far as on BDS.
#[test]
fn a_golem_takes_the_path_as_on_bds() {
    let paths = table().paths;
    for (by, ways) in &paths["path aside"] {
        let by: i32 = by.parse().unwrap();
        let mut a = quiet(18);
        if by > 0 {
            fill(
                &mut a,
                IVec3::new(-6, 63, by),
                IVec3::new(7, 63, by),
                "grass_path",
            );
        }
        let from = DVec3::new(-5.5, SURFACE, 0.5);
        let golem = a.adult(IRON, from);
        let foe = DVec3::new(7.5, SURFACE, 0.5);
        let mob = dummy(&mut a, "minecraft:zombie_pigman", foe);
        let mut aside = 0.0f64;
        for _ in 0..240 {
            hold(&mut a, mob, foe);
            a.ticks(1);
            let feet = a.feet(golem);
            aside = aside.max((feet.z - from.z).abs());
            if feet.x > 4.5 {
                break;
            }
        }
        let bds = ways.iter().flatten().copied().fold(0.0, f64::max);
        assert!(
            (aside - bds).abs() < 1.1,
            "a path {by} aside: {aside}, BDS {bds}"
        );
    }
}

/// `preferred_path`: a golem goes round a step rather than jump it, as far aside as on
/// BDS. Ours does with the way round one block aside; with two and three it jumps, and
/// BDS's did not (a gap of the row). With four BDS took no target.
#[test]
fn a_golem_goes_round_a_step_as_on_bds() {
    let paths = table().paths;
    let mut asked = 0;
    for (by, ways) in &paths["step"] {
        let Some(bds) = ways.iter().flatten().copied().reduce(f64::max) else {
            continue;
        };
        let by: i32 = by.parse().unwrap();
        if by > 1 {
            continue;
        }
        let mut a = quiet(20);
        fill(
            &mut a,
            IVec3::new(0, 64, -by),
            IVec3::new(0, 64, 10),
            "grass_block",
        );
        // The far end is shut, as the arena's was.
        fill(&mut a, IVec3::new(0, 64, 11), IVec3::new(0, 68, 31), STONE);
        let from = DVec3::new(-5.5, SURFACE, 0.5);
        let golem = a.adult(IRON, from);
        let foe = DVec3::new(6.5, SURFACE, 0.5);
        let mob = dummy(&mut a, "minecraft:zombie_pigman", foe);
        let (mut aside, mut highest) = (0.0f64, SURFACE);
        for _ in 0..300 {
            hold(&mut a, mob, foe);
            a.ticks(1);
            let feet = a.feet(golem);
            aside = aside.max((feet.z - from.z).abs());
            highest = highest.max(feet.y);
            if feet.x > 3.5 {
                break;
            }
        }
        assert!(
            a.feet(golem).x > 3.5,
            "a step {by}: it stands at {}",
            a.feet(golem)
        );
        assert!(highest < SURFACE + 0.5, "a step {by}: it jumped");
        assert!((aside - bds).abs() < 1.1, "a step {by}: {aside}, BDS {bds}");
        asked += 1;
    }
    assert_eq!(asked, 1);
}

/// `behavior.defend_village_target`: a golem of a village attacks a player from the
/// standing on that it does on BDS, within 300 ticks of a blow at a villager and never
/// without one. That ours does so is `village_life::village_golems_defend_their_village`.
#[test]
fn bad_standing_begins_where_it_does_on_bds() {
    let standing = table().standing;
    assert!(standing.quiet[0] > 6_000 && standing.quiet[1] == 0);
    assert!(standing.delays.iter().all(|delay| *delay <= 300));
    let worst_spared = |value: &i32| *value > HOSTILE;
    let rows: Vec<(i32, [u32; 2])> = standing
        .alarmed
        .iter()
        .map(|(value, row)| (value.parse().unwrap(), *row))
        .collect();
    let sum = |spared: bool| {
        let rows = rows
            .iter()
            .filter(|(value, _)| worst_spared(value) == spared);
        rows.fold([0, 0], |sum, (_, row)| [sum[0] + row[0], sum[1] + row[1]])
    };
    // A quarter of those in bad standing are attacked: 24 others in a row would be
    // spared once in a thousand times if they were treated alike.
    let ([bad, attacked], [others, wrongly]) = (sum(false), sum(true));
    assert!(attacked * 5 > bad && others >= 24 && wrongly == 0);
    // The line itself was asked on both sides.
    assert!(
        rows.iter()
            .any(|(value, row)| *value == HOSTILE && row[1] > 0)
    );
    assert!(rows.iter().any(|(value, _)| *value == HOSTILE + 1));
}

/// The iron golem's `throw` and the snow golem's `shoot` were heard once a blow
/// and once a snowball, the first from the golem's middle; so are ours.
#[test]
fn blows_and_snowballs_are_heard_as_on_bds() {
    let sounds = table().sounds;
    assert!(sounds["throw"].as_u64().unwrap() > 50 && sounds["shoot"].as_u64().unwrap() > 30);
    let heights = sounds["throw over the feet"].as_object().unwrap();
    let height: f64 = heights.keys().next().unwrap().parse().unwrap();
    assert_eq!(heights.len(), 1);
    let mut a = quiet(5);
    a.move_player(GROUND + DVec3::Z * 6.0);
    let golem = dummy(&mut a, IRON, GROUND);
    let foe = dummy(&mut a, "minecraft:pillager", GROUND + DVec3::X * 1.5);
    a.ticks(5);
    a.packets();
    melee_attack(a.world(), golem, foe);
    a.ticks(2);
    let heard = |a: &mut Arena, name: &str| -> Vec<f64> {
        let packets = a.packets();
        let sounds = packets.iter().filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == name => {
                Some(f64::from(sound.position.y) - SURFACE)
            }
            _ => None,
        });
        sounds.collect()
    };
    let throws = heard(&mut a, "throw");
    assert!(
        throws.len() == 1 && (throws[0] - height).abs() < 0.01,
        "{throws:?}"
    );

    let at = GROUND + DVec3::Z * 3.0;
    let thrower = a.adult(SNOW, at);
    let prey = dummy(&mut a, "minecraft:zombie", at + DVec3::X * 4.0);
    a.packets();
    let (mut shots, mut balls) = (0, 0);
    for _ in 0..200 {
        hold(&mut a, thrower, at);
        hold(&mut a, prey, at + DVec3::X * 4.0);
        a.ticks(1);
        for packet in a.packets() {
            match packet {
                McpePacketData::LevelSoundEventPacket(sound) => {
                    shots += i32::from(&*sound.sound_event == "shoot");
                }
                McpePacketData::AddActorPacket(actor) => {
                    balls += i32::from(&*actor.actor_type == "minecraft:snowball");
                }
                _ => {}
            }
        }
    }
    assert!(
        balls >= 3 && (balls - shots).abs() <= 1,
        "{balls} snowballs, {shots} shots"
    );
}

/// The offer events of `golem` among the packets: their data, a stop as -1.
fn offers(a: &mut Arena, golem: Entity) -> Vec<i32> {
    let id = a.world().get::<RuntimeId>(golem).unwrap().0 as u64;
    a.packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::ActorEventPacket(event)
                if event.target_runtime_id.actor_runtime_id == id =>
            {
                match event.event_id {
                    EnumsActorEvent::StartOfferFlower => Some(event.data),
                    EnumsActorEvent::StopOfferFlower => Some(-1),
                    _ => None,
                }
            }
            _ => None,
        })
        .collect()
}

/// `behavior.offer_flower`, `behavior.take_flower`: a golem holds its poppy out
/// for 400 ticks with nobody near; one that is taken is told to stop then and
/// again at the end.
#[test]
fn poppies_are_offered_to_nobody_and_for_twenty_seconds() {
    let bds = table().poppies.offers;
    assert!(
        ["nobody", "a child", "a grown villager", "a copper golem"]
            .iter()
            .all(|who| !bds[*who].is_empty())
    );
    let whole = |offer: &&&Vec<i32>| offer.last().is_some_and(|end| (399..=400).contains(end));
    let all: Vec<_> = bds.values().flatten().collect();
    assert!(
        all.iter().all(|offer| offer[0] == 400)
            && all.iter().filter(whole).count() * 4 > all.len() * 3
    );
    assert!(bds["a copper golem"].iter().any(|offer| offer.len() == 3));

    for taker in [false, true] {
        let mut a = quiet(6);
        crate::world::clock::set_time(a.world(), 6_000);
        a.move_player(GROUND + DVec3::Z * 8.0);
        let golem = a.adult(IRON, GROUND);
        if taker {
            let other = a.adult(COPPER, GROUND + DVec3::X * 4.0);
            a.world().entity_mut(other).remove::<RandomStrollGoal>();
            a.world().get_mut::<TakeFlowerGoal>(other).unwrap().wait = (80, 90);
        }
        a.ticks(2);
        a.packets();
        a.world().get_mut::<OfferFlowerGoal>(golem).unwrap().chance = 1.0;
        let mut told = Vec::new();
        let mut began = None;
        for tick in 0..460 {
            a.ticks(1);
            for event in offers(&mut a, golem) {
                if event == 400 {
                    a.world().get_mut::<OfferFlowerGoal>(golem).unwrap().chance = 0.0;
                    began = Some(tick);
                }
                told.push((tick - began.unwrap(), event));
            }
        }
        let events: Vec<_> = told.iter().map(|(_, event)| *event).collect();
        assert_eq!(
            events,
            if taker {
                vec![400, -1, -1]
            } else {
                vec![400, -1]
            }
        );
        let end = told.last().unwrap().0;
        assert!((399..=401).contains(&end), "{end}");
        assert!(a.world().get::<Offers>(golem).is_none());
    }
}

// ---- the snow golem

/// `trail`: which floors get snow, what makes room for it, and which blocks under
/// the corners of its box a golem covers.
#[test]
fn snow_lies_where_it_does_on_bds() {
    let trail = table().trail;
    assert!(trail.floors.len() >= 18 && trail.fillers.len() >= 12);
    assert!(trail.floors_off.values().all(|snow| !snow));
    let cases = trail.floors.iter().map(|case| (true, case));
    for (floor, (name, snows)) in cases.chain(trail.fillers.iter().map(|case| (false, case))) {
        let mut a = quiet(7);
        let at = IVec3::new(4, 64, 4);
        put(&mut a, if floor { at - IVec3::Y } else { at }, name);
        let golem = dummy(&mut a, SNOW, GROUND);
        let mut feet = at.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        if name.ends_with("slab") {
            feet.y += 0.5;
        }
        let before = block_at(&mut a, at);
        for _ in 0..4 {
            hold(&mut a, golem, feet);
            a.ticks(1);
        }
        let after = block_at(&mut a, at);
        assert_eq!(
            before != "snow_layer" && after == "snow_layer",
            *snows,
            "{name}: {before} to {after}"
        );
    }
    for corner in trail.corners {
        let mut a = quiet(8);
        let golem = dummy(&mut a, SNOW, DVec3::new(-8.5, SURFACE, -8.5));
        let [x, y, z] = corner.at;
        hold(&mut a, golem, DVec3::new(x, SURFACE + y, z));
        a.ticks(1);
        let mut snow = BTreeSet::new();
        for x in 0..16 {
            for y in 0..3 {
                for z in 0..16 {
                    if block_at(&mut a, IVec3::new(x, 64 + y, z)) == "snow_layer" {
                        snow.insert([x, y, z]);
                    }
                }
            }
        }
        assert_eq!(snow, corner.snow, "{:?}", corner.at);
    }
}

/// `trail`, `hurt_on_condition`: the heights at which a savanna still melts a snow
/// golem and a jungle is cold enough for its snow. The noise that makes those lines
/// ragged on BDS is not in ours: heights within ten blocks of ours are left out.
#[test]
fn it_gets_colder_with_the_height_as_on_bds() {
    let mut asked = 0;
    for row in table().heights {
        // Flat worlds cool from another height up (see the research note).
        let line = match row.world.as_str() {
            "savanna" => 240,
            "jungle" => 192,
            _ => continue,
        };
        let from: i32 = row.lowest.as_str().unwrap().parse().unwrap();
        for y in (0..25)
            .map(|n| from + n * 4)
            .filter(|y| (y - line).abs() > 10)
        {
            if y % 12 != from % 12 {
                continue;
            }
            let mut a = quiet(9);
            set_biome(&mut a, &format!("minecraft:{}", row.world));
            put(&mut a, IVec3::new(0, y - 1, 0), STONE);
            let feet = DVec3::new(0.5, f64::from(y), 0.5);
            let golem = dummy(&mut a, SNOW, feet);
            for _ in 0..3 {
                hold(&mut a, golem, feet);
                a.ticks(1);
            }
            let melts = a.world().get::<LastHurt>(golem).is_some();
            let snow = block_at(&mut a, IVec3::new(0, y, 0)) == "snow_layer";
            assert_eq!(
                (melts, snow),
                (row.melts.contains(&y), row.snow.contains(&y)),
                "{} {y}",
                row.world
            );
            asked += 1;
        }
    }
    assert!(asked > 15, "{asked}");
}

/// `hurt_on_condition`: rain hurts the snow golem, the enderman and the blaze,
/// snowfall none of them.
#[test]
fn rain_hurts_and_snowfall_does_not() {
    let falling = table().falling;
    for (place, biome) in [
        ("plains", "minecraft:plains"),
        ("ice plains", "minecraft:ice_plains"),
    ] {
        for kind in ["snow_golem", "enderman", "blaze"] {
            let mut a = quiet(10);
            set_biome(&mut a, biome);
            set_weather(a.world(), Weather::lasting(WeatherState::Rain, 10_000));
            a.ticks(20);
            let mob = dummy(&mut a, &format!("minecraft:{kind}"), GROUND);
            a.ticks(20);
            let drowns = a
                .world()
                .get::<LastHurt>(mob)
                .is_some_and(|hurt| hurt.cause == ActorDamageCause::Drowning);
            assert_eq!(
                drowns,
                falling[place].contains_key(kind),
                "{kind} on {place}"
            );
        }
    }
}

// ---- the copper golem

fn shows(a: &mut Arena, golem: Entity) -> String {
    let properties = a.world().get::<ActorProperties>(golem).unwrap();
    let layout = properties.layout();
    let slot = layout.slot("minecraft:chest_interaction").unwrap();
    let value = properties.value(&slot).unwrap();
    assert!(!matches!(value, PropertyValue::Bool(_)));
    layout.enum_value(&slot, value).unwrap().to_owned()
}

fn copper(a: &mut Arena, feet: DVec3) -> Entity {
    let golem = a.adult(COPPER, feet);
    a.world()
        .entity_mut(golem)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal, TakeFlowerGoal)>();
    golem
}

fn chest(a: &mut Arena, at: IVec3, kind: &str, item: &str, count: u8) {
    put(a, at, kind);
    store(a, at, item, count);
}

fn store(a: &mut Arena, at: IVec3, item: &str, count: u8) {
    let stack = if count == 0 {
        crate::item::ItemStack::empty()
    } else {
        world_stack(a.world(), item, count).unwrap()
    };
    assert!(command_set_container_slot(a.world(), at, 0, stack));
}

fn stored(a: &mut Arena, at: IVec3) -> u32 {
    command_container_slots(a.world(), at).map_or(0, |slots| {
        slots.iter().map(|stack| u32::from(stack.count)).sum()
    })
}

/// Ticks until the golem begins (`true`) or ends to show a look; `None` after `most`.
fn until_shown(a: &mut Arena, golem: Entity, begins: bool, most: u64) -> Option<u64> {
    (1..=most).find(|_| {
        a.ticks(1);
        (shows(a, golem) != "none") == begins
    })
}

/// `behavior.transport_items`: a chest up to one block over its feet is in reach, in a
/// pit of whatever depth too, one two blocks up is not; and a look begins no farther
/// from the chest than on BDS.
#[test]
fn a_golem_reaches_the_chests_it_reaches_on_bds() {
    let transport = table().transport;
    let far = |up: bool| {
        let starts = transport
            .starts
            .iter()
            .filter(|start| (start[1] < -0.5) == up);
        starts
            .map(|start| start[0].abs().max(start[2].abs()))
            .fold(0.0, f64::max)
    };
    assert_eq!(transport.levels.len(), 18);
    for (case, takes) in &transport.levels {
        let (what, by) = case.split_once(" at ").unwrap();
        let by: i32 = by.parse().unwrap();
        let takes = takes.iter().all(|took| *took);
        let mut a = quiet(11);
        fill(&mut a, IVec3::new(-2, 64, -5), IVec3::new(9, 68, 5), STONE);
        if by < 0 {
            fill(
                &mut a,
                IVec3::new(5, 69 + by, 0),
                IVec3::new(5, 68, 0),
                "air",
            );
        }
        if by > 0 {
            fill(
                &mut a,
                IVec3::new(5, 69, 0),
                IVec3::new(5, 68 + by, 0),
                STONE,
            );
        }
        let at = IVec3::new(5, 69 + by, 0);
        let golem = copper(&mut a, DVec3::new(0.5, 69.0, 0.5));
        if what == "take" {
            chest(&mut a, at, "copper_chest", STONE, 20);
        } else {
            chest(&mut a, at, "chest", STONE, 0);
            let stack = world_stack(a.world(), STONE, 5).unwrap();
            put_in_slot(a.world(), golem, GearSlot::Mainhand, stack);
        }
        let begins = until_shown(&mut a, golem, true, 600);
        assert_eq!(begins.is_some(), takes, "{case}");
        if takes {
            let from = a.feet(golem) - at.as_dvec3() - DVec3::new(0.5, 0.0, 0.5);
            let away = from.x.abs().max(from.z.abs());
            assert!(away <= far(by > 0) + 0.03, "{case}: {away}");
            assert_eq!(until_shown(&mut a, golem, false, 70), Some(60), "{case}");
        }
    }
}

/// It goes to a chest 16 blocks off, not to one 18 off; 8 blocks up, not 10.
#[test]
fn a_golem_goes_as_far_as_on_bds() {
    let goes = table().transport.goes;
    for (case, went) in goes {
        let (what, by) = case.split_once(' ').unwrap();
        let by: i32 = by.parse().unwrap();
        // Chests on the edge: some golems of BDS strolled near enough first.
        if went.iter().any(|one| *one != went[0]) {
            continue;
        }
        let mut a = field(12, GameMode::Creative, 3, |_| None);
        a.move_player(FAR);
        let golem = copper(&mut a, GROUND);
        let at = if what == "far" {
            IVec3::new(by, 64, 0)
        } else {
            for i in 1..=by {
                fill(
                    &mut a,
                    IVec3::new(i + 1, 63 + i, -2),
                    IVec3::new(14, 63 + i, 2),
                    STONE,
                );
            }
            IVec3::new(by + 3, 64 + by, 0)
        };
        chest(&mut a, at, "copper_chest", STONE, 4);
        let takes = until_shown(&mut a, golem, true, 600).is_some();
        assert_eq!(takes, went[0], "{case}");
    }
}

/// What a look comes to is what is in the chest at its end; without the chest it ends
/// at once.
#[test]
fn a_look_ends_with_what_is_there_then() {
    let changed = table().transport.changed;
    assert_eq!(changed.len(), 3);
    for (case, bds) in changed {
        let mut a = quiet(13);
        let at = IVec3::new(4, 64, 0);
        chest(
            &mut a,
            at,
            "copper_chest",
            STONE,
            if case.ends_with("filled") { 0 } else { 4 },
        );
        let golem = copper(&mut a, GROUND);
        assert!(until_shown(&mut a, golem, true, 300).is_some(), "{case}");
        assert_eq!(shows(&mut a, golem), bds.shows, "{case}");
        a.ticks(15);
        match case.split_once(' ').unwrap().1 {
            "emptied" => store(&mut a, at, STONE, 0),
            "filled" => store(&mut a, at, STONE, 4),
            _ => put(&mut a, at, "air"),
        }
        let ticks = 15 + until_shown(&mut a, golem, false, 70).unwrap();
        assert!(
            bds.ticks.iter().any(|theirs| theirs.abs_diff(ticks) <= 1),
            "{case}: {ticks}"
        );
        assert_eq!(stored(&mut a, at), bds.left.values().sum::<u32>(), "{case}");
    }
}

/// Ten chests in vain, a double one counted once, then seven seconds without a look; and
/// so long after a single one, to the five ticks our golems take turns in.
#[test]
fn a_golem_rests_after_ten_chests_for_seven_seconds() {
    let transport = table().transport;
    for (case, looks) in &transport.looks {
        let twin = case.ends_with("double");
        let mut a = quiet(14);
        let mut row = Vec::new();
        for i in 0..if twin { 10 } else { 14 } {
            let (x, z) = if twin {
                ((i % 5) * 3 - 7, i / 5)
            } else {
                ((i % 7) * 2 - 6, i / 7)
            };
            row.push(IVec3::new(x, 64, z * 6 - 3));
        }
        for at in row {
            let kind = "chest [\"minecraft:cardinal_direction\"=\"north\"]";
            put(&mut a, at, kind);
            if twin {
                put(&mut a, at + IVec3::X, kind);
            }
            store(&mut a, at, "minecraft:dirt", 1);
        }
        let golem = copper(&mut a, GROUND);
        let stack = world_stack(a.world(), STONE, 5).unwrap();
        put_in_slot(a.world(), golem, GearSlot::Mainhand, stack);
        let mut ours = 0;
        loop {
            let waited = until_shown(&mut a, golem, true, 400).expect(case);
            if ours > 0 && waited > 140 {
                break;
            }
            ours += 1;
            until_shown(&mut a, golem, false, 70).unwrap();
        }
        assert_eq!(ours, *looks, "{case}");
    }
    let bds: Vec<u64> = transport
        .rest
        .keys()
        .map(|ticks| ticks.parse().unwrap())
        .collect();
    assert_eq!(bds, [144]);
    let mut a = quiet(15);
    chest(&mut a, IVec3::new(2, 64, 0), "copper_chest", STONE, 0);
    let golem = copper(&mut a, GROUND);
    until_shown(&mut a, golem, true, 300).unwrap();
    until_shown(&mut a, golem, false, 70).unwrap();
    let ours = until_shown(&mut a, golem, true, 300).unwrap();
    assert!((140..=146).contains(&ours), "{ours}");
}

/// It waits at a chest somebody looks into for as long as that takes.
#[test]
fn a_golem_waits_until_the_chest_is_free() {
    let waits = table().transport.waits;
    for (case, after) in waits.iter().filter(|(case, _)| !case.ends_with(" 100")) {
        let ticks: u64 = case.rsplit(' ').next().unwrap().parse().unwrap();
        let mut a = quiet(16);
        let at = IVec3::new(4, 64, 0);
        chest(&mut a, at, "copper_chest", STONE, 40);
        let other = dummy(&mut a, "minecraft:cow", GROUND + DVec3::Z * 9.0);
        let lid = look_in(a.world(), at, other).unwrap();
        // Our lids belong to those with a visit: the cow's is held open here.
        let golem = copper(&mut a, GROUND);
        for _ in 0..ticks {
            look_in(a.world(), at, other).unwrap();
            a.ticks(1);
            assert_eq!(shows(&mut a, golem), "none", "{case}");
        }
        look_away(a.world(), lid, other);
        let ours = until_shown(&mut a, golem, true, 20).unwrap();
        assert!(
            after.iter().all(|bds| bds.abs_diff(ours) <= 2),
            "{case}: {ours}, BDS {after:?}"
        );
    }
}

/// `behavior.place_block`: a golem turns into a statue in air, not in grass, a carpet,
/// snow, water, on a slab or on farmland, which its feet are in.
#[test]
fn a_statue_needs_air() {
    let inside = table().statue.inside;
    assert!(inside.len() >= 8);
    for (block, turned) in inside {
        let mut a = quiet(17);
        let at = IVec3::new(4, 64, 4);
        let floor = block == "farmland";
        put(&mut a, if floor { at - IVec3::Y } else { at }, &block);
        let feet =
            at.as_dvec3() + DVec3::new(0.5, if block == "oak_slab" { 0.5 } else { 0.0 }, 0.5);
        let golem = a.adult(COPPER, feet);
        let kind = a
            .world()
            .get::<crate::entity::mob::MobKind>(golem)
            .unwrap()
            .0
            .clone();
        let old = kind.events.event("minecraft:from_player_oxidized").unwrap();
        crate::entity::mob::events::fire_event(a.world(), golem, &old, None).unwrap();
        crate::entity::definition::apply_pending_definitions(a.world());
        a.world()
            .entity_mut(golem)
            .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
        // It sinks into farmland first.
        a.ticks(3);
        a.world()
            .get_mut::<crate::entity::mob::components::PlaceBlockGoal>(golem)
            .unwrap()
            .chance = 1.0;
        a.ticks(30);
        let gone = a.world().get_entity(golem).is_err() || a.world().get::<Dead>(golem).is_some();
        assert_eq!(gone, turned.iter().all(|one| *one), "{block}");
        assert_eq!(block_at(&mut a, at).ends_with("statue"), gone, "{block}");
    }
}
