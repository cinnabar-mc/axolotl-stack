//! Bubble columns lift and pull mobs and items.
//!
//! The pushes are those BDS 1.26.51 gives a player's body, which the movement
//! rules replay bit for bit (`unastar_rules::movement`, `bubble_columns`). That
//! mobs and items get the same is not measured. Ender pearls have a rule of
//! their own (`entity::projectile::pearl`).

use glam::DVec3;
use unastar_rules::movement::BlockKind;

use super::BlockSource;
use crate::registry::collision::Aabb;

/// What each block of a column adds to the speed, and where that ends: inside,
/// and at its top with air above.
const UP: (f64, f64) = (0.06, 0.7);
const UP_TOP: (f64, f64) = (0.1, 1.8);
const DOWN: (f64, f64) = (0.03, 0.3);
const DOWN_TOP: (f64, f64) = (0.03, 0.9);
/// A box overlapping a cell by no more than this only touches it.
const TOUCH: f64 = 1.0e-7;

/// Pushes `velocity` once for each column block that `aabb` is in, in the order
/// a player's body meets them.
pub(super) fn push(blocks: &impl BlockSource, aabb: Aabb, velocity: &mut DVec3) {
    let kind = |x, y, z| {
        blocks
            .block_at(glam::IVec3::new(x, y, z))
            .map(|state| unastar_data::motion::block(state).kind)
    };
    let min = (aabb.min + DVec3::splat(TOUCH)).floor().as_ivec3();
    let max = (aabb.max - DVec3::splat(TOUCH)).floor().as_ivec3();
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let Some(BlockKind::BubbleColumn { down }) = kind(x, y, z) else {
                    continue;
                };
                let top = kind(x, y + 1, z) == Some(BlockKind::Air);
                let v = &mut velocity.y;
                *v = match (down, top) {
                    (false, false) => (*v + UP.0).min(UP.1),
                    (false, true) => (*v + UP_TOP.0).min(UP_TOP.1),
                    (true, false) => (*v - DOWN.0).max(-DOWN.1),
                    (true, true) => (*v - DOWN_TOP.0).max(-DOWN_TOP.1),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::IVec3;

    use super::super::step_body;
    use super::super::tests::TestBlocks;
    use crate::entity::components::PhysicsBody;
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    use crate::world::chunk::blocks::WATER;

    use super::*;

    /// A pool on a floor at y 0 with water to y 20; the middle 3 x 3 are columns.
    fn pool(down: bool) -> TestBlocks {
        let registry = BlockRegistry::vanilla();
        let column = registry.get_by_name("minecraft:bubble_column").unwrap();
        let column = column
            .with_state_value(
                column.default_state_id,
                "drag_down",
                StateValue::Byte(u8::from(down)),
            )
            .unwrap();
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        for (x, z) in (-4..=4).flat_map(|x| (-4..=4).map(move |z| (x, z))) {
            for y in 1..=20 {
                let at = IVec3::new(x, y, z);
                if x.abs() <= 1 && z.abs() <= 1 {
                    blocks.set_state(at, column);
                    blocks.second_layer.insert(at, *WATER);
                } else {
                    blocks.set_state(at, *WATER);
                }
            }
        }
        blocks
    }

    /// The heights a body put at `from` reaches, tick by tick.
    fn heights(body: PhysicsBody, down: bool, from: f64) -> Vec<f64> {
        let blocks = pool(down);
        let (mut feet, mut velocity) = (DVec3::new(0.5, from, 0.5), DVec3::ZERO);
        let mut on_ground = false;
        (0..200)
            .map(|age| {
                feet = step_body(&blocks, &body, feet, &mut velocity, &mut on_ground, age);
                feet.y
            })
            .collect()
    }

    #[test]
    fn a_column_lifts_mobs_and_items_and_a_whirlpool_sinks_them() {
        for body in [PhysicsBody::ITEM, PhysicsBody::living(0.9, 1.4)] {
            let lifted = heights(body, false, 1.0);
            assert!(lifted.iter().any(|y| *y > 19.0), "{body:?}: {lifted:?}");
            let fastest = lifted.windows(2).map(|w| w[1] - w[0]);
            assert!(fastest.fold(0.0, f64::max) <= UP_TOP.1);
            assert!(lifted.windows(2).any(|w| w[1] < w[0]), "it falls back");
            let sunk = heights(body, true, 15.0);
            assert_eq!(sunk.last(), Some(&1.0), "{body:?}: {sunk:?}");
        }
    }
}
