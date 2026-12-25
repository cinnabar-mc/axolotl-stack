//! `/packstack <server|client> [verbose] [exclude-vanilla]`.
//!
//! Measured on BDS 1.26.51 (`tools/bds-sweep/command_probe.py`,
//! `testdata/bds-command-probe.json`), a dedicated server without added
//! packs: one success message per pack, `<name> (<version>)\n`, and with
//! `verbose` a block per pack (`Pack Name`, `UUID`, `Type`, `Version`, each
//! on its own line, then a blank line). Without `verbose` a pack listed in
//! several versions (BDS's vanilla server pack, once per base game version)
//! appears once, with its first version. Every pack in both stacks is
//! vanilla, so `exclude-vanilla` answers `No packs found`.
//!
//! unastar lists BDS's stacks ([`unastar_data::pack_stack`]) below the packs of
//! its world ([`ActivePacks`]), which are the ones `exclude-vanilla` leaves.
//! That they come first is [INFERENCE]: the captured server had none, and its
//! stacks list what overrides first.

use crate::command::prelude::*;
use unastar_data::pack_stack::Pack;

/// A pack of the world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivePack {
    /// As its manifest has it: often a translation key.
    pub name: String,
    pub uuid: String,
    pub version: String,
}

/// The packs the world adds to the vanilla ones, topmost first.
#[derive(bevy_ecs::prelude::Resource, Debug, Clone, Default)]
pub struct ActivePacks {
    /// The resource packs, which every client is offered.
    pub client: Vec<ActivePack>,
}

arg_enum! {
    /// Captured `stackType`.
    pub enum StackType in "stackType" {
        Server = "server",
        Client = "client",
    }
}

overloads! {
    pub enum PackStackArgs for "packstack" {
        0 => List {
            stack: StackType = "stackType",
            verbose: Option<EnumValue>,
            exclude_vanilla: Option<EnumValue> = "exclude-vanilla",
        },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: PackStackArgs) -> CommandResult {
    let PackStackArgs::List {
        stack,
        verbose,
        exclude_vanilla,
    } = args;
    let own: Vec<Pack> = match stack {
        StackType::Server => Vec::new(),
        StackType::Client => ctx
            .world
            .get_resource::<ActivePacks>()
            .map(|active| active.client.iter().map(resources).collect())
            .unwrap_or_default(),
    };
    if exclude_vanilla.is_some() && own.is_empty() {
        return success!("No packs found");
    }
    let stacks = unastar_data::pack_stack::vanilla();
    let vanilla: &[Pack] = match stack {
        _ if exclude_vanilla.is_some() => &[],
        StackType::Server => &stacks.server,
        StackType::Client => &stacks.client,
    };
    let packs = own.iter().chain(vanilla);
    let mut output = CommandOutput::default();
    if verbose.is_some() {
        for pack in packs {
            output.add_success(verbose_line(pack), vec![]);
        }
    } else {
        let mut seen: Vec<&str> = Vec::new();
        for pack in packs {
            if seen.contains(&pack.uuid.as_str()) {
                continue;
            }
            seen.push(&pack.uuid);
            output.add_success(format!("{} ({})\n", pack.name, pack.version), vec![]);
        }
    }
    Ok(output)
}

/// How the list writes a resource pack of the world.
fn resources(pack: &ActivePack) -> Pack {
    Pack {
        name: pack.name.clone(),
        uuid: pack.uuid.clone(),
        kind: "Resources".into(),
        version: pack.version.clone(),
    }
}

fn verbose_line(pack: &Pack) -> String {
    format!(
        "Pack Name: {}\n  UUID: {}\n  Type: {}\n  Version: {}\n\n",
        pack.name, pack.uuid, pack.kind, pack.version
    )
}

#[cfg(test)]
mod tests {
    use crate::command::exec::evidence::console_records;
    use crate::command::exec::probe::{Probe, captured_console, captured_player};
    use crate::command::{CommandSource, execute};

    #[test]
    fn packstack_answers_like_bds() {
        let mut probe = Probe::new();
        for command in [
            "packstack resource",
            "packstack server",
            "packstack client",
            "packstack server verbose",
            "packstack server verbose exclude-vanilla",
        ] {
            let output = execute(probe.h.world(), CommandSource::server(), command);
            assert_eq!(
                console_records(&output),
                captured_console(command),
                "{command}"
            );
        }
        let player = probe.player();
        for command in ["/packstack server", "/packstack client verbose"] {
            let output = probe.h.run(player, command);
            assert_eq!(output.messages, captured_player(command), "{command}");
            assert_eq!(output.success_count, output.messages.len() as u32);
        }
    }

    #[test]
    fn packs_of_the_world_are_listed_above_the_vanilla_ones() {
        let mut probe = Probe::new();
        let lines = |probe: &mut Probe, command: &str| -> Vec<String> {
            let output = execute(probe.h.world(), CommandSource::server(), command);
            output
                .messages
                .iter()
                .map(|line| line.key.clone())
                .collect()
        };
        let vanilla = lines(&mut probe, "packstack client");
        probe.h.world().insert_resource(super::ActivePacks {
            client: vec![super::ActivePack {
                name: "Ours".into(),
                uuid: "11111111-1111-4111-8111-111111111111".into(),
                version: "1.2.3".into(),
            }],
        });
        let ours = vec!["Ours (1.2.3)\n".to_owned()];
        let with_ours = lines(&mut probe, "packstack client");
        assert_eq!(with_ours, [ours.clone(), vanilla].concat());
        let only = lines(&mut probe, "packstack client verbose exclude-vanilla");
        let verbose = "Pack Name: Ours\n  UUID: 11111111-1111-4111-8111-111111111111\n  \
                       Type: Resources\n  Version: 1.2.3\n\n";
        assert_eq!(only, [verbose]);
        let server = lines(&mut probe, "packstack server verbose exclude-vanilla");
        assert_eq!(server, ["No packs found"]);
    }
}
