//! Mob AI: authored goals, navigation and the native move/look/jump
//! controls.
//!
//! [`tick_mob_ai`] runs every server tick in the physics set, after the
//! definition barrier and [`super::derive_mob_state`] and before
//! `tick_physics`. For every living mob it (re)builds the goal composition
//! when the definition changed, ticks the goal selector, follows the current
//! path, runs the move and look controls, and turns the result into body
//! yaw, head yaw and velocity (acceleration and jumps) that the physics step
//! then integrates. [`push_mobs`] then pushes nearby pushable mobs apart.

pub(crate) mod admire;
mod aquatic_charge;
mod avoid;
mod avoid_block;
pub(crate) mod ball;
pub(crate) mod barter;
mod beg;
mod block_seat;
mod break_door;
mod breeze;
pub(crate) mod caravan;
pub(crate) mod carry;
mod climb;
pub(in crate::entity::mob) mod control;
mod courtship;
pub(crate) mod crossbow;
mod defend;
mod deliver;
mod dig;
mod dolphin;
mod eat_block;
mod effect_aura;
mod farm;
mod flee_sun;
mod flight;
pub(crate) mod flower;
pub mod fly;
mod follow_mob;
mod fox;
mod frog;
mod glide;
mod go_home;
mod goals;
mod golem;
mod group;
mod guardian;
pub mod hop;
mod hover;
mod interest;
mod jump_to_block;
pub(crate) mod land;
mod leap;
mod leash;
mod liquid;
mod melee;
mod mount;
mod move_to_block;
pub(crate) mod nearby;
mod ocelot_attack;
mod open_door;
mod owner;
mod panda;
mod path;
mod patrol;
pub(crate) mod pet_night;
mod pickup;
pub(crate) mod play_dead;
mod potion;
mod pounce;
mod prioritized;
mod pull_in;
mod raid_garden;
mod raider;
mod ram;
mod ranged;
mod ride_tamed;
mod roar;
pub mod roost;
pub mod sensing;
mod share;
pub(crate) mod shore;
pub mod silverfish;
pub(crate) mod sit;
mod skip;
mod soar;
mod spear;
pub(crate) mod spell;
mod swim;
pub(in crate::entity::mob) mod swim_flock;
pub(crate) mod swim_squid;
pub(crate) mod targeting;
mod timer_flags;
pub(crate) mod transport;
mod turns;
mod village_walks;
pub(in crate::entity::mob) mod villager;
pub(crate) mod warden;

pub(crate) use self::control::wrap_degrees;
pub(crate) use raid_garden::Appetite;
pub(crate) use targeting::{Candidate, untargetable_player};

#[cfg(test)]
mod tests;
pub mod vex;
mod wither;

pub(crate) use self::break_door::stop_breaking_doors;
pub use self::climb::sync_wall_climbing;
pub use self::flight::FlightBudget;
pub(crate) use self::fly::solid;
pub use self::melee::{StompClock, StompStep, tick_stomp_attacks};
pub use self::path::{PathBlockTable, PathfinderScratch, WalkBudget};
pub use self::vex::tick_charge_hits;
pub(crate) use self::wither::SkullShot;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::EnumsActorEvent;
use rustc_hash::FxHashMap;

use self::control::{Body, LookControl, MoveControl, PathFollower, travel};
use self::goals::{Effects, Goal, GoalContext, GoalStates, goal_specs};
use self::nearby::{ItemView, MobView, Nearby, PlayerView};
use self::path::WalkPolicy;
use super::MobKind;
use super::armor_stand::ArmorStand;
use super::boss::wither::{Growing, Wither};
use super::components::ball::BallPresets;
use super::components::blocks::ShunnedBlocks;
use super::components::body::SteadyUnderway;
use super::components::swim::{FlockingConfig, SwimMovement};
use super::components::{
    AirNavigation, AmphibiousMovement, BasicMovementConfig, DynamicJump, FloatNavigation,
    GlideMovement, GroupSize, HopMovementConfig, JumpConfig, Pushable, SelfEvent, SkipMovement,
    WalkNavigationConfig,
};
use super::constants::{
    CLIMB_SPEED, DEFAULT_JUMP_POWER, DEFAULT_MAX_TURN, ENTITY_PUSH_MIN_DISTANCE, ENTITY_PUSH_REACH,
    ENTITY_PUSH_STRENGTH, LIQUID_JUMP_IMPULSE, MOB_EYE_HEIGHT_RATIO, PLAYER_BOX_HEIGHT,
    PLAYER_BOX_WIDTH, SCAFFOLDING_CLIMB_SPEED, VEX_LOOK_HEIGHT_RATIO, WATER_MOVE_SPEED,
};
use super::mounts::steer::Driven;
use super::state::{AttackTarget, Dead, InLove, MateRequest, Persistent};
use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    ActiveEffect, DroppedItem, EffectType, OnGround, PhysicsBody, Player, Position, Rotation,
    Velocity,
};
use crate::entity::cushion::Cushion;
use crate::entity::definition::DefinitionState;
use crate::entity::definition::attributes::AttributeId;
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects::EffectPhysics;
use crate::entity::goal_selector::{GoalSelector, GoalSpec};
use crate::entity::item_drop::PLAYER_EYE_HEIGHT;
use crate::entity::riding::{self, Riding};
use crate::entity::systems::physics::contact::{BlockContact, acceleration_friction, jump_scale};
use crate::entity::systems::physics::{Swimming, living_liquid};
use crate::entity::vehicle::Vehicle;
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;

/// Per-mob AI state: the goal selector over the authored goals, their
/// runtime state, the current path and the move/look controls. Inserted at
/// spawn; removed once the mob dies.
#[derive(Component, Debug, Default)]
pub struct MobBrain {
    selector: GoalSelector,
    specs: Vec<GoalSpec>,
    states: GoalStates,
    nav: PathFollower,
    movement: MoveControl,
    look: LookControl,
}

impl MobBrain {
    /// Whether the mob currently follows a path.
    pub fn is_navigating(&self) -> bool {
        !self.nav.is_done()
    }

    /// Whether the mob's `behavior.panic` runs (the `is_panicking` filter).
    /// Not known while the mob itself thinks.
    pub fn is_panicking(&self) -> bool {
        self.selector.is_running(Goal::Panic.id())
    }

    /// Whether the mob runs from someone (`behavior.avoid_mob_type`, the
    /// `is_avoiding_mobs` filter). Not known while the mob itself thinks.
    pub fn is_avoiding(&self) -> bool {
        self.selector.is_running(Goal::AvoidMobType.id())
    }

    /// Whether the mob goes to a block to sit on, or sits on it (tests).
    #[cfg(test)]
    pub fn seeks_a_seat(&self) -> bool {
        self.selector.is_running(Goal::SitOnBlock.id())
    }

    /// Whether the mob's `behavior.swim_idle` runs (tests).
    #[cfg(test)]
    pub fn idles_in_water(&self) -> bool {
        self.selector.is_running(Goal::SwimIdle.id())
    }

    /// The path searches its goals have made (tests).
    #[cfg(test)]
    pub fn searches(&self) -> u32 {
        self.states.searches
    }

    /// The walks it got an answer for of those (tests).
    #[cfg(test)]
    pub fn served(&self) -> u32 {
        self.states.served
    }

    /// The walk searches made for those answers (tests).
    #[cfg(test)]
    pub fn walk_searches(&self) -> u32 {
        self.states.walk_searches
    }

    /// The float control's state (tests).
    #[cfg(test)]
    pub fn fly(&self) -> &fly::FlyState {
        &self.states.fly
    }

    /// The float control's state, to pin a wander (tests).
    #[cfg(test)]
    pub fn fly_mut(&mut self) -> &mut fly::FlyState {
        &mut self.states.fly
    }

    /// Keep a hovering mob from rising to its target (tests).
    #[cfg(test)]
    pub fn never_hover(&mut self) {
        self.states.hover.stay_down();
    }
}

/// What a mob's AI does this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// Tick the goals; rebuild the goal composition first when `true`.
    Think(bool),
    /// The mob died: stop every running goal once and drop the brain.
    Die,
}

/// Reused per-tick buffers of [`tick_mob_ai`].
#[derive(Default)]
pub struct AiScratch {
    mobs: Vec<(Entity, Turn)>,
    nearby: Nearby,
    /// World work the goals asked for this tick.
    deferred: Deferred,
    /// Door collision boxes for [`break_door`].
    boxes: Vec<Aabb>,
    paths: PathfinderScratch,
    targets: targeting::TargetSearch,
}

/// What a mob does with an item it admires this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandWork {
    /// It has looked at the item long enough, or was hurt (`admire`).
    StopAdmiring { finished: bool },
    /// It gives what its currency buys (`barter`).
    Trade,
}

/// World work the goals of this tick asked for, done once the AI's resource
/// scopes end (it fires events, draws randomness, spawns actors or changes
/// blocks).
#[derive(Default)]
struct Deferred {
    /// Mobs whose eat timer ran out.
    eaten: Vec<Entity>,
    /// Melee hits `(attacker, target)`.
    attacks: Vec<(Entity, Entity)>,
    /// Ranged shots `(shooter, target)`.
    shots: Vec<(Entity, Entity)>,
    /// Item pickups, equips and pickup events.
    gear: Vec<(Entity, pickup::GearWork)>,
    /// Target changes (`on_target_acquired` / `on_target_escape`).
    target_changes: Vec<TargetChange>,
    /// Silverfish merging into blocks and waking their friends.
    silverfish: Vec<(Entity, silverfish::SilverfishWork)>,
    /// Blocks taken and put down.
    carry: Vec<(Entity, carry::CarryWork)>,
    /// Charges that hit something.
    rams: Vec<(Entity, super::combat::ram::RamWork)>,
    /// Crops bitten.
    bites: Vec<(Entity, glam::IVec3)>,
    /// Events goals fire on their mobs.
    events: Vec<(Entity, SelfEvent)>,
    /// Mobs mounting the mob they walked to `(rider, mount)`.
    mounts: Vec<(Entity, Entity)>,
    /// Wild mounts that make up their mind about their rider, and driven ones
    /// that jumped.
    decided: Vec<Entity>,
    leapt: Vec<Entity>,
    /// Mobs that join or leave a caravan.
    caravans: Vec<(Entity, caravan::CaravanWork)>,
    /// Potions taken in hand and drunk.
    potions: Vec<(Entity, potion::PotionWork)>,
    /// Members of a patrol whose target came near.
    alarms: Vec<(Entity, patrol::Alarm)>,
    /// Mobs whose roar goes out, and villagers that let a firework off.
    roars: Vec<Entity>,
    fireworks: Vec<Entity>,
    /// What traders hold up.
    interests: Vec<(Entity, interest::InterestWork)>,
    /// Crossbows being loaded.
    crossbows: Vec<(Entity, crossbow::CrossbowWork)>,
    /// Spears raised and lowered.
    spears: Vec<(Entity, spear::SpearWork)>,
    /// The skulls of withers and the shots goals aim themselves.
    skulls: Vec<(Entity, wither::SkullShot)>,
    aimed: Vec<(Entity, breeze::AimedShot)>,
    /// Eggs laid and stomped.
    eggs: Vec<(Entity, shore::EggWork)>,
    /// Meals pulled in and swallowed.
    meals: Vec<(Entity, frog::MealWork)>,
    /// Mobs that play dead and heal, for so many ticks.
    healing: Vec<(Entity, u32)>,
    /// Spells: poses, sounds, fangs, summoned mobs and events.
    spells: Vec<(Entity, spell::SpellWork)>,
    /// Items admired and traded.
    hands: Vec<(Entity, HandWork)>,
    /// Villagers lying down and getting up.
    beds: Vec<(Entity, super::village::bed::BedWork)>,
    /// Villagers finding a mate and having children.
    loves: Vec<(Entity, super::village::love::LoveWork)>,
    /// Presents pets drop `(pet, whom for)`.
    gifts: Vec<(Entity, Entity)>,
    /// Food thrown to others.
    shares: Vec<(Entity, share::ShareWork)>,
    /// Work on fields and at composters.
    farms: Vec<(Entity, crate::server::game::farming::FarmWork)>,
    /// Bees going into the hive at a block.
    hives: Vec<(Entity, glam::IVec3)>,
    /// Beams heard and felt, and players cursed.
    beams: Vec<(Entity, super::combat::beam::BeamWork)>,
    /// Charges through the water that hit `(mob, target)`.
    charges: Vec<(Entity, Entity)>,
    /// Carried items thrown to somebody.
    throws: Vec<(Entity, deliver::Throw)>,
    /// Wardens roaring, smelling, striking and gone.
    wardens: Vec<(Entity, warden::WardenWork)>,
    /// What foxes, pandas and sniffers do to the world.
    land: Vec<(Entity, land::LandWork)>,
    /// Containers looked into and left.
    transport: Vec<(Entity, transport::TransportWork)>,
}

type BrainQuery = (
    Entity,
    Ref<'static, DefinitionState>,
    Ref<'static, MobBrain>,
    Has<Dead>,
);
type ViewQuery = (
    Entity,
    &'static Position,
    &'static PhysicsBody,
    &'static ActorFlags,
    Option<&'static InLove>,
    Has<Dead>,
);

/// System: run every mob's AI for this tick.
#[allow(clippy::type_complexity)]
pub fn tick_mob_ai(
    world: &mut World,
    brains: &mut QueryState<BrainQuery, With<MobKind>>,
    views: &mut QueryState<ViewQuery, With<MobKind>>,
    players: &mut QueryState<(Entity, &Position, &Rotation), With<Player>>,
    items: &mut QueryState<(Entity, &Position), With<DroppedItem>>,
    mut scratch: Local<AiScratch>,
) {
    let scratch = &mut *scratch;
    scratch.mobs.clear();
    scratch
        .mobs
        .extend(brains.iter(world).map(|(entity, definition, brain, dead)| {
            let turn = if dead {
                Turn::Die
            } else {
                // A brain given later knows none of its goals yet either.
                Turn::Think(definition.is_changed() || brain.is_added())
            };
            (entity, turn)
        }));
    if scratch.mobs.is_empty() {
        return;
    }
    // Who got no path search in the last tick has the first now.
    if let Some(budget) = world.get_resource::<WalkBudget>() {
        budget.order(&mut scratch.mobs, |mob| mob.0);
    }
    let tick = world.resource::<TickCounter>().current;
    scratch.nearby.rebuild(
        players
            .iter(world)
            .map(|(entity, position, rotation)| PlayerView::new(entity, position.0, rotation)),
        views
            .iter(world)
            .map(|(entity, position, body, flags, love, dead)| MobView {
                entity,
                feet: position.0,
                width: body.width,
                height: body.height,
                baby: flags.get(actor_flags::BABY).unwrap_or(false),
                in_love: love.is_some_and(|love| tick < love.until_tick),
                dead,
            }),
    );
    scratch
        .nearby
        .rebuild_items(items.iter(world).map(|(entity, position)| ItemView {
            entity,
            feet: position.0,
        }));
    world.resource_scope(|world, table: Mut<PathBlockTable>| {
        world.resource_scope(|world, mut rng: Mut<EntityRandom>| {
            for &(entity, turn) in &scratch.mobs {
                let mut brain = std::mem::take(
                    &mut *world
                        .get_mut::<MobBrain>(entity)
                        .expect("queried with a brain"),
                );
                let output = think(
                    world,
                    entity,
                    turn,
                    &mut brain,
                    &table,
                    &mut rng,
                    tick,
                    &scratch.nearby,
                    &mut scratch.paths,
                    &mut scratch.targets,
                );
                if turn == Turn::Die {
                    world.entity_mut(entity).remove::<MobBrain>();
                } else {
                    *world
                        .get_mut::<MobBrain>(entity)
                        .expect("queried with a brain") = brain;
                }
                if let Some(output) = output {
                    apply(world, entity, output, &mut scratch.deferred);
                }
            }
        });
    });
    let deferred = &mut scratch.deferred;
    for entity in deferred.eaten.drain(..) {
        eat_block::finish_eating(world, entity);
    }
    for (attacker, target) in deferred.attacks.drain(..) {
        super::combat::melee::melee_attack(world, attacker, target);
    }
    for (shooter, target) in deferred.shots.drain(..) {
        super::combat::ranged::shoot(world, shooter, target);
    }
    for (shooter, skull) in deferred.skulls.drain(..) {
        super::combat::ranged::shoot_skull(world, shooter, &skull);
    }
    for (shooter, shot) in deferred.aimed.drain(..) {
        super::combat::ranged::shoot_from(world, shooter, &shot.projectile, shot.from, shot.at);
    }
    for (entity, work) in deferred.gear.drain(..) {
        pickup::finish(world, entity, work);
    }
    for (entity, work) in deferred.silverfish.drain(..) {
        super::life::infested::finish(world, entity, work);
    }
    for (entity, work) in deferred.carry.drain(..) {
        carry::finish(world, entity, work);
    }
    for (entity, work) in deferred.rams.drain(..) {
        super::combat::ram::finish(world, entity, work);
    }
    for (entity, crop) in deferred.bites.drain(..) {
        raid_garden::bite(world, entity, crop);
    }
    for (entity, event) in deferred.events.drain(..) {
        // A dying mob's goals stop without a word.
        if world.get::<Dead>(entity).is_none() {
            // One the mob does not define does nothing: the vanilla sniffer
            // names `on_searching_start` and defines no such event.
            super::interaction::fire_self_event(world, entity, &event, None);
        }
    }
    for (rider, mount) in deferred.mounts.drain(..) {
        // Another mob may have taken the seat in this tick.
        let _ = riding::mount(world, rider, mount, riding::Boarding::Asked);
    }
    for mount in deferred.decided.drain(..) {
        super::mounts::temper::make_up_its_mind(world, mount);
    }
    for mount in deferred.leapt.drain(..) {
        super::mounts::rear(world, mount);
        if let Some(centre) = super::net::sound::body_centre(world, mount) {
            super::net::sound::play_level_sound(world, Some(mount), centre, "jump", -1);
        }
    }
    for (entity, work) in deferred.caravans.drain(..) {
        caravan::finish(world, entity, work);
    }
    for (entity, work) in deferred.potions.drain(..) {
        potion::finish(world, entity, work);
    }
    for (entity, alarm) in deferred.alarms.drain(..) {
        patrol::alert(world, entity, &alarm);
    }
    for entity in deferred.roars.drain(..) {
        super::combat::roar::roar(world, entity);
    }
    for entity in deferred.fireworks.drain(..) {
        raider::let_off(world, entity);
    }
    for (entity, work) in deferred.interests.drain(..) {
        interest::finish(world, entity, work);
    }
    for (entity, work) in deferred.crossbows.drain(..) {
        crossbow::finish(world, entity, work);
    }
    for (entity, work) in deferred.spears.drain(..) {
        spear::finish(world, entity, work);
    }
    for (entity, work) in deferred.spells.drain(..) {
        spell::finish(world, entity, work);
    }
    for (entity, work) in deferred.eggs.drain(..) {
        crate::server::game::eggs::finish(world, entity, work);
    }
    for (entity, work) in deferred.meals.drain(..) {
        frog::finish(world, entity, work);
    }
    for (entity, ticks) in deferred.healing.drain(..) {
        let regeneration = ActiveEffect::new(0, ticks);
        crate::entity::effects::give(world, entity, EffectType::REGENERATION, regeneration);
    }
    for (entity, work) in deferred.hands.drain(..) {
        match work {
            HandWork::StopAdmiring { finished } => admire::finish(world, entity, finished),
            HandWork::Trade => barter::trade(world, entity),
        }
    }
    for (entity, work) in deferred.beds.drain(..) {
        super::village::bed::finish(world, entity, work);
    }
    for (entity, work) in deferred.loves.drain(..) {
        super::village::love::finish(world, entity, work);
    }
    for (pet, to) in deferred.gifts.drain(..) {
        pet_night::give(world, pet, to);
    }
    for (entity, work) in deferred.shares.drain(..) {
        share::finish(world, entity, work);
    }
    for (entity, work) in deferred.farms.drain(..) {
        crate::server::game::farming::finish(world, entity, work);
    }
    for (bee, hive) in deferred.hives.drain(..) {
        crate::server::game::utility::bee_returned(world, bee, hive);
    }
    for (guardian, work) in deferred.beams.drain(..) {
        super::combat::beam::finish(world, guardian, work);
    }
    for (mob, target) in deferred.charges.drain(..) {
        super::combat::charge::hit(world, mob, target);
    }
    for (entity, throw) in deferred.throws.drain(..) {
        deliver::throw_item(world, entity, throw);
    }
    for (entity, work) in deferred.wardens.drain(..) {
        warden::finish(world, entity, work);
    }
    for (entity, work) in deferred.land.drain(..) {
        land::finish(world, entity, work);
    }
    for (entity, work) in deferred.transport.drain(..) {
        transport::finish(world, entity, work);
    }
    for change in deferred.target_changes.drain(..) {
        fire_target_trigger(world, change);
    }
    effect_aura::tick_effect_auras(world, &scratch.mobs, &scratch.nearby, tick);
    pull_in::pull_riders_in(world, &scratch.mobs, &scratch.nearby);
    open_door::tick_door_openers(
        world,
        scratch
            .mobs
            .iter()
            .filter(|(_, turn)| *turn != Turn::Die)
            .map(|&(entity, _)| entity),
        &scratch.nearby,
        tick,
    );
    break_door::tick_door_breakers(
        world,
        scratch
            .mobs
            .iter()
            .filter(|(_, turn)| *turn != Turn::Die)
            .map(|&(entity, _)| entity),
        tick,
        &mut scratch.boxes,
    );
}

/// The result of one mob's tick.
struct Output {
    yaw: f32,
    head_yaw: f32,
    velocity: DVec3,
    /// The mob swims toward a waypoint this tick (no gravity in water).
    swimming: bool,
    effects: Effects,
}

#[allow(clippy::too_many_arguments)]
fn think(
    world: &World,
    entity: Entity,
    turn: Turn,
    brain: &mut MobBrain,
    table: &PathBlockTable,
    rng: &mut EntityRandom,
    tick: u64,
    nearby: &Nearby,
    paths: &mut PathfinderScratch,
    targets: &mut targeting::TargetSearch,
) -> Option<Output> {
    let mob = world.entity(entity);
    let kind = mob.get::<MobKind>()?;
    let feet = mob.get::<Position>()?.0;
    let rotation = *mob.get::<Rotation>()?;
    let velocity = mob.get::<Velocity>()?.0;
    let on_ground = mob.get::<OnGround>().is_some_and(|g| g.0);
    let physics = mob.get::<PhysicsBody>()?;
    let baby = mob
        .get::<ActorFlags>()
        .is_some_and(|f| f.get(actor_flags::BABY).unwrap_or(false));
    let jump_power = mob
        .get::<JumpConfig>()
        .map_or(DEFAULT_JUMP_POWER, |j| j.jump_power);
    let max_turn = mob
        .get::<BasicMovementConfig>()
        .map_or(DEFAULT_MAX_TURN, |m| m.max_turn);
    let body = Body {
        feet,
        width: physics.width,
        height: physics.height,
        step_height: physics.step_height,
        on_ground,
        liquid: living_liquid(world, Aabb::from_feet(feet, physics.width, physics.height)),
        movement: (movement_speed(mob, kind) + brain.states.potion.speed_modifier()).max(0.0),
        underwater: liquid_speed(mob, kind.0.underwater_attribute.as_ref()),
        lava: liquid_speed(mob, kind.0.lava_attribute.as_ref()),
        lava_walker: physics.blocks.lava_depth.is_some(),
        climb_speed: climb_speed(world, physics, feet),
        jump_scale: jump_scale(world, feet),
    };
    let friction = acceleration_friction(world, physics, feet);
    let mut policy = WalkPolicy::new(
        mob.get::<WalkNavigationConfig>(),
        mob.get::<ActorFlags>()
            .is_some_and(|f| f.get(actor_flags::DOOR_BREAKER).unwrap_or(false)),
        jump_power,
        physics.gravity,
    );
    policy.shuns = mob.get::<ShunnedBlocks>().map(|shunned| &shunned.0);
    // Door openers (`minecraft:annotation.open_door`, `open_door`) tell
    // doors apart as breakers do: they cross the wooden ones.
    if policy.can_open_doors
        && mob
            .get::<ActorFlags>()
            .is_some_and(|f| f.get(actor_flags::DOOR_OPENER).unwrap_or(false))
    {
        policy.door_breaker = true;
    }

    let MobBrain {
        selector,
        specs,
        states,
        nav,
        movement,
        look,
    } = brain;
    let in_water = body.liquid == Some(LiquidKind::Water);
    // A navigation that only swims, without a move control of the
    // definition's own (the dolphin's), is steered as the fish are.
    let swims = mob.contains::<SwimMovement>()
        || (policy.can_swim && !policy.can_walk && !mob.contains::<BasicMovementConfig>());
    // `movement.amphibious` holds its height in water and swims to whatever
    // point it goes for (provisional: its sinking is not measured; the
    // navigations of all its mobs say `can_sink` false).
    let amphibious = mob.contains::<AmphibiousMovement>();
    let afloat = in_water && amphibious;
    let mut effects = Effects::default();
    let effect_physics = mob.get::<EffectPhysics>().copied().unwrap_or_default();
    let eased = effect_physics.slow_falling || effect_physics.levitation.is_some();
    // The vex's move control steers before its goals think, whatever its
    // navigation says (`vex`): a course a goal sets is first flown on the
    // next tick.
    let vex = kind.0.native.vex;
    let vex_flight = vex.filter(|_| turn != Turn::Die).map(|class| {
        movement.wanted = None;
        // With a target its body faces the target, else its motion.
        let facing = states
            .targets
            .target
            .and_then(|target| targeting::Candidate::of(world, target))
            .map(|target| target.pos);
        states.fly.steer(
            feet,
            vex::arrival_distance(physics.width, physics.height),
            class.arrival_slowdown,
            rotation.yaw,
            max_turn,
            facing,
            velocity,
        )
    });
    if turn == Turn::Think(true) {
        // A rebuilt composition rebuilds the native goals.
        if states.melee.swinging() {
            effects.flags.push((actor_flags::DELAYED_ATTACK, false));
        }
        if states.melee.reset() {
            effects.standing = Some(false);
        }
        states.targets.reset();
        states.failed.forget();
    }
    let mut ctx = GoalContext {
        world,
        table,
        entity,
        archetype: &kind.0,
        body,
        physics,
        policy,
        velocity,
        yaw: rotation.yaw,
        head_yaw: rotation.head_yaw,
        baby,
        tick,
        rng: &mut rng.0,
        nearby,
        states: &mut *states,
        scratch: paths,
        targets,
        nav: &mut *nav,
        movement: &mut *movement,
        look: &mut *look,
        jump: false,
        effects: &mut effects,
    };
    match turn {
        Turn::Die => {
            // The goals stop; the target stays (BDS keeps a dying mob's
            // `TARGET` actor data, and a dying angry mob can still spread
            // its anger at it).
            selector.stop_all(&mut ctx);
            return Some(Output {
                yaw: rotation.yaw,
                head_yaw: rotation.head_yaw,
                velocity,
                swimming: false,
                effects,
            });
        }
        Turn::Think(true) => {
            goal_specs(world, entity, specs);
            selector
                .update(specs, &mut ctx)
                .expect("goal ids are distinct per kind");
            ctx.forget_timer_flags();
        }
        Turn::Think(false) => {}
    }
    let bat = kind.0.native.bat;
    let resting = bat.is_some()
        && mob
            .get::<ActorFlags>()
            .is_some_and(|f| f.get(actor_flags::RESTING).unwrap_or(false));
    if let (Some(class), true) = (bat, resting) {
        // A resting bat neither thinks nor moves; it only checks whether
        // to wake (`roost`).
        let velocity = match roost::rest(world, nearby, &class, &ctx.body) {
            roost::Rest::Hold(velocity) => velocity,
            roost::Rest::Wake => {
                ctx.effects.resting = Some(false);
                DVec3::ZERO
            }
        };
        return Some(Output {
            yaw: rotation.yaw,
            head_yaw: rotation.head_yaw,
            velocity,
            swimming: false,
            effects,
        });
    }
    if ctx.config::<Growing>().is_some() {
        // A growing wither neither thinks nor moves; it only falls.
        return Some(Output {
            yaw: rotation.yaw,
            head_yaw: rotation.head_yaw,
            velocity: wither::fly(velocity, feet, None, false),
            swimming: false,
            effects,
        });
    }
    ctx.check_unheld_target();
    ctx.count_group();
    selector.tick(&mut ctx);
    ctx.sit_or_stand_up();
    if let Some(class) = &vex {
        ctx.vex_wander(class);
    }
    if kind.0.native.guardian.is_some_and(|class| class.elder) {
        ctx.seek_cursed();
    }
    let goal_jump = ctx.jump;
    let eyes = body.height * MOB_EYE_HEIGHT_RATIO;
    // What `behavior.float` asks of a flyer that no path and no gravity moves:
    // the push up that any mob gets from it in a liquid.
    let lift = if goal_jump && body.liquid.is_some() {
        DVec3::Y * LIQUID_JUMP_IMPULSE
    } else {
        DVec3::ZERO
    };

    if let Some(steer) = states.mount.steer.take() {
        let velocity = steer.travel(&body, movement, goal_jump, jump_power, friction, velocity);
        // Its look control rests while it is steered: a nod would stay.
        effects.pitch = Some(0.0);
        return Some(Output {
            yaw: steer.yaw,
            head_yaw: steer.yaw,
            velocity: effects.floating(velocity),
            swimming: effects.float.is_some(),
            effects,
        });
    }

    if let Some(soar) = states.mount.soar.take() {
        effects.pitch = Some(soar.pitch);
        let (yaw, head_yaw) = soar::settled(mob, rotation.yaw, soar.yaw, soar.yaw);
        return Some(Output {
            yaw,
            head_yaw,
            velocity: velocity + soar.push,
            swimming: false,
            effects,
        });
    }

    if let Some(drive) = states.mount.drive.take() {
        effects.pitch = Some(drive.pitch);
        return Some(Output {
            yaw: drive.yaw,
            head_yaw: drive.yaw,
            velocity: drive.travel(&body, movement, friction, velocity),
            swimming: in_water && drive.dives(),
            effects,
        });
    }

    if let Some(flight) = vex_flight {
        // Its head turns to what a look goal picked, else with its body.
        let eyes = body.height * VEX_LOOK_HEIGHT_RATIO;
        let mut head_yaw = rotation.head_yaw;
        let pitch = look.tick(feet, eyes, flight.yaw, &mut head_yaw, rotation.pitch);
        effects.pitch = Some(pitch);
        return Some(Output {
            yaw: flight.yaw,
            head_yaw,
            velocity: flight.velocity + lift,
            swimming: false,
            effects,
        });
    }

    if kind.0.native.squid {
        // A squid never paths: it swims in strokes along its course.
        let falls = !states.swimmer.first_tick() && !eased;
        let stroke = states
            .swimmer
            .squid
            .stroke(&body, rotation.yaw, velocity, falls, &mut rng.0);
        effects.pitch = Some(stroke.pitch);
        return Some(Output {
            yaw: stroke.yaw,
            head_yaw: stroke.yaw,
            velocity: stroke.velocity,
            swimming: stroke.in_water,
            effects,
        });
    }

    if let Some(hop) = mob.get::<HopMovementConfig>() {
        // Its control turns, waits and jumps, along a path if a goal follows
        // one. A slime class jumps higher the bigger it is.
        nav.tick(&body, movement, false);
        if let Some(wanted) = movement.wanted {
            states.hop.follow(feet, wanted, movement.speed_multiplier);
        }
        let jump_power = kind.0.native.slime.map_or(jump_power, |slime| {
            let size = mob
                .get::<EntityMetadata>()
                .and_then(|metadata| {
                    super::components::variant::appearance_id(
                        metadata,
                        jolyne::valentine::actor_data_i_ds::VARIANT,
                    )
                })
                .unwrap_or(0);
            (f64::from(jump_power) + slime.jump_per_size * f64::from(size)) as f32
        });
        let hop = states
            .hop
            .control(hop, rotation.yaw, on_ground, body.movement, &mut rng.0);
        movement.wanted = None;
        movement.speed = hop.speed;
        let velocity = travel(
            &body,
            movement,
            goal_jump || hop.jump,
            false,
            jump_power,
            hop.yaw,
            friction,
            velocity,
        );
        return Some(Output {
            yaw: hop.yaw,
            head_yaw: hop.yaw,
            velocity,
            swimming: false,
            effects,
        });
    }

    if let Some(glide) = mob.get::<GlideMovement>() {
        // A glider never paths either (`glide`).
        movement.wanted = None;
        let top = f64::from(body.movement);
        let glide = states
            .glide
            .control(glide, top, feet, rotation.yaw, velocity);
        effects.pitch = Some(glide.pitch);
        return Some(Output {
            yaw: glide.yaw,
            head_yaw: glide.yaw,
            velocity: glide.velocity,
            swimming: false,
            effects,
        });
    }

    if mob.contains::<FloatNavigation>() {
        // A float-navigating mob never paths: its control pushes it at the
        // point its goal wants.
        movement.wanted = None;
        let mut flight = states
            .fly
            .control(f64::from(body.movement), feet, rotation.yaw, velocity);
        // One that aims at a target faces it, not its motion (unmeasured: no
        // capture has a flyer with a look goal).
        if let Some(point) = look.take_point() {
            let to = point - feet;
            if to.x != 0.0 || to.z != 0.0 {
                flight.yaw =
                    control::rotate_towards(rotation.yaw, control::yaw_toward(to), max_turn);
            }
        }
        if let Some(class) = bat
            && roost::settles(world, &class, feet, &mut rng.0)
        {
            effects.resting = Some(true);
            states.fly.reset();
        }
        if rotation.pitch != 0.0 {
            // As its last driver left it.
            effects.pitch = Some(0.0);
        }
        let (yaw, head_yaw) = soar::settled(mob, rotation.yaw, flight.yaw, flight.yaw);
        return Some(Output {
            yaw,
            head_yaw,
            velocity: flight.velocity + lift,
            swimming: false,
            effects,
        });
    }

    let door_hold = nav.current().is_some_and(|(index, path)| {
        break_door::held_by_breakable_door(
            world,
            entity,
            table,
            path,
            index,
            Aabb::from_feet(feet, physics.width, physics.height),
        )
    });
    nav.tick(&body, movement, door_hold);
    movement.swim |= afloat;
    if let Some(&navigation) = mob.get::<AirNavigation>() {
        // A flyer has its own control (`flight`).
        let motion = flight::Motion {
            yaw: rotation.yaw,
            velocity,
            max_turn,
            flying_speed: flight::flying_speed(mob),
            navigation,
            jump: goal_jump,
        };
        let (yaw, velocity) = flight::steer(&body, movement, motion);
        let mut head_yaw = rotation.head_yaw;
        let pitch = look.tick(feet, eyes, yaw, &mut head_yaw, rotation.pitch);
        effects.pitch = Some(pitch);
        let (yaw, head_yaw) = soar::settled(mob, rotation.yaw, yaw, head_yaw);
        return Some(Output {
            yaw,
            head_yaw,
            velocity,
            swimming: false,
            effects,
        });
    }
    if swims {
        // A swimmer has its own control (`swim`), bent to its school.
        let flocking = mob.get::<FlockingConfig>();
        let guardian = kind.0.native.guardian.is_some();
        // Provisional: a dolphin's own leap is not pulled down.
        let leaping = states.dolphin.leaping();
        let phase = tick.wrapping_add(u64::from(entity.index()));
        let sway = mob
            .get::<SwimMovement>()
            .map_or((0.0, 0.0), |movement| movement.sway(phase));
        let motion = swim::Motion {
            yaw: rotation.yaw,
            velocity,
            max_turn,
            gravity: physics.gravity,
            beached: kind.0.native.beached.filter(|_| !leaping),
            first: states.swimmer.first_tick(),
            effects: effect_physics,
            sway,
        };
        let flock = &mut states.swimmer.flock;
        let stroke =
            swim::SwimState::stroke(
                &body,
                movement,
                motion,
                &mut rng.0,
                |way, rng| match flocking {
                    Some(config) => {
                        flock.course(world, nearby, entity, config, &body, way, tick, rng)
                    }
                    None => way,
                },
            );
        effects.pitch = Some(stroke.pitch);
        effects.flopped = stroke.flopped && (guardian || kind.0.native.flops);
        effects.swimming = states
            .swimmer
            .flag_change(stroke.in_water && movement.wanted.is_some());
        if let Some(moving) = effects.swimming.filter(|_| guardian) {
            // Its spikes lie flat while it swims (`combat::beam`).
            effects.flags.push((actor_flags::MOVING, moving));
        }
        let mut head_yaw = rotation.head_yaw;
        let aims = look.takes_aim();
        let pitch = look.tick(feet, eyes, stroke.yaw, &mut head_yaw, rotation.pitch);
        if aims {
            effects.pitch = Some(pitch);
        }
        // A leap out of the water (`dolphin`).
        let velocity = effects.leap.take().unwrap_or(stroke.velocity);
        return Some(Output {
            yaw: stroke.yaw,
            head_yaw,
            velocity,
            swimming: stroke.in_water,
            effects,
        });
    }
    // A wither pushes itself at what it chases before it moves.
    let flier = mob.get::<Wither>();
    let chased = flier
        .and(states.targets.target)
        .and_then(|target| targeting::Candidate::of(world, target))
        .map(|target| target.feet());
    let velocity = flier.map_or(velocity, |wither| {
        wither::fly(velocity, feet, chased, wither.armoured)
    });
    let mut yaw = rotation.yaw;
    let move_jump = movement.tick(&body, &mut yaw, max_turn);
    if mob
        .get::<ActorFlags>()
        .is_some_and(|f| f.get(actor_flags::BODY_ROTATION_BLOCKED).unwrap_or(false))
    {
        yaw = rotation.yaw;
    }
    let (jump, jump_power) = match mob.get::<DynamicJump>() {
        // A skipping mob only moves while it hops (`skip`), but climbs as any.
        Some(skip)
            if mob.contains::<SkipMovement>()
                && body.liquid.is_none()
                && body.climb_speed.is_none() =>
        {
            let hop = states.skip.control(skip, &body, movement);
            (goal_jump || hop.is_some(), hop.unwrap_or(jump_power))
        }
        _ => (goal_jump || move_jump, jump_power),
    };
    let mut head_yaw = rotation.head_yaw;
    let pitch = look.tick(feet, eyes, yaw, &mut head_yaw, rotation.pitch);
    effects.pitch = Some(pitch);
    let swimming = movement.swimming(&body);
    if amphibious {
        let pitch = if swimming { movement.swim_pitch } else { 0.0 };
        effects.pitch = Some(-pitch.clamp(-1.0, 1.0).asin().to_degrees() as f32);
        effects.swimming = states.swimmer.flag_change(swimming);
    }
    let swimming = swimming || afloat;
    let bank = amphibious && climbs_bank(world, &body, movement.wanted, yaw, afloat);
    let velocity = travel(
        &body,
        movement,
        jump || bank,
        bank || control::blocked_ahead(feet, movement.wanted, velocity, yaw, body.width),
        jump_power,
        yaw,
        friction,
        velocity,
    );
    // A leap replaces the velocity the travel step made.
    let mut velocity = effects.leap.take().unwrap_or(velocity);
    // A dolphin on its way to the water walks (`swims` is the swimmer's part).
    if let Some(class) = kind.0.native.beached
        && body.liquid.is_none()
        && !body.on_ground
        && !states.dolphin.leaping()
    {
        if states.swimmer.first_tick() {
            velocity.y = class.up;
        } else if !eased {
            velocity.y -= class.pull;
        }
    }
    if let Some(class) = &kind.0.native.hover {
        let eye = feet.y + body.height * MOB_EYE_HEIGHT_RATIO;
        let above = states
            .targets
            .target
            .and_then(|target| targeting::Candidate::of(world, target))
            .map(|target| target.eye.y - eye);
        velocity.y = states.hover.lift(class, above, velocity.y, &mut rng.0);
    }
    if chased.is_some() && velocity.with_y(0.0).length_squared() > WITHER_TURN_SPEED_SQ {
        yaw = control::yaw_toward(velocity);
    }
    Some(Output {
        yaw,
        head_yaw,
        velocity: effects.floating(velocity),
        swimming: swimming || effects.float.is_some(),
        effects,
    })
}

/// A flying wither faces the way it flies when it is faster than this
/// (squared, blocks a tick; Java Edition's).
const WITHER_TURN_SPEED_SQ: f64 = 0.05;

/// Whether an amphibious mob jumps now to get up a block ahead: out of the
/// water or on land. A wide body (the turtle's) meets the block farther from
/// its waypoint than the move control looks for a jump.
fn climbs_bank(world: &World, body: &Body, wanted: Option<DVec3>, yaw: f32, afloat: bool) -> bool {
    let step = if afloat { 0.0 } else { body.step_height };
    if wanted.is_none_or(|wanted| wanted.y <= body.feet.y + step) {
        return false;
    }
    let ahead = body.feet + control::forward(yaw) * (body.width / 2.0 + 0.2);
    let above = (body.feet + DVec3::Y).floor().as_ivec3();
    let free = if afloat {
        !swim::water_at(world, above)
    } else {
        body.on_ground
    };
    free && path::solid(world, ahead.floor().as_ivec3())
}

/// The mob's movement speed: its movement attribute (`minecraft:movement`
/// with the speed and slowness effects' modifiers, clamped at 0) when it has
/// one, else the authored value.
fn movement_speed(mob: EntityRef<'_>, kind: &MobKind) -> f32 {
    let authored = mob.get::<MovementConfig>().map_or(0.0, |m| m.value);
    let Some(id) = &kind.0.movement_attribute else {
        return authored;
    };
    mob.get::<crate::entity::definition::attributes::ActorAttributes>()
        .and_then(|attributes| attributes.get(id).ok())
        .map_or(authored, |value| value.current)
}

/// The speed a jump climbs at in the block the mob's feet are in, if it
/// climbs that block.
fn climb_speed(world: &World, body: &PhysicsBody, feet: DVec3) -> Option<f64> {
    let traits = &body.blocks;
    if !traits.climbs && !traits.climbs_scaffolding {
        return None;
    }
    let contact = BlockContact::of(world, Aabb::from_feet(feet, 0.0, 0.0));
    if traits.climbs && contact.climbable {
        Some(CLIMB_SPEED)
    } else {
        (traits.climbs_scaffolding && contact.scaffolding).then_some(SCAFFOLDING_CLIMB_SPEED)
    }
}

/// The mob's speed in a liquid: its `minecraft:underwater_movement` or
/// `minecraft:lava_movement` attribute `row`, else the native default.
fn liquid_speed(mob: EntityRef<'_>, row: Option<&(AttributeId, f32)>) -> f32 {
    row.and_then(|(id, _)| {
        mob.get::<crate::entity::definition::attributes::ActorAttributes>()?
            .get(id)
            .ok()
    })
    .map_or(WATER_MOVE_SPEED, |value| value.current)
}

/// A change of a mob's target this tick.
#[derive(Debug, Clone, Copy)]
struct TargetChange {
    mob: Entity,
    /// The new target (`on_target_acquired`), or `None` when the target
    /// was dropped (`on_target_escape`).
    acquired: Option<Entity>,
    /// The target before the change.
    previous: Option<Entity>,
}

fn apply(world: &mut World, entity: Entity, output: Output, deferred: &mut Deferred) {
    let Output {
        yaw,
        head_yaw,
        velocity,
        swimming,
        effects,
    } = output;
    // The target as viewers see it: its actor id in the `TARGET` actor data,
    // 0 once the target is dropped (as BDS replicates it).
    let target_id = effects
        .target
        .map(|target| target.map_or(0, |target| wire_actor_id(world, target)));
    let mut mob = world.entity_mut(entity);
    if let Some(mut rotation) = mob.get_mut::<Rotation>()
        && (rotation.yaw != yaw || rotation.head_yaw != head_yaw)
    {
        rotation.yaw = yaw;
        rotation.head_yaw = head_yaw;
    }
    if let Some(pitch) = effects.pitch
        && let Some(mut rotation) = mob.get_mut::<Rotation>()
        && rotation.pitch != pitch
    {
        rotation.pitch = pitch;
    }
    if let Some(mut current) = mob.get_mut::<Velocity>()
        && current.0 != velocity
    {
        current.0 = velocity;
    }
    if swimming != mob.contains::<Swimming>() {
        if swimming {
            mob.insert(Swimming);
        } else {
            mob.remove::<Swimming>();
        }
    }
    if effects.persistent && !mob.contains::<Persistent>() {
        mob.insert(Persistent);
    }
    let previous = mob.get::<AttackTarget>().map(|target| target.0);
    match effects.target {
        Some(Some(target)) => {
            mob.insert(AttackTarget(target));
            if previous != Some(target) {
                mob.remove::<super::state::MeleeAttackedOnce>();
                deferred.target_changes.push(TargetChange {
                    mob: entity,
                    acquired: Some(target),
                    previous,
                });
            }
        }
        Some(None) => {
            mob.remove::<AttackTarget>();
            if previous.is_some() {
                deferred.target_changes.push(TargetChange {
                    mob: entity,
                    acquired: None,
                    previous,
                });
            }
        }
        None => {}
    }
    if let Some(id) = target_id
        && let Some(mut metadata) = mob.get_mut::<EntityMetadata>()
    {
        metadata.set_long(jolyne::valentine::actor_data_i_ds::TARGET, id);
    }
    if let Some(tempted) = effects.tempted {
        set_flag(&mut mob, actor_flags::TEMPTED, tempted);
    }
    if let Some(charging) = effects.charging {
        set_flag(&mut mob, actor_flags::CHARGING, charging);
    }
    if let Some(standing) = effects.standing {
        set_flag(&mut mob, actor_flags::STANDING, standing);
    }
    if let Some(resting) = effects.resting {
        set_flag(&mut mob, actor_flags::RESTING, resting);
        if !resting {
            roost::takes_off(world, entity);
            mob = world.entity_mut(entity);
        }
    }
    for &(flag, on) in &effects.flags {
        set_flag(&mut mob, flag, on);
    }
    if let Some(swimming) = effects.swimming {
        set_flag(&mut mob, actor_flags::SWIMMING, swimming);
    }
    if let Some(interested) = effects.interested {
        set_flag(&mut mob, actor_flags::INTERESTED, interested);
    }
    if let Some(gait) = effects.gait {
        use super::components::Gait;
        set_flag(&mut mob, actor_flags::SNEAKING, gait == Gait::Sneak);
        set_flag(&mut mob, actor_flags::SPRINTING, gait == Gait::Sprint);
    }
    if let Some(place) = effects.teleport {
        owner::arrive(world, entity, place);
    }
    if let Some(request) = effects.mate
        && let Some(mut messages) = world.get_resource_mut::<Messages<MateRequest>>()
    {
        messages.write(request);
    }
    if effects.eat_started {
        super::interaction::interact::broadcast_actor_event(
            world,
            entity,
            EnumsActorEvent::EatGrass,
            0,
        );
    }
    if effects.eat_finished {
        deferred.eaten.push(entity);
    }
    if let Some(target) = effects.attack {
        deferred.attacks.push((entity, target));
    }
    if let Some(facing) = effects.ranged_facing {
        set_flag(
            &mut world.entity_mut(entity),
            actor_flags::FACING_TARGET_TO_RANGE_ATTACK,
            facing,
        );
    }
    if let Some(charged) = effects.charged {
        set_flag(&mut world.entity_mut(entity), actor_flags::CHARGED, charged);
        let sound = world
            .get::<MobKind>(entity)
            .and_then(|kind| kind.0.native.sounds.charge);
        if charged
            && let Some(sound) = sound
            && let Some(head) = super::life::anger::head(world, entity)
        {
            super::net::sound::queue_synced_sound(world, Some(entity), head, sound, -1);
        }
    }
    if let Some(target) = effects.shoot {
        deferred.shots.push((entity, target));
    }
    let skulls = effects.skulls.into_iter().map(|skull| (entity, skull));
    deferred.skulls.extend(skulls);
    deferred
        .aimed
        .extend(effects.aimed.map(|shot| (entity, shot)));
    if let Some(heads) = effects.heads {
        use jolyne::valentine::actor_data_i_ds as ids;
        let shown = heads.map(|head| head.map_or(-1, |target| wire_actor_id(world, target)));
        if let Some(mut metadata) = world.get_mut::<EntityMetadata>(entity) {
            for (id, target) in [ids::TARGET_A, ids::TARGET_B, ids::TARGET_C]
                .into_iter()
                .zip(shown)
            {
                metadata.set_long(id, target);
            }
        }
    }
    if !effects.gear.is_empty() {
        deferred.gear.push((entity, effects.gear));
    }
    if let Some(work) = effects.silverfish {
        deferred.silverfish.push((entity, work));
    }
    if let Some(work) = effects.carry {
        deferred.carry.push((entity, work));
    }
    if let Some(work) = effects.ram {
        deferred.rams.push((entity, work));
    }
    if let Some(crop) = effects.bite {
        deferred.bites.push((entity, crop));
    }
    deferred
        .events
        .extend(effects.events.into_iter().map(|event| (entity, event)));
    if !effects.sounds.is_empty()
        && let Some(centre) = super::net::sound::body_centre(world, entity)
    {
        for sound in &effects.sounds {
            super::net::sound::play_level_sound(world, Some(entity), centre, sound, -1);
        }
    }
    if let Some(mount) = effects.mount {
        deferred.mounts.push((entity, mount));
    }
    deferred.decided.extend(effects.decided.then_some(entity));
    deferred.leapt.extend(effects.leapt.then_some(entity));
    if effects.flopped
        && let Some(feet) = world.get::<Position>(entity).map(|p| p.0)
    {
        // At its feet (BDS 1.26.51, the buckets-eggs capture).
        super::net::sound::play_level_sound(world, Some(entity), feet, "flop", -1);
    }
    deferred
        .caravans
        .extend(effects.caravan.map(|work| (entity, work)));
    deferred
        .potions
        .extend(effects.potion.map(|work| (entity, work)));
    deferred
        .alarms
        .extend(effects.alarm.map(|alarm| (entity, alarm)));
    deferred.roars.extend(effects.roars.then_some(entity));
    deferred
        .fireworks
        .extend(effects.firework.then_some(entity));
    deferred
        .interests
        .extend(effects.interest.map(|work| (entity, work)));
    deferred
        .crossbows
        .extend(effects.crossbow.map(|work| (entity, work)));
    deferred
        .spears
        .extend(effects.spear.map(|work| (entity, work)));
    deferred
        .spells
        .extend(effects.spells.into_iter().map(|work| (entity, work)));
    deferred.eggs.extend(effects.egg.map(|work| (entity, work)));
    deferred
        .meals
        .extend(effects.meal.map(|work| (entity, work)));
    deferred
        .healing
        .extend(effects.play_dead.map(|ticks| (entity, ticks)));
    if let Some(size) = effects.group_size
        && world.get::<GroupSize>(entity) != Some(&size)
    {
        world.entity_mut(entity).insert(size);
    }
    if let Some(work) = effects.hand {
        deferred.hands.push((entity, work));
    }
    if let Some(work) = effects.bed {
        deferred.beds.push((entity, work));
    }
    if effects.worked {
        let now = world.resource::<TickCounter>().current;
        let worked = super::village::census::LastWorked(now);
        world.entity_mut(entity).insert(worked);
    }
    deferred
        .loves
        .extend(effects.love.map(|work| (entity, work)));
    deferred.gifts.extend(effects.gift.map(|to| (entity, to)));
    deferred
        .shares
        .extend(effects.share.map(|work| (entity, work)));
    deferred
        .farms
        .extend(effects.farm.map(|work| (entity, work)));
    if let Some(hive) = effects.hive {
        deferred.hives.push((entity, hive));
    }
    if let Some(throw) = effects.throw {
        deferred.throws.push((entity, throw));
    }
    deferred
        .wardens
        .extend(effects.warden.into_iter().map(|work| (entity, work)));
    deferred
        .beams
        .extend(effects.beam.into_iter().map(|work| (entity, work)));
    deferred
        .charges
        .extend(effects.charged_into.map(|target| (entity, target)));
    deferred
        .land
        .extend(effects.land.into_iter().map(|work| (entity, work)));
    deferred
        .transport
        .extend(effects.transport.into_iter().map(|work| (entity, work)));
    if let Some(owner) = effects.lies_by {
        let mut pet = world.entity_mut(entity);
        match owner {
            Some(owner) => pet.insert(pet_night::LiesByOwner(owner)),
            None => pet.remove::<pet_night::LiesByOwner>(),
        };
    }
    if let Some(offers) = effects.offers {
        flower::show(world, entity, offers.is_some());
        let mut mob = world.entity_mut(entity);
        match offers {
            Some(other) => mob.insert(flower::Offers(other)),
            None => mob.remove::<flower::Offers>(),
        };
    }
    if effects.swell_hiss
        && let Some(head) = super::life::anger::head(world, entity)
    {
        // Sent with the next tick's sounds: two ticks after the creeper lit,
        // as BDS 1.26.51 sends `fuse`.
        super::net::sound::queue_synced_sound(world, Some(entity), head, "fuse", -1);
    }
}

/// Make `mob` target `target` from outside its target goals (anger spreading
/// to its kin, `mob::life::anger`): the target is set as if a target goal
/// chose it, viewers see it in the `TARGET` actor data, and the mob's
/// `on_target_acquired` fires. Returns whether the target changed: nothing
/// happens when it already targets `target` or has no brain (dying).
pub(crate) fn provoke(world: &mut World, mob: Entity, target: Entity) -> bool {
    let previous = world.get::<AttackTarget>(mob).map(|t| t.0);
    if previous == Some(target) || world.get::<Dead>(mob).is_some() {
        return false;
    }
    let Some(mut brain) = world.get_mut::<MobBrain>(mob) else {
        return false;
    };
    brain.states.targets.provoke(target);
    let id = wire_actor_id(world, target);
    let mut entity = world.entity_mut(mob);
    entity.insert(AttackTarget(target));
    entity.remove::<super::state::MeleeAttackedOnce>();
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(jolyne::valentine::actor_data_i_ds::TARGET, id);
    }
    fire_target_trigger(
        world,
        TargetChange {
            mob,
            acquired: Some(target),
            previous,
        },
    );
    true
}

/// Drop `mob`'s target whichever goal holds it (the native target clear an
/// angry mob makes when it calms); its `on_target_escape` fires. A running
/// target goal then stops, its target gone.
pub(crate) fn drop_target(world: &mut World, mob: Entity) {
    let previous = world.get::<AttackTarget>(mob).map(|t| t.0);
    if let Some(mut brain) = world.get_mut::<MobBrain>(mob) {
        brain.states.targets.clear();
    }
    let Some(previous) = previous else {
        return;
    };
    let mut entity = world.entity_mut(mob);
    entity.remove::<AttackTarget>();
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(jolyne::valentine::actor_data_i_ds::TARGET, 0);
    }
    fire_target_trigger(
        world,
        TargetChange {
            mob,
            acquired: None,
            previous: Some(previous),
        },
    );
}

/// Fire the mob's `on_target_acquired` (a new target) or `on_target_escape`
/// (the target dropped) event when its filter passes with the target as
/// `other`. Dying mobs fire neither.
fn fire_target_trigger(world: &mut World, change: TargetChange) {
    use super::components::{OnTargetAcquired, OnTargetEscape};
    if world.get::<Dead>(change.mob).is_some() {
        return;
    }
    if change.acquired.is_some() {
        warn_of_target(world, change.mob);
    }
    let (trigger, other) = match change.acquired {
        Some(target) => (
            world
                .get::<OnTargetAcquired>(change.mob)
                .map(|t| t.0.clone()),
            Some(target),
        ),
        None => (
            world.get::<OnTargetEscape>(change.mob).map(|t| t.0.clone()),
            change.previous,
        ),
    };
    let Some(trigger) = trigger else {
        return;
    };
    let Some(event) = trigger.event else {
        return;
    };
    if let Some(filter) = &trigger.filter
        && !filter.evaluate(&super::events::MobFacts {
            world,
            entity: change.mob,
            other,
        })
    {
        return;
    }
    let Some(handle) = world
        .get::<super::MobKind>(change.mob)
        .and_then(|kind| kind.0.events.event(&event.0))
    else {
        tracing::warn!(event = %event.0, "target trigger names an event the mob does not define");
        return;
    };
    if let Err(error) = super::events::fire_event(world, change.mob, &handle, other) {
        tracing::warn!(event = %event.0, %error, "target trigger event failed");
    }
}

/// Every mob that takes a new target plays `mob.warning` (`mob.warning.baby`
/// for a baby) at its head, reaching viewers on the next tick (measured: one
/// batch after the `TARGET` actor data, for each of the zombie pigmen, the
/// wither skeleton and the zoglin of the BDS 1.26.51 anger captures).
fn warn_of_target(world: &mut World, mob: Entity) {
    let Some(head) = super::life::anger::head(world, mob) else {
        return;
    };
    let baby = world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false));
    let sound = if baby {
        "mob.warning.baby"
    } else {
        "mob.warning"
    };
    super::net::sound::queue_synced_sound(world, Some(mob), head, sound, -1);
}

/// The actor ID viewers know `actor` by: a mob's runtime ID, a player's
/// runtime entity ID (unastar sends the same number as the unique ID).
/// The centre of a living target's box; `None` for a dead or missing
/// actor.
pub(crate) fn target_centre(world: &World, actor: Entity) -> Option<DVec3> {
    targeting::Candidate::of(world, actor)
        .map(|candidate| (candidate.aabb.min + candidate.aabb.max) / 2.0)
}

/// The feet of a living target's box; `None` for a dead or missing actor.
pub(crate) fn target_feet(world: &World, actor: Entity) -> Option<DVec3> {
    targeting::Candidate::of(world, actor).map(|candidate| candidate.aabb.feet())
}

pub(crate) fn wire_actor_id(world: &World, actor: Entity) -> i64 {
    world
        .get::<crate::entity::components::RuntimeId>(actor)
        .map(|id| id.0)
        .or_else(|| {
            world
                .get::<crate::entity::components::RuntimeEntityId>(actor)
                .map(|id| id.0)
        })
        .unwrap_or(0)
}

/// Set one actor flag and mirror the flag words into the metadata the
/// viewers receive.
pub(crate) fn set_flag(mob: &mut EntityWorldMut<'_>, flag: u32, on: bool) {
    let Some(mut flags) = mob.get_mut::<ActorFlags>() else {
        return;
    };
    if flags.get(flag).expect("catalogue flag index") == on {
        return;
    }
    flags.update(flag, on).expect("catalogue flag index");
    let words = *flags.snapshot().words();
    if let Some(mut metadata) = mob.get_mut::<EntityMetadata>() {
        metadata.set_flags(&words);
    }
}

/// A pushing actor this tick ([`push_mobs`]).
#[derive(Debug, Clone, Copy)]
pub struct Pusher {
    /// The mob, or `None` for a player.
    entity: Option<Entity>,
    aabb: Aabb,
    centre: DVec3,
    /// Whether pushes move this actor (`pushable_by_entity`; players are
    /// pushable, but their own client moves them).
    pushable: bool,
    /// Players kick it instead (`ball`).
    ball: bool,
    /// No ball pushes it now ([`SteadyUnderway`]).
    steady: bool,
}

/// System: actors near each other push each other apart, as BDS does once
/// per tick for every mob and player.
///
/// Each actor looks for every other actor whose box touches its own box
/// grown by [`ENTITY_PUSH_REACH`] horizontally. It pushes each pushable one
/// away from itself and, when both are pushable, is pushed back by the same
/// amount, so a pair of pushable mobs each receive two pushes per tick. A
/// push follows the vector between the two positions, scaled by
/// `1 / sqrt(max(|dx|, |dz|))` (capped at 1) and by
/// [`ENTITY_PUSH_STRENGTH`]; positions closer than
/// [`ENTITY_PUSH_MIN_DISTANCE`] on both axes do not push. Only mob
/// velocities change: players are moved by their own client. Riders take no
/// part: their own mount would push them, and they it. Vehicles push by
/// their own presets (`entity::vehicle::push`), and an armor stand pushes
/// nobody (provisional), nor does a cushion.
#[allow(clippy::type_complexity)]
pub fn push_mobs(
    mut mobs: Query<
        (
            Entity,
            &Position,
            &PhysicsBody,
            Option<&Pushable>,
            Has<BallPresets>,
            (Has<SteadyUnderway>, Has<Driven>),
            &mut Velocity,
        ),
        (
            With<MobKind>,
            Without<Dead>,
            Without<Riding>,
            Without<Vehicle>,
            Without<ArmorStand>,
            Without<Cushion>,
        ),
    >,
    players: Query<&Position, (With<Player>, Without<Riding>)>,
    mut pushers: Local<Vec<Pusher>>,
    mut grid: Local<PushGrid>,
    mut impulses: Local<Vec<DVec3>>,
) {
    pushers.clear();
    for (entity, position, body, pushable, ball, (steady, driven), _) in &mobs {
        pushers.push(Pusher {
            entity: Some(entity),
            aabb: Aabb::from_feet(position.0, body.width, body.height),
            centre: position.0,
            pushable: pushable.is_some_and(|p| p.by_entity),
            ball,
            steady: steady && driven,
        });
    }
    for position in &players {
        let feet = position.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
        pushers.push(Pusher {
            entity: None,
            aabb: Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT),
            centre: feet,
            pushable: true,
            ball: false,
            steady: false,
        });
    }
    if pushers.len() < 2 || !pushers.iter().any(|p| p.pushable && p.entity.is_some()) {
        return;
    }
    push_apart(&pushers, &mut grid, &mut impulses);
    for &i in &grid.order {
        let pusher = &pushers[i];
        let impulse = impulses[i];
        if let Some(entity) = pusher.entity
            && pusher.pushable
            && impulse != DVec3::ZERO
            && let Ok((.., mut velocity)) = mobs.get_mut(entity)
        {
            velocity.0 += impulse;
        }
    }
}

#[cfg(test)]
thread_local! {
    static PUSH_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A recipient belongs to the four-block cell of its minimum corner.
#[derive(Default)]
pub struct PushGrid {
    order: Vec<usize>,
    heads: FxHashMap<IVec3, usize>,
    columns: FxHashMap<(IVec3, u64, u64), usize>,
    groups: Vec<PushGroup>,
    links: Vec<Option<usize>>,
    span: IVec3,
    near: Vec<usize>,
}

/// Recipients sharing X and Z in one cell can have different sizes and heights.
struct PushGroup {
    bounds: Aabb,
    head: usize,
    next: Option<usize>,
}

/// Use the same equality for signed zero as the push distance check.
fn column_key(v: f64) -> u64 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

/// Actors at the same horizontal position never push each other.
fn same_column(a: DVec3, b: DVec3) -> bool {
    a.x == b.x && a.z == b.z
}

/// Round down on both sides of zero.
fn push_cell(point: DVec3) -> IVec3 {
    point.floor().as_ivec3() >> 2
}

impl PushGrid {
    /// Preserve the stable X order for both halves of every directed push.
    fn rebuild(&mut self, pushers: &[Pusher]) {
        self.order.clear();
        self.order.extend(0..pushers.len());
        self.order.sort_unstable_by(|&a, &b| {
            pushers[a]
                .aabb
                .min
                .x
                .total_cmp(&pushers[b].aabb.min.x)
                .then(a.cmp(&b))
        });
        self.heads.clear();
        self.columns.clear();
        self.groups.clear();
        self.links.resize(pushers.len(), None);
        self.span = IVec3::ZERO;
        for (rank, &i) in self.order.iter().enumerate() {
            let pusher = &pushers[i];
            // Fixed actors still push, but never receive a push.
            if !pusher.pushable {
                continue;
            }
            let cell = push_cell(pusher.aabb.min);
            self.span = self.span.max(push_cell(pusher.aabb.max) - cell);
            let key = (
                cell,
                column_key(pusher.centre.x),
                column_key(pusher.centre.z),
            );
            let id = *self.columns.entry(key).or_insert(self.groups.len());
            if let Some(group) = self.groups.get_mut(id) {
                group.bounds.min = group.bounds.min.min(pusher.aabb.min);
                group.bounds.max = group.bounds.max.max(pusher.aabb.max);
                self.links[rank] = Some(group.head);
                group.head = rank;
            } else {
                self.groups.push(PushGroup {
                    bounds: pusher.aabb,
                    head: rank,
                    next: None,
                });
                self.links[rank] = None;
            }
        }
        // First encounter is the group's least X. Prepend in reverse to keep that order.
        for (id, group) in self.groups.iter_mut().enumerate().rev() {
            group.next = self.heads.insert(push_cell(group.bounds.min), id);
        }
    }

    /// Include cells before the search box that a wider or taller recipient can span.
    fn gather(&mut self, area: Aabb, centre: DVec3, pushers: &[Pusher]) {
        self.near.clear();
        let low = push_cell(area.min) - self.span;
        let high = push_cell(area.max);
        let mut visit = |head: usize| {
            let mut current = Some(head);
            while let Some(id) = current {
                #[cfg(test)]
                PUSH_VISITS.set(PUSH_VISITS.get() + 1);
                let group = &self.groups[id];
                if group.bounds.min.x >= area.max.x {
                    break;
                }
                current = group.next;
                let mut rank = group.head;
                if same_column(centre, pushers[self.order[rank]].centre)
                    || !area.intersects(&group.bounds)
                {
                    continue;
                }
                if self.links[rank].is_none() {
                    self.near.push(rank);
                    continue;
                }
                loop {
                    if area.intersects(&pushers[self.order[rank]].aabb) {
                        self.near.push(rank);
                    }
                    let Some(next) = self.links[rank] else { break };
                    rank = next;
                    #[cfg(test)]
                    PUSH_VISITS.set(PUSH_VISITS.get() + 1);
                }
            }
        };
        let size = (high - low + IVec3::ONE).as_i64vec3();
        if size.x.saturating_mul(size.y).saturating_mul(size.z) > self.heads.len() as i64 {
            for (&cell, &head) in &self.heads {
                if cell.cmpge(low).all() && cell.cmple(high).all() {
                    visit(head);
                }
            }
        } else {
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    for z in low.z..=high.z {
                        if let Some(&head) = self.heads.get(&IVec3::new(x, y, z)) {
                            visit(head);
                        }
                    }
                }
            }
        }
        self.near.sort_unstable();
    }
}

/// Accumulate in the original pair order even when neighbours span several cells.
fn push_apart(pushers: &[Pusher], grid: &mut PushGrid, impulses: &mut Vec<DVec3>) {
    impulses.clear();
    impulses.resize(pushers.len(), DVec3::ZERO);
    grid.rebuild(pushers);
    let reach = DVec3::new(ENTITY_PUSH_REACH, 0.0, ENTITY_PUSH_REACH);
    for rank in 0..grid.order.len() {
        let i = grid.order[rank];
        let pusher = &pushers[i];
        let area = pusher.aabb.inflate(reach);
        grid.gather(area, pusher.centre, pushers);
        for &other_rank in &grid.near {
            let j = grid.order[other_rank];
            let other = &pushers[j];
            if pusher.ball && other.entity.is_none() || other.ball && pusher.entity.is_none() {
                continue;
            }
            let Some(push) = push_impulse(other.centre, pusher.centre) else {
                continue;
            };
            if !(other.steady && pusher.ball) {
                impulses[j] += push;
            }
            if pusher.pushable && !(pusher.steady && other.ball) {
                impulses[i] -= push;
            }
        }
    }
}

/// The push an actor at `pushed` receives from a pusher at `pusher`, if
/// they are far enough apart to push.
fn push_impulse(pushed: DVec3, pusher: DVec3) -> Option<DVec3> {
    let dx = pusher.x - pushed.x;
    let dz = pusher.z - pushed.z;
    let dominant = dx.abs().max(dz.abs());
    if dominant < ENTITY_PUSH_MIN_DISTANCE {
        return None;
    }
    let root = dominant.sqrt();
    let scale = (1.0 / root).min(1.0) / root * ENTITY_PUSH_STRENGTH;
    Some(DVec3::new(-dx * scale, 0.0, -dz * scale))
}
