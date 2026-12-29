//! Pets as BDS 1.26.71 has them (`docs/research/animals-bds-1.26.71.md`): on
//! which blocks a teleport lands, whom a wolf fights for its owner, and when it
//! walks and when it teleports.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde::Deserialize;

use super::facets::{Arena, SURFACE};
use super::pets::{STRANGER, hit, pet_wolf, punch, still, target, yard};
use crate::entity::components::{GameMode, PlayerUuid, Position};
use crate::entity::mob::ai::owner::lands_in;
use crate::entity::mob::life::pets;
use crate::entity::player_life::hurt_player;
use crate::entity::systems::BlockSource;
use crate::registry::block::StateValue;
use crate::world::rules::GameRules;

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

#[derive(Deserialize)]
struct Table {
    lands: BTreeMap<String, BTreeMap<String, bool>>,
    /// The ticks from the hit to the target; none for one it does not fight.
    joins: BTreeMap<String, BTreeMap<String, Option<u32>>>,
    /// Those of the latter that were its target for a single tick.
    one_tick: BTreeMap<String, Vec<String>>,
}

fn table() -> Table {
    serde_json::from_str(include_str!("../testdata/bds-1.26.71-pets.json")).unwrap()
}

/// The state of `name`, with the height or half the table gives after it.
fn state(a: &mut Arena, name: &str) -> u32 {
    let (name, more) = name.split_once(' ').unwrap_or((name, ""));
    let registry = a.world().registry();
    let entry = registry
        .get_by_name(&format!("minecraft:{name}"))
        .unwrap_or_else(|| panic!("no block {name}"));
    let first = entry.min_state_id;
    let state = match more {
        "" => Some(first),
        "top" => entry.with_state_value(first, "minecraft:vertical_half", StateValue::Str("top")),
        height => {
            let height = StateValue::Int(height.parse().unwrap());
            entry.with_state_value(first, "height", height)
        }
    };
    state.unwrap_or_else(|| panic!("{name} has no {more}"))
}

/// A teleport lands in every block BDS's did, and in none it did not: 108
/// blocks under the pet, in its cell and over it.
#[test]
fn a_teleport_lands_where_bds_lands_one() {
    let mut a = yard(60, GameMode::Creative);
    let cell = IVec3::new(5, SURFACE as i32, 5);
    let (mut asked, mut wrong) = (0, Vec::new());
    for (place, blocks) in table().lands {
        let at = match place.as_str() {
            "below" => cell - IVec3::Y,
            "in" => cell,
            "over" => cell + IVec3::Y,
            other => panic!("{other}"),
        };
        let before = a.world().block_at(at).unwrap();
        for (name, lands) in blocks {
            let state = state(&mut a, &name);
            a.set_state(at, state);
            asked += 1;
            let world: &World = a.world();
            if lands_in(world, world.registry(), cell) != lands {
                wrong.push(format!("{place} {name}: BDS {lands}"));
            }
            a.set_state(at, before);
        }
    }
    assert!(asked >= 105, "{asked} blocks");
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Whoever `name` stands for in the table, five blocks from the wolf.
fn foe(a: &mut Arena, name: &str) -> Option<Entity> {
    let feet = GROUND + DVec3::X * 5.0;
    let (whose, kind) = match name.split_once('_') {
        Some((whose @ ("own" | "others" | "wild"), kind)) => (whose, kind),
        _ => ("", name),
    };
    let kind = match kind {
        // Its own test has a second player (`pets::a_wolf_avenges_its_owner`).
        "other_player" => return None,
        "villager" => "villager_v2",
        kind => kind,
    };
    let foe = still(a, &format!("minecraft:{kind}"), feet);
    let player = a.player;
    let owner = a.world().get::<PlayerUuid>(player).copied().unwrap();
    match whose {
        "own" => assert!(pets::own(a.world(), foe, player, None)),
        "others" => {
            a.world().entity_mut(player).insert(PlayerUuid(STRANGER));
            assert!(pets::own(a.world(), foe, player, None));
            a.world().entity_mut(player).insert(owner);
        }
        _ => {}
    }
    Some(foe)
}

/// `owner_hurt_target` and `owner_hurt_by_target`: a wolf takes the side of its
/// owner against everybody BDS's wolf did, in the same tick, and leaves alone
/// those it left alone. Two differences are known (the gaps of
/// `minecraft:wolf/behavior.owner_hurt_target`): BDS's wolf took 65 ticks
/// against an enderman its owner hit, and had the owner's own pets for its
/// target for one tick; ours joins against the first at once and never turns on
/// the others.
#[test]
fn a_wolf_fights_for_its_owner_whom_bdss_wolf_fought() {
    let (mut wrong, mut compared) = (Vec::new(), 0);
    let Table {
        joins, one_tick, ..
    } = table();
    let own = ["own_cat", "own_wolf", "own_horse"].map(String::from);
    assert_eq!(one_tick["owner hits"], own);
    assert!(own.iter().all(|pet| joins["owner hits"][pet].is_none()));
    for (way, foes) in joins {
        for (name, joined) in foes {
            let mut a = yard(61, GameMode::Creative);
            let wolf = pet_wolf(&mut a, GROUND);
            let Some(foe) = foe(&mut a, &name) else {
                continue;
            };
            a.ticks(3);
            assert_eq!(target(&mut a, wolf), None, "{name} before the hit");
            // In creative mode a fist takes an armour stand away at once.
            let player = a.player;
            a.world().entity_mut(player).insert(GameMode::Survival);
            if way == "owner hits" {
                punch(&mut a, foe);
            } else {
                hurt_player(a.world(), player, &hit(foe, 1.0));
            }
            let took = (1..=10).find(|_| {
                a.ticks(1);
                target(&mut a, wolf) == Some(foe)
            });
            let expected = match (way.as_str(), name.as_str()) {
                ("owner hits", "enderman") => {
                    assert_eq!(joined, Some(65), "BDS");
                    Some(1)
                }
                _ => joined,
            };
            compared += 1;
            if took != expected {
                wrong.push(format!("{way} {name}: {took:?}, BDS {joined:?}"));
            }
        }
    }
    assert_eq!(compared, 38, "all but the other players");
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// How long a hit counts: a wolf that sat is told to stand. What hurt the owner
/// it still fights after 55 ticks and not after 65, whom the owner hit also
/// after 240.
#[test]
fn a_wolf_that_stands_up_late_still_joins_its_owner() {
    for (owner_hits, waits, joins) in [
        (false, 55, true),
        (false, 65, false),
        (true, 65, true),
        (true, 240, true),
    ] {
        let mut a = yard(62, GameMode::Survival);
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let wolf = pet_wolf(&mut a, GROUND);
        pets::set_sitting(a.world(), wolf, true);
        let cow = still(&mut a, "minecraft:cow", GROUND + DVec3::X * 4.0);
        let player = a.player;
        if owner_hits {
            punch(&mut a, cow);
        } else {
            hurt_player(a.world(), player, &hit(cow, 1.0));
        }
        a.ticks(waits);
        assert_eq!(target(&mut a, wolf), None, "it sits");
        pets::set_sitting(a.world(), wolf, false);
        a.ticks(3);
        let joined = target(&mut a, wolf) == Some(cow);
        assert_eq!(joined, joins, "owner hits {owner_hits}, after {waits}");
    }
}

/// `follow_owner`: from 16 cells off a pet walks, from 17, and from 12 on both
/// axes, it teleports at once, exactly 4 blocks off and on the owner's level;
/// one with no way out teleports from nearer. A dead owner is followed, one who
/// spectates is not.
#[test]
fn a_pet_walks_where_it_finds_a_way_and_teleports_where_it_does_not() {
    let start = DVec3::new(-10.5, SURFACE, -10.5);
    for (off, walled, mode, teleports) in [
        ((16.0, 0.0), false, GameMode::Creative, Some(false)),
        ((17.0, 0.0), false, GameMode::Creative, Some(true)),
        ((11.0, 11.0), false, GameMode::Creative, Some(false)),
        ((12.0, 12.0), false, GameMode::Creative, Some(true)),
        ((12.0, 0.0), true, GameMode::Creative, Some(true)),
        ((17.0, 0.0), false, GameMode::Spectator, None),
    ] {
        let mut a = yard(63, GameMode::Creative);
        let wolf = pet_wolf(&mut a, start);
        a.world().get_mut::<Position>(wolf).unwrap().0 = start;
        if walled {
            let cell = start.floor().as_ivec3();
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                for up in 0..3 {
                    a.set_block(cell + side + IVec3::Y * up, "minecraft:glass");
                }
            }
            a.set_block(cell + IVec3::Y * 2, "minecraft:glass");
        }
        let owner = start + DVec3::new(off.0, 0.0, off.1);
        let player = a.player;
        a.world().entity_mut(player).insert(mode);
        a.move_player(owner);
        let mut before = a.feet(wolf);
        let mut landed = None;
        for _ in 0..30 {
            a.ticks(1);
            let feet = a.feet(wolf);
            if landed.is_none() && feet.distance(before) > 2.0 {
                landed = Some(feet);
            }
            before = feet;
        }
        let case = format!("{off:?} walled {walled}");
        match teleports {
            Some(true) => {
                let at = landed.unwrap_or_else(|| panic!("{case}: it walks")) - owner;
                assert!(
                    (at.x.abs().max(at.z.abs()) - 4.0).abs() < 0.2,
                    "{case}: {at}"
                );
                assert_eq!(at.y, 0.0, "{case}");
            }
            Some(false) => {
                assert_eq!(landed, None, "{case}");
                assert!(before.distance(start) > 1.0, "{case}: it stays");
            }
            None => assert!(before.distance(start) < 0.5, "{case}: it comes"),
        }
    }
}
