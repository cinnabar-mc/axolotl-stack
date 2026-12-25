use crate::command::exec::{Kicked, kick_player};
use crate::ecs::events::{ActionQueue, PluginAction};
use crate::entity::components::{PlayerSession, Position, Rotation, RuntimeEntityId};
use crate::server::game::types::system_text;
use crate::server::game::{forms, shown};
use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{
    ActorRuntimeId, DisconnectPacketMessages, EnumsConnectionDisconnectFailReason,
    EnumsContainerEnumName, EnumsPlayerPositionModeComponentPositionMode, FullContainerName,
    InventorySlotPacket, McpePacket, MovePlayerPacket, MovePlayerTeleportData, PlayerInputTick,
    Vec2, Vec3,
};
use tracing::{info, warn};

// The generated 1.26.51 MovePlayer payload exposes these legacy enum fields as
// raw i32 values. These are the wire values of Command and Player from the
// previous pre-generated facade.
const MOVE_PLAYER_TELEPORT_CAUSE_COMMAND: i32 = 3;
const MOVE_PLAYER_SOURCE_ACTOR_TYPE_PLAYER: i32 = 63;

/// Queues what a plugin call asked for, for [`process_plugin_actions`]. A
/// player it kicks is [`Kicked`] at once: the next tick runs players'
/// commands before it gets to these actions, the `Disconnect` among them.
/// Forms open and close here, as the answers they get depend on it, and what a
/// plugin shows goes out here, in the order it asked.
pub(crate) fn queue_actions(world: &mut World, actions: Vec<PluginAction>) {
    for action in actions {
        match action {
            PluginAction::ShowForm {
                entity,
                plugin_id,
                form_id,
                form,
            } => {
                forms::show(world, entity, plugin_id, form_id, &form);
                continue;
            }
            PluginAction::CloseForms { entity } => {
                forms::close(world, entity);
                continue;
            }
            PluginAction::Show {
                entity,
                plugin_id,
                show,
            } => {
                shown::show(world, entity, &plugin_id, show);
                continue;
            }
            _ => {}
        }
        if let PluginAction::Kick { entity, .. } = &action
            && let Ok(mut player) = world.get_entity_mut(*entity)
        {
            player.insert(Kicked);
        }
        world.resource_mut::<ActionQueue>().push(action);
    }
}

/// System to handle actions requested by plugins via API.
///
/// All lookups are O(1) via direct entity access — no string-based scanning.
#[allow(clippy::too_many_arguments)]
pub fn process_plugin_actions(
    mut commands: Commands,
    mut action_queue: ResMut<ActionQueue>,
    item_registry: Res<super::types::ItemRegistryResource>,
    block_registry: Res<super::types::BlockRegistryResource>,
    config: Res<super::types::ServerConfigResource>,
    mut players: Query<(
        &mut Position,
        &Rotation,
        &RuntimeEntityId,
        &PlayerSession,
        &mut crate::entity::components::MainInventory,
    )>,
    inputs: Query<&crate::entity::components::PlayerInput>,
    mut motions: Query<&mut crate::entity::player_life::authority::PlayerMotion>,
    mut falls: Query<&mut crate::entity::player_life::environment::PlayerFall>,
    mut wakes: Option<ResMut<crate::entity::player_life::sleep::WakeQueue>>,
) {
    let actions = action_queue.drain();
    let _span = tracing::info_span!("process_plugin_actions", count = actions.len()).entered();
    for action in actions {
        info!("Processing plugin action: {:?}", action);
        match action {
            // Done when they were queued ([`queue_actions`]).
            PluginAction::ShowForm { .. }
            | PluginAction::CloseForms { .. }
            | PluginAction::Show { .. } => {}
            PluginAction::SendMessage { entity, message } => {
                if let Ok((_, _, _, session, _)) = players.get(entity) {
                    let packet = system_text(&message);
                    let _ = session.send(McpePacket::from(packet));
                }
            }
            PluginAction::Teleport {
                entity,
                position: pos,
            } => {
                if let Ok((mut player_pos, rot, rid, session, _)) = players.get_mut(entity) {
                    let new_pos = DVec3::new(pos.0, pos.1, pos.2);
                    if !new_pos.as_vec3().is_finite() {
                        warn!(entity=?entity, to=?new_pos, "Plugin teleport to no place ignored");
                        continue;
                    }
                    player_pos.0 = new_pos;
                    if let Ok(mut motion) = motions.get_mut(entity) {
                        motion.teleported(new_pos);
                    }
                    if let Ok(mut fall) = falls.get_mut(entity) {
                        *fall = Default::default();
                    }
                    // A teleport wakes a sleeper; the teleport places it.
                    if let Some(wakes) = wakes.as_mut() {
                        wakes
                            .0
                            .push((entity, crate::entity::player_life::sleep::WakeCause::Moved));
                    }

                    let packet = MovePlayerPacket {
                        player_runtime_id: ActorRuntimeId {
                            actor_runtime_id: rid.0 as u64,
                        },
                        position: Vec3 {
                            x: pos.0 as f32,
                            y: pos.1 as f32,
                            z: pos.2 as f32,
                        },
                        rotation: Vec2 {
                            x: rot.pitch,
                            y: rot.yaw,
                        },
                        y_head_rotation: rot.yaw,
                        position_mode: EnumsPlayerPositionModeComponentPositionMode::Teleport,
                        on_ground: false,
                        riding_runtime_id: ActorRuntimeId {
                            actor_runtime_id: 0,
                        },
                        teleport_data: Some(MovePlayerTeleportData {
                            teleportation_cause: MOVE_PLAYER_TELEPORT_CAUSE_COMMAND,
                            source_actor_type: MOVE_PLAYER_SOURCE_ACTOR_TYPE_PLAYER,
                        }),
                        tick: inputs.get(entity).map_or(
                            PlayerInputTick { inputtick: 0 },
                            crate::entity::components::PlayerInput::wire_tick,
                        ),
                    };
                    let _ = session.send(McpePacket::from(packet));

                    info!(entity=?entity, to=?new_pos, "Plugin teleported player");
                }
            }
            PluginAction::GiveItem {
                entity,
                item_id,
                count,
            } => {
                use crate::item::ItemStack;

                if let Ok((_, _, _, session, mut inv)) = players.get_mut(entity) {
                    let Some(item) = item_registry.0.item_type(&item_id) else {
                        warn!(item_id, "Plugin requested an unknown item");
                        continue;
                    };
                    if i16::try_from(item.network_id()).is_err() {
                        warn!(
                            item_id,
                            network_id = item.network_id(),
                            "Item network ID exceeds protocol range"
                        );
                        continue;
                    };
                    let block_runtime_id =
                        crate::registry::item::item_block_state(&block_registry.0, &item_id)
                            .unwrap_or(0);
                    let Ok(runtime_id) = i32::try_from(block_runtime_id) else {
                        warn!(
                            item_id,
                            block_runtime_id, "Block runtime ID exceeds inventory range"
                        );
                        continue;
                    };
                    let effective_count = count.min(item.max_stack_size());
                    let item_stack =
                        ItemStack::new(item, effective_count).with_runtime_id(runtime_id);

                    if let Some(empty_slot) =
                        (0..inv.0.size()).find(|&i| inv.0.item(i).is_some_and(ItemStack::is_empty))
                    {
                        let effective_count = item_stack.count;
                        inv.0
                            .set_item(empty_slot, item_stack)
                            .expect("validated inventory slot");
                        info!(entity=?entity, item=%item_id, count = effective_count, requested_count = count, slot=empty_slot, "Plugin gave item");

                        let protocol_item = super::inventory::wire_item(
                            inv.0.item(empty_slot).expect("committed inventory slot"),
                            config.0.block_network_ids,
                        )
                        .expect("item fields checked before insertion");

                        let slot_packet = InventorySlotPacket {
                            container_id: 0,
                            slot: empty_slot as u32,
                            full_container_name: Some(FullContainerName {
                                container_name:
                                    EnumsContainerEnumName::Combinedhotbarandinventorycontainer,
                                dynamic_id: None,
                            }),
                            storage_item: Some(protocol_item.clone()),
                            item: protocol_item,
                        };
                        let _ = session.send(McpePacket::from(slot_packet));

                        let msg = format!("§aReceived {} x{}", item_id, effective_count);
                        let packet = system_text(&msg);
                        let _ = session.send(McpePacket::from(packet));
                    } else {
                        warn!(entity=?entity, "Inventory full, cannot give item");
                    }
                }
            }
            PluginAction::Kick { entity, reason } => {
                commands.queue(move |world: &mut World| {
                    let messages = DisconnectPacketMessages {
                        message: reason.as_str().into(),
                        filtered_message: reason.as_str().into(),
                    };
                    let reason_code = EnumsConnectionDisconnectFailReason::Disconnected;
                    if kick_player(world, entity, reason_code, messages) {
                        info!(entity=?entity, reason=%reason, "Plugin kicked player");
                    } else {
                        warn!(entity=?entity, reason=%reason, "Plugin kick target not found");
                    }
                });
            }
            PluginAction::SetBlock { position, block_id } => {
                // Through the write every other change goes through, so that
                // what stands on or in the old block hears of it.
                commands.queue(move |world: &mut World| {
                    match super::blocks::store_block(world, position.into(), block_id, true) {
                        Some(_) => info!(pos=?position, block_id, "Plugin set block"),
                        None => warn!(
                            pos=?position,
                            block_id, "Plugin set_block target chunk is not loaded"
                        ),
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::events::PluginAction;
    use crate::entity::components::{MainInventory, PlayerSession, Rotation, RuntimeEntityId};
    use crate::registry::block::BlockRegistry;
    use crate::registry::item::{ItemRegistry, test_support};
    use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};
    use jolyne::valentine::McpePacketData;
    use std::sync::Arc;
    use tokio::sync::mpsc;

    #[test]
    fn give_item_uses_effective_clamped_count_in_inventory_and_packet() {
        let mut world = World::new();
        world.insert_resource(ActionQueue::default());
        world.insert_resource(ItemRegistryResource(Arc::new(limited_item_registry())));
        world.insert_resource(BlockRegistryResource(Arc::new(BlockRegistry::new())));
        world.insert_resource(super::super::types::ServerConfigResource(Default::default()));

        let (outbound_tx, mut outbound_rx) = mpsc::channel(8);
        let player = world
            .spawn((
                Position(DVec3::ZERO),
                Rotation::default(),
                RuntimeEntityId(1),
                PlayerSession::new(1, "test".to_string(), None, None, outbound_tx),
                MainInventory::default(),
            ))
            .id();
        world
            .resource_mut::<ActionQueue>()
            .push(PluginAction::GiveItem {
                entity: player,
                item_id: "minecraft:honey_bottle".to_string(),
                count: 64,
            });

        let mut schedule = Schedule::default();
        schedule.add_systems(process_plugin_actions);
        schedule.run(&mut world);

        let inventory = world.get::<MainInventory>(player).expect("main inventory");
        let stack = inventory.0.item(0).expect("slot 0 stack");
        assert_eq!(stack.item_id(), "minecraft:honey_bottle");
        assert_eq!(stack.count, 16);
        assert_eq!(stack.max_stack_size(), 16);

        let packet = outbound_rx.try_recv().expect("inventory slot packet");
        let McpePacketData::InventorySlotPacket(slot_packet) = packet.data else {
            panic!("expected inventory slot packet");
        };
        assert_eq!(slot_packet.item.stacksize, 16);
    }

    fn limited_item_registry() -> ItemRegistry {
        let mut registry = ItemRegistry::new();
        registry
            .register(test_support::entry(1, 77, "minecraft:honey_bottle", 16))
            .expect("register limited item");
        registry
    }
}
