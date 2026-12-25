//! The ravager: its delayed attack, what a shield does to it, its roar, the
//! plants it breaks and its riders. Its raids are in [`raids`](super::raids).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{McpePacketData, actor_flags};

use super::drowned::summon;
use super::facets::{Arena, floor};
use super::pets::{flag, wait};
use super::raiders::{GROUND, PILLAGER, health, hit, still, tough_player};
use super::villager::fire;
use crate::entity::components::{
    GameMode, OffhandSlot, PlayerInput, PlayerState, Rotation, Velocity,
};
use crate::entity::definition::components::MovementConfig;
use crate::entity::mob::components::ravager::KnockbackRoarGoal;
use crate::entity::mob::components::{MeleeAttackGoal, RandomStrollGoal};
use crate::entity::mob::state::Dead;
use crate::entity::mob::*;
use crate::entity::riding::riders_of;
use crate::entity::systems::BlockSource;
use crate::server::game::item_use::shield::SneakTicks;
use crate::server::game::world_stack;
use crate::world::chunk::blocks::AIR;
use crate::world::rules::{Difficulty, GameRule, GameRules};
use unastar_data::actor_components::body::ActorDamageCause;

const RAVAGER: &str = "minecraft:ravager";

fn ravager(a: &mut Arena) -> Entity {
    let mob = a.adult(RAVAGER, GROUND);
    a.world().entity_mut(mob).remove::<RandomStrollGoal>();
    mob
}

/// `behavior.delayed_attack` as on BDS 1.26.51: the swing sounds a tick after it
/// began, the hit lands in the 6th with its actor event and its own sound, and
/// the next swing begins after 31.
#[test]
fn a_ravagers_hit_lands_half_way_through_its_swing() {
    let mut a = floor(401, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    let mob = ravager(&mut a);
    let before = health(&mut a, player);
    let place = GROUND + DVec3::X * 2.2;
    let (mut swings, mut hurt) = (Vec::new(), None);
    let mut shown = Vec::new();
    let mut swinging = false;
    a.packets();
    for tick in 0..200u64 {
        a.move_player(place);
        a.ticks(1);
        let swings_now = flag(&mut a, mob, actor_flags::DELAYED_ATTACK);
        if swings_now && !swinging {
            swings.push(tick);
        }
        swinging = swings_now;
        for packet in a.packets() {
            match packet {
                McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::StartAttacking =>
                {
                    shown.push(("event", tick));
                }
                McpePacketData::LevelSoundEventPacket(sound)
                    if &*sound.sound_event == "attack.strong" =>
                {
                    shown.push(("swing", tick));
                }
                McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "attack" => {
                    shown.push(("blow", tick));
                }
                _ => {}
            }
        }
        if hurt.is_none() && health(&mut a, player) < before {
            hurt = Some(tick);
            assert_eq!(before - health(&mut a, player), 12.0);
        }
        if swings.len() == 2 {
            break;
        }
    }
    let [began, next] = swings[..] else {
        panic!("it swings again: {swings:?}");
    };
    assert_eq!(hurt.expect("it hits") - began, 6);
    assert_eq!(next - began, 31);
    shown.retain(|(_, tick)| *tick < next);
    let blow = began + 6;
    assert_eq!(
        shown,
        [("swing", began + 1), ("event", blow), ("blow", blow)]
    );
    a.move_player(GROUND + DVec3::X * 14.0);
    a.world().entity_mut(mob).remove::<MeleeAttackGoal>();
    a.ticks(2);
    assert!(
        !flag(&mut a, mob, actor_flags::DELAYED_ATTACK),
        "it is over"
    );
}

/// `ravager_blocked`, `is_stunned`, `timer`, `behavior.knockback_roar`: a
/// blocked hit pushes the player back and stuns the ravager half the time. Two
/// seconds later it roars, which hurts, and then it fights again.
#[test]
fn a_shield_stuns_a_ravager_and_it_roars() {
    let mut a = floor(402, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    let mob = ravager(&mut a);
    let world = a.world();
    let shield = world_stack(world, "minecraft:shield", 1).unwrap();
    world.get_mut::<OffhandSlot>(player).unwrap().0 = shield;
    let place = GROUND + DVec3::X * 2.2;
    let mut stunned = false;
    for _ in 0..600 {
        a.move_player(place);
        let world = a.world();
        // It faces the ravager, west of it, behind a raised shield.
        world.get_mut::<Rotation>(player).unwrap().yaw = 90.0;
        world.get_mut::<PlayerState>(player).unwrap().sneaking = true;
        world.entity_mut(player).insert(SneakTicks(100));
        a.ticks(1);
        stunned = flag(&mut a, mob, actor_flags::STUNNED);
        if stunned {
            break;
        }
    }
    assert!(stunned, "never stunned");
    assert!(a.world().get::<MeleeAttackGoal>(mob).is_none());
    // Out of the way until it roars.
    a.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
    a.world().entity_mut(player).insert(SneakTicks(0));
    a.move_player(place + DVec3::X * 0.5);
    let before = health(&mut a, player);
    wait(&mut a, 60, "it roars", |a| {
        flag(a, mob, actor_flags::ROARING)
    });
    assert!(!flag(&mut a, mob, actor_flags::STUNNED));
    a.move_player(place + DVec3::X * 0.5);
    wait(&mut a, 20, "the roar hurts", |a| health(a, player) < before);
    wait(&mut a, 20, "it fights again", |a| {
        a.world().get::<MeleeAttackGoal>(mob).is_some()
    });
    assert!(!flag(&mut a, mob, actor_flags::ROARING));
    assert!(a.world().get::<KnockbackRoarGoal>(mob).is_none());
}

/// The roar's filters: a pillager is thrown but not hurt, a cow both, another
/// ravager is not thrown, and who is farther than 4 blocks off neither.
#[test]
fn a_roar_spares_illagers() {
    let mut a = floor(403, Difficulty::Normal, GameMode::Creative);
    let mob = still(&mut a, RAVAGER, GROUND);
    let near = [
        (PILLAGER, DVec3::X * 3.0, false, true),
        ("minecraft:cow", DVec3::Z * 3.0, true, true),
        (RAVAGER, -DVec3::X * 4.0, true, false),
        ("minecraft:pig", -DVec3::Z * 9.0, false, false),
    ];
    let mobs = near.map(|(identifier, way, ..)| still(&mut a, identifier, GROUND + way));
    let full = mobs.map(|other| health(&mut a, other));
    a.world().entity_mut(mob).remove::<MeleeAttackGoal>();
    fire(&mut a, mob, "minecraft:start_roar");
    combat::roar::roar(a.world(), mob);
    for (index, (identifier, _, hurts, throws)) in near.into_iter().enumerate() {
        let lost = full[index] - health(&mut a, mobs[index]);
        assert_eq!(lost, if hurts { 6.0 } else { 0.0 }, "{identifier}");
        let velocity = a.world().get::<Velocity>(mobs[index]);
        let speed = velocity.unwrap().0.with_y(0.0).length();
        assert_eq!(speed > 0.5, throws, "{identifier}: {speed}");
    }
}

/// `break_blocks`: plants and leaves in its way go, other blocks stay, and all
/// stays while `mobGriefing` is off.
#[test]
fn a_ravager_tramples_plants_and_leaves() {
    for griefing in [true, false] {
        let mut a = floor(404, Difficulty::Normal, GameMode::Creative);
        a.world()
            .resource_mut::<GameRules>()
            .set(GameRule::MobGriefing, griefing);
        let blocks = [
            (IVec3::new(1, 65, 0), "minecraft:oak_leaves", true),
            (IVec3::new(-1, 65, 0), "minecraft:azalea_leaves", true),
            (IVec3::new(0, 64, 0), "minecraft:poppy", true),
            (IVec3::new(0, 65, 1), "minecraft:oak_log", false),
            (IVec3::new(4, 65, 0), "minecraft:oak_leaves", false),
        ];
        for (at, name, _) in blocks {
            a.set_block(at, name);
        }
        still(&mut a, RAVAGER, GROUND);
        a.ticks(2);
        for (at, name, breaks) in blocks {
            let gone = a.world().block_at(at) == Some(*AIR);
            assert_eq!(gone, breaks && griefing, "{name} at {at}");
        }
    }
}

/// It breaks what is less than 0.1 beside its box (BDS 1.26.51).
#[test]
fn a_ravager_tramples_a_tenth_of_a_block_beside_it() {
    for (gap, breaks) in [(0.05, true), (0.15, false)] {
        let mut a = floor(407, Difficulty::Normal, GameMode::Creative);
        let plant = IVec3::new(4, 64, 0);
        a.set_block(plant, "minecraft:poppy");
        // Its box is 1.95 wide.
        let feet = DVec3::new(4.0 - 0.975 - gap, GROUND.y, 0.5);
        still(&mut a, RAVAGER, feet);
        a.ticks(2);
        let gone = a.world().block_at(plant) == Some(*AIR);
        assert_eq!(gone, breaks, "{gap} beside it");
    }
}

/// A shield that is hit is pushed 1.2 along, and half as far when the block
/// stuns the ravager (BDS 1.26.51).
#[test]
fn a_block_that_stuns_pushes_half_as_far() {
    let mut a = floor(408, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 2.2);
    let mut seen = [false; 2];
    for _ in 0..30 {
        let mob = still(&mut a, RAVAGER, GROUND);
        a.world().get_mut::<PlayerInput>(player).unwrap().velocity = DVec3::ZERO;
        combat::roar::blocked(a.world(), mob, player);
        let push = a.world().get::<PlayerInput>(player).unwrap().velocity;
        a.ticks(1);
        let stunned = flag(&mut a, mob, actor_flags::STUNNED);
        let bds = if stunned { 0.6 } else { 1.2 };
        assert!((push.x - bds).abs() < 1e-3, "{push}, stunned {stunned}");
        assert!((push.y - 0.4).abs() < 1e-3, "{push}");
        seen[usize::from(stunned)] = true;
        a.world().despawn(mob);
    }
    assert_eq!(seen, [true; 2]);
}

/// `addrider`, `rideable`: the riders of a raid come seated, and are raiders by
/// their own definition.
#[test]
fn a_ravager_brings_its_rider() {
    for (event, rider) in [
        ("minecraft:spawn_for_raid_with_pillager_rider", PILLAGER),
        (
            "minecraft:spawn_for_raid_with_evoker_rider",
            "minecraft:evocation_illager",
        ),
    ] {
        let mut a = floor(405, Difficulty::Normal, GameMode::Creative);
        let mob = summon(&mut a, RAVAGER, event, GROUND, 0.0);
        a.ticks(2);
        let riders = riders_of(a.world(), mob).to_vec();
        let [seated] = riders.as_slice() else {
            panic!("{event}: {riders:?}");
        };
        let kind = a.world().get::<MobKind>(*seated).unwrap();
        assert_eq!(&*kind.0.identifier, rider);
        assert!(
            a.world()
                .get::<components::raider::MoveToVillageGoal>(*seated)
                .is_some()
        );
    }
}

/// `health`, `movement`, `attack`, `type_family`, `loot`, `experience_reward`:
/// a player that kills it gets its saddle and 20 experience.
#[test]
fn a_ravager_lives_and_dies_by_its_definition() {
    let mut a = floor(406, Difficulty::Normal, GameMode::Survival);
    let mob = still(&mut a, RAVAGER, GROUND);
    let world = a.world();
    for family in ["monster", "ravager", "mob"] {
        assert!(events::is_family(world, mob, family), "{family}");
    }
    assert!(!events::is_family(world, mob, "illager"));
    assert_eq!(world.get::<MovementConfig>(mob).unwrap().value, 0.4);
    combat::hurt_mob(world, mob, hit(99.0, ActorDamageCause::Override, None));
    assert!(world.get::<Dead>(mob).is_none());
    a.kill_by_player(mob);
    a.ticks(25);
    let drops = a.take_drops();
    assert!(
        drops.iter().any(|(item, _)| item == "minecraft:saddle"),
        "{drops:?}"
    );
    assert_eq!(a.take_orbs().iter().sum::<u32>(), 20);
}
