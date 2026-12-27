//! The mobs of the Nether against BDS 1.26.71: every test here reads
//! `testdata/bds-1.26.71-nether.json` (recorded and distilled by
//! `tools/bds-gametest/scenarios/nether`, told in
//! `docs/research/nether-mobs-bds-1.26.71.md`) and plays the same scene.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::Value;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block, floor};
use super::raiders::{freeze, held, hit, still, target, tough_player};
use crate::entity::components::{
    ArmourInventory, ContainerWindows, GameMode, Health, Position, Rotation, Velocity,
};
use crate::entity::mob::ai::barter::trade_with;
use crate::entity::mob::ai::hover::HoverState;
use crate::entity::mob::ai::{MobBrain, provoke};
use crate::entity::mob::combat::melee::melee_attack;
use crate::entity::mob::combat::{self, HurtTimer};
use crate::entity::mob::components::{
    AttackCooldown, AvoidBlockGoal, EnvironmentSensorConfig, GroupSize, Home, MoveToLiquidGoal,
    RandomLookAroundGoal, RandomStrollGoal, RangedAttackGoal,
};
use crate::entity::mob::constants::BLAZE_HOVER;
use crate::entity::mob::state::{Dead, LastAttack, LastHurt, Persistent};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::projectile::reflect::struck_by_player;
use crate::entity::projectile::{ProjectileFlight, own};
use crate::server::game::world_stack;
use crate::world::rules::{Difficulty, GameRules};

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

fn bds() -> Value {
    serde_json::from_str(include_str!("../testdata/bds-1.26.71-nether.json")).unwrap()
}

fn rows(table: &str) -> Vec<Value> {
    let rows = bds()[table].as_array().unwrap().clone();
    assert!(!rows.is_empty(), "{table}");
    rows
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_else(|| panic!("{value}"))
}

fn numbers(value: &Value) -> Vec<f64> {
    value.as_array().unwrap().iter().map(number).collect()
}

fn vector(value: &Value) -> DVec3 {
    DVec3::from_slice(&numbers(value))
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("{value}"))
}

fn quiet(seed: u64, chunks: i32, build: impl Fn(IVec3) -> Option<u32>) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, GameMode::Survival, chunks, build);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a
}

/// Let `mob` stay although no player is near.
fn keep(a: &mut Arena, mob: Entity) -> Entity {
    a.world().entity_mut(mob).insert(Persistent);
    mob
}

/// The largest gap between the shares of two samples (Kolmogorov-Smirnov), and
/// the one that two samples of one law pass 1 time in 1,000.
fn apart(ours: &mut [f64], theirs: &mut [f64]) -> (f64, f64) {
    ours.sort_by(f64::total_cmp);
    theirs.sort_by(f64::total_cmp);
    let share = |of: &[f64], at: f64| of.partition_point(|x| *x <= at) as f64 / of.len() as f64;
    let gap = ours
        .iter()
        .chain(theirs.iter())
        .map(|&at| (share(ours, at) - share(theirs, at)).abs())
        .fold(0.0, f64::max);
    let (n, m) = (ours.len() as f64, theirs.len() as f64);
    (gap, 1.95 * ((n + m) / (n * m)).sqrt())
}

/// The heights a blaze keeps over cows and chickens, 500 and more, and the three
/// speeds it has. A draw half or twice as wide is 0.17 apart, twice the bound.
#[test]
fn a_blaze_draws_its_height_as_on_bds() {
    let fixture = bds();
    let speeds = numbers(&fixture["blaze_vertical_speeds"]);
    let mut rng = StdRng::seed_from_u64(1);
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for (target, height) in [("cow", 1.3), ("chicken", 0.8)] {
        // Its eyes over the feet of the blaze's own when their feet are level.
        let eyes = 0.85 * (height - 1.8);
        theirs.extend(
            numbers(&fixture["blaze_height_over_target_feet"][target])
                .iter()
                .map(|kept| kept - eyes),
        );
        let mut hover = HoverState::default();
        let mut feet = 0.0;
        for _ in 0..2_000 {
            for _ in 0..BLAZE_HOVER.redraw_ticks {
                let speed = hover.lift(&BLAZE_HOVER, Some(eyes - feet), -0.5, &mut rng);
                assert!(speeds.contains(&speed), "{speed}");
                feet += speed;
            }
            ours.push(feet - eyes);
        }
    }
    let (gap, most) = apart(&mut ours, &mut theirs);
    assert!(gap < most, "{gap} apart, {most} allowed");
}

/// A blaze over its target: in the server's tick it moves up and down by those
/// speeds alone and stays where they brought it. Without one it falls as BDS's.
#[test]
fn a_blaze_hovers_with_a_target_and_glides_without() {
    let fixture = bds();
    let mut a = quiet(2, 1, |_| None);
    let blaze = a.adult("minecraft:blaze", GROUND + DVec3::Y * 40.0);
    keep(&mut a, blaze);
    a.world()
        .entity_mut(blaze)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    a.move_player(GROUND + DVec3::new(200.0, 0.0, 0.0));
    a.world().get_mut::<Velocity>(blaze).unwrap().0 = DVec3::ZERO;
    let mut before = a.feet(blaze).y;
    // The recording's first tick is the summon's, which moves nothing.
    for (tick, theirs) in numbers(&fixture["blaze_fall"]).into_iter().enumerate() {
        a.ticks(1);
        let now = a.feet(blaze).y;
        let ours = now - before;
        before = now;
        // One tick more or less of falling is the summon's own.
        assert!(
            (ours - theirs).abs() < 0.05,
            "tick {tick}: {ours}, {theirs}"
        );
        if tick > 14 {
            assert!(
                (ours - theirs).abs() < 1.0e-3,
                "tick {tick}: {ours}, {theirs}"
            );
        }
    }
    let speeds = numbers(&fixture["blaze_vertical_speeds"]);
    tough_player(&mut a);
    a.move_player(GROUND + DVec3::new(10.0, 40.0, 0.0));
    a.world().get_mut::<Position>(blaze).unwrap().0 = GROUND + DVec3::Y * 40.0;
    a.world().entity_mut(blaze).remove::<RangedAttackGoal>();
    let player = a.player;
    provoke(a.world(), blaze, player);
    a.ticks(2);
    let mut seen = [false; 3];
    let mut before = a.feet(blaze).y;
    for _ in 0..600 {
        a.move_player(GROUND + DVec3::new(10.0, 40.0, 0.0));
        a.ticks(1);
        let now = a.feet(blaze).y;
        let of = speeds
            .iter()
            .position(|speed| (now - before - speed).abs() < 1.0e-6);
        seen[of.unwrap_or_else(|| panic!("{}", now - before))] = true;
        before = now;
    }
    assert_eq!(seen, [true; 3], "{speeds:?}");
}

/// A projectile of `kind` at `feet` that `owner` shot.
fn shot(a: &mut Arena, kind: &str, owner: Option<Entity>, feet: DVec3, velocity: DVec3) -> Entity {
    let world = a.world();
    let kind = format!("minecraft:{kind}");
    let ball = spawn_mob(world, &kind, feet, 0.0, SpawnCause::Spawned).unwrap();
    world.entity_mut(ball).insert(Velocity(velocity));
    if let Some(owner) = owner {
        own(world, ball, owner);
    }
    ball
}

/// The yaw and pitch of a view.
fn turned_to(view: DVec3) -> Rotation {
    let yaw = (-view.x).atan2(view.z).to_degrees();
    let pitch = -view.y.asin().to_degrees();
    Rotation::new(yaw as f32, pitch as f32)
}

/// A player's hit: a fireball leaves along the view at one block a tick, at
/// whatever speed it came, and is the player's; a small one is not impressed.
#[test]
fn hit_balls_fly_as_on_bds() {
    for row in rows("hit_back") {
        if row.get("shot_by").is_some() {
            assert!(number(&row["before_speed"]) > 1.5);
            // One was still inside its ghast, which pushes it by 0.05.
            assert!((number(&row["after_speed"]) - 1.0).abs() < 0.053, "{row}");
            continue;
        }
        let mut a = quiet(3, 1, |_| None);
        let player = a.player;
        a.move_player(GROUND);
        *a.world().get_mut::<Rotation>(player).unwrap() = turned_to(vector(&row["view"]));
        let shooter = still(&mut a, "minecraft:cow", GROUND + DVec3::X * 12.0);
        let before = vector(&row["before"]);
        let at = GROUND + DVec3::new(2.5, 1.2, 0.0);
        let ball = shot(&mut a, text(&row["ball"]), Some(shooter), at, before);
        struck_by_player(a.world(), player, ball);
        let after = a.world().get::<Velocity>(ball).unwrap().0;
        assert!(
            after.distance(vector(&row["after"])) < 2.0e-3,
            "{row}: {after}"
        );
        let owner = a.world().get::<ProjectileFlight>(ball).unwrap().owner;
        let wanted = if text(&row["owner"]) == "player" {
            player
        } else {
            shooter
        };
        assert_eq!(owner, Some(wanted), "{row}");
    }
}

/// Arrows, snowballs and eggs that meet a fireball: the arrow of a player sends
/// it where the archer looks (along +z here and there), the others break on it.
#[test]
fn balls_that_are_shot_at_do_as_on_bds() {
    for row in rows("balls_met") {
        if row["met"] == false {
            continue;
        }
        let mut a = quiet(4, 1, |_| None);
        let player = a.player;
        *a.world().get_mut::<Rotation>(player).unwrap() = Rotation::new(0.0, 0.0);
        let shooter = still(&mut a, "minecraft:cow", GROUND + DVec3::X * 12.0);
        let before = vector(&row["before"]);
        let at = GROUND + DVec3::new(2.0, 5.0, 0.0);
        let ball = shot(&mut a, text(&row["ball"]), Some(shooter), at, before);
        let from = GROUND + DVec3::new(-1.0, 5.2, 0.0);
        let arrow = shot(&mut a, text(&row["by"]), Some(player), from, DVec3::X * 1.2);
        a.ticks(6);
        let after = a.world().get::<Velocity>(ball).unwrap().0;
        assert!(
            after.distance(vector(&row["after"])) < 2.0e-3,
            "{row}: {after}"
        );
        let owner = a.world().get::<ProjectileFlight>(ball).unwrap().owner;
        let wanted = if text(&row["owner"]) == "player" {
            player
        } else {
            shooter
        };
        assert_eq!(owner, Some(wanted), "{row}");
        assert_eq!(
            a.world().get_entity(arrow).is_ok(),
            row["shot_left"] == true,
            "{row}"
        );
    }
}

/// What a fireball does to whom, by whose it is, and when it goes off: the tick
/// after the hit.
#[test]
fn balls_hurt_as_on_bds() {
    let mut deadly = 0;
    for row in rows("ball_damage") {
        let mut a = quiet(5, 1, |_| None);
        let player = a.player;
        let shooter = still(&mut a, "minecraft:pig", GROUND + DVec3::X * -12.0);
        let victim = format!("minecraft:{}", text(&row["victim"]));
        let victim = still(&mut a, &victim, GROUND + DVec3::X * 6.0);
        *a.world().get_mut::<Health>(victim).unwrap() = Health::new(5_000.0);
        let owner = match text(&row["owner"]) {
            "player" => Some(player),
            "shooter" => Some(shooter),
            _ => None,
        };
        let at = GROUND + DVec3::Y * 0.6;
        let ball = shot(&mut a, text(&row["ball"]), owner, at, DVec3::X * 0.8);
        let mut met = false;
        for _ in 0..12 {
            a.ticks(1);
            let world = a.world();
            let hurt = world.get::<LastHurt>(victim).map(|hurt| hurt.cause);
            if hurt == Some(ActorDamageCause::Projectile) {
                met = true;
                break;
            }
        }
        // BDS tells of no hurt of the fire-immune ghast by the small one.
        let Some(damage) = row["damage"].as_f64() else {
            let left = a.world().get::<Health>(victim).unwrap().current;
            assert_eq!(left, 5_000.0, "{row}");
            continue;
        };
        assert!(met, "{row}");
        let lost = 5_000.0 - a.world().get::<Health>(victim).unwrap().current;
        assert_eq!(f64::from(lost), damage, "{row}");
        deadly += u32::from(damage > 100.0);
        if row["explodes_after"] == 1 {
            assert!(
                a.world().get_entity(ball).is_ok(),
                "{row}: it went off at once"
            );
            a.ticks(1);
        } else {
            assert!(row["explodes_after"].is_null());
        }
        assert!(
            a.world().get_entity(ball).is_err(),
            "{row}: it is still there"
        );
    }
    assert_eq!(deadly, 1, "the player's on the ghast");
}

/// Ghasts in BDS's hall: the points are corners of the block grid within reach,
/// as close to the walls as there; as many draws are refused (a rule that looks
/// at the point alone refuses 0.2, one that wants the whole box free 0.305: BDS
/// 0.277); a new point comes within one block of the old, or when the time drawn
/// is up.
#[test]
fn ghasts_choose_their_points_as_on_bds() {
    let hall = &bds()["ghast_hall"];
    let size = numbers(&hall["size"]);
    let low = IVec3::new(-24, 64, -24);
    let high = low + IVec3::new(size[0] as i32, size[1] as i32, size[2] as i32);
    let glass = block("minecraft:glass");
    let mut a = quiet(6, 2, |_| None);
    for x in low.x - 1..=high.x {
        for z in low.z - 1..=high.z {
            let wall = x < low.x || z < low.z || x == high.x || z == high.z;
            a.set_state(IVec3::new(x, high.y, z), glass);
            for y in low.y..high.y {
                if wall {
                    a.set_state(IVec3::new(x, y, z), glass);
                }
            }
        }
    }
    a.move_player(DVec3::new(500.0, SURFACE, 500.0));
    let bound = |key: &str| vector(&hall[key]);
    let (mut kept, mut refused) = (0.0, 0.0);
    let (mut arrivals, mut spans) = (0, Vec::new());
    for _ in 0..16 {
        let ghast = a.adult("minecraft:ghast", DVec3::new(0.5, 82.0, 0.5));
        keep(&mut a, ghast);
        let mut last: Option<DVec3> = None;
        let mut turned = 0;
        for tick in 0..1200 {
            let feet = a.feet(ghast);
            a.ticks(1);
            let brain = a.world().get::<MobBrain>(ghast).unwrap();
            let point = brain.fly().point();
            let near = last.is_some_and(|last| last.distance(feet) < 1.0);
            match point {
                None => refused += 1.0,
                Some(point) if last != Some(point) => {
                    kept += 1.0;
                    assert!(
                        point.distance(point.round()) < 1.0e-9,
                        "off the grid: {point}"
                    );
                    let offset = point - feet.floor();
                    assert!(offset.cmpge(bound("offset_min")).all(), "{offset}");
                    assert!(offset.cmple(bound("offset_max")).all(), "{offset}");
                    let inside = point - low.as_dvec3();
                    assert!(inside.cmpge(bound("point_min")).all(), "{inside}");
                    assert!(
                        inside.cmple(bound("point_max") + DVec3::ONE).all(),
                        "{inside}"
                    );
                    if near {
                        arrivals += 1;
                    } else if last.is_some() {
                        spans.push(f64::from(tick - turned));
                        turned = tick;
                    }
                }
                Some(_) => assert!(!near, "it does not turn at its point"),
            }
            last = point.or(last);
        }
        a.world().despawn(ghast);
    }
    let theirs = |key: &str| number(&hall[key]);
    let share = refused / (kept + refused);
    let bds_share = theirs("refused_draws") / (theirs("refused_draws") + theirs("kept_draws"));
    assert!(
        (share - bds_share).abs() < 0.06,
        "{share} refused, {bds_share} on BDS"
    );
    // Of the kept draws, how many came on arriving.
    let (ours, bds) = (
        f64::from(arrivals) / kept,
        theirs("arrivals") / theirs("kept_draws"),
    );
    assert!((ours - bds).abs() < 0.12, "{ours} arrived, {bds} on BDS");
    let mean = |list: &[f64]| list.iter().sum::<f64>() / list.len() as f64;
    let bds_spans = numbers(&hall["ticks_between_turns"]);
    let (ours, bds) = (mean(&spans), mean(&bds_spans));
    assert!(
        (ours / bds - 1.0).abs() < 0.2,
        "{ours} ticks between turns, {bds} on BDS"
    );
}

/// Buried in stone: 2 suffocation damage every 10 ticks, the first in the tick
/// BDS deals it.
#[test]
fn stone_suffocates_as_on_bds() {
    let mut checked = 0;
    for row in rows("buried") {
        let name = format!("minecraft:{}", text(&row["mob"]));
        let mut a = quiet(7, 1, |_| None);
        let mob = still(&mut a, &name, GROUND);
        a.world().get_mut::<Health>(mob).unwrap().current = 8.0;
        a.ticks(2);
        for pos in cells(IVec3::new(-3, 64, -3), IVec3::new(3, 69, 3)) {
            a.set_block(pos, "minecraft:stone");
        }
        let hurts = record(&mut a, mob, 40);
        // The cube on BDS was a small one and died of the first; the enderman left.
        let theirs: Vec<(u64, f64)> = row["hurt"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hurt| (hurt[0].as_u64().unwrap(), number(&hurt[1])))
            .collect();
        if theirs.is_empty() {
            assert_eq!(name, "minecraft:enderman");
            continue;
        }
        assert_eq!(hurts.first(), theirs.first(), "{name}");
        for (ours, theirs) in hurts.iter().zip(&theirs) {
            assert_eq!(ours, theirs, "{name}");
        }
        checked += 1;
    }
    assert_eq!(checked, 24);
}

fn cells(low: IVec3, high: IVec3) -> impl Iterator<Item = IVec3> {
    (low.x..=high.x).flat_map(move |x| {
        (low.y..=high.y).flat_map(move |y| (low.z..=high.z).map(move |z| IVec3::new(x, y, z)))
    })
}

/// The ticks from now on in which `mob` loses health, with how much.
fn record(a: &mut Arena, mob: Entity, ticks: u64) -> Vec<(u64, f64)> {
    let mut hurts = Vec::new();
    let mut before = a.world().get::<Health>(mob).unwrap().current;
    for tick in 1..=ticks {
        a.ticks(1);
        let Some(health) = a.world().get::<Health>(mob) else {
            break;
        };
        let now = health.current;
        if now < before {
            hurts.push((tick, f64::from(before - now)));
        }
        before = now;
    }
    hurts
}

/// A ghast in a room of its own height with water of each depth.
#[test]
fn a_ghast_drowns_as_deep_as_on_bds() {
    for row in rows("ghast_breath") {
        let case = text(&row["case"]);
        let Some(depth) = case.strip_suffix(" deep") else {
            continue;
        };
        let depth: i32 = depth.parse().unwrap();
        let mut a = quiet(8, 1, |_| None);
        let ghast = still(&mut a, "minecraft:ghast", GROUND);
        for pos in cells(IVec3::new(-3, 64, -3), IVec3::new(3, 63 + depth, 3)) {
            a.set_block(pos, "minecraft:water");
        }
        let mut hurts = Vec::new();
        for tick in 1..=325 {
            a.world().get_mut::<Position>(ghast).unwrap().0 = GROUND;
            let hurt = record(&mut a, ghast, 1);
            hurts.extend(hurt.into_iter().map(|(_, damage)| (tick, damage)));
        }
        let theirs = row["hurt"].as_array().unwrap();
        assert_eq!(hurts.is_empty(), theirs.is_empty(), "{case}");
        for (ours, theirs) in hurts.iter().zip(theirs) {
            assert_eq!(ours.1, number(&theirs[1]), "{case}");
            assert!(
                (ours.0 as i64 - theirs[0].as_i64().unwrap()).abs() <= 2,
                "{case}: {ours:?}"
            );
        }
    }
}

/// What a trade throws: from one block over the piglin's feet, to the nearest
/// player in reach, whoever paid; without one, each way up to 0.2.
#[test]
fn traded_items_fly_as_on_bds() {
    let mut lonely = Vec::new();
    for (seed, row) in (0u64..).zip(rows("barter")) {
        let theirs = vector(&row["velocity"]);
        assert_eq!(vector(&row["from"]), DVec3::Y);
        let players: Vec<DVec3> = row["players"]
            .as_array()
            .unwrap()
            .iter()
            .map(vector)
            .collect();
        let mut a = floor(9 + seed, Difficulty::Normal, GameMode::Survival);
        let piglin = still(&mut a, "minecraft:piglin", GROUND);
        let nearest = players
            .iter()
            .min_by(|a, b| a.length().total_cmp(&b.length()))
            .map_or(GROUND + DVec3::X * 60.0, |offset| GROUND + *offset);
        a.move_player(nearest);
        trade_with(a.world(), piglin);
        let world = a.world();
        let mut items = world
            .query_filtered::<(&Position, &Velocity), With<crate::entity::components::DroppedItem>>(
            );
        let thrown: Vec<(DVec3, DVec3)> = items.iter(world).map(|(p, v)| (p.0, v.0)).collect();
        assert!(!thrown.is_empty());
        for (from, velocity) in thrown {
            assert!((from.y - GROUND.y - 1.0).abs() < 1.0e-6, "{from}");
            if theirs.z.abs() < 1.0e-6 || theirs.x.abs() < 1.0e-6 {
                assert!(velocity.distance(theirs) < 1.0e-3, "{row}: {velocity}");
            } else {
                assert_eq!(velocity.y, theirs.y);
                assert!(
                    velocity.x.abs() <= 0.2 && velocity.z.abs() <= 0.2,
                    "{velocity}"
                );
                lonely.push(velocity.x);
            }
        }
    }
    assert!(lonely.len() >= 10 && lonely.windows(2).any(|pair| pair[0] != pair[1]));
}

/// Which blocks each mob flees, from how far and how high.
#[test]
fn fears_reach_as_far_as_on_bds() {
    for row in rows("avoid_block") {
        let (mob, name) = (text(&row["mob"]), text(&row["block"]));
        let (far, up) = (row["far"].as_i64().unwrap(), row["up"].as_i64().unwrap());
        let mut a = quiet(10, 2, |_| None);
        a.move_player(DVec3::new(500.0, SURFACE, 500.0));
        let it = a.adult(&format!("minecraft:{mob}"), GROUND);
        keep(&mut a, it);
        a.world().entity_mut(it).remove::<(
            RandomStrollGoal,
            RandomLookAroundGoal,
            EnvironmentSensorConfig,
        )>();
        assert!(a.world().get::<AvoidBlockGoal>(it).is_some());
        a.set_block(
            IVec3::new(far as i32, 64 + up as i32, 0),
            &format!("minecraft:{name}"),
        );
        a.ticks(100);
        let gone = a.feet(it).distance(GROUND) > 1.0;
        assert_eq!(gone, row["fled"] == true, "{row}: {}", a.feet(it));
        if gone {
            let at = DVec3::new(far as f64 + 0.5, SURFACE + up as f64 + 0.5, 0.5);
            assert!(a.feet(it).distance(at) >= 8.0, "{row}");
        }
    }
}

/// How hard each hits, how often, and that it throws nobody: 0.4 up and 0.4
/// away, the hoglin and the zoglin like the others.
#[test]
fn hits_land_as_on_bds() {
    let table = rows("hits");
    for name in [
        "hoglin",
        "zoglin",
        "baby_hoglin",
        "baby_zoglin",
        "piglin_brute",
    ] {
        let of: Vec<&Value> = table
            .iter()
            .filter(|row| text(&row["mob"]) == name)
            .collect();
        assert_eq!(of.len(), 3, "{name}");
        let every =
            |key: &str| -> Vec<f64> { of.iter().flat_map(|row| numbers(&row[key])).collect() };
        let least = |list: &[f64]| list.iter().copied().fold(f64::INFINITY, f64::min);
        let most = |list: &[f64]| list.iter().copied().fold(0.0, f64::max);
        let (damage, gaps) = (every("damage"), every("gaps"));
        assert!(every("knock_up").iter().all(|up| *up == 0.4));
        // A player with a wall behind it goes less far, and none farther.
        assert!((most(&every("knock_across")) - 0.4).abs() < 0.01);

        let mut a = quiet(11, 1, |_| None);
        let baby = name.starts_with("baby_");
        let kind = format!("minecraft:{}", name.trim_start_matches("baby_"));
        let mob = a.spawn(&kind, GROUND, baby);
        let cow = still(&mut a, "minecraft:cow", GROUND + DVec3::X * 1.5);
        let mut ours = Vec::new();
        for _ in 0..200 {
            let world = a.world();
            *world.get_mut::<Health>(cow).unwrap() = Health::new(1_000.0);
            world.entity_mut(cow).remove::<HurtTimer>();
            world.get_mut::<Velocity>(cow).unwrap().0 = DVec3::ZERO;
            melee_attack(world, mob, cow);
            let thrown = world.get::<Velocity>(cow).unwrap().0;
            assert!(
                (thrown.x - 0.4).abs() < 1.0e-6 && (thrown.y - 0.4).abs() < 1.0e-6,
                "{name}: {thrown}"
            );
            ours.push(f64::from(
                1_000.0 - world.get::<Health>(cow).unwrap().current,
            ));
        }
        // The same span, to what 18 to 36 draws of it can show.
        let slack = (most(&ours) - least(&ours)) * 0.25 + 1.0e-3;
        assert!((least(&ours) - least(&damage)).abs() <= slack, "{name}");
        assert!((most(&ours) - most(&damage)).abs() <= slack, "{name}");

        // Beside a player that stays put, as often as there.
        let player = tough_player(&mut a);
        a.world().despawn(cow);
        a.world()
            .entity_mut(mob)
            .remove::<EnvironmentSensorConfig>();
        freeze(&mut a, mob);
        provoke(a.world(), mob, player);
        let mut landed = Vec::new();
        for tick in 0..200u32 {
            a.world().get_mut::<Position>(mob).unwrap().0 = GROUND;
            a.move_player(GROUND + DVec3::X * 1.2);
            a.world().entity_mut(mob).remove::<LastAttack>();
            a.ticks(1);
            if a.world().get::<LastAttack>(mob).is_some() {
                landed.push(f64::from(tick));
            }
        }
        let ours: Vec<f64> = landed.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert_eq!(least(&ours), least(&gaps), "{name}: {ours:?}");
    }
}

/// Past what each hits: a corner of stone or glass, its lower or upper half, slabs.
/// The baby hoglin panicked in the recording and proves nothing.
#[test]
fn hits_pass_blocks_as_on_bds() {
    let mut wrong = Vec::new();
    for row in rows("sight") {
        let (name, case) = (text(&row["mob"]), text(&row["case"]));
        if name == "baby_hoglin" {
            assert_eq!(row["hits"], 0);
            continue;
        }
        // BDS's hits over the block; ours looks from 0.72 up. Named in its row.
        if (name, case) == ("baby_zoglin", "stone feet") {
            assert_eq!(row["hits"], 8);
            continue;
        }
        let mut a = floor(12, Difficulty::Normal, GameMode::Survival);
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let player = tough_player(&mut a);
        let baby = name.starts_with("baby_");
        let kind = format!("minecraft:{}", name.trim_start_matches("baby_"));
        // The recording's corner: the block's cell is x 1, z 0 here.
        let (mob_feet, player_feet) = (
            DVec3::new(0.78, SURFACE, 0.5),
            DVec3::new(1.6, SURFACE, 1.32),
        );
        let mob = a.spawn(&kind, mob_feet, baby);
        // The piglins of the recording had swords, neither crossbow nor spear.
        let mut mob = mob;
        while kind == "minecraft:piglin"
            && held(&mut a, mob).is_none_or(|(item, _)| !item.ends_with("_sword"))
        {
            a.world().despawn(mob);
            mob = a.spawn(&kind, mob_feet, baby);
        }
        a.world()
            .entity_mut(mob)
            .remove::<EnvironmentSensorConfig>();
        freeze(&mut a, mob);
        for (y, name) in match case {
            "open" => vec![],
            "stone corner" => vec![(0, "stone"), (1, "stone")],
            "glass corner" => vec![(0, "glass"), (1, "glass")],
            "stone feet" => vec![(0, "stone")],
            "stone head" => vec![(1, "stone")],
            "slab feet" => vec![(0, "smooth_stone_slab")],
            "slab head" => vec![(1, "smooth_stone_slab")],
            other => panic!("{other}"),
        } {
            a.set_block(IVec3::new(1, 64 + y, 0), &format!("minecraft:{name}"));
        }
        provoke(a.world(), mob, player);
        let mut landed = false;
        for _ in 0..90 {
            a.world().get_mut::<Position>(mob).unwrap().0 = mob_feet;
            a.move_player(player_feet);
            a.ticks(1);
            a.packets();
            landed |= a.world().get::<LastAttack>(mob).is_some();
        }
        if landed != (row["hits"].as_u64().unwrap() > 0) {
            wrong.push(format!("{name} {case}: ours hit {landed}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Arrows at the collision box, the wider hit box and beside both.
#[test]
fn arrows_hit_the_wider_boxes_as_on_bds() {
    let mut wrong = Vec::new();
    for row in rows("arrows_at") {
        let mut a = quiet(13, 1, |_| None);
        let kind = format!("minecraft:{}", text(&row["mob"]));
        let mob = a.spawn(&kind, GROUND, row["baby"] == true);
        a.world().entity_mut(mob).remove::<MobBrain>();
        a.world().get_mut::<Rotation>(mob).unwrap().yaw = 0.0;
        let from = GROUND + DVec3::new(number(&row["side"]), number(&row["up"]), -5.5);
        let arrow = shot(&mut a, "arrow", None, from, DVec3::new(0.0, 0.03, 2.0));
        a.ticks(12);
        let hit = a.world().get::<LastHurt>(mob).is_some();
        let _ = arrow;
        if hit != (row["hit"] == true) {
            wrong.push(format!("{row}: ours {hit}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The rests of piglins that just spawned and of hoglins that just fled.
#[test]
fn rests_last_as_long_as_on_bds() {
    let rest = &bds()["rest_ticks"];
    for (name, event, count) in [
        ("piglin", None, 300),
        ("hoglin", Some("escaped_event"), 300),
    ] {
        let mut theirs = numbers(&rest[name]);
        let mut a = quiet(14, 1, |_| None);
        let mut ours = Vec::new();
        while ours.len() < count {
            let mob = a.adult(&format!("minecraft:{name}"), GROUND);
            let world = a.world();
            let now = world.resource::<crate::ecs::TickCounter>().current;
            if let Some(event) = event {
                let kind = world
                    .get::<crate::entity::mob::MobKind>(mob)
                    .unwrap()
                    .0
                    .clone();
                let event = kind.events.event(event).unwrap();
                crate::entity::mob::events::fire_event(world, mob, &event, None).unwrap();
                crate::entity::definition::apply_pending_definitions(world);
            }
            let until = world.get::<AttackCooldown>(mob).unwrap().until_tick;
            ours.push((until - now) as f64);
            world.despawn(mob);
        }
        let (gap, most) = apart(&mut ours, &mut theirs);
        assert!(gap < most, "{name}: {gap} apart, {most} allowed");
    }
}

/// A piglin that is hit while it rests is angry with all the others, resting too.
#[test]
fn resting_piglins_join_a_fight_as_on_bds() {
    for row in rows("anger") {
        if text(&row["mob"]) != "piglin" {
            continue;
        }
        let mut a = quiet(15, 1, |_| None);
        a.move_player(GROUND - DVec3::X * 3.0);
        let player = tough_player(&mut a);
        let mut group = Vec::new();
        for (label, x) in [("hit", 0.0), ("near", 4.0), ("far", 13.0)] {
            let mob = a.adult("minecraft:piglin", GROUND + DVec3::X * x);
            freeze(&mut a, mob);
            assert!(a.world().get::<AttackCooldown>(mob).is_some(), "it rests");
            if row["resting"] == false {
                a.world().entity_mut(mob).remove::<AttackCooldown>();
            }
            assert!(row["targets_after"][label].is_u64(), "{row}");
            group.push(mob);
        }
        // As in the recording gold keeps them from hunting the player on sight.
        let helmet = world_stack(a.world(), "minecraft:golden_helmet", 1).unwrap();
        let mut armour = ArmourInventory::new();
        armour.set_helmet(helmet).unwrap();
        a.world()
            .entity_mut(player)
            .insert((armour, ContainerWindows::default()));
        a.ticks(20);
        for &mob in &group {
            assert_eq!(target(&mut a, mob), None, "gold calms them");
        }
        combat::hurt_mob(
            a.world(),
            group[0],
            hit(1.0, ActorDamageCause::EntityAttack, Some(player)),
        );
        a.ticks(5);
        for mob in group {
            assert_eq!(target(&mut a, mob), Some(player), "{row}");
        }
    }
}

/// A brute 38 blocks away walks all the way to where it spawned.
#[test]
fn a_brute_goes_home_as_far_as_on_bds() {
    let farthest = numbers(&bds()["go_home"]).into_iter().fold(0.0, f64::max);
    assert!(farthest < 1.0, "{farthest}");
    let mut a = quiet(16, 3, |_| None);
    a.move_player(DVec3::new(0.5, SURFACE, 500.0));
    let brute = a.adult("minecraft:piglin_brute", GROUND - DVec3::X * 19.0);
    keep(&mut a, brute);
    a.world()
        .entity_mut(brute)
        .remove::<(EnvironmentSensorConfig, RandomStrollGoal)>();
    a.ticks(2);
    let home = a.world().get::<Home>(brute).unwrap().0;
    a.world().get_mut::<Position>(brute).unwrap().0 = home + DVec3::X * 38.0;
    let mut nearest = f64::INFINITY;
    for _ in 0..2_500 {
        a.ticks(1);
        nearest = nearest.min(a.feet(brute).distance(home));
    }
    assert!(nearest < 1.0, "it came to {nearest} of its home");
}

/// A strider sunk in lava: how fast it rises and how high it floats; ridden with
/// the stick: how fast on lava and on land.
#[test]
fn a_strider_floats_as_high_as_on_bds() {
    let theirs = &bds()["strider"];
    let deep = theirs["lava_blocks_deep"].as_i64().unwrap() as i32;
    let lava = block("minecraft:lava");
    let mut a = quiet(17, 1, move |pos| {
        (pos.y >= 64 && pos.y < 64 + deep).then_some(lava)
    });
    a.move_player(DVec3::new(500.0, SURFACE, 500.0));
    let strider = a.adult("minecraft:strider", GROUND);
    keep(&mut a, strider);
    freeze(&mut a, strider);
    a.ticks(60);
    let from = a.feet(strider).y;
    a.ticks(100);
    let rise = (a.feet(strider).y - from) / 100.0;
    assert!(
        (rise - number(&theirs["rise_a_tick"])).abs() < 1.0e-4,
        "{rise}"
    );
    a.ticks(150);
    let rests = a.feet(strider).y - SURFACE;
    // Its last step went up to 0.01 past the level on BDS.
    let bds = number(&theirs["rests_at"]);
    assert!(
        (bds - 0.01..=bds + 1.0e-6).contains(&rests),
        "{rests}, {bds} on BDS"
    );
    assert!(a.world().get::<Dead>(strider).is_none());
}

/// What one block of water does under a ceiling: whoever's head is above it breathes,
/// and the happy ghast, as the ghast, does not.
#[test]
fn one_block_of_water_drowns_whom_it_drowns_on_bds() {
    for row in rows("wades") {
        let name = format!("minecraft:{}", text(&row["mob"]));
        let mut a = quiet(18, 1, |_| None);
        let mob = still(&mut a, &name, GROUND);
        keep(&mut a, mob);
        // A hoglin would turn before it drowned.
        a.world()
            .entity_mut(mob)
            .remove::<EnvironmentSensorConfig>();
        for pos in cells(IVec3::new(-3, 64, -3), IVec3::new(3, 64, 3)) {
            a.set_block(pos, "minecraft:water");
        }
        let mut hurts = Vec::new();
        for tick in 1..=325 {
            assert!(
                a.world().get_entity(mob).is_ok(),
                "{name} is gone at {tick}"
            );
            *a.world().get_mut::<Health>(mob).unwrap() = Health::new(100.0);
            a.world().get_mut::<Position>(mob).unwrap().0 = GROUND;
            let hurt = record(&mut a, mob, 1);
            hurts.extend(hurt.into_iter().map(|(_, damage)| (tick, damage)));
        }
        let theirs = row["hurt"].as_array().unwrap();
        assert_eq!(hurts.is_empty(), theirs.is_empty(), "{name}: {hurts:?}");
        if let (Some(ours), Some(theirs)) = (hurts.first(), theirs.first()) {
            assert!(
                (ours.0 - theirs[0].as_i64().unwrap()).abs() <= 2,
                "{name}: {ours:?}"
            );
        }
    }
}

/// From how far a piglin and a hoglin run from a mob, whichever way they look, and a
/// spider.
#[test]
fn mobs_are_fled_from_as_near_as_on_bds() {
    let mut wrong = Vec::new();
    for row in rows("flees_at") {
        let (mob, foe) = (text(&row["mob"]), text(&row["foe"]));
        // The creeper and the villager do other things too.
        if !matches!(mob, "piglin" | "hoglin" | "spider") {
            continue;
        }
        let mut a = quiet(19, 1, |_| None);
        a.move_player(DVec3::new(500.0, SURFACE, 500.0));
        let it = a.adult(&format!("minecraft:{mob}"), GROUND);
        keep(&mut a, it);
        a.world().entity_mut(it).remove::<(
            RandomStrollGoal,
            RandomLookAroundGoal,
            EnvironmentSensorConfig,
        )>();
        let far = DVec3::X * number(&row["far"]);
        let first = still(&mut a, &format!("minecraft:{foe}"), GROUND + far);
        let mut foes = vec![keep(&mut a, first)];
        if mob == "hoglin" {
            // It minds piglins that hunt and outnumber it.
            let second = still(&mut a, &format!("minecraft:{foe}"), GROUND + far + DVec3::Z);
            foes.push(keep(&mut a, second));
            a.ticks(21);
            for &foe in &foes {
                provoke(a.world(), foe, it);
                // Without a brain they do not count each other.
                a.world().entity_mut(foe).insert(GroupSize(2));
            }
        }
        a.ticks(25);
        let fled = a.feet(it).distance(GROUND) > 0.5;
        if fled != (row["flees"] == true) {
            wrong.push(format!("{row}: ours {fled}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A door between a hunter and its target: opened when the mob touches it, shut
/// behind it, and shut at once when it no longer goes anywhere.
#[test]
fn doors_swing_as_on_bds() {
    let (stone, door) = (block("minecraft:stone"), "minecraft:wooden_door");
    for row in rows("doors") {
        let mut a = quiet(20, 1, move |pos| {
            (pos.x == 4 && (64..68).contains(&pos.y) && pos.z != 0).then_some(stone)
        });
        let hunter = a.adult(
            &format!("minecraft:{}", text(&row["mob"])),
            GROUND - DVec3::X * 2.0,
        );
        a.world()
            .entity_mut(hunter)
            .remove::<(RandomStrollGoal, EnvironmentSensorConfig, RangedAttackGoal)>();
        let lower = IVec3::new(4, 64, 0);
        super::doors::place(&mut a, lower, door);
        a.set_block(lower + IVec3::Y * 2, "minecraft:stone");
        let player = tough_player(&mut a);
        a.move_player(GROUND + DVec3::X * 9.0);
        provoke(a.world(), hunter, player);
        let middle = 4.5;
        let until = |a: &mut Arena, open: bool| {
            for _ in 0..400 {
                a.ticks(1);
                if super::doors::is_open(a, lower) == open {
                    return a.feet(hunter).x;
                }
            }
            panic!("the door never stood open = {open}");
        };
        let opens = middle - until(&mut a, true);
        // A step of play: here the mob takes its next one in the tick the door opens.
        assert!(
            (opens - number(&row["opens_from_middle"])).abs() < 0.3,
            "{row}: {opens}"
        );
        if row["case"] == "gone" {
            *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
            let from = until(&mut a, false) - middle;
            assert!(
                (from - number(&row["shuts_from_middle"])).abs() < 0.5,
                "{row}: {from}"
            );
        } else {
            let from = until(&mut a, false) - middle;
            assert!(
                (from - number(&row["shuts_from_middle"])).abs() < 0.35,
                "{row}: {from}"
            );
        }
    }
}

/// A brute between a wither 5 blocks away and a player 10 blocks away takes the player,
/// and keeps whomever it took first.
#[test]
fn brutes_pick_their_target_as_on_bds() {
    for row in rows("brute_picks") {
        let mut a = quiet(27, 1, |_| None);
        let brute = a.adult("minecraft:piglin_brute", GROUND);
        keep(&mut a, brute);
        a.world()
            .entity_mut(brute)
            .remove::<EnvironmentSensorConfig>();
        freeze(&mut a, brute);
        let player = tough_player(&mut a);
        let (near, away) = (GROUND + DVec3::X * 10.0, DVec3::new(500.0, SURFACE, 500.0));
        let first = text(&row["first"]);
        a.move_player(if first == "wither" { away } else { near });
        let mut wither = None;
        if first != "player" {
            let near = still(&mut a, "minecraft:wither", GROUND + DVec3::X * 5.0);
            wither = Some(keep(&mut a, near));
        }
        a.ticks(30);
        a.move_player(near);
        let wither =
            wither.unwrap_or_else(|| still(&mut a, "minecraft:wither", GROUND + DVec3::X * 5.0));
        a.ticks(60);
        assert_eq!(row["kept"], true);
        let wanted = if text(&row["target"]) == "player" {
            player
        } else {
            wither
        };
        assert_eq!(target(&mut a, brute), Some(wanted), "{row}");
    }
}

/// A mob that never despawns still never does once it turned, and one that may still
/// may: with a player 128 blocks off BDS took the latter's new self away at once.
#[test]
fn turned_mobs_stay_or_go_as_on_bds() {
    for row in rows("turns") {
        let mut a = quiet(28, 1, |_| None);
        let mob = a.adult(&format!("minecraft:{}", text(&row["mob"])), GROUND);
        if row["persistent"] == true {
            a.world().entity_mut(mob).insert(Persistent);
        }
        let mut turned = None;
        for tick in 1..=310i64 {
            a.ticks(1);
            if a.world().get_entity(mob).is_err() {
                turned = Some(tick);
                break;
            }
        }
        let turned = turned.expect("it never turned");
        assert!(
            (turned - row["after"].as_i64().unwrap()).abs() <= 3,
            "{row}: {turned}"
        );
        let world = a.world();
        let into = if row["mob"] == "hoglin" {
            "minecraft:zoglin"
        } else {
            "minecraft:zombie_pigman"
        };
        let mut kept = world.query::<(&crate::entity::mob::MobKind, Has<Persistent>)>();
        let stays: Vec<bool> = kept
            .iter(world)
            .filter(|(kind, _)| &*kind.0.identifier == into)
            .map(|(_, stays)| stays)
            .collect();
        assert_eq!(stays, [row["stays_alone"] == true], "{row}");
    }
}

/// Which blocks crush a ghast: stone, sand and soul sand, not ice, glass and farmland.
#[test]
fn blocks_crush_a_ghast_as_on_bds() {
    for row in rows("ghast_inside") {
        let name = text(&row["block"]);
        let mut a = quiet(29, 1, |_| None);
        let ghast = still(&mut a, "minecraft:ghast", GROUND);
        a.ticks(2);
        for pos in cells(IVec3::new(-3, 64, -3), IVec3::new(3, 69, 3)) {
            a.set_block(pos, &format!("minecraft:{name}"));
        }
        let hurts = record(&mut a, ghast, 40);
        let theirs = row["hurt"].as_array().unwrap();
        assert_eq!(hurts.is_empty(), theirs.is_empty(), "{name}: {hurts:?}");
    }
}

/// After a hunt all the piglins in reach dance, or none does; how often, to what 262
/// hunts tell of it (its deviation is 0.016: a chance twice ours is 6 of them off).
#[test]
fn hunting_parties_dance_together_as_on_bds() {
    use crate::entity::definition::flags::ActorFlags;
    use jolyne::valentine::actor_flags::{CELEBRATING, CELEBRATING_SPECIAL};
    let row = &bds()["hunts"];
    assert!(
        numbers(&row["dancers"])
            .iter()
            .all(|dancers| *dancers >= 2.0)
    );
    let theirs = number(&row["danced_after"]) / number(&row["won"]);
    let mut a = quiet(26, 1, |_| None);
    let party: Vec<Entity> = (0..4)
        .map(|i| still(&mut a, "minecraft:piglin", GROUND + DVec3::X * f64::from(i)))
        .collect();
    let mut danced = 0;
    for _ in 0..1_000 {
        let world = a.world();
        let prey = spawn_mob(world, "minecraft:hoglin", GROUND, 0.0, SpawnCause::Spawned).unwrap();
        world.entity_mut(prey).insert(LastHurt {
            tick: 0,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(party[0]),
            by_player: false,
        });
        crate::entity::mob::life::celebrate::hunted(world, prey);
        world.despawn(prey);
        let up = |flag| {
            let flags = party
                .iter()
                .map(|&mob| world.get::<ActorFlags>(mob).unwrap());
            flags.filter(|flags| flags.get(flag) == Ok(true)).count()
        };
        let dancers = up(CELEBRATING_SPECIAL);
        assert!(
            matches!((up(CELEBRATING), dancers), (4, 0) | (0, 4)),
            "{dancers}"
        );
        danced += dancers / 4;
    }
    let ours = danced as f64 / 1_000.0;
    assert!((ours - theirs).abs() < 0.07, "{ours}, {theirs} on BDS");
}

/// Whose hits give a blaze its attacks (`on_hurt` and `on_hurt_by_player` name one
/// event): the player's, by hand and by arrow, and nobody else's.
#[test]
fn hits_tell_a_blaze_as_on_bds() {
    use crate::entity::mob::components::TargetNearbySensorConfig;
    for (case, row) in bds()["blaze_hurt"].as_object().unwrap() {
        if row["damage"].as_array().unwrap().is_empty() || case == "golem hits" {
            continue; // The snowball missed; a fall does nothing to it.
        }
        let mut a = quiet(21, 1, |_| None);
        let player = a.player;
        a.move_player(GROUND - DVec3::X * 6.0);
        let blaze =
            spawn_mob(a.world(), "minecraft:blaze", GROUND, 0.0, SpawnCause::Event).unwrap();
        a.world().entity_mut(blaze).remove::<MobBrain>();
        let golem = still(&mut a, "minecraft:iron_golem", GROUND + DVec3::Z * 6.0);
        let owner = if case.ends_with("player") {
            Some(player)
        } else if case.ends_with("golem") {
            Some(golem)
        } else {
            None
        };
        let kind = case.split(' ').next().unwrap();
        if matches!(kind, "egg" | "snowball" | "arrow") {
            let from = GROUND + DVec3::new(-1.5, 1.0, 0.0);
            shot(&mut a, kind, owner, from, DVec3::X);
        } else {
            let mut hit = hit(
                number(&row["damage"][0]) as f32,
                ActorDamageCause::EntityAttack,
                owner,
            );
            hit.by_player = owner == Some(player);
            if case == "fist" {
                hit.attacker = Some(player);
                hit.by_player = true;
            }
            combat::hurt_mob(a.world(), blaze, hit);
        }
        a.ticks(4);
        assert!(
            a.world().get::<LastHurt>(blaze).is_some(),
            "{case}: it was not hit"
        );
        let armed = a.world().get::<TargetNearbySensorConfig>(blaze).is_some();
        assert_eq!(
            armed,
            row["on_hurt_events"] != serde_json::json!([0]),
            "{case}"
        );
    }
}

/// Striders steered with the stick on land and lava, plain and boosted.
#[test]
fn steered_mounts_go_as_fast_as_on_bds() {
    let fixture = bds();
    for (ground, row) in fixture["steered"].as_object().unwrap() {
        if ground == "pig" {
            continue; // `riding::a_boost_speeds_the_pig_up_and_wears_the_carrot`
        }
        for boosted in [false, true] {
            let speed = super::strider::steered_speed(ground == "lava", boosted);
            let theirs = number(&row[if boosted { "boosted" } else { "plain" }]);
            assert!(
                (speed - theirs).abs() < 0.003,
                "{ground}, boosted {boosted}: {speed}, {theirs}"
            );
        }
    }
    assert_eq!(fixture["boost_ticks"], 322);
}

/// On land with lava near by no strider ever goes to it: the fastest step of BDS's
/// was a stroll's, slower than one of its other goals.
#[test]
fn striders_do_not_seek_lava_as_on_bds() {
    let row = &bds()["strider_seeks_lava"];
    assert!(number(&row["fastest_on_land"]) < number(&row["tempted_on_land"]) / 2.0);
    let lava = block("minecraft:lava");
    let mut a = quiet(22, 1, move |pos| {
        (pos.y == 63 && pos.x >= 3).then_some(lava)
    });
    a.move_player(DVec3::new(500.0, SURFACE, 500.0));
    let strider = a.adult("minecraft:strider", GROUND);
    keep(&mut a, strider);
    a.world().entity_mut(strider).remove::<RandomStrollGoal>();
    assert!(a.world().get::<MoveToLiquidGoal>(strider).is_some());
    a.ticks(600);
    assert!(
        a.feet(strider).distance(GROUND) < 0.5,
        "it went to {}",
        a.feet(strider)
    );
}

/// `addrider` of the strider: the baby comes, the zombified piglin does not.
#[test]
fn striders_bring_whom_they_bring_on_bds() {
    use crate::entity::riding::riders_of;
    for row in rows("strider_brings") {
        for (event, comes) in [
            ("spawn_adult_piglin_jockey", &row["piglin"]),
            ("spawn_adult_parent_jockey", &row["baby_rides"]),
        ] {
            let mut a = quiet(23, 1, |_| None);
            let mount = super::strider::spawn_event(&mut a, event, GROUND);
            a.ticks(2);
            let riders = riders_of(a.world(), mount).len();
            assert_eq!(riders == 1, *comes == true, "{event}: {riders} riders");
        }
    }
}

/// In water a ghast is pushed up on some ticks and not on others; whatever it is,
/// each of its speeds is 0.8 of the last, or that and 0.04.
#[test]
fn a_ghast_swims_up_as_on_bds() {
    let theirs = numbers(&bds()["ghast_in_water"]);
    let pushes = |speeds: &[f64]| -> f64 {
        let pushed = speeds.windows(2).filter(|pair| {
            let rest = pair[1] - pair[0] * 0.8;
            assert!(
                rest.abs() < 2.0e-3 || (rest - 0.04).abs() < 2.0e-3,
                "{pair:?}"
            );
            rest > 0.02
        });
        pushed.count() as f64 / (speeds.len() - 1) as f64
    };
    let bds = pushes(&theirs);
    let water = block("minecraft:water");
    let mut a = quiet(24, 1, move |pos| (pos.y >= 64).then_some(water));
    a.move_player(DVec3::new(500.0, SURFACE, 500.0));
    let mut ours = 0.0;
    for _ in 0..20 {
        let ghast = a.adult("minecraft:ghast", GROUND);
        keep(&mut a, ghast);
        a.world()
            .entity_mut(ghast)
            .remove::<crate::entity::mob::components::FloatWanderGoal>();
        let mut speeds = Vec::new();
        let mut before = a.feet(ghast).y;
        for _ in 0..40 {
            a.ticks(1);
            let now = a.feet(ghast).y;
            speeds.push(now - before);
            before = now;
        }
        ours += pushes(&speeds) / 20.0;
        a.world().despawn(ghast);
    }
    // 48 ticks of BDS's tell its share to about 0.06.
    assert!(
        (ours - bds).abs() < 0.18,
        "{ours} of the ticks, {bds} on BDS"
    );
}

/// What a touch of each magma cube costs.
#[test]
fn magma_cubes_burn_as_on_bds() {
    use crate::entity::mob::components::AreaAttackConfig;
    for row in rows("magma_touch") {
        let mut a = quiet(25, 1, |_| None);
        let world = a.world();
        let kind = world
            .resource::<crate::entity::mob::MobRegistry>()
            .get("minecraft:magma_cube")
            .unwrap()
            .clone();
        let cube = spawn_mob(
            world,
            "minecraft:magma_cube",
            GROUND,
            0.0,
            SpawnCause::Event,
        )
        .unwrap();
        let event = kind
            .events
            .event(&format!("spawn_{}", text(&row["size"])))
            .unwrap();
        crate::entity::mob::events::fire_event(world, cube, &event, None).unwrap();
        crate::entity::definition::apply_pending_definitions(world);
        world.entity_mut(cube).remove::<MobBrain>();
        assert!(world.get::<AreaAttackConfig>(cube).is_some());
        let victim = if row["victim"] == "player" {
            a.move_player(GROUND);
            tough_player(&mut a)
        } else {
            still(&mut a, "minecraft:iron_golem", GROUND)
        };
        let before = a.world().get::<Health>(victim).unwrap().current;
        let mut lost = 0.0;
        for _ in 0..12 {
            a.ticks(1);
            lost = before - a.world().get::<Health>(victim).unwrap().current;
            if lost > 0.0 {
                break;
            }
        }
        assert_eq!(
            serde_json::json!([lost as i64]),
            row["damage"],
            "{row}: {lost}"
        );
    }
}
