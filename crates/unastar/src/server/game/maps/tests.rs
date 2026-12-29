//! Maps through the server's own packets. What BDS gives for an empty map is
//! captured (`inventory/stations/testdata/bds-cartography.jsonl`); drawing and
//! sending are not, so these tests hold the server to its own rules.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::IVec3;
use jolyne::valentine::types::{
    ActorUniqueId, EnumsItemUseInventoryTransactionActionType as UseAction,
    EnumsMapDecorationType as Icon, InventoryTransactionPacketTransaction,
    ItemUseInventoryTransaction, MapInfoRequestPacketAnonClientPixelsProxy as ClientPixel,
};
use jolyne::valentine::{
    ClientboundMapItemDataPacket, InventoryTransactionPacket, MapCreateLockedCopyPacket,
    MapInfoRequestPacket, McpePacket, McpePacketData,
};

#[cfg(feature = "java-data")]
use super::data::Sought;
use super::data::tests::Drawer;
use super::data::{MapData, PIXELS, SIDE, pixel};
use super::frames::FramedMaps;
use super::items::{shown, with_map};
use super::record::StoredMap;
use super::views::MapViews;
use super::{MARKER_TICKS, Maps, PLAYER_COLUMNS};
use crate::entity::components::{
    HeldSlot, MainInventory, OffhandSlot, Player, PlayerSession, Position,
};
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::item::enchant::item_tag;
use crate::server::game::capture_replay::{Replay, SESSION, decode};
use crate::server::game::test_support::tick_until_viewed;
use crate::server::game::{GameServer, world_stack};
use crate::world::ecs::{ChunkManager, ChunkViewers};

const CAPTURE: &str = include_str!("../inventory/stations/testdata/bds-cartography.jsonl");

fn stack(h: &mut Replay, item: &str, count: u8) -> ItemStack {
    world_stack(h.world(), item, count).unwrap()
}

fn slot(h: &mut Replay, slot: usize) -> ItemStack {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(slot).unwrap().clone()
}

/// Use what is in the hand, as a click into the air does.
fn use_held(h: &mut Replay) {
    h.route(McpePacket::from(InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            ItemUseInventoryTransaction {
                action_type: UseAction::Use,
                ..Default::default()
            },
        )),
        ..Default::default()
    }));
}

fn ask(h: &mut Replay, id: i64, pixels: Vec<ClientPixel>) {
    h.route(McpePacket::from(MapInfoRequestPacket {
        map_unique_id: ActorUniqueId {
            actor_unique_id: id,
        },
        client_pixels_list: pixels,
    }));
}

/// The map packets of the next tick.
fn tick(h: &mut Replay) -> Vec<ClientboundMapItemDataPacket> {
    h.tick();
    h.drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::ClientboundMapItemDataPacket(map) => Some(map),
            _ => None,
        })
        .collect()
}

/// Columns of pixels in `packets`.
fn columns(packets: &[ClientboundMapItemDataPacket]) -> usize {
    packets
        .iter()
        .map(|packet| packet.width.unwrap_or(0) as usize)
        .sum()
}

/// What a client shows of a map.
struct Screen(Vec<Option<u32>>);

impl Screen {
    fn new() -> Self {
        Self(vec![None; PIXELS])
    }

    fn receive(&mut self, packets: &[ClientboundMapItemDataPacket]) {
        for packet in packets {
            let Some(pixels) = &packet.pixels else {
                continue;
            };
            let [width, height, left, top] =
                [packet.width, packet.height, packet.start_x, packet.start_y]
                    .map(|value| value.expect("a region") as usize);
            assert_eq!(pixels.len(), width * height);
            for (at, color) in pixels.iter().enumerate() {
                self.0[(top + at / width) * SIDE + left + at % width] = Some(*color);
            }
        }
    }

    fn at(&self, x: usize, z: usize) -> Option<u32> {
        self.0[z * SIDE + x]
    }
}

/// A player with a fresh map of scale 0 around the origin in its hand, its id
/// and the packets that sent all of it.
fn with_map_in_hand(locator: bool) -> (Replay, i64, Vec<ClientboundMapItemDataPacket>) {
    let mut h = Replay::new();
    // The whole stone platform above the player, so that none of it appears
    // later.
    let platform: Vec<IVec3> = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| IVec3::new(x * 16, 15, z * 16)))
        .collect();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !platform
        .iter()
        .all(|pos| h.world().block_at(*pos).is_some())
    {
        assert!(Instant::now() < deadline, "the platform never loaded");
        h.tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    let empty = stack(&mut h, "minecraft:empty_map", 1).with_damage(if locator { 2 } else { 0 });
    h.put(0, empty);
    h.select(0);
    h.drain();
    use_held(&mut h);
    let mut sent = tick(&mut h);
    let map = shown(&slot(&mut h, 0)).expect("a filled map took its place");
    assert_eq!(map.players, locator);
    // Every column once or twice while the pen crosses the map.
    for _ in 0..40 {
        sent.extend(tick(&mut h));
    }
    (h, map.id, sent)
}

#[test]
fn an_empty_map_becomes_the_filled_map_bds_gives() {
    let hex = CAPTURE
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .find(|record| record["seq"] == 375)
        .map(|record| record["hex"].as_str().unwrap().to_owned())
        .expect("the inventory after the use");
    let McpePacketData::InventoryContentPacket(after) = decode(&hex) else {
        panic!("an inventory");
    };

    let mut h = Replay::new();
    for (at, (item, count)) in [
        ("minecraft:stick", 1),
        ("minecraft:empty_map", 5),
        ("minecraft:paper", 4),
        ("minecraft:glass_pane", 4),
    ]
    .into_iter()
    .enumerate()
    {
        let stack = stack(&mut h, item, count);
        h.put(at, stack);
    }
    h.select(1);
    use_held(&mut h);
    h.tick();

    let ids = crate::server::game::types::block_network_ids(h.world());
    for (at, bds) in after.slots.iter().enumerate().take(36) {
        let ours = slot(&mut h, at);
        let wire = crate::server::game::inventory::wire_item(&ours, ids).unwrap_or_default();
        assert_eq!(
            (wire.id, wire.stacksize, wire.auxvalue),
            (bds.id, bds.stacksize, bds.auxvalue),
            "slot {at}"
        );
        let Some(map) = shown(&ours) else {
            continue;
        };
        // The same tags; the id is each server's own.
        let bds = ours.clone().with_nbt(bds.user_data_buffer.clone());
        let named = shown(&bds).expect("BDS names a map too");
        assert_eq!((named.players, map.players), (false, false));
        assert_eq!(item_tag(&with_map(&ours, named.id)), item_tag(&bds));
        assert!(h.world().resource::<Maps>().get(map.id).is_some());
    }
    assert!(shown(&slot(&mut h, 4)).is_some(), "the first free slot");
}

/// Every new map is a record that stays, so a player starts few at once.
#[test]
fn a_flood_of_clicks_starts_few_maps() {
    const AT_ONCE: usize = 8;
    let mut h = Replay::new();
    let empty = stack(&mut h, "minecraft:empty_map", 64);
    h.put(0, empty);
    h.select(0);
    for _ in 0..50 {
        use_held(&mut h);
    }
    h.tick();
    assert_eq!(h.world().resource::<Maps>().count(), AT_ONCE);
    assert_eq!(usize::from(slot(&mut h, 0).count), 64 - AT_ONCE);
}

#[test]
fn a_held_map_shows_the_blocks_around_its_holder() {
    let (mut h, id, sent) = with_map_in_hand(false);
    let first = &sent[0];
    assert_eq!(first.map_id.actor_unique_id, id);
    assert_eq!(first.creation_map_i_ds.as_ref().map(Vec::len), Some(1));
    assert!(sent[1..].iter().all(|map| map.creation_map_i_ds.is_none()));
    assert!(sent.iter().all(|map| map.decorations.is_none()));

    let mut screen = Screen::new();
    screen.receive(&sent);
    let pixels = h.world().resource::<Maps>().get(id).unwrap();
    let ours: Vec<_> = pixels.pixels().iter().copied().map(Some).collect();
    assert!(screen.0 == ours, "the client has the map as it is");
    // The flat top of the stone platform above the player in the middle shade,
    // and the void beyond it.
    assert_eq!(screen.at(64, 64), Some(pixel(0x606060)));
    assert_eq!(screen.at(100, 64), Some(0));

    // Nothing changes: nothing is sent.
    for _ in 0..40 {
        assert_eq!(columns(&tick(&mut h)), 0);
    }
    // One block higher than the platform: bright, with the stone south of it in
    // its shade. Only their column is sent.
    h.set(IVec3::new(3, 16, 0), "minecraft:red_wool");
    let mut later = Vec::new();
    for _ in 0..40 {
        later.extend(tick(&mut h));
    }
    assert_eq!(columns(&later), 1);
    assert_eq!(later[0].start_x, Some(67));
    screen.receive(&later);
    assert_eq!(screen.at(67, 64), Some(pixel(0x993333)));
    assert_eq!(screen.at(67, 65), Some(pixel(0x4f4f4f)));
}

#[test]
fn a_locator_map_marks_its_holder_and_a_plain_one_does_not() {
    let (_, _, sent) = with_map_in_hand(true);
    let marked = sent
        .iter()
        .find_map(|map| Some((map.decorations.as_ref()?, map.tracked_actor_i_ds.as_ref()?)));
    let (marks, subjects) = marked.expect("marks");
    let [mark] = &marks[..] else {
        panic!("{marks:?}");
    };
    // Facing east, half a block from the middle of the map.
    assert_eq!((mark.image_type, mark.rotation), (Icon::MarkerWhite, 12));
    assert_eq!((mark.x, mark.y), (1, 1));
    let player = subjects[0].entity_id.as_ref().map(|id| id.actor_unique_id);
    assert_eq!(player, Some(SESSION as i64));
}

/// The holder is marked on while the map is only carried, and no more once it is
/// gone.
#[test]
fn a_carried_locator_map_marks_its_bearer() {
    let marks = |h: &mut Replay, id| {
        // Marks are worked out every few ticks.
        for _ in 0..=MARKER_TICKS {
            tick(h);
        }
        let markers = h.world().resource::<super::Markers>();
        markers.lists.get(&id).map_or(0, |marks| marks.len())
    };
    let (mut h, id, _) = with_map_in_hand(true);
    let map = slot(&mut h, 0);
    h.put(0, ItemStack::empty());
    h.put(20, map);
    assert_eq!(marks(&mut h, id), 1);
    h.put(20, ItemStack::empty());
    assert_eq!(marks(&mut h, id), 0);
}

/// A client asks for the map it sees in somebody's hand and gets it while that
/// player holds it in its view; one in the other's inventory it does not see.
#[test]
fn a_map_in_another_players_hand_is_answered() {
    const ID: i64 = 42;
    let mut h = Replay::new();
    h.world()
        .resource_mut::<Maps>()
        .insert(ID, MapData::around(0, 0, 0, 0), 0);
    let filled = with_map(&stack(&mut h, "minecraft:filled_map", 1), ID);
    let viewer = h.player;
    let world = h.world();
    let at = *world.get::<Position>(viewer).unwrap();
    let mut main = MainInventory::default();
    main.0.set_item(3, filled).unwrap();
    let (tx, _rx) = crate::network::outbound::channel(1 << 12);
    let holder = world
        .spawn((
            Player,
            at,
            main,
            HeldSlot(0),
            OffhandSlot::default(),
            PlayerSession::new(77, "holder".into(), None, None, tx),
        ))
        .id();
    let here = [at.0.floor().as_ivec3()];
    tick_until_viewed(&mut h.server, viewer, &here, GameServer::tick);
    h.drain();
    h.tick();
    ask(&mut h, ID, Vec::new());
    assert_eq!(columns(&tick(&mut h)), 0, "it is not in a hand");

    h.world().get_mut::<HeldSlot>(holder).unwrap().0 = 3;
    h.tick();
    ask(&mut h, ID, Vec::new());
    let sent: usize = (0..4).map(|_| columns(&tick(&mut h))).sum();
    assert_eq!(sent, SIDE);
}

/// A client may name any map and send any pixels.
#[test]
fn only_a_map_the_player_has_in_view_is_answered() {
    const ID: i64 = 42;
    let mut h = Replay::new();
    let mut map = MapData::around(0, 0, 0, 0);
    map.draw(3, &[Some(pixel(0x123456)); SIDE]);
    h.world().resource_mut::<Maps>().insert(ID, map, 0);
    ask(&mut h, ID, Vec::new());
    ask(&mut h, 43, Vec::new());
    assert!(tick(&mut h).is_empty());

    // In the inventory, not in the hand: sent when the client asks.
    let filled = with_map(&stack(&mut h, "minecraft:filled_map", 1), ID);
    h.put(20, filled);
    assert!(tick(&mut h).is_empty());
    let forged = (0..PIXELS as u16)
        .map(|index| ClientPixel {
            pixel: 0xffff_ffff,
            index,
        })
        .collect();
    ask(&mut h, ID, forged);
    let mut screen = Screen::new();
    for _ in 0..4 {
        let sent = tick(&mut h);
        assert!(columns(&sent) <= PLAYER_COLUMNS);
        screen.receive(&sent);
    }
    let map = h.world().resource::<Maps>().get(ID).unwrap();
    let ours: Vec<_> = map.pixels().iter().copied().map(Some).collect();
    assert!(screen.0 == ours, "the server's pixels, not the client's");
    assert_eq!(screen.at(3, 9), Some(pixel(0x123456)));

    // A copy under an id the client chose is not made.
    h.route(McpePacket::from(MapCreateLockedCopyPacket {
        original_map_id: ActorUniqueId {
            actor_unique_id: ID,
        },
        new_map_id: ActorUniqueId {
            actor_unique_id: 77,
        },
    }));
    h.tick();
    assert_eq!(h.world().resource::<Maps>().count(), 1);
}

/// Who locks a map stays, whether the map is still promised or read, its record is damaged or
/// the player has an item of it; who names one that storage has not goes.
#[test]
fn only_a_map_that_is_certainly_nowhere_ends_a_session() {
    let mut h = Replay::new();
    let drawer = Arc::new(Drawer::default());
    let record = StoredMap::of(5, &MapData::around(0, 0, 0, 0)).encode();
    drawer.maps.lock().extend([(5, record), (6, vec![1, 2, 3])]);
    h.world().resource_mut::<Maps>().keep_in(drawer);
    let promised = MapData::around(0, 0, 0, 0);
    let promised = h.world().resource::<Maps>().promise(promised);
    let empty = stack(&mut h, "minecraft:filled_map", 1);
    h.put(3, with_map(&empty, 7));
    let player = h.player;
    let kicked = |h: &mut Replay| {
        let kicked = h.world().get::<crate::command::exec::Kicked>(player);
        kicked.is_some()
    };
    let lock = |h: &mut Replay, id: i64| {
        let named = |actor_unique_id| ActorUniqueId { actor_unique_id };
        h.route(McpePacket::from(MapCreateLockedCopyPacket {
            original_map_id: named(id),
            new_map_id: named(77),
        }));
    };
    for id in [promised, 5, 6, 7] {
        for _ in 0..3 {
            lock(&mut h, id);
            assert!(!kicked(&mut h), "{id}");
            h.tick();
        }
    }
    lock(&mut h, 8);
    assert!(!kicked(&mut h), "storage is asked first");
    h.tick();
    lock(&mut h, 8);
    assert!(kicked(&mut h));
}

#[test]
fn a_flood_of_requests_is_answered_once() {
    let (mut h, id, _) = with_map_in_hand(false);
    // The map is not sent in full again soon after it was.
    for _ in 0..200 {
        ask(&mut h, id, Vec::new());
    }
    assert_eq!(columns(&tick(&mut h)), 0);
    for _ in 0..100 {
        tick(&mut h);
    }
    let mut sent = 0;
    for _ in 0..20 {
        for _ in 0..200 {
            ask(&mut h, id, Vec::new());
        }
        let now = columns(&tick(&mut h));
        assert!(now <= PLAYER_COLUMNS);
        sent += now;
    }
    assert_eq!(sent, SIDE);
}

#[test]
fn a_map_put_away_is_not_sent_again_when_it_comes_back() {
    let (mut h, id, _) = with_map_in_hand(false);
    let player = h.player;
    let sees = |h: &mut Replay| {
        let views = h.world().get::<MapViews>(player).unwrap();
        views.views[&id].visible
    };
    assert!(sees(&mut h));
    let map = slot(&mut h, 0);
    h.clear();
    for _ in 0..41 {
        h.tick();
    }
    assert!(!sees(&mut h));
    // Changed while it was away.
    let mut maps = h.world().resource_mut::<Maps>();
    maps.get_mut(id).unwrap().draw(127, &[Some(1); SIDE]);
    h.put(0, map);
    let mut sent = tick(&mut h);
    sent.extend(tick(&mut h));
    assert!(sees(&mut h));
    assert!(sent.iter().any(|map| map.start_x == Some(127)));
    // Its holder draws on it meanwhile: eight columns a tick, not all of them.
    assert!(columns(&sent) <= 17, "{}", columns(&sent));
}

/// A creative client makes items with any user data.
#[test]
fn an_id_a_client_made_up_starts_no_map() {
    let mut h = Replay::new();
    let forged = with_map(&stack(&mut h, "minecraft:filled_map", 1), -9);
    h.put(0, forged);
    h.select(0);
    h.drain();
    for _ in 0..3 {
        ask(&mut h, -9, Vec::new());
        assert!(tick(&mut h).is_empty());
    }
    assert_eq!(h.world().resource::<Maps>().count(), 0);
}

#[test]
fn a_command_that_gives_a_map_starts_it() {
    let mut h = Replay::new();
    let player = h.player;
    let output = crate::command::run_as_player(h.world(), player, "/give @s filled_map");
    assert!(output.is_some_and(|output| output.is_success()));
    let given = shown(&slot(&mut h, 0)).expect("a map with an id");
    let map = h.world().resource::<Maps>().get(given.id).expect("started");
    assert_eq!((map.center, map.scale), ([0, 0], 0));

    // A ninth at once would be a map without a record: none is given.
    let mut give = || crate::command::run_as_player(h.world(), player, "/give @s filled_map");
    let given = (0..8).filter(|_| give().unwrap().is_success()).count();
    assert_eq!(given, 7);
    let carried = (0..36).filter(|at| !slot(&mut h, *at).is_empty()).count();
    assert_eq!(carried, 8);
    assert_eq!(h.world().resource::<Maps>().count(), 8);
}

/// A wall of more maps than are read at once: all of them are shown.
#[test]
fn a_wall_of_maps_from_storage_is_shown_whole() {
    const WALL: i64 = 100;
    let mut h = Replay::new();
    let drawer = Arc::new(Drawer::default());
    let map = MapData::around(0, 0, 0, 0);
    for id in 1..=WALL {
        let record = StoredMap::of(id, &map).encode();
        drawer.maps.lock().insert(id, record);
    }
    h.world().resource_mut::<Maps>().keep_in(drawer);
    let player = h.player;
    let deadline = Instant::now() + Duration::from_secs(30);
    let in_view = |h: &mut Replay| {
        let world = h.world();
        let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
        chunk
            .and_then(|chunk| world.get::<ChunkViewers>(chunk))
            .is_some_and(|viewers| viewers.contains(player))
    };
    while !in_view(&mut h) {
        assert!(Instant::now() < deadline, "the chunk never came");
        h.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut frames = h.world().resource_mut::<FramedMaps>();
    for id in 1..=WALL {
        frames.hang([(id % 16) as i32, (id / 16) as i32, 0], id);
    }
    let mut columns: HashMap<i64, i32> = HashMap::new();
    // 64 columns a tick, and up to 40 ticks until the player's view is looked at.
    for _ in 0..WALL as usize * SIDE / PLAYER_COLUMNS + 100 {
        for packet in tick(&mut h) {
            *columns.entry(packet.map_id.actor_unique_id).or_default() += packet.width.unwrap_or(0);
        }
    }
    assert_eq!(columns.len(), WALL as usize);
    assert!(
        columns.values().all(|sent| *sent == SIDE as i32),
        "{columns:?}"
    );
}

/// A chest's map says where it leads only once a player looks at it.
#[cfg(feature = "java-data")]
#[test]
fn an_explorer_map_leads_to_a_mineshaft_nobody_was_in() {
    use bevy_ecs::schedule::{IntoScheduleConfigs, Schedule};
    crate::world::search::tests::with_java_chunks(|chunks| {
        let mut h = Replay::new();
        // Not ticked from here on: only the systems of maps and searches run.
        h.world().insert_resource(chunks);
        let mut systems = Schedule::default();
        systems.add_systems((crate::world::search::finish, super::tick).chain());
        assert!(super::explorer_map(h.world(), "abandoned_camp_swampland").is_none());
        let map = super::explorer_map(h.world(), "buried_mineshaft").expect("Java has them");
        assert_eq!(map.damage, 24, "the pack's texture of this map");
        let id = shown(&map).unwrap().id;
        h.drain();
        h.put(20, map.clone());
        systems.run(h.world());
        let known = |h: &mut Replay| h.world().resource::<Maps>().get(id).unwrap().clone();
        assert_eq!(known(&mut h).leads_to.as_deref(), Some("buried_mineshaft"));

        // Searches that ended without an answer hold nothing up.
        let mut maps = h.world().resource_mut::<Maps>();
        for lost in 1..=20 {
            maps.sought.insert(lost, Sought::default());
        }
        h.put(0, map);
        h.select(0);
        let deadline = Instant::now() + Duration::from_secs(120);
        while known(&mut h).destination.is_none() {
            assert!(Instant::now() < deadline, "nothing was found");
            advance(&mut h);
            systems.run(h.world());
            std::thread::sleep(Duration::from_millis(2));
        }
        let map = known(&mut h);
        let [x, z] = map.destination.unwrap().block;
        let starts = crate::world::generator::JavaGenerator::new(12345);
        let starts = starts.structure_starts(x >> 4, z >> 4);
        assert!(!starts.is_empty(), "({x}, {z}) has a structure");
        assert_eq!((map.scale, map.leads_to), (2, None));
        for _ in 0..10 {
            advance(&mut h);
            systems.run(h.world());
        }
        let marked = h.drain().into_iter().any(|packet| match packet {
            McpePacketData::ClientboundMapItemDataPacket(map) => map
                .decorations
                .is_some_and(|marks| marks[0].image_type == Icon::BuriedMineshaft),
            _ => false,
        });
        assert!(marked, "the client is shown where it is");
    });
}

/// The next tick, without the rest of the server.
#[cfg(feature = "java-data")]
fn advance(h: &mut Replay) {
    let mut tick = h
        .world()
        .resource_mut::<crate::ecs::resources::TickCounter>();
    tick.increment();
}
