//! Throwing projectiles ([`launch`]) and their spawn-time derived state.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use thiserror::Error;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;
use unastar_data::item_components::Ammunition;

use super::{ProjectileConfig, ProjectileFlight, ThrowQueue};
use crate::entity::components::{
    GameMode, Health, HeldSlot, MainInventory, OffhandSlot, Position, Rotation, Velocity,
};
use crate::entity::definition::components::{PhysicsConfig, RawCollisionBox, ScaleConfig};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue, PropertyError};
use crate::entity::mob::constants::{
    CLIMATE_VARIANT_PROPERTY, THROW_SOUND, THROW_SOUND_AHEAD, THROW_SOUND_EYE_DROP,
    THROWN_EGG_ITEMS,
};
use crate::entity::mob::events::held_item;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::Exchanged;
use crate::entity::mob::{MobSpawnError, SpawnCause, spawn_mob};
use crate::entity::systems::physics::move_aabb;
use crate::registry::collision::Aabb;
use crate::registry::item::ItemEntry;
use crate::server::game::send_slot;
use crate::world::scoreboard::PlayerUniqueId;

/// Why a throw produced no projectile.
#[derive(Debug, Error)]
pub enum LaunchError {
    #[error("the thrower has no position or rotation")]
    NoThrowerPosition,
    #[error("spawning the projectile: {0}")]
    Spawn(#[source] MobSpawnError),
    #[error("{0} has no minecraft:projectile component")]
    NotProjectile(String),
    #[error("climate variant: {0}")]
    Climate(#[from] PropertyError),
}

/// The projectile actor and its climate variant label an item throws when
/// used, if it is a throwable item.
pub fn thrown_by(item: &str) -> Option<(ActorType, Option<&'static str>)> {
    let actor = match item {
        "minecraft:snowball" => Some(ActorType::Snowball),
        "minecraft:ender_pearl" => Some(ActorType::EnderPearl),
        "minecraft:experience_bottle" => Some(ActorType::XpBottle),
        "minecraft:splash_potion" => Some(ActorType::SplashPotion),
        "minecraft:lingering_potion" => Some(ActorType::LingeringPotion),
        "minecraft:wind_charge" => Some(ActorType::WindChargeProjectile),
        _ => None,
    };
    if let Some(actor) = actor {
        return Some((actor, None));
    }
    THROWN_EGG_ITEMS
        .iter()
        .find(|(name, _)| *name == item)
        .map(|(_, climate)| (ActorType::Egg, Some(*climate)))
}

/// Spawn-time derived state of a projectile actor (it has no living body):
/// invisible until its second flight tick, and the physics flags, scale and
/// collision box in its actor data. A free actor (a cloud, rocket or eye) is
/// visible from the start.
pub(crate) fn derive_projectile(world: &mut World, entity: Entity) {
    if world.get::<ProjectileConfig>(entity).is_some() {
        super::flight::set_invisible(world, entity, true);
    }
    let physics = world.get::<PhysicsConfig>(entity).copied();
    let scale = world.get::<ScaleConfig>(entity).map_or(1.0, |s| s.value);
    let (width, height) = world
        .get::<RawCollisionBox>(entity)
        .map_or((0.0, 0.0), |b| (b.width.max(0.0), b.height.max(0.0)));
    let id = entity;
    let mut entity = world.entity_mut(entity);
    let Some(mut flags) = entity.get_mut::<ActorFlags>() else {
        return;
    };
    for (flag, on) in [
        (
            actor_flags::HAS_GRAVITY,
            physics.is_some_and(|p| p.has_gravity),
        ),
        (
            actor_flags::HAS_COLLISION,
            physics.is_some_and(|p| p.has_collision),
        ),
    ] {
        flags.update(flag, on).expect("catalogue flag index");
    }
    let words = *flags.snapshot().words();
    let Some(mut metadata) = entity.get_mut::<EntityMetadata>() else {
        return;
    };
    metadata.set_long(ids::RESERVED_0, words[0] as i64);
    metadata.set_long(ids::RESERVED_092, words[1] as i64);
    metadata.set_float(ids::RESERVED_038, scale);
    metadata.set_float(ids::RESERVED_053, width * scale);
    metadata.set_float(ids::RESERVED_054, height * scale);
    if world
        .get::<crate::entity::mob::MobKind>(id)
        .is_some_and(|kind| kind.0.actor_type == Some(ActorType::FireworksRocket))
    {
        super::firework::fit_summoned(world, id);
    }
}

/// System (exclusive, `PacketApplySet`): throw the held item of every
/// queued player. Outside creative one item is used up.
pub fn apply_throws(world: &mut World) {
    let Some(mut queue) = world.get_resource_mut::<ThrowQueue>() else {
        return;
    };
    let players = std::mem::take(&mut queue.0);
    for player in players {
        throw_held(world, player);
    }
}

/// Throw the held item. Measured on BDS 1.26.51 (capture of
/// `tools/bds-sweep/scripts/throwables.txt`): an item with a use cooldown
/// (`minecraft:cooldown`: the ender pearl 20 ticks, the wind charge 10)
/// starts it and is not thrown while it runs; the projectile carries a
/// potion's data value as its aux value.
fn throw_held(world: &mut World, player: Entity) {
    let Some(stack) = held_item(world, player).cloned() else {
        return;
    };
    let Some((actor, climate)) = thrown_by(stack.item_id()) else {
        throw_pack_item(world, player, &stack, 1.0);
        return;
    };
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    if mode == GameMode::Spectator || world.get::<Health>(player).is_some_and(Health::is_dead) {
        return;
    }
    // An actor this server cannot spawn yet is not thrown, and the item is
    // kept.
    if world
        .get_resource::<crate::entity::mob::MobRegistry>()
        .is_some_and(|registry| registry.get(actor.name()).is_none())
    {
        warn!(
            actor = actor.name(),
            "Throwing an actor that cannot spawn yet"
        );
        return;
    }
    if actor == ActorType::EnderPearl && super::pearl::has_enough(world, player) {
        return;
    }
    let cooldown = stack
        .item()
        .and_then(crate::item::cooldown::cooldown)
        .filter(|cooldown| !cooldown.attack)
        .or_else(|| (actor == ActorType::EnderPearl).then(super::pearl::cooldown));
    if let Some(cooldown) = &cooldown {
        if crate::item::cooldown::cooling(world, player, &cooldown.category) {
            return;
        }
        crate::item::cooldown::start(world, player, cooldown);
    }
    use_one_up(world, player, mode);
    let potion = matches!(actor, ActorType::SplashPotion | ActorType::LingeringPotion)
        .then_some(stack.damage);
    match launch(world, player, actor, climate) {
        Ok(projectile) => {
            if let Some(potion) = potion {
                set_potion(world, projectile, potion);
                name_thrower(world, projectile, player);
            }
            if actor == ActorType::LingeringPotion {
                super::cloud::mark_lingering(world, projectile);
            }
            if let Some(throwable) = stack
                .item()
                .and_then(|item| item.components().throwable.as_ref())
            {
                super::wind::throw(world, projectile, throwable, super::wind::HAND_DROP);
                name_thrower(world, projectile, player);
            }
        }
        Err(error) => warn!(%error, actor = actor.name(), "Throwing a projectile failed"),
    }
}

/// One of the held items is gone, but in creative.
fn use_one_up(world: &mut World, player: Entity, mode: GameMode) {
    if mode == GameMode::Creative {
        return;
    }
    let Some(slot) = world.get::<HeldSlot>(player).map(|s| usize::from(s.0)) else {
        return;
    };
    let used = world
        .get_mut::<MainInventory>(player)
        .and_then(|mut inventory| {
            let held = inventory.0.item_mut(slot)?;
            *held = held.grow(-1);
            Some(held.clone())
        });
    if let Some(stack) = used {
        send_slot(world, player, slot, &stack);
    }
}

/// The arrow, as an item and as an entity.
const ARROW: &str = "minecraft:arrow";
/// What a bow drawn whole shoots with, in blocks per tick.
pub(crate) const BOW_SPEED: f64 = 3.0;

/// The entity an item of a pack throws: that of its `minecraft:projectile`, if it has
/// `minecraft:throwable` too.
pub fn thrown_by_pack_item(item: &ItemEntry) -> Option<&str> {
    let components = item.components();
    components.throwable.as_ref()?;
    let projectile = components.projectile.as_ref()?;
    item.is_new().then_some(&*projectile.projectile_entity)
}

/// [`throw_held`] for an item of a pack. It flies as the wind charge does, the one
/// measured item that is thrown by its components (provisional). The item is kept when
/// nothing comes of it. `drawn` is the share of its power it is thrown with.
fn throw_pack_item(world: &mut World, player: Entity, stack: &crate::item::ItemStack, drawn: f64) {
    let Some(item) = stack.item() else { return };
    let Some(reference) = thrown_by_pack_item(item)
        .and_then(|name| name.parse::<crate::entity::mob::ActorReference>().ok())
    else {
        return;
    };
    if !may_fly(world, player, &reference.identifier) {
        return;
    }
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    if mode == GameMode::Spectator || world.get::<Health>(player).is_some_and(Health::is_dead) {
        return;
    }
    let cooldown = crate::item::cooldown::cooldown(item).filter(|cooldown| !cooldown.attack);
    if let Some(cooldown) = &cooldown
        && crate::item::cooldown::cooling(world, player, &cooldown.category)
    {
        return;
    }
    let spec = LaunchSpec::default();
    let projectile = match launch_named(world, player, &reference.identifier, None, spec) {
        Ok(projectile) => projectile,
        Err(error) => {
            // A client may ask for this every tick.
            tracing::debug!(%error, item = stack.item_id(), "Throwing an item of a pack failed");
            return;
        }
    };
    if let Some(cooldown) = &cooldown {
        crate::item::cooldown::start(world, player, cooldown);
    }
    use_one_up(world, player, mode);
    if let Some(throwable) = &item.components().throwable {
        let power = throwable.launch_power_scale.unwrap_or(1.0) * drawn as f32;
        let most = throwable.max_launch_power.unwrap_or(f32::INFINITY);
        let throwable = unastar_data::item_components::Throwable {
            launch_power_scale: Some(power.min(most).max(0.0)),
            ..throwable.clone()
        };
        super::wind::throw(world, projectile, &throwable, super::wind::HAND_DROP);
        name_thrower(world, projectile, player);
    }
}

/// Whether `name` is a projectile, and `player` may have one more out: it may be a pearl
/// by its definition.
fn may_fly(world: &World, player: Entity, name: &str) -> bool {
    let registry = world.get_resource::<crate::entity::mob::MobRegistry>();
    let archetype = registry.and_then(|registry| registry.get(name));
    archetype.is_some_and(|archetype| archetype.projectile)
        && !super::pearl::has_enough(world, player)
}

/// How an item of a pack is drawn: seconds until it does anything and until it is drawn
/// whole, and whether its power grows until then.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Draw {
    least: f32,
    whole: f32,
    grows: bool,
}

/// `None` for an item that is not drawn: not of a pack, thrown at once, or none that
/// throws or shoots.
fn draw_of(item: &ItemEntry) -> Option<Draw> {
    let components = item.components();
    let draw = match (&components.shooter, &components.throwable) {
        (Some(shooter), _) if !shooter.charge_on_draw => Draw {
            least: 0.0,
            whole: shooter.max_draw_duration,
            grows: shooter.scale_power_by_draw_duration,
        },
        (None, Some(throwable)) if components.projectile.is_some() => Draw {
            least: throwable.min_draw_duration.unwrap_or(0.0),
            whole: throwable.max_draw_duration.unwrap_or(0.0),
            grows: throwable.scale_power_by_draw_duration.unwrap_or(false),
        },
        _ => return None,
    };
    let drawn = components.shooter.is_some() || draw.least > 0.0 || draw.whole > 0.0;
    (drawn && item.is_new()).then_some(draw)
}

/// Whether an item of a pack is drawn, and thrown or shot when it is let go.
pub(crate) fn is_drawn(item: &ItemEntry) -> bool {
    draw_of(item).is_some()
}

/// `player` lets go of an item of a pack it drew for `ticks`: it is thrown, or shoots
/// the first ammunition the player has. Nothing is used up when nothing flies.
/// Provisional but for what the components are said to mean: that the power grows evenly,
/// and that ammunition flies with the power of its own definition, an arrow with a bow's.
pub(crate) fn let_go(
    world: &mut World,
    player: Entity,
    stack: &crate::item::ItemStack,
    ticks: u64,
) {
    let Some((item, draw)) = stack.item().and_then(|item| Some((item, draw_of(item)?))) else {
        return;
    };
    let seconds = ticks as f32 / crate::entity::mob::constants::TICKS_PER_SECOND;
    if seconds < draw.least {
        return;
    }
    let share = if draw.whole > 0.0 {
        (seconds / draw.whole).min(1.0)
    } else {
        1.0
    };
    let power = if draw.grows { f64::from(share) } else { 1.0 };
    let Some(shooter) = &item.components().shooter else {
        throw_pack_item(world, player, stack, power);
        return;
    };
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    let creative = mode == GameMode::Creative;
    let found = shooter
        .ammunition
        .iter()
        .find_map(|kind| ammunition(world, player, kind, creative));
    let Some((slot, ammo)) = found else { return };
    let Some(ammo_item) = ammo.item() else { return };
    let is_arrow = ammo.item_id() == ARROW;
    let projectile = ammo_item.components().projectile.as_ref();
    let name = match projectile {
        Some(projectile) => projectile.projectile_entity.clone(),
        None if is_arrow => ARROW.to_owned(),
        None => return,
    };
    let Ok(reference) = name.parse::<crate::entity::mob::ActorReference>() else {
        return;
    };
    if !may_fly(world, player, &reference.identifier) {
        return;
    }
    let least = projectile.and_then(|projectile| projectile.minimum_critical_power);
    let spec = LaunchSpec {
        speed: is_arrow.then_some(BOW_SPEED * power),
        critical: f64::from(least.unwrap_or(1.0)) <= power && (is_arrow || least.is_some()),
        // As a bow's arrow: what was used up can be picked up again.
        item: (is_arrow && !creative).then(|| ammo.clone().with_count(1).with_net_id(0)),
        throw_sound: false,
        ..LaunchSpec::default()
    };
    let shot = match launch_named(world, player, &reference.identifier, None, spec) {
        Ok(shot) => shot,
        Err(error) => {
            tracing::debug!(%error, item = stack.item_id(), "Shooting an item of a pack failed");
            return;
        }
    };
    if !is_arrow && let Some(mut velocity) = world.get_mut::<Velocity>(shot) {
        velocity.0 *= power;
    }
    if creative {
        return;
    }
    match slot {
        AmmunitionSlot::Offhand => {
            if let Some(mut offhand) = world.get_mut::<OffhandSlot>(player) {
                offhand.0 = offhand.0.grow(-1);
            }
            crate::server::game::inventory::resync_inventory(world, player);
        }
        AmmunitionSlot::Main(slot) => {
            let left = world
                .get_mut::<MainInventory>(player)
                .and_then(|mut inventory| {
                    let held = inventory.0.item_mut(slot)?;
                    *held = held.grow(-1);
                    Some(held.clone())
                });
            if let Some(left) = left {
                send_slot(world, player, slot, &left);
            }
        }
        AmmunitionSlot::None => {}
    }
}

/// Where ammunition is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AmmunitionSlot {
    Offhand,
    Main(usize),
    /// Creative players need none.
    None,
}

/// The first stack of `kind` `player` has where it may be taken from.
fn ammunition(
    world: &World,
    player: Entity,
    kind: &Ammunition,
    creative: bool,
) -> Option<(AmmunitionSlot, crate::item::ItemStack)> {
    let name = super::config::namespaced(kind.item.name());
    let is_it = |stack: &&crate::item::ItemStack| !stack.is_empty() && stack.item_id() == &*name;
    let offhand = world.get::<OffhandSlot>(player).map(|offhand| &offhand.0);
    if let Some(stack) = offhand.filter(is_it).filter(|_| kind.use_offhand) {
        return Some((AmmunitionSlot::Offhand, stack.clone()));
    }
    if kind.search_inventory
        && let Some(inventory) = world.get::<MainInventory>(player)
    {
        let mut stacks = inventory.0.slots().iter().enumerate();
        if let Some((slot, stack)) = stacks.find(|(_, stack)| is_it(stack)) {
            return Some((AmmunitionSlot::Main(slot), stack.clone()));
        }
    }
    let made = (creative && kind.use_in_creative)
        .then(|| crate::server::game::world_stack(world, &name, 1))
        .flatten()?;
    Some((AmmunitionSlot::None, made))
}

/// The potion a thrown potion carries: its aux value actor data.
pub(crate) fn set_potion(world: &mut World, projectile: Entity, potion: i16) {
    let mut entity = world.entity_mut(projectile);
    entity.insert(super::ProjectilePotion(potion));
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_short(ids::AUX_VALUE_DATA, potion);
    }
}

/// The thrower as a projectile's owner in its actor data: BDS 1.26.51 names it
/// on thrown potions and wind charges, not on pearls, snowballs, eggs and
/// experience bottles (throwables capture).
fn name_thrower(world: &mut World, projectile: Entity, thrower: Entity) {
    let Some(id) = world
        .get::<crate::entity::components::RuntimeEntityId>(thrower)
        .map(|id| id.0)
    else {
        return;
    };
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(projectile) {
        metadata.set_long(ids::OWNER, id);
    }
}

/// The unit view vector of a rotation (degrees; Bedrock yaw/pitch).
pub(crate) fn view_direction(yaw: f32, pitch: f32) -> DVec3 {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    DVec3::new(
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    )
}

/// The rotation a projectile faces when flying along `velocity`.
pub fn heading(velocity: DVec3) -> (f32, f32) {
    let horizontal = velocity.x.hypot(velocity.z);
    (
        velocity.x.atan2(velocity.z).to_degrees() as f32,
        velocity.y.atan2(horizontal).to_degrees() as f32,
    )
}

/// How an item launches a projectile, beyond the definition's rules.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchSpec {
    /// Launch speed in blocks per tick instead of the definition's `power`.
    pub speed: Option<f64>,
    /// Spread: each axis of the unit launch direction gets a gaussian times
    /// `0.0172275 × inaccuracy` (public reference, unmeasured).
    pub inaccuracy: f64,
    /// A critical shot (fully drawn bow, crossbow).
    pub critical: bool,
    /// The item a player gets back from the stuck projectile.
    pub item: Option<crate::item::ItemStack>,
    /// Degrees the shot is turned from the thrower's view (Multishot).
    pub yaw: f32,
    /// A tipped arrow's aux value.
    pub potion: Option<u8>,
    /// What the weapon's enchantments give the arrow.
    pub enchants: Option<super::enchanted::ArrowEnchants>,
    /// Play the definition's throw sound (throwables); shooters play their
    /// own.
    pub throw_sound: bool,
}

impl Default for LaunchSpec {
    fn default() -> Self {
        Self {
            speed: None,
            inaccuracy: 0.0,
            critical: false,
            item: None,
            yaw: 0.0,
            potion: None,
            enchants: None,
            throw_sound: true,
        }
    }
}

/// A standard normal sample (Box-Muller).
pub(crate) fn gaussian(rng: &mut impl rand::Rng) -> f64 {
    let u: f64 = rng.r#gen::<f64>().max(f64::MIN_POSITIVE);
    let v: f64 = rng.r#gen();
    (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
}

/// The spread of an arrow a dispenser shoots, as [`LaunchSpec::inaccuracy`]:
/// 23 arrows on BDS 1.26.51 (`mob/ai/testdata/bds-1.26.51-enderman.json`)
/// flew at 1.11 blocks per tick along the facing on average (the arrow's
/// `power` is 1.1) with a standard deviation of 0.12 on every axis. A snowball
/// has none (`mob/net/testdata/bds-1.26.51-replication.json`).
const DISPENSED_ARROW_INACCURACY: f64 = 6.0;
/// A dispenser aims this much above its facing, a unit vector.
const DISPENSED_LIFT: f64 = 0.1;

/// Launch the projectile a dispenser makes of one `item`, from `start` along
/// the unit vector `facing` at the projectile's own speed. `Ok(None)` for an
/// item dispensers do not launch (an ender pearl drops as an item).
pub(crate) fn launch_dispensed(
    world: &mut World,
    item: &crate::item::ItemStack,
    start: DVec3,
    facing: DVec3,
) -> Result<Option<Entity>, LaunchError> {
    let is_arrow = item.item_id() == "minecraft:arrow";
    // A fire charge flies as a blaze's fireball does (public reference).
    let is_charge = item.item_id() == "minecraft:fire_charge";
    let launched = if is_arrow {
        Some((ActorType::Arrow, None))
    } else if is_charge {
        Some((ActorType::SmallFireball, None))
    } else {
        thrown_by(item.item_id()).filter(|(actor, _)| *actor != ActorType::EnderPearl)
    };
    let Some((actor, climate)) = launched else {
        return Ok(None);
    };
    let projectile = spawn_mob(world, actor.name(), start, 0.0, SpawnCause::Spawned)
        .map_err(LaunchError::Spawn)?;
    let Some(power) = world
        .get::<ProjectileConfig>(projectile)
        .map(|config| config.0.power)
    else {
        world.despawn(projectile);
        return Err(LaunchError::NotProjectile(actor.name().into()));
    };
    if let Some(climate) = climate
        && let Some(mut properties) = world.get_mut::<ActorProperties>(projectile)
        && let Err(error) =
            properties.set_named(CLIMATE_VARIANT_PROPERTY, NamedPropertyValue::Enum(climate))
    {
        world.despawn(projectile);
        return Err(LaunchError::Climate(error));
    }
    // Nothing pulls a fireball down again.
    let lift = if is_charge { 0.0 } else { DISPENSED_LIFT };
    let mut direction = (facing + DVec3::Y * lift).normalize();
    if is_arrow {
        let rng = &mut world
            .get_resource_or_init::<crate::entity::EntityRandom>()
            .0;
        let spread = 0.0172275 * DISPENSED_ARROW_INACCURACY;
        direction += DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * spread;
    }
    let velocity = direction * power;
    let (yaw, pitch) = heading(velocity);
    let mut entity = world.entity_mut(projectile);
    entity.insert((
        Position(start),
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
    ));
    if is_arrow {
        entity.insert(super::ProjectileItem(
            item.clone().with_count(1).with_net_id(0),
        ));
        // A tipped arrow's data value is its aux value.
        if let Some(aux) = u8::try_from(item.damage).ok().filter(|aux| *aux != 0) {
            entity.insert(super::ArrowPotion(aux));
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_byte(ids::CUSTOM_DISPLAY, aux as i8);
            }
        }
    }
    if matches!(actor, ActorType::SplashPotion | ActorType::LingeringPotion) {
        set_potion(world, projectile, item.damage);
    }
    if actor == ActorType::LingeringPotion {
        super::cloud::mark_lingering(world, projectile);
    }
    // Its first viewers see it as launched, not as `spawn_mob` placed it.
    crate::entity::mob::net::network::record_spawn_state(world, projectile, Some(false));
    if let Some(throwable) = item
        .item()
        .and_then(|item| item.components().throwable.as_ref())
    {
        super::wind::throw(world, projectile, throwable, 0.0);
    }
    Ok(Some(projectile))
}

/// Throw a new `actor` projectile from `thrower` (a player: its `Position`
/// is the eye), optionally setting its climate variant.
pub fn launch(
    world: &mut World,
    thrower: Entity,
    actor: ActorType,
    climate: Option<&str>,
) -> Result<Entity, LaunchError> {
    launch_with(world, thrower, actor, climate, LaunchSpec::default())
}

/// [`launch`] with an item's launch speed, spread, critical flag and
/// returned item.
pub fn launch_with(
    world: &mut World,
    thrower: Entity,
    actor: ActorType,
    climate: Option<&str>,
    spec: LaunchSpec,
) -> Result<Entity, LaunchError> {
    launch_named(world, thrower, actor.name(), climate, spec)
}

/// [`launch_with`] for an actor of any name.
fn launch_named(
    world: &mut World,
    thrower: Entity,
    actor: &str,
    climate: Option<&str>,
    spec: LaunchSpec,
) -> Result<Entity, LaunchError> {
    let (Some(eye), Some(look)) = (
        world.get::<Position>(thrower).map(|p| p.0),
        world.get::<Rotation>(thrower).copied(),
    ) else {
        return Err(LaunchError::NoThrowerPosition);
    };
    let projectile =
        spawn_mob(world, actor, eye, look.yaw, SpawnCause::Spawned).map_err(LaunchError::Spawn)?;
    let Some(rules) = world
        .get::<ProjectileConfig>(projectile)
        .map(|c| Arc::clone(&c.0))
    else {
        world.despawn(projectile);
        return Err(LaunchError::NotProjectile(actor.into()));
    };
    if let Some(climate) = climate
        && let Some(mut properties) = world.get_mut::<ActorProperties>(projectile)
        && let Err(error) =
            properties.set_named(CLIMATE_VARIANT_PROPERTY, NamedPropertyValue::Enum(climate))
    {
        world.despawn(projectile);
        return Err(LaunchError::Climate(error));
    }
    let mut feet = eye;
    if rules.offset != DVec3::ZERO {
        let (sin, cos) = f64::from(look.yaw).to_radians().sin_cos();
        let offset = DVec3::new(
            rules.offset.x * cos - rules.offset.z * sin,
            rules.offset.y,
            rules.offset.x * sin + rules.offset.z * cos,
        );
        let (width, height) = world
            .get::<RawCollisionBox>(projectile)
            .map_or((0.0, 0.0), |b| (f64::from(b.width), f64::from(b.height)));
        let moved = move_aabb(
            world,
            Aabb::from_feet(feet, width, height),
            offset,
            0.0,
            false,
        );
        feet = moved.aabb.feet();
    }
    let pitch = look.pitch + rules.angle_offset * f64::from(look.pitch).to_radians().cos() as f32;
    let mut direction = view_direction(look.yaw + spec.yaw, pitch);
    direction /= direction.length().max(0.001);
    if spec.inaccuracy > 0.0 {
        let rng = &mut world
            .get_resource_or_init::<crate::entity::EntityRandom>()
            .0;
        let spread = 0.0172275 * spec.inaccuracy;
        direction += DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * spread;
    }
    let velocity = direction * spec.speed.unwrap_or(rules.power);
    let (yaw, pitch) = heading(velocity);
    if feet != eye {
        // It turned invisible where it spawned; BDS plays that sound where
        // it is launched from.
        let half = world
            .get::<RawCollisionBox>(projectile)
            .map_or(0.0, |b| f64::from(b.height.max(0.0)) / 2.0);
        crate::entity::mob::net::sound::move_synced_sounds(
            world,
            projectile,
            feet + DVec3::Y * half,
        );
    }
    let pearl_thrower = world
        .get::<PlayerUniqueId>(thrower)
        .copied()
        .filter(|_| rules.teleport_owner);
    let mut entity = world.entity_mut(projectile);
    // A projectile's head yaw stays 0 (its BDS 1.26.51 `AddActor`).
    entity.insert((
        Position(feet),
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
    ));
    if let Some(mut flight) = entity.get_mut::<ProjectileFlight>() {
        flight.critical = spec.critical;
    }
    super::own(world, projectile, thrower);
    let mut entity = world.entity_mut(projectile);
    if let Some(item) = spec.item {
        entity.insert(super::ProjectileItem(item));
    }
    // The pearl left the thrower's inventory: a save has it on one side.
    if let Some(player) = pearl_thrower {
        entity.insert((super::pearl::Pearl::thrown_by(player), Exchanged));
    }
    if let Some(potion) = spec.potion {
        // As a mob's tipped shot carries it (`mob::combat::ranged`).
        entity.insert(super::ArrowPotion(potion));
        if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
            metadata.set_byte(ids::CUSTOM_DISPLAY, potion as i8);
        }
    }
    let flaming = spec
        .enchants
        .as_ref()
        .is_some_and(|enchants| enchants.flame);
    if let Some(enchants) = spec.enchants {
        entity.insert(enchants);
    }
    if spec.critical
        && let Some(mut flags) = entity.get_mut::<ActorFlags>()
    {
        flags
            .update(actor_flags::CRITICAL, true)
            .expect("catalogue flag index");
        let words = *flags.snapshot().words();
        if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
            metadata.set_long(ids::RESERVED_0, words[0] as i64);
        }
    }
    if flaming {
        super::enchanted::show_fire(world, projectile, true);
    }
    if spec.throw_sound {
        hear_throw(world, thrower, eye, look.yaw);
    }
    // Its first viewers see it as launched, not as `spawn_mob` placed it.
    crate::entity::mob::net::network::record_spawn_state(world, projectile, Some(false));
    Ok(projectile)
}

/// The sound of `thrower`, with its eyes at `eye` and turned to `yaw`, throwing.
pub(super) fn hear_throw(world: &World, thrower: Entity, eye: DVec3, yaw: f32) {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let ahead = DVec3::new(-sin, 0.0, cos) * THROW_SOUND_AHEAD;
    let at = eye - DVec3::Y * THROW_SOUND_EYE_DROP + ahead;
    play_level_sound(world, Some(thrower), at, THROW_SOUND, -1);
}
