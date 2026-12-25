//! `minecraft:npc`: a mob that says something and runs commands for whoever
//! answers.
//!
//! An operator in creative gives it a name, a look, a text and buttons in the
//! client's own screen ([`dialogue`]); a behaviour pack's dialogue files give
//! it scenes ([`scenes`]), which `/dialogue` shows or puts on it. What it runs
//! is in [`actions`].
//!
//! A new NPC's actor data is BDS 1.26.51's
//! (`captures/1.26.51/operator/summons/npc.bin`): `HAS_NPC` 1, the definition's
//! `npc_data` as `NPC_DATA`, the name `NPC` both as `NAME` and
//! `NAME_RAW_TEXT`, no text (`INTERACT_TEXT`) and no `ACTIONS`. The client
//! draws the screen from these. The look is its `VARIANT`.
//!
//! Saved in the actor's record, with the names the public description of
//! Bedrock's level format has (no record of BDS is committed to compare with):
//! `RawtextName`, `InteractiveText`, `Actions` (all String), `Variant` (Int) and
//! `PlayerSceneMapping`, a List of Compound with `PlayerID` (Long) and
//! `SceneName` (String).

pub mod actions;
pub mod dialogue;
pub mod scenes;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::actor_data_i_ds as ids;
use thiserror::Error;
use unastar_data::actor_components::body;
use zuri_nbt::{NBTTag, tag};

use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::persistence::ActorDecodeError;
use crate::server::game::roster::written_geometry;
use actions::NpcActions;

/// The name of a new NPC.
const DEFAULT_NAME: &str = "NPC";
/// The most players one NPC keeps a scene of their own for. Ours: only
/// operators and packs add one.
const MAX_PLAYER_SCENES: usize = 1024;

/// `minecraft:npc` as its definition has it.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct NpcConfig {
    /// `npc_data` as BDS writes it: sorted, without spaces.
    data: Arc<str>,
    /// The looks a player may choose.
    skins: Arc<[i32]>,
}

/// Why a `minecraft:npc` cannot be compiled.
#[derive(Debug, Error)]
pub enum NpcError {
    #[error("npc_data is not an object")]
    NotAnObject,
}

impl ComponentError for NpcError {}

/// What an NPC is called, says and runs.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct Npc {
    pub name: String,
    pub text: String,
    pub actions: NpcActions,
    /// The saved text of the actions, while it says more than `actions` does
    /// (it is over our limits, or not ours to read). It is saved again as it
    /// was until somebody gives the NPC other actions.
    saved_actions: Option<String>,
    skin: i32,
    /// The scene a player sees instead, by the player's saved unique id.
    player_scenes: BTreeMap<i64, String>,
}

impl Default for Npc {
    fn default() -> Self {
        Self {
            name: DEFAULT_NAME.to_owned(),
            text: String::new(),
            actions: NpcActions::default(),
            saved_actions: None,
            skin: 0,
            player_scenes: BTreeMap::new(),
        }
    }
}

impl Npc {
    /// Write what clients show into the actor data.
    fn show(&self, metadata: &mut EntityMetadata) {
        metadata.set_string(ids::NAME, self.name.clone());
        metadata.set_string(ids::NAME_RAW_TEXT, self.name.clone());
        metadata.set_string(ids::INTERACT_TEXT, self.text.clone());
        metadata.set_string(ids::ACTIONS, self.actions.to_string());
        metadata.set_int(ids::VARIANT, self.skin);
    }

    /// Give the NPC other actions, in place of those it was saved with too.
    pub fn set_actions(&mut self, actions: NpcActions) {
        self.actions = actions;
        self.saved_actions = None;
    }

    /// Show `player` the scene `tag` from now on.
    fn keep_scene(&mut self, player: i64, tag: &str) {
        if self.player_scenes.len() < MAX_PLAYER_SCENES || self.player_scenes.contains_key(&player)
        {
            self.player_scenes.insert(player, tag.to_owned());
        }
    }
}

/// Change the NPC `npc` and show the change to everybody near it.
fn edit(world: &mut World, npc: Entity, change: impl FnOnce(&mut Npc)) {
    let Ok(mut entity) = world.get_entity_mut(npc) else {
        return;
    };
    let Some(mut state) = entity.get_mut::<Npc>() else {
        return;
    };
    change(&mut state);
    let state = state.clone();
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        state.show(&mut metadata);
    }
}

/// Register the npc kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Npc| Ok(compile(&b)?),
        |config, entity| {
            let npc = Npc::default();
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_byte(ids::HAS_NPC, 1);
                metadata.set_string(ids::NPC_DATA, config.data.to_string());
                npc.show(&mut metadata);
            }
            entity.insert((config.clone(), npc));
        },
        |entity: &mut EntityWorldMut<'_>| {
            entity.remove::<(NpcConfig, Npc)>();
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_byte(ids::HAS_NPC, 0);
            }
        },
    )
}

fn compile(b: &body::Npc) -> Result<NpcConfig, NpcError> {
    let skins = b.npc_data.get("skin_list").and_then(|list| list.as_array());
    let skins = skins
        .into_iter()
        .flatten()
        .filter_map(|skin| i32::try_from(skin.get("variant")?.as_i64()?).ok())
        .collect();
    Ok(NpcConfig {
        data: written_geometry(&b.npc_data.to_string())
            .filter(|_| b.npc_data.is_object())
            .ok_or(NpcError::NotAnObject)?
            .into(),
        skins,
    })
}

const NAME: &str = "RawtextName";
const TEXT: &str = "InteractiveText";
const ACTIONS: &str = "Actions";
const VARIANT: &str = "Variant";
const PLAYER_SCENES: &str = "PlayerSceneMapping";
const PLAYER: &str = "PlayerID";
const SCENE: &str = "SceneName";

/// The tags of an NPC, none for another mob.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(npc) = world.get::<Npc>(mob) else {
        return Vec::new();
    };
    let string = |text: &str| NBTTag::String(tag::String(text.to_owned()));
    let scenes = npc
        .player_scenes
        .iter()
        .map(|(&player, scene)| {
            NBTTag::Compound(
                tag::Compound::builder()
                    .with_long(PLAYER, player)
                    .with_string(SCENE, scene.as_str())
                    .build(),
            )
        })
        .collect();
    let mut tags = vec![
        (NAME, string(&npc.name)),
        (TEXT, string(&npc.text)),
        (
            ACTIONS,
            match &npc.saved_actions {
                Some(saved) => string(saved),
                None => string(&npc.actions.to_string()),
            },
        ),
        (VARIANT, NBTTag::Int(npc.skin.into())),
    ];
    if !npc.player_scenes.is_empty() {
        tags.push((PLAYER_SCENES, NBTTag::List(tag::List(scenes))));
    }
    tags
}

/// Give a restored NPC what its record has; what clients may send does not
/// limit it. An NPC whose actions cannot be read runs none and keeps them for
/// its next save.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    if world.get::<Npc>(mob).is_none() {
        return Ok(());
    }
    let wrong = |name, kind| ActorDecodeError::WrongType { name, kind };
    let string = |name: &'static str| match fields.get(name) {
        None => Ok(None),
        Some(NBTTag::String(text)) => Ok(Some(text.0.clone())),
        Some(_) => Err(wrong(name, "a String")),
    };
    let (name, text, actions) = (string(NAME)?, string(TEXT)?, string(ACTIONS)?);
    let skin = match fields.get(VARIANT) {
        None => 0,
        Some(NBTTag::Int(skin)) => skin.0,
        Some(_) => return Err(wrong(VARIANT, "an Int")),
    };
    let scenes = match fields.get(PLAYER_SCENES) {
        Some(NBTTag::List(list)) => list
            .0
            .iter()
            .map(|entry| {
                let NBTTag::Compound(entry) = entry else {
                    return Err(wrong(PLAYER_SCENES, "a list of Compounds"));
                };
                match (entry.0.get(PLAYER), entry.0.get(SCENE)) {
                    (Some(NBTTag::Long(player)), Some(NBTTag::String(scene))) => {
                        Ok((player.0, scene.0.clone()))
                    }
                    _ => Err(wrong(PLAYER_SCENES, "a list of players and scenes")),
                }
            })
            .collect::<Result<_, _>>()?,
        None => BTreeMap::new(),
        Some(_) => return Err(wrong(PLAYER_SCENES, "a list")),
    };
    let saved = actions.unwrap_or_default();
    let actions = saved.parse::<NpcActions>().unwrap_or_else(|error| {
        tracing::warn!(%error, "A saved NPC's actions do not run");
        NpcActions::default()
    });
    let saved_actions = (actions.to_string() != saved).then_some(saved);
    edit(world, mob, |npc| {
        *npc = Npc {
            name: name.unwrap_or_else(|| DEFAULT_NAME.to_owned()),
            text: text.unwrap_or_default(),
            actions,
            saved_actions,
            skin,
            player_scenes: scenes,
        };
    });
    Ok(())
}

#[cfg(test)]
mod tests;
