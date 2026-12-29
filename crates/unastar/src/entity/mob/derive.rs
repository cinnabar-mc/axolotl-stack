//! Derived mob state: the physics body, actor flags, metadata and
//! attributes that follow from the current composition, health and air.
//! [`derive_mob_state`] re-derives them each tick for mobs whose inputs
//! changed; [`derive_entity`] derives one mob at once (spawn and restore).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;

use super::MobKind;
use super::archetype::MobArchetype;
use super::components::{
    AirNavigation, AutoStepConfig, BlockClimber, FloatNavigation, GlideMovement, JumpToBlockGoal,
    LavaMovementConfig, RiseToLiquidLevelGoal, SlowdownImmunity, StandsOnPowderSnow,
    WalkNavigationConfig,
};
use super::environment::exposure::{Freezing, walks_on_powder_snow};
use super::gear::MobEquipment;
use crate::entity::components::{AirSupply, BlockTraits, Health, MotionModifiers, PhysicsBody};
use crate::entity::definition::DefinitionState;
use crate::entity::definition::attributes::{ActorAttributes, AttributeValue};
use crate::entity::definition::components::{
    LARGEST_BODY, MovementConfig, PhysicsConfig, RawCollisionBox, ScaleConfig,
    UnderwaterMovementConfig, WaterMovementConfig,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects::EffectModifiers;
use crate::entity::mob::constants::{
    HORSE_DRIVEN_STEP, LIVING_FRICTION_FACTOR, WITHER_EXTRA_HEIGHT,
};
use crate::entity::mob::mounts::steer::Driven;
use crate::entity::mob::village::bed::Asleep;

/// The box in a shulker's actor data.
const SHELL_DATA_BOX: (f32, f32) = (0.6, 1.8);

/// Inputs of the derived state, gathered from the current composition.
#[allow(clippy::type_complexity)]
type DeriveInputs<'a> = (
    &'a MobKind,
    Option<&'a RawCollisionBox>,
    Option<&'a ScaleConfig>,
    Option<&'a PhysicsConfig>,
    Option<&'a WalkNavigationConfig>,
    Option<&'a AutoStepConfig>,
    Option<&'a FloatNavigation>,
    Option<&'a Health>,
    Option<&'a MovementConfig>,
    Option<&'a UnderwaterMovementConfig>,
    Option<&'a WaterMovementConfig>,
    Option<&'a AirSupply>,
    Option<&'a EffectModifiers>,
    BlockInputs<'a>,
);

/// What decides how the mob meets blocks and the air and keeps its speed, its
/// cold, and who drives it.
type BlockInputs<'a> = (
    Option<&'a BlockClimber>,
    Option<&'a StandsOnPowderSnow>,
    Option<&'a SlowdownImmunity>,
    Option<&'a MobEquipment>,
    Option<&'a Freezing>,
    Option<&'a MotionModifiers>,
    Option<&'a AirNavigation>,
    Option<&'a GlideMovement>,
    Option<&'a RiseToLiquidLevelGoal>,
    Option<&'a LavaMovementConfig>,
    Option<&'a Driven>,
    Option<&'a Asleep>,
    Option<&'a JumpToBlockGoal>,
);

/// Derived state of one mob from its composition.
struct Derived {
    body: PhysicsBody,
    scale: f32,
    /// The authored collision box, before `scale`: actor data carries it
    /// unscaled next to the scale (the native baby zombie summon reports
    /// 0.98 × 1.96 with scale 0.5), while the physics box is scaled.
    box_size: (f32, f32),
    gravity: bool,
    collision: bool,
    can_walk: bool,
    can_swim: bool,
    health: Option<(f32, f32)>,
    movement: Option<f32>,
    /// The authored underwater speed; `None` keeps the native one.
    underwater: Option<f32>,
    /// The authored speed in lava, likewise.
    lava: Option<f32>,
    air: Option<(i16, i16)>,
    /// What the active effects do to the movement and health attributes.
    modifiers: EffectModifiers,
}

fn derive(
    (
        kind,
        collision,
        scale,
        physics,
        walk,
        step,
        floats,
        health,
        movement,
        underwater,
        water,
        air,
        modifiers,
        (
            climber,
            light,
            immunity,
            gear,
            cold,
            motion,
            flies,
            glides,
            rises,
            lava,
            driven,
            asleep,
            leaps,
        ),
    ): DeriveInputs<'_>,
    flags: &ActorFlags,
) -> Derived {
    let scale = scale.map_or(1.0, |s| s.value);
    // Published rule: negative collision dimensions count as zero.
    let (width, height) = collision.map_or((0.0, 0.0), |b| (b.width.max(0.0), b.height.max(0.0)));
    let (width, mut height) = asleep.map_or((width, height), |asleep| asleep.size);
    if kind.0.native.wither {
        height += WITHER_EXTRA_HEIGHT;
    }
    let (gravity, has_collision) =
        physics.map_or((false, false), |p| (p.has_gravity, p.has_collision));
    // Its long jump draws it together. Clients keep the box they have (what
    // BDS tells them is not measured).
    let drawn = leaps
        .filter(|_| flags.get(actor_flags::JUMP_GOAL_JUMP) == Ok(true))
        .map_or(1.0, |leaps| leaps.flying_size);
    // Whatever box and scale came together at run time.
    let sized = |side: f32| (f64::from(side * scale) * drawn).clamp(0.0, f64::from(LARGEST_BODY));
    let (body_width, body_height) = (sized(width), sized(height));
    let mut body = PhysicsBody::living(body_width, body_height);
    body.wing_flap_drag = kind.0.native.wing_flap_drag;
    body.wall_climber = walk.is_some_and(|w| w.climbs_walls);
    if let Some(step) = step {
        body.step_height = f64::from(if driven.is_some() {
            step.controlled
        } else {
            step.base
        });
    } else if driven.is_some() && kind.0.native.rears {
        body.step_height = HORSE_DRIVEN_STEP;
    }
    body.water_drag = water.map(|w| f64::from(w.drag_factor));
    if !gravity {
        body.gravity = 0.0;
        if kind.0.native.flops {
            // A fish out of the water has no drag up and down either.
            body.vertical_drag = 1.0;
        }
    }
    body.motion = motion.copied().unwrap_or(MotionModifiers::NONE);
    if flags.get(actor_flags::USES_UNIFORM_AIR_DRAG) == Ok(true) {
        body.vertical_drag = LIVING_FRICTION_FACTOR;
    }
    body.blocks = BlockTraits {
        climbs: flags.get(actor_flags::CANCLIMB) == Ok(true),
        climbs_scaffolding: climber.is_some(),
        stands_on_powder_snow: light.is_some() || walks_on_powder_snow(gear),
        slowdown_immunity: immunity.map_or_else(Default::default, |immunity| immunity.0),
        lava_depth: rises
            .filter(|_| walk.is_some_and(|w| w.can_walk_in_lava))
            .map(|goal| goal.depth.max(crate::entity::mob::constants::AFLOAT_DEPTH)),
        sinks: kind.0.native.vex.is_some(),
    };
    if body.blocks.lava_depth.is_some() {
        body.step_height = body
            .step_height
            .max(crate::entity::mob::constants::AFLOAT_STEP);
    }
    // The `HAS_COLLISION` flag and the body agree: no collision lets the
    // body through blocks.
    body.collides = has_collision;
    if floats.is_some() || kind.0.native.vex.is_some() || flies.is_some() || glides.is_some() {
        // A float-navigating flyer has no gravity whatever its physics
        // says, and air drags it alike on every axis (BDS 1.26.51: a
        // ghast's motion kept 0.91 a tick on x, y and z, and so did a
        // bat's on x and z, its native vertical factor aside). The vex
        // class flies the same way with its walk navigation (`sweep.py
        // vex`: 0.91 a tick on every axis). Flyers with a path and gliders
        // do too; provisional, none of BDS's is measured moving.
        body.gravity = 0.0;
        body.vertical_drag = LIVING_FRICTION_FACTOR * kind.0.native.flight_vertical_factor;
    }
    if let Some(class) = kind.0.vehicle {
        body = class.body(body_width, body_height);
    }
    if kind.0.native.floats {
        body.gravity = 0.0;
    }
    let mut box_size = (width, height);
    if kind.0.native.shell {
        // It fills its block, though its actor data has every actor's default
        // box (its BDS 1.26.51 summon; its definition has none).
        (body.width, body.height) = (1.0, 1.0);
        box_size = SHELL_DATA_BOX;
    }
    Derived {
        body,
        scale,
        box_size,
        gravity,
        collision: has_collision,
        can_walk: walk.is_some_and(|w| w.can_walk) || floats.is_some_and(|f| f.can_walk),
        // Every one of the 110 retained BDS 1.26.51 summons has the flag
        // exactly when its navigation can swim.
        can_swim: walk.is_some_and(|w| w.can_swim),
        health: health.map(|h| (h.current, h.max)),
        movement: movement.map(|m| m.value),
        underwater: underwater.map(|u| u.value),
        lava: lava.map(|l| l.value),
        air: air.map(|a| (a.current_ticks as i16, a.max_ticks as i16)),
        modifiers: modifiers
            .cloned()
            .unwrap_or_default()
            .with_cold(cold.copied()),
    }
}

/// Write derived state into the wire/physics components.
fn store(
    archetype: &MobArchetype,
    derived: &Derived,
    body: &mut PhysicsBody,
    flags: &mut ActorFlags,
    metadata: &mut EntityMetadata,
    attributes: &mut ActorAttributes,
) {
    use jolyne::valentine::actor_data_i_ds as ids;
    if *body != derived.body {
        *body = derived.body;
    }
    for (flag, on) in [
        (actor_flags::HAS_GRAVITY, derived.gravity),
        (actor_flags::HAS_COLLISION, derived.collision),
        (actor_flags::CANWALK, derived.can_walk),
        (actor_flags::CANSWIM, derived.can_swim),
    ] {
        flags.update(flag, on).expect("catalogue flag index");
    }
    let words = flags.snapshot();
    metadata.set_flags(words.words());
    metadata.set_float(ids::RESERVED_038, derived.scale);
    metadata.set_float(ids::RESERVED_053, derived.box_size.0);
    metadata.set_float(ids::RESERVED_054, derived.box_size.1);
    metadata.set_float(
        ids::FALL_DAMAGE_MULTIPLIER,
        archetype.native.fall_damage_multiplier,
    );
    if let Some((current, max)) = derived.air {
        metadata.set_short(ids::AIR_SUPPLY, current);
        metadata.set_short(ids::AIR_SUPPLY_MAX, max);
    }
    if let (Some(id), Some((current, max))) = (&archetype.health_attribute, derived.health) {
        let mut value = attributes.get(id).expect("archetype attribute layout");
        value.current = current;
        value.max = max;
        attributes
            .update(id, value)
            .expect("archetype attribute layout");
        attributes
            .set_modifiers(id, &derived.modifiers.health_modifiers())
            .expect("archetype attribute layout");
    }
    let motion = derived.body.motion;
    let motion = [motion.friction, motion.bounciness, motion.air_drag];
    for (id, current) in archetype.motion_attributes.iter().zip(motion) {
        let Some(id) = id else {
            continue;
        };
        let value = attributes.get(id).expect("archetype attribute layout");
        attributes
            .update(
                id,
                AttributeValue {
                    current: current as f32,
                    ..value
                },
            )
            .expect("archetype attribute layout");
    }
    for (row, authored) in [
        (&archetype.underwater_attribute, derived.underwater),
        (&archetype.lava_attribute, derived.lava),
    ] {
        let Some((id, native)) = row else {
            continue;
        };
        let value = attributes.get(id).expect("archetype attribute layout");
        attributes
            .update(
                id,
                AttributeValue {
                    current: authored.unwrap_or(*native),
                    ..value
                },
            )
            .expect("archetype attribute layout");
    }
    if let (Some(id), Some(speed)) = (&archetype.movement_attribute, derived.movement) {
        let value = attributes.get(id).expect("archetype attribute layout");
        attributes
            .update(
                id,
                AttributeValue {
                    current: derived.modifiers.movement(speed),
                    ..value
                },
            )
            .expect("archetype attribute layout");
        attributes
            .set_modifiers(id, &derived.modifiers.movement)
            .expect("archetype attribute layout");
    }
}

/// Derived-state outputs written by [`store`].
type DeriveOutputs<'a> = (
    &'a mut PhysicsBody,
    &'a mut ActorFlags,
    &'a mut EntityMetadata,
    &'a mut ActorAttributes,
);

/// Changes that require re-deriving a mob's state. Flags count too: a
/// system may set one (`ONFIRE`) and leave the actor data to this step.
type DeriveTrigger = Or<(
    Changed<DefinitionState>,
    Changed<Health>,
    Changed<AirSupply>,
    Changed<ActorFlags>,
    Changed<MobEquipment>,
    Changed<Driven>,
)>;

/// System: re-derive body, flags, metadata and attributes of mobs whose
/// composition, health, air, flags or equipment changed. Runs right after
/// the definition apply barrier, before physics.
pub fn derive_mob_state(mut mobs: Query<(DeriveInputs<'_>, DeriveOutputs<'_>), DeriveTrigger>) {
    for (inputs, (mut body, mut flags, mut metadata, mut attributes)) in &mut mobs {
        let archetype = Arc::clone(&inputs.0.0);
        let derived = derive(inputs, &flags);
        store(
            &archetype,
            &derived,
            &mut body,
            &mut flags,
            &mut metadata,
            &mut attributes,
        );
    }
}

/// System: a mob's health attribute follows its health in the tick it
/// changed, just before the viewers are told (BDS 1.26.51 sends a hurt or
/// healed mob's health with the hurt animation, in the same tick), rather
/// than at the next tick's [`derive_mob_state`].
pub fn sync_mob_health(
    mut mobs: Query<(&MobKind, &Health, &mut ActorAttributes), Changed<Health>>,
) {
    for (kind, health, mut attributes) in &mut mobs {
        let Some(id) = &kind.0.health_attribute else {
            continue;
        };
        let mut value = attributes.get(id).expect("archetype attribute layout");
        value.current = health.current;
        value.max = health.max;
        attributes
            .update(id, value)
            .expect("archetype attribute layout");
    }
}

/// Derive one mob immediately (spawn and restore paths).
pub(crate) fn derive_entity(world: &mut World, entity: Entity) {
    if world
        .get::<crate::entity::components::Projectile>(entity)
        .is_some()
    {
        crate::entity::projectile::derive_projectile(world, entity);
        return;
    }
    let mut query = world.query::<(DeriveInputs<'_>, DeriveOutputs<'_>)>();
    if let Ok((inputs, (mut body, mut flags, mut metadata, mut attributes))) =
        query.get_mut(world, entity)
    {
        let archetype = Arc::clone(&inputs.0.0);
        let derived = derive(inputs, &flags);
        store(
            &archetype,
            &derived,
            &mut body,
            &mut flags,
            &mut metadata,
            &mut attributes,
        );
    }
}
