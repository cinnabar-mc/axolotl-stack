//! Dialogue scenes: the `dialogue/*.json` files of behaviour packs, in the
//! form Mojang documents. `/dialogue` names a scene by its tag.
//!
//! The vanilla packs have none. Provisional: a `rawtext` text is handed to the
//! client as its JSON.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use bevy_ecs::prelude::Resource;
use serde::Deserialize;
use thiserror::Error;
use tracing::warn;

use super::actions::{ActionsError, CommandLine, MAX_SAVED_BYTES, NpcAction, NpcActions, Trigger};

/// One page of a dialogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    pub tag: String,
    /// Shown instead of the NPC's name.
    pub name: Option<String>,
    pub text: String,
    pub actions: NpcActions,
}

/// Every scene of the world's behaviour packs, by tag.
#[derive(Resource, Debug, Clone, Default)]
pub struct DialogueScenes(BTreeMap<String, Arc<Scene>>);

/// Why a dialogue file is refused.
#[derive(Debug, Error)]
pub enum SceneError {
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Pack(#[from] unastar_packs::Error),
    #[error("scene {tag:?}: {error}")]
    Actions { tag: String, error: ActionsError },
    #[error("a tag, name or text is too long to be saved")]
    TooLong,
}

#[derive(Deserialize)]
struct File {
    #[serde(rename = "minecraft:npc_dialogue")]
    dialogue: Dialogue,
}

#[derive(Deserialize)]
struct Dialogue {
    scenes: Vec<SceneJson>,
}

#[derive(Deserialize)]
struct SceneJson {
    scene_tag: String,
    #[serde(default)]
    npc_name: Option<Message>,
    #[serde(default)]
    text: Option<Message>,
    #[serde(default)]
    on_open_commands: Vec<String>,
    #[serde(default)]
    on_close_commands: Vec<String>,
    #[serde(default)]
    buttons: Vec<ButtonJson>,
}

#[derive(Deserialize)]
struct ButtonJson {
    name: Message,
    #[serde(default)]
    commands: Vec<String>,
}

/// Plain text or `{"rawtext": [...]}`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Message {
    Text(String),
    Raw(serde_json::Value),
}

impl From<Message> for String {
    fn from(message: Message) -> Self {
        match message {
            Message::Text(text) => text,
            Message::Raw(json) => json.to_string(),
        }
    }
}

impl TryFrom<SceneJson> for Scene {
    type Error = SceneError;

    fn try_from(json: SceneJson) -> Result<Self, SceneError> {
        let action = |trigger, button, commands: Vec<String>| NpcAction {
            trigger,
            button,
            commands: commands
                .into_iter()
                .map(|line| CommandLine { line, version: 0 })
                .collect(),
        };
        // The buttons first, so that a client counting only them and one
        // counting everything name the same one.
        let mut actions: Vec<NpcAction> = json
            .buttons
            .into_iter()
            .map(|button| action(Trigger::Button, button.name.into(), button.commands))
            .collect();
        for (trigger, commands) in [
            (Trigger::Closing, json.on_close_commands),
            (Trigger::Opening, json.on_open_commands),
        ] {
            if !commands.is_empty() {
                actions.push(action(trigger, String::new(), commands));
            }
        }
        let name = json.npc_name.map(String::from);
        let text = json.text.map(String::from).unwrap_or_default();
        let shown = [Some(&json.scene_tag), name.as_ref(), Some(&text)];
        // An NPC that is given the scene is saved with them.
        if shown
            .into_iter()
            .flatten()
            .any(|text| text.len() > MAX_SAVED_BYTES)
        {
            return Err(SceneError::TooLong);
        }
        match NpcActions::new(actions) {
            Ok(actions) => Ok(Self {
                tag: json.scene_tag,
                name,
                text,
                actions,
            }),
            Err(error) => Err(SceneError::Actions {
                tag: json.scene_tag,
                error,
            }),
        }
    }
}

impl DialogueScenes {
    /// The scenes of every behaviour pack directory under `packs_root`
    /// (`worlds/<world>/behavior_packs`). A file that cannot be read is left
    /// out with a warning; of two scenes with one tag the later pack's counts.
    pub fn load(packs_root: &Path) -> Self {
        let mut scenes = Self::default();
        let mut pending: Vec<_> = entries(packs_root)
            .into_iter()
            .map(|pack| pack.join("dialogue"))
            .collect();
        // Popped from the end: the first pack first.
        pending.reverse();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(entries(&path).into_iter().rev());
            } else if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let origin = path.display().to_string();
                let read = std::fs::read(&path).map_err(|error| error.to_string());
                let added =
                    read.and_then(|json| scenes.add(&origin, &json).map_err(|e| e.to_string()));
                if let Err(error) = added {
                    warn!(path = %path.display(), %error, "Dialogue file left out");
                }
            }
        }
        scenes
    }

    /// Add the scenes of one file (JSON as packs have it, with comments), all
    /// or none. `origin` names it in errors.
    pub fn add(&mut self, origin: &str, json: &[u8]) -> Result<(), SceneError> {
        let file: File = serde_json::from_value(unastar_packs::json::parse(origin, json)?)?;
        let scenes = file
            .dialogue
            .scenes
            .into_iter()
            .map(Scene::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        self.0.extend(
            scenes
                .into_iter()
                .map(|scene| (scene.tag.clone(), Arc::new(scene))),
        );
        Ok(())
    }

    pub fn get(&self, tag: &str) -> Option<&Arc<Scene>> {
        self.0.get(tag)
    }
}

/// What a directory holds, by name; nothing when it cannot be read.
fn entries(directory: &Path) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(directory)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    paths.sort();
    paths
}
