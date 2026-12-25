//! `minecraft:explode`: a fuse that ends in an explosion (run by
//! `mob::combat::explode`; the explosion itself is
//! `server::game::explosion`). Primed TNT is the vanilla actor that uses it.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use rand::Rng;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ValueOrRange};

use crate::entity::EntityRandom;
use crate::entity::definition::{
    ComponentCompileError, ComponentError, ComponentKindsBuilder, DefinitionError,
};

/// Game ticks per second, for fuse lengths authored in seconds.
const TICKS_PER_SECOND: f32 = 20.0;

/// Why a `minecraft:explode` body cannot be compiled.
#[derive(Debug, Error)]
pub enum ExplodeError {
    #[error("explode particle_effect {0:?} is unknown")]
    ParticleEffect(String),
    /// Only a burst of wind (`particle_effect`) toggles blocks, spares the
    /// fall and works under water.
    #[error("explode {0} is implemented for bursts of wind only")]
    WindOnly(&'static str),
    #[error("explode fuse_length range [{min}, {max}] is reversed")]
    FuseRange { min: f32, max: f32 },
}

impl ComponentError for ExplodeError {}

/// How long a lit fuse burns: seconds drawn uniformly in `min..=max`, as
/// whole ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuseLength {
    pub min: f32,
    pub max: f32,
}

impl FuseLength {
    /// The ticks of one lighting.
    pub fn draw(self, rng: &mut impl Rng) -> u32 {
        let seconds = self.min + (self.max - self.min) * rng.r#gen::<f32>();
        (seconds.max(0.0) * TICKS_PER_SECOND) as u32
    }
}

/// `particle_effect`: what an explosion looks like, and with that what kind
/// it is (a wind charge bursts, `entity::projectile::wind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplosionLook {
    Explosion,
    WindBurst,
    BreezeWindBurst,
}

impl std::str::FromStr for ExplosionLook {
    type Err = ExplodeError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Ok(match name {
            "explosion" => Self::Explosion,
            "wind_burst" => Self::WindBurst,
            "breeze_wind_burst" => Self::BreezeWindBurst,
            _ => return Err(ExplodeError::ParticleEffect(name.to_owned())),
        })
    }
}

/// What the explosion does once the fuse burns down.
#[derive(Debug, Clone, PartialEq)]
pub struct ExplodeConfig {
    pub fuse: FuseLength,
    pub fuse_lit: bool,
    pub power: f32,
    pub breaks_blocks: bool,
    pub destroy_affected_by_griefing: bool,
    /// The explosion sets fires (a ghast's fireball).
    pub causes_fire: bool,
    /// `causes_fire` only applies while `mobGriefing` is on.
    pub fire_affected_by_griefing: bool,
    pub max_resistance: f32,
    pub damage_scaling: f32,
    pub knockback_scaling: f32,
    /// The level sound the explosion plays.
    pub sound: Arc<str>,
    pub look: ExplosionLook,
    /// It works doors, buttons and the like instead of breaking blocks.
    pub toggles_blocks: bool,
    /// A player it throws up does not hurt itself coming down as far.
    pub negates_fall_damage: bool,
}

/// The `minecraft:explode` an actor currently has.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Explode {
    pub config: Arc<ExplodeConfig>,
}

/// A burning fuse: the ticks it still burns before the actor explodes.
///
/// It burns once in each of the actor's ticks (`mob::combat::explode::
/// tick_fuses`) and the actor explodes on the burn after it reached 0. An
/// actor has no tick of its own in the tick it spawned: BDS 1.26.51's
/// creepers, lit by their sensor or by flint and steel, sent `FUSE_TIME` 29
/// on the tick they lit and exploded 30 ticks later (`sweep.py creeper`),
/// and its TNT, primed by redstone or flint and steel as a new actor,
/// exploded 81 ticks after with a fuse of 80 (`tnt_prime.json`,
/// `tnt_lit.json`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Fuse {
    pub remaining: u32,
}

/// Register the `minecraft:explode` component kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Explode| {
            compile(b)
                .map(Arc::new)
                .map_err(ComponentCompileError::from)
        },
        light_fuse,
        |entity| {
            entity.remove::<(Explode, Fuse)>();
            // The fuse goes out; `FUSE_TIME` keeps its last value (BDS
            // 1.26.51: a creeper put out at 18 kept sending 18).
            crate::entity::mob::ai::set_flag(
                entity,
                jolyne::valentine::actor_flags::IGNITED,
                false,
            );
        },
    )
}

fn compile(b: body::Explode) -> Result<ExplodeConfig, ExplodeError> {
    let look: ExplosionLook = b.particle_effect.parse()?;
    if look == ExplosionLook::Explosion {
        for (present, name) in [
            (b.toggles_blocks, "toggles_blocks"),
            (b.negates_fall_damage, "negates_fall_damage"),
            (b.allow_underwater, "allow_underwater"),
        ] {
            if present {
                return Err(ExplodeError::WindOnly(name));
            }
        }
    }
    let fuse = match b.fuse_length {
        None => FuseLength { min: 0.0, max: 0.0 },
        Some(ValueOrRange::Value(seconds)) => FuseLength {
            min: seconds,
            max: seconds,
        },
        Some(ValueOrRange::Range(range)) if range.range_max < range.range_min => {
            return Err(ExplodeError::FuseRange {
                min: range.range_min,
                max: range.range_max,
            });
        }
        Some(ValueOrRange::Range(range)) => FuseLength {
            min: range.range_min,
            max: range.range_max,
        },
    };
    Ok(ExplodeConfig {
        fuse,
        fuse_lit: b.fuse_lit,
        power: b.power,
        breaks_blocks: b.breaks_blocks,
        destroy_affected_by_griefing: b.destroy_affected_by_griefing,
        causes_fire: b.causes_fire,
        fire_affected_by_griefing: b.fire_affected_by_griefing,
        max_resistance: b.max_resistance,
        damage_scaling: b.damage_scaling,
        knockback_scaling: b.knockback_scaling,
        sound: Arc::from(b.sound_effect.as_str()),
        look,
        toggles_blocks: b.toggles_blocks,
        negates_fall_damage: b.negates_fall_damage,
    })
}

/// Adding the component lights the fuse when `fuse_lit`; a component group
/// that replaces it (TNT's `from_explosion`) lights a new one.
fn light_fuse(config: &Arc<ExplodeConfig>, entity: &mut EntityWorldMut<'_>) {
    entity.insert(Explode {
        config: Arc::clone(config),
    });
    if !config.fuse_lit {
        return;
    }
    let remaining = entity.world_scope(|world| {
        config
            .fuse
            .draw(&mut world.get_resource_or_init::<EntityRandom>().0)
    });
    entity.insert(Fuse { remaining });
    // Lit at once: BDS 1.26.51's creeper stopped walking (its swell goal
    // ran) on the tick its fuse lit.
    crate::entity::mob::ai::set_flag(entity, jolyne::valentine::actor_flags::IGNITED, true);
}
