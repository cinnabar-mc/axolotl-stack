//! Pillager outposts as BDS builds them: in code, without jigsaws.
//!
//! The tower turns about the corner of the start chunk. In each quarter around it may
//! stand one tent, cage, log pile or target; everything is drawn from the random that
//! chose the chunk, read on. So come out the rotation of all 72 outposts saved at seeds
//! 12345, 987654321 and -7, and kind, rotation and place of all 220 features beside
//! them (`tests/fixtures/bds_1_26_51_outposts.json` of the server).
//!
//! A feature stands on the ground at its middle (205 of 220; the others are off by a
//! block or a few) and not on water or ice. Known gaps: 24 features more are drawn where
//! BDS has none on dry land, and 28 towers do not stand exactly on the ground at their
//! middle.

use super::jigsaw_place::{PoolElementPiece, element_box};
use crate::features::random::PieceRandom;
use crate::features::{BlockPos, Heightmap};
use crate::structures::context::StructureContext;
use crate::structures::jigsaw::{self, PoolElement};
use crate::structures::piece::StructurePiece;
use crate::structures::start::{GenContext, GenerationStub};
use crate::structures::transform::{Mirror, Rotation, transform};

/// Side of the tower.
const TOWER: i32 = 15;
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
    let features = places.into_iter().filter_map(|(x, z)| {
        (rng.next_float() < 0.9).then(|| Feature {
            quarter_turns: rng.next_int_bounded(4) as usize,
            kind: rng.next_int_bounded(FEATURES.len() as i32) as usize,
            x,
            z,
        })
    });
    let features = features.collect();
    (quarter_turns, features)
}

/// The element of a pool that is the template `name`.
fn element_of(pool: &str, name: &str) -> &'static PoolElement {
    let pool = jigsaw::pool(pool).unwrap_or_else(|| panic!("no pool {pool}"));
    (pool.elements.iter().map(|(element, _)| element))
        .find(
            |element| matches!(element, PoolElement::Single { template, .. } if *template == name),
        )
        .unwrap_or_else(|| panic!("{} has no {name}", pool.name))
}

/// `element` turned about (x, z), on the ground at `middle` of it.
fn piece(
    ctx: &dyn StructureContext,
    element: &'static PoolElement,
    (x, z): (i32, i32),
    quarter_turns: usize,
    middle: (i32, i32),
) -> (PoolElementPiece, (i32, i32)) {
    let rotation = Rotation::ALL[quarter_turns % 4];
    let origin = BlockPos::new(0, 0, 0);
    let middle = BlockPos::new(middle.0, 0, middle.1);
    let middle = transform(middle, Mirror::None, rotation, origin);
    let middle = (x + middle.x, z + middle.z);
    let y = ctx.first_free_height(middle.0, middle.1, Heightmap::WorldSurfaceWg);
    let position = BlockPos::new(x, y, z);
    let bbox = element_box(element, position, rotation);
    let piece = PoolElementPiece::new(element, position, 1, rotation, bbox, false);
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
            let towers = jigsaw::pool("minecraft:pillager_outpost/towers").expect("the towers");
            let tower = &towers.elements[0].0;
            let middle = (TOWER / 2, TOWER / 2);
            let (tower, _) = piece(ctx, tower, (x, z), quarter_turns, middle);
            let mut pieces: Vec<Box<dyn StructurePiece>> = vec![Box::new(tower)];
            for feature in features {
                let (name, wide, deep) = FEATURES[feature.kind];
                let element = element_of("minecraft:pillager_outpost/features", name);
                let corner = (x + feature.x, z + feature.z);
                let middle = (wide / 2, deep / 2);
                let (piece, middle) = piece(ctx, element, corner, feature.quarter_turns, middle);
                if !on_water(ctx, middle) {
                    pieces.push(Box::new(piece));
                }
            }
            pieces
        }),
    })
}
