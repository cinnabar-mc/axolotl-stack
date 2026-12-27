//! Firing a mob's authored events and answering its filters.
//!
//! [`fire_event`] evaluates one bound event, applies its effects in authored
//! order (component group changes go through the definition stack's apply
//! barrier, property assignments apply immediately) and then dispatches the
//! deferred `trigger`s whose filters pass, depth-first, with a recursion bound.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use thiserror::Error;
use unastar_data::actor_components::ActorComponent;
use unastar_rules::filter::{BuiltinTest, Fact, FilterContext, FilterTest, Subject};
use unastar_rules::molang::eval::{MolangContext, Value as MolangValue};
use unastar_rules::molang::{BuiltinQuery, QueryId};

use super::MobKind;
use super::archetype::MobArchetype;
use crate::entity::EntityRandom;
use crate::entity::components::{
    ContainerWindows, EffectType, Effects, GameMode, OnGround, PhysicsBody, Player, PlayerState,
    Position, ScreenKind,
};
use crate::entity::definition::events::{
    EventContext, EventEffect, EventEvaluationError, EventHandle, EventOutcome, FilterBinding,
    TriggerEvent,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{
    ActorProperties, NamedPropertyValue, PropertyError, PropertyValue,
};
use crate::entity::definition::{DefinitionState, GroupChange, queue_group_change};
use crate::entity::riding;
use crate::entity::systems::BlockSource;
use crate::world::weather::sky::{self, Precipitation};

/// The dimension id of the nether (`unastar.toml` `[world] dimension`).
const NETHER_DIMENSION: i32 = 1;

/// Bound on nested `trigger` dispatch. Vanilla chains are at most three deep;
/// a cycle in addon data stops here instead of hanging the tick.
const MAX_TRIGGER_DEPTH: usize = 16;

/// Why a bound filter cannot be answered for a mob.
#[derive(Debug, PartialEq, Eq, Error)]
pub enum MobFilterError {
    #[error("filter evaluated on an actor without a mob archetype")]
    NotAMob,
    #[error("unknown filter binding {0}")]
    UnknownBinding(u32),
}

/// Why firing an event failed.
#[derive(Debug, Error)]
pub enum EventError {
    #[error("actor has no mob archetype")]
    NotAMob,
    #[error("{identifier}: event triggers nested deeper than {MAX_TRIGGER_DEPTH}")]
    TooDeep { identifier: std::sync::Arc<str> },
    #[error(transparent)]
    Evaluation(#[from] EventEvaluationError<MobFilterError>),
    #[error(transparent)]
    Property(#[from] PropertyError),
}

/// Fire the event a component names on `mob`; one the mob does not define,
/// or that fails, is logged with the component (`source`) that named it.
pub fn fire_named(
    world: &mut World,
    mob: Entity,
    event: &super::components::SelfEvent,
    other: Option<Entity>,
    source: &'static str,
) {
    let Some(handle) = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.events.event(&event.0))
    else {
        // Not worth a warning every tick: the vanilla bee's feeding groups
        // end on two events it defines under another name.
        tracing::debug!(event = %event.0, source, "a component names an event the mob does not define");
        return;
    };
    if let Err(error) = fire_event(world, mob, &handle, other) {
        tracing::warn!(event = %event.0, source, %error, "a component's event failed");
    }
}

/// Facts about a mob (and optionally the other actor of an interaction) for
/// filter evaluation.
pub struct MobFacts<'w> {
    pub world: &'w World,
    pub entity: Entity,
    pub other: Option<Entity>,
}

impl MobFacts<'_> {
    fn subject(&self, subject: Subject) -> Option<Entity> {
        match subject {
            Subject::Self_ => Some(self.entity),
            Subject::Other => self.other,
            // A target trigger names its target as `other`, also the one the
            // mob just dropped.
            Subject::Target => self
                .world
                .get::<super::state::AttackTarget>(self.entity)
                .map(|target| target.0)
                .or(self.other),
            Subject::Damager => self.damager(),
            // The player of an interaction, whom the horse armour's rows ask
            // for by this name.
            Subject::Player => self
                .other
                .filter(|other| self.world.get::<Player>(*other).is_some()),
            _ => None,
        }
    }

    /// What deals the hit being judged: the projectile that struck this tick,
    /// else the attacker.
    fn damager(&self) -> Option<Entity> {
        let now = self
            .world
            .get_resource::<crate::ecs::TickCounter>()?
            .current;
        self.world
            .get::<super::state::StruckBy>(self.entity)
            .filter(|struck| struck.tick == now)
            .map(|struck| struck.projectile)
            .or(self.other)
    }

    /// The biome at the actor's feet.
    fn biome(&self, entity: Entity) -> Option<&'static unastar_data::biomes::BiomeData> {
        let position = self.world.get::<Position>(entity)?.0.floor().as_ivec3();
        sky::biome_at(self.world, position)
    }

    fn biome_tags(&self, entity: Entity) -> Option<&'static [String]> {
        self.biome(entity).map(|row| row.tags.as_slice())
    }

    /// The block-space feet of `entity` (a player's position is its eye).
    fn feet(&self, entity: Entity) -> Option<DVec3> {
        let position = self.world.get::<Position>(entity)?.0;
        Some(if self.world.get::<Player>(entity).is_some() {
            position - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT
        } else {
            position
        })
    }

    /// The actor's box: a player's from its eye, a mob's physics body.
    fn body_box(&self, entity: Entity) -> Option<crate::registry::collision::Aabb> {
        if self.world.get::<Player>(entity).is_some() {
            let eye = self.world.get::<Position>(entity)?.0;
            return Some(crate::server::game::player_box(eye));
        }
        let feet = self.feet(entity)?;
        let body = self.world.get::<PhysicsBody>(entity)?;
        Some(crate::registry::collision::Aabb::from_feet(
            feet,
            body.width,
            body.height,
        ))
    }

    fn in_liquid(&self, entity: Entity, lava: bool) -> Option<bool> {
        let position: IVec3 = self.feet(entity)?.floor().as_ivec3();
        let state = self.world.block_at(position)?;
        let registry = self.world.registry();
        // Lava in a cauldron is lava (Java Edition).
        if lava
            && registry
                .get_by_runtime_id(state)
                .is_some_and(|block| crate::server::game::utility::holds_lava(block, state))
        {
            return Some(true);
        }
        Some(registry.liquid_state(state).is_some_and(|liquid| {
            matches!(
                (liquid.kind, lava),
                (crate::registry::block::LiquidKind::Lava, true)
                    | (crate::registry::block::LiquidKind::Water, false)
            )
        }))
    }

    /// `in_contact_with_water`: water overlaps the actor's box (the liquid
    /// rule of the living physics step), or rain or snow falls on it (BDS
    /// 1.26.51 hurts an enderman in all three).
    fn touches_water(&self, entity: Entity) -> Option<bool> {
        Some(self.wades(entity)? || self.rained_or_snowed_on(entity).unwrap_or(false))
    }

    /// Whether water overlaps the actor's box or rain falls on it, which is
    /// what Impaling asks (snowfall is not measured for it: it does not count).
    pub(crate) fn wet(&self, entity: Entity) -> Option<bool> {
        Some(self.wades(entity)? || self.rained_on(entity).unwrap_or(false))
    }

    /// Whether water overlaps the actor's box.
    fn wades(&self, entity: Entity) -> Option<bool> {
        let aabb = self.body_box(entity)?;
        Some(
            crate::entity::systems::physics::living_liquid(self.world, aabb)
                == Some(crate::registry::block::LiquidKind::Water),
        )
    }

    /// `in_water_or_rain`: the actor's feet are in water, also water that a
    /// block keeps (an axolotl in seagrass does not dry out), or rain falls on
    /// it.
    pub(crate) fn soaked(&self, entity: Entity) -> Option<bool> {
        use crate::registry::block::LiquidKind;
        let feet = self.feet(entity)?.floor().as_ivec3();
        let liquid = crate::entity::systems::physics::cell_liquid(self.world, feet);
        Some(
            liquid.is_some_and(|liquid| liquid.kind == LiquidKind::Water)
                || self.rained_on(entity).unwrap_or(false),
        )
    }

    /// Whether rain falls on the actor's head; snow does not count.
    fn rained_on(&self, entity: Entity) -> Option<bool> {
        Some(self.falls_on(entity)? == Some(Precipitation::Rain))
    }

    /// Whether rain or snow falls on the actor's head: an enderman on an ice
    /// plain was hurt as fast as on plains, in a desert never
    /// (`testdata/bds-1.26.51-enderman-more.json`).
    fn rained_or_snowed_on(&self, entity: Entity) -> Option<bool> {
        Some(self.falls_on(entity)?.is_some())
    }

    /// What falls from the sky on the actor's head.
    fn falls_on(&self, entity: Entity) -> Option<Option<Precipitation>> {
        let head = self.feet(entity)?.with_y(self.body_box(entity)?.max.y);
        Some(sky::falling_on(self.world, head.floor().as_ivec3()))
    }

    /// Where the actor breathes: a player's eye, a mob's head at
    /// [`MOB_EYE_HEIGHT_RATIO`](super::constants::MOB_EYE_HEIGHT_RATIO) of
    /// its box height above the feet.
    fn breathing_point(&self, entity: Entity) -> Option<DVec3> {
        let position = self.world.get::<Position>(entity)?.0;
        if self.world.get::<Player>(entity).is_some() {
            return Some(position);
        }
        let height = self.world.get::<PhysicsBody>(entity)?.height;
        Some(position + DVec3::Y * height * super::constants::MOB_EYE_HEIGHT_RATIO)
    }

    /// `in_block`: a block named `name` overlaps the actor's box (measured:
    /// a BDS 1.26.51 skeleton shakes in powder snow at its feet and with
    /// powder snow at its head only).
    fn in_block(&self, entity: Entity, name: &str) -> Option<bool> {
        let registry = self.world.registry();
        let wanted = if name.contains(':') {
            registry.get_by_name(name)
        } else {
            registry.get_by_name(&format!("minecraft:{name}"))
        }?
        .id;
        let feet = self.feet(entity)?;
        let body = self
            .world
            .get::<crate::entity::components::PhysicsBody>(entity)?;
        let aabb = crate::registry::collision::Aabb::from_feet(feet, body.width, body.height);
        let min = aabb.min.floor().as_ivec3();
        let max = (aabb.max - DVec3::splat(1.0e-7)).floor().as_ivec3();
        let overlaps = (min.x..=max.x).any(|x| {
            (min.y..=max.y).any(|y| {
                (min.z..=max.z).any(|z| {
                    self.world
                        .block_at(IVec3::new(x, y, z))
                        .and_then(|state| registry.get_by_runtime_id(state))
                        .is_some_and(|entry| entry.id == wanted)
                })
            })
        });
        Some(overlaps)
    }

    /// `is_underground`: a block that damps light anywhere from the actor's
    /// feet block up to the top of the world (measured: a BDS 1.26.51 stray
    /// counts as underground under stone 3 or 12 blocks up and under
    /// leaves, not under glass or the open sky).
    fn underground(&self, entity: Entity) -> Option<bool> {
        let feet = self.feet(entity)?.floor().as_ivec3();
        let registry = self.world.registry();
        let build = crate::dimension::build_range(self.world);
        Some((feet.y.max(build.start)..build.end).any(|y| {
            self.world
                .block_at(IVec3::new(feet.x, y, feet.z))
                .and_then(|state| registry.get_by_runtime_id(state))
                .is_some_and(|entry| entry.filter_light > 0)
        }))
    }

    /// `is_brightness`: the dimension's brightness ramp at the light of the
    /// feet block, as the spider's day and night sensors read it. That lamps
    /// count is not measured: no capture has a light source.
    fn brightness(&self, entity: Entity) -> Option<f32> {
        let feet = self.feet(entity)?.floor().as_ivec3();
        let light = if self
            .world
            .contains_resource::<crate::world::light::WorldLight>()
        {
            crate::world::light::brightness(self.world, feet)
        } else {
            crate::world::clock::sky_brightness(self.world, feet)
        };
        Some(crate::dimension::rules(self.world).brightness_of(light))
    }

    /// `is_snow_covered`: snow falls on the biome at the feet (its temperature
    /// is below [`SNOW_TEMPERATURE`](super::constants::SNOW_TEMPERATURE)).
    /// Provisional: it decides the coat of a rabbit and the rider of a spider
    /// jockey (a stray), which nobody has compared with BDS at the edge of
    /// the snow.
    fn snow_covered(&self, entity: Entity) -> Option<bool> {
        let climate = self.biome(entity)?.climate.as_ref()?;
        Some(climate.temperature < super::constants::SNOW_TEMPERATURE)
    }

    /// `is_underwater`: [`under_water_at`] the breathing point.
    pub(crate) fn under_water(&self, entity: Entity) -> Option<bool> {
        under_water_at(self.world, self.breathing_point(entity)?)
    }

    /// `distance_to_nearest_player`: from the actor's block position (its
    /// feet floored, as the native test measures) to the nearest player's
    /// position; the largest float without a player.
    fn distance_to_nearest_player(&self, entity: Entity) -> Option<f64> {
        let from = self.feet(entity)?.floor();
        let mut nearest = f64::from(f32::MAX);
        let mut players = self.world.try_query_filtered::<&Position, With<Player>>()?;
        for position in players.iter(self.world) {
            nearest = nearest.min(position.0.distance(from));
        }
        Some(nearest)
    }

    /// The ticks a mob has gone without action: since it spawned, was last
    /// hurt, or (with `despawn_from_distance`) last had a player within its
    /// `min_distance`.
    fn inactive_ticks(&self, entity: Entity) -> Option<u64> {
        let now = self
            .world
            .get_resource::<crate::ecs::TickCounter>()?
            .current;
        let since = self
            .world
            .get::<super::life::despawn::Inactivity>(entity)?
            .last_near_tick
            .max(
                self.world
                    .get::<super::state::LastHurt>(entity)
                    .map_or(0, |hurt| hurt.tick),
            );
        Some(now.saturating_sub(since))
    }

    /// `is_temperature_value`: the temperature of the biome at the feet, which
    /// falls with the height.
    fn temperature(&self, entity: Entity) -> Option<f32> {
        let y = self.world.get::<Position>(entity)?.0.y.floor() as i32;
        let climate = self.biome(entity)?.climate.as_ref()?;
        Some(sky::temperature(climate, y))
    }

    /// `has_component`: the actor has the component, or for the
    /// `minecraft:effect.<name>` names (the snow golem's melting) the effect.
    fn has_component(&self, entity: Entity, name: &str) -> Option<bool> {
        if let Some(effect) = name.strip_prefix("minecraft:effect.") {
            let effect = EffectType::from_name(effect)?;
            return Some(
                self.world
                    .get::<Effects>(entity)
                    .is_some_and(|effects| effects.has(effect)),
            );
        }
        let component = ActorComponent::from_name(name)?;
        Some(
            self.world
                .get::<DefinitionState>(entity)
                .is_some_and(|state| state.has_actor_component(component)),
        )
    }

    /// `was_last_hurt_by`: `other` dealt the mob's last hurt, within
    /// [`LAST_HURT_BY_TICKS`](super::constants::LAST_HURT_BY_TICKS).
    fn last_hurt_by(&self, other: Entity) -> Option<bool> {
        let now = self
            .world
            .get_resource::<crate::ecs::TickCounter>()?
            .current;
        Some(
            self.world
                .get::<super::state::LastHurt>(self.entity)
                .is_some_and(|hurt| {
                    hurt.attacker == Some(other)
                        && now.saturating_sub(hurt.tick) <= super::constants::LAST_HURT_BY_TICKS
                }),
        )
    }

    fn appearance(&self, entity: Entity, key: u32) -> Option<Fact> {
        let metadata = self.world.get::<EntityMetadata>(entity)?;
        let id = super::components::variant::appearance_id(metadata, key)?;
        Some(Fact::Number(f64::from(id)))
    }

    fn property(&self, entity: Entity, test: &FilterTest) -> Option<PropertyValue> {
        let properties = self.world.get::<ActorProperties>(entity)?;
        let slot = properties.layout().slot(test.domain_str()?)?;
        properties.value(&slot).ok()
    }
}

/// Whether `point` is under water: the block holding it is water and the
/// point lies below that water's surface (see
/// [`UNDERWATER_LEVEL_STEPS`](super::constants::UNDERWATER_LEVEL_STEPS)).
/// Only the block itself counts: water a block is logged with does not.
/// `None` while the block's chunk is not loaded. The `is_underwater` filter
/// and the player's breath (`player_life::breath`) test it at the breathing
/// point.
pub(crate) fn under_water_at(world: &World, point: DVec3) -> Option<bool> {
    let state = world.block_at(point.floor().as_ivec3())?;
    Some(world.registry().liquid_state(state).is_some_and(|liquid| {
        liquid.kind == crate::registry::block::LiquidKind::Water && under_surface(point, liquid)
    }))
}

/// Whether `point` is below the surface of the `liquid` that fills its
/// block, by the rule of [`under_water_at`] (measured for water only).
pub(crate) fn under_surface(point: DVec3, liquid: crate::registry::block::LiquidState) -> bool {
    point.y < point.y.floor() + 1.0 - surface_drop(liquid)
}

/// How high above the bottom of its block `liquid` stands, by the same rule.
pub(crate) fn liquid_height(liquid: crate::registry::block::LiquidState) -> f64 {
    1.0 - surface_drop(liquid)
}

/// How far below the top of its block the surface of `liquid` lies.
fn surface_drop(liquid: crate::registry::block::LiquidState) -> f64 {
    let level = if liquid.depth < 8 {
        liquid.depth + 1
    } else {
        1
    };
    f64::from(level - 1) / super::constants::UNDERWATER_LEVEL_STEPS
}

/// Whether the `has_ability` filter's ability is one [`has_ability`] knows.
pub(super) fn known_ability(test: &FilterTest) -> bool {
    matches!(test.value.as_str(), Some("instabuild" | "invulnerable"))
}

/// `has_ability`: whether `actor` is a player with `ability`. Its game mode
/// decides: creative players build instantly, and neither they nor
/// spectators can be hurt.
fn has_ability(world: &World, actor: Entity, ability: &str) -> Option<bool> {
    let mode = world.get::<GameMode>(actor).copied();
    match ability {
        "instabuild" => Some(mode == Some(GameMode::Creative)),
        "invulnerable" => Some(matches!(
            mode,
            Some(GameMode::Creative | GameMode::Spectator)
        )),
        _ => None,
    }
}

impl FilterContext for MobFacts<'_> {
    fn fact(&self, subject: Subject, test: &FilterTest) -> Option<Fact> {
        let entity = self.subject(subject)?;
        Some(match test.builtin()? {
            // `is_biome` names a kind of biome (`jungle`, `desert`), which is
            // also one of the tags of every biome of that kind.
            BuiltinTest::HasBiomeTag | BuiltinTest::IsBiome => {
                let want = test.value.as_str()?;
                Fact::Matches(self.biome_tags(entity)?.iter().any(|tag| tag == want))
            }
            BuiltinTest::OnGround => {
                Fact::Bool(self.world.get::<OnGround>(entity).is_some_and(|on| on.0))
            }
            BuiltinTest::IsPanicking => Fact::Bool(
                self.world
                    .get::<super::ai::MobBrain>(entity)
                    .is_some_and(super::ai::MobBrain::is_panicking),
            ),
            BuiltinTest::IsAvoidingMobs => Fact::Bool(
                self.world
                    .get::<super::ai::MobBrain>(entity)
                    .is_some_and(super::ai::MobBrain::is_avoiding),
            ),
            // Only players sprint.
            BuiltinTest::IsSprinting => Fact::Bool(
                self.world
                    .get::<PlayerState>(entity)
                    .is_some_and(|state| state.sprinting),
            ),
            BuiltinTest::WasLastHurtBy => Fact::Bool(self.last_hurt_by(entity)?),
            BuiltinTest::InLava => Fact::Bool(self.in_liquid(entity, true)?),
            BuiltinTest::IsBrightness => Fact::Number(f64::from(self.brightness(entity)?)),
            BuiltinTest::IsSnowCovered => Fact::Bool(self.snow_covered(entity)?),
            BuiltinTest::InWater => Fact::Bool(self.in_liquid(entity, false)?),
            BuiltinTest::IsUnderwater => Fact::Bool(self.under_water(entity)?),
            BuiltinTest::InContactWithWater => Fact::Bool(self.touches_water(entity)?),
            BuiltinTest::InWaterOrRain => Fact::Bool(self.soaked(entity)?),
            BuiltinTest::IsRidingSelf => {
                Fact::Bool(riding::mount_of(self.world, entity) == Some(self.entity))
            }
            BuiltinTest::IsVehicleFamily => {
                let want = test.value.as_str()?;
                Fact::Matches(
                    riding::mount_of(self.world, entity)
                        .is_some_and(|mount| is_family(self.world, mount, want)),
                )
            }
            BuiltinTest::IsBaby => Fact::Bool(
                self.world
                    .get::<ActorFlags>(entity)
                    .is_some_and(|f| f.get(jolyne::valentine::actor_flags::BABY).unwrap_or(false)),
            ),
            BuiltinTest::IsFamily => {
                let want = test.value.as_str()?;
                Fact::Matches(is_family(self.world, entity, want))
            }
            BuiltinTest::EnumProperty => {
                let properties = self.world.get::<ActorProperties>(entity)?;
                let slot = properties.layout().slot(test.domain_str()?)?;
                let value = properties.value(&slot).ok()?;
                let name = properties.layout().enum_value(&slot, value)?;
                Fact::Matches(Some(name) == test.value.as_str())
            }
            BuiltinTest::BoolProperty => match self.property(entity, test)? {
                PropertyValue::Bool(value) => Fact::Bool(value),
                _ => return None,
            },
            BuiltinTest::IntProperty => match self.property(entity, test)? {
                PropertyValue::Int(value) => Fact::Number(f64::from(value)),
                _ => return None,
            },
            BuiltinTest::RiderCount => {
                Fact::Number(riding::riders_of(self.world, entity).len() as f64)
            }
            BuiltinTest::IsRiding => Fact::Bool(riding::mount_of(self.world, entity).is_some()),
            BuiltinTest::HasComponent => {
                Fact::Matches(self.has_component(entity, test.value.as_str()?)?)
            }
            BuiltinTest::IsTemperatureValue => Fact::Number(f64::from(self.temperature(entity)?)),
            // The appearance ids the actor data carries (`components::variant`
            // and the native class values); an actor without one is not
            // answered, so the test is false.
            BuiltinTest::IsVariant => self.appearance(entity, ids::VARIANT)?,
            BuiltinTest::IsMarkVariant => self.appearance(entity, ids::MARK_VARIANT)?,
            BuiltinTest::IsSkinId => self.appearance(entity, ids::SKIN_ID)?,
            // Only players hold the key. (`is_sneaking` is one of `super::facts`:
            // a mob sneaks too.)
            BuiltinTest::IsSneakHeld => Fact::Bool(
                self.world
                    .get::<PlayerState>(entity)
                    .is_some_and(|state| state.sneaking),
            ),
            BuiltinTest::HasAbility => {
                Fact::Matches(has_ability(self.world, entity, test.value.as_str()?)?)
            }
            BuiltinTest::IsDifficulty => {
                let want = test.value.as_str()?;
                Fact::Matches(world_difficulty(self.world)? == want)
            }
            BuiltinTest::IsPersistent => {
                Fact::Bool(self.world.get::<super::state::Persistent>(entity).is_some())
            }
            BuiltinTest::IsLeashed => {
                Fact::Bool(self.world.get::<super::leash::Leashed>(entity).is_some())
            }
            // Whether the subject is on a lead this actor holds.
            BuiltinTest::IsLeashedTo => Fact::Bool(
                self.world
                    .get::<super::leash::Leashed>(entity)
                    .is_some_and(|lead| lead.holder == Some(self.entity)),
            ),
            BuiltinTest::DistanceToNearestPlayer => {
                Fact::Number(self.distance_to_nearest_player(entity)?)
            }
            // The native test ignores the operator: inactive for at least
            // `value` seconds.
            BuiltinTest::InactivityTimer => {
                let seconds = test.value.as_f64()?;
                Fact::Matches(
                    self.inactive_ticks(entity)? as f64
                        >= seconds * f64::from(super::constants::TICKS_PER_SECOND),
                )
            }
            BuiltinTest::HasEquipment => {
                let want = super::components::ItemMatcher::parse(test.value.as_str()?).ok()?;
                let domain = test.domain_str().unwrap_or("any");
                if domain == "inventory"
                    && super::mounts::storage::carries(self.world, entity, &want)
                {
                    return Some(Fact::Matches(true));
                }
                // What a wolf has on its body is armour too.
                if domain == "armor"
                    && self
                        .world
                        .get::<super::gear::body::BodyGear>(entity)
                        .is_some_and(|gear| want.matches(gear.0.item_id(), gear.0.damage))
                {
                    return Some(Fact::Matches(true));
                }
                let slots = super::gear::domain_slots(domain)?;
                Fact::Matches(super::gear::has_equipment(self.world, entity, slots, &want))
            }
            // The first rider is the one that controls.
            BuiltinTest::IsControllingPassengerFamily => {
                let want = test.value.as_str()?;
                Fact::Matches(
                    riding::riders_of(self.world, entity)
                        .first()
                        .is_some_and(|rider| is_family(self.world, *rider, want)),
                )
            }
            // A baby born to a pet has its owner before its tamed groups.
            BuiltinTest::IsTamed => Fact::Bool(super::life::pets::is_tamed(self.world, entity)),
            BuiltinTest::IsSitting => Fact::Bool(super::ai::sit::is_sitting(self.world, entity)),
            BuiltinTest::IsOwner => {
                Fact::Bool(super::life::pets::owns(self.world, entity, self.entity))
            }
            BuiltinTest::Trusts => {
                Fact::Bool(super::life::trust::trusts(self.world, self.entity, entity))
            }
            // Unanswered (false) while the owner is offline or dead.
            BuiltinTest::OwnerDistance => {
                let owner = super::life::pets::present_owner(self.world, entity)?;
                Fact::Number(self.feet(entity)?.distance(self.feet(owner)?))
            }
            BuiltinTest::InBlock => Fact::Matches(self.in_block(entity, test.value.as_str()?)?),
            BuiltinTest::IsUnderground => Fact::Bool(self.underground(entity)?),
            // The dimension this world is.
            BuiltinTest::InNether => Fact::Bool(
                self.world
                    .get_resource::<crate::world::ecs::ChunkManager>()
                    .is_some_and(|chunks| chunks.dimension() == NETHER_DIMENSION),
            ),
            // A container block's window: the player's own inventory and the
            // stations do not count. Provisional: which screens BDS counts.
            BuiltinTest::HasContainerOpen => Fact::Bool(
                self.world
                    .get::<ContainerWindows>(entity)
                    .is_some_and(|windows| matches!(windows.screen(), ScreenKind::Block(_))),
            ),
            BuiltinTest::IsDaytime => Fact::Bool(crate::world::clock::is_daytime(self.world)),
            // The rule is named by the domain (`domobspawning`), in any case.
            BuiltinTest::IsGameRule => {
                let rules = self
                    .world
                    .get_resource::<crate::world::rules::GameRules>()?;
                match rules.value(test.domain_str()?)? {
                    (_, unastar_data::game_rules::GameRuleValue::Bool(value)) => Fact::Bool(value),
                    _ => return None,
                }
            }
            // A ranged weapon in the main hand (`constants::RANGED_WEAPONS`).
            BuiltinTest::HasRangedWeapon => {
                let held = if self.world.get::<MobKind>(entity).is_some() {
                    super::gear::mainhand(self.world, entity)
                } else {
                    held_item(self.world, entity)
                };
                Fact::Bool(held.is_some_and(|stack| {
                    super::constants::RANGED_WEAPONS.contains(&stack.item_id())
                }))
            }
            _ => {
                return super::facts::fact(self.world, entity, test)
                    .or_else(|| super::gear_facts::fact(self.world, self.entity, entity, test));
            }
        })
    }
}

impl EventContext for MobFacts<'_> {
    type Error = MobFilterError;

    fn filter(&self, binding: FilterBinding) -> Result<bool, MobFilterError> {
        let kind = self
            .world
            .get::<MobKind>(self.entity)
            .ok_or(MobFilterError::NotAMob)?;
        let filter = kind
            .0
            .filters
            .get(binding.0 as usize)
            .ok_or(MobFilterError::UnknownBinding(binding.0))?;
        Ok(filter.evaluate(self))
    }
}

/// Whether `entity` is in the named family. Players are always `player`.
pub fn is_family(world: &World, entity: Entity, family: &str) -> bool {
    if world
        .get::<crate::entity::components::Player>(entity)
        .is_some()
    {
        return family == "player";
    }
    let Some(families) = world.get::<crate::entity::definition::families::ActorFamilies>(entity)
    else {
        return false;
    };
    let Some(id) = world
        .resource::<super::MobRegistry>()
        .families()
        .resolve(family)
    else {
        return false;
    };
    families.contains(&id).unwrap_or(false)
}

/// The world difficulty as filters name it.
fn world_difficulty(world: &World) -> Option<&'static str> {
    Some(
        world
            .get_resource::<crate::world::rules::Difficulty>()?
            .name(),
    )
}

/// The non-empty stack in a player's selected hotbar slot.
pub fn held_item(world: &World, player: Entity) -> Option<&crate::item::ItemStack> {
    let slot = world.get::<crate::entity::components::HeldSlot>(player)?.0;
    world
        .get::<crate::entity::components::MainInventory>(player)?
        .hotbar(slot)
        .filter(|stack| !stack.is_empty())
}

/// Molang context for property assignments: random numbers and the mob's own
/// properties (the creaking counts its swaying ticks up). Other queries
/// evaluate to 0.
struct PropertyMolang<'a> {
    rng: &'a mut StdRng,
    /// The number and bool properties before the assignment.
    properties: Vec<(String, f32)>,
}

impl<'a> PropertyMolang<'a> {
    fn of(world: &World, mob: Entity, rng: &'a mut StdRng) -> Self {
        let number = |(name, value): (&str, NamedPropertyValue<'_>)| {
            let value = match value {
                NamedPropertyValue::Bool(value) => f32::from(u8::from(value)),
                NamedPropertyValue::Int(value) => value as f32,
                NamedPropertyValue::Float(value) => value,
                NamedPropertyValue::Enum(_) => return None,
            };
            Some((name.to_owned(), value))
        };
        let properties = world
            .get::<ActorProperties>(mob)
            .map(|properties| properties.named_values().filter_map(number).collect())
            .unwrap_or_default();
        Self { rng, properties }
    }
}

impl MolangContext for PropertyMolang<'_> {
    fn query(&mut self, id: QueryId, args: &[MolangValue]) -> Option<MolangValue> {
        let (Some(BuiltinQuery::Property), [MolangValue::Str(wanted)]) =
            (BuiltinQuery::from_id(id), args)
        else {
            return None;
        };
        self.properties
            .iter()
            .find(|(name, _)| name.as_str() == wanted.as_ref())
            .map(|&(_, value)| MolangValue::Num(value))
    }
    fn variable(&self, _: &str) -> Option<MolangValue> {
        None
    }
    fn set_variable(&mut self, _: &str, _: MolangValue) {}
    fn context(&self, _: &str) -> Option<MolangValue> {
        None
    }
    fn this(&self) -> MolangValue {
        MolangValue::Num(0.0)
    }
    fn enter(&mut self, _: u64) -> bool {
        false
    }
    fn leave(&mut self) {}
    fn random(&mut self) -> f32 {
        self.rng.r#gen()
    }
}

/// Fire `event` on `entity` (and the self-triggers it causes). Group changes
/// take effect at the next definition apply barrier; call
/// [`crate::entity::definition::apply_pending_definitions`] to materialise
/// them immediately.
pub fn fire_event(
    world: &mut World,
    entity: Entity,
    event: &EventHandle,
    other: Option<Entity>,
) -> Result<(), EventError> {
    let archetype = world
        .get::<MobKind>(entity)
        .map(|kind| std::sync::Arc::clone(&kind.0))
        .ok_or(EventError::NotAMob)?;
    let seed = world.resource_mut::<EntityRandom>().0.r#gen::<u64>();
    let mut rng = StdRng::seed_from_u64(seed);
    fire_inner(world, entity, &archetype, event, other, &mut rng, 0)
}

/// The groups an event changes come from the archetype's own definition,
/// which `spawn_mob` attached to the mob before any event could fire.
const SAME_DEFINITION: &str = "a mob's definition stack is its archetype's definition";

fn fire_inner(
    world: &mut World,
    entity: Entity,
    archetype: &MobArchetype,
    event: &EventHandle,
    other: Option<Entity>,
    rng: &mut StdRng,
    depth: usize,
) -> Result<(), EventError> {
    if depth > MAX_TRIGGER_DEPTH {
        return Err(EventError::TooDeep {
            identifier: std::sync::Arc::clone(&archetype.identifier),
        });
    }
    let mut outcome = EventOutcome::default();
    let mut scratch = Vec::new();
    {
        let facts = MobFacts {
            world,
            entity,
            other,
        };
        archetype.events.evaluate(
            event,
            &facts,
            &mut || rng.r#gen(),
            &mut outcome,
            &mut scratch,
        )?;
    }
    for effect in &outcome.effects {
        match *effect {
            EventEffect::AddGroup(group) => {
                queue_group_change(world, entity, GroupChange::Add(group.clone()))
                    .expect(SAME_DEFINITION);
            }
            EventEffect::RemoveGroup(group) => {
                queue_group_change(world, entity, GroupChange::Remove(group.clone()))
                    .expect(SAME_DEFINITION);
            }
            EventEffect::SetProperty(assignment) => {
                let mut molang = PropertyMolang::of(world, entity, rng);
                world
                    .get_mut::<ActorProperties>(entity)
                    .expect("every mob carries ActorProperties from spawn_mob")
                    .apply(assignment, &mut molang)?;
            }
            EventEffect::Action { binding, .. } => {
                archetype.actions[binding.0 as usize].run(world, entity);
            }
        }
    }
    let mut due = Vec::with_capacity(outcome.triggers.len());
    {
        let facts = MobFacts {
            world,
            entity,
            other,
        };
        for trigger in &outcome.triggers {
            if trigger.passes(&facts)? {
                match &trigger.event {
                    TriggerEvent::Internal(handle) => due.push(Ok(handle.clone())),
                    TriggerEvent::External(binding) => {
                        due.push(Err(archetype.block_events[binding.0 as usize]));
                    }
                }
            }
        }
    }
    for event in due {
        match event {
            Ok(handle) => {
                fire_inner(world, entity, archetype, &handle, other, rng, depth + 1)?;
            }
            Err(block_event) => block_event.fire(world, entity),
        }
    }
    Ok(())
}
