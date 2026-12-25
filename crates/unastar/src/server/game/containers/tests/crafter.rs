//! Crafters: what they craft and where it goes, the switches of their slots
//! and what hoppers and comparators make of them.

use jolyne::valentine::PlayerToggleCrafterSlotRequestPacket;

use super::*;
use crate::entity::EntityRandom;
use crate::entity::components::Position;

const AT: IVec3 = IVec3::new(6, 64, 6);
const FRONT: IVec3 = IVec3::new(7, 64, 6);

/// A crafter that faces east at [`AT`], with `items` in its slots.
fn crafter(h: &mut Harness, items: &[(usize, &str, u8)]) {
    h.world().insert_resource(EntityRandom::seeded(7));
    h.place(
        AT,
        "minecraft:crafter",
        &[("orientation", StateValue::Str("east_up"))],
    );
    for &(slot, item, count) in items {
        put(h, slot, item, count);
    }
    h.packets();
}

fn put(h: &mut Harness, slot: usize, item: &str, count: u8) {
    let item = stack(item, count).into_slot();
    assert!(command_set_container_slot(h.world(), AT, slot, item));
}

/// Power the crafter once and let it craft.
fn power(h: &mut Harness) {
    triggered(h.world(), AT);
    h.tick(4);
}

/// The filled slots of the container at `pos`, as saved.
fn held(h: &mut Harness, pos: IVec3) -> Vec<(usize, String, u8)> {
    let saved = h.saved(pos);
    saved
        .items
        .items()
        .filter(|(_, stack)| !stack.is_empty())
        .map(|(slot, stack)| (slot, stack.item_id().to_owned(), stack.count))
        .collect()
}

/// The items lying around.
fn thrown(h: &mut Harness) -> Vec<(String, u8)> {
    let world = h.world();
    let mut items: Vec<(String, u8)> = world
        .query::<&ItemEntityStack>()
        .iter(world)
        .map(|item| (item.0.item_id().to_owned(), item.0.count))
        .collect();
    items.sort();
    items
}

/// The level sounds and the crafter's switches since the last look.
fn heard(h: &mut Harness) -> (Vec<String>, Vec<(i32, i16)>) {
    let (mut sounds, mut states) = (Vec::new(), Vec::new());
    for packet in h.packets() {
        match packet {
            McpePacketData::LevelSoundEventPacket(sound) => {
                sounds.push(sound.sound_event.to_string());
            }
            McpePacketData::BlockActorDataPacket(data) => {
                let nbt = data.actor_data_tags.0;
                let zuri_nbt::NBTTag::Compound(fields) = zuri_nbt::NBTTag::read(
                    &mut nbt.as_ref(),
                    crate::world::block_entity::NetworkReader,
                )
                .unwrap() else {
                    panic!("a compound");
                };
                assert_eq!(fields.0.len(), 2, "as BDS sends it: no id, no position");
                let (Some(zuri_nbt::NBTTag::Int(ticks)), Some(zuri_nbt::NBTTag::Short(off))) = (
                    fields.0.get("crafting_ticks_remaining"),
                    fields.0.get("disabled_slots"),
                ) else {
                    panic!("{fields:?}");
                };
                states.push((ticks.0, off.0));
            }
            _ => {}
        }
    }
    (sounds, states)
}

fn toggle(h: &mut Harness, pos: IVec3, slot: u8, is_disabled: bool) {
    let player = h.player;
    toggle_slot(
        h.world(),
        player,
        &PlayerToggleCrafterSlotRequestPacket {
            pos_x: pos.x,
            pos_y: pos.y,
            pos_z: pos.z,
            slot_index: slot,
            is_disabled,
        },
    );
}

#[test]
fn power_crafts_once_into_the_container_in_front() {
    with_world(GameMode::Survival, |h| {
        // Two planks one above the other: four sticks.
        crafter(
            h,
            &[
                (1, "minecraft:oak_planks", 2),
                (4, "minecraft:oak_planks", 3),
            ],
        );
        h.place(FRONT, "minecraft:chest", &[north()]);
        h.packets();
        triggered(h.world(), AT);
        h.tick(3);
        assert!(held(h, FRONT).is_empty(), "not before four ticks");
        h.tick(1);
        assert_eq!(held(h, FRONT), [(0, "minecraft:stick".into(), 4)]);
        assert_eq!(
            held(h, AT),
            [
                (1, "minecraft:oak_planks".into(), 1),
                (4, "minecraft:oak_planks".into(), 2)
            ]
        );
        assert!(thrown(h).is_empty());
        let (sounds, states) = heard(h);
        assert_eq!(sounds, ["crafter.craft"]);
        assert_eq!(states, [(6, 0)]);
        let crafting = |h: &mut Harness| state_value(h.world(), AT, "crafting");
        assert_eq!(crafting(h), Some(StateValue::Byte(1)));
        h.tick(6);
        assert_eq!(crafting(h), Some(StateValue::Byte(0)));
        assert_eq!(heard(h).1, [(0, 0)]);

        // The next time the planks of one slot are used up; one plank alone
        // makes a button.
        power(h);
        assert_eq!(held(h, FRONT), [(0, "minecraft:stick".into(), 8)]);
        assert_eq!(held(h, AT), [(4, "minecraft:oak_planks".into(), 1)]);
        power(h);
        assert_eq!(held(h, FRONT)[1].1, "minecraft:wooden_button");
        assert!(held(h, AT).is_empty());
        heard(h);
        power(h);
        assert_eq!(heard(h).0, ["crafter.fail"]);
    });
}

/// Without room in front, or without a container there, what was made lies
/// before the crafter; the buckets of a cake come back too.
#[test]
fn what_does_not_fit_is_thrown_out() {
    with_world(GameMode::Survival, |h| {
        let cake = [
            (0, "minecraft:milk_bucket", 1),
            (1, "minecraft:milk_bucket", 1),
            (2, "minecraft:milk_bucket", 1),
            (3, "minecraft:sugar", 1),
            (4, "minecraft:egg", 1),
            (5, "minecraft:sugar", 1),
            (6, "minecraft:wheat", 1),
            (7, "minecraft:wheat", 1),
            (8, "minecraft:wheat", 1),
        ];
        crafter(h, &cake);
        power(h);
        assert!(held(h, AT).is_empty());
        assert_eq!(
            thrown(h),
            [
                ("minecraft:bucket".to_owned(), 3),
                ("minecraft:cake".to_owned(), 1)
            ]
        );

        // A chest with room for two of the four sticks.
        h.place(FRONT, "minecraft:chest", &[north()]);
        for slot in 0..27 {
            let (item, count) = if slot == 5 {
                ("minecraft:stick", 62)
            } else {
                ("minecraft:dirt", 64)
            };
            let item = stack(item, count).into_slot();
            assert!(command_set_container_slot(h.world(), FRONT, slot, item));
        }
        put(h, 1, "minecraft:oak_planks", 1);
        put(h, 4, "minecraft:oak_planks", 1);
        power(h);
        assert_eq!(held(h, FRONT)[5].2, 64);
        assert!(thrown(h).contains(&("minecraft:stick".to_owned(), 2)));
    });
}

/// A dyed shulker box keeps what it holds.
#[test]
fn dyeing_a_shulker_box_does_not_empty_it() {
    with_world(GameMode::Survival, |h| {
        crafter(h, &[(1, "minecraft:red_dye", 1)]);
        let mut fields = zuri_nbt::tag::Compound::default();
        fields
            .0
            .insert("Kept".into(), zuri_nbt::NBTTag::Int(zuri_nbt::tag::Int(3)));
        let full = crate::item::enchant::with_item_tag(
            &stack("minecraft:undyed_shulker_box", 1),
            fields.clone(),
        );
        assert!(command_set_container_slot(
            h.world(),
            AT,
            0,
            full.into_slot()
        ));
        power(h);
        let world = h.world();
        let mut items = world.query::<&ItemEntityStack>();
        let dyed = &items.single(world).expect("one box").0;
        assert_eq!(dyed.item_id(), "minecraft:red_shulker_box");
        assert_eq!(crate::item::enchant::item_tag(dyed), Some(fields));
    });
}

/// Two boxes with different contents become two boxes, each with its own.
#[test]
fn two_different_shulker_boxes_are_dyed_apart() {
    with_world(GameMode::Survival, |h| {
        crafter(h, &[(1, "minecraft:red_dye", 2)]);
        h.place(FRONT, "minecraft:chest", &[north()]);
        let contents = |kept: i32| {
            let mut fields = zuri_nbt::tag::Compound::default();
            let kept = zuri_nbt::NBTTag::Int(zuri_nbt::tag::Int(kept));
            fields.0.insert("Kept".into(), kept);
            fields
        };
        for kept in [3, 4] {
            let full = crate::item::enchant::with_item_tag(
                &stack("minecraft:undyed_shulker_box", 1),
                contents(kept),
            );
            let full = full.into_slot();
            assert!(command_set_container_slot(h.world(), AT, 0, full));
            power(h);
        }
        let chest = h.saved(FRONT);
        for (slot, kept) in [3, 4].into_iter().enumerate() {
            let dyed = chest.items.item(slot).unwrap();
            assert_eq!(
                (dyed.item_id(), dyed.count),
                ("minecraft:red_shulker_box", 1)
            );
            let fields = crate::item::enchant::item_tag(dyed);
            assert_eq!(fields, Some(contents(kept)));
        }
        assert!(chest.items.item(2).unwrap().is_empty());
        assert!(held(h, AT).is_empty());
    });
}

/// A crafter unloaded while it showed that it crafted is done with that a few
/// ticks after it is loaded again.
#[test]
fn a_crafter_that_loads_while_crafting_is_soon_done() {
    with_world(GameMode::Survival, |h| {
        let pos = IVec3::new(20, 64, 3);
        let state = h.state("minecraft:crafter", &[("crafting", StateValue::Byte(1))]);
        let mut saved = BlockContainer::new(ContainerKind::Crafter, pos);
        saved.crafting_ticks = 6;
        let mut chunk = Chunk::new(1, 0);
        chunk.set_block(4, 64, 3, state);
        assert!(
            chunk.set_block_entity(BlockEntity::from_bedrock_compound(saved.encode()).unwrap())
        );
        let world = h.world();
        let entity = world
            .spawn((ChunkData::new(chunk), ChunkStateFlags::default()))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(1, 0), entity);
        let crafting = |h: &mut Harness| state_value(h.world(), pos, "crafting");
        h.tick(5);
        assert_eq!(crafting(h), Some(StateValue::Byte(1)));
        h.tick(1);
        assert_eq!(crafting(h), Some(StateValue::Byte(0)));
        assert_eq!(container(h.world(), pos).unwrap().crafting_ticks, 0);
    });
}

#[test]
fn a_player_switches_the_empty_slots_of_the_crafter_it_has_open() {
    with_world(GameMode::Survival, |h| {
        crafter(h, &[(0, "minecraft:stone", 1)]);
        // Not open: nothing happens.
        toggle(h, AT, 3, true);
        assert_eq!(h.saved(AT).disabled_slots, 0);
        assert!(h.packets().is_empty());

        let player = h.player;
        h.world().get_mut::<Position>(player).unwrap().0 = DVec3::new(4.5, 65.62, 6.5);
        h.open(AT);
        let packets = h.packets();
        assert!(packets.iter().any(|packet| matches!(packet,
            McpePacketData::ContainerOpenPacket(open) if open.container_type == 36)));

        toggle(h, AT, 3, true);
        assert_eq!(
            heard(h),
            (vec!["crafter.disable_slot".into()], vec![(0, 8)])
        );
        assert_eq!(h.saved(AT).disabled_slots, 1 << 3);
        assert_eq!(comparator_signal(h.world(), AT), Some(2));

        // A filled slot, one that is off already, one there is none of, and
        // another block. The client is told how it is, if it can be meant.
        toggle(h, AT, 0, true);
        toggle(h, AT, 3, true);
        assert_eq!(heard(h), (Vec::new(), vec![(0, 8), (0, 8)]));
        toggle(h, AT, 9, true);
        toggle(h, AT, 200, true);
        toggle(h, FRONT, 1, true);
        assert!(h.packets().is_empty());
        assert_eq!(h.saved(AT).disabled_slots, 1 << 3);

        // From too far away.
        h.world().get_mut::<Position>(player).unwrap().0.x = -9.0;
        toggle(h, AT, 3, false);
        assert_eq!(h.saved(AT).disabled_slots, 1 << 3);
        h.world().get_mut::<Position>(player).unwrap().0.x = 4.5;

        toggle(h, AT, 3, false);
        assert_eq!(heard(h), (Vec::new(), vec![(0, 0)]));
        assert_eq!(comparator_signal(h.world(), AT), Some(1));

        // A client that never stops is heard as often as any relay.
        for round in 0..200 {
            toggle(h, AT, 5, round % 2 == 0);
        }
        let shown = heard(h).0.len();
        assert!((1..=limits_burst()).contains(&shown), "{shown} switches");

        // An item that a request put into a slot that is off switches it on.
        container_mut(h.world(), AT).unwrap().disabled_slots = 0b1_0000_0010;
        let net = h.give(0, "minecraft:dirt", 1);
        h.packets();
        assert_eq!(
            h.take(
                1,
                (Name::Hotbarcontainer, 0, net),
                (Name::Levelentitycontainer, 1, 0)
            ),
            Status::Success
        );
        assert_eq!(h.saved(AT).disabled_slots, 0b1_0000_0000);
    });
}

fn limits_burst() -> usize {
    usize::try_from(crate::server::game::client_packets::limits::RELAY_BURST).unwrap()
}

#[test]
fn hoppers_spread_items_over_the_slots_that_are_on() {
    with_world(GameMode::Survival, |h| {
        crafter(h, &[]);
        container_mut(h.world(), AT).unwrap().disabled_slots = 0b1_1111_0010;
        let above = AT + IVec3::Y;
        h.place(
            above,
            "minecraft:hopper",
            &[("facing_direction", StateValue::Int(0))],
        );
        for (slot, item) in ["minecraft:dirt", "minecraft:stone"]
            .into_iter()
            .enumerate()
        {
            let item = stack(item, 8).into_slot();
            assert!(command_set_container_slot(h.world(), above, slot, item));
        }
        // Slots 0, 2 and 3 are on: dirt goes into each, then on in turn.
        h.tick(8 * 5);
        let slots = held(h, AT);
        assert!(slots.iter().all(|(_, item, _)| item == "minecraft:dirt"));
        let places: Vec<usize> = slots.iter().map(|(slot, ..)| *slot).collect();
        assert_eq!(places, [0, 2, 3]);
        let counts: Vec<u8> = slots.iter().map(|(.., count)| *count).collect();
        assert!(counts[0] - counts[2] <= 1, "{counts:?}");
        // The stone finds no slot.
        h.tick(8 * 12);
        assert_eq!(held(h, AT).iter().map(|(.., count)| *count).sum::<u8>(), 8);
        assert_eq!(held(h, above), [(1, "minecraft:stone".into(), 8)]);
        assert_eq!(comparator_signal(h.world(), AT), Some(9));
    });
}

#[test]
fn every_orientation_faces_where_its_name_starts() {
    with_world(GameMode::Survival, |h| {
        for (orientation, step) in [
            ("down_east", IVec3::NEG_Y),
            ("up_north", IVec3::Y),
            ("west_up", IVec3::NEG_X),
            ("south_up", IVec3::Z),
            ("north_up", IVec3::NEG_Z),
        ] {
            let at = IVec3::new(6, 67, 6);
            h.place(
                at,
                "minecraft:crafter",
                &[("orientation", StateValue::Str(orientation))],
            );
            h.place(at + step, "minecraft:barrel", &[]);
            let log = stack("minecraft:oak_log", 1).into_slot();
            assert!(command_set_container_slot(h.world(), at, 0, log));
            triggered(h.world(), at);
            h.tick(4);
            assert_eq!(
                held(h, at + step),
                [(0, "minecraft:oak_planks".into(), 4)],
                "{orientation}"
            );
            h.place(at + step, "minecraft:air", &[]);
        }
    });
}

/// What has no fixed pattern: two worn pickaxes make one, paper and powder make
/// rockets. One of each is used, and nothing else goes.
#[test]
fn repairs_fireworks_and_copies_are_crafted_too() {
    use crate::item::enchant::{durability_damage, with_durability_damage};
    with_world(GameMode::Survival, |h| {
        crafter(h, &[]);
        let worn = with_durability_damage(&stack("minecraft:wooden_pickaxe", 1), 50);
        for slot in [1, 7] {
            let worn = worn.clone().into_slot();
            assert!(command_set_container_slot(h.world(), AT, slot, worn));
        }
        power(h);
        assert_eq!(held(h, AT), []);
        assert_eq!(thrown(h), [("minecraft:wooden_pickaxe".to_owned(), 1)]);
        let world = h.world();
        let mended: Vec<_> = world
            .query::<(Entity, &ItemEntityStack)>()
            .iter(world)
            .map(|(item, stack)| (item, durability_damage(&stack.0)))
            .collect();
        let [(item, damage)] = mended[..] else {
            panic!("{mended:?}");
        };
        assert!((0..50).contains(&damage), "{damage}");
        world.despawn(item);

        h.tick(10);
        put(h, 0, "minecraft:paper", 2);
        for slot in [3, 4, 5] {
            put(h, slot, "minecraft:gunpowder", 1);
        }
        power(h);
        assert_eq!(held(h, AT), [(0, "minecraft:paper".to_owned(), 1)]);
        let rockets = thrown(h);
        let [(name, count)] = &rockets[..] else {
            panic!("{rockets:?}");
        };
        assert_eq!(name, "minecraft:firework_rocket");
        assert!(*count > 0);

        // One worn pickaxe alone, or with another item, makes nothing.
        h.tick(10);
        put(h, 0, "minecraft:stick", 1);
        assert!(command_set_container_slot(
            h.world(),
            AT,
            1,
            worn.into_slot()
        ));
        power(h);
        assert_eq!(held(h, AT).len(), 2);
        assert_eq!(thrown(h).len(), 1);
    });
}

/// A filled map is copied, shows its players and is zoomed out as in a player's grid; a
/// zoomed one is a map of its own, and no more of those are started at once than a player
/// may start.
#[test]
fn maps_are_crafted_too() {
    use crate::server::game::maps::Maps;
    use crate::server::game::maps::data::MapData;
    use crate::server::game::maps::items::{shown, with_map};
    with_world(GameMode::Survival, |h| {
        crafter(h, &[]);
        let blank = MapData::around(0, 0, 0, 0);
        h.world().resource_mut::<Maps>().insert(5, blank, 0);
        let map = with_map(&stack("minecraft:filled_map", 1), 5);
        // What the crafter throws out of `map` in the middle and `others` around it.
        let craft = |h: &mut Harness, others: &[(usize, &str)]| {
            assert!(command_set_container_slot(
                h.world(),
                AT,
                4,
                map.clone().into_slot()
            ));
            for (slot, item) in others {
                put(h, *slot, item, 1);
            }
            power(h);
            let world = h.world();
            let made: Vec<_> = world
                .query::<(Entity, &ItemEntityStack)>()
                .iter(world)
                .map(|(item, stack)| (item, stack.0.clone()))
                .collect();
            for (item, _) in &made {
                world.despawn(*item);
            }
            h.tick(10);
            made.into_iter().map(|(_, stack)| stack).collect::<Vec<_>>()
        };

        let empty = "minecraft:empty_map";
        let copies = craft(h, &[(0, empty), (8, empty)]);
        assert!(copies.iter().all(|copy| shown(copy).unwrap().id == 5));
        assert_eq!(copies.iter().map(|copy| copy.count).sum::<u8>(), 3);
        assert_eq!(held(h, AT), []);

        let marked = craft(h, &[(2, "minecraft:compass")]);
        assert!(shown(&marked[0]).unwrap().players);
        assert_eq!(held(h, AT), []);

        let paper = [0, 1, 2, 3, 5, 6, 7, 8].map(|slot| (slot, "minecraft:paper"));
        let mut zoomed = 0;
        for _ in 0..60 {
            let made = craft(h, &paper);
            let [out] = &made[..] else {
                break;
            };
            let id = shown(out).unwrap().id;
            assert_eq!(h.world().resource::<Maps>().get(id).unwrap().scale, 1);
            zoomed += 1;
        }
        assert!((1..60).contains(&zoomed), "{zoomed}");
        assert_eq!(h.world().resource::<Maps>().count(), 1 + zoomed);
        assert_eq!(held(h, AT).len(), 9, "a refused craft uses nothing");
    });
}
