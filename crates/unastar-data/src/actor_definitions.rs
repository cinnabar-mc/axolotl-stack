//! Actor definitions compiled once from the configured runtime pack.
use crate::runtime::data;
use std::sync::Arc;
use unastar_packs::actor;

pub use unastar_packs::actor::{ActorDefinition, Description, PropertyDef, PropertyKind};

/// Field fallback from the runtime schema, if supplied.
pub fn component_field_default(component: &str, field: &str) -> Option<&'static serde_json::Value> {
    data().schema.defaults.get(component)?.get(field)
}

pub fn component_defaults_count() -> usize {
    data().schema.defaults.len()
}

pub fn parser() -> &'static actor::ActorParser<'static> {
    &data().parser
}

/// Decoded vanilla definitions in identifier order (shared for the process).
pub fn vanilla() -> &'static [Arc<ActorDefinition>] {
    data().actors()
}

pub fn get(identifier: &str) -> Option<&'static Arc<ActorDefinition>> {
    let rows = vanilla();
    rows.binary_search_by(|row| row.identifier().cmp(identifier))
        .ok()
        .map(|i| &rows[i])
}
