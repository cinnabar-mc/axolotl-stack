//! Startup factories for the literal core state authored by cow/chicken packs.
//!
//! These components are inputs to generic derivation, not native physics or
//! attribute defaults. In particular, collision dimensions remain raw and
//! unscaled; no gravity, drag, step height, or attribute bounds are chosen here.
//! Bodies arrive as the generated typed structs (unknown fields already
//! rejected). A `{range_min, range_max}` health or movement is drawn when the
//! component is applied, and [`StatRanges`] remembers the range; a range with
//! an authored bound is rejected.

use bevy_ecs::prelude::*;
use rand::Rng;
use rand::rngs::StdRng;
use unastar_data::actor_components::body::{self, ValueOrRange};

use super::{ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::EntityRandom;
use crate::entity::components::Health;

/// Why a core component body cannot be compiled.
#[derive(Debug, thiserror::Error)]
pub enum CoreComponentError {
    #[error("a randomised `{0}` with an authored bound is not implemented")]
    Randomised(&'static str),
    #[error("the range of `{0}` is empty")]
    EmptyRange(&'static str),
    #[error("a movement `max` bound other than 0 over a speed of 0 is not implemented")]
    MovementMax,
    #[error("movement requires `value`")]
    MovementValue,
    #[error("a `{0}` over {most} is not possible", most = LARGEST_BODY)]
    TooLarge(&'static str),
}

/// The most blocks an actor is wide or high, its scale counted, and the largest
/// scale (ours; vanilla's largest is the ender dragon, 13 wide). What moves
/// looks at every cell of its box, several times a tick.
pub const LARGEST_BODY: f32 = 32.0;

fn within_largest(name: &'static str, value: f32) -> Result<f32, CoreComponentError> {
    if value <= LARGEST_BODY {
        Ok(value)
    } else {
        Err(CoreComponentError::TooLarge(name))
    }
}

impl ComponentError for CoreComponentError {}

/// Authored base movement value, without native attribute bounds or modifiers.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MovementConfig {
    pub value: f32,
}

/// Authored `minecraft:underwater_movement` value: the speed in water (the
/// drowned's 0.06, its baby's 0.08). A mob without it keeps the value of its
/// native summon's `minecraft:underwater_movement` row (0.02).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct UnderwaterMovementConfig {
    pub value: f32,
}

/// Authored `minecraft:water_movement`: the share of its horizontal motion
/// a mob keeps each tick in water (the polar bear's 0.98). A mob without it
/// keeps the native 0.8.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct WaterMovementConfig {
    pub drag_factor: f32,
}

/// Unscaled authored collision dimensions in blocks, including explicit zero.
/// Consumers apply the published negative-dimension-to-zero rule when deriving
/// geometry, independently from any measured relationship to actor scale.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct RawCollisionBox {
    pub width: f32,
    pub height: f32,
}

/// Authored actor scale, kept separate from raw collision geometry.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ScaleConfig {
    pub value: f32,
}

/// Published physics switches only; no motion coefficients are implied.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicsConfig {
    pub has_gravity: bool,
    pub has_collision: bool,
    pub push_towards_closest_space: bool,
}

/// The ranges (lowest and highest value) a mob drew its own stats from: what
/// it drew is saved with it, and a foal's stats stay inside them
/// (`mob::mounts::stats`). A stat its definition fixes has none.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
#[component(storage = "SparseSet")]
pub struct StatRanges {
    pub health: Option<(f32, f32)>,
    pub movement: Option<(f32, f32)>,
    pub jump: Option<(f32, f32)>,
}

/// An authored number: fixed, or a range each actor draws its own from,
/// evenly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drawn<T> {
    Fixed(T),
    Range(T, T),
}

impl<T: Copy + PartialOrd> Drawn<T> {
    pub fn compile(
        value: &ValueOrRange<T>,
        field: &'static str,
    ) -> Result<Self, CoreComponentError> {
        match value {
            ValueOrRange::Value(value) => Ok(Self::Fixed(*value)),
            ValueOrRange::Range(range) if range.range_min <= range.range_max => {
                Ok(Self::Range(range.range_min, range.range_max))
            }
            ValueOrRange::Range(_) => Err(CoreComponentError::EmptyRange(field)),
        }
    }
}

/// Draw from the shared gameplay randomness while a component is applied.
pub fn draw<T>(entity: &mut EntityWorldMut<'_>, pick: impl FnOnce(&mut StdRng) -> T) -> T {
    entity.world_scope(|world| pick(&mut world.get_resource_or_init::<EntityRandom>().0))
}

/// Remember the range a stat was drawn from.
pub fn note_range(entity: &mut EntityWorldMut<'_>, note: impl FnOnce(&mut StatRanges)) {
    let mut ranges = entity.get::<StatRanges>().copied().unwrap_or_default();
    note(&mut ranges);
    entity.insert(ranges);
}

/// Register before freezing the shared factory registry. Apply/remove uses typed
/// prototypes only and preserves the definition stack's replacement policy.
/// Marker/flag registrations belong to `flags::register_component_kinds`.
///
/// An omitted `health.max` equals the authored starting value (vanilla omits
/// it exactly where the two coincide). Replacement reinstantiates authored
/// health under the existing local stack policy.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(compile_health, apply_health, remove::<Health>)?;
    builder.register(compile_movement, apply_movement, remove::<MovementConfig>)?;
    builder.register(
        |b: body::UnderwaterMovement| Ok(UnderwaterMovementConfig { value: b.value }),
        apply::<UnderwaterMovementConfig>,
        remove::<UnderwaterMovementConfig>,
    )?;
    builder.register(
        |b: body::WaterMovement| {
            Ok(WaterMovementConfig {
                drag_factor: b.drag_factor,
            })
        },
        apply::<WaterMovementConfig>,
        remove::<WaterMovementConfig>,
    )?;
    builder.register(
        |b: body::CollisionBox| {
            Ok(RawCollisionBox {
                width: within_largest("collision_box.width", b.width)?,
                height: within_largest("collision_box.height", b.height)?,
            })
        },
        apply::<RawCollisionBox>,
        remove::<RawCollisionBox>,
    )?;
    builder.register(
        |b: body::Scale| {
            Ok(ScaleConfig {
                value: within_largest("scale", b.value)?,
            })
        },
        apply::<ScaleConfig>,
        remove::<ScaleConfig>,
    )?;
    builder.register(
        |b: body::Physics| {
            Ok(PhysicsConfig {
                has_gravity: b.has_gravity,
                has_collision: b.has_collision,
                push_towards_closest_space: b.push_towards_closest_space,
            })
        },
        apply::<PhysicsConfig>,
        remove::<PhysicsConfig>,
    )
}

fn apply<T: Component + Clone>(value: &T, entity: &mut EntityWorldMut<'_>) {
    entity.insert(value.clone());
}

fn remove<T: Component>(entity: &mut EntityWorldMut<'_>) {
    entity.remove::<T>();
}

/// Compiled `minecraft:health`: the starting value and the authored maximum.
struct HealthSpec {
    value: Drawn<i32>,
    max: Option<f32>,
}

fn compile_health(b: body::Health) -> Result<HealthSpec, ComponentCompileError> {
    let value = Drawn::compile(&b.value, "value")?;
    if b.max.is_some() && matches!(value, Drawn::Range(..)) {
        return Err(CoreComponentError::Randomised("value").into());
    }
    Ok(HealthSpec {
        value,
        max: b.max.map(|max| max as f32),
    })
}

fn apply_health(spec: &HealthSpec, entity: &mut EntityWorldMut<'_>) {
    let current = match spec.value {
        Drawn::Fixed(value) => value as f32,
        Drawn::Range(min, max) => {
            note_range(entity, |ranges| {
                ranges.health = Some((min as f32, max as f32));
            });
            // Drawn as a real number and rounded: the two ends come half as often
            // as the points between (`measured/mobs/draws.json`: 177 of 2,500).
            let drawn = draw(entity, |rng| rng.gen_range(min as f32..=max as f32));
            drawn.round()
        }
    };
    entity.insert(Health {
        current,
        max: spec.max.unwrap_or(current),
    });
}

fn compile_movement(b: body::Movement) -> Result<Drawn<f32>, ComponentCompileError> {
    let value = b.value.as_ref().ok_or(CoreComponentError::MovementValue)?;
    let speed = Drawn::compile(value, "value")?;
    // The shulker's 0 over 0, the only bound the packs author, holds nothing
    // back. Its attribute's own maximum is 0 as well, in its native summon.
    if b.max
        .is_some_and(|max| max != 0.0 || speed != Drawn::Fixed(0.0))
    {
        return Err(CoreComponentError::MovementMax.into());
    }
    Ok(speed)
}

fn apply_movement(speed: &Drawn<f32>, entity: &mut EntityWorldMut<'_>) {
    let value = match *speed {
        Drawn::Fixed(value) => value,
        Drawn::Range(min, max) => {
            note_range(entity, |ranges| ranges.movement = Some((min, max)));
            draw(entity, |rng| rng.gen_range(min..=max))
        }
    };
    entity.insert(MovementConfig { value });
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use serde_json::{Value, json};
    use unastar_data::actor_definitions::ActorDefinition;
    use unastar_packs::actor::{Loaded, load_value};

    use crate::entity::definition::{
        CompiledDefinition, ComponentKinds, DefinitionState, GroupChange,
        apply_pending_definitions, attach_definition, queue_group_change,
    };

    fn source(components: Value, groups: Value) -> ActorDefinition {
        let document = json!({
            "format_version": "1.26.50",
            "minecraft:entity": {
                "description": {"identifier": "test:core", "is_summonable": true},
                "components": components,
                "component_groups": groups
            }
        });
        let Loaded::Definition { definition, .. } = load_value(
            "core factory control",
            &document,
            unastar_data::actor_definitions::parser(),
        )
        .unwrap() else {
            panic!("control definition skipped")
        };
        *definition
    }

    fn kinds() -> Arc<ComponentKinds> {
        let mut builder = ComponentKindsBuilder::default();
        register_component_kinds(&mut builder).unwrap();
        builder.freeze()
    }

    fn spawn(world: &mut World, definition: Arc<CompiledDefinition>) -> Entity {
        let actor = world.spawn_empty().id();
        attach_definition(world, actor, definition).unwrap();
        apply_pending_definitions(world);
        actor
    }

    #[test]
    fn published_omissions_do_not_overwrite_explicit_false_or_zero() {
        let kinds = kinds();
        let omitted = CompiledDefinition::compile(
            &source(
                json!({"minecraft:collision_box": {}, "minecraft:physics": {}}),
                json!({}),
            ),
            Arc::clone(&kinds),
        )
        .unwrap();
        let mixed = CompiledDefinition::compile(
            &source(
                json!({
                    "minecraft:collision_box": {"width": 0},
                    "minecraft:physics": {"has_gravity": false}
                }),
                json!({}),
            ),
            Arc::clone(&kinds),
        )
        .unwrap();
        let explicit = CompiledDefinition::compile(
            &source(
                json!({
                    "minecraft:health": {"value": 0, "max": 0},
                    "minecraft:movement": {"value": 0},
                    "minecraft:scale": {"value": 0},
                    "minecraft:collision_box": {"width": 0, "height": 0},
                    "minecraft:physics": {
                        "has_gravity": false,
                        "has_collision": false,
                        "push_towards_closest_space": true
                    }
                }),
                json!({}),
            ),
            kinds,
        )
        .unwrap();
        let mut world = World::new();
        let default_actor = spawn(&mut world, omitted);
        let zero_actor = spawn(&mut world, explicit);
        let mixed_actor = spawn(&mut world, mixed);
        let default_box = world.get::<RawCollisionBox>(default_actor).unwrap();
        assert_eq!((default_box.width, default_box.height), (0.6_f32, 1.8_f32));
        let physics = world.get::<PhysicsConfig>(default_actor).unwrap();
        assert!(physics.has_gravity && physics.has_collision);
        assert!(!physics.push_towards_closest_space);
        assert!(world.get::<ScaleConfig>(default_actor).is_none());
        let mixed_box = world.get::<RawCollisionBox>(mixed_actor).unwrap();
        assert_eq!(mixed_box.width, 0.0);
        assert_eq!(mixed_box.height, default_box.height);
        let mixed_physics = world.get::<PhysicsConfig>(mixed_actor).unwrap();
        assert!(!mixed_physics.has_gravity);
        assert!(mixed_physics.has_collision);
        assert!(!mixed_physics.push_towards_closest_space);
        assert!(world.get::<Health>(zero_actor).unwrap().is_dead());
        assert_eq!(world.get::<Health>(zero_actor).unwrap().max, 0.0);
        assert_eq!(world.get::<MovementConfig>(zero_actor).unwrap().value, 0.0);
        assert_eq!(world.get::<ScaleConfig>(zero_actor).unwrap().value, 0.0);
        let zero_box = world.get::<RawCollisionBox>(zero_actor).unwrap();
        assert_eq!((zero_box.width, zero_box.height), (0.0, 0.0));
        let physics = world.get::<PhysicsConfig>(zero_actor).unwrap();
        assert!(!physics.has_gravity && !physics.has_collision);
        assert!(physics.push_towards_closest_space);
    }

    fn compile_error(components: Value) -> String {
        match CompiledDefinition::compile(&source(components, json!({})), kinds()) {
            Ok(_) => panic!("unsupported definition compiled"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn omitted_health_max_equals_value_and_movement_needs_a_value() {
        let definition = CompiledDefinition::compile(
            &source(json!({"minecraft:health": {"value": 4}}), json!({})),
            kinds(),
        )
        .unwrap();
        let mut world = World::new();
        let actor = spawn(&mut world, definition);
        let health = world.get::<Health>(actor).unwrap();
        assert_eq!((health.current, health.max), (4.0, 4.0));
        let _ = compile_error(json!({"minecraft:movement": {}}));
    }

    #[test]
    fn expressions_ranges_and_unimplemented_bounds_are_not_silently_narrowed() {
        for body in [
            json!({"value": {"range_min": 1, "range_max": 4}, "max": 4}),
            json!({"value": "query.health", "max": 4}),
            json!({"value": 4, "max": {"range_min": 4, "range_max": 8}}),
        ] {
            let _ = compile_error(json!({"minecraft:health": body}));
        }
        for component in ["minecraft:movement", "minecraft:scale"] {
            let _ = compile_error(json!({(component): {"value": 1, "max": 2}}));
        }
        let _ = compile_error(json!({"minecraft:movement": {"value": 1, "max": 0}}));
        let _ = compile_error(json!({"minecraft:scale": {"value": [0.5, 1.0]}}));
        // A range is empty the wrong way round.
        for component in ["minecraft:movement", "minecraft:health"] {
            let _ = compile_error(json!({(component): {"value": [4, 1]}}));
        }
        let _ = compile_error(json!({"minecraft:physics": {"has_gravity": null}}));
    }

    #[test]
    fn a_range_of_health_or_movement_is_drawn_and_remembered() {
        let definition = CompiledDefinition::compile(
            &source(
                json!({
                    "minecraft:health": {"value": {"range_min": 15, "range_max": 30}},
                    "minecraft:movement": {"value": [0.5, 1.0]}
                }),
                json!({}),
            ),
            kinds(),
        )
        .unwrap();
        let mut world = World::new();
        let speeds: Vec<f32> = (0..20)
            .map(|_| {
                let actor = spawn(&mut world, Arc::clone(&definition));
                let health = world.get::<Health>(actor).unwrap();
                assert!((15.0..=30.0).contains(&health.current));
                assert_eq!(health.max, health.current);
                let ranges = world.get::<StatRanges>(actor).unwrap();
                assert_eq!(ranges.health, Some((15.0, 30.0)));
                assert_eq!(ranges.movement, Some((0.5, 1.0)));
                world.get::<MovementConfig>(actor).unwrap().value
            })
            .collect();
        assert!(speeds.iter().all(|speed| (0.5..=1.0).contains(speed)));
        assert!(speeds.iter().any(|speed| *speed != speeds[0]));
    }

    #[test]
    fn unknown_fields_reject_the_definition() {
        for (component, body) in [
            ("minecraft:health", json!({"value": 4, "test:unknown": 99})),
            ("minecraft:movement", json!({"value": 0, "test:unknown": 1})),
            (
                "minecraft:scale",
                json!({"value": 0.5, "test:unknown": false}),
            ),
            (
                "minecraft:collision_box",
                json!({"width": 0, "test:unknown": [99]}),
            ),
            (
                "minecraft:physics",
                json!({"has_gravity": false, "test:unknown": null}),
            ),
        ] {
            let error = compile_error(json!({(component): body}));
            assert!(error.contains("test:unknown"), "{error}");
        }
    }

    #[test]
    fn composition_replaces_runtime_health_and_removes_without_restoring_base() {
        let kinds = kinds();
        let health_kind = kinds
            .resolve(unastar_data::actor_components::ActorComponent::Health)
            .unwrap();
        let definition = CompiledDefinition::compile(
            &source(
                json!({
                    "minecraft:health": {"value": 10, "max": 10},
                    "minecraft:movement": {"value": 0.25},
                    "minecraft:collision_box": {"width": 0.9, "height": 1.3},
                    "minecraft:scale": {"value": 1},
                    "minecraft:physics": {}
                }),
                json!({
                    "baby": {"minecraft:scale": {"value": 0.5}},
                    "replacement": {
                        "minecraft:health": {"value": 4, "max": 4},
                        "minecraft:movement": {"value": 0},
                        "minecraft:collision_box": {"width": 0.6, "height": 0.8},
                        "minecraft:scale": {"value": 0.25},
                        "minecraft:physics": {"has_gravity": false}
                    }
                }),
            ),
            kinds,
        )
        .unwrap();
        let baby = definition.group("baby").unwrap();
        let replacement = definition.group("replacement").unwrap();
        let mut world = World::new();
        let first = spawn(&mut world, Arc::clone(&definition));
        let second = spawn(&mut world, definition);
        world.get_mut::<Health>(first).unwrap().damage(3.0);
        assert_eq!(world.get::<Health>(second).unwrap().current, 10.0);
        let raw = *world.get::<RawCollisionBox>(first).unwrap();
        queue_group_change(&mut world, first, GroupChange::Add(baby)).unwrap();
        apply_pending_definitions(&mut world);
        assert_eq!(world.get::<RawCollisionBox>(first).unwrap(), &raw);
        assert_eq!(world.get::<ScaleConfig>(first).unwrap().value, 0.5);
        assert_eq!(world.get::<Health>(first).unwrap().current, 7.0);

        queue_group_change(&mut world, first, GroupChange::Add(replacement.clone())).unwrap();
        apply_pending_definitions(&mut world);
        assert_eq!(world.get::<Health>(first).unwrap().current, 4.0);
        world.get_mut::<Health>(first).unwrap().damage(1.0);
        queue_group_change(&mut world, first, GroupChange::Add(replacement.clone())).unwrap();
        apply_pending_definitions(&mut world);
        assert_eq!(world.get::<Health>(first).unwrap().current, 3.0);

        // The stack's local remove+add policy resets even when the final
        // prototype identity is unchanged; it is not a native-reset claim.
        queue_group_change(&mut world, first, GroupChange::Remove(replacement.clone())).unwrap();
        queue_group_change(&mut world, first, GroupChange::Add(replacement.clone())).unwrap();
        apply_pending_definitions(&mut world);
        assert_eq!(world.get::<Health>(first).unwrap().current, 4.0);
        queue_group_change(&mut world, first, GroupChange::Remove(replacement)).unwrap();
        apply_pending_definitions(&mut world);
        assert!(world.get::<Health>(first).is_none());
        assert!(world.get::<MovementConfig>(first).is_none());
        assert!(world.get::<RawCollisionBox>(first).is_none());
        assert!(world.get::<ScaleConfig>(first).is_none());
        assert!(world.get::<PhysicsConfig>(first).is_none());
        assert!(
            !world
                .get::<DefinitionState>(first)
                .unwrap()
                .has_component(&health_kind)
                .unwrap()
        );
        assert_eq!(world.get::<Health>(second).unwrap().current, 10.0);
        assert_eq!(world.get::<RawCollisionBox>(second).unwrap(), &raw);
    }
}
