//! Names of mobs: name tags, and names a command gives.
//!
//! A name tag renamed in an anvil names the mob it is used on when its
//! `minecraft:nameable` allows renaming. As on BDS 1.26.51
//! (`mob/testdata/bds-1.26.51-lead-name-tag.jsonl`) the mob's actor data
//! `NAME` becomes the name and its `CAN_SHOW_NAME` flag is set, which is what
//! makes clients draw it; the player gets the naming interaction event and
//! its arm swings. One tag is used up outside creative. A tag without a name
//! does nothing at all.
//!
//! A named mob never despawns naturally, however it got its name
//! (provisional), and the name is saved with it (`CustomName`).
//!
//! Names are kept as they come, format and control codes included: the anvil
//! takes any character and bounds a client's name to 30 of them
//! (`stations::anvil`), and signs and books take any character too.

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::types::EnumsMinecraftEventingInteractionType;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use super::fire_self_event;
use super::interact::{swing_arm, use_held_item};
use super::leash::interaction_event;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::components::NameableConfig;
use crate::entity::mob::state::Persistent;
use crate::item::ItemStack;
use crate::item::enchant::custom_name;

/// The item a name tag is.
pub const NAME_TAG: &str = "minecraft:name_tag";

/// The name a name tag or a command gave the actor.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct CustomName(pub String);

/// The record the actor came from says that its name shows from afar
/// (`CustomNameVisible`), as BDS writes of every mob `/summon` named: a save says
/// it again.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct NameShown;

/// Show the name of `mob` from afar, now and when it comes back.
pub(crate) fn show_name(mob: &mut EntityWorldMut<'_>) {
    if let Some(mut metadata) = mob.get_mut::<EntityMetadata>() {
        metadata.set_byte(ids::NAMETAG_ALWAYS_SHOW, 1);
    }
    mob.insert(NameShown);
}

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

/// [`set_custom_name`], then the event `minecraft:nameable` has for the name
/// (a vindicator named "Johnny" attacks every mob but illagers, and stops
/// once it gets another name; names are compared exactly). `player` used the
/// name tag, if one was used.
pub fn name_mob(world: &mut World, mob: Entity, name: &str, player: Option<Entity>) {
    if name.is_empty() {
        return;
    }
    set_custom_name(&mut world.entity_mut(mob), name);
    let event = world
        .get::<NameableConfig>(mob)
        .and_then(|config| config.event(name))
        .cloned();
    if let Some(event) = event {
        fire_self_event(world, mob, &event, player);
    }
}

/// A name tag used on `target`: whether it named the mob.
pub(super) fn apply_name_tag(
    world: &mut World,
    player: Entity,
    target: Entity,
    held: &ItemStack,
) -> bool {
    if held.item_id() != NAME_TAG {
        return false;
    }
    let Some(name) = custom_name(held).filter(|name| !name.is_empty()) else {
        return false;
    };
    if !world
        .get::<NameableConfig>(target)
        .is_some_and(|config| config.allow_name_tag_renaming)
    {
        return false;
    }
    interaction_event(
        world,
        player,
        target,
        EnumsMinecraftEventingInteractionType::Naming,
    );
    swing_arm(world, player, "interact");
    use_held_item(world, player, None);
    name_mob(world, target, &name, Some(player));
    true
}
