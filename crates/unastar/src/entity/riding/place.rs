//! Where a rider stands after a ride.
//!
//! The published rule for `dismount_mode` `default`: a valid ground position
//! around the mount, or the centre of the mount's box when there is none. A
//! valid position has room for the rider's box, ground at most [`MAX_DROP`]
//! below, no lava, and a way to it from the mount's own space, so a ride
//! never carries anyone through a wall or a roof. Which side is tried first
//! is ours.

use glam::DVec3;

use crate::entity::systems::physics::{
    BlockSource, collides_with_blocks, living_liquid, move_aabb,
};
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;

/// Farthest down the ground may be.
const MAX_DROP: f64 = 3.0;
/// Between the mount's box and the rider's.
const GAP: f64 = 0.05;
/// How far above the mount's feet the rider may leave it: level, or up a
/// one-block step.
const RISES: [f64; 2] = [0.0, 1.0];
/// Degrees from the mount's yaw, in the order they are tried: its right, its
/// left, then behind and ahead.
const SIDES: [f32; 8] = [90.0, -90.0, 135.0, -135.0, 180.0, 45.0, -45.0, 0.0];

/// A mount's feet, yaw and box, kept for a rider whose mount is gone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MountPlace {
    pub feet: DVec3,
    pub yaw: f32,
    pub width: f64,
    pub height: f64,
}

/// Unit vector `yaw` degrees faces along (0 faces +z, 90 faces −x).
pub(crate) fn facing(yaw: f32) -> DVec3 {
    let radians = f64::from(yaw).to_radians();
    DVec3::new(-radians.sin(), 0.0, radians.cos())
}

/// The feet of a rider with a box `width` by `height` that leaves `mount`.
pub fn beside(blocks: &impl BlockSource, mount: &MountPlace, width: f64, height: f64) -> DVec3 {
    // Between boxes, so a diagonal side is far enough too.
    let reach = (mount.width + width) / 2.0 + GAP;
    let ground = SIDES.iter().find_map(|side| {
        let across = facing(mount.yaw + side);
        let step = across * (reach / across.x.abs().max(across.z.abs()));
        RISES.iter().find_map(|&rise| {
            let from = mount.feet + DVec3::Y * rise;
            // What fits through is no bigger than the mount was.
            let way = Aabb::from_feet(from, width.min(mount.width), height.min(mount.height))
                .expand_towards(step);
            let stand = Aabb::from_feet(from + step, width, height);
            if collides_with_blocks(blocks, way) || collides_with_blocks(blocks, stand) {
                return None;
            }
            let fall = DVec3::NEG_Y * (rise + MAX_DROP);
            let landed = move_aabb(blocks, stand, fall, 0.0, false);
            (landed.on_ground && living_liquid(blocks, landed.aabb) != Some(LiquidKind::Lava))
                .then(|| landed.aabb.feet())
        })
    });
    ground.unwrap_or_else(|| {
        let centre = mount.feet + DVec3::Y * (mount.height / 2.0);
        if collides_with_blocks(blocks, Aabb::from_feet(centre, width, height)) {
            mount.feet
        } else {
            centre
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::systems::physics::tests::TestBlocks;
    use glam::IVec3;

    const PIG: MountPlace = MountPlace {
        feet: DVec3::new(0.5, 65.0, 0.5),
        yaw: 0.0,
        width: 0.9,
        height: 0.9,
    };

    #[test]
    fn a_rider_steps_off_to_the_right_onto_the_ground() {
        let blocks = TestBlocks::floor("minecraft:stone", 64);
        let feet = beside(&blocks, &PIG, 0.6, 1.8);
        // Facing +z, the right is -x.
        assert!(
            (feet - DVec3::new(-0.3, 65.0, 0.5)).length() < 1e-9,
            "{feet}"
        );
    }

    /// The ground beside a covered trench has room, but the only way there is
    /// through the cover.
    #[test]
    fn a_rider_never_leaves_through_a_roof() {
        let mut blocks = pit();
        blocks.set(IVec3::new(0, 66, 0), "minecraft:stone");
        assert_eq!(beside(&blocks, &PIG, 0.6, 1.8), PIG.feet);
    }

    #[test]
    fn a_rider_leaves_a_low_overhang_at_its_open_side() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for x in 0..=4 {
            for z in -4..=4 {
                blocks.set(IVec3::new(x, 66, z), "minecraft:stone");
            }
        }
        let feet = beside(&blocks, &PIG, 0.6, 1.8);
        assert!(
            (feet - DVec3::new(-0.3, 65.0, 0.5)).length() < 1e-9,
            "{feet}"
        );
    }

    /// A floor with a hole one block deep under the mount.
    fn pit() -> TestBlocks {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for x in -4i32..=4 {
            for z in -4i32..=4 {
                if (x, z) != (0, 0) {
                    blocks.set(IVec3::new(x, 65, z), "minecraft:stone");
                }
            }
        }
        blocks
    }

    #[test]
    fn a_rider_climbs_out_of_a_pit_one_block_deep() {
        assert_eq!(beside(&pit(), &PIG, 0.6, 1.8).y, 66.0);
    }

    #[test]
    fn a_rider_without_ground_around_stays_in_the_mounts_box() {
        // Over a void, and walled in.
        let void = TestBlocks::default();
        let centre = PIG.feet + DVec3::Y * 0.45;
        assert_eq!(beside(&void, &PIG, 0.6, 1.8), centre);
        let mut shaft = TestBlocks::floor("minecraft:stone", 64);
        for (x, z) in SHAFT {
            for y in 65..68 {
                shaft.set(IVec3::new(x, y, z), "minecraft:stone");
            }
        }
        assert_eq!(beside(&shaft, &PIG, 0.6, 1.8), centre);
        // Under a ceiling the centre has no room, so its feet.
        shaft.set(IVec3::new(0, 67, 0), "minecraft:stone");
        assert_eq!(beside(&shaft, &PIG, 0.6, 1.8), PIG.feet);
    }

    const SHAFT: [(i32, i32); 8] = [
        (-1, -1),
        (-1, 0),
        (-1, 1),
        (0, -1),
        (0, 1),
        (1, -1),
        (1, 0),
        (1, 1),
    ];

    #[test]
    fn a_rider_is_not_put_into_lava() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for z in -4..=4 {
            for x in -4..=-1 {
                blocks.set(IVec3::new(x, 65, z), "minecraft:lava");
            }
        }
        let feet = beside(&blocks, &PIG, 0.6, 1.8);
        assert!(feet.x > 0.5, "{feet}");
    }
}
