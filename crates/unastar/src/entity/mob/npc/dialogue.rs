//! Talking to NPCs: what a client may ask of one, and what it is shown.
//!
//! A dialogue opens in two ways. A player uses the NPC (`Interact` NPC-open, or
//! its item use on the actor) and its own client draws the screen from the
//! actor data; or the server sends the screen (`NpcDialogue`), for `/dialogue
//! open` and for a player `/dialogue change` gave a scene of its own. The client
//! then reports with `NpcRequest`, and an operator's client edits the NPC with
//! the same packet.
//!
//! The client is not believed (decision 0111):
//!
//! - An answer only counts for the dialogue this player has open
//!   ([`OpenDialogue`], set by the server alone), and each part of it once: the
//!   opening commands, one button, the closing commands. The commands are those
//!   the server has; the packet only names a button.
//! - What the player may do is asked again when the answer arrives, and how near
//!   the NPC is: within reach if the player used it, in ticking range if a
//!   command opened it. A player answers once of each kind in a tick.
//! - The commands run as the NPC ([`source`]), at the level `/dialogue` itself
//!   needs, never as the player and never as the console. `@initiator` is the
//!   player.
//! - Only an operator in creative, within reach, edits an NPC.
//! - Every request takes from the player's relay budget
//!   (`client_packets::limits`), and one over [`MAX_ACTIONS_BYTES`] is dropped.
//!
//! No recording of BDS has any of this. The packets' meaning is that of their
//! public description, the limits are ours.

use std::collections::HashSet;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    EnumsInteractPacketPayloadAction, EnumsNpcDialoguePacketPayloadNpcDialogueActionType,
    EnumsNpcRequestPacketPayloadRequestType as Request,
};
use jolyne::valentine::{InteractPacket, McpePacket, NpcDialoguePacket, NpcRequestPacket};

use super::actions::{CommandLine, MAX_ACTIONS_BYTES, NpcActions, Trigger};
use super::scenes::{DialogueScenes, Scene};
use super::{Npc, NpcConfig, edit};
use crate::command::context::SourceKind;
use crate::command::exec::Kicked;
use crate::command::{CommandSource, Operator};
use crate::dimension::ActorRef;
use crate::entity::components::{GameMode, Health, PlayerSession, Position, Rotation, RuntimeId};
use crate::entity::mob::interaction::interact::within_reach;
use crate::entity::mob::state::Persistent;
use crate::entity::send_range::{chunk_of, in_range};
use crate::server::game::client_packets::limits;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::world::scoreboard::PlayerUniqueId;

/// The longest name and text an operator may give an NPC, in characters.
const MAX_NAME: usize = 256;
const MAX_TEXT: usize = 4096;

/// What clients asked of NPCs this tick, in the order it arrived.
#[derive(Resource, Debug, Default)]
pub struct NpcInputs(Vec<(Entity, NpcInput)>);

#[derive(Debug)]
enum NpcInput {
    /// Opens the dialogue of the actor with this runtime id.
    Open(u64),
    Request(NpcRequestPacket),
}

/// How a dialogue came to a player's screen, and so how near the NPC has to
/// be when the player answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenedBy {
    /// The player used the NPC: within reach.
    Use,
    /// `/dialogue open`: in the player's ticking range.
    Command,
}

/// The dialogue a player has on its screen, as far as the server knows, and
/// which of its parts were answered.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub struct OpenDialogue {
    npc: Entity,
    /// The scene shown; `None` for what the NPC itself says.
    scene: Option<Arc<Scene>>,
    /// The server sent the screen.
    sent: bool,
    opened_by: OpenedBy,
    opening_ran: bool,
    button_pressed: bool,
}

/// The player an NPC runs commands for, while it does.
#[derive(Resource, Debug, Clone, Copy)]
pub struct Initiator(pub ActorRef);

/// Note an `Interact` NPC-open.
pub fn queue_open(world: &mut World, player: Entity, packet: &InteractPacket) {
    if packet.action == EnumsInteractPacketPayloadAction::NpcOpen {
        let target = packet.target_runtime_id.actor_runtime_id;
        queue(world, player, NpcInput::Open(target));
    }
}

/// Note an `NpcRequest`.
pub fn queue_request(world: &mut World, player: Entity, packet: NpcRequestPacket) {
    if packet.actions.len() <= MAX_ACTIONS_BYTES {
        queue(world, player, NpcInput::Request(packet));
    }
}

fn queue(world: &mut World, player: Entity, input: NpcInput) {
    if limits::take(world, player, 0) {
        let mut inputs = world.get_resource_or_init::<NpcInputs>();
        inputs.0.push((player, input));
    }
}

/// System (exclusive, `PacketApplySet`, after the players' own commands, which are
/// carried out on arrival, and before the console's).
pub fn apply_npc_inputs(world: &mut World) {
    let inputs = std::mem::take(&mut world.get_resource_or_init::<NpcInputs>().0);
    // Opening a dialogue anew does not let a player answer twice in a tick.
    let mut answered = HashSet::new();
    for (player, input) in inputs {
        // Left, or kicked by an earlier input of this tick.
        if world.get_entity(player).is_err() || world.get::<Kicked>(player).is_some() {
            continue;
        }
        match input {
            NpcInput::Open(runtime_id) => {
                if let Some(npc) = npc_by_runtime_id(world, runtime_id) {
                    used(world, player, npc);
                }
            }
            NpcInput::Request(request) => requested(world, player, &request, &mut answered),
        }
    }
}

fn npc_by_runtime_id(world: &mut World, runtime_id: u64) -> Option<Entity> {
    let mut npcs = world.query_filtered::<(Entity, &RuntimeId), With<Npc>>();
    npcs.iter(world)
        .find(|(_, id)| id.0 as u64 == runtime_id)
        .map(|(npc, _)| npc)
}

/// Whether `player` may answer NPCs at all: alive, no spectator, and allowed
/// to use what stands in the world.
fn may_talk(world: &World, player: Entity) -> bool {
    !world.get::<Health>(player).is_some_and(Health::is_dead)
        && world
            .get::<GameMode>(player)
            .is_some_and(|mode| *mode != GameMode::Spectator)
        && may(world, player, Ability::DoorsAndSwitches)
}

/// `player` uses `target`: whether that is an NPC, whose dialogue then opens if
/// the player may talk to it.
pub fn used(world: &mut World, player: Entity, target: Entity) -> bool {
    let Some(npc) = world.get::<Npc>(target) else {
        return false;
    };
    let own_scene = world
        .get::<PlayerUniqueId>(player)
        .and_then(|id| npc.player_scenes.get(&id.0))
        .and_then(|tag| world.get_resource::<DialogueScenes>()?.get(tag))
        .cloned();
    if !may_talk(world, player) || !within_reach(world, player, target) {
        return true;
    }
    if own_scene.is_some() {
        send(world, player, target, own_scene, OpenedBy::Use);
    } else {
        // The client draws it by itself.
        world
            .entity_mut(player)
            .insert(OpenDialogue::new(target, None, false, OpenedBy::Use));
    }
    true
}

impl OpenDialogue {
    fn new(npc: Entity, scene: Option<Arc<Scene>>, sent: bool, opened_by: OpenedBy) -> Self {
        Self {
            npc,
            scene,
            sent,
            opened_by,
            opening_ran: false,
            button_pressed: false,
        }
    }
}

/// Send `player` the dialogue of `npc`: `scene`, or what the NPC itself says.
/// The one it had open is over.
pub fn send(
    world: &mut World,
    player: Entity,
    npc: Entity,
    scene: Option<Arc<Scene>>,
    opened_by: OpenedBy,
) {
    let (Some(state), Some(id)) = (world.get::<Npc>(npc), world.get::<RuntimeId>(npc)) else {
        return;
    };
    let mut packet = NpcDialoguePacket {
        npc_id_raw_id: id.0 as u64,
        npc_dialogue_action_type: EnumsNpcDialoguePacketPayloadNpcDialogueActionType::Open,
        npc_name: state.name.as_str().into(),
        ..NpcDialoguePacket::default()
    };
    match &scene {
        Some(scene) => {
            packet.dialogue = scene.text.as_str().into();
            packet.scene_name = scene.tag.as_str().into();
            packet.action_json = scene.actions.to_string().into();
            if let Some(name) = &scene.name {
                packet.npc_name = name.as_str().into();
            }
        }
        None => {
            packet.dialogue = state.text.as_str().into();
            packet.action_json = state.actions.to_string().into();
        }
    }
    let Some(session) = world.get::<PlayerSession>(player) else {
        return;
    };
    if session.send(McpePacket::from(packet)) {
        world
            .entity_mut(player)
            .insert(OpenDialogue::new(npc, scene, true, opened_by));
    }
}

/// Put `scene` on `npc` itself, for everybody without a scene of their own.
pub fn put_scene(world: &mut World, npc: Entity, scene: &Scene) {
    edit(world, npc, |npc| {
        if let Some(name) = &scene.name {
            npc.name.clone_from(name);
        }
        npc.text.clone_from(&scene.text);
        npc.set_actions(scene.actions.clone());
        npc.player_scenes.clear();
    });
}

/// Show `player` the scene `tag` whenever it uses `npc`.
pub fn keep_scene(world: &mut World, npc: Entity, player: PlayerUniqueId, tag: &str) {
    edit(world, npc, |npc| npc.keep_scene(player.0, tag));
}

fn requested(
    world: &mut World,
    player: Entity,
    request: &NpcRequestPacket,
    answers: &mut HashSet<(Entity, Request)>,
) {
    let runtime_id = request.npc_runtime_id.actor_runtime_id;
    let Some(npc) = npc_by_runtime_id(world, runtime_id) else {
        // It is gone, and so is what it said.
        world.entity_mut(player).remove::<OpenDialogue>();
        return;
    };
    match request.request_type {
        Request::Executeopeningcommands
        | Request::Executeaction
        | Request::Executeclosingcommands => {
            if answered(
                world,
                player,
                npc,
                request,
                answers.contains(&(player, request.request_type)),
            ) {
                answers.insert((player, request.request_type));
            }
        }
        Request::Setname | Request::Setskin | Request::Setinteracttext | Request::Setactions => {
            if may_edit(world, player, npc) {
                change(world, npc, request);
            }
        }
        Request::Unknown(_) => {}
    }
}

/// Only an operator in creative, within reach of the NPC.
fn may_edit(world: &World, player: Entity, npc: Entity) -> bool {
    world.get::<Operator>(player).is_some()
        && world.get::<GameMode>(player) == Some(&GameMode::Creative)
        && within_reach(world, player, npc)
}

fn change(world: &mut World, npc: Entity, request: &NpcRequestPacket) {
    let text: &str = &request.actions;
    match request.request_type {
        Request::Setname if !text.is_empty() && text.chars().count() <= MAX_NAME => {
            edit(world, npc, |npc| npc.name = text.to_owned());
        }
        Request::Setinteracttext if text.chars().count() <= MAX_TEXT => {
            edit(world, npc, |npc| npc.text = text.to_owned());
        }
        Request::Setskin => {
            let skin = i32::from(request.action_index);
            let known = world
                .get::<NpcConfig>(npc)
                .is_some_and(|config| config.skins.contains(&skin));
            if known {
                edit(world, npc, |npc| npc.skin = skin);
            }
        }
        Request::Setactions => match text.parse::<NpcActions>() {
            Ok(actions) => edit(world, npc, |npc| npc.set_actions(actions)),
            Err(error) => {
                tracing::debug!(%error, "Ignoring an NPC's actions");
                return;
            }
        },
        _ => return,
    }
    world.entity_mut(npc).insert(Persistent);
}

/// Whether `player` is sent the actors where `npc` is, the range `/dialogue`
/// opens one in. Provisional: BDS speaks of the player's ticking range.
pub fn in_ticking_range(world: &World, player: Entity, npc: Entity) -> bool {
    let chunk = |actor| world.get::<Position>(actor).map(|at| chunk_of(at.0));
    chunk(player)
        .zip(chunk(npc))
        .is_some_and(|(player, npc)| in_range(player, npc))
}

/// The player opened, answered or closed a dialogue of `npc`. Whether that
/// counted as this tick's answer of its kind; with one `already`, it does not.
fn answered(
    world: &mut World,
    player: Entity,
    npc: Entity,
    request: &NpcRequestPacket,
    already: bool,
) -> bool {
    let near = match world.get::<OpenDialogue>(player).map(|open| open.opened_by) {
        Some(OpenedBy::Use) => within_reach(world, player, npc),
        Some(OpenedBy::Command) => in_ticking_range(world, player, npc),
        None => false,
    };
    let allowed = near && !already && may_talk(world, player);
    let own_actions = world.get::<Npc>(npc).map(|npc| npc.actions.clone());
    let Some(mut open) = world.get_mut::<OpenDialogue>(player) else {
        return false;
    };
    let other_scene = open
        .scene
        .as_ref()
        .is_some_and(|scene| *scene.tag != *request.scene_name);
    if open.npc != npc || other_scene {
        return false;
    }
    if !allowed {
        // Whatever it was, a closed screen is closed.
        if request.request_type == Request::Executeclosingcommands {
            world.entity_mut(player).remove::<OpenDialogue>();
        }
        return false;
    }
    let scene_actions = open.scene.as_ref().map(|scene| scene.actions.clone());
    let actions = scene_actions.or(own_actions).unwrap_or_default();
    let commands: Vec<CommandLine>;
    let mut close = false;
    match request.request_type {
        Request::Executeopeningcommands if !open.opening_ran && !open.button_pressed => {
            open.opening_ran = true;
            commands = actions.on(Trigger::Opening).cloned().collect();
        }
        Request::Executeaction if !open.button_pressed => {
            let Some(button) = actions.button(request.action_index) else {
                return false;
            };
            open.button_pressed = true;
            close = open.sent;
            commands = button.to_vec();
        }
        Request::Executeclosingcommands => {
            commands = actions.on(Trigger::Closing).cloned().collect();
            world.entity_mut(player).remove::<OpenDialogue>();
        }
        _ => return false,
    }
    if close {
        close_screen(world, player, npc);
    }
    run(world, npc, player, &commands);
    true
}

/// Take a screen the server sent away again, once a button was pressed.
/// Provisional: public server software does so.
fn close_screen(world: &World, player: Entity, npc: Entity) {
    let (Some(session), Some(id)) = (
        world.get::<PlayerSession>(player),
        world.get::<RuntimeId>(npc),
    ) else {
        return;
    };
    let _ = session.send(McpePacket::from(NpcDialoguePacket {
        npc_id_raw_id: id.0 as u64,
        npc_dialogue_action_type: EnumsNpcDialoguePacketPayloadNpcDialogueActionType::Close,
        ..NpcDialoguePacket::default()
    }));
}

/// `player` leaves the NPC's world: a screen the server sent goes away, and
/// nothing it answers later counts.
pub(crate) fn leave(world: &mut World, player: Entity) {
    let Ok(mut entity) = world.get_entity_mut(player) else {
        return;
    };
    if let Some(open) = entity.take::<OpenDialogue>()
        && open.sent
    {
        close_screen(world, player, open.npc);
    }
}

/// The source an NPC's commands run with: the NPC, at its place, with the
/// level operators run commands at and no player's rights behind it.
fn source(world: &World, npc: Entity) -> CommandSource {
    let rotation = world.get::<Rotation>(npc).copied().unwrap_or_default();
    let position = world.get::<Position>(npc).map_or(DVec3::ZERO, |at| at.0);
    let name = world
        .get::<Npc>(npc)
        .map_or_else(String::new, |npc| npc.name.clone());
    CommandSource {
        yaw: rotation.yaw,
        pitch: rotation.pitch,
        ..CommandSource::stored_command(
            world,
            SourceKind::Actor(ActorRef::of(world, npc)),
            position,
            name,
        )
    }
}

fn run(world: &mut World, npc: Entity, player: Entity, commands: &[CommandLine]) {
    if commands.is_empty() {
        return;
    }
    let source = source(world, npc);
    world.insert_resource(Initiator(ActorRef::of(world, player)));
    for command in commands {
        let output = crate::command::execute(world, source.clone(), &command.line);
        if !output.is_success() {
            tracing::debug!(command = %command.line, ?output, "An NPC's command failed");
        }
    }
    world.remove_resource::<Initiator>();
}
