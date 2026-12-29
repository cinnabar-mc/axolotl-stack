//! The camel, the camel husk, the llama and the trader llama: their native
//! AddActor, sitting down, two riders, keys and dashes, taming, chests and
//! carpets, caravans and spit, driven through the real interactions, inputs
//! and ticks. What they share with other mobs is in
//! [`pack_facets`](super::pack_facets) and [`wild_facets`](super::wild_facets).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    DataItemEntryPayload, EnumsActorEvent, EnumsPlayerAuthInputPacketPayloadInputData,
};
use jolyne::valentine::{
    AddActorPacket, McpePacketData, PlayerAuthInputPacket, actor_data_i_ds as ids, actor_flags,
};
use unastar_data::actor_components::body::ActorDamageCause;
use uuid::Uuid;

use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::rabbit::{field, others};
use crate::entity::components::{
    GameMode, Health, MainInventory, PhysicsBody, Player, PlayerInput, PlayerUuid, Position,
    Rotation, RuntimeId, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::ai::caravan::{CaravanHead, InCaravan};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{
    KnockbackPower, LeashableToConfig, LookAroundAndSitGoal, RandomLookAroundGoal,
    RandomStrollGoal, RangedAttackGoal, TamemountConfig,
};
use crate::entity::mob::constants::DYE_ITEMS;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::leash::{Leashed, attach, release};
use crate::entity::mob::life::pets;
use crate::entity::mob::mounts::screen::{MountSlots, contents};
use crate::entity::mob::mounts::steer::{DriverInput, DriverInputs, driver};
use crate::entity::mob::mounts::storage::{body_armour, change, equip};
use crate::entity::mob::mounts::temper::Temper;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::{AttackTarget, Dead, InLove, Persistent};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::riding::dash::dash;
use crate::entity::riding::{Boarding, Leave, dismount, mount, mount_of, riders_of};
use crate::server::game::world_stack;

const CAMEL: &str = "minecraft:camel";
const CAMEL_HUSK: &str = "minecraft:camel_husk";
/// The camels that a player can saddle.
const CAMELS: [&str; 2] = ["minecraft:camel<minecraft:spawn_adult>", CAMEL_HUSK];
const LLAMA: &str = "minecraft:llama";
const TRADER_LLAMA: &str = "minecraft:trader_llama";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const FAR: DVec3 = DVec3::new(-14.5, SURFACE, -14.5);

/// `reference` (an actor, or `actor<event>`), which does not wander or sit by
/// itself.
fn calm(a: &mut Arena, reference: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let reference: ActorReference = reference.parse().unwrap();
    let mob = spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{reference:?}: {error}"));
    apply_pending_definitions(world);
    world
        .entity_mut(mob)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    if let Some(mut goal) = world.get_mut::<LookAroundAndSitGoal>(mob) {
        goal.probability = 0.0;
    }
    mob
}

fn camel(a: &mut Arena, feet: DVec3) -> Entity {
    calm(a, CAMELS[0], feet)
}

fn llama(a: &mut Arena, feet: DVec3) -> Entity {
    calm(a, "minecraft:llama<minecraft:spawn_adult>", feet)
}

/// `mob` gains the component group `group` of its definition.
fn add_group(a: &mut Arena, mob: Entity, group: &str) {
    let world = a.world();
    let kind = world.get::<MobKind>(mob).unwrap().0.clone();
    let group = kind.definition.group(group).expect(group);
    queue_group_change(world, mob, GroupChange::Add(group)).unwrap();
    apply_pending_definitions(world);
    derive_entity(world, mob);
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(index).unwrap()
}

fn sits(a: &mut Arena, mob: Entity) -> bool {
    flag(a, mob, actor_flags::SITTING)
}

fn int(a: &mut Arena, mob: Entity, key: u32) -> i32 {
    appearance_id(a.world().get::<EntityMetadata>(mob).unwrap(), key).unwrap()
}

fn velocity(a: &mut Arena, mob: Entity) -> DVec3 {
    a.world().get::<Velocity>(mob).unwrap().0
}

fn put(a: &mut Arena, mob: Entity, feet: DVec3) {
    let world = a.world();
    world.get_mut::<Position>(mob).unwrap().0 = feet;
    world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
}

/// How many of the held item the player has left.
fn in_hand(a: &mut Arena) -> u8 {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).map_or(0, |stack| stack.count)
}

/// The player, beside `mob`, uses `item` on it, and it changes.
fn use_on(a: &mut Arena, mob: Entity, item: &str) {
    let beside = a.feet(mob) + DVec3::X * 2.0;
    a.move_player(beside);
    a.hold(item, 1);
    a.interact(mob);
    a.ticks(2);
}

fn hit(damage: f32, cause: ActorDamageCause, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

// ----- looks -----

fn native_int(native: &AddActorPacket, key: u32) -> i32 {
    let row = native.actor_data.data.iter().find(|row| row.id == key);
    match row.map(|row| &row.payload) {
        Some(DataItemEntryPayload::DataItemIntPayload(int)) => int.value,
        other => panic!("{key}: {other:?}"),
    }
}

/// `health`, `strength`, `variant`, `mark_variant`, `inventory`, `is_tamed`:
/// each of the four is sent as BDS 1.26.51 sent the one it summoned. The
/// llamas' coat, strength and health are draws: ours takes BDS's. Its llama is young.
#[test]
fn spawned_pack_animals_match_their_native_summons() {
    let mut a = field(70, GameMode::Creative, 1, |_| None);
    for (identifier, bytes) in [
        (
            CAMEL,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/camel.bin"
            )[..],
        ),
        (
            CAMEL_HUSK,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/camel_husk.bin"
            )[..],
        ),
        (
            LLAMA,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/llama.bin"
            )[..],
        ),
        (
            TRADER_LLAMA,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/trader_llama.bin"
            )[..],
        ),
    ] {
        let native = native(bytes);
        let feet = DVec3::new(
            f64::from(native.position.x),
            f64::from(native.position.y),
            f64::from(native.position.z),
        );
        let mob = (0..3000)
            .find_map(|_| {
                let mob = a.spawn(identifier, feet, identifier == LLAMA);
                let alike = [ids::VARIANT, ids::STRENGTH]
                    .into_iter()
                    .all(|key| int(&mut a, mob, key) == native_int(&native, key));
                if !alike {
                    a.world().despawn(mob);
                }
                alike.then_some(mob)
            })
            .unwrap_or_else(|| panic!("no {identifier} looks like the native one"));
        let world = a.world();
        let drawn = world.get::<Health>(mob).unwrap().max;
        let health = native.attributes_list[0].max_value;
        if identifier == LLAMA || identifier == TRADER_LLAMA {
            assert!((15.0..=30.0).contains(&drawn), "{identifier}: {drawn}");
            world.entity_mut(mob).insert(Health::new(health));
            derive_entity(world, mob);
        }
        assert_add_actor_matches(world, identifier, mob, &native);
        world.despawn(mob);
    }
}

// ----- sitting -----

fn sit_down(a: &mut Arena, mob: Entity) {
    let world = a.world();
    world
        .get_mut::<LookAroundAndSitGoal>(mob)
        .unwrap()
        .probability = 1.0;
    a.ticks(5);
    assert!(sits(a, mob));
}

fn box_height(a: &mut Arena, mob: Entity) -> f64 {
    a.world().get::<PhysicsBody>(mob).unwrap().height
}

/// `behavior.random_look_around_and_sit`: a camel sits for 2 to 5 looks of 80
/// to 100 ticks within 30 degrees, low and without moving, and not again for
/// 5 seconds.
#[test]
fn a_camel_sits_down_looks_about_and_stands_up_again() {
    for reference in CAMELS {
        let mut a = field(60, GameMode::Creative, 1, |_| None);
        a.move_player(FAR);
        let mob = calm(&mut a, reference, GROUND);
        assert!((box_height(&mut a, mob) - 2.375).abs() < 1.0e-6);
        sit_down(&mut a, mob);
        a.ticks(1);
        assert!((box_height(&mut a, mob) - 0.945).abs() < 1.0e-6);
        let start = *a.world().get::<Rotation>(mob).unwrap();
        let mut heads = Vec::new();
        let mut sat = 6;
        while sits(&mut a, mob) {
            a.ticks(1);
            sat += 1;
            assert!(sat <= 515, "it never stands up");
            assert_eq!(a.feet(mob), GROUND);
            let rotation = *a.world().get::<Rotation>(mob).unwrap();
            assert_eq!(rotation.yaw, start.yaw);
            let off = (rotation.head_yaw - rotation.yaw + 540.0).rem_euclid(360.0) - 180.0;
            assert!(off.abs() <= 30.0 + 1.0e-3, "{off}");
            if heads.last() != Some(&rotation.head_yaw) {
                heads.push(rotation.head_yaw);
            }
        }
        assert!(sat >= 160, "sat for {sat} ticks");
        assert!(heads.len() > 1, "it only stared");
        a.ticks(2);
        assert!((box_height(&mut a, mob) - 2.375).abs() < 1.0e-6);
        a.ticks(90);
        assert!(!sits(&mut a, mob), "down again at once");
        a.ticks(20);
        assert!(sits(&mut a, mob));
    }
}

/// A hurt camel gets up to run, and so does one that somebody rides away on.
#[test]
fn a_camel_does_not_stay_seated_for_a_hit_or_a_driver() {
    let mut a = field(61, GameMode::Survival, 1, |_| None);
    a.move_player(GROUND + DVec3::X * 2.0);
    let mob = camel(&mut a, GROUND);
    use_on(&mut a, mob, "minecraft:saddle");
    sit_down(&mut a, mob);
    a.interact(mob);
    let player = a.player;
    assert_eq!(mount_of(a.world(), player), Some(mob));
    a.ticks(4);
    assert!(!sits(&mut a, mob), "ridden");
    dismount(a.world(), player, Leave::Asked);

    let mob = camel(&mut a, GROUND - DVec3::X * 5.0);
    sit_down(&mut a, mob);
    combat::hurt_mob(a.world(), mob, hit(1.0, ActorDamageCause::Magic, None));
    let up = (0..20).any(|_| {
        a.ticks(1);
        !sits(&mut a, mob)
    });
    assert!(up, "hurt");
}

/// `continue_sitting_on_reload`: a camel saved sitting loads sitting, low, and
/// stands up in its time.
#[test]
fn a_camel_saved_sitting_goes_on_sitting() {
    let mut a = field(62, GameMode::Creative, 1, |_| None);
    a.move_player(FAR);
    let mob = camel(&mut a, GROUND);
    sit_down(&mut a, mob);
    a.ticks(2);
    let world = a.world();
    let record = encode_for_tests(world, mob);
    world.despawn(mob);
    let mob = restore_mob(world, &record).unwrap();
    for _ in 0..150 {
        assert!(sits(&mut a, mob));
        a.ticks(1);
    }
    assert!((box_height(&mut a, mob) - 0.945).abs() < 1.0e-6);
    let up = (0..400).any(|_| {
        a.ticks(1);
        !sits(&mut a, mob)
    });
    assert!(up);
}

/// A camel saved sitting that has better things to do when it loads stands up
/// at once: one that follows a cactus, and one whose seat is under water.
#[test]
fn a_camel_saved_sitting_does_not_walk_about_in_its_seat() {
    let water = block("minecraft:water");
    let pond = DVec3::new(11.5, SURFACE, 0.5);
    for food in [true, false] {
        let mut a = field(85, GameMode::Creative, 1, |pos| {
            (pos.y == 64 && pos.x > 6).then_some(water)
        });
        a.move_player(FAR);
        let mob = camel(&mut a, GROUND);
        sit_down(&mut a, mob);
        a.ticks(2);
        let world = a.world();
        let record = encode_for_tests(world, mob);
        world.despawn(mob);
        let mob = restore_mob(world, &record).unwrap();
        assert!(sits(&mut a, mob), "it loads sitting");
        if food {
            a.hold("minecraft:cactus", 1);
            a.move_player(GROUND + DVec3::X * 5.0);
        } else {
            put(&mut a, mob, pond);
        }
        a.ticks(4);
        for _ in 0..20 {
            assert!(!sits(&mut a, mob), "food {food}: at {}", a.feet(mob));
            assert!((box_height(&mut a, mob) - 2.375).abs() < 1.0e-6);
            a.ticks(1);
        }
    }
}

// ----- riding -----

/// The player's client holds these keys (left, ahead) for `ticks` ticks.
fn drive(a: &mut Arena, (left, ahead): (f32, f32), jump: bool, ticks: u64) {
    let player = a.player;
    for _ in 0..ticks {
        let world = a.world();
        world.entity_mut(player).insert(PlayerInput {
            move_x: left,
            move_z: ahead,
            ..Default::default()
        });
        let mut packet = PlayerAuthInputPacket::default();
        if jump {
            packet
                .input_data
                .push(EnumsPlayerAuthInputPacketPayloadInputData::JumpDown);
        }
        // Where the client says it is does not matter.
        packet.position.x = 4_000.0;
        let input = DriverInput::of(&packet);
        world.resource_mut::<DriverInputs>().0.push((player, input));
        a.ticks(1);
    }
}

/// A saddled camel at `feet` that looks along +z, with the player on it.
fn ridden(a: &mut Arena, reference: &str, feet: DVec3) -> Entity {
    let mob = calm(a, reference, feet);
    a.move_player(feet + DVec3::X * 2.0);
    use_on(a, mob, "minecraft:saddle");
    assert!(flag(a, mob, actor_flags::SADDLED));
    a.interact(mob);
    let player = a.player;
    assert_eq!(mount_of(a.world(), player), Some(mob));
    a.world().get_mut::<Rotation>(player).unwrap().yaw = 0.0;
    mob
}

/// `rideable`: two seats, the front one ahead; who sits in front drives, and
/// the one behind moves up when it leaves.
#[test]
fn a_camel_carries_two_and_the_first_drives() {
    let mut a = field(63, GameMode::Survival, 1, |_| None);
    let mob = ridden(&mut a, CAMELS[0], GROUND);
    let first = a.player;
    let world = a.world();
    let rider = |world: &mut World| {
        let eye = GROUND + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
        let bundle = (
            Player,
            Position(eye),
            Rotation::default(),
            GameMode::Survival,
            Health::default(),
        );
        world.spawn(bundle).id()
    };
    let (second, third) = (rider(world), rider(world));
    assert_eq!(mount(world, second, mob, Boarding::Asked), Ok(()));
    assert!(mount(world, third, mob, Boarding::Asked).is_err());
    assert_eq!(riders_of(world, mob), [first, second]);
    assert_eq!(driver(world, mob), Some(first));
    a.world().get_mut::<Rotation>(mob).unwrap().yaw = 0.0;
    a.ticks(1);
    let ahead = |a: &mut Arena, rider| a.feet(rider).z - a.feet(mob).z;
    assert!((ahead(&mut a, first) - 0.5).abs() < 1.0e-6);
    assert!((ahead(&mut a, second) + 0.5).abs() < 1.0e-6);

    dismount(a.world(), first, Leave::Asked);
    a.ticks(1);
    assert!((ahead(&mut a, second) - 0.5).abs() < 1.0e-6);
    assert_eq!(driver(a.world(), mob), Some(second));
}

/// `equippable`, `input_ground_controlled` and `behavior.player_ride_tamed`:
/// only a saddled camel heeds the keys, at its own speed. Shears take the
/// saddle off, but not from under a rider.
#[test]
fn a_saddle_lets_a_player_drive_a_camel() {
    for reference in CAMELS {
        let mut a = field(64, GameMode::Survival, 2, |_| None);
        let bare = calm(&mut a, reference, GROUND);
        a.move_player(GROUND + DVec3::X * 2.0);
        a.interact(bare);
        let player = a.player;
        assert_eq!(mount_of(a.world(), player), Some(bare), "no saddle needed");
        drive(&mut a, (0.0, 1.0), false, 40);
        assert!(a.feet(bare).distance(GROUND) < 0.1, "it heeds the keys");
        dismount(a.world(), player, Leave::Asked);
        a.world().despawn(bare);

        let mob = ridden(&mut a, reference, GROUND);
        drive(&mut a, (0.0, 1.0), false, 40);
        let went = a.feet(mob) - GROUND;
        // 0.09 x 0.98 a tick over the ground's drag is 0.19 blocks a tick.
        assert!((5.0..8.0).contains(&went.z), "{went}");
        assert!(went.x.abs() < 0.1, "{went}");

        a.hold("minecraft:shears", 1);
        a.interact(mob);
        a.ticks(2);
        assert!(flag(&mut a, mob, actor_flags::SADDLED), "ridden");
        dismount(a.world(), player, Leave::Asked);
        a.interact(mob);
        a.ticks(2);
        assert!(!flag(&mut a, mob, actor_flags::SADDLED));
        assert_eq!(a.take_drops(), [("minecraft:saddle".to_owned(), 1)]);
    }
}

/// `dash_action`: letting go of the jump key throws the camel ahead at 20
/// times its speed and 0.6 up; the flag shows the 55 ticks it cannot do so
/// again, and `dash_ready` their end.
#[test]
fn a_released_jump_key_dashes_a_camel_once_per_cooldown() {
    for reference in CAMELS {
        let mut a = field(65, GameMode::Survival, 3, |_| None);
        let mob = ridden(&mut a, reference, GROUND);
        drive(&mut a, (0.0, 0.0), true, 12);
        assert_eq!(a.feet(mob).z, GROUND.z, "it only charges");
        assert!(!flag(&mut a, mob, actor_flags::HAS_DASH_COOLDOWN));
        a.packets();
        let before = a.feet(mob);
        drive(&mut a, (0.0, 0.0), false, 1);
        let step = a.feet(mob) - before;
        assert!((step.z - 1.8).abs() < 0.01 && step.y > 0.4, "{step}");
        assert!(flag(&mut a, mob, actor_flags::HAS_DASH_COOLDOWN));
        // It lands, charges again and lets go too soon.
        drive(&mut a, (0.0, 0.0), true, 30);
        let landed = a.feet(mob);
        assert_eq!(landed.y, SURFACE);
        assert!((5.0..16.0).contains(&(landed.z - GROUND.z)), "{landed}");
        drive(&mut a, (0.0, 0.0), false, 2);
        assert!(a.feet(mob).distance(landed) < 0.2, "a second dash");
        let ready = |a: &mut Arena| {
            a.packets().iter().any(|packet| {
                matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                    if &*sound.sound_event == "dash_ready")
            })
        };
        assert!(!ready(&mut a), "33 of 55 ticks are over");
        drive(&mut a, (0.0, 0.0), false, 24);
        assert!(ready(&mut a));
        assert!(!flag(&mut a, mob, actor_flags::HAS_DASH_COOLDOWN));
        // A tap is a weaker one.
        let before = a.feet(mob);
        drive(&mut a, (0.0, 0.0), true, 1);
        drive(&mut a, (0.0, 0.0), false, 1);
        let step = a.feet(mob).z - before.z;
        assert!((0.5..1.2).contains(&step), "{step}");
    }
}

/// Whatever asks for it, a camel dashes neither in the air nor in water, nor
/// harder than its full power, and one without a saddle not at all.
#[test]
fn a_camel_needs_ground_for_a_dash() {
    let water = block("minecraft:water");
    let mut a = field(66, GameMode::Survival, 1, move |pos| {
        (pos.y == 64 && pos.x > 6).then_some(water)
    });
    let bare = camel(&mut a, GROUND - DVec3::X * 6.0);
    a.ticks(3);
    assert!(!dash(a.world(), bare, 1.0), "no saddle");
    let mob = ridden(&mut a, CAMELS[0], GROUND);
    let player = a.player;
    dismount(a.world(), player, Leave::Asked);
    a.world().entity_mut(mob).remove::<MobBrain>();
    let mut at = |feet: DVec3| {
        put(&mut a, mob, feet);
        a.ticks(2);
        dash(a.world(), mob, 9.0)
    };
    assert!(!at(GROUND + DVec3::Y * 5.0), "in the air");
    assert!(!at(DVec3::new(11.5, SURFACE, 0.5)), "in water");
    assert!(at(GROUND));
    let speed = velocity(&mut a, mob);
    assert!(speed.length() < 1.95, "{speed}");
    assert!(!dash(a.world(), mob, 1.0), "at once again");
}

/// `spawn_with_rider`, `addrider`, `environment_sensor`: a camel husk comes
/// with a husk in front and a parched behind; without them it can be led.
#[test]
fn a_camel_husk_brings_two_riders_and_is_free_without_them() {
    let mut a = field(67, GameMode::Creative, 1, |_| None);
    a.move_player(FAR);
    let reference = "minecraft:camel_husk<minecraft:spawn_with_rider>";
    let mob = calm(&mut a, reference, GROUND);
    a.ticks(3);
    let riders = riders_of(a.world(), mob).to_vec();
    let kinds: Vec<String> = riders
        .iter()
        .map(|rider| {
            let kind = a.world().get::<MobKind>(*rider).unwrap();
            kind.0.identifier.to_string()
        })
        .collect();
    assert_eq!(kinds, ["minecraft:husk", "minecraft:parched"]);
    assert!(a.world().get::<LeashableToConfig>(mob).is_none());
    a.world().despawn(riders[0]);
    a.ticks(5);
    assert!(
        a.world().get::<LeashableToConfig>(mob).is_none(),
        "one left"
    );
    a.world().despawn(riders[1]);
    a.ticks(5);
    assert!(a.world().get::<LeashableToConfig>(mob).is_some());
}

/// `damage_sensor`: a fall hurts a camel four less than others, a hit no less.
#[test]
fn a_camel_falls_softly() {
    for reference in CAMELS {
        for (cause, damage, dealt) in [
            (ActorDamageCause::Fall, 3.0, 0.0),
            (ActorDamageCause::Fall, 10.0, 6.0),
            (ActorDamageCause::EntityAttack, 10.0, 10.0),
        ] {
            let mut a = field(82, GameMode::Creative, 1, |_| None);
            let mob = calm(&mut a, reference, GROUND);
            let lost = combat::hurt_mob(a.world(), mob, hit(damage, cause, None));
            assert_eq!(lost, dealt, "{reference}: {damage} by {cause:?}");
        }
    }
}

// ----- taming, chests and carpets -----

fn own_player(a: &mut Arena) {
    let player = a.player;
    a.world()
        .entity_mut(player)
        .insert((PlayerUuid(Uuid::from_u128(7)), Health::new(10_000.0)));
}

/// A tame llama of `actor` that belongs to the player.
fn tame(a: &mut Arena, actor: &str, feet: DVec3) -> Entity {
    own_player(a);
    let mob = calm(a, &format!("{actor}<minecraft:spawn_adult>"), feet);
    let player = a.player;
    let world = a.world();
    let event = world
        .get::<TamemountConfig>(mob)
        .unwrap()
        .tame_event
        .clone();
    assert!(pets::own(world, mob, player, event.as_ref()));
    a.ticks(2);
    assert!(flag(a, mob, actor_flags::TAMED));
    mob
}

/// `tamemount` and `behavior.run_around_like_crazy`: a llama that likes its
/// rider is tame after a while, and food makes it like people.
#[test]
fn a_llama_is_tamed_by_riding_it() {
    for actor in [LLAMA, TRADER_LLAMA] {
        let mut a = field(68, GameMode::Survival, 3, |_| None);
        own_player(&mut a);
        let mob = calm(&mut a, &format!("{actor}<minecraft:spawn_adult>"), GROUND);
        a.world().entity_mut(mob).insert(Temper(0));
        for (food, gain) in [("minecraft:wheat", 3), ("minecraft:hay_block", 6)] {
            let before = a.world().get::<Temper>(mob).unwrap().0;
            use_on(&mut a, mob, food);
            assert_eq!(in_hand(&mut a), 0, "{actor} ate the {food}");
            assert_eq!(a.world().get::<Temper>(mob).unwrap().0, before + gain);
        }
        a.world().entity_mut(mob).insert(Temper(30));
        a.move_player(GROUND + DVec3::X * 1.5);
        a.interact(mob);
        let player = a.player;
        assert_eq!(mount_of(a.world(), player), Some(mob));
        let mut ran = 0.0f64;
        let tamed = (0..2000).position(|_| {
            a.ticks(1);
            ran = ran.max(a.feet(mob).distance(GROUND));
            flag(&mut a, mob, actor_flags::TAMED)
        });
        let after = tamed.unwrap_or_else(|| panic!("{actor} stays wild"));
        assert!(pets::owns(a.world(), player, mob), "{actor}");
        assert_eq!(mount_of(a.world(), player), Some(mob), "{actor}");
        assert!(after < 40 || ran > 0.5, "{actor} stood for {after} ticks");
    }
}

/// How many slots a client is shown of `mount`.
fn shown(a: &mut Arena, mount: Entity) -> usize {
    contents(a.world(), mount).expect("it has slots").size()
}

/// `strength`, `is_chested` and `inventory`: a chest gives a tame llama 3
/// slots a point of strength, behind its carpet's, and its screen has one more
/// that takes nothing (`technical/llama_chest.json`, the packets in the note "A
/// llama's slots").
#[test]
fn a_llama_carries_what_its_strength_allows() {
    let mut a = field(69, GameMode::Survival, 1, |_| None);
    let stone = world_stack(a.world(), "minecraft:stone", 64).unwrap();
    let carpet = world_stack(a.world(), "minecraft:red_carpet", 1).unwrap();
    for actor in [LLAMA, TRADER_LLAMA] {
        for strength in 1..=5 {
            let mob = tame(&mut a, actor, GROUND);
            add_group(&mut a, mob, &format!("minecraft:strength_{strength}"));
            assert_eq!(int(&mut a, mob, ids::STRENGTH), strength);
            assert_eq!(int(&mut a, mob, ids::CONTAINER_STRENGTH_MODIFIER), 3);
            let takes = |a: &mut Arena, stack: &crate::item::ItemStack| -> Vec<usize> {
                let world = a.world();
                let size = world.get::<MobInventory>(mob).unwrap().size();
                let slots = MountSlots::of(world, mob);
                (0..size)
                    .filter(|slot| slots.accepts(*slot, stack))
                    .collect()
            };
            assert!(takes(&mut a, &stone).is_empty(), "{actor}: no chest yet");
            assert_eq!(takes(&mut a, &carpet), [0]);
            assert_eq!(shown(&mut a, mob), 2, "{actor}: the carpet's and one more");
            use_on(&mut a, mob, "minecraft:chest");
            assert_eq!(in_hand(&mut a), 0, "the chest is on the {actor}");
            assert!(flag(&mut a, mob, actor_flags::CHESTED));
            let chest: Vec<usize> = (1..=3 * strength as usize).collect();
            assert_eq!(takes(&mut a, &stone), chest, "{actor} of {strength}");
            assert_eq!(shown(&mut a, mob), 2 + chest.len(), "{actor} of {strength}");
            a.world().despawn(mob);
        }
    }
}

/// `equippable`: a llama wears one carpet of any colour, and moss is none.
#[test]
fn a_llama_wears_every_colour_of_carpet() {
    let mut a = field(71, GameMode::Survival, 1, |_| None);
    let mob = tame(&mut a, LLAMA, GROUND);
    a.move_player(GROUND + DVec3::X * 2.0);
    let worn = |a: &mut Arena| {
        let worn = body_armour(a.world(), mob);
        worn.map(|stack| (stack.item_id().to_owned(), stack.count))
    };
    for dye in DYE_ITEMS {
        let carpet = dye.replace("_dye", "_carpet");
        a.hold(&carpet, 5);
        a.interact(mob);
        a.ticks(2);
        assert_eq!(worn(&mut a), Some((carpet.clone(), 1)));
        assert_eq!(in_hand(&mut a), 4);
        use_on(&mut a, mob, "minecraft:shears");
        assert_eq!(worn(&mut a), None);
        assert_eq!(a.take_drops(), [(carpet, 1)]);
    }
    use_on(&mut a, mob, "minecraft:moss_carpet");
    assert_eq!((worn(&mut a), in_hand(&mut a)), (None, 1));
}

/// What a llama carries falls once when it dies: its carpet, its chest and
/// what was in it.
#[test]
fn a_dead_llama_leaves_everything_it_carried_once() {
    let mut a = field(72, GameMode::Survival, 1, |_| None);
    let mob = tame(&mut a, LLAMA, GROUND);
    use_on(&mut a, mob, "minecraft:blue_carpet");
    use_on(&mut a, mob, "minecraft:chest");
    let stone = world_stack(a.world(), "minecraft:stone", 64).unwrap();
    change(a.world(), mob, None, |inventory| {
        assert!(inventory.set(1, stone));
    });
    let player = a.player;
    a.world().get_mut::<Health>(mob).unwrap().current = 0.01;
    combat::player_attack(a.world(), player, mob, &Default::default());
    assert!(a.world().get::<Dead>(mob).is_some());
    let mut drops = a.take_drops();
    a.ticks(30);
    drops.extend(a.take_drops());
    drops.retain(|(item, _)| item != "minecraft:leather");
    drops.sort();
    let once = |item: &str, count| (format!("minecraft:{item}"), count);
    let expected = [once("blue_carpet", 1), once("chest", 1), once("stone", 64)];
    assert_eq!(drops, expected);
}

/// `breedable` (`require_tame`), `offspring`: tame llamas breed on hay; the
/// young one has a parent's coat, a strength, and health in its range.
#[test]
fn tame_llamas_breed_on_hay() {
    for actor in [LLAMA, TRADER_LLAMA] {
        let mut a = field(73, GameMode::Survival, 1, |_| None);
        let wild = calm(&mut a, &format!("{actor}<minecraft:spawn_adult>"), GROUND);
        a.world().entity_mut(wild).insert(Temper(30));
        use_on(&mut a, wild, "minecraft:hay_block");
        assert!(a.world().get::<InLove>(wild).is_none(), "a wild {actor}");
        a.world().despawn(wild);
        let parents = [
            tame(&mut a, actor, GROUND),
            tame(&mut a, actor, GROUND + DVec3::X * 3.0),
        ];
        let coats = parents.map(|parent| int(&mut a, parent, ids::VARIANT));
        let strengths = parents.map(|parent| int(&mut a, parent, ids::STRENGTH));
        for parent in parents {
            use_on(&mut a, parent, "minecraft:hay_block");
            assert!(a.world().get::<InLove>(parent).is_some(), "{actor}");
        }
        a.move_player(FAR);
        let mut born = Vec::new();
        for _ in 0..590 {
            a.ticks(1);
            born = others(&mut a, &parents);
            if !born.is_empty() {
                break;
            }
        }
        let [cria] = born[..] else {
            panic!("{actor}: {} young", born.len());
        };
        let kind = a.world().get::<MobKind>(cria).unwrap().0.identifier.clone();
        assert_eq!(&*kind, actor);
        assert!(flag(&mut a, cria, actor_flags::BABY));
        assert!(coats.contains(&int(&mut a, cria, ids::VARIANT)));
        let strength = int(&mut a, cria, ids::STRENGTH);
        let most = strengths[0].max(strengths[1]) + 1;
        assert!((1..=most.min(5)).contains(&strength), "{strength}");
        let health = a.world().get::<Health>(cria).unwrap().max;
        assert!((15.0..=30.0).contains(&health), "{health}");
    }
}

/// A llama's spawn egg used on it gives a cria with its coat and a strength no
/// more than one over its own; its born event alone gives neither.
#[test]
fn an_egg_used_on_a_llama_gives_its_own_kind_of_cria() {
    let mut a = field(76, GameMode::Creative, 1, |_| None);
    let parent = llama(&mut a, GROUND);
    let kind = a.world().get::<MobKind>(parent).unwrap().0.clone();
    for (coat, strength) in [(1, 4), (3, 2)] {
        for (key, value) in [(ids::VARIANT, coat), (ids::STRENGTH, strength)] {
            let mut metadata = a.world().get_mut::<EntityMetadata>(parent).unwrap();
            metadata.set_int(key, value);
        }
        a.hold("minecraft:llama_spawn_egg", 1);
        let feet = a.feet(parent);
        a.move_player(feet + DVec3::X * 2.0);
        a.interact(parent);
        let [cria] = others(&mut a, &[parent])[..] else {
            panic!("no cria from the egg");
        };
        assert!(flag(&mut a, cria, actor_flags::BABY), "{}", kind.identifier);
        assert_eq!(int(&mut a, cria, ids::VARIANT), coat);
        let theirs = int(&mut a, cria, ids::STRENGTH);
        assert!((1..=strength + 1).contains(&theirs), "{theirs}");
        a.world().despawn(cria);
    }
}

/// A saved llama loads with its owner, coat, strength, health, carpet, chest
/// and load.
#[test]
fn a_saved_llama_keeps_its_looks_and_its_load() {
    for actor in [LLAMA, TRADER_LLAMA] {
        let mut a = field(80, GameMode::Survival, 1, |_| None);
        let mob = tame(&mut a, actor, GROUND);
        // Only the llama's definition takes a carpet by hand: a trader's gets
        // it in its window.
        let carpet = world_stack(a.world(), "minecraft:lime_carpet", 1).unwrap();
        assert!(equip(a.world(), mob, 0, carpet), "{actor}");
        use_on(&mut a, mob, "minecraft:chest");
        let stone = world_stack(a.world(), "minecraft:stone", 17).unwrap();
        change(a.world(), mob, None, |inventory| {
            assert!(inventory.set(3, stone));
        });
        let kept = |a: &mut Arena, mob: Entity| {
            let looks = [ids::VARIANT, ids::MARK_VARIANT, ids::STRENGTH];
            let looks = looks.map(|key| int(a, mob, key));
            let shown = [actor_flags::TAMED, actor_flags::CHESTED];
            let shown = shown.map(|index| flag(a, mob, index));
            let world = a.world();
            let load: Vec<(String, u32)> = world
                .get::<MobInventory>(mob)
                .unwrap()
                .slots()
                .iter()
                .map(|stack| (stack.item_id().to_owned(), u32::from(stack.count)))
                .collect();
            let health = world.get::<Health>(mob).unwrap().max;
            (looks, shown, load, health)
        };
        let before = kept(&mut a, mob);
        assert_eq!(before.1, [true, true], "{actor}");
        assert_eq!(before.2[0].0, "minecraft:lime_carpet", "{actor}");
        assert_eq!(before.2[3], ("minecraft:stone".to_owned(), 17), "{actor}");
        let world = a.world();
        let record = encode_for_tests(world, mob);
        world.despawn(mob);
        let mob = restore_mob(world, &record).unwrap();
        a.ticks(2);
        assert_eq!(kept(&mut a, mob), before, "{actor}");
        let player = a.player;
        assert!(pets::owns(a.world(), player, mob), "{actor}");
    }
}

// ----- caravans -----

fn herd(a: &mut Arena, count: i32) -> Vec<Entity> {
    (0..count)
        .map(|n| {
            let (across, back) = (f64::from(n % 6) * 2.0 - 5.0, f64::from(n / 6) * 2.0);
            llama(a, GROUND + DVec3::new(across, 0.0, back))
        })
        .collect()
}

/// The members of the row that starts with `first`, in order.
fn row(a: &mut Arena, first: Entity, herd: &[Entity]) -> Vec<Entity> {
    let mut row = vec![first];
    loop {
        let last = row[row.len() - 1];
        let next = herd.iter().copied().find(|llama| {
            let head = a.world().get::<CaravanHead>(*llama);
            head.is_some_and(|head| head.0 == last)
        });
        let Some(next) = next else {
            return row;
        };
        assert!(!row.contains(&next), "a ring");
        row.push(next);
    }
}

fn in_caravans(a: &mut Arena) -> usize {
    let world = a.world();
    let mut joined = world.query_filtered::<(), With<InCaravan>>();
    joined.iter(world).count()
}

/// `behavior.follow_caravan`: behind a leashed llama the others walk in one
/// row of ten at most, wherever it is led, until the lead comes off.
#[test]
fn a_caravan_forms_behind_a_lead_and_ends_with_it() {
    let mut a = field(74, GameMode::Creative, 2, |_| None);
    let herd = herd(&mut a, 13);
    a.move_player(GROUND + DVec3::X * 3.0);
    a.ticks(60);
    assert_eq!(in_caravans(&mut a), 0, "nobody is led");

    let player = a.player;
    assert!(attach(a.world(), herd[0], player));
    a.packets();
    let first = a.world().get::<RuntimeId>(herd[0]).unwrap().0 as u64;
    let mut lengths = Vec::new();
    for _ in 0..400 {
        a.ticks(1);
        lengths.extend(a.packets().into_iter().filter_map(|packet| match packet {
            McpePacketData::ActorEventPacket(event)
                if event.event_id == EnumsActorEvent::CaravanUpdated =>
            {
                assert_eq!(event.target_runtime_id.actor_runtime_id, first);
                Some(event.data)
            }
            _ => None,
        }));
    }
    let caravan = row(&mut a, herd[0], &herd);
    assert_eq!(caravan.len(), 10, "{caravan:?}");
    // Each that joins is told of, with the length of the row it made.
    assert_eq!(lengths, (2..=10).collect::<Vec<i32>>());
    assert_eq!(in_caravans(&mut a), 9);

    // The player walks off, slowly enough for the lead.
    for step in 0..100 {
        a.move_player(GROUND + DVec3::X * (3.0 + f64::from(step) * 0.2));
        a.ticks(3);
    }
    a.ticks(200);
    assert!(a.world().get::<Leashed>(herd[0]).is_some());
    assert_eq!(row(&mut a, herd[0], &herd), caravan, "it broke up");
    let feet: Vec<DVec3> = caravan.iter().map(|llama| a.feet(*llama)).collect();
    assert!(feet[0].x > 12.0, "{feet:?}");
    for pair in feet.windows(2) {
        assert!(pair[0].distance(pair[1]) < 6.0, "{feet:?}");
    }

    release(a.world(), herd[0], Some(player));
    a.ticks(3);
    assert_eq!(in_caravans(&mut a), 0);
}

/// A row whose middle is gone ends there; the rest joins again from behind.
#[test]
fn a_caravan_closes_the_gap_a_lost_member_leaves() {
    let mut a = field(75, GameMode::Creative, 1, |_| None);
    let herd = herd(&mut a, 5);
    a.move_player(GROUND);
    let player = a.player;
    assert!(attach(a.world(), herd[0], player));
    a.ticks(200);
    let caravan = row(&mut a, herd[0], &herd);
    assert_eq!(caravan.len(), 5);
    a.world().despawn(caravan[2]);
    a.ticks(200);
    let left: Vec<Entity> = herd
        .into_iter()
        .filter(|llama| *llama != caravan[2])
        .collect();
    assert_eq!(row(&mut a, caravan[0], &left).len(), 4);
}

// ----- spit -----

/// The spits in flight, and who spat them.
fn spits(a: &mut Arena) -> Vec<(Entity, Option<Entity>)> {
    let world = a.world();
    let mut flying = world.query::<(Entity, &MobKind, &ProjectileFlight)>();
    flying
        .iter(world)
        .filter(|(_, kind, _)| &*kind.0.identifier == "minecraft:llama_spit")
        .map(|(spit, _, flight)| (spit, flight.owner))
        .collect()
}

/// `damage_sensor`, `angry`, `behavior.hurt_by_target`,
/// `behavior.ranged_attack` and `shooter`: a hit llama spits once at who hit
/// it, its owner too (`hurt_owner`), for 1 damage, and is calm after 4
/// seconds; one in a caravan is not angered.
#[test]
fn a_hit_llama_spits_back_once_unless_it_walks_in_a_caravan() {
    for actor in [LLAMA, TRADER_LLAMA] {
        let mut a = field(76, GameMode::Survival, 1, |_| None);
        own_player(&mut a);
        a.move_player(GROUND + DVec3::Z * 4.0);
        let mob = if actor == LLAMA {
            llama(&mut a, GROUND)
        } else {
            tame(&mut a, actor, GROUND)
        };
        a.world().entity_mut(mob).insert(Health::new(1000.0));
        a.ticks(3);
        let player = a.player;
        combat::player_attack(a.world(), player, mob, &Default::default());
        a.ticks(2);
        assert!(a.world().get::<RangedAttackGoal>(mob).is_some(), "{actor}");
        a.packets();
        let mut shots = std::collections::HashSet::new();
        let mut sounds = 0;
        let mut lost = 0.0f32;
        for _ in 0..200 {
            a.ticks(1);
            let world = a.world();
            let at = world.get::<Position>(mob).unwrap().0 + DVec3::new(0.0, 1.62, 4.0);
            world.get_mut::<Position>(player).unwrap().0 = at;
            let health = world.get::<Health>(player).unwrap();
            lost = lost.max(health.max - health.current);
            for (spit, owner) in spits(&mut a) {
                assert_eq!(owner, Some(mob), "{actor}");
                shots.insert(spit);
            }
            sounds += a
                .packets()
                .iter()
                .filter(|packet| {
                    matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                        if &*sound.sound_event == "shoot")
                })
                .count();
        }
        assert_eq!(shots.len(), 1, "{actor}");
        assert_eq!(sounds, 1, "{actor}");
        assert!(a.world().get::<RangedAttackGoal>(mob).is_none(), "calm");
        assert_eq!(lost, 1.0, "{actor}");
    }

    let mut a = field(77, GameMode::Creative, 1, |_| None);
    let herd = herd(&mut a, 2);
    a.move_player(GROUND);
    let player = a.player;
    assert!(attach(a.world(), herd[0], player));
    a.ticks(60);
    assert_eq!(row(&mut a, herd[0], &herd), herd);
    let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
    combat::hurt_mob(a.world(), herd[1], blow);
    a.ticks(3);
    assert!(a.world().get::<RangedAttackGoal>(herd[1]).is_none());
}

/// `follow_range` (40): a llama stays angry at who hit it and went 35 blocks
/// away, and lets go of it beyond 40. The hit comes from near: the trader
/// llama's `hurt_by_target` lists `entity_types`, which reach 16 blocks.
#[test]
fn a_llama_lets_go_of_who_is_out_of_its_range() {
    for actor in [LLAMA, TRADER_LLAMA] {
        for (distance, kept) in [(35.0, true), (44.0, false)] {
            let mut a = field(83, GameMode::Survival, 3, |_| None);
            let mob = calm(&mut a, &format!("{actor}<minecraft:spawn_adult>"), GROUND);
            a.move_player(GROUND + DVec3::Z * 12.0);
            let player = a.player;
            a.ticks(1);
            let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
            combat::hurt_mob(a.world(), mob, blow);
            a.ticks(2);
            let target = |a: &mut Arena| {
                let target = a.world().get::<AttackTarget>(mob);
                target.map(|target| target.0)
            };
            assert_eq!(target(&mut a), Some(player), "{actor} hit");
            let from = a.feet(mob);
            a.move_player(from + DVec3::Z * distance);
            a.ticks(8);
            let found = target(&mut a);
            assert_eq!(found, kept.then_some(player), "{actor} at {distance}");
        }
    }
}

/// `behavior.nearest_attackable_target`, `on_target_acquired`,
/// `on_target_escape`: a llama spits at a wild wolf near it until the wolf is
/// dead, then calms down, and leaves a tame one alone.
#[test]
fn llamas_defend_themselves_against_wild_wolves() {
    for (actor, group, attacked) in [
        (LLAMA, None, true),
        (TRADER_LLAMA, None, true),
        (LLAMA, Some("minecraft:wolf_tame"), false),
    ] {
        let mut a = field(78, GameMode::Creative, 1, |_| None);
        a.move_player(FAR);
        let wolf = calm(&mut a, "minecraft:wolf<minecraft:entity_spawned>", GROUND);
        if let Some(group) = group {
            add_group(&mut a, wolf, group);
        }
        a.world()
            .entity_mut(wolf)
            .insert(Health::new(3.0))
            .remove::<MobBrain>();
        let reference = format!("{actor}<minecraft:spawn_adult>");
        let mob = calm(&mut a, &reference, GROUND + DVec3::X * 5.0);
        let mut angry = false;
        let dead = (0..2400).any(|_| {
            a.ticks(1);
            let world = a.world();
            angry |= world.get::<RangedAttackGoal>(mob).is_some();
            world.get_entity(wolf).is_err() || world.get::<Dead>(wolf).is_some()
        });
        assert_eq!((angry, dead), (attacked, attacked), "{actor}, {group:?}");
        a.ticks(30);
        assert!(a.world().get::<RangedAttackGoal>(mob).is_none(), "{actor}");
    }
}

/// `behavior.avoid_mob_type` of the wolf: it keeps away from llamas.
#[test]
fn a_wolf_runs_from_a_llama() {
    for actor in [LLAMA, TRADER_LLAMA] {
        let mut a = field(84, GameMode::Creative, 1, |_| None);
        a.move_player(FAR);
        let wolf = calm(&mut a, "minecraft:wolf<minecraft:entity_spawned>", GROUND);
        let at = GROUND + DVec3::X * 4.0;
        let mob = calm(&mut a, &format!("{actor}<minecraft:spawn_adult>"), at);
        a.world().entity_mut(mob).remove::<MobBrain>();
        let ran = (0..400).any(|_| {
            a.ticks(1);
            a.feet(wolf).distance(at) > 9.0
        });
        assert!(ran, "the wolf stays at {} by a {actor}", a.feet(wolf));
    }
}

/// `environment_sensor`, `persistent`: a llama a wandering trader brings is
/// persistent; off its lead it is tame and (`remove_persistence`) no longer
/// persistent, so it goes when every player is far.
#[test]
fn a_traders_llama_is_tame_once_its_lead_is_off() {
    let mut a = field(79, GameMode::Creative, 1, |_| None);
    let reference = "minecraft:trader_llama<minecraft:from_wandering_trader>";
    let mob = calm(&mut a, reference, GROUND);
    assert!(a.world().get::<Persistent>(mob).is_some());
    a.move_player(GROUND + DVec3::X * 3.0);
    let player = a.player;
    assert!(attach(a.world(), mob, player));
    a.ticks(10);
    assert!(!flag(&mut a, mob, actor_flags::TAMED), "still led");
    release(a.world(), mob, Some(player));
    a.ticks(5);
    assert!(flag(&mut a, mob, actor_flags::TAMED));
    assert!(a.world().get::<Persistent>(mob).is_none());
    a.move_player(DVec3::new(200.5, SURFACE, 0.5));
    a.ticks(1);
    assert!(a.world().get_entity(mob).is_err(), "it stays");
}
