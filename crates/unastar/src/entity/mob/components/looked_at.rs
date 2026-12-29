//! `minecraft:looked_at` (run by `mob::life::looked_at`): the enderman's
//! stare, and the creaking that stands still while someone looks at it.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::body::{
    self, LineOfSightObstruction, LookAtAnchor, LookedAtEvent, LookedAtSetTarget, ValueOrRange,
};
use unastar_rules::filter::Filter;

use super::common::{FilterError, SelfEvent, filter, insert};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::constants::{
    LOOKED_AT_POINT_RATIO, MOB_EYE_HEIGHT_RATIO, TICKS_PER_SECOND,
};

/// `minecraft:looked_at`: players looking at the mob for long enough
/// become its target.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct LookedAtConfig {
    /// Blocks between the looking player's eyes and the mob's eyes.
    pub search_radius: f64,
    /// The cone's `1 - cos` at one block, `1 - cos(field_of_view / 2)`
    /// (`mob::life::looked_at::in_view`).
    pub cone_slack: f64,
    /// The cone narrows with the distance (`scale_fov_by_distance`).
    pub narrows: bool,
    /// Any player who looks counts, not only the nearest. Measured of the creaking, which
    /// reports each look with an event; not of the enderman, which reports none.
    pub any_player: bool,
    /// Where on the mob a look may land; one of them seen is enough.
    pub points: Arc<[LookPoint]>,
    /// Which players count (`other` is the player).
    pub filter: Option<Filter>,
    /// Ticks a player must look without a break.
    pub min_ticks: u32,
    pub set_target: LookedAtSetTarget,
    /// Fired on the mob when a player is found looking at it, and when none is.
    pub on_looked_at: Option<SelfEvent>,
    pub on_not_looked_at: Option<SelfEvent>,
    /// Ticks without a scan after a player was found: the bounds of a draw.
    pub rest_ticks: (u32, u32),
}

/// A point on the mob: a share of its height above its feet, and blocks more.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LookPoint {
    pub ratio: f64,
    pub lift: f64,
}

impl LookPoint {
    /// Where it is on a mob `height` tall standing at `feet`.
    pub fn at(&self, feet: DVec3, height: f64) -> DVec3 {
        feet + DVec3::Y * (height * self.ratio + self.lift)
    }
}

/// A `minecraft:looked_at` body the runtime cannot honour.
#[derive(Debug, Error)]
pub enum LookedAtError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("looked_at: {0} is not implemented")]
    Unsupported(&'static str),
}

impl ComponentError for LookedAtError {}

/// Register the looked-at component kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::LookedAt| {
        let unsupported = |what| Err(LookedAtError::Unsupported(what));
        if !b.find_players_only {
            return unsupported("looking for mobs (find_players_only false)");
        }
        if b.line_of_sight_obstruction_type == LineOfSightObstruction::Outline {
            return unsupported("line_of_sight_obstruction_type outline");
        }
        let points = b.look_at_locations.as_ref().map_or_else(
            || {
                // The enderman's, measured.
                vec![LookPoint {
                    ratio: LOOKED_AT_POINT_RATIO,
                    lift: 0.0,
                }]
            },
            |locations| {
                let point = |location: &body::LookAtLocation| LookPoint {
                    ratio: match location.location {
                        LookAtAnchor::Head => MOB_EYE_HEIGHT_RATIO,
                        LookAtAnchor::Body => 0.5,
                        LookAtAnchor::Feet => 0.0,
                    },
                    lift: f64::from(location.vertical_offset),
                };
                locations.iter().map(point).collect()
            },
        );
        let ticks = |seconds: f32| (seconds.max(0.0) * TICKS_PER_SECOND).round() as u32;
        let rest_ticks = match &b.looked_at_cooldown {
            None => (0, 0),
            Some(ValueOrRange::Value(seconds)) => (ticks(*seconds), ticks(*seconds)),
            Some(ValueOrRange::Range(range)) => (ticks(range.range_min), ticks(range.range_max)),
        };
        Ok(LookedAtConfig {
            narrows: b.scale_fov_by_distance,
            any_player: b.looked_at_event.is_some(),
            points: points.into(),
            on_looked_at: b.looked_at_event.as_ref().map(event).transpose()?,
            on_not_looked_at: b.not_looked_at_event.as_ref().map(event).transpose()?,
            rest_ticks,
            search_radius: f64::from(b.search_radius),
            cone_slack: 1.0 - (f64::from(b.field_of_view) / 2.0).to_radians().cos(),
            filter: b.filters.as_ref().map(filter).transpose()?,
            min_ticks: (b.min_looked_at_duration.max(0.0) * 20.0).round() as u32,
            set_target: b.set_target,
        })
    })
}

/// An event the mob fires on itself. The creaking names its target in a
/// `filter` field.
fn event(b: &LookedAtEvent) -> Result<SelfEvent, LookedAtError> {
    let on_self = [&b.target, &b.filter]
        .into_iter()
        .flatten()
        .all(|target| target == "self");
    if !on_self || b.filters.is_some() {
        return Err(LookedAtError::Unsupported(
            "an event with filters or another target",
        ));
    }
    Ok(SelfEvent(Arc::from(b.event.as_str())))
}
