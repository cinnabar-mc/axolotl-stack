//! What the blocks a mob is in or on do to it, by what the physics step found
//! ([`BlockContact`]): freezing in powder snow, the thorns of sweet berry
//! bushes, cacti, fire, campfires, wither roses and magma.
//!
//! In powder snow a mob freezes, [`FREEZE_PER_TICK`] a tick: the strength
//! goes to viewers as `FREEZING_EFFECT_STRENGTH` and slows the mob through a
//! modifier on `minecraft:movement`, both as BDS 1.26.51 sent them for a
//! player. Frozen through, it takes [`FREEZE_DAMAGE`] every
//! [`FREEZE_DAMAGE_INTERVAL`] ticks, more with
//! `minecraft:freezing_vulnerable`. Out of the snow it thaws. `minecraft:freezing_immune` and any piece of leather armour keep a
//! mob from freezing.
//!
//! Powder snow puts out what burns in it and melts under it, a mob's only with
//! the `mobgriefing` rule (Java Edition; not measured).
//!
//! A mob moving inside a grown sweet berry bush takes
//! [`SWEET_BERRY_DAMAGE`]. The fox refuses it with its damage sensor's
//! `is_block` filter (`mob::combat::damage_sensor`).
//!
//! Fire hurts a mob as often as the hurt timer lets, 1 and soul fire 2, and sets it
//! alight. A cactus, a burning campfire and magma under its feet hurt a mob as they
//! hurt a player (`player_life::{hazards, environment}`), every tick under the
//! hurt timer. A campfire hurts it as fire does, so what is immune to fire is
//! spared by both kinds, although `/damage` with their own causes hurts it
//! (`mob::constants::FIRE_IMMUNE_CAUSES`). A wither rose withers it, not on
//! peaceful. Each mob in each of them on BDS 1.26.51:
//! `unastar-data/data/measured/mobs/surroundings.json`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body::ActorDamageCause;

use super::environment_hit;
use crate::entity::components::{Age, OnGround, Position};
use crate::entity::definition::attributes::{ActorAttributes, WireModifier};
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects::EffectModifiers;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::fire::{Burning, extinguish, ignite};
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::{FreezingImmune, FreezingVulnerable};
use crate::entity::mob::constants::{
    FREEZE_DAMAGE, FREEZE_DAMAGE_INTERVAL, FREEZE_MODIFIER, FREEZE_PER_TICK,
    FREEZE_PROOF_ARMOUR_TAG, FREEZE_SLOWDOWN, FREEZE_VULNERABLE_FACTOR, SWEET_BERRY_DAMAGE,
    THAW_PER_TICK,
};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::constants::{
    BURNING_BLOCKS, CACTUS_DAMAGE, CAMPFIRES, FIRE_BLOCK_IGNITE_TICKS, MAGMA_DAMAGE, STANDING_DEPTH,
};
use crate::entity::player_life::hazards::wither;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::contact::BlockContact;
use crate::registry::block::BlockId;
use crate::world::rules::GameRules;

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
    contact: BlockContact,
    on_magma: bool,
    /// It burns in powder snow, with its feet here.
    melts: Option<DVec3>,
}

/// What burns in powder snow with its feet at `feet` melts the snow it stands in,
/// where `may` lets it.
pub(crate) fn melt_snow(world: &mut World, feet: DVec3, may: impl Fn(&World, IVec3) -> bool) {
    let feet = feet.floor().as_ivec3();
    for pos in [feet, feet + IVec3::Y] {
        let snow = world
            .block_at(pos)
            .is_some_and(|state| world.registry().is(state, BlockId::POWDER_SNOW));
        if snow && may(world, pos) {
            let air = *crate::world::chunk::blocks::AIR;
            crate::server::game::blocks::set_block(world, pos, air, false);
        }
    }
}

/// Whether a body with its feet at `feet` stands on magma.
fn on_magma(world: &World, feet: DVec3) -> bool {
    let under = (feet - DVec3::Y * STANDING_DEPTH).floor().as_ivec3();
    world
        .block_at(under)
        .is_some_and(|state| world.registry().is(state, BlockId::MAGMA))
}

/// The damage of the burning campfires a body is in, the strongest first, as
/// fire: BDS names no other cause for a mob.
fn campfires(contact: &BlockContact) -> impl Iterator<Item = (f32, ActorDamageCause)> {
    let BlockContact {
        campfire,
        soul_campfire,
        ..
    } = *contact;
    CAMPFIRES
        .iter()
        .rev()
        .filter(move |(block, ..)| match *block {
            BlockId::SOUL_CAMPFIRE => soul_campfire,
            _ => campfire,
        })
        .map(|&(_, damage, _)| (damage, ActorDamageCause::Fire))
}

/// The damage of the fire a body is in.
fn fire(contact: &BlockContact) -> Option<f32> {
    let [(_, fire), (_, soul_fire)] = BURNING_BLOCKS;
    if contact.soul_fire {
        Some(soul_fire)
    } else {
        contact.fire.then_some(fire)
    }
}

type Exposure = (
    Entity,
    &'static BlockContact,
    &'static Age,
    &'static Position,
    Option<&'static OnGround>,
    Option<&'static Freezing>,
    Has<FreezingImmune>,
    Has<FreezingVulnerable>,
    Option<&'static MobEquipment>,
    Has<Burning>,
);

/// System (exclusive, after the mobs moved): what the blocks around them do to
/// the mobs.
pub fn expose(
    world: &mut World,
    mobs: &mut QueryState<Exposure, (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<Exposed>>,
) {
    due.extend(mobs.iter(world).filter_map(
        |(mob, contact, age, position, on_ground, freezing, immune, vulnerable, gear, burning)| {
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
            let on_magma = on_ground.is_some_and(|on| on.0) && on_magma(world, position.0);
            let hurt_by_blocks = contact.pricked
                || contact.cactus
                || contact.wither_rose
                || contact.campfire
                || contact.soul_campfire
                || contact.fire
                || contact.soul_fire
                || on_magma;
            let melts = (burning && contact.powder_snow).then_some(position.0);
            (cold != next || hurts || hurt_by_blocks || melts.is_some()).then_some(Exposed {
                mob,
                cold: (cold, next),
                hurt_by_cold: hurts.then_some(FREEZE_DAMAGE * factor),
                contact: *contact,
                on_magma,
                melts,
            })
        },
    ));
    for exposed in due.drain(..) {
        if let Some(feet) = exposed.melts {
            extinguish(world, exposed.mob);
            melt_snow(world, feet, |world, _| {
                world
                    .get_resource::<GameRules>()
                    .is_none_or(|rules| rules.mob_griefing)
            });
        }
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
        let contact = exposed.contact;
        let thorns = [
            (contact.pricked, SWEET_BERRY_DAMAGE),
            (contact.cactus, CACTUS_DAMAGE),
        ];
        let hits = thorns
            .into_iter()
            .filter_map(|(pricks, damage)| pricks.then_some((damage, ActorDamageCause::Contact)))
            .chain(fire(&contact).map(|damage| (damage, ActorDamageCause::Fire)))
            .chain(campfires(&contact))
            .chain(
                exposed
                    .on_magma
                    .then_some((MAGMA_DAMAGE, ActorDamageCause::Magma)),
            );
        for (damage, cause) in hits {
            if world.get_entity(exposed.mob).is_err() {
                break;
            }
            hurt_mob(world, exposed.mob, environment_hit(damage, cause));
        }
        if fire(&contact).is_some() && world.get_entity(exposed.mob).is_ok() {
            ignite(world, exposed.mob, FIRE_BLOCK_IGNITE_TICKS);
        }
        if contact.wither_rose
            && world.get_entity(exposed.mob).is_ok()
            && world.get::<Dead>(exposed.mob).is_none()
        {
            wither(world, exposed.mob);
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
