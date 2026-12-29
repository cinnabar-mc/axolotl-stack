//! The `Attributes` of a saved mob, as BDS 1.26.51 has them
//! (`unastar-data/data/measured/mobs/records.json`, compared by
//! `mob/tests/measured_records.rs`).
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
use crate::entity::components::{EffectType, Effects, Health};
use crate::entity::definition::attributes::{ActorAttributes, WireModifier};
use crate::entity::definition::components::{MovementConfig, UnderwaterMovementConfig};
use crate::entity::effects::{absorption, health_boost};
use crate::entity::mob::MobKind;
use crate::entity::mob::attributes::{FollowRange, KnockbackResistance};
use crate::entity::mob::components::{AttackConfig, LavaMovementConfig};

const MOVEMENT: &str = "minecraft:movement";
const UNDERWATER_MOVEMENT: &str = "minecraft:underwater_movement";
const LAVA_MOVEMENT: &str = "minecraft:lava_movement";
const ATTACK_DAMAGE: &str = "minecraft:attack_damage";
const WARDEN: &str = "minecraft:warden";

/// The speeds of a mob none of whose groups gives it one, on land and in a liquid: BDS
/// has these for every such record, whatever the mob is when it has its groups.
const BARE_SPEED: f32 = 0.7;
const BARE_LIQUID_SPEED: f32 = 0.02;

/// One entry. `defaults` are the bounds it had without what changes them for a while.
struct Row<'a> {
    name: &'a str,
    base: f32,
    current: f32,
    bounds: (f32, f32),
    defaults: (f32, f32),
    /// `None` for one that never had a modifier: BDS leaves the list out then.
    modifiers: Option<Vec<tag::Compound>>,
    /// An effect hurts through it: BDS lists none of these either.
    buffs: bool,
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
            buffs: false,
        }
    }

    fn write(self) -> tag::Compound {
        let mut row = tag::Compound::builder()
            .with_string("Name", self.name)
            .with_float("Base", self.base)
            .with_float("Current", self.current)
            .with_float("Min", self.bounds.0)
            .with_float("Max", self.bounds.1)
            .with_float("DefaultMin", self.defaults.0)
            .with_float("DefaultMax", self.defaults.1);
        if self.buffs {
            row = row.with_list("TemporalBuffs", tag::List(Vec::new()));
        }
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

/// A modifier as clients are told of it, in the form of [`spawn_bonus`]. That BDS saves
/// the one of the cold is what its `serializable` says; no such record was seen.
fn modifier(given: &WireModifier) -> Option<tag::Compound> {
    let (most, least) = uuid::Uuid::parse_str(given.id).ok()?.as_u64_pair();
    Some(
        tag::Compound::builder()
            .with_string("Name", given.name)
            .with_float("Amount", given.amount)
            .with_int("Operation", given.operation)
            .with_int("Operand", given.operand)
            .with_long("UUIDMost", most.cast_signed())
            .with_long("UUIDLeast", least.cast_signed())
            .build(),
    )
}

/// The knockback resistance: the bonus is added to the base.
fn resistance(value: KnockbackResistance) -> tag::Compound {
    let bonus = value.spawn_bonus;
    Row {
        current: value.value(),
        modifiers: bonus.map(|bonus| vec![spawn_bonus(bonus, 0)]),
        ..Row::plain(KNOCKBACK_RESISTANCE_ATTRIBUTE, value.base, (-2.0, 1.0))
    }
    .write()
}

/// The follow range: the base is multiplied by 1 and the bonus.
fn follow_range(range: FollowRange) -> tag::Compound {
    let bonus = range.spawn_bonus;
    Row {
        current: range.base * (1.0 + bonus.unwrap_or(0.0)),
        modifiers: bonus.map(|bonus| vec![spawn_bonus(bonus, 2)]),
        ..Row::plain(FOLLOW_RANGE_ATTRIBUTE, range.base, (0.0, range.max))
    }
    .write()
}

/// The entries of `mob`; none for one that does not live (a boat, a cushion).
pub(super) fn save(world: &World, mob: Entity) -> Vec<tag::Compound> {
    let mob = world.entity(mob);
    let shown = mob.get::<ActorAttributes>();
    let Some(shown) = shown.filter(|shown| !shown.layout().is_empty()) else {
        return Vec::new();
    };
    let has = |effect| {
        mob.get::<Effects>()
            .is_some_and(|effects| effects.has(effect))
    };
    let archetype = &mob.get::<MobKind>().expect("saved actors are mobs").0;
    let mut range = mob.get().copied().unwrap_or(FollowRange::DEFAULT);
    if !archetype.native.follow_range_bonus {
        range.spawn_bonus = None;
    }
    if &*archetype.identifier == WARDEN {
        // As far as the attribute goes, whatever its goals say.
        range.base = range.max;
    }
    let resists = mob.get().copied().unwrap_or(KnockbackResistance::NONE);
    let mut out = vec![follow_range(range), resistance(resists)];
    if let Some(attack) = mob.get::<AttackConfig>() {
        let changed = has(EffectType::STRENGTH) || has(EffectType::WEAKNESS);
        out.push(attack_damage(attack, changed));
    }
    for (name, value) in shown.rows() {
        let mut row = Row::plain(name, value.current, (value.min, value.max));
        match name {
            HEALTH_ATTRIBUTE => {
                if let Some(health) = mob.get::<Health>() {
                    // BDS has a Health Boost in `Max` alone.
                    let boost = mob.get::<Effects>().map_or(0.0, health_boost);
                    let own = health.max - boost;
                    // The NPC's knows no bound: its base is what it began with.
                    let bounded = own < f32::MAX;
                    row.base = if bounded { own } else { health.current };
                    row.current = health.current;
                    row.bounds = (0.0, health.max);
                    row.defaults = (0.0, own);
                    row.modifiers = (boost > 0.0).then(Vec::new);
                    row.buffs = has(EffectType::POISON);
                }
            }
            MOVEMENT => {
                match mob.get::<MovementConfig>() {
                    Some(own) => row.base = own.value,
                    None => (row.base, row.current) = (BARE_SPEED, BARE_SPEED),
                }
                // Speed and Slowness end with what gave them; the cold stays with the mob.
                let id = shown.layout().resolve(name);
                let given = id.and_then(|id| shown.modifiers(&id).ok().map(<[_]>::to_vec));
                row.modifiers = given.filter(|given| !given.is_empty()).map(|given| {
                    let lasting = given.iter().filter(|modifier| modifier.serializable);
                    lasting.filter_map(modifier).collect()
                });
            }
            UNDERWATER_MOVEMENT if !mob.contains::<UnderwaterMovementConfig>() => {
                (row.base, row.current) = (BARE_LIQUID_SPEED, BARE_LIQUID_SPEED);
            }
            LAVA_MOVEMENT if !mob.contains::<LavaMovementConfig>() => {
                (row.base, row.current) = (BARE_LIQUID_SPEED, BARE_LIQUID_SPEED);
            }
            ABSORPTION_ATTRIBUTE => {
                row.base = 0.0;
                row.current = absorption(world, mob.id());
            }
            _ => {}
        }
        out.push(row.write());
    }
    out
}

/// What it hits with, the least of a range. Nothing else fits between its bounds, but
/// for the cats' `minecraft:attack_damage`.
fn attack_damage(attack: &AttackConfig, changed: bool) -> tag::Compound {
    let damage = attack.damage_min;
    let bounds = if attack.unbound {
        (0.0, f32::MAX)
    } else {
        (damage, damage)
    };
    Row {
        modifiers: changed.then(Vec::new),
        ..Row::plain(ATTACK_DAMAGE, damage, bounds)
    }
    .write()
}
