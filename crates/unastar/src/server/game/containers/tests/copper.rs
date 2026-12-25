//! Copper chests of every age: the same container whatever ages, waxes or
//! scrapes it, one block type for both halves of a double chest.

use super::*;
use crate::entity::components::HeldSlot;
use crate::server::game::blocks::write_block;
use crate::server::game::capture_replay::records;
use crate::server::game::item_use::on_block::use_on_block;

const CHEST: IVec3 = IVec3::new(2, 64, 2);
const OTHER: IVec3 = IVec3::new(3, 64, 2);

/// Something done to a chest.
type Act = fn(&mut Harness);

/// Use `item` on the chest at `pos`, as a sneaking player does.
fn use_item(h: &mut Harness, pos: IVec3, item: &str) {
    h.give(0, item, 1);
    let player = h.player;
    *h.world().get_mut::<HeldSlot>(player).unwrap() = HeldSlot(0);
    assert!(use_on_block(h.world(), player, pos, 1), "{item}");
}

/// The chest at `pos` becomes one stage older, as a random tick writes it.
fn age(h: &mut Harness, pos: IVec3) {
    let world = h.world();
    let state = kind_at(world, pos).unwrap().1;
    let blocks = BlockRegistry::vanilla();
    let from = blocks.get_by_runtime_id(state).unwrap();
    let older = crate::server::game::copper::older(from.id).expect("ages");
    let next = blocks.get(older).unwrap().state_like(from, state);
    write_block(world, pos, next, false);
}

#[test]
fn a_copper_chest_keeps_its_items_as_it_ages_and_is_waxed_and_scraped() {
    with_world(GameMode::Survival, |h| {
        h.place(CHEST, "minecraft:copper_chest", &[north()]);
        let gold = stack("minecraft:gold_ingot", 33);
        assert!(command_set_container_slot(h.world(), CHEST, 11, gold));
        let steps: [(&str, Act); 5] = [
            ("minecraft:exposed_copper_chest", |h| age(h, CHEST)),
            ("minecraft:weathered_copper_chest", |h| age(h, CHEST)),
            ("minecraft:waxed_weathered_copper_chest", |h| {
                use_item(h, CHEST, "minecraft:honeycomb");
            }),
            ("minecraft:weathered_copper_chest", |h| {
                use_item(h, CHEST, "minecraft:iron_axe");
            }),
            ("minecraft:exposed_copper_chest", |h| {
                use_item(h, CHEST, "minecraft:iron_axe");
            }),
        ];
        for (name, step) in steps {
            // As after a restart: only the saved actor is left.
            h.world().resource_mut::<BlockContainers>().live.clear();
            step(h);
            h.tick(1);
            assert_eq!(h.block_name(CHEST), name);
            assert_eq!(h.saved(CHEST).items.item(11).unwrap().count, 33, "{name}");
            let facing = state_value(h.world(), CHEST, "minecraft:cardinal_direction");
            assert_eq!(facing, Some(north().1), "{name}");
        }
    });
}

#[test]
fn joined_copper_chests_become_the_younger_unwaxed_block_and_stay_alike() {
    for (first, second, both) in [
        ("copper_chest", "oxidized_copper_chest", "copper_chest"),
        (
            "weathered_copper_chest",
            "exposed_copper_chest",
            "exposed_copper_chest",
        ),
        (
            "waxed_exposed_copper_chest",
            "weathered_copper_chest",
            "exposed_copper_chest",
        ),
        (
            "waxed_oxidized_copper_chest",
            "waxed_exposed_copper_chest",
            "waxed_exposed_copper_chest",
        ),
    ] {
        with_world(GameMode::Survival, move |h| {
            h.place(CHEST, &format!("minecraft:{first}"), &[north()]);
            let gold = stack("minecraft:gold_ingot", 7);
            assert!(command_set_container_slot(h.world(), CHEST, 3, gold));
            h.place(OTHER, &format!("minecraft:{second}"), &[north()]);
            for pos in [CHEST, OTHER] {
                assert_eq!(
                    h.block_name(pos),
                    format!("minecraft:{both}"),
                    "{first}+{second}"
                );
            }
            assert!(h.saved(CHEST).pair.is_some_and(|pair| pair.lead));
            assert_eq!(command_container_slots(h.world(), CHEST).unwrap().len(), 27);
            let (_, window) = view(h.world(), OTHER).unwrap();
            assert_eq!((window.size(), window.item(3).unwrap().count), (54, 7));
            if both.starts_with("waxed_") {
                return;
            }
            age(h, OTHER);
            h.tick(2);
            let older = h.block_name(OTHER);
            assert_ne!(older, format!("minecraft:{both}"));
            assert_eq!(h.block_name(CHEST), older, "the other half follows");
            assert_eq!(h.saved(CHEST).items.item(3).unwrap().count, 7);
            assert!(h.saved(OTHER).pair.is_some() && h.saved(CHEST).pair.is_some());
        });
    }
}

#[test]
fn copper_and_plain_chests_do_not_pair() {
    with_world(GameMode::Survival, |h| {
        h.place(CHEST, "minecraft:chest", &[north()]);
        h.place(OTHER, "minecraft:copper_chest", &[north()]);
        assert!(h.saved(CHEST).pair.is_none() && h.saved(OTHER).pair.is_none());
    });
}

/// BDS 1.26.51 opened a waxed copper chest a player clicked with an axe
/// (`item_use/testdata/bds-tool-use.jsonl`): the chest's own sound and block.
#[test]
fn a_copper_chest_opens_with_the_sound_bds_played() {
    let bds = records(include_str!("../../item_use/testdata/bds-tool-use.jsonl"))
        .into_iter()
        .find_map(|record| match record.packet {
            McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "chest.open" => {
                Some(sound)
            }
            _ => None,
        })
        .expect("BDS opened the chest");
    with_world(GameMode::Survival, move |h| {
        // The script's `/setblock` put it facing north.
        h.place(CHEST, "minecraft:waxed_exposed_copper_chest", &[north()]);
        h.packets();
        h.open(CHEST);
        let ours = h.packets().into_iter().find_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound),
            _ => None,
        });
        let ours = ours.expect("a sound");
        assert_eq!((&ours.sound_event, ours.data), (&bds.sound_event, bds.data));
        let middle = |at: f32| at.rem_euclid(1.0);
        assert_eq!(middle(ours.position.y), middle(bds.position.y));
    });
}
