//! The `Attributes` of a saved mob, as BDS 1.26.51 has them
//! (`testdata/bds-1.26.51-menagerie.json`).
//!
//! BDS writes every attribute a mob has, twelve and more, and takes one that is missing
//! for a bare default: without them every mob of ours moved at 0.7 there and saw 16
//! blocks far. They are the ones its clients are told, and three they are not:
//! follow range, knockback resistance and attack damage. This server reads back what
//! does not follow from the definition ([`super::load`]).

use bevy_ecs::prelude::*;
use zuri_nbt::{NBTTag, tag};

use super::{
    ABSORPTION_ATTRIBUTE, FOLLOW_RANGE_ATTRIBUTE, HEALTH_ATTRIBUTE, KNOCKBACK_RESISTANCE_ATTRIBUTE,
    SPAWN_BONUS_MODIFIER, SPAWN_BONUS_UUID,
};
use crate::entity::components::{Effects, Health};
use crate::entity::definition::attributes::ActorAttributes;
use crate::entity::definition::components::MovementConfig;
use crate::entity::effects::{EffectModifiers, absorption, health_boost};
use crate::entity::mob::MobKind;
use crate::entity::mob::attributes::{FollowRange, KnockbackResistance};
use crate::entity::mob::components::AttackConfig;

const MOVEMENT: &str = "minecraft:movement";
const ATTACK_DAMAGE: &str = "minecraft:attack_damage";

/// One entry. `defaults` are the bounds it had without what changes them for a while.
struct Row<'a> {
    name: &'a str,
    base: f32,
    current: f32,
    bounds: (f32, f32),
    defaults: (f32, f32),
    /// `None` for one that never had a modifier: BDS leaves the list out then.
    modifiers: Option<Vec<tag::Compound>>,
}

impl<'a> Row<'a> {
    fn plain(name: &'a str, value: f32, bounds: (f32, f32)) -> Self {
        Self {
            name,
            base: value,
            current: value,
            bounds,
            defaults: bounds,
            modifiers: None,
        }
    }

    fn write(self) -> tag::Compound {
        let row = tag::Compound::builder()
            .with_string("Name", self.name)
            .with_float("Base", self.base)
            .with_float("Current", self.current)
            .with_float("Min", self.bounds.0)
            .with_float("Max", self.bounds.1)
            .with_float("DefaultMin", self.defaults.0)
            .with_float("DefaultMax", self.defaults.1);
        match self.modifiers {
            Some(modifiers) => {
                let modifiers = modifiers.into_iter().map(NBTTag::Compound).collect();
                row.with_list("Modifiers", tag::List(modifiers)).build()
            }
            None => row.build(),
        }
    }
}

/// The bonus a mob rolled when it appeared; the others end with what gave them, and
/// BDS does not save them.
fn spawn_bonus(amount: f32, operation: i32) -> tag::Compound {
    tag::Compound::builder()
        .with_string("Name", SPAWN_BONUS_MODIFIER)
        .with_float("Amount", amount)
        .with_int("Operation", operation)
        .with_int("Operand", 2)
        .with_long("UUIDMost", SPAWN_BONUS_UUID.0)
        .with_long("UUIDLeast", SPAWN_BONUS_UUID.1)
        .build()
}

/// The knockback resistance: the bonus is added to the base.
pub(super) fn resistance(value: KnockbackResistance) -> tag::Compound {
    let bonus = value.spawn_bonus;
    Row {
        current: value.value(),
        modifiers: bonus.map(|bonus| vec![spawn_bonus(bonus, 0)]),
        ..Row::plain(KNOCKBACK_RESISTANCE_ATTRIBUTE, value.base, (-2.0, 1.0))
    }
    .write()
}

/// The follow range: the base is multiplied by 1 and the bonus.
pub(super) fn follow_range(range: FollowRange) -> tag::Compound {
    let bonus = range.spawn_bonus;
    Row {
        current: range.base * (1.0 + bonus.unwrap_or(0.0)),
        modifiers: bonus.map(|bonus| vec![spawn_bonus(bonus, 2)]),
        ..Row::plain(FOLLOW_RANGE_ATTRIBUTE, range.base, (0.0, 2048.0))
    }
    .write()
}

/// The entries of `mob`, in the order of BDS; none for one that does not live.
pub(super) fn save(world: &World, mob: Entity) -> Vec<tag::Compound> {
    let mut out = Vec::new();
    let mob = world.entity(mob);
    if let Some(health) = mob.get::<Health>() {
        // BDS has a Health Boost in `Max` alone.
        let boost = mob.get::<Effects>().map_or(0.0, health_boost);
        let own = health.max - boost;
        let row = Row {
            current: health.current,
            bounds: (0.0, health.max),
            modifiers: (boost > 0.0).then(Vec::new),
            ..Row::plain(HEALTH_ATTRIBUTE, own, (0.0, own))
        };
        out.push(row.write());
    }
    let Some(shown) = mob
        .get::<ActorAttributes>()
        .filter(|a| !a.layout().is_empty())
    else {
        return out;
    };
    let native = &mob
        .get::<MobKind>()
        .expect("saved actors are mobs")
        .0
        .native;
    let mut range = mob.get().copied().unwrap_or(FollowRange::DEFAULT);
    if !native.follow_range_bonus {
        range.spawn_bonus = None;
    }
    out.push(follow_range(range));
    out.push(resistance(
        mob.get().copied().unwrap_or(KnockbackResistance::NONE),
    ));
    let slowed = mob
        .get::<EffectModifiers>()
        .is_some_and(|modifiers| !modifiers.movement.is_empty());
    for (name, value) in shown.rows() {
        let mut row = Row::plain(name, value.current, (value.min, value.max));
        match name {
            HEALTH_ATTRIBUTE => continue,
            MOVEMENT => {
                if let Some(own) = mob.get::<MovementConfig>() {
                    row.base = own.value;
                }
                row.modifiers = slowed.then(Vec::new);
            }
            ABSORPTION_ATTRIBUTE => {
                // The effects go before it does; what is left is what counts.
                row.base = 0.0;
                row.current = absorption(world, mob.id());
                out.extend(mob.get::<AttackConfig>().map(attack_damage));
            }
            _ => {}
        }
        out.push(row.write());
    }
    out
}

/// What it hits with, the least of a range. Nothing else fits between its bounds, but
/// for the cats' `minecraft:attack_damage`.
fn attack_damage(attack: &AttackConfig) -> tag::Compound {
    let damage = attack.damage_min;
    let bounds = if attack.unbound {
        (0.0, f32::MAX)
    } else {
        (damage, damage)
    };
    Row::plain(ATTACK_DAMAGE, damage, bounds).write()
}
