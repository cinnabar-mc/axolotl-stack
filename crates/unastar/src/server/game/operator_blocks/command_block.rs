//! What a command block keeps in its block actor.
//!
//! The fields and their types are those public descriptions of Bedrock saves
//! list for `CommandBlock`. `LPCommandMode`, `LPCondionalMode` (so spelled) and
//! `LPRedstoneMode` start at 0 and are kept as found, like every field not
//! read here. `Version` says which command syntax a block was written for;
//! what BDS 1.26.51 writes is not measured, so a new block has none.

use std::collections::HashMap;

use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::Fields;
use crate::registry::block::BlockId;
use crate::server::game::block_actors::{byte, header, int, long, string};

const ACTOR_ID: &str = "CommandBlock";

/// The name a block without one speaks with (`[!] hello`).
const DEFAULT_NAME: &str = "!";

/// When a command block runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Once when it is powered.
    Impulse,
    /// Again and again while it is active.
    Repeating,
    /// After the command block that points at it.
    Chain,
}

impl Mode {
    /// The mode by its number in `CommandBlockUpdate`.
    pub(super) fn from_wire(mode: u32) -> Option<Self> {
        Some(match mode {
            0 => Self::Impulse,
            1 => Self::Repeating,
            2 => Self::Chain,
            _ => return None,
        })
    }

    pub(super) const fn block(self) -> BlockId {
        match self {
            Self::Impulse => BlockId::COMMAND_BLOCK,
            Self::Repeating => BlockId::REPEATING_COMMAND_BLOCK,
            Self::Chain => BlockId::CHAIN_COMMAND_BLOCK,
        }
    }
}

/// A message: a translation key (or text) and its parameters.
pub(crate) type Output = (String, Vec<String>);

/// The state of one command block besides its block state (mode, direction and
/// whether it is conditional).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CommandBlock {
    pub command: String,
    /// The hover note, the name the block speaks with.
    pub custom_name: String,
    /// Always active: needs no power.
    pub auto: bool,
    pub powered: bool,
    pub condition_met: bool,
    pub tick_delay: i32,
    pub execute_on_first_tick: bool,
    pub track_output: bool,
    pub success_count: i32,
    pub last_output: Option<Output>,
    /// The level tick of the last run. Written with the next change of the
    /// block, not for its own sake: a block that repeats would make its chunk
    /// dirty every tick.
    pub last_execution: i64,
    /// The runner's tick this block was last reached in (not saved).
    pub reached: Option<u64>,
    extra: tag::Compound,
}

/// The fields read and written here.
const KNOWN: &[&str] = &[
    "id",
    "x",
    "y",
    "z",
    "Command",
    "CustomName",
    "auto",
    "powered",
    "conditionMet",
    "conditionalMode",
    "TickDelay",
    "ExecuteOnFirstTick",
    "TrackOutput",
    "SuccessCount",
    "LastOutput",
    "LastOutputParams",
    "LastExecution",
];

impl CommandBlock {
    /// A block just placed. A chain block starts always active, as in Java
    /// Edition.
    pub(super) fn new(mode: Mode) -> Self {
        Self {
            command: String::new(),
            custom_name: String::new(),
            auto: mode == Mode::Chain,
            powered: false,
            condition_met: false,
            tick_delay: 0,
            execute_on_first_tick: true,
            track_output: true,
            success_count: 0,
            last_output: None,
            last_execution: 0,
            reached: None,
            extra: tag::Compound(HashMap::new()),
        }
    }

    /// A saved block; a field that is missing or of another type is a new
    /// block's.
    pub(super) fn decode(mode: Mode, actor: tag::Compound) -> Self {
        let new = Self::new(mode);
        let params = match actor.0.get("LastOutputParams") {
            Some(NBTTag::List(params)) => params
                .0
                .iter()
                .filter_map(|param| match param {
                    NBTTag::String(text) => Some(text.0.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let fields = Fields(actor);
        let flag = |name: &str, new: bool| fields.flag(name).unwrap_or(new);
        Self {
            command: fields.text("Command").unwrap_or_default(),
            custom_name: fields.text("CustomName").unwrap_or_default(),
            auto: flag("auto", new.auto),
            powered: flag("powered", new.powered),
            condition_met: flag("conditionMet", new.condition_met),
            tick_delay: fields.int("TickDelay").unwrap_or(new.tick_delay),
            execute_on_first_tick: flag("ExecuteOnFirstTick", new.execute_on_first_tick),
            track_output: flag("TrackOutput", new.track_output),
            success_count: fields.int("SuccessCount").unwrap_or(new.success_count),
            last_output: fields
                .text("LastOutput")
                .filter(|key| !key.is_empty())
                .map(|key| (key, params)),
            last_execution: fields.number("LastExecution").unwrap_or_default(),
            reached: None,
            extra: fields.rest(KNOWN),
        }
    }

    pub(super) fn encode(&self, pos: IVec3, conditional: bool) -> tag::Compound {
        let mut out = HashMap::from([
            ("LPCommandMode".to_owned(), int(0)),
            ("LPCondionalMode".to_owned(), byte(0)),
            ("LPRedstoneMode".to_owned(), byte(0)),
            ("isMovable".to_owned(), byte(1)),
        ]);
        out.extend(self.extra.0.clone());
        out.extend(header(ACTOR_ID, pos));
        let (key, params) = self.last_output.clone().unwrap_or_default();
        let params = params.iter().map(|param| string(param)).collect();
        for (name, value) in [
            ("Command", string(&self.command)),
            ("CustomName", string(&self.custom_name)),
            ("auto", byte(u8::from(self.auto))),
            ("powered", byte(u8::from(self.powered))),
            ("conditionMet", byte(u8::from(self.condition_met))),
            ("conditionalMode", byte(u8::from(conditional))),
            ("TickDelay", int(self.tick_delay)),
            (
                "ExecuteOnFirstTick",
                byte(u8::from(self.execute_on_first_tick)),
            ),
            ("TrackOutput", byte(u8::from(self.track_output))),
            ("SuccessCount", int(self.success_count)),
            ("LastOutput", string(&key)),
            ("LastOutputParams", NBTTag::List(tag::List(params))),
            ("LastExecution", long(self.last_execution)),
        ] {
            out.insert(name.to_owned(), value);
        }
        tag::Compound(out)
    }

    /// Powered or always active.
    pub(super) fn active(&self) -> bool {
        self.auto || self.powered
    }

    /// The ticks a chain block waits before it runs: none, or its delay.
    pub(super) fn delay(&self) -> u64 {
        u64::try_from(self.tick_delay).unwrap_or(0)
    }

    /// The ticks between two runs of a repeating block: a delay of 0 is the same as 1
    /// (minecraft.wiki, "Command Block"; 4 is every fourth tick on BDS 1.26.51,
    /// `technical/order_commands_eight.json`).
    pub(super) fn period(&self) -> u64 {
        self.delay().max(1)
    }

    /// The ticks from the one in which the circuit gives an impulse block its power to
    /// its run: the next one, or its delay when it does not "execute on first tick"
    /// (BDS 1.26.51, `technical/order_commands_shifted.json`: 1 and 4 with a delay of 4).
    pub(super) fn impulse_wait(&self) -> u64 {
        if self.execute_on_first_tick {
            1
        } else {
            self.period()
        }
    }

    /// The ticks a repeating block waits for its first run once it is active.
    pub(super) fn first_wait(&self) -> u64 {
        if self.execute_on_first_tick {
            0
        } else {
            self.period()
        }
    }

    pub(super) fn name(&self) -> &str {
        if self.custom_name.is_empty() {
            DEFAULT_NAME
        } else {
            &self.custom_name
        }
    }
}
