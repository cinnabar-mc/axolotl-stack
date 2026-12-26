//! Vanilla commands with BDS 1.26.51 syntax and feedback.
//!
//! - **Syntax is data**: [`schema::CommandSchema`] is built from the captured
//!   `AvailableCommandsPacket` (`unastar_data::commands`), sent unchanged to every
//!   player at join, and drives the one generic [`parser`].
//! - **Behaviour is code**: one executor function per command in [`exec`],
//!   registered by name in the [`CommandRegistry`]. Executors read typed
//!   arguments ([`Args::get`], [`Args::choice`]), resolve targets and positions
//!   through [`CommandContext`] and return a [`CommandResult`]; every helper
//!   that can fail returns BDS's failure message, so `?` is the error path.
//! - **Feedback** is [`CommandOutput`]: BDS's translation keys and parameters,
//!   sent as a `CommandOutputPacket` (players) or rendered with `en_US.lang`
//!   (server console).
//!
//! Commands BDS offers whose game system unastar does not have yet stay
//! advertised and answer with a clear "not implemented" failure.
//!
//! A new executor usually looks like:
//!
//! ```ignore
//! use crate::command::prelude::*;
//!
//! pub fn run(ctx: &mut CommandContext<'_>, args: &Args) -> CommandResult {
//!     let players = ctx.players(args.get("player"))?;
//!     let amount = args.get::<i32>("amount").unwrap_or(1);
//!     …
//!     Ok(CommandOutput::success("commands.xp.success", vec![…]).with_count(players.len()))
//! }
//! ```

pub mod args;
pub mod context;
pub mod exec;
pub mod format;
pub mod hidden;
pub mod legacy;
pub mod names;
pub mod output;
pub mod parser;
pub mod rawtext;
pub mod registry;
pub mod schema;
pub mod selector;

pub use args::{ArgEnum, Args, FromArg, Overloads, RelativeFloat};
pub use context::{CommandContext, CommandSource, Dimension, Operator, SourceKind};
pub use output::{CommandMessage, CommandOutput, CommandResult, ConsoleNote, ConsoleNotes};
pub use registry::{CommandHandler, CommandRegistry};
pub use schema::CommandSchema;

/// Everything an executor module needs.
pub mod prelude {
    pub use super::args::{
        BlockPosition, BlockStates, Chained, CommandLine, EnumValue, FilePath, Message, Postfixed,
        RawText, SoftEnumValue, Text, WildcardInt, WildcardTarget,
    };
    pub(crate) use super::args::{arg_enum, overloads};
    pub use super::format;
    pub(crate) use super::output::{failure, success};
    pub use super::parser::{CommandPosition, IntRange, Target};
    pub use super::{ArgEnum, CommandContext, CommandOutput, CommandResult, RelativeFloat};
    pub use crate::dimension::ActorRef;
    pub use bevy_ecs::prelude::{Entity, World};
    pub use glam::{DVec3, IVec3};
}

use crate::dimension::{self, ActorRef};
use bevy_ecs::prelude::*;
use parser::ParseError;

/// Command flag bit BDS sets on commands that work without cheats.
pub const FLAG_NOT_CHEAT: u16 = 0x80;
/// Command flag bit BDS sets on the commands that show others a text (`/me`, `/say`,
/// `/tell`, `/tellraw`, `/title`, `/titleraw`).
pub const FLAG_MESSAGE: u16 = 0x40;

/// Runs one command line (with or without its leading `/`) for `source`.
///
/// Unknown names answer `commands.generic.unknown`; commands above the
/// source's permission level answer `commands.generic.error.permissions`, as
/// BDS does. An output without messages (`/say`, `/me`) is not sent.
///
/// It runs in the source's dimension, whichever `world` is. The console's is
/// the Overworld, or the one dimension the server runs.
pub fn execute(world: &mut World, mut source: CommandSource, line: &str) -> CommandOutput {
    if !dimension::runs(world, source.dimension) {
        source.dimension = dimension::home(world);
    }
    if !world.contains_resource::<CommandRegistry>() {
        world.insert_resource(CommandRegistry::vanilla());
    }
    world.resource_scope(|world, registry: Mut<CommandRegistry>| {
        dispatch(world, &registry, source, line)
    })
}

/// Runs a line a player typed: [`execute`] as the player, then BDS's admin
/// broadcast. Measured on BDS 1.26.51: when the command succeeds, every
/// other operator online gets each successful message as a rawtext
/// `§7§o[<name>: <message>]` (failed commands and non-operators get
/// nothing). `None` when `player` is not a player.
pub fn run_as_player(world: &mut World, player: Entity, line: &str) -> Option<CommandOutput> {
    let source = CommandSource::player(world, player)?;
    let name = source.name.clone();
    let output = execute(world, source, line);
    let player = ActorRef::of(world, player);
    tell_operators(world, &name, &output, Some(player));
    Some(output)
}

/// Shows every operator online but `except`, in whatever dimension, what the
/// successful command of `name` answered ([`run_as_player`]).
pub(crate) fn tell_operators(
    world: &mut World,
    name: &str,
    output: &CommandOutput,
    except: Option<ActorRef>,
) {
    if !output.is_success() {
        return;
    }
    dimension::each_world(world, |world| {
        let mut operators = world.query_filtered::<
            (Entity, &crate::entity::components::PlayerSession),
            (With<Operator>, Without<exec::Kicked>),
        >();
        for (operator, session) in operators.iter(world) {
            if Some(ActorRef::of(world, operator)) == except {
                continue;
            }
            for message in output.messages.iter().filter(|m| m.success) {
                let text = output::admin_text(name, &message.key, &message.params);
                let _ = session.send(text.into());
            }
        }
    });
}

/// Who waits for the answer of the command that runs. A command whose work goes
/// on beside the ticks answers with nothing at first, takes this and gives it
/// its answer later ([`answer_late`]). Nobody waits for the commands of a
/// function.
#[derive(Resource, Debug, Clone)]
pub enum Asker {
    Player {
        player: ActorRef,
        /// The command as it was typed.
        line: String,
        origin: jolyne::valentine::types::CommandOriginDatajson,
    },
    Console,
}

/// Give `asker` the answer of a command that ran in an earlier tick. A player
/// that changed dimension meanwhile is gone, as one that left.
pub fn answer_late(world: &mut World, asker: Asker, output: &CommandOutput) {
    match asker {
        Asker::Player {
            player,
            line,
            origin,
        } => {
            player.within(world, |world, player| {
                let Some(source) = CommandSource::player(world, player) else {
                    return;
                };
                if world.get::<exec::Kicked>(player).is_some() {
                    return;
                }
                let except = ActorRef::of(world, player);
                tell_operators(world, &source.name, output, Some(except));
                crate::server::game::telemetry::command(world, player, &line, output);
                crate::server::game::commands::answer_player(world, player, output, origin);
            });
        }
        Asker::Console => crate::server::game::commands::answer_console(output),
    }
}

fn dispatch(
    world: &mut World,
    registry: &CommandRegistry,
    source: CommandSource,
    line: &str,
) -> CommandOutput {
    match prepare(world, registry.schema(), &source, line) {
        Ok(args) => run_args(world, registry, source, &args),
        Err(failure) => failure,
    }
}

/// Parses `line` (with or without its leading `/`) for `source` and checks
/// the source may run it: by the owner's settings ([`forbidden`]), by whom it may name, then by its level.
/// Whatever runs a command comes through here, `/execute … run` too. A failure is the
/// answer.
pub(crate) fn prepare(
    world: &World,
    schema: &schema::CommandSchema,
    source: &CommandSource,
    line: &str,
) -> Result<args::Args, CommandOutput> {
    let line = line.trim_start();
    let line = line.strip_prefix('/').unwrap_or(line).trim_end();
    let name = parser::command_name(line);
    let unknown = || CommandOutput::failure("commands.generic.unknown", vec![name.to_owned()]);
    let Some(definition) = schema.command(name) else {
        return Err(unknown());
    };
    // Measured: the line is parsed before the permission is checked (an
    // operator typing `/place feature` with a feature that does not exist
    // gets `commands.generic.syntax`, with a valid line
    // `commands.generic.error.permissions`, as for `/op`;
    // `tools/bds-sweep/command_probe.py`).
    let args = parser::parse(schema, line).map_err(|error| match error {
        ParseError::Unknown(_) => unknown(),
        error => error.into_output(),
    })?;
    // Measured: without cheats a member is told of the cheats, not of its level
    // (`tools/bds-sweep/hidden_commands.py`, session `no-cheats`).
    if let Some(refusal) = forbidden(world, source, definition) {
        return Err(refusal);
    }
    // Measured (session `selectors`): who is no operator selects nobody in any command, not
    // even itself, and is told so before its level. By place, a selector would tell it
    // where others are.
    if source.permission == unastar_data::commands::CommandPermission::Any && args.selects() {
        return Err(CommandOutput::failure(
            "commands.generic.permission.selector",
            vec![],
        ));
    }
    if definition.permission > source.permission {
        return Err(CommandOutput::failure(
            "commands.generic.error.permissions",
            vec![definition.name.clone()],
        ));
    }
    Ok(args)
}

/// What the owner's settings answer to `command` of `source`, if they forbid it. The
/// console's always work.
///
/// Without `allow-cheats` nothing runs but the commands BDS marks as no cheats, for
/// command blocks and functions too. Whose chat is restricted has no other way to
/// write either ([`FLAG_MESSAGE`]). BDS was recorded with cheats on and free chat
/// only: the texts are those its language file has for the two cases.
fn forbidden(
    world: &World,
    source: &CommandSource,
    command: &unastar_data::commands::CommandDefinition,
) -> Option<CommandOutput> {
    use crate::server::house_rules::{cheats_allowed, restricts};
    if source.permission == unastar_data::commands::CommandPermission::Owner {
        return None;
    }
    if command.flags & FLAG_NOT_CHEAT == 0 && !cheats_allowed(world) {
        return Some(CommandOutput::failure("commands.generic.disabled", vec![]));
    }
    let writer = source
        .authority
        .filter(|_| command.flags & FLAG_MESSAGE != 0)?;
    let muted = writer
        .world(world)
        .is_some_and(|there| restricts(world, there, writer.entity()));
    muted.then(|| CommandOutput::failure("permissions.chatmute", vec![]))
}

/// Runs parsed `args` for `source`.
fn run_args(
    world: &mut World,
    registry: &CommandRegistry,
    source: CommandSource,
    args: &args::Args,
) -> CommandOutput {
    let definition = args.command();
    let Some(handler) = registry.handler(&definition.name) else {
        return CommandOutput::not_implemented(&definition.name);
    };
    // The registry is taken out of the world here, which `within` allows only
    // because no command asks a world for it.
    dimension::within(world, source.dimension, |world| {
        let mut context = CommandContext::new(world, source, registry);
        handler
            .run(&mut context, args)
            .unwrap_or_else(|failure| failure)
    })
    .expect("`execute` and `/execute in` refuse a dimension the server does not run")
}
