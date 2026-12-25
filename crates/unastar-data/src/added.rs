//! Block states beside the vanilla palette: those of the packs' blocks, and
//! those a saved world has of blocks nobody defines any more.
//!
//! Every state is numbered after the last vanilla one and keeps its number
//! while the process runs, so all tables by state (`shapes`, `light`, `motion`,
//! `fire`, `map_colors`) can answer for it without a registry at hand. Which
//! names and network numbers a server knows is up to its block registry: two
//! servers in one process may define one name differently, and then each has
//! states of its own.
//!
//! Nothing is ever removed. A definition that was added before is not added
//! again, and a full table is an error for whoever adds.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};

#[cfg(test)]
use crate::blocks::ALL_BLOCKS;
use crate::blocks::{BlockData, BlockProperty, StateValue};
use crate::fire::Flammability;
use crate::light::BlockLight;
use crate::map_colors::Paint;
use crate::shapes::ShapeBox;

/// The first number after the vanilla states.
pub const FIRST_STATE: u32 = 22_091;
/// How many states can be added. All numbers together fit 16 bits.
pub const MAX_STATES: usize = 43_000;
/// The most states of one block.
pub const MAX_BLOCK_STATES: usize = 4096;
/// The network number BDS 1.26.51 gives `minecraft:unknown`, whatever its name
/// hashes to: what clients see of a block nobody defines.
const UNKNOWN_HASH: u32 = 0xffff_fffe;

/// A property's value, owned.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OwnedValue {
    Byte(u8),
    Int(i32),
    Str(String),
}

/// What the tables by state say about one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StateFacts {
    pub collision: Vec<ShapeBox>,
    pub outline: Vec<ShapeBox>,
    pub light: BlockLight,
    pub flammability: Flammability,
    pub paint: Paint,
    /// The loot table it drops, by its key; without one it drops itself.
    pub loot: Option<String>,
}

/// How a placed block turns (its `minecraft:placement_*` traits).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlacementTraits {
    /// Degrees added to the player's yaw before it is turned into a direction.
    pub y_rotation_offset: f32,
}

/// A block to add.
#[derive(Debug, Clone, PartialEq)]
pub struct NewBlock {
    pub identifier: String,
    pub tags: Vec<String>,
    /// Each with its values, the default one first.
    pub properties: Vec<(String, Vec<OwnedValue>)>,
    /// One for each state: the values of the last property change fastest.
    pub states: Vec<StateFacts>,
    /// Negative: it cannot be mined.
    pub hardness: f32,
    pub resistance: f32,
    pub friction: f32,
    /// What `StartGame` sends about it.
    pub definition: Vec<u8>,
    pub placement: PlacementTraits,
}

/// An added block.
#[derive(Debug)]
pub struct Added {
    pub data: BlockData,
    states: &'static [StateFacts],
    pub placement: PlacementTraits,
    /// Nobody defines it: it stands for what a saved world has.
    pub is_placeholder: bool,
}

impl Added {
    /// The facts of its state `state`.
    pub fn facts(&self, state: u32) -> &'static StateFacts {
        &self.states[(state - self.data.min_state_id) as usize]
    }

    pub fn network_hash(&self, state: u32) -> u32 {
        self.data.network_hashes[(state - self.data.min_state_id) as usize]
    }
}

/// Why a block cannot be added.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    #[error(
        "there are no numbers left for more than {} block states beside the vanilla ones",
        MAX_STATES
    )]
    Full,
    #[error("{0} states, at most {most} are possible", most = MAX_BLOCK_STATES)]
    TooManyStates(usize),
}

type SavedStates = Vec<(String, OwnedValue)>;

#[derive(Default)]
struct Used {
    /// States that have a number.
    states: usize,
    blocks: Vec<(NewBlock, &'static Added)>,
    placeholders: HashMap<(String, SavedStates), u32>,
}

/// By number, from [`FIRST_STATE`] on. Written once each, read without a lock.
static STATES: LazyLock<Box<[OnceLock<&'static Added>]>> =
    LazyLock::new(|| (0..MAX_STATES).map(|_| OnceLock::new()).collect());
static USED: LazyLock<Mutex<Used>> = LazyLock::new(Mutex::default);

/// The block of the state `state`, if it was added.
#[inline]
pub fn of(state: u32) -> Option<&'static Added> {
    let index = state.checked_sub(FIRST_STATE)?;
    STATES.get(index as usize)?.get().copied()
}

fn leak(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

fn leaked(value: &OwnedValue) -> StateValue {
    match value {
        OwnedValue::Byte(byte) => StateValue::Byte(*byte),
        OwnedValue::Int(int) => StateValue::Int(*int),
        OwnedValue::Str(text) => StateValue::Str(leak(text)),
    }
}

/// The network number of a state: FNV-1a over its name and values as
/// little-endian NBT, the values by name. The test checks every vanilla state.
pub fn network_hash<'a>(
    name: &str,
    states: impl IntoIterator<Item = (&'a str, StateValue)>,
) -> u32 {
    fn text(out: &mut Vec<u8>, text: &str) {
        out.extend_from_slice(&(text.len() as u16).to_le_bytes());
        out.extend_from_slice(text.as_bytes());
    }
    let mut states: Vec<_> = states.into_iter().collect();
    states.sort_unstable_by_key(|(property, _)| *property);
    let mut nbt = vec![10, 0, 0, 8];
    text(&mut nbt, "name");
    text(&mut nbt, name);
    nbt.push(10);
    text(&mut nbt, "states");
    for (property, value) in states {
        let tag = match value {
            StateValue::Byte(_) => 1,
            StateValue::Int(_) => 3,
            StateValue::Str(_) => 8,
        };
        nbt.push(tag);
        text(&mut nbt, property);
        match value {
            StateValue::Byte(byte) => nbt.push(byte),
            StateValue::Int(int) => nbt.extend_from_slice(&int.to_le_bytes()),
            StateValue::Str(value) => text(&mut nbt, value),
        }
    }
    nbt.extend_from_slice(&[0, 0]);
    nbt.iter().fold(0x811c_9dc5, |hash: u32, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// Adds a block, or finds it when the same one was added before.
///
/// # Panics
/// When `states` has not one entry for each combination of values.
pub fn add(block: NewBlock) -> Result<&'static Added, AddError> {
    let mut used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, added)) = used.blocks.iter().find(|(known, _)| *known == block) {
        return Ok(added);
    }
    let combinations: usize = block
        .properties
        .iter()
        .map(|(_, values)| values.len())
        .product();
    assert_eq!(combinations, block.states.len(), "a fact for each state");
    let added = used.insert(block.clone(), false)?;
    used.blocks.push((block, added));
    Ok(added)
}

/// The state that stands for a saved `{name, states}` nobody defines. It is as
/// solid as `minecraft:unknown`, clients see that block, and it is saved as it
/// was read.
pub fn placeholder(name: &str, states: SavedStates) -> Result<u32, AddError> {
    let mut used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    let key = (name.to_owned(), states);
    if let Some(state) = used.placeholders.get(&key) {
        return Ok(*state);
    }
    let unknown = crate::blocks::get("minecraft:unknown").expect("a vanilla block");
    let state = unknown.default_state_id;
    let boxes = |shape: Option<crate::shapes::ShapeRef<'static>>| {
        shape
            .and_then(|shape| shape.boxes())
            .unwrap_or_default()
            .to_vec()
    };
    let block = NewBlock {
        identifier: key.0.clone(),
        tags: Vec::new(),
        properties: key
            .1
            .iter()
            .map(|(property, value)| (property.clone(), vec![value.clone()]))
            .collect(),
        states: vec![StateFacts {
            collision: boxes(crate::shapes::collision(state)),
            outline: boxes(crate::shapes::outline(state)),
            light: crate::light::of(state),
            ..StateFacts::default()
        }],
        hardness: unknown.hardness,
        resistance: unknown.resistance,
        friction: unknown.friction,
        definition: Vec::new(),
        placement: PlacementTraits::default(),
    };
    let added = used.insert(block, true)?;
    used.placeholders.insert(key, added.data.min_state_id);
    Ok(added.data.min_state_id)
}

impl Used {
    fn insert(
        &mut self,
        block: NewBlock,
        is_placeholder: bool,
    ) -> Result<&'static Added, AddError> {
        let count = block.states.len();
        if count > MAX_BLOCK_STATES {
            return Err(AddError::TooManyStates(count));
        }
        if self.states + count > MAX_STATES {
            return Err(AddError::Full);
        }
        let first = FIRST_STATE + self.states as u32;
        let properties: Vec<BlockProperty> = block
            .properties
            .iter()
            .map(|(name, values)| BlockProperty {
                name: leak(name),
                values: Vec::leak(values.iter().map(leaked).collect()),
            })
            .collect();
        let mut state_values = Vec::with_capacity(count * properties.len());
        let mut hashes = Vec::with_capacity(count);
        for index in 0..count {
            // The last property's values change fastest.
            let mut rest = index;
            let mut row = vec![0; properties.len()];
            for (column, property) in properties.iter().enumerate().rev() {
                row[column] = (rest % property.values.len()) as u8;
                rest /= property.values.len();
            }
            let values = properties
                .iter()
                .zip(&row)
                .map(|(property, value)| (property.name, property.values[usize::from(*value)]));
            hashes.push(if is_placeholder {
                UNKNOWN_HASH
            } else {
                network_hash(&block.identifier, values)
            });
            state_values.extend(row);
        }
        let states: &'static [StateFacts] = Vec::leak(block.states);
        let solid = is_full(&states[0].collision);
        let identifier = leak(&block.identifier);
        let tags: Vec<&'static str> = block.tags.iter().map(|tag| leak(tag)).collect();
        let added: &'static Added = Box::leak(Box::new(Added {
            data: BlockData {
                id: first,
                identifier,
                name: identifier,
                source: "pack",
                tags: Vec::leak(tags),
                state_id_count: count as u32,
                min_state_id: first,
                max_state_id: first + count as u32 - 1,
                default_state_id: first,
                hardness: block.hardness,
                resistance: block.resistance,
                is_transparent: !solid || states[0].light.dampening < 15,
                emit_light: states[0].light.emission,
                filter_light: states[0].light.dampening,
                friction: block.friction,
                material: SOLID_MATERIAL,
                blocks_motion: !states[0].collision.is_empty(),
                liquid: false,
                solid,
                falling: false,
                requires_correct_tool_for_drops: false,
                visual_shape: states[0]
                    .outline
                    .first()
                    .copied()
                    .unwrap_or([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
                properties: Vec::leak(properties),
                state_values: Vec::leak(state_values),
                network_hashes: Vec::leak(hashes),
                server_definition: (!is_placeholder).then(|| &*Vec::leak(block.definition)),
            },
            states,
            placement: block.placement,
            is_placeholder,
        }));
        for slot in &STATES[self.states..self.states + count] {
            slot.set(added).expect("a number is given once");
        }
        self.states += count;
        Ok(added)
    }
}

/// The native material number of the vanilla data-driven full blocks.
const SOLID_MATERIAL: u8 = 23;

fn is_full(boxes: &[ShapeBox]) -> bool {
    boxes == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
}

/// The vanilla states are those before [`FIRST_STATE`].
#[cfg(test)]
fn vanilla_states() -> u32 {
    ALL_BLOCKS
        .iter()
        .map(|block| block.max_state_id + 1)
        .max()
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ruby(identifier: &str, hardness: f32) -> NewBlock {
        let light = |emission| StateFacts {
            collision: vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]],
            light: BlockLight {
                emission,
                dampening: 3,
            },
            ..StateFacts::default()
        };
        NewBlock {
            identifier: identifier.into(),
            tags: vec!["test:tag".into()],
            properties: vec![
                (
                    "test:size".into(),
                    vec![OwnedValue::Int(4), OwnedValue::Int(7)],
                ),
                (
                    "test:on".into(),
                    vec![OwnedValue::Byte(0), OwnedValue::Byte(1)],
                ),
            ],
            states: [0, 1, 2, 3].map(light).to_vec(),
            hardness,
            resistance: 1.0,
            friction: 0.4,
            definition: vec![10, 0, 0],
            placement: PlacementTraits::default(),
        }
    }

    /// Every vanilla state hashes to its native number, but `minecraft:unknown`,
    /// which BDS gives one of its own.
    #[test]
    fn network_numbers_are_the_hashes_bds_1_26_51_has() {
        assert_eq!(vanilla_states(), FIRST_STATE);
        let mut own = Vec::new();
        for block in ALL_BLOCKS.iter() {
            for state in block.min_state_id..=block.max_state_id {
                let values = block.properties.iter().map(|property| {
                    let value = block.state_value(state, property.name).unwrap();
                    (property.name, value)
                });
                let native = block.network_hashes[(state - block.min_state_id) as usize];
                if network_hash(block.identifier, values) != native {
                    own.push((block.identifier, native));
                }
            }
        }
        assert_eq!(own, [("minecraft:unknown", UNKNOWN_HASH)]);
    }

    #[test]
    fn an_added_block_answers_in_every_table() {
        let added = add(ruby("test:ruby", 2.5)).unwrap();
        let data = &added.data;
        assert!(data.min_state_id >= FIRST_STATE);
        assert_eq!(data.state_id_count, 4);
        let state = data
            .with_state_value(data.default_state_id, "test:on", StateValue::Byte(1))
            .unwrap();
        assert_eq!(state, data.min_state_id + 1);
        assert_eq!(
            data.state_value(state, "test:size"),
            Some(StateValue::Int(4))
        );
        assert_eq!(crate::light::of(state).emission, 1);
        let boxes = crate::shapes::collision(state).unwrap().boxes().unwrap();
        assert_eq!(boxes, [[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]);
        assert_eq!(crate::motion::block(state).friction, 0.4);
        // Beyond what was added there is nothing.
        assert!(of(u32::MAX).is_none());
        assert!(crate::shapes::collision(FIRST_STATE + MAX_STATES as u32).is_none());
    }

    #[test]
    fn the_same_block_is_added_once_and_another_definition_beside_it() {
        let first = add(ruby("test:twice", 1.0)).unwrap();
        assert!(std::ptr::eq(first, add(ruby("test:twice", 1.0)).unwrap()));
        let other = add(ruby("test:twice", 9.0)).unwrap();
        assert_ne!(first.data.min_state_id, other.data.min_state_id);
        // Clients number them alike: the number is made of name and values.
        assert_eq!(first.data.network_hashes, other.data.network_hashes);
    }

    #[test]
    fn a_placeholder_keeps_the_name_and_values_and_shows_as_unknown() {
        let states = vec![("gone:size".to_owned(), OwnedValue::Int(3))];
        let state = placeholder("gone:block", states.clone()).unwrap();
        assert_eq!(placeholder("gone:block", states).unwrap(), state);
        assert_ne!(placeholder("gone:block", Vec::new()).unwrap(), state);
        let added = of(state).unwrap();
        assert!(added.is_placeholder);
        assert_eq!(added.data.identifier, "gone:block");
        let size = added.data.state_value(state, "gone:size");
        assert_eq!(size, Some(StateValue::Int(3)));
        assert_eq!(added.network_hash(state), UNKNOWN_HASH);
        assert!(crate::shapes::collision(state).unwrap().boxes().is_some());
    }

    #[test]
    fn a_block_of_too_many_states_is_refused() {
        let mut block = ruby("test:many", 1.0);
        let values = (0..MAX_BLOCK_STATES as i32 + 1).map(OwnedValue::Int);
        block.properties = vec![("test:n".into(), values.collect())];
        block.states = vec![StateFacts::default(); MAX_BLOCK_STATES + 1];
        assert!(matches!(add(block), Err(AddError::TooManyStates(_))));
    }
}
