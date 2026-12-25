//! What worn armour does to a hit, one rule for players and mobs: the
//! armour's reduction, the protection enchantments and Thorns.
//!
//! [`reduced`] takes the armour points first (`unastar_data::armour`, the
//! formula of the BDS 1.26.51 armour sweep; a mob's own points count too, at
//! most [`MAX_ARMOUR_POINTS`] altogether; Breach lowers their share), then the
//! protection points of every piece, 4 % a point and at most
//! [`MAX_PROTECTION_POINTS`]. Measured on BDS: armour and Protection against
//! melee and Feather Falling against falls on players, and armour against an
//! explosion on husks. Fire, Blast and Projectile Protection, the cap on the
//! protection points and the other causes are not (Minecraft Wiki).

use bevy_ecs::prelude::*;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::Hit;
use super::enchant::{WeaponHit, deal};
use crate::entity::EntityRandom;
use crate::entity::components::{ArmourInventory, Player, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::MAX_ARMOUR_POINTS;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::player_life::constants::{FEATHER_FALLING_POINTS, PROTECTION_POINT};
use crate::item::ItemStack;

/// Protection points a level of Fire, Blast or Projectile Protection gives
/// against its own causes (Minecraft Wiki: 8 % a level).
const SPECIAL_PROTECTION_POINTS: u32 = 2;
/// The most protection points that count, 80 % (Minecraft Wiki "Protection").
const MAX_PROTECTION_POINTS: u32 = 20;
/// The share of the damage Breach gives back per level, out of what the
/// armour points took (Minecraft Wiki "Breach").
const BREACH_PER_LEVEL: f32 = 0.15;
/// The chance per level that a piece with Thorns strikes back, the range of
/// its damage and the durability it costs (Minecraft Wiki "Thorns").
const THORNS_CHANCE: f32 = 0.15;
const THORNS_DAMAGE: std::ops::Range<f32> = 1.0..5.0;
const THORNS_WEAR: i32 = 2;
/// Defence points and toughness of what mounts wear, by its material: horse
/// armour and nautilus armour give the same. Provisional: Minecraft Wiki "Horse
/// Armor" and "Nautilus Armor"; the BDS armour sweep measured what players
/// wear.
const BODY_ARMOUR: [(&str, f32, f32); 6] = [
    ("leather", 3.0, 0.0),
    ("copper", 4.0, 0.0),
    ("iron", 5.0, 0.0),
    ("golden", 7.0, 0.0),
    ("diamond", 11.0, 2.0),
    ("netherite", 19.0, 3.0),
];

/// The material of the mount armour `item`.
fn body_armour_material(item: &str) -> Option<&str> {
    let name = item.strip_prefix("minecraft:")?;
    name.strip_suffix("_horse_armor")
        .or_else(|| name.strip_suffix("_nautilus_armor"))
}

/// The piece `actor` wears in `slot`: 0 head, 1 chest, 2 legs, 3 feet.
fn worn_piece(world: &World, actor: Entity, slot: usize) -> Option<&ItemStack> {
    let stack = match world.get::<ArmourInventory>(actor) {
        Some(armour) => armour.slots().get(slot)?,
        None => world
            .get::<MobEquipment>(actor)?
            .get(*GearSlot::ARMOUR.get(slot)?),
    };
    (!stack.is_empty()).then_some(stack)
}

/// The armour a mount wears and the points it gives. The protection
/// enchantments of the piece count like any other's.
fn worn_on_body(world: &World, actor: Entity) -> Option<(&ItemStack, f32, f32)> {
    let stack = crate::entity::mob::mounts::storage::body_armour(world, actor)?;
    let material = body_armour_material(stack.item_id());
    let (defence, toughness) = BODY_ARMOUR
        .iter()
        .find(|(name, ..)| material == Some(*name))
        .map_or((0.0, 0.0), |(_, defence, toughness)| (*defence, *toughness));
    Some((stack, defence, toughness))
}

/// The pieces a player or mob wears.
fn worn(world: &World, actor: Entity) -> [Option<&ItemStack>; 4] {
    std::array::from_fn(|slot| worn_piece(world, actor, slot))
}

/// The armour points `actor` has of its own (its native class's).
fn own_armour(world: &World, actor: Entity) -> f32 {
    world
        .get::<MobKind>(actor)
        .map_or(0.0, |kind| kind.0.native.armour)
}

/// `damage` of `cause` after `actor`'s armour and protection enchantments,
/// its armour facing Breach of level `breach`.
pub fn reduced(
    world: &World,
    actor: Entity,
    damage: f32,
    cause: ActorDamageCause,
    breach: u8,
) -> f32 {
    let pieces = worn(world, actor);
    let body = worn_on_body(world, actor);
    let damage = if reduced_by_armour(cause) {
        let (defence, toughness) = pieces
            .iter()
            .flatten()
            .filter_map(|stack| unastar_data::armour::armour_values(stack.item_id()))
            .fold((own_armour(world, actor), 0.0), |sum, values| {
                (sum.0 + values.defence, sum.1 + values.toughness)
            });
        let (defence, toughness) = body.map_or((defence, toughness), |(_, points, tough)| {
            (defence + points, toughness + tough)
        });
        let defence = defence.min(MAX_ARMOUR_POINTS);
        let left = unastar_data::armour::damage_after_armour(damage, defence, toughness);
        if breach == 0 {
            left
        } else {
            (left + damage * BREACH_PER_LEVEL * f32::from(breach)).min(damage)
        }
    } else {
        damage
    };
    let points: u32 = pieces
        .iter()
        .flatten()
        .copied()
        .chain(body.map(|(stack, ..)| stack))
        .map(|stack| protection_points(stack, cause))
        .sum();
    damage * (1.0 - PROTECTION_POINT * points.min(MAX_PROTECTION_POINTS) as f32)
}

/// Causes worn armour reduces (provisional: the Java Edition damage types
/// outside the `bypasses_armor` tag; the BDS armour sweep measured
/// `entity_attack`).
fn reduced_by_armour(cause: ActorDamageCause) -> bool {
    matches!(
        cause,
        ActorDamageCause::Contact
            | ActorDamageCause::EntityAttack
            | ActorDamageCause::Projectile
            | ActorDamageCause::Fire
            | ActorDamageCause::Lava
            | ActorDamageCause::BlockExplosion
            | ActorDamageCause::EntityExplosion
            | ActorDamageCause::Anvil
            | ActorDamageCause::Stalactite
            | ActorDamageCause::Thorns
            | ActorDamageCause::FallingBlock
            | ActorDamageCause::Piston
            | ActorDamageCause::Magma
            | ActorDamageCause::Fireworks
            | ActorDamageCause::Lightning
            | ActorDamageCause::RamAttack
            | ActorDamageCause::Campfire
            | ActorDamageCause::SoulCampfire
            | ActorDamageCause::MaceSmash
    )
}

/// The protection points one piece gives against `cause`: a point a level of
/// Protection (against everything but hunger, the void, a warden's boom and
/// `/kill`; BDS 1.26.51 measured melee), 2 a level of the enchantment made
/// for the cause and 3 a level of Feather Falling for a landing (BDS
/// 1.26.51: level IV takes a 10-block fall from 7 to 3.64).
fn protection_points(stack: &ItemStack, cause: ActorDamageCause) -> u32 {
    use ActorDamageCause as Cause;
    let points =
        |enchantment, per_level: u32| u32::from(stack.enchantment_level(enchantment)) * per_level;
    let general = match cause {
        Cause::Starve | Cause::Void | Cause::SonicBoom | Cause::Override | Cause::SelfDestruct => 0,
        _ => points(Enchantment::Protection, 1),
    };
    general
        + match cause {
            Cause::Fire
            | Cause::FireTick
            | Cause::Lava
            | Cause::Magma
            | Cause::Campfire
            | Cause::SoulCampfire => points(Enchantment::FireProtection, SPECIAL_PROTECTION_POINTS),
            Cause::BlockExplosion | Cause::EntityExplosion | Cause::Fireworks => {
                points(Enchantment::BlastProtection, SPECIAL_PROTECTION_POINTS)
            }
            Cause::Projectile => {
                points(Enchantment::ProjectileProtection, SPECIAL_PROTECTION_POINTS)
            }
            Cause::Fall | Cause::Stalagmite => {
                points(Enchantment::FeatherFalling, FEATHER_FALLING_POINTS)
            }
            _ => 0,
        }
}

/// `hit` hurt `victim`, which is still alive: every worn piece with Thorns
/// may strike the attacker back. Of the pieces that do, only the strongest
/// hurts (the others fall into its hurt window), but a player's all wear.
/// Thorns never answers Thorns, so this goes one level deep.
pub fn thorns(world: &mut World, victim: Entity, hit: &Hit) {
    let Some(attacker) = hit.attacker.filter(|attacker| *attacker != victim) else {
        return;
    };
    if !matches!(
        hit.cause,
        ActorDamageCause::EntityAttack | ActorDamageCause::Projectile | ActorDamageCause::MaceSmash
    ) {
        return;
    }
    let levels = worn(world, victim)
        .map(|piece| piece.map_or(0, |stack| stack.enchantment_level(Enchantment::Thorns)));
    if levels == [0; 4] || world.get_entity(attacker).is_err() {
        return;
    }
    let mut strongest = 0.0f32;
    let mut struck = [false; 4];
    {
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        for (struck, level) in struck.iter_mut().zip(levels) {
            if level > 0 && rng.r#gen::<f32>() < THORNS_CHANCE * f32::from(level) {
                *struck = true;
                strongest = strongest.max(rng.gen_range(THORNS_DAMAGE));
            }
        }
    }
    if strongest <= 0.0 {
        return;
    }
    let by_player = world.get::<Player>(victim).is_some();
    if by_player {
        for (slot, _) in struck.iter().enumerate().filter(|(_, struck)| **struck) {
            crate::server::game::durability::wear_armour_piece(world, victim, slot, THORNS_WEAR);
        }
    }
    let from = world.get::<Position>(victim).map(|position| position.0);
    deal(
        world,
        attacker,
        Hit {
            damage: strongest,
            cause: ActorDamageCause::Thorns,
            attacker: Some(victim),
            by_player,
            knockback_from: from,
            knockback_power: KnockbackPower::DEFAULT,
        },
        WeaponHit::default(),
    );
}
