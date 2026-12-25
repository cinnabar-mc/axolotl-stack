//! What a structure block keeps, and what it does when an operator presses its
//! button or power reaches it: save the blocks beside it as a structure, or
//! load one there ([`crate::command::exec::structure`] does the work, as for
//! `/structure`).
//!
//! The fields are those public descriptions of Bedrock saves list for
//! `StructureBlock`. Corner, data and export blocks keep their settings and do
//! nothing.

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::StructureBlockUpdatePacket;
use jolyne::valentine::types::{
    EnumsAnimationMode, EnumsMirror, EnumsRotation, EnumsStructureBlockType,
    EnumsStructureRedstoneSaveMode,
};
use zuri_nbt::{NBTTag, tag};

use super::{Fields, MAX_NAME_CHARS, OperatorBlock, Refusal, at, bounded};
use crate::command::exec::structure::{
    self, Animation, Contents, MAX_ANIMATION_SECONDS, MAX_SIZE, Placement, Steps, Turn,
};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, StateValue};
use crate::server::game::block_actors::{byte, header, int, long, string};
use crate::server::game::types::BlockRegistryResource;
use crate::server::game::{block_actors, blocks};
use crate::world::block_entity::BlockEntity;
use crate::world::ecs::BlockChanged;

const ACTOR_ID: &str = "StructureBlock";
/// How far from its block a structure may start along each axis (ours: the
/// largest structure's height; the editor's own limit is not measured).
const MAX_OFFSET: i32 = 384;
const MODE: &str = "structure_block_type";

/// Structure blocks power has reached since the last tick. They run after the
/// circuit, not in the middle of its update.
#[derive(Resource, Debug, Default)]
pub(super) struct StructureBlocks {
    triggered: Vec<IVec3>,
}

/// The settings of the editor.
#[derive(Debug, Clone, PartialEq)]
struct Settings {
    name: String,
    data: String,
    include_players: bool,
    show_bounding_box: bool,
    ignore_entities: bool,
    remove_blocks: bool,
    offset: IVec3,
    size: IVec3,
    /// Quarter turns clockwise.
    rotation: u8,
    /// 1 for `x`, 2 for `z`, 3 for both.
    mirror: u8,
    animation_mode: u8,
    animation_seconds: f32,
    /// A loaded block that can hold water does if it is put into some.
    waterlogged: bool,
    /// Percent of the blocks a load places.
    integrity: f32,
    seed: u32,
    save_to_disk: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: String::new(),
            data: String::new(),
            include_players: false,
            show_bounding_box: true,
            ignore_entities: false,
            remove_blocks: false,
            offset: IVec3::NEG_Y,
            size: IVec3::splat(5),
            rotation: 0,
            mirror: 0,
            animation_mode: 0,
            animation_seconds: 0.0,
            waterlogged: false,
            integrity: 100.0,
            seed: 0,
            save_to_disk: false,
        }
    }
}

/// What an operator sets in the editor, read and bounded.
pub(super) struct Edit {
    /// The block's `structure_block_type`.
    mode: &'static str,
    settings: Settings,
}

/// Reads the editor's settings, or refuses them.
pub(super) fn read_edit(packet: &StructureBlockUpdatePacket) -> Result<Edit, Refusal> {
    let data = &packet.structure_data;
    let mode = match data.structure_block_type {
        EnumsStructureBlockType::Data => "data",
        EnumsStructureBlockType::Save => "save",
        EnumsStructureBlockType::Load => "load",
        EnumsStructureBlockType::Corner => "corner",
        EnumsStructureBlockType::Export => "export",
        EnumsStructureBlockType::Invalid | EnumsStructureBlockType::Unknown(_) => {
            return Err(Refusal::BadValue);
        }
    };
    let set = &data.structure_settings;
    let size = IVec3::new(
        set.structure_size.x,
        set.structure_size.y,
        set.structure_size.z,
    );
    let offset = IVec3::new(
        set.structure_offset.x,
        set.structure_offset.y,
        set.structure_offset.z,
    );
    let reach = IVec3::splat(MAX_OFFSET);
    if size.cmplt(IVec3::ZERO).any()
        || size.cmpgt(MAX_SIZE).any()
        || offset.cmplt(-reach).any()
        || offset.cmpgt(reach).any()
        // Not a number is in no range.
        || !(0.0..=100.0).contains(&set.integrity_value)
        || !(0.0..=MAX_ANIMATION_SECONDS).contains(&set.animation_seconds)
    {
        return Err(Refusal::BadValue);
    }
    let settings = Settings {
        name: bounded(&data.structure_name, MAX_NAME_CHARS)?,
        data: bounded(&data.data_field, MAX_NAME_CHARS)?,
        include_players: data.shouldincludeplayers,
        show_bounding_box: data.shouldshowboundingbox,
        ignore_entities: set.shouldignoreentities,
        remove_blocks: set.shouldignoreblocks,
        offset,
        size,
        rotation: match set.rotation {
            EnumsRotation::None => 0,
            EnumsRotation::Rotate90 => 1,
            EnumsRotation::Rotate180 => 2,
            EnumsRotation::Rotate270 => 3,
            EnumsRotation::Unknown(_) => return Err(Refusal::BadValue),
        },
        mirror: match set.mirror {
            EnumsMirror::None => 0,
            EnumsMirror::X => 1,
            EnumsMirror::Z => 2,
            EnumsMirror::Xz => 3,
            EnumsMirror::Unknown(_) => return Err(Refusal::BadValue),
        },
        animation_mode: match set.animation_mode {
            EnumsAnimationMode::None => 0,
            EnumsAnimationMode::Layers => 1,
            EnumsAnimationMode::Blocks => 2,
            EnumsAnimationMode::Unknown(_) => return Err(Refusal::BadValue),
        },
        animation_seconds: set.animation_seconds,
        waterlogged: packet.is_waterlogged,
        integrity: set.integrity_value,
        seed: set.integrity_seed,
        save_to_disk: match data.redstone_save_mode {
            EnumsStructureRedstoneSaveMode::Savestomemory => false,
            EnumsStructureRedstoneSaveMode::Savestodisk => true,
            EnumsStructureRedstoneSaveMode::Unknown(_) => return Err(Refusal::BadValue),
        },
    };
    Ok(Edit { mode, settings })
}

/// A structure block's actor.
#[derive(Debug, Clone, PartialEq)]
struct StructureBlock {
    settings: Settings,
    powered: bool,
    extra: tag::Compound,
}

/// The fields read and written here.
/// Whether loaded blocks are waterlogged. Our name: BDS's is not known.
const WATERLOGGED: &str = "waterlogged";

const KNOWN: &[&str] = &[
    "id",
    "x",
    "y",
    "z",
    "structureName",
    "dataField",
    "data",
    "includePlayers",
    "showBoundingBox",
    "ignoreEntities",
    "removeBlocks",
    "xStructureOffset",
    "yStructureOffset",
    "zStructureOffset",
    "xStructureSize",
    "yStructureSize",
    "zStructureSize",
    "rotation",
    "mirror",
    "animationMode",
    "animationSeconds",
    WATERLOGGED,
    "integrity",
    "seed",
    "redstoneSaveMode",
    "isPowered",
];

impl StructureBlock {
    /// The actor at `pos`, a blank one when there is none. What a saved one
    /// says is held to the bounds of an edit.
    fn read(world: &World, pos: IVec3) -> Self {
        let actor = block_actors::read(world, pos);
        let fields = Fields(actor.unwrap_or_default());
        let new = Settings::default();
        let flag = |name: &str, new: bool| fields.flag(name).unwrap_or(new);
        let xyz = |names: [&str; 3], new: IVec3| {
            let new = new.to_array();
            IVec3::from_array([0, 1, 2].map(|i| fields.int(names[i]).unwrap_or(new[i])))
        };
        let small = |name: &str, most: i32| fields.int(name).unwrap_or(0).clamp(0, most) as u8;
        let reach = IVec3::splat(MAX_OFFSET);
        let settings = Settings {
            name: fields.text("structureName").unwrap_or_default(),
            data: fields.text("dataField").unwrap_or_default(),
            include_players: flag("includePlayers", new.include_players),
            show_bounding_box: flag("showBoundingBox", new.show_bounding_box),
            ignore_entities: flag("ignoreEntities", new.ignore_entities),
            remove_blocks: flag("removeBlocks", new.remove_blocks),
            offset: xyz(
                ["xStructureOffset", "yStructureOffset", "zStructureOffset"],
                new.offset,
            )
            .clamp(-reach, reach),
            size: xyz(
                ["xStructureSize", "yStructureSize", "zStructureSize"],
                new.size,
            )
            .clamp(IVec3::ZERO, MAX_SIZE),
            rotation: small("rotation", 3),
            mirror: small("mirror", 3),
            animation_mode: small("animationMode", 2),
            animation_seconds: fields
                .float("animationSeconds")
                .unwrap_or(0.0)
                .clamp(0.0, MAX_ANIMATION_SECONDS),
            waterlogged: flag(WATERLOGGED, new.waterlogged),
            integrity: fields
                .float("integrity")
                .unwrap_or(new.integrity)
                .clamp(0.0, 100.0),
            seed: fields.number("seed").unwrap_or(0) as u32,
            save_to_disk: flag("redstoneSaveMode", new.save_to_disk),
        };
        Self {
            settings,
            powered: flag("isPowered", false),
            extra: fields.rest(KNOWN),
        }
    }

    /// Writes the actor to its chunk.
    fn write(&self, world: &mut World, pos: IVec3) -> Option<BlockEntity> {
        let mode = match mode_at(world, pos)? {
            "save" => 1,
            "load" => 2,
            "corner" => 3,
            "invalid" => 4,
            "export" => 5,
            _ => 0,
        };
        let set = &self.settings;
        let mut out = self.extra.0.clone();
        out.extend(header(ACTOR_ID, pos));
        out.entry("isMovable".into()).or_insert_with(|| byte(1));
        let float = |value: f32| NBTTag::Float(tag::Float(value));
        for (name, value) in [
            ("structureName", string(&set.name)),
            ("dataField", string(&set.data)),
            ("data", int(mode)),
            ("includePlayers", byte(u8::from(set.include_players))),
            ("showBoundingBox", byte(u8::from(set.show_bounding_box))),
            ("ignoreEntities", byte(u8::from(set.ignore_entities))),
            ("removeBlocks", byte(u8::from(set.remove_blocks))),
            ("xStructureOffset", int(set.offset.x)),
            ("yStructureOffset", int(set.offset.y)),
            ("zStructureOffset", int(set.offset.z)),
            ("xStructureSize", int(set.size.x)),
            ("yStructureSize", int(set.size.y)),
            ("zStructureSize", int(set.size.z)),
            ("rotation", byte(set.rotation)),
            ("mirror", byte(set.mirror)),
            ("animationMode", byte(set.animation_mode)),
            ("animationSeconds", float(set.animation_seconds)),
            (WATERLOGGED, byte(u8::from(set.waterlogged))),
            ("integrity", float(set.integrity)),
            ("seed", long(i64::from(set.seed))),
            ("redstoneSaveMode", int(i32::from(set.save_to_disk))),
            ("isPowered", byte(u8::from(self.powered))),
        ] {
            out.insert(name.to_owned(), value);
        }
        block_actors::write(world, pos, tag::Compound(out))
    }
}

/// The state a new structure block takes that is put down as `state`: one that is `data`,
/// the state its item and `/setblock` name, saves, as BDS 1.26.51 has it
/// (`measured/pistons/pistons_blocks.json`). `None` when it stays as it is.
fn new_state(blocks: &BlockRegistry, state: u32) -> Option<u32> {
    let block = blocks.get_by_runtime_id(state)?;
    (block.state_value(state, MODE) == Some(StateValue::Str("data")))
        .then(|| block.with_state_value(state, MODE, StateValue::Str("save")))?
}

/// A player placed the structure block at `pos`, whose state is `state`. At once: its
/// actor is written next, and one with an actor is not new any more ([`watch_new`]).
pub(super) fn placed(world: &mut World, pos: IVec3, state: u32) {
    let next = world
        .get_resource::<BlockRegistryResource>()
        .and_then(|blocks| new_state(&blocks.0, state));
    if let Some(next) = next {
        blocks::write_block(world, pos, next, false);
    }
}

/// Observer: a structure block that a command or a plugin puts down and that has no
/// actor takes the state of a new one ([`new_state`]).
pub(super) fn watch_new(
    changed: On<BlockChanged>,
    blocks: Option<Res<BlockRegistryResource>>,
    mut commands: Commands,
) {
    let (event, Some(blocks)) = (changed.event(), blocks) else {
        return;
    };
    let is_one = |state: u32| blocks.0.block_id(state) == Some(BlockId::STRUCTURE_BLOCK);
    if !is_one(event.new_block) || is_one(event.old_block) {
        return;
    }
    let (pos, state) = (event.block_pos, event.new_block);
    if let Some(saves) = new_state(&blocks.0, state) {
        commands.queue(move |world: &mut World| {
            let still = blocks::block_at(world, (pos.x, pos.y, pos.z)) == Some(state);
            if still && block_actors::read(world, pos).is_none() {
                blocks::write_block(world, pos, saves, false);
            }
        });
    }
}

/// The `structure_block_type` of the structure block at `pos`.
fn mode_at(world: &World, pos: IVec3) -> Option<&'static str> {
    let (OperatorBlock::Structure, state) = at(world, pos)? else {
        return None;
    };
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    match registry
        .get_by_runtime_id(state)?
        .state_value(state, MODE)?
    {
        StateValue::Str(mode) => Some(mode),
        _ => None,
    }
}

/// Writes the block's actor as it is, a blank one when it has none.
pub(super) fn store(world: &mut World, pos: IVec3) -> Option<BlockEntity> {
    StructureBlock::read(world, pos).write(world, pos)
}

/// Applies `edit` to the structure block at `pos`, whose state is `state`.
pub(super) fn edit(world: &mut World, pos: IVec3, state: u32, edit: Edit) {
    let next = world
        .get_resource::<BlockRegistryResource>()
        .and_then(|registry| {
            registry.0.get_by_runtime_id(state)?.with_state_value(
                state,
                MODE,
                StateValue::Str(edit.mode),
            )
        });
    let mut block = StructureBlock::read(world, pos);
    if let Some(next) = next.filter(|next| *next != state) {
        blocks::write_block(world, pos, next, false);
    }
    block.settings = edit.settings;
    if let Some(stored) = block.write(world, pos) {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
}

/// Power reached (`on`) or left the structure block at `pos`; as for command
/// blocks its own memory decides what is new.
pub(super) fn powered(world: &mut World, pos: IVec3, on: bool) {
    let mut block = StructureBlock::read(world, pos);
    if block.powered == on {
        return;
    }
    block.powered = on;
    block.write(world, pos);
    if on {
        world.resource_mut::<StructureBlocks>().triggered.push(pos);
    }
}

/// Runs the structure blocks power has reached.
pub(super) fn run_triggered(world: &mut World) {
    let triggered = std::mem::take(&mut world.resource_mut::<StructureBlocks>().triggered);
    for pos in triggered {
        let to_disk = StructureBlock::read(world, pos).settings.save_to_disk;
        run(world, pos, to_disk);
    }
}

/// An operator pressed the button of the editor: what it saves is kept with
/// the world (the redstone save mode is for redstone).
pub(super) fn press(world: &mut World, pos: IVec3) {
    run(world, pos, true);
}

fn run(world: &mut World, pos: IVec3, to_disk: bool) {
    let Some(mode) = mode_at(world, pos) else {
        return;
    };
    let set = StructureBlock::read(world, pos).settings;
    if set.name.trim().is_empty() {
        return;
    }
    let contents = Contents {
        blocks: !set.remove_blocks,
        actors: !set.ignore_entities,
    };
    let start = pos + set.offset;
    match mode {
        "save" if set.size.cmpgt(IVec3::ZERO).all() => {
            structure::save_box(world, &set.name, start, set.size, contents, to_disk);
        }
        "load" => {
            let placement = Placement {
                turn: Turn::new(set.rotation, set.mirror & 1 != 0, set.mirror & 2 != 0),
                contents,
                integrity: set.integrity,
                seed: u64::from(set.seed),
                waterlogged: set.waterlogged,
                animation: match set.animation_mode {
                    1 => Some(Steps::Layers),
                    2 => Some(Steps::Blocks),
                    _ => None,
                }
                .map(|steps| Animation {
                    steps,
                    ticks: structure::animation_ticks(set.animation_seconds),
                }),
            };
            structure::load_at(world, &set.name, start, &placement);
        }
        _ => {}
    }
}
