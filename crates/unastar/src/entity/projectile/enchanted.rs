//! What the bow or crossbow that shot an arrow gave it: Power, Punch, Flame
//! and Piercing.
//!
//! The levels come from the weapon at the shot ([`ArrowEnchants::of`]) and
//! ride on the arrow, so changing the held item afterwards changes nothing.
//! None of them is measured on BDS 1.26.51; the numbers are the Minecraft
//! Wiki's and are listed as provisional in the parity row
//! `crafting.enchantments`.

use bevy_ecs::prelude::*;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use unastar_rules::ids::Enchantment;

use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::combat::enchant::{WeaponHit, second_push};
use crate::entity::player_life::pvp::KNOCKBACK_ENCHANT_POWER;
use crate::item::ItemStack;

/// Ticks a flaming arrow sets its target alight for (Minecraft Wiki
/// "Flame": 5 seconds).
pub const FLAME_TICKS: u64 = 100;
/// Power raises an arrow's damage by this share per level, counted from one
/// level more (Minecraft Wiki "Power": 25 % x (level + 1)).
const POWER_PER_LEVEL: f32 = 0.25;

/// The enchantments an arrow carries.
#[derive(Component, Debug, Clone, Default, PartialEq)]
#[component(storage = "SparseSet")]
pub struct ArrowEnchants {
    pub power: u8,
    pub punch: u8,
    pub flame: bool,
    pub piercing: u8,
    /// The actors a piercing arrow went through, at most its Piercing level.
    pierced: Vec<Entity>,
}

impl ArrowEnchants {
    /// What `weapon` gives an arrow it shoots; `None` when it has none of
    /// the enchantments.
    pub fn of(weapon: &ItemStack) -> Option<Self> {
        Self::with_levels(
            weapon.enchantment_level(Enchantment::Power),
            weapon.enchantment_level(Enchantment::Punch),
            weapon.enchantment_level(Enchantment::Flame) > 0,
            weapon.enchantment_level(Enchantment::Piercing),
        )
    }

    /// The enchantments of an arrow that went through nobody yet; `None`
    /// without any.
    pub(crate) fn with_levels(power: u8, punch: u8, flame: bool, piercing: u8) -> Option<Self> {
        let enchants = Self {
            power,
            punch,
            flame,
            piercing,
            pierced: Vec::new(),
        };
        (enchants != Self::default()).then_some(enchants)
    }

    /// The factor on the arrow's speed damage, before it is rounded up.
    pub fn damage_factor(&self) -> f32 {
        if self.power == 0 {
            1.0
        } else {
            1.0 + POWER_PER_LEVEL * f32::from(self.power + 1)
        }
    }

    /// What the arrow adds to its hit: Punch's push (as strong per level as
    /// Knockback's), and a piercing arrow goes through shields.
    pub fn hit(&self) -> WeaponHit {
        WeaponHit {
            extra_knockback: second_push(KNOCKBACK_ENCHANT_POWER * f64::from(self.punch)),
            breach: 0,
            ignores_shield: self.piercing > 0,
        }
    }
}

/// `arrow` hurt `actor`: whether it flies on through it. An arrow goes
/// through as many actors as its Piercing level and stops at the next.
pub(super) fn pierces(world: &mut World, arrow: Entity, actor: Entity) -> bool {
    let Some(mut enchants) = world.get_mut::<ArrowEnchants>(arrow) else {
        return false;
    };
    if enchants.pierced.len() >= usize::from(enchants.piercing) {
        return false;
    }
    enchants.pierced.push(actor);
    true
}

/// The actors `arrow` already went through; it does not hit them again.
pub(super) fn pierced(world: &World, arrow: Entity) -> Vec<Entity> {
    world
        .get::<ArrowEnchants>(arrow)
        .map_or_else(Vec::new, |enchants| enchants.pierced.clone())
}

/// Water puts a flaming arrow out for good.
pub(super) fn douse(world: &mut World, arrow: Entity) {
    if let Some(mut enchants) = world.get_mut::<ArrowEnchants>(arrow)
        && enchants.flame
    {
        enchants.flame = false;
        show_fire(world, arrow, false);
    }
}

/// Show `arrow` burning or not to its viewers.
pub(crate) fn show_fire(world: &mut World, arrow: Entity, burning: bool) {
    let mut entity = world.entity_mut(arrow);
    let Some(mut flags) = entity.get_mut::<ActorFlags>() else {
        return;
    };
    flags
        .update(actor_flags::ONFIRE, burning)
        .expect("catalogue flag index");
    let word = flags.snapshot().words()[0];
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::RESERVED_0, word as i64);
    }
}
