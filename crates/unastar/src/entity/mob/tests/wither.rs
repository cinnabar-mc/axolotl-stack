//! A whole wither against the recording of BDS 1.26.71 (`tools/bds-sweep/wither_table.py`):
//! its growth, how quick it shoots after which hurts, the volleys, the fall at half its
//! health and the dashes after it. The flights and their pauses are compared in
//! `mob::ai::wither::tests`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block};
use crate::entity::components::{GameMode, Health, Position, Rotation, Velocity};
use crate::entity::mob::boss::wither::{Growing, dash};
use crate::entity::mob::combat::hit::HurtTimer;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::*;
use crate::entity::projectile::reflect::struck_by_player;
use crate::entity::systems::BlockSource;
use crate::server::game::explosion::ExplosionRandom;
use crate::world::rules::{Difficulty, GameRules};

const WITHER: &str = "minecraft:wither";
const BLACK: &str = "minecraft:wither_skull";
const BLUE: &str = "minecraft:wither_skull_dangerous";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

#[derive(Deserialize)]
struct Recorded {
    /// The health in every tick of the growth.
    growth: BTreeMap<String, Vec<f32>>,
    volleys: Vec<Fight>,
    /// By the gap between skulls: "ticks to the dash, ticks of it, ticks to the next
    /// volley", and how often.
    dash_pauses: BTreeMap<String, BTreeMap<String, u32>>,
    stays: BTreeMap<String, BTreeMap<String, u32>>,
    dashes: Vec<Dash>,
}

#[derive(Deserialize)]
struct Dash {
    /// From the target's feet, which stood on a whole block.
    path: Vec<[f64; 3]>,
}

#[derive(Deserialize)]
struct Fight {
    difficulty: String,
    most: f32,
    /// When it was hurt, and what that left it.
    hurts: Vec<(u32, f32)>,
    half: Option<u32>,
    /// The first skull, the ticks between two, the blue one.
    volleys: Vec<(u32, u32, u32)>,
    strays: Vec<u32>,
}

fn recorded() -> Recorded {
    serde_json::from_str(include_str!("../testdata/bds-1.26.71-wither.json")).unwrap()
}

fn difficulty(name: &str) -> Difficulty {
    match name {
        "easy" => Difficulty::Easy,
        "normal" => Difficulty::Normal,
        "hard" => Difficulty::Hard,
        other => panic!("{other}"),
    }
}

/// An arena whose survival player lives through the fight and stays where it is.
fn arena(seed: u64, difficulty: Difficulty) -> Arena {
    let mut a = arena_of(seed, difficulty, GameMode::Survival, 4, |_| None);
    let player = a.player;
    let world = a.world();
    let mut rules = world.resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.mob_griefing = false;
    world.insert_resource(ExplosionRandom::seeded(seed));
    world.entity_mut(player).insert(Health::new(1_000_000.0));
    a.move_player(GROUND);
    a
}

/// A wither 12 blocks from the player in the first tick of its growth.
fn wither(a: &mut Arena) -> Entity {
    a.adult(WITHER, GROUND + DVec3::X * 12.0)
}

fn hurt(a: &mut Arena, wither: Entity, damage: f32) -> f32 {
    let hit = combat::Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    combat::hurt_mob(a.world(), wither, hit)
}

fn health(a: &mut Arena, mob: Entity) -> f32 {
    a.world().get::<Health>(mob).unwrap().current
}

fn of_kind(a: &mut Arena, identifier: &str) -> Vec<Entity> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == identifier)
        .map(|(entity, _)| entity)
        .collect()
}

/// The skulls that came in each tick since the last call: whether each is a blue one.
#[derive(Default)]
struct Watch {
    seen: HashSet<Entity>,
}

impl Watch {
    fn new_ones(&mut self, a: &mut Arena) -> Vec<bool> {
        let mut found = Vec::new();
        for (kind, blue) in [(BLACK, false), (BLUE, true)] {
            for skull in of_kind(a, kind) {
                if self.seen.insert(skull) {
                    found.push(blue);
                }
            }
        }
        found
    }
}

/// `health`: tick by tick, on every difficulty.
#[test]
fn a_wither_grows_as_on_bds() {
    let growth = recorded().growth;
    assert_eq!(growth.len(), 3);
    for (name, wanted) in growth {
        let mut a = arena(1, difficulty(&name));
        let wither = wither(&mut a);
        assert_eq!(health(&mut a, wither), wanted[0]);
        // It does not grow in the tick it comes in.
        let mut late = 0;
        while health(&mut a, wither) == wanted[0] {
            a.ticks(1);
            late += 1;
            assert!(late < 4, "{name}");
        }
        for (tick, wanted) in wanted.iter().enumerate().skip(1) {
            assert_eq!(health(&mut a, wither), *wanted, "{name}, tick {tick}");
            a.ticks(1);
        }
        let full = *wanted.last().unwrap();
        for _ in wanted.len()..210 {
            a.ticks(1);
        }
        assert!(a.world().get::<Growing>(wither).is_none(), "{name}");
        // Nor does it regain anything later.
        assert!(hurt(&mut a, wither, 20.0) > 0.0);
        let left = health(&mut a, wither);
        assert!((full - left - 19.36).abs() < 1e-3, "{name}: {left}");
        a.world()
            .entity_mut(wither)
            .remove::<crate::entity::mob::ai::MobBrain>();
        a.ticks(200);
        assert_eq!(health(&mut a, wither), left, "{name}");
    }
}

/// `behavior.wither_random_attack_pos_goal`: hurt as the recorded withers were, ours
/// shoots as quick as each of them did in the end: 20 ticks between two skulls, 10 and 5
/// after its hurts on normal and hard, on easy always 20.
#[test]
fn hurts_quicken_the_skulls_as_on_bds() {
    let fights = recorded().volleys;
    let mut met = HashSet::new();
    let mut done = HashSet::new();
    for (index, fight) in fights.iter().enumerate() {
        let Some((_, gap, _)) = fight.volleys.last() else {
            continue;
        };
        // Several were hurt alike.
        let last = fight.hurts.last().map_or(0, |hurt| hurt.1.round() as i32);
        if !done.insert((fight.difficulty.clone(), last)) {
            continue;
        }
        let mut a = arena(100 + index as u64, difficulty(&fight.difficulty));
        let mob = wither(&mut a);
        a.world().entity_mut(mob).remove::<Growing>();
        let mut before = fight.most;
        for (_, left) in &fight.hurts {
            // The first of two values a hurt left was read before it.
            let mut now = a.world().get_mut::<Health>(mob).unwrap();
            now.current = before;
            let step = before - left;
            if step > 0.0 {
                let mut lost = step;
                // What its armour takes off again.
                for _ in 0..40 {
                    let taken = unastar_data::armour::damage_after_armour(lost, 4.0, 0.0);
                    lost += step - taken;
                }
                hurt(&mut a, mob, lost);
            }
            before = *left;
            // As if the ten ticks to the next one were over.
            a.world().entity_mut(mob).remove::<HurtTimer>();
        }
        let state = a
            .world()
            .get::<crate::entity::mob::boss::wither::Wither>(mob)
            .unwrap();
        assert_eq!(
            state.gap,
            *gap,
            "{} {:?}",
            fight.difficulty,
            fight.hurts.last()
        );
        assert_eq!(
            state.armoured,
            fight.half.is_some(),
            "{:?}",
            fight.hurts.last()
        );
        met.insert((fight.difficulty.clone(), fight.half.is_some(), *gap));
        // On easy no head strays.
        assert!(fight.difficulty != "easy" || fight.strays.is_empty());
    }
    // Each rhythm before and after half its health on normal and hard, one on easy.
    assert_eq!(met.len(), 14, "{met:?}");
}

/// The skulls of a wither, with the ticks they came in.
fn fight(a: &mut Arena, mob: Entity, ticks: u32) -> (Vec<(u32, bool)>, Vec<DVec3>) {
    let (mut watch, mut skulls, mut path) = (Watch::default(), Vec::new(), Vec::new());
    watch.new_ones(a);
    for tick in 0..ticks {
        a.ticks(1);
        a.move_player(GROUND);
        skulls.extend(watch.new_ones(a).into_iter().map(|blue| (tick, blue)));
        path.push(a.feet(mob));
    }
    (skulls, path)
}

/// Its whole volleys: the first skull, the ticks between two, the blue one.
fn volleys(skulls: &[(u32, bool)]) -> Vec<(u32, u32, u32)> {
    let black: Vec<u32> = skulls.iter().filter(|s| !s.1).map(|s| s.0).collect();
    black
        .chunks_exact(3)
        .map(|three| {
            let gap = three[1] - three[0];
            assert_eq!(three[2] - three[1], gap, "{black:?}");
            let last = three[2] + gap;
            assert!(
                skulls.contains(&(last, true)) || last > skulls.last().unwrap().0,
                "no blue skull at {last}: {skulls:?}"
            );
            (three[0], gap, last)
        })
        .collect()
}

/// Until half its health a wither shoots volleys of three black skulls and a blue one,
/// and flies on between them, no nearer in time than BDS's did and no later.
#[test]
fn a_wither_shoots_volleys_from_place_to_place() {
    let mut a = arena(5, Difficulty::Easy);
    let mob = wither(&mut a);
    a.ticks(201);
    let (skulls, path) = fight(&mut a, mob, 1_600);
    let volleys = volleys(&skulls);
    assert!((9..=12).contains(&volleys.len()), "{volleys:?}");
    for pair in volleys.windows(2) {
        let (last, next) = (pair[0].2 as usize, pair[1].0 as usize);
        assert_eq!(pair[1].1, 20);
        assert!([80, 100, 120, 140].contains(&(next - last)), "{volleys:?}");
        // It stays for two seconds, then goes, and is over its target all along.
        let aside = |from: usize, to: usize| (path[to] - path[from]).with_y(0.0).length();
        assert!(aside(last + 30, last + 39) < 0.2);
        let farthest = (last + 40..next)
            .map(|t| aside(last + 39, t))
            .fold(0.0, f64::max);
        assert!(farthest > 0.5, "{farthest}");
        for at in &path[last..next] {
            assert!((6.3..9.0).contains(&(at.y - SURFACE)), "{at}");
        }
    }
}

/// Past half its health: it falls, bursts, its three guards come, it lies there, and
/// after every second volley it dashes, in the ticks BDS's did.
#[test]
fn a_wither_past_half_its_health_dashes_as_on_bds() {
    let recorded = recorded();
    // All of BDS's did the same.
    let dash = &recorded.dash_pauses["20"];
    assert_eq!(dash.keys().collect::<Vec<_>>(), ["99 9 140"]);
    assert_eq!(recorded.stays["20"].keys().collect::<Vec<_>>(), ["60"]);

    for (level, guards) in [(Difficulty::Easy, 0), (Difficulty::Hard, 3)] {
        let mut a = arena(6, level);
        let mob = wither(&mut a);
        a.ticks(230);
        let half = a.world().get::<Health>(mob).unwrap().max / 2.0;
        a.world().get_mut::<Health>(mob).unwrap().current = half + 10.0;
        hurt(&mut a, mob, 40.0);
        let mut fell = 0;
        while a.feet(mob).y > SURFACE + 0.01 {
            a.ticks(1);
            a.move_player(GROUND);
            fell += 1;
            assert!(fell < 8, "it falls");
        }
        a.ticks(2);
        assert_eq!(of_kind(&mut a, "minecraft:wither_skeleton").len(), guards);
        let (skulls, path) = fight(&mut a, mob, 1_100);
        for lying in &path[..70] {
            assert!((lying.y - SURFACE).abs() < 1e-6, "{lying}");
        }
        assert!(path[95].y > SURFACE + 0.5, "it rises");
        let volleys = {
            // Strays may come between.
            let black: Vec<_> = skulls.iter().filter(|s| !s.1).copied().collect();
            let firsts: Vec<u32> = black
                .iter()
                .enumerate()
                .filter(|(i, s)| *i == 0 || s.0 - black[i - 1].0 > 40)
                .map(|(_, s)| s.0)
                .collect();
            firsts
        };
        // From the first skull of a volley to that of the next: 60 ticks of it, then 140
        // with a dash or 60 without.
        let steps: Vec<u32> = volleys.windows(2).skip(1).map(|w| w[1] - w[0]).collect();
        assert!(steps.len() >= 4, "{volleys:?}");
        for pair in steps.windows(2) {
            assert!(
                [[200, 120], [120, 200]].contains(&[pair[0], pair[1]]),
                "{steps:?}"
            );
        }
        for (first, step) in volleys.iter().skip(1).zip(&steps) {
            let fast: Vec<usize> = (*first as usize + 60..(*first + step) as usize)
                .filter(|t| (path[*t] - path[t - 1]).with_y(0.0).length() > 1.7)
                .collect();
            if *step == 120 {
                assert!(fast.is_empty(), "{fast:?}");
            } else {
                assert_eq!(fast.len(), 9, "{fast:?}");
                assert_eq!(fast[0] as u32 - first - 60, 99);
            }
        }
    }
}

/// A player who hits a blue skull sends it where it looks, a block a tick, and it hurts
/// the wither it came from, armoured or not.
#[test]
fn a_blue_skull_hit_back_hurts_the_wither() {
    for armoured in [false, true] {
        let mut a = arena(8, Difficulty::Normal);
        let mob = wither(&mut a);
        a.ticks(205);
        if armoured {
            let half = a.world().get::<Health>(mob).unwrap().max / 2.0;
            a.world().get_mut::<Health>(mob).unwrap().current = half + 10.0;
            hurt(&mut a, mob, 40.0);
            a.ticks(12);
        }
        a.world()
            .entity_mut(mob)
            .remove::<crate::entity::mob::ai::MobBrain>()
            .insert((Position(GROUND + DVec3::X * 9.0), Velocity(DVec3::ZERO)));
        let before = health(&mut a, mob);
        let player = a.player;
        let from = GROUND + DVec3::new(2.0, 1.6, 0.0);
        crate::entity::mob::combat::ranged::shoot_from(
            a.world(),
            mob,
            &BLUE.into(),
            from,
            GROUND + DVec3::Y * 1.6,
        );
        let skull = of_kind(&mut a, BLUE).pop().unwrap();
        let world = a.world();
        *world.get_mut::<Rotation>(player).unwrap() = Rotation::new(-90.0, 0.0);
        assert!(struck_by_player(world, player, skull));
        let speed = world.get::<Velocity>(skull).unwrap().0.length();
        assert!((speed - 1.0).abs() < 1e-6, "{speed}");
        for _ in 0..14 {
            a.world()
                .entity_mut(mob)
                .insert((Position(GROUND + DVec3::X * 9.0), Velocity(DVec3::ZERO)));
            a.ticks(1);
        }
        let lost = before - health(&mut a, mob);
        assert!(lost > 1.0, "armoured {armoured}: {lost}");
    }
}

/// The middle of the solid cube that [`walled_in`] builds.
const CUBE: IVec3 = IVec3::new(8, 70, 8);

/// The cells round [`CUBE`] that a wither there could reach.
fn cube() -> impl Iterator<Item = IVec3> {
    (-5..=9).flat_map(|y| (-4..=4).flat_map(move |x| (-4..=4).map(move |z| IVec3::new(x, y, z))))
}

/// A cube of the blocks `kind` names, with a hole for the wither, that it breaks.
fn walled_in(a: &mut Arena, kind: impl Fn(IVec3) -> &'static str) {
    for cell in cube() {
        let hole = cell.x == 0 && cell.z == 0 && (0..4).contains(&cell.y);
        let kind = if hole { "minecraft:air" } else { kind(cell) };
        a.set_block(CUBE + cell, kind);
    }
}

fn open_cells(a: &mut Arena) -> Vec<IVec3> {
    let world = a.world();
    cube()
        .filter(|cell| world.block_at(CUBE + *cell) == Some(*crate::world::chunk::blocks::AIR))
        .collect()
}

/// The lowest and the highest corner of `cells`.
fn corners(cells: &[IVec3]) -> (IVec3, IVec3) {
    let low = cells.iter().copied().reduce(IVec3::min).unwrap();
    let high = cells.iter().copied().reduce(IVec3::max).unwrap();
    (low, high)
}

/// A grown wither without a will, its feet `up` over the floor of the hole in the cube.
fn held(a: &mut Arena, up: f64) -> (Entity, DVec3) {
    let mob = wither(a);
    a.ticks(205);
    a.world()
        .entity_mut(mob)
        .remove::<crate::entity::mob::ai::MobBrain>();
    let feet = CUBE.as_dvec3() + DVec3::new(0.5, up, 0.5);
    hold(a, mob, feet);
    a.world().resource_mut::<GameRules>().mob_griefing = true;
    (mob, feet)
}

fn hold(a: &mut Arena, mob: Entity, feet: DVec3) {
    a.world()
        .entity_mut(mob)
        .insert((Position(feet), Velocity(DVec3::ZERO)));
}

/// A hurt wither breaks the four by four blocks round it, six high, of any block that
/// can break, liquids too: 96 of a solid cube, 20 ticks after the hurt, on the ground
/// and at the half blocks it flies on.
#[test]
fn a_hurt_wither_breaks_ninety_six_blocks() {
    for up in [0.0, 0.5] {
        let mut a = arena(9, Difficulty::Easy);
        let (mob, feet) = held(&mut a, up);
        walled_in(&mut a, |cell| match cell.y {
            0 => "minecraft:obsidian",
            1 => "minecraft:netherite_block",
            _ => "minecraft:stone",
        });
        hurt(&mut a, mob, 10.0);
        for tick in 1..=21 {
            hold(&mut a, mob, feet);
            a.ticks(1);
            if tick < 19 {
                assert_eq!(open_cells(&mut a).len(), 4, "tick {tick}");
            }
        }
        let cells = open_cells(&mut a);
        let wanted = (IVec3::new(-1, -1, -1), IVec3::new(2, 4, 2));
        assert_eq!(corners(&cells), wanted, "{up} up");
        assert_eq!(cells.len(), 96, "{up} up");
    }
}

/// A dash breaks six by eight by six blocks, at every height BDS's withers dashed at.
#[test]
fn a_dash_breaks_eight_layers() {
    let heights: BTreeMap<i64, f64> = recorded()
        .dashes
        .iter()
        .flat_map(|dash| &dash.path)
        .map(|at| at[1].rem_euclid(1.0))
        .map(|up| ((up * 10.0) as i64, up))
        .collect();
    assert!(heights.len() >= 8, "{heights:?}");
    let mut a = arena(10, Difficulty::Easy);
    let (mob, _) = held(&mut a, 0.0);
    for up in heights.into_values() {
        walled_in(&mut a, |_| "minecraft:stone");
        hold(&mut a, mob, CUBE.as_dvec3() + DVec3::new(0.5, up, 0.5));
        dash(a.world(), mob, DVec3::X);
        let cells = open_cells(&mut a);
        let (low, high) = corners(&cells);
        assert_eq!(high.y - low.y + 1, 8, "{up} up");
        assert_eq!(cells.len(), 6 * 8 * 6, "{up} up");
    }
}

/// The blocks BDS's hurt wither left standing, beside stone it broke. A dash leaves them
/// too.
#[test]
fn a_wither_leaves_the_blocks_it_does_on_bds() {
    const LEFT: [&str; 14] = [
        "minecraft:reinforced_deepslate",
        "minecraft:bedrock",
        "minecraft:barrier",
        "minecraft:allow",
        "minecraft:deny",
        "minecraft:border_block",
        "minecraft:command_block",
        "minecraft:chain_command_block",
        "minecraft:repeating_command_block",
        "minecraft:end_portal",
        "minecraft:end_portal_frame",
        "minecraft:structure_block",
        "minecraft:structure_void",
        "minecraft:light_block_15",
    ];
    // Two blocks from its middle, where it touches none of them.
    let place = |index: usize| IVec3::new(2, index as i32 / 4, index as i32 % 4 - 1);
    for dashes in [false, true] {
        let mut a = arena(11, Difficulty::Easy);
        let (mob, feet) = held(&mut a, 0.0);
        walled_in(&mut a, |cell| {
            (0..LEFT.len())
                .find(|index| place(*index) == cell)
                .map_or("minecraft:stone", |index| LEFT[index])
        });
        if dashes {
            dash(a.world(), mob, DVec3::X);
        } else {
            hurt(&mut a, mob, 10.0);
            for _ in 0..21 {
                hold(&mut a, mob, feet);
                a.ticks(1);
            }
        }
        for (index, kind) in LEFT.into_iter().enumerate() {
            // A border block shows what is beside it, so its state is another by now.
            let world = a.world();
            let id = |state| world.registry().block_id(state);
            let stands = world.block_at(CUBE + place(index)).and_then(id);
            assert!(stands.is_some(), "{kind}");
            assert_eq!(stands, id(block(kind)), "{kind}, a dash: {dashes}");
        }
        let broken = if dashes { 6 * 8 * 6 } else { 96 };
        assert_eq!(open_cells(&mut a).len(), broken - LEFT.len());
    }
}

/// One that is hurt to half its health in the rest after a volley dashes as it gets up,
/// to where its target was 20 ticks before that, not to where it was when it fell.
#[test]
fn a_crashed_wither_aims_shortly_before_it_gets_up() {
    let mut a = arena(13, Difficulty::Easy);
    let mob = wither(&mut a);
    a.ticks(201);
    let mut watch = Watch::default();
    let mut waited = 0;
    while !watch.new_ones(&mut a).contains(&true) {
        a.move_player(GROUND);
        a.ticks(1);
        waited += 1;
        assert!(waited < 400, "no volley");
    }
    a.ticks(5);
    let half = a.world().get::<Health>(mob).unwrap().max / 2.0;
    a.world().get_mut::<Health>(mob).unwrap().current = half + 10.0;
    hurt(&mut a, mob, 40.0);

    let aimed_at = GROUND + DVec3::Z * 25.0;
    let (mut lain, mut path) = (0, vec![a.feet(mob)]);
    let way = loop {
        // It aims for the last time after 60 of the 80 ticks it lies.
        a.move_player(match lain {
            0..=30 => GROUND,
            31..=68 => aimed_at,
            _ => GROUND - DVec3::Z * 25.0,
        });
        a.ticks(1);
        let feet = a.feet(mob);
        let step = (feet - path[path.len() - 1]).with_y(0.0);
        if step.length() > 1.7 {
            break step.normalize();
        }
        lain += u32::from(feet.y < SURFACE + 0.01);
        assert!(lain < 100, "it does not dash");
        path.push(feet);
    };
    assert!((78..=84).contains(&lain), "{lain}");
    // It strolls while it lies: what counts is where it was when it aimed.
    let from = path[path.len() - 21];
    let wanted = (aimed_at - from).with_y(0.0).normalize();
    assert!(way.dot(wanted) > 0.999, "{way}, not {wanted}: {path:?}");
}

/// `behavior.nearest_attackable_target`: the mobs BDS's wither attacked and those it left
/// alone, each beside it in turn.
#[test]
fn a_wither_attacks_whom_it_does_on_bds() {
    use crate::entity::mob::state::AttackTarget;
    let attacked = [
        "cow",
        "villager_v2",
        "iron_golem",
        "creeper",
        "bat",
        "enderman",
    ];
    let left_alone = ["ghast", "zombie", "armor_stand", "phantom"];
    for (kind, wanted) in attacked
        .map(|kind| (kind, true))
        .into_iter()
        .chain(left_alone.map(|kind| (kind, false)))
    {
        let mut a = arena(12, Difficulty::Easy);
        let player = a.player;
        a.world().entity_mut(player).insert(GameMode::Creative);
        let mob = wither(&mut a);
        a.ticks(205);
        let near = a.adult(&format!("minecraft:{kind}"), GROUND);
        a.world().entity_mut(near).insert(Health::new(10_000.0));
        a.ticks(40);
        let target = a.world().get::<AttackTarget>(mob).map(|target| target.0);
        assert_eq!(target, wanted.then_some(near), "{kind}");
    }
}
