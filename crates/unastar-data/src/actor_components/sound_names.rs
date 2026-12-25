//! The names of [`LevelSoundEvent`]s, as `LevelSoundEventPacket` carries
//! them.
//!
//! The generated enum only reads names. This asks its own decoder for the
//! names it knows and turns each into its variant once, so there is no second
//! table to keep.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::de::value::Error as ValueError;
use serde::de::{Deserialize, Deserializer, Error as _, IntoDeserializer, Visitor};
use serde::forward_to_deserialize_any;

use super::generated::body::LevelSoundEvent;

/// A deserializer that only takes down the variant names an enum asks for.
struct VariantNames<'a>(&'a mut &'static [&'static str]);

impl<'de> Deserializer<'de> for VariantNames<'_> {
    type Error = ValueError;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, ValueError> {
        Err(ValueError::custom("not an enum"))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        variants: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, ValueError> {
        *self.0 = variants;
        Err(ValueError::custom("only the names are read"))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct identifier ignored_any
    }
}

static NAMES: LazyLock<HashMap<LevelSoundEvent, &'static str>> = LazyLock::new(|| {
    let mut names: &'static [&'static str] = &[];
    let _ = LevelSoundEvent::deserialize(VariantNames(&mut names));
    names
        .iter()
        .filter_map(|&name| {
            let name_de: serde::de::value::StrDeserializer<'_, ValueError> =
                name.into_deserializer();
            Some((LevelSoundEvent::deserialize(name_de).ok()?, name))
        })
        .collect()
});

impl LevelSoundEvent {
    /// The sound's name; `None` for `undefined` (no sound).
    pub fn sound_name(self) -> Option<&'static str> {
        if self == Self::Undefined {
            return None;
        }
        NAMES.get(&self).copied()
    }

    /// The name of the sound called `name`, if there is one.
    pub fn known_name(name: &str) -> Option<&'static str> {
        NAMES.values().copied().find(|known| *known == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_have_the_names_the_packs_spell() {
        for name in [
            "cast.spell",
            "prepare.wololo",
            "fang",
            "crossbow.shoot",
            "pre_ram.screamer",
            "ram_impact",
        ] {
            let sound: LevelSoundEvent =
                serde_json::from_value(serde_json::json!(name)).expect("a published sound");
            assert_eq!(sound.sound_name(), Some(name));
        }
        assert_eq!(LevelSoundEvent::Undefined.sound_name(), None);
    }
}
