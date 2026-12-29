//! Hand-written bodies for components the pinned registry lists only as
//! "Dynamic value" (no published field schema) that the vanilla cow, chicken,
//! pig and sheep use. Field sets follow the Microsoft Learn entity component
//! reference plus fields vanilla definitions actually author; conventions match
//! the generated bodies: closed structs, typed fields, defaults from
//! [`super::provisional`], filters as [`FilterJson`], item and event references
//! kept as strings.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::generated::body::{
    ActorDamageCause, ActorDefinitionTrigger, BlockDescriptor, Color255RGBA, EquipmentSlot,
    FloatRange, GoalsControlFlags, ItemDescriptor, LevelSoundEvent, MolangValue, Vec3,
};
use super::motion::{AirDragModifier, Bounciness, FrictionModifier};
use super::mounts::{
    Buoyant, Equippable, FreeCameraControlled, HorseJumpStrength, VerticalMovementAction,
};
use super::provisional as p;
use super::taming::{Healable, Sittable, Tameable, Trusting};
use super::{ActorComponent, ComponentBody, FilterJson, decode};

/// `minecraft:underwater_movement`: the movement speed in water (the
/// `minecraft:underwater_movement` attribute).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnderwaterMovement {
    pub value: f32,
}

/// `minecraft:water_movement`: the drag a mob's motion keeps in water.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaterMovement {
    #[serde(default = "drag_factor")]
    pub drag_factor: f32,
}

/// `minecraft:lava_movement`: the movement speed in lava (the
/// `minecraft:lava_movement` attribute).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LavaMovement {
    pub value: f32,
}

/// Which way a dash goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashDirection {
    /// Along the mount's yaw.
    Entity,
    /// Along the view of the passenger that controls it.
    Passenger,
}

/// `minecraft:dash_action`: a rideable actor's dash.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashAction {
    #[serde(default = "dash_can_dash_underwater")]
    pub can_dash_underwater: bool,
    /// Seconds between two dashes.
    #[serde(default = "dash_cooldown_time")]
    pub cooldown_time: f32,
    #[serde(default = "dash_direction")]
    pub direction: DashDirection,
    #[serde(default = "dash_momentum")]
    pub horizontal_momentum: f32,
    #[serde(default = "dash_momentum")]
    pub vertical_momentum: f32,
}

/// `minecraft:underwater_mount_breathing`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnderwaterMountBreathing {}

/// `minecraft:strength`: how much an actor carries.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Strength {
    #[serde(default = "strength_max")]
    pub max: i32,
    #[serde(default = "strength_value")]
    pub value: i32,
}

/// `minecraft:movement_sound_distance_offset`: how far apart a mob's step
/// sounds are; the higher, the fewer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementSoundDistanceOffset {
    #[serde(default = "movement_sound_distance_offset")]
    pub value: f32,
}

/// An event reference: a bare event name or a trigger object.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum EventTrigger {
    Event(String),
    Trigger(ActorDefinitionTrigger),
}

/// `{"range_min": a, "range_max": b}`: a value picked uniformly in `[a, b]`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RandomRange<T> {
    pub range_min: T,
    pub range_max: T,
}

/// A fixed value or a [`RandomRange`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ValueOrRange<T> {
    Value(T),
    Range(RandomRange<T>),
}

/// A variant mutation interval: a single value or an inclusive `[min, max]`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum VariantInterval {
    Value(i32),
    Range([i32; 2]),
}

/// `minecraft:giveable`: items the mob takes from a player's hand.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Giveable {
    #[serde(deserialize_with = "super::de::one_or_many")]
    pub triggers: Vec<GiveTrigger>,
}

/// One set of items of `minecraft:giveable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GiveTrigger {
    /// Seconds before the mob takes another item.
    #[serde(default = "giveable_cooldown")]
    pub cooldown: f32,
    #[serde(deserialize_with = "super::de::one_or_many")]
    pub items: Vec<String>,
    pub on_give: Option<EventTrigger>,
}

/// `minecraft:scheduler`: events that follow each other as their filters
/// begin to pass.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scheduler {
    #[serde(default = "scheduler_delay")]
    pub max_delay_secs: f32,
    #[serde(default = "scheduler_delay")]
    pub min_delay_secs: f32,
    #[serde(deserialize_with = "super::de::one_or_many")]
    pub scheduled_events: Vec<ActorDefinitionTrigger>,
}

macro_rules! defaults {
    ($($name:ident -> $ty:ty = $value:expr;)*) => {
        $(fn $name() -> $ty { $value })*
    };
}

defaults! {
    giveable_cooldown -> f32 = p::GIVEABLE_COOLDOWN;
    scheduler_delay -> f32 = p::SCHEDULER_DELAY_SECS;
    explode_allow_underwater -> bool = p::EXPLODE_ALLOW_UNDERWATER;
    explode_breaks_blocks -> bool = p::EXPLODE_BREAKS_BLOCKS;
    explode_causes_fire -> bool = p::EXPLODE_CAUSES_FIRE;
    explode_damage_scaling -> f32 = p::EXPLODE_DAMAGE_SCALING;
    explode_destroy_affected_by_griefing -> bool = p::EXPLODE_DESTROY_AFFECTED_BY_GRIEFING;
    explode_fire_affected_by_griefing -> bool = p::EXPLODE_FIRE_AFFECTED_BY_GRIEFING;
    explode_fuse_lit -> bool = p::EXPLODE_FUSE_LIT;
    explode_knockback_scaling -> f32 = p::EXPLODE_KNOCKBACK_SCALING;
    explode_max_resistance -> f32 = p::EXPLODE_MAX_RESISTANCE;
    explode_negates_fall_damage -> bool = p::EXPLODE_NEGATES_FALL_DAMAGE;
    explode_particle_effect -> String = p::EXPLODE_PARTICLE_EFFECT.to_owned();
    explode_power -> f32 = p::EXPLODE_POWER;
    explode_sound_effect -> String = p::EXPLODE_SOUND_EFFECT.to_owned();
    explode_toggles_blocks -> bool = p::EXPLODE_TOGGLES_BLOCKS;
    ageable_duration -> f32 = p::AGEABLE_DURATION;
    ambient_event_name -> String = p::AMBIENT_SOUND_INTERVAL_EVENT_NAME.to_owned();
    ambient_range -> f32 = p::AMBIENT_SOUND_INTERVAL_RANGE;
    ambient_value -> f32 = p::AMBIENT_SOUND_INTERVAL_VALUE;
    balloonable_mass -> f32 = p::BALLOONABLE_MASS;
    balloonable_max_distance -> f32 = p::BALLOONABLE_MAX_DISTANCE;
    balloonable_soft_distance -> f32 = p::BALLOONABLE_SOFT_DISTANCE;
    panic_priority -> i32 = p::BEHAVIOR_PANIC_PRIORITY;
    panic_damage_sources -> Vec<ActorDamageCause> = p::BEHAVIOR_PANIC_DAMAGE_SOURCES.to_vec();
    panic_force -> bool = p::BEHAVIOR_PANIC_FORCE;
    panic_ignore_mob_damage -> bool = p::BEHAVIOR_PANIC_IGNORE_MOB_DAMAGE;
    panic_sound -> LevelSoundEvent = p::BEHAVIOR_PANIC_PANIC_SOUND;
    panic_prefer_water -> bool = p::BEHAVIOR_PANIC_PREFER_WATER;
    panic_sound_interval -> FloatRange = p::BEHAVIOR_PANIC_SOUND_INTERVAL;
    panic_speed_multiplier -> f32 = p::BEHAVIOR_PANIC_SPEED_MULTIPLIER;
    tempt_priority -> i32 = p::BEHAVIOR_TEMPT_PRIORITY;
    tempt_can_get_scared -> bool = p::BEHAVIOR_TEMPT_CAN_GET_SCARED;
    tempt_can_tempt_vertically -> bool = p::BEHAVIOR_TEMPT_CAN_TEMPT_VERTICALLY;
    tempt_can_tempt_while_ridden -> bool = p::BEHAVIOR_TEMPT_CAN_TEMPT_WHILE_RIDDEN;
    tempt_sound_interval -> FloatRange = p::BEHAVIOR_TEMPT_SOUND_INTERVAL;
    tempt_speed_multiplier -> f32 = p::BEHAVIOR_TEMPT_SPEED_MULTIPLIER;
    tempt_stop_distance -> f32 = p::BEHAVIOR_TEMPT_STOP_DISTANCE;
    tempt_sound -> LevelSoundEvent = p::BEHAVIOR_TEMPT_TEMPT_SOUND;
    tempt_within_radius -> f32 = p::BEHAVIOR_TEMPT_WITHIN_RADIUS;
    breathes_air -> bool = p::BREATHABLE_BREATHES_AIR;
    breathes_lava -> bool = p::BREATHABLE_BREATHES_LAVA;
    breathes_solids -> bool = p::BREATHABLE_BREATHES_SOLIDS;
    breathes_water -> bool = p::BREATHABLE_BREATHES_WATER;
    can_dehydrate -> bool = p::BREATHABLE_CAN_DEHYDRATE;
    generates_bubbles -> bool = p::BREATHABLE_GENERATES_BUBBLES;
    inhale_time -> f32 = p::BREATHABLE_INHALE_TIME;
    suffocate_time -> i32 = p::BREATHABLE_SUFFOCATE_TIME;
    total_supply -> i32 = p::BREATHABLE_TOTAL_SUPPLY;
    allow_sitting -> bool = p::BREEDABLE_ALLOW_SITTING;
    blend_attributes -> bool = p::BREEDABLE_BLEND_ATTRIBUTES;
    breed_cooldown -> f32 = p::BREEDABLE_BREED_COOLDOWN;
    causes_pregnancy -> bool = p::BREEDABLE_CAUSES_PREGNANCY;
    combine_parent_colors -> bool = p::BREEDABLE_COMBINE_PARENT_COLORS;
    extra_baby_chance -> f32 = p::BREEDABLE_EXTRA_BABY_CHANCE;
    inherit_tamed -> bool = p::BREEDABLE_INHERIT_TAMED;
    require_full_health -> bool = p::BREEDABLE_REQUIRE_FULL_HEALTH;
    require_tame -> bool = p::BREEDABLE_REQUIRE_TAME;
    mutation_strategy -> MutationStrategy = p::BREEDABLE_MUTATION_STRATEGY;
    variant_mutation_interval -> VariantInterval = p::BREEDABLE_VARIANT_MUTATION_INTERVAL;
    deny_parents_variant_chance -> f32 = p::BREEDABLE_DENY_PARENTS_VARIANT_CHANCE;
    deny_parents_variant_bound -> i32 = p::BREEDABLE_DENY_PARENTS_VARIANT_BOUND;
    mutation_factor -> f32 = p::BREEDABLE_MUTATION_FACTOR;
    environment_count -> i32 = p::BREEDABLE_ENVIRONMENT_COUNT;
    environment_radius -> f32 = p::BREEDABLE_ENVIRONMENT_RADIUS;
    bandwidth_max_dropped_ticks -> i32 = p::BANDWIDTH_MAX_DROPPED_TICKS;
    bandwidth_max_optimized_distance -> f32 = p::BANDWIDTH_MAX_OPTIMIZED_DISTANCE;
    bandwidth_use_motion_prediction_hints -> bool = p::BANDWIDTH_USE_MOTION_PREDICTION_HINTS;
    damage_cause -> ActorDamageCause = p::DAMAGE_SENSOR_CAUSE;
    damage_modifier -> f32 = p::DAMAGE_SENSOR_DAMAGE_MODIFIER;
    damage_multiplier -> f32 = p::DAMAGE_SENSOR_DAMAGE_MULTIPLIER;
    deals_damage -> DealsDamage = p::DAMAGE_SENSOR_DEALS_DAMAGE;
    despawn_from_chance -> bool = p::DESPAWN_FROM_CHANCE;
    despawn_from_inactivity -> bool = p::DESPAWN_FROM_INACTIVITY;
    despawn_from_simulation_edge -> bool = p::DESPAWN_FROM_SIMULATION_EDGE;
    min_range_inactivity_timer -> i32 = p::DESPAWN_MIN_RANGE_INACTIVITY_TIMER;
    min_range_random_chance -> i32 = p::DESPAWN_MIN_RANGE_RANDOM_CHANCE;
    remove_child_entities -> bool = p::DESPAWN_REMOVE_CHILD_ENTITIES;
    despawn_max_distance -> i32 = p::DESPAWN_MAX_DISTANCE;
    despawn_min_distance -> i32 = p::DESPAWN_MIN_DISTANCE;
    health_value -> ValueOrRange<i32> = ValueOrRange::Value(p::HEALTH_VALUE);
    damage_per_tick -> i32 = p::HURT_ON_CONDITION_DAMAGE_PER_TICK;
    can_be_cut -> bool = p::LEASHABLE_CAN_BE_CUT;
    can_be_stolen -> bool = p::LEASHABLE_CAN_BE_STOLEN;
    leash_hard_distance -> f32 = p::LEASHABLE_HARD_DISTANCE;
    leash_max_distance -> f32 = p::LEASHABLE_MAX_DISTANCE;
    leash_soft_distance -> f32 = p::LEASHABLE_SOFT_DISTANCE;
    on_unleash_interact_only -> bool = p::LEASHABLE_ON_UNLEASH_INTERACT_ONLY;
    unleash_on_removal -> bool = p::LEASHABLE_UNLEASH_ON_REMOVAL;
    preset_hard_distance -> f32 = p::LEASH_PRESET_HARD_DISTANCE;
    preset_max_distance -> f32 = p::LEASH_PRESET_MAX_DISTANCE;
    preset_rotation_adjustment -> f32 = p::LEASH_PRESET_ROTATION_ADJUSTMENT;
    preset_soft_distance -> f32 = p::LEASH_PRESET_SOFT_DISTANCE;
    preset_spring_type -> LeashSpringType = p::LEASH_PRESET_SPRING_TYPE;
    can_retrieve_from -> bool = p::LEASHABLE_TO_CAN_RETRIEVE_FROM;
    max_turn -> f32 = p::MOVEMENT_BASIC_MAX_TURN;
    sway_amplitude -> f32 = p::MOVEMENT_SWAY_AMPLITUDE;
    sway_frequency -> f32 = p::MOVEMENT_SWAY_FREQUENCY;
    start_speed -> f32 = p::MOVEMENT_GLIDE_START_SPEED;
    speed_when_turning -> f32 = p::MOVEMENT_GLIDE_SPEED_WHEN_TURNING;
    flying_speed -> f32 = p::FLYING_SPEED;
    drag_factor -> f32 = p::WATER_MOVEMENT_DRAG_FACTOR;
    dash_can_dash_underwater -> bool = p::DASH_CAN_DASH_UNDERWATER;
    dash_cooldown_time -> f32 = p::DASH_COOLDOWN_TIME;
    dash_direction -> DashDirection = DashDirection::Entity;
    dash_momentum -> f32 = p::DASH_MOMENTUM;
    strength_max -> i32 = p::STRENGTH_MAX;
    strength_value -> i32 = p::STRENGTH_VALUE;
    movement_sound_distance_offset -> f32 = p::MOVEMENT_SOUND_DISTANCE_OFFSET;
    allow_name_tag_renaming -> bool = p::NAMEABLE_ALLOW_NAME_TAG_RENAMING;
    always_show -> bool = p::NAMEABLE_ALWAYS_SHOW;
    avoid_damage_blocks -> bool = p::NAVIGATION_AVOID_DAMAGE_BLOCKS;
    avoid_portals -> bool = p::NAVIGATION_AVOID_PORTALS;
    avoid_sun -> bool = p::NAVIGATION_AVOID_SUN;
    avoid_water -> bool = p::NAVIGATION_AVOID_WATER;
    can_breach -> bool = p::NAVIGATION_CAN_BREACH;
    can_break_doors -> bool = p::NAVIGATION_CAN_BREAK_DOORS;
    can_jump -> bool = p::NAVIGATION_CAN_JUMP;
    can_open_doors -> bool = p::NAVIGATION_CAN_OPEN_DOORS;
    can_open_iron_doors -> bool = p::NAVIGATION_CAN_OPEN_IRON_DOORS;
    can_pass_doors -> bool = p::NAVIGATION_CAN_PASS_DOORS;
    can_path_from_air -> bool = p::NAVIGATION_CAN_PATH_FROM_AIR;
    can_path_over_lava -> bool = p::NAVIGATION_CAN_PATH_OVER_LAVA;
    can_path_over_water -> bool = p::NAVIGATION_CAN_PATH_OVER_WATER;
    can_sink -> bool = p::NAVIGATION_CAN_SINK;
    can_swim -> bool = p::NAVIGATION_CAN_SWIM;
    can_walk -> bool = p::NAVIGATION_CAN_WALK;
    can_walk_in_lava -> bool = p::NAVIGATION_CAN_WALK_IN_LAVA;
    is_amphibious -> bool = p::NAVIGATION_IS_AMPHIBIOUS;
    controlling_seat -> i32 = p::RIDEABLE_CONTROLLING_SEAT;
    crouching_skip_interact -> bool = p::RIDEABLE_CROUCHING_SKIP_INTERACT;
    dismount_mode -> DismountMode = p::RIDEABLE_DISMOUNT_MODE;
    interact_text -> String = p::RIDEABLE_INTERACT_TEXT.to_owned();
    rider_event -> String = p::RIDEABLE_RIDER_EVENT.to_owned();
    passenger_max_width -> f32 = p::RIDEABLE_PASSENGER_MAX_WIDTH;
    pull_in_entities -> bool = p::RIDEABLE_PULL_IN_ENTITIES;
    rider_can_interact -> bool = p::RIDEABLE_RIDER_CAN_INTERACT;
    seat_count -> i32 = p::RIDEABLE_SEAT_COUNT;
    seats -> Vec<RideableSeat> = p::RIDEABLE_SEATS;
    lock_rider_rotation -> f32 = p::RIDEABLE_SEAT_LOCK_RIDER_ROTATION;
    min_rider_count -> i32 = p::RIDEABLE_SEAT_MIN_RIDER_COUNT;
    seat_position -> Vec3 = p::RIDEABLE_SEAT_POSITION;
    rotate_rider_by -> MolangValue = p::RIDEABLE_SEAT_ROTATE_RIDER_BY;
    scale_value -> f32 = p::SCALE_VALUE;
    spawn_max_wait_time -> i32 = p::SPAWN_ENTITY_MAX_WAIT_TIME;
    spawn_min_wait_time -> i32 = p::SPAWN_ENTITY_MIN_WAIT_TIME;
    num_to_spawn -> i32 = p::SPAWN_ENTITY_NUM_TO_SPAWN;
    should_leash -> bool = p::SPAWN_ENTITY_SHOULD_LEASH;
    single_use -> bool = p::SPAWN_ENTITY_SINGLE_USE;
    spawn_event -> EventTrigger = EventTrigger::Event(p::SPAWN_ENTITY_SPAWN_EVENT.to_owned());
    spawn_item -> String = p::SPAWN_ENTITY_SPAWN_ITEM.to_owned();
    spawn_method -> String = p::SPAWN_ENTITY_SPAWN_METHOD.to_owned();
    spawn_sound -> String = p::SPAWN_ENTITY_SPAWN_SOUND.to_owned();
    boost_duration -> f32 = p::BOOSTABLE_DURATION;
    boost_speed_multiplier -> f32 = p::BOOSTABLE_SPEED_MULTIPLIER;
    boost_item_damage -> i32 = p::BOOSTABLE_BOOST_ITEM_DAMAGE;
    angry_duration -> i32 = p::ANGRY_DURATION;
    angry_duration_delta -> i32 = p::ANGRY_DURATION_DELTA;
    angry_broadcast_range -> i32 = p::ANGRY_BROADCAST_RANGE;
    angry_broadcast_when_dying -> bool = p::ANGRY_BROADCAST_WHEN_DYING;
    color_value -> i32 = p::COLOR_VALUE;
    color2_value -> i32 = p::COLOR2_VALUE;
    mark_variant_value -> i32 = p::MARK_VARIANT_VALUE;
    skin_id_value -> i32 = p::SKIN_ID_VALUE;
    variant_value -> i32 = p::VARIANT_VALUE;
    dyeable_interact_text -> String = p::IS_DYEABLE_INTERACT_TEXT.to_owned();
    transformation_flag -> bool = p::TRANSFORMATION_FLAG;
    transformation_delay_value -> f32 = p::TRANSFORMATION_DELAY_VALUE;
    transformation_delay_block_count -> i32 = p::TRANSFORMATION_DELAY_BLOCK_COUNT;
    attack_effect_duration -> f32 = p::ATTACK_EFFECT_DURATION;
    timer_looping -> bool = p::TIMER_LOOPING;
    timer_random_interval -> bool = p::TIMER_RANDOM_INTERVAL;
    timer_time -> FloatRange = FloatRange { min: p::TIMER_TIME, max: p::TIMER_TIME };
    equip_item_can_wear_armor -> bool = p::EQUIP_ITEM_CAN_WEAR_ARMOR;
    shareables_amount -> i32 = p::SHAREABLES_AMOUNT;
    shareables_flag -> bool = p::SHAREABLES_FLAG;
    shareables_priority -> i32 = p::SHAREABLES_PRIORITY;
    break_door_break_time -> f32 = p::BREAK_DOOR_BREAK_TIME;
    break_door_min_difficulty -> Difficulty = p::BREAK_DOOR_MIN_DIFFICULTY;
}

/// `minecraft:ageable`: a growth timer, accelerated by feeding.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ageable {
    /// Items dropped when the entity grows up.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub drop_items: Option<Vec<String>>,
    /// Seconds until the entity grows up; -1 stays a baby.
    #[serde(default = "ageable_duration")]
    pub duration: f32,
    /// Items that age the entity up (`feedItems` is the legacy spelling).
    #[serde(
        alias = "feedItems",
        default,
        deserialize_with = "super::de::optional_one_or_many"
    )]
    pub feed_items: Option<Vec<FeedItem>>,
    /// Event fired on growing up.
    pub grow_up: Option<EventTrigger>,
    /// Conditions for the entity to accept food.
    pub interact_filters: Option<FilterJson>,
    /// Event fired when growth is paused by `pause_growth_items` (1.26.10+).
    pub pause_growth: Option<EventTrigger>,
    /// Items that pause a baby's growth (1.26.10+).
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub pause_growth_items: Option<Vec<String>>,
    /// Event fired when growth is reset by `reset_growth_items` (1.26.10+).
    pub reset_growth: Option<EventTrigger>,
    /// Items that reset a baby's growth timer (1.26.10+).
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub reset_growth_items: Option<Vec<String>>,
    /// Component-wide feed result item, replaced by per-item `result_item` in
    /// 1.21.130.
    pub transform_to_item: Option<String>,
}

/// One `feed_items` entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FeedItem {
    Item(String),
    Entry(FeedItemEntry),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedItemEntry {
    pub item: String,
    /// Fraction of the growth duration this item skips.
    pub growth: Option<f32>,
    /// Item the fed stack becomes (`item:aux`).
    pub result_item: Option<String>,
}

/// `minecraft:ambient_sound_interval`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmbientSoundInterval {
    /// Level sound event played as the ambient sound.
    #[serde(default = "ambient_event_name")]
    pub event_name: String,
    /// Conditional sound events, first match wins; `event_name` otherwise.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub event_names: Option<Vec<AmbientSoundEvent>>,
    /// Maximum seconds randomly added to the delay.
    #[serde(default = "ambient_range")]
    pub range: f32,
    /// Minimum seconds between ambient sounds.
    #[serde(default = "ambient_value")]
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmbientSoundEvent {
    /// Molang condition selecting this sound.
    pub condition: String,
    pub event_name: String,
}

/// `minecraft:balloonable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Balloonable {
    /// Mass used for balloon pull forces.
    #[serde(default = "balloonable_mass")]
    pub mass: f32,
    /// Distance at which the balloon breaks.
    #[serde(default = "balloonable_max_distance")]
    pub max_distance: f32,
    pub on_balloon: Option<ActorDefinitionTrigger>,
    pub on_unballoon: Option<ActorDefinitionTrigger>,
    /// Distance at which the lifting spring starts.
    #[serde(default = "balloonable_soft_distance")]
    pub soft_distance: f32,
}

/// `minecraft:behavior.panic`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BehaviorPanic {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub control_flags: Vec<GoalsControlFlags>,
    /// Damage causes that start the panic.
    #[serde(
        default = "panic_damage_sources",
        deserialize_with = "super::de::one_or_many"
    )]
    pub damage_sources: Vec<ActorDamageCause>,
    /// Keep panicking until unable to move or the goal is removed.
    #[serde(default = "panic_force")]
    pub force: bool,
    /// Ignore damage from other mobs, overriding `damage_sources`.
    #[serde(default = "panic_ignore_mob_damage")]
    pub ignore_mob_damage: bool,
    #[serde(default = "panic_sound")]
    pub panic_sound: LevelSoundEvent,
    #[serde(default = "panic_prefer_water")]
    pub prefer_water: bool,
    #[serde(default = "panic_priority")]
    pub priority: i32,
    #[serde(default = "panic_sound_interval")]
    pub sound_interval: FloatRange,
    #[serde(default = "panic_speed_multiplier")]
    pub speed_multiplier: f32,
}

/// `minecraft:behavior.tempt`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BehaviorTempt {
    /// Stop being tempted when the player moves too fast nearby.
    #[serde(default = "tempt_can_get_scared")]
    pub can_get_scared: bool,
    /// Consider vertical distance to the player.
    #[serde(default = "tempt_can_tempt_vertically")]
    pub can_tempt_vertically: bool,
    #[serde(default = "tempt_can_tempt_while_ridden")]
    pub can_tempt_while_ridden: bool,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub control_flags: Vec<GoalsControlFlags>,
    /// Items that tempt the mob (names or item descriptors).
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub items: Vec<ItemDescriptor>,
    pub on_tempt_end: Option<ActorDefinitionTrigger>,
    pub on_tempt_start: Option<ActorDefinitionTrigger>,
    #[serde(default = "tempt_priority")]
    pub priority: i32,
    /// Ticks between tempt sounds.
    #[serde(default = "tempt_sound_interval")]
    pub sound_interval: FloatRange,
    #[serde(default = "tempt_speed_multiplier")]
    pub speed_multiplier: f32,
    /// Distance at which the mob stops following.
    #[serde(default = "tempt_stop_distance")]
    pub stop_distance: f32,
    #[serde(default = "tempt_sound")]
    pub tempt_sound: LevelSoundEvent,
    /// Distance at which a player holding a tempting item is noticed.
    #[serde(default = "tempt_within_radius")]
    pub within_radius: f32,
}

/// `minecraft:behavior.float_tempt`: the fields of `minecraft:behavior.tempt`,
/// for a mob that floats straight to the player. The published form has the same
/// defaults; it leaves out `on_tempt_end`, which the happy ghast authors.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct BehaviorFloatTempt(pub BehaviorTempt);

/// `minecraft:breathable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Breathable {
    /// Extra blocks the entity can breathe in.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub breathe_blocks: Option<Vec<String>>,
    #[serde(default = "breathes_air")]
    pub breathes_air: bool,
    #[serde(default = "breathes_lava")]
    pub breathes_lava: bool,
    #[serde(default = "breathes_solids")]
    pub breathes_solids: bool,
    #[serde(default = "breathes_water")]
    pub breathes_water: bool,
    /// Water-only breathers take dehydration damage out of water.
    #[serde(default = "can_dehydrate")]
    pub can_dehydrate: bool,
    #[serde(default = "generates_bubbles")]
    pub generates_bubbles: bool,
    /// Seconds to recover breath to maximum.
    #[serde(default = "inhale_time")]
    pub inhale_time: f32,
    /// Blocks the entity cannot breathe in.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub non_breathe_blocks: Option<Vec<String>>,
    /// Seconds between suffocation damage (`suffocateTime` is the legacy spelling).
    #[serde(default = "suffocate_time", alias = "suffocateTime")]
    pub suffocate_time: i32,
    /// Seconds the entity can hold its breath (`totalSupply` is the legacy spelling).
    #[serde(default = "total_supply", alias = "totalSupply")]
    pub total_supply: i32,
}

/// `minecraft:breedable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Breedable {
    #[serde(default = "allow_sitting")]
    pub allow_sitting: bool,
    #[serde(default = "blend_attributes")]
    pub blend_attributes: bool,
    /// Seconds before the entity can breed again.
    #[serde(default = "breed_cooldown")]
    pub breed_cooldown: f32,
    /// Items that put the entity in love.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub breed_items: Option<Vec<BreedItem>>,
    pub breeds_with: Option<BreedsWith>,
    #[serde(default = "causes_pregnancy")]
    pub causes_pregnancy: bool,
    #[serde(default = "combine_parent_colors")]
    pub combine_parent_colors: bool,
    pub deny_parents_variant: Option<DenyParentsVariant>,
    /// Nearby block requirements for entering love.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub environment_requirements: Option<Vec<EnvironmentRequirement>>,
    /// Chance that up to 16 babies spawn.
    #[serde(default = "extra_baby_chance")]
    pub extra_baby_chance: f32,
    #[serde(default = "inherit_tamed")]
    pub inherit_tamed: bool,
    /// Conditions for entering love.
    pub love_filters: Option<FilterJson>,
    pub mutation_factor: Option<MutationFactor>,
    #[serde(default = "mutation_strategy")]
    pub mutation_strategy: MutationStrategy,
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub parent_centric_attribute_blending: Option<Vec<String>>,
    pub property_inheritance: Option<InheritedProperties>,
    #[serde(default = "variant_mutation_interval")]
    pub random_extra_variant_mutation_interval: VariantInterval,
    #[serde(default = "variant_mutation_interval")]
    pub random_variant_mutation_interval: VariantInterval,
    #[serde(default = "require_full_health")]
    pub require_full_health: bool,
    #[serde(default = "require_tame")]
    pub require_tame: bool,
}

/// One `breed_items` entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum BreedItem {
    Item(String),
    Entry(BreedItemEntry),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreedItemEntry {
    pub item: String,
    /// Item the used stack becomes (`item:aux`).
    pub result_item: Option<String>,
}

/// `breeds_with`: the documented entry list, or the 1.26 map from mate
/// identifier to the breed trigger (`{"minecraft:cow": {}}`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum BreedsWith {
    Many(Vec<BreedsWithEntry>),
    One(BreedsWithEntry),
    ByMate(BTreeMap<String, ActorDefinitionTrigger>),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreedsWithEntry {
    pub baby_type: Option<String>,
    pub breed_event: Option<EventTrigger>,
    pub mate_type: Option<String>,
}

/// Chance that babies of same-variant parents take a random variant instead.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenyParentsVariant {
    #[serde(default = "deny_parents_variant_chance")]
    pub chance: f32,
    #[serde(default = "deny_parents_variant_bound")]
    pub max_variant: i32,
    #[serde(default = "deny_parents_variant_bound")]
    pub min_variant: i32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentRequirement {
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub block_types: Option<Vec<String>>,
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub blocks: Option<Vec<String>>,
    #[serde(default = "environment_count")]
    pub count: i32,
    /// Search radius, bounded to 0..=16.
    #[serde(default = "environment_radius")]
    pub radius: f32,
}

/// Chances (0..=1) that a baby does not inherit a parent's variance.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MutationFactor {
    #[serde(default = "mutation_factor")]
    pub color: f32,
    /// `None` when not authored: the mark variant is then no part of what a
    /// baby inherits.
    pub extra_variant: Option<f32>,
    #[serde(default = "mutation_factor")]
    pub variant: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationStrategy {
    None,
    Random,
}

/// Entity properties inherited from the parents: a name list, or the map form
/// vanilla writes (`{"minecraft:climate_variant": {}}`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum InheritedProperties {
    Names(Vec<String>),
    ByProperty(BTreeMap<String, PropertyInheritance>),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyInheritance {}

/// `minecraft:conditional_bandwidth_optimization`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConditionalBandwidthOptimization {
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub conditional_values: Option<Vec<ConditionalBandwidthValues>>,
    pub default_values: Option<BandwidthValues>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BandwidthValues {
    /// Maximum ticks spatial updates may be skipped.
    #[serde(default = "bandwidth_max_dropped_ticks")]
    pub max_dropped_ticks: i32,
    /// Distance at which optimisation is at its maximum.
    #[serde(default = "bandwidth_max_optimized_distance")]
    pub max_optimized_distance: f32,
    #[serde(default = "bandwidth_use_motion_prediction_hints")]
    pub use_motion_prediction_hints: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConditionalBandwidthValues {
    /// Conditions selecting these values.
    pub conditional_values: Option<FilterJson>,
    #[serde(default = "bandwidth_max_dropped_ticks")]
    pub max_dropped_ticks: i32,
    #[serde(default = "bandwidth_max_optimized_distance")]
    pub max_optimized_distance: f32,
    #[serde(default = "bandwidth_use_motion_prediction_hints")]
    pub use_motion_prediction_hints: bool,
}

/// `minecraft:damage_sensor`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageSensor {
    /// Documented at component level without semantics beyond the trigger
    /// field of the same name; kept as authored.
    pub deals_damage: Option<DealsDamage>,
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub triggers: Option<Vec<DamageSensorTrigger>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageSensorTrigger {
    /// Damage cause the trigger applies to.
    #[serde(default = "damage_cause")]
    pub cause: ActorDamageCause,
    /// Added to the received damage (never below 0).
    #[serde(default = "damage_modifier")]
    pub damage_modifier: f32,
    /// Multiplies the received damage.
    #[serde(default = "damage_multiplier")]
    pub damage_multiplier: f32,
    #[serde(default = "deals_damage")]
    pub deals_damage: DealsDamage,
    pub event: Option<String>,
    pub filters: Option<FilterJson>,
    /// Which entities the trigger applies to and the event to emit.
    pub on_damage: Option<ActorDefinitionTrigger>,
    /// Sound played when the `on_damage` filters pass.
    pub on_damage_sound_event: Option<String>,
}

/// How received damage affects the entity.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum DealsDamage {
    Bool(bool),
    Mode(DealsDamageMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DealsDamageMode {
    Yes,
    No,
    NoButSideEffectsApply,
    NoButEntityEffectsApply,
}

/// `minecraft:explode`: a fuse that ends in an explosion.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Explode {
    /// The explosion also affects blocks and actors under water.
    #[serde(default = "explode_allow_underwater")]
    pub allow_underwater: bool,
    #[serde(default = "explode_breaks_blocks")]
    pub breaks_blocks: bool,
    #[serde(default = "explode_causes_fire")]
    pub causes_fire: bool,
    /// Factor on the damage actors take.
    #[serde(default = "explode_damage_scaling")]
    pub damage_scaling: f32,
    /// `breaks_blocks` only applies while the `mobGriefing` game rule is on.
    #[serde(default = "explode_destroy_affected_by_griefing")]
    pub destroy_affected_by_griefing: bool,
    /// `causes_fire` only applies while the `mobGriefing` game rule is on.
    #[serde(default = "explode_fire_affected_by_griefing")]
    pub fire_affected_by_griefing: bool,
    /// Seconds the fuse burns (fixed or random); absent explodes at once.
    pub fuse_length: Option<ValueOrRange<f32>>,
    /// The fuse is lit as soon as the component is added.
    #[serde(default = "explode_fuse_lit")]
    pub fuse_lit: bool,
    /// Factor on the knockback actors take.
    #[serde(default = "explode_knockback_scaling")]
    pub knockback_scaling: f32,
    /// Cap on a block's explosion resistance.
    #[serde(default = "explode_max_resistance")]
    pub max_resistance: f32,
    #[serde(default = "explode_negates_fall_damage")]
    pub negates_fall_damage: bool,
    /// `explosion`, `wind_burst` or `breeze_wind_burst`.
    #[serde(default = "explode_particle_effect")]
    pub particle_effect: String,
    #[serde(default = "explode_power")]
    pub power: f32,
    /// The level sound played when the explosion happens.
    #[serde(default = "explode_sound_effect")]
    pub sound_effect: String,
    /// The explosion toggles blocks (doors, trapdoors) instead of breaking
    /// them.
    #[serde(default = "explode_toggles_blocks")]
    pub toggles_blocks: bool,
}

/// `minecraft:despawn`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Despawn {
    #[serde(default = "despawn_from_chance")]
    pub despawn_from_chance: bool,
    pub despawn_from_distance: Option<DespawnFromDistance>,
    #[serde(default = "despawn_from_inactivity")]
    pub despawn_from_inactivity: bool,
    #[serde(default = "despawn_from_simulation_edge")]
    pub despawn_from_simulation_edge: bool,
    /// When present, replaces the standard despawn rules.
    pub filters: Option<FilterJson>,
    /// Seconds the mob must be inactive.
    #[serde(default = "min_range_inactivity_timer")]
    pub min_range_inactivity_timer: i32,
    /// Random chance between 1 and this value.
    #[serde(default = "min_range_random_chance")]
    pub min_range_random_chance: i32,
    /// Despawn child entities (e.g. leashed ones) too.
    #[serde(default = "remove_child_entities")]
    pub remove_child_entities: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DespawnFromDistance {
    /// Distance beyond which the mob despawns instantly.
    #[serde(default = "despawn_max_distance")]
    pub max_distance: i32,
    /// Distance beyond which the mob may despawn.
    #[serde(default = "despawn_min_distance")]
    pub min_distance: i32,
}

/// `minecraft:health`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Health {
    /// Maximum health; absent means the starting value.
    pub max: Option<i32>,
    /// Starting health.
    #[serde(default = "health_value")]
    pub value: ValueOrRange<i32>,
}

/// `minecraft:hurt_on_condition`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HurtOnCondition {
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub damage_conditions: Option<Vec<DamageCondition>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageCondition {
    pub cause: Option<ActorDamageCause>,
    #[serde(default = "damage_per_tick")]
    pub damage_per_tick: i32,
    pub filters: Option<FilterJson>,
}

/// `minecraft:leashable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leashable {
    /// Shears cut incoming and outgoing leashes.
    #[serde(default = "can_be_cut")]
    pub can_be_cut: bool,
    /// Players can take over an existing leash.
    #[serde(default = "can_be_stolen")]
    pub can_be_stolen: bool,
    #[serde(default = "leash_hard_distance")]
    pub hard_distance: f32,
    /// Distance at which the leash breaks.
    #[serde(default = "leash_max_distance")]
    pub max_distance: f32,
    pub on_leash: Option<EventTrigger>,
    pub on_unleash: Option<EventTrigger>,
    /// `on_unleash` only fires for direct player interaction.
    #[serde(default = "on_unleash_interact_only")]
    pub on_unleash_interact_only: bool,
    /// First preset whose filter passes overrides the distances.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub presets: Option<Vec<LeashPreset>>,
    #[serde(default = "leash_soft_distance")]
    pub soft_distance: f32,
    #[serde(default = "unleash_on_removal")]
    pub unleash_on_removal: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeashPreset {
    pub filter: Option<FilterJson>,
    #[serde(default = "preset_hard_distance")]
    pub hard_distance: f32,
    #[serde(default = "preset_max_distance")]
    pub max_distance: f32,
    #[serde(default = "preset_rotation_adjustment")]
    pub rotation_adjustment: f32,
    #[serde(default = "preset_soft_distance")]
    pub soft_distance: f32,
    #[serde(default = "preset_spring_type")]
    pub spring_type: LeashSpringType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeashSpringType {
    Bouncy,
    Dampened,
    QuadDampened,
}

/// `minecraft:leashable_to`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeashableTo {
    /// Players can retrieve entities leashed to this one.
    #[serde(default = "can_retrieve_from")]
    pub can_retrieve_from: bool,
    #[serde(default = "unleash_on_removal")]
    pub unleash_on_removal: bool,
}

/// `minecraft:loot`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loot {
    /// Loot table path relative to the behaviour pack root.
    pub table: Option<String>,
}

/// `minecraft:movement`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Movement {
    pub max: Option<f32>,
    /// Base movement speed.
    pub value: Option<ValueOrRange<f32>>,
}

/// `minecraft:movement.basic`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementBasic {
    /// Maximum turn per tick, in degrees.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
}

/// `minecraft:movement.generic`: the move control of a mob that walks,
/// swims and flies (the drowned).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementGeneric {
    /// Maximum turn per tick, in degrees.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
}

/// `minecraft:movement.sway`: the move control of a mob that sways from
/// side to side as it swims (the fish and the tadpole).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementSway {
    /// Maximum turn per tick, in degrees.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
    #[serde(default = "sway_amplitude")]
    pub sway_amplitude: f32,
    #[serde(default = "sway_frequency")]
    pub sway_frequency: f32,
}

/// `minecraft:movement.hover`: the move control of a mob that hovers.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementHover {
    /// Maximum turn per tick, in degrees.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
}

/// `minecraft:movement.fly`: the move control of a mob that flies.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementFly {
    /// Maximum turn per tick, in degrees.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
    #[serde(default = "start_speed")]
    pub start_speed: f32,
    #[serde(default = "speed_when_turning")]
    pub speed_when_turning: f32,
}

/// `minecraft:movement.glide`: the move control of a mob that glides (the
/// phantom).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementGlide {
    /// Maximum turn per tick, in degrees.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
    /// Speed the glide starts at.
    #[serde(default = "start_speed")]
    pub start_speed: f32,
    /// Speed the mob adjusts to when it turns quickly.
    #[serde(default = "speed_when_turning")]
    pub speed_when_turning: f32,
}

/// `minecraft:flying_speed`, in blocks per tick.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlyingSpeed {
    #[serde(default = "flying_speed")]
    pub value: f32,
}

/// `minecraft:nameable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nameable {
    #[serde(default = "allow_name_tag_renaming")]
    pub allow_name_tag_renaming: bool,
    #[serde(default = "always_show")]
    pub always_show: bool,
    /// Fired when the entity is named.
    pub default_trigger: Option<EventTrigger>,
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub name_actions: Option<Vec<NameAction>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameAction {
    /// Special name(s) that fire `on_named`.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub name_filter: Option<Vec<String>>,
    pub on_named: Option<EventTrigger>,
}

/// `minecraft:navigation.walk`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavigationWalk {
    #[serde(default = "avoid_damage_blocks")]
    pub avoid_damage_blocks: bool,
    #[serde(default = "avoid_portals")]
    pub avoid_portals: bool,
    #[serde(default = "avoid_sun")]
    pub avoid_sun: bool,
    #[serde(default = "avoid_water")]
    pub avoid_water: bool,
    /// Blocks the pathfinder avoids.
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub blocks_to_avoid: Option<Vec<BlockDescriptor>>,
    #[serde(default = "can_breach")]
    pub can_breach: bool,
    #[serde(default = "can_break_doors")]
    pub can_break_doors: bool,
    pub can_float: Option<bool>,
    #[serde(default = "can_jump")]
    pub can_jump: bool,
    #[serde(default = "can_open_doors")]
    pub can_open_doors: bool,
    #[serde(default = "can_open_iron_doors")]
    pub can_open_iron_doors: bool,
    #[serde(default = "can_pass_doors")]
    pub can_pass_doors: bool,
    #[serde(default = "can_path_from_air")]
    pub can_path_from_air: bool,
    #[serde(default = "can_path_over_lava")]
    pub can_path_over_lava: bool,
    #[serde(default = "can_path_over_water")]
    pub can_path_over_water: bool,
    #[serde(default = "can_sink")]
    pub can_sink: bool,
    #[serde(default = "can_swim")]
    pub can_swim: bool,
    #[serde(default = "can_walk")]
    pub can_walk: bool,
    #[serde(default = "can_walk_in_lava")]
    pub can_walk_in_lava: bool,
    #[serde(default = "is_amphibious")]
    pub is_amphibious: bool,
    /// Path through doors using door annotations.
    pub using_door_annotation: Option<bool>,
}

/// `minecraft:navigation.climb`: the fields of `minecraft:navigation.walk`,
/// for a mob that also climbs walls.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct NavigationClimb(pub NavigationWalk);

/// `minecraft:navigation.generic`: the path permissions of
/// `minecraft:navigation.walk`, read by a navigation that can also swim.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct NavigationGeneric(pub NavigationWalk);

/// `minecraft:navigation.float`: the path permissions of
/// `minecraft:navigation.walk`, read by a navigation through the air (the
/// bat).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct NavigationFloat(pub NavigationWalk);

/// `minecraft:navigation.hover`: the fields of `minecraft:navigation.walk`,
/// for a mob that paths through the air and stays up (the bee, the allay).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct NavigationHover(pub NavigationWalk);

/// `minecraft:navigation.fly`: the fields of `minecraft:navigation.walk`,
/// for a mob that paths through the air and comes down when it has nowhere
/// to go (the parrot).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct NavigationFly(pub NavigationWalk);

/// `minecraft:offspring` (1.26): the offspring half of the old breedable
/// fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offspring {
    #[serde(default = "blend_attributes")]
    pub blend_attributes: bool,
    #[serde(default = "combine_parent_colors")]
    pub combine_parent_colors: bool,
    pub deny_parents_variant: Option<DenyParentsVariant>,
    #[serde(default = "inherit_tamed")]
    pub inherit_tamed: bool,
    pub mutation_factor: Option<MutationFactor>,
    #[serde(default = "mutation_strategy")]
    pub mutation_strategy: MutationStrategy,
    /// Mate identifier → offspring identifier.
    pub offspring_pairs: Option<BTreeMap<String, String>>,
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub parent_centric_attribute_blending: Option<Vec<String>>,
    pub property_inheritance: Option<InheritedProperties>,
    #[serde(default = "variant_mutation_interval")]
    pub random_extra_variant_mutation_interval: VariantInterval,
    #[serde(default = "variant_mutation_interval")]
    pub random_variant_mutation_interval: VariantInterval,
}

/// `minecraft:heartbeat`: the heart the client lets the player hear. Fields
/// after the published form (`minecraft_heartbeat.form.json`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heartbeat {
    /// Seconds between two beats; without one, a second.
    #[serde(default)]
    pub interval: Option<MolangValue>,
    /// Level sound event of a beat; without one, `heartbeat`.
    #[serde(default)]
    pub sound_event: Option<String>,
}

/// `minecraft:pushable_by_block` (1.26.10+, replaces `pushable`): a marker.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushableByBlock {}

/// `minecraft:rideable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rideable {
    /// Seat of the driver.
    #[serde(default = "controlling_seat")]
    pub controlling_seat: i32,
    /// Crouching interactors skip this entity.
    #[serde(default = "crouching_skip_interact")]
    pub crouching_skip_interact: bool,
    #[serde(default = "dismount_mode")]
    pub dismount_mode: DismountMode,
    /// Families that can ride this entity.
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub family_types: Vec<String>,
    #[serde(default = "interact_text")]
    pub interact_text: String,
    #[serde(default = "rider_event")]
    pub on_rider_enter_event: String,
    #[serde(default = "rider_event")]
    pub on_rider_exit_event: String,
    /// Maximum rider width; 0 ignores it.
    #[serde(default = "passenger_max_width")]
    pub passenger_max_width: f32,
    /// Present in old data, unused.
    pub priority: Option<i32>,
    #[serde(default = "pull_in_entities")]
    pub pull_in_entities: bool,
    /// Deprecated spelling of `pull_in_entities`.
    pub pulls_in_entities: Option<bool>,
    #[serde(default = "rider_can_interact")]
    pub rider_can_interact: bool,
    #[serde(default = "seat_count")]
    pub seat_count: i32,
    #[serde(default = "seats", deserialize_with = "super::de::one_or_many")]
    pub seats: Vec<RideableSeat>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RideableSeat {
    pub camera_relax_distance_smoothing: Option<f32>,
    /// Allowed rider rotation in degrees; 181 is unlimited.
    #[serde(default = "lock_rider_rotation")]
    pub lock_rider_rotation: f32,
    pub max_rider_count: Option<i32>,
    #[serde(default = "min_rider_count")]
    pub min_rider_count: i32,
    #[serde(default = "seat_position")]
    pub position: Vec3,
    #[serde(default = "rotate_rider_by")]
    pub rotate_rider_by: MolangValue,
    pub third_person_camera_radius: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DismountMode {
    Default,
    OnTopCenter,
    LookDirection,
}

/// `minecraft:scale`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scale {
    #[serde(default = "scale_value")]
    pub value: f32,
}

/// `minecraft:spawn_egg_interaction`: a marker.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnEggInteraction {}

/// `minecraft:spawn_entity`: one spawn rule at the root, more in `entities`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnEntity {
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub entities: Option<Vec<SpawnEntityEntry>>,
    pub filters: Option<FilterJson>,
    #[serde(default = "spawn_max_wait_time")]
    pub max_wait_time: i32,
    #[serde(default = "spawn_min_wait_time")]
    pub min_wait_time: i32,
    #[serde(default = "num_to_spawn")]
    pub num_to_spawn: i32,
    #[serde(default = "should_leash")]
    pub should_leash: bool,
    #[serde(default = "single_use")]
    pub single_use: bool,
    pub spawn_entity: Option<String>,
    #[serde(default = "spawn_event")]
    pub spawn_event: EventTrigger,
    #[serde(default = "spawn_item")]
    pub spawn_item: String,
    pub spawn_item_event: Option<ActorDefinitionTrigger>,
    #[serde(default = "spawn_method")]
    pub spawn_method: String,
    #[serde(default = "spawn_sound")]
    pub spawn_sound: String,
}

/// One `minecraft:spawn_entity` `entities` rule.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnEntityEntry {
    pub filters: Option<FilterJson>,
    #[serde(default = "spawn_max_wait_time")]
    pub max_wait_time: i32,
    #[serde(default = "spawn_min_wait_time")]
    pub min_wait_time: i32,
    #[serde(default = "num_to_spawn")]
    pub num_to_spawn: i32,
    #[serde(default = "should_leash")]
    pub should_leash: bool,
    #[serde(default = "single_use")]
    pub single_use: bool,
    pub spawn_entity: Option<String>,
    #[serde(default = "spawn_event")]
    pub spawn_event: EventTrigger,
    #[serde(default = "spawn_item")]
    pub spawn_item: String,
    pub spawn_item_event: Option<ActorDefinitionTrigger>,
    #[serde(default = "spawn_method")]
    pub spawn_method: String,
    #[serde(default = "spawn_sound")]
    pub spawn_sound: String,
}

/// `minecraft:type_family`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeFamily {
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub family: Option<Vec<String>>,
}

/// `minecraft:boostable`: items a rider uses to speed the mount up.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boostable {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub boost_items: Vec<BoostItem>,
    /// Seconds a boost lasts.
    #[serde(default = "boost_duration")]
    pub duration: f32,
    /// Factor applied to the normal speed while boosting.
    #[serde(default = "boost_speed_multiplier")]
    pub speed_multiplier: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoostItem {
    /// Durability the item loses per boost.
    #[serde(default = "boost_item_damage")]
    pub damage: i32,
    pub item: String,
    /// The item the boost item becomes once used up.
    pub replace_item: Option<String>,
}

/// `minecraft:color`: the actor's palette colour (0 white … 15 black).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Color {
    #[serde(default = "color_value")]
    pub value: i32,
}

/// `minecraft:angry`: a timed angry state that may spread to nearby actors.
/// Vanilla spells `broadcast_anger` and `broadcast_range` also as
/// `broadcastAnger` and `broadcastRange` (bee, wandering trader).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Angry {
    /// Sound event played every `sound_interval` while angry.
    #[serde(default)]
    pub angry_sound: Option<String>,
    /// Seconds between two angry sounds.
    #[serde(default)]
    pub sound_interval: Option<ValueOrRange<f32>>,
    /// Seconds the actor stays angry; -1 until an event calms it.
    #[serde(default = "angry_duration")]
    pub duration: i32,
    /// Seconds added to `duration`, drawn from `[-delta, delta]`.
    #[serde(default = "angry_duration_delta")]
    pub duration_delta: i32,
    /// Actors the angry actor does not attack.
    #[serde(default)]
    pub filters: Option<FilterJson>,
    /// Other actors of the same definition within `broadcast_range` become
    /// angry too.
    #[serde(default, alias = "broadcastAnger")]
    pub broadcast_anger: bool,
    #[serde(default)]
    pub broadcast_anger_on_attack: bool,
    #[serde(default)]
    pub broadcast_anger_on_being_attacked: bool,
    #[serde(default = "angry_broadcast_when_dying")]
    pub broadcast_anger_when_dying: bool,
    #[serde(default = "angry_broadcast_range", alias = "broadcastRange")]
    pub broadcast_range: i32,
    /// Families the anger spreads to (instead of the same definition).
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub broadcast_targets: Option<Vec<String>>,
    /// Conditions an actor must pass to receive the anger.
    #[serde(default)]
    pub broadcast_filters: Option<FilterJson>,
    /// Fired when the anger ends.
    #[serde(default)]
    pub calm_event: Option<EventTrigger>,
}

/// `minecraft:color2`: the actor's second palette colour.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Color2 {
    #[serde(default = "color2_value")]
    pub value: i32,
}

/// `minecraft:variant`: a per-type visual form id (0 is the base entity).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    #[serde(default = "variant_value")]
    pub value: i32,
}

/// `minecraft:mark_variant`: a second per-type visual form id.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkVariant {
    #[serde(default = "mark_variant_value")]
    pub value: i32,
}

/// `minecraft:skin_id`: a per-type skin id (villager base skins).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinId {
    #[serde(default = "skin_id_value")]
    pub value: i32,
}

/// `minecraft:is_dyeable`: dye items recolour the actor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsDyeable {
    /// Touch-screen button text for dyeing.
    #[serde(default = "dyeable_interact_text")]
    pub interact_text: String,
}

/// `minecraft:item_controllable`: items a rider steers the mount with.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemControllable {
    #[serde(deserialize_with = "super::de::one_or_many")]
    pub control_items: Vec<String>,
}

/// `minecraft:transformation`: the actor turns into another definition.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transformation {
    /// Component groups added to the new actor.
    pub add: Option<TransformationAdd>,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub begin_transform_sound: Vec<String>,
    pub delay: Option<TransformationDelay>,
    #[serde(default = "transformation_flag")]
    pub drop_equipment: bool,
    #[serde(default = "transformation_flag")]
    pub drop_inventory: bool,
    /// The new definition, optionally with a `<spawn event>` suffix.
    pub into: String,
    #[serde(default = "transformation_flag")]
    pub keep_level: bool,
    #[serde(default = "transformation_flag")]
    pub keep_owner: bool,
    #[serde(default = "transformation_flag")]
    pub preserve_equipment: bool,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub transformation_sound: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransformationAdd {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub component_groups: Vec<String>,
}

/// Seconds before transforming, or a delay that nearby blocks can shorten.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum TransformationDelay {
    Seconds(f32),
    Detailed(TransformationDelayDetail),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransformationDelayDetail {
    #[serde(default = "transformation_delay_value")]
    pub block_assist_chance: f32,
    #[serde(default = "transformation_delay_value")]
    pub block_chance: f32,
    #[serde(default = "transformation_delay_block_count")]
    pub block_max: i32,
    #[serde(default = "transformation_delay_block_count")]
    pub block_radius: i32,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub block_types: Vec<String>,
    #[serde(default = "transformation_delay_value")]
    pub range_max: f32,
    #[serde(default = "transformation_delay_value")]
    pub range_min: f32,
    #[serde(default = "transformation_delay_value")]
    pub value: f32,
}

/// `minecraft:attack`: the actor's melee damage and the effect a hit applies.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attack {
    pub damage: FloatRange,
    /// Its level less one.
    #[serde(default)]
    pub effect_amplifier: i32,
    /// Seconds of `effect_name` a hit applies.
    #[serde(default = "attack_effect_duration")]
    pub effect_duration: f32,
    /// The mob effect a hit applies (no effect when absent).
    pub effect_name: Option<String>,
}

/// `minecraft:environment_sensor`: events fired while their filters pass.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentSensor {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub triggers: Vec<ActorDefinitionTrigger>,
}

/// `minecraft:timer`: fires `time_down_event` once the time runs out.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    #[serde(default = "timer_looping")]
    pub looping: bool,
    /// Pick a random time in the `time` range each run.
    #[serde(rename = "randomInterval", default = "timer_random_interval")]
    pub random_interval: bool,
    /// Weighted times in seconds; used instead of `time` when not empty.
    #[serde(default)]
    pub random_time_choices: Vec<TimerChoice>,
    #[serde(default = "timer_time")]
    pub time: FloatRange,
    pub time_down_event: ActorDefinitionTrigger,
}

/// One `random_time_choices` entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimerChoice {
    pub value: f32,
    pub weight: i32,
}

/// `minecraft:equipment`: the loot table the actor's gear is rolled from
/// and per-slot drop chances.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Equipment {
    #[serde(default)]
    pub slot_drop_chance: Vec<SlotDropChance>,
    /// Loot table path relative to the behaviour pack root.
    pub table: Option<String>,
}

/// One `minecraft:equipment` `slot_drop_chance` entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotDropChance {
    pub drop_chance: f32,
    pub slot: EquipmentSlot,
}

/// `minecraft:equip_item`: the actor wears or holds the items it picks up.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquipItem {
    #[serde(default = "equip_item_can_wear_armor")]
    pub can_wear_armor: bool,
    /// Items the actor holds instead of wearing.
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub excluded_items: Vec<ItemDescriptor>,
}

/// `minecraft:shareables`: the items the actor wants and how much of each.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shareables {
    /// Every other item is wanted too (least priority).
    #[serde(default = "shareables_flag")]
    pub all_items: bool,
    #[serde(default = "shareables_amount")]
    pub all_items_max_amount: i32,
    #[serde(default = "shareables_amount")]
    pub all_items_surplus_amount: i32,
    #[serde(default = "shareables_amount")]
    pub all_items_want_amount: i32,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub items: Vec<ShareableItem>,
    /// The actor holds at most one of each wanted item.
    #[serde(default = "shareables_flag")]
    pub singular_pickup: bool,
}

/// One `minecraft:shareables` `items` entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareableItem {
    #[serde(default = "shareables_flag")]
    pub admire: bool,
    #[serde(default = "shareables_flag")]
    pub barter: bool,
    #[serde(default = "shareables_flag")]
    pub consume_item: bool,
    pub craft_into: Option<String>,
    /// Item name (`minecraft:skull:1` names an aux value).
    pub item: String,
    #[serde(default = "shareables_amount")]
    pub max_amount: i32,
    #[serde(default = "shareables_amount")]
    pub pickup_limit: i32,
    #[serde(default = "shareables_flag")]
    pub pickup_only: bool,
    /// 0 is the most wanted.
    #[serde(default = "shareables_priority")]
    pub priority: i32,
    #[serde(default = "shareables_flag")]
    pub stored_in_inventory: bool,
    #[serde(default = "shareables_amount")]
    pub surplus_amount: i32,
    #[serde(default = "shareables_amount")]
    pub want_amount: i32,
}

/// A world difficulty as behaviour packs name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

/// `minecraft:annotation.break_door`: a pathing mob breaks the closed doors
/// in its way.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnotationBreakDoor {
    /// Seconds needed to break through a door.
    #[serde(default = "break_door_break_time")]
    pub break_time: f32,
    /// The lowest world difficulty on which doors are broken.
    #[serde(default = "break_door_min_difficulty")]
    pub min_difficulty: Difficulty,
}

/// An attribute component body: the attribute's `value` and, optionally,
/// its `max`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttributeBody {
    pub value: f32,
    #[serde(default)]
    pub max: Option<f32>,
}

/// `minecraft:follow_range`: how far a mob keeps track of its target (the
/// follow range attribute). Vanilla authors `{"value": v, "max": m}`, and
/// once a bare number.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FollowRange {
    Value(f32),
    Attribute(AttributeBody),
}

/// `minecraft:knockback_resistance`: the knockback resistance attribute.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnockbackResistance {
    pub value: f32,
    #[serde(default)]
    pub max: Option<f32>,
}

/// One box of `minecraft:custom_hit_test`, centred on the actor's position
/// plus `pivot`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hitbox {
    pub width: f32,
    pub height: f32,
    pub pivot: Vec3,
}

/// `minecraft:custom_hit_test`: boxes a player's hit on the actor may land
/// on besides its collision box.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomHitTest {
    #[serde(default)]
    pub hitboxes: Vec<Hitbox>,
}

/// `minecraft:mob_effect_immunity`: effects that are never applied to the
/// actor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobEffectImmunity {
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub mob_effects: Option<Vec<String>>,
}

/// One effect `minecraft:spell_effects` adds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpellEffect {
    pub effect: String,
    /// Seconds.
    pub duration: f32,
    #[serde(default = "spell_effect_amplifier")]
    pub amplifier: i32,
    #[serde(default)]
    pub display_on_screen_animation: bool,
}

/// `minecraft:spell_effects`: effects added to and removed from the actor
/// when the component is applied.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpellEffects {
    #[serde(default)]
    pub add_effects: Option<Vec<SpellEffect>>,
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub remove_effects: Option<Vec<String>>,
}

defaults! {
    spell_effect_amplifier -> i32 = p::SPELL_EFFECTS_AMPLIFIER;
}

/// `minecraft:shooter`: the projectile a mob's ranged attack launches.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shooter {
    /// The projectile actor identifier.
    pub def: String,
    /// The projectile's aux value (a tipped arrow's potion, one more than
    /// the potion id; -1: none).
    #[serde(default = "shooter_aux_val")]
    pub aux_val: i32,
    /// A sound played when the projectile is launched (empty: none).
    #[serde(default)]
    pub sound: String,
    /// Launched as a thrown potion (the witch).
    #[serde(default)]
    pub magic: bool,
    /// Launch speed instead of the projectile's own `power` (0: its own).
    #[serde(default)]
    pub power: f32,
    /// Projectiles chosen by filter, the first whose filters and chance pass
    /// (the witch's potions); `def` when none does.
    #[serde(default)]
    pub projectiles: Vec<ShooterProjectile>,
}

/// One conditional projectile of `minecraft:shooter`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShooterProjectile {
    pub def: String,
    #[serde(default = "shooter_aux_val")]
    pub aux_val: i32,
    /// The shooter is `self`, its target `other`.
    pub filters: Option<FilterJson>,
    /// The chance it is taken once its filters pass.
    #[serde(default = "shooter_projectile_chance")]
    pub chance: f32,
    /// The shooter drops its target after the shot.
    #[serde(default)]
    pub lose_target: bool,
}

defaults! {
    shooter_aux_val -> i32 = p::SHOOTER_AUX_VAL;
    shooter_projectile_chance -> f32 = p::SHOOTER_PROJECTILE_CHANCE;
}

/// `minecraft:behavior.send_event`: cast a spell that fires an event on a
/// nearby actor (the evoker turning a blue sheep red).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BehaviorSendEvent {
    #[serde(default)]
    pub priority: i32,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub control_flags: Vec<GoalsControlFlags>,
    pub event_choices: Vec<SendEventChoice>,
}

/// One spell of `minecraft:behavior.send_event`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendEventChoice {
    #[serde(default)]
    pub min_activation_range: f32,
    #[serde(default = "send_event_max_activation_range")]
    pub max_activation_range: f32,
    /// Seconds.
    #[serde(default)]
    pub cooldown_time: f32,
    /// Seconds.
    pub cast_duration: f32,
    /// `#AARRGGBB`.
    pub particle_color: Color255RGBA,
    #[serde(default)]
    pub weight: f32,
    /// The caster is `self`, the actor the event goes to `other`.
    pub filters: Option<FilterJson>,
    #[serde(default = "undefined_sound")]
    pub start_sound_event: LevelSoundEvent,
    pub sequence: Vec<SendEventStage>,
}

/// One step of a [`SendEventChoice`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendEventStage {
    /// Seconds after the step before.
    #[serde(default)]
    pub base_delay: f32,
    pub event: String,
    #[serde(default = "undefined_sound")]
    pub sound_event: LevelSoundEvent,
}

/// `minecraft:behavior.follow_target_captain`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BehaviorFollowTargetCaptain {
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub follow_distance: f32,
    #[serde(default)]
    pub within_radius: f32,
    #[serde(default = "follow_target_captain_speed_multiplier")]
    pub speed_multiplier: f32,
}

defaults! {
    send_event_max_activation_range -> f32 = p::SEND_EVENT_MAX_ACTIVATION_RANGE;
    undefined_sound -> LevelSoundEvent = LevelSoundEvent::Undefined;
    follow_target_captain_speed_multiplier -> f32 = p::FOLLOW_TARGET_CAPTAIN_SPEED_MULTIPLIER;
}

/// `minecraft:trail`: blocks the actor leaves where it moves (the snow
/// golem's snow). Fields and defaults: the legacy Mojang form
/// `minecraft_trail.form.json`, and the schema of 1.26.70, which renamed the filter
/// and the offset and added the rest.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trail {
    #[serde(default = "trail_block_type")]
    pub block_type: BlockDescriptor,
    /// Conditions on the actor for a block to appear.
    #[serde(alias = "placement_filter")]
    pub spawn_filter: Option<FilterJson>,
    /// From the actor's position: x left/right, y down/up, z back/forward,
    /// at most 16 blocks.
    #[serde(default = "trail_spawn_offset", alias = "offset")]
    pub spawn_offset: Vec3,
    /// How far from the middle blocks appear, 0 to 16.
    #[serde(default)]
    pub extent: i32,
    #[serde(default)]
    pub shape: TrailShape,
    #[serde(default)]
    pub placement_checks: TrailChecks,
    /// What must be there already, all of them; air at the place itself when absent.
    pub placement_conditions: Option<Vec<TrailCondition>>,
    /// Only when the feet come into another block or land.
    #[serde(default)]
    pub place_only_on_block_position_change: bool,
}

/// The pattern of a [`Trail`]'s blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrailShape {
    #[default]
    Corners,
    Square,
    Circle,
}

/// What is checked where a [`Trail`] would put a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrailChecks {
    None,
    /// The `placement_conditions`.
    #[default]
    Block,
    /// The rules of a block that is placed.
    Standard,
}

/// One of a [`Trail`]'s `placement_conditions`: any of these blocks.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrailCondition {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub block_types: Vec<BlockDescriptor>,
    #[serde(default)]
    pub y_offset: i32,
}

defaults! {
    trail_block_type -> BlockDescriptor = BlockDescriptor::String(p::TRAIL_BLOCK_TYPE.to_owned());
    trail_spawn_offset -> Vec3 = Vec3::Array(p::TRAIL_SPAWN_OFFSET);
}

/// `minecraft:dweller`: the actor lives in a village (the iron golem's
/// `minecraft:village_created` group).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dweller {
    #[serde(default)]
    pub dwelling_type: String,
    #[serde(default)]
    pub dweller_role: String,
    #[serde(default)]
    pub can_find_poi: bool,
    #[serde(default)]
    pub can_migrate: bool,
    #[serde(default)]
    pub first_founding_reward: i32,
    #[serde(default)]
    pub update_interval_base: i32,
    #[serde(default)]
    pub update_interval_variant: i32,
    pub preferred_profession: Option<String>,
    pub dwelling_bounds_tolerance: Option<f32>,
}

/// `minecraft:economy_trade_table`: the actor trades with players. Fields and
/// defaults: the published form `minecraft_economy_trade_table.form.json`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EconomyTradeTable {
    #[serde(default)]
    pub convert_trades_economy: bool,
    /// The minor and the major positive gossip a cure gives, as negative
    /// numbers.
    #[serde(default)]
    pub cured_discount: CuredDiscount,
    #[serde(default)]
    pub display_name: String,
    #[serde(default = "economy_trade_hero_demand_discount")]
    pub hero_demand_discount: i32,
    /// The lowest [`Self::cured_discount`] adds up to.
    #[serde(default)]
    pub max_cured_discount: CuredDiscount,
    #[serde(default = "economy_trade_max_nearby_cured_discount")]
    pub max_nearby_cured_discount: i32,
    #[serde(default = "economy_trade_nearby_cured_discount")]
    pub nearby_cured_discount: i32,
    #[serde(default)]
    pub new_screen: bool,
    /// The trades stay with the actor when it transforms.
    #[serde(default)]
    pub persist_trades: bool,
    #[serde(default = "economy_trade_show_trade_screen")]
    pub show_trade_screen: bool,
    /// Path of the trade table in the behaviour pack. Absent in the groups
    /// that only exist to take the component away.
    #[serde(default)]
    pub table: Option<String>,
    #[serde(default)]
    pub use_legacy_price_formula: bool,
}

/// One discount for both kinds, or `[minor, major]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum CuredDiscount {
    Both(i32),
    Pair([i32; 2]),
}

impl Default for CuredDiscount {
    fn default() -> Self {
        Self::Both(0)
    }
}

impl CuredDiscount {
    /// `[minor, major]`.
    pub fn pair(self) -> [i32; 2] {
        match self {
            Self::Both(discount) => [discount; 2],
            Self::Pair(pair) => pair,
        }
    }
}

defaults! {
    economy_trade_hero_demand_discount -> i32 = p::ECONOMY_TRADE_HERO_DEMAND_DISCOUNT;
    economy_trade_max_nearby_cured_discount -> i32 = p::ECONOMY_TRADE_MAX_NEARBY_CURED_DISCOUNT;
    economy_trade_nearby_cured_discount -> i32 = p::ECONOMY_TRADE_NEARBY_CURED_DISCOUNT;
    economy_trade_show_trade_screen -> bool = p::ECONOMY_TRADE_SHOW_TRADE_SCREEN;
}

/// `minecraft:target_nearby_sensor`: events fired as the mob's target comes
/// within `inside_range`, leaves past `outside_range`, or drops out of
/// sight inside the range.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetNearbySensor {
    #[serde(default = "target_nearby_inside_range")]
    pub inside_range: f32,
    #[serde(default = "target_nearby_outside_range")]
    pub outside_range: f32,
    /// The inside events need the target in sight.
    #[serde(default)]
    pub must_see: bool,
    #[serde(default)]
    pub on_inside_range: Option<ActorDefinitionTrigger>,
    #[serde(default)]
    pub on_outside_range: Option<ActorDefinitionTrigger>,
    #[serde(default)]
    pub on_vision_lost_inside_range: Option<ActorDefinitionTrigger>,
}

defaults! {
    target_nearby_inside_range -> f32 = p::TARGET_NEARBY_INSIDE_RANGE;
    target_nearby_outside_range -> f32 = p::TARGET_NEARBY_OUTSIDE_RANGE;
}

/// How `minecraft:looked_at` sets the actors looking at its owner as
/// targets: authored as `false` (never) or a mode name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookedAtSetTarget {
    /// Events only (`"never"` or `false`).
    Never,
    /// The first looking actor becomes the target; scanning stops while the
    /// owner has a target.
    OnceAndStopScanning,
    /// The first looking actor becomes the target; scanning goes on.
    OnceAndKeepScanning,
}

impl<'de> Deserialize<'de> for LookedAtSetTarget {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Flag(bool),
            Mode(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Flag(false) => Ok(Self::Never),
            Raw::Mode(mode) => match mode.as_str() {
                "never" => Ok(Self::Never),
                "once_and_stop_scanning" => Ok(Self::OnceAndStopScanning),
                "once_and_keep_scanning" => Ok(Self::OnceAndKeepScanning),
                other => Err(serde::de::Error::custom(format!(
                    "unknown looked_at set_target {other:?}"
                ))),
            },
            Raw::Flag(true) => Err(serde::de::Error::custom(
                "looked_at set_target true names no mode",
            )),
        }
    }
}

/// A point on the owner a `minecraft:looked_at` sight line aims at.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookAtLocation {
    /// `head`, `body` or `feet`.
    pub location: LookAtAnchor,
    #[serde(default)]
    pub vertical_offset: f32,
}

/// Where on the owner a [`LookAtLocation`] sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookAtAnchor {
    Head,
    Body,
    Feet,
}

/// The block shape a `minecraft:looked_at` sight line is blocked by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineOfSightObstruction {
    Outline,
    Collision,
    CollisionForCamera,
}

/// A `minecraft:looked_at` event: a trigger, plus the `filter` field the
/// vanilla creaking authors (`"self"`) beside the usual ones.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookedAtEvent {
    pub event: String,
    #[serde(default)]
    pub filters: Option<FilterJson>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub filter: Option<String>,
}

/// `minecraft:looked_at`: notices actors looking at the owner (the
/// enderman's stare, the creaking).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookedAt {
    /// Degrees; at one block when `scale_fov_by_distance`.
    #[serde(default = "looked_at_field_of_view")]
    pub field_of_view: f32,
    #[serde(default)]
    pub filters: Option<FilterJson>,
    #[serde(default)]
    pub find_players_only: bool,
    #[serde(default = "looked_at_obstruction")]
    pub line_of_sight_obstruction_type: LineOfSightObstruction,
    #[serde(default)]
    pub look_at_locations: Option<Vec<LookAtLocation>>,
    /// Seconds before scanning again after a detection.
    #[serde(default)]
    pub looked_at_cooldown: Option<ValueOrRange<f32>>,
    #[serde(default)]
    pub looked_at_event: Option<LookedAtEvent>,
    /// Seconds an actor must look without a break.
    #[serde(default = "looked_at_min_duration")]
    pub min_looked_at_duration: f32,
    #[serde(default)]
    pub not_looked_at_event: Option<LookedAtEvent>,
    #[serde(default = "looked_at_scale_fov")]
    pub scale_fov_by_distance: bool,
    #[serde(default = "looked_at_search_radius")]
    pub search_radius: f32,
    #[serde(default = "looked_at_set_target")]
    pub set_target: LookedAtSetTarget,
}

defaults! {
    looked_at_field_of_view -> f32 = p::LOOKED_AT_FIELD_OF_VIEW;
    looked_at_obstruction -> LineOfSightObstruction = LineOfSightObstruction::Collision;
    looked_at_min_duration -> f32 = p::LOOKED_AT_MIN_DURATION;
    looked_at_scale_fov -> bool = p::LOOKED_AT_SCALE_FOV_BY_DISTANCE;
    looked_at_search_radius -> f32 = p::LOOKED_AT_SEARCH_RADIUS;
    looked_at_set_target -> LookedAtSetTarget = LookedAtSetTarget::Never;
}

/// `minecraft:npc`: a mob players talk to and operators edit.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Npc {
    /// How clients draw the NPC's screen (`picker_offsets`,
    /// `portrait_offsets`) and its looks (`skin_list`, each with its `variant`).
    /// Kept as authored: the server hands it on.
    pub npc_data: serde_json::Value,
}

/// `minecraft:reflect_projectiles`: projectiles that hit the owner bounce off
/// it (the breeze). Fields after the published form
/// (`minecraft_reflect_projectiles.form.json`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReflectProjectiles {
    /// Degrees added to the projectile's heading around the y axis.
    #[serde(default)]
    pub azimuth_angle: Option<MolangValue>,
    /// Degrees added to its pitch.
    #[serde(default)]
    pub elevation_angle: Option<MolangValue>,
    /// The projectile types that bounce, without their namespace.
    pub reflected_projectiles: Vec<String>,
    /// Scales the projectile's speed.
    #[serde(default)]
    pub reflection_scale: Option<MolangValue>,
    #[serde(default = "reflection_sound")]
    pub reflection_sound: String,
}

defaults! {
    reflection_sound -> String = "reflect".to_owned();
}

/// `minecraft:teleport`: random teleports, and teleports toward a target.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Teleport {
    #[serde(default = "teleport_dark_chance")]
    pub dark_teleport_chance: f32,
    #[serde(default = "teleport_light_chance")]
    pub light_teleport_chance: f32,
    /// Seconds.
    #[serde(default = "teleport_max_time")]
    pub max_random_teleport_time: f32,
    /// Seconds.
    #[serde(default = "teleport_min_time")]
    pub min_random_teleport_time: f32,
    #[serde(default = "teleport_cube")]
    pub random_teleport_cube: Vec3,
    #[serde(default = "teleport_random")]
    pub random_teleports: bool,
    #[serde(default = "teleport_target_distance")]
    pub target_distance: f32,
    #[serde(default = "teleport_target_chance")]
    pub target_teleport_chance: f32,
    /// Vanilla authors it on the enderman; not in the published form.
    #[serde(default)]
    pub teleports_on_projectile_hit: bool,
}

defaults! {
    teleport_dark_chance -> f32 = p::TELEPORT_DARK_CHANCE;
    teleport_light_chance -> f32 = p::TELEPORT_LIGHT_CHANCE;
    teleport_max_time -> f32 = p::TELEPORT_MAX_RANDOM_TIME;
    teleport_min_time -> f32 = p::TELEPORT_MIN_RANDOM_TIME;
    teleport_cube -> Vec3 = p::TELEPORT_RANDOM_CUBE;
    teleport_random -> bool = p::TELEPORT_RANDOM_TELEPORTS;
    teleport_target_distance -> f32 = p::TELEPORT_TARGET_DISTANCE;
    teleport_target_chance -> f32 = p::TELEPORT_TARGET_CHANCE;
}

/// `minecraft:variable_max_auto_step`: how high the mob steps up without
/// jumping.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariableMaxAutoStep {
    #[serde(default = "auto_step_base")]
    pub base_value: f32,
    /// While a player controls the mob.
    #[serde(default = "auto_step_controlled")]
    pub controlled_value: f32,
    /// On a block that prevents jumping.
    #[serde(default = "auto_step_jump_prevented")]
    pub jump_prevented_value: f32,
}

defaults! {
    auto_step_base -> f32 = p::VARIABLE_MAX_AUTO_STEP_BASE;
    auto_step_controlled -> f32 = p::VARIABLE_MAX_AUTO_STEP_CONTROLLED;
    auto_step_jump_prevented -> f32 = p::VARIABLE_MAX_AUTO_STEP_JUMP_PREVENTED;
}

/// `minecraft:movement.jump`: the hopping move control (slimes, magma
/// cubes): the mob moves only while it hops and waits `jump_delay` seconds
/// on the ground before each hop.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementJump {
    /// Seconds to wait on the ground before the next hop, drawn per hop.
    pub jump_delay: FloatRange,
    /// Degrees the body turns per tick at most.
    #[serde(default = "movement_jump_max_turn")]
    pub max_turn: f32,
}

/// `minecraft:area_attack`: damage dealt to every matching actor near the
/// mob's box.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaAttack {
    pub cause: Option<ActorDamageCause>,
    /// Seconds before the mob can hurt again.
    #[serde(default = "area_attack_damage_cooldown")]
    pub damage_cooldown: f32,
    #[serde(default = "area_attack_damage_per_tick")]
    pub damage_per_tick: f32,
    /// How close (blocks) an actor must be.
    #[serde(default = "area_attack_damage_range")]
    pub damage_range: f32,
    pub entity_filter: Option<FilterJson>,
    /// The death message a kill shows instead of the cause's (the sulfur
    /// cube).
    pub death_message_override: Option<String>,
    /// Whether the mob is the damage source (the sulfur cube authors
    /// `false`); absent means the published default.
    pub use_self_as_damage_source: Option<bool>,
    #[serde(default = "area_attack_play_attack_sound")]
    pub play_attack_sound: bool,
}

defaults! {
    movement_jump_max_turn -> f32 = p::MOVEMENT_JUMP_MAX_TURN;
    area_attack_damage_per_tick -> f32 = p::AREA_ATTACK_DAMAGE_PER_TICK;
    area_attack_damage_range -> f32 = p::AREA_ATTACK_DAMAGE_RANGE;
    area_attack_damage_cooldown -> f32 = p::AREA_ATTACK_DAMAGE_COOLDOWN;
    area_attack_play_attack_sound -> bool = p::AREA_ATTACK_PLAY_ATTACK_SOUND;
}

/// `minecraft:movement.skip`: the hopping move control of a mob that walks
/// paths in hops (the rabbit); `minecraft:jump.dynamic` shapes the hops.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementSkip {
    /// Maximum turn per tick, in degrees.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
}

/// `minecraft:attack_cooldown`: fires its event once the time runs out;
/// target filters test for the component to hold off new targets.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttackCooldown {
    pub attack_cooldown_complete_event: ActorDefinitionTrigger,
    /// Seconds: a number or `[min, max]`.
    pub attack_cooldown_time: FloatRange,
}

/// `minecraft:entity_sensor`: events fired by how many nearby actors pass a
/// filter.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitySensor {
    #[serde(default = "entity_sensor_find_players_only")]
    pub find_players_only: bool,
    /// The subsensors' ranges are added to the mob's own size.
    #[serde(default = "entity_sensor_relative_range")]
    pub relative_range: bool,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub subsensors: Vec<EntitySubsensor>,
}

/// One `subsensors` entry of [`EntitySensor`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitySubsensor {
    /// Seconds between two looks, on top of the one-tick delay; negative for
    /// none.
    #[serde(default = "entity_sensor_cooldown")]
    pub cooldown: f32,
    pub event: EventTrigger,
    pub event_filters: Option<FilterJson>,
    /// Negative: no maximum.
    #[serde(default = "entity_sensor_maximum_count")]
    pub maximum_count: i32,
    #[serde(default = "entity_sensor_minimum_count")]
    pub minimum_count: i32,
    /// Horizontal and vertical distance in blocks.
    #[serde(default = "entity_sensor_range")]
    pub range: [f32; 2],
    /// Every nearby actor must pass the filter.
    #[serde(default = "entity_sensor_require_all")]
    pub require_all: bool,
    #[serde(default = "entity_sensor_y_offset")]
    pub y_offset: f32,
}

/// `minecraft:genetics`: the genes a mob carries, how they pass to its
/// offspring and the events they fire when it is created.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Genetics {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub genes: Vec<Gene>,
    /// Chance that a bred allele is a random one instead of a parent's.
    #[serde(default = "genetics_mutation_rate")]
    pub mutation_rate: f32,
}

/// One gene of [`Genetics`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gene {
    pub name: String,
    pub allele_range: ValueOrRange<i32>,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub genetic_variants: Vec<GeneticVariant>,
    /// Overrides the component's rate when not negative.
    #[serde(default = "gene_mutation_rate")]
    pub mutation_rate: f32,
    /// Main alleles come from the parents' main alleles and hidden ones from
    /// their hidden ones.
    #[serde(default = "gene_use_simplified_breeding")]
    pub use_simplified_breeding: bool,
}

/// One `genetic_variants` entry: its event fires when every allele condition
/// it sets holds (a negative number sets none).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneticVariant {
    pub birth_event: ActorDefinitionTrigger,
    pub both_allele: Option<ValueOrRange<i32>>,
    pub either_allele: Option<ValueOrRange<i32>>,
    pub hidden_allele: Option<ValueOrRange<i32>>,
    pub main_allele: Option<ValueOrRange<i32>>,
}

/// How long `minecraft:mob_effect` gives its effect.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum MobEffectTime {
    Seconds(f32),
    /// `"infinite"`.
    Named(String),
}

/// `minecraft:mob_effect`: an effect given to matching actors that come
/// close.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobEffect {
    #[serde(default)]
    pub ambient: bool,
    /// Seconds between two applications.
    #[serde(default)]
    pub cooldown_time: f32,
    #[serde(default = "mob_effect_range")]
    pub effect_range: f32,
    #[serde(default = "mob_effect_time")]
    pub effect_time: MobEffectTime,
    pub entity_filter: Option<FilterJson>,
    pub mob_effect: String,
}

/// `minecraft:movement.amphibious`: a move control that swims in water and
/// walks on land.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementAmphibious {
    /// Degrees per tick.
    #[serde(default = "max_turn")]
    pub max_turn: f32,
}

/// `minecraft:drying_out_timer`: how long a water animal lasts out of water
/// and rain.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DryingOutTimer {
    /// Seconds.
    #[serde(default)]
    pub total_time: f32,
    /// Seconds a splash water bottle adds.
    #[serde(default)]
    pub water_bottle_refill_time: f32,
    pub dried_out_event: Option<EventTrigger>,
    pub stopped_drying_out_event: Option<EventTrigger>,
    pub recover_after_dried_out_event: Option<EventTrigger>,
}

/// `minecraft:bribeable`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bribeable {
    /// Seconds before the entity can be bribed again.
    #[serde(default = "bribe_cooldown")]
    pub bribe_cooldown: f32,
    #[serde(default, deserialize_with = "super::de::optional_one_or_many")]
    pub bribe_items: Option<Vec<String>>,
}

/// `minecraft:combat_regeneration`: whoever kills the mob's target gets
/// Regeneration I and loses Mining Fatigue.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CombatRegeneration {
    #[serde(default)]
    pub apply_to_family: bool,
    #[serde(default)]
    pub apply_to_self: bool,
    #[serde(default = "combat_regeneration_duration")]
    pub regeneration_duration: MobEffectTime,
}

defaults! {
    bribe_cooldown -> f32 = p::BRIBE_COOLDOWN;
    combat_regeneration_duration -> MobEffectTime =
        MobEffectTime::Seconds(p::COMBAT_REGENERATION_DURATION);
}

defaults! {
    entity_sensor_find_players_only -> bool = p::ENTITY_SENSOR_FIND_PLAYERS_ONLY;
    entity_sensor_relative_range -> bool = p::ENTITY_SENSOR_RELATIVE_RANGE;
    entity_sensor_cooldown -> f32 = p::ENTITY_SENSOR_COOLDOWN;
    entity_sensor_maximum_count -> i32 = p::ENTITY_SENSOR_MAXIMUM_COUNT;
    entity_sensor_minimum_count -> i32 = p::ENTITY_SENSOR_MINIMUM_COUNT;
    entity_sensor_range -> [f32; 2] = p::ENTITY_SENSOR_RANGE;
    entity_sensor_require_all -> bool = p::ENTITY_SENSOR_REQUIRE_ALL;
    entity_sensor_y_offset -> f32 = p::ENTITY_SENSOR_Y_OFFSET;
    genetics_mutation_rate -> f32 = p::GENETICS_MUTATION_RATE;
    gene_mutation_rate -> f32 = p::GENE_MUTATION_RATE;
    gene_use_simplified_breeding -> bool = p::GENE_USE_SIMPLIFIED_BREEDING;
    mob_effect_range -> f32 = p::MOB_EFFECT_RANGE;
    mob_effect_time -> MobEffectTime = MobEffectTime::Seconds(p::MOB_EFFECT_TIME);
}

/// `minecraft:inside_block_notifier`: events as the actor enters and leaves
/// blocks.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InsideBlockNotifier {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub block_list: Vec<WatchedBlock>,
}

/// One `block_list` entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchedBlock {
    pub block: WatchedBlockStates,
    pub entered_block_event: Option<ActorDefinitionTrigger>,
    pub exited_block_event: Option<ActorDefinitionTrigger>,
}

/// A block, and the values some of its states must have.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchedBlockStates {
    pub name: String,
    #[serde(default)]
    pub states: BTreeMap<String, serde_json::Value>,
}

/// `minecraft:is_collidable`: other actors collide with this one.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsCollidable {}

/// `minecraft:peek`: events as the actor's shell opens and closes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peek {
    pub on_close: Option<ActorDefinitionTrigger>,
    pub on_open: Option<ActorDefinitionTrigger>,
    pub on_target_open: Option<ActorDefinitionTrigger>,
}

/// `minecraft:rail_movement`: the actor runs on rails.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RailMovement {
    /// Blocks a tick.
    #[serde(default = "rail_movement_max_speed")]
    pub max_speed: f32,
}

/// `minecraft:rail_sensor`: what happens as the actor passes an activator
/// rail.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RailSensor {
    #[serde(default)]
    pub check_block_types: bool,
    #[serde(default = "rail_sensor_eject_on_activate")]
    pub eject_on_activate: bool,
    #[serde(default)]
    pub eject_on_deactivate: bool,
    pub on_activate: Option<ActorDefinitionTrigger>,
    pub on_deactivate: Option<ActorDefinitionTrigger>,
    #[serde(default = "rail_sensor_tick_command_block_on_activate")]
    pub tick_command_block_on_activate: bool,
    #[serde(default)]
    pub tick_command_block_on_deactivate: bool,
}

defaults! {
    rail_movement_max_speed -> f32 = p::RAIL_MOVEMENT_MAX_SPEED;
    rail_sensor_eject_on_activate -> bool = p::RAIL_SENSOR_EJECT_ON_ACTIVATE;
    rail_sensor_tick_command_block_on_activate -> bool =
        p::RAIL_SENSOR_TICK_COMMAND_BLOCK_ON_ACTIVATE;
}

/// `minecraft:group_size`: how many actors around this one pass a filter.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupSize {
    /// What a counted actor must pass.
    pub filters: Option<FilterJson>,
    #[serde(default = "group_size_radius")]
    pub radius: f32,
}

/// `minecraft:block_sensor`: events fired when a listed block breaks nearby.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockSensor {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub on_break: Vec<BlockSensorBreak>,
    #[serde(default = "block_sensor_radius")]
    pub sensor_radius: f32,
    /// What the break's source must pass; absent: every break counts.
    pub sources: Option<FilterJson>,
}

/// One `minecraft:block_sensor` `on_break` entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockSensorBreak {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub block_list: Vec<String>,
    pub on_block_broken: String,
}

/// `minecraft:break_blocks`: blocks the actor breaks as it moves.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakBlocks {
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub breakable_blocks: Vec<String>,
}

/// `minecraft:ravager_blocked`: what happens when the actor's hit is blocked.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RavagerBlocked {
    #[serde(default = "ravager_blocked_knockback_strength")]
    pub knockback_strength: f32,
    #[serde(default, deserialize_with = "super::de::one_or_many")]
    pub reaction_choices: Vec<BlockedReaction>,
}

/// One `minecraft:ravager_blocked` reaction; without a `value` nothing happens.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockedReaction {
    pub weight: u32,
    pub value: Option<ActorDefinitionTrigger>,
}

/// `minecraft:celebrate_hunt`: the actor celebrates a kill.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CelebrateHunt {
    /// Others with the component within `radius` celebrate too.
    #[serde(default = "celebrate_hunt_broadcast")]
    pub broadcast: bool,
    pub celebrate_sound: Option<String>,
    /// What the killed actor must pass.
    pub celebration_targets: Option<FilterJson>,
    /// Seconds.
    #[serde(default = "celebrate_hunt_duration")]
    pub duration: i32,
    #[serde(default = "celebrate_hunt_radius")]
    pub radius: f32,
    /// Seconds between two celebration sounds.
    pub sound_interval: Option<ValueOrRange<f32>>,
}

/// `minecraft:inventory`: the slots the actor carries items in.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    #[serde(default)]
    pub additional_slots_per_strength: i32,
    #[serde(default)]
    pub can_be_siphoned_from: bool,
    /// The screen the inventory opens as (`horse`, `minecart_chest`, ...).
    #[serde(default = "inventory_container_type")]
    pub container_type: String,
    #[serde(default = "inventory_size")]
    pub inventory_size: i32,
    /// The items are not dropped on death.
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub restrict_to_owner: bool,
}

defaults! {
    ravager_blocked_knockback_strength -> f32 = p::RAVAGER_BLOCKED_KNOCKBACK_STRENGTH;
    group_size_radius -> f32 = p::GROUP_SIZE_RADIUS;
    block_sensor_radius -> f32 = p::BLOCK_SENSOR_RADIUS;
    celebrate_hunt_broadcast -> bool = p::CELEBRATE_HUNT_BROADCAST;
    celebrate_hunt_duration -> i32 = p::CELEBRATE_HUNT_DURATION;
    celebrate_hunt_radius -> f32 = p::CELEBRATE_HUNT_RADIUS;
    inventory_container_type -> String = p::INVENTORY_CONTAINER_TYPE.to_owned();
    inventory_size -> i32 = p::INVENTORY_SIZE;
}

macro_rules! dynamic_bodies {
    ($($name:ident),* $(,)?) => {
        $(impl ComponentBody for $name {
            const COMPONENT: ActorComponent = ActorComponent::$name;
        })*

        /// Components with a hand-written body.
        #[cfg(test)]
        pub(super) const DYNAMIC: &[ActorComponent] = &[$(ActorComponent::$name),*];

        pub(super) fn decode_dynamic(
            component: ActorComponent,
            body: &serde_json::Value,
        ) -> Result<bool, String> {
            match component {
                $(ActorComponent::$name => decode::<$name>(body).map(|_| true),)*
                _ => Ok(false),
            }
        }
    };
}

dynamic_bodies!(
    Ageable,
    AirDragModifier,
    Angry,
    AnnotationBreakDoor,
    AmbientSoundInterval,
    AreaAttack,
    Attack,
    AttackCooldown,
    Balloonable,
    BehaviorFloatTempt,
    BehaviorFollowTargetCaptain,
    BehaviorPanic,
    BehaviorSendEvent,
    BehaviorTempt,
    BlockSensor,
    Boostable,
    Bounciness,
    Breathable,
    Breedable,
    Bribeable,
    BreakBlocks,
    Buoyant,
    CelebrateHunt,
    Color,
    Color2,
    CombatRegeneration,
    ConditionalBandwidthOptimization,
    CustomHitTest,
    DamageSensor,
    DashAction,
    Despawn,
    DryingOutTimer,
    Dweller,
    EconomyTradeTable,
    EntitySensor,
    EnvironmentSensor,
    EquipItem,
    Equipment,
    Equippable,
    Explode,
    FlyingSpeed,
    FollowRange,
    FreeCameraControlled,
    FrictionModifier,
    Genetics,
    Giveable,
    GroupSize,
    Healable,
    Health,
    Heartbeat,
    HorseJumpStrength,
    HurtOnCondition,
    InsideBlockNotifier,
    Inventory,
    IsCollidable,
    IsDyeable,
    ItemControllable,
    KnockbackResistance,
    LavaMovement,
    Leashable,
    LeashableTo,
    Loot,
    LookedAt,
    MarkVariant,
    MobEffect,
    MobEffectImmunity,
    Movement,
    MovementAmphibious,
    MovementBasic,
    MovementFly,
    MovementGeneric,
    MovementGlide,
    MovementHover,
    MovementJump,
    MovementSkip,
    MovementSoundDistanceOffset,
    MovementSway,
    Nameable,
    NavigationClimb,
    NavigationFloat,
    NavigationFly,
    NavigationGeneric,
    NavigationHover,
    NavigationWalk,
    Npc,
    Offspring,
    Peek,
    PushableByBlock,
    RailMovement,
    RailSensor,
    RavagerBlocked,
    ReflectProjectiles,
    Rideable,
    Scale,
    Scheduler,
    Shareables,
    Shooter,
    Sittable,
    SkinId,
    SpawnEggInteraction,
    SpawnEntity,
    SpellEffects,
    Strength,
    Tameable,
    TargetNearbySensor,
    Teleport,
    Trail,
    Transformation,
    Timer,
    Trusting,
    TypeFamily,
    UnderwaterMountBreathing,
    UnderwaterMovement,
    VariableMaxAutoStep,
    Variant,
    VerticalMovementAction,
    WaterMovement,
);
