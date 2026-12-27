//! Per-identifier mob archetypes compiled once at startup.
//!
//! An archetype bundles everything a spawn needs: the compiled component
//! definition, its bound event table, the property layout, the AddActor
//! attribute layout and the filter binding table. A definition becomes an
//! archetype only when every component it uses has a runtime kind and every
//! event filter/action it uses is implemented; anything else is reported as
//! unsupported with the first reason, and `/summon` refuses it.

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::prelude::Resource;
use serde_json::Value;
use thiserror::Error;
use unastar_data::actor_components::ActorComponent;
use unastar_data::actor_definitions::ActorDefinition;
use unastar_data::actor_identifiers::ActorType;
use unastar_data::actor_wire::ActorObservation;
use unastar_rules::event::EventAction;
use unastar_rules::filter::{BuiltinTest, Filter, Subject};
use unastar_rules::molang::QueryRegistry;

use super::event_actions::{ActionError, BlockEvent, MobAction};
use super::native::NativeTraits;
use crate::entity::definition::attributes::{
    AttributeError, AttributeId, AttributeLayout, AttributeValue,
};
use crate::entity::definition::components::LARGEST_BODY;
use crate::entity::definition::events::{
    ActionBinding, CompiledEvents, EventBindings, EventCompileError, EventHandle,
    ExternalEventBinding, FilterBinding,
};
use crate::entity::definition::families::{FamilyError, FamilyRegistry, FamilyRegistryBuilder};
use crate::entity::definition::properties::{ActorPropertyRegistry, PropertyError, PropertyLayout};
use crate::entity::definition::{
    CompiledDefinition, ComponentKinds, ComponentKindsBuilder, DefinitionError,
};
use crate::entity::projectile::{self, ProjectileError};
use crate::entity::vehicle::VehicleClass;
use crate::registry::ItemRegistry;
use crate::registry::entity::ActorDefinitionRegistry;

/// A filter test the mob runtime cannot answer (see [`check_filter`]).
#[derive(Debug, Error)]
#[error("filter test {test} on {subject} is not implemented")]
pub struct UnsupportedFilterTest {
    pub test: String,
    pub subject: &'static str,
}

/// Why an archetype's events cannot bind a filter, action or external event.
#[derive(Debug, Error)]
pub enum BindingError {
    #[error(transparent)]
    Filter(#[from] UnsupportedFilterTest),
    #[error(transparent)]
    Action(#[from] ActionError),
    #[error("event {event} targeting {target} is not implemented")]
    ExternalEvent { event: String, target: &'static str },
}

/// Why a definition cannot become a spawnable archetype.
#[derive(Debug, Error)]
pub enum ArchetypeError {
    #[error("{0} is not a native actor type")]
    NotNativeActor(String),
    #[error(transparent)]
    Definition(#[from] DefinitionError),
    /// The largest box and the largest scale of the definition together.
    #[error("with its scale it is {0} blocks large, more than {most}", most = LARGEST_BODY)]
    TooLarge(f64),
    #[error("a projectile component in a component group is not implemented")]
    ProjectileInGroup,
    #[error(transparent)]
    Properties(#[from] PropertyError),
    #[error(transparent)]
    Events(#[from] EventCompileError<BindingError>),
    #[error("{0}: no native AddActor attribute observation")]
    NoAttributeObservation(String),
    /// The native summon carries no attributes: the class is not a living
    /// mob (lightning, ...), and of those only projectiles, vehicles,
    /// primed TNT, the end crystal and the cushion are implemented.
    #[error("{0} is not a living mob, and non-living actors are not implemented")]
    NotLiving(String),
    #[error(transparent)]
    Attributes(#[from] AttributeError),
    /// What the projectile spawns on hit is not spawnable.
    #[error(transparent)]
    Projectile(#[from] ProjectileError),
}

/// Why the mob registry cannot be built at all (as opposed to one
/// definition being unsupported, which [`MobRegistry`] records).
#[derive(Debug, Error)]
pub enum MobRegistryError {
    #[error(transparent)]
    Families(#[from] FamilyError),
    #[error(transparent)]
    Kinds(#[from] DefinitionError),
}

/// Every component kind a mob can use, frozen once for the process.
pub fn component_kinds(
    families: &Arc<FamilyRegistry>,
    items: &Arc<ItemRegistry>,
) -> Result<Arc<ComponentKinds>, DefinitionError> {
    let mut builder = ComponentKindsBuilder::default();
    crate::entity::definition::components::register_component_kinds(&mut builder)?;
    crate::entity::definition::flags::register_component_kinds(&mut builder)?;
    families.register_component_kind(&mut builder)?;
    super::components::register_component_kinds(&mut builder, items)?;
    projectile::register_component_kinds(&mut builder, items)?;
    Ok(builder.freeze())
}

/// Event filters the mob runtime can answer (see `super::events::MobFacts`).
/// Binding any other test fails the archetype instead of guessing a value.
fn supported_test(test: BuiltinTest, subject: Subject) -> bool {
    match test {
        BuiltinTest::HasBiomeTag
        | BuiltinTest::IsBiome
        | BuiltinTest::IsDifficulty
        | BuiltinTest::BoolProperty
        | BuiltinTest::IntProperty
        | BuiltinTest::RiderCount
        | BuiltinTest::OnGround
        | BuiltinTest::IsPanicking
        | BuiltinTest::IsAvoidingMobs
        | BuiltinTest::IsPersistent
        | BuiltinTest::IsLeashed
        | BuiltinTest::DistanceToNearestPlayer
        | BuiltinTest::HomeDistance
        | BuiltinTest::IsBoundToCreakingHeart
        | BuiltinTest::InactivityTimer
        | BuiltinTest::InBlock
        | BuiltinTest::IsUnderground
        | BuiltinTest::IsBrightness
        | BuiltinTest::IsSnowCovered
        | BuiltinTest::IsTemperatureValue
        | BuiltinTest::IsTamed
        | BuiltinTest::IsSitting
        | BuiltinTest::OwnerDistance
        | BuiltinTest::InNether
        | BuiltinTest::InContactWithWater
        | BuiltinTest::InWaterOrRain => subject == Subject::Self_,
        BuiltinTest::IsSneakHeld
        | BuiltinTest::IsSprinting
        | BuiltinTest::WasLastHurtBy
        | BuiltinTest::HasAbility
        | BuiltinTest::IsLeashedTo
        | BuiltinTest::IsRidingSelf
        | BuiltinTest::IsOwner
        | BuiltinTest::Trusts => subject == Subject::Other,
        // The world's clock and game rules: the same for every subject.
        BuiltinTest::IsDaytime | BuiltinTest::HourlyClockTime | BuiltinTest::IsGameRule => true,
        // Also asked of a mob's target (the llamas and their wolf).
        BuiltinTest::IsFamily => {
            matches!(
                subject,
                Subject::Self_ | Subject::Other | Subject::Target | Subject::Damager
            )
        }
        BuiltinTest::HasComponent => {
            matches!(subject, Subject::Self_ | Subject::Other | Subject::Target)
        }
        BuiltinTest::IsBaby
        | BuiltinTest::HasEquipment
        | BuiltinTest::HasRangedWeapon
        | BuiltinTest::HasContainerOpen
        | BuiltinTest::EnumProperty
        | BuiltinTest::InLava
        | BuiltinTest::InWater
        | BuiltinTest::IsUnderwater
        // Of who pushes a filled sulfur cube, too.
        | BuiltinTest::IsControllingPassengerFamily
        | BuiltinTest::IsVehicleFamily
        | BuiltinTest::IsRiding
        | BuiltinTest::IsVariant
        | BuiltinTest::IsMarkVariant
        | BuiltinTest::IsSkinId => {
            matches!(subject, Subject::Self_ | Subject::Other)
        }
        _ => super::facts::supports(test, subject) || super::gear_facts::supports(test, subject),
    }
}

/// The frozen filter and action tables an archetype's events reference.
#[derive(Default)]
struct MobBindings {
    filters: Vec<Filter>,
    actions: Vec<MobAction>,
    block_events: Vec<BlockEvent>,
}

impl EventBindings for MobBindings {
    type Error = BindingError;

    fn filter(&mut self, filter: &Filter) -> Result<FilterBinding, BindingError> {
        check_filter(filter)?;
        self.filters.push(filter.clone());
        Ok(FilterBinding((self.filters.len() - 1) as u32))
    }

    fn action(
        &mut self,
        action: EventAction,
        value: &Value,
    ) -> Result<ActionBinding, BindingError> {
        self.actions.push(MobAction::compile(action, value)?);
        Ok(ActionBinding((self.actions.len() - 1) as u32))
    }

    fn external_event(
        &mut self,
        target: Subject,
        event: &str,
    ) -> Result<ExternalEventBinding, BindingError> {
        let known = BlockEvent::from_name(event).filter(|_| target == Subject::Block);
        self.block_events
            .push(known.ok_or_else(|| BindingError::ExternalEvent {
                event: event.to_owned(),
                target: target.name(),
            })?);
        Ok(ExternalEventBinding((self.block_events.len() - 1) as u32))
    }
}

/// Reject a filter containing any test the runtime cannot answer.
pub(super) fn check_filter(filter: &Filter) -> Result<(), UnsupportedFilterTest> {
    check_filter_with(filter, &[])
}

/// Who a test only a particular evaluator answers is about: `is_block` asks
/// about the evaluator's block, the others about the mob.
fn extra_subject(test: BuiltinTest) -> Subject {
    match test {
        BuiltinTest::IsBlock => Subject::Block,
        _ => Subject::Self_,
    }
}

/// [`check_filter`], also accepting `extra` tests: tests only a particular
/// evaluator answers (the despawn filters' `random_chance`), each on its
/// [`extra_subject`].
pub(super) fn check_filter_with(
    filter: &Filter,
    extra: &[BuiltinTest],
) -> Result<(), UnsupportedFilterTest> {
    let mut failure = None;
    filter.for_each_test(&mut |test| {
        if failure.is_some() {
            return;
        }
        match test.builtin() {
            Some(BuiltinTest::HasAbility) if !super::events::known_ability(test) => {
                failure = Some(UnsupportedFilterTest {
                    test: format!("{} {:?}", test.name, test.value.as_str()),
                    subject: test.subject.name(),
                })
            }
            Some(builtin) if supported_test(builtin, test.subject) => {}
            Some(builtin) if test.subject == extra_subject(builtin) && extra.contains(&builtin) => {
            }
            _ => {
                failure = Some(UnsupportedFilterTest {
                    test: test.name.clone(),
                    subject: test.subject.name(),
                })
            }
        }
    });
    failure.map_or(Ok(()), Err)
}

/// The well-known lifecycle events, resolved once per archetype.
pub struct LifecycleEvents {
    /// Fired for summoned, spawn-egg and naturally spawned mobs.
    pub spawned: Option<EventHandle>,
    /// Fired for babies produced by breeding.
    pub born: Option<EventHandle>,
    /// Fired for the actor another mob's transformation creates.
    pub transformed: Option<EventHandle>,
}

pub struct MobArchetype {
    pub identifier: Arc<str>,
    /// The native actor class: `runtime_identifier` when the definition
    /// sets one, else the identifier. `None` for an actor of a pack that names
    /// none: its definition says all there is to it.
    pub actor_type: Option<ActorType>,
    /// Native class behaviour of [`Self::actor_type`].
    pub native: NativeTraits,
    pub source: Arc<ActorDefinition>,
    pub definition: Arc<CompiledDefinition>,
    pub events: CompiledEvents,
    pub lifecycle: LifecycleEvents,
    pub properties: Arc<PropertyLayout>,
    pub attributes: Arc<AttributeLayout>,
    /// Initial wire triples in layout order (see [`attribute_seed`]).
    pub attribute_seed: Box<[AttributeValue]>,
    pub health_attribute: Option<AttributeId>,
    pub movement_attribute: Option<AttributeId>,
    /// `minecraft:underwater_movement`, with the native class's value
    /// (the summon's row) used when the definition authors none.
    pub underwater_attribute: Option<(AttributeId, f32)>,
    /// `minecraft:lava_movement`, likewise.
    pub lava_attribute: Option<(AttributeId, f32)>,
    /// The attributes of the body's `MotionModifiers`: friction, bounciness
    /// and air drag.
    pub motion_attributes: [Option<AttributeId>; 3],
    /// Indexed by [`FilterBinding`].
    pub filters: Box<[Filter]>,
    /// Indexed by [`ActionBinding`].
    pub actions: Box<[MobAction]>,
    /// Indexed by [`ExternalEventBinding`].
    pub block_events: Box<[BlockEvent]>,
    /// The definition predates the 1.26.20 friction change; BDS marks such
    /// actors with `USES_LEGACY_FRICTION` (observed on the native cow summon,
    /// whose 1.26.10 definition does not declare the component).
    pub legacy_friction: bool,
    /// The definition's base components include `minecraft:projectile`, or
    /// the actor is one of [`FREE_ACTORS`]: it has no living body, AI or
    /// saved form, and `entity::projectile` moves it.
    pub projectile: bool,
    /// The boat or minecart this is (`entity::vehicle` moves it, and it has
    /// no living body, health or AI).
    pub vehicle: Option<VehicleClass>,
    /// The height of the base `minecraft:collision_box` (0 without one):
    /// where a shot places its projectile before the projectile exists.
    pub base_height: f64,
}

/// Non-living actors (no attributes on the native summon) whose whole
/// behaviour is implemented: primed TNT is its `minecraft:explode` fuse, its
/// physics and the push a piston gives it (`server::game::explosion`); the end
/// crystal stands where it is and explodes when hurt (`entity::end_crystal`); the
/// cushion lies where it is and is sat on (`entity::cushion`).
const IMPLEMENTED_NON_LIVING: &[ActorType] =
    &[ActorType::Tnt, ActorType::EnderCrystal, ActorType::Cushion];

/// Actors that are neither living nor `minecraft:projectile`s and fly or
/// stay by native rules of their own: the area effect cloud, the firework
/// rocket, the thrown eye of ender and the ominous item spawner
/// (`entity::projectile::{cloud, firework, eye, ominous}`). They spawn and replicate
/// as projectiles do (decision 0094).
const FREE_ACTORS: &[ActorType] = &[
    ActorType::AreaEffectCloud,
    ActorType::FireworksRocket,
    ActorType::EyeOfEnderSignal,
    ActorType::OminousItemSpawner,
];

/// Whose attributes a mob without a native class has. All nine rows, their
/// order and all bounds but those of health are the same for every living
/// actor BDS 1.26.51 was seen to summon, but the horses (they have one more).
/// Provisional: that BDS sends them for an actor of a pack too.
const PLAIN_MOB: &str = "minecraft:cow";

impl MobArchetype {
    /// Whether `other` is of this mob's kind: of one native class, or the same
    /// actor of a pack.
    pub fn is_same_kind(&self, other: &Self) -> bool {
        match (self.actor_type, other.actor_type) {
            (None, None) => self.identifier == other.identifier,
            (own, other) => own == other,
        }
    }

    fn compile(
        source: &Arc<ActorDefinition>,
        kinds: &Arc<ComponentKinds>,
        properties: &ActorPropertyRegistry,
    ) -> Result<Self, ArchetypeError> {
        let identifier = source.identifier();
        let runtime_identifier = source
            .description
            .runtime_identifier
            .as_deref()
            .unwrap_or(identifier);
        let actor_type = ActorType::from_name(runtime_identifier);
        let own = source.description.runtime_identifier.is_none()
            && !identifier.starts_with("minecraft:");
        if actor_type.is_none() && !own {
            return Err(ArchetypeError::NotNativeActor(
                runtime_identifier.to_owned(),
            ));
        }
        // An actor of a pack has the attributes of the native class it names.
        let measured = match (ActorType::from_name(identifier), actor_type) {
            (Some(_), _) => identifier,
            (None, Some(_)) => runtime_identifier,
            (None, None) => PLAIN_MOB,
        };
        let projectile_name = ActorComponent::Projectile.name();
        let is_one_of = |classes: &[ActorType]| actor_type.is_some_and(|c| classes.contains(&c));
        let projectile = source.components.contains_key(projectile_name) || is_one_of(FREE_ACTORS);
        // Before its components: no component that is still missing is what
        // keeps such an actor out.
        let vehicle = actor_type.and_then(VehicleClass::of);
        if !projectile
            && vehicle.is_none()
            && !is_one_of(IMPLEMENTED_NON_LIVING)
            && observation(measured).is_some_and(|observed| observed.attributes.is_empty())
        {
            return Err(ArchetypeError::NotLiving(identifier.to_owned()));
        }
        let definition = CompiledDefinition::compile(source, Arc::clone(kinds))?;
        let size = largest_size(source);
        if size > f64::from(LARGEST_BODY) {
            return Err(ArchetypeError::TooLarge(size));
        }
        if !projectile
            && source
                .component_groups
                .values()
                .any(|group| group.contains_key(projectile_name))
        {
            return Err(ArchetypeError::ProjectileInGroup);
        }
        let layout = match properties.get(identifier) {
            Some(layout) => Arc::clone(layout),
            None => Arc::new(PropertyLayout::compile(&source.description)?),
        };
        let mut bindings = MobBindings::default();
        let events = CompiledEvents::compile(
            source,
            &definition,
            &layout,
            QueryRegistry::vanilla(),
            &mut bindings,
        )?;
        let (attributes, attribute_seed) = match attribute_seed(measured) {
            // A pack's projectile is as those are.
            _ if projectile && actor_type.is_none() => {
                (AttributeLayout::new(std::iter::empty())?, Box::default())
            }
            // Every projectile and other actor without health BDS 1.26.51 was
            // seen to spawn carries no attributes, so one not seen yet needs
            // no observation (decision 0094).
            Err(ArchetypeError::NoAttributeObservation(_)) if projectile => {
                (AttributeLayout::new(std::iter::empty())?, Box::default())
            }
            seed => seed?,
        };
        let attributes = Arc::new(attributes);
        let native_row = |name: &str| {
            let index = attributes
                .names()
                .iter()
                .position(|row| row.as_ref() == name)?;
            Some((attributes.resolve(name)?, attribute_seed[index].current))
        };
        Ok(Self {
            identifier: Arc::from(identifier),
            actor_type,
            native: actor_type.map_or(NativeTraits::PLAIN, NativeTraits::of),
            source: Arc::clone(source),
            lifecycle: LifecycleEvents {
                spawned: events.event("minecraft:entity_spawned"),
                born: events.event("minecraft:entity_born"),
                transformed: events.event("minecraft:entity_transformed"),
            },
            definition,
            events,
            properties: layout,
            health_attribute: attributes.resolve("minecraft:health"),
            motion_attributes: [
                "minecraft:friction_modifier",
                "minecraft:bounciness",
                "minecraft:air_drag_modifier",
            ]
            .map(|name| attributes.resolve(name)),
            movement_attribute: attributes.resolve("minecraft:movement"),
            underwater_attribute: native_row("minecraft:underwater_movement"),
            lava_attribute: native_row("minecraft:lava_movement"),
            attributes,
            attribute_seed,
            filters: bindings.filters.into_boxed_slice(),
            actions: bindings.actions.into_boxed_slice(),
            block_events: bindings.block_events.into_boxed_slice(),
            legacy_friction: format_before(&source.format_version, [1, 26, 20]),
            projectile,
            vehicle,
            base_height: source
                .components
                .get(ActorComponent::CollisionBox.name())
                .and_then(|body| body.get("height"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
        })
    }
}

/// The largest side any box of `source` has at any scale of it, whether or not
/// the two ever come together.
fn largest_size(source: &ActorDefinition) -> f64 {
    let largest = |component: ActorComponent, fields: &[&str]| {
        let groups = source.component_groups.values();
        std::iter::once(&source.components)
            .chain(groups)
            .filter_map(|components| components.get(component.name()))
            .flat_map(|body| {
                let sides = fields.iter();
                sides.filter_map(move |field| body.get(*field)?.as_f64())
            })
            .fold(0.0, f64::max)
    };
    let scale = largest(ActorComponent::Scale, &["value"]).max(1.0);
    largest(ActorComponent::CollisionBox, &["width", "height"]) * scale
}

/// What BDS's own summon of the actor showed, or the actor it is emitted as.
fn observation(identifier: &str) -> Option<&'static ActorObservation> {
    unastar_data::actor_wire::get(identifier)
        .or_else(|| unastar_data::actor_wire::get_emitted(identifier))
}

/// AddActor attribute order and bounds from the native summon of this
/// identifier. Current values are re-derived from the definition
/// (`minecraft:health`, `minecraft:movement`) after composition; the other
/// rows keep the observed value, which matches their constructor state
/// (absorption 0, luck 0, modifiers 1, bounciness 0).
fn attribute_seed(
    identifier: &str,
) -> Result<(AttributeLayout, Box<[AttributeValue]>), ArchetypeError> {
    let observed = observation(identifier)
        .ok_or_else(|| ArchetypeError::NoAttributeObservation(identifier.to_owned()))?;
    let layout = AttributeLayout::new(
        observed
            .attributes
            .iter()
            .map(|row| Arc::<str>::from(row.name.as_str())),
    )?;
    let values = observed
        .attributes
        .iter()
        .map(|row| AttributeValue {
            min: row.min,
            current: row.observed_current,
            max: row.max,
        })
        .collect();
    Ok((layout, values))
}

fn format_before(version: &str, limit: [u32; 3]) -> bool {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let parsed = [
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    ];
    parsed < limit
}

/// All compiled mob archetypes plus the reasons other definitions are not
/// spawnable yet.
#[derive(Resource, Clone)]
pub struct MobRegistry {
    archetypes: Arc<BTreeMap<Arc<str>, Arc<MobArchetype>>>,
    unsupported: Arc<BTreeMap<Arc<str>, Arc<ArchetypeError>>>,
    families: Arc<FamilyRegistry>,
}

impl MobRegistry {
    /// Only family and component registration errors reject the entire pack.
    pub(crate) fn compile_kinds(
        definitions: &ActorDefinitionRegistry,
        items: &Arc<ItemRegistry>,
    ) -> Result<(Arc<FamilyRegistry>, Arc<ComponentKinds>), MobRegistryError> {
        let mut family_builder = FamilyRegistryBuilder::default();
        // Sleeping also checks this family in worlds with no actor pack.
        family_builder.register("monster");
        for definition in definitions.iter() {
            family_builder.register_definition(definition)?;
        }
        let families = family_builder.freeze();
        let kinds = component_kinds(&families, items)?;
        Ok((families, kinds))
    }

    pub fn compile(
        definitions: &ActorDefinitionRegistry,
        properties: &ActorPropertyRegistry,
        items: &Arc<ItemRegistry>,
    ) -> Result<Self, MobRegistryError> {
        let (families, kinds) = Self::compile_kinds(definitions, items)?;
        let mut archetypes = BTreeMap::new();
        let mut unsupported = BTreeMap::new();
        for source in definitions.iter() {
            let id: Arc<str> = Arc::from(source.identifier());
            match MobArchetype::compile(source, &kinds, properties) {
                Ok(archetype) => {
                    archetypes.insert(id, Arc::new(archetype));
                }
                Err(reason) => {
                    unsupported.insert(id, Arc::new(reason));
                }
            }
        }
        // What a projectile spawns on hit must itself be spawnable; checked
        // once every archetype is compiled.
        let broken: Vec<(Arc<str>, ArchetypeError)> = archetypes
            .iter()
            .filter(|(_, archetype)| archetype.projectile)
            .filter_map(|(id, archetype)| {
                projectile::check_spawns(archetype, items, |name| {
                    archetypes.get(name).map(Arc::clone)
                })
                .err()
                .map(|error| (Arc::clone(id), error.into()))
            })
            .collect();
        for (id, reason) in broken {
            archetypes.remove(&id);
            unsupported.insert(id, Arc::new(reason));
        }
        // A summon alias spawns the actor BDS emits for it (`/summon
        // minecraft:zombie_villager` creates a `zombie_villager_v2`), or
        // fails for that actor's reason.
        for (alias, emitted) in unastar_data::actor_wire::summon_aliases() {
            if !definitions
                .iter()
                .any(|source| source.identifier() == alias)
            {
                continue;
            }
            let alias: Arc<str> = Arc::from(alias);
            if let Some(archetype) = archetypes.get(emitted).map(Arc::clone) {
                unsupported.remove(&alias);
                archetypes.insert(alias, archetype);
            } else if let Some(reason) = unsupported.get(emitted).map(Arc::clone) {
                archetypes.remove(&alias);
                unsupported.insert(alias, reason);
            }
        }
        Ok(Self {
            archetypes: Arc::new(archetypes),
            unsupported: Arc::new(unsupported),
            families,
        })
    }

    pub fn get(&self, identifier: &str) -> Option<&Arc<MobArchetype>> {
        self.archetypes.get(identifier)
    }

    /// Why a known definition cannot be spawned, if it cannot.
    pub fn unsupported(&self, identifier: &str) -> Option<&Arc<ArchetypeError>> {
        self.unsupported.get(identifier)
    }

    /// [`Self::unsupported`], rendered for messages.
    pub fn unsupported_reason(&self, identifier: &str) -> Option<String> {
        self.unsupported(identifier).map(ToString::to_string)
    }

    pub fn families(&self) -> &Arc<FamilyRegistry> {
        &self.families
    }

    pub fn identifiers(&self) -> impl Iterator<Item = &str> {
        self.archetypes.keys().map(AsRef::as_ref)
    }
}
