//! Pillager outposts as BDS builds them: in code, without jigsaws.
//!
//! The tower turns about the corner of the start chunk. In each quarter around it may
//! stand one tent, cage, log pile or target; everything is drawn from the random that
//! chose the chunk, read on. So come out the rotation of all 72 outposts saved at seeds
//! 12345, 987654321 and -7, and kind, rotation and place of all 220 features beside
//! them (`tests/fixtures/bds_1_26_51_outposts.json` of the server).
//!
//! The blocks are the templates': a template's air clears the ground, its marks do not.
//! Java's templates mark no pillagers, so a build with those has a tower without them.
//!
//! A feature stands on the ground at its middle (205 of 220; the others are off by a
//! block or a few) and not on water or ice. Known gaps: 24 features more are drawn where
//! BDS has none on dry land, and 28 towers do not stand exactly on the ground at their
//! middle.

use crate::features::java_blocks::blocks as b;
use crate::features::random::{FeatureRandom, PieceRandom};
use crate::features::{BlockPos, FeatureWorld, Heightmap};
use crate::structures::context::StructureContext;
use crate::structures::piece::{PieceBase, StructurePiece};
use crate::structures::processor::Processor;
use crate::structures::start::{GenContext, GenerationStub};
use crate::structures::template::place_in_world;
use crate::structures::template_data::{BlockEntityInfo, template_or_empty};
use crate::structures::template_piece::{TemplatePiece, TemplatePlacement, record_block_entities};
use crate::structures::transform::{BoundingBox, Mirror, Rotation, transform};

/// What the templates only mark. Where a jigsaw was, the ground stays.
static MARKS: Processor = Processor::BlockIgnore(&[b::STRUCTURE_BLOCK, b::JIGSAW]);
static MARKS_AND_AIR: Processor = Processor::BlockIgnore(&[b::STRUCTURE_BLOCK, b::JIGSAW, b::AIR]);
/// The share of the tower's blocks that are overgrown: 667 of 13728 in 44 saved ones.
static OVERGROWN: Processor = Processor::BlockRot {
    integrity: 0.05,
    rottable: None,
};

/// Side of the tower.
const TOWER: i32 = 15;
const TOWERS: [&str; 2] = [
    "minecraft:pillager_outpost/watchtower",
    "minecraft:pillager_outpost/watchtower_overgrown",
];
/// The features in BDS's order, with their size along x and z.
const FEATURES: [(&str, i32, i32); 7] = [
    ("minecraft:pillager_outpost/feature_cage1", 6, 6),
    ("minecraft:pillager_outpost/feature_cage2", 6, 6),
    ("minecraft:pillager_outpost/feature_cage_with_allays", 7, 7),
    ("minecraft:pillager_outpost/feature_logs", 6, 7),
    ("minecraft:pillager_outpost/feature_targets", 3, 7),
    ("minecraft:pillager_outpost/feature_tent1", 6, 7),
    ("minecraft:pillager_outpost/feature_tent2", 6, 7),
];
/// The quarters in BDS's order: whether east and whether south of the tower.
const QUARTERS: [(bool, bool); 4] = [(true, true), (false, true), (true, false), (false, false)];

/// Something beside the tower.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feature {
    /// Its place in BDS's list: two cages, the cage with allays, logs, targets, two tents.
    pub kind: usize,
    pub quarter_turns: usize,
    /// The corner it turns about, in blocks from the corner of the start chunk.
    pub x: i32,
    pub z: i32,
}

/// The rotation of an outpost's tower and what may stand around it.
pub fn draw(rng: &mut dyn PieceRandom) -> (usize, Vec<Feature>) {
    let quarter_turns = rng.next_int_bounded(4) as usize;
    // The corner of the ground the turned tower stands on.
    let west = if matches!(quarter_turns, 1 | 2) {
        -TOWER
    } else {
        0
    };
    let north = if matches!(quarter_turns, 2 | 3) {
        -TOWER
    } else {
        0
    };
    let side = |far: bool, drawn: i32| drawn + if far { 20 } else { -12 };
    let places = QUARTERS.map(|(east, south)| {
        let x = west + side(east, rng.next_int_bounded(8));
        (x, north + side(south, rng.next_int_bounded(8)))
    });
    let mut features = Vec::new();
    for (x, z) in places {
        if rng.next_float() < 0.9 {
            features.push(Feature {
                quarter_turns: rng.next_int_bounded(4) as usize,
                kind: rng.next_int_bounded(FEATURES.len() as i32) as usize,
                x,
                z,
            });
        }
    }
    (quarter_turns, features)
}

/// A template of an outpost.
#[derive(Debug)]
struct Piece {
    inner: TemplatePiece,
    /// How many seeds its chest draws; the last is its loot's.
    chest_draws: usize,
}

impl StructurePiece for Piece {
    fn base(&self) -> &PieceBase {
        self.inner.base()
    }

    fn base_mut(&mut self) -> &mut PieceBase {
        self.inner.base_mut()
    }

    fn translate(&mut self, dx: i32, dy: i32, dz: i32) {
        self.inner.translate(dx, dy, dz);
    }

    fn post_process(
        &self,
        world: &mut dyn FeatureWorld,
        ctx: &dyn StructureContext,
        rng: &mut FeatureRandom,
        chunk_box: &BoundingBox,
        chunk: (i32, i32),
        pivot: BlockPos,
    ) {
        (self.inner).post_process(world, ctx, rng, chunk_box, chunk, pivot);
    }

    fn place_drawn(
        &self,
        world: &mut dyn FeatureWorld,
        rng: &mut dyn PieceRandom,
        chunk_box: &BoundingBox,
    ) -> bool {
        let mut settings = self.inner.settings(chunk_box);
        let at = self.inner.template_position;
        let mut placed = Vec::new();
        // Which stones are overgrown, their places decide.
        let mut unused = FeatureRandom::new(0);
        place_in_world(world, at, at, &mut settings, &mut unused, &mut |entity| {
            placed.push(entity);
        });
        for entity in &mut placed {
            if let Some(BlockEntityInfo::Other { loot: Some(_), .. }) = entity.data {
                for _ in 0..self.chest_draws {
                    entity.loot_seed = Some(rng.loot_seed());
                }
            }
        }
        record_block_entities(world, &placed);
        true
    }
}

/// The template `name` turned about (x, z), on the ground at `middle` of it.
fn piece(
    ctx: &dyn StructureContext,
    name: &str,
    (x, z): (i32, i32),
    quarter_turns: usize,
    middle: (i32, i32),
    processors: Vec<&'static Processor>,
) -> (TemplatePiece, (i32, i32)) {
    let rotation = Rotation::ALL[quarter_turns % 4];
    let origin = BlockPos::new(0, 0, 0);
    let middle = BlockPos::new(middle.0, 0, middle.1);
    let middle = transform(middle, Mirror::None, rotation, origin);
    let middle = (x + middle.x, z + middle.z);
    let y = ctx.first_free_height(middle.0, middle.1, Heightmap::WorldSurfaceWg);
    let placement = TemplatePlacement {
        rotation,
        mirror: Mirror::None,
        pivot: origin,
        processors,
        apply_waterlogging: false,
        shared_random: false,
    };
    let at = BlockPos::new(x, y, z);
    let piece = TemplatePiece::new(0, template_or_empty(name), at, placement, None);
    (piece, middle)
}

/// Whether the highest block of a column is water or the ice on it.
fn on_water(ctx: &dyn StructureContext, (x, z): (i32, i32)) -> bool {
    ctx.first_free_height(x, z, Heightmap::WorldSurfaceWg)
        > ctx.first_free_height(x, z, Heightmap::OceanFloorWg)
}

/// The tower at the corner of the start chunk and the features around it.
pub fn find_generation_point<'a>(g: &mut GenContext<'a>) -> Option<GenerationStub<'a>> {
    let position = BlockPos::new(g.middle_block_x(), 0, g.middle_block_z());
    Some(GenerationStub {
        position,
        build: Box::new(|g: &mut GenContext<'_>| {
            let (ctx, x, z) = (g.ctx, g.min_block_x(), g.min_block_z());
            let (quarter_turns, features) = draw(g.piece_random());
            // The overgrown tower is laid over the clean one, stone by stone. Its chest
            // comes again now and then: 2 of 72 have the third seed, the others the
            // second.
            let mut pieces: Vec<Box<dyn StructurePiece>> = Vec::new();
            for (name, processors, chest_draws) in [
                (TOWERS[0], vec![&MARKS], 2),
                (TOWERS[1], vec![&OVERGROWN, &MARKS_AND_AIR], 1),
            ] {
                let middle = (TOWER / 2, TOWER / 2);
                let (inner, _) = piece(ctx, name, (x, z), quarter_turns, middle, processors);
                pieces.push(Box::new(Piece { inner, chest_draws }));
            }
            for feature in features {
                let (name, wide, deep) = FEATURES[feature.kind];
                let corner = (x + feature.x, z + feature.z);
                let (turns, middle) = (feature.quarter_turns, (wide / 2, deep / 2));
                let (inner, middle) = piece(ctx, name, corner, turns, middle, vec![&MARKS]);
                if !on_water(ctx, middle) {
                    let chest_draws = 0;
                    pieces.push(Box::new(Piece { inner, chest_draws }));
                }
            }
            pieces
        }),
    })
}
