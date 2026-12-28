//! The breeze's components: `minecraft:behavior.fire_at_target`,
//! `minecraft:behavior.jump_around_target`,
//! `minecraft:behavior.move_around_target` (run by `mob::ai::breeze`) and
//! `minecraft:reflect_projectiles` (`entity::projectile::reflect`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use thiserror::Error;
use unastar_data::actor_components::FilterJson;
use unastar_data::actor_components::body::{self, FloatRange, MolangValue, Vec3};
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::filter::{BuiltinTest, Filter};
use unastar_rules::molang::Expr;

use super::common::{FilterError, MolangError, filter_with, insert, molang};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// The largest distances, times, speeds and counts these goals work with: the
/// packs stay far below, and every search stays bounded.
const MAX_DISTANCE: f32 = 64.0;
const MAX_SECONDS: f32 = 3600.0;
const MAX_JUMP_SPEED: f32 = 8.0;
const MAX_BLOCKS: i32 = 32;
const MAX_ANGLES: usize = 16;

/// Why a breeze component cannot be compiled.
#[derive(Debug, Error)]
pub enum BreezeError {
    #[error("{field} {value} is outside 0..={max}")]
    Range {
        field: &'static str,
        value: f32,
        max: f32,
    },
    #[error("{0} jump angles: 1 to {MAX_ANGLES} are supported")]
    Angles(usize),
    #[error("fire_at_target anchor {0} is not implemented")]
    Anchor(i32),
    #[error("jump_around_target check_collision is not implemented")]
    Collision,
    #[error("{0:?} is not an actor")]
    Actor(String),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Molang(#[from] MolangError),
}

impl ComponentError for BreezeError {}

/// Where on an actor a shot starts or aims.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotPoint {
    /// Share of the actor's height above its feet.
    pub ratio: f64,
    /// More: along y in heights of the actor, across in blocks.
    pub offset: DVec3,
}

/// `minecraft:behavior.fire_at_target`: stand, take aim, shoot, recover.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FireAtTargetGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Distances to the target it shoots from.
    pub range: (f64, f64),
    pub aim_ticks: u32,
    pub recover_ticks: u32,
    pub cooldown_ticks: u32,
    pub filter: Filter,
    pub projectile: Arc<str>,
    pub from: ShotPoint,
    pub at: ShotPoint,
    /// Half the cone, degrees, the target must be in when it shoots.
    pub half_fov: f32,
    pub max_head_turn: f32,
}

/// `minecraft:behavior.jump_around_target`: long jumps to a spot behind the
/// target.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct JumpAroundTargetGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub filter: Filter,
    /// Degrees, tried in random order.
    pub angles: Arc<[f64]>,
    pub max_speed: f64,
    /// Distances to the target it jumps from, and lands at.
    pub from_distance: (f64, f64),
    pub landing_distance: (f64, f64),
    /// The spots are spread this many degrees around the line behind the
    /// target.
    pub spread: f64,
    pub prepare_ticks: u32,
    pub cooldown_ticks: u32,
    /// Instead, when it was hurt within `hurt_ticks`.
    pub hurt_cooldown_ticks: u32,
    pub hurt_ticks: u64,
    /// Blocks of air it needs above its head.
    pub headroom: i32,
    /// Blocks up and down it looks for ground at a spot.
    pub ground_reach: i32,
    /// Something in the sight line to the target this high or higher keeps it
    /// from jumping.
    pub obstacle_height: i32,
}

/// `minecraft:behavior.move_around_target`: walk to a spot around the target when it is
/// too near, or cannot be jumped at.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MoveAroundTargetGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub filter: Filter,
    pub distance: (f64, f64),
    pub spread: f64,
    pub speed_multiplier: f32,
    /// It backs away only from a target less than this higher or lower.
    pub height_difference: f64,
    /// The box it looks for a way out in.
    pub reach_xz: i32,
    pub reach_y: i32,
}

/// `minecraft:reflect_projectiles`: these projectiles bounce off the mob.
#[derive(Component, Debug, Clone)]
pub struct ReflectConfig {
    pub projectiles: Arc<[ActorType]>,
    pub azimuth: Option<Arc<Expr>>,
    pub elevation: Option<Arc<Expr>>,
    /// `None` keeps the speed.
    pub scale: Option<Arc<Expr>>,
    pub sound: Arc<str>,
}

fn bounded(field: &'static str, value: f32, max: f32) -> Result<f64, BreezeError> {
    if (0.0..=max).contains(&value) {
        Ok(f64::from(value))
    } else {
        Err(BreezeError::Range { field, value, max })
    }
}

fn ticks(field: &'static str, seconds: f32) -> Result<u32, BreezeError> {
    let seconds = bounded(field, seconds, MAX_SECONDS)?;
    Ok((seconds * f64::from(TICKS_PER_SECOND)).round() as u32)
}

fn distances(field: &'static str, range: FloatRange) -> Result<(f64, f64), BreezeError> {
    let min = bounded(field, range.min, MAX_DISTANCE)?;
    let max = bounded(field, range.max, MAX_DISTANCE)?;
    Ok((min, max.max(min)))
}

fn blocks(field: &'static str, value: i32) -> Result<i32, BreezeError> {
    bounded(field, value as f32, MAX_BLOCKS as f32)?;
    Ok(value)
}

/// A goal's filter, which may ask whether the mob is navigating: the goal
/// answers that itself (`mob::ai::breeze`).
fn goal_filter(json: Option<&FilterJson>) -> Result<Filter, FilterError> {
    json.map_or_else(
        || Ok(Filter::always()),
        |json| filter_with(json, &[BuiltinTest::IsNavigating]),
    )
}

/// The anchors the breeze uses: its middle (2) and its target's feet (0). Its offsets
/// count in heights: BDS 1.26.71 launches 1.416 over the feet of the breeze, 0.5 + 0.3
/// of its 1.77, and aims at the middle of players who stand (0.9), sneak and crawl and of
/// iron golems (1.45), 0 + 0.5 of their heights. Offsets across are not measured: the
/// packs author none.
fn shot_point(anchor: i32, offset: &Vec3) -> Result<ShotPoint, BreezeError> {
    let ratio = match anchor {
        0 => 0.0,
        2 => 0.5,
        other => return Err(BreezeError::Anchor(other)),
    };
    let [x, y, z] = match offset {
        Vec3::Array(offset) => *offset,
        Vec3::Vec3Object(v) => [v.x, v.y, v.z],
    };
    Ok(ShotPoint {
        ratio,
        offset: DVec3::new(f64::from(x), f64::from(y), f64::from(z)),
    })
}

fn compile_fire(b: body::BehaviorFireAtTarget) -> Result<FireAtTargetGoal, BreezeError> {
    if ActorType::from_name(&b.projectile_def).is_none() {
        return Err(BreezeError::Actor(b.projectile_def));
    }
    Ok(FireAtTargetGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        range: distances("attack_range", b.attack_range)?,
        aim_ticks: ticks("pre_shoot_delay", b.pre_shoot_delay)?,
        recover_ticks: ticks("post_shoot_delay", b.post_shoot_delay)?,
        cooldown_ticks: ticks("attack_cooldown", b.attack_cooldown)?,
        filter: goal_filter(b.filters.as_ref())?,
        projectile: Arc::from(b.projectile_def.as_str()),
        from: shot_point(b.owner_anchor, &b.owner_offset)?,
        at: shot_point(b.target_anchor, &b.target_offset)?,
        half_fov: b.ranged_fov / 2.0,
        max_head_turn: b.max_head_rotation_y,
    })
}

fn compile_jump(b: body::BehaviorJumpAroundTarget) -> Result<JumpAroundTargetGoal, BreezeError> {
    // The packs turn the check of the flight off.
    if b.check_collision {
        return Err(BreezeError::Collision);
    }
    if !(1..=MAX_ANGLES).contains(&b.jump_angles.len()) {
        return Err(BreezeError::Angles(b.jump_angles.len()));
    }
    let angles = b
        .jump_angles
        .iter()
        .map(|&angle| bounded("jump_angles", angle, 90.0))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(JumpAroundTargetGoal {
        priority: b.priority,
        controls: controls(
            &b.control_flags,
            GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
        ),
        filter: goal_filter(b.filters.as_ref())?,
        angles: angles.into(),
        max_speed: bounded("max_jump_velocity", b.max_jump_velocity, MAX_JUMP_SPEED)?,
        from_distance: distances("valid_distance_to_target", b.valid_distance_to_target)?,
        landing_distance: distances(
            "landing_distance_from_target",
            b.landing_distance_from_target,
        )?,
        spread: bounded(
            "landing_position_spread_degrees",
            b.landing_position_spread_degrees as f32,
            360.0,
        )?,
        prepare_ticks: ticks("prepare_jump_duration", b.prepare_jump_duration)?,
        cooldown_ticks: ticks("jump_cooldown_duration", b.jump_cooldown_duration)?,
        hurt_cooldown_ticks: ticks(
            "jump_cooldown_when_hurt_duration",
            b.jump_cooldown_when_hurt_duration,
        )?,
        hurt_ticks: u64::from(ticks("last_hurt_duration", b.last_hurt_duration)?),
        headroom: blocks("required_vertical_space", b.required_vertical_space)?,
        ground_reach: blocks("snap_to_surface_block_range", b.snap_to_surface_block_range)?,
        obstacle_height: blocks(
            "line_of_sight_obstruction_height_ignore",
            b.line_of_sight_obstruction_height_ignore,
        )?,
    })
}

fn compile_move(b: body::BehaviorMoveAroundTarget) -> Result<MoveAroundTargetGoal, BreezeError> {
    Ok(MoveAroundTargetGoal {
        priority: b.priority,
        controls: controls(&b.control_flags, GoalControls::MOVE),
        filter: goal_filter(b.filters.as_ref())?,
        distance: distances("destination_position_range", b.destination_position_range)?,
        spread: bounded(
            "destination_pos_spread_degrees",
            b.destination_pos_spread_degrees,
            360.0,
        )?,
        speed_multiplier: b.movement_speed,
        height_difference: f64::from(b.height_difference_limit),
        reach_xz: blocks("horizontal_search_distance", b.horizontal_search_distance)?,
        reach_y: blocks("vertical_search_distance", b.vertical_search_distance)?,
    })
}

fn compile_reflect(b: body::ReflectProjectiles) -> Result<ReflectConfig, BreezeError> {
    let projectiles = b
        .reflected_projectiles
        .into_iter()
        .map(|name| {
            ActorType::from_name(&format!("minecraft:{name}")).ok_or(BreezeError::Actor(name))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let expression = |value: Option<MolangValue>| {
        value
            .as_ref()
            .map_or(Ok(None), molang)
            .map_err(BreezeError::from)
    };
    Ok(ReflectConfig {
        projectiles: projectiles.into(),
        azimuth: expression(b.azimuth_angle)?,
        elevation: expression(b.elevation_angle)?,
        scale: expression(b.reflection_scale)?,
        sound: Arc::from(b.reflection_sound.as_str()),
    })
}

/// Register the breeze's component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, compile_fire)?;
    insert(builder, compile_jump)?;
    insert(builder, compile_move)?;
    insert(builder, compile_reflect)
}
