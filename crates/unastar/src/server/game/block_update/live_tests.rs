//! Coral, scaffolding, spikes, anvils and the blocks actors stand on in a
//! running server: the measured cells of `data/measured/block_updates/` tick by
//! tick, and our own rules where BDS is not measured.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde_json::json;
use unastar_data::game_rules::GameRuleValue;

use super::tests::{describe, rows, state};
use super::{coral, scaffold};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    DroppedItem, FallingBlock, Health, ItemEntityStack, PlayerInput, PlayerState, Position,
};
use crate::entity::systems::BlockSource;
use crate::server::game::block_use::ScheduledBlocks;
use crate::server::game::blocks::{layer_at, set_block, set_block_by_command, write_block};
use crate::server::game::capture_replay::{FEET, Replay};
use crate::world::chunk::blocks::{AIR, STONE, WATER};
use crate::world::rules::{Difficulty, GameRules};

/// The cell a scenario plays in, four blocks from the player.
const CELL: IVec3 = IVec3::new(4, -60, 2);

/// A server on a stone floor at y = -61 where nothing happens by itself.
fn server() -> Replay {
    let mut h = Replay::with_difficulty(Difficulty::Easy);
    let mut rules = h.world().resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.natural_regeneration = false;
    rules
        .set_value("randomtickspeed", GameRuleValue::Int(0))
        .expect("randomtickspeed is a game rule");
    h
}

/// Put the floor and the air around `cell` back, without the actors and the
/// checks the last scenario left.
fn clear(h: &mut Replay, cell: IVec3) {
    let world = h.world();
    for x in -2..=2 {
        for y in -2..=5 {
            for z in -2..=2 {
                let floor = if y < 0 { *STONE } else { *AIR };
                // Air over a block holding water leaves the water: once more.
                for _ in 0..2 {
                    write_block(world, cell + IVec3::new(x, y, z), floor, false);
                }
            }
        }
    }
    let left: Vec<Entity> = world
        .query_filtered::<Entity, Or<(With<DroppedItem>, With<FallingBlock>)>>()
        .iter(world)
        .collect();
    for entity in left {
        world.despawn(entity);
    }
    world.remove_resource::<ScheduledBlocks>();
}

fn ticks(h: &mut Replay, count: u64) {
    for _ in 0..count {
        h.tick();
    }
}

fn name(h: &mut Replay, pos: IVec3) -> String {
    let world = h.world();
    let state = world.block_at(pos).expect("a loaded column");
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id.clone()
}

/// The value of `property` of the block at `pos`, as text.
fn value(h: &mut Replay, pos: IVec3, property: &str) -> String {
    let state = h.world().block_at(pos).expect("a loaded column");
    let described = describe(state);
    let start = described.find(&format!("{property}=")).expect(property) + property.len() + 1;
    described[start..]
        .split([',', ']'])
        .next()
        .unwrap()
        .to_owned()
}

/// How many of `item` lie around.
fn dropped(h: &mut Replay, item: &str) -> u64 {
    let world = h.world();
    world
        .query_filtered::<&ItemEntityStack, With<DroppedItem>>()
        .iter(world)
        .filter(|stack| stack.0.item_id() == item)
        .map(|stack| u64::from(stack.0.count))
        .sum()
}

fn coral_state(kind: &str, form: &str) -> u32 {
    let states = match form {
        "fan" => json!({"coral_fan_direction": 0}),
        "wall_fan" => json!({"coral_direction": 0}),
        _ => json!({}),
    };
    let block = match form {
        "plant" => format!("minecraft:{kind}_coral"),
        form => format!("minecraft:{kind}_coral_{form}"),
    };
    state(&block, &states)
}

/// Every coral plant, floor fan and wall fan of `coral_death.json`, in the open
/// and over water, and of `coral_water.json`, set by `/setblock` with and
/// without a change beside it: what BDS found there at the end.
#[test]
fn coral_plants_and_fans_live_and_die_like_bds() {
    let mut h = server();
    let mut compared = 0;
    for row in rows("coral_death") {
        let (kind, cell) = (row[0].as_str().unwrap(), row[1].as_str().unwrap());
        // Blocks take longer: `placement_capture_tests`.
        if cell.starts_with("block") || row[2] != 0 {
            continue;
        }
        let form = cell.trim_end_matches("_over_water");
        clear(&mut h, CELL);
        if cell == "wall_fan" {
            write_block(h.world(), CELL + IVec3::X, *STONE, false);
        } else if cell != form {
            write_block(h.world(), CELL - IVec3::Y, *WATER, false);
        }
        set_block(h.world(), CELL, coral_state(kind, form), false);
        ticks(&mut h, 12);
        assert_eq!(name(&mut h, CELL), row[4], "{kind} {cell}");
        compared += 1;
    }
    assert_eq!(compared, 30);
    for row in rows("coral_water") {
        let (kind, cell) = (row[0].as_str().unwrap(), row[1].as_str().unwrap());
        let (form, how) = cell.split_once('_').unwrap();
        if form == "block" {
            continue;
        }
        clear(&mut h, CELL);
        set_block_by_command(h.world(), CELL, coral_state(kind, form));
        ticks(&mut h, 8);
        if how == "setblock_then_neighbour" {
            assert_eq!(name(&mut h, CELL), row[3], "{kind} {cell} before");
            set_block(h.world(), CELL + IVec3::X, *STONE, false);
        }
        ticks(&mut h, 10);
        assert_eq!(name(&mut h, CELL), row[5], "{kind} {cell}");
        compared += 1;
    }
    assert_eq!(compared, 50);
}

/// The coral plants of `coral_timing.json` die at BDS's tick after a stone is
/// set beside them.
#[test]
fn coral_plants_die_at_the_measured_tick() {
    let mut h = server();
    let mut compared = 0;
    for row in rows("coral_timing") {
        if row[1] != "plant_neighbour" {
            continue;
        }
        let kind = row[0].as_str().unwrap();
        clear(&mut h, CELL);
        set_block_by_command(h.world(), CELL, coral_state(kind, "plant"));
        ticks(&mut h, 20);
        set_block(h.world(), CELL + IVec3::X, *STONE, false);
        for change in row[3].as_array().unwrap().windows(2) {
            let [from, to] = [&change[0], &change[1]].map(|read| read[0].as_u64().unwrap());
            ticks(&mut h, to - from - 1);
            assert_eq!(name(&mut h, CELL), change[0][1], "{kind} before {to}");
            ticks(&mut h, 1);
            assert_eq!(name(&mut h, CELL), change[1][1], "{kind} at {to}");
            compared += 1;
        }
    }
    assert_eq!(compared, 5);
}

/// A live fan has its water with it and dies once a bucket took that; the dead
/// fan keeps the way it lay.
#[test]
fn a_coral_fan_dies_without_its_water() {
    let mut h = server();
    clear(&mut h, CELL);
    let fan = state(
        "minecraft:tube_coral_fan",
        &json!({"coral_fan_direction": 1}),
    );
    set_block_by_command(h.world(), CELL, fan);
    assert_eq!(layer_at(h.world(), CELL), Some(*WATER));
    assert!(crate::server::game::liquids::take_source(h.world(), CELL).is_some());
    ticks(&mut h, coral::PLANT_TICKS - 1);
    assert_eq!(h.world().block_at(CELL), Some(fan));
    ticks(&mut h, 1);
    let dead = state(
        "minecraft:dead_tube_coral_fan",
        &json!({"coral_fan_direction": 1}),
    );
    assert_eq!(h.world().block_at(CELL), Some(dead));
}

/// Every measured state of scaffolding in a stone shell whose sides go one at a
/// time (`support.json`): what is stored when it is set, the side that brings it
/// down, and whether it breaks into its item or falls.
#[test]
fn scaffolding_loses_its_hold_like_bds() {
    let shell = [
        ("east", IVec3::X),
        ("west", IVec3::NEG_X),
        ("south", IVec3::Z),
        ("north", IVec3::NEG_Z),
        ("up", IVec3::Y),
        ("down", IVec3::NEG_Y),
    ];
    let mut backward = shell;
    backward.reverse();
    let mut h = server();
    let mut compared = 0;
    for row in rows("support") {
        let block = "minecraft:scaffolding";
        if row[0] != block {
            continue;
        }
        for (order, measured) in [(shell, &row[3]), (backward, &row[4])] {
            clear(&mut h, CELL);
            for (_, side) in shell {
                write_block(h.world(), CELL + side, *STONE, false);
            }
            set_block(h.world(), CELL, state(block, &row[1]), false);
            ticks(&mut h, 1);
            let stored = h.world().block_at(CELL).unwrap();
            assert_eq!(describe(stored), describe(state(block, &row[2])), "{row}");
            let mut gone = None;
            for (name_of_side, side) in order {
                set_block(h.world(), CELL + side, *AIR, false);
                ticks(&mut h, 2);
                if gone.is_none() && name(&mut h, CELL) != block {
                    gone = Some(name_of_side);
                }
            }
            assert_eq!(gone, measured[0].as_str(), "{row}");
            let items: u64 = measured[2]
                .as_array()
                .unwrap()
                .iter()
                .map(|stack| stack[2].as_u64().unwrap())
                .sum();
            assert_eq!(dropped(&mut h, block), items, "{row}");
            compared += 1;
        }
    }
    assert_eq!(compared, 18);
}

/// Scaffolding reaches six blocks out from its column; a seventh falls to the
/// floor, and without the column's foot everything comes down as items.
#[test]
fn scaffolding_reaches_six_blocks_and_comes_down_with_its_foot() {
    let mut h = server();
    let foot = IVec3::new(-4, -60, 3);
    let block = state("minecraft:scaffolding", &json!({}));
    set_block(h.world(), foot, block, false);
    let arm = |out: i32| foot + IVec3::new(out, 1, 0);
    for out in 0..=scaffold::UNHELD {
        set_block(h.world(), arm(out), block, false);
    }
    ticks(&mut h, scaffold::CHECK_TICKS);
    for out in 0..scaffold::UNHELD {
        assert_eq!(value(&mut h, arm(out), "stability"), out.to_string());
        assert_eq!(value(&mut h, arm(out), "stability_check"), "true");
    }
    assert_eq!(name(&mut h, arm(scaffold::UNHELD)), "minecraft:air");
    ticks(&mut h, 20);
    let landed = arm(scaffold::UNHELD) - IVec3::Y;
    assert_eq!(name(&mut h, landed), "minecraft:scaffolding");
    assert_eq!(value(&mut h, landed, "stability"), "0");

    set_block(h.world(), foot, *AIR, false);
    let standing = |h: &mut Replay| {
        (0..scaffold::UNHELD).any(|out| name(h, arm(out)) == "minecraft:scaffolding")
    };
    for _ in 0..400 {
        if !standing(&mut h) {
            break;
        }
        h.tick();
    }
    assert!(!standing(&mut h), "it all came down");
    assert_eq!(dropped(&mut h, "minecraft:scaffolding"), 7);
}

/// What a plant leaves when it loses its hold is what BDS found in the cell
/// (`support.json`): nothing of a chorus flower, one kelp.
#[test]
fn plants_that_lose_their_hold_leave_what_bds_found() {
    let mut h = server();
    for (block, holder) in [
        ("minecraft:chorus_flower", "minecraft:end_stone"),
        ("minecraft:kelp", "minecraft:stone"),
    ] {
        let measured = rows("support")
            .into_iter()
            .find(|row| row[0] == block)
            .unwrap();
        clear(&mut h, CELL);
        let floor = CELL - IVec3::Y;
        write_block(h.world(), floor, state(holder, &json!({})), false);
        set_block(h.world(), CELL, state(block, &measured[1]), false);
        ticks(&mut h, 2);
        assert_eq!(name(&mut h, CELL), block);
        set_block(h.world(), floor, *AIR, false);
        assert_ne!(name(&mut h, CELL), block);
        let items = measured[4][2].as_array().unwrap().len() as u64;
        assert_eq!(dropped(&mut h, block), items, "{block}");
    }
}

/// A column of three spikes hanging under a stone over `cell`, its tip two
/// blocks above the floor.
fn hang_spikes(h: &mut Replay, cell: IVec3) -> IVec3 {
    let root = cell + IVec3::Y * 5;
    set_block(h.world(), root, *STONE, false);
    let tip = state(
        "minecraft:pointed_dripstone",
        &json!({"hanging": true, "dripstone_thickness": "tip"}),
    );
    for down in 1..=3 {
        set_block(h.world(), root - IVec3::Y * down, tip, false);
    }
    let thickness = [1, 2, 3].map(|down| value(h, root - IVec3::Y * down, "dripstone_thickness"));
    assert_eq!(thickness, ["base", "frustum", "tip"]);
    root
}

/// A hanging column falls whole once its root goes and breaks into its items.
#[test]
fn a_hanging_column_falls_and_breaks() {
    let mut h = server();
    clear(&mut h, CELL);
    let root = hang_spikes(&mut h, CELL);
    set_block(h.world(), root, *AIR, false);
    let world = h.world();
    assert_eq!(world.query::<&FallingBlock>().iter(world).count(), 3);
    ticks(&mut h, 40);
    let world = h.world();
    assert_eq!(world.query::<&FallingBlock>().iter(world).count(), 0);
    for up in 0..=5 {
        assert_eq!(name(&mut h, CELL + IVec3::Y * up), "minecraft:air");
    }
    assert_eq!(dropped(&mut h, "minecraft:pointed_dripstone"), 3);
}

fn health(h: &mut Replay) -> f32 {
    let player = h.player;
    h.world().get::<Health>(player).unwrap().current
}

/// What lands on a player: sand does nothing, an anvil deals 2 for each block
/// after the first and the tip of a spike 6.
#[test]
fn anvils_and_spikes_hurt_who_they_land_on() {
    let mut h = server();
    let cell = FEET.floor().as_ivec3();
    let full = health(&mut h);
    for (block, damage) in [("minecraft:sand", 0.0), ("minecraft:anvil", 6.0)] {
        clear(&mut h, cell);
        set_block(
            h.world(),
            cell + IVec3::Y * 4,
            state(block, &json!({})),
            false,
        );
        ticks(&mut h, 40);
        assert_eq!(health(&mut h), full - damage, "{block}");
        let landed = name(&mut h, cell);
        assert!(
            landed == block || landed == "minecraft:chipped_anvil",
            "{block} landed as {landed}"
        );
    }
    clear(&mut h, cell);
    let root = hang_spikes(&mut h, cell);
    set_block(h.world(), root, *AIR, false);
    ticks(&mut h, 40);
    assert_eq!(health(&mut h), full - 12.0, "the tip fell two blocks");
}

/// A leaf under a player shakes, tilts, drops flat and comes back up, each
/// stage for its time.
#[test]
fn a_big_dripleaf_tilts_under_a_player() {
    let mut h = server();
    let leaf = FEET.floor().as_ivec3();
    let soil = state("minecraft:grass_block", &json!({}));
    set_block(h.world(), leaf - IVec3::Y, soil, false);
    let head = state(
        "minecraft:big_dripleaf",
        &json!({"big_dripleaf_head": true}),
    );
    set_block(h.world(), leaf, head, false);
    let tilt = |h: &mut Replay| value(h, leaf, "big_dripleaf_tilt");
    ticks(&mut h, 2);
    assert_eq!(tilt(&mut h), "none", "nobody stands on it");

    let player = h.player;
    let on_leaf = FEET + DVec3::Y * (0.9375 + PLAYER_EYE_HEIGHT);
    h.world().get_mut::<Position>(player).unwrap().0 = on_leaf;
    h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = true;
    ticks(&mut h, 1);
    h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = false;
    for (stage, lasts) in [("unstable", 10), ("partial_tilt", 10), ("full_tilt", 100)] {
        assert_eq!(tilt(&mut h), stage);
        ticks(&mut h, lasts - 1);
        assert_eq!(tilt(&mut h), stage, "lasts {lasts}");
        ticks(&mut h, 1);
    }
    assert_eq!(tilt(&mut h), "none");
}

/// Redstone ore lights under a player who walks on it, not under one who
/// sneaks.
#[test]
fn redstone_ore_lights_under_a_player() {
    let mut h = server();
    let ore = FEET.floor().as_ivec3() - IVec3::Y;
    let player = h.player;
    h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = true;
    for block in ["redstone_ore", "deepslate_redstone_ore"] {
        let dark = state(&format!("minecraft:{block}"), &json!({}));
        h.world().get_mut::<PlayerState>(player).unwrap().sneaking = true;
        set_block(h.world(), ore, dark, false);
        ticks(&mut h, 3);
        assert_eq!(h.world().block_at(ore), Some(dark));
        h.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
        ticks(&mut h, 1);
        assert_eq!(name(&mut h, ore), format!("minecraft:lit_{block}"));
    }
}
