//! The flying mobs' components: `minecraft:navigation.float` (the float
//! control, run by `mob::ai::fly`) and `minecraft:behavior.float_wander`,
//! the goal that picks the points it flies to; `minecraft:navigation.hover`
//! and `minecraft:navigation.fly` with their move controls,
//! `minecraft:flying_speed` and the goals `minecraft:behavior.random_hover`
//! and `minecraft:behavior.random_fly` (`mob::ai::flight`).

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::common::{insert, insert_infallible};
use super::hostile::controls;
use super::movement::{BasicMovementConfig, WalkNavigationConfig};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Why a flying component cannot be compiled.
#[derive(Debug, Error)]
pub enum FlightError {
    #[error("behavior.float_wander float_duration {min}..{max} is not an ordered range of seconds")]
    Duration { min: f32, max: f32 },
    /// The published schema requires at least 1 block.
    #[error("behavior.float_wander {field} {value} is below 1")]
    Distance { field: &'static str, value: i32 },
    /// A field whose behaviour no measured flyer shows.
    #[error("behavior.float_wander {0} is not implemented")]
    Unmeasured(&'static str),
}

impl ComponentError for FlightError {}

/// `minecraft:navigation.float`: the mob flies straight at the point its
/// goal wants, with no path search, and floats without gravity (BDS
/// 1.26.51's bat accelerated along the exact line from its feet to its
/// wander point, walls and floors included, and never fell). The other
/// path permissions have nothing to restrict, as no path is searched.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloatNavigation {
    /// `can_walk`: the `CANWALK` actor flag (the bat's summon carries it,
    /// from the field's default).
    pub can_walk: bool,
}

/// `minecraft:behavior.float_wander`: fly to random points around the mob.
///
/// Each wander lasts a duration drawn from `float_duration`; on each of its
/// ticks without a point the goal draws one within `±xz_dist`
/// horizontally and `y_offset ± y_dist` vertically of the feet, and keeps
/// none (an idle tick) when the point's block is solid. When the duration
/// runs out a new wander begins at once.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FloatWanderGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub xz_dist: f64,
    pub y_dist: f64,
    pub y_offset: f64,
    /// Ticks in `float_duration`, the bounds of the uniform draw.
    pub duration_ticks: (f32, f32),
    /// `must_reach`: a point the mob's box cannot fly straight to is not
    /// kept.
    pub must_reach: bool,
    /// `navigate_around_surface`: how far, on x and z and on y, a point may be
    /// from a solid block.
    pub near_surface: Option<(i32, i32)>,
    /// `additional_collision_buffer`: blocks of room around the mob's box at
    /// the point.
    pub buffer: Option<f64>,
    /// `use_home_position_restriction`: no point out of `minecraft:home`.
    pub keeps_home: bool,
}

/// Blocks of room `additional_collision_buffer` asks for. Provisional: Java
/// Edition's happy ghast.
const COLLISION_BUFFER: f64 = 1.0;

impl FloatWanderGoal {
    /// A wander's length in whole ticks for a uniform draw `unit` in
    /// `0..1`: the drawn tick count cut to whole ticks, plus the tick the
    /// wander begins on (BDS 1.26.51's bats wandered 3 to 7 ticks, about
    /// equally often, for `[0.1, 0.35]` seconds).
    pub fn duration(&self, unit: f32) -> u32 {
        let (min, max) = self.duration_ticks;
        (min + unit * (max - min)).max(0.0) as u32 + 1
    }
}

fn compile_float_wander(b: body::BehaviorFloatWander) -> Result<FloatWanderGoal, FlightError> {
    let (min, max) = (b.float_duration.min, b.float_duration.max);
    if !(min >= 0.0 && max >= min) {
        return Err(FlightError::Duration { min, max });
    }
    // The bat's values are the measured ones; how the happy ghast's change
    // the choice of points is provisional (`mob::ai::fly`), and what no vanilla
    // mob authors is refused.
    for (unmeasured, field) in [
        (
            b.allow_navigating_through_liquids,
            "allow_navigating_through_liquids",
        ),
        (!b.random_reselect, "random_reselect false"),
    ] {
        if unmeasured {
            return Err(FlightError::Unmeasured(field));
        }
    }
    for (value, field) in [(b.xz_dist, "xz_dist"), (b.y_dist, "y_dist")] {
        if value < 1 {
            return Err(FlightError::Distance { field, value });
        }
    }
    let native = if b.float_wander_has_move_control {
        GoalControls::MOVE
    } else {
        GoalControls::NONE
    };
    Ok(FloatWanderGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, native),
        xz_dist: f64::from(b.xz_dist),
        y_dist: f64::from(b.y_dist),
        y_offset: f64::from(b.y_offset),
        duration_ticks: (min * TICKS_PER_SECOND, max * TICKS_PER_SECOND),
        must_reach: b.must_reach,
        near_surface: b
            .navigate_around_surface
            .then(|| (surface(b.surface_xz_dist), surface(b.surface_y_dist))),
        buffer: b.additional_collision_buffer.then_some(COLLISION_BUFFER),
        keeps_home: b.use_home_position_restriction,
    })
}

/// `minecraft:navigation.hover` or `minecraft:navigation.fly`: the mob paths
/// through the air. What its paths avoid is in the [`WalkNavigationConfig`]
/// next to it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AirNavigation {
    /// It stays up when it has nowhere to go (the bee, the allay).
    Hover,
    /// It comes down when it has nowhere to go (the parrot).
    Fly,
}

/// `minecraft:flying_speed`: how hard the air pushes the mob per unit of its
/// movement speed; the published default is the push every other mob in the
/// air gets (`constants::MOB_AIR_ACCELERATION`).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FlyingSpeed(pub f32);

/// `minecraft:behavior.random_hover`: fly to random places close above the
/// ground.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RandomHoverGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// 1-in-N chance per tick to start.
    pub interval: i32,
    pub xz_dist: i32,
    pub y_dist: i32,
    /// Added to the height drawn within `y_dist`, in blocks.
    pub y_offset: i32,
    /// Blocks of air the mob keeps under it: the lowest and highest draw.
    pub hover_height: (i32, i32),
}

/// `minecraft:behavior.random_fly`: fly to random places to land on.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RandomFlyGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    pub xz_dist: i32,
    pub y_dist: i32,
    pub y_offset: i32,
    /// Logs and leaves are places to land on too.
    pub can_land_on_trees: bool,
}

/// The farthest a random flight looks for a place, whatever a pack authors:
/// as far as a path reaches.
const MAX_FLIGHT_DIST: i32 = 16;

/// How far a surface is looked for.
fn surface(blocks: i32) -> i32 {
    blocks.clamp(0, MAX_FLIGHT_DIST)
}

/// A published distance ("must be at least 1"), within what a path reaches.
fn flight_dist(blocks: i32) -> i32 {
    blocks.clamp(1, MAX_FLIGHT_DIST)
}

/// The two navigations through the air: the same fields as the walkers',
/// but the mob does not walk (BDS 1.26.51's bee and allay summons lack
/// `CANWALK` although the field's published default is true).
fn air(
    navigation: &body::NavigationWalk,
    kind: AirNavigation,
) -> (AirNavigation, WalkNavigationConfig) {
    let paths = WalkNavigationConfig {
        can_walk: false,
        ..WalkNavigationConfig::from(navigation)
    };
    (kind, paths)
}

fn register_air_navigation(builder: &mut ComponentKindsBuilder) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::NavigationHover| Ok(air(&b.0, AirNavigation::Hover)),
        |navigation: &(AirNavigation, WalkNavigationConfig), entity| {
            entity.insert(*navigation);
        },
        |entity| {
            entity.remove::<(AirNavigation, WalkNavigationConfig)>();
        },
    )?;
    builder.register(
        |b: body::NavigationFly| Ok(air(&b.0, AirNavigation::Fly)),
        |navigation: &(AirNavigation, WalkNavigationConfig), entity| {
            entity.insert(*navigation);
        },
        |entity| {
            entity.remove::<(AirNavigation, WalkNavigationConfig)>();
        },
    )
}

/// Register the flying component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    register_air_navigation(builder)?;
    insert_infallible(builder, |b: body::MovementHover| BasicMovementConfig {
        max_turn: b.max_turn,
    })?;
    // The form's `start_speed` and `speed_when_turning` are not used: how a
    // flying mob speeds up is not measured, and it flies as a hovering one.
    insert_infallible(builder, |b: body::MovementFly| BasicMovementConfig {
        max_turn: b.max_turn,
    })?;
    insert_infallible(builder, |b: body::FlyingSpeed| {
        FlyingSpeed(b.value.max(0.0))
    })?;
    insert_infallible(builder, |b: body::BehaviorRandomHover| {
        let (low, high) = (b.hover_height.min, b.hover_height.max);
        let low = low.clamp(0, MAX_FLIGHT_DIST);
        RandomHoverGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE),
            speed_multiplier: b.speed_multiplier,
            interval: b.interval.max(1),
            xz_dist: flight_dist(b.xz_dist),
            y_dist: flight_dist(b.y_dist),
            y_offset: b.y_offset.round() as i32,
            hover_height: (low, high.clamp(low, MAX_FLIGHT_DIST)),
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorRandomFly| RandomFlyGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        speed_multiplier: b.speed_multiplier,
        xz_dist: flight_dist(b.xz_dist),
        y_dist: flight_dist(b.y_dist),
        y_offset: b.y_offset.unwrap_or(0.0).round() as i32,
        can_land_on_trees: b.can_land_on_trees,
    })?;
    insert_infallible(builder, |b: body::NavigationFloat| FloatNavigation {
        can_walk: b.0.can_walk,
    })?;
    insert(builder, compile_float_wander)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(body: serde_json::Value) -> Result<FloatWanderGoal, FlightError> {
        compile_float_wander(
            unastar_data::actor_components::decode(&body).expect("float_wander body decodes"),
        )
    }

    #[test]
    fn float_wander_rejects_distances_below_one_and_unmeasured_options() {
        let bat = serde_json::json!({"float_duration": [0.1, 0.35], "random_reselect": true});
        assert!(compile(bat.clone()).is_ok());
        let mut flat = bat.clone();
        flat["y_dist"] = 0.into();
        assert!(matches!(
            compile(flat),
            Err(FlightError::Distance {
                field: "y_dist",
                value: 0
            })
        ));
        let mut diver = bat;
        diver["allow_navigating_through_liquids"] = true.into();
        assert!(matches!(
            compile(diver),
            Err(FlightError::Unmeasured("allow_navigating_through_liquids"))
        ));
    }

    /// The happy ghast's options; the bat authors none of them.
    #[test]
    fn a_happy_ghast_keeps_near_surfaces_and_out_of_tight_places() {
        let mut body = serde_json::json!({"float_duration": [2.0, 7.0], "random_reselect": true});
        let bat = compile(body.clone()).unwrap();
        assert_eq!((bat.near_surface, bat.buffer), (None, None));
        body["navigate_around_surface"] = true.into();
        body["additional_collision_buffer"] = true.into();
        body["surface_xz_dist"] = 8.into();
        body["surface_y_dist"] = 1_000_000.into();
        let ghast = compile(body).unwrap();
        assert_eq!(ghast.near_surface, Some((8, MAX_FLIGHT_DIST)));
        assert_eq!(ghast.buffer, Some(COLLISION_BUFFER));
    }
}
