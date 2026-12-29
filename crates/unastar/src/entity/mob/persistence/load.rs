//! Restoring a mob from Bedrock actor NBT.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use zuri_nbt::{NBTTag, tag};

use crate::dimension::Dimension;
use crate::dimension::portal::passers::{self, CameThrough};
use crate::entity::components::{
    AirSupply, Health, OnGround, Projectile, Rotation, Tags, Velocity,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue, PropertyError};
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::components::spawn_entity::SpawnEntityTimers;
use crate::entity::mob::components::{
    BreathableConfig, Timer, TransformationConfig, TransformationDue,
};
use crate::entity::mob::interaction::bribe;
use crate::entity::mob::interaction::naming::show_name;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::life::anger::Angry;
use crate::entity::mob::state::{BreedCooldown, InLove, Persistent};
use crate::entity::mob::{MobKind, MobSpawnError, SpawnCause, derive_entity, spawn_mob};
use crate::entity::painting;
use crate::entity::spawning::{NaturalMob, SurfaceMob};
use crate::item::nbt::{WorldNbtError, read_world, without_storage_keys};
use crate::server::game::unpack_carried;

use super::loose::kept::Ages;
use super::save::{KeptTags, current_tick};
use super::{
    ABSORPTION_ATTRIBUTE, ActorIds, DIMENSION, FOLLOW_RANGE_ATTRIBUTE, HEALTH_ATTRIBUTE,
    KNOCKBACK_RESISTANCE_ATTRIBUTE, MobUniqueId, PORTAL_COOLDOWN, SPAWN_BONUS_MODIFIER, TIMER_AT,
    TIMER_FIRED, TIMER_REMAINING, TIMER_SPAN, TRANSFORMATION,
};
use crate::entity::mob::attributes::{FollowRange, KnockbackResistance};

/// Why stored actor NBT could not be turned back into a mob.
#[derive(Debug, thiserror::Error)]
pub enum ActorDecodeError {
    #[error("actor NBT: {0}")]
    Nbt(#[from] WorldNbtError),
    #[error("trailing bytes after the actor compound")]
    TrailingBytes,
    #[error("actor root is not a compound")]
    NotACompound,
    #[error("actor needs {kind} {name}")]
    MissingField {
        name: &'static str,
        kind: &'static str,
    },
    #[error("actor {name} is not {kind}")]
    WrongType {
        name: &'static str,
        kind: &'static str,
    },
    #[error("actor {name} is not a list of {len} Floats")]
    WrongFloatList { name: &'static str, len: usize },
    #[error("definition entry {0:?} has no +/- prefix")]
    UnprefixedDefinition(String),
    #[error("{identifier} has no component group {group}")]
    UnknownGroup { identifier: Arc<str>, group: String },
    #[error("property {name} has an unsupported tag type")]
    PropertyTag { name: String },
    #[error(transparent)]
    Property(#[from] PropertyError),
    #[error(transparent)]
    Gear(#[from] crate::entity::mob::gear::persist::GearDecodeError),
    #[error(transparent)]
    Pet(#[from] crate::entity::mob::life::pets::PetDecodeError),
    #[error("no painting {0:?} can hang there")]
    Painting(String),
    #[error("cannot spawn the actor: {0}")]
    Spawn(#[source] MobSpawnError),
    #[error("actor {0} is not finite")]
    NotFinite(&'static str),
    #[error("actor {0} is out of range")]
    OutOfRange(&'static str),
    #[error("actor {0} is no item this server knows")]
    UnknownItem(&'static str),
    #[error(transparent)]
    UnknownBlock(#[from] crate::registry::block::UnknownBlockState),
}

impl ActorDecodeError {
    /// The tag of the record whose value is the trouble, when the actor is better off
    /// without that value than not in the world ([`restore_in`]).
    fn bad_value(&self) -> Option<&'static str> {
        match self {
            // Without its composition it is another mob: a grown one, a wild one.
            Self::WrongType {
                name: "definitions",
                ..
            } => None,
            Self::WrongType { name, .. }
            | Self::WrongFloatList { name, .. }
            | Self::NotFinite(name)
            | Self::OutOfRange(name) => Some(name),
            // A pet would be nobody's for ever (`Pet`, decision 0082). What it carries (`Gear`, `UnknownItem`) and is made of (`UnknownBlock`)
            // would be lost with the next save.
            _ => None,
        }
    }
}

/// Read access to a decoded actor compound.
pub(super) struct Fields<'a>(pub(super) &'a HashMap<String, NBTTag>);

impl Fields<'_> {
    /// The tag `name` as `read` takes it, `None` without the tag.
    fn optional<'f, T>(
        &'f self,
        name: &'static str,
        kind: &'static str,
        read: impl FnOnce(&'f NBTTag) -> Option<T>,
    ) -> Result<Option<T>, ActorDecodeError> {
        let Some(value) = self.0.get(name) else {
            return Ok(None);
        };
        read(value)
            .map(Some)
            .ok_or(ActorDecodeError::WrongType { name, kind })
    }

    pub(super) fn byte(&self, name: &'static str) -> Result<Option<u8>, ActorDecodeError> {
        self.optional(name, "a Byte", |value| match value {
            NBTTag::Byte(value) => Some(value.0),
            _ => None,
        })
    }

    pub(super) fn short(&self, name: &'static str) -> Result<Option<i16>, ActorDecodeError> {
        self.optional(name, "a Short", |value| match value {
            NBTTag::Short(value) => Some(value.0),
            _ => None,
        })
    }

    pub(super) fn optional_long(
        &self,
        name: &'static str,
    ) -> Result<Option<i64>, ActorDecodeError> {
        self.optional(name, "a Long", |value| match value {
            NBTTag::Long(value) => Some(value.0),
            _ => None,
        })
    }

    pub(super) fn required_int(&self, name: &'static str) -> Result<i32, ActorDecodeError> {
        self.int(name)?
            .ok_or(ActorDecodeError::MissingField { name, kind: "Int" })
    }

    pub(super) fn float(&self, name: &'static str) -> Result<Option<f32>, ActorDecodeError> {
        let value = self.optional(name, "a Float", |value| match value {
            NBTTag::Float(value) => Some(value.0),
            _ => None,
        })?;
        match value {
            Some(value) if !value.is_finite() => Err(ActorDecodeError::NotFinite(name)),
            value => Ok(value),
        }
    }

    pub(super) fn compound(
        &self,
        name: &'static str,
    ) -> Result<Option<&tag::Compound>, ActorDecodeError> {
        self.optional(name, "a compound", |value| match value {
            NBTTag::Compound(value) => Some(value),
            _ => None,
        })
    }

    /// The `/tag` tags, in the order they were added.
    pub(super) fn tags(&self) -> Result<Vec<String>, ActorDecodeError> {
        let tags = self.optional("Tags", "a list", |value| match value {
            NBTTag::List(tags) => Some(&tags.0),
            _ => None,
        })?;
        tags.into_iter()
            .flatten()
            .map(|tag| match tag {
                NBTTag::String(tag) => Ok(tag.0.clone()),
                _ => Err(ActorDecodeError::WrongType {
                    name: "Tags",
                    kind: "a list of Strings",
                }),
            })
            .collect()
    }

    fn string(&self, name: &'static str) -> Result<&str, ActorDecodeError> {
        match self.0.get(name) {
            Some(NBTTag::String(value)) => Ok(&value.0),
            None => Err(ActorDecodeError::MissingField {
                name,
                kind: "String",
            }),
            Some(_) => Err(ActorDecodeError::WrongType {
                name,
                kind: "a String",
            }),
        }
    }

    fn long(&self, name: &'static str) -> Result<i64, ActorDecodeError> {
        match self.0.get(name) {
            Some(NBTTag::Long(value)) => Ok(value.0),
            None => Err(ActorDecodeError::MissingField { name, kind: "Long" }),
            Some(_) => Err(ActorDecodeError::WrongType {
                name,
                kind: "a Long",
            }),
        }
    }

    pub(super) fn int(&self, name: &'static str) -> Result<Option<i32>, ActorDecodeError> {
        match self.0.get(name) {
            None => Ok(None),
            Some(NBTTag::Int(value)) => Ok(Some(value.0)),
            Some(_) => Err(ActorDecodeError::WrongType {
                name,
                kind: "an Int",
            }),
        }
    }

    pub(super) fn flag(&self, name: &'static str) -> Result<bool, ActorDecodeError> {
        match self.0.get(name) {
            None => Ok(false),
            Some(NBTTag::Byte(value)) => Ok(value.0 != 0),
            Some(_) => Err(ActorDecodeError::WrongType {
                name,
                kind: "a Byte",
            }),
        }
    }

    fn floats<const N: usize>(
        &self,
        name: &'static str,
    ) -> Result<Option<[f32; N]>, ActorDecodeError> {
        let Some(tag) = self.0.get(name) else {
            return Ok(None);
        };
        let invalid = || ActorDecodeError::WrongFloatList { name, len: N };
        let NBTTag::List(values) = tag else {
            return Err(invalid());
        };
        if values.0.len() != N {
            return Err(invalid());
        }
        let mut out = [0.0; N];
        for (slot, value) in out.iter_mut().zip(&values.0) {
            let NBTTag::Float(value) = value else {
                return Err(invalid());
            };
            *slot = value.0;
        }
        if !out.iter().all(|value: &f32| value.is_finite()) {
            return Err(ActorDecodeError::NotFinite(name));
        }
        Ok(Some(out))
    }
}

/// Why a stored actor was not restored.
#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    /// A mob with this unique ID is already in the world.
    #[error("actor {0} is already loaded")]
    AlreadyLoaded(i64),
    /// The record is of an actor that went to another dimension.
    #[error("actor {0} is in another dimension")]
    Elsewhere(i64),
    /// The record is malformed or names an actor this server does not run.
    #[error(transparent)]
    Decode(#[from] ActorDecodeError),
}

/// Restore one mob from Bedrock actor NBT, whatever dimension it was in.
pub fn restore_mob(world: &mut World, nbt: &[u8]) -> Result<Entity, RestoreError> {
    restore_in(world, nbt, None)
}

/// [`restore_mob`] for a record a chunk of the current dimension lists: one of
/// an actor that lives in another dimension since is refused.
pub(super) fn restore_stored(world: &mut World, nbt: &[u8]) -> Result<Entity, RestoreError> {
    let here = Dimension::of(world);
    restore_in(world, nbt, Some(here))
}

/// One bad value costs that value and not the mob: it is taken out of the record, and
/// the mob made again without it. What a mob makes no sense without is missing then and
/// still refuses it, as does all that names things a save would lose:
///
/// - `identifier`, `UniqueID`, `Pos`, and `Motif` and the direction of a painting: it is
///   nothing, or nowhere;
/// - `definitions`, also with a group nobody knows: it would be another mob;
/// - its items, wrong or not known here;
/// - the owner of a pet;
/// - anything of a dropped item, an orb or a falling block, which are little else.
///
/// A refused record stays in its chunk as it is ([`super::restore_some_actors`]).
fn restore_in(
    world: &mut World,
    nbt: &[u8],
    only: Option<Dimension>,
) -> Result<Entity, RestoreError> {
    let nbt = without_storage_keys(nbt);
    let mut input = &nbt[..];
    let root = read_world(&mut input).map_err(ActorDecodeError::from)?;
    if !input.is_empty() {
        return Err(ActorDecodeError::TrailingBytes.into());
    }
    let NBTTag::Compound(mut root) = root else {
        return Err(ActorDecodeError::NotACompound.into());
    };
    loop {
        let error = match restore_record(world, &root, only) {
            Err(RestoreError::Decode(error)) => error,
            restored => return restored,
        };
        // Each round takes a tag away, so it ends.
        let loose = matches!(
            root.0.get("identifier"),
            Some(NBTTag::String(name)) if super::loose::is_loose(&name.0)
        );
        let bad = error
            .bad_value()
            .filter(|name| !loose && root.0.remove(*name).is_some());
        let Some(tag) = bad else {
            return Err(error.into());
        };
        tracing::warn!(%error, tag, "A stored actor comes back without one of its values");
    }
}

fn restore_record(
    world: &mut World,
    root: &tag::Compound,
    only: Option<Dimension>,
) -> Result<Entity, RestoreError> {
    let fields = Fields(&root.0);
    let identifier = fields.string("identifier")?;
    let unique_id = fields.long("UniqueID")?;
    if let (Some(here), Some(there)) = (only, fields.int(DIMENSION)?)
        && here.wire() != there
    {
        return Err(RestoreError::Elsewhere(unique_id));
    }
    world.init_resource::<ActorIds>();
    if world.resource::<ActorIds>().live.contains(&unique_id) {
        return Err(RestoreError::AlreadyLoaded(unique_id));
    }
    let [x, y, z] = fields
        .floats::<3>("Pos")?
        .ok_or(ActorDecodeError::MissingField {
            name: "Pos",
            kind: "list of 3 Floats",
        })?;
    let [yaw, pitch] = fields.floats::<2>("Rotation")?.unwrap_or_default();
    let motion = fields.floats::<3>("Motion")?.unwrap_or_default();
    let mut position = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
    if super::saved_at_origin(root) {
        position.y -= super::above_feet(identifier);
    }

    if identifier == crate::entity::mob::leash::knot::IDENTIFIER {
        return Ok(crate::entity::mob::leash::knot::restore(
            world, position, unique_id,
        ));
    }
    if identifier == painting::IDENTIFIER {
        let motif = fields.string("Motif")?;
        let direction = match fields.byte("Direction")? {
            Some(direction) => direction,
            None => {
                let missing = ActorDecodeError::MissingField {
                    name: "Direction",
                    kind: "Byte",
                };
                painting::other_direction(fields.byte("Dir")?.ok_or(missing)?)
            }
        };
        return painting::restore(world, position, direction, motif, unique_id)
            .ok_or_else(|| ActorDecodeError::Painting(motif.to_owned()).into());
    }
    let placed = super::loose::Placed {
        position,
        velocity: DVec3::from_array(motion.map(f64::from)),
        rotation: Rotation::new(yaw, pitch),
    };
    if let Some(actor) = super::loose::restore(world, identifier, &placed, &fields)? {
        world.entity_mut(actor).insert(MobUniqueId(unique_id));
        // Now, a few a tick: they may all have to be saved in one.
        super::loose::encode(world, actor, unique_id, Ages::Fresh);
        return Ok(actor);
    }
    let mob = spawn_mob(world, identifier, position, yaw, SpawnCause::Loaded)
        .map_err(ActorDecodeError::Spawn)?;
    match restore_state(world, mob, &fields, pitch, motion) {
        Ok(()) => {
            world
                .entity_mut(mob)
                .remove::<super::Restoring>()
                .insert(MobUniqueId(unique_id));
            if keeps_tags(world, mob) {
                let mut kept = KeptTags::of(&root.0);
                if world.get::<crate::entity::vehicle::Vehicle>(mob).is_some()
                    && let Some((table, seed)) = kept.loot()
                    && unpack_carried(world, mob, &table, seed)
                {
                    kept.forget_loot();
                }
                world.entity_mut(mob).insert(kept);
            }
            crate::entity::mob::ai::transport::restored(world, mob);
            crate::server::game::operator_blocks::minecart::restored(world, mob, &root.0);
            crate::entity::mob::raid::returned(world, mob, unique_id);
            // Viewers first see the restored state, not the spawn defaults.
            crate::entity::mob::net::network::record_spawn_state(world, mob, None);
            Ok(mob)
        }
        Err(error) => {
            world.despawn(mob);
            Err(error.into())
        }
    }
}

/// Whether the record of `mob` keeps what this server does not know: a boat's or
/// minecart's, an end crystal's and a shulker's. The first says what BDS runs and
/// this server does not. BDS's shulkers say nothing of their shell; what a crystal's says
/// beside [`super`]'s tags is not known.
fn keeps_tags(world: &World, mob: Entity) -> bool {
    let mob = world.entity(mob);
    mob.contains::<crate::entity::vehicle::Vehicle>()
        || mob.contains::<crate::entity::end_crystal::EndCrystal>()
        || mob.contains::<crate::entity::cushion::Cushion>()
        || mob.contains::<crate::entity::mob::life::shulker::Shell>()
}

/// Re-apply the saved composition and runtime state to a freshly spawned mob.
fn restore_state(
    world: &mut World,
    mob: Entity,
    fields: &Fields<'_>,
    pitch: f32,
    motion: [f32; 3],
) -> Result<(), ActorDecodeError> {
    let archetype = Arc::clone(&world.get::<MobKind>(mob).expect("spawn_mob makes mobs").0);
    match fields.0.get("definitions") {
        None => {}
        Some(NBTTag::List(entries)) => {
            for entry in &entries.0 {
                let NBTTag::String(entry) = entry else {
                    return Err(ActorDecodeError::WrongType {
                        name: "definitions",
                        kind: "a list of Strings",
                    });
                };
                let (added, name) = match entry.0.split_at_checked(1) {
                    Some(("+", name)) => (true, name),
                    Some(("-", name)) => (false, name),
                    _ => return Err(ActorDecodeError::UnprefixedDefinition(entry.0.clone())),
                };
                if name == &*archetype.identifier {
                    continue;
                }
                let group = archetype.definition.group(name).ok_or_else(|| {
                    ActorDecodeError::UnknownGroup {
                        identifier: Arc::clone(&archetype.identifier),
                        group: name.to_owned(),
                    }
                })?;
                let change = if added {
                    GroupChange::Add(group)
                } else {
                    GroupChange::Remove(group)
                };
                queue_group_change(world, mob, change)
                    .expect("the group comes from the mob's own definition");
            }
        }
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: "definitions",
                kind: "a list",
            });
        }
    }
    apply_pending_definitions(world);

    let attributes: &[NBTTag] = match fields.0.get("Attributes") {
        None => &[],
        Some(NBTTag::List(attributes)) => &attributes.0,
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: "Attributes",
                kind: "a list",
            });
        }
    };
    let attribute = |wanted: &str| {
        attributes.iter().find_map(|attribute| {
            let NBTTag::Compound(attribute) = attribute else {
                return None;
            };
            (Fields(&attribute.0).string("Name").ok()? == wanted).then_some(&attribute.0)
        })
    };
    let float = |compound: &HashMap<String, NBTTag>, name: &str| match compound.get(name) {
        Some(NBTTag::Float(value)) => Some(value.0),
        _ => None,
    };
    let health = attribute(HEALTH_ATTRIBUTE)
        .map(|attribute| (float(attribute, "Current"), float(attribute, "Max")));
    // A spawn bonus is the attribute's `RandomSpawnBonus` modifier with the
    // given operation; a record without it keeps none.
    let spawn_bonus = |name: &str, operation: i32| {
        attribute(name).and_then(|attribute| {
            let Some(NBTTag::List(modifiers)) = attribute.get("Modifiers") else {
                return None;
            };
            modifiers.0.iter().find_map(|modifier| {
                let NBTTag::Compound(modifier) = modifier else {
                    return None;
                };
                let named = matches!(
                    modifier.0.get("Name"),
                    Some(NBTTag::String(name)) if name.0 == SPAWN_BONUS_MODIFIER
                );
                let operates = matches!(
                    modifier.0.get("Operation"),
                    Some(NBTTag::Int(found)) if found.0 == operation
                );
                if named && operates {
                    float(&modifier.0, "Amount")
                } else {
                    None
                }
            })
        })
    };
    // The resistance is an addition to base 0, the follow range a
    // multiplier.
    let spawn_resistance = spawn_bonus(KNOCKBACK_RESISTANCE_ATTRIBUTE, 0);
    let follow_range_bonus = spawn_bonus(FOLLOW_RANGE_ATTRIBUTE, 2);
    let properties = match fields.0.get("properties") {
        None => None,
        Some(NBTTag::Compound(properties)) => Some(&properties.0),
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: "properties",
                kind: "a compound",
            });
        }
    };
    let persistent = fields.flag("Persistent")?;
    let tags = fields.tags()?;
    let custom_name = match fields.0.get("CustomName") {
        None => None,
        Some(_) => Some(fields.string("CustomName")?),
    };
    // BDS records of mobs on no lead name 0 or -1, no actor.
    let leasher = match fields.0.get("LeasherID") {
        None => None,
        Some(_) => Some(fields.long("LeasherID")?).filter(|id| !matches!(id, 0 | -1)),
    };
    let in_love = fields.int("InLove")?;
    let cooldown = fields.int("BreedCooldown")?;
    let age = fields.int("Age")?;
    let growth_paused = fields.flag("GrowthPaused")?;
    let on_ground = fields.flag("OnGround")?;
    let second_colour = fields.byte("Color2")?;
    let air = fields.short("Air")?;
    let timer = fields
        .int(TIMER_REMAINING)?
        .zip(fields.int(TIMER_SPAN)?)
        .filter(|(remaining, _)| *remaining >= 0);
    let timer_at = fields
        .optional_long(TIMER_AT)?
        .and_then(|at| u64::try_from(at).ok());
    let timer_fired = fields.flag(TIMER_FIRED)?;
    let shorn = fields.flag("Sheared")?;
    let angry = fields.flag("IsAngry")?;
    let name_shown = fields.flag("CustomNameVisible")?;
    let natural = fields.flag("NaturalSpawn")?;
    let surface = fields.flag("Surface")?;
    let transformation = fields.int(TRANSFORMATION)?;
    let color = match fields.0.get("Color") {
        None => None,
        Some(NBTTag::Byte(value)) => Some((i32::from(value.0) & 0xf) as u8),
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: "Color",
                kind: "a Byte",
            });
        }
    };

    let now = current_tick(world);
    let mut entity = world.entity_mut(mob);
    // The definition already set the bases; the record gives the bonuses.
    if let Some(resistance) = spawn_resistance {
        entity
            .entry::<KnockbackResistance>()
            .or_insert(KnockbackResistance::NONE)
            .get_mut()
            .spawn_bonus = Some(resistance);
    }
    if let Some(bonus) = follow_range_bonus {
        entity
            .entry::<FollowRange>()
            .or_insert(FollowRange::DEFAULT)
            .get_mut()
            .spawn_bonus = Some(bonus);
    }
    if let Some((current, max)) = health
        && let Some(mut component) = entity.get_mut::<Health>()
    {
        // A number no mob can have is none: it would be in every record from now on.
        if let Some(max) = max.filter(|max| max.is_finite() && *max >= 1.0) {
            component.max = max;
        }
        if let Some(current) = current.filter(|current| current.is_finite()) {
            component.current = current;
        }
        component.current = component.current.clamp(0.0, component.max);
    }
    if let Some(properties) = properties {
        let mut component = entity
            .get_mut::<ActorProperties>()
            .expect("every mob has properties");
        for (name, value) in properties {
            let value = match value {
                NBTTag::Byte(v) => NamedPropertyValue::Bool(v.0 != 0),
                NBTTag::Int(v) => NamedPropertyValue::Int(v.0),
                NBTTag::Float(v) => NamedPropertyValue::Float(v.0),
                NBTTag::String(v) => NamedPropertyValue::Enum(&v.0),
                _ => {
                    let error = ActorDecodeError::PropertyTag { name: name.clone() };
                    tracing::warn!(%error, "A stored actor comes back without a property");
                    continue;
                }
            };
            // A pack may have changed since: the others hold.
            if let Err(error) = component.set_named(name, value) {
                tracing::warn!(%error, name, "A stored actor comes back without a property");
            }
        }
    }
    if let Some(mut rotation) = entity.get_mut::<Rotation>() {
        rotation.pitch = pitch;
    }
    if let Some(mut velocity) = entity.get_mut::<Velocity>() {
        velocity.0 = DVec3::from_array(motion.map(f64::from));
    }
    // Its groups gave it a full supply.
    if let Some(air) = air
        && let Some(hurt_at) = entity
            .get::<BreathableConfig>()
            .map(|config| config.hurt_at)
        && let Some(mut supply) = entity.get_mut::<AirSupply>()
    {
        let most = supply.max_ticks.max(hurt_at);
        supply.current_ticks = i32::from(air).clamp(hurt_at, most);
    }
    if let Some(mut ground) = entity.get_mut::<OnGround>() {
        ground.0 = on_ground;
    }
    // The composition re-applied its colour group; a dyed colour overrides it.
    if let Some(colour) = color {
        crate::entity::mob::components::color::set_color(
            &mut entity,
            crate::entity::mob::components::color::ActorColor(colour),
        );
    }
    if let Some(colour) = second_colour.filter(|colour| *colour != 0)
        && let Some(mut metadata) = entity.get_mut::<EntityMetadata>()
    {
        // A tropical fish's pattern.
        metadata.set_byte(ids::COLOR_2_INDEX, (colour & 0xf) as i8);
    }
    if persistent {
        entity.insert(Persistent);
    }
    if let Some(name) = custom_name {
        crate::entity::mob::interaction::naming::set_custom_name(&mut entity, name);
    }
    if !tags.is_empty() {
        entity.insert(Tags(tags));
    }
    if let Some(ticks) = in_love.filter(|&ticks| ticks > 0) {
        entity.insert(InLove {
            until_tick: now + ticks as u64,
            player: None,
        });
    }
    if let Some(ticks) = cooldown.filter(|&ticks| ticks > 0) {
        entity.insert(BreedCooldown {
            until_tick: now + ticks as u64,
        });
    }
    // The ageable composition inserted a fresh growth state; overwrite it
    // with the saved one.
    if let Some(age) = age.filter(|&age| age <= 0)
        && entity.contains::<BabyAge>()
    {
        let remaining = u64::from(age.unsigned_abs());
        entity.insert(if growth_paused {
            BabyAge::Paused { remaining }
        } else {
            BabyAge::Growing {
                grow_tick: now + remaining,
            }
        });
    }
    if let Some(holder) = leasher {
        crate::entity::mob::leash::restore(world, mob, holder);
    }
    // The composition started its timer afresh; go on with the saved one.
    if let Some(at) = timer_at
        && let Some(mut timer) = world.get_mut::<Timer>(mob)
    {
        // A tick of the world, also in a structure that is loaded much later, or in a
        // younger world, where it waits (`docs/quirks/bds.md`).
        timer.deadline = at;
        timer.fired = timer_fired;
    } else if let Some((remaining, span_ticks)) = timer
        && let Some(mut timer) = world.get_mut::<Timer>(mob)
    {
        timer.deadline = now + u64::from(remaining.unsigned_abs());
        timer.span_ticks = span_ticks;
        timer.fired = timer_fired;
    }
    if let Some(remaining) = transformation
        && world.get::<TransformationConfig>(mob).is_some()
    {
        let due = now + u64::try_from(remaining).unwrap_or(0);
        world.entity_mut(mob).insert(TransformationDue(due));
    }
    if let Some(mut timers) = world.get_mut::<SpawnEntityTimers>(mob) {
        let legacy = match fields.0.get("SpawnTimer") {
            Some(NBTTag::Int(value)) => Some(value.0),
            _ => None,
        };
        timers.restore(fields.0.get("entries"), legacy, now);
    }
    crate::entity::mob::gear::persist::restore(world, mob, fields.0)?;
    let absorption = attribute(ABSORPTION_ATTRIBUTE).and_then(|found| float(found, "Current"));
    super::effects::restore(world, mob, fields.0, absorption.unwrap_or(0.0))?;
    if shorn {
        set_flag(&mut world.entity_mut(mob), actor_flags::SHEARED, true);
    }
    // Its anger began again with its groups, and shows only from the next tick on.
    if angry && world.get::<Angry>(mob).is_some() {
        set_flag(&mut world.entity_mut(mob), actor_flags::ANGRY, true);
    }
    if natural {
        world.entity_mut(mob).insert(NaturalMob);
    }
    if surface {
        world.entity_mut(mob).insert(SurfaceMob);
    }
    if name_shown {
        show_name(&mut world.entity_mut(mob));
    }
    crate::entity::mob::life::wild_records::restore(world, mob, fields.0)?;
    crate::entity::mob::armor_stand::restore(world, mob, fields.0)?;
    crate::entity::mob::life::allay::restore(world, mob, fields.0)?;
    crate::entity::mob::life::suspicion::restore(world, mob, fields.0)?;
    crate::entity::mob::trade::record::restore(world, mob, fields.0)?;
    crate::entity::mob::village::record::restore(world, mob, fields.0)?;
    crate::entity::mob::life::shore_records::restore(world, mob, fields.0)?;
    if let Some(ticks) = fields.int(bribe::BRIBE_TIME)? {
        bribe::restore(world, mob, ticks);
    }
    crate::entity::mob::ai::spell::restore(world, mob, fields.0)?;
    crate::entity::riding::persist::restore(world, mob, fields.0)?;
    // A projectile's owner is who threw it, a vex's the evoker that summoned it.
    let summoned = world
        .get::<crate::entity::mob::ai::spell::Summoner>(mob)
        .is_some();
    let projectile = world.get::<Projectile>(mob).is_some();
    if !projectile && !summoned {
        crate::entity::mob::life::pets::restore(world, mob, fields.0)?;
    }
    if let Some(ticks) = fields.int(PORTAL_COOLDOWN)?.filter(|ticks| *ticks > 0) {
        world.entity_mut(mob).insert(CameThrough {
            cooldown: ticks.unsigned_abs().min(passers::COOLDOWN),
            inside: true,
        });
    }
    if let Some(home) = fields.floats::<3>(crate::entity::mob::life::home::HOME)? {
        crate::entity::mob::life::home::restore(world, mob, home);
    }
    crate::entity::mob::boss::wither::record::restore(world, mob, fields.0)?;
    crate::entity::mob::mounts::stats::restore(world, mob, fields.0);
    crate::entity::mob::mounts::temper::restore(world, mob, fields.0);
    crate::entity::mob::npc::restore(world, mob, fields.0)?;
    crate::entity::dragon::record::restore(world, mob, fields.0)?;
    derive_entity(world, mob);
    if projectile {
        super::loose::projectile::restore(world, mob, fields)?;
    }
    Ok(())
}
