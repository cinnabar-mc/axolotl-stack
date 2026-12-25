//! The `ball` presets of `minecraft:pushable_by_entity`: who walks into the
//! mob kicks it along (run by `mob::ai::ball`; the component kind is in
//! [`super::body`]).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::{self, PushMode};
use unastar_rules::filter::Filter;

use super::common::{FilterError, filter};
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// One `ball` preset.
#[derive(Debug, Clone, PartialEq)]
pub struct BallPreset {
    /// Asked with `other` = the pusher; `None` takes every one.
    pub filter: Option<Filter>,
    /// The distances between the two centres, and from the mob's centre to
    /// the pusher's box, along the ground, in which it is kicked.
    pub min_distance: f64,
    pub max_distance: f64,
    /// Only while their boxes overlap.
    pub overlap: bool,
    /// The kick: this share of the pusher's speed, between `slowest` and
    /// `fastest`, times `scale`.
    pub speed_scale: f64,
    pub slowest: f64,
    pub fastest: f64,
    pub scale: f64,
    /// The kick upwards, as a share of the kick, while the mob is on the
    /// ground.
    pub lift: f64,
    pub sound: Option<KickSound>,
}

/// A kick that changes the mob's speed by at least `threshold` is heard, once
/// in `cooldown` ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KickSound {
    pub threshold: f64,
    pub cooldown: u64,
}

/// The `ball` presets of a mob, the first that fits decides; never empty.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BallPresets(pub Arc<[BallPreset]>);

/// The `ball` presets of `b`, if it has any.
pub(super) fn presets(b: &body::PushableByEntity) -> Result<Option<BallPresets>, FilterError> {
    let presets = b
        .presets
        .iter()
        .filter(|preset| preset.push_mode == PushMode::Ball)
        .map(|preset| {
            Ok(BallPreset {
                filter: preset.filters.as_ref().map(filter).transpose()?,
                min_distance: f64::from(preset.min_distance),
                max_distance: f64::from(preset.max_distance),
                overlap: preset.require_collision_overlap,
                speed_scale: f64::from(preset.kick_speed_scale),
                slowest: f64::from(preset.min_kick_speed),
                fastest: f64::from(preset.max_kick_speed.max(preset.min_kick_speed)),
                scale: f64::from(preset.push_scale_self),
                lift: f64::from(preset.vertical_kick_multiplier),
                sound: preset.play_sound.then(|| KickSound {
                    threshold: f64::from(preset.play_sound_impulse_threshold),
                    cooldown: (preset.play_sound_cooldown_in_seconds.max(0.0) * TICKS_PER_SECOND)
                        as u64,
                }),
            })
        })
        .collect::<Result<Vec<_>, FilterError>>()?;
    Ok((!presets.is_empty()).then(|| BallPresets(presets.into())))
}
