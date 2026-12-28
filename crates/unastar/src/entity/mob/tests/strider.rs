//! The strider: its native AddActor, how it floats and walks on lava, shivers
//! out of it and looks for it, how a rider steers and boosts it, and its
//! jockeys, driven through the real tick and interaction paths. What it has in
//! common with the wild land animals is in [`wild_facets`](super::wild_facets).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::rabbit::field;
use crate::entity::components::{
    GameMode, Health, MainInventory, OnGround, Position, Rotation, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::riding::PlayerSteeredGoal;
use crate::entity::mob::components::{
    KnockbackPower, MoveToLiquidGoal, RandomLookAroundGoal, RandomStrollGoal,
};
use crate::entity::mob::gear;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::LastHurt;
use crate::entity::mob::*;
use crate::entity::riding::{Boarding, Leave, dismount, mount, mount_of, riders_of};
use crate::item::enchant::durability_damage;
use crate::server::game::item_use::{ItemUseQueue, UseRequest};

const STRIDER: &str = "minecraft:strider";
const FUNGUS: &str = "minecraft:warped_fungus";
const STICK: &str = "minecraft:warped_fungus_on_a_stick";
/// The feet of a strider that floats on the lake.
const AFLOAT: f64 = SURFACE - 0.25;
const MIDDLE: DVec3 = DVec3::new(0.5, AFLOAT, 0.5);
const SHORE: DVec3 = DVec3::new(-10.5, SURFACE, 0.5);

/// A lava lake 13 blocks across and 6 deep, its surface level with the shore.
fn lake(seed: u64, mode: GameMode) -> Arena {
    let (stone, lava) = (block("minecraft:stone"), block("minecraft:lava"));
    field(seed, mode, 1, move |pos| match pos.y {
        58..=63 if pos.x.abs() <= 6 && pos.z.abs() <= 6 => Some(lava),
        57..=62 => Some(stone),
        _ => None,
    })
}

/// An adult strider that goes nowhere by itself but to lava.
fn calm(a: &mut Arena, feet: DVec3) -> Entity {
    let strider = a.adult(STRIDER, feet);
    a.world()
        .entity_mut(strider)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    strider
}

/// The strider (or strider jockey) of spawn event `event`.
fn spawn_event(a: &mut Arena, event: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let reference: ActorReference = format!("{STRIDER}<{event}>").parse().unwrap();
    let mob = spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{event}: {error}"));
    apply_pending_definitions(world);
    mob
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(index).unwrap()
}

fn shivers(a: &mut Arena, mob: Entity) -> bool {
    flag(a, mob, actor_flags::SHAKING)
}

fn put(a: &mut Arena, mob: Entity, feet: DVec3) {
    let world = a.world();
    world.get_mut::<Position>(mob).unwrap().0 = feet;
    world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
}

fn is_hurt(a: &mut Arena, mob: Entity) -> bool {
    let health = a.world().get::<Health>(mob).unwrap();
    health.current < health.max
}

/// Whether the lake is under `feet`.
fn over_lake(feet: DVec3) -> bool {
    (-6.0..7.0).contains(&feet.x) && (-6.0..7.0).contains(&feet.z)
}

#[test]
fn spawned_strider_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.71/operator/summons/strider.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    // BDS drew a young one.
    let strider = a.spawn(STRIDER, feet, true);
    assert_add_actor_matches(a.world(), STRIDER, strider, &native);
}

/// `behavior.rise_to_liquid_level`: sunk in lava it rises a hundredth of a
/// block a tick until its feet are a quarter of a block below the surface, and
/// floats there unhurt.
#[test]
fn a_sunk_strider_rises_to_its_level_and_stays() {
    let mut a = lake(2, GameMode::Creative);
    let strider = calm(&mut a, MIDDLE - DVec3::Y * 1.5);
    let mut height = a.feet(strider).y;
    for tick in 1..=140 {
        a.ticks(1);
        let now = a.feet(strider).y;
        let rise = now - height;
        assert!((0.0..=0.01 + 1.0e-6).contains(&rise), "{tick}: {rise}");
        height = now;
    }
    assert!(height > AFLOAT - 0.2, "at {height}");
    // It arrives, and the last of its motion runs out.
    a.ticks(30);
    for _ in 0..60 {
        a.ticks(1);
        let feet = a.feet(strider);
        assert!((feet.y - AFLOAT).abs() < 1.0e-9, "bobs at {feet}");
        assert!(a.world().get::<OnGround>(strider).unwrap().0);
    }
    assert!(!is_hurt(&mut a, strider));
}

/// Lava breaks its fall, and carries it at once.
#[test]
fn a_strider_dropped_on_lava_lands_on_it_unhurt() {
    let mut a = lake(3, GameMode::Creative);
    for (feet, hurt) in [
        (MIDDLE + DVec3::Y * 12.0, false),
        (SHORE + DVec3::Y * 12.0, true),
    ] {
        let strider = calm(&mut a, feet);
        a.world().entity_mut(strider).remove::<MoveToLiquidGoal>();
        a.ticks(60);
        let at = a.feet(strider);
        let level = if hurt { SURFACE } else { AFLOAT };
        assert!((at.y - level).abs() < 1.0e-9, "at {at}");
        assert_eq!(is_hurt(&mut a, strider), hurt, "fell to {at}");
    }
}

/// `environment_sensor` and `is_shaking`: it shivers on land and stops in
/// lava, every time.
#[test]
fn a_strider_shivers_whenever_it_is_out_of_lava() {
    let mut a = lake(4, GameMode::Creative);
    let strider = calm(&mut a, SHORE);
    a.world().entity_mut(strider).remove::<MobBrain>();
    for _ in 0..2 {
        put(&mut a, strider, SHORE);
        a.ticks(4);
        assert!(shivers(&mut a, strider), "on land");
        put(&mut a, strider, MIDDLE);
        a.ticks(4);
        assert!(!shivers(&mut a, strider), "in lava");
    }
}

/// `behavior.tempt`, `navigation.walk` and `lava_movement`: it follows warped
/// fungus from one shore across the lake to the other, on the surface.
#[test]
fn a_strider_walks_across_lava_to_warped_fungus() {
    let mut a = lake(5, GameMode::Creative);
    let strider = calm(&mut a, DVec3::new(-6.5, SURFACE, 0.5));
    let player = DVec3::new(8.5, SURFACE, 0.5);
    a.move_player(player);
    a.hold(FUNGUS, 1);
    let mut crossed = 0;
    let arrived = (0..1500).any(|_| {
        a.ticks(1);
        let feet = a.feet(strider);
        assert!(feet.y > AFLOAT - 1.0e-6, "sank to {feet}");
        crossed += u32::from(over_lake(feet));
        feet.distance(player) < 3.0
    });
    assert!(arrived, "stopped at {}", a.feet(strider));
    assert!(crossed > 20, "went around: {crossed} ticks on lava");
    // `tempt_sound` every two to five ticks, as its `sound_interval` is written.
    a.packets();
    a.ticks(100);
    let calls = a
        .packets()
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if &*sound.sound_event == "tempt")
        })
        .count();
    assert!((20..=51).contains(&calls), "{calls} calls");
}

/// Left alone on a lake too deep to see the ground of, it strolls about on
/// the lava.
#[test]
fn a_strider_strolls_on_the_lava() {
    let (stone, lava) = (block("minecraft:stone"), block("minecraft:lava"));
    let mut a = field(6, GameMode::Creative, 1, move |pos| match pos.y {
        50 => Some(stone),
        51..=63 => Some(lava),
        _ => None,
    });
    a.move_player(DVec3::new(-14.5, SURFACE + 8.0, -14.5));
    let strider = a.adult(STRIDER, MIDDLE);
    let mut farthest = 0.0f64;
    for _ in 0..4000 {
        a.ticks(1);
        let feet = a.feet(strider);
        assert!((feet.y - AFLOAT).abs() < 1.0e-6, "at {feet}");
        farthest = farthest.max(feet.distance(MIDDLE));
        if farthest > 3.0 {
            break;
        }
    }
    assert!(farthest > 3.0, "came {farthest} blocks far");
}

/// `behavior.move_to_liquid`: on land it finds the lava within its search
/// range and walks into it; with none there it stays.
#[test]
fn a_strider_on_land_walks_to_lava_near_it() {
    let mut a = lake(7, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let strider = calm(&mut a, SHORE);
    let entered = (0..1200).any(|_| {
        a.ticks(1);
        over_lake(a.feet(strider))
    });
    assert!(entered, "still at {}", a.feet(strider));
    // Half its box is still ashore: it slows down as at the end of any path,
    // takes some 35 ticks for the rest, and only then sinks to its level.
    let warm = (0..120).any(|_| {
        a.ticks(1);
        !shivers(&mut a, strider)
    });
    assert!(warm, "it shivers at {}", a.feet(strider));
    a.ticks(40);
    assert!(!shivers(&mut a, strider));
    assert!((a.feet(strider).y - AFLOAT).abs() < 1.0e-6);

    let mut a = field(7, GameMode::Creative, 1, |_| None);
    let strider = calm(&mut a, SHORE);
    a.ticks(900);
    assert_eq!(a.feet(strider), SHORE);
}

/// Lava behind a wall is no reason to stand still looking for a way: the goal
/// gives the mob back between two tries.
#[test]
fn a_strider_walled_off_from_lava_keeps_strolling() {
    let (lava, stone) = (block("minecraft:lava"), block("minecraft:stone"));
    let mut a = field(8, GameMode::Creative, 1, move |pos| {
        let wall = (6..=9).contains(&pos.x) && (64..=67).contains(&pos.y);
        match (pos.x, pos.y) {
            (7..=8, 64) => Some(lava),
            _ if wall => Some(stone),
            _ => None,
        }
    });
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let start = DVec3::new(0.5, SURFACE, 0.5);
    let strider = a.adult(STRIDER, start);
    let strolled = (0..4000).any(|_| {
        a.ticks(1);
        a.feet(strider).distance(start) > 2.0
    });
    assert!(strolled);
    assert!(shivers(&mut a, strider));
}

/// `hurt_on_condition` (`in_contact_with_water`): water hurts it by the
/// drowning cause until it dies.
#[test]
fn water_hurts_a_strider() {
    let water = block("minecraft:water");
    let mut a = field(9, GameMode::Creative, 1, move |pos| {
        (pos.y == 64).then_some(water)
    });
    let strider = calm(&mut a, DVec3::new(0.5, SURFACE, 0.5));
    a.ticks(4);
    assert!(is_hurt(&mut a, strider));
    let hurt = a.world().get::<LastHurt>(strider).map(|hurt| hurt.cause);
    assert_eq!(hurt, Some(ActorDamageCause::Drowning));
    a.ticks(400);
    let gone = a.world().get_entity(strider).is_err();
    assert!(gone, "it survived");
}

/// `behavior.panic`'s sound: at once, and never twice within a second.
#[test]
fn a_panicking_strider_cries_out() {
    let mut a = field(10, GameMode::Creative, 1, |_| None);
    let strider = calm(&mut a, DVec3::new(0.5, SURFACE, 0.5));
    a.ticks(5);
    a.packets();
    combat::hurt_mob(
        a.world(),
        strider,
        combat::Hit {
            damage: 1.0,
            cause: ActorDamageCause::Magic,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
    let mut cries = Vec::new();
    let mut panicked = Vec::new();
    for tick in 0..200u32 {
        a.ticks(1);
        if a.world().get::<MobBrain>(strider).unwrap().is_panicking() {
            panicked.push(tick);
        }
        cries.extend(
            a.packets()
                .iter()
                .filter(|packet| {
                    matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                        if &*sound.sound_event == "panic")
                })
                .map(|_| tick),
        );
    }
    let (Some(first), Some(cry)) = (panicked.first(), cries.first()) else {
        panic!("panicked at {panicked:?}, cried at {cries:?}");
    };
    assert!(cry.abs_diff(*first) <= 1, "{cry}, panicked at {first}");
    let apart = cries.windows(2).all(|pair| pair[1] - pair[0] >= 20);
    assert!(apart, "{cries:?}");
}

/// A saddled strider at `feet` facing +z that only its rider moves, with the
/// player on it.
fn ridden(a: &mut Arena, feet: DVec3) -> Entity {
    let strider = calm(a, feet);
    a.world().entity_mut(strider).remove::<MoveToLiquidGoal>();
    a.move_player(DVec3::new(feet.x + 1.5, SURFACE, feet.z));
    let player = a.player;
    // Without a saddle nobody rides it.
    a.interact(strider);
    assert_eq!(mount_of(a.world(), player), None);
    a.hold("minecraft:saddle", 1);
    a.interact(strider);
    a.ticks(2);
    assert!(flag(a, strider, actor_flags::SADDLED));
    a.world().get_mut::<Rotation>(strider).unwrap().yaw = 0.0;
    // The saddle is used up: an empty hand mounts.
    a.interact(strider);
    assert_eq!(mount_of(a.world(), player), Some(strider));
    strider
}

fn use_held(a: &mut Arena) {
    let player = a.player;
    a.world()
        .resource_mut::<ItemUseQueue>()
        .0
        .push((player, UseRequest::UseAir));
}

fn held(a: &mut Arena) -> crate::item::ItemStack {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).unwrap().clone()
}

/// How far the strider goes in the next tick.
fn stride(a: &mut Arena, strider: Entity) -> f64 {
    let from = a.feet(strider);
    a.ticks(1);
    a.feet(strider).distance(from)
}

/// `item_controllable`, `behavior.controlled_by_player` and `boostable`: the
/// stick steers it by the view, on lava too; a boost makes it 1.35 times as
/// fast for 16 seconds and costs one durability, however often it is asked
/// for, and the worn-out stick becomes a fishing rod.
#[test]
fn a_fungus_on_a_stick_steers_and_boosts_a_strider_on_lava() {
    // Wide enough for the whole ride.
    let (stone, lava) = (block("minecraft:stone"), block("minecraft:lava"));
    let mut a = super::facets::arena_of(
        11,
        crate::world::rules::Difficulty::Peaceful,
        GameMode::Survival,
        3,
        move |pos| match pos.y {
            62 => Some(stone),
            63 => Some(lava),
            _ => None,
        },
    );
    let strider = ridden(&mut a, DVec3::new(0.5, AFLOAT, -40.5));
    let start = a.feet(strider);
    a.ticks(20);
    assert_eq!(a.feet(strider), start, "an empty hand steers nothing");

    a.hold(STICK, 1);
    let player = a.player;
    a.world().get_mut::<Rotation>(player).unwrap().yaw = 0.0;
    a.ticks(40);
    let walking = stride(&mut a, strider);
    assert!(walking > 0.05, "{walking}");
    assert!((a.feet(strider).y - AFLOAT).abs() < 1.0e-6);
    use_held(&mut a);
    a.ticks(1);
    use_held(&mut a);
    a.ticks(30);
    let ratio = stride(&mut a, strider) / walking;
    assert!((ratio - 1.35).abs() < 0.01, "{ratio}");
    assert_eq!(durability_damage(&held(&mut a)), 1, "one boost at a time");
    // 32 of the 320 ticks are over.
    a.ticks(260);
    let ratio = stride(&mut a, strider) / walking;
    assert!((ratio - 1.35).abs() < 0.01, "{ratio} near the end");
    a.ticks(60);
    let after = stride(&mut a, strider);
    assert!((after - walking).abs() < 1.0e-3, "{after} after the boost");

    // It waits while the last of the stick wears off.
    a.world().entity_mut(strider).remove::<PlayerSteeredGoal>();
    let worn = crate::item::enchant::with_durability_damage(&held(&mut a), 100);
    a.world()
        .get_mut::<MainInventory>(player)
        .unwrap()
        .0
        .set_item(0, worn)
        .unwrap();
    use_held(&mut a);
    a.ticks(1);
    assert_eq!(held(&mut a).item_id(), "minecraft:fishing_rod");
}

/// `rideable`, `interact`, `is_saddled` and `loot`: shears take the saddle
/// off, but not from under a rider; killed, it drops its saddle and string.
#[test]
fn a_strider_gives_its_saddle_back() {
    let mut a = field(12, GameMode::Survival, 1, |_| None);
    let strider = ridden(&mut a, DVec3::new(4.5, SURFACE, 4.5));
    let player = a.player;
    a.hold("minecraft:shears", 1);
    a.interact(strider);
    a.ticks(2);
    assert!(flag(&mut a, strider, actor_flags::SADDLED), "ridden");
    dismount(a.world(), player, Leave::Asked);
    a.interact(strider);
    a.ticks(2);
    assert!(!flag(&mut a, strider, actor_flags::SADDLED));
    let saddle = ("minecraft:saddle".to_owned(), 1);
    assert_eq!(a.take_drops(), std::slice::from_ref(&saddle));

    a.hold("minecraft:saddle", 1);
    a.interact(strider);
    a.ticks(2);
    let world = a.world();
    world.get_mut::<Health>(strider).unwrap().current = 0.01;
    combat::player_attack(world, player, strider, &Default::default());
    let mut drops = a.take_drops();
    a.ticks(30);
    drops.extend(a.take_drops());
    assert!(drops.contains(&saddle), "{drops:?}");
    let string = drops.iter().find(|(item, _)| item == "minecraft:string");
    assert!(
        string.is_some_and(|(_, n)| (2..=5).contains(n)),
        "{drops:?}"
    );
    assert_eq!(drops.len(), 2, "{drops:?}");
}

/// A saddled strider is saved and loaded saddled, and still finds its lava
/// level.
#[test]
fn a_saved_strider_keeps_its_saddle_and_its_shivers() {
    let mut a = lake(13, GameMode::Survival);
    let strider = spawn_event(&mut a, "spawn_adult", SHORE);
    a.move_player(SHORE + DVec3::X * 2.0);
    a.hold("minecraft:saddle", 1);
    a.interact(strider);
    a.ticks(4);
    let world = a.world();
    let record = encode_for_tests(world, strider);
    world.despawn(strider);
    let strider = restore_mob(world, &record).unwrap();
    a.world().entity_mut(strider).remove::<MobBrain>();
    a.ticks(3);
    assert!(flag(&mut a, strider, actor_flags::SADDLED));
    assert!(shivers(&mut a, strider));
    put(&mut a, strider, MIDDLE);
    a.ticks(4);
    assert!(!shivers(&mut a, strider));
    assert!((a.feet(strider).y - AFLOAT).abs() < 1.0e-9);
}

/// `addrider`: a strider brings a zombified piglin with a fungus on a stick,
/// saddled, or a baby strider on its back.
#[test]
fn strider_jockeys_spawn_with_their_rider() {
    let mut a = lake(14, GameMode::Creative);
    let carrier = spawn_event(&mut a, "spawn_adult_piglin_jockey", MIDDLE);
    a.ticks(1);
    let [piglin] = *riders_of(a.world(), carrier) else {
        panic!("no rider");
    };
    let world = a.world();
    let kind = &world.get::<MobKind>(piglin).unwrap().0;
    assert_eq!(&*kind.identifier, "minecraft:zombie_pigman");
    let stick = gear::mainhand(world, piglin).map(|stack| stack.item_id().to_owned());
    assert_eq!(stick.as_deref(), Some(STICK));
    assert!(flag(&mut a, carrier, actor_flags::SADDLED));

    let parent = spawn_event(&mut a, "spawn_adult_parent_jockey", MIDDLE);
    a.ticks(1);
    let [baby] = *riders_of(a.world(), parent) else {
        panic!("no baby");
    };
    assert!(flag(&mut a, baby, actor_flags::BABY));
    // Its parent's lava warms it.
    a.ticks(4);
    assert!(!shivers(&mut a, baby));
    a.world().entity_mut(parent).remove::<MobBrain>();
    put(&mut a, parent, SHORE);
    a.ticks(4);
    assert!(shivers(&mut a, baby));
    // It looks for lava itself only once it is off its parent.
    assert!(a.world().get::<MoveToLiquidGoal>(baby).is_none());
    dismount(a.world(), baby, Leave::Unseated);
    a.ticks(4);
    assert!(a.world().get::<MoveToLiquidGoal>(baby).is_some());

    // A strider's back is for striders then, and a piglin's for piglins.
    let world = a.world();
    assert!(mount(world, piglin, parent, Boarding::Placed).is_err());
    assert_eq!(mount(world, baby, parent, Boarding::Placed), Ok(()));
}

/// The spawn event's draw: half are babies, 2 in 100 bring a piglin and 8 a
/// baby.
#[test]
fn some_striders_spawn_as_jockeys() {
    let mut a = field(15, GameMode::Creative, 1, |_| None);
    let (mut babies, mut jockeys) = (0, 0);
    for _ in 0..1000 {
        let world = a.world();
        let at = DVec3::new(0.5, SURFACE, 0.5);
        let mob = spawn_mob(world, STRIDER, at, 0.0, SpawnCause::Spawned).unwrap();
        apply_pending_definitions(world);
        jockeys += u32::from(world.get::<components::riding::RidersDue>(mob).is_some());
        babies += u32::from(flag(&mut a, mob, actor_flags::BABY));
        a.world().despawn(mob);
    }
    // Means 500 and 100, deviations 15.8 and 9.5.
    assert!((430..=570).contains(&babies), "{babies} babies");
    assert!((60..=140).contains(&jockeys), "{jockeys} jockeys");
}

/// Steps out of the lake where the shore is level with the lava: no jump.
#[test]
fn a_strider_steps_ashore() {
    let mut a = lake(16, GameMode::Creative);
    let strider = calm(&mut a, DVec3::new(4.5, AFLOAT, 0.5));
    a.world().entity_mut(strider).remove::<MoveToLiquidGoal>();
    a.move_player(DVec3::new(12.5, SURFACE, 0.5));
    a.hold(FUNGUS, 1);
    let mut highest = 0.0f64;
    let ashore = (0..600).any(|_| {
        a.ticks(1);
        let feet = a.feet(strider);
        highest = highest.max(feet.y);
        feet.x > 8.0 && feet.y == SURFACE
    });
    assert!(ashore, "at {}", a.feet(strider));
    assert_eq!(highest, SURFACE);
}
