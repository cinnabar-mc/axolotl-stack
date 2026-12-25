//! What an NPC runs: the commands of its buttons and those it runs when its
//! dialogue opens and closes.
//!
//! Client and server exchange them as one JSON list ([`NpcActions`]'s text
//! form, actor data `ACTIONS`, `NpcDialogue`, `NpcRequest`):
//! `[{"button_name":"Go","data":[{"cmd_line":"say hi","cmd_ver":1}],"mode":0,
//! "text":"say hi","type":1}]`, as public server software reads and writes it;
//! no recording of BDS has one with entries. `mode` is 0 for a button, 1 for
//! closing and 2 for opening the dialogue, `type` 1 for commands. Links
//! (`type` 0) are Education Edition's and refused.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The most buttons a dialogue has (the public dialogue file reference).
pub const MAX_BUTTONS: usize = 6;
/// The most entries besides the buttons: one for opening, one for closing.
const MAX_ENTRIES: usize = MAX_BUTTONS + 2;
/// The longest JSON list taken from a client, in bytes. Provisional: BDS's limit is not
/// measured. Everybody near the NPC gets the list as actor data.
pub const MAX_ACTIONS_BYTES: usize = 32 * 1024;

/// The longest text a saved record holds, in bytes. Written out, a list says
/// each command twice, so a client's can grow past it.
pub const MAX_SAVED_BYTES: usize = u16::MAX as usize;

const COMMANDS: u8 = 1;

/// When an entry's commands run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Button,
    Closing,
    Opening,
}

impl Trigger {
    const fn mode(self) -> u8 {
        match self {
            Self::Button => 0,
            Self::Closing => 1,
            Self::Opening => 2,
        }
    }
}

impl TryFrom<u8> for Trigger {
    type Error = ActionsError;

    fn try_from(mode: u8) -> Result<Self, ActionsError> {
        [Self::Button, Self::Closing, Self::Opening]
            .into_iter()
            .find(|trigger| trigger.mode() == mode)
            .ok_or(ActionsError::Mode(mode))
    }
}

/// Why a list of actions is refused.
#[derive(Debug, Error)]
pub enum ActionsError {
    #[error("{0} bytes of actions")]
    TooLong(usize),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("more entries than a dialogue has")]
    TooMany,
    #[error("unknown action mode {0}")]
    Mode(u8),
    #[error("action type {0} does not run commands")]
    Type(u8),
}

/// One command and the command version it was written for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandLine {
    #[serde(rename = "cmd_line")]
    pub line: String,
    #[serde(rename = "cmd_ver", default)]
    pub version: i32,
}

/// The commands of one trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpcAction {
    pub trigger: Trigger,
    /// What the button says; empty for the others.
    pub button: String,
    pub commands: Vec<CommandLine>,
}

/// An NPC's or a scene's actions, in the order clients number them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NpcActions(Vec<NpcAction>);

#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(default)]
    button_name: String,
    #[serde(default)]
    data: Option<Vec<CommandLine>>,
    #[serde(default)]
    mode: u8,
    #[serde(default)]
    text: String,
    #[serde(rename = "type")]
    kind: u8,
}

impl NpcActions {
    pub fn new(actions: Vec<NpcAction>) -> Result<Self, ActionsError> {
        let buttons = actions
            .iter()
            .filter(|action| action.trigger == Trigger::Button)
            .count();
        if buttons > MAX_BUTTONS || actions.len() > MAX_ENTRIES {
            return Err(ActionsError::TooMany);
        }
        let actions = Self(actions);
        let written = actions.to_string().len();
        if written > MAX_SAVED_BYTES {
            return Err(ActionsError::TooLong(written));
        }
        Ok(actions)
    }

    /// The commands of the button a client names by its place in the list.
    /// Provisional: the place counts every entry, not only the buttons.
    pub fn button(&self, index: u8) -> Option<&[CommandLine]> {
        self.0
            .get(usize::from(index))
            .filter(|action| action.trigger == Trigger::Button)
            .map(|action| action.commands.as_slice())
    }

    /// The commands that run on `trigger`.
    pub fn on(&self, trigger: Trigger) -> impl Iterator<Item = &CommandLine> {
        self.0
            .iter()
            .filter(move |action| action.trigger == trigger)
            .flat_map(|action| &action.commands)
    }
}

impl FromStr for NpcActions {
    type Err = ActionsError;

    fn from_str(text: &str) -> Result<Self, ActionsError> {
        if text.len() > MAX_SAVED_BYTES {
            return Err(ActionsError::TooLong(text.len()));
        }
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let entries: Vec<Entry> = serde_json::from_str(text)?;
        let actions = entries
            .into_iter()
            .map(|entry| {
                if entry.kind != COMMANDS {
                    return Err(ActionsError::Type(entry.kind));
                }
                Ok(NpcAction {
                    trigger: entry.mode.try_into()?,
                    button: entry.button_name,
                    commands: entry.data.unwrap_or_default(),
                })
            })
            .collect::<Result<_, _>>()?;
        Self::new(actions)
    }
}

/// The JSON list; nothing for an NPC without actions, as BDS sends a new one.
impl fmt::Display for NpcActions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return Ok(());
        }
        let entries: Vec<Entry> = self
            .0
            .iter()
            .map(|action| {
                let lines: Vec<&str> = action.commands.iter().map(|c| c.line.as_str()).collect();
                Entry {
                    button_name: action.button.clone(),
                    data: Some(action.commands.clone()),
                    mode: action.trigger.mode(),
                    text: lines.join("\n"),
                    kind: COMMANDS,
                }
            })
            .collect();
        f.write_str(&serde_json::to_string(&entries).map_err(|_| fmt::Error)?)
    }
}
