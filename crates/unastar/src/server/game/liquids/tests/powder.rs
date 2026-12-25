//! Concrete powder and water, replayed against BDS 1.26.51
//! (`crates/unastar-data/data/measured/liquids/liquids_powder_*.json`): when
//! standing powder hardens, by the engine alone, and where falling powder
//! stops, in a running server.

use glam::IVec3;
use serde_json::Value;

use super::{Change, Skip, bds_trace, id, offset, replay, rows, running_server, state};
use crate::entity::systems::BlockSource;
use crate::server::game::blocks::{set_block, write_block};

/// The changes of the powder's cell: when, and to which block.
fn powder_cell(row: &Value, trace: &[Change]) -> Vec<(u64, String)> {
    let timeline = row[2]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step[0] == "timeline")
        .expect("a timeline");
    let cell = timeline[3]
        .as_array()
        .unwrap()
        .iter()
        .position(|at| offset(at) == IVec3::ZERO)
        .expect("the powder is watched");
    let mut changes: Vec<(u64, String)> = Vec::new();
    for (tick, at, block, _) in trace {
        if *at == cell && changes.last().is_none_or(|(_, last)| last != block) {
            changes.push((*tick, block.clone()));
        }
    }
    changes
}

/// Powder with water flowing in, set beside water, and beside waterlogged
/// blocks: it hardens in the same tick as BDS's or stays powder. Cells across
/// two chunks may be a tick off, by that tick's chunk order.
#[test]
fn standing_powder_hardens_when_bds_does() {
    let mut compared = 0;
    let mut wrong = Vec::new();
    for family in [
        "liquids_powder_flow",
        "liquids_powder_place",
        "liquids_powder_sealed",
    ] {
        for row in rows(family) {
            // The engine has no gravity checks; `falling_powder_...` runs it.
            if matches!(row[0][0].as_str(), Some("quiet_then_update" | "below")) {
                continue;
            }
            let (ours, spans) = match replay(&row, false) {
                Ok(replayed) => replayed,
                Err(Skip(_)) => continue,
            };
            let (ours, bds) = (
                powder_cell(&row, &ours),
                powder_cell(&row, &bds_trace(&row)),
            );
            let early = u64::from(spans);
            let same = ours.len() == bds.len()
                && ours
                    .iter()
                    .zip(&bds)
                    .all(|(a, b)| a.1 == b.1 && a.0.abs_diff(b.0) <= early);
            if !same {
                wrong.push(format!("{family} {}: BDS {bds:?}, ours {ours:?}", row[0]));
            }
            compared += 1;
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(compared > 50, "{compared} rows");
}

/// Where the cells' `base` is in the running server: on its floor.
const BASE: IVec3 = IVec3::new(8, 64, 8);

fn apply(world: &mut bevy_ecs::prelude::World, event: &Value) {
    let put = |world: &mut bevy_ecs::prelude::World, set: &[Value], update: bool| {
        let pos = BASE + offset(&set[0]);
        let block = state(set[1].as_str().unwrap(), &set[2]);
        if update {
            set_block(world, pos, block, false);
        } else {
            write_block(world, pos, block, false);
        }
    };
    let event = event.as_array().unwrap();
    match event[0].as_str().unwrap() {
        "build" => {
            for set in event[1].as_array().unwrap() {
                let set = set.as_array().unwrap();
                put(world, set, set[3] == true);
            }
        }
        "set" => put(world, &event[1..], event[4] == true),
        "setblock" => put(world, &event[1..], true),
        "fill" => {
            let (min, max) = (offset(&event[1]), offset(&event[2]));
            let block = state(event[3].as_str().unwrap(), &Value::Null);
            for x in min.x..=max.x {
                for y in min.y..=max.y {
                    for z in min.z..=max.z {
                        write_block(world, BASE + IVec3::new(x, y, z), block, false);
                    }
                }
            }
        }
        other => panic!("unknown event {other}"),
    }
}

/// The last block each watched position of the powder's column had on BDS.
fn left_by_bds(row: &Value, watch: &[IVec3]) -> Vec<(IVec3, String)> {
    let mut last: Vec<(IVec3, String)> = Vec::new();
    for (_, at, block, _) in bds_trace(row) {
        let at = watch[at];
        if at.x != 0 || at.z != 0 {
            continue;
        }
        match last.iter_mut().find(|(pos, _)| *pos == at) {
            Some(entry) => entry.1 = block,
            None => last.push((at, block)),
        }
    }
    last
}

/// Powder falling into pools and shafts, past water and onto the floor stops
/// where BDS's does, as concrete or as powder; powder set beside water with no
/// update hardens at its gravity check.
#[test]
fn falling_powder_stops_where_bds_does() {
    let quiet = |row: &Value| matches!(row[0][0].as_str(), Some("quiet_then_update" | "below"));
    let falling = ["liquids_powder_sink", "liquids_powder_land"]
        .into_iter()
        .flat_map(rows)
        .chain(rows("liquids_powder_flow").into_iter().filter(quiet))
        .chain(rows("liquids_powder_place").into_iter().filter(quiet));
    let mut compared = 0;
    let mut wrong = Vec::new();
    for row in falling {
        let (mut server, _rx) = running_server();
        server.tick();
        // The sweep's floor is more than one block thick.
        let ground = serde_json::json!(["fill", [-1, -4, -1], [1, -2, 1], "stone"]);
        apply(server.ecs.world_mut(), &ground);
        for step in row[2].as_array().unwrap() {
            match step[0].as_str().unwrap() {
                "wait" => {
                    for _ in 0..step[1].as_u64().unwrap() {
                        server.tick();
                    }
                }
                "timeline" => {
                    let watch: Vec<IVec3> =
                        step[3].as_array().unwrap().iter().map(offset).collect();
                    for tick in 0..step[1].as_u64().unwrap() {
                        for event in step[2].as_array().unwrap() {
                            if event[0].as_u64() == Some(tick) {
                                apply(server.ecs.world_mut(), &event[1]);
                            }
                        }
                        server.tick();
                    }
                    let world = server.ecs.world();
                    for (at, bds) in left_by_bds(&row, &watch) {
                        // The floor under the cells is another one here.
                        if at.y < 0 && !bds.contains("concrete") {
                            continue;
                        }
                        let ours = world.block_at(BASE + at).unwrap();
                        let ours = world.registry().get_by_runtime_id(ours).unwrap();
                        let ours = ours.string_id.trim_start_matches("minecraft:");
                        if ours != bds {
                            wrong.push(format!("{} {at}: BDS {bds}, ours {ours}", row[0]));
                        }
                    }
                }
                _ => apply(server.ecs.world_mut(), step),
            }
        }
        compared += 1;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(compared > 30, "{compared} rows");
}

/// Powder that hardens in the water it falls into becomes its block as any
/// falling block does: named with its actor, without a sound.
#[test]
fn powder_that_hardens_in_water_lands_like_any_block() {
    use jolyne::valentine::McpePacketData;
    let (mut server, mut rx) = running_server();
    server.tick();
    let world = server.ecs.world_mut();
    let pool = IVec3::new(5, 64, 5);
    // Two sources side by side, so that the powder has water beside it.
    for at in [pool, pool + IVec3::X] {
        set_block(world, at, id("minecraft:water"), false);
    }
    let powder = id("minecraft:white_concrete_powder");
    set_block(world, pool + IVec3::Y * 4, powder, false);
    while rx.try_recv().is_ok() {}
    let concrete = id("minecraft:white_concrete");
    let mut landed = 0;
    for _ in 0..60 {
        server.tick();
        while let Ok(packet) = rx.try_recv() {
            match packet.data {
                McpePacketData::UpdateBlockSyncedPacket(one) => {
                    landed += usize::from(one.actor_sync_message == 2);
                }
                McpePacketData::UpdateSubChunkBlocksPacket(many) => {
                    landed += many
                        .blocks_changed
                        .blocks_changed_standards
                        .iter()
                        .filter(|block| block.sync_message_message == 2)
                        .count();
                }
                McpePacketData::LevelSoundEventPacket(sound) => {
                    assert_ne!(&*sound.sound_event, "place");
                }
                _ => {}
            }
        }
    }
    let world = server.ecs.world();
    let stands = (0..3).any(|up| world.block_at(pool + IVec3::Y * up) == Some(concrete));
    assert!(stands, "no concrete in the pool");
    assert_eq!(landed, 1);
}
