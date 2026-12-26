//! The effects on a mob in its saved record, as BDS 1.26.51 has them
//! (`ActiveEffects`; a zombie with Speed II of the menagerie, `testdata/
//! bds-1.26.51-menagerie.json`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use zuri_nbt::{NBTTag, tag};

use super::ActorDecodeError;
use crate::entity::components::{ActiveEffect, EFFECTS, EffectType, Effects};
use crate::entity::effects::{self, EffectModifiers};
use crate::server::game::attributes::MAX_ABSORPTION;

const EFFECTS_TAG: &str = "ActiveEffects";
/// The duration of one that never ends.
const ENDLESS: i32 = -1;

/// The effects on `mob` in the order it got them; nothing without any.
pub(super) fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let held = world.get::<Effects>(mob)?;
    let mut active: Vec<_> = held.active.iter().collect();
    active.sort_by_key(|(effect, _)| (held.applied_order(**effect), effect.0));
    let list: Vec<NBTTag> = active
        .into_iter()
        .map(|(effect, active)| {
            let ticks = if active.infinite {
                ENDLESS
            } else {
                i32::try_from(active.duration_ticks).unwrap_or(i32::MAX)
            };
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
                .with_byte("Ambient", u8::from(active.ambient))
                .with_byte("Amplifier", active.level)
                .with_byte("DisplayOnScreenTextureAnimation", 0)
                .with_int("Duration", ticks)
                .with_int("DurationEasy", ticks)
                .with_int("DurationHard", ticks)
                .with_int("DurationNormal", ticks)
                .with("FactorCalculationData", NBTTag::Compound(factor))
                .with_byte("Id", effect.0)
                .with_byte("ShowParticles", u8::from(active.show_particles));
            NBTTag::Compound(effect.build())
        })
        .collect();
    (!list.is_empty()).then_some((EFFECTS_TAG, NBTTag::List(tag::List(list))))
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
    let wrong = || ActorDecodeError::WrongType {
        name: EFFECTS_TAG,
        kind: "a list of effects",
    };
    let saved = match fields.get(EFFECTS_TAG) {
        None => return Ok(()),
        Some(NBTTag::List(saved)) => &saved.0,
        Some(_) => return Err(wrong()),
    };
    let mut held = Effects::new();
    for effect in saved {
        let NBTTag::Compound(effect) = effect else {
            return Err(wrong());
        };
        let byte = |name: &str| match effect.0.get(name) {
            Some(NBTTag::Byte(value)) => Some(value.0),
            _ => None,
        };
        let (Some(id), Some(level), Some(NBTTag::Int(ticks))) =
            (byte("Id"), byte("Amplifier"), effect.0.get("Duration"))
        else {
            return Err(wrong());
        };
        let effect = EffectType(id);
        let known = EFFECTS.iter().any(|info| info.effect == effect);
        let infinite = ticks.0 == ENDLESS;
        if !known
            || effect.is_instant()
            || held.has(effect)
            || !(infinite || ticks.0 > 0)
            || !effects::affects(world, mob, effect)
        {
            continue;
        }
        held.apply(
            effect,
            ActiveEffect {
                level,
                duration_ticks: ticks.0.unsigned_abs(),
                ambient: byte("Ambient").unwrap_or(0) != 0,
                show_particles: byte("ShowParticles").unwrap_or(1) != 0,
                infinite,
            },
        );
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
