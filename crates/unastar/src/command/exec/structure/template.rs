//! A structure in memory and as its `structuretemplate_<name>` record.

use std::collections::{BTreeMap, HashMap};

use glam::IVec3;
use unastar_data::added::OwnedValue;
use zuri_nbt::{NBTTag, tag};

use crate::item::nbt::DiskNbt;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, SavedStateValue, StateValue};
use crate::storage::level::nbt::{self, Compound, Tag};
use crate::storage::level::records::{BLOCK_STATE_VERSION, StoredBlockState, StoredStructure};

/// "No block" in a layer: the place is left as it is (structure void).
pub(crate) const VOID: u32 = u32::MAX;

/// What a record keeps for one place under its index: the block actor there.
const BLOCK_ACTOR: &str = "block_entity_data";

/// One saved box of blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct StructureTemplate {
    pub size: IVec3,
    /// Block states or [`VOID`], z fastest, then y, then x (the
    /// `.mcstructure` order).
    pub blocks: Vec<u32>,
    /// The liquid layer in the same order, when any place has one.
    pub liquids: Option<Vec<u32>>,
    /// What else a record holds for single places, by their index: block
    /// actors, and what BDS writes and nothing here reads.
    pub place_data: BTreeMap<usize, tag::Compound>,
    /// The saved actors, where they stood in the world.
    pub actors: Vec<tag::Compound>,
    /// Saved in `disk` mode: kept with the world (`structuretemplate_<name>`).
    pub disk: bool,
    /// The box's lowest corner when it was saved.
    pub origin: IVec3,
}

impl StructureTemplate {
    pub(super) fn index(&self, x: i32, y: i32, z: i32) -> usize {
        ((x * self.size.y + y) * self.size.z + z) as usize
    }

    /// The block actor saved for the place `index`.
    pub(super) fn block_actor(&self, index: usize) -> Option<&tag::Compound> {
        match self.place_data.get(&index)?.0.get(BLOCK_ACTOR)? {
            NBTTag::Compound(actor) => Some(actor),
            _ => None,
        }
    }

    pub(super) fn set_block_actor(&mut self, index: usize, actor: tag::Compound) {
        let data = HashMap::from([(BLOCK_ACTOR.to_owned(), NBTTag::Compound(actor))]);
        self.place_data.insert(index, tag::Compound(data));
    }

    /// The structure as its `structuretemplate_<name>` record stores it
    /// (BDS's layout: the palette in the order blocks first appear, a second
    /// layer of indices only when there are liquids).
    pub fn to_stored(&self, blocks: &BlockRegistry) -> StoredStructure {
        let mut palette: Vec<u32> = Vec::new();
        let mut known: HashMap<u32, i32> = HashMap::new();
        let layers = std::iter::once(&self.blocks)
            .chain(&self.liquids)
            .map(|layer| {
                let index = |block: &u32| {
                    if *block == VOID {
                        return -1;
                    }
                    *known.entry(*block).or_insert_with(|| {
                        palette.push(*block);
                        palette.len() as i32 - 1
                    })
                };
                layer.iter().map(index).collect()
            })
            .collect();
        StoredStructure {
            size: self.size.to_array(),
            origin: self.origin.to_array(),
            layers,
            palette: palette
                .iter()
                .map(|block| stored_state(blocks, *block))
                .collect(),
            entities: self
                .actors
                .iter()
                .filter_map(|actor| to_record(actor).map(Tag::Compound))
                .collect(),
            block_position_data: self
                .place_data
                .iter()
                .filter_map(|(index, data)| {
                    Some((index.to_string(), Tag::Compound(to_record(data)?)))
                })
                .collect(),
        }
    }

    /// The structure a record holds. Fails for blocks that are not in the
    /// 1.26.51 palette and for data it cannot keep, so such a record stays as
    /// it is instead of loading without part of it.
    pub fn from_stored(stored: &StoredStructure, blocks: &BlockRegistry) -> Result<Self, String> {
        let palette = stored
            .palette
            .iter()
            .map(|state| runtime_state(blocks, state))
            .collect::<Result<Vec<u32>, String>>()?;
        // A record's indices are -1 or in its palette (checked when read).
        let layer = |indices: &Vec<i32>| -> Vec<u32> {
            let block = |index: &i32| usize::try_from(*index).ok().and_then(|i| palette.get(i));
            indices
                .iter()
                .map(|index| block(index).copied().unwrap_or(VOID))
                .collect()
        };
        let blocks = stored.layers.first().map(&layer).unwrap_or_default();
        let liquids = stored
            .layers
            .get(1)
            .filter(|indices| indices.iter().any(|index| *index != -1))
            .map(&layer);
        let mut place_data = BTreeMap::new();
        for (index, data) in &stored.block_position_data {
            let place = index
                .parse::<usize>()
                .ok()
                .filter(|index| *index < blocks.len())
                .ok_or_else(|| format!("it has data for a place {index:?}"))?;
            place_data.insert(place, from_record(data)?);
        }
        let actors = stored
            .entities
            .iter()
            .map(from_record)
            .collect::<Result<_, String>>()?;
        Ok(Self {
            size: IVec3::from_array(stored.size),
            blocks,
            liquids,
            place_data,
            actors,
            disk: true,
            origin: IVec3::from_array(stored.origin),
        })
    }
}

/// A compound of the world as a record's. `None` when it holds a text no save
/// can hold.
fn to_record(compound: &tag::Compound) -> Option<Compound> {
    let mut bytes = Vec::new();
    NBTTag::Compound(compound.clone())
        .write(&mut bytes, DiskNbt)
        .ok()?;
    nbt::read_record(&bytes).ok()
}

/// A record's compound as the world keeps one.
fn from_record(tag: &Tag) -> Result<tag::Compound, String> {
    let compound = tag.as_compound().ok_or("it has data that is no compound")?;
    let bytes = nbt::write_record(compound);
    match NBTTag::read(&mut bytes.as_slice(), DiskNbt) {
        Ok(NBTTag::Compound(compound)) => Ok(compound),
        Ok(_) => Err("it has data that is no compound".into()),
        Err(error) => Err(format!("it has unreadable data: {error:?}")),
    }
}

fn state_tag(value: StateValue) -> Tag {
    match value {
        StateValue::Byte(v) => Tag::Byte(v as i8),
        StateValue::Int(v) => Tag::Int(v),
        StateValue::Str(v) => Tag::String(v.to_owned()),
    }
}

/// The states of a canonical block state, as palette entries hold them.
fn state_compound(entry: &BlockEntry, runtime_id: u32) -> Compound {
    entry
        .data
        .properties
        .iter()
        .filter_map(|property| {
            entry
                .state_value(runtime_id, property.name)
                .map(|value| (property.name.to_owned(), state_tag(value)))
        })
        .collect()
}

/// A block state as a structure palette entry (BDS writes the 1.26.51 block
/// version with every entry).
fn stored_state(blocks: &BlockRegistry, runtime_id: u32) -> StoredBlockState {
    let entry = blocks
        .get_by_runtime_id(runtime_id)
        .expect("structures hold canonical block states");
    if let Some(saved) = unastar_data::added::of(runtime_id).and_then(|added| added.saved.as_ref())
    {
        let states = saved.states.iter().map(|(name, value)| {
            let value = match value {
                OwnedValue::Byte(value) => Tag::Byte(*value as i8),
                OwnedValue::Int(value) => Tag::Int(*value),
                OwnedValue::Str(value) => Tag::String(value.clone()),
            };
            (name.clone(), value)
        });
        return StoredBlockState {
            name: saved.name.clone(),
            states: states.collect(),
            data: saved.data,
            version: saved.version.unwrap_or(0),
        };
    }
    StoredBlockState {
        name: entry.string_id.clone(),
        states: state_compound(entry, runtime_id),
        data: None,
        version: BLOCK_STATE_VERSION,
    }
}

/// The canonical state a palette entry names: its block and exactly its
/// states, under the names of today. One nobody knows stays what it was, as in a
/// chunk.
fn runtime_state(blocks: &BlockRegistry, state: &StoredBlockState) -> Result<u32, String> {
    if let Some(data) = state.data {
        let block = blocks.saved_block_with_data(&state.name, data, None);
        return block
            .map(|(state, _)| state)
            .map_err(|error| error.to_string());
    }
    let values = state.states.iter().map(|(name, value)| match value {
        Tag::Byte(byte) => Ok((name.as_str(), SavedStateValue::Byte(*byte as u8))),
        Tag::Int(int) => Ok((name.as_str(), SavedStateValue::Int(*int))),
        Tag::String(text) => Ok((name.as_str(), SavedStateValue::Str(text))),
        _ => Err(format!("{name} has a value no block state has")),
    });
    let values = values.collect::<Result<Vec<_>, String>>()?;
    blocks
        .saved_state(&state.name, &values, Some(state.version))
        .map_err(|error| error.to_string())
}
