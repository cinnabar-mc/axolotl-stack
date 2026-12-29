//! The effects in a saved record of BDS 1.26.51 (`ActiveEffects`; a zombie with
//! Speed II of the menagerie, `testdata/bds-1.26.51-menagerie.json`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use zuri_nbt::{NBTTag, tag};

use super::ActorDecodeError;
use crate::entity::components::{EffectType, Effects};
use crate::entity::effects::{
    self, EffectModifiers,
    saved::{StoredEffect, stored},
};
use crate::server::game::attributes::MAX_ABSORPTION;

const EFFECTS_TAG: &str = "ActiveEffects";

/// The effects on `mob` in the order it got them; nothing without any.
pub(super) fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let list: Vec<NBTTag> = stored(world, mob).into_iter().map(write).collect();
    (!list.is_empty()).then_some((EFFECTS_TAG, NBTTag::List(tag::List(list))))
}

fn write(effect: StoredEffect) -> NBTTag {
    // What Darkness fades by; the same in every effect BDS saved.
    let factor = tag::Compound::builder()
        .with_float("factor_current", 0.0)
        .with_float("factor_previous", 0.0)
        .with_float("factor_start", 0.0)
        .with_float("factor_target", 1.0)
        .with_byte("had_applied", 1)
        .with_byte("had_last_tick", 0)
        .with_int("padding_duration", 0)
        .with_int("ticks_active", 0)
        .build();
    let effect = tag::Compound::builder()
        .with_byte("Ambient", u8::from(effect.ambient))
        .with_byte("Amplifier", effect.level)
        .with_byte("DisplayOnScreenTextureAnimation", 0)
        .with_int("Duration", effect.ticks)
        .with_int("DurationEasy", effect.ticks)
        .with_int("DurationHard", effect.ticks)
        .with_int("DurationNormal", effect.ticks)
        .with("FactorCalculationData", NBTTag::Compound(factor))
        .with_byte("Id", effect.id)
        .with_byte("ShowParticles", u8::from(effect.particles));
    NBTTag::Compound(effect.build())
}

/// The effects the record `fields` lists, whatever they are.
pub(crate) fn read(
    fields: &HashMap<String, NBTTag>,
) -> Result<Vec<StoredEffect>, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: EFFECTS_TAG,
        kind: "a list of effects",
    };
    let saved = match fields.get(EFFECTS_TAG) {
        None => return Ok(Vec::new()),
        Some(NBTTag::List(saved)) => &saved.0,
        Some(_) => return Err(wrong()),
    };
    let effect = |effect: &NBTTag| {
        let NBTTag::Compound(effect) = effect else {
            return None;
        };
        let byte = |name: &str| match effect.0.get(name) {
            Some(NBTTag::Byte(value)) => Some(value.0),
            _ => None,
        };
        let Some(NBTTag::Int(ticks)) = effect.0.get("Duration") else {
            return None;
        };
        Some(StoredEffect {
            id: byte("Id")?,
            level: byte("Amplifier")?,
            ticks: ticks.0,
            ambient: byte("Ambient").unwrap_or(0) != 0,
            particles: byte("ShowParticles").unwrap_or(1) != 0,
        })
    };
    saved
        .iter()
        .map(|saved| effect(saved).ok_or_else(wrong))
        .collect()
}

/// Give a restored `mob` its effects back. It takes none that this version does not
/// know, that could not affect it, or that acts at once; and of each only one.
/// `absorption` is what is left of the hearts of an Absorption. The maximum health of
/// the record has a Health Boost in it already.
pub(super) fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
    absorption: f32,
) -> Result<(), ActorDecodeError> {
    let mut held = Effects::new();
    for (effect, active) in read(fields)?.iter().filter_map(StoredEffect::active) {
        if !held.has(effect) && effects::affects(world, mob, effect) {
            held.apply(effect, active);
        }
    }
    if !held.active.is_empty() {
        let boost = effects::health_boost(&held);
        let absorbs = held.has(EffectType::ABSORPTION);
        // Or `refresh` would add the boost to the maximum once more.
        world.entity_mut(mob).insert((
            held,
            EffectModifiers {
                health_boost: boost,
                ..EffectModifiers::default()
            },
        ));
        effects::refresh(world, mob);
        if absorbs {
            effects::set_absorption(world, mob, absorption.clamp(0.0, MAX_ABSORPTION));
        }
    }
    Ok(())
}
