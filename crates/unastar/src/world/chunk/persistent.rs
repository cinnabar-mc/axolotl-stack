//! Palette entries of persistent block storages, the form BDS saves sub-chunks in.
//!
//! Each entry is a rooted little-endian NBT compound
//! `{name: string, states: {property: byte | int | string, ...}, version: int}`
//! (BDS 1.26.51 writes exactly these three fields, in that order). The reader
//! is flat and bounded: it accepts only that shape (and `val` in the place of `states`,
//! a data value from before 1.13) and resolves the entry to a runtime state through the
//! block registry, which knows the names of older games. An entry it cannot read is an
//! error. A `minecraft:` block nobody knows, of a newer game or an old add-on, is
//! `minecraft:unknown` for everybody and is written as it was read. A block of another
//! namespace belongs to a pack. The reader does not know which packs a server has: it
//! gives every such entry a state that stands for the name and values
//! (`unastar_data::added`), and the world that takes the column puts its own blocks in their place
//! ([`Chunk::define`](super::Chunk::define)). What no pack defines stays, and is
//! written as it was read.
//! The writer produces the bytes BDS writes for every canonical state.

use std::sync::LazyLock;

use unastar_data::added;

use crate::registry::block::{BlockRegistry, SavedStateValue, Unshaped};

const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
const TAG_INT: u8 = 3;
const TAG_STRING: u8 = 8;
const TAG_COMPOUND: u8 = 10;

/// The `version` of every palette entry BDS 1.26.51 writes: block-state
/// version 1.21.60.33 as `major << 24 | minor << 16 | patch << 8 | revision`.
/// Every state of the 1.26.51 native block palette carries it, and so does every
/// entry of every record BDS saved in the sub-chunk fixture worlds, blocks of
/// the 1.21.x drops included (`tests/bds_subchunks.rs`).
pub(super) const BLOCK_STATE_VERSION: i32 = unastar_data::block_upgrade::CURRENT_VERSION;

/// The persistent palette entry of every canonical state, by runtime id.
static ENTRIES: LazyLock<Vec<Box<[u8]>>> = LazyLock::new(|| {
    let registry = BlockRegistry::vanilla();
    let len = registry
        .iter()
        .map(|block| block.max_state_id as usize + 1)
        .max()
        .unwrap_or(0);
    let mut entries = vec![Box::<[u8]>::default(); len];
    for block in registry.iter() {
        // BDS writes compound fields sorted by name (byte order).
        let mut properties: Vec<&str> = block.data.properties.iter().map(|p| p.name).collect();
        properties.sort_unstable();
        for state in block.min_state_id..=block.max_state_id {
            let values = properties.iter().map(|&property| {
                let value = block
                    .state_value(state, property)
                    .expect("every canonical state has a value for each property");
                (property, value)
            });
            entries[state as usize] =
                entry_bytes(&block.string_id, values, None, Some(BLOCK_STATE_VERSION));
        }
    }
    entries
});

/// Append the palette entry of canonical state `runtime_id`, byte for byte as
/// BDS 1.26.51 writes it: `{name, states, version}` with the states sorted by
/// name, each with its registry NBT type.
///
/// # Panics
/// If `runtime_id` is not a canonical state. Decoded storages hold only
/// canonical states, and the providers check a column with
/// [`Chunk::unknown_block_state`](super::Chunk::unknown_block_state) before
/// they save it.
pub(super) fn write_palette_entry(out: &mut Vec<u8>, runtime_id: u32) {
    if let Some(added) = added::of(runtime_id) {
        if let Some(saved) = &added.saved {
            // As the world had it.
            let values = saved.states.iter();
            let values = values.map(|(key, value)| (key.as_str(), value));
            out.extend_from_slice(&entry_bytes(&saved.name, values, saved.data, saved.version));
            return;
        }
        let mut names: Vec<&str> = added.data.properties.iter().map(|p| p.name).collect();
        names.sort_unstable();
        let values = names.into_iter().filter_map(|name| {
            let value = added.data.state_value(runtime_id, name)?;
            Some((name, value))
        });
        out.extend_from_slice(&entry_bytes(
            added.data.identifier,
            values,
            None,
            Some(BLOCK_STATE_VERSION),
        ));
        return;
    }
    let entry = ENTRIES
        .get(runtime_id as usize)
        .filter(|entry| !entry.is_empty())
        .unwrap_or_else(|| panic!("block runtime id {runtime_id} is not a canonical state"));
    out.extend_from_slice(entry);
}

/// An entry with `states`, or with the data value `data` in their place.
fn entry_bytes<'a>(
    name: &str,
    states: impl Iterator<Item = (&'a str, impl Into<SavedStateValue<'a>>)>,
    data: Option<i16>,
    version: Option<i32>,
) -> Box<[u8]> {
    let mut out = vec![TAG_COMPOUND];
    put_string(&mut out, "");
    out.push(TAG_STRING);
    put_string(&mut out, "name");
    put_string(&mut out, name);
    if let Some(data) = data {
        out.push(TAG_SHORT);
        put_string(&mut out, "val");
        out.extend_from_slice(&data.to_le_bytes());
    } else {
        put_states(&mut out, states);
    }
    if let Some(version) = version {
        out.push(TAG_INT);
        put_string(&mut out, "version");
        out.extend_from_slice(&version.to_le_bytes());
    }
    out.push(TAG_END);
    out.into_boxed_slice()
}

fn put_states<'a>(
    out: &mut Vec<u8>,
    states: impl Iterator<Item = (&'a str, impl Into<SavedStateValue<'a>>)>,
) {
    out.push(TAG_COMPOUND);
    put_string(out, "states");
    for (key, value) in states {
        match value.into() {
            SavedStateValue::Byte(byte) => {
                out.push(TAG_BYTE);
                put_string(out, key);
                out.push(byte);
            }
            SavedStateValue::Int(int) => {
                out.push(TAG_INT);
                put_string(out, key);
                out.extend_from_slice(&int.to_le_bytes());
            }
            SavedStateValue::Str(text) => {
                out.push(TAG_STRING);
                put_string(out, key);
                put_string(out, text);
            }
        }
    }
    out.push(TAG_END);
}

/// NBT string: u16 LE byte length, then UTF-8.
fn put_string(out: &mut Vec<u8>, text: &str) {
    let len = u16::try_from(text.len()).expect("block names and states are short");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

/// Read the palette entry at `*offset`, advance past it and return its
/// runtime state. `unshaped` is added to when the entry is from before the game saved how such
/// a block meets its neighbours ([`BlockRegistry::saved_block`]).
pub(super) fn read_palette_entry(
    data: &[u8],
    offset: &mut usize,
    unshaped: &mut Unshaped,
) -> Result<u32, String> {
    let mut reader = Reader {
        data,
        offset: *offset,
    };
    let Entry {
        name,
        states,
        version,
    } = reader.entry()?;
    *offset = reader.offset;
    let registry = BlockRegistry::vanilla();
    let block = match states {
        Saved::States(states) => registry.saved_block(name, &states, version),
        Saved::Data(data) => registry.saved_block_with_data(name, data, version),
    };
    let (state, is_unshaped) = block.map_err(|error| error.to_string())?;
    unshaped.add(is_unshaped);
    Ok(state)
}

type States<'a> = Vec<(&'a str, SavedStateValue<'a>)>;

/// What tells the states of a block apart.
enum Saved<'a> {
    States(States<'a>),
    /// `val`: its data value, before 1.13.
    Data(i16),
}

struct Entry<'a> {
    name: &'a str,
    states: Saved<'a>,
    version: Option<i32>,
}

struct Reader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        let bytes = self
            .data
            .get(self.offset..self.offset + len)
            .ok_or("palette entry is truncated")?;
        self.offset += len;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }

    fn i32(&mut self) -> Result<i32, String> {
        let bytes = self.bytes(4)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// NBT string: u16 LE byte length, then UTF-8.
    fn string(&mut self) -> Result<&'a str, String> {
        let len = self.bytes(2)?;
        let len = u16::from_le_bytes([len[0], len[1]]);
        std::str::from_utf8(self.bytes(usize::from(len))?)
            .map_err(|_| "palette entry string is not UTF-8".to_owned())
    }

    /// The root compound: `name` and `states` (or `val`) required, `version` optional.
    fn entry(&mut self) -> Result<Entry<'a>, String> {
        let tag = self.u8()?;
        if tag != TAG_COMPOUND {
            return Err(format!("palette entry is NBT tag {tag}, not a compound"));
        }
        self.string()?; // Root name, empty in BDS saves.
        let (mut name, mut states, mut version) = (None, None, None);
        loop {
            let tag = self.u8()?;
            if tag == TAG_END {
                break;
            }
            let key = self.string()?;
            match (key, tag) {
                ("name", TAG_STRING) if name.is_none() => name = Some(self.string()?),
                ("states", TAG_COMPOUND) if states.is_none() => {
                    states = Some(Saved::States(self.states()?));
                }
                ("val", TAG_SHORT) if states.is_none() => {
                    let data = self.bytes(2)?;
                    states = Some(Saved::Data(i16::from_le_bytes([data[0], data[1]])));
                }
                ("version", TAG_INT) if version.is_none() => version = Some(self.i32()?),
                _ => {
                    return Err(format!(
                        "palette entry has an unexpected field `{key}` (NBT tag {tag})"
                    ));
                }
            }
        }
        match (name, states) {
            (Some(name), Some(states)) => Ok(Entry {
                name,
                states,
                version,
            }),
            _ => Err("palette entry lacks `name` or `states`".to_owned()),
        }
    }

    /// The `states` compound: block properties are bytes, ints or strings.
    fn states(&mut self) -> Result<States<'a>, String> {
        let mut states = Vec::new();
        loop {
            let tag = self.u8()?;
            if tag == TAG_END {
                return Ok(states);
            }
            let key = self.string()?;
            let value = match tag {
                TAG_BYTE => SavedStateValue::Byte(self.u8()?),
                TAG_INT => SavedStateValue::Int(self.i32()?),
                TAG_STRING => SavedStateValue::Str(self.string()?),
                _ => return Err(format!("block state `{key}` is NBT tag {tag}")),
            };
            states.push((key, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn string(out: &mut Vec<u8>, text: &str) {
        out.extend_from_slice(&(text.len() as u16).to_le_bytes());
        out.extend_from_slice(text.as_bytes());
    }

    /// `{name, states, version}` as BDS 1.26.51 writes it.
    fn entry(name: &str, states: &[(&str, SavedStateValue<'_>)]) -> Vec<u8> {
        let mut out = vec![TAG_COMPOUND];
        string(&mut out, "");
        out.push(TAG_STRING);
        string(&mut out, "name");
        string(&mut out, name);
        out.push(TAG_COMPOUND);
        string(&mut out, "states");
        for (key, value) in states {
            match value {
                SavedStateValue::Byte(byte) => {
                    out.push(TAG_BYTE);
                    string(&mut out, key);
                    out.push(*byte);
                }
                SavedStateValue::Int(int) => {
                    out.push(TAG_INT);
                    string(&mut out, key);
                    out.extend_from_slice(&int.to_le_bytes());
                }
                SavedStateValue::Str(text) => {
                    out.push(TAG_STRING);
                    string(&mut out, key);
                    string(&mut out, text);
                }
            }
        }
        out.push(TAG_END);
        out.push(TAG_INT);
        string(&mut out, "version");
        out.extend_from_slice(&18_168_865i32.to_le_bytes());
        out.push(TAG_END);
        out
    }

    fn read(bytes: &[u8]) -> Result<(u32, usize), String> {
        let mut offset = 0;
        read_palette_entry(bytes, &mut offset, &mut Unshaped::default())
            .map(|state| (state, offset))
    }

    fn state(name: &str, property: &str, value: unastar_data::blocks::StateValue) -> u32 {
        let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
        (block.min_state_id..=block.max_state_id)
            .find(|&id| block.state_value(id, property) == Some(value))
            .unwrap()
    }

    #[test]
    fn entries_resolve_by_name_and_typed_states() {
        use unastar_data::blocks::StateValue;
        let log = entry(
            "minecraft:oak_log",
            &[("pillar_axis", SavedStateValue::Str("x"))],
        );
        assert_eq!(
            read(&log),
            Ok((
                state("minecraft:oak_log", "pillar_axis", StateValue::Str("x")),
                log.len()
            ))
        );
        let bedrock = entry(
            "minecraft:bedrock",
            &[("infiniburn_bit", SavedStateValue::Byte(1))],
        );
        assert_eq!(
            read(&bedrock).unwrap().0,
            state("minecraft:bedrock", "infiniburn_bit", StateValue::Byte(1))
        );
        let water = entry(
            "minecraft:water",
            &[("liquid_depth", SavedStateValue::Int(0))],
        );
        assert_eq!(read(&water).unwrap().0, *crate::world::chunk::blocks::WATER);
        let air = entry("minecraft:air", &[]);
        assert_eq!(read(&air).unwrap().0, *crate::world::chunk::blocks::AIR);
    }

    /// A block whose pack is gone is written back byte for byte.
    #[test]
    fn blocks_nobody_defines_are_kept() {
        let states = [
            ("gone:a", SavedStateValue::Str("x")),
            ("gone:b", SavedStateValue::Byte(1)),
            ("gone:c", SavedStateValue::Int(-5)),
        ];
        let saved = entry("gone:thing", &states);
        let (state, length) = read(&saved).unwrap();
        assert_eq!(length, saved.len());
        let mut written = Vec::new();
        write_palette_entry(&mut written, state);
        assert_eq!(written, saved);
        assert_eq!(read(&saved).unwrap().0, state);
        assert_eq!(BlockRegistry::vanilla().defined(state), None);
        let twice = [states[1], states[1]];
        assert!(read(&entry("gone:thing", &twice)).is_err());
    }

    /// What names no state of today is `minecraft:unknown` here and stays what it was in
    /// the world, also where only a state is unknown.
    #[test]
    fn unknown_or_mistyped_entries_are_kept() {
        let kept = |saved: &[u8]| {
            let (state, length) = read(saved).unwrap();
            assert_eq!(length, saved.len());
            let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
            assert_eq!(entry.string_id, "minecraft:unknown");
            assert_ne!(state, entry_of_unknown());
            assert_eq!(BlockRegistry::vanilla().defined(state), None);
            let mut written = Vec::new();
            write_palette_entry(&mut written, state);
            assert_eq!(written, saved);
        };
        kept(&entry("minecraft:not_a_block", &[]));
        // Of a newer game, whose version is not ours.
        let mut newer = entry("minecraft:not_a_block", &[("a", SavedStateValue::Byte(7))]);
        let at = newer.len() - 5;
        newer[at..at + 4].copy_from_slice(&(BLOCK_STATE_VERSION + 77).to_le_bytes());
        kept(&newer);
        let bad_value = entry(
            "minecraft:oak_log",
            &[("pillar_axis", SavedStateValue::Str("w"))],
        );
        kept(&bad_value);
        // The same value with the wrong NBT type.
        let int_bit = entry(
            "minecraft:bedrock",
            &[("infiniburn_bit", SavedStateValue::Int(0))],
        );
        kept(&int_bit);
        kept(&entry("minecraft:bedrock", &[]));
        kept(&entry(
            "minecraft:dirt",
            &[("foo", SavedStateValue::Byte(1))],
        ));
        let repeated = entry(
            "minecraft:bedrock",
            &[
                ("infiniburn_bit", SavedStateValue::Byte(0)),
                ("infiniburn_bit", SavedStateValue::Byte(0)),
            ],
        );
        assert!(read(&repeated).unwrap_err().contains("twice"));
    }

    fn entry_of_unknown() -> u32 {
        let unknown = BlockRegistry::vanilla().get_by_name("minecraft:unknown");
        unknown.unwrap().default_state_id
    }

    /// Entries of older games, with states and with a data value.
    #[test]
    fn old_entries_are_the_blocks_of_today() {
        use unastar_data::blocks::StateValue;
        let of = |name: &str| {
            let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
            block.default_state_id
        };
        let with_version = |mut entry: Vec<u8>, version: i32| {
            let at = entry.len() - 5;
            entry[at..at + 4].copy_from_slice(&version.to_le_bytes());
            entry
        };
        let wool = entry("minecraft:wool", &[("color", SavedStateValue::Str("red"))]);
        let wool = with_version(wool, 17_563_649);
        assert_eq!(read(&wool).unwrap().0, of("minecraft:red_wool"));

        let with_data = |name: &str, data: i16| {
            let mut old = vec![TAG_COMPOUND, 0, 0, TAG_STRING];
            string(&mut old, "name");
            string(&mut old, name);
            old.push(TAG_SHORT);
            string(&mut old, "val");
            old.extend_from_slice(&data.to_le_bytes());
            old.push(TAG_END);
            old
        };
        let log = with_data("minecraft:log", 5);
        assert_eq!(
            read(&log),
            Ok((
                state("minecraft:spruce_log", "pillar_axis", StateValue::Str("x")),
                log.len()
            ))
        );
        // A value it never had is 0, as on BDS.
        let odd = read(&with_data("minecraft:log", 99)).unwrap().0;
        assert_eq!(odd, of("minecraft:oak_log"));
        // One of an old add-on is kept as it is.
        for name in ["minecraft:never_was", "gone:lamp"] {
            let gone = with_data(name, 3);
            let (state, len) = read(&gone).unwrap();
            assert_eq!(len, gone.len());
            assert_ne!(read(&with_data(name, 4)).unwrap().0, state);
            let mut written = Vec::new();
            write_palette_entry(&mut written, state);
            assert_eq!(written, gone);
        }

        // A fence did not say where it has arms, one of today does.
        let mut unshaped = Unshaped::default();
        let fence = entry(
            "minecraft:fence",
            &[("wood_type", SavedStateValue::Str("oak"))],
        );
        let fence = with_version(fence, 17_563_649);
        read_palette_entry(&fence, &mut 0, &mut unshaped).unwrap();
        assert!(unshaped.arms && !unshaped.walls);
        let mut today = Vec::new();
        write_palette_entry(&mut today, of("minecraft:oak_fence"));
        let mut unshaped = Unshaped::default();
        read_palette_entry(&today, &mut 0, &mut unshaped).unwrap();
        assert!(!unshaped.any());
    }

    #[test]
    fn entries_of_another_shape_are_errors() {
        let log = entry(
            "minecraft:oak_log",
            &[("pillar_axis", SavedStateValue::Str("x"))],
        );
        for cut in 0..log.len() {
            assert_eq!(
                read(&log[..cut]),
                Err("palette entry is truncated".to_owned()),
                "{cut}"
            );
        }
        assert_eq!(
            read(&[TAG_STRING, 0, 0, 0, 0]),
            Err("palette entry is NBT tag 8, not a compound".to_owned())
        );
        let mut no_states = vec![TAG_COMPOUND, 0, 0, TAG_STRING];
        string(&mut no_states, "name");
        string(&mut no_states, "minecraft:stone");
        no_states.push(TAG_END);
        assert_eq!(
            read(&no_states),
            Err("palette entry lacks `name` or `states`".to_owned())
        );
        let mut float_state = vec![TAG_COMPOUND, 0, 0, TAG_COMPOUND];
        string(&mut float_state, "states");
        float_state.push(5);
        string(&mut float_state, "height");
        float_state.extend_from_slice(&1f32.to_le_bytes());
        assert_eq!(
            read(&float_state),
            Err("block state `height` is NBT tag 5".to_owned())
        );
    }
}
