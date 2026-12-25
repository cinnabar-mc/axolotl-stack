//! Freezing in powder snow and the thorns of sweet berry bushes, for the
//! mobs the physics step found in them ([`BlockContact`]).
//!
//! In powder snow a mob freezes, [`FREEZE_PER_TICK`] a tick: the strength
//! goes to viewers as `FREEZING_EFFECT_STRENGTH` and slows the mob through a
//! modifier on `minecraft:movement`, both as BDS 1.26.51 sent them for a
//! player. Frozen through, it takes [`FREEZE_DAMAGE`] every
//! [`FREEZE_DAMAGE_INTERVAL`] ticks, more with
//! `minecraft:freezing_vulnerable`. Out of the snow it thaws. `minecraft:freezing_immune` and any piece of leather armour keep a
//! mob from freezing.
//!
//! A mob moving inside a grown sweet berry bush takes
//! [`SWEET_BERRY_DAMAGE`]. (The fox and the bee refuse it with their damage
//! sensor's `is_block` filter, which no spawnable mob needs yet.)

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body::ActorDamageCause;

use super::environment_hit;
use crate::entity::components::Age;
use crate::entity::definition::attributes::{ActorAttributes, WireModifier};
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects::EffectModifiers;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::{FreezingImmune, FreezingVulnerable};
use crate::entity::mob::constants::{
    FREEZE_DAMAGE, FREEZE_DAMAGE_INTERVAL, FREEZE_MODIFIER, FREEZE_PER_TICK,
    FREEZE_PROOF_ARMOUR_TAG, FREEZE_SLOWDOWN, FREEZE_VULNERABLE_FACTOR, SWEET_BERRY_DAMAGE,
    THAW_PER_TICK,
};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::Dead;
use crate::entity::systems::physics::contact::BlockContact;

/// A mob that freezes or thaws: how far it is frozen, above 0 and at most
/// 1. Removed once it has thawed.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct Freezing(pub f32);

impl Freezing {
    /// The modifier the cold puts on `minecraft:movement`.
    pub fn slowdown(self) -> WireModifier {
        let (name, id) = FREEZE_MODIFIER;
        WireModifier {
            id,
            name,
            amount: -FREEZE_SLOWDOWN * self.0,
            operation: 0,
            operand: 2,
            serializable: true,
        }
    }
}

/// Whether the armour `gear` has in `slot` is leather.
fn leather(gear: &MobEquipment, slot: GearSlot) -> bool {
    gear.get(slot)
        .item()
        .is_some_and(|item| item.has_tag(FREEZE_PROOF_ARMOUR_TAG))
}

/// Whether `gear` keeps its wearer from freezing: any leather armour
/// (provisional: Minecraft Wiki "Damage").
fn wears_freeze_proof(gear: Option<&MobEquipment>) -> bool {
    gear.is_some_and(|gear| GearSlot::ARMOUR.into_iter().any(|slot| leather(gear, slot)))
}

/// Whether `gear` carries its wearer on powder snow: leather boots
/// (provisional: Minecraft Wiki "Powder Snow").
pub fn walks_on_powder_snow(gear: Option<&MobEquipment>) -> bool {
    gear.is_some_and(|gear| leather(gear, GearSlot::Feet))
}

/// A mob the cold or thorns act on this tick.
pub struct Exposed {
    mob: Entity,
    /// The cold before and after this tick.
    cold: (f32, f32),
    hurt_by_cold: Option<f32>,
    pricked: bool,
}

type Exposure = (
    Entity,
    &'static BlockContact,
    &'static Age,
    Option<&'static Freezing>,
    Has<FreezingImmune>,
    Has<FreezingVulnerable>,
    Option<&'static MobEquipment>,
);

/// System (exclusive, after the mobs moved): freeze, thaw and prick the
/// mobs in powder snow and sweet berry bushes.
pub fn expose(
    world: &mut World,
    mobs: &mut QueryState<Exposure, (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<Exposed>>,
) {
    due.extend(mobs.iter(world).filter_map(
        |(mob, contact, age, freezing, immune, vulnerable, gear)| {
            let cold = freezing.map_or(0.0, |freezing| freezing.0);
            let freezes = contact.powder_snow && !immune && !wears_freeze_proof(gear);
            let next = if freezes {
                (cold + FREEZE_PER_TICK).min(1.0)
            } else {
                (cold - THAW_PER_TICK).max(0.0)
            };
            let hurts = freezes && next == 1.0 && age.0.is_multiple_of(FREEZE_DAMAGE_INTERVAL);
            let factor = if vulnerable {
                FREEZE_VULNERABLE_FACTOR
            } else {
                1.0
            };
            (cold != next || hurts || contact.pricked).then_some(Exposed {
                mob,
                cold: (cold, next),
                hurt_by_cold: hurts.then_some(FREEZE_DAMAGE * factor),
                pricked: contact.pricked,
            })
        },
    ));
    for exposed in due.drain(..) {
        let (before, after) = exposed.cold;
        if before != after {
            set_cold(world, exposed.mob, before, after);
        }
        if let Some(damage) = exposed.hurt_by_cold {
            hurt_mob(
                world,
                exposed.mob,
                environment_hit(damage, ActorDamageCause::Freezing),
            );
        }
        if exposed.pricked {
            hurt_mob(
                world,
                exposed.mob,
                environment_hit(SWEET_BERRY_DAMAGE, ActorDamageCause::Contact),
            );
        }
    }
}

/// Change the cold in `mob`: what viewers see of it and how much it slows
/// the mob, both this tick.
fn set_cold(world: &mut World, mob: Entity, before: f32, after: f32) {
    let mut entity = world.entity_mut(mob);
    let freezing = Freezing(after);
    if after == 0.0 {
        entity.remove::<Freezing>();
    } else {
        entity.insert(freezing);
    }
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_float(ids::FREEZING_EFFECT_STRENGTH, after);
    }
    let Some(archetype) = entity.get::<MobKind>().map(|kind| kind.0.clone()) else {
        return;
    };
    let (Some(id), Some(base)) = (
        &archetype.movement_attribute,
        entity
            .get::<MovementConfig>()
            .map(|movement| movement.value),
    ) else {
        return;
    };
    let modifiers = entity
        .get::<EffectModifiers>()
        .cloned()
        .unwrap_or_default()
        .with_cold((after > 0.0).then_some(freezing));
    let Some(mut attributes) = entity.get_mut::<ActorAttributes>() else {
        return;
    };
    if let Ok(mut value) = attributes.get(id) {
        value.current = modifiers.movement(base);
        // BDS lists the attribute once when the modifier comes or goes, and
        // twice when its amount changes (it is taken off and put back).
        let entries = if before == 0.0 || after == 0.0 { 1 } else { 2 };
        let _ = attributes.set_modified(id, value, &modifiers.movement, entries);
    }
}
