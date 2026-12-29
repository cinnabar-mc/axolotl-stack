//! Player join packet handling.
//!
//! Contains the send_join_packets method for sending initial game state.

use super::GameServer;
use super::client_packets::permissions::{Access, access_of};
use super::client_packets::screens::ScreenOptions;
use super::roster;
use crate::command::exec::PermissionLevel;
use crate::command::exec::speed::PlayerSpeed;
use crate::dimension::ActorRef;
use crate::dimension::Dimension;
use crate::entity::components::{
    ArmourInventory, Experience, GameMode, Health, HeldSlot, Hunger, MainInventory, OffhandSlot,
    PlayerSession, PlayerState, PlayerUi, RuntimeEntityId,
};
use crate::entity::player_life::actor_data::{PlayerActorData, join_actor_data};
use crate::entity::player_life::anchor_spawn::AnchorSpawn;
use crate::entity::player_life::attributes::player_attributes;
use crate::entity::player_life::respawn::{PlayerSpawnPoint, feet_block, spawn_position_packet};
use crate::network::outbound::SharedPacket;
use crate::world::clock;
use crate::world::rules::{Difficulty, GameRules, WorldTime};
use bevy_ecs::prelude::{Entity, World};
use jolyne::valentine::types::{
    ActorRuntimeId, CerealizerNetworkItemStackDescriptorSerializedData, EnumsGameType,
    PropertySyncData, SerializedAbilitiesData, SerializedAbilitiesDataSerializedLayer,
    SynchedActorDataCopyableDataList,
};
use jolyne::valentine::types::{BlockPos, DimensionType, EnumsSpawnPositionType};
use jolyne::valentine::{
    GameRulesChangedPacket, InventoryContentPacket, McpePacket, PlayerFogPacket,
    SetCommandsEnabledPacket, SetDifficultyPacket, SetSpawnPositionPacket, StartGamePacket,
};
use jolyne::valentine::{SetActorDataPacket, UpdateAbilitiesPacket, UpdateAttributesPacket};
use tracing::debug;

pub(crate) mod preload;
#[cfg(test)]
mod rejoin_tests;

/// Every ability bit BDS 1.26.51 marks as set in a player's base layer.
const BASE_ABILITIES_SET: u32 = 0xF_FFFF;
/// Creative adds invulnerable, may-fly and instant-build.
const CREATIVE_ABILITIES: u32 = 0xD00;
/// The spectator layer BDS puts in front of the base layer: its set and
/// values, with every speed 0.
const SPECTATOR_LAYER: u16 = 2;
const SPECTATOR_ABILITIES_SET: u32 = 0x2_0F3F;
const SPECTATOR_ABILITIES: u32 = 0x2_0300;

/// A player's `UpdateAbilities` as BDS 1.26.51 sends it (2026-11-11
/// `protocol_probe.py abilities`, every mode with and without operator):
/// one base layer with every bit set, member values plus operator and
/// creative bits; adventure is survival's; spectator puts its own layer in
/// front. Operators have permission `Operator` and command level
/// `gamedirectors`; each level's bits are in `client_packets::permissions`.
/// `target` is the player's unique id.
pub(crate) fn abilities_packet(
    target: i64,
    game_mode: GameMode,
    access: impl Into<Access>,
) -> UpdateAbilitiesPacket {
    let access = access.into();
    let mut values = access.abilities;
    if game_mode == GameMode::Creative {
        values |= CREATIVE_ABILITIES;
    }
    let mut layers = Vec::with_capacity(2);
    if game_mode == GameMode::Spectator {
        layers.push(SerializedAbilitiesDataSerializedLayer {
            serialized_layer: SPECTATOR_LAYER,
            abilities_set: SPECTATOR_ABILITIES_SET,
            ability_values: SPECTATOR_ABILITIES,
            fly_speed: 0.0,
            vertical_fly_speed: 0.0,
            walk_speed: 0.0,
        });
    }
    layers.push(SerializedAbilitiesDataSerializedLayer {
        serialized_layer: 1,
        abilities_set: BASE_ABILITIES_SET,
        ability_values: values,
        fly_speed: 0.05,
        vertical_fly_speed: 1.0,
        walk_speed: 0.1,
    });
    UpdateAbilitiesPacket {
        data: SerializedAbilitiesData {
            target_player_raw_id: target,
            player_permissions: access.level,
            command_permissions: access.commands(),
            layers,
        },
    }
}

/// A player's current abilities, from its game mode, operator status and `/speed`;
/// players use one id as unique and runtime id.
pub(crate) fn player_abilities(world: &World, player: Entity) -> Option<UpdateAbilitiesPacket> {
    let id = world.get::<RuntimeEntityId>(player)?.0;
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    let mut packet = abilities_packet(id, mode, access_of(world, player));
    if let Some(speed) = world.get::<PlayerSpeed>(player) {
        let state = world.get::<PlayerState>(player);
        let flying = mode.allows_flight() && state.is_some_and(|state| state.flying);
        speed.show(&mut packet.data.layers, flying);
    }
    Some(packet)
}

impl GameServer {
    /// Send the join packets that follow `StartGame` to a newly spawned
    /// player, in BDS 1.26.51 order (member join capture
    /// `crates/bds-extractor/captures/1.26.51/member/join/`). The packets
    /// jolyne sends with `StartGame` (item registry, biome definitions, actor
    /// identifiers, creative content) are left out of that order.
    pub(super) fn send_join_packets(&self, entity: bevy_ecs::entity::Entity) {
        let world = self.ecs.world();
        let session = match world.get::<PlayerSession>(entity) {
            Some(s) => s,
            None => return,
        };
        let runtime_id = world
            .get::<RuntimeEntityId>(entity)
            .map(|r| r.0)
            .unwrap_or(1);
        let game_mode = world
            .get::<GameMode>(entity)
            .copied()
            .unwrap_or(GameMode::Survival);

        let input_tick = crate::entity::components::input_tick_of(world, entity);

        // The sleeping-player count, the player's own list entry and the
        // clock state went before StartGame (`roster::before_start_game`).
        let online = roster::online(world);
        for packet in world
            .resource::<crate::entity::definition::properties::ActorPropertyRegistry>()
            .packets()
        {
            let _ = session.send(McpePacket::from(packet.clone()));
        }

        // The player's own spawn point, if it has one (`testdata/bds-rejoin.json`).
        let spawn_point =
            world
                .get::<PlayerSpawnPoint>(entity)
                .map_or_else(join_spawn_position, |point| {
                    let kind = EnumsSpawnPositionType::PlayerRespawn;
                    let block = feet_block(point.position);
                    let anchor = AnchorSpawn::of(world, entity);
                    let dimension = anchor.map_or(Dimension::Overworld, |spawn| spawn.dimension);
                    SetSpawnPositionPacket {
                        dimensiontype: DimensionType {
                            value: dimension.wire(),
                        },
                        ..spawn_position_packet(kind, block, point.bed)
                    }
                });
        let _ = session.send(McpePacket::from(spawn_point));
        // The world clock registry, then the difficulty (BDS join order).
        let _ = session.send(McpePacket::from(clock::clock_registry_packet(
            *world.resource::<WorldTime>(),
        )));
        let _ = session.send(McpePacket::from(SetDifficultyPacket {
            difficulty: world.resource::<Difficulty>().wire(),
        }));

        let _ = session.send(McpePacket::from(SetCommandsEnabledPacket {
            commands_enabled: crate::server::house_rules::cheats_allowed(world),
        }));
        // Ongoing weather comes between SetCommandsEnabled and the adventure
        // settings (2026-11-11 `capture.py --pair` guest joins).
        for event in crate::world::weather::join_packets(world) {
            let _ = session.send(McpePacket::from(event));
        }
        let _ = session.send(McpePacket::from(roster::adventure_settings()));
        let _ = session.send(McpePacket::from(abilities_packet(
            runtime_id,
            game_mode,
            access_of(world, entity),
        )));
        let _ = session.send(McpePacket::from(GameRulesChangedPacket {
            rule_data: world.resource::<GameRules>().packet_data(),
        }));
        // Every online player, the joining one included, then each one's
        // abilities in the same order.
        let own = world.get::<roster::RosterEntry>(entity);
        let _ = session.send(McpePacket::from(roster::join_list(
            online.iter().map(|other| other.entry),
            own.map(roster::RosterEntry::uuid),
        )));
        for other in &online {
            if let Some(abilities) = player_abilities(other.world, other.player) {
                let _ = session.send(McpePacket::from(abilities));
            }
        }

        let _ = session.send(McpePacket::from(PlayerFogPacket::default()));
        let cameras = crate::registry::cameras::Cameras::of(world);
        let (presets, aim_assist, splines) = cameras.join_packets();
        let _ = session.send(McpePacket::from(presets.clone()));
        let _ = session.send(McpePacket::from(aim_assist.clone()));
        let _ = session.send(McpePacket::from(splines.clone()));

        let health = world.get::<Health>(entity).cloned().unwrap_or_default();
        let hunger = world.get::<Hunger>(entity).cloned().unwrap_or_default();
        let experience = world.get::<Experience>(entity).cloned().unwrap_or_default();
        let absorption = world
            .get::<super::attributes::Absorption>(entity)
            .map_or(0.0, |a| a.0);
        let _ = session.send(McpePacket::from(UpdateAttributesPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id as u64,
            },
            attribute_list: player_attributes(&health, &hunger, absorption, &experience),
            tick: input_tick.clone(),
        }));
        let _ = session.send(McpePacket::from(super::join_data::trim_data()));

        let name = &world
            .get::<crate::entity::components::PlayerName>(entity)
            .expect("spawned players have a name")
            .0;
        let actor_data = join_actor_data(
            name,
            world
                .get::<PlayerActorData>(entity)
                .expect("spawn_player inserts the player's actor data"),
        );

        let _ = session.send(McpePacket::from(SetActorDataPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id as u64,
            },
            actor_data: SynchedActorDataCopyableDataList { data: actor_data },
            synched_properties: PropertySyncData::default(),
            tick: input_tick,
        }));

        // Send inventory contents to enable inventory UI
        // Without these packets, the client won't allow opening the inventory
        send_inventory_contents(world, entity);
        let crafting = world
            .resource::<super::types::CraftingCatalogResource>()
            .0
            .wire_packet(super::types::block_network_ids(world));
        let _ = session.send(McpePacket::from(crafting));
        // The displayed objectives and their scores (BDS: right after
        // CraftingData).
        for packet in crate::command::exec::scoreboard_join_packets(world) {
            let _ = session.send(packet);
        }
        // BDS ends the join with its command list (identical for every
        // permission level; the client filters by UpdateAbilities).
        let commands = world
            .resource::<crate::command::CommandRegistry>()
            .schema()
            .packet()
            .clone();
        let _ = session.send(McpePacket::from(commands));
        // Only a player that played before is told how it left its screens.
        if let Some(screens) = world.get::<ScreenOptions>(entity) {
            for packet in screens.packets() {
                let _ = session.send(packet);
            }
        }
        debug!(?game_mode, "Sent join packets");
    }

    /// Tells every other online player that `entity` joined: the new
    /// sleeping-player count, its player-list entry, the adventure settings
    /// and its abilities, in BDS order and before its `AddPlayer` (which the
    /// spawn broadcast sends on a later tick).
    pub(super) fn announce_join(&self, entity: Entity) {
        let world = self.ecs.world();
        let Some(entry) = world.get::<roster::RosterEntry>(entity) else {
            return;
        };
        let online = roster::online(world);
        let news: Vec<SharedPacket> = [
            crate::entity::player_life::sleep::sleeping_players_event(world, None).into(),
            roster::join_list([entry], None).into(),
            roster::adventure_settings().into(),
        ]
        .into_iter()
        .chain(player_abilities(world, entity).map(McpePacket::from))
        .map(SharedPacket::new)
        .collect();
        let joined = ActorRef::of(world, entity);
        for other in online.iter().filter(|other| other.actor() != joined) {
            if let Some(session) = other.world.get::<PlayerSession>(other.player) {
                for packet in &news {
                    let _ = session.share(packet);
                }
            }
        }
    }

    /// Tells every other online player that `entity` is leaving: the new
    /// sleeping-player count and the removal of its player-list entry. Its
    /// place in the [`roster::OnlineRoster`] was given back before.
    pub(super) fn announce_leave(&self, entity: Entity) {
        let world = self.ecs.world();
        let Some(entry) = world.get::<roster::RosterEntry>(entity) else {
            return;
        };
        let online = roster::online(world);
        let count = crate::entity::player_life::sleep::sleeping_players_event(world, Some(entity));
        let count = SharedPacket::new(count);
        let remove = SharedPacket::new(roster::remove_packet(entry.uuid()));
        let left = ActorRef::of(world, entity);
        for other in online.iter().filter(|other| other.actor() != left) {
            if let Some(session) = other.world.get::<PlayerSession>(other.player) {
                let _ = session.share(&count);
                let _ = session.share(&remove);
            }
        }
    }
}

/// The join's `SetSpawnPosition` for a player without a spawn point of its
/// own: BDS sends `Playerrespawn` with every coordinate `i32::MIN` and
/// dimension 3, which names no dimension.
pub(crate) fn join_spawn_position() -> SetSpawnPositionPacket {
    let unset = BlockPos {
        x: i32::MIN,
        y: i32::MIN,
        z: i32::MIN,
    };
    SetSpawnPositionPacket {
        spawn_position_type: EnumsSpawnPositionType::PlayerRespawn,
        block_position: unset.clone(),
        dimensiontype: DimensionType { value: 3 },
        spawn_block_pos: unset,
    }
}

/// Send a player's inventory, armour, UI (cursor and crafting grid) and
/// offhand contents and its selected hotbar slot to its client: the restored
/// state at join, the emptied containers after a death.
///
/// Initial item state matches BDS: main 36, armour 5, UI 54, offhand 1,
/// then the selected hotbar slot. The fifth armour slot is empty for players.
pub(crate) fn send_inventory_contents(world: &World, entity: Entity) {
    send_inventory(world, entity, true);
}

/// [`send_inventory_contents`] as BDS answers `/replaceitem` on a main slot:
/// the same packets, with a selected slot the client is not told to select
/// (command capture, all five lines).
pub(crate) fn resend_inventory_contents(world: &World, entity: Entity) {
    send_inventory(world, entity, false);
}

fn send_inventory(world: &World, entity: Entity, select_slot: bool) {
    use super::inventory::{
        ARMOR_WINDOW, INVENTORY_WINDOW, OFFHAND_WINDOW, UI_WINDOW, UNNAMED_CONTAINER, wire_item,
    };
    let Some(session) = world.get::<PlayerSession>(entity) else {
        return;
    };
    let block_ids = super::types::block_network_ids(world);
    let encode = |stack: &crate::item::ItemStack| {
        wire_item(stack, block_ids).expect("registered player stack has encodable fields")
    };
    // Every player joins with all of them (`spawn_player`).
    let (Some(main), Some(armour), Some(offhand), Some(ui), Some(held)) = (
        world.get::<MainInventory>(entity),
        world.get::<ArmourInventory>(entity),
        world.get::<OffhandSlot>(entity),
        world.get::<PlayerUi>(entity),
        world.get::<HeldSlot>(entity),
    ) else {
        tracing::error!(
            ?entity,
            "A player without all its inventories is not sent them"
        );
        return;
    };
    let empty_item = CerealizerNetworkItemStackDescriptorSerializedData::default();
    let mut armour_slots = Vec::with_capacity(5);
    armour_slots.extend(armour.slots().iter().map(&encode));
    armour_slots.push(empty_item.clone());
    for (container_id, slots) in [
        (
            INVENTORY_WINDOW,
            main.0.slots().iter().map(&encode).collect(),
        ),
        (ARMOR_WINDOW, armour_slots),
        (UI_WINDOW, ui.0.slots().iter().map(&encode).collect()),
        (OFFHAND_WINDOW, vec![encode(&offhand.0)]),
    ] {
        let _ = session.send(McpePacket::from(InventoryContentPacket {
            container_id: container_id.into(),
            slots,
            full_container_name: UNNAMED_CONTAINER,
            storage_item: empty_item.clone(),
        }));
    }
    let _ = session.send(McpePacket::from(jolyne::valentine::PlayerHotbarPacket {
        selected_slot: u32::from(held.0),
        container_id: INVENTORY_WINDOW,
        shouldselectslot: select_slot,
    }));
}

/// How the game mode of a player that follows the world's default is stored.
pub(crate) const FOLLOWS_DEFAULT: u8 = 5;

/// The game mode of its own a stored player has; `None` when it follows the
/// world's default (stored as 5, the wire's `default`).
pub(crate) fn own_game_mode(stored: u8) -> Option<GameMode> {
    match stored {
        0 => Some(GameMode::Survival),
        1 => Some(GameMode::Creative),
        2 => Some(GameMode::Adventure),
        6 => Some(GameMode::Spectator),
        _ => None,
    }
}

/// What BDS 1.26.51 says in every one of 1,377 recorded StartGames, whatever the world and
/// the player: that it broadcasts to the LAN, with `enable-lan-visibility` off too.
pub(crate) fn as_bds(start: &mut StartGamePacket) {
    let settings = &mut start.settings;
    settings.lan_broadcast_intent = true;
    settings.use_msa_gamertags_only = true;
    settings.base_game_version = "*".into();
    settings.limited_world_width = 16;
    settings.limited_world_depth = 16;
    settings.nether_type = false;
    start.template_content_identity = uuid::Uuid::nil().to_string().into();
    start.movement_settings.rewind_history_size = 40;
    start.server_configuration_join_info = Some(Default::default());
}

/// What StartGame says of the player who joins: its `own` game mode, or that it follows the
/// world's, which is named beside it; and its permission level, as `UpdateAbilities` will.
pub(crate) fn announce_player(
    start: &mut StartGamePacket,
    own: Option<GameMode>,
    of_world: GameMode,
    level: PermissionLevel,
) {
    start.game_type = own.map_or(EnumsGameType::Default, game_type);
    start.settings.game_type = game_type(of_world);
    start.settings.player_permissions = level.into();
}

/// A game mode as the wire names it.
pub(crate) fn game_type(game_mode: GameMode) -> EnumsGameType {
    match game_mode {
        GameMode::Survival => EnumsGameType::Survival,
        GameMode::Creative => EnumsGameType::Creative,
        GameMode::Adventure => EnumsGameType::Adventure,
        GameMode::Spectator => EnumsGameType::Spectator,
    }
}

#[cfg(test)]
mod metadata_control_tests {
    use super::*;
    use jolyne::valentine::types::DataItemEntryPayload;
    use valentine::bedrock::codec::BedrockCodec;

    /// The join `SetActorData` is every row of BDS's (member join capture),
    /// value for value: the player's name and index, flags without
    /// `BREATHING` and full air, and no box rows.
    #[test]
    fn initial_player_flags_match_native_join_control() {
        let bytes = include_bytes!(
            "../../../../bds-extractor/captures/1.26.51/member/join/00062-SetActorDataPacket.bin"
        );
        let mut input = &bytes[1..];
        let native = SetActorDataPacket::decode(&mut input, ()).unwrap();
        assert!(input.is_empty());
        let name = native
            .actor_data
            .data
            .iter()
            .find_map(|row| match &row.payload {
                DataItemEntryPayload::DataItemStringPayload(name) if row.id == 4 => {
                    Some(name.value.to_string())
                }
                _ => None,
            })
            .expect("the join names the player");
        let actual = join_actor_data(&name, &PlayerActorData::joined(1));
        assert_eq!(actual, native.actor_data.data);
    }
}

#[cfg(test)]
mod bds_join_payload_tests {
    use super::*;
    use valentine::bedrock::codec::BedrockCodec;

    /// A member join packet's payload, without its varuint packet ID header.
    fn captured(file: &str) -> Vec<u8> {
        let path = format!(
            "{}/../bds-extractor/captures/1.26.51/member/join/{file}",
            env!("CARGO_MANIFEST_DIR")
        );
        let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        let bytes = bedrock_recordings::upgrade(&bytes).unwrap();
        let header = bytes.iter().position(|byte| byte & 0x80 == 0).unwrap() + 1;
        bytes[header..].to_vec()
    }

    fn encode<T: BedrockCodec>(packet: &T) -> Vec<u8> {
        let mut out = Vec::new();
        packet.encode(&mut out).unwrap();
        out
    }

    /// What the server sends a joining player, where the member join has it:
    /// `SetCommandsEnabled` between the difficulty and the adventure settings,
    /// `SetHealth` with the player's health right before the spawn status, and
    /// each once.
    #[test]
    fn commands_and_health_are_told_where_bds_tells_them() {
        use crate::server::game::PlayerSpawnData;
        use crate::server::game::capture_replay::{FEET, Replay};
        use jolyne::valentine::{McpePacketData, McpePacketName as Name};

        let mut h = Replay::new();
        let (tx, mut rx) = crate::network::outbound::channel(1 << 14);
        let player = h
            .server
            .spawn_player(PlayerSpawnData {
                session_id: 9,
                display_name: "Late".into(),
                xuid: None,
                uuid: Some(uuid::Uuid::from_u128(9).to_string()),
                runtime_id: 9,
                position: FEET + glam::DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT,
                outbound_tx: tx,
                saved_data: None,
                chunk_radius: 1,
            })
            .unwrap();
        h.world().get_mut::<Health>(player).unwrap().current = 13.0;
        let mut sent = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let names = |sent: &[McpePacketData]| -> Vec<Name> {
            sent.iter().map(McpePacketData::packet_id).collect()
        };
        while !names(&sent).contains(&Name::PlayStatusPacket) {
            assert!(std::time::Instant::now() < deadline, "never spawned");
            h.tick();
            sent.extend(std::iter::from_fn(|| {
                rx.try_recv().ok().map(|packet| packet.data)
            }));
        }
        let names = names(&sent);
        let only = |name: Name| {
            let mut at = (0..names.len()).filter(|&index| names[index] == name);
            let first = at.next().unwrap();
            assert_eq!(at.next(), None, "{name:?} is sent once");
            first
        };
        let commands = only(Name::SetCommandsEnabledPacket);
        assert_eq!(names[commands - 1], Name::SetDifficultyPacket);
        assert_eq!(names[commands + 1], Name::UpdateAdventureSettingsPacket);
        let McpePacketData::SetCommandsEnabledPacket(enabled) = &sent[commands] else {
            unreachable!("found by its id");
        };
        assert_eq!(
            encode(enabled),
            captured("00034-SetCommandsEnabledPacket.bin")
        );
        let health = only(Name::SetHealthPacket);
        assert_eq!(names[health + 1], Name::PlayStatusPacket);
        let McpePacketData::SetHealthPacket(told) = &sent[health] else {
            unreachable!("found by its id");
        };
        assert_eq!(told.health, 13);
    }

    /// The fixed packets of the join are byte-identical to BDS's.
    #[test]
    fn fixed_join_packets_match_the_bds_member_join_byte_for_byte() {
        assert_eq!(
            encode(&join_spawn_position()),
            captured("00031-SetSpawnPositionPacket.bin")
        );
        assert_eq!(
            encode(&SetCommandsEnabledPacket {
                commands_enabled: true
            }),
            captured("00034-SetCommandsEnabledPacket.bin")
        );
        assert_eq!(
            encode(&PlayerFogPacket::default()),
            captured("00042-PlayerFogPacket.bin")
        );
        assert_eq!(
            encode(&jolyne::valentine::CameraSplinePacket::default()),
            captured("00045-CameraSplinePacket.bin")
        );
        assert_eq!(
            encode(&jolyne::valentine::SetHealthPacket { health: 20 }),
            captured("00202-SetHealthPacket.bin")
        );
    }
}
