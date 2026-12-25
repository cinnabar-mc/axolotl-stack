//! `minecraft:peek`: the events of a shell that opens and closes (run by
//! `mob::life::shulker`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body;

use super::avoid_block::self_events;
use super::common::{SelfEvent, SelfEventError, insert};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};

/// Why a `minecraft:peek` body cannot be compiled.
#[derive(Debug, Error)]
#[error(transparent)]
pub struct PeekError(#[from] SelfEventError);

impl ComponentError for PeekError {}

/// `minecraft:peek`. The vanilla shulker names events its definition does not
/// have, so firing one may do nothing.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct PeekConfig {
    /// The shell opens a little to look around.
    pub on_open: Arc<[SelfEvent]>,
    /// The shell opens to attack.
    pub on_target_open: Arc<[SelfEvent]>,
    pub on_close: Arc<[SelfEvent]>,
}

/// Register the `minecraft:peek` kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::Peek| {
        Ok::<_, PeekError>(PeekConfig {
            on_open: self_events(b.on_open.as_slice())?,
            on_target_open: self_events(b.on_target_open.as_slice())?,
            on_close: self_events(b.on_close.as_slice())?,
        })
    })
}
