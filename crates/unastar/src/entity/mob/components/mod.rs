//! Runtime state for the behaviour-pack components vanilla mobs use.
//!
//! Every component a supported mob declares is registered here as a typed
//! [`ComponentKindsBuilder`] kind: the authored JSON is decoded into the
//! generated body (`unastar_data::actor_components::body`, unknown fields
//! rejected) and compiled once at startup into a plain ECS component. Item
//! names, filters and Molang are parsed here too, so no JSON or name lookup
//! happens on a tick. One file per component family holds its runtime
//! components, its compile error and its registration; the systems that
//! consume them live in `mob::{ai, combat, interaction, life, net}`.
//!
//! A few components are accepted without server-side behaviour; see
//! [`ACCEPTED_WITHOUT_BEHAVIOUR`] for the list and the reason for each.

pub mod ambient;
pub mod angry;
pub mod avoid_block;
pub mod axolotl;
pub mod bandwidth;
pub mod block_filter;
pub mod block_trigger;
pub mod blocks;
pub mod body;
pub mod breeding;
pub mod breeze;
pub mod buoyant;
pub mod caravan;
pub mod carry;
pub mod color;
pub mod common;
pub mod crossbow;
pub mod damage_sensor;
pub mod dash;
pub mod despawn;
pub mod dig;
pub mod dolphin;
pub mod doors;
pub mod effect_aura;
pub mod entity_sensor;
pub mod equipment;
pub mod explode;
pub mod flight;
pub mod fox;
pub mod frog;
pub mod genetics;
pub mod glide;
pub mod goals;
pub mod golem;
pub mod group;
pub mod home;
pub mod hostile;
pub mod hurt_on_condition;
pub mod interact;
pub mod jump_to_block;
pub mod knockback;
pub mod leap;
pub mod leash;
pub mod liquid;
pub mod looked_at;
pub mod loot;
pub mod mount;
pub mod move_to_block;
pub mod movement;
pub mod ocelot;
pub mod panda;
pub mod piglin;
pub mod potion;
pub mod prioritized;
pub mod raid_garden;
pub mod ram;
pub mod ranged;
pub mod riding;
pub mod scheduler;
pub mod sensors;
pub mod shearing;
pub mod shore;
pub mod silverfish;
pub mod sit;
pub mod skip;
pub mod slime;
pub mod spawn_entity;
pub mod spell;
pub mod stats;
pub mod storage;
pub mod swim;
pub mod tame;
pub mod target_triggers;
pub mod teleport;
pub mod timer_flags;
pub mod trader;
pub mod transformation;
pub mod variant;
pub mod vex;
pub mod village;
pub mod village_life;
pub mod wither;

use std::sync::Arc;

use unastar_data::actor_components::{ActorComponent, body as bodies};

pub use ambient::AmbientSoundConfig;
pub use avoid_block::{AvoidBlockGoal, FleeSound};
pub use axolotl::{CombatRegenerationConfig, PlayDeadGoal};
pub use bandwidth::{BandwidthOptimization, BandwidthValues};
pub use blocks::{
    BlockClimber, FreezingImmune, FreezingVulnerable, NamedBlocks, SlowdownImmunity,
    StandsOnPowderSnow,
};
pub use body::{
    BreathableConfig, CannotBeAttacked, NameableConfig, NotPickableFromInside, Pushable,
};
pub use breeding::{AgeableConfig, BreedableConfig, FeedEntry, OffspringConfig};
pub use breeze::{
    FireAtTargetGoal, JumpAroundTargetGoal, MoveAroundTargetGoal, ReflectConfig, ShotPoint,
};
pub use buoyant::BuoyantConfig;
pub use caravan::FollowCaravanGoal;
pub use carry::{CarryBlocks, OffsetRange, PlaceBlockGoal, TakeBlockGoal};
pub use color::{ActorColor, DyeableConfig};
pub use common::{ItemMatcher, SelfEvent, insert, insert_infallible};
pub use crossbow::ChargeHeldItemGoal;
pub use damage_sensor::{DamageSensorConfig, DealsDamageRule, SensorTrigger};
pub use dash::DashConfig;
pub use despawn::{DespawnConfig, InstantDespawn};
pub use dolphin::{BribeableConfig, RandomBreachGoal, SwimUpForBreathGoal, SwimWithEntityGoal};
pub use entity_sensor::{EntitySensorClock, EntitySensorConfig};
pub use equipment::{
    EquipItemConfig, EquipItemGoal, EquipmentConfig, PickupItemsGoal, ShareablesConfig,
};
pub use flight::{
    AirNavigation, FloatNavigation, FloatWanderGoal, FlyingSpeed, RandomFlyGoal, RandomHoverGoal,
};
pub use frog::{CroakGoal, EatMobGoal};
pub use genetics::GeneticsConfig;
pub use glide::{CircleAnchorGoal, GlideMovement, SwoopGoal};
pub use goals::{
    BreedGoal, EatBlockGoal, EatBlockPair, FleeSunGoal, FloatGoal, FollowParentGoal, GoalBase,
    LookAtEntityGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal,
};
pub use golem::{MoveTowardsTargetGoal, TargetWhenPushedGoal, TrailConfig};
pub use group::{GroupSize, GroupSizeConfig};
pub use home::{GoHomeGoal, Home, HomeRange, HomeRestrictionGoal};
pub use hostile::{
    AttackConfig, BurnsInDaylightConfig, HurtByTargetGoal, MeleeAttackGoal, MeleeReach,
    NearestAttackableTargetGoal, SwellGoal,
};
pub use hurt_on_condition::{HurtCondition, HurtOnConditionConfig};
pub use interact::{
    InteractConfig, InteractParticle, Interaction, SpawnEggInteraction, SpawnItems,
};
pub use jump_to_block::JumpToBlockGoal;
pub use knockback::{KnockbackPower, KnockbackRules};
pub use leap::LeapAtTargetGoal;
pub use leash::{LeashRules, LeashableConfig, LeashableToConfig};
pub use liquid::{LavaMovementConfig, MoveToLiquidGoal, RiseToLiquidLevelGoal};
pub use looked_at::LookedAtConfig;
pub use loot::{ExperienceRewardConfig, LootConfig};
pub use mount::{RideTamedGoal, RunAroundGoal, TamemountConfig, WasdControlled};
pub use move_to_block::{GrowsCrop, MoveToBlockGoal};
pub use movement::{AutoStepConfig, BasicMovementConfig, JumpConfig, WalkNavigationConfig};
pub use ocelot::{Gait, OcelotAttackGoal};
pub use piglin::{
    AdmireItemConfig, AdmireItemGoal, BarterConfig, BarterGoal, BlockSensorConfig,
    CelebrateHuntConfig,
};
pub use potion::DrinkPotionGoal;
pub use prioritized::PrioritizedTargetGoal;
pub use raid_garden::RaidGardenGoal;
pub use ram::{AttackCooldown, RamAttackGoal};
pub use ranged::{
    AvoidEntry, AvoidMobTypeGoal, ChargedAttack, RangedAttackGoal, ShooterChoice, ShooterConfig,
};
pub use riding::{FindMountGoal, MountPathingGoal, PlayerSteeredGoal, RideableConfig};
pub use sensors::{EnvironmentSensorConfig, TargetNearbySensorConfig, TargetZone, Timer};
pub use shore::{
    AmphibiousMovement, BlockSeek, DryingOutConfig, EggRoom, LayEggGoal, MoveToLandGoal,
    MoveToWaterGoal, StompTurtleEggGoal,
};
pub use silverfish::{InfestedBlocks, MergeWithStoneGoal, WakeUpFriendsGoal};
pub use sit::LookAroundAndSitGoal;
pub use skip::{DynamicJump, SkipMovement};
pub use slime::{
    AreaAttackConfig, HopAttackGoal, HopFloatGoal, HopKeepJumpingGoal, HopMovementConfig,
    HopRandomDirectionGoal,
};
pub use spawn_entity::{SpawnEntityConfig, SpawnEntityTimers, SpawnRule, SpawnTimer, Spawned};
pub use spell::{SendEventGoal, SummonEntityGoal};
pub use storage::{EquippableConfig, InventoryConfig};
pub use tame::{
    BegGoal, FollowOwnerGoal, HealableConfig, OwnerHurtByTargetGoal, OwnerHurtTargetGoal,
    SittableConfig, StayWhileSittingGoal, TameableConfig, TeleportToOwnerGoal, TrustingConfig,
};
pub use target_triggers::{
    OnFriendlyAnger, OnHurt, OnHurtByPlayer, OnTargetAcquired, OnTargetEscape, TargetTrigger,
};
pub use teleport::TeleportConfig;
pub use timer_flags::{TimerFlagConfig, TimerFlagGoal};
pub use transformation::{TransformationConfig, TransformationDue};
pub use vex::{ChargeAttackGoal, DamageOverTime};
pub use wither::{HighestDamageGoal, LookAtTargetGoal, WitherSkullsGoal};

use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::registry::ItemRegistry;
use common::inert;

/// Components accepted so the vanilla definition compiles, with no
/// server-side behaviour implemented yet, and why that is acceptable now.
/// `docs/research/mob-runtime-constants.md` mirrors this list.
pub const ACCEPTED_WITHOUT_BEHAVIOUR: &[(ActorComponent, &str)] = &[
    (
        ActorComponent::Balloonable,
        "balloons are an Education Edition item absent from vanilla survival",
    ),
    (
        ActorComponent::Transformation,
        "a transformation with added component groups or a kept owner has no \
         behaviour: what BDS keeps across those is not measured",
    ),
    (
        ActorComponent::BehaviorFindUnderwaterTreasure,
        "no structure's place is known once its chunks are generated: a \
         bribed dolphin has no shipwreck or ruin to lead to",
    ),
    (
        ActorComponent::BehaviorUseKineticWeapon,
        "kinetic (spear) weapon use: the item kinetic_weapon component and \
         spear charge attacks are not implemented; a zombie holding a spear \
         still attacks with behavior.melee_box_attack",
    ),
    (
        ActorComponent::DimensionBound,
        "keeps an arrow or trident out of portals, and changing dimension \
         is not implemented",
    ),
    (
        ActorComponent::Transient,
        "keeps the actor out of saved worlds, and projectiles, the only \
         actors with it that spawn, are never saved",
    ),
    (
        ActorComponent::GameEventMovementTracking,
        "emits flap/move/swim game events, which only vibration listeners \
         (sculk sensors, wardens, allays) consume; vibrations are not implemented",
    ),
    (
        ActorComponent::BehaviorMoveThroughVillage,
        "a golem does not patrol its village at night",
    ),
    (
        ActorComponent::BehaviorOfferFlower,
        "offers a poppy to a village child, which takes none yet \
         (behavior.take_flower)",
    ),
    (
        ActorComponent::PreferredPath,
        "path searches weigh no block costs: the iron golem walks the \
         shortest path instead of preferring village paths",
    ),
    (
        ActorComponent::BehaviorPetSleepWithOwner,
        "a cat does not lie down on its sleeping owner's bed",
    ),
    (
        ActorComponent::OnWakeWithOwner,
        "fires when a pet slept with its owner, which none does \
         (behavior.pet_sleep_with_owner)",
    ),
    (
        ActorComponent::BehaviorDropItemFor,
        "the cat's morning gift: only a cat that slept with its owner gets \
         the group (on_wake_with_owner)",
    ),
    (
        ActorComponent::BehaviorOcelotSitOnBlock,
        "a tamed cat does not look for chests, beds and furnaces to sit on",
    ),
    (
        ActorComponent::BehaviorCelebrate,
        "raiders celebrate a lost raid, and raids are not implemented; \
         `start_celebrating` alone changes nothing",
    ),
    (
        ActorComponent::BehaviorFollowTargetCaptain,
        "patrols are not implemented: a follower has no captain",
    ),
    (
        ActorComponent::BehaviorHoldGround,
        "patrols are not implemented: a patrolling pillager does not wait \
         for its target to come near",
    ),
    (
        ActorComponent::BehaviorMoveToRandomBlock,
        "patrols are not implemented: a captain leads nobody anywhere",
    ),
    (
        ActorComponent::BehaviorMoveToVillage,
        "patrols and raids are not implemented; only raiders use the goal",
    ),
    (
        ActorComponent::BehaviorStrollTowardsVillage,
        "a fox does not stroll to a village at night",
    ),
    (
        ActorComponent::CanJoinRaid,
        "raids are not implemented; there is none to join",
    ),
    (
        ActorComponent::BehaviorHide,
        "villagers do not hide in a house when a bell rings: raids are not \
         implemented",
    ),
    (
        ActorComponent::Hide,
        "marks a mob that hides (behavior.hide)",
    ),
    (
        ActorComponent::BehaviorCelebrateSurvive,
        "villagers celebrate a raid they survived, and raids are not implemented",
    ),
    (
        ActorComponent::BehaviorMoveOutdoors,
        "only a villager celebrating a survived raid gets the goal",
    ),
    (
        ActorComponent::BehaviorMoveIndoors,
        "a villager does not look for a roof in the evening; it goes to its bed \
         at night",
    ),
    (
        ActorComponent::BehaviorExploreOutskirts,
        "a villager without work strolls instead of walking to the edge of its \
         village",
    ),
    (
        ActorComponent::ManagedWanderingTrader,
        "marks the wandering trader the world sent (minecraft:scheduled); what \
         BDS does with the mark is not known",
    ),
    (
        ActorComponent::BehaviorInspectBookshelf,
        "librarians do not walk to bookshelves",
    ),
    (
        ActorComponent::BehaviorPlay,
        "village children do not play tag",
    ),
    (
        ActorComponent::BehaviorTakeFlower,
        "no iron golem offers a village child a poppy (behavior.offer_flower)",
    ),
];

/// Register every mob component kind (besides the core kinds of
/// `entity::definition`: its literal components, flags and families, and
/// the projectile kind of `entity::projectile`).
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
    items: &Arc<ItemRegistry>,
) -> Result<(), DefinitionError> {
    goals::register_component_kinds(builder)?;
    flight::register_component_kinds(builder)?;
    glide::register_component_kinds(builder)?;
    move_to_block::register_component_kinds(builder)?;
    movement::register_component_kinds(builder)?;
    body::register_component_kinds(builder)?;
    blocks::register_component_kinds(builder)?;
    hurt_on_condition::register_component_kinds(builder)?;
    despawn::register_component_kinds(builder)?;
    explode::register_component_kinds(builder)?;
    doors::register_component_kinds(builder)?;
    breeding::register_component_kinds(builder)?;
    loot::register_component_kinds(builder)?;
    interact::register_component_kinds(builder)?;
    bandwidth::register_component_kinds(builder)?;
    leash::register_component_kinds(builder)?;
    inert::<bodies::Balloonable>(builder)?;
    transformation::register_component_kinds(builder)?;
    inert::<bodies::GameEventMovementTracking>(builder)?;
    inert::<bodies::BehaviorFindUnderwaterTreasure>(builder)?;
    inert::<bodies::BehaviorUseKineticWeapon>(builder)?;
    inert::<bodies::DimensionBound>(builder)?;
    inert::<bodies::Transient>(builder)?;
    inert::<bodies::BehaviorMoveThroughVillage>(builder)?;
    inert::<bodies::BehaviorOfferFlower>(builder)?;
    inert::<bodies::PreferredPath>(builder)?;
    golem::register_component_kinds(builder)?;
    inert::<bodies::BehaviorPetSleepWithOwner>(builder)?;
    inert::<bodies::OnWakeWithOwner>(builder)?;
    inert::<bodies::BehaviorDropItemFor>(builder)?;
    inert::<bodies::BehaviorOcelotSitOnBlock>(builder)?;
    inert::<bodies::BehaviorCelebrate>(builder)?;
    inert::<bodies::BehaviorFollowTargetCaptain>(builder)?;
    inert::<bodies::BehaviorHoldGround>(builder)?;
    inert::<bodies::BehaviorMoveToRandomBlock>(builder)?;
    inert::<bodies::BehaviorMoveToVillage>(builder)?;
    inert::<bodies::CanJoinRaid>(builder)?;
    inert::<bodies::BehaviorHide>(builder)?;
    inert::<bodies::Hide>(builder)?;
    inert::<bodies::BehaviorCelebrateSurvive>(builder)?;
    inert::<bodies::BehaviorMoveOutdoors>(builder)?;
    inert::<bodies::BehaviorMoveIndoors>(builder)?;
    inert::<bodies::BehaviorExploreOutskirts>(builder)?;
    inert::<bodies::ManagedWanderingTrader>(builder)?;
    trader::register_component_kinds(builder)?;
    inert::<bodies::BehaviorInspectBookshelf>(builder)?;
    inert::<bodies::BehaviorPlay>(builder)?;
    inert::<bodies::BehaviorTakeFlower>(builder)?;
    village::register_component_kinds(builder)?;
    village_life::register_component_kinds(builder)?;
    inert::<bodies::BehaviorStrollTowardsVillage>(builder)?;
    fox::register_component_kinds(builder)?;
    panda::register_component_kinds(builder)?;
    dig::register_component_kinds(builder)?;
    scheduler::register_component_kinds(builder)?;
    ranged::register_component_kinds(builder)?;
    riding::register_component_kinds(builder)?;
    hostile::register_component_kinds(builder)?;
    sensors::register_component_kinds(builder)?;
    color::register_component_kinds(builder)?;
    shearing::register_component_kinds(builder)?;
    silverfish::register_component_kinds(builder)?;
    slime::register_component_kinds(builder)?;
    damage_sensor::register_component_kinds(builder)?;
    ambient::register_component_kinds(builder)?;
    spawn_entity::register_component_kinds(builder, items)?;
    equipment::register_component_kinds(builder, items)?;
    knockback::register_component_kinds(builder)?;
    leap::register_component_kinds(builder)?;
    liquid::register_component_kinds(builder)?;
    sit::register_component_kinds(builder)?;
    caravan::register_component_kinds(builder)?;
    dash::register_component_kinds(builder)?;
    variant::register_component_kinds(builder)?;
    target_triggers::register_component_kinds(builder)?;
    stats::register_component_kinds(builder)?;
    teleport::register_component_kinds(builder)?;
    looked_at::register_component_kinds(builder)?;
    carry::register_component_kinds(builder)?;
    vex::register_component_kinds(builder)?;
    skip::register_component_kinds(builder)?;
    wither::register_component_kinds(builder)?;
    breeze::register_component_kinds(builder)?;
    super::boss::bar::register_component_kinds(builder)?;
    raid_garden::register_component_kinds(builder)?;
    ram::register_component_kinds(builder)?;
    jump_to_block::register_component_kinds(builder)?;
    genetics::register_component_kinds(builder)?;
    entity_sensor::register_component_kinds(builder)?;
    timer_flags::register_component_kinds(builder)?;
    effect_aura::register_component_kinds(builder)?;
    swim::register_component_kinds(builder)?;
    tame::register_component_kinds(builder)?;
    ocelot::register_component_kinds(builder)?;
    potion::register_component_kinds(builder)?;
    crossbow::register_component_kinds(builder)?;
    spell::register_component_kinds(builder)?;
    avoid_block::register_component_kinds(builder)?;
    group::register_component_kinds(builder)?;
    home::register_component_kinds(builder)?;
    piglin::register_component_kinds(builder)?;
    prioritized::register_component_kinds(builder)?;
    shore::register_component_kinds(builder)?;
    dolphin::register_component_kinds(builder)?;
    axolotl::register_component_kinds(builder)?;
    frog::register_component_kinds(builder)?;
    storage::register_component_kinds(builder)?;
    mount::register_component_kinds(builder)?;
    buoyant::register_component_kinds(builder)?;
    angry::register_component_kinds(builder)
}
