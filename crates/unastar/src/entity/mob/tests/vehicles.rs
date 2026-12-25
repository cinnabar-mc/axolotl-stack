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
    KnockbackPower, RandomLookAroundGoal, RandomStrollGoal, RideableConfig,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::*;
use crate::entity::projectile::{LaunchSpec, launch_with};
use crate::entity::riding::{Boarding, Leave, dismount, mount, mount_of, riders_of, seat_data};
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
const CART: &str = "minecraft:minecart";
const TNT_CART: &str = "minecraft:tnt_minecart";
const COMMAND_CART: &str = "minecraft:command_block_minecart";
const RAIL: &str = "minecraft:rail";
const POWERED: &str = "minecraft:golden_rail";
const ACTIVATOR: &str = "minecraft:activator_rail";
const CARTS: [&str; 3] = [CART, TNT_CART, COMMAND_CART];
/// The height of a cart on a flat rail on the floor.
const ON_RAIL: f64 = SURFACE + 1.0 / 16.0;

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
fn state(name: &str, values: &[(&str, StateValue)]) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(name).expect(name);
    values
        .iter()
        .fold(entry.default_state_id, |state, (key, value)| {
            entry.with_state_value(state, key, *value).expect(key)
        })
}

/// A rail of `kind` at `pos`, put there without any block update.
fn rail(a: &mut Arena, pos: IVec3, kind: &str, direction: i32, on: bool) {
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

fn exists(a: &mut Arena, actor: Entity) -> bool {
    a.world().get_entity(actor).is_ok()
}

fn variant(a: &mut Arena, actor: Entity) -> Option<i32> {
    appearance_id(a.world().get::<EntityMetadata>(actor)?, ids::VARIANT)
}

/// One hit of `damage` by the player, or by nobody.
fn hit(a: &mut Arena, target: Entity, damage: f32, cause: Cause, by_player: bool) {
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
            .expect("the player is shown it");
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
        // BDS's was a plain minecart; the others fall by the same rule.
        ("minecart|rest-fall|natural", COMMAND_CART, true),
        ("boat|rest-fall|natural", BOAT, true),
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

    for (height, explodes) in [(2.0, false), (5.0, true)] {
        let mut a = world_of(14);
        let cart = a.adult(TNT_CART, DVec3::new(8.5, SURFACE + height, 8.5));
        a.ticks(40);
        assert_eq!(!exists(&mut a, cart), explodes, "from {height}");
        assert!(a.take_drops().is_empty() || explodes);
    }

    let mut a = world_of(15);
    let cart = a.adult(TNT_CART, DVec3::new(8.5, SURFACE, 8.5));
    hit(&mut a, cart, 100.0, Cause::EntityExplosion, false);
    assert!(exists(&mut a, cart), "it goes off, it does not break");
    a.ticks(4);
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
fn click(a: &mut Arena, pos: IVec3, item: &str) {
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

fn held(a: &mut Arena) -> u8 {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).unwrap().count
}

/// Every actor that came from a definition.
fn actors(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .collect()
}

/// Every wood is placed as its own variant and breaks into its own item.
#[test]
fn a_boat_is_placed_and_broken_as_the_wood_it_is() {
    for (number, wood) in [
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
    ]
    .into_iter()
    .enumerate()
    {
        let item = format!("minecraft:{wood}");
        let mut a = world_of(20);
        a.move_player(DVec3::new(5.5, SURFACE, 5.5));
        click(&mut a, IVec3::new(7, 63, 8), &item);
        let placed = actors(&mut a);
        assert_eq!(placed.len(), 1, "{wood}");
        let boat = placed[0];
        assert_eq!(held(&mut a), 1, "{wood}: one used");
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
        let feet = a.feet(placed[0]);
        assert!(
            feet.distance(DVec3::new(7.5, ON_RAIL, 8.5)) < 1e-6,
            "{feet}"
        );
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
    a.ticks(40);
    for _ in 0..3 {
        strike(&mut a, cart);
    }
    assert!(exists(&mut a, cart), "the first hits have worn off");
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
    let mut a = world_of(23);
    pool(&mut a, block("minecraft:water"), block("minecraft:air"));
    let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE + 2.0, 8.5));
    let deep = a.adult(BOAT, DVec3::new(5.5, 61.5, 5.5));
    a.ticks(200);
    for boat in [boat, deep] {
        // 0.65 of its 0.455 under the surface.
        let feet = a.feet(boat).y;
        assert!((feet - (SURFACE - 0.295_75)).abs() < 1e-3, "{feet}");
    }
}

/// The definition's own events: over a downward column nobody steers the
/// boat, after 3 seconds it loses its buoyancy and its seats, and sinks.
#[test]
fn a_downward_bubble_column_sinks_a_boat() {
    let mut a = world_of(24);
    let column = state(
        "minecraft:bubble_column",
        &[("drag_down", StateValue::Byte(1))],
    );
    pool(&mut a, column, block("minecraft:water"));
    let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE - 0.29, 8.5));
    let pig = still(&mut a, "minecraft:pig", DVec3::new(2.5, SURFACE, 2.5));
    mount(a.world(), pig, boat, Boarding::Placed).unwrap();
    a.ticks(20);
    assert!(a.world().get::<OutOfControl>(boat).is_some());
    assert_eq!(mount_of(a.world(), pig), Some(boat));
    a.ticks(60);
    assert!(a.world().get::<components::BuoyantConfig>(boat).is_none());
    assert_eq!(mount_of(a.world(), pig), None);
    a.ticks(60);
    assert!((a.feet(boat).y - 61.0).abs() < 1e-9, "on the bottom");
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
    for sneaking in [false, true] {
        let mut a = world_of(34);
        let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE, 8.5));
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
    let mut a = world_of(29);
    let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE, 8.5));
    a.move_player(DVec3::new(8.5, SURFACE, 6.5));
    a.hold("minecraft:lead", 1);
    a.interact(boat);
    a.move_player(DVec3::new(8.5, SURFACE, 1.5));
    a.ticks(60);
    let left = a.feet(boat).distance(DVec3::new(8.5, SURFACE, 1.5));
    assert!((1.0..4.5).contains(&left), "{left} blocks behind");
}

/// Vehicles of a kind rest on each other (`minecraft:is_stackable`).
#[test]
fn a_vehicle_rests_on_another() {
    for (identifier, height) in [(BOAT, 0.455), (CART, 0.7), (TNT_CART, 0.7)] {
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
        (CART, "minecart"),
        (TNT_CART, "minecart"),
        (COMMAND_CART, "minecart"),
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
    let mut a = world_of(32);
    pool(&mut a, block("minecraft:lava"), block("minecraft:air"));
    let boat = a.adult(BOAT, DVec3::new(8.5, SURFACE - 0.5, 8.5));
    for _ in 0..5 {
        if !exists(&mut a, boat) {
            break;
        }
        a.ticks(1);
    }
    assert!(!exists(&mut a, boat));
    assert_eq!(a.take_drops(), [("minecraft:oak_boat".to_owned(), 1)]);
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
fn shoot(a: &mut Arena, projectile: ActorType, potion: Option<u8>) {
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

/// Carts that overlap push each other apart and come to rest, however many:
/// none of them gets faster than a cart runs.
#[test]
fn a_crowd_of_carts_spreads_out_and_rests() {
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
    for tick in 0..200 {
        a.ticks(1);
        for &cart in &carts {
            let speed = velocity(&mut a, cart).length();
            assert!(speed <= 0.4 + 1e-9, "tick {tick}: {speed}");
        }
    }
    let mut places = Vec::new();
    for &cart in &carts {
        let speed = velocity(&mut a, cart).length();
        assert!(speed < 0.01, "{speed}");
        let feet = a.feet(cart);
        assert!((feet.y - ON_RAIL).abs() < 1e-9, "{feet}");
        places.push(feet.x);
    }
    places.sort_by(f64::total_cmp);
    for pair in places.windows(2) {
        assert!(pair[1] - pair[0] > 0.98 - 1e-6, "{places:?}");
    }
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
fn tags(record: &[u8]) -> HashMap<String, NBTTag> {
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
        for _ in 0..5 {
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
