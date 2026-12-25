//! `/op <player>`, `/deop <player>` and `/permission list|reload|set`.
//!
//! All are `admin` commands: BDS answers an operator typing them with
//! `commands.generic.error.permissions` (measured), so in practice only the
//! console runs them. `/op` and `/deop` grant or revoke `Operator` on
//! online players, tell the player (`commands.op.message`), resend its
//! abilities to everyone and answer `commands.op.success` /
//! `commands.deop.success` (or `.failed` when there is nothing to change).
//!
//! Persistence copies BDS (measured, and its own documentation): a player
//! signed in with an XUID keeps its level in `permissions.json`
//! (`[{"permission": "operator", "xuid": "…"}]`, read again at start and by
//! `/permission reload`); for a player without one BDS logs `Missing id,
//! won't persist permissions on disk.` and the change lasts until the
//! server stops (the [`OperatorList`] keeps it for rejoins).

use crate::command::prelude::*;
use crate::dimension::ActorRef;
use crate::entity::components::{Player, PlayerSession};
use crate::server::game::client_packets::permissions::{
    Ability, Access, access_of, announce_abilities, set_access,
};
use bevy_ecs::prelude::{Resource, With};
use jolyne::valentine::types::EnumsPlayerPermissionLevel;

/// One `permissions.json` entry, in BDS's field order. A level other than
/// `visitor`, `member` or `operator` fails the file's load.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PermissionEntry {
    pub permission: PermissionLevel,
    pub xuid: String,
}

/// What BDS logs when it cannot persist a level (no XUID).
const NOT_PERSISTED: &str = "Missing id, won't persist permissions on disk.";

/// Who is an operator: names (ASCII case-insensitive) or XUIDs, initialized
/// from the config's `operators` and changed by `/op` and `/deop` for the
/// session, and the levels `permissions.json` stores by XUID, which decide
/// for the players they list. Joining players are granted `Operator` when
/// the list says so.
#[derive(Resource, Debug, Clone, Default)]
pub struct OperatorList {
    entries: Vec<String>,
    /// Names of the visitors without an XUID, for the session.
    visitors: Vec<String>,
    permissions: Vec<PermissionEntry>,
}

impl OperatorList {
    pub fn new(entries: Vec<String>) -> Self {
        Self {
            entries,
            visitors: Vec::new(),
            permissions: Vec::new(),
        }
    }

    /// Reads `permissions.json` from the server files (empty when missing);
    /// a damaged file leaves the permissions as they were.
    pub fn load_permissions(
        &mut self,
        files: &super::admin::ServerFiles,
    ) -> Result<(), super::admin::ServerFileError> {
        self.permissions = files.read_json("permissions.json")?;
        Ok(())
    }

    fn save_permissions(&self, files: &super::admin::ServerFiles) {
        if let Some(path) = files.path("permissions.json") {
            super::admin::write_json(&path, &self.permissions);
        }
    }

    /// The level `permissions.json` stores for an XUID.
    fn stored(&self, xuid: Option<&str>) -> Option<PermissionLevel> {
        let xuid = xuid?;
        self.permissions
            .iter()
            .find(|entry| entry.xuid == xuid)
            .map(|entry| entry.permission)
    }

    /// Stores a level for an XUID (replacing an earlier one).
    fn store(&mut self, xuid: &str, level: PermissionLevel) {
        self.permissions.retain(|entry| entry.xuid != xuid);
        self.permissions.push(PermissionEntry {
            permission: level,
            xuid: xuid.to_owned(),
        });
    }

    /// The player's level: the one `permissions.json` lists, else operator
    /// or visitor when an entry names it, else member.
    pub fn level(&self, name: &str, xuid: Option<&str>) -> PermissionLevel {
        let named = |list: &[String]| list.iter().any(|entry| matches(entry, name, xuid));
        match self.stored(xuid) {
            Some(level) => level,
            None if named(&self.entries) => PermissionLevel::Operator,
            None if named(&self.visitors) => PermissionLevel::Visitor,
            None => PermissionLevel::Member,
        }
    }

    /// Remembers the level of a player without an XUID until the server
    /// stops.
    fn remember(&mut self, name: &str, level: PermissionLevel) {
        for list in [&mut self.entries, &mut self.visitors] {
            list.retain(|entry| !matches(entry, name, None));
        }
        match level {
            PermissionLevel::Operator => self.entries.push(name.to_owned()),
            PermissionLevel::Visitor => self.visitors.push(name.to_owned()),
            PermissionLevel::Member => {}
        }
    }
}

fn matches(entry: &str, name: &str, xuid: Option<&str>) -> bool {
    !entry.is_empty() && (entry.eq_ignore_ascii_case(name) || xuid == Some(entry))
}

overloads! {
    pub enum OpArgs for "op" {
        0 => Op { player: Target },
    }
}

overloads! {
    pub enum DeopArgs for "deop" {
        0 => Deop { player: Target },
    }
}

pub fn run_op(ctx: &mut CommandContext<'_>, args: OpArgs) -> CommandResult {
    let OpArgs::Op { player } = args;
    change(ctx, &player, true)
}

pub fn run_deop(ctx: &mut CommandContext<'_>, args: DeopArgs) -> CommandResult {
    let DeopArgs::Deop { player } = args;
    change(ctx, &player, false)
}

fn change(ctx: &mut CommandContext<'_>, target: &Target, grant: bool) -> CommandResult {
    let key_prefix = if grant {
        "commands.op"
    } else {
        "commands.deop"
    };
    let players = ctx.players(Some(target))?;
    let mut output = CommandOutput::default();
    for player in players {
        let name = ctx.name(player);
        // A custom player who may run operator commands is no operator yet, and
        // has something to lose.
        let access = access_of(ctx.world, player);
        let nothing_to_do = if grant {
            access.level == EnumsPlayerPermissionLevel::Operator
        } else {
            !access.has(Ability::OperatorCommands)
        };
        if nothing_to_do {
            output.add_failure(format!("{key_prefix}.failed"), vec![name]);
            continue;
        }
        set_level(ctx, player, PermissionLevel::from_operator(grant));
        // Measured: the target is told before the answer. [INFERENCE] The
        // lang's line to the target, sent as BDS sends its other target
        // messages; BDS sends it before the abilities.
        ctx.notify(player, &format!("{key_prefix}.message"), vec![]);
        announce_abilities(ctx.world, player);
        output.add_success(format!("{key_prefix}.success"), vec![name]);
    }
    if output.is_success() {
        Ok(output)
    } else {
        Err(output)
    }
}

/// [`give_level`], telling the console when the level cannot be kept.
fn set_level(ctx: &mut CommandContext<'_>, player: Entity, level: PermissionLevel) {
    if !give_level(ctx.world, player, level) {
        ctx.console_note(true, NOT_PERSISTED);
    }
}

/// Gives `player` a level: what it may do now, and the persisted or session
/// level it rejoins with. The caller resends its abilities. Whether the level
/// outlives the server (only a player with an XUID's does).
pub(crate) fn give_level(world: &mut World, player: Entity, level: PermissionLevel) -> bool {
    let name = crate::command::context::entity_name(world, player);
    let xuid = world
        .get::<PlayerSession>(player)
        .and_then(|s| s.xuid.clone())
        .filter(|xuid| !xuid.is_empty());
    let files = super::admin::server_files(world);
    let mut list = world.get_resource_or_insert_with(OperatorList::default);
    match &xuid {
        Some(xuid) => {
            list.store(xuid, level);
            list.save_permissions(&files);
        }
        None => list.remember(&name, level),
    }
    set_access(world, player, level.into());
    xuid.is_some()
}

arg_enum! {
    /// Captured `PermissionsAction`.
    pub enum PermissionsAction in "PermissionsAction" {
        Set = "set",
        List = "list",
        Reload = "reload",
    }
}

arg_enum! {
    /// A player's permission level: the captured `PermissionLevel` of
    /// `/permission set`, and the level `permissions.json` stores.
    pub enum PermissionLevel in "PermissionLevel" {
        Visitor = "visitor",
        Member = "member",
        Operator = "operator",
    }
}

impl PermissionLevel {
    /// The level `/op` (`true`) or `/deop` (`false`) leaves a player at.
    pub fn from_operator(operator: bool) -> Self {
        if operator {
            Self::Operator
        } else {
            Self::Member
        }
    }
}

impl std::fmt::Display for PermissionLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.spelling())
    }
}

/// A spelling that is not a permission level.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown permission level `{0}`")]
pub struct UnknownPermissionLevel(String);

impl std::str::FromStr for PermissionLevel {
    type Err = UnknownPermissionLevel;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        <Self as ArgEnum>::from_value(text).ok_or_else(|| UnknownPermissionLevel(text.to_owned()))
    }
}

impl serde::Serialize for PermissionLevel {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.spelling())
    }
}

impl<'de> serde::Deserialize<'de> for PermissionLevel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// The command level a player at this level runs: operators run
/// `gamedirectors` commands, everyone else `any`.
impl From<PermissionLevel> for unastar_data::commands::CommandPermission {
    fn from(level: PermissionLevel) -> Self {
        match level {
            PermissionLevel::Operator => Self::GameDirectors,
            PermissionLevel::Visitor | PermissionLevel::Member => Self::Any,
        }
    }
}

impl From<PermissionLevel> for jolyne::valentine::types::EnumsCommandPermissionLevel {
    fn from(level: PermissionLevel) -> Self {
        match level {
            PermissionLevel::Operator => Self::Gamedirectors,
            PermissionLevel::Visitor | PermissionLevel::Member => Self::Any,
        }
    }
}

impl From<PermissionLevel> for jolyne::valentine::types::EnumsPlayerPermissionLevel {
    fn from(level: PermissionLevel) -> Self {
        match level {
            PermissionLevel::Visitor => Self::Visitor,
            PermissionLevel::Member => Self::Member,
            PermissionLevel::Operator => Self::Operator,
        }
    }
}

overloads! {
    pub enum PermissionArgs for "permission" {
        0 => Action { action: PermissionsAction },
        1 => Player {
            action: PermissionsAction,
            player: Target,
            permission: Option<PermissionLevel>,
        },
    }
}

pub fn run_permission(ctx: &mut CommandContext<'_>, args: PermissionArgs) -> CommandResult {
    let (action, target, level) = match args {
        PermissionArgs::Action { action } => (action, None, None),
        PermissionArgs::Player {
            action,
            player,
            permission,
        } => (action, Some(player), permission),
    };
    match action {
        PermissionsAction::List => {
            let list = ctx.world.get_resource_or_insert_with(OperatorList::default);
            let permissions = serde_json::to_value(&list.permissions).unwrap_or_default();
            let mut output = CommandOutput::success(
                super::admin::data_set(serde_json::json!({"command": "ops", "result": []})),
                vec![],
            );
            output.add_success(
                super::admin::data_set(
                    serde_json::json!({"command": "permissions", "result": permissions}),
                ),
                vec![],
            );
            Ok(output)
        }
        PermissionsAction::Reload => {
            let files = super::admin::server_files(ctx.world);
            ctx.world
                .get_resource_or_insert_with(OperatorList::default)
                .load_permissions(&files)
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "permissions reload kept the current permissions");
                });
            // Every online player's level again: the file decides for the
            // players it lists, the others keep theirs.
            let mut players: Vec<(ActorRef, Option<String>)> = Vec::new();
            for world in crate::dimension::worlds(ctx.world) {
                if let Some(mut query) =
                    world.try_query_filtered::<(Entity, &PlayerSession), With<Player>>()
                {
                    players.extend(query.iter(world).map(|(player, session)| {
                        (ActorRef::of(world, player), session.xuid.clone())
                    }));
                }
            }
            for (player, xuid) in players {
                player.within(ctx.world, |world, player| {
                    let stored = world
                        .resource::<OperatorList>()
                        .stored(xuid.as_deref())
                        .map(Access::from);
                    let access = stored.unwrap_or_else(|| access_of(world, player));
                    set_access(world, player, access);
                    announce_abilities(world, player);
                });
            }
            let mut output = CommandOutput::success("commands.ops.reloaded", vec![]);
            output.add_success("commands.permissions.reloaded", vec![]);
            Ok(output)
        }
        PermissionsAction::Set => {
            let Some(target) = target else {
                return Err(CommandOutput::no_targets());
            };
            let players = ctx.players(Some(&target))?;
            if let Some(level) = level {
                for player in players {
                    set_level(ctx, player, level);
                    announce_abilities(ctx.world, player);
                }
            }
            // Measured: without an XUID only the not-persisted line prints;
            // [INFERENCE] nothing else is printed with one either.
            Ok(CommandOutput::default())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::command::{CommandSource, Operator, execute};
    use crate::server::PlayerSpawnData;
    use jolyne::valentine::McpePacketData;
    use jolyne::valentine::types::EnumsCommandPermissionLevel;

    fn console(h: &mut Harness, line: &str) -> CommandOutput {
        execute(h.world(), CommandSource::server(), line)
    }

    fn abilities(h: &mut Harness, player: Entity) -> Vec<EnumsCommandPermissionLevel> {
        h.sent(player)
            .into_iter()
            .filter_map(|p| match p {
                McpePacketData::UpdateAbilitiesPacket(p) => Some(p.data.command_permissions),
                _ => None,
            })
            .collect()
    }

    /// A `permissions.json` level is one of the three; anything else fails
    /// the file's load (which keeps the permissions as they were).
    #[test]
    fn permission_levels_read_and_write_their_spelling() {
        let entry: PermissionEntry =
            serde_json::from_str(r#"{"permission":"member","xuid":"1"}"#).unwrap();
        assert_eq!(entry.permission, PermissionLevel::Member);
        assert_eq!(
            serde_json::to_string(&entry).unwrap(),
            r#"{"permission":"member","xuid":"1"}"#
        );
        assert!(
            serde_json::from_str::<PermissionEntry>(r#"{"permission":"admin","xuid":"1"}"#)
                .is_err()
        );
        assert_eq!("operator".parse(), Ok(PermissionLevel::Operator));
        assert_eq!(PermissionLevel::Visitor.to_string(), "visitor");
    }

    #[test]
    fn operators_cannot_op_like_bds() {
        let mut h = Harness::new();
        let alice = h.player("Alice", true);
        assert_eq!(
            h.run(alice, "/op NoSuchPlayer"),
            CommandOutput::failure("commands.generic.error.permissions", vec!["op".into()])
        );
        assert_eq!(
            h.run(alice, "/deop NoSuchPlayer"),
            CommandOutput::failure("commands.generic.error.permissions", vec!["deop".into()])
        );
    }

    #[test]
    fn console_ops_and_deops_online_players() {
        let mut h = Harness::new();
        let bob = h.player("Bob", false);

        let output = console(&mut h, "/op Bob");
        assert_eq!(
            output,
            CommandOutput::success("commands.op.success", vec!["Bob".into()])
        );
        assert!(h.world().get::<Operator>(bob).is_some());
        let sent = h.sent(bob);
        assert!(sent.iter().any(|p| matches!(p,
            McpePacketData::UpdateAbilitiesPacket(p)
                if p.data.command_permissions == EnumsCommandPermissionLevel::Gamedirectors)));
        assert!(
            sent.iter()
                .any(|p| matches!(p, McpePacketData::TextPacket(t)
            if format!("{t:?}").contains("commands.op.message")))
        );
        // Bob can now run operator commands.
        assert!(h.run(bob, "/xp 1").is_success());

        assert_eq!(
            console(&mut h, "/op Bob"),
            CommandOutput::failure("commands.op.failed", vec!["Bob".into()])
        );

        let output = console(&mut h, "/deop Bob");
        assert_eq!(
            output,
            CommandOutput::success("commands.deop.success", vec!["Bob".into()])
        );
        assert!(h.world().get::<Operator>(bob).is_none());
        assert_eq!(abilities(&mut h, bob), [EnumsCommandPermissionLevel::Any]);
        assert_eq!(
            console(&mut h, "/deop Bob"),
            CommandOutput::failure("commands.deop.failed", vec!["Bob".into()])
        );
        assert_eq!(console(&mut h, "/op Nobody"), CommandOutput::no_targets());
    }

    #[test]
    fn changes_apply_to_players_who_rejoin() {
        let mut h = Harness::new();
        h.player("Carol", false);
        assert!(console(&mut h, "/op Carol").is_success());

        let join = |h: &mut Harness, session_id: u64, name: &str| {
            let (outbound_tx, _rx) = tokio::sync::mpsc::channel(256);
            let entity = h
                .server
                .spawn_player(PlayerSpawnData {
                    session_id,
                    display_name: name.to_string(),
                    xuid: None,
                    uuid: None,
                    runtime_id: session_id as i64,
                    position: DVec3::new(0.5, 17.0, 0.5),
                    outbound_tx,
                    saved_data: None,
                    chunk_radius: 2,
                })
                .expect("a fresh player spawns");
            h.world().get::<Operator>(entity).is_some()
        };
        assert!(
            join(&mut h, 50, "carol"),
            "the op grant outlives the session"
        );
        assert!(!join(&mut h, 51, "Dave"));

        assert!(console(&mut h, "/deop Carol").is_success());
        assert!(!join(&mut h, 52, "Carol"));
    }

    /// A visitor keeps none of the member abilities, on `UpdateAbilities` and
    /// when it rejoins, until it is made a member again.
    #[test]
    fn visitors_have_no_abilities_and_stay_visitors() {
        let mut h = Harness::new();
        let gwen = h.player("Gwen", true);
        let abilities = |h: &mut Harness| {
            h.sent(gwen).into_iter().find_map(|p| match p {
                McpePacketData::UpdateAbilitiesPacket(p) => {
                    Some((p.data.player_permissions, p.data.layers[0].ability_values))
                }
                _ => None,
            })
        };
        use jolyne::valentine::types::EnumsPlayerPermissionLevel as Level;
        console(&mut h, "/permission set Gwen visitor");
        assert_eq!(abilities(&mut h), Some((Level::Visitor, 0)));
        assert!(h.world().get::<Operator>(gwen).is_none());
        let level = |h: &mut Harness| h.world().resource::<OperatorList>().level("gwen", None);
        assert_eq!(level(&mut h), PermissionLevel::Visitor);

        console(&mut h, "/permission set Gwen member");
        assert_eq!(abilities(&mut h), Some((Level::Member, 0x3F)));
        assert_eq!(level(&mut h), PermissionLevel::Member);
        console(&mut h, "/op Gwen");
        assert_eq!(abilities(&mut h), Some((Level::Operator, 0xFF)));
        assert_eq!(level(&mut h), PermissionLevel::Operator);
    }

    /// A custom player who may run operator commands is not an operator:
    /// `/op` makes it one, and `/deop` takes the commands away.
    #[test]
    fn custom_players_with_operator_commands_can_be_opped_and_deopped() {
        use crate::server::game::client_packets::permissions::OPERATOR_ABILITIES;
        for (command, level) in [
            ("/op Hugo", PermissionLevel::Operator),
            ("/deop Hugo", PermissionLevel::Member),
        ] {
            let mut h = Harness::new();
            let hugo = h.player("Hugo", false);
            set_access(h.world(), hugo, Access::custom(OPERATOR_ABILITIES));
            assert!(h.world().get::<Operator>(hugo).is_some());
            assert!(console(&mut h, command).is_success(), "{command}");
            assert_eq!(access_of(h.world(), hugo), Access::from(level));
            assert!(!console(&mut h, command).is_success(), "{command} again");
        }
    }

    /// A signed-in player's level survives a restart through
    /// `permissions.json`, BDS's format; without an XUID BDS logs that it
    /// cannot persist it.
    #[test]
    fn signed_in_players_keep_their_level_in_permissions_json() {
        let files = tempfile::tempdir().unwrap();
        let server_files = super::super::admin::ServerFiles(Some(files.path().to_owned()));
        let mut h = Harness::new();
        h.world().insert_resource(server_files.clone());
        let join = |h: &mut Harness, session_id: u64, name: &str, xuid: Option<&str>| {
            let (outbound_tx, _rx) = tokio::sync::mpsc::channel(256);
            h.server
                .spawn_player(PlayerSpawnData {
                    session_id,
                    display_name: name.to_string(),
                    xuid: xuid.map(str::to_owned),
                    uuid: None,
                    runtime_id: session_id as i64,
                    position: DVec3::new(0.5, 17.0, 0.5),
                    outbound_tx,
                    saved_data: None,
                    chunk_radius: 2,
                })
                .expect("a fresh player spawns")
        };
        join(&mut h, 60, "Erin", Some("2535400000000001"));
        assert!(console(&mut h, "/op Erin").is_success());
        assert!(
            h.world()
                .get_resource::<crate::command::ConsoleNotes>()
                .is_none_or(|notes| notes.0.is_empty()),
            "an XUID is persisted without the warning"
        );
        let text = std::fs::read_to_string(files.path().join("permissions.json")).unwrap();
        let stored: Vec<PermissionEntry> = serde_json::from_str(&text).unwrap();
        assert_eq!(
            stored,
            [PermissionEntry {
                permission: PermissionLevel::Operator,
                xuid: "2535400000000001".into()
            }]
        );
        assert_eq!(
            console(&mut h, "/permission list").to_text().join("\n"),
            "###* {\"command\":\"ops\",\"result\":[]}\n *###\n###* {\"command\":\"permissions\",\"result\":[{\"permission\":\"operator\",\"xuid\":\"2535400000000001\"}]}\n *###"
        );

        // A restarted server reads the file back.
        let mut restarted = Harness::new();
        restarted.world().insert_resource(server_files.clone());
        restarted
            .world()
            .resource_mut::<OperatorList>()
            .load_permissions(&server_files)
            .unwrap();
        let erin = join(&mut restarted, 61, "Erin", Some("2535400000000001"));
        assert!(restarted.world().get::<Operator>(erin).is_some());
        assert!(console(&mut restarted, "/deop Erin").is_success());
        let text = std::fs::read_to_string(files.path().join("permissions.json")).unwrap();
        assert!(text.contains("\"member\""), "{text}");

        // Without an XUID the change is the session's only.
        let frank = join(&mut restarted, 62, "Frank", None);
        assert!(console(&mut restarted, "/op Frank").is_success());
        assert_eq!(
            restarted
                .world()
                .resource::<crate::command::ConsoleNotes>()
                .0,
            [crate::command::ConsoleNote {
                error: true,
                text: NOT_PERSISTED.into()
            }]
        );
        assert!(restarted.world().get::<Operator>(frank).is_some());
    }
}
