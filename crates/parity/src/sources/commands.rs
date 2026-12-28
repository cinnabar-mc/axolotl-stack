//! Command rows: every command BDS 1.26.51 advertises in its
//! `AvailableCommands` packet, from the commands lane's decoded capture
//! `crates/unastar-data/output/available_commands.json`, and every command it only names.
//!
//! The packet's enum `CommandName` has names no command of the packet has. They are the
//! family `hidden`: BDS runs them without advertising them
//! (`tools/bds-sweep/hidden_commands.py`). `help` is left out, which clients offer on their own.
//!
//! Only the command list is read here; the full syntax stays in the artifact
//! and its loader. The family is the command's permission level.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Context as _;
use serde::Deserialize;

use crate::catalog::Row;

pub const ARTIFACT: &str = "crates/unastar-data/output/available_commands.json";

#[derive(Deserialize)]
struct Artifact {
    bds_version: String,
    commands: Vec<Command>,
    enums: Vec<Enum>,
}

#[derive(Deserialize)]
struct Enum {
    name: String,
    values: Vec<String>,
}

#[derive(Deserialize)]
struct Command {
    name: String,
    permission: String,
    aliases: Option<String>,
}

/// The aliases of `/help`, its name among them.
const HELP: &str = "helpCommandAliases";

impl Artifact {
    fn values(&self, name: &str) -> anyhow::Result<&[String]> {
        let found = self.enums.iter().find(|known| known.name == name);
        let found = found.with_context(|| format!("{ARTIFACT} has no enum {name}"))?;
        Ok(&found.values)
    }

    /// The names of commands that no advertised command has.
    fn hidden(&self) -> anyhow::Result<Vec<String>> {
        let mut known: BTreeSet<&str> = self.commands.iter().map(|c| c.name.as_str()).collect();
        for aliases in self.commands.iter().filter_map(|c| c.aliases.as_deref()) {
            known.extend(self.values(aliases)?.iter().map(String::as_str));
        }
        known.extend(self.values(HELP)?.iter().map(String::as_str));
        let names = self.values("CommandName")?.iter();
        Ok(names
            .filter(|name| !known.contains(name.as_str()))
            .cloned()
            .collect())
    }
}

pub fn rows(root: &Path) -> anyhow::Result<Vec<Row>> {
    let path = root.join(ARTIFACT);
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let artifact: Artifact =
        serde_json::from_slice(&bytes).with_context(|| format!("decoding {}", path.display()))?;
    anyhow::ensure!(
        artifact.bds_version == "1.26.51",
        "{ARTIFACT} is BDS {}, the catalog targets 1.26.51",
        artifact.bds_version
    );
    let hidden = artifact.hidden()?;
    Ok(artifact
        .commands
        .into_iter()
        .map(|command| Row::new(command.name, command.permission))
        .chain(hidden.into_iter().map(|name| Row::new(name, "hidden")))
        .collect())
}
