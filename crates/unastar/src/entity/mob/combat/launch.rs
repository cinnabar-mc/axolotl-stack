//! How far a player's hit sends a mob the player's own
//! `minecraft:apply_knockback_rules` name: the sulfur cube that holds a block.
//!
//! The vanilla player has one preset per kind of block, all of one shape: the
//! knockback goes from the point of impact through the middle of the mob
//! (`hit_direction`), grows with the damage (`scale_with_damage`) and takes
//! sprinting and Knockback in (`multiply_reduced`). The published
//! descriptions give no formulas; the ones here are provisional: the root of
//! the damage ("the inverse square"), half of the extra knockback, and a lift
//! that doubles from right below and vanishes from right above.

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
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::life::looked_at::view_vector;
use crate::registry::collision::Aabb;

const PLAYER: &str = "minecraft:player";
/// The share of the extra knockback that multiplies the preset's.
const EXTRA_REDUCTION: f64 = 0.5;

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

/// Where a look from `eye` along `view` meets `aabb`, or the nearest point of
/// it for a look that misses.
fn impact(eye: DVec3, view: DVec3, aabb: &Aabb) -> DVec3 {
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
    if enters <= leaves {
        eye + view * enters
    } else {
        eye.clamp(aabb.min, aabb.max)
    }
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
    let from = impact(eye, view, aabb);
    let up = ((aabb.min + aabb.max) / 2.0 - from).normalize_or_zero().y;
    let extra = strike
        .weapon
        .extra_knockback
        .map_or(0.0, |extra| extra.horizontal);
    let grown = f64::from(strike.damage.max(0.0)).sqrt() * (1.0 + extra * EXTRA_REDUCTION);
    let power = KnockbackPower {
        horizontal: preset.power.horizontal * grown,
        vertical: preset.power.vertical * grown * (1.0 + up),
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
        assert_eq!(impact(eye, DVec3::X, &aabb), DVec3::new(2.5, 0.5, 0.2));
        assert_eq!(impact(eye, DVec3::NEG_X, &aabb), DVec3::new(2.5, 0.5, 0.2));
        let above = DVec3::new(3.0, 4.0, 0.0);
        let down = impact(above, DVec3::NEG_Y, &aabb);
        assert_eq!(down, DVec3::new(3.0, 1.0, 0.0));
    }
}
