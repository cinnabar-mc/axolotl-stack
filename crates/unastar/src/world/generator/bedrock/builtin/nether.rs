//! The Nether's built-ins: deltas, basalt columns and pillars, huge fungi,
//! vines and fossils.
//!
//! The packs name them and say how often and where they are tried; what they
//! build follows Java's algorithms (`unastar_noise::features`), which the two
//! editions got together in 1.16. Their rules draw any height, so the features
//! that stand on ground look for it below that height, as Java did before it
//! moved the search into its placement data.
//!
//! **unmeasured: to confirm by BDS fixture**: all of it, and the values here.

use unastar_noise::features::generated as features;
use unastar_noise::features::java_blocks::blocks as java;
use unastar_noise::features::kinds::nether::column_can_place_at;
use unastar_noise::features::{BlockPos as JavaPos, FeatureRandom, FeatureWorld, JavaBlock};
use unastar_noise::nether_settings::SEA_LEVEL;

use super::super::JavaDimension;
use super::super::generated::{NETHER_FOSSILS, STRUCTURE_TEMPLATES, bb, props};
use super::super::java_view::{JavaView, nether_biome_of, to_bedrock, to_java};
use super::super::structures::{place_state, world_pos};
use super::super::world::{BlockPos, BlockWorld, Ctx};
use crate::world::ChunkPos;

/// BDS has one column feature where Java places small columns 4 times and
/// large ones twice.
const SMALL_COLUMNS: (i32, i32) = (4, 6);
/// Chance of a dried ghast beside a fossil (Java's).
const DRIED_GHAST: (i32, i32) = (1, 2);

/// What Java's features need: the world, a random stream of their own drawn
/// from the rule's, and the position.
fn java_side<'c, W: BlockWorld>(
    ctx: &'c mut Ctx<'_, W>,
    pos: BlockPos,
) -> (JavaView<'c, W>, FeatureRandom, JavaPos) {
    let rng = FeatureRandom::new(i64::from(ctx.rng.next_u32()));
    let from = pos.y.min(ctx.world.max_y() - 1);
    let world = JavaView::new(
        &mut *ctx.world,
        JavaDimension::Nether,
        ctx.seed,
        ChunkPos::new(pos.x >> 4, pos.z >> 4),
        &nether_biome_of,
    );
    (world, rng, to_java(BlockPos { y: from, ..pos }))
}

/// The highest place at or below `from` that `stands` accepts.
fn settle<W: BlockWorld>(
    world: &mut JavaView<'_, W>,
    from: JavaPos,
    stands: impl Fn(&mut JavaView<'_, W>, JavaPos) -> bool,
) -> Option<JavaPos> {
    (world.min_y() + 1..=from.y)
        .rev()
        .map(|y| from.with_y(y))
        .find(|&at| stands(world, at))
}

/// `minecraft:delta_feature`: a pool of lava, mostly with a rim of magma, let
/// into the ground around the first floor below `pos`.
pub fn delta_feature<W: BlockWorld>(ctx: &mut Ctx<'_, W>, pos: BlockPos) -> Option<BlockPos> {
    let (mut world, mut rng, from) = java_side(ctx, pos);
    let at = settle(&mut world, from, |world, at| {
        let ground = world.get_state(at.below());
        world.is_air(at) && !ground.is_air() && !ground.is(java::LAVA) && !ground.is(java::BEDROCK)
    })?;
    features::cf_delta(&mut world, &mut rng, at).then(|| to_bedrock(at))
}

/// `minecraft:basalt_columns_feature`: a cluster of basalt columns, small or
/// large, on the first floor below `pos`, also through the lava sea.
pub fn basalt_columns_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let small = ctx.rng.chance(SMALL_COLUMNS.0, SMALL_COLUMNS.1);
    let (mut world, mut rng, from) = java_side(ctx, pos);
    let at = settle(&mut world, from, |world, at| {
        column_can_place_at(world, SEA_LEVEL, at)
    })?;
    let placed = if small {
        features::cf_small_basalt_columns(&mut world, &mut rng, at)
    } else {
        features::cf_large_basalt_columns(&mut world, &mut rng, at)
    };
    placed.then(|| to_bedrock(at))
}

/// `minecraft:_basalt_pillar_feature`: basalt from the ceiling right above
/// `pos` to the ground.
pub fn _basalt_pillar_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let (mut world, mut rng, at) = java_side(ctx, pos);
    features::cf_basalt_pillar(&mut world, &mut rng, at).then_some(pos)
}

/// The floor under `from`, if it is `nylium`. A height inside the rock finds
/// nothing: searching on through rock gives three times as many huge fungi as
/// BDS's 100 chunks have.
fn on_nylium<W: BlockWorld>(
    world: &mut JavaView<'_, W>,
    from: JavaPos,
    nylium: JavaBlock,
) -> Option<JavaPos> {
    if !world.is_air(from) {
        return None;
    }
    let floor = settle(world, from, |world, at| !world.is_air(at.below()))?;
    world.get_state(floor.below()).is(nylium).then_some(floor)
}

/// `minecraft:_huge_crimson_fungus_feature`, on the first crimson nylium below
/// `pos`.
pub fn _huge_crimson_fungus_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let (mut world, mut rng, from) = java_side(ctx, pos);
    let at = on_nylium(&mut world, from, java::CRIMSON_NYLIUM)?;
    features::cf_crimson_fungus(&mut world, &mut rng, at).then(|| to_bedrock(at))
}

/// `minecraft:_huge_warped_fungus_feature`, on the first warped nylium below
/// `pos`.
pub fn _huge_warped_fungus_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let (mut world, mut rng, from) = java_side(ctx, pos);
    let at = on_nylium(&mut world, from, java::WARPED_NYLIUM)?;
    features::cf_warped_fungus(&mut world, &mut rng, at).then(|| to_bedrock(at))
}

/// `minecraft:_twisting_vines_cluster_feature`, around a floor right below
/// `pos`.
pub fn _twisting_vines_cluster_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let (mut world, mut rng, at) = java_side(ctx, pos);
    features::cf_twisting_vines(&mut world, &mut rng, at).then_some(pos)
}

/// `minecraft:_weeping_vines_cluster_feature`, around a ceiling right above
/// `pos`.
pub fn _weeping_vines_cluster_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let (mut world, mut rng, at) = java_side(ctx, pos);
    features::cf_weeping_vines(&mut world, &mut rng, at).then_some(pos)
}

/// `minecraft:nether_fossil_feature`: one of the shipped
/// `structures/nether_fossils` on the first floor below `pos` that is above
/// the lava sea, and sometimes a dried ghast between its bones.
pub fn nether_fossil_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let floor = (SEA_LEVEL + 1..pos.y.min(ctx.world.max_y()))
        .rev()
        .map(|y| BlockPos { y, ..pos })
        .find(|&at| bb::air(ctx.get(at.above())) && props::is_solid(ctx.get(at)))?;
    let rotation = ctx.rng.next_int(4) as u8;
    let pick = ctx.rng.next_int(NETHER_FOSSILS.len() as i32) as usize;
    let template = &STRUCTURE_TEMPLATES[usize::from(NETHER_FOSSILS[pick])];
    for (_, cell, entry) in template.cells() {
        let state = template.state(entry, rotation);
        if state[0] != bb::AIR {
            place_state(ctx, world_pos(floor, cell, rotation), state);
        }
    }
    if ctx.rng.chance(DRIED_GHAST.0, DRIED_GHAST.1) {
        let bones = template.bounding_box(floor, rotation);
        let at = BlockPos::new(
            ctx.rng.next_int_inclusive(bones.min.x, bones.max.x),
            floor.y,
            ctx.rng.next_int_inclusive(bones.min.z, bones.max.z),
        );
        let facing = [
            bb::DRIED_GHAST_SOUTH,
            bb::DRIED_GHAST_WEST,
            bb::DRIED_GHAST_NORTH,
            bb::DRIED_GHAST_EAST,
        ][ctx.rng.next_int(4) as usize];
        if ctx.get(at) == bb::AIR {
            ctx.set(at, facing);
        }
    }
    Some(floor)
}
