//! The Nether's built-ins: deltas, basalt columns and pillars, huge fungi,
//! vines and fossils.
//!
//! The packs name them and say how often and where they are tried; what they
//! build follows Java's algorithms (`unastar_noise::features`), which the two
//! editions got together in 1.16. Their rules draw any height, so the features
//! that stand on ground look for it below that height, as Java did before it
//! moved the search into its placement data.
//!
//! The rules' attempts are BDS's own, place for place. Measured here: the huge
//! fungi, that a pillar and a weeping cluster start right under a ceiling, and
//! rotation, template and foot of the fossils.
//!
//! **unmeasured: to confirm by BDS fixture**: the rest, which draws from a
//! random of its own, and the values here.

use unastar_noise::features::generated as features;
use unastar_noise::features::java_blocks::{blocks as java, states};
use unastar_noise::features::kinds::nether::column_can_place_at;
use unastar_noise::features::{
    BlockPos as JavaPos, FeatureRandom, FeatureWorld, JavaBlock, JavaState,
};
use unastar_noise::nether_settings::SEA_LEVEL;

use super::super::JavaDimension;
use super::super::generated::{NETHER_FOSSILS, STRUCTURE_TEMPLATES, bb, props};
use super::super::java_view::{JavaView, nether_biome_of, to_bedrock, to_java};
use super::super::rng::BedrockRandom;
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

/// The blocks of one kind of huge fungus.
struct Fungus {
    nylium: JavaBlock,
    stem: JavaState,
    hat: JavaState,
    /// Only the crimson hat has vines, and only it draws for them.
    vines: bool,
}

const CRIMSON: Fungus = Fungus {
    nylium: java::CRIMSON_NYLIUM,
    stem: states::CRIMSON_STEM,
    hat: states::NETHER_WART_BLOCK,
    vines: true,
};

const WARPED: Fungus = Fungus {
    nylium: java::WARPED_NYLIUM,
    stem: states::WARPED_STEM,
    hat: states::WARPED_WART_BLOCK,
    vines: false,
};

/// What a huge fungus grows through and its search for ground ignores.
const PLANTS: [JavaBlock; 12] = [
    java::CRIMSON_ROOTS,
    java::WARPED_ROOTS,
    java::NETHER_SPROUTS,
    java::CRIMSON_FUNGUS,
    java::WARPED_FUNGUS,
    java::BROWN_MUSHROOM,
    java::RED_MUSHROOM,
    java::WEEPING_VINES,
    java::WEEPING_VINES_PLANT,
    java::TWISTING_VINES,
    java::TWISTING_VINES_PLANT,
    java::FIRE,
];

fn is_open<W: BlockWorld>(world: &mut JavaView<'_, W>, at: JavaPos) -> bool {
    let state = world.get_state(at);
    state.is_air() || PLANTS.iter().any(|&plant| state.is(plant))
}

/// Java's huge fungus with BDS's draws, on the first floor below `pos`; a
/// height inside the rock goes on down through it.
///
/// Matched with 768 BDS chunks of three seeds: which attempts grow, how high
/// and how thick, and the warped hats block for block. Two draws differ from
/// Java: an attempt draws its height before it looks for ground, so a failed one
/// also takes two, and outside the hat's core the hat's block comes before the
/// light.
fn huge_fungus<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
    kind: &Fungus,
) -> Option<BlockPos> {
    let from = to_java(BlockPos {
        y: pos.y.min(ctx.world.max_y() - 1),
        ..pos
    });
    let rng = &mut *ctx.rng;
    let mut world = JavaView::new(
        &mut *ctx.world,
        JavaDimension::Nether,
        ctx.seed,
        ChunkPos::new(pos.x >> 4, pos.z >> 4),
        &nether_biome_of,
    );
    let world = &mut world;
    let mut height = rng.next_int_inclusive(4, 13);
    if rng.next_int(12) == 0 {
        height *= 2;
    }
    let lowest = world.min_y();
    let open = (lowest + 1..=from.y)
        .rev()
        .map(|y| from.with_y(y))
        .find(|&at| is_open(world, at))?;
    let base = settle(world, open, |world, at| !is_open(world, at.below()))?;
    if !world.get_state(base.below()).is(kind.nylium) || base.y + height + 1 >= world.gen_depth() {
        return None;
    }
    let thick = rng.probability(0.06);
    world.set_state(base, states::AIR);
    let reach = i32::from(thick);
    for dx in -reach..=reach {
        for dz in -reach..=reach {
            let corner = thick && dx != 0 && dz != 0;
            for dy in 0..height {
                let at = base.offset(dx, dy, dz);
                if is_open(world, at) && (!corner || rng.probability(0.1)) {
                    world.set_state(at, kind.stem);
                }
            }
        }
    }
    fungus_hat(world, rng, kind, base, height, thick);
    Some(to_bedrock(base))
}

fn fungus_hat<W: BlockWorld>(
    world: &mut JavaView<'_, W>,
    rng: &mut BedrockRandom,
    kind: &Fungus,
    base: JavaPos,
    height: i32,
    thick: bool,
) {
    let layers = (rng.next_int(1 + height / 3) + 5).min(height);
    let lowest = height - layers;
    for dy in lowest..=height {
        let mut radius = if dy < height - rng.next_int(3) { 2 } else { 1 };
        if layers > 8 && dy < lowest + 4 {
            radius = 3;
        }
        radius += i32::from(thick);
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                let (edge_x, edge_z) = (dx.abs() == radius, dz.abs() == radius);
                let core = !edge_x && !edge_z && dy != height;
                let at = base.offset(dx, dy, dz);
                if !is_open(world, at) {
                    continue;
                }
                if dy < lowest + 3 {
                    // The ragged rim.
                    if core {
                        continue;
                    }
                    if world.get_state(at.below()).is(kind.hat.block()) {
                        world.set_state(at, kind.hat);
                    } else if rng.probability(0.15) {
                        world.set_state(at, kind.hat);
                        if kind.vines && rng.next_int(11) == 0 {
                            hanging_vine(world, rng, at.below());
                        }
                    }
                    continue;
                }
                let (is_hat, is_light) = if core {
                    let light = rng.probability(0.1);
                    (!light && rng.probability(0.2), light)
                } else {
                    let (hat, light) = if edge_x && edge_z {
                        (0.7, 0.01)
                    } else {
                        (0.98, 5.0e-4)
                    };
                    let hat = rng.probability(hat);
                    (hat, !hat && rng.probability(light))
                };
                if is_hat {
                    world.set_state(at, kind.hat);
                    if kind.vines {
                        // Java hangs a vine here now and then, BDS never does.
                        rng.next_u32();
                    }
                } else if is_light {
                    world.set_state(at, states::SHROOMLIGHT);
                }
            }
        }
    }
}

/// One to five weeping vines down from `at`.
///
/// **unmeasured: to confirm by BDS fixture**: what two of the draws do. The
/// length fits 11 of 16 vines, so a crimson hat is BDS's up to its first vine
/// and often not after it.
fn hanging_vine<W: BlockWorld>(
    world: &mut JavaView<'_, W>,
    rng: &mut BedrockRandom,
    mut at: JavaPos,
) {
    if !is_open(world, at) {
        return;
    }
    let length = rng.next_int_inclusive(1, 5);
    rng.skip(2);
    for block in 1..=length {
        if !is_open(world, at) {
            return;
        }
        let age = rng.next_int_inclusive(23, 25);
        let below = at.below();
        let ends = block == length || !is_open(world, below);
        world.set_state(
            at,
            if ends {
                states::WEEPING_VINES.with_int("age", age)
            } else {
                states::WEEPING_VINES_PLANT
            },
        );
        at = below;
    }
}

/// `minecraft:_huge_crimson_fungus_feature`.
pub fn _huge_crimson_fungus_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    huge_fungus(ctx, pos, &CRIMSON)
}

/// `minecraft:_huge_warped_fungus_feature`.
pub fn _huge_warped_fungus_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    huge_fungus(ctx, pos, &WARPED)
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
/// `structures/nether_fossils`, standing on the first floor below `pos` that is
/// above the lava sea, and sometimes a dried ghast between its bones.
///
/// Rotation and template are BDS's first two draws. **unmeasured: to confirm by
/// BDS fixture**: the height. In 768 BDS chunks 7 of 35 rolls stand, some far
/// above the rule's height.
pub fn nether_fossil_feature<W: BlockWorld>(
    ctx: &mut Ctx<'_, W>,
    pos: BlockPos,
) -> Option<BlockPos> {
    let floor = (SEA_LEVEL + 1..pos.y.min(ctx.world.max_y()))
        .rev()
        .map(|y| BlockPos { y, ..pos })
        .find(|&at| bb::air(ctx.get(at.above())) && props::is_solid(ctx.get(at)))?;
    let foot = floor.above();
    let rotation = ctx.rng.next_int(4) as u8;
    let pick = ctx.rng.next_int(NETHER_FOSSILS.len() as i32) as usize;
    let template = &STRUCTURE_TEMPLATES[usize::from(NETHER_FOSSILS[pick])];
    for (_, cell, entry) in template.cells() {
        let state = template.state(entry, rotation);
        if state[0] != bb::AIR {
            place_state(ctx, world_pos(foot, cell, rotation), state);
        }
    }
    if ctx.rng.chance(DRIED_GHAST.0, DRIED_GHAST.1) {
        let bones = template.bounding_box(foot, rotation);
        let at = BlockPos::new(
            ctx.rng.next_int_inclusive(bones.min.x, bones.max.x),
            foot.y,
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
