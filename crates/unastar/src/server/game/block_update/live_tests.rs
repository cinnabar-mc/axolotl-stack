//! Coral, scaffolding, spikes, anvils and the blocks actors stand on in a
//! running server: the measured cells of `data/measured/block_updates/` tick by
//! tick, and our own rules where BDS is not measured.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use serde_json::json;
use unastar_data::game_rules::GameRuleValue;

use super::tests::{describe, rows, state};
use super::{coral, scaffold};
use crate::ecs::events::ServerEvent;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ArmourInventory, DroppedItem, FallingBlock, Health, ItemEntityStack, PlayerInput, PlayerState,
    Position,
};
use crate::entity::systems::BlockSource;
use crate::server::game::blocks::{
    commit_block_event, destroy_block, layer_at, set_block, set_block_by_command, write_block,
};
use crate::server::game::capture_replay::{FEET, Replay};
use crate::server::game::chunk_work::events::BlockEvents;
use crate::world::chunk::blocks::{AIR, STONE, WATER};
use crate::world::ecs::ChunkData;
use crate::world::rules::{Difficulty, GameRules};

/// The cell a scenario plays in, four blocks from the player.
const CELL: IVec3 = IVec3::new(4, -60, 2);

/// The sides of the stone shell of `support.json`, in the order they go.
const SHELL: [(&str, IVec3); 6] = [
    ("east", IVec3::X),
    ("west", IVec3::NEG_X),
    ("south", IVec3::Z),
    ("north", IVec3::NEG_Z),
    ("up", IVec3::Y),
    ("down", IVec3::NEG_Y),
];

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
    world.insert_resource(BlockEvents::default());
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
    let own = *crate::world::chunk::blocks::FLOWING_WATER;
    assert_eq!(layer_at(h.world(), CELL), Some(own));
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

/// Live and dead coral plants in a stone shell whose sides go one at a time
/// (`support.json`): they die, and break off their floor, at the removal BDS
/// saw it, five ticks after the change that did it.
#[test]
fn coral_plants_lose_their_floor_like_bds() {
    let mut backward = SHELL;
    backward.reverse();
    let mut h = server();
    let mut compared = 0;
    for row in rows("support") {
        let block = row[0].as_str().unwrap();
        if !block.ends_with("_coral") {
            continue;
        }
        for (order, measured) in [(SHELL, &row[3]), (backward, &row[4])] {
            clear(&mut h, CELL);
            for (_, side) in SHELL {
                write_block(h.world(), CELL + side, *STONE, false);
            }
            set_block(h.world(), CELL, state(block, &row[1]), false);
            ticks(&mut h, 1);
            let mut changed = None;
            for (side, at) in order {
                set_block(h.world(), CELL + at, *AIR, false);
                ticks(&mut h, 2);
                let left = name(&mut h, CELL);
                if changed.is_none() && left != block {
                    changed = Some((side, left));
                }
            }
            let (side, left) = changed.expect("it goes with its floor");
            assert_eq!(measured[0], side, "{row}");
            assert_eq!(measured[1], left, "{row}");
            compared += 1;
        }
    }
    assert_eq!(compared, 20);
}

/// Every measured state of scaffolding in a stone shell whose sides go one at a
/// time (`support.json`): what is stored when it is set, the side that brings it
/// down, and whether it breaks into its item or falls.
#[test]
fn scaffolding_loses_its_hold_like_bds() {
    let mut backward = SHELL;
    backward.reverse();
    let mut h = server();
    let mut compared = 0;
    for row in rows("support") {
        let block = "minecraft:scaffolding";
        if row[0] != block {
            continue;
        }
        for (order, measured) in [(SHELL, &row[3]), (backward, &row[4])] {
            clear(&mut h, CELL);
            for (_, side) in SHELL {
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
    // What built it is told by the end of the tick.
    ticks(&mut h, 1);
    h.drain();
    set_block(h.world(), root, *AIR, false);
    let world = h.world();
    assert_eq!(world.query::<&FallingBlock>().iter(world).count(), 3);
    // Each spike that left is named with the block it left (message 1).
    ticks(&mut h, 1);
    let left: usize = h
        .drain()
        .iter()
        .map(|packet| match packet {
            McpePacketData::UpdateBlockSyncedPacket(one) => {
                usize::from(one.actor_sync_message == 1)
            }
            McpePacketData::UpdateSubChunkBlocksPacket(many) => many
                .blocks_changed
                .blocks_changed_standards
                .iter()
                .filter(|block| block.sync_message_message == 1)
                .count(),
            _ => 0,
        })
        .sum();
    assert_eq!(left, 3);
    ticks(&mut h, 39);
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

/// The anvil of old worlds lands on a mob as hard as another, and the first time it wears
/// it is gone.
#[test]
fn a_legacy_anvil_hurts_a_mob_and_breaks() {
    use crate::entity::components::Health;
    use crate::entity::mob::ai::MobBrain;
    use crate::entity::mob::{SpawnCause, spawn_mob};
    let mut h = server();
    let legacy = "minecraft:deprecated_anvil";
    let feet = CELL.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let cow = spawn_mob(h.world(), "minecraft:cow", feet, 0.0, SpawnCause::Spawned).unwrap();
    h.world().entity_mut(cow).remove::<MobBrain>();
    h.world().entity_mut(cow).insert(Health::new(10_000.0));
    let mut left = 10_000.0;
    for _ in 0..200 {
        clear(&mut h, CELL);
        h.world().get_mut::<Position>(cow).unwrap().0 = feet;
        let anvil = state(legacy, &json!({}));
        set_block(h.world(), CELL + IVec3::Y * 4, anvil, false);
        ticks(&mut h, 40);
        let health = h.world().get::<Health>(cow).unwrap().current;
        assert_eq!(health, left - 6.0, "2 for each block after the first");
        left = health;
        match name(&mut h, CELL).as_ref() {
            "minecraft:air" => return,
            landed => assert_eq!(landed, legacy),
        }
    }
    panic!("it never wore");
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

/// Store `state` at `pos` alone, with nothing in its liquid layer, as the
/// Bedrock-style generator leaves its water plants.
fn store_dry(h: &mut Replay, pos: IVec3, state: u32) {
    let world = h.world();
    let chunk = crate::server::game::block_actors::chunk_entity(world, pos).unwrap();
    let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
    let (x, z) = ((pos.x & 15) as u8, (pos.z & 15) as u8);
    data.inner.set_block(x, pos.y as i16, z, state);
}

/// What stood in water leaves water, also where the generator wrote none under
/// it: a kelp column whose foot a player breaks, and each of the others broken.
#[test]
fn water_plants_leave_water_where_the_generator_wrote_none() {
    let mut h = server();
    let foot = IVec3::new(2, -60, 0);
    clear(&mut h, foot);
    let kelp = state("minecraft:kelp", &json!({}));
    for up in 0..4 {
        store_dry(&mut h, foot + IVec3::Y * up, kelp);
    }
    let broken = ServerEvent::BlockBreak {
        entity: h.player,
        player_id: String::new(),
        position: (foot.x, foot.y, foot.z),
        block_id: kelp,
    };
    commit_block_event(h.world(), &broken);
    for up in 0..4 {
        assert_eq!(
            name(&mut h, foot + IVec3::Y * up),
            "minecraft:water",
            "{up}"
        );
    }
    for (block, states) in [
        ("minecraft:seagrass", json!({})),
        ("minecraft:sea_pickle", json!({"dead_bit": false})),
        ("minecraft:tube_coral_fan", json!({})),
    ] {
        clear(&mut h, CELL);
        store_dry(&mut h, CELL, state(block, &states));
        destroy_block(h.world(), CELL);
        assert_eq!(name(&mut h, CELL), "minecraft:water", "{block}");
    }
    // Scaffolding set into water has it in its layer.
    clear(&mut h, CELL);
    write_block(h.world(), CELL, *WATER, false);
    let scaffolding = state("minecraft:scaffolding", &json!({"stability_check": true}));
    set_block(h.world(), CELL, scaffolding, false);
    set_block(h.world(), CELL - IVec3::Y, *AIR, false);
    ticks(&mut h, scaffold::CHECK_TICKS);
    assert_eq!(name(&mut h, CELL), "minecraft:water");
}

/// Water beside a plant that pops far from the change that brought it down
/// flows into its place.
#[test]
fn water_flows_into_the_cells_that_popped() {
    let mut h = server();
    clear(&mut h, CELL);
    let vines = state(
        "minecraft:twisting_vines",
        &json!({"twisting_vines_age": 1}),
    );
    for up in 0..3 {
        write_block(h.world(), CELL + IVec3::Y * up, vines, false);
    }
    let top = CELL + IVec3::Y * 2;
    for down in 1..=2 {
        write_block(h.world(), top + IVec3::X - IVec3::Y * down, *STONE, false);
    }
    write_block(h.world(), top + IVec3::X, *WATER, false);
    ticks(&mut h, 10);
    assert_eq!(name(&mut h, top), "minecraft:twisting_vines");
    destroy_block(h.world(), CELL);
    assert_eq!(name(&mut h, top), "minecraft:air");
    ticks(&mut h, 10);
    assert_eq!(name(&mut h, top), "minecraft:water");
}

/// A reef and a small dripleaf of the Bedrock-style generator, under still water
/// with nothing in their liquid layers: when one coral breaks, the water it wakes
/// leaves the others standing and closes over its place.
#[test]
fn a_reef_without_a_water_layer_outlives_a_change() {
    let mut h = server();
    clear(&mut h, CELL);
    for (x, z) in (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))) {
        let rim = i32::abs(x) == 2 || i32::abs(z) == 2;
        for y in 0..3 {
            let block = if rim { *STONE } else { *WATER };
            write_block(h.world(), CELL + IVec3::new(x, y, z), block, false);
        }
    }
    let plant = |name: &str| state(name, &json!({}));
    let upper = state(
        "minecraft:small_dripleaf_block",
        &json!({"upper_block_bit": true}),
    );
    let reef = [
        (IVec3::X, plant("minecraft:brain_coral")),
        (IVec3::NEG_X, plant("minecraft:bubble_coral")),
        (IVec3::NEG_Z, plant("minecraft:fire_coral")),
        (IVec3::Z, plant("minecraft:small_dripleaf_block")),
        (IVec3::new(0, 1, 1), upper),
    ];
    store_dry(&mut h, CELL, plant("minecraft:tube_coral"));
    for (at, block) in reef {
        store_dry(&mut h, CELL + at, block);
    }
    destroy_block(h.world(), CELL);
    ticks(&mut h, 40);
    for (at, block) in reef {
        let left = h.world().block_at(CELL + at).unwrap();
        assert_eq!(describe(left), describe(block), "{at}");
    }
    assert_eq!(name(&mut h, CELL), "minecraft:water");
    assert_eq!(value(&mut h, CELL, "liquid_depth"), "0");
}

/// Viewers hear that the water of a block a player breaks left the liquid layer.
#[test]
fn breaking_a_waterlogged_block_empties_its_layer_for_viewers() {
    let mut h = server();
    let at = IVec3::new(2, -60, 0);
    let fence = state("minecraft:oak_fence", &json!({}));
    write_block(h.world(), at, *WATER, false);
    set_block(h.world(), at, fence, false);
    assert_eq!(layer_at(h.world(), at), Some(*WATER));
    let fence = h.world().block_at(at).unwrap();
    h.drain();
    let broken = ServerEvent::BlockBreak {
        entity: h.player,
        player_id: String::new(),
        position: (at.x, at.y, at.z),
        block_id: fence,
    };
    commit_block_event(h.world(), &broken);
    assert_eq!(name(&mut h, at), "minecraft:water");
    let air = crate::server::game::types::block_network_ids(h.world()).to_wire(*AIR);
    let emptied = h.drain().into_iter().any(|packet| match packet {
        McpePacketData::UpdateBlockPacket(update) => {
            let to = &update.block_position;
            (to.x, to.y, to.z) == (at.x, at.y, at.z)
                && update.layer == 1
                && update.block_runtime_id == air
        }
        _ => false,
    });
    assert!(emptied, "no update of the liquid layer");
}

/// Armour takes its share of a falling tip.
#[test]
fn armour_softens_a_falling_spike() {
    let mut h = server();
    let cell = FEET.floor().as_ivec3();
    let full = health(&mut h);
    let player = h.player;
    let chestplate = crate::item::test_support::stack("minecraft:diamond_chestplate", 1);
    let mut armour = h.world().get_mut::<ArmourInventory>(player).unwrap();
    armour.set_chestplate(chestplate).unwrap();
    let root = hang_spikes(&mut h, cell);
    set_block(h.world(), root, *AIR, false);
    ticks(&mut h, 40);
    let lost = full - health(&mut h);
    assert!(lost > 0.0 && lost < 6.0, "{lost}");
}

/// A leaf whose planned tick a restart dropped comes back up: a flat one at a
/// change beside it, one left halfway under the next player.
#[test]
fn a_leaf_left_tilted_comes_back_up() {
    let mut h = server();
    let leaf = FEET.floor().as_ivec3();
    let soil = state("minecraft:grass_block", &json!({}));
    set_block(h.world(), leaf - IVec3::Y, soil, false);
    let tilted = |tilt: &str| {
        state(
            "minecraft:big_dripleaf",
            &json!({"big_dripleaf_head": true, "big_dripleaf_tilt": tilt}),
        )
    };
    let tilt = |h: &mut Replay| value(h, leaf, "big_dripleaf_tilt");
    write_block(h.world(), leaf, tilted("full_tilt"), false);
    ticks(&mut h, 110);
    assert_eq!(tilt(&mut h), "full_tilt", "nothing touched it");
    set_block(h.world(), leaf + IVec3::X, *STONE, false);
    ticks(&mut h, 100);
    assert_eq!(tilt(&mut h), "none");

    write_block(h.world(), leaf, tilted("partial_tilt"), false);
    let player = h.player;
    let on_leaf = FEET + DVec3::Y * (0.8125 + PLAYER_EYE_HEIGHT);
    h.world().get_mut::<Position>(player).unwrap().0 = on_leaf;
    h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = true;
    ticks(&mut h, 1);
    h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = false;
    ticks(&mut h, 10);
    assert_eq!(tilt(&mut h), "full_tilt");
    ticks(&mut h, 100);
    assert_eq!(tilt(&mut h), "none");
}

/// A column a hundred blocks long does not become a hundred actors at once, and
/// a field of scaffolding without its floor comes down with the hundred checks its
/// chunks do in a tick, of which a block may ask for several.
#[test]
fn long_columns_and_large_scaffolds_come_down_over_several_ticks() {
    let mut h = server();
    let root = CELL + IVec3::Y * 110;
    let middle = state(
        "minecraft:pointed_dripstone",
        &json!({"hanging": true, "dripstone_thickness": "middle"}),
    );
    write_block(h.world(), root, *STONE, false);
    let segments = (1..=100).map(|down| root - IVec3::Y * down);
    for at in segments.clone() {
        write_block(h.world(), at, middle, false);
    }
    set_block(h.world(), root, *AIR, false);
    let world = h.world();
    assert_eq!(world.query::<&FallingBlock>().iter(world).count(), 64);
    ticks(&mut h, 2);
    for at in segments {
        assert_eq!(name(&mut h, at), "minecraft:air", "{at}");
    }

    let block = "minecraft:scaffolding";
    // As far from what held them as scaffolding gets: all go at one check.
    let checked = state(block, &json!({"stability": 6, "stability_check": true}));
    let field = (0..17).flat_map(|x| (0..17).map(move |z| IVec3::new(x, 0, z)));
    for at in field.clone() {
        write_block(h.world(), at, checked, false);
    }
    for at in field {
        scaffold::changed(h.world(), at);
    }
    // Those a neighbour woke are looked at a tick before those that were set.
    h.tick();
    let mut before = 0;
    let mut took = 0;
    while before < 17 * 17 {
        let now = dropped(&mut h, block);
        // One chunk has 256 of them, three have the other 33.
        assert!(now - before <= 100 + 33, "{before} to {now}");
        assert!(took < 40, "{now} came down");
        before = now;
        took += 1;
        h.tick();
    }
    assert!(took > 2, "all at once");
}

/// Vines that hang from the vine above them go with it, down to the last; a side that
/// has a block of its own stays.
#[test]
fn a_hanging_vine_goes_with_the_one_it_hangs_from() {
    let mut h = server();
    clear(&mut h, CELL);
    // South, 1, and west, 2.
    let vine = |bits: i32| state("minecraft:vine", &json!({"vine_direction_bits": bits}));
    let at = |down: i32| CELL + IVec3::Y * (3 - down);
    write_block(h.world(), at(0) + IVec3::Z, *STONE, false);
    write_block(h.world(), at(0) + IVec3::NEG_X, *STONE, false);
    write_block(h.world(), at(1) + IVec3::NEG_X, *STONE, false);
    for down in 0..=3 {
        write_block(h.world(), at(down), vine(3), false);
    }
    destroy_block(h.world(), at(0));
    ticks(&mut h, 4);
    let left = |h: &mut Replay, down: i32| h.world().block_at(at(down)).unwrap();
    assert_eq!(
        left(&mut h, 1),
        vine(2),
        "its own block holds its west side"
    );
    for down in 2..=3 {
        assert_eq!(
            left(&mut h, down),
            vine(2),
            "it hangs from the west side above"
        );
    }
    destroy_block(h.world(), at(1));
    ticks(&mut h, 4);
    for down in 2..=3 {
        assert_eq!(name(&mut h, at(down)), "minecraft:air", "{down} below");
    }
}
