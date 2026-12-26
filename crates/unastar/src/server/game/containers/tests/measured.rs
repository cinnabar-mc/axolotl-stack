//! Hoppers and composters beside what BDS 1.26.51 did with the same
//! (`unastar-data/data/measured/contraptions.json`).

use std::collections::BTreeMap;

use serde_json::Value;

use super::*;
use crate::server::game::blocks::block_at;

const TABLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../unastar-data/data/measured/contraptions.json"
));

/// Rows known to differ (`docs/research/differences-found.md`); one that agrees
/// again has to leave the list.
const DIFFERS: &[&str] = &[
    "hopper in the first column, item 8/16 from its middle",
    "hopper in the first column, item 9/16 from its middle",
    "hopper in the last column, item -9/16 from its middle",
    "hopper in the last column, item 8/16 from its middle",
    "hopper in the last column, item 9/16 from its middle",
    "hopper in the middle, item -9/16 from its middle",
    "hopper in the middle, item 8/16 from its middle",
    "hopper in the middle, item 9/16 from its middle",
];

/// Another floor beside the harness's: the one across the chunk's border.
fn neighbour(h: &mut Harness, x: i32) {
    let player = h.player;
    let mut chunk = Chunk::new(x, 0);
    for x in 0..16 {
        for z in 0..16 {
            chunk.set_block(x, 63, z, *crate::world::chunk::blocks::STONE);
        }
    }
    let world = h.world();
    let mut viewers = ChunkViewers::default();
    viewers.insert(player);
    let chunk = world
        .spawn((ChunkData::new(chunk), ChunkStateFlags::default(), viewers))
        .id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(x, 0), chunk);
}

/// An item that lies some sixteenths of a block from the middle of a hopper, in the
/// first, a middle and the last column of a chunk.
#[test]
fn hoppers_take_items_as_far_off_as_on_bds() {
    with_world(GameMode::Survival, |h| {
        neighbour(h, -1);
        neighbour(h, 1);
        let table: Value = serde_json::from_str(TABLE).expect("contraptions.json");
        let rows = &table["hopper: ticks until it has the item"];
        let mut wrong = BTreeMap::new();
        for (row, after) in rows.as_object().expect("rows") {
            let rest = row.strip_prefix("hopper in the ").expect("a hopper");
            let (column, off) = rest.split_once(", item ").expect("an item");
            let off: f64 = off
                .strip_suffix("/16 from its middle")
                .and_then(|off| off.parse().ok())
                .expect("sixteenths");
            let x = match column {
                "first column" => 0,
                "middle" => 8,
                "last column" => 15,
                other => panic!("{other}"),
            };
            let hopper = IVec3::new(x, 64, 8);
            let down = [("facing_direction", StateValue::Int(0))];
            h.place(hopper, "minecraft:hopper", &down);
            let middle = hopper.as_dvec3() + DVec3::new(0.5, 1.02, 0.5);
            let item = crate::entity::item_drop::spawn_item_drop(
                h.world(),
                middle + DVec3::X * (off / 16.0),
                stack("minecraft:stone", 1).into_slot(),
                None,
            )
            .expect("an item");
            h.tick(55);
            let took = !h.saved(hopper).items.item(0).unwrap().is_empty();
            if took == after.is_null() {
                wrong.insert(row.as_str(), took);
            }
            if h.world().get_entity(item).is_ok() {
                h.world().despawn(item);
            }
            h.place(hopper, "minecraft:air", &[]);
        }
        let wrong: Vec<_> = wrong.keys().copied().collect();
        assert_eq!(wrong, DIFFERS, "the rows that differ from BDS");
    });
}

/// A full composter over a hopper: the bone meal goes where there is room, and
/// waits in the composter where there is none.
#[test]
fn a_full_composter_empties_into_a_hopper_with_room_alone() {
    with_world(GameMode::Survival, |h| {
        let (hopper, composter) = (IVec3::new(8, 64, 8), IVec3::new(8, 65, 8));
        for (held, last, left) in [
            (None, 0, 0),
            (Some("minecraft:stone"), 64, 8),
            (Some("minecraft:bone_meal"), 63, 0),
        ] {
            let down = [("facing_direction", StateValue::Int(0))];
            h.place(hopper, "minecraft:hopper", &down);
            for slot in 0..5 {
                let Some(held) = held else {
                    break;
                };
                let count = if slot == 4 { last } else { 64 };
                let item = stack(held, count).into_slot();
                assert!(command_set_container_slot(h.world(), hopper, slot, item));
            }
            let full = [("composter_fill_level", StateValue::Int(8))];
            h.place(composter, "minecraft:composter", &full);
            h.tick(75);
            let level = [("composter_fill_level", StateValue::Int(left))];
            let level = h.state("minecraft:composter", &level);
            let now = block_at(h.world(), composter.into());
            assert_eq!(now, Some(level), "over {held:?}");
            for at in [composter, hopper] {
                h.place(at, "minecraft:air", &[]);
            }
        }
    });
}
