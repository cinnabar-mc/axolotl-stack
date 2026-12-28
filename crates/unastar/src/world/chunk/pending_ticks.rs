//! The ticks that blocks of a chunk wait for, in the two records BDS keeps them in:
//! 0x33 and 0x3a behind the chunk's key.
//!
//! The public description of the level format names the records and says that each is
//! one little-endian NBT compound. The rest is read from worlds BDS 1.26.51 saved
//! (`storage/testdata/bds-1.26.51-pending-ticks.json`; 375 records of 70 worlds):
//!
//! - `currentTick` (int) is a clock of the chunk's own, 0 while it never ticked, and
//!   `tickList` a list of `blockState` (as in a palette), `time` (long), `x`, `y`, `z`
//!   (int). A wait ends when the clock reaches `time`, so what counts is the
//!   difference; one that is overdue has a `time` before the clock.
//! - The list is a heap: no entry is due before the one at half its index. One sorted by
//!   time is one too.
//! - A block may be there more than once, and with a state it no longer has.
//! - 0x33 had liquids, gravel, portals, magma and bubble columns; 0x3a fire, soul sand
//!   and magma beside water, and kelp, weeping and twisting vines with waits of up to
//!   45,674 ticks.

use std::collections::HashMap;

use glam::IVec3;
use zuri_nbt::NBTTag;

use super::persistent::{read_palette_entry, write_palette_entry};
use crate::item::nbt::DiskNbt;
use crate::registry::block::Unshaped;

/// The most waits read from or written to one record (a safety limit; the longest of
/// BDS had 11,597).
pub const MAX_TICKS: usize = 1 << 14;

/// One wait of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingTick {
    pub pos: IVec3,
    /// The canonical state of the block that waits.
    pub state: u32,
    /// The ticks it still does; none or fewer when it is overdue.
    pub ticks: i64,
}

/// What the blocks of a chunk wait for, while it is on its way to storage or from it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingTicks {
    /// Record 0x33.
    pub queued: Vec<PendingTick>,
    /// Record 0x3a.
    pub random: Vec<PendingTick>,
}

impl PendingTicks {
    pub fn is_empty(&self) -> bool {
        self.queued.is_empty() && self.random.is_empty()
    }
}

fn put_name(out: &mut Vec<u8>, tag: u8, name: &str) {
    out.push(tag);
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
}

const END: u8 = 0;
const INT: u8 = 3;
const LONG: u8 = 4;
const LIST: u8 = 9;
const COMPOUND: u8 = 10;
/// The root's tag and its empty name.
const ROOT: usize = 3;

/// The record of `ticks`, `None` when nothing waits. They are to be sorted by time.
pub fn encode(ticks: &[PendingTick]) -> Option<Vec<u8>> {
    if ticks.is_empty() {
        return None;
    }
    let ticks = &ticks[..ticks.len().min(MAX_TICKS)];
    let mut out = Vec::with_capacity(ticks.len() * 128);
    put_name(&mut out, COMPOUND, "");
    put_name(&mut out, INT, "currentTick");
    out.extend_from_slice(&0i32.to_le_bytes());
    put_name(&mut out, LIST, "tickList");
    out.push(COMPOUND);
    out.extend_from_slice(&(ticks.len() as i32).to_le_bytes());
    let mut state = Vec::new();
    for tick in ticks {
        put_name(&mut out, COMPOUND, "blockState");
        state.clear();
        write_palette_entry(&mut state, tick.state);
        out.extend_from_slice(&state[ROOT..]);
        put_name(&mut out, LONG, "time");
        out.extend_from_slice(&tick.ticks.to_le_bytes());
        for (name, at) in [("x", tick.pos.x), ("y", tick.pos.y), ("z", tick.pos.z)] {
            put_name(&mut out, INT, name);
            out.extend_from_slice(&at.to_le_bytes());
        }
        out.push(END);
    }
    out.push(END);
    Some(out)
}

/// The waits in the record `bytes` of the chunk at `x`, `z`, the soonest first. What is
/// no wait of a block of this chunk that the registry knows is left out: nothing but a
/// tick is lost with it.
pub fn decode(bytes: &[u8], (x, z): (i32, i32)) -> Result<Vec<PendingTick>, String> {
    let mut input = bytes;
    let root = NBTTag::read(&mut input, DiskNbt).map_err(|error| error.to_string())?;
    let NBTTag::Compound(root) = root else {
        return Err("no compound".into());
    };
    let now = match root.0.get("currentTick") {
        Some(NBTTag::Int(now)) => i64::from(now.0),
        _ => return Err("no currentTick".into()),
    };
    let Some(NBTTag::List(list)) = root.0.get("tickList") else {
        return Err("no tickList".into());
    };
    let mut known: HashMap<Vec<u8>, Option<u32>> = HashMap::new();
    let mut ticks: Vec<PendingTick> = list
        .0
        .iter()
        .take(MAX_TICKS)
        .filter_map(|entry| {
            let NBTTag::Compound(entry) = entry else {
                return None;
            };
            let int = |name: &str| match entry.0.get(name) {
                Some(NBTTag::Int(value)) => Some(value.0),
                _ => None,
            };
            let pos = IVec3::new(int("x")?, int("y")?, int("z")?);
            let Some(NBTTag::Long(time)) = entry.0.get("time") else {
                return None;
            };
            if (pos.x >> 4, pos.z >> 4) != (x, z) {
                return None;
            }
            let mut state = Vec::new();
            let block = entry.0.get("blockState")?;
            block.write(&mut state, DiskNbt).ok()?;
            // The chunk's own palette says how its blocks meet; this only names one.
            let read = || read_palette_entry(&state, &mut 0, &mut Unshaped::default()).ok();
            let state = match known.get(&state) {
                Some(state) => *state,
                None => {
                    let read = read();
                    known.insert(state.clone(), read);
                    read
                }
            }?;
            Some(PendingTick {
                pos,
                state,
                ticks: time.0.saturating_sub(now),
            })
        })
        .collect();
    ticks.sort_by_key(|tick| tick.ticks);
    Ok(ticks)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::registry::BlockRegistry;
    use crate::server::game::capture_replay::then;

    fn recorded() -> Vec<Value> {
        let text = include_str!("../../storage/testdata/bds-1.26.51-pending-ticks.json");
        let recorded: Value = serde_json::from_str(text).unwrap();
        recorded["records"].as_array().unwrap().clone()
    }

    fn bytes(record: &Value) -> Vec<u8> {
        let hex = record["hex"].as_str().unwrap().as_bytes();
        hex.chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    fn chunk(record: &Value) -> (i32, i32) {
        let at = |axis: usize| record["chunk"][axis].as_i64().unwrap() as i32;
        (at(0), at(1))
    }

    /// Every record that BDS saved is read whole, and written as ours it says the same
    /// again; one whose chunk never ticked and whose waits are in order byte for byte.
    #[test]
    fn records_of_bds_are_read_and_written() {
        let mut alike = 0;
        for record in recorded() {
            let bds = bytes(&record);
            let name = record["world"].as_str().unwrap();
            let ticks = decode(&bds, chunk(&record)).unwrap();
            let expected = record["waits"].as_array().unwrap();
            let ours: Vec<Value> = ticks
                .iter()
                .map(|tick| {
                    let block = BlockRegistry::vanilla().get_by_runtime_id(tick.state);
                    let IVec3 { x, y, z } = tick.pos;
                    serde_json::json!([block.unwrap().string_id, tick.ticks, x, y, z])
                })
                .collect();
            assert_eq!(&ours, expected, "{name}");
            let written = encode(&ticks).unwrap();
            assert_eq!(decode(&written, chunk(&record)).unwrap(), ticks, "{name}");
            // The recording is of 1.26.51: fire has more states since.
            let same = ticks.iter().all(|tick| {
                let block = BlockRegistry::vanilla()
                    .get_by_runtime_id(tick.state)
                    .unwrap();
                let mut properties = block.data.properties.iter();
                !properties.any(|property| then::shows_more(&block.string_id, property.name))
            });
            if record["sorted"].as_bool().unwrap() && same {
                assert_eq!(written, bds, "{name}");
                alike += 1;
            }
        }
        assert!(alike > 0);
    }

    /// Nothing waits: no record. What belongs to another chunk or is no wait is left
    /// out, and what is no record is an error.
    #[test]
    fn odd_records_do_no_harm() {
        assert_eq!(encode(&[]), None);
        let record = &recorded()[0];
        let (x, z) = chunk(record);
        assert_eq!(decode(&bytes(record), (x + 1, z)), Ok(Vec::new()));
        let whole = bytes(record);
        for end in [0, 1, 20, whole.len() - 1] {
            assert!(decode(&whole[..end], (x, z)).is_err(), "{end}");
        }
        assert!(decode(&[10, 0, 0, 0], (x, z)).is_err());
    }
}
