//! `minecraft:dash_action`: a steered mount (the camels) leaps ahead.
//!
//! Everything a dash does comes from the server's copy of the mount: its
//! speed, its yaw, whether it stands and when it dashed last. A rider only
//! asks for one, with a power the server measured itself ([`dash`]). While the
//! mount cannot dash again it shows `HAS_DASH_COOLDOWN`, from which the client
//! draws the dash and its bar; when it can, viewers hear `dash_ready`.
//!
//! Provisional: the horizontal momentum is a multiple of the mount's movement
//! speed and the vertical one a speed (20 x 0.09 and 0.6 blocks a tick for the
//! camel), as Java Edition's camel dash is built, both added to the motion the
//! mount has and scaled by the power.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;

use super::{Riding, mount_of, riders_of};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{OnGround, PhysicsBody, Player, Position, Rotation, Velocity};
use crate::entity::definition::attributes::ActorAttributes;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::components::DashConfig;
use crate::entity::mob::mounts::steer::{Driving, driver};
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::entity::systems::physics::living_liquid;
use crate::registry::collision::Aabb;

const READY_SOUND: &str = "dash_ready";

/// The mount dashes no more until this tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct DashCooldown {
    pub(crate) until_tick: u64,
}

impl DashCooldown {
    /// The tick from which a held jump key charges the next dash: 54 after the
    /// one before, a tick before the mount may dash. BDS 1.26.51's camel asked
    /// every 12 ticks dashed 60 ticks later with six inputs' worth
    /// (`technical/camel.json`).
    pub fn charges_from(&self) -> u64 {
        self.until_tick.saturating_sub(1)
    }
}

/// `mount` dashes with `power` (0 to 1) if it can now. Returns whether it did.
pub fn dash(world: &mut World, mount: Entity, power: f32) -> bool {
    let Some(config) = world.get::<DashConfig>(mount).copied() else {
        return false;
    };
    if power <= 0.0
        || world.get::<DashCooldown>(mount).is_some()
        || world.get::<Dead>(mount).is_some()
        || !has_footing(world, mount, &config)
    {
        return false;
    }
    let Some(push) = push(world, mount, &config) else {
        return false;
    };
    let until_tick = world.resource::<TickCounter>().current + config.cooldown;
    let mut mount = world.entity_mut(mount);
    if let Some(mut velocity) = mount.get_mut::<Velocity>() {
        velocity.0 += push * f64::from(power.min(1.0));
    }
    mount.insert(DashCooldown { until_tick });
    set_flag(&mut mount, actor_flags::HAS_DASH_COOLDOWN, true);
    true
}

/// System (exclusive, after the riders' inputs were heard): a driver that let
/// go of the jump key this tick dashes with the charge the server counted
/// (`mob::mounts::steer`). One that cannot dash now loses it.
pub fn dash_on_release(
    world: &mut World,
    drivers: &mut QueryState<(Entity, &Driving), With<Riding>>,
    mut released: Local<Vec<(Entity, f32)>>,
) {
    let now = world.resource::<TickCounter>().current;
    released.extend(drivers.iter(world).filter_map(|(player, driving)| {
        let (_, share) = driving.released.filter(|(tick, _)| *tick == now)?;
        let mount = mount_of(world, player)?;
        (driver(world, mount) == Some(player)).then_some((mount, share))
    }));
    for (mount, share) in released.drain(..) {
        dash(world, mount, share);
    }
}

/// Whether the mount stands on something or is in a water it dashes in.
fn has_footing(world: &World, mount: Entity, config: &DashConfig) -> bool {
    let (Some(position), Some(body)) = (
        world.get::<Position>(mount),
        world.get::<PhysicsBody>(mount),
    ) else {
        return false;
    };
    match living_liquid(world, Aabb::from_feet(position.0, body.width, body.height)) {
        Some(_) => config.underwater,
        None => world.get::<OnGround>(mount).is_some_and(|on| on.0),
    }
}

/// The motion a dash of full power adds, in blocks a tick.
fn push(world: &World, mount: Entity, config: &DashConfig) -> Option<DVec3> {
    let kind = world.get::<MobKind>(mount)?;
    let speed = world
        .get::<ActorAttributes>(mount)?
        .get(kind.0.movement_attribute.as_ref()?)
        .ok()?
        .current;
    let ahead = config.horizontal * f64::from(speed);
    let view = if config.along_view {
        *riders_of(world, mount)
            .iter()
            .filter(|rider| world.get::<Player>(**rider).is_some())
            .find_map(|rider| world.get::<Rotation>(*rider))?
    } else {
        Rotation {
            pitch: 0.0,
            ..*world.get::<Rotation>(mount)?
        }
    };
    let (yaw_sin, yaw_cos) = f64::from(view.yaw).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = f64::from(view.pitch).to_radians().sin_cos();
    let direction = DVec3::new(-yaw_sin * pitch_cos, -pitch_sin, yaw_cos * pitch_cos);
    Some(direction * ahead + DVec3::Y * config.vertical)
}

/// System (exclusive, `EntityLogicSet`): mounts whose cooldown is over can
/// dash again, and are heard. Visits only mounts that dashed.
pub fn end_dash_cooldowns(
    world: &mut World,
    dashed: &mut QueryState<(Entity, &DashCooldown)>,
    mut ready: Local<Vec<Entity>>,
) {
    let now = world.resource::<TickCounter>().current;
    ready.extend(
        dashed
            .iter(world)
            .filter(|(_, cooldown)| now >= cooldown.until_tick)
            .map(|(mount, _)| mount),
    );
    for mount in ready.drain(..) {
        let mut entity = world.entity_mut(mount);
        entity.remove::<DashCooldown>();
        set_flag(&mut entity, actor_flags::HAS_DASH_COOLDOWN, false);
        let heard = world.get::<DashConfig>(mount).is_some() && world.get::<Dead>(mount).is_none();
        if heard && let Some(centre) = body_centre(world, mount) {
            play_level_sound(world, Some(mount), centre, READY_SOUND, -1);
        }
    }
}
