//! The check a mob's native actor class runs when the natural cycle spawns
//! it, after the spawn rule's conditions and the spawn position passed.
//!
//! Every class refuses a mob whose feet are in a block that refuses spawns
//! (rails, buttons, pressure plates, redstone components, campfires, and a
//! wither rose unless the mob is immune to wither), that stands on magma, a
//! campfire or a soul campfire, or whose walk-target value at its feet is
//! negative. The walk-target value depends on the class
//! ([`SpawnClass`], a native trait of the archetype): 0 for a plain mob;
//! for an animal 10 with a grass block
//! below, elsewhere the brightness ramp at the feet minus 0.5 (raw
//! brightness 12 or more passes); for a monster 0.5 minus the ramp (raw
//! brightness 11 or less passes). A monster must also be dark enough: raw
//! brightness below 8 at its feet and no more block light there than its
//! dimension allows (`DimensionRules::monster_block_light`: none in the
//! Overworld). The zombie horse, a monster by its spawn rule, runs the animals'
//! check: BDS 1.26.51 spawned it at block light 1 and 7
//! (`unastar-data/data/measured/light/spawns.json`). A slime spawns
//! only in a slime chunk (`super::slime_chunk`), below
//! `SLIME_CHUNK_MAX_FEET_Y`, or on the surface of a swamp ([`in_swamp`]).
//! A water mob (the fish, the squids) must have its feet in water and has the
//! plain mob's walk-target value, so one block of water is deep enough;
//! provisional: BDS's check for them, its depth above all, is not measured.
//! A guardian besides passes only one time in [`GUARDIAN_IN_THE_OPEN`] where nothing but
//! water is between it and the sky ([`guardian_stays_away`]).
//!
//! Raw brightness is [`crate::world::light::brightness`]: the brighter of the
//! darkened sky light and the block light; while it rains a monster judges it
//! under a sky darkened by [`RAIN_DARKEN`]. The
//! spawn check refuses magma ground before it reads the walk-target value,
//! so only [`walk_target_value`] (goals ranking blocks, such as
//! `behavior.flee_sun`) reaches the class rules' magma value (-0.5 above
//! magma for a mob that is not fire immune). The wither skeleton's native
//! class is immune to wither.

use bevy_ecs::prelude::World;
use glam::IVec3;
use rand::Rng;

use super::rules::BlockSet;
use super::slime_chunk::is_slime_chunk;
use crate::dimension;
use crate::entity::mob::constants::{
    ANIMAL_GRASS_WALK_TARGET, ANIMAL_WALK_TARGET_OFFSET, MAGMA_WALK_TARGET, MOB_WALK_TARGET,
    MONSTER_SPAWN_BRIGHTNESS_LIMIT, MONSTER_WALK_TARGET_BASE, SLIME_CHUNK_MAX_FEET_Y,
    SPAWN_REFUSING_BLOCKS, SPAWN_UNSAFE_GROUND, SPAWN_WITHER_ROSE,
};
use crate::entity::mob::native::SpawnClass;
use crate::entity::systems::physics::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::BlockId;
use crate::world::light::{block_light, brightness, brightness_with_darken};
use crate::world::regional_difficulty::moon_brightness;
use crate::world::rules::WorldTime;

/// How far the sky counts as darkened while it rains, for monsters and for
/// spawn rules with `adjust_for_weather`: monsters spawn in the rain by day.
pub(super) const RAIN_DARKEN: u8 = 10;

/// Whether it rains, for the spawn checks.
pub(super) fn raining(world: &World) -> bool {
    let (levels, now) = crate::world::weather::levels(world);
    levels.rain_falls(now)
}

/// The blocks the native spawn checks test, resolved against the block
/// registry once.
#[derive(Debug, Clone, Default)]
pub struct NativeSpawnBlocks {
    grass: BlockSet,
    unsafe_ground: BlockSet,
    refusing: BlockSet,
    wither_rose: BlockSet,
}

impl NativeSpawnBlocks {
    pub fn resolve(blocks: &BlockRegistry) -> Self {
        Self {
            grass: BlockSet::named(blocks, &["minecraft:grass_block"]),
            unsafe_ground: BlockSet::named(blocks, &SPAWN_UNSAFE_GROUND),
            refusing: BlockSet::named(blocks, &SPAWN_REFUSING_BLOCKS),
            wither_rose: BlockSet::named(blocks, &[SPAWN_WITHER_ROSE]),
        }
    }

    /// Whether a mob of spawn class `class` with its feet in `feet` passes
    /// its native spawn check (module docs); `immune_to_wither` from its
    /// native traits.
    pub fn allows(
        &self,
        world: &World,
        class: SpawnClass,
        immune_to_wither: bool,
        feet: IVec3,
    ) -> bool {
        let (Some(inside), Some(ground)) = (world.block_at(feet), world.block_at(feet - IVec3::Y))
        else {
            return false;
        };
        if self.unsafe_ground.contains(ground) || self.refusing.contains(inside) {
            return false;
        }
        if self.wither_rose.contains(inside) && !immune_to_wither {
            return false;
        }
        if class == SpawnClass::Slime
            && !(feet.y < SLIME_CHUNK_MAX_FEET_Y
                && is_slime_chunk(feet.x.div_euclid(16), feet.z.div_euclid(16)))
        {
            return false;
        }
        if matches!(class, SpawnClass::Water | SpawnClass::Guardian) && !in_water(world, feet) {
            return false;
        }
        let raw = if class == SpawnClass::Monster && raining(world) {
            brightness_with_darken(world, feet, RAIN_DARKEN)
        } else {
            brightness(world, feet)
        };
        let rules = dimension::rules(world);
        if class == SpawnClass::Monster
            && (raw >= MONSTER_SPAWN_BRIGHTNESS_LIMIT
                || block_light(world, feet) > rules.monster_block_light)
        {
            return false;
        }
        self.walk_target(class, ground, rules.brightness_of(raw)) >= 0.0
    }

    /// The class's walk-target value at a block with `brightness` above the
    /// block `ground` (never magma here: it refused the spawn).
    fn walk_target(&self, class: SpawnClass, ground: u32, brightness: f32) -> f32 {
        class_walk_target(class, self.grass.contains(ground), false, brightness)
    }
}

/// The tag of the biomes whose surface slimes spawn on, as the pack has it.
const SLIMY: &str = "spawns_slimes_on_surface";
/// The heights they do it at, and how often one that may does.
const SWAMP_FEET: std::ops::RangeInclusive<i32> = 51..=69;
const SWAMP_CHANCE: f64 = 0.5;
/// One spawns in light under a number drawn from this many.
const SWAMP_LIGHT: u8 = 8;

/// Whether a slime with its feet in `feet` spawns there because it is a swamp: in
/// the dark, and the oftener the fuller the moon. When it does is provisional: the Minecraft Wiki's
/// rule for both editions, its light and moon drawn as in Java Edition.
pub fn in_swamp(world: &World, feet: IVec3, rng: &mut impl Rng) -> bool {
    if !SWAMP_FEET.contains(&feet.y) {
        return false;
    }
    let swamp = super::cycle::biome_at(world, feet)
        .and_then(|id| unastar_data::biomes::iter().find(|biome| biome.id == id))
        .is_some_and(|biome| biome.tags.iter().any(|tag| tag == SLIMY));
    if !swamp {
        return false;
    }
    let time = world
        .get_resource::<WorldTime>()
        .map_or(0, |time| time.ticks as i32);
    rng.gen_bool(SWAMP_CHANCE)
        && rng.r#gen::<f32>() < moon_brightness(time)
        && brightness(world, feet) <= rng.gen_range(0..SWAMP_LIGHT)
}

/// Of so many guardians one comes where the water is open to the sky, by day and night.
/// BDS 1.26.51: in five such columns of a monument 12.0 % of the turns brought a herd, of
/// which 4.9 % were of two; two to four that pass one time in 20 each give 12.6 and 4.5 %.
/// Under a roof 97 % brought one (`testdata/bds-structure-herds.json`).
const GUARDIAN_IN_THE_OPEN: u32 = 20;

/// Whether a guardian does not come to `feet` this time, because the sky is open there.
pub fn guardian_stays_away(world: &World, feet: IVec3, rng: &mut impl Rng) -> bool {
    open_to_the_sky(world, feet) && rng.gen_range(0..GUARDIAN_IN_THE_OPEN) != 0
}

/// Whether no block that stops a body is at `from` or above it.
pub(super) fn open_to_the_sky(world: &World, from: IVec3) -> bool {
    let registry = world.registry();
    (from.y..crate::world::Chunk::STORAGE.end).all(|y| {
        world
            .block_at(IVec3::new(from.x, y, from.z))
            .is_none_or(|state| {
                registry
                    .get_by_runtime_id(state)
                    .is_none_or(|entry| !entry.data.blocks_motion)
            })
    })
}

/// Whether the block at `feet` is water.
fn in_water(world: &World, feet: IVec3) -> bool {
    world
        .block_at(feet)
        .and_then(|state| world.registry().liquid_state(state))
        .is_some_and(|liquid| liquid.kind == crate::registry::block::LiquidKind::Water)
}

/// The native walk-target value of a class at a block with `brightness` (0 to
/// 1), `grass` when a grass block is below it and `magma` when magma is
/// below it and the mob is not fire immune.
fn class_walk_target(class: SpawnClass, grass: bool, magma: bool, brightness: f32) -> f32 {
    match class {
        SpawnClass::Mob | SpawnClass::Slime | SpawnClass::Water | SpawnClass::Guardian => {
            MOB_WALK_TARGET
        }
        SpawnClass::Animal if grass => ANIMAL_GRASS_WALK_TARGET,
        SpawnClass::Animal | SpawnClass::Monster if magma => MAGMA_WALK_TARGET,
        SpawnClass::Animal => brightness + ANIMAL_WALK_TARGET_OFFSET,
        SpawnClass::Monster => MONSTER_WALK_TARGET_BASE - brightness,
    }
}

/// The native walk-target value of a mob of class `class` at the block
/// `pos`, for goals that rank blocks by it (`behavior.flee_sun`).
pub fn walk_target_value(world: &World, class: SpawnClass, fire_immune: bool, pos: IVec3) -> f32 {
    let below = world.block_at(pos - IVec3::Y);
    let is = |block: BlockId| below.is_some_and(|state| world.registry().is(state, block));
    class_walk_target(
        class,
        is(BlockId::GRASS_BLOCK),
        !fire_immune && is(BlockId::MAGMA),
        dimension::rules(world).brightness_of(brightness(world, pos)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::constants::OVERWORLD_BRIGHTNESS_RAMP;

    #[test]
    fn walk_targets_split_the_brightness_ramp_at_twelve() {
        let blocks = NativeSpawnBlocks::default();
        for (raw, brightness) in OVERWORLD_BRIGHTNESS_RAMP.into_iter().enumerate() {
            let monster = blocks.walk_target(SpawnClass::Monster, 0, brightness) >= 0.0;
            let animal = blocks.walk_target(SpawnClass::Animal, 0, brightness) >= 0.0;
            assert_eq!(monster, raw <= 11, "monster at raw {raw}");
            assert_eq!(animal, raw >= 12, "animal at raw {raw}");
            assert!(blocks.walk_target(SpawnClass::Mob, 0, brightness) >= 0.0);
        }
    }
}
