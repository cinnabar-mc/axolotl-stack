//! Wild animals without a player against BDS 1.26.51
//! (`unastar-data/data/measured/mobs/wilds.json`, made by
//! `tools/bds-sweep/backlog_tables.py wilds`): what rabbits leave of carrots, whom
//! an armadillo rolls up from and for how long, which blocks cost a goat its horn
//! and whom it rams. Its long jumps are read by `mob::ai::jump_to_block`.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;
use serde_json::Value;

use super::facets::{Arena, SURFACE, arena_of, block};
use crate::entity::components::{GameMode, Health, Position, Velocity};
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::RamAttackGoal;
use crate::entity::mob::constants::{HORN_BREAKING_BLOCKS, ROLL_HOP_TICKS};
use crate::entity::mob::state::{LastHurt, Persistent};
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::world::rules::Difficulty;

/// `[tick, crop, growth left]` of each bite.
type Bites = Vec<(u32, String, i32)>;

#[derive(Deserialize)]
struct Table {
    /// Block: the horns that fell, and the rams against it.
    horns: BTreeMap<String, (u32, u32)>,
    /// By the growth the field had, a run each.
    carrots: BTreeMap<String, Vec<Bites>>,
    /// `<whom> <blocks off>, <blocks up> up`: the tick each state came first. The
    /// other came at 60 and left at 300.
    armadillos: BTreeMap<String, BTreeMap<String, u32>>,
    #[serde(rename = "rams past a pig")]
    in_the_way: BTreeMap<String, u32>,
    rolls: Rolls,
}

#[derive(Deserialize)]
struct Rolls {
    rolls: u32,
    /// Ticks after the first hop: how many rolls hopped then.
    #[serde(rename = "hops after")]
    hops: BTreeMap<String, u32>,
}

fn table() -> Table {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/wilds.json"
    )))
    .expect("the table reads")
}

/// Level grass with `more` in it, and the player far off.
fn meadow(seed: u64, more: impl Fn(IVec3) -> Option<u32> + Send + Sync + 'static) -> Arena {
    let grass = block("minecraft:grass_block");
    let mut a = arena_of(
        seed,
        Difficulty::Normal,
        GameMode::Creative,
        2,
        move |pos| more(pos).or((pos.y < 64).then_some(grass)),
    );
    a.move_player(DVec3::new(-24.5, SURFACE, -24.5));
    a
}

/// `behavior.raid_garden`: every bite of BDS's rabbits took a stage, 41 ticks after
/// the last, six at most, and none took the crop itself. Ours do so from each stage
/// the field was sown at.
#[test]
fn rabbits_leave_of_carrots_what_they_leave_on_bds() {
    const CARROT: IVec3 = IVec3::new(5, 64, 0);
    for (growth, runs) in table().carrots {
        let sown: i32 = growth.parse().unwrap();
        let mut whole = 0;
        for run in &runs {
            assert!(run.len() <= 6, "{run:?}");
            let mut crops: BTreeMap<&str, Vec<(u32, i32)>> = BTreeMap::new();
            for (tick, crop, left) in run {
                crops.entry(crop).or_default().push((*tick, *left));
            }
            for bites in crops.values() {
                let left: Vec<i32> = bites.iter().map(|(_, left)| *left).collect();
                let down: Vec<i32> = (0..sown).rev().take(left.len()).collect();
                assert_eq!(left, down);
                whole += u32::from(left.len() as i32 == sown.min(6));
            }
        }
        assert!(whole > 0, "no crop was eaten as far as it goes");

        let carrots = BlockRegistry::vanilla()
            .get_by_name("minecraft:carrots")
            .unwrap();
        let of = |stage: i32| {
            let state = carrots.default_state_id;
            carrots
                .with_state_value(state, "growth", StateValue::Int(stage))
                .unwrap()
        };
        let (sown_state, soil) = (of(sown), block("minecraft:farmland"));
        let mut a = meadow(1_301, move |pos| {
            if pos == CARROT {
                Some(sown_state)
            } else {
                (pos == CARROT - IVec3::Y).then_some(soil)
            }
        });
        crate::command::execute(
            a.world(),
            crate::command::CommandSource::server(),
            "gamerule randomtickspeed 0",
        );
        let rabbit = a.adult("minecraft:rabbit", DVec3::new(0.5, SURFACE, 0.5));
        a.world().entity_mut(rabbit).insert(Persistent);
        let mut last = Some(sown_state);
        let mut bites = Vec::new();
        for tick in 0..2400u32 {
            a.ticks(1);
            let now = crate::entity::systems::BlockSource::block_at(a.world(), CARROT);
            if now != last {
                let stage = (0..=7).find(|&stage| Some(of(stage)) == now);
                bites.push((tick, stage));
                last = now;
            }
        }
        let left: Vec<_> = bites.iter().map(|(_, stage)| *stage).collect();
        let bds: Vec<_> = (0..sown).rev().take(6).map(Some).collect();
        assert_eq!(left, bds, "sown at {sown}");
        for pair in bites.windows(2) {
            let apart = pair[1].0 - pair[0].0;
            assert!((40..=46).contains(&apart), "{bites:?}");
        }
    }
}

fn state_of(a: &mut Arena, mob: Entity) -> String {
    let properties = a.world().get::<ActorProperties>(mob).unwrap();
    let mut named = properties.named_values();
    match named.find(|(name, _)| *name == "minecraft:armadillo_state") {
        Some((_, NamedPropertyValue::Enum(state))) => state.to_owned(),
        other => panic!("{other:?}"),
    }
}

/// `entity_sensor`: whom an armadillo rolls up from, from how far and how high,
/// and when it is open again after it left.
#[test]
fn armadillos_roll_up_from_whom_they_do_on_bds() {
    let mut found = Vec::new();
    for (scene, bds) in table().armadillos {
        let (kind, rest) = scene.split_once(' ').unwrap();
        let (far, up) = rest.split_once(", ").unwrap();
        let far: f64 = far.parse().unwrap();
        let up: f64 = up.trim_end_matches(" up").parse().unwrap();
        let mut a = meadow(1_302, |_| None);
        crate::world::clock::set_time(a.world(), 18_000);
        let here = DVec3::new(0.5, SURFACE, 0.5);
        let there = here + DVec3::new(far, up, 0.0);
        let still = |a: &mut Arena, kind: &str, feet: DVec3| {
            let mob = a.adult(&format!("minecraft:{kind}"), feet);
            a.world().entity_mut(mob).remove::<MobBrain>();
            mob
        };
        // Near enough that nobody leaves and all sense, far enough to scare nobody.
        a.move_player(DVec3::new(14.5, SURFACE, 14.5));
        let armadillo = a.adult("minecraft:armadillo", here);
        let mut other = None;
        let mut ours: BTreeMap<String, u32> = BTreeMap::new();
        for tick in 3..500u32 {
            if tick == 60 {
                other = Some(still(&mut a, kind, there));
            }
            if tick == 300
                && let Some(other) = other.take()
            {
                a.world().despawn(other);
            }
            for (mob, feet) in [(Some(armadillo), here), (other, there)] {
                let Some(mob) = mob else { continue };
                let world = a.world();
                world.get_mut::<Position>(mob).unwrap().0 = feet;
                // Pressed down as one that stands: in the air it does not roll up.
                world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::Y * -0.0784;
            }
            a.ticks(1);
            let now = state_of(&mut a, armadillo);
            if now != "unrolled" {
                ours.entry(now).or_insert(tick);
            }
        }
        // `unrolled` is what it was before, too.
        let same = bds
            .keys()
            .filter(|state| *state != "unrolled")
            .all(|state| {
                ours.get(state)
                    .is_some_and(|tick| tick.abs_diff(bds[state]) <= 6)
            })
            && (!bds.is_empty() || ours.is_empty());
        if !same {
            found.push(format!("{scene}: {ours:?}, BDS {bds:?}"));
        }
    }
    assert!(found.is_empty(), "differ from BDS: {found:#?}");
}

/// `behavior.ram_attack`: a horn falls at the blocks it fell at on BDS and at no
/// other of the table; and whoever stands in the way is rammed.
#[test]
fn goats_lose_horns_and_ram_whom_they_do_on_bds() {
    let table = table();
    for (wall, (horns, rams)) in &table.horns {
        assert!(*rams > 5, "{wall}");
        let breaks = HORN_BREAKING_BLOCKS.contains(&format!("minecraft:{wall}").as_str());
        assert_eq!(breaks, *horns > 0, "{wall}");
    }
    // The cow only once the pig was thrown aside or dead.
    assert!(table.in_the_way["pig"] > 3 * table.in_the_way["cow"]);

    let mut a = meadow(1_303, |_| None);
    let goat = a.adult("minecraft:goat", DVec3::new(-5.5, SURFACE, 0.5));
    let still = |a: &mut Arena, kind: &str, x: f64| {
        let mob = a.adult(kind, DVec3::new(x, SURFACE, 0.5));
        a.world().entity_mut(mob).remove::<MobBrain>();
        mob
    };
    let pig = still(&mut a, "minecraft:pig", 0.5);
    let cow = still(&mut a, "minecraft:cow", 4.2);
    let mut goal = a.world().get_mut::<RamAttackGoal>(goat).unwrap();
    goal.cooldown.min = 20;
    goal.cooldown.max = 20;
    // It may take either for its target: the pig stands before the cow.
    let hurt = |a: &mut Arena, mob: Entity| {
        let world = a.world();
        world.get::<LastHurt>(mob).is_some()
            || world
                .get::<Health>(mob)
                .is_none_or(|it| it.current < it.max)
    };
    for _ in 0..1200 {
        a.ticks(1);
        assert!(!hurt(&mut a, cow), "the cow behind the pig");
        if hurt(&mut a, pig) {
            return;
        }
    }
    panic!("nobody was rammed");
}

/// `behavior.roll`: the ticks of a roll that hop. A few of BDS's began where the
/// cub could not hop at first.
#[test]
fn pandas_hop_in_a_roll_when_they_do_on_bds() {
    let Rolls { rolls, hops } = table().rolls;
    let mut usual: Vec<u32> = hops
        .iter()
        .filter(|(_, count)| **count * 10 > rolls * 8)
        .map(|(after, _)| after.parse().unwrap())
        .collect();
    usual.sort_unstable();
    let ours: Vec<u32> = ROLL_HOP_TICKS
        .iter()
        .map(|tick| tick - ROLL_HOP_TICKS[0])
        .collect();
    assert_eq!(ours, usual);
}

/// The table's other parts are answers without a test of their own yet.
#[test]
fn the_table_has_what_the_answers_quote() {
    let text = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/mobs/wilds.json"
    ));
    let table: Value = serde_json::from_str(text).unwrap();
    // No fox slept in the open, no panda ate wheat, no fox picked an unripe bush.
    let empty = |list: &Value| {
        let runs = list.as_array().unwrap();
        runs.iter().all(|run| run.as_array().unwrap().is_empty())
    };
    assert!(empty(&table["fox asleep"]["no roof"]) && !empty(&table["fox asleep"]["a roof"]));
    assert!(empty(&table["snacks"]["wheat"]) && !empty(&table["snacks"]["cake"]));
    assert!(empty(&table["berries"]["2"]) && !empty(&table["berries"]["3"]));
}
