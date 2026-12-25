//! Whether a block can stay where it is, measured on BDS 1.26.51.
//!
//! Evidence (`crates/unastar-data/data/measured/block_updates/`):
//! `support.json` (every block's default state and each single-property
//! variation in a stone shell whose sides are removed one at a time) gives
//! which neighbour each block needs; `surfaces.json` gives which blocks hold
//! each kind of attached block (derived: `support_holders.json`);
//! `soils.json` which blocks each plant stays on (derived:
//! `plant_soils.json`); `halves.json` how doors and tall plants come apart.
//!
//! BDS checks a plant or a door half only when a neighbour changes, never
//! when the block itself is placed (a dandelion set on stone stays); an
//! attached block is also checked when it is placed (a torch set against air
//! drops at once). Blocks with the native `falling` flag are left to
//! gravity (`server::game::falling`). Blocks this module does not list stay:
//! candles, end rods, chains and hanging signs fixed to a wall never fall in
//! BDS when the block holding them goes. Attached blocks in an orientation no
//! sweep measured (a lever or amethyst bud under a ceiling, a hanging bell)
//! need only some block on that side. Blocks with a rule of their own are in
//! [`super::plants`].

use glam::IVec3;
use unastar_data::block_updates::{
    HolderRule, full_face_holders, plant_soil_states, plant_soils, support_holders,
};

use super::plants::{Rule, rule};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::registry::block::{BlockEntry, LiquidKind, StateValue};
use crate::registry::collision::block_collision_aabbs;
use unastar_rules::plants::soil_plant;

/// A side of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Face {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Face {
    pub(crate) fn offset(self) -> IVec3 {
        match self {
            Self::Down => IVec3::NEG_Y,
            Self::Up => IVec3::Y,
            Self::North => IVec3::NEG_Z,
            Self::South => IVec3::Z,
            Self::West => IVec3::NEG_X,
            Self::East => IVec3::X,
        }
    }

    pub(crate) fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }

    /// The face a `facing_direction` ordinal points to (0 down, 1 up, 2
    /// north, 3 south, 4 west, 5 east).
    pub(crate) fn from_facing(facing: i32) -> Option<Self> {
        Some(match facing {
            0 => Self::Down,
            1 => Self::Up,
            2 => Self::North,
            3 => Self::South,
            4 => Self::West,
            5 => Self::East,
            _ => return None,
        })
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "down" => Self::Down,
            "up" => Self::Up,
            "north" => Self::North,
            "south" => Self::South,
            "west" => Self::West,
            "east" => Self::East,
            _ => return None,
        })
    }
}

/// What the lower half of a two-block structure stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Floor {
    /// Any block but air.
    Present,
    /// The measured soils of a plant (key into `plant_soils.json`).
    Soil(&'static str),
}

/// What a block needs to stay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Needs {
    /// Nothing: it stays wherever it is.
    Nothing,
    /// A block on `face` that holds it: a holder of the measured `class`
    /// (`<attached block>/<support side>` in `support_holders.json`), or any
    /// block but air when no sweep measured that kind.
    Holder {
        face: Face,
        class: Option<&'static str>,
    },
    /// One of the measured soils of `plant` below.
    Soil { plant: &'static str },
    /// The other half of a two-block structure on `other`; the lower half
    /// also needs `floor` below.
    Half { other: Face, floor: Option<Floor> },
    /// A rail: a holder below and, sloped, one on the side it rises toward
    /// (BDS 1.26.51 pops a rail rising east when the block east of it goes;
    /// `support.json`).
    Rail { slope: Option<Face> },
    /// A rule of the block's own, looked at like a plant's soil.
    Own(Rule),
}

fn int(entry: &BlockEntry, state: u32, property: &str) -> Option<i32> {
    match entry.state_value(state, property)? {
        StateValue::Int(value) => Some(value),
        _ => None,
    }
}

fn text<'a>(entry: &'a BlockEntry, state: u32, property: &str) -> Option<&'a str> {
    match entry.state_value(state, property)? {
        StateValue::Str(value) => Some(value),
        _ => None,
    }
}

fn byte(entry: &BlockEntry, state: u32, property: &str) -> Option<bool> {
    match entry.state_value(state, property)? {
        StateValue::Byte(value) => Some(value != 0),
        _ => None,
    }
}

/// The measured class for an attached block family on `face`: floor, wall
/// (every horizontal side was measured as east) or ceiling.
fn class_on(
    face: Face,
    floor: Option<&'static str>,
    wall: Option<&'static str>,
    ceiling: Option<&'static str>,
) -> Needs {
    let class = match face {
        Face::Down => floor,
        Face::Up => ceiling,
        _ => wall,
    };
    Needs::Holder { face, class }
}

/// The faces of a multi-face block and its bit for each (BDS 1.26.51,
/// `multiface_support.json`): vines name only the four sides
/// (`vine_direction_bits`), glow lichen, sculk veins and resin clumps all six
/// (`multi_face_direction_bits`).
pub(crate) fn multiface_bits(entry: &BlockEntry) -> Option<(&'static str, &'static [(Face, i32)])> {
    const VINE: [(Face, i32); 4] = [
        (Face::South, 1),
        (Face::West, 2),
        (Face::North, 4),
        (Face::East, 8),
    ];
    const MULTI: [(Face, i32); 6] = [
        (Face::Down, 1),
        (Face::Up, 2),
        (Face::South, 4),
        (Face::West, 8),
        (Face::North, 16),
        (Face::East, 32),
    ];
    match entry.string_id.as_str() {
        "minecraft:vine" => Some(("vine_direction_bits", &VINE)),
        "minecraft:glow_lichen" | "minecraft:sculk_vein" | "minecraft:resin_clump" => {
            Some(("multi_face_direction_bits", &MULTI))
        }
        _ => None,
    }
}

/// What a multi-face block does when the block on `from` changes: a face
/// on that side whose holder is gone comes off (`Some(Some(state))`), and
/// the block pops (`Some(None)`) when no face is left, a block without faces
/// at its first neighbour change. `None` when nothing happens.
pub(crate) fn multiface_after(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
    from: Face,
) -> Option<Option<u32>> {
    let (property, faces) = multiface_bits(entry)?;
    let bits = int(entry, state, property)?;
    if bits == 0 {
        return Some(None);
    }
    let &(face, bit) = faces.iter().find(|(face, _)| *face == from)?;
    if bits & bit == 0 {
        return None;
    }
    // A vine also hangs from the same side of the vine above it (public
    // references of both editions; no sweep had a vine above).
    let hangs = entry.block_id() == BlockId::VINE
        && blocks.block_at(pos + IVec3::Y).is_some_and(|above| {
            blocks.registry().is(above, BlockId::VINE)
                && int(entry, above, property).is_some_and(|sides| sides & bit != 0)
        });
    let held = hangs
        || blocks
            .block_at(pos + face.offset())
            .is_none_or(|holder| holds(blocks, holder, face.opposite(), None));
    if held {
        return None;
    }
    let rest = bits & !bit;
    Some((rest != 0).then(|| {
        entry
            .with_state_value(state, property, StateValue::Int(rest))
            .unwrap_or(state)
    }))
}

/// The measured holders of a rail (the floor under it; a sloped rail's
/// rising side is held the same way).
const RAIL_HOLDER: &str = "minecraft:rail/down";

/// What `state` of `entry` needs to stay.
pub(crate) fn needs(entry: &BlockEntry, state: u32) -> Needs {
    if let Some(rule) = rule(entry, state) {
        return Needs::Own(rule);
    }
    if entry.data.falling {
        return Needs::Nothing;
    }
    let id = entry.string_id.as_str();
    // Doors and tall plants: each half needs the other, the lower half its
    // floor (`halves.json`).
    if let Some(upper) = byte(entry, state, "upper_block_bit") {
        let floor = if entry.state_value(state, "door_hinge_bit").is_some() {
            Floor::Present
        } else {
            match soil_plant(id) {
                Some(plant) => Floor::Soil(plant),
                None => return Needs::Nothing,
            }
        };
        return if upper {
            Needs::Half {
                other: Face::Down,
                floor: None,
            }
        } else {
            Needs::Half {
                other: Face::Up,
                floor: Some(floor),
            }
        };
    }
    if let Some(direction) = text(entry, state, "torch_facing_direction") {
        // The value names the side the torch is fixed to; `top` stands on
        // the block below. The technical `unknown` value is left alone.
        let face = match direction {
            "top" => Face::Down,
            other => match Face::from_name(other) {
                Some(face) => face,
                None => return Needs::Nothing,
            },
        };
        return class_on(
            face,
            Some("minecraft:torch/down"),
            Some("minecraft:torch/east"),
            None,
        );
    }
    let facing = || {
        int(entry, state, "facing_direction")
            .and_then(Face::from_facing)
            .map(Face::opposite)
    };
    if id.ends_with("_button") {
        return facing().map_or(Needs::Nothing, |face| {
            class_on(
                face,
                Some("minecraft:stone_button/down"),
                Some("minecraft:stone_button/east"),
                Some("minecraft:stone_button/up"),
            )
        });
    }
    let wall_class = match entry.block_id() {
        BlockId::LADDER => Some("minecraft:ladder/east"),
        BlockId::FRAME | BlockId::GLOW_FRAME => Some("minecraft:frame/east"),
        BlockId::WALL_BANNER => Some("minecraft:wall_banner/east"),
        _ if id.ends_with("wall_sign") => Some("minecraft:wall_sign/east"),
        _ => None,
    };
    if let Some(wall) = wall_class {
        return facing().map_or(Needs::Nothing, |face| {
            class_on(face, None, Some(wall), None)
        });
    }
    if let Some(direction) = text(entry, state, "lever_direction") {
        let face = if direction.starts_with("up_") {
            Face::Down
        } else if direction.starts_with("down_") {
            Face::Up
        } else {
            Face::from_name(direction).map_or(Face::Down, Face::opposite)
        };
        return class_on(
            face,
            Some("minecraft:lever/down"),
            Some("minecraft:lever/east"),
            None,
        );
    }
    if let Some(face) = text(entry, state, "minecraft:block_face").and_then(Face::from_name) {
        return class_on(
            face.opposite(),
            Some("minecraft:small_amethyst_bud/down"),
            Some("minecraft:small_amethyst_bud/east"),
            None,
        );
    }
    if let Some(direction) = int(entry, state, "coral_direction") {
        let face = [Face::East, Face::West, Face::South, Face::North]
            .get(usize::try_from(direction).unwrap_or(usize::MAX))
            .copied();
        return face.map_or(Needs::Nothing, |face| {
            class_on(
                face,
                None,
                Some("minecraft:dead_brain_coral_wall_fan/east"),
                None,
            )
        });
    }
    if entry.block_id() == BlockId::TRIPWIRE_HOOK {
        let face = [Face::North, Face::East, Face::South, Face::West]
            .get(
                usize::try_from(int(entry, state, "direction").unwrap_or(-1)).unwrap_or(usize::MAX),
            )
            .copied();
        return face.map_or(Needs::Nothing, |face| {
            class_on(face, None, Some("minecraft:tripwire_hook/east"), None)
        });
    }
    if id.ends_with("lantern")
        && let Some(hanging) = byte(entry, state, "hanging")
    {
        return if hanging {
            class_on(Face::Up, None, None, Some("minecraft:lantern/up"))
        } else {
            class_on(Face::Down, Some("minecraft:lantern/down"), None, None)
        };
    }
    if id.ends_with("_hanging_sign") {
        return if byte(entry, state, "hanging") == Some(true) {
            class_on(Face::Up, None, None, Some("minecraft:oak_hanging_sign/up"))
        } else {
            Needs::Nothing
        };
    }
    if entry.block_id() == BlockId::BELL {
        return match text(entry, state, "attachment") {
            Some("standing") => class_on(Face::Down, Some("minecraft:bell/down"), None, None),
            Some("hanging") => class_on(Face::Up, None, None, None),
            _ => Needs::Nothing,
        };
    }
    // On a wall it faces away from what holds it, as a hook does; fixed to two
    // walls (`multiple`, which no click makes) it stays (`support.json`).
    if entry.block_id() == BlockId::GRINDSTONE {
        let face = match text(entry, state, "attachment") {
            Some("standing") => Some(Face::Down),
            Some("hanging") => Some(Face::Up),
            Some("side") => usize::try_from(int(entry, state, "direction").unwrap_or(-1))
                .ok()
                .and_then(|direction| {
                    [Face::North, Face::East, Face::South, Face::West]
                        .get(direction)
                        .copied()
                }),
            _ => None,
        };
        return face.map_or(Needs::Nothing, |face| class_on(face, None, None, None));
    }
    let floor_class = match entry.block_id() {
        BlockId::MOSS_CARPET => Some("minecraft:white_carpet/down"),
        BlockId::REDSTONE_WIRE => Some("minecraft:redstone_wire/down"),
        BlockId::UNPOWERED_REPEATER
        | BlockId::POWERED_REPEATER
        | BlockId::UNPOWERED_COMPARATOR
        | BlockId::POWERED_COMPARATOR => Some("minecraft:unpowered_repeater/down"),
        BlockId::STANDING_BANNER => Some("minecraft:standing_banner/down"),
        BlockId::CAKE => Some("minecraft:cake/down"),
        BlockId::FLOWER_POT => Some("minecraft:flower_pot/down"),
        BlockId::SEA_PICKLE => Some("minecraft:sea_pickle/down"),
        BlockId::LEAF_LITTER => Some("minecraft:leaf_litter/down"),

        _ if id.ends_with("_carpet") => Some("minecraft:white_carpet/down"),
        _ if id.ends_with("_pressure_plate") => Some("minecraft:stone_pressure_plate/down"),

        _ if id.ends_with("standing_sign") => Some("minecraft:standing_sign/down"),
        _ if id.ends_with("candle_cake") => Some("minecraft:cake/down"),
        _ if id.ends_with("_coral_fan") => Some("minecraft:dead_brain_coral_fan/down"),
        _ => None,
    };
    if let Some(entry_kind) = super::rails::rail_kind(entry).map(|_| entry) {
        let slope = int(entry_kind, state, "rail_direction")
            .and_then(super::rails::slope)
            .and_then(|offset| {
                [Face::East, Face::West, Face::North, Face::South]
                    .into_iter()
                    .find(|face| face.offset() == offset)
            });
        return Needs::Rail { slope };
    }
    if let Some(class) = floor_class {
        return class_on(Face::Down, Some(class), None, None);
    }
    match entry.block_id() {
        BlockId::HANGING_ROOTS => {
            return class_on(Face::Up, None, None, Some("minecraft:hanging_roots/up"));
        }
        BlockId::SPORE_BLOSSOM => {
            return class_on(Face::Up, None, None, Some("minecraft:spore_blossom/up"));
        }
        BlockId::CAVE_VINES
        | BlockId::CAVE_VINES_BODY_WITH_BERRIES
        | BlockId::CAVE_VINES_HEAD_WITH_BERRIES
        | BlockId::PALE_HANGING_MOSS => return class_on(Face::Up, None, None, None),
        _ => {}
    }
    soil_plant(id).map_or(Needs::Nothing, |plant| Needs::Soil { plant })
}

/// The half that goes with the half `state` of a small dripleaf broken at
/// `pos`. A lone half stays through block updates (`support.json`), so
/// [`needs`] does not take it as it does the halves of doors and tall plants.
pub(crate) fn broken_with(
    blocks: &impl BlockSource,
    pos: IVec3,
    state: u32,
) -> Option<(IVec3, u32)> {
    let entry = blocks.registry().get_by_runtime_id(state)?;
    if entry.block_id() != BlockId::SMALL_DRIPLEAF_BLOCK {
        return None;
    }
    let upper = byte(entry, state, "upper_block_bit")?;
    let at = pos + if upper { IVec3::NEG_Y } else { IVec3::Y };
    let other = blocks.block_at(at)?;
    let pair = (entry.min_state_id..=entry.max_state_id).contains(&other)
        && byte(entry, other, "upper_block_bit") != Some(upper);
    pair.then_some((at, other))
}

/// Whether `state` of `entry` may be placed at `pos`: BDS refuses a block
/// that could not stay there (a sapling on stone; `testdata/bds-placements.json`).
/// A door or tall plant is checked for its floor only, its upper half being
/// placed with it.
pub(crate) fn can_place(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
) -> bool {
    match needs(entry, state) {
        Needs::Half {
            floor: Some(floor), ..
        } => match floor {
            Floor::Present => blocks
                .block_at(pos + IVec3::NEG_Y)
                .is_none_or(|below| !is_air(blocks, below)),
            Floor::Soil(plant) => blocks
                .block_at(pos + IVec3::NEG_Y)
                .is_none_or(|below| soil_holds(blocks, plant, below)),
        },
        Needs::Half { .. } => true,
        _ => {
            stays(blocks, pos, entry, state)
                && (!placed_on_floors(entry)
                    || blocks
                        .block_at(pos + IVec3::NEG_Y)
                        .is_none_or(|below| is_floor(blocks, below)))
        }
    }
}

/// Blocks a player places only on another, though they stay without one
/// (`measured/block_clicks.json`: refused on a wall or under a block with air
/// below).
fn placed_on_floors(entry: &BlockEntry) -> bool {
    entry.string_id.ends_with("_coral_block") || entry.block_id() == BlockId::CONDUIT
}

/// What a click asks of the block it fixes another to.
struct Hold {
    face: Face,
    /// The measured class it takes the holders of.
    class: &'static str,
    /// Blocks that hold it besides, and blocks of the class that do not.
    also: fn(&BlockEntry, u32) -> bool,
    not: fn(&BlockEntry, u32) -> bool,
    /// Whether one more goes onto itself.
    itself: bool,
}

/// What a button goes on, but no kelp or seagrass.
fn not_for_weeds(holder: &BlockEntry, _state: u32) -> bool {
    matches!(holder.block_id(), BlockId::MAGMA | BlockId::SOUL_SAND)
        || holder.string_id.contains("_leaves")
}

/// Where a click may put `state` of `entry`, for the kinds that ask for more than
/// they need to stay. `attach` is the side of the cell the clicked block is on.
///
/// `measured/block_surroundings.json`: each kind clicked onto 52 floors, or under
/// and beside 40 blocks. They take what holds a button, a torch or a lantern,
/// with a few exceptions of their own.
fn hold(entry: &BlockEntry, state: u32, attach: Face) -> Option<Hold> {
    const NONE: fn(&BlockEntry, u32) -> bool = |_, _| false;
    const LEAVES: fn(&BlockEntry, u32) -> bool =
        |holder, _| holder.string_id.ends_with("_leaves") || holder.string_id.contains("_leaves_");
    let like = |other: &'static str, face: Face| {
        let class = match (other, face) {
            ("torch", _) => "minecraft:torch/down",
            ("lantern", _) => "minecraft:lantern/up",
            (_, Face::Down) => "minecraft:stone_button/down",
            (_, Face::Up) => "minecraft:stone_button/up",
            _ => "minecraft:stone_button/east",
        };
        Hold {
            face,
            class,
            also: NONE,
            not: NONE,
            itself: false,
        }
    };
    let id = entry.string_id.as_str();
    if entry.state_value(state, "door_hinge_bit").is_some() {
        return Some(Hold {
            also: |holder, _| holder.block_id() == BlockId::GRASS_PATH,
            ..like("button", Face::Down)
        });
    }
    if id.ends_with("candle") {
        return Some(like("torch", Face::Down));
    }
    if entry.state_value(state, "lever_direction").is_some()
        || entry.state_value(state, "minecraft:block_face").is_some()
    {
        return Some(like("button", attach));
    }
    if id.ends_with("_hanging_sign") {
        return (attach != Face::Up).then(|| like("button", attach));
    }
    Some(match entry.block_id() {
        BlockId::SEA_PICKLE => Hold {
            not: |holder, _| holder.block_id() == BlockId::MAGMA,
            ..like("button", Face::Down)
        },
        _ if id.ends_with("_coral") => like("button", Face::Down),
        _ if id.ends_with("_coral_fan") => Hold {
            not: |holder, _| holder.block_id() == BlockId::MAGMA,
            ..like("button", Face::Down)
        },
        BlockId::KELP => Hold {
            also: |holder, _| holder.block_id() == BlockId::FARMLAND,
            not: |holder, state| not_for_weeds(holder, state) || holder.string_id.contains("glass"),
            itself: true,
            ..like("button", Face::Down)
        },
        BlockId::SEAGRASS => Hold {
            not: not_for_weeds,
            ..like("button", Face::Down)
        },
        BlockId::CACTUS_FLOWER => Hold {
            also: |holder, _| matches!(holder.block_id(), BlockId::FARMLAND | BlockId::CACTUS),
            ..like("torch", Face::Down)
        },
        BlockId::TURTLE_EGG => Hold {
            not: |holder, _| {
                holder.block_id() == BlockId::MAGMA || holder.string_id.ends_with("_fence")
            },
            ..like("torch", Face::Down)
        },
        BlockId::SNOW_LAYER => Hold {
            also: |holder, state| {
                LEAVES(holder, state)
                    || holder.block_id() == BlockId::SNOW_LAYER
                        && int(holder, state, "height") == Some(7)
            },
            not: |holder, _| holder.block_id() == BlockId::ICE,
            ..like("button", Face::Down)
        },
        BlockId::BELL if attach == Face::Up => like("lantern", attach),
        BlockId::BELL | BlockId::SHELF_MUSHROOM => like("button", attach),
        BlockId::GLOW_LICHEN | BlockId::SCULK_VEIN | BlockId::RESIN_CLUMP => Hold {
            also: LEAVES,
            ..like("button", attach)
        },
        BlockId::VINE => Hold {
            also: |holder, state| LEAVES(holder, state) || holder.block_id() == BlockId::FARMLAND,
            ..like("button", attach)
        },
        BlockId::CAVE_VINES => Hold {
            also: |holder, _| {
                matches!(
                    holder.block_id(),
                    BlockId::CAVE_VINES_BODY_WITH_BERRIES | BlockId::CAVE_VINES_HEAD_WITH_BERRIES
                )
            },
            itself: true,
            ..like("lantern", Face::Up)
        },
        BlockId::PALE_HANGING_MOSS => Hold {
            also: LEAVES,
            itself: true,
            ..like("button", Face::Up)
        },
        BlockId::WEEPING_VINES => Hold {
            itself: true,
            ..like("button", Face::Up)
        },
        BlockId::TWISTING_VINES => Hold {
            also: |holder, state| {
                LEAVES(holder, state)
                    || matches!(holder.block_id(), BlockId::FARMLAND | BlockId::GRASS_PATH)
            },
            not: |holder, state| {
                holder.block_id() == BlockId::HONEY_BLOCK
                    || holder.string_id.ends_with("_stairs")
                        && byte(holder, state, "upside_down_bit") == Some(true)
            },
            itself: true,
            ..like("button", Face::Down)
        },
        BlockId::POINTED_DRIPSTONE | BlockId::SULFUR_SPIKE => Hold {
            itself: true,
            ..like(
                "button",
                if byte(entry, state, "hanging") == Some(true) {
                    Face::Up
                } else {
                    Face::Down
                },
            )
        },
        BlockId::SCAFFOLDING => Hold {
            also: |holder, _| holder.block_id() == BlockId::CAULDRON,
            itself: true,
            ..like("button", Face::Down)
        },
        _ => return None,
    })
}

/// Whether a click may put `state` of `entry` at `pos`, fixed to the block on
/// `attach`: by [`hold`] where that says so, else wherever it would stay
/// ([`can_place`]).
pub(crate) fn may_click(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
    attach: Face,
) -> bool {
    let Some(hold) = hold(entry, state, attach) else {
        return can_place(blocks, pos, entry, state);
    };
    let Some(holder) = blocks.block_at(pos + hold.face.offset()) else {
        return true;
    };
    if entry.block_id() == BlockId::SCAFFOLDING {
        // It goes up over nothing too, and falls, and out from another.
        let free = !is_floor(blocks, holder);
        let beside = [Face::North, Face::South, Face::West, Face::East]
            .into_iter()
            .filter_map(|side| blocks.block_at(pos + side.offset()))
            .any(|block| blocks.registry().is(block, BlockId::SCAFFOLDING));
        if free || beside {
            return true;
        }
    }
    let Some(below) = blocks.registry().get_by_runtime_id(holder) else {
        return false;
    };
    if hold.itself && below.string_id == entry.string_id {
        return true;
    }
    !(hold.not)(below, holder)
        && ((hold.also)(below, holder)
            || holds(blocks, holder, hold.face.opposite(), Some(hold.class)))
}

/// Whether `state` can be the block below one of [`placed_on_floors`]. Only
/// stone and air are measured; taken to be anything but air and liquids.
fn is_floor(blocks: &impl BlockSource, state: u32) -> bool {
    !is_air(blocks, state) && blocks.registry().liquid_state(state).is_none()
}

/// What triggered a support check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// No check (a neighbour only re-derived its state).
    None,
    /// The block was just placed.
    Placed,
    /// The neighbour on this face was placed or removed.
    Neighbour(Face),
}

/// Whether `state` of `entry` at `pos` stays after `check` (BDS 1.26.51:
/// attached blocks are checked when placed and when the block on their
/// support side changes, so an unsupported amethyst cluster next to a newly
/// placed frame stays; plants and door halves on any neighbour change but
/// not when placed).
pub(crate) fn stays_after(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
    check: Check,
) -> bool {
    let needs = needs(entry, state);
    let checked = match (check, needs) {
        (Check::None, _) | (_, Needs::Nothing) => false,
        // Dust, pressure plates, repeaters and comparators set on a block
        // that cannot hold them stay until a neighbour changes
        // (`redstone_dust*.json`: dust on a bottom slab or leaves, plates and
        // diodes on dust).
        (Check::Placed, _) if kept_when_placed(entry) => false,
        (Check::Placed, Needs::Holder { .. } | Needs::Rail { .. }) => true,
        (Check::Neighbour(from), Needs::Rail { slope }) => {
            from == Face::Down || Some(from) == slope
        }
        (Check::Placed, _) => false,
        (Check::Neighbour(from), Needs::Own(rule)) => rule.watches(from),
        // ... and are checked whichever neighbour changes (a stone set beside
        // dust on a bottom slab pops it, `redstone_dust.json` climb rows; a
        // plate or repeater on a fence gate drops when a block is set on it,
        // `surfaces.json`).
        (Check::Neighbour(_), Needs::Holder { .. }) if kept_when_placed(entry) => true,
        (Check::Neighbour(from), Needs::Holder { face, .. }) => from == face,
        // A tall plant half checks itself only when the block above or below
        // changes: a lever placed beside a lone lower half of a large fern
        // leaves it standing (`junctions`/`support` scenarios).
        (
            Check::Neighbour(from),
            Needs::Half {
                floor: Some(Floor::Soil(_)),
                ..
            },
        ) => matches!(from, Face::Up | Face::Down),
        (Check::Neighbour(_), _) => true,
    };
    !checked || stays(blocks, pos, entry, state)
}

/// Blocks BDS keeps when they are set where they could not stay, until a
/// neighbour changes.
fn kept_when_placed(entry: &BlockEntry) -> bool {
    let id = entry.string_id.as_str();
    matches!(
        entry.block_id(),
        BlockId::REDSTONE_WIRE
            | BlockId::UNPOWERED_REPEATER
            | BlockId::POWERED_REPEATER
            | BlockId::UNPOWERED_COMPARATOR
            | BlockId::POWERED_COMPARATOR
            | BlockId::HANGING_ROOTS
    ) || id.ends_with("_pressure_plate")
}

/// Whether `state` of `entry` at `pos` has what it needs to stay.
pub(crate) fn stays(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    let present = |at: IVec3| {
        blocks
            .block_at(at)
            .is_none_or(|holder| !is_air(blocks, holder))
    };
    let soil = |plant: &str| {
        blocks
            .block_at(pos + IVec3::NEG_Y)
            .is_none_or(|below| soil_holds(blocks, plant, below))
    };
    match needs(entry, state) {
        Needs::Nothing => true,
        Needs::Holder { face, class } => blocks
            .block_at(pos + face.offset())
            .is_none_or(|holder| holds(blocks, holder, face.opposite(), class)),
        Needs::Soil { plant } => {
            soil(plant) && (entry.block_id() != BlockId::CACTUS || has_elbow_room(blocks, pos))
        }
        Needs::Own(rule) => rule.holds(blocks, pos, entry, state),
        Needs::Rail { slope } => [Some(Face::Down), slope].into_iter().flatten().all(|face| {
            blocks
                .block_at(pos + face.offset())
                .is_none_or(|holder| holds(blocks, holder, Face::Up, Some(RAIL_HOLDER)))
        }),
        Needs::Half { other, floor } => {
            let upper = byte(entry, state, "upper_block_bit");
            let partner = blocks.block_at(pos + other.offset()).is_none_or(|partner| {
                (entry.min_state_id..=entry.max_state_id).contains(&partner)
                    && byte(entry, partner, "upper_block_bit") != upper
            });
            partner
                && match floor {
                    None => true,
                    Some(Floor::Present) => present(pos + IVec3::NEG_Y),
                    Some(Floor::Soil(plant)) => soil(plant),
                }
        }
    }
}

/// Whether nothing solid, and no lava, is beside the cactus at `pos`. BDS
/// 1.26.51 drops one in a stone shell at the first change (`support.json`);
/// which blocks do it is Java Edition's rule.
fn has_elbow_room(blocks: &impl BlockSource, pos: IVec3) -> bool {
    [Face::North, Face::South, Face::West, Face::East]
        .into_iter()
        .filter_map(|side| blocks.block_at(pos + side.offset()))
        .all(|beside| {
            let registry = blocks.registry();
            let lava = registry
                .liquid_state(beside)
                .is_some_and(|liquid| liquid.kind == LiquidKind::Lava);
            let solid = registry
                .get_by_runtime_id(beside)
                .is_some_and(|entry| entry.data.blocks_motion);
            !lava && !solid
        })
}

/// Whether `plant` stays on the block `below`: a soil all of whose measured
/// states hold it, or one of the measured states that do (a lily pad on a
/// water source).
pub(crate) fn soil_holds(blocks: &impl BlockSource, plant: &str, below: u32) -> bool {
    let Some(entry) = blocks.registry().get_by_runtime_id(below) else {
        return false;
    };
    let name = entry.string_id.as_str();
    plant_soils()
        .get(plant)
        .is_some_and(|soils| soils.contains(name))
        || plant_soil_states().get(plant).is_some_and(|states| {
            states
                .iter()
                .any(|(block, values)| block == name && matches_states(entry, below, values))
        })
}

fn is_air(blocks: &impl BlockSource, state: u32) -> bool {
    blocks
        .registry()
        .get_by_runtime_id(state)
        .is_none_or(|entry| entry.block_id() == BlockId::AIR)
}

/// The vanilla state that holds what is fixed to it as `holder`, a block of a pack, does
/// (`minecraft:support`); any other is itself.
fn holds_as(holder: u32) -> u32 {
    unastar_data::added::of(holder)
        .and_then(|added| added.facts(holder).holds_as)
        .unwrap_or(holder)
}

/// Whether `holder` holds an attached block of `class` fixed to its `face`.
pub(crate) fn holds(
    blocks: &impl BlockSource,
    holder: u32,
    face: Face,
    class: Option<&str>,
) -> bool {
    let holder = holds_as(holder);
    let Some(entry) = blocks.registry().get_by_runtime_id(holder) else {
        return false;
    };
    let id = entry.string_id.as_str();
    let Some(class) = class.and_then(|key| support_holders().classes.get(key)) else {
        return entry.block_id() != BlockId::AIR;
    };
    if class.never.contains(id) {
        return false;
    }
    if class.always.contains(id) {
        return true;
    }
    let listed = |list: &[(String, serde_json::Map<String, serde_json::Value>)]| {
        list.iter()
            .any(|(block, states)| block == id && matches_states(entry, holder, states))
    };
    if listed(&class.never_states) {
        return false;
    }
    if listed(&class.always_states) {
        return true;
    }
    match class.rule {
        HolderRule::Present => entry.block_id() != BlockId::AIR,
        HolderRule::Collision => block_collision_aabbs(holder).next().is_some(),
        HolderRule::FaceFull => {
            is_scaffold_top(entry, face) || face_covered(holder, face, [0.0, 1.0, 0.0, 1.0])
        }
        HolderRule::FaceCentre => {
            is_scaffold_top(entry, face)
                || face_covered(
                    holder,
                    face,
                    [7.0 / 16.0, 9.0 / 16.0, 7.0 / 16.0, 9.0 / 16.0],
                )
        }
    }
}

/// The top of scaffolding holds what needs a face, though it has no collision
/// box (`surfaces.json`: torches, rails, lanterns, dust, not cakes or signs).
fn is_scaffold_top(entry: &BlockEntry, face: Face) -> bool {
    face == Face::Up && entry.block_id() == BlockId::SCAFFOLDING
}

/// Whether `holder` holds what needs the whole of its `face`: its box covers
/// that, or BDS holds every such block there all the same
/// ([`full_face_holders`]: mud, soul sand, ...).
pub(crate) fn full_face_holds(blocks: &impl BlockSource, holder: u32, face: Face) -> bool {
    let side = match face {
        Face::Up => "down",
        Face::Down => "up",
        _ => "east",
    };
    let holder = holds_as(holder);
    face_covered(holder, face, [0.0, 1.0, 0.0, 1.0])
        || blocks
            .registry()
            .get_by_runtime_id(holder)
            .is_some_and(|entry| {
                is_scaffold_top(entry, face) || full_face_holders(side).contains(&entry.string_id)
            })
}

/// Whether `state` of `entry` has every measured property value of `states`
/// (booleans are byte properties).
fn matches_states(
    entry: &BlockEntry,
    state: u32,
    states: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    states.iter().all(
        |(property, value)| match (entry.state_value(state, property), value) {
            (Some(StateValue::Byte(b)), serde_json::Value::Bool(v)) => (b != 0) == *v,
            (Some(StateValue::Int(i)), serde_json::Value::Number(v)) => {
                v.as_i64() == Some(i64::from(i))
            }
            (Some(StateValue::Str(s)), serde_json::Value::String(v)) => s == v,
            _ => false,
        },
    )
}

/// Whether the collision boxes of `state` cover `area` (`[u0, u1, v0, v1]`)
/// of the block's `face`: x/z on the top and bottom, z/y on the west and
/// east faces, x/y on the north and south faces.
pub(crate) fn face_covered(state: u32, face: Face, area: [f64; 4]) -> bool {
    let rects: Vec<[f64; 4]> = block_collision_aabbs(state)
        .filter_map(|b| {
            let (min, max) = (b.min, b.max);
            let rect = match face {
                Face::Up if max.y >= 1.0 => [min.x, max.x, min.z, max.z],
                Face::Down if min.y <= 0.0 => [min.x, max.x, min.z, max.z],
                Face::West if min.x <= 0.0 => [min.z, max.z, min.y, max.y],
                Face::East if max.x >= 1.0 => [min.z, max.z, min.y, max.y],
                Face::North if min.z <= 0.0 => [min.x, max.x, min.y, max.y],
                Face::South if max.z >= 1.0 => [min.x, max.x, min.y, max.y],
                _ => return None,
            };
            Some(rect.map(|v| v.clamp(0.0, 1.0)))
        })
        .collect();
    let [u0, u1, v0, v1] = area;
    let cuts = |lo: f64, hi: f64, a: usize, b: usize| {
        let mut cuts: Vec<f64> = rects
            .iter()
            .flat_map(|r| [r[a].clamp(lo, hi), r[b].clamp(lo, hi)])
            .chain([lo, hi])
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        cuts
    };
    let (us, vs) = (cuts(u0, u1, 0, 1), cuts(v0, v1, 2, 3));
    us.windows(2).filter(|u| u[1] > u[0]).all(|u| {
        vs.windows(2).filter(|v| v[1] > v[0]).all(|v| {
            rects
                .iter()
                .any(|r| r[0] <= u[0] && u[1] <= r[1] && r[2] <= v[0] && v[1] <= r[3])
        })
    })
}
