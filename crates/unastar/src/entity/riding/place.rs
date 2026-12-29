//! Where a rider stands after a ride.
//!
//! The published rule for `dismount_mode` `default`: a valid ground position
//! around the mount, or the centre of the mount's box when there is none. A
//! valid position has room for the rider's box, ground at most [`MAX_DROP`]
//! below, no lava, and a way to it from the mount's own space, so a ride
//! never carries anyone through a wall or a roof. Which side is tried first
//! is ours. With `on_top_center` the rider stands on the middle of the mount's
//! box, also where a ceiling leaves no room for its head
//! (docs/quirks/bds.md); with less than [`LOW_ROOM`] there, which was not asked,
//! beside it. With
//! `look_direction` it stands on the middle of the block next to the mount it
//! looks to, unless that is lava; where it cannot, beside the mount (ours).

use glam::DVec3;

use crate::entity::mob::components::riding::GetOff;
use crate::entity::systems::physics::{
    LayeredBlocks, collides_with_blocks, living_liquid, move_aabb,
};
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;

/// Farthest down the ground may be.
const MAX_DROP: f64 = 3.0;
/// The room over a mount that is enough to get off onto it: BDS 1.26.71 put
/// riders into 1.13 blocks.
const LOW_ROOM: f64 = 1.0;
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
    /// How far above its feet its seats are counted from: a player's from its
    /// eyes, which are its position to clients. Its shoulders are authored 0.2
    /// below that.
    pub seat_rise: f64,
    pub get_off: GetOff,
}

/// Where a rider is put.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub feet: DVec3,
    /// It stands on the ground there, or has none under it.
    pub on_ground: bool,
}

/// Unit vector `yaw` degrees faces along (0 faces +z, 90 faces −x).
pub(crate) fn facing(yaw: f32) -> DVec3 {
    let radians = f64::from(yaw).to_radians();
    DVec3::new(-radians.sin(), 0.0, radians.cos())
}

/// Where a rider with a box `width` by `height` that looks to the yaw `look`
/// goes when it leaves `mount`.
pub fn spot(
    blocks: &impl LayeredBlocks,
    mount: &MountPlace,
    look: f32,
    width: f64,
    height: f64,
) -> Spot {
    let chosen = match mount.get_off {
        GetOff::Beside => None,
        GetOff::OnTop => {
            let top = mount.feet + DVec3::Y * mount.height;
            let room = Aabb::from_feet(top, width, height.min(LOW_ROOM));
            (!collides_with_blocks(blocks, room)).then_some(Spot {
                feet: top,
                on_ground: true,
            })
        }
        GetOff::WhereLooking => {
            // One of the eight blocks around the mount's.
            let middle = |at: f64, along: f64| at.floor() + along.round() + 0.5 - at;
            let (feet, look) = (mount.feet, facing(look));
            let step = DVec3::new(middle(feet.x, look.x), 0.0, middle(feet.z, look.z));
            stand(blocks, mount, step, width, height)
        }
    };
    chosen.unwrap_or_else(|| beside(blocks, mount, width, height))
}

/// The ground `step` from the middle of `mount`, if a rider can get there and
/// stand on it.
fn stand(
    blocks: &impl LayeredBlocks,
    mount: &MountPlace,
    step: DVec3,
    width: f64,
    height: f64,
) -> Option<Spot> {
    RISES.iter().find_map(|&rise| {
        let from = mount.feet + DVec3::Y * rise;
        // The way there is straight up in the mount's column, then
        // across; what fits through is no bigger than the mount was.
        let body = Aabb::from_feet(mount.feet, width.min(mount.width), height.min(mount.height));
        let up = DVec3::Y * rise;
        let stand = Aabb::from_feet(from + step, width, height);
        if collides_with_blocks(blocks, body.expand_towards(up))
            || collides_with_blocks(blocks, body.offset(up).expand_towards(step))
            || collides_with_blocks(blocks, stand)
        {
            return None;
        }
        let fall = DVec3::NEG_Y * (rise + MAX_DROP);
        let landed = move_aabb(blocks, stand, fall, 0.0, false);
        (landed.on_ground && living_liquid(blocks, landed.aabb) != Some(LiquidKind::Lava)).then(
            || Spot {
                feet: landed.aabb.feet(),
                on_ground: true,
            },
        )
    })
}

fn beside(blocks: &impl LayeredBlocks, mount: &MountPlace, width: f64, height: f64) -> Spot {
    // Between boxes, so a diagonal side is far enough too.
    let reach = (mount.width + width) / 2.0 + GAP;
    let ground = SIDES.iter().find_map(|side| {
        let across = facing(mount.yaw + side);
        let step = across * (reach / across.x.abs().max(across.z.abs()));
        stand(blocks, mount, step, width, height)
    });
    ground.unwrap_or_else(|| {
        let centre = mount.feet + DVec3::Y * (mount.height / 2.0);
        let room = !collides_with_blocks(blocks, Aabb::from_feet(centre, width, height));
        Spot {
            feet: if room { centre } else { mount.feet },
            on_ground: false,
        }
    })
}

/// The feet of an actor `width` by `height` put on the ground straight below
/// `feet`, or in the water there; `None` over lava and over nothing.
pub fn ground_below(
    blocks: &impl LayeredBlocks,
    feet: DVec3,
    width: f64,
    height: f64,
) -> Option<DVec3> {
    let mut body = Aabb::from_feet(feet, width, height);
    while body.min.y >= f64::from(blocks.build_range().start) {
        match living_liquid(blocks, body) {
            Some(LiquidKind::Water) => return Some(body.feet()),
            Some(LiquidKind::Lava) => return None,
            None => {}
        }
        let moved = move_aabb(blocks, body, DVec3::NEG_Y, 0.0, false);
        body = moved.aabb;
        if moved.on_ground {
            let burns = living_liquid(blocks, body) == Some(LiquidKind::Lava);
            return (!burns).then(|| body.feet());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::systems::physics::tests::TestBlocks;
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    use glam::IVec3;

    const PIG: MountPlace = MountPlace {
        feet: DVec3::new(0.5, 65.0, 0.5),
        yaw: 0.0,
        width: 0.9,
        height: 0.9,
        seat_rise: 0.0,
        get_off: GetOff::Beside,
    };

    /// The feet of a player that leaves `mount`.
    fn leave(blocks: &TestBlocks, mount: &MountPlace) -> DVec3 {
        beside(blocks, mount, 0.6, 1.8).feet
    }

    /// `look_direction`: the middle of the block next to the mount, unless
    /// there is lava.
    #[test]
    fn a_strider_lets_its_rider_off_where_it_looks() {
        let strider = MountPlace {
            feet: DVec3::new(0.7, 65.0, 0.3),
            get_off: GetOff::WhereLooking,
            ..PIG
        };
        let leave = |blocks: &TestBlocks, look| spot(blocks, &strider, look, 0.6, 1.8).feet;
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for (look, x, z) in [(0.0, 0.5, 1.5), (-90.0, 1.5, 0.5), (135.0, -0.5, -0.5)] {
            let feet = leave(&blocks, look);
            assert!((feet - DVec3::new(x, 65.0, z)).length() < 1e-9, "{feet}");
        }
        blocks.set(IVec3::new(0, 65, 1), "minecraft:lava");
        assert_eq!(
            leave(&blocks, 0.0),
            super::beside(&blocks, &strider, 0.6, 1.8).feet
        );
    }

    #[test]
    fn a_rider_steps_off_to_the_right_onto_the_ground() {
        let blocks = TestBlocks::floor("minecraft:stone", 64);
        let feet = leave(&blocks, &PIG);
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
        assert_eq!(leave(&blocks, &PIG), PIG.feet);
    }

    /// A lid between a low mount and the step it could climb: the step is
    /// free, the way up is not.
    #[test]
    fn a_rider_never_leaves_through_a_lid_over_a_low_mount() {
        let trapdoor = BlockRegistry::vanilla()
            .get_by_name("minecraft:trapdoor")
            .unwrap();
        let top = StateValue::Byte(1);
        let lid = trapdoor
            .with_state_value(trapdoor.default_state_id, "upside_down_bit", top)
            .unwrap();
        let mut blocks = pit();
        let low = MountPlace {
            width: 0.4,
            height: 0.7,
            ..PIG
        };
        assert_eq!(leave(&blocks, &low).y, 66.0);
        blocks.set_state(IVec3::new(0, 65, 0), lid);
        assert_eq!(leave(&blocks, &low), low.feet);
    }

    #[test]
    fn a_rider_leaves_a_low_overhang_at_its_open_side() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for x in 0..=4 {
            for z in -4..=4 {
                blocks.set(IVec3::new(x, 66, z), "minecraft:stone");
            }
        }
        let feet = leave(&blocks, &PIG);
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
        assert_eq!(leave(&pit(), &PIG).y, 66.0);
    }

    #[test]
    fn a_rider_without_ground_around_stays_in_the_mounts_box() {
        // Over a void, and walled in.
        let void = TestBlocks::default();
        let centre = PIG.feet + DVec3::Y * 0.45;
        assert_eq!(leave(&void, &PIG), centre);
        let mut shaft = TestBlocks::floor("minecraft:stone", 64);
        for (x, z) in SHAFT {
            for y in 65..68 {
                shaft.set(IVec3::new(x, y, z), "minecraft:stone");
            }
        }
        assert_eq!(leave(&shaft, &PIG), centre);
        // Under a ceiling the centre has no room, so its feet.
        shaft.set(IVec3::new(0, 67, 0), "minecraft:stone");
        assert_eq!(leave(&shaft, &PIG), PIG.feet);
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

    /// 1.13 blocks over a happy ghast, as recorded, are room enough; none is not.
    #[test]
    fn a_rider_gets_off_onto_the_top_under_a_low_ceiling() {
        let mount = MountPlace {
            feet: DVec3::new(0.5, 65.866, 0.5),
            yaw: 0.0,
            width: 4.0,
            height: 4.0,
            seat_rise: 0.0,
            get_off: GetOff::OnTop,
        };
        for (ceiling, onto_it) in [(71, true), (70, false)] {
            let mut blocks = TestBlocks::floor("minecraft:stone", 64);
            for z in -8..=8 {
                for x in -8..=8 {
                    blocks.set(IVec3::new(x, ceiling, z), "minecraft:stone");
                }
            }
            let spot = spot(&blocks, &mount, 0.0, 0.6, 1.8);
            let top = mount.feet + DVec3::Y * 4.0;
            assert_eq!(spot.feet == top, onto_it, "ceiling at {ceiling}: {spot:?}");
        }
    }

    #[test]
    fn a_rider_is_not_put_into_lava() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 64);
        for z in -4..=4 {
            for x in -4..=-1 {
                blocks.set(IVec3::new(x, 65, z), "minecraft:lava");
            }
        }
        let feet = leave(&blocks, &PIG);
        assert!(feet.x > 0.5, "{feet}");
    }
}
