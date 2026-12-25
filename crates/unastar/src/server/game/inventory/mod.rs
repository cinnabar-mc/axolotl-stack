//! Inventory domain system.
//!
//! Processes ItemStackRequest (through [`engine`]), ContainerClose,
//! MobEquipment, Interact, BlockPickRequest (through [`pick`]),
//! ActorPickRequest (through [`actor_pick`]) and
//! InventoryTransaction packets.

pub(crate) mod actor_pick;
pub mod bundles;
pub mod containers;
#[cfg(test)]
mod creative_tests;
pub mod engine;
mod pick;
#[cfg(test)]
mod replay;
pub mod stations;

use crate::registry::block::BlockNetworkIds;

/// The BDS capture the inventory tests replay.
#[cfg(test)]
pub(crate) mod capture {
    use bytes::Bytes;
    use jolyne::valentine::{McpePacketArgs, McpePacketData};

    /// `testdata/bds-inventory-moves.jsonl`: the inventory packets of the
    /// client-diff scenario `inventory-moves` against BDS 1.26.51 (Endstone
    /// 0.11.12, gophertunnel client, survival, 2026-10-25): one JSON object
    /// per packet with `seq`, `dir`, `name` and the packet `hex`.
    pub const BDS_INVENTORY_MOVES: &str = include_str!("testdata/bds-inventory-moves.jsonl");

    /// Decode one captured packet (header included, no batch length).
    pub fn decode(hex: &str) -> McpePacketData {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let mut framed = Vec::with_capacity(bytes.len() + 5);
        let mut len = bytes.len() as u32;
        while len >= 0x80 {
            framed.push(len as u8 | 0x80);
            len >>= 7;
        }
        framed.push(len as u8);
        framed.extend_from_slice(&bytes);
        McpePacketData::decode_inner_bytes(&mut Bytes::from(framed), McpePacketArgs)
            .unwrap()
            .1
    }
}

/// Real frozen vanilla advertisement/executor shared by inventory test worlds.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::{Arc, LazyLock};

    use super::engine::StationContext;
    use super::stations::StationRules;
    use crate::crafting::{CraftingCatalog, execution::CraftingExecutor};
    use crate::item::test_support::VANILLA;
    use crate::registry::BlockRegistry;

    pub static CRAFTING: LazyLock<(CraftingCatalog, Arc<CraftingExecutor>)> = LazyLock::new(|| {
        let recipes = unastar_data::recipes::RecipeRegistry::vanilla().unwrap();
        let catalog = CraftingCatalog::new(&recipes, &VANILLA, BlockRegistry::vanilla()).unwrap();
        let executor = Arc::new(CraftingExecutor::new(&catalog, &VANILLA).unwrap());
        (catalog, executor)
    });

    /// Station rules of the vanilla registry.
    pub static STATION_RULES: LazyLock<StationRules> =
        LazyLock::new(|| StationRules::compile(&VANILLA).unwrap());

    /// What station crafts of a player with `levels` and no offers depend on.
    pub fn station_context(levels: i32) -> StationContext<'static> {
        StationContext {
            items: &VANILLA,
            rules: &STATION_RULES,
            levels,
            offered: None,
            maps: None,
            new_maps: 0,
            beacon_level: 0,
            offers: None,
        }
    }

    pub fn insert_executor(world: &mut bevy_ecs::world::World) {
        world.insert_resource(super::super::types::CraftingExecutorResource(
            CRAFTING.1.clone(),
        ));
        world.insert_resource(StationRules::compile(&VANILLA).unwrap());
    }

    pub fn recipe_id(identifier: &str) -> u32 {
        let packet = CRAFTING.0.packet();
        packet
            .shaped_recipes
            .iter()
            .find(|recipe| &*recipe.recipe_id == identifier)
            .map(|recipe| recipe.net_id.raw_id)
            .or_else(|| {
                packet
                    .shapeless_recipes
                    .iter()
                    .find(|recipe| &*recipe.recipe_id == identifier)
                    .map(|recipe| recipe.net_id.raw_id)
            })
            .or_else(|| {
                packet
                    .user_data_shapeless_recipes
                    .iter()
                    .find(|recipe| &*recipe.recipe_id == identifier)
                    .map(|recipe| recipe.net_id.raw_id)
            })
            .expect("vanilla recipe is advertised")
    }
}

use std::time::Instant;

use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryData;
use bevy_ecs::system::SystemState;
use tracing::{debug, trace};

pub use engine::RequestIdAssignments;

use super::packet_queues::{InventoryAction, InventoryEvents, InventoryPacketQueue};
use crate::ecs::events::ServerEvent;
use crate::entity::components::{
    ArmourInventory, ContainerWindows, Experience, GameMode, HeldSlot, Inventory, MainInventory,
    OffhandSlot, PlayerSession, PlayerUi, Position, ScreenKind, StationKind,
};
use crate::entity::mob::mounts;
use crate::item::{ItemStack, user_data};
use crate::registry::ItemRegistry;
use jolyne::valentine::{
    ActorUniqueId, BlockPos, ContainerClosePacket, ContainerOpenPacket, EnumsContainerEnumName,
    EnumsInteractPacketPayloadAction, EnumsInventorySourceType, InteractPacket,
    InventoryTransactionPacketTransaction, McpePacket,
};

/// The player state the inventory packets act on.
#[derive(QueryData)]
#[query_data(mutable)]
pub struct PlayerInventory {
    main: &'static mut MainInventory,
    armor: &'static mut ArmourInventory,
    offhand: &'static mut OffhandSlot,
    ui: &'static mut PlayerUi,
    held_slot: &'static mut HeldSlot,
    windows: &'static mut ContainerWindows,
    request_ids: &'static mut RequestIdAssignments,
    session: &'static PlayerSession,
    mode: &'static GameMode,
    position: &'static Position,
    experience: Option<&'static Experience>,
    enchanting: Option<&'static stations::enchanting::PlayerEnchanting>,
}

/// Once a fatal request has been diagnosed, ignore queued inventory input
/// while the network layer flushes its disconnect and closes the transport.
#[derive(Component)]
pub(crate) struct FatalInventoryRequest;

/// Cached query/resource access for the exclusive inventory commit boundary.
pub type InventorySystemState = SystemState<(
    Res<'static, super::types::ItemRegistryResource>,
    Res<'static, super::types::CraftingExecutorResource>,
    Res<'static, stations::StationRules>,
    Res<'static, super::types::ServerWorldTemplate>,
    Res<'static, super::types::ServerConfigResource>,
    Query<'static, 'static, PlayerInventory>,
    ResMut<'static, InventoryEvents>,
    Option<Res<'static, super::maps::Maps>>,
)>;

/// Exclusive PacketApplySet system. A complete request validates before its
/// inventory changes and world throws become visible; no deferred spawn may
/// fail after source removal.
pub fn apply_inventory(world: &mut World, state: &mut InventorySystemState) {
    let actions = std::mem::take(&mut world.resource_mut::<InventoryPacketQueue>().0);
    // What each player put on in this tick, in the order they first did.
    let mut filled: Vec<(Entity, super::appearance::equipment::Filled)> = Vec::new();
    let _span = tracing::info_span!("apply_inventory", count = actions.len()).entered();
    for (entity, action) in actions {
        if world.get::<FatalInventoryRequest>(entity).is_some() {
            continue;
        }
        // The inventory key of a player on a mount opens the mount's screen.
        if let InventoryAction::Interact(pk) = &action
            && pk.action == EnumsInteractPacketPayloadAction::Openinventory
            && mounts::screen::open_ridden(world, entity)
        {
            continue;
        }
        let can_drop = can_throw(world, entity);
        let position = world.get::<Position>(entity).map(|position| position.0);
        let picked = match &action {
            InventoryAction::BlockPick(pk) => pick::picked_item(world, entity, pk).map(|item| {
                let name = pick::item_name(&item);
                (item, name)
            }),
            InventoryAction::ActorPick(pk) => {
                actor_pick::picked_item(world, entity, pk).map(|(item, name)| (item, Some(name)))
            }
            _ => None,
        };
        let near = match &action {
            InventoryAction::BlockPick(pk) => pick::in_reach(world, entity, pk),
            InventoryAction::ActorPick(pk) => actor_pick::in_reach(world, entity, pk),
            _ => None,
        };
        if near == Some(false) {
            crate::protection::report(world, entity, crate::protection::Exploit::DistantUse);
        }
        // A block window's slots are copied out for the request and committed
        // back afterwards; a close releases the block's viewer.
        let block_screen = match world.get::<ContainerWindows>(entity).map(|w| w.screen()) {
            Some(ScreenKind::Block(screen)) => Some(screen),
            _ => None,
        };
        let mut block_window = match (&action, block_screen) {
            (InventoryAction::ItemStackRequest(_), Some(screen)) => {
                super::containers::window_slots(world, entity, screen)
                    .map(|slots| (screen, slots.clone(), slots))
            }
            _ => None,
        };
        let trader = match world.get::<ContainerWindows>(entity).map(|w| w.screen()) {
            Some(ScreenKind::Trade(trader)) => Some(trader),
            _ => None,
        };
        let offers = match &action {
            InventoryAction::ItemStackRequest(_) if trader.is_some() => {
                super::trading::open_offers(world, entity)
            }
            _ => Vec::new(),
        };
        // A mount's window likewise. One whose mount is gone is closed first.
        let mount_screen = match world.get::<ContainerWindows>(entity).map(|w| w.screen()) {
            Some(ScreenKind::Mount(screen)) => Some(screen),
            _ => None,
        };
        let mut mount_window = match (&action, mount_screen) {
            (InventoryAction::ItemStackRequest(_), Some(screen)) => {
                let slots = mounts::screen::window_slots(world, entity, screen);
                if slots.is_none() {
                    close_block_window(world, entity);
                }
                slots.map(|slots| {
                    let rules = mounts::screen::MountSlots::of(world, screen.mount);
                    (screen, slots, rules)
                })
            }
            _ => None,
        };
        let station = match &action {
            InventoryAction::ItemStackRequest(_) => world
                .get::<ContainerWindows>(entity)
                .and_then(ContainerWindows::station),
            _ => None,
        };
        let new_maps = super::maps::new_maps_left(world, entity);
        let table = station
            .and_then(|station| stations::enchanting::before_request(world, entity, Some(station)));
        let beacon_level = station
            .filter(|station| station.kind == StationKind::Beacon)
            .map_or(0, |station| super::power::beacon::level(world, station.at));
        let closing = matches!(action, InventoryAction::ContainerClose(_));
        let reports_hand = matches!(&action,
            InventoryAction::MobEquipment(pk) if pk.container_id == INVENTORY_WINDOW);
        let mut drops = Vec::new();
        let mut handled = None;
        {
            let (items, crafting, rules, world_template, config, mut players, mut events, maps) =
                state.get_mut(world);
            let block_ids = config.0.block_network_ids;
            match action {
                InventoryAction::ItemStackRequest(pk) => {
                    if let Ok(mut player) = players.get_mut(entity) {
                        handled = Some(handle_item_stack_request(
                            &pk,
                            &items.0,
                            &crafting.0,
                            &rules,
                            (maps.as_deref(), new_maps),
                            &world_template,
                            block_ids,
                            &mut player,
                            can_drop,
                            beacon_level,
                            match (&mut block_window, &mut mount_window) {
                                (Some((_, _, slots)), _) => {
                                    Some((slots, &mounts::screen::NO_MOUNT))
                                }
                                (None, Some((_, slots, rules))) => Some((slots, &*rules)),
                                (None, None) => None,
                            },
                            &offers,
                        ));
                    }
                }
                InventoryAction::ContainerClose(pk) => {
                    if let Ok(mut player) = players.get_mut(entity) {
                        drops =
                            handle_container_close(entity, &pk, &mut player, can_drop, block_ids);
                    }
                }
                InventoryAction::MobEquipment(pk) => {
                    handle_mob_equipment(entity, &pk, &mut players, &mut events);
                }
                InventoryAction::Interact(pk) => {
                    if let Ok(mut player) = players.get_mut(entity) {
                        handle_interact(entity, &pk, &mut player);
                    }
                }
                InventoryAction::Transaction(pk) => {
                    let mode = players
                        .get(entity)
                        .map_or_else(|_| GameMode::default(), |p| *p.mode);
                    handle_inventory_transaction(
                        entity,
                        &pk,
                        &items,
                        &world_template,
                        mode,
                        block_ids,
                        &mut players,
                    );
                }
                InventoryAction::BlockPick(_) | InventoryAction::ActorPick(_) => {
                    if let (Some((item, name)), Ok(mut player)) = (picked, players.get_mut(entity))
                    {
                        pick::select_item(
                            entity,
                            item,
                            name.as_deref(),
                            &mut player,
                            &mut events,
                            block_ids,
                        );
                    }
                }
            }
        }
        let mut fatal = false;
        if let Some(mut handled) = handled {
            drops = std::mem::take(&mut handled.drops);
            fatal = handled.fatal;
            #[cfg(test)]
            if let Some(mut destroyed) =
                world.get_resource_mut::<crate::entity::loose_harm::Destroyed>()
            {
                destroyed.0.append(&mut handled.wasted);
            }
            if !handled.filled.is_empty() {
                match filled.iter_mut().find(|(player, _)| *player == entity) {
                    Some((_, slots)) => slots.merge(handled.filled),
                    None => filled.push((entity, handled.filled)),
                }
            }
            let refused = handled
                .responses
                .iter()
                .any(|answer| answer.result != jolyne::valentine::EnumsItemStackNetResult::Success);
            respond(world, entity, handled, table.as_ref());
            if refused {
                crate::protection::report(
                    world,
                    entity,
                    crate::protection::Exploit::FalseItemRequests,
                );
            }
        }
        if let Some((screen, before, after)) = block_window {
            super::containers::commit_window(world, entity, screen, &before, after);
        }
        if let Some((screen, after, _)) = mount_window {
            mounts::screen::commit(world, entity, screen, &after);
        }
        if closing && let Some(screen) = block_screen {
            super::containers::stop_viewing(world, entity, screen);
        }
        if closing && let Some(trader) = trader {
            super::trading::end(world, trader);
        }
        throw(world, entity, position, drops);
        if reports_hand && let Ok(mut player) = world.get_entity_mut(entity) {
            player.insert(super::appearance::equipment::HandReport::default());
        }
        if fatal {
            world.entity_mut(entity).insert(FatalInventoryRequest);
        }
    }
    for (player, filled) in filled {
        super::appearance::equipment::play_equip_sounds(world, player, filled);
    }
}

/// Whether `entity` has what [`spawn_item_drop`](crate::entity::spawn_item_drop)
/// needs of a thrower.
pub(in crate::server::game) fn can_throw(world: &World, entity: Entity) -> bool {
    world
        .get::<crate::entity::components::Rotation>(entity)
        .is_some()
        && crate::entity::item_drop::drop_thrower_id(world, entity).is_some()
}

/// Throw stacks an inventory change took from `entity`, which [`can_throw`].
pub(in crate::server::game) fn throw(
    world: &mut World,
    entity: Entity,
    position: Option<glam::DVec3>,
    stacks: Vec<ItemStack>,
) {
    for stack in stacks {
        let spawned = crate::entity::item_drop::spawn_item_drop(
            world,
            position.expect("validated player has a position"),
            stack,
            Some(entity),
        );
        assert!(
            spawned.is_some(),
            "exclusive drop commit preserves validated thrower components"
        );
    }
}

/// What one ItemStackRequest packet did.
#[derive(Default)]
struct HandledRequests {
    /// One response per request, in order.
    responses: Vec<jolyne::valentine::ItemStackResponseInfo>,
    /// Stacks thrown by committed frames; the exclusive caller spawns them
    /// before the next input packet can mutate the thrower.
    drops: Vec<ItemStack>,
    /// The armour slots and off hand the committed frames changed.
    filled: super::appearance::equipment::Filled,
    /// Station work of committed frames, in order.
    station_uses: Vec<stations::StationUse>,
    /// What crafts made and nobody took, for the count of all items.
    #[cfg(test)]
    wasted: Vec<ItemStack>,
    /// A request ID was invalid: the connection is terminated.
    fatal: bool,
}

/// Answer an ItemStackRequest packet: what its station work and the item left
/// in an enchanting table send first, the response, then what follows it.
fn respond(
    world: &mut World,
    entity: Entity,
    handled: HandledRequests,
    table: Option<&stations::enchanting::TableBefore>,
) {
    let after: Vec<_> = handled
        .station_uses
        .into_iter()
        .map(|used| stations::window::before_response(world, entity, used))
        .collect();
    if let Some(table) = table {
        stations::enchanting::after_request(world, entity, table);
    }
    if let Some(session) = world.get::<PlayerSession>(entity) {
        if !handled.responses.is_empty() {
            let _ = session.send(McpePacket::from(
                jolyne::valentine::ItemStackResponsePacket {
                    responses: handled.responses,
                },
            ));
        }
        if handled.fatal {
            let _ = session.send(McpePacket::from(invalid_request_warning()));
        }
    }
    for after in after {
        stations::window::after_response(world, entity, after);
    }
}

/// Process the requests of one packet in order. Equipment changes are sent at
/// once, before the response.
#[allow(clippy::too_many_arguments)]
fn handle_item_stack_request(
    pk: &jolyne::valentine::ItemStackRequestPacket,
    items: &ItemRegistry,
    crafting: &crate::crafting::execution::CraftingExecutor,
    rules: &stations::StationRules,
    (maps, new_maps): (Option<&super::maps::Maps>, u32),
    world_template: &super::types::ServerWorldTemplate,
    block_ids: BlockNetworkIds,
    player: &mut PlayerInventoryItem<'_, '_>,
    can_drop: bool,
    beacon_level: u8,
    window: Option<(&mut Inventory, &mounts::screen::MountSlots)>,
    offers: &[super::trading::OpenOffer],
) -> HandledRequests {
    let (mut block, mount) = match window {
        Some((slots, mount)) => (Some(slots), mount),
        None => (None, &mounts::screen::NO_MOUNT),
    };
    let creative_item = |net_id: u32| creative_stack(items, world_template, net_id, block_ids);
    let creative = *player.mode == GameMode::Creative;
    let mut ctx = engine::Context {
        screen: player.windows.screen(),
        creative,
        can_drop,
        now: Instant::now(),
        creative_item: &creative_item,
        crafting,
        station: engine::StationContext {
            items,
            rules,
            levels: player.experience.map_or(0, |experience| experience.level),
            offered: player
                .enchanting
                .and_then(|enchanting| enchanting.offered()),
            maps,
            new_maps,
            beacon_level,
            offers: Some(offers),
        },
        mount,
    };
    let mut handled = HandledRequests::default();
    for request in &pk.requests {
        let mut stores = engine::Stores {
            main: &mut player.main.0,
            armor: &mut player.armor,
            offhand: &mut player.offhand.0,
            ui: &mut player.ui.0,
            block: block.as_deref_mut(),
        };
        let outcome = engine::process(request, &mut stores, &mut player.request_ids, &ctx);
        if outcome.fatal_invalid_id {
            handled.fatal = true;
            break;
        }
        send_equipment_updates(
            &outcome.equipment,
            &player.armor,
            &player.offhand.0,
            player.session,
            block_ids,
        );
        handled
            .filled
            .add(&outcome.equipment.armor, outcome.equipment.offhand);
        handled.drops.extend(outcome.drops);
        if let Some(wasted) = outcome.wasted {
            debug!(
                item = wasted.item_id(),
                count = wasted.count,
                "a craft left some of its result: it is gone"
            );
            #[cfg(test)]
            handled.wasted.push(wasted);
        }
        handled.responses.extend(outcome.response);
        if let Some(used) = outcome.station_use {
            // Later requests of the packet pay from what is left, and an
            // enchant ends the offers it was one of.
            if !creative {
                ctx.station.levels -= used.levels();
            }
            if matches!(used, stations::StationUse::Enchant { .. }) {
                ctx.station.offered = None;
            }
            if matches!(used, stations::StationUse::Map(Some(_))) {
                ctx.station.new_maps = ctx.station.new_maps.saturating_sub(1);
            }
            if let stations::StationUse::Trade { index, times } = used
                && let Some(offer) = offers.get(index)
            {
                offer
                    .uses_left
                    .set(offer.uses_left.get().saturating_sub(times));
            }
            handled.station_uses.push(used);
        }
    }
    handled
}

/// BDS 1.26.51, entity-player-drop-20261026-v4 seq 468/471: positive ID 1
/// receives this terminating warning, then RakNet closes. There is no
/// Minecraft Disconnect packet. The network loop owns flushing the warning
/// and closing the transport when it sees Terminatingconnection. The message
/// omits BDS's reader-failure suffix (`crate::network::violation`).
fn invalid_request_warning() -> jolyne::valentine::PacketViolationWarningPacket {
    use jolyne::valentine::{EnumsPacketViolationSeverity, EnumsPacketViolationType};
    crate::network::violation::packet_violation(
        EnumsPacketViolationType::Packetmalformed,
        EnumsPacketViolationSeverity::Terminatingconnection,
        147,
        Some("expected a valid ItemStackRequestId"),
    )
}

/// BDS follows a committed armour change with `InventorySlot` for the armour
/// window (120) and an offhand change with the offhand window's (119)
/// `InventoryContent`, both before the response.
/// Send one armour slot of `player` to its client (`InventorySlot` in the
/// armour window, as after an equipment change).
pub(crate) fn send_armour_slot(world: &World, player: Entity, slot: usize) {
    let (Some(armour), Some(session)) = (
        world.get::<ArmourInventory>(player),
        world.get::<PlayerSession>(player),
    ) else {
        return;
    };
    let changes = engine::EquipmentChanges {
        armor: vec![slot],
        offhand: false,
    };
    send_equipment_updates(
        &changes,
        armour,
        &ItemStack::empty(),
        session,
        super::types::block_network_ids(world),
    );
}

fn send_equipment_updates(
    changes: &engine::EquipmentChanges,
    armor: &ArmourInventory,
    offhand: &ItemStack,
    session: &PlayerSession,
    block_ids: BlockNetworkIds,
) {
    for &slot in &changes.armor {
        let Some(item) = armor
            .slot(slot)
            .and_then(|stack| wire_item(stack, block_ids))
        else {
            continue;
        };
        let _ = session.send(McpePacket::from(jolyne::valentine::InventorySlotPacket {
            container_id: ARMOR_WINDOW,
            slot: slot as u32,
            full_container_name: None,
            storage_item: None,
            item,
        }));
    }
    if changes.offhand
        && let Some(item) = wire_item(offhand, block_ids)
    {
        let _ = session.send(McpePacket::from(
            jolyne::valentine::InventoryContentPacket {
                container_id: OFFHAND_WINDOW.into(),
                slots: vec![item],
                full_container_name: UNNAMED_CONTAINER,
                storage_item: WireItem::default(),
            },
        ));
    }
}

/// Send `player`'s off hand to its client (the offhand window's
/// `InventoryContent`, as after an equipment change).
pub(crate) fn send_offhand(world: &World, player: Entity) {
    let (Some(armour), Some(offhand), Some(session)) = (
        world.get::<ArmourInventory>(player),
        world.get::<OffhandSlot>(player),
        world.get::<PlayerSession>(player),
    ) else {
        return;
    };
    let changes = engine::EquipmentChanges {
        armor: Vec::new(),
        offhand: true,
    };
    send_equipment_updates(
        &changes,
        armour,
        &offhand.0,
        session,
        super::types::block_network_ids(world),
    );
}

/// Fixed window IDs of the player's own containers.
pub(crate) const INVENTORY_WINDOW: u8 = 0;
pub(crate) const OFFHAND_WINDOW: u8 = 119;
pub(crate) const ARMOR_WINDOW: u8 = 120;
pub(crate) const UI_WINDOW: u8 = 124;

/// The container name BDS puts in `InventoryContent` for the player's own
/// windows: the zero value (`AnvilInputContainer`, no dynamic ID).
pub(crate) const UNNAMED_CONTAINER: jolyne::valentine::FullContainerName =
    jolyne::valentine::FullContainerName {
        container_name: EnumsContainerEnumName::Anvilinputcontainer,
        dynamic_id: None,
    };

/// The stack a `CraftCreative` action creates: the advertised creative item
/// with its aux value, block and user data.
fn creative_stack(
    items: &ItemRegistry,
    world_template: &super::types::ServerWorldTemplate,
    creative_net_id: u32,
    block_ids: BlockNetworkIds,
) -> Option<ItemStack> {
    let source = &world_template
        .0
        .creative_content
        .entries
        .iter()
        .find(|entry| entry.creative_net_id.id == creative_net_id)?
        .item_instance;
    let item = items.item_type_by_network_id(source.id)?;
    // The instance descriptor carries the wire block id as an i32; hashes use all 32 bits.
    let block = items.block_from_wire(block_ids, source.block_runtime_id as u32)?;
    let stack = ItemStack::new(item, 1)
        .with_runtime_id(i32::try_from(block).ok()?)
        .with_damage(i16::try_from(source.auxvalue).ok()?)
        .with_nbt(source.user_data_buffer.clone());
    Some(stack)
}

/// Signed `ContainerType` values (int8 on the wire, `u8` fields in Valentine).
///
/// BDS 1.26.51 opens the player's own inventory with `INVENTORY` (-1), a
/// crafting table with `WORKBENCH` (1), and answers the client's
/// `ContainerClose` with `NONE` (-9); see
/// `crates/valentine/tests/wire_probe_conformance.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i8)]
enum WireContainerType {
    None = -9,
    Inventory = -1,
    Workbench = 1,
}

impl WireContainerType {
    const fn byte(self) -> u8 {
        self as i8 as u8
    }
}

/// BDS answers a client close with the ID of the window it had open (the
/// client names window 0 for its own inventory) and type `NONE`.
///
/// What lies on the cursor, in a crafting grid or in a trade's slots stays there
/// ([`outlasts_its_screen`]); what lies in a station returns to the inventory, and what
/// does not fit is thrown ([`empty_ui`]). Returns those throws.
fn handle_container_close(
    entity: Entity,
    pk: &ContainerClosePacket,
    player: &mut PlayerInventoryItem<'_, '_>,
    can_drop: bool,
    block_ids: BlockNetworkIds,
) -> Vec<ItemStack> {
    debug!(entity = ?entity, container_id = pk.container_id, "ContainerClose");
    let container_id = player.windows.close().unwrap_or(pk.container_id);
    let _ = player.session.send(McpePacket::from(ContainerClosePacket {
        container_id,
        container_type: WireContainerType::None.byte(),
        server_initiated_close: false,
    }));
    let in_station = |slot| !outlasts_its_screen(slot);
    let (moved, drops) = empty_ui(&mut player.ui.0, &mut player.main.0, in_station, can_drop);
    if moved {
        send_inventory(&player.main.0, player.session, block_ids);
        send_window(UI_WINDOW, &player.ui.0, player.session, block_ids);
    }
    drops
}

/// Whether BDS 1.26.51 leaves what lies in the UI container's `slot` there when its
/// screen closes, unseen until the player opens such a screen again: on the cursor, in
/// the player's own grid or a crafting table's, and in the two slots of a trade
/// (`measured/technical/crafts.json`, `trade_left.json`). The stations' slots are not
/// among them (`docs/decisions/0115-hand-back-what-lies-in-a-closed-enchanting-table.md`).
fn outlasts_its_screen(slot: usize) -> bool {
    let trade = [containers::TRADE_FIRST_SLOT, containers::TRADE_SECOND_SLOT];
    slot == crate::entity::components::CURSOR_SLOT
        || (28..=40).contains(&slot)
        || trade.map(usize::from).contains(&slot)
}

/// Move the stacks in the UI container's slots that `which` names to the inventory.
/// Returns whether there was one and the stacks to throw because they do not fit;
/// without a valid thrower those stay in the UI container instead of being lost.
fn empty_ui(
    ui: &mut Inventory,
    main: &mut Inventory,
    which: impl Fn(usize) -> bool,
    can_drop: bool,
) -> (bool, Vec<ItemStack>) {
    let mut drops = Vec::new();
    let mut moved = false;
    for slot in (0..ui.size()).filter(|&slot| which(slot)) {
        let stack = ui.item(slot).expect("slot within UI").clone();
        if stack.is_empty() {
            continue;
        }
        moved = true;
        let (_, leftover) = main.add_item(stack);
        let keep = if leftover.is_empty() || !can_drop {
            leftover
        } else {
            drops.push(leftover);
            ItemStack::empty()
        };
        let _ = ui.set_item(slot, keep);
    }
    (moved, drops)
}

/// Close the window of a block (a container, crafting table or station) or a
/// mount or a trader from the server side, with what becomes of the items in it
/// when the client closes it.
pub(crate) fn close_block_window(world: &mut World, player: Entity) {
    let Some(mut windows) = world.get_mut::<ContainerWindows>(player) else {
        return;
    };
    let screen = windows.screen();
    let container_type = match screen {
        ScreenKind::None | ScreenKind::Inventory => return,
        ScreenKind::Workbench => WireContainerType::Workbench.byte(),
        ScreenKind::Block(block) => block.kind.wire_type() as u8,
        ScreenKind::Station(station) => station.kind.window().container_type as u8,
        ScreenKind::Trade(_) => super::trading::TRADE_WINDOW,
        ScreenKind::Mount(mount) => mount.screen.wire_type() as u8,
        ScreenKind::Editor(editor) => editor.wire_type(),
    };
    let Some(container_id) = windows.close() else {
        return;
    };
    match screen {
        ScreenKind::Block(block) => super::containers::stop_viewing(world, player, block),
        ScreenKind::Trade(trader) => super::trading::end(world, trader),
        _ => {}
    }
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(McpePacket::from(ContainerClosePacket {
            container_id,
            container_type,
            server_initiated_close: true,
        }));
    }
    return_ui_items(world, player);
}

/// Close whatever `player` has open, its own inventory too, and give it back
/// what is in its cursor, crafting grid or station: it leaves the world.
pub(crate) fn close_every_window(world: &mut World, player: Entity) {
    close_block_window(world, player);
    let open = world
        .get_mut::<ContainerWindows>(player)
        .and_then(|mut windows| windows.close());
    if let (Some(container_id), Some(session)) = (open, world.get::<PlayerSession>(player)) {
        let _ = session.send(McpePacket::from(ContainerClosePacket {
            container_id,
            container_type: WireContainerType::Inventory.byte(),
            server_initiated_close: true,
        }));
    }
    // What BDS does with items in a closed screen's slots then is not measured.
    give_back(world, player, |_| true);
}

/// Give `player` back what lay in the station whose window the server closed, as a
/// close by the client does.
pub(super) fn return_ui_items(world: &mut World, player: Entity) {
    give_back(world, player, |slot| !outlasts_its_screen(slot));
}

fn give_back(world: &mut World, player: Entity, which: impl Fn(usize) -> bool) {
    let position = world.get::<Position>(player).map(|position| position.0);
    let can_drop = position.is_some() && can_throw(world, player);
    let mut inventories = world.query::<(&mut PlayerUi, &mut MainInventory)>();
    let Ok((mut ui, mut main)) = inventories.get_mut(world, player) else {
        return;
    };
    let (moved, drops) = empty_ui(&mut ui.0, &mut main.0, which, can_drop);
    if moved {
        let block_ids = super::types::block_network_ids(world);
        if let (Some(session), Some(ui), Some(main)) = (
            world.get::<PlayerSession>(player),
            world.get::<PlayerUi>(player),
            world.get::<MainInventory>(player),
        ) {
            send_inventory(&main.0, session, block_ids);
            send_window(UI_WINDOW, &ui.0, session, block_ids);
        }
    }
    throw(world, player, position, drops);
}

/// Crafting table `use`: BDS opens an unmanaged WORKBENCH screen at the
/// block with no actor, from the same window-ID counter as the inventory.
/// A second open while a window is open is ignored (it crashes the client).
pub(super) fn open_workbench(world: &mut World, entity: Entity, at: (i32, i32, i32)) {
    let Some(mut windows) = world.get_mut::<ContainerWindows>(entity) else {
        return;
    };
    if windows.open_id().is_some() {
        return;
    }
    let container_id = windows.open(ScreenKind::Workbench);
    if let Some(session) = world.get::<PlayerSession>(entity) {
        let _ = session.send(McpePacket::from(ContainerOpenPacket {
            container_id,
            container_type: WireContainerType::Workbench.byte(),
            position: BlockPos {
                x: at.0,
                y: at.1,
                z: at.2,
            },
            target_actor_id: ActorUniqueId {
                actor_unique_id: -1,
            },
        }));
    }
}

fn handle_mob_equipment(
    entity: Entity,
    pk: &jolyne::valentine::MobEquipmentPacket,
    players: &mut Query<PlayerInventory>,
    events: &mut ResMut<InventoryEvents>,
) {
    // An off-hand report names that window; it selects nothing.
    if pk.container_id == INVENTORY_WINDOW
        && let Ok(mut player) = players.get_mut(entity)
    {
        let old_slot = player.held_slot.0;
        // Describe the committed (clamped) selection so a repeated
        // out-of-range request is not reported as another change.
        let mut committed = *player.held_slot;
        committed.set(pk.selected_slot);
        let new_slot = committed.0;
        if old_slot != new_slot {
            *player.held_slot = committed;
            trace!(entity = ?entity, slot = new_slot, "Player changed held slot");
            events.0.push(ServerEvent::PlayerHeldSlotChange {
                entity,
                old_slot,
                new_slot,
            });
        }
    }
}

fn handle_interact(entity: Entity, pk: &InteractPacket, player: &mut PlayerInventoryItem<'_, '_>) {
    debug!(entity = ?entity, action = ?pk.action, "Interact packet");

    match pk.action {
        EnumsInteractPacketPayloadAction::Openinventory => {
            // A second ContainerOpen for an open window crashes the client.
            if player.windows.open_id().is_some() {
                debug!(entity = ?entity, "Window already open, skipping");
                return;
            }
            let container_id = player.windows.open(ScreenKind::Inventory);
            // BDS sends the block position of the player's (eye) position.
            let at = player.position.0.floor();
            let _ = player.session.send(McpePacket::from(ContainerOpenPacket {
                container_id,
                container_type: WireContainerType::Inventory.byte(),
                position: BlockPos {
                    x: at.x as i32,
                    y: at.y as i32,
                    z: at.z as i32,
                },
                target_actor_id: ActorUniqueId {
                    actor_unique_id: -1,
                },
            }));
        }
        EnumsInteractPacketPayloadAction::Interactupdate => {}
        _ => {
            debug!(entity = ?entity, action = ?pk.action, "Unhandled Interact action");
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_inventory_transaction(
    entity: Entity,
    pk: &jolyne::valentine::InventoryTransactionPacket,
    items: &Res<super::types::ItemRegistryResource>,
    world_template: &super::types::ServerWorldTemplate,
    mode: GameMode,
    block_ids: BlockNetworkIds,
    players: &mut Query<PlayerInventory>,
) {
    let transaction = &pk.transaction;

    // Clients choose how many transactions they send, so the full form stays at trace.
    trace!(entity = ?entity, transaction = ?transaction, "InventoryTransaction");

    match transaction {
        InventoryTransactionPacketTransaction::NormalTransactionData(normal) => {
            handle_normal_transaction(
                entity,
                &normal.actions.actions,
                items,
                world_template,
                mode,
                block_ids,
                players,
            );
        }
        InventoryTransactionPacketTransaction::InventoryMismatchData(_) => {
            if let Ok(player) = players.get(entity) {
                send_inventory(&player.main.0, player.session, block_ids);
            }
        }
        InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(use_item) => {
            // Click-block uses go to the block system and air uses to
            // `item_use`; nothing else reaches here.
            debug!(action = ?use_item.action_type, "Unhandled ItemUse action in inventory system");
        }
        InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(_) => {
            debug!("ItemUseOnEntity transaction");
        }
        InventoryTransactionPacketTransaction::ItemReleaseInventoryTransaction(_) => {
            // Routed to `item_use` by the packet router.
        }
    }
}

fn handle_normal_transaction(
    entity: Entity,
    actions: &[jolyne::valentine::InventoryAction],
    items: &Res<super::types::ItemRegistryResource>,
    world_template: &super::types::ServerWorldTemplate,
    mode: GameMode,
    block_ids: BlockNetworkIds,
    players: &mut Query<PlayerInventory>,
) {
    if let Ok(mut player) = players.get_mut(entity)
        && !(may_name(&player.main.0, actions, world_template, mode, block_ids)
            && apply_normal_actions(&mut player.main.0, actions, &items.0, mode, block_ids))
    {
        send_inventory(&player.main.0, player.session, block_ids);
    }
}

/// Whether a creative client may put what `actions` name into its slots: each a
/// stack it holds or one the creative inventory lists, data and block included.
/// Hidden items (elements, hard glass, double slabs) and made-up data are neither.
/// Outside creative [`apply_normal_actions`] lets nothing new in at all.
fn may_name(
    inv: &Inventory,
    actions: &[jolyne::valentine::InventoryAction],
    world_template: &super::types::ServerWorldTemplate,
    mode: GameMode,
    block_ids: BlockNetworkIds,
) -> bool {
    if mode != GameMode::Creative {
        return true;
    }
    let same = |a: &WireItem, id: i32, aux: u32, block: u32, data: &[u8]| {
        i32::from(a.id) == id
            && a.auxvalue == aux
            && a.block_runtime_id == block
            && a.user_data_buffer[..] == *data
    };
    actions.len() <= inv.size()
        && actions.iter().map(|action| &action.to_item).all(|to| {
            to.id == 0
                || world_template
                    .0
                    .creative_content
                    .entries
                    .iter()
                    .any(|entry| {
                        let listed = &entry.item_instance;
                        let block = listed.block_runtime_id as u32;
                        same(
                            to,
                            listed.id,
                            listed.auxvalue,
                            block,
                            &listed.user_data_buffer,
                        )
                    })
                || inv
                    .slots()
                    .iter()
                    .filter(|held| !held.is_empty() && carries(held, to))
                    .filter_map(|held| wire_item(held, block_ids))
                    .any(|held| {
                        let data = &to.user_data_buffer;
                        same(
                            to,
                            held.id.into(),
                            held.auxvalue,
                            held.block_runtime_id,
                            data,
                        )
                    })
        })
}

type WireItem = jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData;

/// A stack as BDS sends it in inventory packets, stack network ID included,
/// with its block state in the session's wire numbering.
pub(crate) fn wire_item(stack: &ItemStack, block_ids: BlockNetworkIds) -> Option<WireItem> {
    if stack.is_empty() {
        return Some(WireItem::default());
    }
    let network_id = stack.item()?.network_id();
    Some(WireItem {
        id: i16::try_from(network_id).ok()?,
        stacksize: u16::from(stack.count),
        auxvalue: u32::try_from(stack.damage).ok()?,
        net_id_variant: Some(stack.net_id),
        block_runtime_id: block_ids
            .item_block_to_wire(network_id, u32::try_from(stack.runtime_id).ok()?),
        user_data_buffer: stack.user_data(),
    })
}

pub(crate) fn validated_item(
    wire: &WireItem,
    items: &ItemRegistry,
    block_ids: BlockNetworkIds,
) -> Option<ItemStack> {
    if wire.id == 0 {
        return (wire.stacksize == 0
            && wire.auxvalue == 0
            && wire.block_runtime_id == 0
            && wire.user_data_buffer.is_empty())
        .then(ItemStack::empty);
    }
    let item = items.item_type_by_network_id(i32::from(wire.id))?;
    // Kept items nobody registers are shown as this one. A client that names it
    // means one of those, whose name only the server has.
    if item.identifier() == crate::registry::item::SHOWN_AS {
        return None;
    }
    if wire.stacksize == 0
        || wire.stacksize > u16::from(item.max_stack_size())
        || !user_data::fits(&wire.user_data_buffer, usize::MAX)
    {
        return None;
    }
    let stack = ItemStack::new(item, u8::try_from(wire.stacksize).ok()?)
        .with_runtime_id(
            i32::try_from(items.block_from_wire(block_ids, wire.block_runtime_id)?).ok()?,
        )
        .with_damage(i16::try_from(wire.auxvalue).ok()?)
        .with_nbt(wire.user_data_buffer.clone());
    Some(stack)
}

/// Whether `wire` has exactly the user data of `stack`, compared undecoded.
fn carries(stack: &ItemStack, wire: &WireItem) -> bool {
    user_data::is_stored(stack.item_id(), stack.nbt(), &wire.user_data_buffer)
}

/// Validate against the original inventory, then commit all slots together.
/// Duplicate slots and non-main containers are unsupported, not implicit grants.
fn apply_normal_actions(
    inv: &mut Inventory,
    actions: &[jolyne::valentine::InventoryAction],
    items: &ItemRegistry,
    mode: GameMode,
    block_ids: BlockNetworkIds,
) -> bool {
    let mut changes: Vec<(usize, ItemStack)> = Vec::with_capacity(actions.len().min(inv.size()));
    if actions.len() > inv.size() {
        return false;
    }
    for action in actions {
        if action.source.source_type != EnumsInventorySourceType::Containerinventory
            || action.source.container_id != Some(0)
            || action.source.bit_flags.is_some()
        {
            return false;
        }
        let Ok(slot) = usize::try_from(action.slot) else {
            return false;
        };
        let Some(actual) = inv.item(slot) else {
            return false;
        };
        if changes.iter().any(|(previous, _)| *previous == slot) {
            return false;
        }
        let Some(expected) = wire_item(actual, block_ids) else {
            return false;
        };
        // Stack prediction IDs are transport bookkeeping, not item identity;
        // user data compares as stored (an omitted buffer equals the default).
        let expected = WireItem {
            net_id_variant: action.from_item.net_id_variant,
            user_data_buffer: action.from_item.user_data_buffer.clone(),
            ..expected
        };
        if expected != action.from_item || !carries(actual, &action.from_item) {
            return false;
        }
        // Outside creative only user data of an affected slot can be right.
        // That is asked before it is decoded, which takes the server far
        // longer than it takes a client to send it.
        let owned = |action: &jolyne::valentine::InventoryAction| {
            let slot = usize::try_from(action.slot).ok();
            slot.and_then(|slot| inv.item(slot))
        };
        if mode != GameMode::Creative
            && action.to_item.id != 0
            && !actions
                .iter()
                .filter_map(owned)
                .any(|item| carries(item, &action.to_item))
        {
            return false;
        }
        let Some(item) = validated_item(&action.to_item, items, block_ids) else {
            return false;
        };
        // What a creative client makes up is saved and sent to others, so its
        // size is bounded. An item the player has, a box of books say, may be
        // moved and copied at any size.
        if !user_data::fits(&action.to_item.user_data_buffer, user_data::MAX_SHOWN_BYTES)
            && !inv.slots().iter().any(|held| held.same_kind(&item))
        {
            return false;
        }
        changes.push((slot, item));
    }
    if mode != GameMode::Creative {
        // Compare every affected item identity (including damage and NBT),
        // also of items that do not stack.
        // The bounded main inventory keeps this allocation-free tally small.
        for identity in changes
            .iter()
            .flat_map(|(slot, item)| [inv.item(*slot).unwrap(), item])
        {
            if identity.is_empty() {
                continue;
            }
            let before: u32 = changes
                .iter()
                .map(|(slot, _)| inv.item(*slot).unwrap())
                .filter(|item| item.same_kind(identity) && item.runtime_id == identity.runtime_id)
                .map(|item| u32::from(item.count))
                .sum();
            let after: u32 = changes
                .iter()
                .map(|(_, item)| item)
                .filter(|item| item.same_kind(identity) && item.runtime_id == identity.runtime_id)
                .map(|item| u32::from(item.count))
                .sum();
            if before != after {
                return false;
            }
        }
    }
    for (slot, item) in changes {
        inv.set_item(slot, item).expect("validated inventory slot");
    }
    true
}

fn send_inventory(inv: &Inventory, session: &PlayerSession, block_ids: BlockNetworkIds) {
    send_window(INVENTORY_WINDOW, inv, session, block_ids);
}

/// Full `InventoryContent` for one of the player's fixed windows, or a
/// mount's.
pub(crate) fn send_window(
    window: u8,
    inv: &Inventory,
    session: &PlayerSession,
    block_ids: BlockNetworkIds,
) {
    let Some(slots) = (0..inv.size())
        .map(|slot| wire_item(inv.item(slot).unwrap(), block_ids))
        .collect::<Option<Vec<_>>>()
    else {
        tracing::warn!(
            window,
            "Cannot resync a window containing an unrepresentable server item"
        );
        return;
    };
    let _ = session.send(McpePacket::from(
        jolyne::valentine::InventoryContentPacket {
            container_id: window.into(),
            slots,
            full_container_name: UNNAMED_CONTAINER,
            storage_item: WireItem::default(),
        },
    ));
}

/// Correct client prediction after a rejected gameplay inventory mutation.
pub(super) fn resync_inventory(world: &World, entity: Entity) {
    if let (Some(inv), Some(session)) = (
        world.get::<MainInventory>(entity),
        world.get::<PlayerSession>(entity),
    ) {
        send_inventory(&inv.0, session, super::types::block_network_ids(world));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::components::Inventory;
    use jolyne::valentine::{EnumsItemStackNetResult, McpePacketData};

    fn registry() -> ItemRegistry {
        crate::registry::item::test_support::registry(&[("minecraft:honey_bottle", 77, 16)])
    }

    fn descriptor(
        count: u16,
    ) -> jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
        jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
            id: if count == 0 { 0 } else { 77 },
            stacksize: count,
            ..Default::default()
        }
    }

    fn action(slot: u32, from: u16, to: u16) -> jolyne::valentine::InventoryAction {
        jolyne::valentine::InventoryAction {
            source: jolyne::valentine::InventorySource {
                source_type: EnumsInventorySourceType::Containerinventory,
                container_id: Some(0),
                ..Default::default()
            },
            slot,
            from_item: descriptor(from),
            to_item: descriptor(to),
        }
    }

    #[test]
    fn forged_stacks_are_rejected_without_truncation() {
        let items = registry();
        for count in [17, 256, 272, u16::MAX] {
            let mut inv = Inventory::new(2);
            assert!(!apply_normal_actions(
                &mut inv,
                &[action(0, 0, count)],
                &items,
                GameMode::Creative,
                BlockNetworkIds::Hashed
            ));
            assert!(inv.item(0).unwrap().is_empty());
        }
        let mut inv = Inventory::new(2);
        let mut forged = action(0, 0, 1);
        forged.to_item.id = -12;
        assert!(!apply_normal_actions(
            &mut inv,
            &[forged],
            &items,
            GameMode::Creative,
            BlockNetworkIds::Hashed
        ));
    }

    #[test]
    fn an_item_with_endlessly_nested_data_is_refused() {
        let items = registry();
        let block_ids = BlockNetworkIds::Hashed;
        let mut nested = vec![0xff, 0xff, 1, 10, 0, 0, 9, 0, 0];
        for _ in 0..1_000_000 {
            nested.extend([9, 1, 0, 0, 0]);
        }
        nested.extend([0; 14]);
        let mut hostile = action(0, 0, 1);
        hostile.to_item.user_data_buffer = nested.into();
        let mut inv = Inventory::new(36);
        for mode in [GameMode::Creative, GameMode::Survival] {
            let done = apply_normal_actions(&mut inv, &[hostile.clone()], &items, mode, block_ids);
            assert!(!done);
        }
        assert!(inv.item(0).unwrap().is_empty());
    }

    #[test]
    fn survival_cannot_create_copy_or_alter_an_item_that_does_not_stack() {
        let items = crate::registry::item::test_support::registry(&[("minecraft:sword", 78, 1)]);
        let sword = |data: &'static [u8]| {
            let mut wire = descriptor(1);
            wire.id = 78;
            wire.user_data_buffer = data.into();
            wire
        };
        let set = |slot, from: &[u8], to: Option<&'static [u8]>| {
            let mut change = action(slot, 0, 0);
            if !from.is_empty() {
                change.from_item = sword(b"\0\0mine");
            }
            if let Some(data) = to {
                change.to_item = sword(data);
            }
            change
        };
        let mine: &'static [u8] = b"\0\0mine";
        let mut inv = Inventory::new(4);
        let owned = items.stack("minecraft:sword", 1).unwrap().with_nbt(mine);
        inv.set_item(0, owned.clone()).unwrap();
        let mut change = |actions: &[jolyne::valentine::InventoryAction]| {
            let mode = GameMode::Survival;
            let done =
                apply_normal_actions(&mut inv, actions, &items, mode, BlockNetworkIds::Hashed);
            (done, inv.slots().iter().filter(|s| !s.is_empty()).count())
        };
        assert_eq!(change(&[set(1, b"", Some(mine))]), (false, 1), "created");
        let copy = [set(0, mine, Some(mine)), set(1, b"", Some(mine))];
        assert_eq!(change(&copy), (false, 1), "copied");
        let alter = [set(0, mine, Some(b"\0\0better"))];
        assert_eq!(change(&alter), (false, 1), "altered");
        assert_eq!(change(&[set(0, mine, None)]), (false, 1), "destroyed");
        let theirs = [set(0, mine, None), set(1, b"", Some(b"\0\0other"))];
        assert_eq!(change(&theirs), (false, 1), "moved with other data");
        let swap = [set(0, mine, None), set(1, b"", Some(mine))];
        assert_eq!(change(&swap), (true, 1), "moved");
        assert!(inv.item(1).unwrap().same_kind(&owned));
    }

    #[test]
    fn stale_from_item_rejects_entire_transaction() {
        let items = registry();
        let mut inv = Inventory::new(2);
        inv.set_item(0, items.stack("minecraft:honey_bottle", 8).unwrap())
            .unwrap();
        let actions = [action(0, 8, 0), action(1, 1, 8)];
        assert!(!apply_normal_actions(
            &mut inv,
            &actions,
            &items,
            GameMode::Survival,
            BlockNetworkIds::Hashed
        ));
        assert_eq!(inv.item(0).unwrap().count, 8);
        assert!(inv.item(1).unwrap().is_empty());
    }

    #[test]
    fn survival_moves_conserve_items_and_clear_source() {
        let items = registry();
        let mut inv = Inventory::new(2);
        inv.set_item(0, items.stack("minecraft:honey_bottle", 8).unwrap())
            .unwrap();
        assert!(!apply_normal_actions(
            &mut inv,
            &[action(1, 0, 8)],
            &items,
            GameMode::Survival,
            BlockNetworkIds::Hashed
        ));
        assert!(apply_normal_actions(
            &mut inv,
            &[action(0, 8, 0), action(1, 0, 8)],
            &items,
            GameMode::Survival,
            BlockNetworkIds::Hashed
        ));
        assert!(inv.item(0).unwrap().is_empty());
        assert_eq!(inv.item(1).unwrap().count, 8);
        assert_eq!(inv.item(1).unwrap().max_stack_size(), 16);
    }

    #[test]
    fn unsupported_sources_containers_and_repeated_slots_are_atomic() {
        let items = registry();
        for bad in [
            {
                let mut a = action(1, 0, 1);
                a.source.container_id = Some(119);
                a
            },
            {
                let mut a = action(1, 0, 1);
                a.source.source_type = EnumsInventorySourceType::Worldinteraction;
                a
            },
            action(99, 0, 1),
            action(0, 0, 1),
        ] {
            let mut inv = Inventory::new(2);
            assert!(!apply_normal_actions(
                &mut inv,
                &[action(0, 0, 1), bad],
                &items,
                GameMode::Creative,
                BlockNetworkIds::Hashed
            ));
            assert!(inv.item(0).unwrap().is_empty());
        }
    }

    #[test]
    fn creative_creation_requires_server_creative_mode() {
        let items = registry();
        for mode in [GameMode::Survival, GameMode::Adventure, GameMode::Spectator] {
            let mut inv = Inventory::new(1);
            assert!(!apply_normal_actions(
                &mut inv,
                &[action(0, 0, 16)],
                &items,
                mode,
                BlockNetworkIds::Hashed
            ));
        }
    }

    #[test]
    fn survival_cannot_change_item_metadata_or_destroy_items() {
        let items = registry();
        let mut inv = Inventory::new(1);
        inv.set_item(0, items.stack("minecraft:honey_bottle", 8).unwrap())
            .unwrap();
        for forged in [
            {
                let mut a = action(0, 8, 8);
                a.to_item.auxvalue = 1;
                a
            },
            {
                let mut a = action(0, 8, 8);
                a.to_item.block_runtime_id = 1;
                a
            },
            {
                let mut a = action(0, 8, 8);
                a.to_item.user_data_buffer = vec![1].into();
                a
            },
            action(0, 8, 0),
        ] {
            assert!(!apply_normal_actions(
                &mut inv,
                &[forged],
                &items,
                GameMode::Survival,
                BlockNetworkIds::Hashed
            ));
            assert_eq!(inv.item(0).unwrap().count, 8);
        }
    }

    /// The components `apply_inventory` needs, inventory screen open.
    fn player(mode: GameMode, tx: tokio::sync::mpsc::Sender<McpePacket>) -> impl Bundle {
        let mut windows = ContainerWindows::default();
        windows.open(ScreenKind::Inventory);
        (
            mode,
            MainInventory::default(),
            ArmourInventory::default(),
            OffhandSlot::default(),
            PlayerUi::default(),
            HeldSlot::default(),
            windows,
            RequestIdAssignments::default(),
            PlayerSession::new(1, "test".into(), None, None, tx),
            Position::new(0.5, 65.62, 0.5),
            crate::entity::components::Rotation::default(),
            crate::entity::components::RuntimeId(1),
        )
    }

    fn run_creative_packet(
        mode: GameMode,
        amount: u8,
    ) -> (World, Entity, tokio::sync::mpsc::Receiver<McpePacket>) {
        use super::super::types::{ItemRegistryResource, ServerWorldTemplate};
        use jolyne::valentine::*;
        use std::sync::Arc;
        let mut world = World::new();
        world.insert_resource(ItemRegistryResource(Arc::new(registry())));
        test_support::insert_executor(&mut world);
        let mut template = jolyne::WorldTemplate::default();
        let mut content = CreativeContentPacket::default();
        content.entries.push(CreativeItemEntryPayload {
            creative_net_id: TypedServerNetIdstructCreativeItemNetIdTag { id: 1 },
            item_instance: CerealizerNetworkItemInstanceDescriptorSerializedData {
                id: 77,
                stacksize: 1,
                auxvalue: 7,
                block_runtime_id: BlockNetworkIds::Hashed.to_wire(33) as i32,
                user_data_buffer: vec![1, 2].into(),
            },
            ..Default::default()
        });
        template.creative_content = Arc::new(content);
        world.insert_resource(super::super::types::ServerConfigResource(Default::default()));
        world.insert_resource(ServerWorldTemplate(Arc::new(template)));
        world.insert_resource(InventoryEvents::default());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let entity = world.spawn(player(mode, tx)).id();
        let actions = vec![
            ItemStackRequestPacketDataRequestDataActionsItem::CraftCreativeActionData(
                ItemStackRequestCerealCraftCreativeActionData {
                    creative_item_net_id: 1,
                    numberofrequestedcrafts: 1,
                    ..Default::default()
                },
            ),
            ItemStackRequestPacketDataRequestDataActionsItem::PlaceActionData(
                ItemStackRequestCerealPlaceActionData {
                    amount,
                    // The client names created output by its request ID.
                    source: ItemStackRequestCerealSlotInfoData {
                        fullcontainername: FullContainerName {
                            container_name: EnumsContainerEnumName::Createdoutputcontainer,
                            dynamic_id: None,
                        },
                        slot: 50,
                        net_id_variant: -1,
                    },
                    destination: ItemStackRequestCerealSlotInfoData {
                        fullcontainername: FullContainerName {
                            container_name:
                                EnumsContainerEnumName::Combinedhotbarandinventorycontainer,
                            dynamic_id: None,
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ),
        ];
        world.insert_resource(InventoryPacketQueue(vec![(
            entity,
            super::InventoryAction::ItemStackRequest(ItemStackRequestPacket {
                requests: vec![ItemStackRequestPacketDataRequestData {
                    client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 {
                        id: -1,
                    },
                    actions,
                    ..Default::default()
                }],
            }),
        )]));
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_inventory);
        schedule.run(&mut world);
        (world, entity, rx)
    }

    #[test]
    fn creative_acquisition_preserves_advertised_metadata_for_later_moves() {
        let (mut world, entity, mut rx) = run_creative_packet(GameMode::Creative, 16);
        let jolyne::valentine::McpePacketData::ItemStackResponsePacket(response) =
            rx.try_recv().unwrap().data
        else {
            panic!("stack response")
        };
        assert_eq!(
            response.responses[0].result,
            EnumsItemStackNetResult::Success
        );
        let stack = world
            .get::<MainInventory>(entity)
            .unwrap()
            .0
            .item(0)
            .unwrap();
        assert_eq!(
            (stack.runtime_id, stack.damage, stack.nbt().map(|b| &b[..])),
            (33, 7, Some([1, 2].as_slice()))
        );
        let mut from = descriptor(16);
        from.block_runtime_id = BlockNetworkIds::Hashed.to_wire(33);
        from.auxvalue = 7;
        from.user_data_buffer = vec![1, 2].into();
        let mut remove = action(0, 16, 0);
        remove.from_item = from.clone();
        let mut insert = action(1, 0, 16);
        insert.to_item = from;
        let items = registry();
        let mut inventory = world.get_mut::<MainInventory>(entity).unwrap();
        assert!(apply_normal_actions(
            &mut inventory.0,
            &[remove, insert],
            &items,
            GameMode::Survival,
            BlockNetworkIds::Hashed
        ));
        assert!(inventory.0.item(0).unwrap().is_empty());
        assert_eq!(inventory.0.item(1).unwrap().damage, 7);
    }

    /// BDS answers a failed request with its status only: no containers and
    /// no `InventoryContent` resync.
    #[test]
    fn rejected_creative_requests_change_nothing_and_send_only_the_status() {
        for (mode, amount, status) in [
            (
                GameMode::Creative,
                0,
                EnumsItemStackNetResult::Invalidadjustedamount,
            ),
            (GameMode::Survival, 16, EnumsItemStackNetResult::Error),
        ] {
            let (world, entity, mut rx) = run_creative_packet(mode, amount);
            assert!(
                world
                    .get::<MainInventory>(entity)
                    .unwrap()
                    .0
                    .slots()
                    .iter()
                    .all(ItemStack::is_empty)
            );
            let jolyne::valentine::McpePacketData::ItemStackResponsePacket(response) =
                rx.try_recv().unwrap().data
            else {
                panic!("stack response")
            };
            assert_eq!(response.responses[0].result, status);
            assert!(response.responses[0].containers.is_none());
            assert!(rx.try_recv().is_err());
        }
    }

    /// Same exchanges as the BDS 1.26.51 captures (`wire_probe_conformance.rs`
    /// and scenario `inventory-moves`): the inventory opens as `INVENTORY`
    /// (-1) under window 2 at the player's block position, the close is
    /// answered with window 2 and `NONE` (-9), and the next open uses 3.
    #[test]
    fn inventory_windows_count_like_bds() {
        use super::super::types::{ItemRegistryResource, ServerWorldTemplate};
        use jolyne::valentine::*;
        use std::sync::Arc;
        let mut world = World::new();
        world.insert_resource(ItemRegistryResource(Arc::new(registry())));
        test_support::insert_executor(&mut world);
        world.insert_resource(super::super::types::ServerConfigResource(Default::default()));
        world.insert_resource(ServerWorldTemplate(Arc::new(
            jolyne::WorldTemplate::default(),
        )));
        world.insert_resource(InventoryEvents::default());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let entity = world.spawn(player(GameMode::Creative, tx)).id();
        *world.get_mut::<ContainerWindows>(entity).unwrap() = ContainerWindows::default();
        let open = || {
            super::InventoryAction::Interact(InteractPacket {
                action: EnumsInteractPacketPayloadAction::Openinventory,
                ..Default::default()
            })
        };
        let close = || {
            super::InventoryAction::ContainerClose(ContainerClosePacket {
                container_id: 0,
                container_type: 0xff,
                server_initiated_close: false,
            })
        };
        world.insert_resource(InventoryPacketQueue(vec![
            (entity, open()),
            (entity, open()),
            (entity, close()),
            (entity, open()),
        ]));
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_inventory);
        schedule.run(&mut world);

        let McpePacketData::ContainerOpenPacket(first) = rx.try_recv().unwrap().data else {
            panic!("container open");
        };
        assert_eq!((first.container_id, first.container_type as i8), (2, -1));
        assert_eq!(
            (first.position.x, first.position.y, first.position.z),
            (0, 65, 0)
        );
        assert_eq!(first.target_actor_id.actor_unique_id, -1);
        let McpePacketData::ContainerClosePacket(close) = rx.try_recv().unwrap().data else {
            panic!("the second open of an open window is ignored; container close");
        };
        assert_eq!((close.container_id, close.container_type as i8), (2, -9));
        assert!(!close.server_initiated_close);
        let McpePacketData::ContainerOpenPacket(second) = rx.try_recv().unwrap().data else {
            panic!("container open");
        };
        assert_eq!(second.container_id, 3);
        assert_eq!(
            world.get::<ContainerWindows>(entity).unwrap().screen(),
            ScreenKind::Inventory
        );
    }

    #[test]
    fn held_slot_events_describe_committed_selection_and_do_not_repeat_after_clamping() {
        #[derive(Resource)]
        struct Selection {
            entity: Entity,
            packet: jolyne::valentine::MobEquipmentPacket,
        }
        fn apply_selection(
            mut players: Query<PlayerInventory>,
            mut events: ResMut<InventoryEvents>,
            selection: Res<Selection>,
        ) {
            handle_mob_equipment(
                selection.entity,
                &selection.packet,
                &mut players,
                &mut events,
            );
        }
        let mut world = World::new();
        world.insert_resource(InventoryEvents::default());
        let (tx, _rx) = tokio::sync::mpsc::channel(4);
        let entity = world.spawn(player(GameMode::Survival, tx)).id();
        world.get_mut::<HeldSlot>(entity).unwrap().0 = 0;
        world.insert_resource(Selection {
            entity,
            packet: jolyne::valentine::MobEquipmentPacket {
                selected_slot: 9,
                ..Default::default()
            },
        });
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_selection);
        schedule.run(&mut world);
        let selected = world.get::<HeldSlot>(entity).unwrap().0;
        assert_eq!(selected, 8);
        let [
            ServerEvent::PlayerHeldSlotChange {
                entity: changed,
                old_slot,
                new_slot,
            },
        ] = world.resource::<InventoryEvents>().0.as_slice()
        else {
            panic!("one committed selection change");
        };
        assert_eq!((*changed, *old_slot, *new_slot), (entity, 0, selected));
        world.resource_mut::<InventoryEvents>().0.clear();
        schedule.run(&mut world);
        assert!(
            world.resource::<InventoryEvents>().0.is_empty(),
            "repeating a selection that normalizes to the current slot is not another change"
        );
    }

    fn close_world(mode: GameMode) -> (World, Entity, tokio::sync::mpsc::Receiver<McpePacket>) {
        use super::super::types::{ItemRegistryResource, ServerWorldTemplate};
        use std::sync::Arc;
        let mut world = World::new();
        world.insert_resource(ItemRegistryResource(Arc::new(registry())));
        test_support::insert_executor(&mut world);
        world.insert_resource(super::super::types::ServerConfigResource(Default::default()));
        world.insert_resource(ServerWorldTemplate(Arc::new(
            jolyne::WorldTemplate::default(),
        )));
        world.insert_resource(InventoryEvents::default());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let entity = world.spawn(player(mode, tx)).id();
        (world, entity, rx)
    }

    fn run_close(world: &mut World, entity: Entity) {
        world.insert_resource(InventoryPacketQueue(vec![(
            entity,
            super::InventoryAction::ContainerClose(ContainerClosePacket {
                container_id: 0,
                container_type: 0xff,
                server_initiated_close: false,
            }),
        )]));
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_inventory);
        schedule.run(world);
    }

    /// The slots that keep their items in a closed screen, and one of a station.
    const LEFT: [(usize, &str, u8); 5] = [
        (0, "minecraft:gold_ingot", 2),
        (4, "minecraft:stick", 64),
        (28, "minecraft:gold_ingot", 3),
        (40, "minecraft:oak_log", 7),
        (16, "minecraft:diamond_sword", 1),
    ];

    fn leave_items(world: &mut World, entity: Entity) {
        use crate::item::test_support::stack;
        let mut ui = world.get_mut::<PlayerUi>(entity).unwrap();
        for (slot, item, count) in LEFT {
            ui.0.set_item(slot, stack(item, count).into_slot()).unwrap();
        }
    }

    fn in_slots(inventory: &Inventory) -> Vec<(usize, String, u8)> {
        inventory
            .items()
            .filter(|(_, item)| !item.is_empty())
            .map(|(slot, item)| (slot, item.item_id().to_owned(), item.count))
            .collect()
    }

    /// `technical/crafts.json` and `trade_left.json`: what lies on the cursor, in a grid
    /// or in a trade is not carried while the screen is closed, and is taken from its slot
    /// when it is open again. Only leaving the world gives it back.
    #[test]
    fn a_closed_screen_keeps_what_lies_in_it_like_bds() {
        let (mut world, entity, mut rx) = close_world(GameMode::Survival);
        leave_items(&mut world, entity);
        run_close(&mut world, entity);
        let sword = (0, "minecraft:diamond_sword".to_owned(), 1);
        let main = &world.get::<MainInventory>(entity).unwrap().0;
        assert_eq!(in_slots(main), [sword]);
        let mut hidden: Vec<_> = LEFT[..4]
            .iter()
            .map(|&(slot, item, count)| (slot, item.to_owned(), count))
            .collect();
        hidden.sort();
        let ui = &world.get::<PlayerUi>(entity).unwrap().0;
        assert_eq!(in_slots(ui), hidden);
        let McpePacketData::ContainerClosePacket(_) = rx.try_recv().unwrap().data else {
            panic!("close answered first");
        };
        for window in [0, 124] {
            let McpePacketData::InventoryContentPacket(content) = rx.try_recv().unwrap().data
            else {
                panic!("window {window} resent");
            };
            assert_eq!(content.container_id, window);
        }

        // Closed again there is nothing to move or to say.
        run_close(&mut world, entity);
        assert_eq!(in_slots(&world.get::<PlayerUi>(entity).unwrap().0), hidden);
        rx.try_recv().expect("the close is answered");
        assert!(rx.try_recv().is_err());

        close_every_window(&mut world, entity);
        assert!(world.get::<PlayerUi>(entity).unwrap().0.is_empty());
        let main = &world.get::<MainInventory>(entity).unwrap().0;
        let held: u32 = main.items().map(|(_, item)| u32::from(item.count)).sum();
        assert_eq!(held, LEFT.iter().map(|left| u32::from(left.2)).sum::<u32>());
    }

    #[test]
    fn closing_without_room_or_a_thrower_keeps_the_rest_in_the_ui() {
        use crate::item::test_support::stack;
        let (mut world, entity, _rx) = close_world(GameMode::Survival);
        world
            .entity_mut(entity)
            .remove::<crate::entity::components::Rotation>();
        {
            let mut main = world.get_mut::<MainInventory>(entity).unwrap();
            for slot in 0..36 {
                main.0
                    .set_item(slot, stack("minecraft:dirt", 64).into_slot())
                    .unwrap();
            }
        }
        leave_items(&mut world, entity);
        let before = in_slots(&world.get::<PlayerUi>(entity).unwrap().0);
        run_close(&mut world, entity);
        close_every_window(&mut world, entity);
        assert_eq!(in_slots(&world.get::<PlayerUi>(entity).unwrap().0), before);
    }

    #[test]
    fn crafting_table_opens_one_workbench_window_at_the_block() {
        let (mut world, entity, mut rx) = close_world(GameMode::Survival);
        *world.get_mut::<ContainerWindows>(entity).unwrap() = ContainerWindows::default();
        open_workbench(&mut world, entity, (3, 64, -7));
        open_workbench(&mut world, entity, (3, 64, -7));
        let McpePacketData::ContainerOpenPacket(open) = rx.try_recv().unwrap().data else {
            panic!("container open");
        };
        assert_eq!((open.container_id, open.container_type as i8), (2, 1));
        assert_eq!(
            (open.position.x, open.position.y, open.position.z),
            (3, 64, -7)
        );
        assert_eq!(open.target_actor_id.actor_unique_id, -1);
        assert!(rx.try_recv().is_err(), "an open window is not reopened");
        assert_eq!(
            world.get::<ContainerWindows>(entity).unwrap().screen(),
            ScreenKind::Workbench
        );
    }
}

#[cfg(test)]
mod drop_tests {
    use super::InventoryAction;
    use super::*;
    use crate::entity::components::{ItemEntityStack, Rotation, RuntimeId};
    use jolyne::valentine::*;
    use std::sync::Arc;

    fn run_drop_frame(
        fail_later: bool,
        thrower_ready: bool,
    ) -> (World, Entity, tokio::sync::mpsc::Receiver<McpePacket>) {
        let items = Arc::new(crate::item::test_support::VANILLA.clone());
        let mut world = World::new();
        world.insert_resource(super::super::types::ItemRegistryResource(items.clone()));
        test_support::insert_executor(&mut world);
        world.insert_resource(super::super::types::ServerConfigResource(Default::default()));
        world.insert_resource(super::super::types::ServerWorldTemplate(Arc::new(
            jolyne::WorldTemplate::default(),
        )));
        world.insert_resource(InventoryEvents::default());
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let mut windows = ContainerWindows::default();
        windows.open(ScreenKind::Inventory);
        let mut main = MainInventory::default();
        main.0
            .set_item(0, items.stack("minecraft:stone", 8).unwrap())
            .unwrap();
        let id = main.0.item(0).unwrap().net_id;
        let entity = world
            .spawn((
                GameMode::Survival,
                main,
                ArmourInventory::default(),
                OffhandSlot::default(),
                PlayerUi::default(),
                HeldSlot::default(),
                windows,
                RequestIdAssignments::default(),
                PlayerSession::new(1, "drop-test".into(), None, None, tx),
                Position::new(0.5, 65.62, 0.5),
                RuntimeId(1),
            ))
            .id();
        if thrower_ready {
            world.entity_mut(entity).insert(Rotation::default());
        }
        let source = ItemStackRequestCerealSlotInfoData {
            fullcontainername: FullContainerName {
                container_name: EnumsContainerEnumName::Combinedhotbarandinventorycontainer,
                dynamic_id: None,
            },
            slot: 0,
            net_id_variant: id,
        };
        let mut actions = vec![
            ItemStackRequestPacketDataRequestDataActionsItem::DropActionData(
                ItemStackRequestCerealDropActionData {
                    amount: 3,
                    source: source.clone(),
                    ..Default::default()
                },
            ),
        ];
        if fail_later {
            actions.push(
                ItemStackRequestPacketDataRequestDataActionsItem::TakeActionData(
                    ItemStackRequestCerealTakeActionData {
                        amount: 0,
                        source: ItemStackRequestCerealSlotInfoData {
                            net_id_variant: -1,
                            ..source.clone()
                        },
                        destination: ItemStackRequestCerealSlotInfoData {
                            slot: 1,
                            net_id_variant: 0,
                            ..source
                        },
                        ..Default::default()
                    },
                ),
            );
        }
        world.insert_resource(InventoryPacketQueue(vec![(
            entity,
            InventoryAction::ItemStackRequest(ItemStackRequestPacket {
                requests: vec![ItemStackRequestPacketDataRequestData {
                    client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 {
                        id: -1,
                    },
                    actions,
                    ..Default::default()
                }],
            }),
        )]));
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_inventory);
        schedule.run(&mut world);
        (world, entity, rx)
    }

    #[test]
    fn accepted_drop_spawns_existing_item_drop_once_without_double_removal() {
        let (mut world, player, mut rx) = run_drop_frame(false, true);
        assert_eq!(
            world
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .count,
            5
        );
        let drops: Vec<_> = world
            .query::<(&ItemEntityStack, &Position)>()
            .iter(&world)
            .collect();
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].0.0.count, 3);
        assert_eq!(drops[0].1.0, glam::DVec3::new(0.5, 65.12, 0.5));
        let McpePacketData::ItemStackResponsePacket(packet) = rx.try_recv().unwrap().data else {
            panic!("response")
        };
        assert_eq!(packet.responses[0].result, EnumsItemStackNetResult::Success);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn failed_drop_frame_has_no_entities_rng_or_actor_id_side_effects() {
        let (mut world, player, mut rx) = run_drop_frame(true, true);
        assert_eq!(
            world
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .count,
            8
        );
        assert_eq!(world.query::<&ItemEntityStack>().iter(&world).count(), 0);
        assert!(!world.contains_resource::<crate::entity::EntityRandom>());
        assert!(!world.contains_resource::<super::super::types::ItemEntityIdCounter>());
        let McpePacketData::ItemStackResponsePacket(packet) = rx.try_recv().unwrap().data else {
            panic!("response")
        };
        assert_eq!(
            packet.responses[0].result,
            EnumsItemStackNetResult::Invalidadjustedamount
        );
        assert!(packet.responses[0].containers.is_none());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn missing_thrower_rotation_rejects_before_removing_source() {
        let (mut world, player, mut rx) = run_drop_frame(false, false);
        assert_eq!(
            world
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .count,
            8
        );
        assert_eq!(world.query::<&ItemEntityStack>().iter(&world).count(), 0);
        let McpePacketData::ItemStackResponsePacket(packet) = rx.try_recv().unwrap().data else {
            panic!("response")
        };
        assert_eq!(
            packet.responses[0].result,
            EnumsItemStackNetResult::Cannotdropitem
        );
    }

    #[test]
    fn fatal_request_ids_warn_and_stop_queued_inventory_actions_until_transport_closes() {
        for id in [0, 1, 2, -2] {
            let (mut world, player, mut rx) = run_drop_frame(false, true);
            rx.try_recv().unwrap();
            world.insert_resource(InventoryPacketQueue(vec![
                (
                    player,
                    InventoryAction::ItemStackRequest(ItemStackRequestPacket {
                        requests: vec![ItemStackRequestPacketDataRequestData {
                            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 {
                                id,
                            },
                            ..Default::default()
                        }],
                    }),
                ),
                (
                    player,
                    InventoryAction::MobEquipment(MobEquipmentPacket {
                        selected_slot: 7,
                        ..Default::default()
                    }),
                ),
            ]));
            let mut schedule = Schedule::default();
            schedule.add_systems(apply_inventory);
            schedule.run(&mut world);
            assert!(matches!(
                rx.try_recv().unwrap().data,
                McpePacketData::PacketViolationWarningPacket(_)
            ));
            assert!(rx.try_recv().is_err());
            assert!(world.get::<FatalInventoryRequest>(player).is_some());
            assert_eq!(world.get::<HeldSlot>(player).unwrap().0, 0);
            assert_eq!(
                world
                    .get::<MainInventory>(player)
                    .unwrap()
                    .0
                    .item(0)
                    .unwrap()
                    .count,
                5
            );
            assert_eq!(world.query::<&ItemEntityStack>().iter(&world).count(), 1);
        }
    }

    #[test]
    fn terminating_warning_matches_retained_bds_positive_id_capture() {
        // Two original wire rows from the native v4 session; +1 was measured.
        // The negative-odd parser contract is covered separately, not claimed
        // as a measured negative-even control by this fixture.
        let packets: Vec<_> = include_str!("testdata/bds-invalid-request-id.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .map(|entry| capture::decode(entry["hex"].as_str().unwrap()))
            .collect();
        let McpePacketData::ItemStackRequestPacket(request) = &packets[0] else {
            panic!("captured request")
        };
        assert_eq!(request.requests[0].client_request_id.id, 1);
        let McpePacketData::PacketViolationWarningPacket(captured) = &packets[1] else {
            panic!("captured terminating warning")
        };
        let ours = invalid_request_warning();
        assert!(!crate::network::violation::has_reader_failure(
            &ours.violation_context
        ));
        let captured = jolyne::valentine::PacketViolationWarningPacket {
            violation_context: crate::network::violation::redact_violation_message(
                &captured.violation_context,
            )
            .into(),
            ..captured.clone()
        };
        assert_eq!(ours, captured);
    }
}

#[cfg(test)]
mod real_player_drop_test {
    use super::InventoryAction;
    use super::*;
    use crate::entity::components::{ItemEntityStack, ItemOwner, RuntimeEntityId, RuntimeId};
    use jolyne::valentine::*;

    #[test]
    fn real_game_server_player_drop_preserves_owner_and_consumes_once() {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let _guard = runtime.enter();
                let mut world_config = crate::world::WorldConfig::void_spawn_platform(1);
                world_config.generation_threads = 1;
                let mut server = crate::GameServer::with_config(crate::ServerConfig {
                    default_gamemode: GameMode::Survival,
                    world: world_config,
                    ..Default::default()
                });
                let (tx, mut rx) = tokio::sync::mpsc::channel(64);
                let player = server
                    .spawn_player(crate::PlayerSpawnData {
                        session_id: 11,
                        display_name: "real-drop".into(),
                        xuid: None,
                        uuid: Some(uuid::Uuid::from_u128(11).to_string()),
                        runtime_id: 41,
                        position: glam::DVec3::new(0.5, 17.0, 0.5),
                        saved_data: None,
                        outbound_tx: tx,
                        chunk_radius: 0,
                    })
                    .unwrap();
                while rx.try_recv().is_ok() {}
                assert_eq!(
                    server.ecs.world().get::<RuntimeEntityId>(player).unwrap().0,
                    41
                );
                assert!(server.ecs.world().get::<RuntimeId>(player).is_none());
                let stack = {
                    let world = server.ecs.world();
                    world
                        .resource::<super::super::types::ItemRegistryResource>()
                        .0
                        .stack_with_block(
                            "minecraft:stone",
                            8,
                            &world
                                .resource::<super::super::types::BlockRegistryResource>()
                                .0,
                        )
                        .unwrap()
                };
                let world = server.ecs.world_mut();
                world
                    .get_mut::<MainInventory>(player)
                    .unwrap()
                    .0
                    .set_item(0, stack)
                    .unwrap();
                let source_id = world
                    .get::<MainInventory>(player)
                    .unwrap()
                    .0
                    .item(0)
                    .unwrap()
                    .net_id;
                world.resource_mut::<InventoryPacketQueue>().0.push((
                    player,
                    InventoryAction::ItemStackRequest(ItemStackRequestPacket {
                        requests: vec![ItemStackRequestPacketDataRequestData {
                            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 {
                                id: -1,
                            },
                            actions: vec![
                                ItemStackRequestPacketDataRequestDataActionsItem::DropActionData(
                                    ItemStackRequestCerealDropActionData {
                                        amount: 3,
                                        source: ItemStackRequestCerealSlotInfoData {
                                            fullcontainername: FullContainerName {
                                                container_name:
                                                    EnumsContainerEnumName::Hotbarcontainer,
                                                dynamic_id: None,
                                            },
                                            slot: 0,
                                            net_id_variant: source_id,
                                        },
                                        ..Default::default()
                                    },
                                ),
                            ],
                            ..Default::default()
                        }],
                    }),
                ));
                server.tick();
                let world = server.ecs.world_mut();
                let drops: Vec<_> = world
                    .query::<(&ItemEntityStack, &ItemOwner)>()
                    .iter(world)
                    .map(|(stack, owner)| (stack.0.count, owner.0))
                    .collect();
                assert_eq!(drops, [(3, 41)]);
                assert_eq!(
                    world
                        .get::<MainInventory>(player)
                        .unwrap()
                        .0
                        .item(0)
                        .unwrap()
                        .count,
                    5
                );
                let responses: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
                    .filter_map(|packet| {
                        if let McpePacketData::ItemStackResponsePacket(packet) = packet.data {
                            Some(packet)
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(responses.len(), 1);
                assert_eq!(
                    responses[0].responses[0].result,
                    EnumsItemStackNetResult::Success
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Records the level and target of every event the thread logs.
    struct EventLevels(std::sync::Arc<std::sync::Mutex<Vec<(tracing::Level, String)>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for EventLevels {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            let meta = event.metadata();
            self.0
                .lock()
                .unwrap()
                .push((*meta.level(), meta.target().to_owned()));
        }
    }

    /// A client decides how many `InventoryTransaction`s it sends, so handling them
    /// must not log at info or above.
    #[test]
    fn inventory_transactions_are_not_logged_at_info() {
        use tracing_subscriber::layer::SubscriberExt;
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let _guard = runtime.enter();
                let mut server = crate::GameServer::with_config(crate::ServerConfig {
                    default_gamemode: GameMode::Survival,
                    world: crate::world::WorldConfig::void_spawn_platform(1),
                    ..Default::default()
                });
                let (tx, mut rx) = tokio::sync::mpsc::channel(256);
                let player = server
                    .spawn_player(crate::PlayerSpawnData {
                        session_id: 12,
                        display_name: "chatty".into(),
                        xuid: None,
                        uuid: Some(uuid::Uuid::from_u128(12).to_string()),
                        runtime_id: 42,
                        position: glam::DVec3::new(0.5, 17.0, 0.5),
                        saved_data: None,
                        outbound_tx: tx,
                        chunk_radius: 0,
                    })
                    .unwrap();
                while rx.try_recv().is_ok() {}

                let events = std::sync::Arc::default();
                let subscriber = tracing_subscriber::registry()
                    .with(EventLevels(std::sync::Arc::clone(&events)))
                    .with(tracing_subscriber::filter::LevelFilter::INFO);
                tracing::subscriber::with_default(subscriber, || {
                    let mut queue = server
                        .ecs
                        .world_mut()
                        .resource_mut::<InventoryPacketQueue>();
                    for _ in 0..32 {
                        queue.0.push((
                            player,
                            InventoryAction::Transaction(InventoryTransactionPacket::default()),
                        ));
                    }
                    let world = server.ecs.world_mut();
                    let mut state = InventorySystemState::new(world);
                    apply_inventory(world, &mut state);
                });
                let (inventory_target, _) = module_path!().rsplit_once("::").unwrap();
                let logged: Vec<_> = events
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, target)| target.starts_with(inventory_target))
                    .cloned()
                    .collect();
                assert_eq!(logged, []);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

#[cfg(test)]
mod grid_transaction_tests {
    use super::*;
    use crate::entity::components::{ItemEntityStack, Rotation, RuntimeId};
    use crate::item::test_support::{VANILLA, stack};
    use jolyne::valentine::*;
    use std::sync::Arc;

    fn slot(name: EnumsContainerEnumName, slot: u8, id: i32) -> ItemStackRequestCerealSlotInfoData {
        ItemStackRequestCerealSlotInfoData {
            fullcontainername: FullContainerName {
                container_name: name,
                dynamic_id: None,
            },
            slot,
            net_id_variant: id,
        }
    }

    fn take(
        amount: u8,
        source: ItemStackRequestCerealSlotInfoData,
        destination: ItemStackRequestCerealSlotInfoData,
    ) -> ItemStackRequestPacketDataRequestDataActionsItem {
        ItemStackRequestPacketDataRequestDataActionsItem::TakeActionData(
            ItemStackRequestCerealTakeActionData {
                amount,
                source,
                destination,
                ..Default::default()
            },
        )
    }

    /// A player with the craft (oak log to planks) queued.
    fn queued(late_failure: bool) -> (World, Entity, tokio::sync::mpsc::Receiver<McpePacket>) {
        use EnumsContainerEnumName as Name;
        use ItemStackRequestPacketDataRequestDataActionsItem as Action;
        let mut world = World::new();
        world.insert_resource(super::super::types::ItemRegistryResource(Arc::new(
            VANILLA.clone(),
        )));
        test_support::insert_executor(&mut world);
        world.insert_resource(super::super::types::ServerConfigResource(Default::default()));
        world.insert_resource(super::super::types::ServerWorldTemplate(Arc::new(
            jolyne::WorldTemplate::default(),
        )));
        world.insert_resource(InventoryEvents::default());
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let mut windows = ContainerWindows::default();
        windows.open(ScreenKind::Inventory);
        let mut main = MainInventory::default();
        main.0.set_item(0, stack("minecraft:stone", 5)).unwrap();
        let drop_id = main.0.item(0).unwrap().net_id;
        let mut ui = PlayerUi::default();
        ui.0.set_item(28, stack("minecraft:oak_log", 2)).unwrap();
        let input_id = ui.0.item(28).unwrap().net_id;
        let player = world
            .spawn((
                GameMode::Survival,
                main,
                ArmourInventory::default(),
                OffhandSlot::default(),
                ui,
                HeldSlot::default(),
                windows,
                RequestIdAssignments::default(),
                PlayerSession::new(1, "grid-test".into(), None, None, tx),
                Position::new(0.5, 65.62, 0.5),
                RuntimeId(1),
                Rotation::default(),
            ))
            .id();
        let mut actions = Vec::new();
        if late_failure {
            actions.push(Action::DropActionData(
                ItemStackRequestCerealDropActionData {
                    amount: 2,
                    source: slot(Name::Combinedhotbarandinventorycontainer, 0, drop_id),
                    ..Default::default()
                },
            ));
        }
        actions.extend([
            Action::CraftRecipeActionData(ItemStackRequestCerealCraftRecipeActionData {
                recipe_net_id: TypedServerNetIdstructRecipeNetIdTag {
                    raw_id: test_support::recipe_id("minecraft:oak_planks"),
                },
                numberofrequestedcrafts: 1,
                ..Default::default()
            }),
            Action::ConsumeActionData(ItemStackRequestCerealConsumeActionData {
                amount: 1,
                source: slot(Name::Craftinginputcontainer, 28, input_id),
                ..Default::default()
            }),
            take(
                4,
                slot(Name::Createdoutputcontainer, 50, -1),
                slot(Name::Combinedhotbarandinventorycontainer, 1, 0),
            ),
        ]);
        if late_failure {
            actions.push(take(
                0,
                slot(Name::Combinedhotbarandinventorycontainer, 1, -1),
                slot(Name::Combinedhotbarandinventorycontainer, 2, 0),
            ));
        }
        let mut requests = vec![ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id: -1 },
            actions,
            ..Default::default()
        }];
        if !late_failure {
            requests.push(ItemStackRequestPacketDataRequestData {
                client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id: -3 },
                actions: vec![take(
                    4,
                    slot(Name::Combinedhotbarandinventorycontainer, 1, -1),
                    slot(Name::Combinedhotbarandinventorycontainer, 2, 0),
                )],
                ..Default::default()
            });
        }
        world.insert_resource(InventoryPacketQueue(vec![(
            player,
            super::InventoryAction::ItemStackRequest(ItemStackRequestPacket { requests }),
        )]));
        (world, player, rx)
    }

    fn apply(world: &mut World) {
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_inventory);
        schedule.run(world);
    }

    fn run(late_failure: bool) -> (World, Entity, tokio::sync::mpsc::Receiver<McpePacket>) {
        let (mut world, player, rx) = queued(late_failure);
        apply(&mut world);
        (world, player, rx)
    }

    /// BDS 1.26.51 crafts a recipe the player has not unlocked under every pair
    /// of the two recipe rules, in every mode
    /// (`crafting/testdata/bds-1.26.51-recipe-unlocks.json`, 78 crafts).
    #[test]
    fn a_locked_recipe_is_crafted_whatever_the_rules_say_like_bds() {
        use crate::world::rules::{GameRule, GameRules};

        for (limited, unlock) in [(true, true), (true, false), (false, true), (false, false)] {
            let (mut world, player, mut rx) = queued(false);
            let mut rules = GameRules::default();
            rules.set(GameRule::DoLimitedCrafting, limited);
            rules.set(GameRule::RecipesUnlock, unlock);
            world.insert_resource(rules);
            apply(&mut world);
            let McpePacketData::ItemStackResponsePacket(packet) = rx.try_recv().unwrap().data
            else {
                panic!("one grouped response")
            };
            assert_eq!(packet.responses[0].result, EnumsItemStackNetResult::Success);
            let ui = &world.get::<PlayerUi>(player).unwrap().0;
            assert_eq!(ui.item(28).unwrap().count, 1);
            // The second request of the packet moved the planks to slot 2.
            let main = &world.get::<MainInventory>(player).unwrap().0;
            assert_eq!(main.item(2).unwrap().count, 4);
        }
    }

    #[test]
    fn grid_craft_and_same_packet_followup_share_one_ordered_response() {
        let (world, player, mut rx) = run(false);
        let main = &world.get::<MainInventory>(player).unwrap().0;
        assert!(main.item(1).unwrap().is_empty());
        assert_eq!(
            (main.item(2).unwrap().item_id(), main.item(2).unwrap().count),
            ("minecraft:oak_planks", 4)
        );
        assert_eq!(
            world
                .get::<PlayerUi>(player)
                .unwrap()
                .0
                .item(28)
                .unwrap()
                .count,
            1
        );
        let McpePacketData::ItemStackResponsePacket(packet) = rx.try_recv().unwrap().data else {
            panic!("one grouped response")
        };
        assert_eq!(packet.responses.len(), 2);
        assert_eq!(
            packet
                .responses
                .iter()
                .map(|response| response.client_request_id.id)
                .collect::<Vec<_>>(),
            [-1, -3]
        );
        assert!(
            packet
                .responses
                .iter()
                .all(|response| response.result == EnumsItemStackNetResult::Success)
        );
        let first_id = packet.responses[0].containers.as_ref().unwrap()[1].slots[0]
            .item_stack_net_id
            .as_ref()
            .unwrap()
            .id;
        let second_id = packet.responses[1].containers.as_ref().unwrap()[0].slots[1]
            .item_stack_net_id
            .as_ref()
            .unwrap()
            .id;
        assert_eq!(first_id, second_id);
        assert_eq!(second_id, main.item(2).unwrap().net_id);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn failed_grid_frame_rolls_back_input_output_and_all_world_drop_side_effects() {
        let (mut world, player, mut rx) = run(true);
        let main = &world.get::<MainInventory>(player).unwrap().0;
        assert_eq!(main.item(0).unwrap().count, 5);
        assert!(main.item(1).unwrap().is_empty());
        assert!(main.item(2).unwrap().is_empty());
        assert_eq!(
            world
                .get::<PlayerUi>(player)
                .unwrap()
                .0
                .item(28)
                .unwrap()
                .count,
            2
        );
        assert_eq!(world.query::<&ItemEntityStack>().iter(&world).count(), 0);
        assert!(!world.contains_resource::<crate::entity::EntityRandom>());
        assert!(!world.contains_resource::<super::super::types::ItemEntityIdCounter>());
        let McpePacketData::ItemStackResponsePacket(packet) = rx.try_recv().unwrap().data else {
            panic!("one rejected response")
        };
        assert_eq!(packet.responses.len(), 1);
        assert_eq!(
            packet.responses[0].result,
            EnumsItemStackNetResult::Invalidadjustedamount
        );
        assert!(packet.responses[0].containers.is_none());
        assert!(rx.try_recv().is_err());
    }
}
