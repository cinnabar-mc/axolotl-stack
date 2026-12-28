//! The command syntax every player is sent, and the index the parser uses.
//!
//! Both come from `unastar_data::commands::vanilla()`, the captured BDS 1.26.51
//! `AvailableCommandsPacket`. The packet is rebuilt from that data once and is
//! byte-identical to the capture (see the tests); BDS sends the same packet to
//! members and operators and the client hides what the player's command
//! permission does not allow. A server lists one command of ours behind BDS's
//! ([`CommandSchema::with_names`]).

use jolyne::valentine::AvailableCommandsPacket;
use jolyne::valentine::types::{
    AvailableCommandsPacketPayloadChainedSubcommandData,
    AvailableCommandsPacketPayloadChainedSubcommandRelationship,
    AvailableCommandsPacketPayloadCommandData, AvailableCommandsPacketPayloadConstrainedValueData,
    AvailableCommandsPacketPayloadEnumData, AvailableCommandsPacketPayloadOverloadData,
    AvailableCommandsPacketPayloadParamData, AvailableCommandsPacketPayloadSoftEnumData,
};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use unastar_data::commands::{
    BasicType, CommandDefinition, CommandEnum, CommandOverload, CommandParam, CommandPermission,
    CommandsArtifact, ParamKind, SYMBOL_CHAINED, SYMBOL_ENUM, SYMBOL_POSTFIX, SYMBOL_SOFT_ENUM,
    SYMBOL_VALID,
};

/// Frozen command syntax: the cached join packet plus lookup tables.
pub struct CommandSchema {
    syntax: &'static CommandsArtifact,
    packet: Arc<AvailableCommandsPacket>,
    /// Lowercase command names and aliases → definition.
    by_name: HashMap<String, &'static CommandDefinition>,
    /// Enum name → lowercase value → canonical value.
    enums: HashMap<&'static str, HashMap<String, &'static str>>,
}

impl std::fmt::Debug for CommandSchema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandSchema")
            .field("commands", &self.syntax.commands.len())
            .finish_non_exhaustive()
    }
}

/// `/help` (`/?`): BDS runs it although `AvailableCommands` does not list it
/// (the client offers it on its own). Its aliases are the captured
/// `helpCommandAliases` enum; its two overloads are the ones BDS's own help
/// lists for it (`/help <page: int>`, `/help [command: CommandName]`), over the
/// captured `CommandName` enum.
static HELP: LazyLock<CommandDefinition> = LazyLock::new(|| {
    let param = |name: &str, kind: ParamKind, optional| CommandParam {
        name: name.into(),
        kind,
        optional,
        options: 0,
    };
    CommandDefinition {
        name: "help".into(),
        description: "commands.help.description".into(),
        flags: 0,
        permission: CommandPermission::Any,
        aliases: Some("helpCommandAliases".into()),
        chained_subcommands: Vec::new(),
        overloads: vec![
            CommandOverload {
                chaining: false,
                params: vec![param("page", ParamKind::Basic(BasicType::Int), false)],
            },
            CommandOverload {
                chaining: false,
                params: vec![param(
                    "command",
                    ParamKind::Enum("CommandName".into()),
                    true,
                )],
            },
        ],
    }
});

/// Adds `/speed` (`exec::speed`), which is ours and no command of BDS, behind the captured
/// ones: without it the packet is BDS's.
fn add_speed(syntax: &mut CommandsArtifact) {
    let overload = |name: &str, kind, optional| CommandOverload {
        chaining: false,
        params: vec![CommandParam {
            name: name.into(),
            kind,
            optional,
            options: 0,
        }],
    };
    let reset = CommandEnum {
        name: "SpeedReset".into(),
        // A captured value, which other commands take too.
        values: vec!["reset".into()],
    };
    syntax.commands.push(CommandDefinition {
        name: "speed".into(),
        description: "Scales how fast you walk and fly; reset restores it".into(),
        flags: 0,
        permission: CommandPermission::GameDirectors,
        aliases: None,
        chained_subcommands: Vec::new(),
        overloads: vec![
            overload("reset", ParamKind::Enum(reset.name.clone()), false),
            overload("multiplier", ParamKind::Basic(BasicType::Float), true),
        ],
    });
    syntax.enums.push(reset);
}

impl CommandSchema {
    /// The vanilla BDS 1.26.51 syntax.
    pub fn vanilla() -> Self {
        Self::new(unastar_data::commands::vanilla())
    }

    /// The syntax a server offers: the vanilla one and `/speed`, in which commands
    /// take these items, entities and blocks of packs too. Their full names only:
    /// whether BDS also lists them without the namespace is not measured. The syntax
    /// is kept for the rest of the process, as the vanilla one is.
    pub fn with_names(
        items: &[String],
        entities: &[String],
        blocks: &[String],
        cameras: &[String],
    ) -> Self {
        let mut syntax = unastar_data::commands::vanilla().clone();
        add_speed(&mut syntax);
        let presets = syntax
            .soft_enums
            .iter_mut()
            .find(|known| known.name == "CameraPresets");
        let presets = presets.expect("a captured soft enum");
        presets.values.extend(cameras.iter().cloned());
        for (list, names) in [
            ("Item", items),
            ("Block", blocks),
            ("EntityType", entities),
            ("EntityTypeSelector", entities),
        ] {
            let list = syntax.enums.iter_mut().find(|known| known.name == list);
            let list = list.expect("a captured enum");
            list.values.extend(names.iter().cloned());
        }
        // Each value once: a block's item has the block's name.
        let mut names: Vec<&String> = items.iter().chain(entities).chain(blocks).collect();
        names.sort_unstable();
        names.dedup();
        syntax.enum_values.extend(names.into_iter().cloned());
        Self::new(Box::leak(Box::new(syntax)))
    }

    pub fn new(syntax: &'static CommandsArtifact) -> Self {
        let mut by_name = HashMap::new();
        for command in syntax.commands.iter().chain([&*HELP]) {
            by_name.insert(command.name.to_ascii_lowercase(), command);
            if let Some(aliases) = &command.aliases {
                let aliases = syntax.enum_named(aliases).expect("validated alias enum");
                for alias in &aliases.values {
                    by_name.entry(alias.to_ascii_lowercase()).or_insert(command);
                }
            }
        }
        let enums = syntax
            .enums
            .iter()
            .map(|e| (e.name.as_str(), lowercase_index(e)))
            .collect();
        Self {
            syntax,
            packet: Arc::new(build_packet(syntax)),
            by_name,
            enums,
        }
    }

    pub fn syntax(&self) -> &'static CommandsArtifact {
        self.syntax
    }

    /// The join packet; clone the `Arc` contents per send.
    pub fn packet(&self) -> &AvailableCommandsPacket {
        &self.packet
    }

    /// Looks up a command by name or alias, case-insensitively, including
    /// commands BDS runs without advertising them (`/help`).
    pub fn command(&self, name: &str) -> Option<&'static CommandDefinition> {
        self.by_name.get(&name.to_ascii_lowercase()).copied()
    }

    /// Every command [`Self::command`] finds, each once, by name: those that are not
    /// advertised too.
    #[cfg(test)]
    pub fn commands(&self) -> Vec<&'static CommandDefinition> {
        let mut commands: Vec<_> = self.by_name.values().copied().collect();
        commands.sort_unstable_by_key(|command| command.name.as_str());
        commands.dedup_by_key(|command| command.name.as_str());
        commands
    }

    /// The names a command is known by: its name, then its other aliases.
    pub fn names(&self, command: &CommandDefinition) -> Vec<&'static str> {
        let mut names = Vec::new();
        if let Some(aliases) = command
            .aliases
            .as_ref()
            .and_then(|a| self.syntax.enum_named(a))
        {
            names.extend(aliases.values.iter().map(String::as_str));
        }
        names
    }

    /// Matches `value` against an enum case-insensitively, returning BDS's spelling.
    pub fn enum_value(&self, enum_name: &str, value: &str) -> Option<&'static str> {
        self.enums
            .get(enum_name)?
            .get(&value.to_ascii_lowercase())
            .copied()
    }
}

fn lowercase_index(e: &'static CommandEnum) -> HashMap<String, &'static str> {
    e.values
        .iter()
        .map(|value| (value.to_ascii_lowercase(), value.as_str()))
        .collect()
}

fn index_of<'a>(names: impl IntoIterator<Item = &'a String>) -> HashMap<&'a str, u32> {
    names
        .into_iter()
        .enumerate()
        .map(|(index, name)| (name.as_str(), index as u32))
        .collect()
}

/// Rebuilds the packet: every name in the artefact maps back to its packet index.
fn build_packet(syntax: &CommandsArtifact) -> AvailableCommandsPacket {
    let values = index_of(&syntax.enum_values);
    let enums = index_of(syntax.enums.iter().map(|e| &e.name));
    let soft_enums = index_of(syntax.soft_enums.iter().map(|e| &e.name));
    let postfixes = index_of(&syntax.postfixes);
    let chained = index_of(syntax.chained_subcommands.iter().map(|c| &c.name));
    let chained_values = index_of(&syntax.chained_subcommand_values);
    let symbol = |kind: &ParamKind| -> u32 {
        match kind {
            ParamKind::Basic(basic) => SYMBOL_VALID | basic.symbol(),
            ParamKind::Enum(name) => SYMBOL_VALID | SYMBOL_ENUM | enums[name.as_str()],
            ParamKind::SoftEnum(name) => {
                SYMBOL_VALID | SYMBOL_SOFT_ENUM | soft_enums[name.as_str()]
            }
            ParamKind::Postfix(postfix) => SYMBOL_POSTFIX | postfixes[postfix.as_str()],
            ParamKind::Chained(name) => SYMBOL_VALID | SYMBOL_CHAINED | chained[name.as_str()],
        }
    };
    let strings = |list: &[String]| list.iter().map(|s| s.as_str().into()).collect::<Vec<_>>();

    AvailableCommandsPacket {
        enum_values: strings(&syntax.enum_values),
        chained_subcommand_values: strings(&syntax.chained_subcommand_values),
        post_fixes: strings(&syntax.postfixes),
        enum_data: syntax
            .enums
            .iter()
            .map(|e| AvailableCommandsPacketPayloadEnumData {
                name: e.name.as_str().into(),
                values: e.values.iter().map(|v| values[v.as_str()]).collect(),
            })
            .collect(),
        chained_subcommand_data: syntax
            .chained_subcommands
            .iter()
            .map(|c| AvailableCommandsPacketPayloadChainedSubcommandData {
                name: c.name.as_str().into(),
                sub_commandvalues: c
                    .values
                    .iter()
                    .map(
                        |v| AvailableCommandsPacketPayloadChainedSubcommandRelationship {
                            sub_command_first_value: chained_values[v.value.as_str()],
                            sub_command_second_value: enums[v.enum_name.as_str()],
                        },
                    )
                    .collect(),
            })
            .collect(),
        commands: syntax
            .commands
            .iter()
            .map(|c| AvailableCommandsPacketPayloadCommandData {
                name: c.name.as_str().into(),
                description: c.description.as_str().into(),
                flags: c.flags,
                permission_level: c.permission.as_str().into(),
                alias_enum: c
                    .aliases
                    .as_ref()
                    .map_or(-1, |name| enums[name.as_str()] as i32),
                command_data_chained_subcommand_indexes: c
                    .chained_subcommands
                    .iter()
                    .map(|name| chained[name.as_str()])
                    .collect(),
                overloads: c
                    .overloads
                    .iter()
                    .map(|o| AvailableCommandsPacketPayloadOverloadData {
                        is_chaining: o.chaining,
                        parameter_data: o
                            .params
                            .iter()
                            .map(|p| AvailableCommandsPacketPayloadParamData {
                                name: p.name.as_str().into(),
                                parse_symbol: symbol(&p.kind),
                                is_optional: p.optional,
                                options: p.options,
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect(),
        soft_enums: syntax
            .soft_enums
            .iter()
            .map(|e| AvailableCommandsPacketPayloadSoftEnumData {
                enum_name: e.name.as_str().into(),
                enum_options: strings(&e.values),
            })
            .collect(),
        constraints: syntax
            .constraints
            .iter()
            .map(|c| AvailableCommandsPacketPayloadConstrainedValueData {
                enum_value_symbol: values[c.value.as_str()],
                enum_symbol: enums[c.enum_name.as_str()],
                constraint_indices: c.constraints.clone(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jolyne::valentine::bedrock::codec::BedrockCodec;
    use sha2::{Digest, Sha256};

    /// `AvailableCommandsPacket` id; the capture files are header + payload.
    const PACKET_ID: u8 = 76;

    fn packet_bytes(packet: &AvailableCommandsPacket) -> Vec<u8> {
        let mut bytes = vec![PACKET_ID];
        packet.encode(&mut bytes).expect("encode");
        bytes
    }

    /// The SHA-256 the committed bds-extractor manifest records for a capture.
    fn recorded_sha256(permission: &str) -> String {
        let path = format!(
            "{}/../bds-extractor/captures/1.26.51/{permission}/manifest.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let wanted = format!("commands/{permission}.bin");
        manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["path"] == wanted.as_str())
            .and_then(|entry| entry["sha256"].as_str())
            .unwrap()
            .to_owned()
    }

    #[test]
    fn join_packet_is_byte_identical_to_the_bds_capture_for_member_and_operator() {
        let schema = CommandSchema::vanilla();
        let bytes = packet_bytes(schema.packet());
        let ours = format!("{:x}", Sha256::digest(&bytes));
        for permission in ["member", "operator"] {
            assert_eq!(
                ours,
                recorded_sha256(permission),
                "{permission} AvailableCommands differs from the BDS capture"
            );
        }
        // With the shared capture cache present, also compare the bytes so a
        // regression reports where they first differ.
        let cache = std::path::Path::new(
            "C:/Users/jvigu/orca/bds-runtime/captures/1.26.51/20261025T172246Z/operator/commands/operator.bin",
        );
        if let Ok(capture) = std::fs::read(cache) {
            let first_difference = bytes.iter().zip(&capture).position(|(a, b)| a != b);
            assert_eq!(first_difference, None);
            assert_eq!(bytes.len(), capture.len());
        }
    }

    /// What a server without packs offers besides BDS's commands is `/speed`, behind them.
    #[test]
    fn a_server_offers_bds_commands_and_speed() {
        let mut offered = CommandSchema::with_names(&[], &[], &[], &[])
            .packet()
            .clone();
        let speed = offered.commands.pop().unwrap();
        assert_eq!(&*speed.name, "speed");
        assert_eq!(&*speed.permission_level, "gamedirectors");
        let names: Vec<_> = speed
            .overloads
            .iter()
            .map(|overload| &*overload.parameter_data[0].name)
            .collect();
        assert_eq!(names, ["reset", "multiplier"]);
        let reset = offered.enum_data.pop().unwrap();
        assert_eq!(&*reset.name, "SpeedReset");
        let [value] = reset.values[..] else {
            panic!("one value: {reset:?}")
        };
        assert_eq!(&*offered.enum_values[value as usize], "reset");
        assert_eq!(
            packet_bytes(&offered),
            packet_bytes(CommandSchema::vanilla().packet())
        );
    }

    #[test]
    fn names_and_aliases_resolve_case_insensitively() {
        let schema = CommandSchema::vanilla();
        assert_eq!(schema.command("TP").unwrap().name, "teleport");
        assert_eq!(schema.command("msg").unwrap().name, "tell");
        assert_eq!(schema.command("w").unwrap().name, "tell");
        assert_eq!(schema.command("whitelist").unwrap().name, "allowlist");
        // `/help` runs (as `/?` too) but is not advertised.
        assert_eq!(schema.command("?").unwrap().name, "help");
        assert!(!schema.packet().commands.iter().any(|c| &*c.name == "help"));
        assert!(schema.command("defaultgamemode").is_none());
        assert_eq!(schema.enum_value("GameMode", "Creative"), Some("creative"));
        assert_eq!(
            schema.enum_value("Item", "minecraft:WHEAT"),
            Some("minecraft:wheat")
        );
        assert_eq!(schema.enum_value("GameMode", "hardcore"), None);
    }
}
