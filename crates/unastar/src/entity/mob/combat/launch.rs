//! How far a player's hit sends a mob the player's own
//! `minecraft:apply_knockback_rules` name: the sulfur cube that holds a block.
//!
//! The vanilla player has one preset per kind of block, all of one shape: the
//! knockback goes from the point of impact through the mob (`hit_direction`),
//! grows with the root of the damage (`scale_with_damage`) and takes sprinting
//! and Knockback in (`multiply_reduced`).
//!
//! Measured on BDS 1.26.71 (`docs/research/animals-bds-1.26.71.md`): the powers
//! of all twelve presets and the root, by a fist and an iron sword, and what
//! the aim does, by 28 looks: a mob hit low goes up steeply, one hit high goes
//! flat ([`STEEPNESS`]). The law behind that table is not known. Provisional:
//! half of the extra knockback of sprinting and Knockback.

use std::sync::LazyLock;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ExtraKnockbackApproach, KnockbackMode};
use unastar_data::actor_components::{ActorComponent, decode};
use unastar_rules::filter::Filter;

use super::enchant::Strike;
use crate::entity::components::Rotation;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::components::common::{FilterError, filter};
use crate::entity::mob::constants::{KNOCKBACK_HORIZONTAL, KNOCKBACK_VERTICAL_SCALE};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::life::looked_at::view_vector;
use crate::registry::collision::Aabb;

const PLAYER: &str = "minecraft:player";
/// The share of the extra knockback that multiplies the preset's.
const EXTRA_REDUCTION: f64 = 0.5;

/// How steeply a mob goes up (its speed up over its speed along the ground,
/// both in the preset's powers) by how high over its foot the look that hit its
/// side passes its middle. BDS 1.26.71, from 1, 2, 3 and 4 blocks off.
const STEEPNESS: [(f64, f64); 8] = [
    (-0.08, 3.6),
    (0.044, 2.83),
    (0.134, 2.45),
    (0.275, 1.845),
    (0.4, 1.47),
    (0.606, 0.989),
    (0.645, 0.879),
    (0.765, 0.683),
];
/// ... of one that is hit from above, and by a look that misses it.
const STEEPNESS_FROM_ABOVE: f64 = 0.143;
const STEEPNESS_BESIDE: f64 = 0.4;
/// The most speed up, in vertical powers; the most along the ground is one
/// horizontal power.
const MOST_UP: f64 = 1.2;
/// The point a mob goes away from lies this far before its middle, and as far
/// to the side as the look met it.
const FROM_BEFORE: f64 = 0.92;

/// Why the player's rules cannot be used.
#[derive(Debug, Error)]
enum LaunchError {
    #[error("no player definition with knockback rules")]
    NoRules,
    #[error("{0}")]
    Body(String),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("a preset without a filter, or of another shape than the vanilla ones")]
    Shape,
}

/// One preset: whom it is for, and its power.
struct Preset {
    /// Asked by the player about the mob.
    filter: Filter,
    power: KnockbackPower,
}

fn vanilla() -> Result<Vec<Preset>, LaunchError> {
    let json = unastar_data::actor_definitions::get(PLAYER)
        .and_then(|player| {
            player
                .components
                .get(ActorComponent::ApplyKnockbackRules.name())
        })
        .ok_or(LaunchError::NoRules)?;
    let rules: body::ApplyKnockbackRules = decode(json).map_err(LaunchError::Body)?;
    rules
        .presets
        .iter()
        .map(|preset| {
            let vanilla = preset.knockback_mode == KnockbackMode::HitDirection
                && preset.extra_knockback_approach == ExtraKnockbackApproach::MultiplyReduced
                && preset.scale_with_damage
                && !preset.check_if_target_is_immersed_in_water;
            let json = preset.filter.as_ref().filter(|_| vanilla);
            Ok(Preset {
                filter: filter(json.ok_or(LaunchError::Shape)?)?,
                power: KnockbackPower {
                    horizontal: f64::from(preset.horizontal_power),
                    vertical: f64::from(preset.vertical_power),
                    vertical_cap: f64::from(preset.vertical_velocity_cap),
                    retain: f64::from(preset.slowdown_scale),
                },
            })
        })
        .collect()
}

static PRESETS: LazyLock<Vec<Preset>> = LazyLock::new(|| {
    vanilla().unwrap_or_else(|error| {
        tracing::error!(%error, "the player's knockback rules are not used");
        Vec::new()
    })
});

/// [`STEEPNESS`] at `height`, between its rows on a straight line.
fn steepness(height: f64) -> f64 {
    let after = STEEPNESS.partition_point(|(at, _)| *at < height);
    let (Some((low, from)), Some((high, to))) = (
        after.checked_sub(1).map(|before| STEEPNESS[before]),
        STEEPNESS.get(after).copied(),
    ) else {
        return STEEPNESS[after.min(STEEPNESS.len() - 1)].1;
    };
    from + (to - from) * (height - low) / (high - low)
}

/// Where a look from `eye` along `view` meets `aabb`, if it does.
fn impact(eye: DVec3, view: DVec3, aabb: &Aabb) -> Option<DVec3> {
    let (mut enters, mut leaves) = (0.0f64, f64::INFINITY);
    for axis in 0..3 {
        let (near, far) = (aabb.min[axis] - eye[axis], aabb.max[axis] - eye[axis]);
        if view[axis].abs() > 1.0e-9 {
            let (a, b) = (near / view[axis], far / view[axis]);
            enters = enters.max(a.min(b));
            leaves = leaves.min(a.max(b));
        } else if near > 0.0 || far < 0.0 {
            leaves = f64::NEG_INFINITY;
        }
    }
    (enters <= leaves).then(|| eye + view * enters)
}

/// How a look from `eye` along `view` sends off the mob in `aabb`: the point it
/// goes away from, and its speed along the ground and up, in powers.
fn aimed(eye: DVec3, view: DVec3, aabb: &Aabb) -> (DVec3, f64, f64) {
    let foot = aabb.feet();
    let toward = (foot - eye).with_y(0.0);
    let straight = toward.normalize_or_zero();
    let hit = impact(eye, view, aabb);
    let steep = match hit {
        None => STEEPNESS_BESIDE,
        Some(hit) if hit.y >= aabb.max.y - 1.0e-6 => STEEPNESS_FROM_ABOVE,
        Some(_) => {
            let level = view.with_y(0.0).length().max(1.0e-6);
            steepness(eye.y + view.y / level * toward.length() - foot.y)
        }
    };
    let aside = hit.map_or(DVec3::ZERO, |hit| {
        let off = (hit - foot).with_y(0.0);
        off - straight * off.dot(straight)
    });
    let from = foot - straight * FROM_BEFORE + aside;
    (from, (MOST_UP / steep).min(1.0), steep.min(MOST_UP))
}

/// The knockback of `player`'s `strike` on `target`, whose box is `aabb`, and
/// the point it goes away from; `None` when no preset is for the target.
pub(super) fn launch(
    world: &World,
    player: Entity,
    eye: DVec3,
    target: Entity,
    aabb: &Aabb,
    strike: &Strike,
) -> Option<(DVec3, KnockbackPower)> {
    let facts = MobFacts {
        world,
        entity: player,
        other: Some(target),
    };
    let preset = PRESETS
        .iter()
        .find(|preset| preset.filter.evaluate(&facts))?;
    let view = world.get::<Rotation>(player).map_or(DVec3::X, view_vector);
    let (from, along, up) = aimed(eye, view, aabb);
    let extra = strike
        .weapon
        .extra_knockback
        .map_or(0.0, |extra| extra.horizontal);
    let grown = f64::from(strike.damage.max(0.0)).sqrt() * (1.0 + extra * EXTRA_REDUCTION);
    let power = KnockbackPower {
        horizontal: preset.power.horizontal * grown * along / KNOCKBACK_HORIZONTAL,
        vertical: preset.power.vertical * grown * up / KNOCKBACK_VERTICAL_SCALE,
        ..preset.power
    };
    Some((from, power))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_block_has_a_preset() {
        assert_eq!(vanilla().map(|presets| presets.len()).ok(), Some(12));
    }

    #[test]
    fn a_look_meets_the_near_side_of_a_box() {
        let aabb = Aabb::from_feet(DVec3::new(3.0, 0.0, 0.0), 1.0, 1.0);
        let eye = DVec3::new(0.0, 0.5, 0.2);
        let side = DVec3::new(2.5, 0.5, 0.2);
        assert_eq!(impact(eye, DVec3::X, &aabb), Some(side));
        assert_eq!(impact(eye, DVec3::NEG_X, &aabb), None);
        let above = DVec3::new(3.0, 4.0, 0.0);
        let down = impact(above, DVec3::NEG_Y, &aabb);
        assert_eq!(down, Some(DVec3::new(3.0, 1.0, 0.0)));
    }

    /// BDS 1.26.71 (`docs/research/animals-bds-1.26.71/aims.js`): a player looks
    /// at a height of the cube's near side from some blocks off, or at its top
    /// from a block up; the speeds along the ground and up, in powers.
    #[test]
    fn the_aim_sends_a_cube_as_on_bds() {
        let cube = Aabb::from_feet(DVec3::ZERO, 0.98, 0.98);
        for (off, stands, x, y, along, up) in [
            (2.0, 0.0, -0.48, 0.0, 0.3333, 1.2),
            (2.0, 0.0, -0.48, 0.3, 0.3333, 1.2),
            (2.0, 0.0, -0.48, 0.49, 0.4892, 1.2),
            (2.0, 0.0, -0.48, 0.7, 0.8116, 1.2),
            (2.0, 0.0, -0.48, 0.85, 1.0, 0.9893),
            (2.0, 0.0, -0.48, 0.97, 1.0, 0.6832),
            (1.0, 0.0, -0.48, 0.49, 0.3333, 1.2),
            (1.0, 0.0, -0.48, 0.8, 0.4243, 1.2),
            (3.0, 0.0, -0.48, 0.1, 0.3333, 1.2),
            (3.0, 0.0, -0.48, 0.49, 0.6502, 1.2),
            (3.0, 0.0, -0.48, 0.8, 1.0, 0.879),
            // From behind, the first recording: at its foot.
            (2.0, 0.0, 0.0, 0.0, 0.3862, 1.2),
            (2.0, 2.0, -0.2, 0.98, 1.0, 0.1427),
            (2.0, 2.0, 0.3, 0.98, 1.0, 0.1427),
            (2.0, 0.0, 0.0, 1.8, 1.0, 0.4),
        ] {
            let eye = DVec3::new(-off, stands + 1.62, 0.0);
            let view = (DVec3::new(x, y, 0.0) - eye).normalize();
            let (from, a, u) = aimed(eye, view, &cube);
            assert!(
                (a - along).abs() < 0.03 && (u - up).abs() < 0.03,
                "{off} off, at {x} {y}: {a} {u}, BDS {along} {up}"
            );
            assert!(from.x < 0.0 && from.z == 0.0, "{from}");
        }
    }

    /// Aimed at its left or right half, it goes off to the other side (BDS: by
    /// 0.44 of its way for 0.4 blocks, 0.21 for 0.2).
    #[test]
    fn a_cube_hit_on_one_side_leaves_to_the_other() {
        let cube = Aabb::from_feet(DVec3::ZERO, 0.98, 0.98);
        let eye = DVec3::new(-2.0, 1.62, 0.0);
        for (by, leans) in [(0.4, 0.44), (0.2, 0.214), (-0.4, -0.44)] {
            let view = (DVec3::new(-0.48, 0.49, by) - eye).normalize();
            let (from, ..) = aimed(eye, view, &cube);
            let lean = from.z / -from.x;
            assert!((lean - leans).abs() < 0.03, "{by}: {lean}, BDS {leans}");
        }
    }
}
