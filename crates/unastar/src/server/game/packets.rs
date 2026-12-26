//! Packet routing.
//!
//! What a player does goes into that player's queue (`packet_apply`), in the order it
//! was sent. The other packets are pushed into a typed queue Resource, which the
//! corresponding domain system drains during `PacketApplySet`, or are answered here.

use tracing::{debug, info, warn};

use super::GameServer;
use super::packet_apply::{self, Step};
use super::packet_order::{Timing, timing};
use super::packet_queues::*;
use crate::dimension::travel::exchange;
use crate::dimension::{ActorRef, Dimension, OnlinePlayers, enter};
use crate::network::{InboundPacket, SessionId};
use bevy_ecs::prelude::Entity;
use jolyne::valentine::{
    BorrowedMcpePacket, BorrowedMcpePacketData, McpePacket, McpePacketArgs, McpePacketData,
    McpePacketName, PlayerAuthInputPacketView,
};
use valentine::bedrock::codec::BedrockSized;

impl GameServer {
    /// Routes what the sessions sent this tick, in the given order: the
    /// packets of one dimension's players after the other's, so that each
    /// dimension is entered once.
    pub fn route_packets(&mut self, packets: Vec<(SessionId, InboundPacket)>) {
        let home = Dimension::of(self.ecs.world());
        let online = self.ecs.world().resource::<OnlinePlayers>();
        let place = |session_id| online.get(session_id).map_or(home, ActorRef::dimension);
        let mut by_dimension: Vec<(Dimension, (SessionId, InboundPacket))> = packets
            .into_iter()
            .map(|packet| (place(packet.0), packet))
            .collect();
        by_dimension.sort_by_key(|(dimension, _)| *dimension);
        for (dimension, (session_id, (packet_args, packet))) in by_dimension {
            enter(self.ecs.world_mut(), dimension);
            self.route_packet(session_id, packet_args, *packet);
        }
        enter(self.ecs.world_mut(), home);
    }

    /// Route an inbound packet into the appropriate domain queue.
    ///
    /// Called from the main tick loop before ECS tick runs. Pushes the
    /// packet data into a typed queue Resource so the domain system can
    /// process it during `PacketApplySet`. The queues are those of the player's
    /// dimension.
    pub fn route_packet(
        &mut self,
        session_id: SessionId,
        packet_args: McpePacketArgs,
        packet: BorrowedMcpePacket,
    ) {
        let online = self.ecs.world().resource::<OnlinePlayers>();
        let Some(player) = online.get(session_id) else {
            return;
        };
        self.in_dimension(player.dimension(), |server| {
            server.route_here(player.entity(), session_id, packet_args, packet);
        });
    }

    /// [`Self::route_packet`] for a player of the current dimension.
    fn route_here(
        &mut self,
        entity: Entity,
        session_id: SessionId,
        packet_args: McpePacketArgs,
        packet: BorrowedMcpePacket,
    ) {
        // A client `Disconnect` ends the session's network task. The tick loop's normal
        // leave path then saves and despawns the player, and `despawn_player` queues the
        // plugin `PlayerQuit`; despawning here would leave that save with no player.
        if packet.packet_id() == McpePacketName::DisconnectPacket {
            info!(session_id, "Client sent disconnect packet");
            return;
        }

        // Route by packet type into domain queues
        let world = self.ecs.world_mut();
        // A kicked player is gone, although its connection closes a little
        // later.
        if world.get::<crate::command::exec::Kicked>(entity).is_some() {
            return;
        }
        // After a malformed input, nothing more from the client counts while
        // the network layer closes its connection (BDS stops reading it).
        if world.get::<MalformedInput>(entity).is_some() {
            return;
        }
        if exchange::drops(world, entity, packet.packet_id()) {
            return;
        }
        // Before it counts as an input for anything.
        if let BorrowedMcpePacketData::PlayerAuthInputPacket(input) = &packet.data
            && has_no_number(input)
        {
            debug!(
                session_id,
                "Dropped a PlayerAuthInput with a number that is none"
            );
            return;
        }

        match packet {
            // ── Movement ──────────────────────────────────────────────────
            BorrowedMcpePacket {
                data: BorrowedMcpePacketData::PlayerActionPacket(pk),
                ..
            } => {
                if pk.action == jolyne::valentine::types::EnumsPlayerActionType::Respawn {
                    if let Some(mut q) = world
                        .get_resource_mut::<crate::entity::player_life::respawn::RespawnQueue>()
                    {
                        q.0.push(entity);
                    }
                } else if pk.action == jolyne::valentine::types::EnumsPlayerActionType::StopSleeping
                {
                    world
                        .get_resource_or_init::<crate::entity::player_life::sleep::WakeQueue>()
                        .0
                        .push((entity, crate::entity::player_life::sleep::WakeCause::Woken));
                } else if pk.action
                    == jolyne::valentine::types::EnumsPlayerActionType::ChangeDimensionAck
                {
                    exchange::acknowledged(world, entity);
                } else if super::movement::does_something(&pk.action)
                    && !exchange::arriving(world, entity)
                {
                    packet_apply::queue(world, entity, Step::Toggle(pk.into()));
                }
            }
            // ── Chat & Commands ───────────────────────────────────────────
            BorrowedMcpePacket {
                data: BorrowedMcpePacketData::CommandRequestPacket(pk),
                ..
            } => {
                if let Some(mut q) = world.get_resource_mut::<ChatPacketQueue>() {
                    q.0.push((entity, session_id, ChatAction::Command(pk.into())));
                }
            }

            // ── Chunks ────────────────────────────────────────────────────
            BorrowedMcpePacket {
                data: BorrowedMcpePacketData::RequestChunkRadiusPacket(req),
                ..
            } => {
                if let Some(mut q) = world.get_resource_mut::<ChunkPacketQueue>() {
                    q.0.push((entity, ChunkAction::RadiusRequest(req.into())));
                }
            }
            BorrowedMcpePacket {
                data: BorrowedMcpePacketData::SubChunkRequestPacket(req),
                ..
            } => {
                if let Some(mut q) = world.get_resource_mut::<ChunkPacketQueue>() {
                    q.0.push((entity, ChunkAction::SubchunkRequest(req.into())));
                }
            }

            // ── Inventory ─────────────────────────────────────────────────
            BorrowedMcpePacket {
                data: BorrowedMcpePacketData::ContainerClosePacket(pk),
                ..
            } => {
                if let Some(mut q) = world.get_resource_mut::<InventoryPacketQueue>() {
                    q.0.push((entity, InventoryAction::ContainerClose(pk.into())));
                }
            }
            // A client's performance numbers, for creators' tools: dropped
            // before their lists are copied.
            BorrowedMcpePacket {
                data: BorrowedMcpePacketData::ServerboundDiagnosticsPacket(_),
                ..
            } => {}
            other => match other.into_owned(packet_args) {
                Ok(packet) => Self::route_owned_packet(world, entity, session_id, packet),
                Err(error) => {
                    warn!(session_id, ?error, "Failed to materialize borrowed packet");
                }
            },
        }
    }

    pub(super) fn route_owned_packet(
        world: &mut bevy_ecs::world::World,
        entity: bevy_ecs::prelude::Entity,
        session_id: SessionId,
        packet: McpePacket,
    ) {
        if let McpePacketData::PlayerAuthInputPacket(pk) = &packet.data
            && has_creative_destroy(pk)
        {
            refuse_malformed_input(world, entity);
            return;
        }
        // What the player does waits for its turn, in the order it was sent.
        if matches!(timing(&packet.data), Timing::Input | Timing::WithNextInput) {
            match Step::of(packet.data) {
                Some(step) => packet_apply::queue(world, entity, step),
                None => warn!(session_id, "A packet of a player's queue has no step"),
            }
            return;
        }
        match packet.data {
            McpePacketData::TextPacket(pk) => {
                if super::client_packets::limits::take(world, entity, pk.encoded_size())
                    && !super::commands::refuse_chat(world, entity)
                    && let Some(mut q) = world.get_resource_mut::<ChatPacketQueue>()
                {
                    q.0.push((entity, session_id, ChatAction::Text(pk)));
                }
            }
            McpePacketData::ItemStackRequestPacket(pk) => {
                if let Some(mut q) = world.get_resource_mut::<InventoryPacketQueue>() {
                    q.0.push((entity, InventoryAction::ItemStackRequest(pk)));
                }
            }
            McpePacketData::InteractPacket(pk) => {
                crate::entity::riding::requests::queue(world, entity, &pk);
                crate::entity::mob::npc::dialogue::queue_open(world, entity, &pk);
                if let Some(mut q) = world.get_resource_mut::<InventoryPacketQueue>() {
                    q.0.push((entity, InventoryAction::Interact(pk)));
                }
            }
            McpePacketData::NpcRequestPacket(pk) => {
                crate::entity::mob::npc::dialogue::queue_request(world, entity, pk);
            }
            McpePacketData::InventoryTransactionPacket(pk) => {
                if let Some(mut q) = world.get_resource_mut::<InventoryPacketQueue>() {
                    q.0.push((entity, InventoryAction::Transaction(pk)));
                }
            }
            McpePacketData::RespawnPacket(pk) => {
                // Only the client-ready state is the client's to send.
                if pk.state == jolyne::valentine::types::EnumsPlayerRespawnState::ClientReadyToSpawn
                    && let Some(mut q) = world
                        .get_resource_mut::<crate::entity::player_life::respawn::RespawnQueue>()
                {
                    q.0.push(entity);
                }
            }
            McpePacketData::MovePlayerPacket(_) => {
                // Intentionally ignored — use PlayerAuthInput instead
            }
            McpePacketData::AnimatePacket(pk) => {
                if super::client_packets::limits::take(world, entity, pk.encoded_size()) {
                    crate::server::broadcast::relay_player_swing(world, entity, &pk);
                }
            }
            McpePacketData::ActorEventPacket(pk) => {
                super::client_packets::relay_eating(world, entity, &pk);
            }
            McpePacketData::PlayerSkinPacket(pk) => {
                super::appearance::skin::change_requested(world, entity, *pk);
            }
            McpePacketData::RequestAbilityPacket(pk) => {
                super::client_packets::permissions::ability_requested(world, entity, &pk);
            }
            McpePacketData::RequestPermissionsPacket(pk) => {
                super::client_packets::permissions::permissions_requested(world, entity, &pk);
            }
            McpePacketData::SetDifficultyPacket(pk) => {
                super::client_packets::settings::difficulty_requested(world, entity, &pk);
            }
            McpePacketData::SetPlayerGameTypePacket(pk) => {
                super::client_packets::settings::game_type_requested(world, entity, &pk);
            }
            McpePacketData::SetDefaultGameTypePacket(pk) => {
                super::client_packets::settings::default_game_type_requested(world, entity, &pk);
            }
            McpePacketData::ModalFormResponsePacket(pk) => {
                super::forms::answered(world, entity, &pk);
            }
            McpePacketData::SetPlayerInventoryOptionsPacket(pk) => {
                super::client_packets::screens::inventory_changed(world, entity, &pk);
            }
            McpePacketData::SetPlayerFurnaceOptionsPacket(pk) => {
                super::client_packets::screens::furnace_changed(world, entity, &pk);
            }
            McpePacketData::SettingsCommandPacket(pk) => {
                super::commands::settings_command(world, entity, pk);
            }
            McpePacketData::CommandBlockUpdatePacket(pk) => {
                super::operator_blocks::command_block_requested(world, entity, &pk);
            }
            McpePacketData::StructureBlockUpdatePacket(pk) => {
                super::operator_blocks::structure_block_requested(world, entity, &pk);
            }
            McpePacketData::StructureTemplateDataRequestPacket(pk) => {
                super::operator_blocks::structure_data_requested(world, entity, &pk);
            }
            // The server plays the sounds itself; a client's would let it
            // play any sound anywhere (`client_packets`).
            McpePacketData::LevelSoundEventPacket(_) => {
                super::client_packets::throw_out(world, entity);
            }
            // Relayed or answered as BDS does (`client_packets`).
            McpePacketData::EmotePacket(pk) => {
                super::client_packets::relay_emote(world, entity, &pk);
            }
            McpePacketData::PlayerToggleArmorVisibilityRequestPacket(pk) => {
                crate::entity::player_life::actor_data::hide_armor(world, entity, pk.hide_armor);
            }
            McpePacketData::EmoteListPacket(pk) => {
                super::client_packets::relay_emote_list(world, entity, &pk);
            }
            McpePacketData::BookEditPacket(pk) => {
                super::books::apply_book_edit(world, entity, &pk);
            }
            McpePacketData::PlayerToggleCrafterSlotRequestPacket(pk) => {
                super::containers::toggle_slot(world, entity, &pk);
            }
            McpePacketData::PositionTrackingDbClientRequestPacket(pk) => {
                super::lodestone::answer(world, entity, &pk);
            }
            McpePacketData::LecternUpdatePacket(pk) => {
                super::utility::turn_page(world, entity, &pk);
            }
            McpePacketData::ClientCacheStatusPacket(pk) => {
                super::client_packets::blob_cache_claimed(world, entity, &pk);
            }
            McpePacketData::MapInfoRequestPacket(pk) => {
                super::maps::requested(world, entity, &pk);
            }
            // The server makes the locked map when the table is used, under an
            // id of its own (`maps`).
            McpePacketData::MapCreateLockedCopyPacket(pk) => {
                super::maps::locked_copy_asked(world, entity, &pk);
            }
            McpePacketData::ShowCreditsPacket(pk) => {
                crate::dimension::portal::end::credits_over(world, entity, &pk);
            }
            McpePacketData::ServerboundLoadingScreenPacket(pk) => {
                exchange::loading_screen(world, entity, &pk);
            }
            McpePacketData::ClientCacheBlobStatusPacket(pk) => {
                super::client_packets::answer_blob_status(world, entity, &pk);
            }
            McpePacketData::ServerboundDataDrivenScreenClosedPacket(pk) => {
                super::client_packets::screen_closed(world, entity, &pk);
            }
            // BDS 1.26.51 answers none of these (`client_packets`).
            McpePacketData::PartyChangedPacket(_)
            | McpePacketData::ResourcePacksReadyForValidationPacket(_) => {}
            // BDS 1.26.51 answers none of these either; the plugin that asked hears.
            McpePacketData::ServerboundDataStorePacket(pk) => {
                super::shown::data_changed(world, entity, &pk);
            }
            McpePacketData::PartyDestinationCookieResponsePacket(pk) => {
                super::shown::party_answered(world, entity, &pk);
            }
            McpePacketData::ScriptMessagePacket(pk) => {
                super::shown::script_said(world, entity, &pk);
            }
            McpePacketData::ClientCameraAimAssistPacket(pk) => {
                crate::command::exec::camera_reported(world, entity, &pk);
            }
            McpePacketData::SimpleEventPacket(pk) => {
                super::client_packets::settings::commands_asked(world, entity, &pk);
            }
            // Nothing here depends on them, and none may change anything: they
            // ask for a second login on this connection or pack settings
            // (docs/research/unsent-packets-bds-1.26.51.md).
            McpePacketData::SubClientLoginPacket(_)
            | McpePacketData::AutomationClientConnectPacket(_)
            | McpePacketData::ServerSettingsRequestPacket(_)
            | McpePacketData::StructureTemplateDataResponsePacket(_)
            | McpePacketData::ClientMovementPredictionSyncPacket(_)
            | McpePacketData::UpdateClientOptionsPacket(_)
            | McpePacketData::ServerboundPackSettingChangePacket(_) => {}
            McpePacketData::BlockActorDataPacket(pk) => {
                let pos = glam::IVec3::new(
                    pk.block_position.x,
                    pk.block_position.y,
                    pk.block_position.z,
                );
                super::signs::client_edit(world, entity, pos, &pk.actor_data_tags);
            }
            McpePacketData::SetLocalPlayerAsInitializedPacket(_) => {
                // Ends the streamed spawn; jolyne's receive path checked its runtime ID.
            }
            _other => {
                debug!(session_id, "Unhandled packet");
            }
        }
    }
}

/// The air-use request an inventory transaction makes, if any: `ItemUse`
/// with action `Use` (click air) or any `ItemRelease`.
pub(super) fn air_use(
    transaction: &jolyne::valentine::types::InventoryTransactionPacketTransaction,
) -> Option<super::item_use::UseRequest> {
    use super::item_use::UseRequest;
    use jolyne::valentine::types::{
        EnumsItemReleaseInventoryTransactionActionType as Release,
        EnumsItemUseInventoryTransactionActionType as ItemUse,
        InventoryTransactionPacketTransaction as T,
    };
    match transaction {
        T::ItemUseInventoryTransaction(use_item) if use_item.action_type == ItemUse::Use => {
            let place = &use_item.position;
            Some(UseRequest::UseAirNaming {
                place: glam::IVec3::new(place.x, place.y, place.z),
                face: use_item.face,
            })
        }
        T::ItemUseInventoryTransaction(use_item)
            if use_item.action_type == ItemUse::UseAsAttack =>
        {
            Some(UseRequest::AttackAir)
        }
        T::ItemReleaseInventoryTransaction(release) => match release.action_type {
            Release::Release => Some(UseRequest::Release),
            Release::Use => Some(UseRequest::Consume),
            Release::Unknown(_) => None,
        },
        _ => None,
    }
}

/// Whether a number of `input` is NaN or infinite. BDS 1.26.51 throws such an input away
/// whole, without an answer: the player neither moves nor turns, and goes on with its old
/// speed with the next good one (`tools/movement-diff/corpus-nan.json` for the pitch, and
/// for the others `odd_numbers.json` of the technical measurements), also for what this
/// server does not read. Only the rotation of a vehicle may be any number there, asked of a
/// player that rides nothing.
fn has_no_number(input: &PlayerAuthInputPacketView) -> bool {
    let vectors = [&input.position, &input.pos_delta, &input.camera_orientation];
    let pairs = [
        &input.player_rotation,
        &input.interact_rotation,
        &input.move_vector,
        &input.analog_move_vector,
        &input.raw_move_vector,
    ];
    let vectors = vectors.iter().flat_map(|of| [of.x, of.y, of.z]);
    let pairs = pairs.iter().flat_map(|of| [of.x, of.y]);
    vectors
        .chain(pairs)
        .chain([input.player_head_rotation])
        .any(|number| !number.is_finite())
}

/// A client whose input was malformed: its later packets are ignored.
#[derive(bevy_ecs::prelude::Component)]
pub(crate) struct MalformedInput;

/// Whether an input carries a `CreativeDestroyBlock` block action, which BDS
/// cannot read in a `PlayerAuthInput` (captured with
/// `tools/bds-sweep/scripts/breaking-2.txt`).
fn has_creative_destroy(input: &jolyne::valentine::PlayerAuthInputPacket) -> bool {
    input.player_block_actions.as_ref().is_some_and(|actions| {
        actions.iter().any(|action| {
            action.player_action_type
                == jolyne::valentine::types::EnumsPlayerActionType::CreativeDestroyBlock
        })
    })
}

/// BDS answers such an input as a malformed packet: this terminating warning
/// (the network loop then closes the connection), and nothing of the input
/// is applied.
fn refuse_malformed_input(world: &mut bevy_ecs::world::World, entity: bevy_ecs::prelude::Entity) {
    use jolyne::valentine::{EnumsPacketViolationSeverity, EnumsPacketViolationType};
    world.entity_mut(entity).insert(MalformedInput);
    let Some(session) = world.get::<crate::entity::components::PlayerSession>(entity) else {
        return;
    };
    let _ = session.send(McpePacket::from(
        crate::network::violation::packet_violation(
            EnumsPacketViolationType::PacketMalformed,
            EnumsPacketViolationSeverity::TerminatingConnection,
            144,
            Some("PlayerAuthInputPacket: unsupported player block action type"),
        ),
    ));
}
