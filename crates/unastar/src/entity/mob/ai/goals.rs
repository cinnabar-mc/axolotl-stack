//! The behaviour-pack goals a vanilla passive mob runs.
//!
//! Each authored `minecraft:behavior.*` component present on the mob becomes
//! one [`GoalSpec`] with its authored priority and the control flags of its
//! goal kind; [`GoalContext`] implements the selector callbacks and owns the
//! per-goal runtime state through [`GoalStates`].

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use rand::rngs::StdRng;

use super::control::{Body, LookControl, MoveControl, PathFollower, wrap_degrees, yaw_toward};
use super::deliver::Recipient;
use super::nearby::{MobView, Nearby, PlayerView};
use super::path::{
    FailedSearches, PathBlockTable, PathfinderScratch, SearchTurn, SearchedBlocks, WalkBudget,
    WalkPolicy, find_path, ground_below, random_targets,
};
use unastar_data::actor_identifiers::ActorType;

use crate::entity::components::PhysicsBody;
use crate::entity::goal_selector::{GoalCallbacks, GoalControls, GoalId, GoalKind, GoalSpec};
use crate::entity::mob::combat::ram::RamWork;
use crate::entity::mob::components::copper_golem::{
    OfferFlowerGoal, TakeFlowerGoal, TransportItemsGoal,
};
use crate::entity::mob::components::raider::CelebrateGoal;
use crate::entity::mob::components::soar::FloatTemptGoal;
use crate::entity::mob::components::village_life::DefendVillageGoal;
use crate::entity::mob::components::village_walks::PreferredPath;
use crate::entity::mob::components::{
    AdmireItemGoal, AquaticChargeGoal, AvoidBlockGoal, AvoidMobTypeGoal, BarterGoal, BreedGoal,
    BreedableConfig, ChargeAttackGoal, ChargeHeldItemGoal, Cry, DrinkPotionGoal, EatBlockGoal,
    EquipItemGoal, FindMountGoal, FireAtTargetGoal, FleeSunGoal, FloatGoal, FloatWanderGoal,
    FollowParentGoal, GoHomeGoal, GroupSize, GuardianAttackGoal, HighestDamageGoal,
    HomeRestrictionGoal, HopAttackGoal, HopFloatGoal, HopKeepJumpingGoal, HopRandomDirectionGoal,
    HurtByTargetGoal, JumpAroundTargetGoal, JumpToBlockGoal, LeapAtTargetGoal, LeashableConfig,
    LookAtEntityGoal, LookAtPlayerGoal, LookAtTargetGoal, MeleeAttackGoal, MergeWithStoneGoal,
    MountPathingGoal, MoveAroundTargetGoal, MoveToBlockGoal, MoveTowardsTargetGoal,
    NearestAttackableTargetGoal, PanicGoal, PickupItemsGoal, PlaceBlockGoal, PlayerSteeredGoal,
    PrioritizedTargetGoal, RaidGardenGoal, RamAttackGoal, RandomFlyGoal, RandomHoverGoal,
    RandomLookAroundGoal, RandomStrollGoal, RangedAttackGoal, SelfEvent, SendEventGoal,
    SummonEntityGoal, SwellGoal, TakeBlockGoal, TargetWhenPushedGoal, TemptGoal,
    UseKineticWeaponGoal, WakeUpFriendsGoal, WalkNavigationConfig, WitherSkullsGoal,
};
use crate::entity::mob::constants::{
    BREED_CHECK_TICKS, BREED_HEAD_TURN, BREED_MAX_PARTNER_DIST, BREED_SEARCH, BREED_TOUCH_DIST,
    FOLLOW_PARENT_MAX_DIST, FOLLOW_PARENT_MIN_DIST, FOLLOW_PARENT_REPATH_TICKS,
    FOLLOW_PARENT_SEARCH, LOOK_AT_PLAYER_HEAD_TURN, LOOK_IDLE_HEAD_TURN, PANIC_RANGE_XZ,
    PANIC_RANGE_Y, PANIC_RECENT_HURT_TICKS, PANIC_REPATH_TICKS, PLAYER_BOX_WIDTH, SWELL_HISS_TICK,
    TEMPT_COOLDOWN_TICKS, TEMPT_DEFAULT_RADIUS, TEMPT_DEFAULT_STOP_DISTANCE, TEMPT_HEAD_TURN,
    TEMPT_REPATH_TICKS, TEMPT_SCARE_DISTANCE, TEMPT_SCARE_MOVE, TEMPT_SCARE_TURN,
};
use crate::entity::mob::events::{MobFacts, held_item};
use crate::entity::mob::life::pets::sits_out_breeding;
use crate::entity::mob::state::{InLove, LastHurt, MateRequest};
use crate::entity::mob::{MobArchetype, MobKind};
use crate::entity::navigation::{WalkMovement, WalkNavigation, WalkWaypoint};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::contact::lava_feet;
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;

/// The goal kinds, numbered as their selector ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    Float,
    Panic,
    Breed,
    Tempt,
    FollowParent,
    RandomStroll,
    LookAtPlayer,
    RandomLookAround,
    EatBlock,
    HurtByTarget,
    NearestAttackableTarget,
    MeleeAttack,
    PickupItems,
    EquipItem,
    FleeSun,
    RangedAttack,
    AvoidMobType,
    MergeWithStone,
    WakeUpFriends,
    Swell,
    HopFloat,
    HopAttack,
    HopRandomDirection,
    HopKeepJumping,
    FloatWander,
    ChargeAttack,
    LookAtEntity,
    LeapAtTarget,
    TakeBlock,
    PlaceBlock,
    MoveTowardsTarget,
    TargetWhenPushed,
    RaidGarden,
    RamAttack,
    JumpToBlock,
    TimerFlag1,
    TimerFlag2,
    TimerFlag3,
    MountPathing,
    FindMount,
    ControlledByPlayer,
    RandomSwim,
    SwimWander,
    SwimIdle,
    SquidLeaveGround,
    SquidIdle,
    SquidDive,
    SquidStranded,
    SquidFlee,
    DrinkPotion,
    ChargeHeldItem,
    SummonEntity,
    SendEvent,
    /// Native: walk to the holder of the lead (`super::leash`).
    Leash,
    StayWhileSitting,
    FollowOwner,
    TeleportToOwner,
    OwnerHurtByTarget,
    OwnerHurtTarget,
    Beg,
    OcelotAttack,
    HighestDamage,
    WitherSkulls,
    LookAtTarget,
    FireAtTarget,
    JumpAroundTarget,
    MoveAroundTarget,
    AvoidBlock,
    AdmireItem,
    Barter,
    GoHome,
    NearestPrioritizedTarget,
    TradeWithPlayer,
    LookAtTradingPlayer,
    Sleep,
    Work,
    Mingle,
    ReturnToDwelling,
    DefendVillage,
    MakeLove,
    ReceiveLove,
    ShareItems,
    HarvestFarm,
    FertilizeFarm,
    TradeInterest,
    DrinkMilk,
    FollowCaptain,
    HoldGround,
    RandomBlock,
    MoveToVillage,
    Cheer,
    KnockbackRoar,
    Hide,
    CheerSurvival,
    MoveToWater,
    MoveToLand,
    LayEgg,
    StompTurtleEgg,
    SwimUpForBreath,
    RandomBreach,
    SwimWithEntity,
    FindUnderwaterTreasure,
    PlayDead,
    Croak,
    EatMob,
    HomeRestriction,
    MoveToBlock,
    RandomHover,
    RandomFly,
    CircleAnchor,
    Swoop,
    GuardianAttack,
    AquaticCharge,
    GiveToOwner,
    GiveToNoteBlock,
    StayNearNoteBlock,
    Emerge,
    Dig,
    Roar,
    SonicBoom,
    Investigate,
    Sniff,
    FollowMob,
    // The land animals' (`super::land`).
    Nap,
    FindCover,
    Pounce,
    EatCarriedItem,
    DefendTrusted,
    LayDown,
    RandomSitting,
    Snacking,
    Scared,
    Sneeze,
    Roll,
    SearchAndDig,
    /// The goals of a mount with a player on it (`super::ride_tamed`).
    RunAround,
    RideTamed,
    RiseToLiquidLevel,
    MoveToLiquid,
    LookAroundAndSit,
    FollowCaravan,
    TransportItems,
    TakeFlower,
    OfferFlower,
    SitOnBlock,
    UseKineticWeapon,
    /// The walks of a village (`super::village_walks`).
    ExploreOutskirts,
    InspectBookshelf,
    MoveIndoors,
    MoveOutdoors,
    MoveThroughVillage,
    StrollTowardsVillage,
    Play,
    /// A cat and its owner's night (`super::pet_night`).
    SleepWithOwner,
    DropItemFor,
}

impl Goal {
    const ALL: [Goal; 155] = [
        Goal::Float,
        Goal::Panic,
        Goal::Breed,
        Goal::Tempt,
        Goal::FollowParent,
        Goal::RandomStroll,
        Goal::LookAtPlayer,
        Goal::RandomLookAround,
        Goal::EatBlock,
        Goal::HurtByTarget,
        Goal::NearestAttackableTarget,
        Goal::MeleeAttack,
        Goal::PickupItems,
        Goal::EquipItem,
        Goal::FleeSun,
        Goal::RangedAttack,
        Goal::AvoidMobType,
        Goal::MergeWithStone,
        Goal::WakeUpFriends,
        Goal::Swell,
        Goal::HopFloat,
        Goal::HopAttack,
        Goal::HopRandomDirection,
        Goal::HopKeepJumping,
        Goal::FloatWander,
        Goal::ChargeAttack,
        Goal::LookAtEntity,
        Goal::LeapAtTarget,
        Goal::TakeBlock,
        Goal::PlaceBlock,
        Goal::MoveTowardsTarget,
        Goal::TargetWhenPushed,
        Goal::RaidGarden,
        Goal::RamAttack,
        Goal::JumpToBlock,
        Goal::TimerFlag1,
        Goal::TimerFlag2,
        Goal::TimerFlag3,
        Goal::MountPathing,
        Goal::FindMount,
        Goal::ControlledByPlayer,
        Goal::RandomSwim,
        Goal::SwimWander,
        Goal::SwimIdle,
        Goal::SquidLeaveGround,
        Goal::SquidIdle,
        Goal::SquidDive,
        Goal::SquidStranded,
        Goal::SquidFlee,
        Goal::DrinkPotion,
        Goal::ChargeHeldItem,
        Goal::SummonEntity,
        Goal::SendEvent,
        Goal::Leash,
        Goal::StayWhileSitting,
        Goal::FollowOwner,
        Goal::TeleportToOwner,
        Goal::OwnerHurtByTarget,
        Goal::OwnerHurtTarget,
        Goal::Beg,
        Goal::OcelotAttack,
        Goal::HighestDamage,
        Goal::WitherSkulls,
        Goal::LookAtTarget,
        Goal::FireAtTarget,
        Goal::JumpAroundTarget,
        Goal::MoveAroundTarget,
        Goal::AvoidBlock,
        Goal::AdmireItem,
        Goal::Barter,
        Goal::GoHome,
        Goal::NearestPrioritizedTarget,
        Goal::TradeWithPlayer,
        Goal::LookAtTradingPlayer,
        Goal::Sleep,
        Goal::Work,
        Goal::Mingle,
        Goal::ReturnToDwelling,
        Goal::DefendVillage,
        Goal::MakeLove,
        Goal::ReceiveLove,
        Goal::ShareItems,
        Goal::HarvestFarm,
        Goal::FertilizeFarm,
        Goal::TradeInterest,
        Goal::DrinkMilk,
        Goal::FollowCaptain,
        Goal::HoldGround,
        Goal::RandomBlock,
        Goal::MoveToVillage,
        Goal::Cheer,
        Goal::KnockbackRoar,
        Goal::Hide,
        Goal::CheerSurvival,
        Goal::MoveToWater,
        Goal::MoveToLand,
        Goal::LayEgg,
        Goal::StompTurtleEgg,
        Goal::SwimUpForBreath,
        Goal::RandomBreach,
        Goal::SwimWithEntity,
        Goal::FindUnderwaterTreasure,
        Goal::PlayDead,
        Goal::Croak,
        Goal::EatMob,
        Goal::HomeRestriction,
        Goal::MoveToBlock,
        Goal::RandomHover,
        Goal::RandomFly,
        Goal::CircleAnchor,
        Goal::Swoop,
        Goal::GuardianAttack,
        Goal::AquaticCharge,
        Goal::GiveToOwner,
        Goal::GiveToNoteBlock,
        Goal::StayNearNoteBlock,
        Goal::Emerge,
        Goal::Dig,
        Goal::Roar,
        Goal::SonicBoom,
        Goal::Investigate,
        Goal::Sniff,
        Goal::FollowMob,
        Goal::Nap,
        Goal::FindCover,
        Goal::Pounce,
        Goal::EatCarriedItem,
        Goal::DefendTrusted,
        Goal::LayDown,
        Goal::RandomSitting,
        Goal::Snacking,
        Goal::Scared,
        Goal::Sneeze,
        Goal::Roll,
        Goal::SearchAndDig,
        Goal::RunAround,
        Goal::RideTamed,
        Goal::RiseToLiquidLevel,
        Goal::MoveToLiquid,
        Goal::LookAroundAndSit,
        Goal::FollowCaravan,
        Goal::TransportItems,
        Goal::TakeFlower,
        Goal::OfferFlower,
        Goal::SitOnBlock,
        Goal::UseKineticWeapon,
        Goal::ExploreOutskirts,
        Goal::InspectBookshelf,
        Goal::MoveIndoors,
        Goal::MoveOutdoors,
        Goal::MoveThroughVillage,
        Goal::StrollTowardsVillage,
        Goal::Play,
        Goal::SleepWithOwner,
        Goal::DropItemFor,
    ];

    /// Its number is its place in [`Goal::ALL`] (checked below).
    pub fn id(self) -> GoalId {
        GoalId(self as u16)
    }

    fn from_id(id: GoalId) -> Self {
        Self::ALL[usize::from(id.0)]
    }

    /// The goal kind's native controls; `behavior.eat_block`,
    /// `behavior.pickup_items`, `behavior.equip_item`, `behavior.flee_sun`,
    /// `behavior.float_wander` and the silverfish goals may author their
    /// own.
    pub(super) fn controls(self) -> GoalControls {
        match self {
            Goal::Float => GoalControls::JUMP,
            Goal::Panic | Goal::FollowParent | Goal::RandomStroll | Goal::FleeSun | Goal::Leash => {
                GoalControls::MOVE
            }
            Goal::Breed | Goal::Tempt | Goal::RandomLookAround => {
                GoalControls::MOVE | GoalControls::LOOK
            }
            Goal::LookAtPlayer | Goal::LookAtEntity => GoalControls::LOOK,
            Goal::EatBlock => crate::entity::mob::constants::EAT_BLOCK_DEFAULT_CONTROLS,
            Goal::HurtByTarget
            | Goal::NearestAttackableTarget
            | Goal::NearestPrioritizedTarget
            | Goal::TargetWhenPushed
            | Goal::OwnerHurtByTarget
            | Goal::OwnerHurtTarget
            | Goal::DefendVillage => GoalControls::TARGET,
            Goal::MoveTowardsTarget | Goal::AvoidBlock | Goal::GoHome => GoalControls::MOVE,
            Goal::AdmireItem => GoalControls::MOVE | GoalControls::LOOK,
            Goal::Barter => GoalControls::NONE,
            Goal::RunAround => GoalControls::MOVE,
            Goal::RideTamed => GoalControls::MOVE | GoalControls::LOOK,
            // The pet, cat and villager goals carry their controls
            // (`owner::goal_specs`, `villager::goal_specs`).
            Goal::TradeWithPlayer
            | Goal::LookAtTradingPlayer
            | Goal::Sleep
            | Goal::Work
            | Goal::Mingle
            | Goal::ReturnToDwelling
            | Goal::MakeLove
            | Goal::ReceiveLove
            | Goal::ShareItems
            | Goal::HarvestFarm
            | Goal::FertilizeFarm
            | Goal::TradeInterest
            | Goal::FollowCaptain
            | Goal::HoldGround
            | Goal::RandomBlock
            | Goal::MoveToVillage
            | Goal::Cheer
            | Goal::KnockbackRoar
            | Goal::Hide
            | Goal::CheerSurvival => GoalControls::NONE,
            Goal::StayWhileSitting
            | Goal::FollowOwner
            | Goal::TeleportToOwner
            | Goal::Beg
            | Goal::OcelotAttack => GoalControls::NONE,
            Goal::HighestDamage => GoalControls::TARGET,
            Goal::WitherSkulls => GoalControls::NONE,
            Goal::LookAtTarget => GoalControls::LOOK,
            Goal::FireAtTarget => GoalControls::MOVE | GoalControls::LOOK,
            Goal::JumpAroundTarget => GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
            Goal::MoveAroundTarget => GoalControls::MOVE,
            Goal::MeleeAttack | Goal::PickupItems => GoalControls::MOVE | GoalControls::LOOK,
            Goal::EquipItem => GoalControls::NONE,
            Goal::RangedAttack => GoalControls::MOVE | GoalControls::LOOK,
            Goal::AvoidMobType | Goal::MergeWithStone | Goal::Swell => GoalControls::MOVE,
            Goal::WakeUpFriends | Goal::TakeBlock | Goal::PlaceBlock => GoalControls::NONE,
            Goal::HopFloat | Goal::HopKeepJumping => GoalControls::MOVE | GoalControls::JUMP,
            Goal::HopAttack | Goal::HopRandomDirection => GoalControls::LOOK,
            Goal::FloatWander => GoalControls::NONE,
            Goal::ChargeAttack => GoalControls::MOVE | GoalControls::LOOK,
            Goal::LeapAtTarget => GoalControls::MOVE | GoalControls::JUMP,
            Goal::DefendTrusted => GoalControls::TARGET,
            // They always take the controls of their component.
            Goal::Nap
            | Goal::FindCover
            | Goal::Pounce
            | Goal::EatCarriedItem
            | Goal::LayDown
            | Goal::RandomSitting
            | Goal::Snacking
            | Goal::Scared
            | Goal::Sneeze
            | Goal::Roll
            | Goal::SearchAndDig
            | Goal::TransportItems
            | Goal::TakeFlower
            | Goal::OfferFlower => GoalControls::NONE,
            Goal::RaidGarden | Goal::RamAttack => GoalControls::MOVE | GoalControls::LOOK,
            Goal::JumpToBlock => GoalControls::MOVE | GoalControls::LOOK | GoalControls::JUMP,
            Goal::TimerFlag1 | Goal::TimerFlag2 | Goal::TimerFlag3 => GoalControls::NONE,
            Goal::MountPathing | Goal::FindMount => GoalControls::MOVE,
            Goal::ControlledByPlayer => GoalControls::MOVE | GoalControls::LOOK,
            Goal::RandomSwim | Goal::SwimWander | Goal::SwimIdle => GoalControls::MOVE,
            Goal::SquidLeaveGround
            | Goal::SquidIdle
            | Goal::SquidDive
            | Goal::SquidStranded
            | Goal::SquidFlee => GoalControls::NONE,
            Goal::DrinkPotion | Goal::DrinkMilk => GoalControls::NONE,
            Goal::ChargeHeldItem | Goal::SummonEntity | Goal::SendEvent => {
                GoalControls::MOVE | GoalControls::LOOK
            }
            // Their components carry the controls (`super::shore::goal_specs`).
            Goal::MoveToWater
            | Goal::MoveToLand
            | Goal::LayEgg
            | Goal::StompTurtleEgg
            | Goal::SwimUpForBreath
            | Goal::RandomBreach
            | Goal::SwimWithEntity
            | Goal::FindUnderwaterTreasure
            | Goal::PlayDead
            | Goal::Croak
            | Goal::EatMob => GoalControls::MOVE,
            // These carry their controls (`flight::goal_specs`,
            // `glide::goal_specs`, `deliver::goal_specs`, `warden::goal_specs`
            // and below).
            Goal::Emerge
            | Goal::Dig
            | Goal::Roar
            | Goal::SonicBoom
            | Goal::Investigate
            | Goal::Sniff
            | Goal::GiveToOwner
            | Goal::GiveToNoteBlock
            | Goal::StayNearNoteBlock
            | Goal::FollowMob
            | Goal::HomeRestriction
            | Goal::MoveToBlock
            | Goal::RandomHover
            | Goal::RandomFly
            | Goal::CircleAnchor
            | Goal::Swoop => GoalControls::MOVE,
            Goal::GuardianAttack | Goal::AquaticCharge | Goal::UseKineticWeapon => {
                GoalControls::MOVE | GoalControls::LOOK
            }
            // These carry their controls (`goal_specs` of their modules).
            Goal::RiseToLiquidLevel
            | Goal::MoveToLiquid
            | Goal::LookAroundAndSit
            | Goal::FollowCaravan
            | Goal::SitOnBlock
            | Goal::ExploreOutskirts
            | Goal::InspectBookshelf
            | Goal::MoveIndoors
            | Goal::MoveOutdoors
            | Goal::MoveThroughVillage
            | Goal::StrollTowardsVillage
            | Goal::Play
            | Goal::SleepWithOwner
            | Goal::DropItemFor => GoalControls::NONE,
        }
    }
}

/// `from_id` finds a goal by its place in [`Goal::ALL`], so a goal listed out
/// of the enum's order would run as another one: this fails the build instead.
const _: () = {
    let mut place = 0;
    while place < Goal::ALL.len() {
        assert!(
            Goal::ALL[place] as usize == place,
            "Goal::ALL is not in the order of the enum"
        );
        place += 1;
    }
};

/// The timer flag goals by slot.
const TIMER_FLAG_GOALS: [Goal; 3] = [Goal::TimerFlag1, Goal::TimerFlag2, Goal::TimerFlag3];

/// The goal specs of the mob's current composition, in a stable order.
pub fn goal_specs(world: &World, entity: Entity, out: &mut Vec<GoalSpec>) {
    out.clear();
    let entity = world.entity(entity);
    super::owner::goal_specs(entity, out);
    super::deliver::goal_specs(entity, out);
    super::warden::goal_specs(entity, out);
    super::follow_mob::goal_specs(entity, out);
    super::villager::goal_specs(entity, out);
    super::patrol::goal_specs(entity, out);
    super::ride_tamed::goal_specs(entity, out);
    let priorities = [
        (Goal::Float, entity.get::<FloatGoal>().map(|g| g.priority)),
        (
            Goal::Panic,
            entity.get::<PanicGoal>().map(|g| g.base.priority),
        ),
        (
            Goal::Breed,
            entity.get::<BreedGoal>().map(|g| g.base.priority),
        ),
        (
            Goal::Tempt,
            entity
                .get::<TemptGoal>()
                .or_else(|| entity.get::<FloatTemptGoal>().map(|goal| &goal.0))
                .map(|g| g.base.priority),
        ),
        (
            Goal::FollowParent,
            entity.get::<FollowParentGoal>().map(|g| g.base.priority),
        ),
        (
            Goal::RandomStroll,
            entity.get::<RandomStrollGoal>().map(|g| g.base.priority),
        ),
        (
            Goal::LookAtPlayer,
            entity.get::<LookAtPlayerGoal>().map(|g| g.priority),
        ),
        (
            Goal::LookAtEntity,
            entity.get::<LookAtEntityGoal>().map(|g| g.0.priority),
        ),
        (
            Goal::RandomLookAround,
            entity.get::<RandomLookAroundGoal>().map(|g| g.priority),
        ),
    ];
    out.extend(priorities.into_iter().filter_map(|(goal, priority)| {
        Some(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Normal,
            priority: priority?,
            controls: goal.controls(),
        })
    }));
    if let Some(goal) = entity.get::<EatBlockGoal>() {
        out.push(GoalSpec {
            id: Goal::EatBlock.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<FloatWanderGoal>() {
        out.push(GoalSpec {
            id: Goal::FloatWander.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<ChargeAttackGoal>() {
        out.push(GoalSpec {
            id: Goal::ChargeAttack.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<FleeSunGoal>() {
        out.push(GoalSpec {
            id: Goal::FleeSun.id(),
            kind: GoalKind::Normal,
            priority: goal.base.priority,
            controls: goal.controls,
        });
    }
    let targets = [
        (
            Goal::HurtByTarget,
            entity.get::<HurtByTargetGoal>().map(|g| g.base.priority),
        ),
        (
            Goal::NearestAttackableTarget,
            entity
                .get::<NearestAttackableTargetGoal>()
                .map(|g| g.base.priority),
        ),
        (
            Goal::TargetWhenPushed,
            entity
                .get::<TargetWhenPushedGoal>()
                .map(|g| g.base.priority),
        ),
        (
            Goal::HighestDamage,
            entity.get::<HighestDamageGoal>().map(|g| g.base.priority),
        ),
        (
            Goal::NearestPrioritizedTarget,
            entity.get::<PrioritizedTargetGoal>().map(|g| g.priority),
        ),
        (
            Goal::DefendVillage,
            entity.get::<DefendVillageGoal>().map(|g| g.base.priority),
        ),
    ];
    out.extend(targets.into_iter().filter_map(|(goal, priority)| {
        Some(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Target,
            priority: priority?,
            controls: goal.controls(),
        })
    }));
    if let Some(goal) = entity.get::<MeleeAttackGoal>() {
        out.push(GoalSpec {
            id: Goal::MeleeAttack.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<MoveTowardsTargetGoal>() {
        out.push(GoalSpec {
            id: Goal::MoveTowardsTarget.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<PickupItemsGoal>() {
        out.push(GoalSpec {
            id: Goal::PickupItems.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<EquipItemGoal>() {
        out.push(GoalSpec {
            id: Goal::EquipItem.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<RangedAttackGoal>() {
        out.push(GoalSpec {
            id: Goal::RangedAttack.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<AvoidMobTypeGoal>() {
        out.push(GoalSpec {
            id: Goal::AvoidMobType.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<MergeWithStoneGoal>() {
        out.push(GoalSpec {
            id: Goal::MergeWithStone.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<WakeUpFriendsGoal>() {
        out.push(GoalSpec {
            id: Goal::WakeUpFriends.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    if let Some(goal) = entity.get::<TakeBlockGoal>() {
        out.push(GoalSpec {
            id: Goal::TakeBlock.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: Goal::TakeBlock.controls(),
        });
    }
    if let Some(goal) = entity.get::<PlaceBlockGoal>() {
        out.push(GoalSpec {
            id: Goal::PlaceBlock.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: Goal::PlaceBlock.controls(),
        });
    }
    if entity.contains::<LeashableConfig>() {
        out.push(GoalSpec {
            id: Goal::Leash.id(),
            kind: GoalKind::Normal,
            priority: super::leash::LEASH_GOAL_PRIORITY,
            controls: Goal::Leash.controls(),
        });
    }
    if let Some(goal) = entity.get::<LeapAtTargetGoal>() {
        out.push(GoalSpec {
            id: Goal::LeapAtTarget.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    let rides = [
        (
            Goal::MountPathing,
            entity
                .get::<MountPathingGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::FindMount,
            entity
                .get::<FindMountGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::ControlledByPlayer,
            entity
                .get::<PlayerSteeredGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
    ];
    out.extend(rides.into_iter().filter_map(|(goal, authored)| {
        let (priority, controls) = authored?;
        Some(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Normal,
            priority,
            controls,
        })
    }));
    if let Some(goal) = entity.get::<SwellGoal>() {
        out.push(GoalSpec {
            id: Goal::Swell.id(),
            kind: GoalKind::Normal,
            priority: goal.priority,
            controls: goal.controls,
        });
    }
    let authored = [
        (
            Goal::RaidGarden,
            entity
                .get::<RaidGardenGoal>()
                .map(|g| (g.base.priority, g.controls)),
        ),
        (
            Goal::RamAttack,
            entity
                .get::<RamAttackGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::JumpToBlock,
            entity
                .get::<JumpToBlockGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::AvoidBlock,
            entity
                .get::<AvoidBlockGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::AdmireItem,
            entity
                .get::<AdmireItemGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::Barter,
            entity.get::<BarterGoal>().map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::GoHome,
            entity.get::<GoHomeGoal>().map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::TransportItems,
            entity
                .get::<TransportItemsGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::TakeFlower,
            entity
                .get::<TakeFlowerGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::OfferFlower,
            entity
                .get::<OfferFlowerGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::HomeRestriction,
            entity
                .get::<HomeRestrictionGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::MoveToBlock,
            entity
                .get::<MoveToBlockGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::GuardianAttack,
            entity
                .get::<GuardianAttackGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::AquaticCharge,
            entity
                .get::<AquaticChargeGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::UseKineticWeapon,
            entity
                .get::<UseKineticWeaponGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
    ];
    let flags = super::timer_flags::authored(entity)
        .map(|flag| flag.map(|config| (config.priority, config.controls)));
    let authored = authored
        .into_iter()
        .chain(TIMER_FLAG_GOALS.into_iter().zip(flags));
    out.extend(authored.filter_map(|(goal, authored)| {
        let (priority, controls) = authored?;
        Some(GoalSpec {
            id: goal.id(),
            kind: GoalKind::Normal,
            priority,
            controls,
        })
    }));
    let armed = [
        (
            Goal::DrinkPotion,
            entity
                .get::<DrinkPotionGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::ChargeHeldItem,
            entity
                .get::<ChargeHeldItemGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::SummonEntity,
            entity
                .get::<SummonEntityGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::SendEvent,
            entity
                .get::<SendEventGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
    ];
    let fights = [
        (
            Goal::WitherSkulls,
            entity
                .get::<WitherSkullsGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::LookAtTarget,
            entity
                .get::<LookAtTargetGoal>()
                .map(|g| (g.0.priority, Goal::LookAtTarget.controls())),
        ),
        (
            Goal::FireAtTarget,
            entity
                .get::<FireAtTargetGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::JumpAroundTarget,
            entity
                .get::<JumpAroundTargetGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::MoveAroundTarget,
            entity
                .get::<MoveAroundTargetGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
    ];
    let hops = [
        (
            Goal::HopFloat,
            entity
                .get::<HopFloatGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::HopAttack,
            entity
                .get::<HopAttackGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::HopRandomDirection,
            entity
                .get::<HopRandomDirectionGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
        (
            Goal::HopKeepJumping,
            entity
                .get::<HopKeepJumpingGoal>()
                .map(|g| (g.priority, g.controls)),
        ),
    ];
    out.extend(
        armed
            .into_iter()
            .chain(hops)
            .chain(fights)
            .filter_map(|(goal, authored)| {
                let (priority, controls) = authored?;
                Some(GoalSpec {
                    id: goal.id(),
                    kind: GoalKind::Normal,
                    priority,
                    controls,
                })
            }),
    );
    super::swim::goal_specs(entity, out);
    super::shore::goal_specs(entity, out);
    super::flight::goal_specs(entity, out);
    super::glide::goal_specs(entity, out);
    super::land::goal_specs(entity, out);
    super::liquid::goal_specs(entity, out);
    super::sit::goal_specs(entity, out);
    super::block_seat::goal_specs(entity, out);
    super::village_walks::goal_specs(entity, out);
    super::pet_night::goal_specs(entity, out);
    super::caravan::goal_specs(entity, out);
}

/// A mob's eyes, as the look goals see them.
fn mob_eye(mob: &MobView) -> DVec3 {
    mob.feet + DVec3::Y * mob.height * crate::entity::mob::constants::MOB_EYE_HEIGHT_RATIO
}

/// World writes the goals request; applied after the mob's tick.
#[derive(Debug, Default)]
pub struct Effects {
    pub persistent: bool,
    pub tempted: Option<bool>,
    pub mate: Option<MateRequest>,
    /// The mob lowered its head to eat (viewers get `EatGrass`).
    pub eat_started: bool,
    /// The eat timer ran out: eat the block now.
    pub eat_finished: bool,
    /// The target goals changed the target: mirror it to `AttackTarget`.
    pub target: Option<Option<Entity>>,
    /// The melee goal hits this actor now.
    pub attack: Option<Entity>,
    /// The ranged goal shoots at this actor now.
    pub shoot: Option<Entity>,
    /// The ranged goal started (`true`) or stopped: the
    /// `FACING_TARGET_TO_RANGE_ATTACK` flag follows.
    pub ranged_facing: Option<bool>,
    /// The `CHARGED` flag changes (a charged attack is shown or over,
    /// `super::ranged`).
    pub charged: Option<bool>,
    /// The pickup and equip goals' item work (`super::pickup`).
    pub gear: super::pickup::GearWork,
    /// A silverfish merging into a block or waking its friends.
    pub silverfish: Option<super::silverfish::SilverfishWork>,
    /// A block taken or put down.
    pub carry: Option<super::carry::CarryWork>,
    /// The swell goal ran its second tick: the mob hisses (`fuse`).
    pub swell_hiss: bool,
    /// The `STANDING` flag changes (a stomp goal stopped while reared up).
    pub standing: Option<bool>,
    /// The `RESTING` flag changes (a bat settles or wakes, `super::roost`).
    pub resting: Option<bool>,
    /// The `CHARGING` flag changes (a vex's charge starts or ends,
    /// `super::vex`).
    pub charging: Option<bool>,
    /// The `INTERESTED` flag changes (a begging mob tilts its head).
    pub interested: Option<bool>,
    /// How the hunting cat moves (`SNEAKING`, `SPRINTING`).
    pub gait: Option<crate::entity::mob::components::Gait>,
    /// The mob teleports beside its owner.
    pub teleport: Option<DVec3>,
    /// The leap goal started: the mob's velocity after this tick's travel.
    pub leap: Option<DVec3>,
    /// The mob joins or leaves a caravan (`super::caravan`).
    pub caravan: Option<super::caravan::CaravanWork>,
    /// The mob rises or sinks this much toward its level in a liquid, without
    /// gravity (`super::liquid`).
    pub float: Option<f64>,
    /// Actor flags a goal raised or lowered, in order.
    pub flags: Vec<(u32, bool)>,
    /// Level sounds the mob makes at the middle of its body.
    pub sounds: Vec<Arc<str>>,
    /// Events a goal fires on its mob, once every mob has thought.
    pub events: Vec<SelfEvent>,
    /// A charge that hit something.
    pub ram: Option<RamWork>,
    /// The crop bitten this tick.
    pub bite: Option<glam::IVec3>,
    /// The find-mount goal reached this mob: ride it.
    pub mount: Option<Entity>,
    /// A wild mount makes up its mind about its rider (`super::ride_tamed`).
    pub decided: bool,
    /// A driven mount jumped.
    pub leapt: bool,
    /// The body pitch a swimmer turns to (`super::swim`).
    pub pitch: Option<f32>,
    /// The `SWIMMING` flag changes.
    pub swimming: Option<bool>,
    /// The mob flopped on land: its `flop` sound plays.
    pub flopped: bool,
    /// A potion taken in hand, drunk or put away (`super::potion`).
    pub potion: Option<super::potion::PotionWork>,
    /// A patrol member's target came near (`super::patrol`).
    pub alarm: Option<super::patrol::Alarm>,
    /// The blow of its roar goes out (`super::roar`).
    pub roars: bool,
    /// A villager lets a firework off (`super::raider`).
    pub firework: bool,
    /// What a trader shows a player (`super::interest`).
    pub interest: Option<super::interest::InterestWork>,
    /// A crossbow being loaded (`super::crossbow`).
    pub crossbow: Option<super::crossbow::CrossbowWork>,
    /// A spear raised or lowered (`super::spear`).
    pub spear: Option<super::spear::SpearWork>,
    /// What a spell being cast does this tick (`super::spell`).
    pub spells: Vec<super::spell::SpellWork>,
    /// What a wither's heads shoot and look at (`super::wither`).
    pub skulls: Vec<super::wither::SkullShot>,
    pub heads: Option<[Option<Entity>; 3]>,
    /// The shot of `behavior.fire_at_target` (`super::breeze`).
    pub aimed: Option<super::breeze::AimedShot>,
    /// The mob counted its group (`super::group`).
    pub group_size: Option<GroupSize>,
    /// What the mob does with an item it admires.
    pub hand: Option<super::HandWork>,
    /// The mob lies down in its bed or gets up.
    pub bed: Option<crate::entity::mob::village::bed::BedWork>,
    /// It arrived at its job site.
    pub worked: bool,
    /// What a villager does about its mate.
    pub love: Option<crate::entity::mob::village::love::LoveWork>,
    /// Food it throws to another.
    pub share: Option<super::share::ShareWork>,
    /// What a farmer does to its field.
    pub farm: Option<crate::server::game::farming::FarmWork>,
    /// An egg laid or stomped (`super::shore`).
    pub egg: Option<super::shore::EggWork>,
    /// A meal pulled in or swallowed (`super::frog`).
    pub meal: Option<super::frog::MealWork>,
    /// The mob starts playing dead and heals meanwhile, for these ticks.
    pub play_dead: Option<u32>,
    /// The mob goes into the hive at this block.
    pub hive: Option<glam::IVec3>,
    /// What a guardian's beam and curse do (`super::guardian`).
    pub beam: Vec<crate::entity::mob::combat::beam::BeamWork>,
    /// The mob's charge through the water hit this actor.
    pub charged_into: Option<Entity>,
    /// An item it carries is thrown to somebody.
    pub throw: Option<super::deliver::Throw>,
    /// What a warden roars at, smells, strikes or is done with.
    pub warden: Vec<super::warden::WardenWork>,
    /// What a fox, panda or sniffer does to the world (`super::land`).
    pub land: Vec<super::land::LandWork>,
    /// What the mob does at the containers it carries items between.
    pub transport: Vec<super::transport::TransportWork>,
    /// Whom the mob holds a flower out to changes.
    pub offers: Option<Option<Entity>>,
    /// The sleeping owner the pet lies by changes.
    pub lies_by: Option<Option<Entity>>,
    /// Whom the mob drops its present for.
    pub gift: Option<Entity>,
}

impl Effects {
    /// `velocity`, at the pace the mob rises or sinks to its level.
    pub(super) fn floating(&self, velocity: DVec3) -> DVec3 {
        velocity.with_y(self.float.unwrap_or(velocity.y))
    }
}

#[derive(Debug, Default)]
struct TemptState {
    player: Option<Entity>,
    cooldown: u32,
    repath: u32,
    /// The tick of its next `tempt_sound`.
    cry: u64,
    /// Player feet, yaw and pitch last tick (`can_get_scared`).
    last_seen: Option<(DVec3, f32, f32)>,
}

#[derive(Debug, Default)]
struct BreedState {
    partner: Option<Entity>,
    timer: u32,
}

/// Runtime state of every goal kind plus reusable search buffers.
#[derive(Debug, Default)]
pub struct GoalStates {
    panic_target: DVec3,
    panic_repath: u32,
    /// The panicking mob is silent until this tick.
    panic_cry: u64,
    /// The covered block `behavior.flee_sun` walks to.
    pub(super) flee_target: DVec3,
    tempt: TemptState,
    parent: Option<Entity>,
    parent_repath: u32,
    look_player: Option<Entity>,
    /// The mob `behavior.look_at_entity` looks at.
    look_mob: Option<Entity>,
    look_ticks: i32,
    look_point: DVec3,
    breed: BreedState,
    /// Ticks until `behavior.eat_block` eats.
    eat_ticks: u32,
    /// A path prepared by `can_start`, installed by `start`.
    pub(super) staging: WalkNavigation,
    /// Path searches made (tests).
    #[cfg(test)]
    pub(super) searches: u32,
    pub(super) failed: FailedSearches,
    candidates: Vec<(f32, DVec3)>,
    pub(super) boxes: Vec<Aabb>,
    pub(super) targets: super::targeting::TargetStates,
    pub(super) melee: super::melee::MeleeState,
    pub(super) ranged: super::ranged::RangedState,
    pub(super) avoid: super::avoid::AvoidState,
    pub(super) pickup: super::pickup::PickupState,
    pub(super) silverfish: super::silverfish::SilverfishState,
    pub(super) hop: super::hop::HopState,
    pub(super) fly: super::fly::FlyState,
    pub(super) charge: super::vex::ChargeState,
    pub(super) hover: super::hover::HoverState,
    pub(super) mount: super::mount::MountState,
    pub(super) swimmer: super::swim::SwimState,
    pub(super) potion: super::potion::DrinkState,
    pub(super) interest: super::interest::InterestState,
    pub(super) patrol: super::patrol::PatrolState,
    pub(super) raider: super::raider::RaiderState,
    pub(super) roar: super::roar::RoarState,
    pub(super) crossbow: super::crossbow::CrossbowState,
    pub(super) summon: super::spell::SpellState,
    pub(super) send_event: super::spell::SpellState,
    pub(super) leash: super::leash::LeashWalk,
    pub(super) owner: super::owner::OwnerState,
    pub(super) villager: super::villager::VillagerState,
    pub(super) court: super::courtship::CourtState,
    pub(super) share: super::share::ShareState,
    pub(super) harvest: super::farm::FarmState,
    pub(super) fertilize: super::farm::FarmState,
    pub(super) beg: super::beg::BegState,
    pub(super) ocelot: super::ocelot_attack::OcelotAttackState,
    pub(super) liquid: super::liquid::LiquidState,
    pub(super) sit: super::sit::SitState,
    pub(super) caravan: super::caravan::CaravanState,
    /// Ticks the swell goal has run.
    swell_ticks: u32,
    pub(super) skip: super::skip::SkipState,
    pub(super) raid: super::raid_garden::RaidState,
    pub(super) fox: super::fox::FoxState,
    pub(super) pounce: super::pounce::PounceState,
    pub(super) panda: super::panda::PandaState,
    pub(super) dig: super::dig::DigState,
    pub(super) ram: super::ram::RamState,
    pub(super) jump: super::jump_to_block::JumpState,
    pub(super) timer_flags: super::timer_flags::TimerFlagStates,
    pub(super) wither: super::wither::WitherState,
    pub(super) breeze: super::breeze::BreezeState,
    pub(super) flee: super::avoid_block::FleeState,
    pub(super) shore: super::shore::ShoreState,
    pub(super) dolphin: super::dolphin::DolphinState,
    pub(super) play_dead: super::play_dead::PlayDeadState,
    pub(super) frog: super::frog::FrogState,
    /// The tick the admiring mob is next heard.
    pub(super) next_admire_sound: u64,
    pub(super) transport: super::transport::TransportState,
    pub(super) flower: super::flower::FlowerState,
    pub(super) air: super::flight::AirState,
    pub(super) glide: super::glide::GlideState,
    pub(super) to_block: super::move_to_block::ToBlockState,
    pub(super) deliver: super::deliver::DeliverState,
    pub(super) warden: super::warden::WardenState,
    pub(super) follow: super::follow_mob::FollowState,
    pub(super) block_seat: super::block_seat::BlockSeatState,
    pub(super) walks: super::village_walks::VillageWalks,
    search_turn: SearchTurn,
    /// Asks for a walk that were answered, not refused (tests).
    #[cfg(test)]
    pub(super) served: u32,
    /// The walk searches those took (tests).
    #[cfg(test)]
    pub(super) walk_searches: u32,
    pub(super) pet_night: super::pet_night::PetNight,
    /// The next tick a way back into the home restriction is looked for.
    pub(super) home_search: u64,
    pub(super) beam: super::guardian::BeamState,
    pub(super) dash: super::aquatic_charge::ChargeState,
    pub(super) spear: super::spear::SpearState,
}

/// Everything a goal reads and writes during one mob's tick.
pub struct GoalContext<'a> {
    pub world: &'a World,
    pub table: &'a PathBlockTable,
    pub entity: Entity,
    pub archetype: &'a Arc<MobArchetype>,
    pub body: Body,
    pub physics: &'a PhysicsBody,
    pub policy: WalkPolicy<'a>,
    /// The mob's velocity after its last move.
    pub velocity: DVec3,
    pub yaw: f32,
    pub head_yaw: f32,
    pub baby: bool,
    pub tick: u64,
    pub rng: &'a mut StdRng,
    pub nearby: &'a Nearby,
    pub states: &'a mut GoalStates,
    pub scratch: &'a mut PathfinderScratch,
    pub nav: &'a mut PathFollower,
    pub movement: &'a mut MoveControl,
    pub look: &'a mut LookControl,
    pub jump: bool,
    pub effects: &'a mut Effects,
}

pub(super) fn view_range(duration: (i32, i32), rng: &mut StdRng) -> i32 {
    if duration.1 > duration.0 {
        rng.gen_range(duration.0..duration.1)
    } else {
        duration.0
    }
}

impl<'a> GoalContext<'a> {
    pub(super) fn config<T: Component>(&self) -> Option<&'a T> {
        self.world.get::<T>(self.entity)
    }

    pub(super) fn eye(&self) -> DVec3 {
        self.body.feet + DVec3::Y * self.body.height
    }

    /// Whether this tick's paths are swim paths: the navigation can swim
    /// and the mob is in water.
    pub(super) fn swimming(&self) -> bool {
        self.policy.can_swim && self.body.liquid == Some(LiquidKind::Water)
    }

    /// Stage the straight line to `point` as a path.
    fn stage_straight(&mut self, point: DVec3) {
        let waypoint = |feet| WalkWaypoint {
            feet,
            movement: WalkMovement::Walk,
            lift_height: 0.0,
        };
        let staging = &mut self.states.staging;
        staging.clear();
        staging
            .waypoints
            .extend([waypoint(self.body.feet), waypoint(point)]);
    }

    /// Search a path to `goal` into the staging buffer. A rider's mount does
    /// the walking, so its goals only get the direction.
    pub(super) fn path_to(&mut self, goal: DVec3) -> bool {
        if !self.within_home(goal, true) {
            return false;
        }
        if crate::entity::riding::mount_of(self.world, self.entity).is_some() {
            self.stage_straight(goal);
            return true;
        }
        #[cfg(test)]
        {
            self.states.searches += 1;
        }
        if self.flies() {
            return self.fly_to(goal);
        }
        if self.swims_only() && !self.swimming() {
            return false;
        }
        if self.swimming() {
            return super::path::find_swim(
                self.world,
                self.table,
                self.physics,
                self.policy,
                self.body.feet,
                goal,
                false,
                &mut self.scratch.swim,
                &mut self.states.staging,
            );
        }
        // A mob still rising in lava leaves from where it will float.
        let feet = self.body.feet;
        let start = lava_feet(self.world, self.physics, feet.floor().as_ivec3())
            .map_or(feet, |level| feet.with_y(level));
        let in_water = self.in_water();
        let failed = &mut self.states.failed;
        failed.walk_as(self.physics, self.policy, in_water);
        let known = failed.knows(self.world, self.tick, start, goal);
        let amphibious = self.amphibious();
        if known && !amphibious {
            // To know costs nothing of what the mobs of a tick share.
            #[cfg(test)]
            {
                self.states.served += 1;
            }
            self.states.staging.clear();
            return false;
        }
        let budget = self.world.get_resource::<WalkBudget>();
        let turn = &mut self.states.search_turn;
        if budget.is_some_and(|budget| !budget.allows(self.tick, self.entity, turn)) {
            return false;
        }
        #[cfg(test)]
        {
            self.states.served += 1;
        }
        if known {
            let found = self.path_across_shore(goal);
            if let Some(budget) = budget {
                budget.keep(self.scratch.swim.nodes_kept());
            }
            return found;
        }
        let blocks = SearchedBlocks::around(self.world, start);
        let found = find_path(
            &blocks,
            self.table,
            self.physics,
            self.policy,
            self.config::<PreferredPath>(),
            in_water,
            start,
            goal,
            &mut self.scratch.walk,
            &mut self.states.staging,
        );
        #[cfg(test)]
        {
            self.states.walk_searches += 1;
        }
        if let Some(budget) = budget {
            budget.keep(self.scratch.walk.spent);
        }
        if !found {
            let nodes = self.scratch.walk.nodes_kept();
            let ends = (start, goal);
            self.states.failed.note(&blocks, self.tick, ends, nodes);
        }
        found || (amphibious && self.path_across_shore(goal))
    }

    /// Whether the mob got no path search at all in this tick, because the others had
    /// used up its nodes: that there is no way is not known then. One that got some
    /// of those it asked for goes by them.
    pub(super) fn search_refused(&self) -> bool {
        self.states.search_turn.refused_in(self.tick)
    }

    /// Search a path onto the ground under `point` into the staging buffer.
    pub(super) fn path_toward(&mut self, point: DVec3) -> bool {
        // A swimming or flying mob heads for the point itself, not the ground
        // under it.
        if self.swimming() || self.flies() {
            return self.path_to(point);
        }
        let Some(goal) = ground_below(self.world, self.physics, point, &mut self.states.boxes)
        else {
            // Over water too deep to stand in.
            return self.amphibious() && self.path_across_shore(point);
        };
        self.path_to(goal)
    }

    /// [`Self::path_toward`] for a chase: a wall climber with no walk path
    /// heads straight for `point` instead and climbs what stands in the way
    /// (BDS 1.26.51: a spider walks straight at a player on a 3-tall block
    /// and climbs it; decision 0061). The melee chase and a mount taking its
    /// rider to a target use it.
    pub(super) fn chase_path_toward(&mut self, point: DVec3) -> bool {
        if self.path_toward(point) || self.path_to_door_of(point) {
            return true;
        }
        if !self.physics.wall_climber {
            return false;
        }
        self.stage_straight(point);
        true
    }

    /// Search a path to the nearest side it can reach of the door whose cell
    /// `point` is in: a door cell itself is no place to go to. BDS 1.26.51's
    /// zombie walks up to the panel its target stands behind
    /// (`testdata/bds-1.26.51-melee-door.json`).
    fn path_to_door_of(&mut self, point: DVec3) -> bool {
        let cell = (point + DVec3::Y * 1.0e-3).floor().as_ivec3();
        if self.swimming()
            || self.flies()
            || !self
                .world
                .block_at(cell)
                .is_some_and(|state| self.table.is_door(state))
        {
            return false;
        }
        let feet = self.body.feet;
        let middle = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        let mut sides = [DVec3::X, DVec3::NEG_X, DVec3::Z, DVec3::NEG_Z].map(|side| middle + side);
        sides.sort_by(|a, b| {
            a.distance_squared(feet)
                .total_cmp(&b.distance_squared(feet))
        });
        sides.into_iter().any(|side| self.path_toward(side))
    }

    pub(super) fn follow_staged(&mut self, speed_multiplier: f32) {
        self.nav
            .install(&mut self.states.staging, speed_multiplier, self.body.feet);
    }

    /// Re-path toward `point`; an unreachable target keeps the current path.
    pub(super) fn repath_toward(&mut self, point: DVec3, speed_multiplier: f32) {
        if self.path_toward(point) {
            self.follow_staged(speed_multiplier);
        }
    }

    /// Prepare a path to the best reachable random position.
    pub(super) fn prepare_random_path(
        &mut self,
        xz: i32,
        y: i32,
        away: Option<DVec3>,
    ) -> Option<DVec3> {
        if self.flies() {
            return self.prepare_air_path(xz, y, away);
        }
        if self.swims_only() {
            return self.prepare_swim_path(xz, y, away, false);
        }
        let mut candidates = std::mem::take(&mut self.states.candidates);
        random_targets(
            self.world,
            self.table,
            self.physics,
            self.rng,
            self.body.feet,
            xz,
            y,
            away,
            self.policy.avoid_water,
            &mut self.states.boxes,
            &mut candidates,
        );
        let found = candidates
            .iter()
            .map(|(_, target)| *target)
            .find(|target| self.within_home(*target, false) && self.path_to(*target));
        self.states.candidates = candidates;
        found
    }

    fn player(&self, entity: Option<Entity>) -> Option<PlayerView> {
        PlayerView::of(self.world, entity?)
    }

    fn mob(&self, entity: Option<Entity>) -> Option<MobView> {
        MobView::of(self.world, entity?, self.tick).filter(|m| !m.dead)
    }

    /// Whether `mob` has the same archetype as this mob.
    fn same_kind(&self, mob: Entity) -> bool {
        self.world
            .get::<MobKind>(mob)
            .is_some_and(|kind| Arc::ptr_eq(&kind.0, self.archetype))
    }

    fn holds_tempt_item(&self, goal: &TemptGoal, player: Entity) -> bool {
        held_item(self.world, player).is_some_and(|stack| {
            goal.items
                .iter()
                .any(|item| item.matches(stack.item_id(), stack.damage))
        })
    }

    fn tempt_radius(goal: &TemptGoal) -> f64 {
        f64::from(if goal.within_radius > 0.0 {
            goal.within_radius
        } else {
            TEMPT_DEFAULT_RADIUS
        })
    }

    fn in_view(&self, goal: &LookAtPlayerGoal, player: &PlayerView) -> bool {
        self.eye_in_view(goal, player.eye)
    }

    pub(super) fn eye_in_view(&self, goal: &LookAtPlayerGoal, eye: DVec3) -> bool {
        let delta = eye - self.eye();
        if goal.half_angle_horizontal < 180.0 {
            let off = wrap_degrees(yaw_toward(delta) - self.yaw).abs();
            if off > goal.half_angle_horizontal {
                return false;
            }
        }
        if goal.half_angle_vertical < 180.0 {
            let horizontal = (delta.x * delta.x + delta.z * delta.z).sqrt();
            let pitch = delta.y.atan2(horizontal).to_degrees().abs() as f32;
            if pitch > goal.half_angle_vertical {
                return false;
            }
        }
        true
    }

    fn look_at_entity_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<LookAtEntityGoal>() else {
            return false;
        };
        let LookAtEntityGoal(goal, wanted) = goal;
        if self.rng.r#gen::<f32>() >= goal.probability {
            return false;
        }
        let range = f64::from(goal.look_distance);
        let feet = self.body.feet;
        let target = self
            .nearby
            .mobs_in(self.aabb().inflate(DVec3::splat(range)))
            .filter(|m| {
                m.entity != self.entity
                    && !m.dead
                    && m.feet.distance_squared(feet) <= range * range
                    && self.eye_in_view(goal, mob_eye(m))
                    && wanted.as_ref().is_none_or(|wanted| {
                        wanted.evaluate(&MobFacts {
                            world: self.world,
                            entity: self.entity,
                            other: Some(m.entity),
                        })
                    })
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .map(|m| m.entity);
        self.states.look_mob = target;
        target.is_some()
    }

    fn look_at_entity_can_continue(&self) -> bool {
        let Some(goal) = self.config::<LookAtEntityGoal>() else {
            return false;
        };
        let Some(mob) = self.mob(self.states.look_mob) else {
            return false;
        };
        let range = f64::from(goal.0.look_distance);
        self.states.look_ticks > 0
            && mob.feet.distance_squared(self.body.feet) <= range * range
            && self.eye_in_view(&goal.0, mob_eye(&mob))
    }

    fn breed_partner(&self) -> Option<Entity> {
        let breedable = self.config::<BreedableConfig>();
        let search = self.aabb().inflate(DVec3::splat(BREED_SEARCH));
        self.nearby
            .mobs_in(search)
            .filter(|m| {
                m.entity != self.entity
                    && m.in_love
                    && !m.dead
                    && !m.baby
                    && !sits_out_breeding(self.world, m.entity)
                    && self
                        .world
                        .get::<MobKind>(m.entity)
                        .is_some_and(|kind| compatible(self.archetype, breedable, &kind.0))
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(self.body.feet)
                    .total_cmp(&b.feet.distance_squared(self.body.feet))
            })
            .map(|m| m.entity)
    }

    /// Whether a sitting mob gets to breeding where it sits: it may
    /// (`allow_sitting`), it is in love, and its partner touches it.
    fn breeds_sitting(&self) -> bool {
        self.self_in_love()
            && !sits_out_breeding(self.world, self.entity)
            && self.mob(self.breed_partner()).is_some_and(|partner| {
                box_gap_sq(&self.aabb(), &partner.aabb()) <= BREED_TOUCH_DIST * BREED_TOUCH_DIST
            })
    }

    /// `behavior.panic`'s `panic_sound`: as the mob panics, and again after
    /// each `sound_interval` while it does.
    fn cry(&mut self) {
        let Some(cry) = self
            .config::<PanicGoal>()
            .and_then(|goal| goal.cry.as_ref())
        else {
            return;
        };
        if self.tick < self.states.panic_cry {
            return;
        }
        self.states.panic_cry = self.cry_out(cry);
    }

    /// `behavior.tempt`'s `tempt_sound`, likewise.
    fn tempt_cry(&mut self) {
        let Some(cry) = self.tempt_goal().and_then(|goal| goal.cry.as_ref()) else {
            return;
        };
        if self.tick >= self.states.tempt.cry {
            self.states.tempt.cry = self.cry_out(cry);
        }
    }

    /// The tick of the next cry after this one.
    /// The strider keeps its cries to itself: BDS 1.26.71 sent no sound of one in 20
    /// seconds with a fungus before it and after three hits.
    fn cry_out(&mut self, cry: &Cry) -> u64 {
        if self.archetype.actor_type != Some(ActorType::Strider) {
            self.effects.sounds.push(cry.sound.clone());
        }
        let wait = view_range(cry.ticks, self.rng).max(1);
        self.tick + u64::from(wait.unsigned_abs())
    }

    /// Whether the mob's fuse is lit (`IGNITED`).
    fn lit(&self) -> bool {
        self.world
            .get::<crate::entity::definition::flags::ActorFlags>(self.entity)
            .is_some_and(|flags| {
                flags
                    .get(jolyne::valentine::actor_flags::IGNITED)
                    .unwrap_or(false)
            })
    }

    pub(super) fn aabb(&self) -> Aabb {
        Aabb::from_feet(self.body.feet, self.body.width, self.body.height)
    }

    fn self_in_love(&self) -> bool {
        self.world
            .get::<InLove>(self.entity)
            .is_some_and(|love| self.tick < love.until_tick)
    }
}

/// Whether a mob may mate with a `partner`: an identifier listed in
/// `breeds_with`, or the same archetype when nothing is listed.
fn compatible(
    own: &Arc<MobArchetype>,
    breedable: Option<&BreedableConfig>,
    partner: &Arc<MobArchetype>,
) -> bool {
    match breedable {
        Some(config) if !config.breeds_with.is_empty() => config
            .breeds_with
            .iter()
            .any(|id| *id == partner.identifier),
        _ => Arc::ptr_eq(own, partner),
    }
}

/// Squared distance between two boxes (zero when they overlap).
fn box_gap_sq(a: &Aabb, b: &Aabb) -> f64 {
    let gap = (a.min - b.max).max(b.min - a.max).max(DVec3::ZERO);
    gap.length_squared()
}

impl GoalCallbacks for GoalContext<'_> {
    fn can_start(&mut self, id: GoalId) -> bool {
        match Goal::from_id(id) {
            Goal::Float => self.config::<FloatGoal>().is_some() && self.body.liquid.is_some(),
            Goal::Panic => {
                let Some(goal) = self.config::<PanicGoal>() else {
                    return false;
                };
                let hurt = self.world.get::<LastHurt>(self.entity).copied();
                let attacker = hurt
                    .and_then(|h| h.attacker)
                    .and_then(|a| self.world.get::<crate::entity::components::Position>(a))
                    .map(|p| p.0);
                let triggered = goal.force
                    || hurt.is_some_and(|h| {
                        let recent = self.tick.saturating_sub(h.tick) <= PANIC_RECENT_HURT_TICKS;
                        let by_mob = attacker.is_some() && !goal.ignore_mob_damage;
                        // `ignore_mob_damage` overrides the listed causes.
                        let ignored = attacker.is_some() && goal.ignore_mob_damage;
                        let by_cause = goal
                            .damage_sources
                            .as_ref()
                            .is_none_or(|causes| causes.contains(&h.cause));
                        recent && !ignored && (by_mob || by_cause)
                    });
                if !triggered {
                    return false;
                }
                let water = if goal.prefer_water {
                    self.prepare_water_path()
                } else {
                    None
                };
                let target = water
                    .or_else(|| self.prepare_random_path(PANIC_RANGE_XZ, PANIC_RANGE_Y, attacker));
                match target {
                    Some(target) => {
                        self.states.panic_target = target;
                        true
                    }
                    None => false,
                }
            }
            Goal::RandomStroll => {
                let Some(goal) = self.config::<RandomStrollGoal>() else {
                    return false;
                };
                let (interval, xz, y) = (goal.interval, goal.xz_dist, goal.y_dist);
                if interval > 0 && self.rng.gen_range(0..interval) != 0 {
                    return false;
                }
                self.prepare_random_path(xz, y, None).is_some()
            }
            Goal::Tempt => {
                let Some(goal) = self.tempt_goal() else {
                    return false;
                };
                if !goal.can_tempt_while_ridden
                    && !crate::entity::riding::riders_of(self.world, self.entity).is_empty()
                {
                    return false;
                }
                if self.states.tempt.cooldown > 0 {
                    self.states.tempt.cooldown -= 1;
                    return false;
                }
                let radius = Self::tempt_radius(goal);
                let feet = self.body.feet;
                let nearest = self
                    .nearby
                    .players_within(feet, radius)
                    .filter(|p| self.holds_tempt_item(goal, p.entity))
                    .min_by(|a, b| {
                        a.feet
                            .distance_squared(feet)
                            .total_cmp(&b.feet.distance_squared(feet))
                    })
                    .copied();
                match nearest {
                    Some(player) => {
                        self.states.tempt.player = Some(player.entity);
                        self.states.tempt.last_seen = Some((player.feet, player.yaw, player.pitch));
                        true
                    }
                    None => false,
                }
            }
            Goal::FollowParent => {
                if self.config::<FollowParentGoal>().is_none() || !self.baby {
                    return false;
                }
                let (sx, sy, sz) = FOLLOW_PARENT_SEARCH;
                let feet = self.body.feet;
                let search = self.aabb().inflate(DVec3::new(sx, sy, sz));
                let parent = self
                    .nearby
                    .mobs_in(search)
                    .filter(|m| {
                        m.entity != self.entity && !m.baby && !m.dead && self.same_kind(m.entity)
                    })
                    .min_by(|a, b| {
                        a.feet
                            .distance_squared(feet)
                            .total_cmp(&b.feet.distance_squared(feet))
                    });
                match parent {
                    Some(parent)
                        if parent.feet.distance_squared(feet)
                            >= FOLLOW_PARENT_MIN_DIST * FOLLOW_PARENT_MIN_DIST =>
                    {
                        self.states.parent = Some(parent.entity);
                        true
                    }
                    _ => false,
                }
            }
            Goal::LookAtPlayer => {
                let Some(goal) = self.config::<LookAtPlayerGoal>() else {
                    return false;
                };
                if self.rng.r#gen::<f32>() >= goal.probability {
                    return false;
                }
                let range = f64::from(goal.look_distance);
                let feet = self.body.feet;
                let target = self
                    .nearby
                    .players_within(feet, range)
                    .filter(|p| self.in_view(goal, p))
                    .min_by(|a, b| {
                        a.feet
                            .distance_squared(feet)
                            .total_cmp(&b.feet.distance_squared(feet))
                    })
                    .map(|p| p.entity);
                self.states.look_player = target;
                target.is_some()
            }
            Goal::RandomLookAround => {
                let Some(goal) = self.config::<RandomLookAroundGoal>() else {
                    return false;
                };
                self.rng.r#gen::<f32>() < goal.probability
            }
            Goal::LookAtEntity => self.look_at_entity_can_start(),
            Goal::Breed => {
                if self.config::<BreedGoal>().is_none()
                    || self.baby
                    || !self.self_in_love()
                    || sits_out_breeding(self.world, self.entity)
                {
                    return false;
                }
                let partner = self.breed_partner();
                self.states.breed.partner = partner;
                partner.is_some()
            }
            Goal::EatBlock => {
                let Some(goal) = self.config::<EatBlockGoal>() else {
                    return false;
                };
                if self.config::<WalkNavigationConfig>().is_none() {
                    return false;
                }
                let roll = self.rng.r#gen::<f32>();
                let chance = super::eat_block::success_chance(goal, self.baby, self.rng);
                if roll >= chance {
                    return false;
                }
                let feet = self.body.feet.floor().as_ivec3();
                super::eat_block::edible(self.world, goal, feet).is_some()
                    || super::eat_block::edible(self.world, goal, feet - glam::IVec3::Y).is_some()
            }
            Goal::HurtByTarget => self.hurt_by_can_start(),
            Goal::NearestAttackableTarget => self.nearest_target_can_start(),
            Goal::MeleeAttack => self.melee_can_start(),
            Goal::PickupItems => self.pickup_can_start(),
            Goal::EquipItem => self.equip_can_start(),
            Goal::FleeSun => self.flee_sun_can_start(),
            Goal::RangedAttack => self.ranged_can_start(),
            Goal::AvoidMobType => self.avoid_can_start(),
            Goal::MergeWithStone => self.merge_can_start(),
            Goal::WakeUpFriends => self.wake_can_start(),
            Goal::Swell => self.config::<SwellGoal>().is_some() && self.lit(),
            Goal::HopFloat => self.hop_float_can_start(),
            Goal::HopAttack => self.hop_attack_can_start(),
            Goal::HopRandomDirection => self.hop_direction_can_start(),
            Goal::HopKeepJumping => self.config::<HopKeepJumpingGoal>().is_some(),
            Goal::FloatWander => self.float_wander_can_start(),
            Goal::ChargeAttack => self.charge_can_start(),
            Goal::LeapAtTarget => self.leap_can_start(),
            Goal::Leash => self.leash_can_start(),
            Goal::TakeBlock => self.take_can_start(),
            Goal::PlaceBlock => self.place_can_start(),
            Goal::MoveTowardsTarget => self.approach_can_start(),
            Goal::TargetWhenPushed => self.pushed_can_start(),
            Goal::RaidGarden => self.raid_can_start(),
            Goal::RamAttack => self.ram_can_start(),
            Goal::JumpToBlock => self.jump_can_start(),
            Goal::TimerFlag1 => self.timer_flag_can_start(0),
            Goal::TimerFlag2 => self.timer_flag_can_start(1),
            Goal::TimerFlag3 => self.timer_flag_can_start(2),
            Goal::MountPathing => self.mount_pathing_can_start(),
            Goal::FindMount => self.find_mount_can_start(),
            Goal::ControlledByPlayer => self.steered_can_start(),
            goal @ (Goal::RandomSwim | Goal::SwimWander | Goal::SwimIdle) => {
                self.swim_can_start(goal)
            }
            goal @ (Goal::SquidLeaveGround
            | Goal::SquidIdle
            | Goal::SquidDive
            | Goal::SquidStranded
            | Goal::SquidFlee) => self.squid_can_start(goal),
            Goal::DrinkPotion => self.drink_can_start(),
            Goal::DrinkMilk => self.milk_can_start(),
            Goal::TradeInterest => self.interest_can_start(),
            Goal::FollowCaptain => self.captain_can_start(),
            Goal::HoldGround => self.hold_can_start(),
            Goal::RandomBlock => self.random_block_can_start(),
            Goal::MoveToVillage => self.go_to_village_can_start(),
            Goal::Cheer => self.config::<CelebrateGoal>().is_some(),
            Goal::KnockbackRoar => self.knockback_roar_can_start(),
            Goal::CheerSurvival => self.survival_can_start(),
            Goal::ChargeHeldItem => self.load_can_start(),
            Goal::SummonEntity => self.summon_can_start(),
            Goal::SendEvent => self.send_event_can_start(),
            Goal::StayWhileSitting => self.sitting() && !self.breeds_sitting(),
            Goal::FollowOwner => self.follow_owner_can_start(),
            Goal::TeleportToOwner => self.teleport_to_owner_can_start(),
            Goal::OwnerHurtByTarget => self.owner_hurt_by_can_start(),
            Goal::OwnerHurtTarget => self.owner_hurt_can_start(),
            Goal::Beg => self.beg_can_start(),
            Goal::OcelotAttack => self.ocelot_attack_can_run(),
            goal @ (Goal::HighestDamage | Goal::WitherSkulls | Goal::LookAtTarget) => {
                self.wither_can_start(goal)
            }
            goal @ (Goal::FireAtTarget | Goal::JumpAroundTarget | Goal::MoveAroundTarget) => {
                self.breeze_can_start(goal)
            }
            Goal::AvoidBlock => self.avoid_block_can_start(),
            Goal::AdmireItem => self.admire_can_start(),
            Goal::Barter => self.barter_can_start(),
            Goal::GoHome => self.go_home_can_start(),
            goal @ (Goal::MoveToWater | Goal::MoveToLand | Goal::LayEgg | Goal::StompTurtleEgg) => {
                self.shore_can_start(goal)
            }
            goal @ (Goal::SwimUpForBreath
            | Goal::RandomBreach
            | Goal::SwimWithEntity
            | Goal::FindUnderwaterTreasure) => self.dolphin_can_start(goal),
            Goal::PlayDead => self.play_dead_can_start(),
            goal @ (Goal::Croak | Goal::EatMob) => self.frog_can_start(goal),
            Goal::HomeRestriction => self.restriction_can_start(),
            Goal::MoveToBlock => self.go_to_block_can_start(),
            Goal::RandomHover => self.random_hover_can_start(),
            Goal::RandomFly => self.random_fly_can_start(),
            Goal::CircleAnchor => self.circle_can_start(),
            Goal::Swoop => self.swoop_can_start(),
            Goal::GuardianAttack => self.beam_can_start(),
            Goal::AquaticCharge => self.aquatic_charge_can_start(),
            Goal::GiveToOwner => self.give_can_run(Recipient::Owner),
            Goal::GiveToNoteBlock => self.give_can_run(Recipient::NoteBlock),
            Goal::StayNearNoteBlock => self.stay_near_can_start(),
            Goal::Emerge => self.emerge_can_start(),
            Goal::Dig => self.dig_can_start(),
            Goal::Roar => self.roar_can_start(),
            Goal::SonicBoom => self.boom_can_start(),
            Goal::Investigate => self.investigate_can_start(),
            Goal::Sniff => self.sniff_can_start(),
            Goal::FollowMob => self.follow_mob_can_start(),
            Goal::UseKineticWeapon => self.spear_can_start(),
            Goal::NearestPrioritizedTarget => self.prioritized_can_start(),
            Goal::TradeWithPlayer | Goal::LookAtTradingPlayer => self.trading(),
            goal @ (Goal::Sleep | Goal::Work | Goal::Mingle | Goal::Hide) => {
                self.errand_can_start(goal)
            }
            Goal::ReturnToDwelling => self.return_can_start(),
            Goal::DefendVillage => self.defend_can_start(),
            Goal::MakeLove => self.court_can_start(),
            Goal::ReceiveLove => self.courted_can_start(),
            Goal::ShareItems => self.share_can_start(),
            Goal::HarvestFarm => self.harvest_can_start(),
            Goal::FertilizeFarm => self.fertilize_can_start(),
            goal @ (Goal::Nap
            | Goal::FindCover
            | Goal::Pounce
            | Goal::EatCarriedItem
            | Goal::DefendTrusted
            | Goal::LayDown
            | Goal::RandomSitting
            | Goal::Snacking
            | Goal::Scared
            | Goal::Sneeze
            | Goal::Roll
            | Goal::SearchAndDig) => self.land_can_start(goal),
            Goal::RunAround => self.run_around_can_run(),
            Goal::RideTamed => self.ride_tamed_can_run(),
            Goal::RiseToLiquidLevel => self.rise_can_run(),
            Goal::MoveToLiquid => self.go_to_liquid_can_start(),
            Goal::LookAroundAndSit => self.sit_can_start(),
            Goal::SitOnBlock => self.seat_can_start(),
            goal @ (Goal::ExploreOutskirts
            | Goal::InspectBookshelf
            | Goal::MoveIndoors
            | Goal::MoveOutdoors
            | Goal::MoveThroughVillage
            | Goal::StrollTowardsVillage
            | Goal::Play) => self.walk_can_start(goal),
            Goal::SleepWithOwner => self.bed_can_start(),
            Goal::DropItemFor => self.gift_can_start(),
            Goal::FollowCaravan => self.caravan_can_start(),
            Goal::TransportItems => self.transport_can_start(),
            Goal::TakeFlower => self.take_flower_can_start(),
            Goal::OfferFlower => self.offer_can_start(),
        }
    }

    fn can_continue(&mut self, id: GoalId) -> bool {
        match Goal::from_id(id) {
            Goal::Float => self.body.liquid.is_some(),
            Goal::Panic
            | Goal::RandomStroll
            | Goal::FleeSun
            | Goal::MergeWithStone
            | Goal::AvoidBlock => !self.nav.is_done(),
            Goal::AdmireItem => self.admire_can_start(),
            Goal::GoHome => self.go_home_can_continue(),
            goal @ (Goal::MoveToWater | Goal::MoveToLand | Goal::LayEgg | Goal::StompTurtleEgg) => {
                self.shore_can_continue(goal)
            }
            goal @ (Goal::SwimUpForBreath
            | Goal::RandomBreach
            | Goal::SwimWithEntity
            | Goal::FindUnderwaterTreasure) => self.dolphin_can_continue(goal),
            Goal::PlayDead => self.play_dead_can_continue(),
            goal @ (Goal::Croak | Goal::EatMob) => self.frog_can_continue(goal),
            Goal::HomeRestriction | Goal::RandomHover | Goal::RandomFly => !self.nav.is_done(),
            Goal::MoveToBlock => self.go_to_block_can_continue(),
            Goal::CircleAnchor => self.circle_can_start(),
            Goal::Swoop => self.swoop_can_continue(),
            Goal::GuardianAttack => self.beam_can_continue(),
            Goal::AquaticCharge => self.aquatic_charge_can_continue(),
            Goal::GiveToOwner => self.give_can_run(Recipient::Owner),
            Goal::GiveToNoteBlock => self.give_can_run(Recipient::NoteBlock),
            Goal::StayNearNoteBlock => self.stay_near_can_continue(),
            Goal::Emerge => self.emerge_can_continue(),
            // Nothing calls it back.
            Goal::Dig => true,
            Goal::Roar => self.roar_can_continue(),
            Goal::SonicBoom => self.boom_can_continue(),
            Goal::Investigate => self.investigate_can_continue(),
            Goal::Sniff => self.sniff_can_continue(),
            Goal::FollowMob => self.follow_mob_can_continue(),
            Goal::UseKineticWeapon => self.spear_can_continue(),
            Goal::NearestPrioritizedTarget => self.prioritized_can_continue(),
            Goal::TradeWithPlayer | Goal::LookAtTradingPlayer => self.trading(),
            goal @ (Goal::Sleep | Goal::Work | Goal::Mingle | Goal::Hide) => {
                self.errand_can_continue(goal)
            }
            Goal::ReturnToDwelling => !self.nav.is_done(),
            Goal::DefendVillage => self.defend_can_continue(),
            Goal::MakeLove => self.court_can_continue(),
            Goal::ReceiveLove => self.courted_can_start(),
            Goal::ShareItems => self.share_can_continue(),
            Goal::HarvestFarm => self.harvest_can_continue(),
            Goal::FertilizeFarm => self.fertilize_can_continue(),
            goal @ (Goal::Nap
            | Goal::FindCover
            | Goal::Pounce
            | Goal::EatCarriedItem
            | Goal::DefendTrusted
            | Goal::LayDown
            | Goal::RandomSitting
            | Goal::Snacking
            | Goal::Scared
            | Goal::Sneeze
            | Goal::Roll
            | Goal::SearchAndDig) => self.land_can_continue(goal),
            Goal::RunAround => self.run_around_can_run(),
            Goal::RideTamed => self.ride_tamed_can_run(),
            Goal::TransportItems => self.transport_can_continue(),
            Goal::TakeFlower => self.take_flower_can_continue(),
            Goal::OfferFlower => self.offer_can_continue(),
            Goal::WakeUpFriends => self.config::<WakeUpFriendsGoal>().is_some(),
            Goal::Swell => self.lit(),
            Goal::HopFloat => self.hop_float_can_start(),
            Goal::HopAttack => self.hop_attack_can_continue(),
            Goal::HopRandomDirection => self.hop_direction_can_start(),
            Goal::HopKeepJumping => self.config::<HopKeepJumpingGoal>().is_some(),
            Goal::FloatWander => self.float_wander_can_start(),
            Goal::ChargeAttack => self.charge_can_continue(),
            Goal::LeapAtTarget => !self.body.on_ground,
            Goal::Leash => self.leash_can_continue(),
            // Taking, placing, trading and teleporting are done the tick they
            // start.
            Goal::TakeBlock | Goal::PlaceBlock | Goal::Barter | Goal::TeleportToOwner => false,
            Goal::MoveTowardsTarget => self.approach_can_continue(),
            Goal::TargetWhenPushed => self.pushed_can_continue(),
            Goal::RaidGarden => self.raid_can_continue(),
            Goal::RamAttack => self.ram_can_continue(),
            Goal::JumpToBlock => self.jump_can_continue(),
            Goal::TimerFlag1 => self.timer_flag_can_continue(0),
            Goal::TimerFlag2 => self.timer_flag_can_continue(1),
            Goal::TimerFlag3 => self.timer_flag_can_continue(2),
            Goal::MountPathing => self.mount_pathing_can_continue(),
            Goal::FindMount => self.find_mount_can_continue(),
            Goal::ControlledByPlayer => self.steered_can_start(),
            goal @ (Goal::RandomSwim | Goal::SwimWander | Goal::SwimIdle) => {
                self.swim_can_continue(goal)
            }
            goal @ (Goal::SquidLeaveGround
            | Goal::SquidIdle
            | Goal::SquidDive
            | Goal::SquidStranded
            | Goal::SquidFlee) => self.squid_can_continue(goal),
            Goal::DrinkPotion => self.drink_can_continue(),
            Goal::DrinkMilk => self.milk_can_continue(),
            Goal::TradeInterest => self.interest_can_continue(),
            Goal::FollowCaptain => self.captain_can_continue(),
            Goal::HoldGround => self.hold_can_continue(),
            Goal::RandomBlock => self.random_block_can_continue(),
            Goal::MoveToVillage => self.go_to_village_can_continue(),
            Goal::Cheer => self.cheer_can_continue(),
            Goal::KnockbackRoar => self.knockback_roar_can_continue(),
            Goal::CheerSurvival => self.survival_can_continue(),
            Goal::ChargeHeldItem => self.load_can_start(),
            Goal::SummonEntity => self.summon_can_continue(),
            Goal::SendEvent => self.send_event_can_continue(),
            Goal::StayWhileSitting => self.sitting() && !self.breeds_sitting(),
            Goal::FollowOwner => self.follow_owner_can_continue(),
            Goal::OwnerHurtByTarget => self.owner_hurt_by_can_continue(),
            Goal::OwnerHurtTarget => self.owner_hurt_can_continue(),
            Goal::Beg => self.beg_can_continue(),
            Goal::OcelotAttack => self.ocelot_attack_can_run(),
            goal @ (Goal::HighestDamage | Goal::WitherSkulls | Goal::LookAtTarget) => {
                self.wither_can_continue(goal)
            }
            goal @ (Goal::FireAtTarget | Goal::JumpAroundTarget | Goal::MoveAroundTarget) => {
                self.breeze_can_continue(goal)
            }
            Goal::RiseToLiquidLevel => self.rise_can_run(),
            Goal::MoveToLiquid => self.go_to_liquid_can_continue(),
            Goal::LookAroundAndSit => self.sit_can_continue(),
            Goal::SitOnBlock => self.seat_can_continue(),
            goal @ (Goal::ExploreOutskirts
            | Goal::InspectBookshelf
            | Goal::MoveIndoors
            | Goal::MoveOutdoors
            | Goal::MoveThroughVillage
            | Goal::StrollTowardsVillage
            | Goal::Play) => self.walk_can_continue(goal),
            Goal::SleepWithOwner => self.bed_can_continue(),
            Goal::DropItemFor => self.gift_can_continue(),
            Goal::FollowCaravan => self.caravan_can_continue(),
            Goal::Tempt => {
                let Some(goal) = self.tempt_goal() else {
                    return false;
                };
                let Some(player) = self.player(self.states.tempt.player) else {
                    return false;
                };
                if goal.can_get_scared
                    && let Some((feet, yaw, pitch)) = self.states.tempt.last_seen
                    && player.feet.distance_squared(self.body.feet)
                        < TEMPT_SCARE_DISTANCE * TEMPT_SCARE_DISTANCE
                    && (player.feet.distance_squared(feet) > TEMPT_SCARE_MOVE * TEMPT_SCARE_MOVE
                        || wrap_degrees(player.yaw - yaw).abs() > TEMPT_SCARE_TURN
                        || (player.pitch - pitch).abs() > TEMPT_SCARE_TURN)
                {
                    return false;
                }
                self.states.tempt.last_seen = Some((player.feet, player.yaw, player.pitch));
                let radius = Self::tempt_radius(goal);
                player.feet.distance_squared(self.body.feet) <= radius * radius
                    && self.holds_tempt_item(goal, player.entity)
            }
            Goal::FollowParent => {
                let Some(parent) = self.mob(self.states.parent) else {
                    return false;
                };
                let distance_sq = parent.feet.distance_squared(self.body.feet);
                (FOLLOW_PARENT_MIN_DIST * FOLLOW_PARENT_MIN_DIST
                    ..=FOLLOW_PARENT_MAX_DIST * FOLLOW_PARENT_MAX_DIST)
                    .contains(&distance_sq)
            }
            Goal::LookAtPlayer => {
                let Some(goal) = self.config::<LookAtPlayerGoal>() else {
                    return false;
                };
                let Some(player) = self.player(self.states.look_player) else {
                    return false;
                };
                let range = f64::from(goal.look_distance);
                self.states.look_ticks > 0
                    && player.feet.distance_squared(self.body.feet) <= range * range
                    && self.in_view(goal, &player)
            }
            Goal::RandomLookAround => self.states.look_ticks > 0,
            Goal::LookAtEntity => self.look_at_entity_can_continue(),
            Goal::EatBlock => self.states.eat_ticks > 0,
            Goal::HurtByTarget => self.hurt_by_can_continue(),
            Goal::NearestAttackableTarget => self.nearest_target_can_continue(),
            Goal::MeleeAttack => self.melee_can_continue(),
            Goal::PickupItems => self.pickup_can_continue(),
            Goal::EquipItem => self.equip_can_start(),
            Goal::RangedAttack => self.ranged_can_start(),
            Goal::AvoidMobType => self.avoid_can_continue(),
            Goal::Breed => {
                let Some(partner) = self.mob(self.states.breed.partner) else {
                    return false;
                };
                if !partner.in_love || !self.self_in_love() {
                    return false;
                }
                self.states.breed.timer < BREED_CHECK_TICKS
                    || partner.feet.distance_squared(self.body.feet)
                        <= BREED_MAX_PARTNER_DIST * BREED_MAX_PARTNER_DIST
            }
        }
    }

    fn interruptible(&mut self, id: GoalId) -> bool {
        // A jump under way ends by itself.
        Goal::from_id(id) != Goal::JumpAroundTarget || !self.states.breeze.jumping()
    }

    fn start(&mut self, id: GoalId) {
        match Goal::from_id(id) {
            Goal::Float => {}
            Goal::Panic => {
                let speed = self
                    .config::<PanicGoal>()
                    .map_or(1.0, |g| g.base.speed_multiplier);
                self.follow_staged(speed);
                self.states.panic_repath = PANIC_REPATH_TICKS;
                self.states.owner.panicking = true;
            }
            Goal::RandomStroll => {
                let speed = self
                    .config::<RandomStrollGoal>()
                    .map_or(1.0, |g| g.base.speed_multiplier);
                self.follow_staged(speed);
            }
            Goal::Tempt => {
                self.effects.persistent = true;
                self.effects.tempted = Some(true);
                self.states.tempt.repath = 0;
                let event = self.config::<TemptGoal>().and_then(|g| g.on_start.clone());
                self.effects.events.extend(event);
            }
            Goal::FollowParent => self.states.parent_repath = 0,
            Goal::LookAtPlayer => {
                let ticks = self
                    .config::<LookAtPlayerGoal>()
                    .map_or((0, 0), |g| g.look_ticks);
                self.states.look_ticks = view_range(ticks, self.rng);
            }
            Goal::LookAtEntity => {
                let ticks = self
                    .config::<LookAtEntityGoal>()
                    .map_or((0, 0), |g| g.0.look_ticks);
                self.states.look_ticks = view_range(ticks, self.rng);
            }
            Goal::RandomLookAround => {
                let Some(goal) = self.config::<RandomLookAroundGoal>() else {
                    return;
                };
                let (min, max) = goal.angle_range;
                let ticks = goal.look_ticks;
                let offset = if max > min {
                    self.rng.gen_range(min..=max)
                } else {
                    min
                };
                let yaw = f64::from(self.yaw + offset).to_radians();
                self.states.look_point = self.eye() + DVec3::new(-yaw.sin(), 0.0, yaw.cos());
                self.states.look_ticks = view_range(ticks, self.rng);
                // The goal also owns movement: the mob stands still.
                self.nav.stop(self.movement);
            }
            Goal::Breed => self.states.breed.timer = 0,
            Goal::EatBlock => {
                self.states.eat_ticks = self.config::<EatBlockGoal>().map_or(0, |g| g.eat_ticks);
                self.effects.eat_started = true;
                self.nav.stop(self.movement);
            }
            Goal::HurtByTarget => self.hurt_by_start(),
            Goal::NearestAttackableTarget => self.nearest_target_start(),
            Goal::MeleeAttack => self.melee_start(),
            Goal::PickupItems => self.pickup_start(),
            Goal::EquipItem => {}
            Goal::FleeSun => self.flee_sun_start(),
            Goal::RangedAttack => self.ranged_start(),
            Goal::AvoidMobType => self.avoid_start(),
            Goal::MergeWithStone => self.merge_start(),
            Goal::WakeUpFriends => self.wake_start(),
            Goal::HopAttack => self.hop_attack_start(),
            Goal::HopFloat
            | Goal::HopRandomDirection
            | Goal::HopKeepJumping
            | Goal::FloatWander => {}
            Goal::ChargeAttack => self.charge_start(),
            Goal::Swell => {
                self.nav.stop(self.movement);
                self.states.swell_ticks = 0;
            }
            Goal::LeapAtTarget => self.leap_start(),
            Goal::Leash => self.leash_start(),
            Goal::TakeBlock
            | Goal::PlaceBlock
            | Goal::ControlledByPlayer
            | Goal::RunAround
            | Goal::RideTamed => {}
            Goal::MoveTowardsTarget => self.approach_start(),
            Goal::TargetWhenPushed => self.pushed_start(),
            Goal::RaidGarden => self.raid_start(),
            Goal::RamAttack => self.ram_start(),
            Goal::JumpToBlock => self.jump_start(),
            Goal::TimerFlag1 => self.timer_flag_start(0),
            Goal::TimerFlag2 => self.timer_flag_start(1),
            Goal::TimerFlag3 => self.timer_flag_start(2),
            Goal::MountPathing => self.mount_pathing_start(),
            Goal::FindMount => self.find_mount_start(),
            goal @ (Goal::RandomSwim | Goal::SwimWander | Goal::SwimIdle) => self.swim_start(goal),
            goal @ (Goal::SquidLeaveGround
            | Goal::SquidIdle
            | Goal::SquidDive
            | Goal::SquidStranded
            | Goal::SquidFlee) => self.squid_start(goal),
            Goal::DrinkPotion | Goal::DrinkMilk => self.drink_start(),
            Goal::TradeInterest => self.interest_start(),
            Goal::FollowCaptain => self.captain_start(),
            Goal::HoldGround => self.nav.stop(self.movement),
            Goal::RandomBlock => self.random_block_start(),
            Goal::MoveToVillage => self.go_to_village_start(),
            Goal::Cheer => self.cheer_start(),
            Goal::KnockbackRoar => self.knockback_roar_start(),
            Goal::CheerSurvival => self.survival_start(),
            Goal::ChargeHeldItem => self.load_start(),
            Goal::SummonEntity => self.summon_start(),
            Goal::SendEvent => self.send_event_start(),
            Goal::StayWhileSitting => self.nav.stop(self.movement),
            Goal::FollowOwner => self.follow_owner_start(),
            Goal::TeleportToOwner => self.teleport_to_owner_start(),
            Goal::OwnerHurtByTarget => self.owner_hurt_by_start(),
            Goal::OwnerHurtTarget => self.owner_hurt_start(),
            Goal::Beg => self.beg_start(),
            Goal::OcelotAttack => self.ocelot_attack_start(),
            goal @ (Goal::HighestDamage | Goal::WitherSkulls | Goal::LookAtTarget) => {
                self.wither_start(goal)
            }
            goal @ (Goal::FireAtTarget | Goal::JumpAroundTarget | Goal::MoveAroundTarget) => {
                self.breeze_start(goal)
            }
            Goal::AvoidBlock => self.avoid_block_start(),
            Goal::AdmireItem => self.admire_start(),
            Goal::Barter => self.effects.hand = Some(super::HandWork::Trade),
            Goal::GoHome => self.go_home_start(),
            goal @ (Goal::MoveToWater | Goal::MoveToLand | Goal::LayEgg | Goal::StompTurtleEgg) => {
                self.shore_start(goal)
            }
            goal @ (Goal::SwimUpForBreath
            | Goal::RandomBreach
            | Goal::SwimWithEntity
            | Goal::FindUnderwaterTreasure) => self.dolphin_start(goal),
            Goal::PlayDead => self.play_dead_start(),
            goal @ (Goal::Croak | Goal::EatMob) => self.frog_start(goal),
            Goal::HomeRestriction => self.restriction_start(),
            Goal::MoveToBlock => self.go_to_block_start(),
            Goal::RandomHover => {
                let speed = self
                    .config::<RandomHoverGoal>()
                    .map_or(1.0, |goal| goal.speed_multiplier);
                self.follow_staged(speed);
            }
            Goal::RandomFly => {
                let speed = self
                    .config::<RandomFlyGoal>()
                    .map_or(1.0, |goal| goal.speed_multiplier);
                self.follow_staged(speed);
            }
            Goal::CircleAnchor => self.circle_start(),
            Goal::Swoop => self.swoop_start(),
            Goal::GuardianAttack => self.beam_start(),
            Goal::AquaticCharge => self.aquatic_charge_start(),
            Goal::GiveToOwner | Goal::GiveToNoteBlock | Goal::StayNearNoteBlock => {
                self.deliver_start()
            }
            Goal::Emerge => self.emerge_start(),
            Goal::Dig => self.dig_start(),
            Goal::Roar => self.roar_start(),
            Goal::SonicBoom => self.boom_start(),
            Goal::Investigate => self.investigate_start(),
            Goal::Sniff => self.sniff_start(),
            Goal::FollowMob => self.follow_mob_start(),
            Goal::UseKineticWeapon => self.spear_start(),
            Goal::NearestPrioritizedTarget => self.prioritized_start(),
            Goal::TradeWithPlayer => self.nav.stop(self.movement),
            Goal::LookAtTradingPlayer => {}
            goal @ (Goal::Sleep | Goal::Work | Goal::Mingle | Goal::Hide) => {
                self.errand_start(goal)
            }
            Goal::ReturnToDwelling => self.return_start(),
            Goal::DefendVillage => self.defend_start(),
            Goal::MakeLove => self.court_start(),
            Goal::ReceiveLove => self.nav.stop(self.movement),
            Goal::ShareItems => {}
            Goal::HarvestFarm => self.harvest_start(),
            Goal::FertilizeFarm => self.fertilize_start(),
            goal @ (Goal::Nap
            | Goal::FindCover
            | Goal::Pounce
            | Goal::EatCarriedItem
            | Goal::DefendTrusted
            | Goal::LayDown
            | Goal::RandomSitting
            | Goal::Snacking
            | Goal::Scared
            | Goal::Sneeze
            | Goal::Roll
            | Goal::SearchAndDig) => self.land_start(goal),
            Goal::RiseToLiquidLevel => {}
            Goal::MoveToLiquid => self.go_to_liquid_start(),
            Goal::LookAroundAndSit => self.sit_start(),
            Goal::SitOnBlock => self.seat_start(),
            goal @ (Goal::ExploreOutskirts
            | Goal::InspectBookshelf
            | Goal::MoveIndoors
            | Goal::MoveOutdoors
            | Goal::MoveThroughVillage
            | Goal::StrollTowardsVillage
            | Goal::Play) => self.walk_start(goal),
            Goal::SleepWithOwner => self.bed_start(),
            Goal::DropItemFor => self.gift_start(),
            Goal::FollowCaravan => self.caravan_start(),
            Goal::TransportItems => self.transport_start(),
            Goal::TakeFlower => self.take_flower_start(),
            Goal::OfferFlower => self.offer_start(),
        }
    }

    fn stop(&mut self, id: GoalId) {
        match Goal::from_id(id) {
            Goal::Float => {}
            Goal::Panic => {
                self.states.owner.panicking = false;
                self.nav.stop(self.movement);
            }
            Goal::RandomStroll
            | Goal::FleeSun
            | Goal::MergeWithStone
            | Goal::MoveTowardsTarget
            | Goal::MountPathing
            | Goal::RunAround
            | Goal::Leash
            | Goal::GiveToOwner
            | Goal::GiveToNoteBlock
            | Goal::StayNearNoteBlock
            | Goal::FollowOwner => self.nav.stop(self.movement),
            Goal::StayWhileSitting | Goal::TeleportToOwner => {}
            Goal::Emerge => self.emerge_stop(),
            Goal::Dig => self.dig_stop(),
            Goal::Roar => self.roar_stop(),
            Goal::SonicBoom => self.boom_stop(),
            Goal::Investigate => self.investigate_stop(),
            Goal::Sniff => self.sniff_stop(),
            Goal::TargetWhenPushed => self.target_stop(super::targeting::TargetSource::Pushed),
            Goal::FindMount => self.find_mount_stop(),
            Goal::OwnerHurtByTarget => {
                self.target_stop(super::targeting::TargetSource::OwnerHurtBy)
            }
            Goal::OwnerHurtTarget => self.target_stop(super::targeting::TargetSource::OwnerHurt),
            Goal::Beg => self.beg_stop(),
            Goal::OcelotAttack => self.ocelot_attack_stop(),
            goal @ (Goal::HighestDamage | Goal::WitherSkulls | Goal::LookAtTarget) => {
                self.wither_stop(goal)
            }
            goal @ (Goal::FireAtTarget | Goal::JumpAroundTarget | Goal::MoveAroundTarget) => {
                self.breeze_stop(goal)
            }
            Goal::WakeUpFriends
            | Goal::Swell
            | Goal::HopFloat
            | Goal::HopAttack
            | Goal::HopRandomDirection
            | Goal::HopKeepJumping
            | Goal::LeapAtTarget
            | Goal::TakeBlock
            | Goal::PlaceBlock
            | Goal::AdmireItem
            | Goal::Barter
            | Goal::ControlledByPlayer
            | Goal::RideTamed => {}
            Goal::AvoidBlock => self.avoid_block_stop(),
            Goal::GoHome => self.go_home_stop(),
            Goal::TradeWithPlayer | Goal::LookAtTradingPlayer => {}
            goal @ (Goal::Sleep | Goal::Work | Goal::Mingle | Goal::Hide) => self.errand_stop(goal),
            Goal::ReturnToDwelling => self.nav.stop(self.movement),
            Goal::DefendVillage => self.target_stop(super::targeting::TargetSource::Village),
            Goal::MakeLove => self.court_stop(),
            Goal::ReceiveLove => {}
            Goal::ShareItems => self.share_stop(),
            Goal::HarvestFarm => self.harvest_stop(),
            Goal::FertilizeFarm => self.fertilize_stop(),
            goal @ (Goal::MoveToWater | Goal::MoveToLand | Goal::LayEgg | Goal::StompTurtleEgg) => {
                self.shore_stop(goal)
            }
            goal @ (Goal::SwimUpForBreath
            | Goal::RandomBreach
            | Goal::SwimWithEntity
            | Goal::FindUnderwaterTreasure) => self.dolphin_stop(goal),
            Goal::PlayDead => self.play_dead_stop(),
            goal @ (Goal::Croak | Goal::EatMob) => self.frog_stop(goal),
            Goal::HomeRestriction | Goal::RandomHover | Goal::RandomFly => {
                self.nav.stop(self.movement)
            }
            Goal::MoveToBlock => self.go_to_block_stop(),
            Goal::CircleAnchor => {}
            Goal::Swoop => self.swoop_stop(),
            Goal::GuardianAttack => self.beam_stop(),
            Goal::AquaticCharge => self.aquatic_charge_stop(),
            Goal::FollowMob => self.follow_mob_stop(),
            Goal::UseKineticWeapon => self.spear_stop(),
            goal @ (Goal::Nap
            | Goal::FindCover
            | Goal::Pounce
            | Goal::EatCarriedItem
            | Goal::DefendTrusted
            | Goal::LayDown
            | Goal::RandomSitting
            | Goal::Snacking
            | Goal::Scared
            | Goal::Sneeze
            | Goal::Roll
            | Goal::SearchAndDig) => self.land_stop(goal),
            Goal::TransportItems => self.transport_stop(),
            Goal::TakeFlower => self.take_flower_stop(),
            Goal::OfferFlower => self.offer_stop(),
            Goal::NearestPrioritizedTarget => {
                self.target_stop(super::targeting::TargetSource::Prioritized)
            }
            Goal::FloatWander => self.float_wander_stop(),
            Goal::ChargeAttack => self.charge_stop(),
            Goal::FollowParent => {
                self.nav.stop(self.movement);
                self.states.parent = None;
            }
            Goal::Breed => {
                self.nav.stop(self.movement);
                self.states.breed = BreedState::default();
            }
            Goal::Tempt => {
                self.nav.stop(self.movement);
                self.states.tempt.player = None;
                self.states.tempt.last_seen = None;
                self.states.tempt.cooldown = TEMPT_COOLDOWN_TICKS;
                self.effects.tempted = Some(false);
                let ended = self.tempt_goal().and_then(|goal| goal.on_end.clone());
                self.effects.events.extend(ended);
            }
            Goal::LookAtPlayer => self.states.look_player = None,
            Goal::LookAtEntity => self.states.look_mob = None,
            Goal::RandomLookAround => self.states.look_ticks = 0,
            Goal::EatBlock => self.states.eat_ticks = 0,
            Goal::HurtByTarget => self.target_stop(super::targeting::TargetSource::HurtBy),
            Goal::NearestAttackableTarget => {
                self.target_stop(super::targeting::TargetSource::Nearest)
            }
            Goal::MeleeAttack => self.melee_stop(),
            Goal::PickupItems => self.pickup_stop(),
            Goal::EquipItem => {}
            Goal::RangedAttack => self.ranged_stop(),
            Goal::AvoidMobType => self.avoid_stop(),
            Goal::RaidGarden => self.raid_stop(),
            Goal::RamAttack => self.ram_stop(),
            Goal::JumpToBlock => self.jump_stop(),
            Goal::TimerFlag1 => self.timer_flag_stop(0),
            Goal::TimerFlag2 => self.timer_flag_stop(1),
            Goal::TimerFlag3 => self.timer_flag_stop(2),
            Goal::RandomSwim | Goal::SwimWander | Goal::SwimIdle => self.swim_stop(),
            Goal::SquidLeaveGround
            | Goal::SquidIdle
            | Goal::SquidDive
            | Goal::SquidStranded
            | Goal::SquidFlee => {}
            Goal::DrinkPotion => self.drink_stop(),
            Goal::DrinkMilk => self.milk_stop(),
            Goal::TradeInterest => self.interest_stop(),
            Goal::HoldGround => {}
            Goal::FollowCaptain | Goal::RandomBlock | Goal::MoveToVillage => {
                self.nav.stop(self.movement)
            }
            Goal::Cheer => self.cheer_stop(),
            Goal::KnockbackRoar => self.knockback_roar_stop(),
            Goal::CheerSurvival => self.survival_stop(),
            Goal::ChargeHeldItem => self.load_stop(),
            Goal::SummonEntity => self.summon_stop(),
            Goal::SendEvent => self.send_event_stop(),
            Goal::RiseToLiquidLevel => {}
            Goal::MoveToLiquid => self.go_to_liquid_stop(),
            Goal::LookAroundAndSit => self.sit_stop(),
            Goal::SitOnBlock => self.seat_stop(),
            goal @ (Goal::ExploreOutskirts
            | Goal::InspectBookshelf
            | Goal::MoveIndoors
            | Goal::MoveOutdoors
            | Goal::MoveThroughVillage
            | Goal::StrollTowardsVillage
            | Goal::Play) => self.walk_stop(goal),
            Goal::SleepWithOwner => self.bed_stop(),
            Goal::DropItemFor => self.gift_stop(),
            Goal::FollowCaravan => self.caravan_stop(),
        }
    }

    fn tick(&mut self, id: GoalId) {
        match Goal::from_id(id) {
            Goal::Float => {
                let chance = self
                    .config::<FloatGoal>()
                    .map_or(0.0, |g| g.chance_per_tick);
                if self.rng.r#gen::<f32>() < chance {
                    self.jump = true;
                }
            }
            Goal::Panic => {
                self.cry();
                self.states.panic_repath = self.states.panic_repath.saturating_sub(1);
                if self.states.panic_repath == 0 {
                    self.states.panic_repath = PANIC_REPATH_TICKS;
                    let speed = self
                        .config::<PanicGoal>()
                        .map_or(1.0, |g| g.base.speed_multiplier);
                    let target = self.states.panic_target;
                    if self.path_to(target) {
                        self.follow_staged(speed);
                    }
                }
            }
            Goal::RandomStroll
            | Goal::FleeSun
            | Goal::MergeWithStone
            | Goal::LeapAtTarget
            | Goal::TakeBlock
            | Goal::PlaceBlock
            | Goal::Barter
            | Goal::MoveTowardsTarget
            | Goal::MoveToLiquid
            | Goal::TimerFlag1
            | Goal::TimerFlag2
            | Goal::TimerFlag3
            | Goal::StayWhileSitting
            | Goal::TeleportToOwner
            | Goal::Emerge
            | Goal::Sniff => {}
            Goal::Dig => self.dig_tick(),
            Goal::Roar => self.roar_tick(),
            Goal::SonicBoom => self.boom_tick(),
            Goal::Investigate => self.investigate_tick(),
            Goal::RiseToLiquidLevel => self.rise_tick(),
            Goal::LookAroundAndSit => self.sit_tick(),
            Goal::SitOnBlock => self.seat_tick(),
            goal @ (Goal::ExploreOutskirts
            | Goal::InspectBookshelf
            | Goal::MoveIndoors
            | Goal::MoveOutdoors
            | Goal::MoveThroughVillage
            | Goal::StrollTowardsVillage
            | Goal::Play) => self.walk_tick(goal),
            Goal::SleepWithOwner => self.bed_tick(),
            Goal::DropItemFor => self.gift_tick(),
            Goal::FollowCaravan => self.caravan_tick(),
            Goal::RaidGarden => self.raid_tick(),
            Goal::RamAttack => self.ram_tick(),
            Goal::JumpToBlock => self.jump_tick(),
            Goal::AvoidBlock => self.avoid_block_tick(),
            Goal::AdmireItem => self.admire_tick(),
            Goal::GoHome => self.go_home_tick(),
            goal @ (Goal::MoveToWater | Goal::MoveToLand | Goal::LayEgg | Goal::StompTurtleEgg) => {
                self.shore_tick(goal)
            }
            goal @ (Goal::SwimUpForBreath
            | Goal::RandomBreach
            | Goal::SwimWithEntity
            | Goal::FindUnderwaterTreasure) => self.dolphin_tick(goal),
            Goal::PlayDead => self.play_dead_tick(),
            goal @ (Goal::Croak | Goal::EatMob) => self.frog_tick(goal),
            Goal::HomeRestriction | Goal::RandomHover | Goal::RandomFly => {}
            Goal::MoveToBlock => self.go_to_block_tick(),
            Goal::CircleAnchor => self.circle_tick(),
            Goal::Swoop => self.swoop_tick(),
            Goal::GuardianAttack => self.beam_tick(),
            Goal::AquaticCharge => self.aquatic_charge_tick(),
            Goal::GiveToOwner => self.give_tick(Recipient::Owner),
            Goal::GiveToNoteBlock => self.give_tick(Recipient::NoteBlock),
            Goal::StayNearNoteBlock => self.stay_near_tick(),
            Goal::FollowMob => self.follow_mob_tick(),
            Goal::UseKineticWeapon => self.spear_tick(),
            goal @ (Goal::Nap
            | Goal::FindCover
            | Goal::Pounce
            | Goal::EatCarriedItem
            | Goal::DefendTrusted
            | Goal::LayDown
            | Goal::RandomSitting
            | Goal::Snacking
            | Goal::Scared
            | Goal::Sneeze
            | Goal::Roll
            | Goal::SearchAndDig) => self.land_tick(goal),
            Goal::TransportItems => self.transport_tick(),
            Goal::TakeFlower => self.take_flower_tick(),
            Goal::OfferFlower => self.offer_tick(),
            Goal::MountPathing => self.mount_pathing_tick(),
            Goal::FindMount => self.find_mount_tick(),
            Goal::ControlledByPlayer => self.steered_tick(),
            Goal::RunAround => self.run_around_tick(),
            Goal::RideTamed => self.ride_tamed_tick(),
            Goal::FollowOwner => self.follow_owner_tick(),
            Goal::Beg => self.beg_tick(),
            Goal::OcelotAttack => self.ocelot_attack_tick(),
            Goal::TradeWithPlayer => self.nav.stop(self.movement),
            Goal::LookAtTradingPlayer => self.look_at_customer(),
            goal @ (Goal::Sleep | Goal::Work | Goal::Mingle | Goal::Hide) => self.errand_tick(goal),
            Goal::ReturnToDwelling => {}
            Goal::MakeLove => self.court_tick(),
            Goal::ReceiveLove => self.courted_tick(),
            Goal::ShareItems => self.share_tick(),
            Goal::HarvestFarm => self.harvest_tick(),
            Goal::FertilizeFarm => self.fertilize_tick(),
            goal @ (Goal::HighestDamage | Goal::WitherSkulls | Goal::LookAtTarget) => {
                self.wither_tick(goal)
            }
            goal @ (Goal::FireAtTarget | Goal::JumpAroundTarget | Goal::MoveAroundTarget) => {
                self.breeze_tick(goal)
            }
            Goal::WakeUpFriends => self.wake_tick(),
            Goal::Leash => self.leash_tick(),
            Goal::Swell => {
                self.nav.stop(self.movement);
                self.states.swell_ticks += 1;
                self.effects.swell_hiss = self.states.swell_ticks == SWELL_HISS_TICK;
            }
            Goal::HopFloat => self.hop_float_tick(),
            Goal::HopAttack => self.hop_attack_tick(),
            Goal::HopRandomDirection => self.hop_direction_tick(),
            Goal::HopKeepJumping => self.hop_keep_jumping_tick(),
            Goal::FloatWander => self.float_wander_tick(),
            Goal::ChargeAttack => self.charge_tick(),
            Goal::EatBlock => {
                self.states.eat_ticks = self.states.eat_ticks.max(1) - 1;
                if self.states.eat_ticks == 0 {
                    self.effects.eat_finished = true;
                }
            }
            Goal::HurtByTarget
            | Goal::NearestAttackableTarget
            | Goal::NearestPrioritizedTarget
            | Goal::TargetWhenPushed
            | Goal::OwnerHurtByTarget
            | Goal::OwnerHurtTarget
            | Goal::DefendVillage => self.target_tick(),
            Goal::MeleeAttack => self.melee_tick(),
            Goal::PickupItems => self.pickup_tick(),
            Goal::EquipItem => self.equip_tick(),
            Goal::RangedAttack => self.ranged_tick(),
            Goal::AvoidMobType => self.avoid_tick(),
            goal @ (Goal::RandomSwim | Goal::SwimWander | Goal::SwimIdle) => self.swim_tick(goal),
            goal @ (Goal::SquidLeaveGround
            | Goal::SquidIdle
            | Goal::SquidDive
            | Goal::SquidStranded
            | Goal::SquidFlee) => self.squid_tick(goal),
            Goal::DrinkPotion | Goal::DrinkMilk => self.drink_tick(),
            Goal::TradeInterest => self.interest_tick(),
            Goal::FollowCaptain => self.captain_tick(),
            Goal::HoldGround => self.hold_tick(),
            Goal::RandomBlock | Goal::MoveToVillage => {}
            Goal::Cheer => self.cheer_tick(),
            Goal::KnockbackRoar => self.knockback_roar_tick(),
            Goal::CheerSurvival => self.survival_tick(),
            Goal::ChargeHeldItem => self.load_tick(),
            Goal::SummonEntity => self.summon_tick(),
            Goal::SendEvent => self.send_event_tick(),
            Goal::Tempt => {
                let Some(goal) = self.tempt_goal() else {
                    return;
                };
                let Some(player) = self.player(self.states.tempt.player) else {
                    return;
                };
                let (speed, vertical) = (goal.base.speed_multiplier, goal.can_tempt_vertically);
                let stop = if goal.stop_distance < 0.0 {
                    TEMPT_DEFAULT_STOP_DISTANCE
                } else {
                    goal.stop_distance
                };
                self.tempt_cry();
                self.look.look_at(player.eye, TEMPT_HEAD_TURN);
                let mut delta = player.feet - self.body.feet;
                if !vertical {
                    delta.y = 0.0;
                }
                let close = (PLAYER_BOX_WIDTH + self.body.width) * 0.5 + f64::from(stop);
                if delta.length_squared() < close * close {
                    self.nav.stop(self.movement);
                    return;
                }
                if self.float_to(player.eye) {
                    return;
                }
                if self.states.tempt.repath == 0 || self.nav.is_done() {
                    self.states.tempt.repath = TEMPT_REPATH_TICKS + self.rng.gen_range(0..=3);
                    self.repath_toward(player.feet, speed);
                } else {
                    self.states.tempt.repath -= 1;
                }
            }
            Goal::FollowParent => {
                let Some(parent) = self.mob(self.states.parent).map(|m| m.feet) else {
                    return;
                };
                if self.states.parent_repath > 0 {
                    self.states.parent_repath -= 1;
                    return;
                }
                self.states.parent_repath = FOLLOW_PARENT_REPATH_TICKS;
                let speed = self
                    .config::<FollowParentGoal>()
                    .map_or(1.0, |g| g.base.speed_multiplier);
                self.repath_toward(parent, speed);
            }
            Goal::LookAtPlayer => {
                if let Some(player) = self.player(self.states.look_player) {
                    self.look.look_at(player.eye, LOOK_AT_PLAYER_HEAD_TURN);
                }
                self.states.look_ticks -= 1;
            }
            Goal::LookAtEntity => {
                if let Some(mob) = self.mob(self.states.look_mob) {
                    self.look.glance_at(mob_eye(&mob), LOOK_AT_PLAYER_HEAD_TURN);
                }
                self.states.look_ticks -= 1;
            }
            Goal::RandomLookAround => {
                self.look
                    .look_at(self.states.look_point, LOOK_IDLE_HEAD_TURN);
                self.states.look_ticks -= 1;
            }
            Goal::Breed => {
                let Some(partner) = self.mob(self.states.breed.partner) else {
                    return;
                };
                self.look
                    .look_at(partner.feet + DVec3::Y * partner.height, BREED_HEAD_TURN);
                let speed = self
                    .config::<BreedGoal>()
                    .map_or(1.0, |g| g.base.speed_multiplier);
                self.repath_toward(partner.feet, speed);
                self.states.breed.timer += 1;
                if self.states.breed.timer >= BREED_CHECK_TICKS {
                    if box_gap_sq(&self.aabb(), &partner.aabb())
                        <= BREED_TOUCH_DIST * BREED_TOUCH_DIST
                    {
                        self.effects.mate = Some(MateRequest {
                            a: self.entity,
                            b: partner.entity,
                        });
                    }
                    if partner.feet.distance_squared(self.body.feet)
                        <= BREED_MAX_PARTNER_DIST * BREED_MAX_PARTNER_DIST
                    {
                        self.states.breed.timer = 0;
                    }
                }
            }
        }
    }
}
