//! The commands BDS 1.26.71 runs but does not advertise: `AvailableCommands` only names
//! them, in its enum `CommandName`. Their syntax is here, over the captured enums; `/help`,
//! which the client offers on its own, is in [`super::schema`].
//!
//! All six are the console's. BDS refuses every player who types one, operators too
//! (`commands.generic.error.permissions`), and two of them refuse the console as well
//! unless `/execute as` lends them an actor: measured by
//! `tools/bds-sweep/hidden_commands.py`, `exec/testdata/bds-hidden-commands.json`. No
//! other name of public lists of commands exists there.
//!
//! A request with the origin of a program (`automationplayer`) has other levels on BDS:
//! `codebuilder_actorinfo` is everybody's, `gettopsolidblock` and `agent` an operator's. We
//! answer no such request (`server/game/commands.rs`).
//!
//! The levels are therefore the console's, [`CommandPermission::Owner`]: BDS tells nobody
//! which level they have. Like every permission this is in no protection tier's hands.

use std::sync::LazyLock;
use unastar_data::commands::{CommandDefinition, CommandOverload, CommandParam, CommandPermission};

/// Name and overloads: `name:type` for each parameter, with a `?` before an optional one.
const SYNTAX: [(&str, &[&str]); 6] = [
    (
        "codebuilder_actorinfo",
        &["action:enum:CodeBuilderActionInventory targets:target"],
    ),
    ("querytarget", &["victim:target"]),
    ("listd", &[""]),
    ("gettopsolidblock", &["position:position"]),
    ("clearrealmevents", &[""]),
    (
        "agent",
        &[
            "command:enum:AgentCommand",
            "command:enum:AgentDirectionCommand direction:enum:AgentDirection",
            "command:enum:AgentTurnCommand direction:enum:AgentTurnDirection",
            "command:enum:AGENT_DESTROY direction:enum:AgentDirection",
            "command:enum:AGENT_INSPECT direction:enum:AgentDirection",
            "command:enum:AGENT_INTERACT direction:enum:AgentDirection",
            "command:enum:AgentItemCommand slotNum:int",
            "command:enum:AgentTPCommand ?destination:position",
            "command:enum:AgentTransferCommand srcSlotNum:int quantity:int dstSlotNum:int",
            "command:enum:AgentDropCommand slotNum:int quantity:int direction:enum:AgentDirection",
            "command:enum:AgentPlaceCommand slotNum:int direction:enum:AgentDirection",
            "command:enum:AgentCollectCommand all:enum:AgentCollectAllItems",
            "command:enum:AgentCollectCommand item:enum:Item",
            "command:enum:AgentSetItemCommand slotNum:int item:enum:Item count:int aux:int",
        ],
    ),
];

/// The definitions the schema finds besides the advertised ones.
pub static HIDDEN: LazyLock<Vec<CommandDefinition>> = LazyLock::new(|| {
    SYNTAX
        .iter()
        .map(|(name, overloads)| CommandDefinition {
            name: (*name).into(),
            description: format!("commands.{name}.description"),
            flags: 0,
            permission: CommandPermission::Owner,
            aliases: None,
            chained_subcommands: Vec::new(),
            overloads: overloads
                .iter()
                .map(|params| CommandOverload {
                    chaining: false,
                    params: params.split_whitespace().map(param).collect(),
                })
                .collect(),
        })
        .collect()
});

fn param(text: &str) -> CommandParam {
    let (text, optional) = text
        .strip_prefix('?')
        .map_or((text, false), |text| (text, true));
    let (name, kind) = text.split_once(':').expect("name:type");
    CommandParam {
        name: name.into(),
        kind: kind.parse().expect("a parameter type"),
        optional,
        options: 0,
    }
}
