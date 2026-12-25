//! Boats and minecarts: their spawn packets and falls against BDS 1.26.51,
//! and what they do on rails, on water, to each other and to mobs. Steering
//! is in `player_life/tests/boats.rs`.

use std::collections::{BTreeSet, HashMap};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::BlockPos;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause as Cause;
use unastar_data::actor_identifiers::ActorType;
use unastar_data::actor_picks;
use unastar_data::game_rules::GameRuleValue;
use unastar_rules::ids::Enchantment;
use zuri_nbt::NBTTag;
use zuri_nbt::encoding::LittleEndian;

use super::environment::set_layers;
use super::facets::{Arena, SURFACE, block, floor};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{
    ActiveEffect, EffectType, GameMode, MainInventory, OnGround, PlayerState, Position, Rotation,
    Tags, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects;
use crate::entity::mob::combat::fire::ignite;
use crate::entity::mob::combat::{Hit, hurt_mob, kill_mob, player_attack};
use crate::entity::mob::components::explode::Fuse;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::vehicle::OutOfControl;
use crate::entity::mob::components::{
    ItemHopper, KnockbackPower, RandomLookAroundGoal, RandomStrollGoal, RideableConfig,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::mounts::screen::{container_slots, store};
use crate::entity::mob::persistence::{Exchanged, encode_for_tests, restore_mob};
use crate::entity::mob::*;
use crate::entity::projectile::{LaunchSpec, launch_with};
use crate::entity::riding::{Boarding, Leave, dismount, mount, mount_of, riders_of, seat_data};
use crate::entity::spawn_item_drop;
use crate::entity::vehicle::place::summoned_at;
use crate::item::enchant::with_enchantments;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::{block_at, set_block};
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::server::game::world_stack;
use crate::world::chunk::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkViewers};
use crate::world::rules::{Difficulty, GameRule, GameRules};
use crate::world::weather::lightning;

const BOAT: &str = "minecraft:boat";
const CHEST_BOAT: &str = "minecraft:chest_boat";
const CART: &str = "minecraft:minecart";
const TNT_CART: &str = "minecraft:tnt_minecart";
const COMMAND_CART: &str = "minecraft:command_block_minecart";
const CHEST_CART: &str = "minecraft:chest_minecart";
const HOPPER_CART: &str = "minecraft:hopper_minecart";
const RAIL: &str = "minecraft:rail";
const POWERED: &str = "minecraft:golden_rail";
const ACTIVATOR: &str = "minecraft:activator_rail";
const BOATS: [&str; 2] = [BOAT, CHEST_BOAT];
const CARTS: [&str; 5] = [CART, TNT_CART, COMMAND_CART, CHEST_CART, HOPPER_CART];
/// The height of a cart on a flat rail on the floor.
const ON_RAIL: f64 = SURFACE + 0.15;

// `rail_direction`s.
const NORTH_SOUTH: i32 = 0;
const EAST_WEST: i32 = 1;
const UP_WEST: i32 = 3;
const SOUTH_EAST: i32 = 6;
const SOUTH_WEST: i32 = 7;
const NORTH_WEST: i32 = 8;
const NORTH_EAST: i32 = 9;

fn world_of(seed: u64) -> Arena {
    floor(seed, Difficulty::Easy, GameMode::Survival)
}

/// `name` with some of its states set.
pub(super) fn state(name: &str, values: &[(&str, StateValue)]) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(name).expect(name);
    values
        .iter()
        .fold(entry.default_state_id, |state, (key, value)| {
            entry.with_state_value(state, key, *value).expect(key)
        })
}

/// A rail of `kind` at `pos`, put there without any block update.
pub(super) fn rail(a: &mut Arena, pos: IVec3, kind: &str, direction: i32, on: bool) {
    let mut values = vec![("rail_direction", StateValue::Int(direction))];
    if kind != RAIL {
        values.push(("rail_data_bit", StateValue::Byte(u8::from(on))));
    }
    set_layers(a, pos, state(kind, &values), block("minecraft:air"));
}

/// Rails of `kind` on the floor from x 2 to 11 at z 8.
fn track(a: &mut Arena, kind: &str, on: bool) {
    for x in 2..=11 {
        rail(a, IVec3::new(x, 64, 8), kind, EAST_WEST, on);
    }
}

fn velocity(a: &mut Arena, actor: Entity) -> DVec3 {
    a.world().get::<Velocity>(actor).unwrap().0
}

fn set_velocity(a: &mut Arena, actor: Entity, to: DVec3) {
    a.world().get_mut::<Velocity>(actor).unwrap().0 = to;
}

/// A mob that stays where it is put.
fn still(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    mob
}

pub(super) fn exists(a: &mut Arena, actor: Entity) -> bool {
    a.world().get_entity(actor).is_ok()
}

fn variant(a: &mut Arena, actor: Entity) -> Option<i32> {
    appearance_id(a.world().get::<EntityMetadata>(actor)?, ids::VARIANT)
}

/// One hit of `damage` by the player, or by nobody.
pub(super) fn hit(a: &mut Arena, target: Entity, damage: f32, cause: Cause, by_player: bool) {
    let attacker = by_player.then_some(a.player);
    hurt_mob(
        a.world(),
        target,
        Hit {
            damage,
            cause,
            attacker,
            by_player,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
}

#[test]
fn vehicles_spawn_as_bds_sends_them() {
    for (identifier, bytes, rise) in [
        (
            BOAT,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/boat.bin"
            )[..],
            0.375,
        ),
        (
            CART,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/minecart.bin"
            )[..],
            0.35,
        ),
        (
            TNT_CART,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/tnt_minecart.bin"
            )[..],
            0.35,
        ),
        (
            COMMAND_CART,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/command_block_minecart.bin"
            )[..],
            0.35,
        ),
        (
            CHEST_CART,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/chest_minecart.bin"
            )[..],
            0.35,
        ),
        (
            HOPPER_CART,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/hopper_minecart.bin"
            )[..],
            0.35,
        ),
        (
            CHEST_BOAT,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/chest_boat.bin"
            )[..],
            0.375,
        ),
    ] {
        let mut a = world_of(1);
        let native = native(bytes);
        // BDS summoned them at y 136.
        assert!((f64::from(native.position.y) - 136.0 - rise).abs() < 1e-4);
        let feet = DVec3::new(4.5, SURFACE + 2.0, 4.5);
        let vehicle = a.adult(identifier, feet);
        assert_add_actor_matches(a.world(), identifier, vehicle, &native);
        a.world().get_mut::<Rotation>(vehicle).unwrap().yaw = 90.0;
        a.ticks(1);
        let added = a
            .packets()
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::AddActorPacket(add) if add.actor_type == native.actor_type => {
                    Some(add)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("the player is not shown {identifier}"));
        assert!((f64::from(added.position.y) - feet.y - rise).abs() < 1e-4);
        assert_eq!(added.velocity, native.velocity);
        assert_eq!((added.y_head_rotation, added.y_body_rotation), (0.0, 0.0));
    }
}

/// The falls of `mob/net/testdata/bds-1.26.51-replication.json`, tick by
/// tick: a cart from 20 blocks up, and a cart and a boat on a column whose
/// top, then the rest, is taken away. A fall of four blocks breaks no boat.
#[test]
fn vehicles_fall_as_on_bds() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../net/testdata/bds-1.26.51-replication.json")).unwrap();
    for (trial, identifier, column) in [
        ("minecart|fall-32|natural", CART, false),
        ("minecart|rest-fall|natural", CART, true),
        // BDS's were a plain minecart and boat; the others fall by the same
        // rule.
        ("minecart|rest-fall|natural", COMMAND_CART, true),
        ("minecart|rest-fall|natural", CHEST_CART, true),
        ("minecart|rest-fall|natural", HOPPER_CART, true),
        ("boat|rest-fall|natural", BOAT, true),
        ("boat|rest-fall|natural", CHEST_BOAT, true),
    ] {
        // BDS's floor was at y -60.
        let samples: Vec<(f64, bool)> = fixture["trials"][trial]["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sample| {
                let height = sample[1].as_f64().unwrap() + 60.0 + SURFACE;
                (height, sample[3].as_u64() == Some(1))
            })
            .collect();
        let mut a = world_of(2);
        let fill = |a: &mut Arena, heights: std::ops::RangeInclusive<i32>, name: &str| {
            for y in heights {
                a.set_block(IVec3::new(4, y, 4), name);
            }
        };
        if column {
            fill(&mut a, 64..=69, "minecraft:stone");
        }
        let vehicle = a.adult(identifier, DVec3::new(4.5, samples[0].0, 4.5));
        for (tick, (height, on_ground)) in samples.iter().enumerate().skip(1) {
            match tick {
                41 if column => fill(&mut a, 68..=69, "minecraft:air"),
                81 if column => fill(&mut a, 64..=69, "minecraft:air"),
                _ => {}
            }
            a.ticks(1);
            let feet = a.feet(vehicle).y;
            assert!(
                (feet - height).abs() < 1e-4,
                "{trial}, tick {tick}: {feet} for {height}"
            );
            let ground = a.world().get::<OnGround>(vehicle).unwrap().0;
            assert_eq!(ground, *on_ground, "{trial}, tick {tick}");
        }
    }
}

#[test]
fn a_cart_goes_round_a_ring_of_rails() {
    let mut a = world_of(3);
    let ring = [
        (4, 4, SOUTH_EAST),
        (5, 4, EAST_WEST),
        (6, 4, SOUTH_WEST),
        (6, 5, NORTH_SOUTH),
        (6, 6, NORTH_WEST),
        (5, 6, EAST_WEST),
        (4, 6, NORTH_EAST),
        (4, 5, NORTH_SOUTH),
    ];
    for (x, z, direction) in ring {
        rail(&mut a, IVec3::new(x, 64, z), RAIL, direction, false);
    }
    // Walls all around and inside: a tunnel one block wide.
    for x in 3..=7 {
        for z in 3..=7 {
            if !ring.iter().any(|(rx, rz, _)| (*rx, *rz) == (x, z)) {
                a.set_block(IVec3::new(x, 64, z), "minecraft:stone");
            }
        }
    }
    let cart = a.adult(CART, DVec3::new(5.5, ON_RAIL, 4.5));
    set_velocity(&mut a, cart, DVec3::X * 0.4);
    let mut visited = BTreeSet::new();
    for _ in 0..80 {
        let before = a.feet(cart);
        a.ticks(1);
        let feet = a.feet(cart);
        assert!((feet.y - ON_RAIL).abs() < 1e-9, "off the rails at {feet}");
        assert!(feet.distance(before) <= 0.8, "{before} to {feet}");
        let cell = feet.floor().as_ivec3();
        assert!(
            ring.iter().any(|(x, z, _)| (*x, *z) == (cell.x, cell.z)),
            "left the ring at {feet}"
        );
        visited.insert((cell.x, cell.z));
    }
    assert_eq!(visited.len(), ring.len(), "{visited:?}");
}

#[test]
fn a_cart_rolls_down_a_slope_and_climbs_one() {
    let slope = |a: &mut Arena| {
        a.set_block(IVec3::new(4, 64, 8), "minecraft:stone");
        rail(a, IVec3::new(4, 65, 8), RAIL, EAST_WEST, false);
        rail(a, IVec3::new(5, 64, 8), RAIL, UP_WEST, false);
        for x in 6..=12 {
            rail(a, IVec3::new(x, 64, 8), RAIL, EAST_WEST, false);
        }
    };
    let mut a = world_of(4);
    slope(&mut a);
    let cart = a.adult(CART, DVec3::new(5.5, SURFACE + 0.6, 8.5));
    a.ticks(60);
    let feet = a.feet(cart);
    assert!(feet.x > 6.0 && (feet.y - ON_RAIL).abs() < 1e-9, "{feet}");

    let mut a = world_of(5);
    slope(&mut a);
    let cart = a.adult(CART, DVec3::new(6.9, ON_RAIL, 8.5));
    set_velocity(&mut a, cart, DVec3::X * -0.4);
    let mut top = f64::MIN;
    for _ in 0..12 {
        a.ticks(1);
        top = top.max(a.feet(cart).y);
    }
    assert!((top - ON_RAIL - 1.0).abs() < 1e-9, "{top}");
}

#[test]
fn powered_rails_speed_carts_up_to_their_top_speed_and_stop_them() {
    // Their definitions author no `max_speed`: the published 0.4.
    const TOP: f64 = 0.4;
    for identifier in CARTS {
        let mut a = world_of(6);
        track(&mut a, POWERED, true);
        let cart = a.adult(identifier, DVec3::new(2.5, ON_RAIL, 8.5));
        set_velocity(&mut a, cart, DVec3::X * 0.05);
        let mut fastest: f64 = 0.0;
        for _ in 0..20 {
            let before = a.feet(cart).x;
            a.ticks(1);
            fastest = fastest.max(a.feet(cart).x - before);
        }
        assert!((fastest - TOP).abs() < 1e-6, "{identifier}: {fastest}");

        let mut a = world_of(7);
        track(&mut a, POWERED, false);
        let cart = a.adult(identifier, DVec3::new(2.5, ON_RAIL, 8.5));
        set_velocity(&mut a, cart, DVec3::X * TOP);
        a.ticks(10);
        assert_eq!(velocity(&mut a, cart), DVec3::ZERO, "{identifier}");
        let rest = a.feet(cart);
        assert!(rest.x < 4.0, "{identifier}: {rest}");

        // From rest it is sent away from the block its rail ends at.
        let mut a = world_of(8);
        track(&mut a, POWERED, true);
        a.set_block(IVec3::new(1, 64, 8), "minecraft:stone");
        let cart = a.adult(identifier, DVec3::new(2.5, ON_RAIL, 8.5));
        a.ticks(10);
        assert!(a.feet(cart).x > 3.0, "{identifier}");
    }
}

#[test]
fn a_cart_stops_at_a_wall_and_off_its_rails() {
    let mut a = world_of(9);
    track(&mut a, RAIL, false);
    a.set_block(IVec3::new(6, 64, 8), "minecraft:stone");
    let cart = a.adult(CART, DVec3::new(3.5, ON_RAIL, 8.5));
    set_velocity(&mut a, cart, DVec3::X * 0.4);
    a.ticks(20);
    let feet = a.feet(cart);
    assert!(feet.x <= 6.0 - 0.49 + 1e-6, "in the wall at {feet}");

    let mut a = world_of(10);
    track(&mut a, RAIL, false);
    let cart = a.adult(CART, DVec3::new(11.5, ON_RAIL, 8.5));
    set_velocity(&mut a, cart, DVec3::X * 0.4);
    a.ticks(40);
    let feet = a.feet(cart);
    assert!((12.0..14.0).contains(&feet.x), "{feet}");
    assert!((feet.y - SURFACE).abs() < 1e-9, "{feet}");
    assert!(velocity(&mut a, cart).x < 1e-3);
}

#[test]
fn an_activator_rail_throws_riders_out_only_while_it_is_on() {
    for on in [true, false] {
        let mut a = world_of(11);
        rail(&mut a, IVec3::new(8, 64, 8), ACTIVATOR, EAST_WEST, on);
        let cart = a.adult(CART, DVec3::new(8.5, ON_RAIL, 8.5));
        let pig = still(&mut a, "minecraft:pig", DVec3::new(4.5, SURFACE, 4.5));
        mount(a.world(), pig, cart, Boarding::Placed).unwrap();
        a.ticks(5);
        // Beside the cart, it is not pulled back in at once.
        assert_eq!(mount_of(a.world(), pig).is_none(), on);
    }
}

#[test]
fn a_tnt_minecart_goes_off_by_rail_fall_and_fire() {
    let lit = |a: &mut Arena, cart: Entity| a.world().get::<Fuse>(cart).is_some();
    for on in [true, false] {
        let mut a = world_of(12);
        rail(&mut a, IVec3::new(8, 64, 8), ACTIVATOR, EAST_WEST, on);
        let cart = a.adult(TNT_CART, DVec3::new(8.5, ON_RAIL, 8.5));
        a.ticks(3);
        assert_eq!(lit(&mut a, cart), on);
        // Its definition's fuse is 4 seconds.
        a.ticks(60);
        assert!(exists(&mut a, cart));
        a.ticks(30);
        assert_eq!(exists(&mut a, cart), !on);
    }
    // Its rule keeps it from being lit at all.
    let mut a = world_of(13);
    a.world()
        .resource_mut::<crate::world::rules::GameRules>()
        .tnt_explodes = false;
    rail(&mut a, IVec3::new(8, 64, 8), ACTIVATOR, EAST_WEST, true);
    let cart = a.adult(TNT_CART, DVec3::new(8.5, ON_RAIL, 8.5));
    a.ticks(5);
    assert!(!lit(&mut a, cart));

    for (height, explodes) in [(3.0, false), (4.0, true)] {
        let mut a = world_of(14);
        let cart = a.adult(TNT_CART, DVec3::new(8.5, SURFACE + height, 8.5));
        a.ticks(40);
        assert_eq!(!exists(&mut a, cart), explodes, "from {height}");
        assert!(a.take_drops().is_empty() || explodes);
    }

    let mut a = world_of(15);
    let cart = a.adult(TNT_CART, DVec3::new(8.5, SURFACE, 8.5));
    hit(&mut a, cart, 100.0, Cause::EntityExplosion, false);
    // As TNT blocks do: BDS's two went off 15 and 17 ticks after.
    a.ticks(8);
    assert!(exists(&mut a, cart), "it goes off, it does not break");
    a.ticks(34);
    assert!(!exists(&mut a, cart));

    // Fire lights its own fuse of 4 seconds: gone 81 ticks later on BDS.
    let mut a = world_of(16);
    let cart = a.adult(TNT_CART, DVec3::new(8.5, SURFACE, 8.5));
    a.ticks(2);
    hit(&mut a, cart, 1.0, Cause::Fire, false);
    a.ticks(78);
    assert!(exists(&mut a, cart));
    a.ticks(6);
    assert!(!exists(&mut a, cart));
}

/// The state value `key` of the block at `pos`.
fn value(a: &mut Arena, pos: IVec3, key: &str) -> Option<StateValue> {
    let state = block_at(a.world(), pos.into())?;
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state)?;
    entry.state_value(state, key)
}

#[test]
fn a_detector_rail_feels_minecarts_and_nothing_else() {
    let at = IVec3::new(8, 64, 8);
    let pressed = |a: &mut Arena| value(a, at, "rail_data_bit") == Some(StateValue::Byte(1));
    let lamp = |a: &mut Arena| block_at(a.world(), (8, 64, 9));
    let mut a = world_of(16);
    let detector = state(
        "minecraft:detector_rail",
        &[("rail_direction", StateValue::Int(EAST_WEST))],
    );
    set_block(a.world(), at, detector, false);
    let unlit = block("minecraft:redstone_lamp");
    set_block(a.world(), IVec3::new(8, 64, 9), unlit, false);
    a.ticks(4);

    let pig = still(&mut a, "minecraft:pig", DVec3::new(8.5, SURFACE, 8.5));
    a.ticks(10);
    assert!(!pressed(&mut a), "a pig is no minecart");
    a.world().despawn(pig);

    let cart = a.adult(CART, DVec3::new(8.5, ON_RAIL, 8.5));
    a.ticks(10);
    assert!(pressed(&mut a));
    assert_eq!(lamp(&mut a), Some(block("minecraft:lit_redstone_lamp")));
    a.ticks(40);
    assert!(pressed(&mut a), "it stays pressed under the cart");
    a.world().despawn(cart);
    a.ticks(40);
    assert!(!pressed(&mut a));
    assert_eq!(lamp(&mut a), Some(unlit));
}

/// The player clicks the top of the block at `pos` with `item`, two of which
/// it holds.
pub(super) fn click(a: &mut Arena, pos: IVec3, item: &str) {
    a.hold(item, 2);
    a.ticks(1);
    let stack = world_stack(a.world(), item, 2).unwrap();
    let id = i16::try_from(stack.item().unwrap().network_id()).unwrap();
    let click = jolyne::valentine::ItemUseInventoryTransaction {
        position: BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        face: 1,
        slot: 0,
        item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
            id,
            stacksize: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let player = a.player;
    a.world()
        .resource_mut::<BlockPacketQueue>()
        .0
        .push((player, BlockAction::BlockClick(click)));
    a.ticks(1);
}

pub(super) fn held(a: &mut Arena) -> u8 {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).unwrap().count
}

/// Every actor that came from a definition.
pub(super) fn actors(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .collect()
}

/// Every wood is placed as its own variant and breaks into its own item,
/// with a chest and without.
#[test]
fn a_boat_is_placed_and_broken_as_the_wood_it_is() {
    let woods = [
        "oak_boat",
        "spruce_boat",
        "birch_boat",
        "jungle_boat",
        "acacia_boat",
        "dark_oak_boat",
        "mangrove_boat",
        "bamboo_raft",
        "cherry_boat",
        "pale_oak_boat",
        "poplar_boat",
    ];
    let numbered = || woods.into_iter().enumerate();
    let boats = BOATS
        .into_iter()
        .flat_map(|actor| numbered().map(move |(number, wood)| (actor, number, wood)));
    for (actor, number, wood) in boats {
        let item = if actor == CHEST_BOAT {
            let (tree, kind) = wood.rsplit_once('_').unwrap();
            format!("minecraft:{tree}_chest_{kind}")
        } else {
            format!("minecraft:{wood}")
        };
        let mut a = world_of(20);
        a.move_player(DVec3::new(5.5, SURFACE, 5.5));
        click(&mut a, IVec3::new(7, 63, 8), &item);
        let placed = actors(&mut a);
        assert_eq!(placed.len(), 1, "{item}");
        let boat = placed[0];
        let kind = a.world().get::<MobKind>(boat).unwrap();
        assert_eq!(&*kind.0.identifier, actor, "{item}");
        assert_eq!(held(&mut a), 1, "{wood}: one used");
        let marked = a.world().get::<Exchanged>(boat).is_some();
        assert!(marked, "{wood}: saved with the player that placed it");
        assert_eq!(variant(&mut a, boat), Some(number as i32), "{wood}");
        let feet = a.feet(boat);
        assert!(feet.distance(DVec3::new(7.5, SURFACE, 8.5)) < 0.1, "{feet}");
        // A raft is flat: its riders sit higher.
        let seat = a.world().get::<RideableConfig>(boat).unwrap().seats[0];
        let height = if wood == "bamboo_raft" { 0.1 } else { -0.2 };
        assert!((seat.position.y - height).abs() < 1e-6, "{wood}: {seat:?}");
        hit(&mut a, boat, 4.0, Cause::EntityAttack, true);
        assert!(!exists(&mut a, boat));
        assert_eq!(a.take_drops(), [(item, 1)]);
    }
}

#[test]
fn a_minecart_is_placed_on_rails_only() {
    for cart in CARTS {
        let mut a = world_of(21);
        a.move_player(DVec3::new(5.5, SURFACE, 5.5));
        click(&mut a, IVec3::new(7, 63, 8), cart);
        assert!(actors(&mut a).is_empty(), "{cart}");
        assert_eq!(held(&mut a), 2);
        rail(&mut a, IVec3::new(7, 64, 8), RAIL, EAST_WEST, false);
        click(&mut a, IVec3::new(7, 64, 8), cart);
        let placed = actors(&mut a);
        assert_eq!(placed.len(), 1, "{cart}");
        let kind = a.world().get::<MobKind>(placed[0]).unwrap();
        assert_eq!(&*kind.0.identifier, cart);
        assert_eq!(held(&mut a), 1);
        assert!(a.world().get::<Exchanged>(placed[0]).is_some());
        let feet = a.feet(placed[0]);
        assert!(
            feet.distance(DVec3::new(7.5, ON_RAIL, 8.5)) < 1e-6,
            "{feet}"
        );
    }
}

/// Where `/summon` puts a boat, for every place of
/// `measured/technical/boat_spots.json`.
#[test]
fn a_summoned_boat_is_where_bds_puts_it() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/boat_spots.json"
    ))
    .unwrap();
    let cases = fixture["cases"].as_object().unwrap();
    let corner = DVec3::new(6.0, SURFACE, 6.0);
    for (name, case) in cases {
        let mut a = world_of(51);
        let mut asked = DVec3::new(0.5, 0.0, 0.5);
        if let Some(place) = name.strip_prefix("x ") {
            let (x, z) = place.split_once(", z ").unwrap();
            (asked.x, asked.z) = (x.parse().unwrap(), z.parse().unwrap());
        } else if let Some(up) = name.strip_suffix(" up") {
            asked.y = up.strip_prefix("centre, ").unwrap().parse().unwrap();
        } else {
            let beside = if name.ends_with("east") { 7 } else { 5 };
            for z in 5..=7 {
                a.set_block(IVec3::new(beside, 64, z), "minecraft:stone");
            }
        }
        let feet = summoned_at(a.world(), BOAT, corner + asked) - corner;
        let bds = DVec3::from_array(std::array::from_fn(|axis| {
            case["rows"][0][2][axis].as_f64().unwrap()
        }));
        assert!(feet.distance(bds) < 1e-4, "{name}: {feet} for {bds}");
    }
    assert_eq!(cases.len(), 44);
    // The others stand where they were asked to.
    let mut a = world_of(52);
    let at = corner + DVec3::splat(0.5);
    assert_eq!(summoned_at(a.world(), CART, at), at);
}

/// Beside walls BDS was not measured at, a summoned boat is never left in the floor.
#[test]
fn a_summoned_boat_beside_a_wall_stands_on_the_floor() {
    let corner = DVec3::new(6.0, SURFACE, 6.0);
    let along = |x, z| IVec3::new(x, 64, z);
    let cases: [([IVec3; 3], [f64; 2], [f64; 2]); 3] = [
        // A wall to the south: the other side of the block is free.
        ([5, 6, 7].map(|x| along(x, 7)), [0.5, 0.5], [0.7, 0.3]),
        // Walls it reaches into without being moved aside.
        ([5, 6, 7].map(|z| along(5, z)), [0.2, 0.5], [0.2, 0.5]),
        ([5, 6, 7].map(|z| along(7, z)), [0.8, 0.5], [0.8, 0.5]),
    ];
    for (wall, [x, z], [to_x, to_z]) in cases {
        let mut a = world_of(53);
        for block in wall {
            a.set_block(block, "minecraft:stone");
        }
        let feet = summoned_at(a.world(), BOAT, corner + DVec3::new(x, 0.0, z)) - corner;
        let expected = DVec3::new(to_x, 0.0, to_z);
        assert!(feet.distance(expected) < 1e-4, "{feet} for {expected}");
    }
}

/// Hits add up, wear off, and leave one item, or none in creative.
#[test]
fn hits_break_a_vehicle_into_one_item() {
    let mut a = world_of(22);
    let cart = a.adult(CART, DVec3::new(8.5, SURFACE, 8.5));
    let strike = |a: &mut Arena, cart| hit(a, cart, 1.0, Cause::EntityAttack, true);
    for _ in 0..3 {
        strike(&mut a, cart);
    }
    assert!(exists(&mut a, cart));
    // It mends to half of what it bears, and a hit takes a fifth.
    a.ticks(40);
    for _ in 0..2 {
        strike(&mut a, cart);
    }
    for bad in [f32::NAN, 0.0, -5.0] {
        hit(&mut a, cart, bad, Cause::EntityAttack, true);
    }
    assert!(exists(&mut a, cart));
    let pig = still(&mut a, "minecraft:pig", DVec3::new(4.5, SURFACE, 4.5));
    mount(a.world(), pig, cart, Boarding::Placed).unwrap();
    strike(&mut a, cart);
    assert!(!exists(&mut a, cart));
    // A hit on what is gone does nothing.
    strike(&mut a, cart);
    assert_eq!(a.take_drops(), [(CART.to_owned(), 1)]);
    a.ticks(1);
    assert_eq!(mount_of(a.world(), pig), None);

    let player = a.player;
    *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    let cart = a.adult(CART, DVec3::new(8.5, SURFACE, 8.5));
    strike(&mut a, cart);
    assert!(!exists(&mut a, cart));
    assert!(a.take_drops().is_empty());
}

/// What BDS 1.26.51 leaves of each vehicle, by a blow
/// (`measured/technical/vehicle_sums.json`) and by `/kill`
/// (`vehicle_spawns.json`).
#[test]
fn a_broken_vehicle_leaves_what_bds_leaves() {
    let read = |json: &str| -> serde_json::Value { serde_json::from_str(json).unwrap() };
    let sums = read(include_str!(
        "../../../../../unastar-data/data/measured/technical/vehicle_sums.json"
    ));
    let spawns = read(include_str!(
        "../../../../../unastar-data/data/measured/technical/vehicle_spawns.json"
    ));
    for identifier in BOATS.into_iter().chain(CARTS) {
        let kind = identifier.trim_start_matches("minecraft:");
        let bds = |rows: &serde_json::Value| -> Vec<String> {
            let left = rows.as_array().unwrap().iter().map(|item| {
                let item = item.as_str().unwrap().trim_start_matches("item ");
                format!("minecraft:{}", item.trim_end_matches("*1"))
            });
            left.collect()
        };
        for by_kill in [false, true] {
            let left = if by_kill {
                // Not every kind was killed there; carts are alike.
                let case = &spawns["cases"][&format!("{kind} at 0.5 0.5")]["rows"][2][2];
                if case.is_null() {
                    continue;
                }
                bds(case)
            } else {
                bds(&sums["cases"][&format!("{kind}, 40 once")]["rows"][0][2][1])
            };
            let mut a = world_of(49);
            let vehicle = a.adult(identifier, DVec3::new(8.5, SURFACE, 8.5));
            if by_kill {
                assert!(kill_mob(a.world(), vehicle));
            } else {
                hit(&mut a, vehicle, 40.0, Cause::EntityAttack, false);
            }
            assert!(!exists(&mut a, vehicle));
            let ours: Vec<String> = a.take_drops().into_iter().map(|(item, _)| item).collect();
            assert_eq!(ours, left, "{identifier}, killed: {by_kill}");
        }
    }
}

/// `/kill` breaks a vehicle, which has no health to lose; without
/// `doEntityDrops` nothing is left of it, whatever breaks it.
#[test]
fn a_broken_vehicle_leaves_its_item_by_the_rule_of_entity_drops() {
    for drops in [true, false] {
        let mut a = world_of(43);
        a.world()
            .resource_mut::<GameRules>()
            .set_value("doEntityDrops", GameRuleValue::Bool(drops))
            .unwrap();
        for by_kill in [true, false] {
            let cart = a.adult(CART, DVec3::new(8.5, SURFACE, 8.5));
            if by_kill {
                assert!(kill_mob(a.world(), cart));
            } else {
                hit(&mut a, cart, 10.0, Cause::EntityAttack, true);
            }
            assert!(!exists(&mut a, cart));
            assert_eq!(a.take_drops().len(), usize::from(drops), "{by_kill}");
        }
    }
}

/// Water 3 deep on stone around (8, 8), its surface at the floor's.
fn pool(a: &mut Arena, water: u32, kept: u32) {
    for x in 4..=12 {
        for z in 4..=12 {
            a.set_block(IVec3::new(x, 60, z), "minecraft:stone");
            for y in 61..=63 {
                set_layers(a, IVec3::new(x, y, z), water, kept);
            }
        }
    }
}

#[test]
fn a_boat_comes_to_rest_on_water() {
    for identifier in BOATS {
        let mut a = world_of(23);
        pool(&mut a, block("minecraft:water"), block("minecraft:air"));
        let boat = a.adult(identifier, DVec3::new(8.5, SURFACE + 2.0, 8.5));
        let deep = a.adult(identifier, DVec3::new(5.5, 61.5, 5.5));
        a.ticks(200);
        for boat in [boat, deep] {
            // BDS's boats bob between 0.38 and 0.45 under the surface.
            let feet = a.feet(boat).y;
            assert!(
                (feet - (SURFACE - 0.42)).abs() < 1e-3,
                "{identifier}: {feet}"
            );
        }
    }
}

/// `buoyant`: flowing water carries a boat down its stream and leaves it against
/// the bank; one on still water, or with a player in it, stays.
#[test]
fn flowing_water_carries_a_boat_nobody_steers() {
    for identifier in BOATS {
        for (flows, driven) in [(true, false), (false, false), (true, true)] {
            let mut a = world_of(26);
            for x in 1..=8 {
                for z in 4..=12 {
                    a.set_block(IVec3::new(x, 62, z), "minecraft:stone");
                }
            }
            for x in 1..=8 {
                let depth = if flows { x - 1 } else { 0 };
                let water = state(
                    "minecraft:water",
                    &[("liquid_depth", StateValue::Int(depth))],
                );
                for z in 4..=12 {
                    set_layers(&mut a, IVec3::new(x, 63, z), water, block("minecraft:air"));
                }
            }
            let from = DVec3::new(2.5, SURFACE - 0.42, 8.5);
            let boat = a.adult(identifier, from);
            if driven {
                let player = a.player;
                mount(a.world(), player, boat, Boarding::Placed).unwrap();
            }
            a.ticks(120);
            let gone = a.feet(boat) - from;
            let what = format!("{identifier}, flows {flows}, driven {driven}: {gone}");
            assert!(gone.z.abs() < 1e-3, "{what}");
            if flows && !driven {
                assert!((3.0..6.5).contains(&gone.x), "{what}");
            } else {
                assert!(gone.x.abs() < 1e-3, "{what}");
            }
        }
    }
}

/// The definition's own events: over a downward column nobody steers the
/// boat, after 3 seconds it loses its buoyancy and its seats, and sinks.
#[test]
fn a_downward_bubble_column_sinks_a_boat() {
    for identifier in BOATS {
        let mut a = world_of(24);
        let column = state(
            "minecraft:bubble_column",
            &[("drag_down", StateValue::Byte(1))],
        );
        pool(&mut a, column, block("minecraft:water"));
        let boat = a.adult(identifier, DVec3::new(8.5, SURFACE - 0.29, 8.5));
        let pig = still(&mut a, "minecraft:pig", DVec3::new(2.5, SURFACE, 2.5));
        mount(a.world(), pig, boat, Boarding::Placed).unwrap();
        a.ticks(20);
        assert!(a.world().get::<OutOfControl>(boat).is_some());
        assert_eq!(mount_of(a.world(), pig), Some(boat), "{identifier}");
        a.ticks(60);
        assert!(a.world().get::<components::BuoyantConfig>(boat).is_none());
        assert_eq!(mount_of(a.world(), pig), None, "{identifier}");
        a.ticks(60);
        assert!((a.feet(boat).y - 61.0).abs() < 1e-9, "on the bottom");
    }
}

#[test]
fn mobs_get_into_a_boat_and_sit_as_what_they_are() {
    let mut a = world_of(25);
    let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE, 8.5));
    let pig = still(&mut a, "minecraft:pig", DVec3::new(9.4, SURFACE, 8.5));
    a.ticks(3);
    assert_eq!(riders_of(a.world(), boat), [pig]);
    let zombie = still(&mut a, "minecraft:zombie", DVec3::new(7.6, SURFACE, 8.5));
    a.ticks(3);
    assert_eq!(riders_of(a.world(), boat), [pig, zombie]);
    // An animal faces along the boat's own axis, a humanoid ahead.
    let seat = seat_data(a.world(), pig);
    assert_eq!((seat.lock_degrees, seat.turn), (Some(90.0), None));
    let seat = seat_data(a.world(), zombie);
    assert_eq!((seat.lock_degrees, seat.turn), (Some(90.0), Some(-90.0)));
    // It has two seats, and a boat does not get into a boat.
    let cow = still(&mut a, "minecraft:cow", DVec3::new(8.5, SURFACE, 9.6));
    let other = a.adult(BOAT, DVec3::new(8.5, SURFACE, 6.9));
    a.ticks(5);
    assert_eq!(mount_of(a.world(), cow), None);
    assert_eq!(mount_of(a.world(), other), None);
}

/// The chest takes the second seat.
#[test]
fn a_boat_with_a_chest_takes_one_mob_in() {
    let mut a = world_of(35);
    let boat = a.adult(CHEST_BOAT, DVec3::new(8.5, SURFACE, 8.5));
    let pig = still(&mut a, "minecraft:pig", DVec3::new(9.4, SURFACE, 8.5));
    a.ticks(3);
    assert_eq!(riders_of(a.world(), boat), [pig]);
    let seat = seat_data(a.world(), pig);
    assert_eq!((seat.lock_degrees, seat.turn), (Some(90.0), None));
    let zombie = still(&mut a, "minecraft:zombie", DVec3::new(7.6, SURFACE, 8.5));
    a.ticks(3);
    assert_eq!(mount_of(a.world(), zombie), None);
}

#[test]
fn carts_and_players_push_a_cart_along_its_rails() {
    for identifier in CARTS {
        let mut a = world_of(26);
        track(&mut a, RAIL, false);
        let resting = a.adult(identifier, DVec3::new(6.5, ON_RAIL, 8.5));
        let moving = a.adult(CART, DVec3::new(3.5, ON_RAIL, 8.5));
        set_velocity(&mut a, moving, DVec3::X * 0.4);
        a.ticks(40);
        let (pushed, pusher) = (a.feet(resting), a.feet(moving));
        assert!(pushed.x > 6.6, "{identifier}: {pushed}");
        assert!(pusher.x < pushed.x, "{pusher} went through {pushed}");
        assert_eq!(pushed.z, 8.5);

        let mut a = world_of(27);
        track(&mut a, RAIL, false);
        let cart = a.adult(identifier, DVec3::new(6.5, ON_RAIL, 8.5));
        a.move_player(DVec3::new(5.8, SURFACE, 8.5));
        a.ticks(20);
        let feet = a.feet(cart);
        assert!(feet.x > 6.6 && feet.z == 8.5, "{identifier}: {feet}");
    }
}

/// A sneaking player does not push a boat (its `legacy_boat` preset).
#[test]
fn a_player_pushes_a_boat_unless_it_sneaks() {
    let cases = BOATS.map(|boat| [(boat, false), (boat, true)]);
    for (identifier, sneaking) in cases.into_iter().flatten() {
        let mut a = world_of(34);
        let boat = a.adult(identifier, DVec3::new(8.5, SURFACE, 8.5));
        a.move_player(DVec3::new(8.5, SURFACE, 7.6));
        let player = a.player;
        a.world().entity_mut(player).insert(PlayerState {
            sneaking,
            ..Default::default()
        });
        a.ticks(10);
        let feet = a.feet(boat);
        assert_eq!(feet.z > 8.55, !sneaking, "sneaking {sneaking}: {feet}");
    }
}

/// A saved boat comes back as the same wood, with its rider; a boat and its
/// rider are each there once.
#[test]
fn a_boat_is_restored_with_its_wood_and_its_rider() {
    let mut a = world_of(28);
    a.move_player(DVec3::new(5.5, SURFACE, 5.5));
    click(&mut a, IVec3::new(7, 63, 8), "minecraft:bamboo_raft");
    let boat = actors(&mut a)[0];
    let pig = still(&mut a, "minecraft:pig", DVec3::new(4.5, SURFACE, 9.5));
    mount(a.world(), pig, boat, Boarding::Placed).unwrap();
    a.ticks(2);
    let world = a.world();
    let records = [boat, pig].map(|actor| encode_for_tests(world, actor));
    world.despawn(boat);
    world.despawn(pig);
    a.ticks(1);
    let [boat, pig] = records.map(|record| restore_mob(a.world(), &record).unwrap());
    apply_pending_definitions(a.world());
    a.ticks(2);
    assert_eq!(riders_of(a.world(), boat), [pig]);
    assert_eq!(variant(&mut a, boat), Some(7));
    assert_eq!(actors(&mut a).len(), 2);
    hit(&mut a, boat, 10.0, Cause::EntityAttack, true);
    assert_eq!(a.take_drops(), [("minecraft:bamboo_raft".to_owned(), 1)]);
}

/// A lead pulls a boat after its holder, by the distances of its definition:
/// from 4 blocks on.
#[test]
fn a_boat_follows_on_a_lead() {
    for identifier in BOATS {
        let mut a = world_of(29);
        let boat = a.adult(identifier, DVec3::new(8.5, SURFACE, 8.5));
        a.move_player(DVec3::new(8.5, SURFACE, 6.5));
        a.hold("minecraft:lead", 1);
        a.interact(boat);
        a.move_player(DVec3::new(8.5, SURFACE, 1.5));
        a.ticks(60);
        let left = a.feet(boat).distance(DVec3::new(8.5, SURFACE, 1.5));
        assert!(
            (1.0..4.5).contains(&left),
            "{identifier}: {left} blocks behind"
        );
    }
}

/// A lead ends at a boat's bow: with its bow to the holder it is slack where it pulls
/// one that turns its stern.
#[test]
fn a_lead_pulls_a_boat_by_its_bow() {
    for (yaw, pulled) in [(0.0, false), (180.0, true)] {
        let mut a = world_of(29);
        let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE, 8.5));
        a.move_player(DVec3::new(10.5, SURFACE, 8.5));
        a.hold("minecraft:lead", 1);
        a.interact(boat);
        a.world().get_mut::<Rotation>(boat).unwrap().yaw = yaw;
        // A boat's lead pulls beyond 4 blocks; its bow is 0.7 from its middle.
        let from = a.feet(boat);
        a.move_player(from + DVec3::X * 4.0);
        a.ticks(1);
        let gone = a.feet(boat).x - from.x;
        assert_eq!(gone > 0.01, pulled, "yaw {yaw}: {gone}");
    }
}

/// Vehicles of a kind rest on each other (`minecraft:is_stackable`).
#[test]
fn a_vehicle_rests_on_another() {
    for (identifier, height) in [
        (BOAT, 0.455),
        (CHEST_BOAT, 0.455),
        (CART, 0.7),
        (TNT_CART, 0.7),
        (CHEST_CART, 0.7),
        (HOPPER_CART, 0.7),
    ] {
        let mut a = world_of(30);
        a.adult(identifier, DVec3::new(8.5, SURFACE, 8.5));
        let upper = a.adult(identifier, DVec3::new(8.5, SURFACE + 1.5, 8.5));
        a.ticks(40);
        let feet = a.feet(upper).y;
        assert!(
            (feet - SURFACE - height).abs() < 1e-4,
            "{identifier}: {feet}"
        );
    }
}

#[test]
fn vehicles_belong_to_their_authored_families() {
    let mut a = world_of(31);
    for (identifier, family) in [
        (BOAT, "boat"),
        (CHEST_BOAT, "boat"),
        (CART, "minecart"),
        (TNT_CART, "minecart"),
        (COMMAND_CART, "minecart"),
        (CHEST_CART, "minecart"),
        (HOPPER_CART, "minecart"),
    ] {
        let vehicle = a.adult(identifier, DVec3::new(8.5, SURFACE, 8.5));
        for (name, is) in [(family, true), ("inanimate", true), ("mob", false)] {
            assert_eq!(is_family(a.world(), vehicle, name), is, "{identifier}");
        }
        a.world().despawn(vehicle);
    }
}

/// `minecraft:hurt_on_condition`: 4 damage a tick, which a boat does not
/// stand once.
#[test]
fn lava_breaks_a_boat() {
    for (identifier, item) in [
        (BOAT, "minecraft:oak_boat"),
        (CHEST_BOAT, "minecraft:oak_chest_boat"),
    ] {
        let mut a = world_of(32);
        pool(&mut a, block("minecraft:lava"), block("minecraft:air"));
        let boat = a.adult(identifier, DVec3::new(8.5, SURFACE - 0.5, 8.5));
        for _ in 0..5 {
            if !exists(&mut a, boat) {
                break;
            }
            a.ticks(1);
        }
        assert!(!exists(&mut a, boat), "{identifier}");
        assert_eq!(a.take_drops(), [(item.to_owned(), 1)]);
    }
}

/// Put `count` of `item` into `slot` of what `carrier` carries.
fn stow(a: &mut Arena, carrier: Entity, slot: usize, item: &str, count: u8) {
    let stack = world_stack(a.world(), item, count).unwrap();
    let mut slots = container_slots(a.world(), carrier).unwrap();
    slots.set_item(slot, stack).unwrap();
    store(a.world(), carrier, None, &slots);
}

/// What `carrier` carries: slot, item and count.
fn stowed(a: &mut Arena, carrier: Entity) -> Vec<(usize, String, u8)> {
    let slots = container_slots(a.world(), carrier).unwrap();
    slots
        .items()
        .filter(|(_, stack)| !stack.is_empty())
        .map(|(slot, stack)| (slot, stack.item_id().to_owned(), stack.count))
        .collect()
}

/// BDS 1.26.51 gives an item with the actor's saved chest for picking an
/// empty chest minecart or chest boat with its data: every slot is listed,
/// empty ones too. What is in the slots comes back with the actor.
#[test]
fn a_carried_chest_is_saved_as_bds_writes_it_and_comes_back() {
    for (identifier, actor) in [
        (CHEST_CART, ActorType::ChestMinecart),
        (CHEST_BOAT, ActorType::ChestBoat),
    ] {
        let picked = &actor_picks::vanilla().items[&actor];
        // The user data starts with the marker ff ff and the version 1.
        let bds = tags(&picked.data_user_data.as_ref().unwrap()[3..]);
        let mut a = world_of(36);
        let carrier = a.adult(identifier, DVec3::new(8.5, SURFACE, 8.5));
        let ours = tags(&encode_for_tests(a.world(), carrier));
        for name in ["ChestItems", "InventoryVersion"] {
            assert!(bds.contains_key(name), "{identifier}: {name}");
            assert_eq!(ours.get(name), bds.get(name), "{identifier}: {name}");
        }
        stow(&mut a, carrier, 0, "minecraft:cobblestone", 64);
        stow(&mut a, carrier, 26, "minecraft:diamond", 3);
        let before = stowed(&mut a, carrier);
        assert_eq!(before.len(), 2);
        let record = encode_for_tests(a.world(), carrier);
        a.world().despawn(carrier);
        let carrier = restore_mob(a.world(), &record).unwrap();
        apply_pending_definitions(a.world());
        a.ticks(1);
        assert_eq!(stowed(&mut a, carrier), before, "{identifier}");
    }
}

/// A chest minecart of a mineshaft BDS generated has a loot table instead of
/// items. It is rolled once, and the same seed gives the same.
#[test]
fn a_generated_chest_minecart_is_filled_once() {
    let mut a = world_of(39);
    let cart = a.adult(CHEST_CART, DVec3::new(8.5, SURFACE, 8.5));
    let mut record = tags(&encode_for_tests(a.world(), cart));
    a.world().despawn(cart);
    record.remove("ChestItems");
    let path = "loot_tables/chests/abandoned_mineshaft.json";
    record.insert("LootTable".to_owned(), NBTTag::String(path.into()));
    record.insert("LootTableSeed".to_owned(), NBTTag::Int(7i32.into()));
    let mut bytes = Vec::new();
    NBTTag::Compound(record.into())
        .write(&mut bytes, LittleEndian)
        .unwrap();
    let mut found = Vec::new();
    for _ in 0..2 {
        let cart = restore_mob(a.world(), &bytes).unwrap();
        found.push(stowed(&mut a, cart));
        let saved = encode_for_tests(a.world(), cart);
        assert!(!tags(&saved).contains_key("LootTable"));
        a.world().despawn(cart);
        let cart = restore_mob(a.world(), &saved).unwrap();
        assert_eq!(Some(&stowed(&mut a, cart)), found.last());
        a.world().despawn(cart);
    }
    assert!(!found[0].is_empty());
    assert_eq!(found[0], found[1]);
}

/// Its definition's own events: an activator rail that is on takes
/// `minecraft:item_hopper` away, one that is off gives it back.
#[test]
fn an_activator_rail_switches_a_hopper_minecart_off() {
    let at = IVec3::new(8, 64, 8);
    let mut a = world_of(37);
    rail(&mut a, at, ACTIVATOR, EAST_WEST, true);
    let cart = a.adult(HOPPER_CART, DVec3::new(8.5, ON_RAIL, 8.5));
    a.ticks(3);
    assert!(a.world().get::<ItemHopper>(cart).is_none());
    let stick = world_stack(a.world(), "minecraft:stick", 1).unwrap();
    let stick = spawn_item_drop(a.world(), DVec3::new(8.5, ON_RAIL, 8.5), stick, None);
    set_velocity(&mut a, stick.unwrap(), DVec3::ZERO);
    a.ticks(20);
    assert!(stowed(&mut a, cart).is_empty(), "off");
    rail(&mut a, at, ACTIVATOR, EAST_WEST, false);
    a.ticks(20);
    assert_eq!(stowed(&mut a, cart), [(0, "minecraft:stick".to_owned(), 1)]);
}

/// A comparator behind a detector rail reads what the minecart on it holds:
/// nothing 0, one item 1, all slots full 15.
#[test]
fn a_comparator_reads_the_chest_of_a_minecart_on_a_detector_rail() {
    for (identifier, slots, count, signal) in [
        (CART, 0, 0, 0),
        (CHEST_CART, 0, 0, 0),
        (CHEST_CART, 1, 1, 1),
        (CHEST_CART, 27, 64, 15),
        (HOPPER_CART, 5, 64, 15),
    ] {
        let mut a = world_of(38);
        for (x, state) in [
            (
                8,
                state(
                    "minecraft:detector_rail",
                    &[("rail_direction", StateValue::Int(EAST_WEST))],
                ),
            ),
            (
                9,
                state(
                    "minecraft:unpowered_comparator",
                    &[("minecraft:cardinal_direction", StateValue::Str("west"))],
                ),
            ),
            (10, block("minecraft:redstone_wire")),
        ] {
            set_block(a.world(), IVec3::new(x, 64, 8), state, false);
        }
        let cart = a.adult(identifier, DVec3::new(8.5, ON_RAIL, 8.5));
        for slot in 0..slots {
            stow(&mut a, cart, slot, "minecraft:cobblestone", count);
        }
        a.ticks(20);
        assert_eq!(
            value(&mut a, IVec3::new(8, 64, 8), "rail_data_bit"),
            Some(StateValue::Byte(1))
        );
        assert_eq!(
            value(&mut a, IVec3::new(10, 64, 8), "redstone_signal"),
            Some(StateValue::Int(signal)),
            "{identifier}: {slots} slots of {count}"
        );
    }
}

#[test]
fn flint_and_steel_lights_a_tnt_minecart() {
    let mut a = world_of(33);
    let cart = a.adult(TNT_CART, DVec3::new(8.5, SURFACE, 8.5));
    a.move_player(DVec3::new(8.5, SURFACE, 7.0));
    a.interact(cart);
    a.ticks(2);
    assert!(a.world().get::<Fuse>(cart).is_none(), "not by hand");
    a.hold("minecraft:flint_and_steel", 1);
    a.interact(cart);
    a.ticks(2);
    assert!(a.world().get::<Fuse>(cart).is_some());
    let flags = a.world().get::<ActorFlags>(cart).unwrap();
    assert!(flags.get(actor_flags::IGNITED).unwrap());
}

/// The player's `projectile` flies into what stands at (8.5, 8.5).
pub(super) fn shoot(a: &mut Arena, projectile: ActorType, potion: Option<u8>) {
    let player = a.player;
    let spec = LaunchSpec {
        potion,
        ..LaunchSpec::default()
    };
    let shot = launch_with(a.world(), player, projectile, None, spec).unwrap();
    a.world().entity_mut(shot).insert((
        Position(DVec3::new(8.5, SURFACE + 0.2, 6.5)),
        Velocity(DVec3::Z * 2.5),
    ));
    a.ticks(3);
}

/// A hit that breaks a vehicle takes it out of the world at once. What the
/// projectile, the weapon or the bolt goes on to do to its target finds
/// nothing there.
#[test]
fn nothing_follows_a_hit_that_broke_a_vehicle() {
    type Strike = fn(&mut Arena, Entity);
    // An arrow's aux value is its potion's plus one: 17 is slowness, 23
    // harming.
    let strikes: [(&str, Strike); 7] = [
        ("an arrow of slowness", |a, _| {
            shoot(a, ActorType::Arrow, Some(18));
        }),
        ("an arrow of harming", |a, _| {
            shoot(a, ActorType::Arrow, Some(24));
        }),
        ("a shulker bullet", |a, _| {
            shoot(a, ActorType::ShulkerBullet, None);
        }),
        ("an enchanted sword", |a, vehicle| {
            let sword = world_stack(a.world(), "minecraft:diamond_sword", 1).unwrap();
            let sword = with_enchantments(
                &sword,
                [
                    (Enchantment::FireAspect, 2),
                    (Enchantment::Knockback, 2),
                    (Enchantment::BaneOfArthropods, 5),
                ],
            );
            let player = a.player;
            let mut main = a.world().get_mut::<MainInventory>(player).unwrap();
            main.0.set_item(0, sword).unwrap();
            a.move_player(DVec3::new(8.5, SURFACE, 7.0));
            player_attack(a.world(), player, vehicle, &Default::default());
        }),
        ("a bolt of lightning", |a, _| {
            lightning::summon(a.world(), DVec3::new(8.5, SURFACE, 8.5));
        }),
        ("an explosion", |a, _| {
            let blast = Blast {
                centre: DVec3::new(8.5, SURFACE + 0.2, 7.0),
                damage_centre: DVec3::new(8.5, SURFACE + 0.2, 7.0),
                power: 4.0,
                source: None,
                breaks_blocks: false,
                causes_fire: false,
                max_resistance: f32::MAX,
                damage_scaling: 1.0,
                knockback_scaling: 1.0,
                drop_chance: 1.0,
                sound: "random.explode".into(),
            };
            explode(a.world(), &blast);
        }),
        ("a fire", |a, vehicle| {
            ignite(a.world(), vehicle, 100);
            hit(a, vehicle, 10.0, Cause::FireTick, false);
        }),
    ];
    for identifier in [BOAT, CART] {
        for (name, strike) in &strikes {
            let mut a = world_of(40);
            let vehicle = a.adult(identifier, DVec3::new(8.5, SURFACE, 8.5));
            // Worn, or a minecart bears a shulker bullet: 4 of the 5 it takes.
            hit(&mut a, vehicle, 1.0, Cause::EntityAttack, false);
            strike(&mut a, vehicle);
            a.ticks(2);
            assert!(!exists(&mut a, vehicle), "{identifier}, {name}");
        }
    }
}

/// What gives effects and fire asks first whether its target is there, and
/// a vehicle has no effects.
#[test]
fn a_vehicle_takes_no_effects() {
    let slow = || ActiveEffect::new(0, 200);
    let mut a = world_of(41);
    let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE, 8.5));
    let given = effects::give(a.world(), boat, EffectType::SLOWNESS, slow());
    assert_eq!(given, None);
    a.world().despawn(boat);
    let given = effects::give(a.world(), boat, EffectType::SLOWNESS, slow());
    assert_eq!(given, None);
    ignite(a.world(), boat, 100);
}

/// Carts that overlap push each other about, however many, and none is lost: each
/// stays on the rails or on the ground beyond their end, none
/// moves farther in a tick than a cart runs, and what speed they store is bounded.
#[test]
fn a_crowd_of_carts_never_runs_faster_than_one() {
    let mut a = world_of(42);
    for x in -15..=30 {
        rail(&mut a, IVec3::new(x, 64, 8), RAIL, EAST_WEST, false);
    }
    let carts: Vec<Entity> = (0..8)
        .map(|index| {
            let x = 8.1 + 0.1 * f64::from(index);
            a.adult(CART, DVec3::new(x, ON_RAIL, 8.5))
        })
        .collect();
    let mut spread = 0.0_f64;
    for tick in 0..200 {
        let before: Vec<DVec3> = carts.iter().map(|&cart| a.feet(cart)).collect();
        a.ticks(1);
        for (&cart, before) in carts.iter().zip(before) {
            let feet = a.feet(cart);
            let height = SURFACE - 1e-9..=ON_RAIL + 1e-9;
            assert!(height.contains(&feet.y), "tick {tick}: {feet}");
            let way = (feet - before).with_y(0.0).length();
            // The top speed of the definition is a 32-bit number.
            assert!(way <= f64::from(0.4_f32) + 1e-9, "tick {tick}: {way}");
            let speed = velocity(&mut a, cart).with_y(0.0).length();
            assert!(speed <= 8.0 + 1e-9, "tick {tick}: {speed}");
        }
        let places = carts.iter().map(|&cart| a.feet(cart).x);
        let (low, high) = places.fold((f64::MAX, f64::MIN), |(low, high), x| {
            (low.min(x), high.max(x))
        });
        spread = spread.max(high - low);
    }
    // They began 0.7 apart from first to last.
    assert!(spread > 1.2, "they stayed in a heap: {spread}");
}

/// A cart that was just set down lies along x, whatever its rails do. One
/// that runs into it along z moves it all the same.
#[test]
fn a_cart_moves_one_that_lies_across_its_rails() {
    let mut a = world_of(43);
    for z in 2..=11 {
        rail(&mut a, IVec3::new(8, 64, z), RAIL, NORTH_SOUTH, false);
    }
    let resting = a.adult(CART, DVec3::new(8.5, ON_RAIL, 6.5));
    let moving = a.adult(CART, DVec3::new(8.5, ON_RAIL, 3.5));
    set_velocity(&mut a, moving, DVec3::Z * 0.4);
    a.ticks(40);
    assert!(a.feet(resting).z > 6.6, "{}", a.feet(resting));
}

/// Blocks that are not loaded are solid, but no wall that takes the speed of
/// a cart: it waits for them and goes on.
#[test]
fn a_cart_waits_for_the_world_to_load() {
    let mut a = world_of(44);
    for x in 20..=31 {
        rail(&mut a, IVec3::new(x, 64, 8), RAIL, EAST_WEST, false);
    }
    let cart = a.adult(CART, DVec3::new(29.5, ON_RAIL, 8.5));
    set_velocity(&mut a, cart, DVec3::X * 0.4);
    a.ticks(40);
    let waiting = a.feet(cart);
    assert!((30.5..31.6).contains(&waiting.x), "{waiting}");
    let speed = velocity(&mut a, cart).x;
    assert!(speed > 0.2, "{speed}");

    let mut column = Chunk::new(2, 0);
    let rails = state(RAIL, &[("rail_direction", StateValue::Int(EAST_WEST))]);
    for x in 0..16 {
        for z in 0..16 {
            column.set_block(x, 63, z, block("minecraft:grass_block"));
        }
        column.set_block(x, 64, 8, rails);
    }
    let mut viewers = ChunkViewers::default();
    viewers.insert(a.player);
    let chunk = a.world().spawn((ChunkData::new(column), viewers)).id();
    a.world()
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(2, 0), chunk);
    a.ticks(10);
    assert!(a.feet(cart).x > 32.5, "{}", a.feet(cart));
}

/// The tags of an actor record.
pub(super) fn tags(record: &[u8]) -> HashMap<String, NBTTag> {
    match NBTTag::read(&mut &record[..], LittleEndian).unwrap() {
        NBTTag::Compound(compound) => compound.0,
        other => panic!("{other:?}"),
    }
}

/// A command block minecart of a world made on BDS keeps its command, and
/// every other tag this server has no use for, through a load and a save.
#[test]
fn a_minecart_is_saved_with_all_its_record_had() {
    let mut a = world_of(45);
    let cart = a.adult(COMMAND_CART, DVec3::new(8.5, SURFACE, 8.5));
    let mut record = tags(&encode_for_tests(a.world(), cart));
    a.world().despawn(cart);
    let unknown = [
        ("Command", NBTTag::String("say hi".into())),
        ("CustomDisplayTile", NBTTag::Byte(1u8.into())),
        ("DisplayOffset", NBTTag::Int(8i32.into())),
    ];
    for (name, value) in &unknown {
        record.insert((*name).to_owned(), value.clone());
    }
    let label = NBTTag::String("kept".into());
    let labels = NBTTag::List(zuri_nbt::tag::List(vec![label]));
    record.insert("Tags".to_owned(), labels);
    let mut bytes = Vec::new();
    NBTTag::Compound(record.into())
        .write(&mut bytes, LittleEndian)
        .unwrap();

    let cart = restore_mob(a.world(), &bytes).unwrap();
    a.ticks(5);
    let saved = tags(&encode_for_tests(a.world(), cart));
    for (name, value) in &unknown {
        assert_eq!(saved.get(*name), Some(value), "{name}");
    }
    assert!(saved.contains_key("Tags"));
    // What the actor lost since is not brought back from its old record.
    a.world().entity_mut(cart).remove::<Tags>();
    let saved = tags(&encode_for_tests(a.world(), cart));
    assert!(!saved.contains_key("Tags"));
    assert!(saved.contains_key("Command"));
}

/// `tntExplosionDropDecay` counts for a TNT minecart as for TNT: off, every
/// block it breaks drops; on, one in its power.
#[test]
fn a_tnt_minecart_drops_what_it_breaks_by_the_rule_of_tnt() {
    for decays in [false, true] {
        let mut a = world_of(46);
        a.world()
            .resource_mut::<GameRules>()
            .set(GameRule::TntExplosionDropDecay, decays);
        a.move_player(DVec3::new(-12.5, SURFACE, -12.5));
        let cart = a.adult(TNT_CART, DVec3::new(8.5, SURFACE, 8.5));
        hit(&mut a, cart, 100.0, Cause::EntityExplosion, false);
        // An explosion lights a fuse of half a second to two.
        for _ in 0..45 {
            if !exists(&mut a, cart) {
                break;
            }
            a.ticks(1);
        }
        assert!(!exists(&mut a, cart));
        let air = Some(block("minecraft:air"));
        let floor = (0..16).flat_map(|x| (0..16).map(move |z| (x, 63, z)));
        let broken = floor.filter(|at| block_at(a.world(), *at) == air).count() as u32;
        assert!(broken > 8, "{broken}");
        let dropped: u32 = a.take_drops().iter().map(|(_, count)| count).sum();
        if decays {
            assert!(dropped < broken, "{dropped} of {broken}");
        } else {
            assert_eq!(dropped, broken);
        }
    }
}

/// An enderman's own events (`minecraft:environment_sensor`): one in a
/// minecart does not teleport, and does again once it is out.
#[test]
fn an_enderman_teleports_only_while_it_rides_nothing() {
    let mut a = world_of(47);
    let cart = a.adult(CART, DVec3::new(8.5, SURFACE, 8.5));
    let enderman = still(&mut a, "minecraft:enderman", DVec3::new(4.5, SURFACE, 4.5));
    let teleports = |a: &mut Arena| {
        a.world()
            .get::<components::TeleportConfig>(enderman)
            .is_some()
    };
    assert!(teleports(&mut a));
    mount(a.world(), enderman, cart, Boarding::Placed).unwrap();
    a.ticks(3);
    assert_eq!(mount_of(a.world(), enderman), Some(cart));
    assert!(!teleports(&mut a));
    dismount(a.world(), enderman, Leave::Unseated);
    a.ticks(3);
    assert!(teleports(&mut a));
}

/// `doEntityDrops` off: the cart leaves nothing, what it held falls.
#[test]
fn a_cart_leaves_itself_only_while_entities_drop() {
    use unastar_data::game_rules::GameRuleValue;
    let mut a = world_of(50);
    a.world()
        .resource_mut::<GameRules>()
        .set_value("doentitydrops", GameRuleValue::Bool(false))
        .expect("a BDS rule");
    let cart = a.adult(CHEST_CART, DVec3::new(8.5, SURFACE, 8.5));
    let mut slots = container_slots(a.world(), cart).unwrap();
    let sticks = world_stack(a.world(), "minecraft:stick", 9).unwrap();
    slots.set_item(4, sticks).unwrap();
    store(a.world(), cart, None, &slots);
    hit(&mut a, cart, 5.0, Cause::EntityAttack, true);
    assert!(!exists(&mut a, cart));
    assert_eq!(a.take_drops(), [("minecraft:stick".to_owned(), 9)]);
}

/// Minecarts on powered and plain rails and off their end, every ten ticks as
/// BDS 1.26.51 had them (`testdata/bds-1.26.51-minecart.json`).
#[test]
fn a_minecart_runs_as_on_bds() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-minecart.json")).unwrap();
    let number = |value: &serde_json::Value| value.as_f64().unwrap();
    // The track of BDS starts here.
    const AT: i32 = -15;
    let mut compared = 0;
    for run in fixture["runs"].as_array().unwrap() {
        let name = run["name"].as_str().unwrap();
        let powered: Vec<i64> = run["powered"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_i64().unwrap())
            .collect();
        let mut a = world_of(48);
        for x in 0..run["length"].as_i64().unwrap() {
            let on = powered.contains(&x);
            let kind = if on { POWERED } else { RAIL };
            let pos = IVec3::new(AT + x as i32, 64, 8);
            rail(&mut a, pos, kind, EAST_WEST, on);
        }
        let (start, speed) = (number(&run["start"]), number(&run["speed"]));
        if speed == 0.0 {
            let before = AT + start.floor() as i32 - 1;
            a.set_block(IVec3::new(before, 64, 8), "minecraft:stone");
        }
        let start = DVec3::new(f64::from(AT) + start, ON_RAIL, 8.5);
        let cart = a.adult(CART, start);
        // The recorded speed already lost the friction of its first tick.
        set_velocity(&mut a, cart, DVec3::X * speed / 0.96);
        let mut tick = 0;
        for sample in run["samples"].as_array().unwrap() {
            let mut moved = 0.0;
            while tick < sample[0].as_u64().unwrap() {
                let before = a.feet(cart).x;
                a.ticks(1);
                moved = a.feet(cart).x - before;
                tick += 1;
            }
            let feet = a.feet(cart);
            let x = feet.x - f64::from(AT);
            let height = feet.y - SURFACE;
            let bds = [1, 2, 3].map(|column| number(&sample[column]));
            for (ours, bds) in [x, height, moved].into_iter().zip(bds) {
                assert!(
                    (ours - bds).abs() < 5e-4,
                    "{name}, tick {tick}: {ours}, {bds}"
                );
            }
            compared += 1;
        }
    }
    assert!(compared > 40, "{compared}");
}
