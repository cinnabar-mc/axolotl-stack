//! Cushions through their item, a sitting player and what breaks them. The
//! summon is BDS 1.26.51's; the rest is checked against the pack and the rules in
//! `entity::cushion`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{BlockPos, ItemUseInventoryTransaction};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids};
use unastar_data::actor_components::body::ActorDamageCause as Cause;

use super::facets::{Arena, SURFACE};
use super::hostile::{assert_add_actor_matches, native};
use super::rabbit::field;
use super::raiders::hit;
use crate::entity::components::{GameMode, MainInventory, PlayerState, Position, Rotation};
use crate::entity::cushion::Cushion;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::combat::{hurt_mob, kill_mob, player_attack};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::events::is_family;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::*;
use crate::entity::riding::{Leave, dismount, mount_of};
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};

const CUSHION: &str = "minecraft:cushion";
const RED: &str = "minecraft:red_cushion";
const BASE: IVec3 = IVec3::new(2, 63, 0);
const PLACE: DVec3 = DVec3::new(2.5, SURFACE, 0.5);

fn room(seed: u64, mode: GameMode) -> Arena {
    let mut a = field(seed, mode, 1, |_| None);
    a.move_player(DVec3::new(0.5, SURFACE, 0.5));
    let player = a.player;
    a.world().entity_mut(player).insert(PlayerState::default());
    a
}

fn click(a: &mut Arena, clicked: IVec3, face: u8) {
    let player = a.player;
    let click = ItemUseInventoryTransaction {
        position: BlockPos {
            x: clicked.x,
            y: clicked.y,
            z: clicked.z,
        },
        face,
        ..Default::default()
    };
    let mut queue = a.world().resource_mut::<BlockPacketQueue>();
    queue.0.push((player, BlockAction::BlockClick(click)));
    a.ticks(1);
}

fn cushions(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    let mut cushions = world.query_filtered::<Entity, With<Cushion>>();
    cushions.iter(world).collect()
}

fn held(a: &mut Arena) -> u8 {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).unwrap().count
}

/// The red cushion on [`BASE`].
fn laid(a: &mut Arena) -> Entity {
    a.hold(RED, 1);
    click(a, BASE, 1);
    let cushions = cushions(a);
    assert_eq!(cushions.len(), 1);
    // The player's hand is free to use and hit it.
    let player = a.player;
    let world = a.world();
    world.entity_mut(player).insert(MainInventory::default());
    cushions[0]
}

fn sounds(a: &mut Arena) -> Vec<String> {
    a.packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) if &*sound.actor_identifier == CUSHION => {
                Some(sound.sound_event.to_string())
            }
            _ => None,
        })
        .collect()
}

/// `collision_box`, `variant`, `nameable`, `type_family`: the summon's actor data
/// and flags are BDS's. It stays in the air, as it has no gravity.
#[test]
fn a_summoned_cushions_add_actor_matches_bds() {
    let mut a = room(900, GameMode::Creative);
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/cushion.bin"
    ));
    let at = &native.position;
    let feet = DVec3::new(f64::from(at.x), f64::from(at.y), f64::from(at.z));
    let world = a.world();
    let cushion = spawn_mob(world, CUSHION, feet, 0.0, SpawnCause::Spawned).unwrap();
    assert_add_actor_matches(world, CUSHION, cushion, &native);
    for (family, of) in [("cushion", true), ("inanimate", true), ("mob", false)] {
        assert_eq!(is_family(world, cushion, family), of, "{family}");
    }
    let up = PLACE + DVec3::Y * 3.0;
    let cushion = spawn_mob(world, CUSHION, up, 0.0, SpawnCause::Spawned).unwrap();
    a.ticks(20);
    assert_eq!(a.feet(cushion), up);
}

/// Each item lays one cushion of its colour on top of a block, and only there: not
/// on a side, under a block or on another cushion. Out of creative it is used up.
#[test]
fn a_cushion_is_laid_on_top_of_a_block() {
    for (mode, left) in [(GameMode::Survival, 1), (GameMode::Creative, 2)] {
        let mut a = room(901, mode);
        a.hold(RED, 2);
        click(&mut a, BASE, 2);
        assert!(cushions(&mut a).is_empty(), "a side");
        a.set_block(BASE + IVec3::Y, "minecraft:stone");
        click(&mut a, BASE, 1);
        assert!(cushions(&mut a).is_empty(), "no room");
        a.set_block(BASE + IVec3::Y, "minecraft:air");
        assert_eq!(held(&mut a), 2);
        a.packets();
        for _ in 0..2 {
            click(&mut a, BASE, 1);
            assert_eq!(cushions(&mut a).len(), 1);
            assert_eq!(held(&mut a), left, "{mode:?}");
        }
        assert_eq!(sounds(&mut a), ["spawn"]);
        let cushion = cushions(&mut a)[0];
        assert_eq!(a.feet(cushion), PLACE);
        let data = a.world().get::<EntityMetadata>(cushion).unwrap();
        assert_eq!(appearance_id(data, ids::VARIANT), Some(1), "red");
    }
}

/// `rideable`: a player who uses it sits on it, turned by the seat, and gets up on
/// its top (`on_top_center`). It keeps its colour through a save.
#[test]
fn a_player_sits_on_a_cushion_and_gets_up() {
    let mut a = room(902, GameMode::Survival);
    let cushion = laid(&mut a);
    let player = a.player;
    a.packets();
    a.interact(cushion);
    a.ticks(2);
    assert_eq!(mount_of(a.world(), player), Some(cushion));
    assert_eq!(sounds(&mut a), ["mount"]);
    assert!(dismount(a.world(), player, Leave::Asked));
    a.ticks(1);
    assert_eq!(mount_of(a.world(), player), None);
    assert_eq!(sounds(&mut a), ["dismount"]);
    let feet = a.feet(player) - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
    assert!((feet - PLACE).with_y(0.0).length() < 0.01, "up at {feet}");

    let record = encode_for_tests(a.world(), cushion);
    let yaw = a.world().get::<Rotation>(cushion).unwrap().yaw;
    a.world().despawn(cushion);
    let cushion = restore_mob(a.world(), &record).unwrap();
    let world = a.world();
    assert!(world.get::<Cushion>(cushion).is_some());
    let data = world.get::<EntityMetadata>(cushion).unwrap();
    assert_eq!(appearance_id(data, ids::VARIANT), Some(1));
    assert_eq!(world.get::<Rotation>(cushion).unwrap().yaw, yaw);
}

/// A hit breaks it into one item of its colour, with somebody on it too; a creative
/// player, lava (`hurt_on_condition`), an explosion and `/kill` leave none.
#[test]
fn a_broken_cushion_leaves_its_item_once() {
    for (what, items) in [
        ("a punch", 1),
        ("an arrow", 1),
        ("a creative punch", 0),
        ("an explosion", 0),
        ("TNT of a player", 0),
        ("kill", 0),
        ("lava", 0),
        ("nothing", 0),
    ] {
        let mode = if what == "a creative punch" {
            GameMode::Creative
        } else {
            GameMode::Survival
        };
        let mut a = room(903, mode);
        let cushion = laid(&mut a);
        let player = a.player;
        a.interact(cushion);
        assert_eq!(mount_of(a.world(), player), Some(cushion));
        let world = a.world();
        match what {
            "a punch" | "a creative punch" => {
                dismount(world, player, Leave::Asked);
                world.get_mut::<Position>(player).unwrap().0 =
                    PLACE + DVec3::new(-1.5, crate::entity::PLAYER_EYE_HEIGHT, 0.0);
                player_attack(world, player, cushion, &Default::default());
                // It is gone: a second hit in the same tick finds none.
                player_attack(world, player, cushion, &Default::default());
            }
            "an arrow" => {
                hurt_mob(world, cushion, hit(2.0, Cause::Projectile, None));
            }
            "an explosion" => {
                hurt_mob(world, cushion, hit(5.0, Cause::EntityExplosion, None));
            }
            "TNT of a player" => {
                let mut blast = hit(5.0, Cause::EntityExplosion, Some(player));
                blast.by_player = true;
                hurt_mob(world, cushion, blast);
            }
            "kill" => assert!(kill_mob(world, cushion)),
            "lava" => a.set_block(BASE + IVec3::Y, "minecraft:lava"),
            _ => {
                hurt_mob(world, cushion, hit(0.0, Cause::EntityAttack, None));
            }
        }
        a.ticks(2);
        let there = usize::from(what == "nothing");
        assert_eq!(cushions(&mut a).len(), there, "{what}");
        let expected = vec![(RED.to_owned(), 1); items];
        assert_eq!(a.take_drops(), expected, "{what}");
        if there == 0 {
            assert_eq!(mount_of(a.world(), player), None, "{what}");
        }
    }
}
