//! Charging with a spear, for players and mobs. No capture shows a charge: the
//! numbers are the item's own (`minecraft:kinetic_weapon`), the rule is what
//! `mob::combat::spear` says.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::facets::{Arena, SURFACE, floor};
use crate::entity::components::{
    ArmourInventory, GameMode, Health, Hunger, MainInventory, PlayerInput, PlayerState, Position,
    Rotation,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::spear::Charging;
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::player_life::authority::PlayerMotion;
use crate::item::enchant::{durability_damage, with_enchantments};
use crate::server::game::item_use::{ItemUseQueue, UseRequest};
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

const SPEAR: &str = "minecraft:iron_spear";

/// A survival player at z = 1.5 that looks south at a cow standing still.
fn lists(seed: u64) -> (Arena, Entity) {
    let mut a = floor(seed, Difficulty::Easy, GameMode::Survival);
    a.hold(SPEAR, 1);
    a.move_player(DVec3::new(8.5, SURFACE, 1.5));
    let player = a.player;
    let world = a.world();
    world.get_mut::<Rotation>(player).unwrap().pitch = 10.0;
    world.entity_mut(player).insert(Hunger::default());
    let cow = a.adult("minecraft:cow", DVec3::new(8.5, SURFACE, 13.5));
    let health = Health {
        current: 100.0,
        max: 100.0,
    };
    a.world()
        .entity_mut(cow)
        .insert(health)
        .remove::<MobBrain>();
    a.ticks(1);
    (a, cow)
}

fn request(a: &mut Arena, request: UseRequest) {
    let player = a.player;
    let mut queue = a.world().get_resource_or_init::<ItemUseQueue>();
    queue.0.push((player, request));
    a.ticks(1);
}

fn lost(a: &mut Arena, mob: Entity) -> f32 {
    100.0 - a.world().get::<Health>(mob).unwrap().current
}

fn wear(a: &mut Arena) -> i32 {
    let player = a.player;
    let main = a.world().get::<MainInventory>(player).unwrap();
    durability_damage(main.0.item(0).unwrap())
}

/// 6 blocks a second into a cow that stands: 1 for the hand and 5 of 6 x 0.95.
/// Standing still with the point on it does nothing.
#[test]
fn a_running_player_hurts_by_its_speed() {
    let (mut a, cow) = lists(151);
    a.move_player(DVec3::new(8.5, SURFACE, 10.5));
    request(&mut a, UseRequest::UseAir);
    a.ticks(30);
    assert_eq!(lost(&mut a, cow), 0.0);
    request(&mut a, UseRequest::Release);
    a.move_player(DVec3::new(8.5, SURFACE, 1.5));
    a.ticks(1);
    request(&mut a, UseRequest::UseAir);
    let mut z = 1.5;
    while lost(&mut a, cow) == 0.0 && z < 11.0 {
        z += 0.3;
        a.move_player(DVec3::new(8.5, SURFACE, z));
        a.ticks(1);
    }
    assert_eq!(lost(&mut a, cow), 6.0, "at {z}");
    assert_eq!(wear(&mut a), 1);
    let player = a.player;
    request(&mut a, UseRequest::Release);
    a.ticks(1);
    assert!(a.world().get::<Charging>(player).is_none());
}

#[test]
fn lunge_throws_a_jabbing_player_ahead_for_food_and_wear() {
    let (mut a, _) = lists(152);
    let player = a.player;
    let spear = world_stack(a.world(), SPEAR, 1).unwrap();
    let spear = with_enchantments(&spear, [(Enchantment::Lunge, 2)]);
    let world = a.world();
    let mut main = world.get_mut::<MainInventory>(player).unwrap();
    main.0.set_item(0, spear).unwrap();
    world.entity_mut(player).insert(PlayerInput::default());
    request(&mut a, UseRequest::AttackAir);
    let velocity = a.world().get::<PlayerInput>(player).unwrap().velocity;
    let ahead = 2.0 * 0.458 * f64::from(10.0_f32).to_radians().cos();
    assert!((velocity - DVec3::Z * ahead).length() < 1e-3, "{velocity}");
    assert_eq!(wear(&mut a), 1);
    // The definition's 4 a level, some of it already taken from the food.
    let hunger = a.world().get::<Hunger>(player).unwrap();
    let left = hunger.food_level as f32 + hunger.saturation;
    let paid = hunger.exhaustion + 4.0 * (25.0 - left);
    assert!((paid - 8.0).abs() < 0.2, "{hunger:?}");
    // Not with an empty stomach.
    a.world().get_mut::<Hunger>(player).unwrap().food_level = 6;
    a.ticks(30);
    a.world().get_mut::<PlayerInput>(player).unwrap().velocity = DVec3::ZERO;
    request(&mut a, UseRequest::AttackAir);
    assert_eq!(wear(&mut a), 1);
    // Nor in a glide.
    a.world().get_mut::<Hunger>(player).unwrap().food_level = 20;
    a.ticks(30);
    let eye = a.world().get::<Position>(player).unwrap().0;
    let mut motion = PlayerMotion::spawned(eye);
    motion.body.gliding = true;
    let mut armour = ArmourInventory::default();
    let elytra = world_stack(a.world(), "minecraft:elytra", 1).unwrap();
    armour.set_chestplate(elytra).unwrap();
    let state = PlayerState {
        gliding: true,
        ..PlayerState::default()
    };
    a.world().entity_mut(player).insert((motion, armour, state));
    request(&mut a, UseRequest::AttackAir);
    assert_eq!(wear(&mut a), 1);
}

/// `behavior.use_kinetic_weapon`: a mob with a spear raises it near its target,
/// runs it down, and goes back to come again; without one it does no such thing.
#[test]
fn a_mob_with_a_spear_charges_and_goes_back() {
    for mob in ["minecraft:husk", "minecraft:zombie_pigman"] {
        let mut a = floor(153, Difficulty::Normal, GameMode::Survival);
        a.move_player(DVec3::new(8.5, SURFACE, 14.5));
        let player = a.player;
        let health = Health {
            current: 1000.0,
            max: 1000.0,
        };
        a.world().entity_mut(player).insert(health);
        let entity = a.adult(mob, DVec3::new(8.5, SURFACE, 1.5));
        let spear = world_stack(a.world(), SPEAR, 1).unwrap();
        let mut gear = a.world().get_mut::<MobEquipment>(entity).unwrap();
        gear.set(GearSlot::Mainhand, spear, false);
        // The pigman is only angry with who hurt it.
        let scratch = Hit {
            damage: 1.0,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(player),
            by_player: true,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        hurt_mob(a.world(), entity, scratch);
        let (mut raised, mut hurt, mut back) = (None, None, false);
        let mut nearest = f64::MAX;
        for tick in 0..400 {
            a.ticks(1);
            let world = a.world();
            let up = world.get::<Charging>(entity).is_some();
            let flags = world.get::<ActorFlags>(entity).unwrap();
            assert_eq!(flags.get(actor_flags::USINGITEM), Ok(up), "{mob}");
            if up && raised.is_none() {
                raised = Some(tick);
            }
            let left = world.get::<Health>(player).unwrap().current;
            if left < 1000.0 && hurt.is_none() {
                hurt = Some(tick);
                assert!(up, "{mob}: by the spear, not by a blow");
            }
            let feet = world.get::<Position>(player).unwrap().0;
            let at = world.get::<Position>(entity).unwrap().0;
            let away = (feet - at).with_y(0.0).length();
            nearest = nearest.min(away);
            back |= hurt.is_some() && away > nearest + 3.0;
        }
        assert!(
            raised.is_some() && hurt.is_some(),
            "{mob}: {raised:?} {hurt:?}"
        );
        assert!(back, "{mob} never went back");
    }
}
