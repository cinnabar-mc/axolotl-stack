//! Brewing stands against the BDS 1.26.51 recording `testdata/bds-brewing.jsonl`:
//! a player opens a stand, is refused a glass bottle, puts in three water
//! bottles, nether wart and blaze powder, waits for the brew, adds sugar and
//! waits for the next.

use super::*;
use crate::block_entity::BrewingState;
use crate::server::game::inventory::capture::decode;

const BDS: &str = include_str!("../testdata/bds-brewing.jsonl");
const STAND: IVec3 = IVec3::new(4, 64, 4);
const INPUT: Name = Name::Brewingstandinputcontainer;
const BOTTLES: Name = Name::Brewingstandresultcontainer;
const FUEL: Name = Name::Brewingstandfuelcontainer;

/// What the player with the window open is told.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    Open(u8),
    /// `ContainerSetData` id and value.
    Value(i32, i32),
    /// A slot, its item's network id, count, data value and user data.
    Slot(u32, i16, u16, u32, bytes::Bytes),
    /// A sound, its height in the block and data.
    Sound(String, f32, i32),
}

fn told(packet: &McpePacketData) -> Option<Told> {
    Some(match packet {
        McpePacketData::ContainerOpenPacket(open) => Told::Open(open.container_type),
        McpePacketData::ContainerSetDataPacket(data) => Told::Value(data.id, data.value),
        McpePacketData::InventorySlotPacket(slot) => Told::Slot(
            slot.slot,
            slot.item.id,
            slot.item.stacksize,
            slot.item.auxvalue,
            slot.item.user_data_buffer.clone(),
        ),
        McpePacketData::LevelSoundEventPacket(sound) => Told::Sound(
            sound.sound_event.to_string(),
            sound.position.y.rem_euclid(1.0),
            sound.data,
        ),
        _ => return None,
    })
}

/// The recording, cut at each packet of the client; the client's are left out.
fn recorded() -> Vec<Vec<McpePacketData>> {
    let mut parts = vec![Vec::new()];
    for line in BDS.lines() {
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        if row["dir"] == "c2s" {
            parts.push(Vec::new());
        } else {
            let packet = decode(row["hex"].as_str().unwrap());
            parts.last_mut().unwrap().push(packet);
        }
    }
    parts
}

fn put(h: &mut Harness, pos: IVec3, slot: usize, item: &str, count: u8) {
    let item = stack(item, count).into_slot();
    assert!(command_set_container_slot(h.world(), pos, slot, item));
}

/// The item and count in `slot` of the container at `pos`, as saved.
fn held(h: &mut Harness, pos: IVec3, slot: usize) -> (String, u8) {
    let saved = h.saved(pos);
    let stack = saved.items.item(slot).unwrap();
    (stack.item_id().to_owned(), stack.count)
}

fn item(name: &str, count: u8) -> (String, u8) {
    (name.to_owned(), count)
}

#[test]
fn two_brews_send_what_bds_sent() {
    let recorded = recorded();
    assert_eq!(recorded.len(), 8, "opening, seven requests");
    // BDS repeats a placed stack to its placer; this server only answers.
    let brew = |part: usize| -> Vec<Told> {
        let told: Vec<Told> = recorded[part].iter().filter_map(told).collect();
        assert!(matches!(told[0], Told::Slot(..)));
        told[1..].to_vec()
    };
    let (opening, first, second) = (
        recorded[0].iter().filter_map(told).collect::<Vec<_>>(),
        brew(6),
        brew(7),
    );
    // Which bottle slots the block shows, as each bottle went in.
    let shown: Vec<u32> = recorded[2..5]
        .iter()
        .flatten()
        .filter_map(|packet| match packet {
            McpePacketData::UpdateBlockPacket(update) => Some(update.block_runtime_id),
            _ => None,
        })
        .collect();
    assert_eq!((shown.len(), first.len(), second.len()), (3, 410, 407));

    with_world(GameMode::Survival, move |h| {
        h.place(STAND, "minecraft:brewing_stand", &[]);
        let ids = [
            h.give(0, "minecraft:potion", 1),
            h.give(1, "minecraft:potion", 1),
            h.give(2, "minecraft:potion", 1),
            h.give(3, "minecraft:blaze_powder", 1),
            h.give(4, "minecraft:nether_wart", 1),
            h.give(5, "minecraft:sugar", 1),
            h.give(6, "minecraft:glass_bottle", 1),
        ];
        let from = |slot: u8| (Name::Hotbarcontainer, slot, ids[usize::from(slot)]);
        h.packets();
        h.open(STAND);
        let ours = |h: &mut Harness| h.packets().iter().filter_map(told).collect::<Vec<_>>();
        assert_eq!(ours(h), opening);
        for (slot, to) in [
            (6, (BOTTLES, 1, 0)),
            (3, (BOTTLES, 1, 0)),
            (4, (FUEL, 4, 0)),
        ] {
            assert_eq!(h.take(1, from(slot), to), Status::Cannotplaceitem);
        }
        for (index, shown) in shown.into_iter().enumerate() {
            let slot = index as u8;
            assert_eq!(
                h.take(1, from(slot), (BOTTLES, slot + 1, 0)),
                Status::Success
            );
            let world = h.world();
            let state = kind_at(world, STAND).unwrap().1;
            assert_eq!(wire_block(world, state) as u32, shown, "bottle {slot}");
        }
        assert_eq!(h.take(1, from(4), (INPUT, 0, 0)), Status::Success);
        h.tick(20);
        assert!(ours(h).is_empty(), "nothing brews without fuel");
        assert_eq!(h.take(1, from(3), (FUEL, 4, 0)), Status::Success);
        h.tick(402);
        assert_eq!(ours(h), first);
        assert_eq!(h.take(1, from(5), (INPUT, 0, 0)), Status::Success);
        h.tick(402);
        assert_eq!(ours(h), second);
    });
}

#[test]
fn a_brew_stops_with_its_ingredient_and_costs_no_fuel() {
    with_world(GameMode::Survival, |h| {
        h.place(STAND, "minecraft:brewing_stand", &[]);
        put(h, STAND, 0, "minecraft:nether_wart", 2);
        put(h, STAND, 2, "minecraft:potion", 1);
        put(h, STAND, 4, "minecraft:blaze_powder", 1);
        h.tick(10);
        let brewing = |brew_time| BrewingState {
            brew_time,
            fuel_amount: 20,
            fuel_total: 20,
        };
        let live = |h: &mut Harness| container(h.world(), STAND).unwrap().brewing;
        assert_eq!(live(h), brewing(391));
        let wart = container(h.world(), STAND)
            .unwrap()
            .items
            .item(0)
            .unwrap()
            .net_id;
        h.open(STAND);
        // Taking one of two changes nothing, taking the last ends the brew.
        for left in [390, 0] {
            let to = (Name::Hotbarcontainer, u8::from(left == 0), 0);
            assert_eq!(h.take(1, (INPUT, 0, wart), to), Status::Success);
            h.tick(1);
            assert_eq!(live(h), brewing(left));
        }
        assert_eq!(
            h.saved(STAND).items.item(2).unwrap().damage,
            0,
            "still water"
        );
    });
}

/// The last blaze powder is gone when it is used, not a stack of none that
/// still fuels.
#[test]
fn a_used_up_powder_fuels_no_further_brew() {
    with_world(GameMode::Survival, |h| {
        h.place(STAND, "minecraft:brewing_stand", &[]);
        put(h, STAND, 0, "minecraft:nether_wart", 9);
        put(h, STAND, 1, "minecraft:potion", 1);
        put(h, STAND, 4, "minecraft:blaze_powder", 1);
        h.tick(1);
        let mut stand = container_mut(h.world(), STAND).unwrap();
        assert_eq!(stand.items.item(4).unwrap().item_id(), "");
        // As after its 20 brews.
        stand.brewing = BrewingState::default();
        h.tick(5);
        let stand = container(h.world(), STAND).unwrap();
        assert_eq!(stand.brewing, BrewingState::default());
    });
}

/// A running brew marks its chunk for saving a few times, not every tick, and
/// what is saved is never far behind.
#[test]
fn a_brew_is_saved_a_few_times_and_not_every_tick() {
    with_world(GameMode::Survival, |h| {
        h.place(STAND, "minecraft:brewing_stand", &[]);
        put(h, STAND, 0, "minecraft:nether_wart", 1);
        put(h, STAND, 1, "minecraft:potion", 1);
        put(h, STAND, 4, "minecraft:blaze_powder", 1);
        let chunk = h.chunk;
        let mut saves = 0;
        for _ in 0..401 {
            let mut flags = h.world().get_mut::<ChunkStateFlags>(chunk).unwrap();
            flags.clear_dirty();
            h.tick(1);
            let flags = h.world().get::<ChunkStateFlags>(chunk).unwrap();
            saves += u32::from(flags.is_dirty());
            let live = container(h.world(), STAND).unwrap().brewing;
            let saved = h.saved(STAND).brewing;
            assert_eq!(saved.fuel_amount, live.fuel_amount);
            let behind = saved.brew_time - live.brew_time;
            assert!((0..100).contains(&behind), "{behind} ticks behind");
        }
        assert_eq!(saves, 5);
        assert_eq!(h.saved(STAND).items.item(1).unwrap().damage, 4, "brewed");
    });
}

/// A stand saved in the middle of a brew goes on when its chunk loads.
#[test]
fn a_loaded_brewing_stand_goes_on_brewing() {
    with_world(GameMode::Survival, |h| {
        let pos = IVec3::new(20, 64, 3);
        let mut stand = BlockContainer::new(ContainerKind::BrewingStand, pos);
        for (slot, name) in [(0, "minecraft:nether_wart"), (3, "minecraft:potion")] {
            let _ = stand.items.set_item(slot, stack(name, 1).into_slot());
        }
        stand.brewing = BrewingState {
            brew_time: 2,
            fuel_amount: 1,
            fuel_total: 20,
        };
        let mut chunk = Chunk::new(1, 0);
        chunk.set_block(4, 64, 3, h.state("minecraft:brewing_stand", &[]));
        let actor = BlockEntity::from_bedrock_compound(stand.encode()).unwrap();
        assert!(chunk.set_block_entity(actor));
        let world = h.world();
        let entity = world
            .spawn((ChunkData::new(chunk), ChunkStateFlags::default()))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(1, 0), entity);
        h.tick(2);
        let live = container(h.world(), pos).expect("registered when its chunk loaded");
        assert_eq!(live.items.item(3).unwrap().damage, 4, "awkward");
        assert_eq!((live.brewing.brew_time, live.brewing.fuel_amount), (0, 0));
        assert!(live.items.item(0).unwrap().is_empty());
    });
}

#[test]
fn hoppers_feed_a_stand_by_face_and_take_its_bottles() {
    with_world(GameMode::Survival, |h| {
        let facing = |facing| [("facing_direction", StateValue::Int(facing))];
        let stand = IVec3::new(5, 65, 5);
        let (above, side, below) = (stand + IVec3::Y, stand - IVec3::X, stand - IVec3::Y);
        h.place(above, "minecraft:hopper", &facing(0));
        h.place(side, "minecraft:hopper", &facing(5));
        h.place(stand, "minecraft:brewing_stand", &[]);
        put(h, above, 0, "minecraft:dirt", 1);
        put(h, above, 1, "minecraft:nether_wart", 1);
        put(h, side, 0, "minecraft:nether_wart", 1);
        put(h, side, 1, "minecraft:blaze_powder", 1);
        put(h, side, 2, "minecraft:potion", 1);
        h.tick(10);
        assert_eq!(held(h, stand, 0), item("minecraft:nether_wart", 1));
        assert_eq!(held(h, stand, 1), item("minecraft:potion", 1));
        assert_eq!(
            held(h, above, 0),
            item("minecraft:dirt", 1),
            "brews nothing"
        );
        assert_eq!(
            held(h, side, 0),
            item("minecraft:nether_wart", 1),
            "not from a side"
        );
        h.place(below, "minecraft:hopper", &facing(2));
        h.tick(1);
        assert_eq!(held(h, below, 0), item("minecraft:potion", 1));
        assert_eq!(held(h, stand, 0), item("minecraft:nether_wart", 1), "stays");
    });
}
