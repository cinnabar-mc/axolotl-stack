//! Paintings through the packets a player sends and the server tick. The
//! player of [`Replay`] stands in front of a stone wall three blocks east.

use jolyne::valentine::types::{
    BlockPos, EnumsItemUseInventoryTransactionActionType,
    EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    InventoryTransactionPacketTransaction, ItemUseInventoryTransaction,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{InventoryTransactionPacket, McpePacketData};

use bevy_ecs::system::RunSystemOnce;

use super::*;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{ItemEntityStack, MainInventory};
use crate::entity::mob::persistence::{
    RestoreError, Unsaved, restore_mob, snapshot_chunks, unload_mob, unsaved_chunks,
};
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::network::outbound;
use crate::server::game::blocks::write_block;
use crate::server::game::capture_replay::{FEET, Replay};
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::item_use::{ItemUseQueue, UseRequest};
use crate::server::game::waits::Waits;
use crate::world::ecs::{ChunkManager, ChunkStateFlags};
use unastar_rules::ids::Enchantment;

/// The wall's block the player clicks, and its west face.
const CLICKED: IVec3 = IVec3::new(3, -59, 0);
const WEST: u8 = 4;

/// The player with `count` paintings in front of a wall 4 high and 7 wide.
fn gallery(count: u8) -> Replay {
    let mut h = Replay::new();
    for y in -60..=-57 {
        for z in -3..=3 {
            h.set(IVec3::new(3, y, z), "minecraft:stone");
        }
    }
    let stack = world_stack(h.world(), IDENTIFIER, count).unwrap();
    h.put(0, stack);
    h.select(0);
    h.tick();
    h.drain();
    h
}

fn click(h: &mut Replay, block: IVec3, face: u8) {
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
                    face,
                    ..Default::default()
                }),
            ),
            ..Default::default()
        }
        .into(),
    );
    h.tick();
}

/// Everybody who comes to a painting shares its spawn, and everybody who leaves its removal.
#[test]
fn viewers_share_the_packets_of_a_painting() {
    let mut h = gallery(1);
    click(&mut h, CLICKED, WEST);
    let mut viewers: Vec<_> = (0..4)
        .map(|index| {
            let (tx, rx) = outbound::channel(8);
            let session = PlayerSession::new(90 + index, String::new(), None, None, tx);
            let player = h.world().spawn((session, Position(FEET))).id();
            (player, rx)
        })
        .collect();
    for (away, runs) in [(0.0, 1), (500.0, 2)] {
        for (player, _) in &viewers {
            h.world().get_mut::<Position>(*player).unwrap().0.x += away;
        }
        for _ in 0..runs {
            h.world().run_system_once(sync_viewers).unwrap();
        }
        let told: Vec<_> = viewers.iter_mut().flat_map(|(_, rx)| rx.drain()).collect();
        assert_eq!((told.len(), outbound::encodings(&told)), (4, 1), "{away}");
    }
}

/// Hit (or use) the actor viewers know by `runtime_id`.
fn act(h: &mut Replay, runtime_id: i64, action_type: ActionType) {
    h.route(
        InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(
                ItemUseOnActorInventoryTransaction {
                    runtime_id: ActorRuntimeId {
                        actor_runtime_id: runtime_id as u64,
                    },
                    action_type,
                    ..Default::default()
                },
            ),
            ..Default::default()
        }
        .into(),
    );
    h.tick();
}

fn hung_paintings(h: &mut Replay) -> Vec<(Entity, Painting, i64)> {
    let world = h.world();
    world
        .query::<(Entity, &Painting, &RuntimeId)>()
        .iter(world)
        .map(|(entity, painting, id)| (entity, *painting, id.0))
        .collect()
}

fn the_painting(h: &mut Replay) -> (Entity, Painting, i64) {
    let hung = hung_paintings(h);
    assert_eq!(hung.len(), 1, "one painting hangs: {hung:?}");
    hung[0]
}

fn held(h: &mut Replay) -> u8 {
    let player = h.player;
    h.world()
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .item(0)
        .map_or(0, |stack| stack.count)
}

/// How many painting items lie around.
fn dropped(h: &mut Replay) -> u32 {
    let world = h.world();
    world
        .query::<&ItemEntityStack>()
        .iter(world)
        .filter(|stack| stack.0.item_id() == IDENTIFIER)
        .map(|stack| u32::from(stack.0.count))
        .sum()
}

fn removed(packets: &[McpePacketData], id: i64) -> bool {
    packets.iter().any(|packet| {
        matches!(packet, McpePacketData::RemoveActorPacket(gone)
            if gone.target_actor_id.actor_unique_id == id)
    })
}

#[test]
fn a_click_hangs_the_largest_painting_that_fits_and_shows_it() {
    let mut h = gallery(3);
    click(&mut h, CLICKED, WEST);
    let packets = h.drain();
    let (_, painting, id) = the_painting(&mut h);
    assert_eq!((painting.motif.width, painting.motif.height), (4, 4));
    assert_eq!(held(&mut h), 2, "one is used up");
    let shown: Vec<_> = packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::AddPaintingPacket(add) => Some(add),
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].target_actor_id.actor_unique_id, id);
    assert_eq!(&*shown[0].motif, painting.motif.name.as_str());
    // It looks west, from the clicked block one down and two up, one to the
    // left (north) and two to the right.
    assert_eq!(shown[0].direction, 1);
    let at = &shown[0].position;
    assert_eq!((at.x, at.y, at.z), (3.0 - 1.0 / 32.0, -58.0, 1.0));

    // The wall is taken now: nothing more hangs there and none is used up.
    click(&mut h, CLICKED, WEST);
    // Nor on the floor.
    click(&mut h, IVec3::new(1, -61, 0), 1);
    the_painting(&mut h);
    assert_eq!(held(&mut h), 2);
}

/// A picture hangs over no gap and through no block that touches it or item
/// frame; torches may stand behind it.
#[test]
fn the_wall_and_the_space_before_it_choose_the_size() {
    /// Set `block` without the updates that would make it fall off.
    fn put(h: &mut Replay, at: IVec3, block: &str) {
        let state = crate::registry::BlockRegistry::vanilla()
            .default_state_id_by_name(block)
            .unwrap();
        write_block(h.world(), at, state, false);
    }
    /// The size hung after `build` changed the wall or the cells before it.
    fn hangs(build: impl Fn(&mut Replay)) -> Option<(u8, u8)> {
        let mut h = gallery(1);
        build(&mut h);
        click(&mut h, CLICKED, WEST);
        hung_paintings(&mut h)
            .first()
            .map(|(_, painting, _)| (painting.motif.width, painting.motif.height))
    }
    let before = CLICKED - IVec3::X;
    // Only the clicked block and the one above it are left.
    let narrow = hangs(|h| {
        for z in -3..=3 {
            for y in -60..=-57 {
                if z != 0 || y == -60 || y == -57 {
                    put(h, IVec3::new(3, y, z), "minecraft:air");
                }
            }
        }
    });
    assert_eq!(narrow, Some((1, 2)));
    // Something in the cell above and to the right leaves two cells, side by
    // side or one above the other.
    for block in ["minecraft:stone", "minecraft:frame"] {
        let beside = hangs(|h| put(h, before + IVec3::new(0, 1, 1), block));
        assert!(
            matches!(beside, Some((1, 2) | (2, 1))),
            "{block}: {beside:?}"
        );
    }
    let torches = hangs(|h| {
        for z in -1..=2 {
            put(h, IVec3::new(2, -60, z), "minecraft:torch");
        }
    });
    assert_eq!(torches, Some((4, 4)));
    let covered = hangs(|h| put(h, before, "minecraft:stone"));
    assert_eq!(covered, None);
}

#[test]
fn a_painting_falls_a_second_after_it_lost_its_wall() {
    let mut h = gallery(1);
    click(&mut h, CLICKED, WEST);
    let (_, painting, id) = the_painting(&mut h);
    let corner = painting.spot.corner + IVec3::X;
    h.set(corner, "minecraft:air");
    // Put back in time, it stays.
    for _ in 0..FALL_TICKS / 2 {
        h.tick();
    }
    h.set(corner, "minecraft:stone");
    for _ in 0..FALL_TICKS {
        h.tick();
    }
    the_painting(&mut h);
    h.drain();

    h.set(corner, "minecraft:air");
    for _ in 0..FALL_TICKS - 1 {
        h.tick();
    }
    the_painting(&mut h);
    for _ in 0..3 {
        h.tick();
    }
    assert!(hung_paintings(&mut h).is_empty());
    assert_eq!(dropped(&mut h), 1);
    assert!(removed(&h.drain(), id));
    // Nothing is left of it where it hung.
    let paintings = h.world().resource::<Paintings>();
    assert!(paintings.near.is_empty() && paintings.ids.is_empty());
    assert!(paintings.waiting.is_empty());
}

#[test]
fn a_hit_takes_a_painting_down_only_within_reach() {
    let mut h = gallery(2);
    let player = h.player;
    click(&mut h, CLICKED, WEST);
    let (_, _, id) = the_painting(&mut h);
    act(&mut h, id, ActionType::Interact);
    // Out of reach.
    let eye = FEET + DVec3::Y * PLAYER_EYE_HEIGHT;
    h.world().get_mut::<Position>(player).unwrap().0 = eye - DVec3::X * 4.0;
    act(&mut h, id, ActionType::Attack);
    h.world().get_mut::<Position>(player).unwrap().0 = eye;
    // As a spectator.
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Spectator;
    act(&mut h, id, ActionType::Attack);
    the_painting(&mut h);
    assert_eq!(dropped(&mut h), 0);

    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Survival;
    act(&mut h, id, ActionType::Attack);
    assert!(hung_paintings(&mut h).is_empty());
    assert_eq!(dropped(&mut h), 1);

    // A creative player gets none back and uses none up.
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    click(&mut h, CLICKED, WEST);
    assert_eq!(held(&mut h), 1);
    let (_, _, id) = the_painting(&mut h);
    act(&mut h, id, ActionType::Attack);
    assert!(hung_paintings(&mut h).is_empty());
    assert_eq!(dropped(&mut h), 1);
}

#[test]
fn explosions_and_projectiles_take_paintings_down() {
    let mut h = gallery(2);
    click(&mut h, CLICKED, WEST);
    let blast = Blast {
        centre: DVec3::new(1.0, -58.5, 1.0),
        damage_centre: DVec3::new(1.0, -58.5, 1.0),
        power: 1.0,
        source: None,
        breaks_blocks: false,
        causes_fire: false,
        max_resistance: f32::MAX,
        damage_scaling: 0.0,
        knockback_scaling: 0.0,
        drop_chance: 1.0,
        sound: "random.explode".into(),
    };
    // Behind the wall it does not see the painting.
    let behind = DVec3::new(4.5, -58.5, 1.0);
    explode(
        h.world(),
        &Blast {
            centre: behind,
            damage_centre: behind,
            ..blast.clone()
        },
    );
    the_painting(&mut h);
    explode(h.world(), &blast);
    assert!(hung_paintings(&mut h).is_empty());
    assert_eq!(dropped(&mut h), 1);

    click(&mut h, CLICKED, WEST);
    the_painting(&mut h);
    let snowball = world_stack(h.world(), "minecraft:snowball", 1).unwrap();
    h.put(1, snowball);
    h.select(1);
    let player = h.player;
    h.world()
        .resource_mut::<ItemUseQueue>()
        .0
        .push((player, UseRequest::UseAir));
    for _ in 0..20 {
        h.tick();
    }
    assert!(hung_paintings(&mut h).is_empty(), "the snowball hit it");
    assert_eq!(dropped(&mut h), 2);
}

/// What a player shot or threw at a painting is not lost with it: a trident and an
/// arrow lie there, and Loyalty brings the trident back.
#[test]
fn a_painting_swallows_no_trident_and_no_arrow() {
    const TRIDENT: &str = "minecraft:trident";
    for (weapon, loyalty, thrown) in [
        (TRIDENT, 0, TRIDENT),
        (TRIDENT, 3, TRIDENT),
        ("minecraft:bow", 0, "minecraft:arrow"),
    ] {
        let mut h = gallery(1);
        click(&mut h, CLICKED, WEST);
        the_painting(&mut h);
        let weapon = world_stack(h.world(), weapon, 1).unwrap();
        let loyal = (loyalty > 0).then_some((Enchantment::Loyalty, loyalty));
        h.put(1, with_enchantments(&weapon, loyal));
        let arrow = world_stack(h.world(), "minecraft:arrow", 1).unwrap();
        h.put(2, arrow);
        h.select(1);
        let player = h.player;
        for request in [UseRequest::UseAir, UseRequest::Release] {
            h.world()
                .resource_mut::<ItemUseQueue>()
                .0
                .push((player, request));
            for _ in 0..25 {
                h.tick();
            }
        }
        assert!(hung_paintings(&mut h).is_empty(), "{thrown} hit it");
        for _ in 0..40 {
            h.tick();
        }
        let world = h.world();
        let main = world.get::<MainInventory>(player).unwrap();
        let of = |stack: &&ItemStack| stack.item_id() == thrown;
        let carried = main.0.slots().iter().filter(of).count();
        let mut items = world.query::<&ItemEntityStack>();
        let lying = items.iter(world).map(|item| &item.0).filter(of).count();
        let expected = if loyalty > 0 { (1, 0) } else { (0, 1) };
        assert_eq!((carried, lying), expected, "{thrown}, Loyalty {loyalty}");
    }
}

#[test]
fn entity_drops_off_leaves_nothing() {
    let mut h = gallery(1);
    h.world()
        .resource_mut::<GameRules>()
        .set_value("doEntityDrops", GameRuleValue::Bool(false))
        .unwrap();
    click(&mut h, CLICKED, WEST);
    let (_, _, id) = the_painting(&mut h);
    act(&mut h, id, ActionType::Attack);
    assert!(hung_paintings(&mut h).is_empty());
    assert_eq!(dropped(&mut h), 0);
}

/// Every way a painting can look and every size comes back where it hung.
#[test]
fn a_painting_survives_a_reload() {
    for facing in [
        Horizontal::South,
        Horizontal::West,
        Horizontal::North,
        Horizontal::East,
    ] {
        for motif in paintings::motifs() {
            for cell in [IVec3::new(-7, 5, 9), IVec3::new(400_000, -60, -400_001)] {
                let size = (motif.width, motif.height);
                let spot = Spot::around(cell, facing, size);
                assert!(spot.cells().any(|filled| filled == cell));
                // As a record keeps it, in f32.
                let saved = spot.centre().as_vec3().as_dvec3();
                assert_eq!(Spot::centred(saved, facing, size), spot, "{}", motif.name);
            }
        }
    }

    let mut h = gallery(1);
    let world = h.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    // Nothing but the painting changes in the chunk since it was saved.
    world
        .get_mut::<ChunkStateFlags>(chunk)
        .unwrap()
        .clear_dirty();
    click(&mut h, CLICKED, WEST);
    let (entity, painting, _) = the_painting(&mut h);
    let world = h.world();
    assert!(
        unsaved_chunks(world, &Waits::default()).contains(&(chunk, Unsaved::Exchanged)),
        "its chunk is written with the player that used the item up"
    );
    let snapshot = snapshot_chunks(world, &[chunk], false).remove(0);
    assert_eq!(snapshot.mobs, [entity]);
    let record = snapshot.column.unwrap().actors.remove(0);
    unload_mob(world, entity);
    restore_mob(world, &record.nbt).unwrap();
    assert!(matches!(
        restore_mob(world, &record.nbt),
        Err(RestoreError::AlreadyLoaded(id)) if id == record.unique_id
    ));
    let (_, again, _) = the_painting(&mut h);
    assert_eq!(again, painting);
    // Its wall is still there when it is looked at.
    for _ in 0..FALL_TICKS + 2 {
        h.tick();
    }
    the_painting(&mut h);
    let world = h.world();
    assert!(restore(world, DVec3::NAN, 0, "Kebab", 5).is_none());
    assert!(restore(world, DVec3::ZERO, 0, "no such painting", 6).is_none());
}

/// A stack the client claims to hold is not what is hung.
#[test]
fn only_a_held_painting_hangs() {
    let mut h = gallery(1);
    h.put(0, ItemStack::empty());
    click(&mut h, CLICKED, WEST);
    assert!(hung_paintings(&mut h).is_empty());
}
