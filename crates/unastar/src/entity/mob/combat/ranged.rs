//! A mob's ranged shot (`minecraft:shooter` with
//! `behavior.ranged_attack`), made after the AI tick that decided it.
//!
//! As BDS 1.26.51 shoots (measured with `sweep.py ranged`): the projectile
//! is created at the shooter's feet with the centre of its box
//! [`RANGED_SHOT_CREATED_CENTRE`] up, where its `disappeared` sound plays,
//! its `minecraft:entity_spawned` seeing the shooter as `other` (the
//! arrow's `mob_arrow` group, power 1.6). It then starts
//! [`RANGED_SHOT_FORWARD`] horizontally from the shooter's feet toward the
//! target's feet, at [`RANGED_SHOT_EYE_RATIO`] of the shooter's height (its
//! middle for a projectile anchored there, the fireballs) plus the
//! projectile's `offset`. It aims at the centre of the target's box
//! along the drag-free parabola of its power and gravity, measured from
//! the shooter's horizontal position ([`aim_direction`]); each axis of that
//! unit direction gets a gaussian times [`RANGED_SPREAD_SCALE`] × the
//! projectile's uncertainty (`uncertainty_base` less `uncertainty_multiplier`
//! per difficulty level), and the sum times the power is its velocity.
//! (Fitted to arrows. That a witch's potion is aimed at the same height is
//! provisional: over 9 blocks ours lands after 11 ticks, the slowest BDS
//! throw after 10, as one aimed 0.3 to 0.75 above the target's feet would.)
//! A loaded crossbow gives its arrows its enchantments as a player's does
//! ([`ArrowEnchants`], Multishot), and so does a bow in its hand (not measured).
//! A homing projectile (the shulker's bullet)
//! starts and flies by rules of its own (`entity::projectile::homing`).
//!
//! The projectile carries the shooter as its owner and the shooter's `aux_val` (a tipped arrow's potion) as `CUSTOM_DISPLAY`. The
//! shot sounds the unnamed [`RANGED_SHOT_SOUND`] and then the shooter's own
//! `sound`, both at the centre of the shooter's box; a shooter that names
//! none makes its class's shot sound, and a projectile's own `shoot_sound`
//! follows (neither is measured).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use tracing::warn;

use crate::entity::EntityRandom;
use crate::entity::components::{Position, Rotation, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::{SkullShot, wire_actor_id};
use crate::entity::mob::components::ShooterConfig;
use crate::entity::mob::constants::{
    CROSSBOW_SHOT_SOUND, RANGED_SHOT_CREATED_CENTRE, RANGED_SHOT_EYE_RATIO, RANGED_SHOT_FORWARD,
    RANGED_SHOT_MIDDLE_RATIO, RANGED_SHOT_SOUND, RANGED_SPREAD_SCALE,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::mainhand;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, MobRegistry, spawn_mob_by};
use crate::entity::projectile::enchanted::{ArrowEnchants, show_fire};
use crate::entity::projectile::launch::set_potion;
use crate::entity::projectile::{
    Anchor, ArrowPotion, ProjectileConfig, ProjectileRules, heading, homing, own,
};
use crate::server::game::item_use::ranged::{Drawn, drawn, shot_yaws};
use crate::world::rules::Difficulty;

/// `shooter` shoots at `target` (its ranged goal's timer ran out this tick).
pub fn shoot(world: &mut World, shooter: Entity, target: Entity) {
    let Some(config) = world.get::<ShooterConfig>(shooter).cloned() else {
        return;
    };
    if world.get::<Dead>(shooter).is_some() {
        return;
    }
    let (Some(feet), Some(body)) = (
        world.get::<Position>(shooter).map(|p| p.0),
        world.get::<crate::entity::components::PhysicsBody>(shooter),
    ) else {
        return;
    };
    let height = body.height;
    let Some(aim) = crate::entity::mob::ai::target_centre(world, target) else {
        return;
    };
    let aim = if config.magic {
        thrown_at(world, target).unwrap_or(aim)
    } else {
        aim
    };
    let shot = choose(world, shooter, target, &config);
    // What a loaded crossbow gives its arrows, read before it is unloaded.
    let crossbow = crate::entity::mob::ai::crossbow::loaded(world, shooter);
    let bow = mainhand(world, shooter).filter(|held| drawn(held.item_id()) == Some(Drawn::Bow));
    let enchants = crossbow.as_ref().or(bow).and_then(ArrowEnchants::of);
    let yaws: &[f32] = crossbow.as_ref().map_or(&[0.0], shot_yaws);
    let muzzle = Muzzle {
        feet,
        height,
        aim,
        target: Some(target),
        power: config.power,
        from: None,
        thrown: config.magic,
    };
    let mut launched = None;
    for &yaw in yaws {
        let Some(rules) = launch_shot(world, shooter, &shot, &muzzle, yaw, enchants.clone()) else {
            break;
        };
        launched = Some(rules);
    }
    let Some(rules) = launched else {
        return;
    };

    let centre = feet + DVec3::Y * (height / 2.0);
    play_level_sound(world, None, centre, RANGED_SHOT_SOUND, -1);
    if crossbow.is_some() {
        crate::entity::mob::ai::crossbow::unload(world, shooter);
    }
    let native = world
        .get::<MobKind>(shooter)
        .and_then(|kind| kind.0.native.sounds.shot);
    let own = if crossbow.is_some() {
        Some(CROSSBOW_SHOT_SOUND)
    } else {
        config.sound.as_deref().or(native)
    };
    for sound in [own, rules.shoot_sound.as_deref()].into_iter().flatten() {
        play_level_sound(world, Some(shooter), centre, sound, -1);
    }
    if shot.lose_target {
        crate::entity::mob::ai::drop_target(world, shooter);
    }
}

/// A witch's potion starts this far before its feet and this high above them, at the
/// shooter's `power` and without spread, at a point a little over half way up its
/// target. How high, and the share of gravity its arc is reckoned with, are fitted: they
/// give the speed of each throw to 0.002 (BDS 1.26.71: 151 throws over 2.3 to 9.0 blocks at a player and an iron
/// golem, `mob/ai/testdata/bds-1.26.71-witch.json`).
const THROW_FORWARD: f64 = 1.15;
const THROW_HEIGHT: f64 = 1.415;
const THROW_AIM_RATIO: f64 = 0.525;
const THROW_AIM_DROP: f64 = 0.09;
const THROW_GRAVITY_SHARE: f64 = 0.99;

/// Where a witch aims at `target`.
fn thrown_at(world: &World, target: Entity) -> Option<DVec3> {
    let feet = crate::entity::mob::ai::target_feet(world, target)?;
    let height = 2.0 * (crate::entity::mob::ai::target_centre(world, target)?.y - feet.y);
    Some(feet + DVec3::Y * (height * THROW_AIM_RATIO - THROW_AIM_DROP))
}

/// Where a shot starts and what it aims at.
struct Muzzle {
    /// The shooter's feet and height.
    feet: DVec3,
    height: f64,
    /// The centre of the target's box.
    aim: DVec3,
    /// Whom a homing projectile follows.
    target: Option<Entity>,
    /// The shooter's launch speed, if it names one.
    power: Option<f64>,
    /// Where the shot starts, instead of where the projectile's anchor says.
    from: Option<DVec3>,
    /// A witch's throw starts elsewhere than a shot ([`THROW_FORWARD`]).
    thrown: bool,
}

/// `shooter` launches `projectile` from `from` at `at` (a goal that aims by
/// itself: the breeze's, the wither's heads), with its class's shot sound.
pub fn shoot_from(
    world: &mut World,
    shooter: Entity,
    projectile: &Arc<str>,
    from: DVec3,
    at: DVec3,
) {
    if world.get::<Dead>(shooter).is_some() {
        return;
    }
    let (Some(feet), Some(height)) = (
        world.get::<Position>(shooter).map(|p| p.0),
        world
            .get::<crate::entity::components::PhysicsBody>(shooter)
            .map(|body| body.height),
    ) else {
        return;
    };
    let shot = Shot {
        projectile: Arc::clone(projectile),
        aux: None,
        lose_target: false,
    };
    let muzzle = Muzzle {
        feet,
        height,
        aim: at,
        target: None,
        power: None,
        from: Some(from),
        thrown: false,
    };
    if launch_shot(world, shooter, &shot, &muzzle, 0.0, None).is_none() {
        return;
    }
    let sound = world
        .get::<MobKind>(shooter)
        .and_then(|kind| kind.0.native.sounds.shot);
    if let Some(sound) = sound {
        play_level_sound(world, Some(shooter), from, sound, -1);
    }
}

/// A wither's head shoots a black or a blue skull.
pub(in crate::entity::mob) fn shoot_skull(world: &mut World, wither: Entity, skull: &SkullShot) {
    let name = if skull.blue { BLUE_SKULL } else { BLACK_SKULL };
    shoot_from(world, wither, &Arc::from(name), skull.from, skull.at);
}

const BLACK_SKULL: &str = "minecraft:wither_skull";
const BLUE_SKULL: &str = "minecraft:wither_skull_dangerous";

/// Launch one projectile of `shot`, turned `yaw` degrees from its target,
/// with what the weapon's enchantments give an arrow. Returns its rules.
fn launch_shot(
    world: &mut World,
    shooter: Entity,
    shot: &Shot,
    muzzle: &Muzzle,
    yaw: f32,
    enchants: Option<ArrowEnchants>,
) -> Option<Arc<ProjectileRules>> {
    let &Muzzle {
        feet,
        height,
        aim,
        target,
        power,
        from,
        thrown,
    } = muzzle;
    let projectile = match create(world, &shot.projectile, feet, shooter) {
        Ok(projectile) => projectile,
        Err(error) => {
            warn!(%error, projectile = %shot.projectile, "A mob shot failed");
            return None;
        }
    };
    let Some(rules) = world
        .get::<ProjectileConfig>(projectile)
        .map(|c| Arc::clone(&c.0))
    else {
        world.despawn(projectile);
        warn!(projectile = %shot.projectile, "A mob shot a non-projectile");
        return None;
    };

    let toward = DVec3::new(aim.x - feet.x, 0.0, aim.z - feet.z);
    // The projectile starts toward the target's feet: the same horizontal
    // line as its box centre.
    let forward = if toward.length_squared() > 0.0 {
        toward.normalize()
            * if thrown {
                THROW_FORWARD
            } else {
                RANGED_SHOT_FORWARD
            }
    } else {
        DVec3::ZERO
    };
    let anchor = match rules.anchor {
        Anchor::Origin | Anchor::EyeHeight => RANGED_SHOT_EYE_RATIO,
        Anchor::Middle => RANGED_SHOT_MIDDLE_RATIO,
    };
    let power = power.unwrap_or(rules.power);
    let up = if thrown {
        THROW_HEIGHT
    } else {
        height * anchor + rules.offset.y
    };
    let start = from.unwrap_or_else(|| feet + forward + DVec3::Y * up);
    // A shot with a start of its own leaves from there, not from the feet.
    let gravity = if thrown {
        rules.gravity * THROW_GRAVITY_SHARE
    } else {
        rules.gravity
    };
    let straight = aim_direction(from.unwrap_or(feet), start, aim, power, gravity);
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let mut direction = DVec3::new(
        straight.x * cos - straight.z * sin,
        straight.y,
        straight.x * sin + straight.z * cos,
    );
    let difficulty = world
        .get_resource::<Difficulty>()
        .copied()
        .unwrap_or_default();
    let uncertainty = f64::from(
        rules.uncertainty_base - f32::from(difficulty as u8) * rules.uncertainty_multiplier,
    );
    if uncertainty > 0.0 {
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        let spread = RANGED_SPREAD_SCALE * uncertainty;
        direction += DVec3::new(gaussian(rng), gaussian(rng), gaussian(rng)) * spread;
    }
    let velocity = direction * power;
    let (yaw, pitch) = heading(velocity);
    let owner = wire_actor_id(world, shooter);
    let mut entity = world.entity_mut(projectile);
    // A projectile's head yaw stays 0 (its BDS 1.26.51 `AddActor`).
    entity.insert((
        Position(start),
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
    ));
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::OWNER, owner);
    }
    own(world, projectile, shooter);
    let mut entity = world.entity_mut(projectile);
    if rules.thrown_potion_effect {
        set_potion(world, projectile, shot.aux.map_or(0, i16::from));
    } else {
        if let Some(aux) = shot.aux {
            entity.insert(ArrowPotion(aux));
        }
        if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
            metadata.set_byte(ids::CUSTOM_DISPLAY, shot.aux.map_or(0, |aux| aux as i8));
        }
    }
    if let Some(enchants) = enchants.filter(|_| rules.arrow_effect) {
        let flaming = enchants.flame;
        world.entity_mut(projectile).insert(enchants);
        if flaming {
            show_fire(world, projectile, true);
        }
    }
    if rules.homing
        && let Some(target) = target
    {
        homing::begin(world, projectile, shooter, target);
    }
    // Its first viewers see it as shot, not as it was created.
    crate::entity::mob::net::network::record_spawn_state(world, projectile, Some(false));
    Some(rules)
}

/// What this shot launches.
struct Shot {
    projectile: Arc<str>,
    aux: Option<u8>,
    lose_target: bool,
}

/// The first of the shooter's conditional projectiles whose filter and
/// chance pass, else its default (BDS 1.26.51's witch: slowness from 8
/// blocks, else poison, else harming).
fn choose(world: &mut World, shooter: Entity, target: Entity, config: &ShooterConfig) -> Shot {
    for choice in config.choices.iter() {
        let passes = choice.filter.evaluate(&MobFacts {
            world,
            entity: shooter,
            other: Some(target),
        });
        if passes
            && (choice.chance >= 1.0
                || world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < choice.chance)
        {
            return Shot {
                projectile: Arc::clone(&choice.projectile),
                aux: choice.aux,
                lose_target: choice.lose_target,
            };
        }
    }
    Shot {
        projectile: Arc::clone(&config.projectile),
        aux: config.aux,
        lose_target: false,
    }
}

/// Create the projectile with the centre of its box
/// [`RANGED_SHOT_CREATED_CENTRE`] above the shooter's feet.
fn create(
    world: &mut World,
    identifier: &str,
    feet: DVec3,
    shooter: Entity,
) -> Result<Entity, crate::entity::mob::MobSpawnError> {
    let half_height = world
        .get_resource::<MobRegistry>()
        .and_then(|registry| registry.get(identifier))
        .map_or(0.0, |archetype| archetype.base_height / 2.0);
    let at = feet + DVec3::Y * (RANGED_SHOT_CREATED_CENTRE - half_height);
    spawn_mob_by(world, identifier, at, 0.0, shooter)
}

/// The unit launch direction at `aim` (the centre of the target's box):
/// toward it horizontally, pitched up by the drag-free parabola through it
/// at `speed` under `gravity`, measured from the shooter's horizontal
/// position and the projectile's start height. The lower of the two angles
/// is used. Out of reach (only far above the shooter: the authored ranges
/// are 15 blocks, the arc reaches about 50) it uses the 45° pitch that
/// reaches farthest; that case is unmeasured.
pub(crate) fn aim_direction(
    shooter: DVec3,
    start: DVec3,
    aim: DVec3,
    speed: f64,
    gravity: f64,
) -> DVec3 {
    let toward = DVec3::new(aim.x - shooter.x, 0.0, aim.z - shooter.z);
    let x = toward.length();
    let y = aim.y - start.y;
    let horizontal = if x > 0.0 { toward / x } else { DVec3::ZERO };
    let slope = if x <= 0.0 || gravity <= 0.0 {
        if x > 0.0 {
            y / x
        } else {
            y.signum() * f64::MAX
        }
    } else {
        let v2 = speed * speed;
        let disc = v2 * v2 - gravity * (gravity * x * x + 2.0 * y * v2);
        if disc >= 0.0 {
            (v2 - disc.sqrt()) / (gravity * x)
        } else {
            1.0
        }
    };
    let pitch = slope.atan();
    horizontal * pitch.cos() + DVec3::Y * pitch.sin()
}

/// A standard normal sample (Box-Muller).
pub(in crate::entity::mob) fn gaussian(rng: &mut impl rand::Rng) -> f64 {
    let u: f64 = rng.r#gen::<f64>().max(f64::MIN_POSITIVE);
    let v: f64 = rng.r#gen();
    (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
}
