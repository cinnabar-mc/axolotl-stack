//! What a panda's client is told while it sits down, snacks, lies and rolls, as
//! BDS 1.26.71 sent it (`docs/research/animals-bds-1.26.71.md`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use super::facets::{Arena, SURFACE};
use super::panda::{LAZY, NORMAL, PLAYFUL, panda, quiet};
use super::pets::{flag, wait};
use crate::entity::components::GameMode;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::panda::{LayDownGoal, RandomSittingGoal, RollGoal};
use crate::entity::mob::gear::{GearSlot, mainhand, put_in_slot};
use crate::entity::mob::state::Persistent;
use crate::server::game::world_stack;

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

fn number(a: &mut Arena, mob: Entity, key: u32) -> f32 {
    use jolyne::valentine::types::DataItemEntryPayload as Payload;
    match a.world().get::<EntityMetadata>(mob).unwrap().get(key) {
        Some(Payload::DataItemFloatPayload(value)) => value.value,
        Some(Payload::DataItemIntPayload(value)) => value.value as f32,
        other => panic!("{key}: {other:?}"),
    }
}

fn close(is: f32, wanted: f32) -> bool {
    (is - wanted).abs() < 1.0e-4
}

/// `snacking`: seven ticks down, 0.15 of the way each; some time later it eats,
/// for 101 ticks and a few; then it uses up its food and is up in six ticks,
/// 0.19 each.
#[test]
fn a_panda_sits_eats_and_gets_up_as_on_bds() {
    let (mut before, mut eaten_after) = (0, 0);
    let runs = 12;
    for seed in 0..runs {
        let mut a = quiet(700 + seed, GameMode::Creative);
        let panda = panda(&mut a, GROUND, NORMAL);
        let cake = world_stack(a.world(), "minecraft:cake", 1).unwrap();
        put_in_slot(a.world(), panda, GearSlot::Mainhand, cake);
        wait(&mut a, 5, "it begins to sit", |a| {
            flag(a, panda, actor_flags::TRANSITION_SITTING)
        });
        assert!(!flag(&mut a, panda, actor_flags::SITTING));
        for tick in 1..=7 {
            a.ticks(1);
            let amount = number(&mut a, panda, ids::SITTING_AMOUNT);
            assert!(close(amount, 0.15 * tick as f32), "{amount} at {tick}");
            let was = number(&mut a, panda, ids::SITTING_AMOUNT_PREVIOUS);
            assert!(close(was, 0.15 * (tick - 1) as f32), "{was} at {tick}");
            let sits = flag(&mut a, panda, actor_flags::SITTING);
            assert_eq!(sits, tick == 7, "{tick}");
            assert_eq!(flag(&mut a, panda, actor_flags::TRANSITION_SITTING), !sits);
        }
        while !flag(&mut a, panda, actor_flags::EATING) {
            a.ticks(1);
            before += 1;
            assert!(before < 80 * 40, "it never eats");
        }
        let mut eats = 0;
        while flag(&mut a, panda, actor_flags::EATING) {
            a.ticks(1);
            eats += 1;
            if eats <= 100 {
                let count = number(&mut a, panda, ids::EATING_COUNTER);
                assert!(close(count, eats as f32), "{count} after {eats}");
            }
            assert!(eats < 400, "it never stops");
        }
        assert!(eats > 100, "done after {eats}");
        eaten_after += eats - 101;
        assert!(mainhand(a.world(), panda).is_none());
        assert_eq!(number(&mut a, panda, ids::EATING_COUNTER), 0.0);
        assert!(flag(&mut a, panda, actor_flags::SITTING));
        assert!(flag(&mut a, panda, actor_flags::TRANSITION_SITTING));
        for tick in 1..=6 {
            a.ticks(1);
            let amount = number(&mut a, panda, ids::SITTING_AMOUNT);
            assert!(
                close(amount, 1.05 - 0.19 * tick as f32),
                "{amount} at {tick}"
            );
            assert_eq!(flag(&mut a, panda, actor_flags::SITTING), tick < 6);
        }
        assert!(!flag(&mut a, panda, actor_flags::TRANSITION_SITTING));
    }
    // BDS's eleven waited 75 ticks and ate 14 past the hundredth on average. A
    // wait drawn with a third or three times the chance is out of these.
    let (before, late) = (before / runs as u32, eaten_after / runs as u32);
    assert!((30..=200).contains(&before), "eats after {before} ticks");
    assert!(
        (5..=35).contains(&late),
        "eats {late} ticks past the hundredth"
    );
}

/// `lay_down`: it lies at once, and is all the way down after seven ticks.
#[test]
fn a_lazy_panda_lies_down_as_on_bds() {
    let mut a = quiet(720, GameMode::Creative);
    let lazy = panda(&mut a, GROUND, LAZY);
    let mut goal = a.world().get_mut::<LayDownGoal>(lazy).unwrap();
    (goal.interval, goal.stop_interval) = (1, 1000);
    wait(&mut a, 40, "it lies", |a| {
        flag(a, lazy, actor_flags::LAYING_DOWN)
    });
    for tick in 1..=8 {
        a.ticks(1);
        let amount = number(&mut a, lazy, ids::LAYING_AMOUNT);
        assert!(close(amount, (0.15 * tick as f32).min(1.0)), "{amount}");
        assert!(!flag(&mut a, lazy, actor_flags::SITTING));
    }
    assert!(a.world().entity_mut(lazy).take::<LayDownGoal>().is_some());
    wait(&mut a, 3, "it gets up", |a| {
        !flag(a, lazy, actor_flags::LAYING_DOWN)
    });
}

/// `random_sitting`: no panda sits before its cooldown of 30 seconds is over;
/// half of them did within 1,200 ticks and all within 1,816.
#[test]
fn pandas_first_sit_down_when_bdss_did() {
    let mut a = quiet(721, GameMode::Creative);
    let pandas: Vec<Entity> = (0..24)
        .map(|n| {
            let feet = GROUND + DVec3::new(f64::from(n % 6) * 3.0, 0.0, f64::from(n / 6) * 3.0);
            let mob = super::rabbit::adult_with_variant(&mut a, "minecraft:panda", feet, NORMAL);
            assert!(a.world().get::<RandomSittingGoal>(mob).is_some());
            // The player is too far off for others to stay.
            a.world().entity_mut(mob).insert(Persistent);
            mob
        })
        .collect();
    let mut first = vec![None; pandas.len()];
    for tick in 1..=2600u32 {
        a.ticks(1);
        for (mob, first) in pandas.iter().zip(&mut first) {
            if first.is_none() && flag(&mut a, *mob, actor_flags::TRANSITION_SITTING) {
                *first = Some(tick);
            }
        }
    }
    let mut first: Vec<u32> = first.into_iter().map(|at| at.expect("it sits")).collect();
    first.sort_unstable();
    assert!(first[0] >= 600, "{first:?}");
    let half = first[first.len() / 2];
    assert!((900..=1400).contains(&half), "half after {half}: {first:?}");
}

/// `roll`: 32 ticks of 0.2 blocks, but none at the 7th, 15th and 23rd, and hops
/// of 0.27 from the ground.
#[test]
fn a_panda_rolls_as_on_bds() {
    let mut a = quiet(722, GameMode::Creative);
    let mob = panda(&mut a, GROUND, PLAYFUL);
    a.world().get_mut::<RollGoal>(mob).unwrap().probability = 1.0;
    let mut last = a.feet(mob);
    let mut steps = Vec::new();
    for _ in 0..80 {
        a.ticks(1);
        let feet = a.feet(mob);
        if flag(&mut a, mob, actor_flags::ROLLING) {
            steps.push(feet - last);
            if steps.len() == 30 {
                break;
            }
        } else {
            steps.clear();
        }
        last = feet;
    }
    assert_eq!(steps.len(), 30, "it rolls");
    let start = steps.iter().position(|step| step.y > 0.26).expect("a hop");
    let across = |n: usize| steps[start + n].with_y(0.0).length();
    for n in 0..26 {
        // BDS: 7 steps, a stop, 7 steps, a stop, 7 steps, a stop.
        let wanted = if [6, 14, 22].contains(&n) { 0.0 } else { 0.2 };
        assert!((across(n) - wanted).abs() < 1.0e-6, "{} at {n}", across(n));
    }
    for n in [0, 14, 22] {
        assert!((steps[start + n].y - 0.27).abs() < 1.0e-6, "{n}");
    }
}
