//! The zombies, skeletons, slimes and small biters against BDS 1.26.71, from
//! `tools/bds-gametest/scenarios/monster_*.js` distilled by
//! `tools/bds-gametest/monsters_fixture.py`
//! (`docs/research/monsters-bds-1.26.71.md`).

use bevy_ecs::prelude::*;
use glam::{DVec2, DVec3, IVec3};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use unastar_data::actor_components::body::ActorDamageCause;

use super::enderman::freeze;
use super::facets::{Arena, SURFACE, block, floor};
use super::riding::spawn;
use crate::entity::components::{AirSupply, GameMode, Health, PhysicsBody, Position, Velocity};
use crate::entity::mob::ai::{MobBrain, provoke};
use crate::entity::mob::combat;
use crate::entity::mob::components::{RandomStrollGoal, UseKineticWeaponGoal};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt, Persistent};
use crate::entity::riding::mount_of;
use crate::entity::systems::BlockSource;
use crate::server::game::world_stack;
use crate::world::rules::{Difficulty, GameRules};

macro_rules! bds {
    ($name:literal) => {
        rows(include_str!(concat!(
            "../testdata/bds-1.26.71-",
            $name,
            ".json"
        )))
    };
}

fn rows<T: DeserializeOwned>(text: &str) -> T {
    serde_json::from_str(text).unwrap()
}

/// Midnight over a floor, nothing spawning.
fn night(seed: u64, mode: GameMode) -> Arena {
    let mut a = floor(seed, Difficulty::Normal, mode);
    let mut rules = a.world().resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.do_daylight_cycle = false;
    crate::world::clock::set_time(a.world(), 18_000);
    a
}

fn health(a: &mut Arena, mob: Entity) -> f32 {
    a.world().get::<Health>(mob).unwrap().current
}

fn set_health(a: &mut Arena, mob: Entity, health: f32) {
    let health = Health {
        current: health,
        max: health,
    };
    a.world().entity_mut(mob).insert(health);
}

// ----- find_mount -----

#[derive(Deserialize)]
struct Ride {
    rider: String,
    mount: String,
    width: f64,
    /// The tick the mount came.
    came: u64,
    start: [f64; 3],
    at: [f64; 3],
    /// The tick the rider sat.
    ride: Option<u64>,
    /// From feet to feet, two ticks and one tick before.
    apart: Option<[f64; 2]>,
}

#[derive(Deserialize)]
struct Mounts {
    rides: Vec<Ride>,
}

/// `behavior.find_mount`: a young zombie, husk or drowned gets on BDS's tick, from
/// BDS's distance, whichever its mount and however far that stood.
#[test]
fn the_young_mount_when_and_from_where_bds_ones_do() {
    let mut bds: Mounts = bds!("find-mount");
    // Of three runs that differ one had strolled off before its first look: what most
    // did comes first.
    let way = |ride: &Ride| {
        (
            ride.rider.clone(),
            ride.mount.clone(),
            ((ride.at[0] - ride.start[0]) * 1000.0) as i64,
            ride.came,
        )
    };
    let mut counts = std::collections::BTreeMap::new();
    for ride in &bds.rides {
        *counts.entry((way(ride), ride.ride)).or_insert(0u32) += 1;
    }
    bds.rides
        .sort_by_key(|ride| std::cmp::Reverse((counts[&(way(ride), ride.ride)], ride.ride)));
    let mut seen = std::collections::BTreeSet::new();
    let mut wrong = Vec::new();
    for ride in &bds.rides {
        // One that strolled first, or stood too far to see its mount, drew its way.
        let straight = ride.start[2] == ride.at[2] && ride.at[0] - ride.start[0] < 16.0;
        let (Some(tick), true, 0) = (ride.ride, straight, ride.came) else {
            continue;
        };
        let key = format!(
            "{} {} {:.3}",
            ride.rider,
            ride.mount,
            ride.at[0] - ride.start[0]
        );
        if !seen.insert(key.clone()) {
            continue;
        }
        let mut a = night(7, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let at = |place: [f64; 3]| DVec3::new(place[0], SURFACE, 4.5);
        let mount = a.adult(&format!("minecraft:{}", ride.mount), at(ride.at));
        a.world().entity_mut(mount).remove::<MobBrain>();
        let rider = format!("minecraft:{}<minecraft:as_baby_jockey>", ride.rider);
        let rider = spawn(&mut a, &rider, at(ride.start));
        a.world().entity_mut(rider).remove::<RandomStrollGoal>();
        let mut before = Vec::new();
        let sat = (1..=tick + 40).find(|_| {
            before.push(a.feet(rider).distance(a.feet(mount)));
            a.ticks(1);
            mount_of(a.world(), rider) == Some(mount)
        });
        let ours = before.last().copied().unwrap_or_default();
        let bds = ride.apart.map(|[_, last]| last);
        let near = bds.is_none_or(|bds| (bds - ours).abs() < 0.02);
        if sat.is_none_or(|sat| sat.abs_diff(tick) > 1) || !near {
            wrong.push(format!(
                "{key}: BDS {tick} from {bds:?}, ours {sat:?} from {ours:.3}"
            ));
        }
    }
    assert!(seen.len() > 50, "{}", seen.len());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// No mount gets a rider before it is as near as the mount's width and 3.2375 blocks:
/// every ride of BDS fits it.
#[test]
fn bds_riders_get_on_from_the_width_of_the_mount_further() {
    let bds: Mounts = bds!("find-mount");
    let mut most = f64::MIN;
    let mut least = f64::MAX;
    for ride in &bds.rides {
        let Some([before, last]) = ride.apart else {
            continue;
        };
        // Those that found it beside them had the wait to sit through.
        if before > last + 0.1 && ride.start[2] == ride.at[2] && ride.came == 0 {
            most = most.max(last - ride.width);
            least = least.min(before - ride.width);
        }
    }
    assert!((3.23..3.2375).contains(&most), "{most}");
    assert!((3.2375..3.245).contains(&least), "{least}");
}

/// A mount that comes after half a minute is still taken: looking in vain is no
/// failed attempt. A zombie looks once in 16 ticks, counted from its first.
#[test]
fn a_jockey_never_tires_of_looking() {
    let bds: Mounts = bds!("find-mount");
    let late = |ride: &&Ride| ride.came == 500 && ride.ride.is_some();
    assert_eq!(bds.rides.iter().filter(late).count(), 4);
    let mut a = night(8, GameMode::Creative);
    let baby = spawn(
        &mut a,
        "minecraft:zombie<minecraft:as_baby_jockey>",
        DVec3::new(4.5, SURFACE, 4.5),
    );
    a.world().entity_mut(baby).remove::<RandomStrollGoal>();
    a.ticks(500);
    let near = a.feet(baby) + DVec3::X * 2.0;
    let chicken = a.adult("minecraft:chicken", near);
    a.world().entity_mut(chicken).remove::<MobBrain>();
    // BDS: on tick 512 for the two that stood in reach.
    let sat = (501..=540).find(|_| {
        a.ticks(1);
        mount_of(a.world(), baby).is_some()
    });
    assert_eq!(sat, Some(512));
}

// ----- stomp_turtle_egg -----

#[derive(Deserialize)]
struct Stomper {
    kind: String,
    gone: (usize, String),
    /// x and y after every tick from the first on.
    pos: Vec<[f64; 2]>,
}

/// `behavior.stomp_turtle_egg`: the walk to the clutch, the hops on it and the tick it
/// breaks, whole.
#[test]
fn zombies_hop_on_a_clutch_until_it_breaks_like_bds() {
    #[derive(Deserialize)]
    struct Stompers {
        rows: Vec<Stomper>,
    }
    let bds: Stompers = bds!("turtle-eggs");
    assert_eq!(bds.rows.len(), 12);
    for row in bds.rows.iter().step_by(3) {
        assert_eq!(row.gone, (92, "air".into()), "{}", row.kind);
        let mut a = night(9, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let egg = IVec3::new(7, 64, 7);
        for x in 5..=9 {
            for z in 5..=9 {
                a.set_block(IVec3::new(x, 63, z), "minecraft:sand");
            }
        }
        crate::command::execute(
            a.world(),
            crate::command::CommandSource::server(),
            r#"setblock 7 64 7 turtle_egg ["turtle_egg_count"="four_egg"]"#,
        );
        let kind = format!("minecraft:{}", row.kind);
        let mob = a.adult(&kind, DVec3::new(3.5, SURFACE, 7.5));
        a.world()
            .entity_mut(mob)
            .insert(Persistent)
            .remove::<RandomStrollGoal>();
        let mut heights = Vec::new();
        let gone = (1..=120).find(|_| {
            a.ticks(1);
            heights.push(a.feet(mob).y - SURFACE);
            a.world().block_at(egg) == Some(block("minecraft:air"))
        });
        assert!(
            gone.is_some_and(|gone: usize| gone.abs_diff(92) <= 1),
            "{kind}: {gone:?}"
        );
        // The drowned jumps at the clutch besides, on ticks of its own.
        if row.kind == "drowned" {
            continue;
        }
        // The hops, one after another, from the first on.
        let hops = |heights: &[f64]| -> Vec<i64> {
            let first = heights
                .windows(2)
                .position(|w| w[0] > 0.4 && w[1] > w[0] + 0.2);
            heights[first.unwrap()..]
                .iter()
                .map(|y| (y * 1000.0).round() as i64)
                .collect()
        };
        let (ours, theirs) = (
            hops(&heights),
            hops(&row.pos.iter().map(|p| p[1]).collect::<Vec<_>>()),
        );
        let same = ours.len().min(theirs.len()).min(42);
        assert_eq!(same, 42, "{kind}");
        for (tick, (o, b)) in ours.iter().zip(&theirs).take(same).enumerate() {
            assert!(
                (o - b).abs() <= 2,
                "{kind}, hop tick {tick}: {ours:?} vs {theirs:?}"
            );
        }
    }
}

// ----- breathable -----

#[derive(Deserialize)]
struct Breather {
    kind: String,
    block: String,
    /// The tick the block came.
    walled: u64,
    hits: Vec<(u64, f32, ActorDamageCause)>,
}

/// `breathable`: under water, in kelp and in stone every kind loses what it loses on
/// BDS, as often, and as many hits kill it; so do dirt paths, ice, farmland and glass hurt none.
#[test]
fn monsters_drown_and_suffocate_like_bds() {
    #[derive(Deserialize)]
    struct Breathers {
        rows: Vec<Breather>,
    }
    let bds: Breathers = bds!("breath");
    let mut cases = 0;
    for row in &bds.rows {
        let cause = row.hits.first().map(|hit| hit.2);
        assert!(
            row.hits
                .iter()
                .all(|hit| hit.1 == 2.0 && Some(hit.2) == cause)
        );
        assert!(row.hits.windows(2).all(|pair| pair[1].0 - pair[0].0 == 10));
        if cause == Some(ActorDamageCause::Drowning) {
            assert_eq!(row.hits[0].0, 300, "{} in {}", row.kind, row.block);
        }
        if cause == Some(ActorDamageCause::Suffocation) {
            assert_eq!(
                row.hits[0].0 - row.walled,
                7,
                "{} in {}",
                row.kind,
                row.block
            );
        }
        let liquid = matches!(row.block.as_str(), "water" | "kelp");
        let mut a = night(10, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        for x in 7..=9 {
            for y in 64..=68 {
                for z in 7..=9 {
                    a.set_block(IVec3::new(x, y, z), &format!("minecraft:{}", row.block));
                }
            }
        }
        let home = DVec3::new(8.5, SURFACE, 8.5);
        let mob = a.adult(&format!("minecraft:{}", row.kind), home);
        a.world().entity_mut(mob).remove::<MobBrain>();
        a.ticks(2);
        let before = health(&mut a, mob);
        if liquid {
            // Fifteen seconds of breath are the start of all of them.
            a.world().get_mut::<AirSupply>(mob).unwrap().current_ticks = 2;
        }
        let mut lost = Vec::new();
        let mut left = before;
        for tick in 0..45u64 {
            if a.world().get::<Dead>(mob).is_some() {
                break;
            }
            let mut body = a.world().entity_mut(mob);
            body.insert(Position(home));
            body.insert(Velocity(DVec3::ZERO));
            a.ticks(1);
            let now = health(&mut a, mob);
            if now < left {
                lost.push((tick, left - now));
                left = now;
            }
        }
        let name = format!("{} in {}", row.kind, row.block);
        assert_eq!(lost.is_empty(), row.hits.is_empty(), "{name}: {lost:?}");
        assert!(
            lost.windows(2).all(|pair| pair[1].0 - pair[0].0 == 10),
            "{name}: {lost:?}"
        );
        assert!(
            lost.iter().all(|(_, damage)| *damage == 2.0),
            "{name}: {lost:?}"
        );
        assert_eq!(
            a.world().get::<LastHurt>(mob).map(|hurt| hurt.cause),
            cause,
            "{name}"
        );
        cases += 1;
    }
    assert!(cases >= 77, "{cases}");
}

// ----- slime_float -----

/// `behavior.slime_float`: in water and in lava a slime rises by the same two steps as
/// on BDS, up on four ticks of five; a magma cube in lava stays below.
#[test]
fn slimes_float_like_bds() {
    #[derive(Deserialize)]
    struct Row {
        kind: String,
        size: String,
        liquid: String,
        /// Its vertical speed in every tick until it is two blocks up.
        up: Vec<f64>,
    }
    #[derive(Deserialize)]
    struct Rows {
        rows: Vec<Row>,
    }
    /// Ticks that rose, of those that are one of the two steps.
    fn steps(up: &[f64], drag: f64) -> (usize, usize) {
        let mut rose = 0;
        let mut all = 0;
        for pair in up.windows(2).filter(|pair| pair[0] != 0.0) {
            let step = pair[1] - pair[0] * drag;
            assert!(
                (step.abs() - 0.02).abs() < 0.003,
                "{step} after {}",
                pair[0]
            );
            rose += usize::from(step > 0.0);
            all += 1;
        }
        (rose, all)
    }
    let bds: Rows = bds!("slime-float");
    assert_eq!(bds.rows.len(), 9);
    for row in &bds.rows {
        let drag = if row.liquid == "water" { 0.8 } else { 0.5 };
        let floats = row.kind == "slime";
        if floats {
            let (rose, all) = steps(&row.up, drag);
            assert!(
                all > 25 && rose * 100 > all * 60,
                "{} {}: {rose} of {all}",
                row.size,
                row.liquid
            );
        }
        let liquid = block(&format!("minecraft:{}", row.liquid));
        let mut a = super::rabbit::field(850, GameMode::Creative, 1, |pos| {
            (64..=74).contains(&pos.y).then_some(liquid)
        });
        a.move_player(DVec3::new(-14.5, 76.0, -14.5));
        let reference = format!("minecraft:{}<spawn_{}>", row.kind, row.size);
        let mob = spawn(&mut a, &reference, DVec3::new(0.5, 65.0, 0.5));
        set_health(&mut a, mob, 1000.0);
        let mut up = Vec::new();
        let start = a.feet(mob).y;
        for _ in 0..120 {
            let before = a.feet(mob).y;
            a.ticks(1);
            up.push(a.feet(mob).y - before);
        }
        let name = format!("{} {} in {}", row.size, row.kind, row.liquid);
        if !floats {
            // It hops on the floor, as on land.
            assert!(a.feet(mob).y < start + 2.0, "{name}");
            continue;
        }
        let first = up.iter().position(|step| *step > 0.0).expect("it rises");
        let (rose, all) = steps(&up[first..], drag);
        assert!(
            all > 60 && (68..=92).contains(&(rose * 100 / all)),
            "{name}: {rose} of {all}"
        );
    }
}

// ----- use_kinetic_weapon -----

#[derive(Deserialize)]
struct Charge {
    case: String,
    /// Tick, who was hit, the target before it, from the mob to it.
    hits: Vec<(u64, String, Option<String>, [f64; 3])>,
}

/// `behavior.use_kinetic_weapon`: on its way to its target a zombie's spear hits other
/// players, villagers and zombies, and passes cows and armor stands.
#[test]
fn a_mobs_spear_hits_bystanders_like_bds() {
    #[derive(Deserialize)]
    struct Charges {
        rows: Vec<Charge>,
    }
    let bds: Charges = bds!("spear");
    for (bystander, spared) in [
        ("cow", true),
        ("armor_stand", true),
        ("zombie", false),
        ("villager_v2", false),
    ] {
        let case = format!("zombie with a spear past a {bystander}");
        let runs: Vec<_> = bds.rows.iter().filter(|row| row.case == case).collect();
        assert_eq!(runs.len(), 3);
        let hit = runs.iter().all(|run| {
            let beside = |hit: &(u64, String, Option<String>, [f64; 3])| hit.1.starts_with("near");
            run.hits.iter().any(beside)
        });
        assert_eq!(hit, !spared, "{case}");

        let mut a = night(153, GameMode::Survival);
        a.move_player(DVec3::new(8.5, SURFACE, 14.5));
        let player = a.player;
        set_health(&mut a, player, 1000.0);
        let other = a.adult(
            &format!("minecraft:{bystander}"),
            DVec3::new(8.5, SURFACE, 9.5),
        );
        a.world().entity_mut(other).remove::<MobBrain>();
        let mob = a.adult("minecraft:zombie", DVec3::new(8.5, SURFACE, 1.5));
        assert!(a.world().get::<UseKineticWeaponGoal>(mob).is_some());
        let spear = world_stack(a.world(), "minecraft:iron_spear", 1).unwrap();
        let mut gear = a.world().get_mut::<MobEquipment>(mob).unwrap();
        gear.set(GearSlot::Mainhand, spear, false);
        provoke(a.world(), mob, player);
        let before = health(&mut a, other);
        let mut hurt = false;
        for _ in 0..200 {
            a.ticks(1);
            let world = a.world();
            if world.get_entity(other).is_err() {
                hurt = true;
                break;
            }
            hurt |= world
                .get::<Health>(other)
                .is_some_and(|now| now.current < before);
        }
        assert_eq!(hurt, !spared, "{bystander}");
    }
}

// ----- apply_knockback_rules -----

/// `apply_knockback_rules`: every hit of a drowned on a player in water throws it by
/// 0.6 and down, on land by 0.4 and up, as on BDS.
#[test]
fn a_drowned_throws_a_player_like_bds() {
    #[derive(Deserialize)]
    struct Throw {
        #[serde(rename = "where")]
        place: String,
        way: [f64; 2],
        before: [f64; 3],
        after: [f64; 3],
    }
    #[derive(Deserialize)]
    struct Throws {
        rows: Vec<Throw>,
    }
    let bds: Throws = bds!("drowned-throw");
    assert_eq!(bds.rows.len(), 28);
    let mut a = night(5, GameMode::Creative);
    let mob = a.adult("minecraft:drowned", DVec3::new(0.5, SURFACE, 0.5));
    a.set_block(IVec3::new(8, 64, 8), "minecraft:water");
    let wet = a.adult("minecraft:cow", DVec3::new(8.5, SURFACE, 8.5));
    let dry = a.adult("minecraft:cow", DVec3::new(-6.5, SURFACE, 0.5));
    for row in &bds.rows {
        let target = if row.place == "air" { dry } else { wet };
        let power = combat::knockback_power_of(a.world(), mob, target);
        let mut thrown = combat::knockback_velocity(
            DVec3::from_array(row.before),
            DVec2::from_array(row.way).normalize(),
            power,
        );
        // The floor of the shallow pool takes the way down.
        if row.place == "water" {
            assert!(thrown.y < -0.7);
            thrown.y = 0.0;
        }
        // The drowned takes a step between the reading and its hit: the way it throws
        // turns a little, not how far.
        let after = DVec3::from_array(row.after);
        let across = |v: DVec3| v.with_y(0.0).length();
        assert!(
            (across(thrown) - across(after)).abs() < 2.0e-3
                && (thrown.y - after.y).abs() < 2.0e-3
                && (thrown - after).length() < 0.03,
            "{}: {thrown} vs {after}",
            row.place
        );
    }
}

// ----- melee_box_attack -----

/// `behavior.melee_box_attack`: with a pane between them none of these hits the player
/// it is after, however near; with the pane gone they do. BDS's did the same.
#[test]
fn no_monster_bites_through_glass_as_on_bds() {
    #[derive(Deserialize)]
    struct Panes {
        /// Kind, bites behind the pane, bites after it was gone.
        rows: Vec<(String, Vec<u32>, Vec<u32>)>,
    }
    let bds: Panes = bds!("melee-pane");
    assert_eq!(bds.rows.len(), 10);
    for (kind, behind, after) in &bds.rows {
        assert!(behind.is_empty() && !after.is_empty(), "{kind}");
        let mut a = night(41, GameMode::Survival);
        let player = a.player;
        set_health(&mut a, player, 1000.0);
        // As the recording held them: the player's box 0.02 short of the pane, the mob's
        // 0.04 behind it.
        let mob = a.adult(&format!("minecraft:{kind}"), DVec3::new(10.5, SURFACE, 8.5));
        let half = a.world().get::<PhysicsBody>(mob).unwrap().width / 2.0;
        let home = DVec3::new(9.6 + half, SURFACE, 8.5);
        let stand = DVec3::new(9.12, SURFACE, 8.5);
        if ["skeleton", "stray", "bogged", "parched"].contains(&kind.as_str()) {
            a.world()
                .get_mut::<MobEquipment>(mob)
                .unwrap()
                .take(GearSlot::Mainhand);
            let event = a
                .world()
                .get::<crate::entity::mob::MobKind>(mob)
                .unwrap()
                .0
                .events
                .event("minecraft:melee_mode")
                .unwrap();
            crate::entity::mob::events::fire_event(a.world(), mob, &event, None).unwrap();
            crate::entity::definition::apply_pending_definitions(a.world());
        }
        freeze(&mut a, mob);
        let hits = |a: &mut Arena, pane: &str| {
            for y in 64..=66 {
                for (z, name) in [(7, "minecraft:stone"), (8, pane), (9, "minecraft:stone")] {
                    a.set_block(IVec3::new(9, y, z), name);
                }
            }
            let before = health(a, player);
            for _ in 0..100 {
                provoke(a.world(), mob, player);
                a.world().get_mut::<Position>(mob).unwrap().0 = home;
                a.move_player(stand);
                a.ticks(1);
            }
            health(a, player) < before
        };
        assert!(!hits(&mut a, "minecraft:glass_pane"), "{kind}");
        assert_eq!(
            a.world().get::<AttackTarget>(mob).map(|target| target.0),
            Some(player)
        );
        assert!(hits(&mut a, "minecraft:air"), "{kind}");
    }
}

// ----- powder snow, light, names -----

#[derive(Deserialize)]
struct SnowAndLight {
    snow: Vec<Snow>,
    names: Vec<(String, String, bool)>,
    /// Blocks into the roof's shade, the light and the daylight there.
    light: Vec<(i32, u8, u8)>,
    /// How high each got in 400 ticks in a pen lined with ladders.
    pens: Vec<(String, f64)>,
    /// The tick a skeleton became a stray, and those of the stray's shots after it.
    strays: Vec<(u64, Vec<u64>)>,
}

#[derive(Deserialize)]
struct Snow {
    kind: String,
    lowest: f64,
    events: Vec<(u64, String, String)>,
    became: Vec<(u64, String)>,
}

/// `can_stand_on_powder_snow`: silverfish and endermites stay on top of it, at its full
/// height, the others sink; and in it a skeleton becomes a stray, without an event of
/// the stray's, on BDS's tick.
#[test]
fn powder_snow_holds_or_changes_monsters_like_bds() {
    let bds: SnowAndLight = bds!("snow-and-light");
    assert_eq!(bds.snow.len(), 18);
    for row in bds.snow.iter().step_by(3) {
        let light = ["silverfish", "endermite"].contains(&row.kind.as_str());
        assert_eq!(row.lowest, if light { 2.0 } else { 0.0 }, "{}", row.kind);
        // What becomes of a zombie in it is new in 1.26.70.
        if row.kind == "zombie" {
            continue;
        }
        let mut a = night(12, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        for x in 6..=10 {
            for z in 6..=10 {
                for y in 64..=69 {
                    let edge = x == 6 || x == 10 || z == 6 || z == 10;
                    if edge || y < 66 {
                        let name = if edge {
                            "minecraft:barrier"
                        } else {
                            "minecraft:powder_snow"
                        };
                        a.set_block(IVec3::new(x, y, z), name);
                    }
                }
            }
        }
        let mob = a.adult(
            &format!("minecraft:{}", row.kind),
            DVec3::new(8.5, 66.0, 8.5),
        );
        let mut lowest = f64::MAX;
        let mut changed = None;
        for tick in 1..=430u64 {
            a.ticks(1);
            if a.world().get_entity(mob).is_err() {
                changed = Some(tick);
                break;
            }
            lowest = lowest.min(a.feet(mob).y - SURFACE);
        }
        assert!((lowest - row.lowest).abs() < 0.01, "{}: {lowest}", row.kind);
        let bds = row.became.first().map(|became| became.0);
        assert_eq!(changed.is_some(), bds.is_some(), "{}", row.kind);
        if let (Some(ours), Some(bds)) = (changed, bds) {
            assert!(ours.abs_diff(bds) <= 2, "{}: {ours} vs {bds}", row.kind);
            assert!(
                row.events.iter().all(|event| event.1 == "mob"),
                "the stray fires none"
            );
        }
    }
}

/// `transformation`: the stray a skeleton became has no event of its own to give it a
/// weapon goal, and shoots all the same.
#[test]
fn a_new_stray_shoots_like_on_bds() {
    let bds: SnowAndLight = bds!("snow-and-light");
    assert_eq!(bds.strays.len(), 4);
    for (_, shots) in &bds.strays {
        assert!(shots.len() >= 2, "{shots:?}");
        assert!(
            shots
                .windows(2)
                .all(|pair| (55..=65).contains(&(pair[1] - pair[0]))),
            "{shots:?}"
        );
    }
    let mut a = night(15, GameMode::Survival);
    let player = a.player;
    set_health(&mut a, player, 1000.0);
    a.move_player(DVec3::new(12.5, SURFACE, 4.5));
    let bones = a.adult("minecraft:skeleton", DVec3::new(2.5, SURFACE, 4.5));
    let into = "minecraft:stray".parse().unwrap();
    let world = a.world();
    let gear = world.get::<MobEquipment>(bones).unwrap().clone();
    let place = DVec3::new(2.5, SURFACE, 4.5);
    let stray = crate::entity::mob::spawn_transformed(world, &into, place, 0.0, bones).unwrap();
    world.entity_mut(stray).insert(gear);
    world.despawn(bones);
    let mut arrows = world.query_filtered::<Entity, With<crate::entity::components::Projectile>>();
    let shot = (0..160).any(|_| {
        a.ticks(1);
        arrows.iter(a.world()).next().is_some()
    });
    assert!(shot);
}

/// Daylight that comes in from the side loses a level a block.
#[test]
fn daylight_fades_under_a_roof_like_on_bds() {
    let bds: SnowAndLight = bds!("snow-and-light");
    assert_eq!(bds.light.len(), 16);
    let mut a = floor(13, Difficulty::Normal, GameMode::Creative);
    crate::world::clock::set_time(a.world(), 1_000);
    // The capture's roof reached over the edge of its arena at 0 but not beyond.
    crate::command::execute(
        a.world(),
        crate::command::CommandSource::server(),
        "fill 0 67 0 12 67 15 stone",
    );
    a.ticks(2);
    let light: Vec<_> = (0..16)
        .map(|x| crate::world::light::brightness(a.world(), IVec3::new(x, 64, 8)))
        .collect();
    let theirs: Vec<_> = bds.light.iter().map(|row| row.1).collect();
    assert_eq!(light, theirs);
}

/// A name tag keeps a mob nobody is near, a script's name does not; and no monster
/// that only strolls climbs the ladders of its pen but the wall climbers.
#[test]
fn bds_kept_the_tagged_and_left_the_ladders_alone() {
    let bds: SnowAndLight = bds!("snow-and-light");
    for (kind, name, there) in &bds.names {
        assert_eq!(*there, name == "named by tag", "{kind} {name}");
    }
    let climbed: Vec<_> = bds.pens.iter().filter(|pen| pen.1 > 1.0).collect();
    let kinds: Vec<_> = climbed.iter().map(|pen| pen.0.as_str()).collect();
    assert_eq!(kinds, ["cave_spider", "slime", "spider"]);
    // One of ours strolls in such a pen as long and stays in it.
    for kind in ["zombie", "skeleton", "creeper", "husk"] {
        let mut a = night(14, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        for command in [
            "fill 6 64 6 10 67 10 stone",
            "fill 7 64 7 9 67 9 air",
            r#"fill 7 64 7 7 67 9 ladder ["facing_direction"=5]"#,
            r#"fill 9 64 7 9 67 9 ladder ["facing_direction"=4]"#,
        ] {
            crate::command::execute(a.world(), crate::command::CommandSource::server(), command);
        }
        let mob = a.adult(&format!("minecraft:{kind}"), DVec3::new(8.5, SURFACE, 8.5));
        let highest = (0..400).fold(0.0f64, |highest, _| {
            a.ticks(1);
            highest.max(a.feet(mob).y - SURFACE)
        });
        assert!(highest < 1.0, "{kind} climbed to {highest}");
    }
}

// ----- creeper loot -----

/// What a charged creeper's victims and an archer's creeper leave, and who answers for
/// a creeper a player lit: not the player, whose own kill leaves experience.
#[test]
fn creepers_leave_heads_and_discs_like_bds() {
    use crate::entity::mob::combat::{Hit, hurt_mob};
    use crate::entity::mob::components::KnockbackPower;

    #[derive(Deserialize)]
    struct Kill {
        case: String,
        dead: Vec<(String, Option<String>)>,
        orbs: u32,
        items: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Kills {
        rows: Vec<Kill>,
    }
    let bds: Kills = bds!("creeper-kills");
    let is_head = |item: &str| item.contains("_head") || item.contains("_skull");
    for row in &bds.rows {
        if row.case == "killed by a player" {
            assert!(row.orbs > 0);
            continue;
        }
        assert_eq!(row.orbs, 0, "{}", row.case);
        let creeper = |killer: &Option<String>| killer.as_deref() == Some("creeper");
        if row.case.starts_with("lit by") {
            assert!(
                row.dead.iter().all(|(_, killer)| creeper(killer)),
                "{}",
                row.case
            );
        } else if let Some(kind) = row.case.strip_prefix("shot by ") {
            let discs = row
                .items
                .iter()
                .filter(|item| item.starts_with("music_disc_"));
            assert_eq!(discs.count(), 1, "{kind}");
        } else if let Some(kind) = row.case.strip_prefix("charged beside ") {
            let heads = row.items.iter().filter(|item| is_head(item)).count();
            let mut a = night(17, GameMode::Creative);
            let creeper = a.adult("minecraft:creeper", DVec3::new(4.5, SURFACE, 4.5));
            let event = {
                let kind = a.world().get::<crate::entity::mob::MobKind>(creeper);
                kind.unwrap()
                    .0
                    .events
                    .event("minecraft:become_charged")
                    .unwrap()
            };
            crate::entity::mob::events::fire_event(a.world(), creeper, &event, None).unwrap();
            crate::entity::definition::apply_pending_definitions(a.world());
            let mut ours = 0;
            for _ in 0..3 {
                let victim = a.adult(&format!("minecraft:{kind}"), DVec3::new(8.5, SURFACE, 8.5));
                a.take_drops();
                let hit = Hit {
                    damage: 1000.0,
                    cause: ActorDamageCause::EntityExplosion,
                    attacker: Some(creeper),
                    by_player: false,
                    knockback_from: None,
                    knockback_power: KnockbackPower::DEFAULT,
                };
                hurt_mob(a.world(), victim, hit);
                a.ticks(1);
                ours += a
                    .take_drops()
                    .iter()
                    .filter(|(item, _)| is_head(item))
                    .count();
            }
            assert_eq!(ours, heads, "{kind}");
        }
    }
}

// ----- the enderman -----

#[derive(Deserialize)]
struct Endermen {
    /// Per run, how far its target was and whether it still had it, tick by tick.
    kept: Vec<Vec<(f64, bool)>>,
    /// Place, teleports, ticks.
    rates: Vec<(String, u32, u32)>,
    /// How far its target stood, teleports toward it, others, ticks with a target.
    held: Vec<(String, u32, u32, u32)>,
}

const ENDERMAN: &str = "minecraft:enderman";

/// `follow_range`: a target is dropped at once beyond 64 blocks, and only there.
#[test]
fn an_enderman_drops_a_target_beyond_64_blocks_like_bds() {
    let bds: Endermen = bds!("enderman");
    let (mut farthest, mut nearest) = (0.0f64, f64::MAX);
    for run in &bds.kept {
        for (distance, kept) in run {
            if !kept {
                nearest = nearest.min(*distance);
                break;
            }
            farthest = farthest.max(*distance);
        }
    }
    assert!((63.9..=64.0).contains(&farthest), "{farthest}");
    assert!(nearest > 64.0, "{nearest}");
    for (away, keeps) in [(63.9, true), (64.2, false)] {
        // Room for 64 blocks along the ground: up does not count.
        let mut a =
            super::facets::arena_of(60, Difficulty::Normal, GameMode::Survival, 7, |_| None);
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        crate::world::clock::set_time(a.world(), 18_000);
        let mob = a.adult(ENDERMAN, DVec3::new(0.5, SURFACE, 0.5));
        freeze(&mut a, mob);
        a.world().entity_mut(mob).insert(Persistent);
        let player = a.player;
        set_health(&mut a, player, 1000.0);
        a.move_player(DVec3::new(3.5, SURFACE, 0.5));
        // Hit, as on BDS: its hurt-by goal holds the target.
        let blow = super::raiders::hit(1.0, ActorDamageCause::EntityAttack, Some(player));
        combat::hurt_mob(a.world(), mob, blow);
        a.ticks(1);
        assert!(a.world().get::<AttackTarget>(mob).is_some());
        for _ in 0..2 {
            // It may have teleported meanwhile.
            let feet = DVec3::new(0.5, SURFACE, 0.5);
            a.world().get_mut::<Position>(mob).unwrap().0 = feet;
            a.move_player(feet + DVec3::Z * away);
            a.ticks(1);
        }
        assert_eq!(
            a.world().get::<AttackTarget>(mob).is_some(),
            keeps,
            "{away}"
        );
    }
}

/// `teleport`: how often an enderman teleports by itself in the light of light blocks
/// at midnight. It is bright for it from 13 at its feet on.
#[test]
fn an_enderman_teleports_by_the_light_at_its_middle_like_bds() {
    let bds: Endermen = bds!("enderman");
    let rate = |lights: std::ops::RangeInclusive<u32>| {
        bds.rates
            .iter()
            .filter(|row| {
                let light = row
                    .0
                    .strip_prefix("night in light ")
                    .map(|l| l.parse().unwrap());
                light.is_some_and(|light| lights.contains(&light))
            })
            .fold((0, 0), |sum, row| (sum.0 + row.1, sum.1 + row.2))
    };
    for (light, (count, ticks)) in [(12, rate(0..=12)), (13, rate(13..=15))] {
        assert!(ticks > 20_000);
        let mut a = night(61, GameMode::Creative);
        a.move_player(DVec3::new(8.5, 100.0, -8.5));
        for x in -8..=24 {
            for z in -8..=24 {
                a.set_block(
                    IVec3::new(x, 64, z),
                    &format!("minecraft:light_block_{light}"),
                );
            }
        }
        let home = DVec3::new(8.5, SURFACE, 8.5);
        let mob = a.adult(ENDERMAN, home);
        freeze(&mut a, mob);
        a.world().entity_mut(mob).insert(Persistent);
        let mut ours = 0u32;
        const TICKS: u32 = 6_000;
        for _ in 0..TICKS {
            a.world().get_mut::<Position>(mob).unwrap().0 = home;
            a.ticks(1);
            a.packets();
            ours += u32::from(a.feet(mob).distance(home) > 1.0);
        }
        let (ours_rate, bds_rate) = (
            f64::from(ours) / f64::from(TICKS),
            f64::from(count) / f64::from(ticks),
        );
        let error = (bds_rate / f64::from(TICKS) + bds_rate / f64::from(ticks)).sqrt();
        assert!(
            (ours_rate - bds_rate).abs() < 3.0 * error,
            "light {light}: ours {ours_rate:.4}, BDS {bds_rate:.4}"
        );
    }
}

// ----- the cure of a zombie villager -----

/// `transformation`, `spell_effects`: a cure takes as long as BDS's, does not heal the
/// patient, takes its weakness for strength, and leaves a villager in full health and
/// what the patient wore.
#[test]
fn a_zombie_villager_is_cured_like_on_bds() {
    use crate::ecs::resources::TickCounter;
    use crate::entity::components::{EffectType, Effects};
    use crate::entity::mob::MobKind;
    use crate::entity::mob::components::TransformationDue;

    /// Tick, and the amplifier and ticks left of an effect or its end.
    type Changes = Vec<(u64, Option<(i32, i32)>)>;
    #[derive(Deserialize)]
    struct Cure {
        fell: Vec<String>,
        took: u64,
        /// The patient's health from the start on, where it changed.
        hp: Vec<(u64, f32)>,
        during: std::collections::BTreeMap<String, Changes>,
        after: After,
    }
    #[derive(Deserialize)]
    struct After {
        hp: Vec<(u64, f32)>,
        effects: std::collections::BTreeMap<String, serde_json::Value>,
    }
    #[derive(Deserialize)]
    struct Cures {
        rows: Vec<Cure>,
    }
    let bds: Cures = bds!("cures");
    assert_eq!(bds.rows.len(), 100);
    for cure in &bds.rows {
        // Up to 14 bars or beds take a few ticks off the 180 seconds.
        assert!((3500..=6000).contains(&cure.took), "{}", cure.took);
        assert_eq!(cure.fell, ["iron_helmet*1", "iron_sword*1"]);
        assert_eq!(cure.hp.iter().map(|hp| hp.1).collect::<Vec<_>>(), [7.0]);
        assert!(cure.during["effect weakness"][1].1.is_none());
        assert_eq!(cure.during["effect strength"][0].1, Some((0, 5999)));
        assert_eq!(cure.after.hp[0].1, 20.0);
        assert!(cure.after.effects.is_empty());
    }
    let mean = |took: &[u64]| took.iter().sum::<u64>() as f64 / took.len() as f64;
    let theirs = mean(&bds.rows.iter().map(|cure| cure.took).collect::<Vec<_>>());

    let mut ours = Vec::new();
    for seed in 0..60 {
        let mut a = night(200 + seed, GameMode::Creative);
        let place = DVec3::new(4.5, SURFACE, 4.5);
        let mob = a.adult("minecraft:zombie_villager_v2", place);
        let world = a.world();
        world.entity_mut(mob).remove::<MobBrain>();
        world.get_mut::<Health>(mob).unwrap().current = 7.0;
        world.entity_mut(mob).insert(Effects::default());
        world
            .get_mut::<Effects>(mob)
            .unwrap()
            .add(EffectType::WEAKNESS, 0, 400);
        let mut gear = MobEquipment::default();
        for (slot, item) in [
            (GearSlot::Head, "minecraft:iron_helmet"),
            (GearSlot::Mainhand, "minecraft:iron_sword"),
        ] {
            gear.set(slot, world_stack(world, item, 1).unwrap(), false);
        }
        world.entity_mut(mob).insert(gear);
        let event = {
            let kind = world.get::<MobKind>(mob).unwrap();
            kind.0.events.event("villager_converted").unwrap()
        };
        crate::entity::mob::events::fire_event(world, mob, &event, None).unwrap();
        crate::entity::definition::apply_pending_definitions(world);
        a.ticks(1);
        let now = a.world().resource::<TickCounter>().current;
        let mut due = a.world().get_mut::<TransformationDue>(mob).unwrap();
        ours.push(due.0 - now);
        if seed > 0 {
            continue;
        }
        due.0 = now + 3;
        assert_eq!(health(&mut a, mob), 7.0);
        let effects = a.world().get::<Effects>(mob).unwrap();
        assert!(!effects.has(EffectType::WEAKNESS) && effects.has(EffectType::STRENGTH));
        a.take_drops();
        a.ticks(5);
        let world = a.world();
        let mut villagers = world.query::<(Entity, &MobKind, &Health, Option<&Effects>)>();
        let cured: Vec<_> = villagers
            .iter(world)
            .filter(|(_, kind, ..)| &*kind.0.identifier == "minecraft:villager_v2")
            .map(|(_, _, health, effects)| {
                (
                    health.current,
                    effects.is_none_or(|effects| effects.active.is_empty()),
                )
            })
            .collect();
        assert_eq!(cured, [(20.0, true)]);
        let mut fell: Vec<_> = a.take_drops().into_iter().map(|(item, _)| item).collect();
        fell.sort();
        assert_eq!(fell, ["minecraft:iron_helmet", "minecraft:iron_sword"]);
    }
    // 700 is how far one draw lies off as a rule.
    let error = 700.0 * (1.0 / ours.len() as f64 + 1.0 / 100.0f64).sqrt();
    assert!(
        (mean(&ours) - theirs).abs() < 3.0 * error,
        "{} vs {theirs}",
        mean(&ours)
    );
}

/// `teleport`: how often an angry enderman gets to the point 16 blocks on the way to a
/// target 33 blocks off, on its own height, where half the aims are in the ground, and
/// 33 blocks up, where none is; a failed aim is no other teleport.
#[test]
fn an_enderman_chases_by_teleport_as_often_as_on_bds() {
    let bds: Endermen = bds!("enderman");
    for up in [0, 33] {
        let case = format!("held 33 from one {up} up");
        let row = bds.held.iter().find(|row| row.0 == case).unwrap();
        let mut a = night(62, GameMode::Survival);
        let home = DVec3::new(-16.5, SURFACE, 8.5);
        let goal = home + DVec3::new(33.0, f64::from(up), 0.0);
        let player = a.player;
        set_health(&mut a, player, 1.0e6);
        let mob = a.adult(ENDERMAN, home);
        freeze(&mut a, mob);
        a.world().entity_mut(mob).insert(Persistent);
        let aim = home.x + 33.0 * 16.0 / home.distance(goal);
        let (mut aimed, mut others) = (0u32, 0u32);
        const TICKS: u32 = 4_000;
        for _ in 0..TICKS {
            a.world().get_mut::<Position>(mob).unwrap().0 = home;
            a.move_player(goal);
            provoke(a.world(), mob, player);
            a.ticks(1);
            a.packets();
            let feet = a.feet(mob);
            if feet.distance(home) > 1.0 {
                let there = (feet.x - aim).abs() < 4.6 && (feet.z - home.z).abs() < 4.6;
                aimed += u32::from(there);
                others += u32::from(!there);
            }
        }
        let (ours, theirs) = (
            f64::from(aimed) / f64::from(TICKS),
            f64::from(row.1) / f64::from(row.3),
        );
        let error = (ours / f64::from(TICKS) + theirs / f64::from(row.3)).sqrt();
        assert!(
            (ours - theirs).abs() < 3.0 * error,
            "{case}: ours {ours:.4}, BDS {theirs:.4}"
        );
        // A random teleport in the place of a failed aim would come on 0.012 of the ticks
        // more on its own height. BDS's come seldom with either target (41 in 9940 ticks),
        // ours a little more often (`provisional` in its row).
        assert!(row.2 * 100 < row.3, "{case}: BDS {}", row.2);
        assert!(others * 1000 < TICKS * 13, "{case}: ours {others}");
    }
}

/// `behavior.place_block`: an enderman puts its block down where BDS's do and nowhere
/// else: on a solid full block on which it can stay.
#[test]
fn endermen_put_blocks_where_bds_ones_do() {
    use crate::entity::mob::components::PlaceBlockGoal;

    #[derive(Deserialize)]
    struct Rows {
        /// What they hold, what they stand on, blocks put down, ticks of all of them.
        rows: Vec<(String, String, u32, u32)>,
    }
    let bds: Rows = bds!("enderman-blocks");
    assert_eq!(bds.rows.len(), 8);
    for (held, floor, placed, ticks) in &bds.rows {
        assert!(*ticks > 80_000, "{held} over {floor}");
        let mut a = night(63, GameMode::Creative);
        a.move_player(DVec3::new(8.5, 100.0, -8.5));
        for x in 4..=12 {
            for z in 4..=12 {
                a.set_block(IVec3::new(x, 63, z), &format!("minecraft:{floor}"));
            }
        }
        let home = DVec3::new(
            8.5,
            SURFACE - if floor.ends_with("slab") { 0.5 } else { 0.0 },
            8.5,
        );
        let mob = a.adult(ENDERMAN, home);
        freeze(&mut a, mob);
        a.world().entity_mut(mob).insert(Persistent);
        // Every tick instead of one in 2000.
        a.world().get_mut::<PlaceBlockGoal>(mob).unwrap().chance = 1.0;
        let state = block(&format!("minecraft:{held}"));
        let stack = world_stack(a.world(), &format!("minecraft:{held}"), 1).unwrap();
        let mut gear = MobEquipment::default();
        let stack = stack.with_runtime_id(i32::try_from(state).unwrap());
        gear.set(GearSlot::Mainhand, stack, true);
        a.world().entity_mut(mob).insert(gear);
        let put = (0..200).any(|_| {
            a.world().get_mut::<Position>(mob).unwrap().0 = home;
            a.ticks(1);
            crate::entity::mob::ai::carry::carried(a.world(), mob).is_none()
        });
        assert_eq!(put, *placed > 0, "{held} over {floor}");
    }
}
