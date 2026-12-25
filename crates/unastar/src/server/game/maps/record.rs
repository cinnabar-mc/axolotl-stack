//! A map's record (`crate::storage::maps`): one rooted little-endian compound.
//!
//! No BDS world with a map was measured. The fields follow public reference
//! (minecraft.wiki, "Bedrock Edition level format"): `mapId`, `parentMapId` (-1
//! without one), `dimension`, `xCenter`, `zCenter`, `scale`, `mapLocked`,
//! `width`, `height`, `fullyExplored`, `unlimitedTracking`, `colors` (four bytes
//! a pixel: red, green, blue, alpha) and `decorations`. A field this server does
//! not use is written back as it was read.

use std::sync::Arc;

use super::data::{FURTHEST, MAX_SCALE, MapData, PIXELS, SIDE, pixels_or_blank};
use crate::storage::level::nbt::{self, Compound, CompoundExt, Tag};
use crate::storage::level::records::RecordError;

/// `parentMapId` of a map that was made from none.
const NO_PARENT: i64 = -1;

/// A map as a save takes it.
pub struct StoredMap {
    pub(super) id: i64,
    pub(super) revision: u64,
    fields: Compound,
    pixels: Arc<Vec<u32>>,
}

impl StoredMap {
    pub fn of(id: i64, map: &MapData) -> Self {
        let mut fields = map.extra.clone();
        let mut set = |name: &str, tag: Tag| fields.insert(name.to_owned(), tag);
        set("mapId", Tag::Long(id));
        set("parentMapId", Tag::Long(map.parent.unwrap_or(NO_PARENT)));
        set("dimension", Tag::Byte(map.dimension as i8));
        set("xCenter", Tag::Int(map.center[0]));
        set("zCenter", Tag::Int(map.center[1]));
        set("scale", Tag::Byte(map.scale as i8));
        set("mapLocked", Tag::Byte(i8::from(map.locked)));
        set("width", Tag::Short(SIDE as i16));
        set("height", Tag::Short(SIDE as i16));
        Self {
            id,
            revision: map.revision(),
            fields,
            pixels: map.shared_pixels(),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let colors = pixels_or_blank(&self.pixels)
            .iter()
            .flat_map(|pixel| pixel.to_le_bytes().map(|byte| byte as i8))
            .collect();
        let mut root = self.fields.clone();
        root.insert("colors".into(), Tag::ByteArray(colors));
        for (name, tag) in [
            ("fullyExplored", Tag::Byte(0)),
            ("unlimitedTracking", Tag::Byte(0)),
            ("decorations", Tag::list(Vec::new())),
        ] {
            root.entry(name.to_owned()).or_insert(tag);
        }
        nbt::write_record(&root)
    }

    /// The map of the record of `id`; an error for one this server would not
    /// write back as it is.
    pub fn decode(id: i64, bytes: &[u8]) -> Result<MapData, RecordError> {
        let mut root = nbt::read_record(bytes)?;
        let wrong = RecordError::Invalid;
        let named = root.long("mapId")?;
        if named != id {
            return Err(wrong(format!("the record of map {id} is one of {named}")));
        }
        let side = |name: &str| match root.get(name) {
            Some(Tag::Short(side)) if usize::try_from(*side) == Ok(SIDE) => Ok(()),
            other => Err(wrong(format!("{name} is {other:?}, not {SIDE}"))),
        };
        side("width")?;
        side("height")?;
        let scale = root.byte("scale")?;
        let Some(scale) = u8::try_from(scale).ok().filter(|scale| *scale <= MAX_SCALE) else {
            return Err(wrong(format!("scale is {scale}")));
        };
        let center = [root.int("xCenter")?, root.int("zCenter")?];
        if center.iter().any(|at| !(-FURTHEST..=FURTHEST).contains(at)) {
            return Err(wrong(format!("its middle {center:?} is outside the world")));
        }
        let dimension = i32::from(root.byte("dimension")?);
        // A map from before these fields has neither.
        let locked = root.opt_byte("mapLocked")?.unwrap_or(0) != 0;
        let parent = match root.get("parentMapId") {
            None => NO_PARENT,
            Some(_) => root.long("parentMapId")?,
        };
        let colors = match root.remove("colors") {
            Some(Tag::ByteArray(colors)) if colors.len() == PIXELS * 4 => colors,
            _ => return Err(wrong(format!("colors are not {PIXELS} pixels"))),
        };
        let blank = colors.iter().all(|byte| *byte == 0);
        let pixels = colors
            .chunks_exact(4)
            .filter(|_| !blank)
            .map(|bytes| u32::from_le_bytes([0, 1, 2, 3].map(|at| bytes[at] as u8)))
            .collect();
        let mut map = MapData::with_pixels(center, scale, dimension, pixels);
        map.locked = locked;
        map.parent = (parent != NO_PARENT).then_some(parent);
        map.extra = root;
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::super::data::pixel;
    use super::*;

    fn drawn() -> MapData {
        let mut map = MapData::around(300, -900, 2, 1);
        map.draw(5, &[Some(pixel(0x0a0b0c)); SIDE]);
        map
    }

    #[test]
    fn a_map_is_the_same_after_a_restart() {
        let map = drawn().locked_copy(-77);
        let id = -8_589_934_590;
        let record = StoredMap::of(id, &map).encode();
        let back = StoredMap::decode(id, &record).unwrap();
        assert_eq!(back.pixels(), map.pixels());
        assert_eq!(
            (back.center, back.scale, back.dimension),
            (map.center, map.scale, map.dimension)
        );
        assert_eq!((back.locked, back.parent), (true, Some(-77)));
        assert_eq!(StoredMap::of(id, &back).encode(), record);
    }

    #[test]
    fn a_field_we_do_not_know_is_kept() {
        let mut stored = StoredMap::of(9, &drawn());
        stored.fields.insert("later".into(), Tag::Int(4));
        stored.fields.insert("fullyExplored".into(), Tag::Byte(1));
        let record = stored.encode();
        let back = StoredMap::decode(9, &record).unwrap();
        assert_eq!(StoredMap::of(9, &back).encode(), record);
    }

    #[test]
    fn a_damaged_record_is_refused() {
        let good = StoredMap::of(9, &drawn()).encode();
        assert!(StoredMap::decode(8, &good).is_err(), "another map's record");
        assert!(StoredMap::decode(9, &good[..good.len() / 2]).is_err());
        for (field, tag) in [
            ("scale", Tag::Byte(5)),
            ("scale", Tag::Byte(-1)),
            ("width", Tag::Short(64)),
            ("xCenter", Tag::Int(i32::MAX)),
            ("colors", Tag::ByteArray(vec![0; 16])),
        ] {
            let mut root = nbt::read_record(&good).unwrap();
            root.insert(field.into(), tag);
            let bytes = nbt::write_record(&root);
            assert!(StoredMap::decode(9, &bytes).is_err(), "{field}");
        }
    }

    #[test]
    fn a_map_from_before_locking_is_unlocked_and_has_no_parent() {
        let record = StoredMap::of(9, &drawn()).encode();
        let mut root = nbt::read_record(&record).unwrap();
        root.remove("mapLocked");
        root.remove("parentMapId");
        let old = StoredMap::decode(9, &nbt::write_record(&root)).unwrap();
        assert_eq!((old.locked, old.parent), (false, None));
        assert!(old.pixels() == drawn().pixels());
    }
}
