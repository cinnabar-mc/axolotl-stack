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
//! won't persist permissions on disk.`
//!
//! Operator rights belong to an XUID the login proved, never to a name
//! (decision 0112): without one they end when the player leaves, because
//! whoever joins next under that name chose it.

use crate::command::context::entity_name;
use crate::command::prelude::*;
use crate::command::selector::SelectorKind;
use crate::dimension::ActorRef;
use crate::entity::components::{Player, PlayerSession};
use crate::server::game::client_packets::permissions::{
    Ability, access_of, announce_abilities, set_access,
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

/// The level a joining player gets: the one `permissions.json` stores for its
/// XUID, else operator when the config's `operators` list that XUID, else the
/// config's `default_player_permission_level`. A name gives nothing.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct OperatorList {
    /// XUIDs, from the config.
    operators: Vec<String>,
    /// Names of the visitors without an XUID, until the server stops.
    visitors: Vec<String>,
    permissions: Vec<PermissionEntry>,
    /// Whether whoever has no level of its own is a visitor, not a member.
    newcomers_visit: bool,
}

impl OperatorList {
    /// The list of a config whose `operators` are these XUIDs.
    pub fn new(operators: Vec<String>) -> Self {
        Self {
            operators,
            visitors: Vec::new(),
            permissions: Vec::new(),
            newcomers_visit: false,
        }
    }

    /// Players without a level of their own join as `level`. That is never an
    /// operator: such rights are given to somebody by name only.
    pub fn with_newcomers(mut self, level: PermissionLevel) -> Self {
        self.newcomers_visit = level == PermissionLevel::Visitor;
        self
    }

    fn newcomer(&self) -> PermissionLevel {
        if self.newcomers_visit {
            PermissionLevel::Visitor
        } else {
            PermissionLevel::Member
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

    fn save_permissions(&self, files: &super::admin::ServerFiles) -> std::io::Result<()> {
        match files.path("permissions.json") {
            Some(path) => super::admin::write_json(&path, &self.permissions),
            None => Ok(()),
        }
    }

    /// The config's operators for whom `permissions.json` stores a lower
    /// level, which wins.
    pub fn overruled(&self) -> Vec<(&str, PermissionLevel)> {
        self.operators
            .iter()
            .filter_map(|xuid| Some((xuid.as_str(), self.stored(xuid)?)))
            .filter(|(_, level)| *level != PermissionLevel::Operator)
            .collect()
    }

    /// The level `permissions.json` stores for an XUID.
    fn stored(&self, xuid: &str) -> Option<PermissionLevel> {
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

    /// The level of a player with this name and the XUID its login proved.
    /// Without one it is a newcomer or, when it was made one, a visitor: a
    /// name anybody can choose may cost rights and never gives any.
    pub fn level(&self, name: &str, xuid: Option<&str>) -> PermissionLevel {
        let Some(xuid) = xuid.filter(|xuid| !xuid.is_empty()) else {
            return if self.visitors.iter().any(|v| v.eq_ignore_ascii_case(name)) {
                PermissionLevel::Visitor
            } else {
                self.newcomer()
            };
        };
        self.stored(xuid).unwrap_or_else(|| {
            if self.operators.iter().any(|operator| operator == xuid) {
                PermissionLevel::Operator
            } else {
                self.newcomer()
            }
        })
    }

    /// Remembers whether a player without an XUID is a visitor, until the
    /// server stops. Operator rights are not remembered.
    fn remember(&mut self, name: &str, level: PermissionLevel) {
        self.visitors.retain(|v| !v.eq_ignore_ascii_case(name));
        if level == PermissionLevel::Visitor {
            self.visitors.push(name.to_owned());
        }
    }
}

/// The XUID `player`'s login proved.
fn xuid_of(world: &World, player: ActorRef) -> Option<&str> {
    player
        .get(world)?
        .get::<PlayerSession>()?
        .xuid
        .as_deref()
        .filter(|xuid| !xuid.is_empty())
}

/// Whether two players are one person: the same session, or two of one
/// account, in whatever dimensions they are.
pub(crate) fn same_account(world: &World, a: ActorRef, b: ActorRef) -> bool {
    a == b || xuid_of(world, a).is_some_and(|xuid| xuid_of(world, b) == Some(xuid))
}

/// The players of every dimension.
fn online_players(world: &World) -> Vec<ActorRef> {
    let mut online = Vec::new();
    for world in crate::dimension::worlds(world) {
        if let Some(mut players) = world.try_query_filtered::<Entity, With<Player>>() {
            online.extend(
                players
                    .iter(world)
                    .map(|player| ActorRef::of(world, player)),
            );
        }
    }
    online
}

fn name_of(world: &World, player: ActorRef) -> String {
    player
        .world(world)
        .map(|there| entity_name(there, player.entity()))
        .unwrap_or_default()
}

/// Whether `target` picks its players by a name: typed, in a selector's
/// `name=`, or as `@s`, who is whomever `/execute as` named.
fn by_name(target: &Target) -> bool {
    match target {
        Target::Name(_) => true,
        Target::Selector(selector) => {
            selector.kind() == SelectorKind::Executor
                || selector.names.iter().any(|name| !name.negated)
        }
    }
}

/// Whether somebody else online has `player`'s name.
fn has_namesake(world: &World, player: ActorRef) -> bool {
    let name = name_of(world, player);
    online_players(world).into_iter().any(|other| {
        !same_account(world, player, other) && name_of(world, other).eq_ignore_ascii_case(&name)
    })
}

/// The players a command changes the level of. To make an operator, a name
/// must mean one person: without online authentication another may have
/// joined under it, and be the one a selector finds. `@a` and the other
/// selectors without a name mean whoever they find.
fn targets(
    ctx: &mut CommandContext<'_>,
    target: &Target,
    level: Option<PermissionLevel>,
) -> Result<Vec<ActorRef>, CommandOutput> {
    let players = ctx.players(Some(target))?;
    if level == Some(PermissionLevel::Operator)
        && by_name(target)
        && players
            .iter()
            .any(|&player| has_namesake(ctx.world, player))
    {
        return failure!("commands.generic.tooManyTargets");
    }
    Ok(players)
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
    let players = targets(ctx, target, Some(PermissionLevel::from_operator(grant)))?;
    let mut output = CommandOutput::default();
    for player in players {
        let name = ctx.name(player);
        // A custom player who may run operator commands is no operator yet, and
        // has something to lose.
        let Some(access) = ctx.at(player, |world, player| access_of(world, player)) else {
            continue;
        };
        let nothing_to_do = if grant {
            access.level == EnumsPlayerPermissionLevel::Operator
        } else {
            !access.has(Ability::OperatorCommands)
        };
        if nothing_to_do {
            output.add_failure(format!("{key_prefix}.failed"), vec![name]);
            continue;
        }
        let lost = set_level(ctx, player, PermissionLevel::from_operator(grant));
        // Measured: the target is told before the answer. [INFERENCE] The
        // lang's line to the target, sent as BDS sends its other target
        // messages; BDS sends it before the abilities.
        ctx.notify(player, &format!("{key_prefix}.message"), vec![]);
        ctx.at(player, |world, player| announce_abilities(world, player));
        output.add_success(format!("{key_prefix}.success"), vec![name]);
        if let Some(lost) = lost {
            output.add_failure(lost, vec![]);
        }
    }
    if output.is_success() {
        Ok(output)
    } else {
        Err(output)
    }
}

/// [`give_level`], telling the console when a player without an XUID cannot
/// keep the level. When the file could not be written, what the answer has to
/// say about it.
fn set_level(
    ctx: &mut CommandContext<'_>,
    player: ActorRef,
    level: PermissionLevel,
) -> Option<String> {
    match ctx.at(player, |world, player| give_level(world, player, level))? {
        Kept::InFile => None,
        Kept::NoXuid => {
            ctx.console_note(true, NOT_PERSISTED);
            None
        }
        Kept::NotWritten(error) => Some(format!(
            "{} is {level} until the server stops, then has its old level again: \
             permissions.json could not be written ({error})",
            ctx.name(player)
        )),
    }
}

/// Whether a level outlives the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kept {
    InFile,
    /// Only players with an XUID are in the file.
    NoXuid,
    /// The file could not be written, for this reason.
    NotWritten(String),
}

/// Gives `player` a level: what it may do now, in every session of its
/// account and every dimension, and the level it rejoins with. The caller resends the player's
/// abilities.
pub(crate) fn give_level(world: &mut World, player: Entity, level: PermissionLevel) -> Kept {
    let name = entity_name(world, player);
    let given = ActorRef::of(world, player);
    let xuid = xuid_of(world, given).map(str::to_owned);
    let files = super::admin::server_files(world);
    let mut list = world.get_resource_or_insert_with(OperatorList::default);
    let kept = match &xuid {
        Some(xuid) => {
            list.store(xuid, level);
            match list.save_permissions(&files) {
                Ok(()) => Kept::InFile,
                Err(error) => {
                    tracing::warn!(%error, %xuid, %level, "could not write permissions.json");
                    Kept::NotWritten(error.to_string())
                }
            }
        }
        None => {
            list.remember(&name, level);
            Kept::NoXuid
        }
    };
    set_access(world, player, level.into());
    for other in online_players(world) {
        if other != given && same_account(world, given, other) {
            other.within(world, |world, other| {
                set_access(world, other, level.into());
                announce_abilities(world, other);
            });
        }
    }
    kept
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
            PermissionLevel::Operator => Self::GameDirectors,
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
            // Every online player's level again, as if it joined now: one
            // the file no longer lists loses what it gave. Players without
            // an XUID are in no file and keep theirs.
            for player in online_players(ctx.world) {
                let level = xuid_of(ctx.world, player).map(|xuid| {
                    let list = ctx.world.resource::<OperatorList>();
                    list.level(&name_of(ctx.world, player), Some(xuid))
                });
                player.within(ctx.world, |world, player| {
                    if let Some(level) = level {
                        set_access(world, player, level.into());
                    }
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
            let players = targets(ctx, &target, level)?;
            let mut output = CommandOutput::default();
            if let Some(level) = level {
                for player in players {
                    if let Some(lost) = set_level(ctx, player, level) {
                        output.add_failure(lost, vec![]);
                    }
                    ctx.at(player, |world, player| announce_abilities(world, player));
                }
            }
            // Measured: without an XUID only the not-persisted line prints;
            // [INFERENCE] nothing else is printed with one either.
            Ok(output)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::command::{CommandSource, Operator, execute};
    use crate::server::PlayerSpawnData;
    use crate::server::game::client_packets::permissions::Access;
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

    /// Who has no level of its own gets the config's, by XUID or not; a stored
    /// level and the list of operators go before it.
    #[test]
    fn newcomers_get_the_configured_level() {
        use PermissionLevel::{Member, Operator, Visitor};
        for newcomer in [Member, Visitor] {
            let mut list = OperatorList::new(vec!["1".into()]).with_newcomers(newcomer);
            list.store("2", Member);
            let level = |xuid| list.level("Alex", xuid);
            assert_eq!(
                [Some("1"), Some("2"), Some("3"), None].map(level),
                [Operator, Member, newcomer, newcomer]
            );
        }
        let list = OperatorList::new(Vec::new()).with_newcomers(Operator);
        assert_eq!(list.level("Alex", Some("3")), Member, "never an operator");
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
                if p.data.command_permissions == EnumsCommandPermissionLevel::GameDirectors)));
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

    /// Joins a player as the network does, with the XUID its login proved.
    fn join(h: &mut Harness, session_id: u64, name: &str, xuid: Option<&str>) -> Entity {
        let (outbound_tx, _rx) = crate::network::outbound::channel(256);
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
    }

    fn is_operator(h: &mut Harness, player: Entity) -> bool {
        h.world().get::<Operator>(player).is_some()
    }

    /// The level belongs to the account, whatever it is called now. Without
    /// one, operator rights end with the session: the next player may take
    /// the name.
    #[test]
    fn changes_apply_to_players_who_rejoin() {
        const CAROL: Option<&str> = Some("2535400000000003");
        let mut h = Harness::new();
        join(&mut h, 50, "Carol", CAROL);
        assert!(console(&mut h, "/op Carol").is_success());
        h.server.despawn_player(50);
        let renamed = join(&mut h, 51, "Caroline", CAROL);
        assert!(is_operator(&mut h, renamed));
        let other = join(&mut h, 52, "Carol", Some("2535400000000004"));
        assert!(!is_operator(&mut h, other), "the name went to another");
        let claimed = join(&mut h, 53, "Caroline", None);
        assert!(!is_operator(&mut h, claimed), "a name proves nothing");
        assert!(console(&mut h, "/deop @a").is_success());
        let back = join(&mut h, 54, "Caroline", CAROL);
        assert!(!is_operator(&mut h, back));

        let dave = join(&mut h, 55, "Dave", None);
        assert!(console(&mut h, "/op Dave").is_success());
        assert!(is_operator(&mut h, dave));
        h.server.despawn_player(55);
        let dave = join(&mut h, 56, "Dave", None);
        assert!(!is_operator(&mut h, dave));
    }

    /// Every session of an account has its level, one that joined while the
    /// other was still there too.
    #[test]
    fn a_level_reaches_every_session_of_the_account() {
        const TWIN: Option<&str> = Some("2535400000000005");
        let mut h = Harness::new();
        let sessions = [60, 61].map(|id| join(&mut h, id, "Twin", TWIN));
        let bystander = join(&mut h, 62, "Other", Some("2535400000000006"));
        for (level, operator) in [
            (PermissionLevel::Operator, true),
            (PermissionLevel::Member, false),
        ] {
            let kept = give_level(h.world(), sessions[1], level);
            assert_eq!(kept, Kept::InFile, "{level}");
            for session in sessions {
                assert_eq!(is_operator(&mut h, session), operator, "{level}");
            }
            assert!(!is_operator(&mut h, bystander));
        }
        assert!(console(&mut h, "/op Twin").is_success(), "one person");
    }

    /// Two players who proved nothing can have one name: however the console
    /// names them, neither becomes an operator. Selectors without a name mean
    /// whoever they find, and lowering reaches both.
    #[test]
    fn a_name_two_players_have_makes_no_operator() {
        let mut h = Harness::new();
        let players = [(70, "Carol"), (71, "Carol")].map(|(id, name)| join(&mut h, id, name, None));
        let dave = join(&mut h, 72, "Dave", None);
        let refused = CommandOutput::failure("commands.generic.tooManyTargets", vec![]);
        for named in [
            "carol",
            "@a[name=Carol]",
            "@p[name=Carol]",
            "@r[name=Carol]",
            "@a[name=Carol,c=1]",
            "@e[type=player,name=Carol]",
        ] {
            assert_eq!(console(&mut h, &format!("/op {named}")), refused, "{named}");
            let set = format!("/permission set {named} operator");
            assert_eq!(console(&mut h, &set), refused, "{named}");
        }
        assert!(!console(&mut h, "/execute as Carol run op @s").is_success());
        for player in players {
            assert!(!is_operator(&mut h, player));
        }

        assert!(console(&mut h, "/op @a[name=Dave]").is_success());
        assert!(is_operator(&mut h, dave), "one person has this name");
        assert!(console(&mut h, "/op @a").is_success());
        for player in players {
            assert!(is_operator(&mut h, player), "asked for everybody");
        }
        assert!(console(&mut h, "/deop @a[name=Carol]").is_success());
        for player in players {
            assert!(!is_operator(&mut h, player));
        }
    }

    /// A level that did not reach the file is gone after a restart, and the
    /// answer says so.
    #[test]
    fn a_level_that_was_not_written_is_said_to_be_lost() {
        let files = tempfile::tempdir().unwrap();
        // Nothing can be renamed onto a directory with something in it.
        let path = files.path().join("permissions.json");
        std::fs::create_dir_all(path.join("in the way")).unwrap();
        let mut h = Harness::new();
        h.world()
            .insert_resource(super::super::admin::ServerFiles(Some(
                files.path().to_owned(),
            )));
        let erin = join(&mut h, 95, "Erin", Some("2535400000000001"));
        for (line, operator) in [
            ("/op Erin", true),
            ("/deop Erin", false),
            ("/permission set Erin operator", true),
        ] {
            let text = console(&mut h, line).to_text().join("\n");
            assert!(text.contains("could not be written"), "{line}: {text}");
            assert_eq!(is_operator(&mut h, erin), operator, "{line}");
        }
        let left: Vec<_> = std::fs::read_dir(files.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "no temporary file stays behind: {left:?}");
    }

    /// A lower level in the file wins over the config's list, so the start
    /// can say whom that concerns.
    #[test]
    fn the_file_overrules_the_configs_operators() {
        let mut list = OperatorList::new(vec!["1".into(), "2".into(), "3".into()]);
        list.store("1", PermissionLevel::Member);
        list.store("2", PermissionLevel::Operator);
        list.store("4", PermissionLevel::Visitor);
        assert_eq!(list.overruled(), [("1", PermissionLevel::Member)]);
        assert_eq!(list.level("Owner", Some("1")), PermissionLevel::Member);
        assert_eq!(list.level("Owner", Some("3")), PermissionLevel::Operator);
    }

    /// A name that reads like a selector or the end of a line is a name:
    /// quoted, it means the one player who has it.
    #[test]
    fn a_players_name_is_never_command_text() {
        let mut h = Harness::new();
        let bob = h.player("Bob", false);
        for (id, name) in [(80, "@a"), (81, "Bob operator"), (82, "x @a")] {
            let odd = join(&mut h, id, name, None);
            assert!(console(&mut h, &format!("/op \"{name}\"")).is_success());
            assert!(is_operator(&mut h, odd), "{name}");
            assert!(!is_operator(&mut h, bob), "{name}");
            h.server.despawn_player(id);
        }
    }

    /// `/permission reload` takes away what the file no longer gives, and a
    /// file that cannot be read changes nothing.
    #[test]
    fn reload_applies_a_level_taken_out_of_the_file() {
        const ERIN: &str = "2535400000000001";
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("permissions.json");
        let mut h = Harness::new();
        h.world()
            .insert_resource(super::super::admin::ServerFiles(Some(
                files.path().to_owned(),
            )));
        let erin = join(&mut h, 90, "Erin", Some(ERIN));
        let frank = join(&mut h, 91, "Frank", None);
        assert!(console(&mut h, "/op @a").is_success());
        let mut reload = |text: &str| {
            std::fs::write(&path, text).unwrap();
            assert!(console(&mut h, "/permission reload").is_success());
            is_operator(&mut h, erin)
        };
        assert!(reload(&format!(
            r#"[{{"permission":"operator","xuid":"{ERIN}"}}]"#
        )));
        assert!(reload(r#"[{"permission":"operator","xuid":"#), "damaged");
        assert!(!reload("[]"));
        assert!(!reload(r#"[{"permission":"operator","xuid":""}]"#));
        // Frank's XUID is in no file: the console's word stands while it stays.
        assert!(is_operator(&mut h, frank));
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
        // Not for whoever joins as Gwen next.
        assert_eq!(level(&mut h), PermissionLevel::Member);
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
