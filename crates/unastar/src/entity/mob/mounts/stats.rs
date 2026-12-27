//! The stats a mob drew for itself: a horse's health, speed and jump.
//!
//! A definition gives a range, the mob draws when it appears
//! ([`StatRanges`]), its record keeps what it drew (as BDS keeps every
//! attribute), and a foal's are mixed from its parents' ([`inherit`]).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use rand::Rng;
use zuri_nbt::{NBTTag, tag};

use crate::entity::EntityRandom;
use crate::entity::components::Health;
use crate::entity::definition::attributes::{ActorAttributes, AttributeValue};
use crate::entity::definition::components::{MovementConfig, StatRanges};
use crate::entity::mob::components::OffspringConfig;
use crate::entity::mob::{MobKind, derive_entity};

/// `minecraft:horse.jump_strength`: the speed, in blocks a tick, a fully
/// charged jump leaves the ground with. Viewers get it as the attribute of
/// the same name.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct JumpStrength(pub f32);

const HEALTH: &str = "minecraft:health";
const MOVEMENT: &str = "minecraft:movement";
const JUMP: &str = "minecraft:horse.jump_strength";

/// Give the mob a jump strength and show it in its attributes.
pub fn set_jump_strength(entity: &mut EntityWorldMut<'_>, value: f32) {
    entity.insert(JumpStrength(value));
    let id = entity
        .get::<MobKind>()
        .and_then(|kind| kind.0.attributes.resolve(JUMP));
    if let Some(id) = id
        && let Some(mut attributes) = entity.get_mut::<ActorAttributes>()
        && let Ok(row) = attributes.get(&id)
    {
        let _ = attributes.update(
            &id,
            AttributeValue {
                current: value,
                ..row
            },
        );
    }
}

// ----- foals -----

/// The share of the range a foal may differ from its parents by, on top of
/// their own difference (each half on one side): of 448 young of BDS 1.26.71
/// none went further, and they spread as three rolls do.
const INHERITED_SPREAD: f32 = 0.3;

/// A foal's stat around the mean of its parents' `a` and `b`, spread by three
/// rolls over their difference and [`INHERITED_SPREAD`], and thrown back from
/// the ends of `range`.
pub fn blend([a, b]: [f32; 2], (low, high): (f32, f32), rng: &mut impl Rng) -> f32 {
    if high <= low {
        return low;
    }
    let (a, b) = (a.clamp(low, high), b.clamp(low, high));
    let spread = (a - b).abs() + INHERITED_SPREAD * (high - low);
    let rolls = (0..3).map(|_| rng.r#gen::<f32>()).sum::<f32>() / 3.0 - 0.5;
    let value = (a + b) / 2.0 + spread * rolls;
    let inside = if value > high {
        2.0 * high - value
    } else if value < low {
        2.0 * low - value
    } else {
        value
    };
    inside.clamp(low, high)
}

/// Mix `baby`'s own stats from its parents', by the `minecraft:offspring` of
/// the first, which asked: BDS 1.26.71 bears a mule by the horse's as often as
/// by the donkey's. A stat of its `parent_centric_attribute_blending` is
/// [`blend`]ed inside the baby's range (a mule's speed and jump have none but
/// their one value), any other is the mean of the parents' and the baby's own.
///
/// The mixed health is what the foal has, not the most it can have: that stays
/// its own draw, a whole number, so most foals are born hurt. (One that mixed
/// more than its most has that for its first tick on BDS; here it never does.)
/// How hurt the parents are does not count.
pub fn inherit(world: &mut World, parents: [Entity; 2], baby: Entity) {
    let Some(ranges) = world.get::<StatRanges>(baby).copied() else {
        return;
    };
    let Some(config) = world
        .get::<OffspringConfig>(parents[0])
        .filter(|config| config.blend_attributes)
        .cloned()
    else {
        return;
    };
    let mut mixed = |read: fn(&World, Entity) -> Option<f32>, range: Option<(f32, f32)>, name| {
        let [a, b] = parents.map(|parent| read(world, parent));
        let (a, b, own) = (a?, b?, read(world, baby)?);
        if config.parent_centric.iter().any(|stat| &**stat == name) {
            let rng = &mut world.resource_mut::<EntityRandom>().0;
            Some(blend([a, b], range.unwrap_or((own, own)), rng))
        } else {
            Some((a + b + own) / 3.0)
        }
    };
    let health = mixed(
        |world, mob| world.get::<Health>(mob).map(|health| health.max),
        ranges.health,
        HEALTH,
    );
    let movement = mixed(
        |world, mob| world.get::<MovementConfig>(mob).map(|speed| speed.value),
        ranges.movement,
        MOVEMENT,
    );
    let jump = mixed(
        |world, mob| world.get::<JumpStrength>(mob).map(|jump| jump.0),
        ranges.jump,
        JUMP,
    );
    let mut foal = world.entity_mut(baby);
    if let Some(value) = health
        && let Some(mut health) = foal.get_mut::<Health>()
    {
        health.current = value.min(health.max);
    }
    if let Some(value) = movement {
        foal.insert(MovementConfig { value });
    }
    if let Some(value) = jump {
        set_jump_strength(&mut foal, value);
    }
    derive_entity(world, baby);
}

// ----- the saved record -----

/// The most a record gives a stat that has no range: no mount's is higher.
const HIGHEST: f32 = 1.0;
/// The largest value BDS lets these attributes have.
const NO_MAXIMUM: f32 = f32::MAX;

fn attribute(name: &str, value: f32) -> tag::Compound {
    tag::Compound::builder()
        .with_string("Name", name)
        .with_float("Base", value)
        .with_float("Current", value)
        .with_float("Max", NO_MAXIMUM)
        .with_float("Min", 0.0)
        .with_float("DefaultMax", NO_MAXIMUM)
        .with_float("DefaultMin", 0.0)
        .build()
}

/// The `Attributes` entries of the speed and the jump of a `mob` that drew a
/// stat, also one it did not draw: a mule has them of its parents. Its health
/// is saved with every mob's.
pub fn save(world: &World, mob: Entity) -> Vec<tag::Compound> {
    if world.get::<StatRanges>(mob).is_none() {
        return Vec::new();
    }
    let speed = world
        .get::<MovementConfig>(mob)
        .map(|speed| attribute(MOVEMENT, speed.value));
    let jump = world
        .get::<JumpStrength>(mob)
        .map(|jump| attribute(JUMP, jump.0));
    speed.into_iter().chain(jump).collect()
}

/// Give `mob` the speed and jump of its record; its health is already
/// restored. A stat the mob draws itself is only taken inside the range it is
/// drawn from: a definition that changed wins over an old record. One it does
/// not draw may be its parents', but no more than [`HIGHEST`].
pub fn restore(world: &mut World, mob: Entity, fields: &HashMap<String, NBTTag>) {
    let (Some(ranges), Some(NBTTag::List(attributes))) = (
        world.get::<StatRanges>(mob).copied(),
        fields.get("Attributes"),
    ) else {
        return;
    };
    let base = |wanted: &str| {
        attributes.0.iter().find_map(|attribute| {
            let NBTTag::Compound(attribute) = attribute else {
                return None;
            };
            match (attribute.0.get("Name"), attribute.0.get("Base")) {
                (Some(NBTTag::String(name)), Some(NBTTag::Float(base))) if name.0 == wanted => {
                    Some(base.0).filter(|base| base.is_finite())
                }
                _ => None,
            }
        })
    };
    let mut entity = world.entity_mut(mob);
    if let Some((low, high)) = ranges.health
        && let Some(mut health) = entity.get_mut::<Health>()
    {
        // `max` and `min` also settle a NaN, which `clamp` would keep.
        health.max = health.max.max(low).min(high);
        health.current = health.current.max(0.0).min(health.max);
    }
    if let Some(speed) = base(MOVEMENT) {
        let (low, high) = ranges.movement.unwrap_or((0.0, HIGHEST));
        entity.insert(MovementConfig {
            value: speed.clamp(low, high),
        });
    }
    if entity.contains::<JumpStrength>()
        && let Some(jump) = base(JUMP)
    {
        let (low, high) = ranges.jump.unwrap_or((0.0, HIGHEST));
        set_jump_strength(&mut entity, jump.clamp(low, high));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn a_foal_stays_in_range_and_near_its_parents() {
        let mut rng = StdRng::seed_from_u64(7);
        let range = (0.1125, 0.3375);
        let mut fastest = 0.0f32;
        for _ in 0..20_000 {
            let foal = blend([0.33, 0.33], range, &mut rng);
            assert!((range.0..=range.1).contains(&foal), "{foal}");
            // 0.33 less half the spread of equal parents.
            assert!(foal >= 0.33 - 0.15 * (range.1 - range.0) - 1.0e-6, "{foal}");
            fastest = fastest.max(foal);
        }
        assert!(fastest > 0.33, "a foal can be faster than both parents");
    }

    #[test]
    fn a_stat_with_one_value_is_that_value() {
        let mut rng = StdRng::seed_from_u64(1);
        assert_eq!(blend([3.0, 9.0], (5.0, 5.0), &mut rng), 5.0);
    }
}
