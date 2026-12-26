//! `/place feature`: the features of the world generator by the names BDS has
//! for them.
//!
//! Only names whose feature the Java-style generator has too are here. That it
//! is the same feature is read off the names; the two differ in what decides
//! about a single block. The rest of BDS's names answer that they are not
//! implemented.

use bevy_ecs::prelude::World;
use glam::IVec3;
use rand::rngs::StdRng;
use rand::{RngCore, SeedableRng};
use unastar_noise::features::generated;
use unastar_noise::features::{BlockPos, FeatureRandom};

use super::trees::{NotBuilt, Plot, build};
use crate::entity::EntityRandom;
use crate::server::game::random_ticks::Live;

type Place = fn(&mut Plot<'_>, &mut FeatureRandom, BlockPos) -> bool;

macro_rules! features {
    ($list:ident: $($name:ident: $feature:ident,)*) => {
        /// The name without its namespace, and the feature.
        const $list: &[(&str, Place)] = &[
            $((stringify!($name), |plot, random, at| {
                generated::$feature(plot, random, at)
            }),)*
        ];
    };
}

features! { FEATURES:
    // Trees.
    azalea_tree_feature: cf_azalea_tree,
    birch_tree_feature: cf_birch,
    cherry_tree_feature: cf_cherry,
    crimson_fungus_feature: cf_crimson_fungus,
    fallen_birch_tree_feature: cf_fallen_birch_tree,
    fallen_jungle_tree_feature: cf_fallen_jungle_tree,
    fallen_oak_tree_feature: cf_fallen_oak_tree,
    fallen_spruce_tree_feature: cf_fallen_spruce_tree,
    fallen_super_birch_tree_feature: cf_fallen_super_birch_tree,
    fancy_oak_tree_feature: cf_fancy_oak,
    jungle_bush_feature: cf_jungle_bush,
    jungle_tree_feature: cf_jungle_tree,
    mangrove_tree_feature: cf_mangrove,
    mega_jungle_tree_feature: cf_mega_jungle_tree,
    mega_pine_tree_feature: cf_mega_pine,
    mega_spruce_tree_feature: cf_mega_spruce,
    oak_tree_feature: cf_oak,
    pale_oak_tree_feature: cf_pale_oak,
    pine_tree_feature: cf_pine,
    roofed_tree_feature: cf_dark_oak,
    savanna_tree_feature: cf_acacia,
    spruce_tree_feature: cf_spruce,
    swamp_tree_feature: cf_swamp_oak,
    tall_mangrove_tree_feature: cf_tall_mangrove,
    undecorated_jungle_tree_feature: cf_jungle_tree_no_vine,
    warped_fungus_feature: cf_warped_fungus,
    // Caves and patches.
    amethyst_geode_feature: cf_amethyst_geode,
    cave_vine_feature: cf_cave_vine,
    cave_vine_in_moss_feature: cf_cave_vine_in_moss,
    clay_pool_with_dripleaves_feature: cf_clay_pool_with_dripleaves,
    clay_with_dripleaves_feature: cf_clay_with_dripleaves,
    glow_lichen_feature: cf_glow_lichen,
    moss_ceiling_feature: cf_moss_patch_ceiling,
    moss_patch_bonemeal_feature: cf_moss_patch_bonemeal,
    moss_patch_feature: cf_moss_patch,
    nether_sprouts_feature: cf_nether_sprouts,
    pale_moss_patch_bonemeal_feature: cf_pale_moss_patch_bonemeal,
    pale_moss_patch_feature: cf_pale_moss_patch,
    sculk_vein_feature: cf_sculk_vein,
    small_dripstone_feature: cf_pointed_dripstone,
    spore_blossom_feature: cf_spore_blossom,
    underwater_magma_feature: cf_underwater_magma,
}

// Ores and stones.
features! { ORES:
    andesite_feature: cf_ore_andesite,
    clay_ore_feature: cf_ore_clay,
    coal_ore_feature: cf_ore_coal,
    copper_ore_feature: cf_ore_copper_small,
    diamond_ore_buried_feature: cf_ore_diamond_buried,
    diamond_ore_feature: cf_ore_diamond_small,
    diamond_ore_large_feature: cf_ore_diamond_large,
    diorite_feature: cf_ore_diorite,
    dirt_feature: cf_ore_dirt,
    dripstone_caves_copper_ore_feature: cf_ore_copper_large,
    emerald_ore_feature: cf_ore_emerald,
    gold_ore_feature: cf_ore_gold,
    granite_feature: cf_ore_granite,
    gravel_ore_feature: cf_ore_gravel,
    iron_ore_feature: cf_ore_iron,
    iron_ore_small_feature: cf_ore_iron_small,
    lapis_ore_buried_feature: cf_ore_lapis_buried,
    lapis_ore_feature: cf_ore_lapis,
    redstone_ore_feature: cf_ore_redstone,
    silverfish_feature: cf_ore_infested,
    tuff_feature: cf_ore_tuff,
}

/// How far BDS puts a vein from the block asked for, east and south
/// (`command/exec/testdata/bds-place.json`: 7.5 on average).
const VEIN_OFFSET: IVec3 = IVec3::new(8, 0, 8);

/// Place the feature BDS calls `name` at `at`, all of it or nothing. `None` for
/// a name with no feature here.
pub(crate) fn place_feature(
    world: &mut World,
    name: &str,
    at: IVec3,
) -> Option<Result<(), NotBuilt>> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let of = |list: &[(&str, Place)]| {
        let mut list = list.iter();
        list.find(|(known, _)| *known == name)
            .map(|(_, place)| *place)
    };
    let (place, at) = match of(ORES) {
        Some(vein) => (vein, at + VEIN_OFFSET),
        None => (of(FEATURES)?, at),
    };
    let seed = world.get_resource_or_init::<EntityRandom>().0.next_u64();
    let mut rng = StdRng::seed_from_u64(seed);
    Some(build(&mut Live(world), place, at, &[], true, &mut rng))
}

#[cfg(test)]
mod tests {
    /// A name that BDS does not have could never be asked for.
    #[test]
    fn every_feature_has_a_name_of_bds() {
        let enums = &unastar_data::commands::vanilla().enums;
        let names = &enums.iter().find(|e| e.name == "features").unwrap().values;
        for (name, _) in super::FEATURES.iter().chain(super::ORES) {
            assert!(names.contains(&format!("minecraft:{name}")), "{name}");
        }
    }
}
