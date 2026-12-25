//! Names of mobs.

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::state::Persistent;

/// The name a name tag or a command gave the actor.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct CustomName(pub String);

/// Name the mob `name`, show it and keep the mob from despawning. An empty
/// name changes nothing.
pub fn set_custom_name(mob: &mut EntityWorldMut<'_>, name: &str) {
    if name.is_empty() {
        return;
    }
    if let Some(mut metadata) = mob.get_mut::<EntityMetadata>() {
        metadata.set_string(ids::NAME, name.to_owned());
    }
    set_flag(mob, actor_flags::CAN_SHOW_NAME, true);
    mob.insert((CustomName(name.to_owned()), Persistent));
}
