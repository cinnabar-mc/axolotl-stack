//! The breeze and the wind charges against BDS 1.26.71 (`testdata/bds-1.26.71-breeze.json`
//! and `-wind.json`, made by `tools/bds-sweep/trials_fixture.py`; the findings are in
//! `docs/research/trial-mobs-bds-1.26.71.md`). Its launches, landings and shots are compared
//! beside the goals (`mob::ai::breeze`), its creaking in [`super::creaking`].

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use serde::Deserialize;

use super::facets::{Arena, SURFACE, arena_of};
use crate::entity::components::{ArmourInventory, GameMode, Health, OnGround, Velocity};
use crate::entity::mob::components::explode::Explode;
use crate::entity::mob::*;
use crate::entity::projectile::wind::go_off;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::write_block;
use crate::server::game::explosion::ExplosionRandom;
use crate::server::game::nature::zones::Doer;
use crate::server::game::world_stack;
use crate::world::rules::{Difficulty, GameRules};

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const FLOOR: i32 = SURFACE as i32;
const BREEZE: &str = "minecraft:breeze";
const WIND: &str = "minecraft:wind_charge_projectile";
const BREEZE_WIND: &str = "minecraft:breeze_wind_charge_projectile";

fn quiet(seed: u64, mode: GameMode) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, 2, |_| None);
    let player = a.player;
    let world = a.world();
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    world.insert_resource(ExplosionRandom::seeded(seed));
    world.entity_mut(player).insert(Health::new(10_000.0));
    a
}

#[derive(Deserialize)]
struct Breeze {
    /// How many ticks lay between two things it did, and how often.
    gaps: HashMap<String, Vec<(u64, usize)>>,
}

/// A breeze beside a player who stands still does everything on the tick BDS's does: a
/// jump 15 ticks after the shot before it, a shot 18 after a landing, and two shots
/// without a jump between them 30 ticks apart at least.
#[test]
fn a_breeze_keeps_the_time_of_bds() {
    let bds: Breeze =
        serde_json::from_str(include_str!("../testdata/bds-1.26.71-breeze.json")).unwrap();
    // Nearly all of the 237 and 235 lie on one number.
    let usual = |key: &str| {
        let (ticks, times) = *bds.gaps[key]
            .iter()
            .max_by_key(|(_, times)| *times)
            .unwrap();
        let all: usize = bds.gaps[key].iter().map(|(_, times)| times).sum();
        assert!(times + 2 >= all, "{key}: {times} of {all}");
        ticks
    };
    let least = bds.gaps["shot to shot"]
        .iter()
        .map(|(ticks, _)| *ticks)
        .min()
        .unwrap();

    let mut a = quiet(31, GameMode::Survival);
    a.move_player(GROUND);
    let breeze = a.adult(BREEZE, GROUND + DVec3::Z * 7.0);
    let mut told: Vec<(u64, &str)> = Vec::new();
    let (mut stood, mut height) = (true, SURFACE);
    for tick in 0..2400 {
        a.ticks(1);
        a.move_player(GROUND);
        let world = a.world();
        let shots: Vec<Entity> = world
            .query::<(Entity, &MobKind)>()
            .iter(world)
            .filter(|(_, kind)| kind.0.identifier.as_ref() == BREEZE_WIND)
            .map(|(shot, _)| shot)
            .collect();
        for shot in shots {
            a.world().despawn(shot);
            told.push((tick, "shot"));
        }
        let (stands, up) = (
            a.world().get::<OnGround>(breeze).unwrap().0,
            a.feet(breeze).y,
        );
        if stood && !stands && up > height + 0.1 {
            told.push((tick, "jump"));
        } else if !stood && stands {
            told.push((tick, "land"));
        }
        (stood, height) = (stands, up);
    }
    let mut gaps: BTreeMap<(&str, &str), Vec<u64>> = BTreeMap::new();
    for pair in told.windows(2) {
        let gap = pair[1].0 - pair[0].0;
        gaps.entry((pair[0].1, pair[1].1)).or_default().push(gap);
    }
    let jumps = &gaps[&("shot", "jump")];
    assert!(jumps.len() >= 15, "{gaps:?}");
    // Ours may walk a step or two first and jump then, once in some thirty times; BDS did
    // not in 237.
    let late = jumps.iter().filter(|&&gap| gap != usual("shot to jump"));
    assert!(late.count() * 12 <= jumps.len(), "{gaps:?}");
    let shots = &gaps[&("land", "shot")];
    assert!(
        shots.iter().all(|&gap| gap == usual("land to shot")),
        "{gaps:?}"
    );
    // It lands nearer than it jumps from, so it walks off between two shots as well.
    let walks = &gaps[&("shot", "shot")];
    assert!(walks.iter().all(|&gap| gap >= least), "{gaps:?}");
}

#[derive(Deserialize)]
struct Wind {
    /// Whose charge, who was pushed, where the charge came down from their feet (blocks), and
    /// the first motion it gave them.
    pushes: Vec<(String, String, [f64; 3], [f64; 3])>,
    /// What a burst beside or in a block did to it, with `mobGriefing` on and off.
    works: BTreeMap<String, BTreeMap<String, (bool, bool)>>,
    /// Whose charge, how far off a lever stood, how many of them it threw, of how many.
    reach: Vec<(String, String, u32, u32)>,
    /// Whose charge, how many blocks thick a wall of what was, and whether the lever behind
    /// it was thrown.
    walls: Vec<(String, i32, String, bool)>,
}

fn wind() -> Wind {
    serde_json::from_str(include_str!("../testdata/bds-1.26.71-wind.json")).unwrap()
}

/// A burst of the charge `of` at `centre`, by nobody.
fn burst(a: &mut Arena, of: &str, centre: DVec3) {
    let actor = if of == "wind" { WIND } else { BREEZE_WIND };
    let world = a.world();
    let charge = spawn_mob(world, actor, centre, 0.0, SpawnCause::Spawned).unwrap();
    let config = world.get::<Explode>(charge).unwrap().config.clone();
    let source = (charge, None, Doer::Nobody);
    go_off(world, &config, source, (centre, centre));
    world.despawn(charge);
}

/// Whom the fixture has pushed and [`bursts_push_as_hard_as_on_bds`] does not compare, and
/// why. All but the first are the gaps of `minecraft:wind_charge_projectile/explode` in
/// `docs/parity/entities.toml`: a kind that is mended goes from both.
const NOT_COMPARED: [(&str, &str); 11] = [
    (
        "zombie",
        "each drew a knockback resistance of its own, on BDS and here",
    ),
    (
        "player sneaking",
        "BDS aims at the lowered eyes, ours at those of one who stands",
    ),
    (
        "ender_crystal",
        "nothing pushes ours: it resists all knockback",
    ),
    ("arrow", "nothing pushes ours: it has no `PhysicsBody`"),
    ("breeze", "BDS aims at 0.76 of its height, ours at 0.9"),
    ("creaking", "BDS aims at 0.85 of its height, ours at 0.9"),
    ("tnt", "BDS aims at half its height, ours at 0.9"),
    ("item", "BDS aims at half its height, ours at 0.9"),
    ("xp_orb", "BDS aims at its feet, ours at 0.9 of its height"),
    (
        "minecart",
        "BDS does not push it, ours is pushed as a mob of its size",
    ),
    (
        "boat",
        "BDS pushes it with 0.4 of the strength and higher up",
    ),
];

/// Who stands on open ground beside a burst is pushed as BDS pushes them, to a hundredth
/// of a block a tick: that tells both powers, both scalings, where a burst on the floor has
/// its centre, and how a player's distance and a mob's are taken. BDS's first motion has a
/// tick of gravity in it, which who stands here has not. (Five of BDS's differ from the
/// rule by more: three pigs, a chicken, one player whose client was late.)
#[test]
fn bursts_push_as_hard_as_on_bds() {
    const FALLS: f64 = 0.08;
    let (mut same, mut all) = (0, 0);
    let mut differ = Vec::new();
    let pushes = wind().pushes;
    for (kind, why) in NOT_COMPARED {
        assert!(pushes.iter().any(|push| push.1 == kind), "{kind}: {why}");
    }
    for (of, who, off, bds) in pushes {
        if NOT_COMPARED.iter().any(|(kind, _)| *kind == who) {
            continue;
        }
        let (off, bds) = (DVec3::from_array(off), DVec3::from_array(bds));
        let mode = match who.as_str() {
            "player" | "player netherite" => GameMode::Survival,
            "player adventure" => GameMode::Adventure,
            "player spectator" => GameMode::Spectator,
            // Beside a mob the player only looks on.
            _ => GameMode::Creative,
        };
        // Those bursts were on a block, which is not here.
        if off.y != 0.0 {
            continue;
        }
        let mut a = quiet(32, mode);
        let centre = GROUND + off + DVec3::Y * 0.25;
        let ours = if who.starts_with("player") {
            a.move_player(GROUND);
            if who == "player netherite" {
                let player = a.player;
                let plate = world_stack(a.world(), "minecraft:netherite_chestplate", 1).unwrap();
                let mut armour = ArmourInventory::default();
                armour.set_chestplate(plate).unwrap();
                a.world().entity_mut(player).insert(armour);
            }
            a.packets();
            burst(&mut a, &of, centre);
            let mut pushed = a.packets().into_iter().filter_map(|packet| match packet {
                McpePacketData::SetActorMotionPacket(push) => Some(DVec3::new(
                    f64::from(push.motion.x),
                    f64::from(push.motion.y),
                    f64::from(push.motion.z),
                )),
                _ => None,
            });
            pushed
                .next()
                .map_or(DVec3::ZERO, |push| push - DVec3::Y * FALLS)
        } else {
            a.move_player(GROUND - DVec3::Z * 12.0);
            let mob = a.adult(&format!("minecraft:{who}"), GROUND);
            a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
            burst(&mut a, &of, centre);
            a.world().get::<Velocity>(mob).unwrap().0 - DVec3::Y * FALLS
        };
        let across = ours.with_y(0.0).distance(bds.with_y(0.0)) < 0.012;
        // The floor stops what does not rise.
        let up = (ours.y - bds.y).abs() < 0.012 || (bds.y == 0.0 && ours.y < 0.012);
        all += 1;
        same += usize::from(across && up);
        if !(across && up) {
            differ.push(format!("{of} {who} {off}: BDS {bds}, ours {ours}"));
        }
    }
    assert!(all >= 55 && same + 5 >= all, "{same} of {all}: {differ:#?}");
}

/// Nothing hides a lever from a burst, not even two blocks of bedrock: it is thrown behind
/// each wall as on BDS.
#[test]
fn bursts_work_levers_behind_walls_as_on_bds() {
    let lever = state_of(
        "lever",
        &[("lever_direction", StateValue::Str("up_north_south"))],
    );
    let walls = wind().walls;
    assert_eq!(walls.len(), 30);
    for (of, thick, wall, bds) in walls {
        let mut a = quiet(35, GameMode::Creative);
        // The fixture has the block's old name.
        let wall = if wall == "wool" { "white_wool" } else { &wall };
        for x in 1..=thick {
            for y in 0..=4 {
                for z in -4..=4 {
                    a.set_state(IVec3::new(x, FLOOR + y, z), state_of(wall, &[]));
                }
            }
        }
        let at = IVec3::new(thick + 1, FLOOR, 0);
        write_block(a.world(), at, lever, false);
        burst(&mut a, &of, DVec3::new(0.84, SURFACE + 0.25, 0.5));
        let thrown = a.world().block_at(at).unwrap() != lever;
        assert_eq!(thrown, bds, "{of} behind {thick} {wall}");
    }
}

/// A charge that meets an actor against a wall in the tick that would end in or behind it
/// bursts in front of the wall and pushes the actor, as the burst sees it from there.
#[test]
fn a_burst_on_a_target_against_a_wall_stays_in_front_of_it() {
    // The wall's face is at 4: ahead is where the tick ends, in it or behind it.
    for ahead in [2.5, 3.9] {
        let mut a = quiet(36, GameMode::Creative);
        for y in 0..=4 {
            for z in -4..=4 {
                a.set_block(IVec3::new(4, FLOOR + y, z), "minecraft:stone");
            }
        }
        let pig = a.adult("minecraft:pig", DVec3::new(3.54, SURFACE, 0.5));
        a.world().entity_mut(pig).remove::<ai::MobBrain>();
        a.packets();
        let from = DVec3::new(1.8, SURFACE + 0.5, 0.5);
        let world = a.world();
        let charge = spawn_mob(world, WIND, from, 0.0, SpawnCause::Spawned).unwrap();
        world.entity_mut(charge).insert(Velocity(DVec3::X * ahead));
        a.ticks(1);
        assert!(a.world().get_entity(charge).is_err(), "it burst");
        let burst = a.packets().into_iter().find_map(|packet| match packet {
            McpePacketData::LevelEventPacket(event) if event.event_id == 3614 => Some(DVec3::new(
                f64::from(event.position.x),
                f64::from(event.position.y),
                f64::from(event.position.z),
            )),
            _ => None,
        });
        let burst = burst.expect("the burst is shown");
        assert!(
            burst.distance(DVec3::new(3.75, from.y, 0.5)) < 0.01,
            "{burst}"
        );
        let pushed = a.world().get::<Velocity>(pig).unwrap().0;
        assert!(pushed.x < -0.1, "{pushed}");
    }
}

/// The state a burst changes, of the blocks that have one.
fn worked(name: &str) -> Option<(&'static str, bool)> {
    Some(match name {
        _ if name.ends_with("door") || name.ends_with("gate") => ("open_bit", true),
        _ if name.ends_with("button") => ("button_pressed_bit", true),
        "lever" => ("open_bit", true),
        "bell" => ("toggle_bit", true),
        _ if name.contains("candle") => ("lit", false),
        _ => return None,
    })
}

fn state_of(name: &str, values: &[(&str, StateValue)]) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(&format!("minecraft:{name}"));
    let entry = entry.unwrap_or_else(|| panic!("{name}"));
    let set = |state, (property, value): &(&str, StateValue)| {
        entry.with_state_value(state, property, *value).unwrap()
    };
    values.iter().fold(entry.default_state_id, set)
}

/// A burst beside a block works exactly those BDS works: doors, trapdoors, gates, buttons,
/// levers, candles and bells, but not iron ones, and not the 30 other kinds asked. Without
/// `mobGriefing` nobody's burst works any.
#[test]
fn bursts_work_the_blocks_bds_works() {
    let at = IVec3::new(2, FLOOR, 0);
    let mut worked_here = 0;
    for (name, ways) in wind().works {
        for (of, griefing) in [("wind", true), ("breeze", true), ("breeze", false)] {
            let (on, off) = ways[&format!("{of} beside")];
            let bds = if griefing { on } else { off };
            let mut a = quiet(33, GameMode::Creative);
            a.world().resource_mut::<GameRules>().mob_griefing = griefing;
            // They stood on the floor, and candles burnt.
            let how = match name.as_str() {
                "lever" => ("lever_direction", StateValue::Str("up_north_south")),
                _ if name.ends_with("button") => ("facing_direction", StateValue::Int(1)),
                _ if name.contains("candle") => ("lit", StateValue::Byte(1)),
                // As it comes.
                _ => ("", StateValue::Byte(0)),
            };
            let before = state_of(
                &name,
                if how.0.is_empty() {
                    &[]
                } else {
                    std::slice::from_ref(&how)
                },
            );
            write_block(a.world(), at, before, false);
            if name.ends_with("_door") {
                let upper = state_of(&name, &[("upper_block_bit", StateValue::Byte(1))]);
                write_block(a.world(), at + IVec3::Y, upper, false);
            }
            burst(&mut a, of, DVec3::new(0.9, SURFACE + 0.25, 0.5));
            let after = a.world().block_at(at).unwrap();
            assert_eq!(after != before, bds, "{of} beside {name}, rule {griefing}");
            if !bds {
                continue;
            }
            let (property, value) = worked(&name).unwrap_or_else(|| panic!("{name} changed"));
            let entry = BlockRegistry::vanilla().get_by_runtime_id(after).unwrap();
            assert_eq!(
                entry.state_value(after, property),
                Some(StateValue::Byte(u8::from(value))),
                "{name}"
            );
            worked_here += 1;
        }
    }
    assert!(worked_here >= 20, "{worked_here}");
}

/// How far a burst reaches: a lever is thrown on BDS up to 1.8 blocks from a wind charge and
/// 4.7 from a breeze's, always where it always is there, and never where it never is.
#[test]
fn bursts_reach_as_far_as_on_bds() {
    const TIMES: u32 = 12;
    let lever = state_of(
        "lever",
        &[("lever_direction", StateValue::Str("up_north_south"))],
    );
    let mut sure = 0;
    let mut a = quiet(34, GameMode::Creative);
    let x = 6;
    for (of, gap, thrown, of_all) in wind().reach {
        let gap: f64 = gap.parse().unwrap();
        let mut ours = 0;
        for _ in 0..TIMES {
            write_block(a.world(), IVec3::new(x, FLOOR, 0), lever, false);
            let centre = DVec3::new(f64::from(x) - gap, SURFACE + 0.25, 0.5);
            burst(&mut a, &of, centre);
            let now = a.world().block_at(IVec3::new(x, FLOOR, 0)).unwrap();
            ours += u32::from(now != lever);
        }
        // Between the two it is a matter of luck: six or twelve tries tell little.
        if thrown == 0 && gap > if of == "wind" { 1.8 } else { 4.8 } {
            assert_eq!(ours, 0, "{of} {gap}");
            sure += 1;
        } else if thrown == of_all && gap < if of == "wind" { 1.5 } else { 3.5 } {
            assert_eq!(ours, TIMES, "{of} {gap}");
            sure += 1;
        } else if 2 * thrown >= of_all {
            assert!(ours > 0, "{of} {gap}: BDS {thrown} of {of_all}");
        }
    }
    assert!(sure >= 13, "{sure}");
}
