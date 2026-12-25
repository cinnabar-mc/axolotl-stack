//! Station windows, and what station work does to the world.
//!
//! BDS 1.26.51 (`testdata/`): a click opens `ContainerOpen` at the block with
//! actor -1, followed by the window's empty `InventoryContent`. Anvil work
//! plays `LevelEvent` 1021 at the block before the response, or 1020 when it
//! breaks the anvil, and is followed by `UpdateAttributes` with the player's
//! level alone and then the worn block. A window whose anvil the player's own
//! work broke stays open and goes on working, silently. A grindstone's
//! experience comes as orbs at the player after the response.

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::{
    ActorRuntimeId, ActorUniqueId, BlockPos, ContainerClosePacket, ContainerOpenPacket,
    InventoryContentPacket, McpePacket, PlayerEnchantOptionsPacket, UpdateAttributesPacket,
};
use rand::Rng;
use unastar_data::stations::{self, Worn, worn_anvil};

use super::enchanting::PlayerEnchanting;
use super::{StationUse, enchanting, grindstone};
use crate::entity::EntityRandom;
use crate::entity::components::{
    ContainerWindows, Experience, GameMode, PlayerSession, PlayerUi, Position, RuntimeEntityId,
    ScreenKind, StationKind, StationScreen,
};
use crate::entity::player_life::Dead;
use crate::server::game::blocks::{block_at, set_block};
use crate::server::game::power::beacon::{self, Choice};
use crate::server::game::types::{BlockRegistryResource, block_network_ids};

/// `LevelEvent` of anvil work.
pub(super) const ANVIL_USED: i32 = 1021;
/// `LevelEvent` of the work that breaks an anvil.
pub(super) const ANVIL_BROKEN: i32 = 1020;

fn send(world: &World, player: Entity, packet: impl Into<McpePacket>) {
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet.into());
    }
}

/// Open the station at `at` for `player`, unless it has a window open.
pub(in crate::server::game) fn open(
    world: &mut World,
    player: Entity,
    at: IVec3,
    kind: StationKind,
) {
    let Some(mut windows) = world.get_mut::<ContainerWindows>(player) else {
        return;
    };
    if windows.open_id().is_some() {
        return;
    }
    let container_id = windows.open(ScreenKind::Station(StationScreen {
        kind,
        at,
        outlives_block: false,
    }));
    if kind == StationKind::EnchantingTable {
        if let Some(mut enchanting) = world.get_mut::<PlayerEnchanting>(player) {
            enchanting.withdraw();
        }
        send(world, player, PlayerEnchantOptionsPacket::default());
    }
    let window = kind.window();
    send(
        world,
        player,
        ContainerOpenPacket {
            container_id,
            container_type: window.container_type as u8,
            position: BlockPos {
                x: at.x,
                y: at.y,
                z: at.z,
            },
            target_actor_id: ActorUniqueId {
                actor_unique_id: -1,
            },
        },
    );
    // The inputs, which keep what was left in them when the window closed, then the
    // slots the client fills with what the station makes.
    let block_ids = block_network_ids(world);
    let mut slots: Vec<_> = super::super::containers::station_inputs(kind)
        .iter()
        .map(|slot| {
            world
                .get::<PlayerUi>(player)
                .and_then(|ui| ui.0.item(usize::from(*slot)))
                .and_then(|stack| super::super::wire_item(stack, block_ids))
                .unwrap_or_default()
        })
        .collect();
    slots.resize(window.slots, Default::default());
    send(
        world,
        player,
        InventoryContentPacket {
            container_id: container_id.into(),
            slots,
            full_container_name: super::super::UNNAMED_CONTAINER,
            storage_item: Default::default(),
        },
    );
    if kind == StationKind::EnchantingTable {
        enchanting::after_opening(world, player, at);
    }
}

/// Whether the block `station` was opened at still is that station.
fn stands(world: &World, station: StationScreen) -> bool {
    let StationScreen { kind, at, .. } = station;
    block_at(world, (at.x, at.y, at.z))
        .zip(world.get_resource::<BlockRegistryResource>())
        .and_then(|(state, registry)| registry.0.get_by_runtime_id(state))
        .is_some_and(|entry| stations::of_block(&entry.string_id) == Some(kind))
}

/// Close the station windows whose block is gone, unless the player's own work
/// broke it, and those of dead players; the items in them stay in the player's
/// slots, for the next station of the kind.
pub fn close_lost_stations(
    world: &mut World,
    windows: &mut QueryState<(Entity, &'static ContainerWindows)>,
) {
    let lost: Vec<(Entity, StationKind)> = windows
        .iter(world)
        .filter_map(|(player, windows)| Some((player, windows.station()?)))
        .filter(|(player, station)| {
            world.get::<Dead>(*player).is_some()
                || !(station.outlives_block || stands(world, *station))
        })
        .map(|(player, station)| (player, station.kind))
        .collect();
    for (player, kind) in lost {
        let Some(container_id) = world
            .get_mut::<ContainerWindows>(player)
            .and_then(|mut windows| windows.close())
        else {
            continue;
        };
        send(
            world,
            player,
            ContainerClosePacket {
                container_id,
                container_type: kind.window().container_type as u8,
                server_initiated_close: true,
            },
        );
    }
}

/// What a use still does once its response is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::server::game::inventory) enum AfterResponse {
    /// Charge `levels` and replace the worn anvil.
    Charge {
        levels: i32,
        worn: Option<(IVec3, u32)>,
    },
    Orbs {
        experience: u32,
    },
    /// Send the inventory: the client cannot know which map it was given.
    ShowInventory,
    /// Give the beacon at the place its new powers.
    Beacon(IVec3, Choice),
    Nothing,
}

/// The part of a use that comes before its response: wear and the sound of an
/// anvil, and a new seed after an enchant. Work is free in creative.
pub(in crate::server::game::inventory) fn before_response(
    world: &mut World,
    player: Entity,
    used: StationUse,
) -> AfterResponse {
    let creative = world.get::<GameMode>(player) == Some(&GameMode::Creative);
    let levels = if creative { 0 } else { used.levels() };
    match used {
        StationUse::Smithing | StationUse::Crafted => AfterResponse::Nothing,
        StationUse::Map(new) => {
            if let Some(new) = new {
                crate::server::game::maps::make(world, player, new);
            }
            AfterResponse::ShowInventory
        }
        StationUse::Beacon(choice) => world
            .get::<ContainerWindows>(player)
            .and_then(ContainerWindows::station)
            .map_or(AfterResponse::Nothing, |station| {
                AfterResponse::Beacon(station.at, choice)
            }),
        StationUse::Trade { index, times } => {
            crate::server::game::trading::sold(world, player, index, times);
            AfterResponse::Nothing
        }
        StationUse::Grindstone { value } => {
            let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
            AfterResponse::Orbs {
                experience: grindstone::experience(value, |half| rng.gen_range(0..half)),
            }
        }
        StationUse::Enchant { .. } => {
            let seed = crate::item::enchanting::new_seed(
                &mut world.get_resource_or_init::<EntityRandom>().0,
            );
            if let Some(mut enchanting) = world.get_mut::<PlayerEnchanting>(player) {
                enchanting.reseed(seed);
            }
            AfterResponse::Charge { levels, worn: None }
        }
        StationUse::Anvil { .. } => AfterResponse::Charge {
            levels,
            worn: wear_anvil(world, player, creative),
        },
    }
}

/// Play the anvil's sound and roll its wear; the block it becomes when it
/// wears.
fn wear_anvil(world: &mut World, player: Entity, creative: bool) -> Option<(IVec3, u32)> {
    let station = world.get::<ContainerWindows>(player)?.station()?;
    let at = station.at;
    if station.outlives_block || !stands(world, station) {
        return None;
    }
    let wear = stations::anvil().wear;
    let worn = !creative
        && world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_range(0..wear.uses)
            < wear.worn;
    let state = worn.then(|| worn_state(world, at)).flatten();
    let broken = state == Some(*crate::world::chunk::blocks::AIR);
    let event = if broken { ANVIL_BROKEN } else { ANVIL_USED };
    crate::entity::mob::net::sound::level_event(world, at.as_dvec3(), event, 0);
    if broken && let Some(mut windows) = world.get_mut::<ContainerWindows>(player) {
        windows.outlive_block();
    }
    state.map(|state| (at, state))
}

/// The state the anvil at `at` wears into: the next block facing the same way,
/// or air.
fn worn_state(world: &World, at: IVec3) -> Option<u32> {
    const FACING: &str = "minecraft:cardinal_direction";
    let state = block_at(world, (at.x, at.y, at.z))?;
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    let anvil = registry.get_by_runtime_id(state)?;
    match worn_anvil(&anvil.string_id)? {
        Worn::Broken => Some(*crate::world::chunk::blocks::AIR),
        Worn::Damaged(next) => {
            let next = registry.get_by_name(next)?;
            next.with_state_value(
                next.default_state_id,
                FACING,
                anvil.state_value(state, FACING)?,
            )
        }
    }
}

/// The part of a use that follows its response.
pub(in crate::server::game::inventory) fn after_response(
    world: &mut World,
    player: Entity,
    after: AfterResponse,
) {
    match after {
        AfterResponse::Nothing => {}
        AfterResponse::ShowInventory => {
            crate::server::game::send_inventory_contents(world, player);
        }
        AfterResponse::Beacon(at, choice) => beacon::chosen(world, at, choice),
        AfterResponse::Orbs { experience } => {
            if let Some(position) = world.get::<Position>(player).map(|position| position.0) {
                crate::entity::xp_orb::spawn_experience(world, position, experience);
            }
        }
        AfterResponse::Charge { levels, worn } => {
            if levels > 0 {
                charge_levels(world, player, levels);
            }
            if let Some((at, state)) = worn {
                set_block(world, at, state, false);
            }
        }
    }
}

/// Take `levels` from `player`, keeping its progress to the next one, and send
/// the level alone.
fn charge_levels(world: &mut World, player: Entity, levels: i32) {
    let Some(mut experience) = world.get_mut::<Experience>(player) else {
        return;
    };
    experience.level = (experience.level - levels).max(0);
    let [level, _] = crate::entity::xp_orb::experience_attributes(&experience);
    let Some(runtime_id) = world.get::<RuntimeEntityId>(player).map(|id| id.0) else {
        return;
    };
    let packet = UpdateAttributesPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        attribute_list: vec![level],
        tick: crate::entity::components::input_tick_of(world, player),
    };
    send(world, player, packet);
}
