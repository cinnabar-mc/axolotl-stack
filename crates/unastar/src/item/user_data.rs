//! The `user_data_buffer` of network item descriptors.
//!
//! Every non-air item instance carries this buffer (little-endian, as BDS and
//! gophertunnel write it):
//!
//! ```text
//! i16 NBT marker   0 = no NBT; -1 = u8 version (1) + one NBT compound follows
//! i32 count        can-place-on block names (u16-prefixed strings)
//! i32 count        can-destroy block names
//! i64              blocking tick, only for minecraft:shield
//! ```
//!
//! The 26.5x client cannot read an item whose buffer is empty: a creative
//! inventory of such items made it drop the connection right after spawning
//! with `BadPacket` (`InitialConnection-90`). Air keeps an empty buffer.
//!
//! [`ItemStack::nbt`](super::ItemStack::nbt) keeps a buffer received from the
//! client verbatim; `None` stands for the default (empty) user data.

use bytes::Bytes;

/// The only item with a blocking tick (gophertunnel `shieldID`).
const SHIELD: &str = "minecraft:shield";

/// No NBT, no can-place-on or can-destroy lists.
const DEFAULT: [u8; 10] = [0; 10];
/// [`DEFAULT`] plus a zero blocking tick.
const DEFAULT_SHIELD: [u8; 18] = [0; 18];

fn default_for(item_id: &str) -> &'static [u8] {
    if item_id == SHIELD {
        &DEFAULT_SHIELD
    } else {
        &DEFAULT
    }
}

pub(super) fn is_default(item_id: &str, buffer: &[u8]) -> bool {
    buffer.is_empty() || buffer == default_for(item_id)
}

/// The buffer to send for a non-air `item_id` whose stored user data is
/// `stored` (`None`: the default).
pub fn network_user_data(item_id: &str, stored: Option<&[u8]>) -> Bytes {
    match stored {
        Some(buffer) => Bytes::copy_from_slice(buffer),
        None => Bytes::from_static(default_for(item_id)),
    }
}

/// Whether a buffer received for `item_id` says the same as the `stored` one,
/// compared in place: a client can send far more than it owns.
pub fn is_stored(item_id: &str, stored: Option<&Bytes>, received: &[u8]) -> bool {
    match stored {
        Some(stored) => stored == received,
        None => is_default(item_id, received),
    }
}

/// What to store for a buffer received for `item_id`: `None` when it is the
/// default (or omitted), so it compares equal to server-created stacks.
pub fn stored_user_data(item_id: &str, buffer: &[u8]) -> Option<Bytes> {
    (!is_default(item_id, buffer)).then(|| Bytes::copy_from_slice(buffer))
}

/// The most bytes of user data an item may have that is shown to other players
/// or copied (ours). A book with 50 full pages of Latin text has about 40 KB.
pub const MAX_SHOWN_BYTES: usize = 64 * 1024;
/// How deep an item's NBT may nest (ours). Each item inside another adds about
/// three levels, and bundles go some 16 items deep.
pub(crate) const MAX_DEPTH: usize = 64;
/// How many tags it may have (ours). Read, a tag takes over a hundred bytes
/// and an entry of a list of bytes is one. A shulker box of full written books
/// has about 5,000.
const MAX_TAGS: usize = 65_536;

/// Whether a user-data `buffer` has at most `max_bytes` bytes and NBT that is
/// whole, nests at most [`MAX_DEPTH`] deep and has at most [`MAX_TAGS`] tags.
/// Walks the bytes without recursion and without keeping them, so it can judge
/// data before a reader that does both sees it.
pub fn fits(buffer: &[u8], max_bytes: usize) -> bool {
    buffer.len() <= max_bytes
        && match buffer {
            [0xff, 0xff, 1, nbt @ ..] => within_limits(nbt).is_some(),
            _ => true,
        }
}

/// A compound or list whose entries are still to come.
enum Open {
    Compound,
    List { kind: u8, left: usize },
}

fn take(input: &mut &[u8], len: usize) -> Option<()> {
    *input = input.get(len..)?;
    Some(())
}

fn byte(input: &mut &[u8]) -> Option<u8> {
    let (first, rest) = input.split_first()?;
    *input = rest;
    Some(*first)
}

/// Step over a string: a `u16` length and its bytes.
fn string(input: &mut &[u8]) -> Option<()> {
    let len = u16::from_le_bytes([byte(input)?, byte(input)?]);
    take(input, usize::from(len))
}

fn length(input: &mut &[u8]) -> Option<usize> {
    let bytes = [byte(input)?, byte(input)?, byte(input)?, byte(input)?];
    usize::try_from(i32::from_le_bytes(bytes)).ok()
}

/// Step over the payload of a tag of type `kind`, or open it when it holds
/// other tags.
fn payload(input: &mut &[u8], kind: u8) -> Option<Option<Open>> {
    match kind {
        1 => take(input, 1)?,
        2 => take(input, 2)?,
        3 | 5 => take(input, 4)?,
        4 | 6 => take(input, 8)?,
        7 | 11 | 12 => {
            let size = match kind {
                7 => 1,
                11 => 4,
                _ => 8,
            };
            let len = length(input)?.checked_mul(size)?;
            take(input, len)?;
        }
        8 => string(input)?,
        9 => {
            let kind = byte(input)?;
            let left = length(input)?;
            return Some(Some(Open::List { kind, left }));
        }
        10 => return Some(Some(Open::Compound)),
        _ => return None,
    }
    Some(None)
}

/// Step over the payload of one tag of type `kind` with all that is in it.
/// `tags` counts every tag passed; past [`MAX_TAGS`] or [`MAX_DEPTH`] it is
/// `None`, as for data that is cut short.
fn step_over(input: &mut &[u8], kind: u8, tags: &mut usize) -> Option<()> {
    let mut open = Vec::new();
    open.extend(payload(input, kind)?);
    while let Some(top) = open.last_mut() {
        let kind = match top {
            Open::Compound => match byte(input)? {
                0 => {
                    open.pop();
                    continue;
                }
                kind => {
                    string(input)?;
                    kind
                }
            },
            Open::List { left: 0, .. } => {
                open.pop();
                continue;
            }
            Open::List { kind, left } => {
                *left -= 1;
                *kind
            }
        };
        *tags += 1;
        if *tags > MAX_TAGS {
            return None;
        }
        if let Some(inner) = payload(input, kind)? {
            if open.len() == MAX_DEPTH {
                return None;
            }
            open.push(inner);
        }
    }
    Some(())
}

fn within_limits(mut nbt: &[u8]) -> Option<()> {
    let input = &mut nbt;
    let root = byte(input)?;
    string(input)?;
    step_over(input, root, &mut 1)
}

/// User data whose NBT is that of `buffer` without its top-level entry `hidden`
/// and with the `Int` entry `name` set to `value`, or gone without one. Copies
/// the other entries as they are, without decoding them. `None` when `buffer`'s
/// NBT is not whole or is no compound.
pub(super) fn with_int(
    buffer: &[u8],
    hidden: &str,
    name: &str,
    value: Option<i32>,
) -> Option<Bytes> {
    let (entries, tail) = match buffer {
        [0xff, 0xff, 1, 10, nbt @ ..] => {
            let mut rest = nbt;
            string(&mut rest)?;
            let mut entries = Vec::new();
            loop {
                let entry = rest;
                let kind = byte(&mut rest)?;
                if kind == 0 {
                    break;
                }
                let key = rest;
                string(&mut rest)?;
                let key = &key[2..key.len() - rest.len()];
                step_over(&mut rest, kind, &mut 1)?;
                if key != name.as_bytes() && key != hidden.as_bytes() {
                    entries.extend_from_slice(&entry[..entry.len() - rest.len()]);
                }
            }
            (entries, rest)
        }
        [0, 0, tail @ ..] => (Vec::new(), tail),
        [] => (Vec::new(), &DEFAULT[2..]),
        _ => return None,
    };
    let len = u16::try_from(name.len()).ok()?;
    let mut out = Vec::with_capacity(entries.len() + tail.len() + name.len() + 16);
    out.extend_from_slice(&[0xff, 0xff, 1, 10, 0, 0]);
    if let Some(value) = value {
        out.push(3);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&entries);
    out.push(0);
    out.extend_from_slice(tail);
    Some(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// User data whose NBT is a compound around `depth` lists in each other.
    fn nested(depth: usize) -> Vec<u8> {
        let mut data = vec![0xff, 0xff, 1, 10, 0, 0, 9, 1, 0, b'l'];
        for _ in 1..depth {
            data.extend([9, 1, 0, 0, 0]);
        }
        data.extend([0, 0, 0, 0, 0]);
        data.push(0);
        data.extend([0; 8]);
        data
    }

    #[test]
    fn user_data_over_the_size_or_depth_limit_does_not_fit() {
        let fits = |data: &[u8]| super::fits(data, MAX_SHOWN_BYTES);
        assert!(fits(&DEFAULT));
        assert!(fits(&nested(MAX_DEPTH - 1)));
        assert!(!fits(&nested(MAX_DEPTH)));
        // Deep enough to end a recursive reader's stack.
        assert!(!super::fits(&nested(1_000_000), usize::MAX));
        let mut long = nested(1);
        assert!(fits(&long));
        long.resize(MAX_SHOWN_BYTES + 1, 0);
        assert!(!fits(&long));
        // Flat, but millions of tags to keep.
        let flat = |entries: usize| {
            let mut data = vec![0xff, 0xff, 1, 10, 0, 0, 9, 1, 0, b'l', 1];
            data.extend((entries as i32).to_le_bytes());
            data.extend(vec![0; entries + 9]);
            data
        };
        assert!(super::fits(&flat(MAX_TAGS - 2), usize::MAX));
        assert!(!super::fits(&flat(MAX_TAGS - 1), usize::MAX));
        // Cut short, and a list that claims more entries than there are.
        assert!(!fits(&nested(2)[..14]));
        let liar = [0xff, 0xff, 1, 9, 0, 0, 1, 0xff, 0xff, 0xff, 0x7f, 0];
        assert!(!fits(&liar));
    }

    /// BDS 1.26.51 `CreativeContent` (tools/client-diff capture): plain items
    /// carry ten zero bytes, the shield (network ID 358) eighteen.
    #[test]
    fn default_user_data_matches_bds() {
        assert_eq!(network_user_data("minecraft:oak_planks", None)[..], [0; 10]);
        assert_eq!(network_user_data(SHIELD, None)[..], [0; 18]);
    }

    /// The other entries and what follows the NBT stay byte for byte.
    #[test]
    fn an_entry_is_hidden_and_an_int_set_without_decoding() {
        let entry = |kind: u8, name: &str, value: &[u8]| {
            let mut out = vec![kind, name.len() as u8, 0];
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(value);
            out
        };
        let whole = |entries: &[Vec<u8>]| {
            let mut out = vec![0xff, 0xff, 1, 10, 0, 0];
            out.extend(entries.concat());
            out.push(0);
            out.extend([7; 8]);
            out
        };
        // A list of two empty compounds, one of them with a list inside.
        let mut held = vec![10, 2, 0, 0, 0, 0];
        held.extend(entry(9, "l", &[1, 1, 0, 0, 0, 9]));
        held.push(0);
        let (list, name) = (entry(9, "held", &held), entry(8, "name", &[1, 0, b'x']));
        let stored = whole(&[list, name.clone(), entry(3, "id", &[5, 0, 0, 0])]);
        let shown = with_int(&stored, "held", "id", Some(9)).unwrap();
        assert_eq!(
            shown[..],
            whole(&[entry(3, "id", &[9, 0, 0, 0]), name.clone()])
        );
        assert_eq!(
            with_int(&stored, "held", "id", None).unwrap()[..],
            whole(&[name])
        );
        let fresh = with_int(&[0; 10], "held", "id", Some(1)).unwrap();
        assert_eq!(fresh[fresh.len() - 8..], [0; 8]);
        assert!(super::fits(&fresh, 64));
        for cut in 3..stored.len() - 9 {
            assert!(
                with_int(&stored[..cut], "held", "id", Some(9)).is_none(),
                "{cut}"
            );
        }
    }

    #[test]
    fn received_user_data_round_trips() {
        let enchanted = b"\xff\xff\x01\x0a\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        let stored = stored_user_data("minecraft:book", enchanted);
        assert_eq!(stored.as_deref(), Some(&enchanted[..]));
        assert_eq!(
            network_user_data("minecraft:book", stored.as_deref())[..],
            enchanted[..]
        );
        for item in ["minecraft:stone", SHIELD] {
            let default = network_user_data(item, None);
            assert_eq!(stored_user_data(item, &default), None);
            assert_eq!(stored_user_data(item, &[]), None);
        }
        // A shield's longer default is real data for any other item.
        assert!(stored_user_data("minecraft:stone", &[0; 18]).is_some());
    }
}
