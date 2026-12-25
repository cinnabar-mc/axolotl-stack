//! Blocks with a rule of their own for what keeps them where they are: kelp,
//! seagrass, sugar cane, vines, chorus, dripleaf, mushrooms, cocoa, moss and spikes.
//!
//! Evidence, BDS 1.26.51 (`crates/unastar-data/data/measured/`):
//! `block_updates/support.json` gives the side each needs and which changes
//! make BDS look; `block_updates/soils_more.json` the mushrooms' soils in
//! daylight; the cells of `redstone/redstone_conductors.json`,
//! `redstone_dust_cut.json` and `redstone_dust_blocks.json` put each of them on
//! grass, on redstone dust and beside other blocks, where most go at the next
//! change.
//!
//! None is looked at when it is set, and most at a change on any side. The big
//! dripleaf and spikes only heed what is above and below them: a dripleaf stem
//! without a leaf stands beside a new lamp, and a sulfur spike set hanging from
//! nothing stays while blocks change beside it (`block_updates/surfaces.json`).
//!
//! What no sweep covers, and is therefore ours: the blocks chorus stands on,
//! the soils of the big dripleaf (those measured for azaleas), a full face as
//! what holds the others ([`full_face_holds`]), and the light a mushroom needs.
//! Kelp and seagrass that already stand somewhere stay on anything solid, where
//! the Bedrock-style generator puts them; a player needs a full face for them.

use glam::IVec3;

use super::spikes;
use super::support::{Face, full_face_holds, soil_holds};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};

/// A mushroom off its own soils stays where the light is below this (Java
/// Edition's limit; BDS keeps one on stone in the dark and not in daylight).
const MUSHROOM_LIGHT: u8 = 13;

const SIDES: [Face; 4] = [Face::North, Face::South, Face::West, Face::East];

/// What keeps a block up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// The full face of the block on `face`, or one more of itself there.
    FullFace {
        face: Face,
        or_itself: bool,
    },
    /// Kelp or seagrass: something solid below, or one of the two.
    WaterPlant,
    /// A coral plant: any block below. [`super::coral`] looks at it.
    Coral,
    /// One of `blocks` on `face`.
    On {
        face: Face,
        blocks: &'static [BlockId],
    },
    /// The jungle log on `face`.
    Cocoa {
        face: Face,
    },
    /// Sugar cane: more of it below, or its ground with water beside that.
    Cane,
    /// The lower half of a pitcher crop at a stage that does not stay everywhere.
    Pitcher {
        growth: i32,
    },
    /// Any block below.
    Anything,
    /// The upper part of a pale moss carpet: the carpet below, and a side left.
    MossTop,
    Dripleaf {
        head: bool,
    },
    Chorus {
        flower: bool,
    },
    Mushroom {
        plant: &'static str,
    },
    TallSeagrass {
        upper: bool,
    },
    Spike {
        hanging: bool,
    },
}

fn text<'a>(entry: &'a BlockEntry, state: u32, property: &str) -> Option<&'a str> {
    match entry.state_value(state, property)? {
        StateValue::Str(value) => Some(value),
        _ => None,
    }
}

fn bit(entry: &BlockEntry, state: u32, property: &str) -> bool {
    entry.state_value(state, property) == Some(StateValue::Byte(1))
}

/// The rule of `state`, if the block has one of its own.
pub(crate) fn rule(entry: &BlockEntry, state: u32) -> Option<Rule> {
    Some(match entry.block_id() {
        BlockId::KELP => Rule::WaterPlant,
        BlockId::REEDS => Rule::Cane,
        BlockId::TWISTING_VINES => Rule::FullFace {
            face: Face::Down,
            or_itself: true,
        },
        BlockId::WEEPING_VINES => Rule::FullFace {
            face: Face::Up,
            or_itself: true,
        },
        BlockId::SEAGRASS => match text(entry, state, "sea_grass_type") {
            Some("double_top") => Rule::TallSeagrass { upper: true },
            Some("double_bot") => Rule::TallSeagrass { upper: false },
            _ => Rule::WaterPlant,
        },
        // It faces away from the block it grows on.
        BlockId::SHELF_MUSHROOM => Rule::FullFace {
            face: text(entry, state, "minecraft:cardinal_direction")
                .and_then(Face::from_name)?
                .opposite(),
            or_itself: false,
        },
        BlockId::BROWN_MUSHROOM => Rule::Mushroom {
            plant: "minecraft:brown_mushroom",
        },
        BlockId::RED_MUSHROOM => Rule::Mushroom {
            plant: "minecraft:red_mushroom",
        },
        // `direction` points at the log: 0 south, 1 west, 2 north, 3 east.
        BlockId::COCOA => Rule::Cocoa {
            face: match entry.state_value(state, "direction")? {
                StateValue::Int(0) => Face::South,
                StateValue::Int(1) => Face::West,
                StateValue::Int(2) => Face::North,
                _ => Face::East,
            },
        },
        BlockId::MANGROVE_PROPAGULE if bit(entry, state, "hanging") => Rule::On {
            face: Face::Up,
            blocks: &[BlockId::MANGROVE_LEAVES],
        },
        BlockId::PALE_MOSS_CARPET if bit(entry, state, "upper_block_bit") => Rule::MossTop,
        BlockId::PALE_MOSS_CARPET => Rule::Anything,
        BlockId::BIG_DRIPLEAF => Rule::Dripleaf {
            head: bit(entry, state, "big_dripleaf_head"),
        },
        BlockId::PITCHER_CROP if !bit(entry, state, "upper_block_bit") => {
            match entry.state_value(state, "growth")? {
                StateValue::Int(growth @ (0 | 2)) => Rule::Pitcher { growth },
                _ => return None,
            }
        }
        BlockId::CHORUS_PLANT => Rule::Chorus { flower: false },
        BlockId::CHORUS_FLOWER => Rule::Chorus { flower: true },
        BlockId::POINTED_DRIPSTONE | BlockId::SULFUR_SPIKE => Rule::Spike {
            hanging: spikes::hangs(entry, state),
        },
        _ if entry.string_id.ends_with("_coral") => Rule::Coral,
        _ => return None,
    })
}

/// Whether one of `ids` is at `pos` (an unloaded block counts as it).
fn is_one_of(blocks: &impl BlockSource, pos: IVec3, ids: &[BlockId]) -> bool {
    blocks.block_at(pos).is_none_or(|state| {
        blocks
            .registry()
            .block_id(state)
            .is_some_and(|id| ids.contains(&id))
    })
}

/// Whether `state` is a full block that lets no light through.
fn is_opaque(blocks: &impl BlockSource, state: u32) -> bool {
    blocks
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| !entry.data.is_transparent)
}

/// Whether the block on `face` of `pos` shows its whole face to it (an
/// unloaded one counts as doing so).
pub(crate) fn full_face(blocks: &impl BlockSource, pos: IVec3, face: Face) -> bool {
    blocks
        .block_at(pos + face.offset())
        .is_none_or(|holder| full_face_holds(blocks, holder, face.opposite()))
}

/// Whether a water plant stands on the block at `below`: one that stops
/// movement, or another water plant.
fn water_plant_stands(blocks: &impl BlockSource, below: IVec3) -> bool {
    is_one_of(blocks, below, &[BlockId::KELP, BlockId::SEAGRASS])
        || blocks
            .block_at(below)
            .and_then(|floor| blocks.registry().get_by_runtime_id(floor))
            .is_some_and(|floor| floor.data.blocks_motion)
}

impl Rule {
    /// Whether the block is looked at when its neighbour on `from` changes.
    pub(crate) fn watches(self, from: Face) -> bool {
        match self {
            Self::Dripleaf { .. } | Self::Spike { .. } => matches!(from, Face::Up | Face::Down),
            // BDS drops cocoa without a log at any change beside it, but not
            // when a piston moves it (`pistons/pistons_blocks.json`): only the
            // log's side counts here, which is what a player can change.
            Self::Cocoa { face } => from == face,
            // On grass a change over the first stage drops it (dust set on it,
            // `redstone/redstone_dust_blocks.json`), one beside it does not
            // (`surfaces.json`).
            Self::Pitcher { growth: 0 } => from == Face::Up,
            Self::Coral => false,
            _ => true,
        }
    }

    /// Whether `state` of `entry` at `pos` has what it needs.
    pub(crate) fn holds(
        self,
        blocks: &impl BlockSource,
        pos: IVec3,
        entry: &BlockEntry,
        state: u32,
    ) -> bool {
        let below = pos - IVec3::Y;
        match self {
            Self::FullFace { face, or_itself } => {
                full_face(blocks, pos, face)
                    || or_itself && is_one_of(blocks, pos + face.offset(), &[entry.block_id()])
            }
            Self::On { face, blocks: ids } => is_one_of(blocks, pos + face.offset(), ids),
            Self::Cocoa { face } => is_one_of(
                blocks,
                pos + face.offset(),
                &[
                    BlockId::JUNGLE_LOG,
                    BlockId::JUNGLE_WOOD,
                    BlockId::STRIPPED_JUNGLE_LOG,
                    BlockId::STRIPPED_JUNGLE_WOOD,
                ],
            ),
            // BDS 1.26.51: cane on stone, grass and dust without water goes at the
            // next change on any side (`support.json`, `redstone_dust_*.json`),
            // on sand beside water it grows (`random_cane.json`). The other
            // grounds are a public reference.
            Self::Cane => {
                let ground = |below: u32| {
                    blocks
                        .registry()
                        .get_by_runtime_id(below)
                        .is_some_and(|soil| {
                            (soil.has_tag("dirt") || soil.has_tag("sand"))
                                && soil.block_id() != BlockId::FARMLAND
                        })
                };
                // Weeds stand in water.
                let water = [
                    BlockId::WATER,
                    BlockId::FLOWING_WATER,
                    BlockId::FROSTED_ICE,
                    BlockId::KELP,
                    BlockId::SEAGRASS,
                ];
                is_one_of(blocks, below, &[BlockId::REEDS])
                    || blocks.block_at(below).is_none_or(ground)
                        && SIDES
                            .iter()
                            .any(|side| is_one_of(blocks, below + side.offset(), &water))
            }
            // BDS 1.26.51: on stone only the third stage goes, at the first change
            // on any side (`support.json`); the first one goes on grass when what is
            // over it changes ([`Self::watches`]), where the second stays. That the
            // third stays on farmland is a public reference.
            Self::Pitcher { growth: 0 } => blocks
                .block_at(below)
                .is_none_or(|soil| blocks.registry().block_id(soil) != Some(BlockId::GRASS_BLOCK)),
            Self::Pitcher { .. } => is_one_of(blocks, below, &[BlockId::FARMLAND]),
            Self::WaterPlant => water_plant_stands(blocks, below),
            Self::Anything | Self::Coral => blocks
                .block_at(below)
                .is_none_or(|state| blocks.registry().block_id(state) != Some(BlockId::AIR)),
            Self::MossTop => {
                let on_carpet = blocks
                    .block_at(below)
                    .is_none_or(|state| is_moss(blocks, state) == Some(Moss { upper: false }));
                on_carpet && moss_sides(blocks, pos, entry, state).1
            }
            Self::Dripleaf { head } => {
                let leaf = [BlockId::BIG_DRIPLEAF];
                let stands = is_one_of(blocks, below, &leaf)
                    || blocks
                        .block_at(below)
                        .is_some_and(|soil| soil_holds(blocks, "minecraft:azalea", soil));
                stands && (head || is_one_of(blocks, pos + IVec3::Y, &leaf))
            }
            Self::Chorus { flower } => chorus_holds(blocks, pos, flower),
            Self::Mushroom { plant } => blocks.block_at(below).is_none_or(|soil| {
                soil_holds(blocks, plant, soil)
                    || is_opaque(blocks, soil)
                        && blocks
                            .brightness_at(pos)
                            .is_some_and(|light| light < MUSHROOM_LIGHT)
            }),
            Self::TallSeagrass { upper } => {
                let (other, half) = if upper {
                    (below, "double_bot")
                } else {
                    (pos + IVec3::Y, "double_top")
                };
                let whole = blocks.block_at(other).is_none_or(|other| {
                    (entry.min_state_id..=entry.max_state_id).contains(&other)
                        && text(entry, other, "sea_grass_type") == Some(half)
                });
                whole && (upper || water_plant_stands(blocks, below))
            }
            Self::Spike { hanging } => spikes::holds(blocks, pos, entry, hanging),
        }
    }
}

/// Chorus as in Java Edition (BDS is only measured refusing it on stone, grass
/// and dust): a plant stands on chorus or end stone, or hangs out from a plant
/// that does, unless it has blocks both above and below it; a flower stands on
/// either, or in the open air beside exactly one plant.
fn chorus_holds(blocks: &impl BlockSource, pos: IVec3, flower: bool) -> bool {
    const STANDS: &[BlockId] = &[BlockId::CHORUS_PLANT, BlockId::END_STONE];
    let id = |at: IVec3| {
        blocks
            .block_at(at)
            .map(|state| blocks.registry().block_id(state).unwrap_or(BlockId::AIR))
    };
    let sides = SIDES.map(|side| pos + side.offset());
    let (Some(below), Some(above)) = (id(pos - IVec3::Y), id(pos + IVec3::Y)) else {
        return true;
    };
    if STANDS.contains(&below) || sides.iter().any(|&side| id(side).is_none()) {
        return true;
    }
    let mut plants = sides
        .iter()
        .filter(|&&side| id(side) == Some(BlockId::CHORUS_PLANT));
    if flower {
        let open = sides
            .iter()
            .filter(|&&side| id(side) == Some(BlockId::AIR))
            .count();
        return below == BlockId::AIR && plants.count() == 1 && open == 3;
    }
    let between = below != BlockId::AIR && above != BlockId::AIR;
    !between && plants.any(|&side| is_one_of(blocks, side - IVec3::Y, STANDS))
}

/// Which part of a pale moss carpet a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Moss {
    upper: bool,
}

fn is_moss(blocks: &impl BlockSource, state: u32) -> Option<Moss> {
    let entry = blocks.registry().get_by_runtime_id(state)?;
    (entry.block_id() == BlockId::PALE_MOSS_CARPET).then(|| Moss {
        upper: bit(entry, state, "upper_block_bit"),
    })
}

fn moss_side(face: Face) -> &'static str {
    match face {
        Face::North => "pale_moss_carpet_side_north",
        Face::South => "pale_moss_carpet_side_south",
        Face::West => "pale_moss_carpet_side_west",
        _ => "pale_moss_carpet_side_east",
    }
}

/// A pale moss carpet with the sides its neighbours give it, and whether it has
/// any: against a full face `short` (BDS: a lamp set east of a carpet, dust and
/// a repeater leave none), and `tall` where the upper part goes on up that side.
/// An upper part only keeps sides it has.
fn moss_sides(
    blocks: &impl BlockSource,
    pos: IVec3,
    entry: &BlockEntry,
    state: u32,
) -> (u32, bool) {
    let upper = bit(entry, state, "upper_block_bit");
    let side_of = |at: IVec3, part: Moss, property: &str| {
        blocks
            .block_at(at)
            .filter(|&other| is_moss(blocks, other) == Some(part))
            .and_then(|other| text(entry, other, property))
    };
    let (mut next, mut any) = (state, false);
    for face in SIDES {
        let property = moss_side(face);
        let value = if !full_face(blocks, pos, face) {
            "none"
        } else if upper {
            match side_of(pos - IVec3::Y, Moss { upper: false }, property) {
                Some("none") => "none",
                _ => text(entry, state, property).unwrap_or("none"),
            }
        } else {
            match side_of(pos + IVec3::Y, Moss { upper: true }, property) {
                None | Some("none") => "short",
                Some(_) => "tall",
            }
        };
        any |= value != "none";
        next = entry
            .with_state_value(next, property, side_value(value))
            .unwrap_or(next);
    }
    (next, any)
}

/// `value` as a side's state.
fn side_value(value: &str) -> StateValue {
    StateValue::Str(match value {
        "short" => "short",
        "tall" => "tall",
        _ => "none",
    })
}

/// Whether BDS keeps the state the block was set with until a neighbour
/// changes: moss carpets keep their sides (`support.json`) and spikes their
/// thickness (`redstone_dust_blocks.json` has them take it at the next change).
pub(crate) fn kept_as_set(entry: &BlockEntry) -> bool {
    entry.block_id() == BlockId::PALE_MOSS_CARPET || spikes::is_spike(entry)
}

/// `state` of `entry` at `pos` as its neighbours shape it: the sides of a pale
/// moss carpet, the tip of hanging moss (its lowest block), the thickness of a
/// spike, and a big dripleaf's leaf turning into stem under another.
pub(crate) fn shaped(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry, state: u32) -> u32 {
    match entry.block_id() {
        BlockId::PALE_MOSS_CARPET => moss_sides(blocks, pos, entry, state).0,
        BlockId::PALE_HANGING_MOSS => match blocks.block_at(pos - IVec3::Y) {
            None => state,
            Some(below) => {
                let tip = blocks.registry().block_id(below) != Some(BlockId::PALE_HANGING_MOSS);
                entry
                    .with_state_value(state, "tip", StateValue::Byte(u8::from(tip)))
                    .unwrap_or(state)
            }
        },
        BlockId::BIG_DRIPLEAF if bit(entry, state, "big_dripleaf_head") => {
            let covered = blocks.block_at(pos + IVec3::Y).is_some_and(|above| {
                blocks.registry().block_id(above) == Some(BlockId::BIG_DRIPLEAF)
            });
            if !covered {
                return state;
            }
            entry
                .with_state_value(state, "big_dripleaf_head", StateValue::Byte(0))
                .and_then(|stem| {
                    entry.with_state_value(stem, "big_dripleaf_tilt", StateValue::Str("none"))
                })
                .unwrap_or(state)
        }
        _ if spikes::is_spike(entry) => spikes::shaped(blocks, pos, entry, state),
        _ => state,
    }
}
