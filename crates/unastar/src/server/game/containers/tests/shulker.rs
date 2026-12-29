//! Shulker boxes: the recording `testdata/bds-shulker-box.jsonl` (a player
//! opens a box, stores diamonds and dirt, is refused a box in the box, closes
//! and mines it), every way a box breaks, and boxes a client made up.

use super::*;
use crate::ecs::events::ServerEvent;
use crate::entity::components::HeldSlot;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::server::game::blocks::{commit_block_event, destroy_block, pop_block};
use crate::server::game::inventory::{capture::decode, wire_item};
use zuri_nbt::{NBTTag, tag};

const BOX: IVec3 = IVec3::new(2, 64, 2);
const SLOTS: Name = Name::ShulkerBoxContainer;

/// A way to break the box at [`BOX`].
type Break = fn(&mut Harness);

fn recorded() -> Vec<(String, McpePacketData)> {
    include_str!("../testdata/bds-shulker-box.jsonl")
        .lines()
        .map(|line| {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            let dir = row["dir"].as_str().unwrap().to_owned();
            (dir, decode(row["hex"].as_str().unwrap()))
        })
        .collect()
}

/// Lid events and box sounds: the event's value, or the sound and its data.
fn lid(packets: &[McpePacketData]) -> Vec<String> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::BlockEventPacket(event) => {
                Some(format!("lid {} {}", event.event_type, event.event_value))
            }
            McpePacketData::LevelSoundEventPacket(sound) => {
                Some(format!("{} {}", &*sound.sound_event, sound.data))
            }
            _ => None,
        })
        .collect()
}

/// Take every item lying around.
fn collect(world: &mut World) -> Vec<ItemStack> {
    let lying: Vec<(Entity, ItemStack)> = world
        .query::<(Entity, &ItemEntityStack)>()
        .iter(world)
        .map(|(entity, stack)| (entity, stack.0.clone()))
        .collect();
    for (entity, _) in &lying {
        world.despawn(*entity);
    }
    lying.into_iter().map(|(_, stack)| stack).collect()
}

/// The `Items` a stack holds.
fn contents(stack: &ItemStack) -> Vec<NBTTag> {
    match item_tag(stack).and_then(|mut tag| tag.0.remove("Items")) {
        Some(NBTTag::List(list)) => list.0,
        _ => Vec::new(),
    }
}

/// Put `item` in the player's hand and place it at `pos` as a committed click.
fn place_held(h: &mut Harness, pos: IVec3, item: ItemStack) {
    let player = h.player;
    let block_id = h.state(item.item_id(), &[]);
    let world = h.world();
    let mut main = world.get_mut::<MainInventory>(player).unwrap();
    main.0.set_item(0, item.into_slot()).unwrap();
    *world.get_mut::<HeldSlot>(player).unwrap() = HeldSlot(0);
    let event = ServerEvent::BlockPlace {
        entity: player,
        player_id: String::new(),
        position: pos.into(),
        block_id,
        clicked: (pos - IVec3::Y).into(),
        face: 1,
    };
    commit_block_event(world, &event);
}

fn mine(h: &mut Harness, pos: IVec3) {
    let player = h.player;
    let world = h.world();
    let event = ServerEvent::BlockBreak {
        entity: player,
        player_id: String::new(),
        position: pos.into(),
        block_id: kind_at(world, pos).expect("a container").1,
    };
    commit_block_event(world, &event);
}

#[test]
fn a_box_opens_closes_and_drops_as_bds_recorded_it() {
    let recorded = recorded();
    let sent: Vec<McpePacketData> = recorded
        .iter()
        .filter(|(dir, _)| dir == "s2c")
        .map(|(_, packet)| packet.clone())
        .collect();
    let dropped = sent
        .iter()
        .find_map(|packet| match packet {
            McpePacketData::AddItemActorPacket(item) => Some(item.item.clone()),
            _ => None,
        })
        .expect("BDS dropped the box");
    let answers: Vec<Status> = sent
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ItemStackResponsePacket(answer) => Some(answer.responses[0].result),
            _ => None,
        })
        .collect();
    let bds_lid = lid(&sent);
    assert_eq!(bds_lid.len(), 4);
    with_world(GameMode::Survival, move |h| {
        h.place(BOX, "minecraft:undyed_shulker_box", &[]);
        // Dirt that knows its block, as a player holds it.
        let dirt = super::super::super::world_stack(h.world(), "minecraft:dirt", 10);
        let dirt = dirt.unwrap().into_slot();
        let ids = [
            h.give(0, "minecraft:diamond", 5),
            dirt.net_id,
            h.give(2, "minecraft:undyed_shulker_box", 1),
        ];
        let player = h.player;
        let mut main = h.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(1, dirt).unwrap();
        h.packets();
        h.open(BOX);
        h.tick(1);
        let mut ours = lid(&h.packets());
        let counts = [5, 10, 1];
        for (slot, bds) in (0u8..).zip(answers) {
            let index = usize::from(slot);
            let from = (Name::HotbarContainer, slot, ids[index]);
            assert_eq!(h.take(counts[index], from, (SLOTS, slot, 0)), bds);
        }
        h.close();
        h.tick(9);
        ours.extend(lid(&h.packets()));
        assert_eq!(ours, bds_lid[..3], "the lid is still closing");
        h.tick(1);
        ours.extend(lid(&h.packets()));
        assert_eq!(ours, bds_lid);

        mine(h, BOX);
        let ids = crate::server::game::types::block_network_ids(h.world());
        let boxes = collect(h.world());
        let [dropped_box] = boxes.as_slice() else {
            panic!("one box, got {boxes:?}");
        };
        let ours = wire_item(dropped_box, ids).unwrap();
        assert_eq!(
            (ours.id, ours.stacksize, ours.block_runtime_id),
            (dropped.id, dropped.stacksize, dropped.block_runtime_id)
        );
        assert_eq!(ours.user_data_buffer, dropped.user_data_buffer);
    });
}

/// The announced actor of a box set with `/setblock` (`BlockActorData`).
#[test]
fn a_new_box_is_announced_like_bds() {
    let row = include_str!("../testdata/bds-setblock-shulker-actor.jsonl");
    let row: serde_json::Value = serde_json::from_str(row.trim()).unwrap();
    let McpePacketData::BlockActorDataPacket(bds) = decode(row["hex"].as_str().unwrap()) else {
        panic!("BlockActorData fixture");
    };
    let compound = |nbt| {
        let actor = BlockEntity::from_network_nbt(nbt).unwrap();
        let mut compound = actor.bedrock_compound().unwrap().unwrap();
        compound
            .0
            .retain(|key, _| !["x", "y", "z"].contains(&key.as_str()));
        compound
    };
    with_world(GameMode::Survival, move |h| {
        h.packets();
        h.place(BOX, "minecraft:undyed_shulker_box", &[]);
        let ours = h.packets().into_iter().find_map(|packet| match packet {
            McpePacketData::BlockActorDataPacket(data) => Some(data.actor_data_tags),
            _ => None,
        });
        assert_eq!(compound(ours.unwrap()), compound(bds.actor_data_tags));
    });
}

#[test]
fn a_box_keeps_its_contents_however_it_breaks_and_gives_them_back() {
    let causes: [(&str, GameMode, Break); 5] = [
        ("mined", GameMode::Survival, |h| mine(h, BOX)),
        ("creative", GameMode::Creative, |h| mine(h, BOX)),
        ("command", GameMode::Survival, |h| {
            destroy_block(h.world(), BOX);
        }),
        // How a piston and a lost support break a block.
        ("popped", GameMode::Survival, |h| {
            let state = kind_at(h.world(), BOX).unwrap().1;
            pop_block(h.world(), BOX, state);
        }),
        // One whose blocks drop nothing.
        ("explosion", GameMode::Creative, |h| {
            use crate::server::game::explosion::{Blast, explode};
            let blast = Blast {
                power: 3.0,
                causes_fire: false,
                drop_chance: 0.0,
                ..crate::server::game::respawn_anchor::anchor_blast(BOX + IVec3::X)
            };
            explode(h.world(), &blast);
        }),
    ];
    for (cause, mode, breaks) in causes {
        with_world(mode, move |h| {
            h.place(BOX, "minecraft:red_shulker_box", &[]);
            for (slot, count) in [(0, 64), (26, 40)] {
                let gold = stack("minecraft:gold_ingot", count).into_slot();
                assert!(command_set_container_slot(h.world(), BOX, slot, gold));
            }
            h.open(BOX);
            breaks(h);
            let player = h.player;
            let windows = h.world().get::<ContainerWindows>(player).unwrap();
            assert_eq!(windows.screen(), ScreenKind::None, "{cause}");
            let lying = collect(h.world());
            let [dropped] = lying.as_slice() else {
                panic!("{cause}: one box, got {lying:?}");
            };
            assert_eq!(dropped.item_id(), "minecraft:red_shulker_box", "{cause}");
            assert_eq!(contents(dropped).len(), 2, "{cause}");

            let again = IVec3::new(1, 64, 3);
            place_held(h, again, dropped.clone());
            let saved = h.saved(again);
            let count = |slot| saved.items.item(slot).unwrap().count;
            assert_eq!((count(0), count(26)), (64, 40), "{cause}");
            let kept = h.main_slot(0).count;
            assert_eq!(kept, u8::from(mode == GameMode::Creative), "{cause}");
        });
    }
}

#[test]
fn an_empty_box_drops_plain_and_not_in_creative() {
    for (mode, boxes) in [(GameMode::Survival, 1), (GameMode::Creative, 0)] {
        with_world(mode, move |h| {
            h.place(BOX, "minecraft:blue_shulker_box", &[]);
            mine(h, BOX);
            let lying = collect(h.world());
            assert_eq!(lying.len(), boxes, "{mode:?}");
            assert!(lying.iter().all(|stack| item_tag(stack).is_none()));
        });
    }
}

/// Two players with the same box open: a stack goes to one of them.
#[test]
fn two_players_cannot_both_take_a_stack() {
    with_world(GameMode::Survival, |h| {
        let (tx, _rx) = crate::network::outbound::channel(8192);
        let second = h
            .server
            .spawn_player(crate::PlayerSpawnData {
                session_id: 8,
                display_name: "second".into(),
                xuid: None,
                uuid: Some(uuid::Uuid::from_u128(8).to_string()),
                runtime_id: 78,
                position: glam::DVec3::new(1.5, 66.62, 0.5),
                saved_data: None,
                outbound_tx: tx,
                chunk_radius: 0,
            })
            .unwrap();
        h.place(BOX, "minecraft:undyed_shulker_box", &[]);
        let diamonds = stack("minecraft:diamond", 9).into_slot();
        assert!(command_set_container_slot(h.world(), BOX, 0, diamonds));
        let id = container(h.world(), BOX)
            .unwrap()
            .items
            .item(0)
            .unwrap()
            .net_id;
        let first = h.player;
        h.open(BOX);
        h.player = second;
        h.open(BOX);
        h.player = first;
        let to = (Name::HotbarContainer, 0, 0);
        assert_eq!(h.take(9, (SLOTS, 0, id), to), Status::Success);
        let world = h.world();
        let screen = match world.get::<ContainerWindows>(second).unwrap().screen() {
            ScreenKind::Block(screen) => screen,
            other => panic!("{other:?}"),
        };
        let seen = window_slots(world, second, screen).unwrap();
        assert!(seen.item(0).unwrap().is_empty(), "taken for the second too");
        assert_eq!(h.main_slot(0).count, 9);
        // Breaking the box closes both windows.
        mine(h, BOX);
        for player in [first, second] {
            let windows = h.world().get::<ContainerWindows>(player).unwrap();
            assert_eq!(windows.screen(), ScreenKind::None);
        }
    });
}

fn string(value: &str) -> NBTTag {
    NBTTag::String(tag::String(value.to_owned()))
}

/// A box item a creative client could make up, with these `Items`.
fn made_up(items: Vec<NBTTag>) -> ItemStack {
    let user = HashMap::from([("Items".to_owned(), NBTTag::List(tag::List(items)))]);
    with_item_tag(&stack("minecraft:lime_shulker_box", 1), tag::Compound(user))
}

fn entry(slot: u8, count: u8, name: &str) -> NBTTag {
    NBTTag::Compound(tag::Compound(HashMap::from([
        ("Name".to_owned(), string(name)),
        ("Count".to_owned(), NBTTag::Byte(tag::Byte(count))),
        ("Slot".to_owned(), NBTTag::Byte(tag::Byte(slot))),
    ])))
}

#[test]
fn a_made_up_box_holds_only_what_a_box_can() {
    with_world(GameMode::Creative, |h| {
        let mut items = vec![
            entry(0, 255, "minecraft:stone"),
            entry(1, 1, "minecraft:red_shulker_box"),
            // A pack lowered what the item stacks to while the box was carried.
            entry(2, 64, "minecraft:ender_pearl"),
            entry(3, 1, "addon:gone"),
            entry(200, 1, "minecraft:dirt"),
        ];
        items.extend((0..5000).map(|_| entry(4, 1, "minecraft:dirt")));
        place_held(h, BOX, made_up(items));
        let saved = h.saved(BOX);
        let held: Vec<(usize, &str, u8)> = saved
            .items
            .items()
            .filter(|(_, stack)| !stack.is_empty())
            .map(|(slot, stack)| (slot, stack.item_id(), stack.count))
            .collect();
        assert_eq!(
            held,
            [
                (0, "minecraft:stone", 64),
                (2, "minecraft:ender_pearl", 64),
                // As of a pack that was taken out: it is kept, and does nothing.
                (3, "addon:gone", 1),
                (4, "minecraft:dirt", 1),
            ]
        );
        let nested = stack("minecraft:red_shulker_box", 1);
        assert!(!command_set_container_slot(h.world(), BOX, 7, nested));
    });
}

/// A writable book of 35 KB.
fn long_book() -> ItemStack {
    let page = NBTTag::Compound(tag::Compound(HashMap::from([(
        "text".to_owned(),
        string(&"x".repeat(700)),
    )])));
    let pages = NBTTag::List(tag::List(vec![page; 50]));
    let user = tag::Compound(HashMap::from([("pages".to_owned(), pages)]));
    with_item_tag(&stack("minecraft:writable_book", 1), user)
}

/// A box item holding `count` long books, made by the server or a client.
fn box_of_books(count: u8) -> ItemStack {
    let entries = (0..count).map(|slot| {
        let mut book = crate::block_entity::item_to_nbt(&long_book());
        book.0
            .insert("Slot".to_owned(), NBTTag::Byte(tag::Byte(slot)));
        NBTTag::Compound(book)
    });
    made_up(entries.collect())
}

/// The client's inventory transaction that turns main slots into `to`, each
/// from what it holds; whether the server did it.
fn turn_slots(h: &mut Harness, to: &[(usize, ItemStack)]) -> bool {
    use jolyne::valentine as wire;
    let ids = crate::server::game::types::block_network_ids(h.world());
    let actions = to
        .iter()
        .map(|(slot, to)| wire::InventoryAction {
            source: wire::InventorySource {
                source_type: wire::EnumsInventorySourceType::ContainerInventory,
                container_id: Some(0),
                ..Default::default()
            },
            slot: *slot as u32,
            from_item: wire_item(&h.main_slot(*slot), ids).unwrap(),
            to_item: wire_item(to, ids).unwrap(),
        })
        .collect();
    let transaction = wire::InventoryTransactionPacketTransaction::NormalTransactionData(
        wire::NormalTransactionData {
            actions: wire::InventoryTransaction { actions },
        },
    );
    h.run_inventory(InventoryAction::Transaction(
        wire::InventoryTransactionPacket {
            transaction,
            ..Default::default()
        },
    ));
    to.iter().all(|(slot, to)| {
        let now = h.main_slot(*slot);
        now.same_kind(to) || now.is_empty() && to.is_empty()
    })
}

fn hold(h: &mut Harness, item: ItemStack) {
    let player = h.player;
    let mut main = h.world().get_mut::<MainInventory>(player).unwrap();
    main.0.set_item(0, item).unwrap();
}

/// A survival client cannot claim a filled box or change what its own holds,
/// only move it.
#[test]
fn a_survival_client_cannot_fill_a_box_by_itself() {
    with_world(GameMode::Survival, |h| {
        let filled = |count| made_up(vec![entry(0, count, "minecraft:diamond")]);
        let plain = stack("minecraft:lime_shulker_box", 1);
        assert!(!turn_slots(h, &[(0, filled(64))]), "out of nothing");
        assert!(h.main_slot(0).is_empty());
        for (own, claimed) in [(plain, filled(1)), (filled(1), filled(64))] {
            hold(h, own.clone());
            assert!(!turn_slots(h, &[(0, claimed.clone())]), "other contents");
            let copy = [(0, own.clone()), (1, claimed)];
            assert!(!turn_slots(h, &copy), "a second one");
            assert!(h.main_slot(0).same_kind(&own) && h.main_slot(1).is_empty());
        }
        let moved = [(0, ItemStack::empty()), (1, filled(1))];
        assert!(turn_slots(h, &moved), "moved as it is");
    });
}

/// A creative client gets what the creative inventory lists and copies what it
/// has, but makes no box with contents and no hidden item; a box the player has
/// can be moved whatever its size.
#[test]
fn a_creative_client_names_only_listed_and_held_items() {
    with_world(GameMode::Creative, |h| {
        // With its block, as the client names a listed item.
        let mut listed =
            |name: &str| crate::server::game::world_stack(h.world(), name, 1).expect("an item");
        let plain = listed("minecraft:lime_shulker_box");
        let hidden = [
            "minecraft:element_1",
            "minecraft:hard_glass",
            "minecraft:oak_double_slab",
            "minecraft:command_block",
        ]
        .map(&mut listed);
        let diamonds = made_up(vec![entry(0, 64, "minecraft:diamond")]);
        assert!(turn_slots(h, &[(0, plain.clone())]), "listed");
        for refused in hidden.into_iter().chain([diamonds.clone()]) {
            assert!(!turn_slots(h, &[(0, refused)]));
            assert!(h.main_slot(0).same_kind(&plain), "unchanged");
        }
        hold(h, diamonds.clone());
        assert!(turn_slots(h, &[(1, diamonds)]), "a copy of what it holds");
    });
    for mode in [GameMode::Creative, GameMode::Survival] {
        with_world(mode, |h| {
            // From a world BDS saved.
            let huge = box_of_books(27);
            assert!(huge.user_data().len() > 900_000);
            hold(h, huge.clone());
            assert!(turn_slots(h, &[(0, ItemStack::empty()), (7, huge.clone())]));
            place_held(h, BOX, huge);
            assert_eq!(
                h.saved(BOX).items.item(26).unwrap().nbt(),
                long_book().nbt()
            );
        });
    }
}

/// A box of long books is more than one item may carry: the rest falls beside
/// it and nothing is lost.
#[test]
fn a_box_too_big_for_one_item_spills_the_rest() {
    with_world(GameMode::Survival, |h| {
        let book = long_book();
        h.place(BOX, "minecraft:undyed_shulker_box", &[]);
        for slot in 0..27 {
            assert!(command_set_container_slot(
                h.world(),
                BOX,
                slot,
                book.clone()
            ));
        }
        mine(h, BOX);
        let lying = collect(h.world());
        let (boxes, books): (Vec<_>, Vec<_>) = lying
            .into_iter()
            .partition(|stack| stack.item_id() == "minecraft:undyed_shulker_box");
        assert_eq!(boxes.len(), 1);
        let packed = contents(&boxes[0]).len();
        assert!(packed > 0 && !books.is_empty());
        assert_eq!(packed + books.len(), 27);
        assert!(boxes[0].user_data().len() < 300_000);
        assert!(books.iter().all(|stack| stack.nbt() == book.nbt()));
    });
}

/// A box does not open while a block stands in the half block its lid needs. One
/// that leaves that half free does not matter.
#[test]
fn a_box_with_a_blocked_lid_stays_shut() {
    with_world(GameMode::Survival, |h| {
        h.place(BOX, "minecraft:red_shulker_box", &[]);
        let player = h.player;
        for (above, half, opens) in [
            ("minecraft:stone", None, false),
            ("minecraft:smooth_stone_slab", Some("bottom"), false),
            ("minecraft:smooth_stone_slab", Some("top"), true),
            ("minecraft:torch", None, true),
        ] {
            let half = half.map(|half| ("minecraft:vertical_half", StateValue::Str(half)));
            h.place(BOX + IVec3::Y, above, half.as_slice());
            h.packets();
            assert!(open(h.world(), player, BOX), "the click is used up");
            let windows = h.world().get::<ContainerWindows>(player).unwrap();
            assert_eq!(windows.open_id().is_some(), opens, "under {above} {half:?}");
            let shown = h
                .packets()
                .iter()
                .any(|packet| matches!(packet, McpePacketData::ContainerOpenPacket(_)));
            assert_eq!(shown, opens, "under {above} {half:?}");
            if opens {
                h.close();
            }
        }
    });
}

/// A dispenser places a box with all it holds, lid up, or away from it when
/// nothing is below; with no room it keeps the box. Either way there is one.
#[test]
fn a_dispenser_places_a_box_with_what_it_holds() {
    const AT: IVec3 = IVec3::new(6, 64, 6);
    const FRONT: IVec3 = IVec3::new(7, 64, 6);
    for (front, below, facing) in [
        ("minecraft:air", "minecraft:stone", Some(1)),
        ("minecraft:air", "minecraft:air", Some(5)),
        ("minecraft:stone", "minecraft:stone", None),
    ] {
        with_world(GameMode::Survival, move |h| {
            h.place(FRONT - IVec3::Y, below, &[]);
            h.place(FRONT, front, &[]);
            let east = [("facing_direction", StateValue::Int(5))];
            h.place(AT, "minecraft:dispenser", &east);
            let full = made_up(vec![entry(3, 7, "minecraft:dirt")]);
            assert!(command_set_container_slot(h.world(), AT, 0, full));
            triggered(h.world(), AT);
            h.tick(4);

            let kept = h.saved(AT).items.item(0).unwrap().clone();
            assert!(collect(h.world()).is_empty(), "nothing pops out");
            let Some(facing) = facing else {
                assert_eq!(kept.item_id(), "minecraft:lime_shulker_box");
                assert_eq!(contents(&kept).len(), 1);
                assert_eq!(h.block_name(FRONT), front);
                return;
            };
            assert!(kept.is_empty());
            assert_eq!(h.block_name(FRONT), "minecraft:lime_shulker_box");
            let placed = h.saved(FRONT);
            assert_eq!(placed.facing, facing);
            let dirt = placed.items.item(3).unwrap();
            assert_eq!((dirt.item_id(), dirt.count), ("minecraft:dirt", 7));
        });
    }
}

/// What lies on a box or beside its lid goes with the lid, half a block and no
/// further.
#[test]
fn an_opening_lid_pushes_what_is_before_it() {
    with_world(GameMode::Survival, |h| {
        let player = h.player;
        for (facing, start, end) in [
            (1, [2.5, 65.0, 2.5], [2.5, 65.5, 2.5]),
            (5, [3.2, 64.0, 2.5], [3.625, 64.0, 2.5]),
            (4, [1.8, 64.0, 2.5], [1.375, 64.0, 2.5]),
            (4, [1.2, 64.0, 2.5], [1.2, 64.0, 2.5]),
        ] {
            h.place(BOX, "minecraft:red_shulker_box", &[]);
            container_mut(h.world(), BOX).unwrap().facing = facing;
            let item = stack("minecraft:stone", 1).into_slot();
            let start = DVec3::from_array(start);
            let item = crate::entity::spawn_item_drop(h.world(), start, item, None).unwrap();
            assert!(open(h.world(), player, BOX));
            // The lid takes 20.
            h.tick(22);
            let position = h.world().get::<crate::entity::components::Position>(item);
            let at = position.unwrap().0;
            let far = (at - DVec3::from_array(end)).length();
            assert!(far < 1.0e-6, "towards {facing}: {at}");
            h.world().despawn(item);
            h.close();
            // And as many to shut, before another box takes its place.
            h.tick(22);
        }
    });
}
