//! Building blocks shared by the component families: item matchers, self
//! events, filters, Molang, loot tables, blocks and the registration helpers.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use serde::de::IntoDeserializer;
use thiserror::Error;
use unastar_data::actor_components::body::{
    EventTrigger, FilterSubject, LevelSoundEvent, MolangString, MolangValue,
};
use unastar_data::actor_components::{ComponentBody, FilterJson};
use unastar_rules::filter::{Filter, FilterRegistry};
use unastar_rules::molang::{Expr, QueryContext, QueryRegistry, parse};

use super::ACCEPTED_WITHOUT_BEHAVIOUR;
use crate::entity::definition::{ComponentCompileError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::archetype::UnsupportedFilterTest;
use crate::entity::mob::constants;

/// Why an item name cannot be parsed.
#[derive(Debug, Error)]
pub enum ItemNameError {
    #[error("item aux value out of range in {0:?}")]
    AuxOutOfRange(String),
    #[error("empty item name in {0:?}")]
    Empty(String),
}

/// An item a component matches: `wheat`, `minecraft:wheat` or `bucket:0`.
/// A trailing numeric segment is the legacy aux value; omitted means any.
/// A legacy name without one (`fish`, `muttonRaw`) means today's item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMatcher {
    pub identifier: Arc<str>,
    pub aux: Option<i16>,
}

impl ItemMatcher {
    pub fn parse(text: &str) -> Result<Self, ItemNameError> {
        let (name, aux) = match text.rsplit_once(':') {
            Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => {
                let aux = tail
                    .parse::<i16>()
                    .map_err(|_| ItemNameError::AuxOutOfRange(text.to_owned()))?;
                (head, Some(aux))
            }
            _ => (text, None),
        };
        if name.is_empty() {
            return Err(ItemNameError::Empty(text.to_owned()));
        }
        let identifier = if name.contains(':') {
            Arc::from(name)
        } else {
            Arc::from(format!("minecraft:{name}"))
        };
        let identifier = match aux {
            None => current_item(&identifier).map_or(identifier, Arc::from),
            Some(_) => identifier,
        };
        Ok(Self { identifier, aux })
    }

    pub fn matches(&self, item_id: &str, aux: i16) -> bool {
        self.identifier.as_ref() == item_id && self.aux.is_none_or(|want| want == aux)
    }
}

/// The item a legacy `name` stands for; `None` when `name` is a current item
/// or unknown.
fn current_item(name: &str) -> Option<&'static str> {
    if unastar_data::items::get(name).is_some() {
        return None;
    }
    unastar_data::item_identity::current_name(name).or_else(|| {
        constants::LEGACY_ITEM_NAMES
            .iter()
            .find(|(legacy, _)| legacy.eq_ignore_ascii_case(name))
            .map(|(_, current)| *current)
    })
}

/// Parse every name of an item list.
pub(super) fn items<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Result<Arc<[ItemMatcher]>, ItemNameError> {
    names
        .into_iter()
        .map(ItemMatcher::parse)
        .collect::<Result<Vec<_>, _>>()
        .map(Into::into)
}

/// Why an authored trigger cannot become a [`SelfEvent`].
#[derive(Debug, Error)]
pub enum SelfEventError {
    #[error("event {event} targets {target:?}; only self is supported")]
    OtherTarget {
        event: String,
        target: FilterSubject,
    },
    #[error("filtered trigger {0} is not supported")]
    Filtered(String),
}

/// An event this mob fires on itself, resolved by name when it fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfEvent(pub Arc<str>);

pub(super) fn self_event(trigger: &EventTrigger) -> Result<SelfEvent, SelfEventError> {
    match trigger {
        EventTrigger::Event(name) => Ok(SelfEvent(Arc::from(name.as_str()))),
        EventTrigger::Trigger(trigger) => {
            if trigger.target != FilterSubject::SelfValue {
                return Err(SelfEventError::OtherTarget {
                    event: trigger.event.clone(),
                    target: trigger.target,
                });
            }
            if trigger.filters.is_some() {
                return Err(SelfEventError::Filtered(trigger.event.clone()));
            }
            Ok(SelfEvent(Arc::from(trigger.event.as_str())))
        }
    }
}

/// Why an authored filter cannot be used by a component.
#[derive(Debug, Error)]
pub enum FilterError {
    #[error(transparent)]
    Parse(#[from] unastar_rules::ParseError),
    #[error("filter diagnostics {0:?}")]
    Diagnostics(Vec<unastar_rules::Diagnostic>),
    #[error(transparent)]
    Unsupported(#[from] UnsupportedFilterTest),
}

/// Parse a component's filter and check the runtime can answer every test.
pub fn filter(json: &FilterJson) -> Result<Filter, FilterError> {
    filter_with(json, &[])
}

/// [`filter`], also accepting `extra` tests on `self` that the component's
/// own evaluator answers.
pub fn filter_with(
    json: &FilterJson,
    extra: &[unastar_rules::filter::BuiltinTest],
) -> Result<Filter, FilterError> {
    let mut diagnostics = unastar_rules::Diagnostics::default();
    let filter = Filter::parse(json, FilterRegistry::vanilla(), "filters", &mut diagnostics)?;
    if !diagnostics.items.is_empty() {
        return Err(FilterError::Diagnostics(diagnostics.items));
    }
    crate::entity::mob::archetype::check_filter_with(&filter, extra)?;
    Ok(filter)
}

/// Why authored Molang cannot be parsed or bound (the message is the Molang
/// parser's or binder's report).
#[derive(Debug, Error)]
#[error("molang {source_text:?}: {message}")]
pub struct MolangError {
    pub source_text: String,
    pub message: String,
}

/// A Molang value; an empty string (the published default) is `None`.
pub(super) fn molang(value: &MolangValue) -> Result<Option<Arc<Expr>>, MolangError> {
    let source = match value {
        MolangValue::Float(n) => n.to_string(),
        MolangValue::MolangString(MolangString::String(s)) => s.clone(),
        MolangValue::MolangString(MolangString::MolangExpressionObject(o)) => o.expression.clone(),
    };
    if source.trim().is_empty() {
        return Ok(None);
    }
    let fail = |message| MolangError {
        source_text: source.clone(),
        message,
    };
    let mut expr = parse(&source).map_err(fail)?;
    expr.bind(QueryRegistry::vanilla(), QueryContext::Runtime)
        .map_err(fail)?;
    Ok(Some(Arc::new(expr)))
}

/// A loot table a component names is not embedded.
#[derive(Debug, Error)]
#[error("loot table {0} is not in the embedded loot registry")]
pub struct UnknownLootTable(pub String);

/// A behaviour-pack loot table path as the loot registry keys it
/// (`entities/cow` for `loot_tables/entities/cow.json`); unknown tables
/// reject the definition.
pub(super) fn loot_table(path: &str) -> Result<Arc<str>, UnknownLootTable> {
    let table = path
        .strip_prefix("loot_tables/")
        .unwrap_or(path)
        .trim_end_matches(".json");
    if unastar_data::loot::get(table).is_none() {
        return Err(UnknownLootTable(path.to_owned()));
    }
    Ok(Arc::from(table))
}

/// The wire name of a typed level sound, `None` for `undefined`. The names
/// are the generated enum's own: a probe reads the list its decoder accepts,
/// and the name that decodes to `sound` is it.
pub(super) fn level_sound(sound: LevelSoundEvent) -> Option<Arc<str>> {
    use serde::Deserialize;
    use serde::de::value::{Error, StrDeserializer};
    if sound == LevelSoundEvent::Undefined {
        return None;
    }
    let names = match LevelSoundEvent::deserialize(NameProbe) {
        Ok(_) => return None,
        Err(EnumNames(names)) => names,
    };
    names
        .iter()
        .find(|name| {
            let decoder: StrDeserializer<'_, Error> = name.into_deserializer();
            LevelSoundEvent::deserialize(decoder).is_ok_and(|found| found == sound)
        })
        .map(|name| Arc::from(*name))
}

/// The names an enum's decoder accepts, carried out of it as its error.
#[derive(Debug, Error)]
#[error("{} enum names", .0.len())]
struct EnumNames(&'static [&'static str]);

impl serde::de::Error for EnumNames {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Self(&[])
    }
}

/// A decoder that answers every enum with [`EnumNames`].
struct NameProbe;

impl<'de> serde::Deserializer<'de> for NameProbe {
    type Error = EnumNames;

    fn deserialize_any<V: serde::de::Visitor<'de>>(self, _: V) -> Result<V::Value, EnumNames> {
        Err(EnumNames(&[]))
    }

    fn deserialize_enum<V: serde::de::Visitor<'de>>(
        self,
        _: &'static str,
        names: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, EnumNames> {
        Err(EnumNames(names))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct identifier ignored_any
    }
}

/// A block a component names is not in the block registry.
#[derive(Debug, Error)]
#[error("unknown block {0}")]
pub struct UnknownBlock(pub String);

/// The block a behaviour-pack block name means: `minecraft:` is implied and
/// legacy names ([`constants::LEGACY_BLOCK_NAMES`]) resolve to today's block.
pub(super) fn block_entry(
    name: &str,
) -> Result<&'static crate::registry::block::BlockEntry, UnknownBlock> {
    let name = if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    };
    let name = constants::LEGACY_BLOCK_NAMES
        .iter()
        .find(|(legacy, _)| *legacy == name)
        .map_or(name.as_str(), |(_, modern)| *modern);
    crate::registry::BlockRegistry::vanilla()
        .get_by_name(name)
        .ok_or_else(|| UnknownBlock(name.to_owned()))
}

/// A plain config component: compile from the typed body, insert a clone,
/// remove on composition change.
pub fn insert<B: ComponentBody, T: Component + Clone, E: Into<ComponentCompileError>>(
    builder: &mut ComponentKindsBuilder,
    compile: impl Fn(B) -> Result<T, E> + Send + Sync + 'static,
) -> Result<(), DefinitionError> {
    builder.register(
        move |body| compile(body).map_err(Into::into),
        |value: &T, entity| {
            entity.insert(value.clone());
        },
        |entity| {
            entity.remove::<T>();
        },
    )
}

/// [`insert`] for a body every value of which compiles.
pub fn insert_infallible<B: ComponentBody, T: Component + Clone>(
    builder: &mut ComponentKindsBuilder,
    compile: impl Fn(B) -> T + Send + Sync + 'static,
) -> Result<(), DefinitionError> {
    insert(builder, move |body| {
        Ok::<_, ComponentCompileError>(compile(body))
    })
}

/// See [`ACCEPTED_WITHOUT_BEHAVIOUR`].
pub(super) fn inert<B: ComponentBody>(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    debug_assert!(
        ACCEPTED_WITHOUT_BEHAVIOUR
            .iter()
            .any(|(component, _)| *component == B::COMPONENT)
    );
    builder.register(|_: B| Ok(()), |_, _| {}, |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_level_sound_has_its_wire_name() {
        for (sound, name) in [
            (LevelSoundEvent::PreRamScreamer, "pre_ram.screamer"),
            (LevelSoundEvent::RamImpact, "ram_impact"),
        ] {
            assert_eq!(level_sound(sound).as_deref(), Some(name));
        }
        assert_eq!(level_sound(LevelSoundEvent::Undefined), None);
    }
}
