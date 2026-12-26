//! What worn armour does to a hit, one rule for players and mobs: the
//! armour's reduction, the protection enchantments and Thorns.
//!
//! [`reduced`] takes a helmet's quarter of what falls on the head first, then
//! the armour points (`unastar_data::armour`, the formula of the BDS 1.26.51
//! armour sweep; a mob's own points count too, at most [`MAX_ARMOUR_POINTS`]
//! altogether; Breach lowers their share), then the protection points of every
//! piece, 4 % a point and at most [`MAX_PROTECTION_POINTS`]. Which of them a
//! cause meets is measured (`unastar_data::armour_causes`, on a player in
//! diamond, at level IV); a mob's armour was measured against an explosion
//! (husks).

use bevy_ecs::prelude::*;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::armour_causes::{Reductions, SpecialProtection, reductions};
use unastar_rules::ids::Enchantment;

use super::Hit;
use super::enchant::{WeaponHit, deal};
use crate::entity::EntityRandom;
use crate::entity::components::{ArmourInventory, Player, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::MAX_ARMOUR_POINTS;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::life::shulker;
use crate::entity::player_life::constants::{FEATHER_FALLING_POINTS, PROTECTION_POINT};
use crate::item::ItemStack;

/// Protection points a level of Fire, Blast or Projectile Protection gives
/// against its own causes (Minecraft Wiki: 8 % a level; four pieces at level
/// IV reach the cap on BDS).
const SPECIAL_PROTECTION_POINTS: u32 = 2;
/// The most protection points that count, 80 % (BDS 1.26.51: level IV on four
/// pieces leaves a fifth).
const MAX_PROTECTION_POINTS: u32 = 20;
/// What a helmet leaves of what falls on the head, before its armour points
/// (BDS 1.26.51: a diamond one; that every helmet does is ours).
const THROUGH_A_HELMET: f32 = 0.75;
/// The share of the damage Breach gives back per level, out of what the
/// armour points took (Minecraft Wiki "Breach").
const BREACH_PER_LEVEL: f32 = 0.15;
/// The share a level of Fire Protection takes off the time its wearer burns, and
/// one of Blast Protection off the push of an explosion, by the highest level
/// worn (Minecraft Wiki "Fire Protection", "Blast Protection").
const SPARED_PER_LEVEL: f64 = 0.15;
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

/// The knockback resistance netherite armour gives a mount: as much as one piece gives
/// who wears it. Provisional: Minecraft Wiki "Horse Armor" and "Nautilus Armor".
const NETHERITE_BODY_RESISTANCE: f32 = 0.1;

/// The knockback resistance of the armour the mount `actor` wears.
pub(crate) fn body_knockback_resistance(world: &World, actor: Entity) -> f32 {
    let worn = crate::entity::mob::mounts::storage::body_armour(world, actor);
    let material = worn.and_then(|stack| body_armour_material(stack.item_id()));
    if material == Some("netherite") {
        NETHERITE_BODY_RESISTANCE
    } else {
        0.0
    }
}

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

/// The armour points `actor` has of its own: its native class's, and those of a
/// shulker's shut shell.
fn own_armour(world: &World, actor: Entity) -> f32 {
    if shulker::is_shut(world, actor) {
        return shulker::SHELL_ARMOUR;
    }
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
    let by = reductions(cause);
    let helmet = pieces[0]
        .is_some_and(|stack| unastar_data::armour::armour_values(stack.item_id()).is_some());
    let damage = if by.on_the_head && helmet {
        damage * THROUGH_A_HELMET
    } else {
        damage
    };
    let damage = if by.armour {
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
        .map(|stack| protection_points(stack, by))
        .sum();
    damage * (1.0 - PROTECTION_POINT * points.min(MAX_PROTECTION_POINTS) as f32)
}

/// The protection points one piece gives: a point a level of Protection, 2 a
/// level of the enchantment made for the cause and 3 a level of Feather Falling
/// for a landing (BDS 1.26.51: level IV takes a 10-block fall from 7 to 3.64).
fn protection_points(stack: &ItemStack, by: Reductions) -> u32 {
    let points =
        |enchantment, per_level: u32| u32::from(stack.enchantment_level(enchantment)) * per_level;
    let general = if by.protection {
        points(Enchantment::Protection, 1)
    } else {
        0
    };
    let special = by.special.map_or(0, |special| {
        let (enchantment, per_level) = match special {
            SpecialProtection::Fire => (Enchantment::FireProtection, SPECIAL_PROTECTION_POINTS),
            SpecialProtection::Blast => (Enchantment::BlastProtection, SPECIAL_PROTECTION_POINTS),
            SpecialProtection::Projectile => {
                (Enchantment::ProjectileProtection, SPECIAL_PROTECTION_POINTS)
            }
            SpecialProtection::FeatherFalling => {
                (Enchantment::FeatherFalling, FEATHER_FALLING_POINTS)
            }
        };
        points(enchantment, per_level)
    });
    general + special
}

/// The levels of `enchantment` on what `actor` wears.
fn levels(world: &World, actor: Entity, enchantment: Enchantment) -> impl Iterator<Item = u32> {
    let pieces = worn(world, actor).into_iter().flatten();
    pieces.map(move |piece| u32::from(piece.enchantment_level(enchantment)))
}

/// What `levels` of Fire or Blast Protection leave of a fire's time or a blast's push.
fn left_by(levels: u32) -> f64 {
    (1.0 - SPARED_PER_LEVEL * f64::from(levels)).max(0.0)
}

/// How long a fire of `ticks` burns `actor`, which the Fire Protection of all it wears
/// shortens together (BDS 1.26.51: 160 ticks become 136 at I, 112 at II, 64 at IV and 40
/// at IV on one piece and I on another).
pub fn burn_time(world: &World, actor: Entity, ticks: u64) -> u64 {
    let left = left_by(levels(world, actor, Enchantment::FireProtection).sum());
    (ticks as f64 * left).round() as u64
}

/// The share of an explosion's push that moves `actor`, which the highest level of Blast
/// Protection it wears lowers.
pub fn blast_push(world: &World, actor: Entity) -> f64 {
    left_by(
        levels(world, actor, Enchantment::BlastProtection)
            .max()
            .unwrap_or(0),
    )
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

#[cfg(test)]
mod causes_tests;
