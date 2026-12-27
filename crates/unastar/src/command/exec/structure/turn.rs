//! How a structure is turned: its box, and the block states and actors in it.
//!
//! The box is measured (`super`): the mirror first, `x` flipping z and `z`
//! flipping x, then quarter turns clockwise. Which value of which state names
//! which side is read off the blocks of the captured palette; the tests hold
//! it against Java Edition's own rotation and mirror through the Java to
//! Bedrock block mapping, for every Java block state.

use glam::{DVec3, IVec3};
use unastar_data::blocks::StateValue;

use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId};
use crate::server::game::block_update::support::Face;

/// A mirror, then quarter turns clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    quarter_turns: u8,
    /// East and west change places (BDS's mirror `z`).
    flip_x: bool,
    /// North and south change places (BDS's mirror `x`).
    flip_z: bool,
}

const SIDES: [Face; 4] = [Face::North, Face::East, Face::South, Face::West];

// The faces a number of each state names, in order.
const FACING: [Face; 6] = [
    Face::Down,
    Face::Up,
    Face::North,
    Face::South,
    Face::West,
    Face::East,
];
const COMPASS: [Face; 4] = [Face::South, Face::West, Face::North, Face::East];
const STAIRS: [Face; 4] = [Face::East, Face::West, Face::South, Face::North];
const CORAL: [Face; 4] = [Face::West, Face::East, Face::North, Face::South];
/// A jigsaw that looks down or up: the way its top points.
const JIGSAW_DOWN: [Face; 4] = [Face::North, Face::West, Face::South, Face::East];
const JIGSAW_UP: [Face; 4] = [Face::North, Face::East, Face::South, Face::West];
/// The rails, by the two ends of each track; a rising one climbs to its first.
static RAILS: [(Face, Face); 10] = [
    (Face::North, Face::South),
    (Face::East, Face::West),
    (Face::East, Face::West),
    (Face::West, Face::East),
    (Face::North, Face::South),
    (Face::South, Face::North),
    (Face::South, Face::East),
    (Face::South, Face::West),
    (Face::North, Face::West),
    (Face::North, Face::East),
];
/// The states that keep one value for each side, by their names' beginning.
const PER_SIDE: [&str; 3] = [
    "minecraft:connection_",
    "wall_connection_type_",
    "pale_moss_carpet_side_",
];

const fn face_name(face: Face) -> &'static str {
    match face {
        Face::Down => "down",
        Face::Up => "up",
        Face::North => "north",
        Face::South => "south",
        Face::West => "west",
        Face::East => "east",
    }
}

const fn clockwise(face: Face) -> Face {
    match face {
        Face::North => Face::East,
        Face::East => Face::South,
        Face::South => Face::West,
        Face::West => Face::North,
        Face::Down | Face::Up => face,
    }
}

impl Turn {
    /// `mirror_x` and `mirror_z` as BDS names them.
    pub(crate) const fn new(quarter_turns: u8, mirror_x: bool, mirror_z: bool) -> Self {
        Self {
            quarter_turns: quarter_turns % 4,
            flip_x: mirror_z,
            flip_z: mirror_x,
        }
    }

    const fn is_none(self) -> bool {
        self.quarter_turns == 0 && !self.flip_x && !self.flip_z
    }

    const fn mirrors(self) -> bool {
        self.flip_x != self.flip_z
    }

    /// Where the place `at` of a box of `size` goes.
    pub(crate) fn cell(self, size: IVec3, at: IVec3) -> IVec3 {
        let (w, d) = (size.x - 1, size.z - 1);
        let x = if self.flip_x { w - at.x } else { at.x };
        let z = if self.flip_z { d - at.z } else { at.z };
        let (x, z) = match self.quarter_turns {
            0 => (x, z),
            1 => (d - z, x),
            2 => (w - x, d - z),
            _ => (z, w - x),
        };
        IVec3::new(x, at.y, z)
    }

    /// Where the point `at` in a box of `size` goes.
    pub(crate) fn point(self, size: IVec3, at: DVec3) -> DVec3 {
        let (w, d) = (f64::from(size.x), f64::from(size.z));
        let x = if self.flip_x { w - at.x } else { at.x };
        let z = if self.flip_z { d - at.z } else { at.z };
        let (x, z) = match self.quarter_turns {
            0 => (x, z),
            1 => (d - z, x),
            2 => (w - x, d - z),
            _ => (z, w - x),
        };
        DVec3::new(x, at.y, z)
    }

    /// The yaw of what looked along `yaw` (0 south, 90 west), from -180 to 180.
    pub(crate) fn yaw(self, yaw: f32) -> f32 {
        if self.is_none() {
            return yaw;
        }
        let yaw = if self.flip_x { -yaw } else { yaw };
        let yaw = if self.flip_z { 180.0 - yaw } else { yaw };
        let yaw = yaw + 90.0 * f32::from(self.quarter_turns);
        (yaw + 180.0).rem_euclid(360.0) - 180.0
    }

    /// The side `face` becomes.
    fn face(self, face: Face) -> Face {
        let flipped = match face {
            Face::East | Face::West => self.flip_x,
            Face::North | Face::South => self.flip_z,
            Face::Down | Face::Up => return face,
        };
        let mut face = if flipped { face.opposite() } else { face };
        for _ in 0..self.quarter_turns {
            face = clockwise(face);
        }
        face
    }

    /// The number of what `value` names, when `order` lists the faces its
    /// numbers name.
    fn number(self, order: &[Face], value: i32) -> i32 {
        let named = usize::try_from(value).ok().and_then(|i| order.get(i));
        named
            .and_then(|face| order.iter().position(|to| *to == self.face(*face)))
            .map_or(value, |index| index as i32)
    }

    /// A `facing_direction` number.
    pub(super) fn facing(self, value: i32) -> i32 {
        self.number(&FACING, value)
    }

    fn name(self, value: &'static str) -> &'static str {
        Face::from_name(value).map_or(value, |face| face_name(self.face(face)))
    }

    /// The bits of the faces `bits` has set, by each face's bit.
    fn bits(self, order: &[(Face, i32)], bits: i32) -> i32 {
        let bit = |face: Face| {
            let own = order.iter().find(|(of, _)| *of == face);
            own.map_or(0, |(_, bit)| *bit)
        };
        let known = order.iter().fold(0, |all, (_, bit)| all | bit);
        let set = order.iter().filter(|(_, bit)| bits & bit != 0);
        set.fold(bits & !known, |out, (face, _)| out | bit(self.face(*face)))
    }

    fn rail(self, value: i32) -> i32 {
        let Some((from, to)) = usize::try_from(value).ok().and_then(|i| RAILS.get(i)) else {
            return value;
        };
        let ends = (self.face(*from), self.face(*to));
        // Flat tracks and curves name their ends in either order.
        let same = |rail: &(Face, Face)| match value {
            2..=5 => *rail == ends,
            _ => *rail == ends || (rail.1, rail.0) == ends,
        };
        let mut kind = match value {
            0 | 1 => 0..2,
            2..=5 => 2..6,
            _ => 6..10,
        };
        kind.find(|&i| same(&RAILS[i]))
            .map_or(value, |index| index as i32)
    }

    /// `huge_mushroom_bits` 1 to 9: the cap's nine places in rows from north
    /// west to south east. The others look the same from every side.
    fn mushroom(self, value: i32) -> i32 {
        if !(1..=9).contains(&value) {
            return value;
        }
        let at = IVec3::new((value - 1) % 3, 0, (value - 1) / 3);
        let to = self.cell(IVec3::splat(3), at);
        to.z * 3 + to.x + 1
    }

    /// `state` as this turn leaves it.
    pub(crate) fn state(self, registry: &BlockRegistry, state: u32) -> u32 {
        let Some(entry) = registry.get_by_runtime_id(state) else {
            return state;
        };
        if self.is_none() {
            return state;
        }
        let mut out = state;
        let mut put = |name: &str, value| {
            out = entry.with_state_value(out, name, value).unwrap_or(out);
        };
        for property in entry.data.properties {
            if let Some(value) = entry.state_value(state, property.name) {
                put(
                    property.name,
                    self.property(entry, state, property.name, value),
                );
            }
        }
        for prefix in PER_SIDE {
            if entry
                .state_value(state, &format!("{prefix}north"))
                .is_none()
            {
                continue;
            }
            for side in SIDES {
                let from = format!("{prefix}{}", face_name(side));
                if let Some(value) = entry.state_value(state, &from) {
                    put(&format!("{prefix}{}", face_name(self.face(side))), value);
                }
            }
        }
        out
    }

    /// The value the state `name` of `entry` gets; [`PER_SIDE`] states move
    /// instead.
    fn property(self, entry: &BlockEntry, state: u32, name: &str, value: StateValue) -> StateValue {
        let id = entry.string_id.as_str();
        let odd = self.quarter_turns % 2 == 1;
        match (name, value) {
            // Doors and small dripleaves name the side next to the one they
            // face, which a mirror must not take for it.
            ("minecraft:cardinal_direction", StateValue::Str(side))
                if id.ends_with("_door") || entry.block_id() == BlockId::SMALL_DRIPLEAF_BLOCK =>
            {
                let facing = Face::from_name(side).map(|side| clockwise(side).opposite());
                StateValue::Str(
                    facing.map_or(side, |facing| face_name(clockwise(self.face(facing)))),
                )
            }
            (
                "minecraft:cardinal_direction"
                | "minecraft:facing_direction"
                | "minecraft:block_face"
                | "torch_facing_direction",
                StateValue::Str(side),
            ) => StateValue::Str(self.name(side)),
            ("facing_direction", StateValue::Int(value)) => StateValue::Int(self.facing(value)),
            ("direction", StateValue::Int(value)) => {
                let order = if id.ends_with("trapdoor") {
                    &STAIRS
                } else {
                    &COMPASS
                };
                StateValue::Int(self.number(order, value))
            }
            ("weirdo_direction", StateValue::Int(value)) => {
                StateValue::Int(self.number(&STAIRS, value))
            }
            ("coral_direction", StateValue::Int(value)) => {
                StateValue::Int(self.number(&CORAL, value))
            }
            ("rotation", StateValue::Int(value)) => {
                match entry.state_value(state, "facing_direction") {
                    Some(StateValue::Int(0)) => StateValue::Int(self.number(&JIGSAW_DOWN, value)),
                    Some(StateValue::Int(1)) => StateValue::Int(self.number(&JIGSAW_UP, value)),
                    _ => StateValue::Int(value),
                }
            }
            ("coral_fan_direction", StateValue::Int(value)) if odd => StateValue::Int(1 - value),
            ("ground_sign_direction", StateValue::Int(value)) => {
                let value = if self.flip_x { -value } else { value };
                let value = if self.flip_z { 8 - value } else { value };
                StateValue::Int((value + 4 * i32::from(self.quarter_turns)).rem_euclid(16))
            }
            ("rail_direction", StateValue::Int(value)) => StateValue::Int(self.rail(value)),
            ("huge_mushroom_bits", StateValue::Int(value)) => StateValue::Int(self.mushroom(value)),
            ("vine_direction_bits" | "multi_face_direction_bits", StateValue::Int(value)) => {
                let bits = crate::server::game::block_update::support::multiface_bits(entry);
                StateValue::Int(bits.map_or(value, |(_, order)| self.bits(order, value)))
            }
            ("pillar_axis" | "portal_axis", StateValue::Str(axis)) if odd => {
                StateValue::Str(match axis {
                    "x" => "z",
                    "z" => "x",
                    other => other,
                })
            }
            ("lever_direction", StateValue::Str(direction)) => StateValue::Str(match direction {
                "up_north_south" if odd => "up_east_west",
                "up_east_west" if odd => "up_north_south",
                "down_north_south" if odd => "down_east_west",
                "down_east_west" if odd => "down_north_south",
                side => self.name(side),
            }),
            ("orientation", StateValue::Str(both)) => StateValue::Str(self.orientation(both)),
            ("minecraft:corner", StateValue::Str(corner)) if self.mirrors() => {
                StateValue::Str(match corner {
                    "inner_left" => "inner_right",
                    "inner_right" => "inner_left",
                    "outer_left" => "outer_right",
                    "outer_right" => "outer_left",
                    other => other,
                })
            }
            ("door_hinge_bit", StateValue::Byte(hinge)) if self.mirrors() => {
                StateValue::Byte(1 - hinge)
            }
            (_, value) => value,
        }
    }

    /// A crafter's front and top (`north_up`, `down_east`).
    fn orientation(self, value: &'static str) -> &'static str {
        const ALL: [&str; 12] = [
            "down_east",
            "down_north",
            "down_south",
            "down_west",
            "up_east",
            "up_north",
            "up_south",
            "up_west",
            "west_up",
            "east_up",
            "north_up",
            "south_up",
        ];
        let turned = value.split_once('_').and_then(|(front, top)| {
            let [front, top] = [front, top].map(Face::from_name);
            Some((face_name(self.face(front?)), face_name(self.face(top?))))
        });
        turned
            .and_then(|(front, top)| {
                ALL.into_iter()
                    .find(|name| name.split_once('_') == Some((front, top)))
            })
            .unwrap_or(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "java-data")]
    use unastar_noise::features::JavaState;
    #[cfg(feature = "java-data")]
    use unastar_noise::java_blocks::JAVA_TO_BEDROCK;
    #[cfg(feature = "java-data")]
    use unastar_noise::structures::transform::{Mirror, Rotation, mirror_state, rotate_state};

    /// States the mapping gives one value for every way a Java block can look,
    /// so that Java's turn says nothing about them.
    #[cfg(feature = "java-data")]
    fn lost_in_the_mapping(entry: &BlockEntry, state: u32, name: &str) -> bool {
        let id = entry.string_id.as_str();
        match name {
            // Java turns a stair's corner by a rule of its own; here the
            // blocks around it decide it again.
            "minecraft:corner" => true,
            // A hanging sign between two sides: the mapping has it face north.
            "facing_direction" => matches!(
                entry.state_value(state, "ground_sign_direction"),
                Some(StateValue::Int(sixteenth)) if sixteenth % 4 != 0
            ),
            // Java has caps Bedrock has no number for.
            "huge_mushroom_bits" | "coral_fan_direction" => true,
            "open_bit" => id == "minecraft:lever",
            "minecraft:cardinal_direction" => id == "minecraft:pumpkin",
            _ => false,
        }
    }

    /// Every Java block state, turned by Java and then mapped, is the mapped
    /// state turned here.
    #[cfg(feature = "java-data")]
    #[test]
    fn states_turn_as_java_turns_them() {
        let registry = BlockRegistry::vanilla();
        let turns = [
            (
                Turn::new(1, false, false),
                Rotation::Clockwise90,
                Mirror::None,
            ),
            (
                Turn::new(2, false, false),
                Rotation::Clockwise180,
                Mirror::None,
            ),
            (
                Turn::new(3, false, false),
                Rotation::CounterClockwise90,
                Mirror::None,
            ),
            (Turn::new(0, true, false), Rotation::None, Mirror::LeftRight),
            (Turn::new(0, false, true), Rotation::None, Mirror::FrontBack),
            (
                Turn::new(1, true, false),
                Rotation::Clockwise90,
                Mirror::LeftRight,
            ),
        ];
        let mut turned = 0;
        for (id, &bedrock) in JAVA_TO_BEDROCK.iter().enumerate() {
            let java = JavaState(u16::try_from(id).unwrap());
            for (turn, rotation, mirror) in turns {
                let want = rotate_state(mirror_state(java, mirror), rotation);
                let want = JAVA_TO_BEDROCK[usize::from(want.0)];
                let ours = turn.state(registry, bedrock);
                let entry = registry.get_by_runtime_id(ours).unwrap();
                assert_eq!(
                    entry.block_id(),
                    registry.get_by_runtime_id(want).unwrap().block_id()
                );
                for property in entry.data.properties {
                    if lost_in_the_mapping(entry, bedrock, property.name) {
                        continue;
                    }
                    assert_eq!(
                        entry.state_value(ours, property.name),
                        entry.state_value(want, property.name),
                        "{} {} of Java state {id} under {turn:?}",
                        entry.string_id,
                        property.name
                    );
                }
                turned += usize::from(ours != bedrock);
            }
        }
        assert!(turned > 100_000, "{turned} states turned");
    }

    /// Four quarter turns, and any mirror twice, change nothing: for every
    /// state of the palette, those Java does not have included.
    #[test]
    fn turning_back_gives_every_state_again() {
        let registry = BlockRegistry::vanilla();
        for entry in registry.iter() {
            for state in entry.min_state_id..=entry.max_state_id {
                let quarter = |state| Turn::new(1, false, false).state(registry, state);
                assert_eq!(
                    quarter(quarter(quarter(quarter(state)))),
                    state,
                    "{}",
                    entry.string_id
                );
                for (x, z) in [(true, false), (false, true), (true, true)] {
                    let mirror = |state| Turn::new(0, x, z).state(registry, state);
                    assert_eq!(mirror(mirror(state)), state, "{}", entry.string_id);
                }
            }
        }
    }

    #[test]
    fn a_yaw_turns_with_the_box() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} {b}");
        // South turned clockwise is west; mirror `x` turns it north and leaves
        // west alone.
        near(Turn::new(1, false, false).yaw(0.0), 90.0);
        near(Turn::new(0, true, false).yaw(0.0), -180.0);
        near(Turn::new(0, true, false).yaw(90.0), 90.0);
        near(Turn::new(0, false, true).yaw(90.0), -90.0);
    }
}
