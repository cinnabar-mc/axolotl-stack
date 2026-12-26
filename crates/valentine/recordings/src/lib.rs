//! Reads packets recorded from BDS 1.26.51 (protocol 2193) with the codec of 1.26.70
//! (protocol 2259).
//!
//! The recordings under `crates/*/captures` and `testdata` are evidence and stay as they
//! were taken; Valentine only speaks the current version. [`upgrade`] gives the bytes the
//! same packet has in protocol 2259: fields that version added hold their zero value
//! ("absent", `false`, main hand), moved fields are moved. Nothing else changes, so what a
//! test reads from the result is what BDS sent.
//!
//! This is for tests and build scripts. It is no protocol support for older clients.
//!
//! # Layout notation
//!
//! | Token | Field |
//! |---|---|
//! | `1` `2` `4` `8` `16` | that many bytes |
//! | `v` | varint of any kind |
//! | `s` / `S` | bytes behind a varint / little-endian `u32` length |
//! | `n` | network NBT value with its root |
//! | `o(X)` | `X` behind a presence byte |
//! | `a(X)` / `A(X)` | a varint / little-endian `u32` count of `X` |
//! | `u(0: X \| 1: Y)` / `U(…)` | arms behind a varint / one-byte control; `16>17:` renumbers it |
//! | `z` | zigzag varint that became a little-endian `i16` |
//! | `=18>19` | one byte with the value 18 that became 19 |
//! | `+00` | bytes 2259 added |
//! | `-s` and `^` | a string that moved from `-s` to `^`, or fell away without a `^` |

mod layouts;

use std::borrow::Cow;

/// Why a recorded packet has no 2259 form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpgradeError {
    /// The packet changed, but no layout is written for it.
    Unsupported(&'static str),
    /// The bytes are not the packet's 2193 layout.
    Malformed { packet: u32, at: usize },
}

impl std::fmt::Display for UpgradeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(name) => {
                write!(f, "{name} changed in protocol 2259 and has no rewrite")
            }
            Self::Malformed { packet, at } => {
                write!(f, "packet {packet} is not in its 2193 layout at byte {at}")
            }
        }
    }
}

impl std::error::Error for UpgradeError {}

/// The protocol 2259 bytes of a packet recorded in protocol 2193: packet header and
/// payload, without the length a batch puts before them.
pub fn upgrade(packet: &[u8]) -> Result<Cow<'_, [u8]>, UpgradeError> {
    let mut walk = Walk {
        input: packet,
        at: 0,
        output: Vec::new(),
        moved_to: None,
    };
    let malformed = |id, at| UpgradeError::Malformed { packet: id, at };
    let header = walk.varint().ok_or(malformed(0, 0))?;
    // The low ten bits are the ID, the rest names the split-screen players.
    let id = (header & 0x3ff) as u32;
    if let Some((_, name)) = layouts::UNSUPPORTED.iter().find(|(other, _)| *other == id) {
        return Err(UpgradeError::Unsupported(name));
    }
    let Some((_, layout)) = layouts::REWRITTEN.iter().find(|(other, _)| *other == id) else {
        return Ok(Cow::Borrowed(packet));
    };
    let done = walk.fields(&parse(layout));
    if done.is_none() || walk.at != packet.len() {
        return Err(malformed(id, walk.at));
    }
    Ok(Cow::Owned(walk.output))
}

/// [`upgrade`] for packets that still have the length a batch puts before each of them.
pub fn upgrade_framed(mut entries: &[u8]) -> Result<Vec<u8>, UpgradeError> {
    let mut out = Vec::with_capacity(entries.len());
    while !entries.is_empty() {
        let mut walk = Walk {
            input: entries,
            at: 0,
            output: Vec::new(),
            moved_to: None,
        };
        let length = walk
            .varint()
            .and_then(|length| usize::try_from(length).ok());
        let rest = &entries[walk.at..];
        let (packet, tail) = length
            .and_then(|length| rest.split_at_checked(length))
            .ok_or(UpgradeError::Malformed { packet: 0, at: 0 })?;
        let packet = upgrade(packet)?;
        write_varint(&mut out, packet.len() as u64);
        out.extend_from_slice(&packet);
        entries = tail;
    }
    Ok(out)
}

enum Field {
    Bytes(usize),
    Varint,
    Sized { wide: bool },
    Nbt,
    Optional(Vec<Field>),
    Array { wide: bool, item: Vec<Field> },
    Union { byte: bool, arms: Vec<Arm> },
    Narrowed,
    Renumbered { from: u8, to: u8 },
    Added(u8),
    MovedFrom,
    MovedTo,
}

struct Arm {
    from: u64,
    to: u64,
    fields: Vec<Field>,
}

fn parse(layout: &str) -> Vec<Field> {
    let mut rest = layout;
    let fields = parse_fields(&mut rest);
    assert!(rest.is_empty(), "layout ends at {rest:?}");
    fields
}

/// Fields up to the end, a `|` or a `)`, neither of which it takes.
fn parse_fields(rest: &mut &str) -> Vec<Field> {
    let mut fields = Vec::new();
    loop {
        *rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with(['|', ')']) {
            return fields;
        }
        let end = rest.find([' ', '(', ')', '|']).unwrap_or(rest.len());
        let (token, tail) = rest.split_at(end);
        *rest = tail;
        fields.push(match token {
            "v" => Field::Varint,
            "s" | "S" => Field::Sized { wide: token == "S" },
            "n" => Field::Nbt,
            "z" => Field::Narrowed,
            "-s" => Field::MovedFrom,
            "^" => Field::MovedTo,
            "o" => Field::Optional(in_parentheses(rest, parse_fields)),
            "a" | "A" => Field::Array {
                wide: token == "A",
                item: in_parentheses(rest, parse_fields),
            },
            "u" | "U" => Field::Union {
                byte: token == "U",
                arms: in_parentheses(rest, parse_arms),
            },
            _ => {
                if let Some(value) = token.strip_prefix('+') {
                    Field::Added(u8::from_str_radix(value, 16).expect("added byte"))
                } else if let Some(change) = token.strip_prefix('=') {
                    let (from, to) = change.split_once('>').expect("changed byte");
                    Field::Renumbered {
                        from: from.parse().expect("old value"),
                        to: to.parse().expect("new value"),
                    }
                } else {
                    Field::Bytes(token.parse().expect("byte count"))
                }
            }
        });
    }
}

fn in_parentheses<T>(rest: &mut &str, inner: impl Fn(&mut &str) -> T) -> T {
    *rest = rest.strip_prefix('(').expect("(");
    let value = inner(rest);
    *rest = rest.strip_prefix(')').expect(")");
    value
}

fn parse_arms(rest: &mut &str) -> Vec<Arm> {
    let mut arms = Vec::new();
    loop {
        let (tag, tail) = rest.split_once(':').expect("arm");
        *rest = tail;
        let (from, to) = tag.trim().split_once('>').unwrap_or((tag, tag));
        arms.push(Arm {
            from: from.trim().parse().expect("control value"),
            to: to.trim().parse().expect("control value"),
            fields: parse_fields(rest),
        });
        match rest.strip_prefix('|') {
            Some(tail) => *rest = tail,
            None => return arms,
        }
    }
}

struct Walk<'a> {
    input: &'a [u8],
    at: usize,
    output: Vec<u8>,
    /// Where in the output the next `-s` goes.
    moved_to: Option<usize>,
}

impl Walk<'_> {
    fn take(&mut self, count: usize) -> Option<&[u8]> {
        let start = self.at;
        let bytes = self.input.get(start..start.checked_add(count)?)?;
        self.at = start + count;
        self.output.extend_from_slice(bytes);
        Some(bytes)
    }

    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 0x7f).checked_shl(shift).unwrap_or(0);
            if byte < 0x80 {
                return Some(value);
            }
        }
        None
    }

    fn u32_le(&mut self) -> Option<u64> {
        let bytes = self.take(4)?;
        Some(u64::from(u32::from_le_bytes(bytes.try_into().ok()?)))
    }

    fn count(&mut self, wide: bool) -> Option<usize> {
        let count = if wide { self.u32_le() } else { self.varint() }?;
        usize::try_from(count).ok()
    }

    fn sized(&mut self, wide: bool) -> Option<()> {
        let length = self.count(wide)?;
        self.take(length).map(|_| ())
    }

    fn fields(&mut self, fields: &[Field]) -> Option<()> {
        fields.iter().try_for_each(|field| self.field(field))
    }

    fn field(&mut self, field: &Field) -> Option<()> {
        match field {
            Field::Bytes(count) => self.take(*count).map(|_| ()),
            Field::Varint => self.varint().map(|_| ()),
            Field::Sized { wide } => self.sized(*wide),
            Field::Nbt => {
                let tag = self.take(1)?[0];
                if tag == 0 {
                    return Some(());
                }
                self.sized(false)?;
                self.nbt_payload(tag, 0)
            }
            Field::Optional(inner) => match self.take(1)?[0] {
                0 => Some(()),
                1 => self.fields(inner),
                _ => None,
            },
            Field::Array { wide, item } => {
                for _ in 0..self.count(*wide)? {
                    self.fields(item)?;
                }
                Some(())
            }
            Field::Union { byte, arms } => {
                let start = self.output.len();
                let control = if *byte {
                    u64::from(self.take(1)?[0])
                } else {
                    self.varint()?
                };
                let arm = arms.iter().find(|arm| arm.from == control)?;
                if arm.to != arm.from {
                    self.output.truncate(start);
                    write_varint(&mut self.output, arm.to);
                }
                self.fields(&arm.fields)
            }
            Field::Narrowed => {
                let start = self.output.len();
                let raw = u32::try_from(self.varint()?).ok()?;
                self.output.truncate(start);
                let value = (raw >> 1) as i32 ^ -((raw & 1) as i32);
                let value = i16::try_from(value).ok()?;
                self.output.extend_from_slice(&value.to_le_bytes());
                Some(())
            }
            Field::Renumbered { from, to } => {
                let start = self.output.len();
                let value = self.take(1)?[0];
                self.output[start] = *to;
                (value == *from).then_some(())
            }
            Field::Added(value) => {
                self.output.push(*value);
                Some(())
            }
            Field::MovedTo => {
                self.moved_to = Some(self.output.len());
                Some(())
            }
            Field::MovedFrom => {
                let start = self.output.len();
                self.sized(false)?;
                let moved = self.output.split_off(start);
                if let Some(to) = self.moved_to.take() {
                    self.output.splice(to..to, moved);
                }
                Some(())
            }
        }
    }

    /// The payload of one NBT tag in the network encoding.
    fn nbt_payload(&mut self, tag: u8, depth: usize) -> Option<()> {
        if depth > 512 {
            return None;
        }
        match tag {
            1 => self.take(1).map(|_| ()),
            2 => self.take(2).map(|_| ()),
            3 | 4 => self.varint().map(|_| ()),
            5 => self.take(4).map(|_| ()),
            6 => self.take(8).map(|_| ()),
            7 => {
                let length = self.nbt_length()?;
                self.take(length).map(|_| ())
            }
            8 => self.sized(false),
            9 => {
                let item = self.take(1)?[0];
                for _ in 0..self.nbt_length()? {
                    self.nbt_payload(item, depth + 1)?;
                }
                Some(())
            }
            10 => loop {
                let child = self.take(1)?[0];
                if child == 0 {
                    return Some(());
                }
                self.sized(false)?;
                self.nbt_payload(child, depth + 1)?;
            },
            11 | 12 => {
                for _ in 0..self.nbt_length()? {
                    self.varint()?;
                }
                Some(())
            }
            _ => None,
        }
    }

    fn nbt_length(&mut self) -> Option<usize> {
        let raw = self.varint()?;
        // Zigzag: a negative length has the low bit.
        (raw & 1 == 0).then_some((raw >> 1) as usize)
    }
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_packets_are_the_recorded_bytes() {
        let packet = [0x2f, 0x02, 0xf7, 0x00]; // ContainerClose
        assert!(matches!(upgrade(&packet), Ok(Cow::Borrowed(bytes)) if bytes == packet));
    }

    #[test]
    fn a_field_added_at_the_end_is_zero() {
        let animate = [0x2c, 1, 5, 0, 0, 0, 0, 1, 2, b'h', b'i'];
        assert_eq!(upgrade(&animate).unwrap()[..11], animate);
        assert_eq!(upgrade(&animate).unwrap()[11..], [0]);
        let mut framed = vec![11];
        framed.extend(animate);
        framed.extend([1, 0x03]);
        let batch = upgrade_framed(&framed).unwrap();
        assert_eq!(batch[..2], [12, 0x2c]);
        assert_eq!(batch[13..], [1, 0x03], "the next packet of the batch");
        assert!(upgrade_framed(&framed[..5]).is_err());
    }

    #[test]
    fn every_layout_parses_and_rejects_other_bytes() {
        for (id, layout) in layouts::REWRITTEN {
            parse(layout);
            let mut packet = Vec::new();
            write_varint(&mut packet, u64::from(*id));
            packet.push(0x80); // cut off, and no valid first field either
            assert!(
                matches!(upgrade(&packet), Err(UpgradeError::Malformed { .. })),
                "{id}"
            );
        }
        assert_eq!(
            upgrade(&[0xa6, 0x01]),
            Err(UpgradeError::Unsupported("AddVolumeEntityPacket"))
        );
    }

    #[test]
    fn telemetry_numbers_are_narrowed() {
        // actor, event type, player flag, arm 12 (item ID -3 as zigzag)
        let packet = [0x41, 2, 0, 0, 12, 5];
        assert_eq!(
            *upgrade(&packet).unwrap(),
            [0x41, 2, 0, 0, 12, 0xfd, 0xff][..]
        );
    }
}
