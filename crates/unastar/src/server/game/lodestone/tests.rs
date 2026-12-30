//! Linking, asking and breaking through the packets of a client.

use jolyne::valentine::types::{
    BlockPos, EnumsItemUseInventoryTransactionActionType, InventoryTransactionPacketTransaction,
    ItemUseInventoryTransaction,
};
use jolyne::valentine::{InventoryTransactionPacket, McpePacketData};

use super::*;
use crate::entity::components::MainInventory;
use crate::item::enchant::{custom_name, with_custom_name};
use crate::network::outbound;
use crate::server::game::capture_replay::Replay;
use crate::server::game::world_stack;
use crate::world::block_entity::NetworkReader;

const LODESTONE: IVec3 = IVec3::new(2, -60, 0);
const COMPASS: &str = "minecraft:compass";

fn click(h: &mut Replay, block: IVec3) {
    h.route(
        InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(ItemUseInventoryTransaction {
                    action_type: EnumsItemUseInventoryTransactionActionType::Place,
                    position: BlockPos {
                        x: block.x,
                        y: block.y,
                        z: block.z,
                    },
                    face: 1,
                    ..Default::default()
                }),
            ),
            ..Default::default()
        }
        .into(),
    );
    h.tick();
}

fn slot(h: &mut Replay, slot: usize) -> ItemStack {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(slot).cloned().unwrap_or_default()
}

/// The number in a lodestone compass.
fn tracked(stack: &ItemStack) -> i32 {
    assert_eq!(stack.item_id(), LODESTONE_COMPASS);
    match item_tag(stack).unwrap().0.get(TRACKING_HANDLE) {
        Some(NBTTag::Int(handle)) => handle.0,
        other => panic!("no number: {other:?}"),
    }
}

/// The server's words on lodestones since the last look: what, which, and
/// the data.
fn told(h: &mut Replay) -> Vec<(Action, i32, tag::Compound)> {
    h.drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::PositionTrackingDbServerBroadcastPacket(told) => {
                let data = told.positiontrackingdata.0;
                let NBTTag::Compound(fields) =
                    NBTTag::read(&mut data.as_ref(), NetworkReader).unwrap()
                else {
                    panic!("a compound");
                };
                Some((told.action, told.id.value, fields))
            }
            _ => None,
        })
        .collect()
}

fn ask(h: &mut Replay, handle: i32) {
    h.route(
        PositionTrackingDbClientRequestPacket {
            action: Request::Query,
            id: PositionTrackingId { value: handle },
        }
        .into(),
    );
}

/// A player with `count` compasses beside a lodestone.
fn beside_a_lodestone(count: u8) -> Replay {
    let mut h = Replay::new();
    h.set(LODESTONE, "minecraft:lodestone");
    let compass = world_stack(h.world(), COMPASS, count).unwrap();
    h.put(0, compass);
    h.select(0);
    h.tick();
    h.drain();
    h
}

#[test]
fn a_compass_used_on_a_lodestone_points_to_it_until_it_is_gone() {
    let mut h = beside_a_lodestone(2);
    // Any other block does nothing to it.
    click(&mut h, IVec3::new(1, -61, 0));
    assert_eq!(slot(&mut h, 0).count, 2);

    // One of the two is linked and goes to the next free slot, then the
    // other where it is. Both know the lodestone by the same number.
    click(&mut h, LODESTONE);
    assert_eq!(slot(&mut h, 0).item_id(), COMPASS);
    assert_eq!(slot(&mut h, 0).count, 1);
    let handle = tracked(&slot(&mut h, 1));
    click(&mut h, LODESTONE);
    assert_eq!(tracked(&slot(&mut h, 0)), handle);
    h.drain();

    ask(&mut h, handle);
    let told_now = told(&mut h);
    assert_eq!(told_now.len(), 1);
    let (action, id, fields) = &told_now[0];
    assert_eq!((*action, *id), (Action::Update, handle));
    assert_eq!(
        fields.0.get("pos"),
        Some(&NBTTag::List(tag::List(vec![int(2), int(-60), int(0)])))
    );
    assert_eq!(fields.0.get("dim"), Some(&int(0)));
    assert_eq!(fields.0.get("status"), Some(&byte(STATUS_FOUND)));

    h.set(LODESTONE, "minecraft:air");
    h.tick();
    let told_now = told(&mut h);
    assert_eq!(told_now.len(), 1);
    assert_eq!((told_now[0].0, told_now[0].1), (Action::Destroy, handle));
    ask(&mut h, handle);
    assert_eq!(told(&mut h)[0].0, Action::NotFound);

    // A lodestone in the same place is another one, until the compass is
    // used on it.
    h.set(LODESTONE, "minecraft:lodestone");
    ask(&mut h, handle);
    assert_eq!(told(&mut h)[0].0, Action::NotFound);
    click(&mut h, LODESTONE);
    let relinked = tracked(&slot(&mut h, 0));
    assert_ne!(relinked, handle);
    h.drain();
    ask(&mut h, relinked);
    assert_eq!(told(&mut h)[0].0, Action::Update);
}

#[test]
fn a_linked_compass_keeps_its_name_and_a_creative_one_stays() {
    let mut h = beside_a_lodestone(1);
    let player = h.player;
    let named = with_custom_name(&slot(&mut h, 0), Some("Home"));
    h.put(0, named);
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    click(&mut h, LODESTONE);
    assert_eq!(slot(&mut h, 0).item_id(), COMPASS);
    let linked = slot(&mut h, 1);
    tracked(&linked);
    assert_eq!(custom_name(&linked).as_deref(), Some("Home"));
}

/// The number is saved with the lodestone: its chunk brings it back, and
/// whoever was told there is none hears of it.
#[test]
fn a_loaded_chunk_brings_its_lodestones_back() {
    let mut h = beside_a_lodestone(1);
    click(&mut h, LODESTONE);
    let handle = tracked(&slot(&mut h, 0));
    let world = h.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let column = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    world.insert_resource(Lodestones::default());
    h.drain();
    ask(&mut h, handle);
    assert_eq!(told(&mut h)[0].0, Action::NotFound);
    h.world().entity_mut(chunk).insert(column);
    h.world().flush();
    let told_now = told(&mut h);
    assert_eq!(told_now.len(), 1);
    assert_eq!((told_now[0].0, told_now[0].1), (Action::Update, handle));
    // The next compass gets the same number.
    let compass = world_stack(h.world(), COMPASS, 1).unwrap();
    h.put(0, compass);
    click(&mut h, LODESTONE);
    assert_eq!(tracked(&slot(&mut h, 0)), handle);
}

/// The list is saved with the world: after a restart a lodestone is known
/// before its chunk loads. One that is not there when it does is forgotten, and
/// told.
#[test]
fn a_saved_list_knows_lodestones_whose_chunk_is_not_loaded() {
    let mut h = beside_a_lodestone(1);
    click(&mut h, LODESTONE);
    let handle = tracked(&slot(&mut h, 0));
    let record = h.world().resource::<Lodestones>().to_record();
    let restarted = Lodestones::from_record(&record.expect("a list")).expect("it reads back");

    let world = h.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let column = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    world.insert_resource(restarted);
    h.drain();
    ask(&mut h, handle);
    let told_now = told(&mut h);
    assert_eq!((told_now[0].0, told_now[0].1), (Action::Update, handle));

    h.world().entity_mut(chunk).insert(column);
    h.world().flush();
    assert!(told(&mut h).is_empty(), "it is where it was");
    let world = h.world();
    let mut column = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    let (x, y, z) = world_to_local_coords(LODESTONE.x, LODESTONE.y, LODESTONE.z);
    column.inner.set_block(x, y, z, BlockId::AIR.0);
    world.entity_mut(chunk).insert(column);
    world.flush();
    let told_now = told(&mut h);
    assert_eq!(told_now.len(), 1);
    assert_eq!((told_now[0].0, told_now[0].1), (Action::Destroy, handle));
    assert_eq!(h.world().resource::<Lodestones>().to_record(), None);
}

#[test]
fn a_list_that_makes_no_sense_is_none() {
    let record = |list: Vec<i32>| {
        let list = Tag::IntArray(list);
        Lodestones::from_record(&write_record(&BTreeMap::from([(LIST.to_owned(), list)])))
    };
    assert!(record(vec![7, 1, 2, 3, 4]).is_some());
    assert!(record(vec![7, 1, 2, 3]).is_none(), "a row is cut");
    assert!(record(vec![7, 9, 2, 3, 4]).is_none(), "no such dimension");
    let twice = vec![7, 0, 2, 3, 4, 7, 0, 5, 3, 4];
    assert!(record(twice).is_none(), "one number for two");
    assert!(Lodestones::from_record(b"?").is_none());
}

/// Where a lodestone is, a player is told only of those whose compass it has
/// or had when it asked.
#[test]
fn only_a_player_with_its_compass_is_told_where_a_lodestone_is() {
    let mut h = beside_a_lodestone(1);
    click(&mut h, LODESTONE);
    let compass = slot(&mut h, 0);
    let handle = tracked(&compass);
    let player = h.player;
    h.clear();
    h.drain();
    let asked = |h: &mut Replay| {
        ask(h, handle);
        told(h).pop().expect("an answer").0
    };
    assert_eq!(asked(&mut h), Action::NotFound);

    // In a chest: only while it is open.
    let chest = IVec3::new(3, -60, 1);
    h.set(chest, "minecraft:chest");
    let set = containers::command_set_container_slot(h.world(), chest, 4, compass.clone());
    assert!(set);
    assert_eq!(asked(&mut h), Action::NotFound);
    assert!(containers::open(h.world(), player, chest));
    assert_eq!(asked(&mut h), Action::Update);
    // It asked with the compass before it, so it stays told.
    let set = containers::command_set_container_slot(h.world(), chest, 4, ItemStack::empty());
    assert!(set);
    assert_eq!(asked(&mut h), Action::Update);

    // Who never had one hears nothing when the lodestone goes.
    h.world().entity_mut(player).remove::<Asked>();
    h.set(LODESTONE, "minecraft:air");
    h.tick();
    assert!(told(&mut h).is_empty());
}

#[test]
fn players_who_know_a_lodestone_share_the_news_of_it() {
    let mut h = Replay::new();
    let mut queues: Vec<_> = (0..4)
        .map(|index| {
            let (tx, rx) = outbound::channel(8);
            let session = PlayerSession::new(90 + index, String::new(), None, None, tx);
            h.world().spawn((session, Asked(VecDeque::from([7]))));
            rx
        })
        .collect();
    tell(h.world(), Action::Update, 7, Place::new(0, LODESTONE));
    let told: Vec<_> = queues
        .iter_mut()
        .flat_map(outbound::Receiver::drain)
        .collect();
    assert_eq!((told.len(), outbound::encodings(&told)), (4, 1));
}

#[test]
fn a_client_that_keeps_asking_is_answered_so_often_a_tick() {
    let mut h = beside_a_lodestone(1);
    for handle in 0..i32::from(MAX_REQUESTS) + 50 {
        ask(&mut h, handle);
    }
    assert_eq!(told(&mut h).len(), usize::from(MAX_REQUESTS));
    h.tick();
    ask(&mut h, 1);
    assert_eq!(told(&mut h).len(), 1);
}

/// Numbers stay out of the range BDS counts through, and a number that is
/// already taken is not taken over by a copied block actor.
#[test]
fn numbers_are_drawn_above_those_of_bds_and_kept() {
    let mut lodestones = Lodestones::default();
    let here = Place::new(0, IVec3::ZERO);
    // The same block of another dimension is another place.
    let there = Place::new(1, IVec3::ZERO);
    assert!(lodestones.fresh_handle() >= FIRST_HANDLE);
    assert!(lodestones.note(1, here));
    assert!(!lodestones.note(1, there), "a copy of the first");
    assert!(!lodestones.note(2, here), "it has a number");
    assert_eq!(lodestones.forget(here), Some(1));
    assert_eq!(lodestones.forget(here), None);
    assert!(lodestones.note(1, there));
}
