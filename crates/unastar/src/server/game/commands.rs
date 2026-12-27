//! Chat and command domain systems.
//!
//! `apply_chat_and_commands` turns Text packets into chat events and queues
//! CommandRequest packets; `run_player_commands` and, for the server console,
//! `run_commands` (exclusive, executors need the whole world) run them through
//! [`crate::command::execute`]. Each player request is answered with a
//! `CommandOutputPacket` whose origin is the request's, without its ids.

use bevy_ecs::prelude::*;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender};
use tracing::{debug, error, info, trace, warn};

use super::packet_queues::{ChatAction, ChatEvents, ChatPacketQueue};
use crate::command::{Asker, CommandSource, execute};
use crate::ecs::events::ServerEvent;
use crate::entity::components::{PlayerName, PlayerSession, PlayerUuid};
use jolyne::valentine::types::{
    CommandOriginData, EnumsTextPacketType, TextPacketBody,
    TextPacketPayloadAuthorAndMessageMessageType,
};
use jolyne::valentine::{CommandRequestPacket, McpePacket, SettingsCommandPacket, TextPacket};

/// Player command requests waiting for `run_player_commands`.
#[derive(Resource, Default)]
pub struct PendingCommands(pub Vec<(Entity, CommandRequestPacket)>);

/// Lines typed on the server console (stdin), run with server permission.
#[derive(Resource)]
pub struct ConsoleCommands {
    receiver: Mutex<Receiver<String>>,
}

impl ConsoleCommands {
    /// A console queue fed by `sender`.
    pub fn channel() -> (Sender<String>, Self) {
        let (sender, receiver) = std::sync::mpsc::channel();
        (
            sender,
            Self {
                receiver: Mutex::new(receiver),
            },
        )
    }

    /// Reads stdin lines on a background thread for the life of the process.
    pub fn stdin() -> Self {
        let (sender, console) = Self::channel();
        let spawned = std::thread::Builder::new()
            .name("console".into())
            .spawn(move || {
                let stdin = std::io::stdin();
                let mut line = String::new();
                loop {
                    line.clear();
                    match stdin.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let command = line.trim();
                            if !command.is_empty() && sender.send(command.to_owned()).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        if let Err(error) = spawned {
            warn!(%error, "Server console unavailable");
        }
        console
    }

    fn drain(&self) -> Vec<String> {
        self.receiver
            .lock()
            .map(|receiver| receiver.try_iter().collect())
            .unwrap_or_default()
    }
}

/// ECS system: drain the chat/command packet queue.
///
/// Runs in `PacketApplySet`; chat becomes `PlayerChat` events, command
/// requests wait in [`PendingCommands`] for the exclusive `run_player_commands`.
pub fn apply_chat_and_commands(
    mut queue: ResMut<ChatPacketQueue>,
    mut events: ResMut<ChatEvents>,
    mut pending: ResMut<PendingCommands>,
    names: Query<(&PlayerName, &PlayerUuid)>,
) {
    let _span = tracing::info_span!("apply_chat_and_commands", count = queue.0.len()).entered();
    for (entity, _session_id, action) in queue.0.drain(..) {
        match action {
            ChatAction::Text(pk) => handle_text(entity, &pk, &names, &mut events),
            ChatAction::Command(request) => pending.0.push((entity, request)),
        }
    }
}

/// Exclusive ECS system, before what the players did (`packet_apply`): a command takes
/// effect on arrival, so it is in place for everything of its tick, also for an input its
/// player sent before it (BDS 1.26.51: `/setblock` and the input that breaks the block,
/// in either order; `docs/research/technical-bds-1.26.51.md`).
pub fn run_player_commands(world: &mut World) {
    let requests = std::mem::take(&mut world.resource_mut::<PendingCommands>().0);
    for (entity, request) in requests {
        run_player_request(world, entity, request);
    }
}

/// Exclusive ECS system, after what the players did: console lines and scheduled
/// functions, which are the home dimension's to run.
pub fn run_commands(world: &mut World) {
    if !crate::dimension::is_home(world) {
        return;
    }
    let lines = world
        .get_resource::<ConsoleCommands>()
        .map(ConsoleCommands::drain)
        .unwrap_or_default();
    for line in lines {
        world.insert_resource(Asker::Console);
        let output = execute(world, CommandSource::server(), &line);
        world.remove_resource::<Asker>();
        print_console_notes(world);
        answer_console(&output);
    }
    // `/schedule`d functions whose time came or whose area loaded.
    crate::command::exec::run_scheduled_functions(world);
}

/// Prints the answer to a console line. Like BDS: one log record per answer,
/// its messages one per line, logged as an error when the command failed.
pub(crate) fn answer_console(output: &crate::command::CommandOutput) {
    if output.messages.is_empty() {
        return;
    }
    let text = output.to_text().join("\n");
    if output.is_success() {
        info!(target: "console", "{text}");
    } else {
        error!(target: "console", "{text}");
    }
}

/// Sends `player` the answer to the command it asked for with `origin`.
pub(crate) fn answer_player(
    world: &World,
    player: Entity,
    output: &crate::command::CommandOutput,
    origin: jolyne::valentine::types::CommandOriginData,
) {
    let Some(packet) = player_answer(world, output, origin) else {
        return;
    };
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(McpePacket::from(packet));
    }
}

/// The origin a client gives the commands of a program it is connected to (`/connect`, Code
/// Builder).
const AUTOMATION_ORIGIN: &str = "automationplayer";

/// What every command of that origin is answered here, in every protection tier. It is the
/// answer BDS 1.26.71 gives when the request's id is empty.
///
/// With any other id BDS runs the command and answers with data, and by that a visitor reads
/// what any player carries, cheats that are off are on for an operator, and the other
/// operators are told nothing (`command/exec/testdata/bds-hidden-commands.json`). Any client
/// can name the origin, so we close it without a switch: decision 0111, point 2.
fn automation_refusal(origin: CommandOriginData) -> jolyne::valentine::CommandOutputPacket {
    let refusal = crate::command::CommandOutput::failure("commands.generic.invalidOrigin", vec![]);
    let mut packet = refusal.to_packet(CommandOriginData {
        type_: AUTOMATION_ORIGIN.into(),
        player_id: 0,
        ..origin
    });
    packet.output.output_type = "dataset".into();
    packet.output.data_set = Some("{\n   \"statusCode\" : -2147483637\n}\n".into());
    packet
}

/// Runs one player request and answers it with a `CommandOutputPacket`. What
/// a kicked player still had queued does not run.
pub(crate) fn run_player_request(world: &mut World, entity: Entity, request: CommandRequestPacket) {
    if world.get::<crate::command::exec::Kicked>(entity).is_some() {
        return;
    }
    if request.origin.type_.eq_ignore_ascii_case(AUTOMATION_ORIGIN) {
        if !request.is_internal
            && let Some(session) = world.get::<PlayerSession>(entity)
        {
            let _ = session.send(McpePacket::from(automation_refusal(request.origin)));
        }
        return;
    }
    debug!(command = %request.command, "Command");
    if request.is_internal {
        run_internal_request(world, entity, request);
        return;
    }
    world.insert_resource(Asker::Player {
        player: crate::dimension::ActorRef::of(world, entity),
        line: request.command.to_string(),
        origin: request.origin.clone(),
    });
    let output = crate::command::run_as_player(world, entity, &request.command);
    // Work that goes on beside the ticks took it to answer later.
    let answers_now = world.remove_resource::<Asker>().is_some();
    let Some(output) = output else {
        return;
    };
    print_console_notes(world);
    if answers_now {
        super::telemetry::command(world, entity, &request.command, &output);
    }
    answer_player(world, entity, &output, request.origin);
}

/// Runs a request the client calls internal: with its sender's rights like any other, but
/// BDS 1.26.71 answers nothing, and with an empty answer when cheats would be needed
/// (`command/exec/testdata/bds-hidden-commands.json`, `origins`).
fn run_internal_request(world: &mut World, entity: Entity, request: CommandRequestPacket) {
    let Some(output) = crate::command::run_as_player(world, entity, &request.command) else {
        return;
    };
    print_console_notes(world);
    super::telemetry::command(world, entity, &request.command, &output);
    let disabled =
        matches!(&output.messages[..], [only] if only.key == "commands.generic.disabled");
    if disabled && let Some(session) = world.get::<PlayerSession>(entity) {
        let nothing = crate::command::CommandOutput::default();
        let mut packet = nothing.to_packet(answered(request.origin));
        packet.output.output_type = "none".into();
        let _ = session.send(McpePacket::from(packet));
    }
}

/// What BDS 1.26.71 repeats of the origin of a player's request: not its id, and no player.
fn answered(origin: CommandOriginData) -> CommandOriginData {
    CommandOriginData {
        request_id: "".into(),
        player_id: 0,
        ..origin
    }
}

/// A switch of the settings screen that is a command
/// (`/gamerule showcoordinates true`, `SettingsCommand`): the same as if the
/// player had typed it, with the player's rights and the length BDS lets a
/// typed command have; the client can ask for no answer.
pub(super) fn settings_command(world: &mut World, player: Entity, packet: SettingsCommandPacket) {
    use crate::network::packet_limits::COMMAND_REQUEST_MAX_BYTES;
    if !super::client_packets::limits::take(world, player, packet.command.len())
        || packet.command.len() > COMMAND_REQUEST_MAX_BYTES
        || world.get::<crate::command::exec::Kicked>(player).is_some()
    {
        return;
    }
    let Some(output) = crate::command::run_as_player(world, player, &packet.command) else {
        return;
    };
    print_console_notes(world);
    if packet.suppress_output {
        return;
    }
    let origin = CommandOriginData {
        type_: "player".into(),
        ..Default::default()
    };
    if let Some(answer) = player_answer(world, &output, origin)
        && let Some(session) = world.get::<PlayerSession>(player)
    {
        let _ = session.send(McpePacket::from(answer));
    }
}

/// The `CommandOutput` a player gets for its command, if any. BDS answers
/// `/say` and `/me` with their chat line only. While `sendCommandFeedback`
/// is off it sends nothing for a success and a failure with output type
/// `silent` (measured: `tools/bds-sweep/level_data.py`'s player).
pub(crate) fn player_answer(
    world: &World,
    output: &crate::command::CommandOutput,
    origin: jolyne::valentine::types::CommandOriginData,
) -> Option<jolyne::valentine::CommandOutputPacket> {
    if output.messages.is_empty() {
        return None;
    }
    let feedback = world
        .get_resource::<crate::world::rules::GameRules>()
        .is_none_or(crate::world::rules::GameRules::sends_command_feedback);
    let mut packet = output.to_packet(answered(origin));
    if !feedback {
        if output.is_success() {
            return None;
        }
        packet.output.output_type = "silent".into();
    }
    Some(packet)
}

/// Prints the extra console lines the last command left
/// ([`crate::command::ConsoleNote`]).
pub(super) fn print_console_notes(world: &mut World) {
    let Some(mut notes) = world.get_resource_mut::<crate::command::ConsoleNotes>() else {
        return;
    };
    for note in std::mem::take(&mut notes.0) {
        if note.error {
            error!(target: "console", "{}", note.text);
        } else {
            info!(target: "console", "{}", note.text);
        }
    }
}

/// `player` writes while its chat is restricted: whether that goes no further. It is told,
/// as BDS's settings file says it is (which text BDS sends is not recorded).
pub(super) fn refuse_chat(world: &World, player: Entity) -> bool {
    let muted = crate::server::house_rules::is_muted(world, player);
    if muted && let Some(session) = world.get::<PlayerSession>(player) {
        let told = crate::command::output::translation_text("permissions.chatmute", &[]);
        let _ = session.send(told.into());
    }
    muted
}

fn handle_text(
    entity: Entity,
    pk: &TextPacket,
    names: &Query<(&PlayerName, &PlayerUuid)>,
    events: &mut ResMut<ChatEvents>,
) {
    let message = match &pk.body {
        TextPacketBody::AuthorAndMessage(author) => &*author.message,
        TextPacketBody::MessageOnly(message)
            if matches!(
                message.message_type,
                EnumsTextPacketType::Raw | EnumsTextPacketType::SystemMessage
            ) =>
        {
            &*message.message
        }
        _ => "",
    };

    if message.is_empty() {
        trace!("Text packet with empty message");
        return;
    }

    let (sender_name, sender_uuid) = names
        .get(entity)
        .map(|(n, u)| (n.0.clone(), u.0.to_string()))
        .unwrap_or_else(|_| ("Unknown".to_string(), String::new()));

    match &pk.body {
        TextPacketBody::AuthorAndMessage(author)
            if author.message_type == TextPacketPayloadAuthorAndMessageMessageType::Chat =>
        {
            info!(sender = %sender_name, message = %message, "Chat message");

            events.0.push(ServerEvent::PlayerChat {
                entity,
                player_id: sender_uuid,
                message: message.to_string(),
            });
        }
        TextPacketBody::AuthorAndMessage(author)
            if author.message_type == TextPacketPayloadAuthorAndMessageMessageType::Whisper =>
        {
            debug!(sender = %sender_name, message = %message, "Whisper (not fully implemented)");
        }
        _ => {
            trace!(text_body = ?pk.body, "Unhandled text type");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Operator;
    use crate::entity::components::RuntimeEntityId;
    use crate::entity::components::transform::Position;
    use bevy_ecs::system::RunSystemOnce;
    use glam::DVec3;
    use jolyne::valentine::McpePacketData;
    use jolyne::valentine::types::TextPacketPayloadAuthorAndMessage;
    use tokio::sync::mpsc;

    /// A game server with one player standing (eye height) at x 3.5,
    /// feet y 64, z 3.5 over a loaded empty chunk.
    fn test_server(
        operator: bool,
    ) -> (super::super::GameServer, Entity, mpsc::Receiver<McpePacket>) {
        let mut server = super::super::GameServer::with_config(super::super::ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..Default::default()
        });
        let world = server.ecs.world_mut();
        world.insert_resource(crate::entity::EntityRandom::seeded(5));
        let chunk = world
            .spawn(crate::world::ecs::ChunkData::new(
                crate::world::chunk::Chunk::new(0, 0),
            ))
            .id();
        world
            .resource_mut::<crate::world::ecs::ChunkManager>()
            .insert(crate::world::ecs::ChunkPosition::new(0, 0), chunk);
        let (tx, rx) = mpsc::channel(256);
        let player = world
            .spawn((
                crate::entity::components::Player,
                PlayerSession::new(1, "Alice".into(), None, None, tx),
                PlayerName("Alice".into()),
                Position(DVec3::new(
                    3.5,
                    64.0 + crate::entity::PLAYER_EYE_HEIGHT,
                    3.5,
                )),
                RuntimeEntityId(1),
            ))
            .id();
        if operator {
            world.entity_mut(player).insert(Operator);
        }
        (server, player, rx)
    }

    fn command(server: &mut super::super::GameServer, player: Entity, line: &str) {
        server
            .ecs
            .world_mut()
            .resource_mut::<ChatPacketQueue>()
            .0
            .push((
                player,
                1,
                ChatAction::Command(CommandRequestPacket {
                    command: line.into(),
                    origin: CommandOriginData {
                        type_: "player".into(),
                        request_id: "req-7".into(),
                        ..Default::default()
                    },
                    is_internal: false,
                    version: "latest".into(),
                }),
            ));
        server.tick();
    }

    /// (success count, [(key, params)]) of one CommandOutput.
    type Received = (u32, Vec<(String, Vec<String>)>);

    /// Every CommandOutput the player received.
    fn outputs(rx: &mut mpsc::Receiver<McpePacket>) -> Vec<Received> {
        let mut out = Vec::new();
        while let Ok(packet) = rx.try_recv() {
            if let McpePacketData::CommandOutputPacket(packet) = packet.data {
                // BDS does not repeat the request's id to a player.
                assert_eq!(&*packet.origin_data.request_id, "");
                assert_eq!(&*packet.output.output_type, "alloutput");
                out.push((
                    packet.output.success_count,
                    packet
                        .output
                        .output_messages
                        .iter()
                        .map(|m| {
                            (
                                m.message_id.to_string(),
                                m.parameters.iter().map(|p| p.to_string()).collect(),
                            )
                        })
                        .collect(),
                ));
            }
        }
        out
    }

    /// Where the mobs are, to the millimetre: a mob summoned in the air has
    /// already made its first move (BDS's 1e-5 spawn fall) in the summon tick.
    fn mob_positions(server: &mut super::super::GameServer) -> Vec<DVec3> {
        let world = server.ecs.world_mut();
        world
            .query_filtered::<&Position, With<crate::entity::mob::MobKind>>()
            .iter(world)
            .map(|position| (position.0 * 1000.0).round() / 1000.0)
            .collect()
    }

    #[test]
    fn members_get_the_bds_permission_error_for_operator_commands() {
        let (mut server, player, mut rx) = test_server(false);
        command(&mut server, player, "/summon minecraft:cow 6 70 9");
        assert!(mob_positions(&mut server).is_empty());
        assert_eq!(
            outputs(&mut rx),
            [(
                0,
                vec![(
                    "commands.generic.error.permissions".to_owned(),
                    vec!["summon".to_owned()]
                )]
            )]
        );
    }

    #[test]
    fn operators_summon_at_absolute_relative_and_own_positions() {
        let (mut server, player, mut rx) = test_server(true);
        command(&mut server, player, "/summon minecraft:cow 6 70 9");
        assert_eq!(mob_positions(&mut server), [DVec3::new(6.5, 70.0, 9.5)]);
        assert_eq!(
            outputs(&mut rx),
            [(1, vec![("commands.summon.success".to_owned(), vec![])])]
        );

        let (mut server, player, _rx) = test_server(true);
        command(&mut server, player, "/summon cow ~2 ~ ~-1.5");
        assert_eq!(mob_positions(&mut server), [DVec3::new(5.5, 64.0, 2.0)]);

        let (mut server, player, _rx) = test_server(true);
        command(&mut server, player, "/summon cow");
        assert_eq!(mob_positions(&mut server), [DVec3::new(3.5, 64.0, 3.5)]);
    }

    #[test]
    fn unknown_and_unsummonable_actor_types_are_syntax_errors() {
        // The second is known, but BDS's list of actors says nobody summons it.
        for name in ["minecraft:not_a_mob", "ominous_item_spawner"] {
            let (mut server, player, mut rx) = test_server(true);
            command(&mut server, player, &format!("/summon {name}"));
            assert!(mob_positions(&mut server).is_empty());
            let syntax = "commands.generic.syntax".to_owned();
            let around = vec!["/summon ".to_owned(), name.to_owned(), String::new()];
            assert_eq!(outputs(&mut rx), [(0, vec![(syntax, around)])]);
        }
    }

    #[test]
    fn console_lines_run_with_server_permission() {
        let (mut server, _player, _rx) = test_server(false);
        let (sender, console) = ConsoleCommands::channel();
        server.ecs.world_mut().insert_resource(console);
        sender.send("summon cow 1 70 1".into()).unwrap();
        server.tick();
        assert_eq!(mob_positions(&mut server), [DVec3::new(1.5, 70.0, 1.5)]);
    }

    #[test]
    fn chat_only_queues_cancellable_event_without_delivery() {
        let mut world = World::new();
        world.insert_resource(ChatPacketQueue::default());
        world.insert_resource(ChatEvents::default());
        world.insert_resource(PendingCommands::default());
        let (tx, mut rx) = mpsc::channel(16);
        let entity = world
            .spawn((
                PlayerSession::new(1, "Alice".into(), None, None, tx),
                PlayerName("Alice".into()),
                PlayerUuid(uuid::Uuid::nil()),
            ))
            .id();
        let packet = TextPacket {
            localize: false,
            body: TextPacketBody::AuthorAndMessage(TextPacketPayloadAuthorAndMessage {
                message_type: TextPacketPayloadAuthorAndMessageMessageType::Chat,
                player_name: "spoofed".into(),
                message: "hello".into(),
            }),
            senders_xuid: "".into(),
            platform_id: "".into(),
            filtered_message: None,
        };
        world
            .resource_mut::<ChatPacketQueue>()
            .0
            .push((entity, 1, ChatAction::Text(packet)));
        world.run_system_once(apply_chat_and_commands).unwrap();
        assert!(rx.try_recv().is_err());
        assert!(matches!(&world.resource::<ChatEvents>().0[..],
            [ServerEvent::PlayerChat { entity: sender, message, .. }]
                if *sender == entity && message == "hello"));
    }
}
