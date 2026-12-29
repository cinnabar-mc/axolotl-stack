//! `BlockPickRequest` (I15), matching BDS 1.26.51 pick-block behaviour.
//!
//! - The packet's hotbar-slot field is ignored. Dead players, air and
//!   blocks farther than 14 blocks (creative) or 8.7 (otherwise) from the
//!   eye position to the block's integer corner are ignored silently.
//! - The picked item is the one of the measured table
//!   (`unastar_data::block_picks`: a wall sign its sign, a double slab its
//!   slab, a crop its seeds, a hidden block placed by a script itself), for
//!   the other blocks their own item, if the creative inventory has it.
//! - A pick with data of a block with a block actor adds the actor's data to
//!   the item, without its place, and the lore `(+DATA)`. Ours: only up to
//!   [`MAX_SHOWN_BYTES`](crate::item::user_data::MAX_SHOWN_BYTES), and never
//!   that of a command or structure block, so that no command gets into a
//!   player's hands this way (decision 0111).
//! - Found in the hotbar: select it. Found in the main inventory: swap it
//!   into the first empty hotbar slot, else into the held slot. Not found:
//!   survival does nothing; creative places the item in the first empty
//!   hotbar slot, else moves the held item to the first empty main slot (or
//!   overwrites it when the inventory is full) and places it there. A held
//!   item with `minecraft:item_lock` 1 is never displaced.
//! - On success the player gets `GuiDataPickItem` (the HUD name popup,
//!   [`item_name`]), the whole inventory and `PlayerHotbar` selecting the
//!   slot (`crates/bds-extractor/captures/1.26.51/protocol/pick`).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::{
    BlockPickRequestPacket, GuiDataPickItemPacket, McpePacket, PlayerHotbarPacket,
};
use zuri_nbt::NBTTag;

use super::super::operator_blocks::OperatorBlock;
use super::super::packet_queues::InventoryEvents;
use super::{INVENTORY_WINDOW, PlayerInventoryItem, send_inventory};
use crate::ecs::events::ServerEvent;
use crate::entity::components::{GameMode, Health, Position};
use crate::item::ItemStack;
use crate::world::chunk::blocks;

const HOTBAR: usize = 9;
pub(super) const CREATIVE_PICK_DISTANCE: f64 = 14.0;
const PICK_DISTANCE: f64 = 8.7;

/// Whether the block a player picks is near enough; `None` for one that is not
/// alive.
pub(super) fn in_reach(world: &World, entity: Entity, pk: &BlockPickRequestPacket) -> Option<bool> {
    if !world
        .get::<Health>(entity)
        .is_some_and(|health| health.current > 0.0)
    {
        return None;
    }
    let creative = world.get::<GameMode>(entity) == Some(&GameMode::Creative);
    let eye = world.get::<Position>(entity)?.0;
    let corner = glam::DVec3::new(
        f64::from(pk.position.x),
        f64::from(pk.position.y),
        f64::from(pk.position.z),
    );
    let reach = if creative {
        CREATIVE_PICK_DISTANCE
    } else {
        PICK_DISTANCE
    };
    Some(eye.is_finite() && eye.distance(corner) <= reach)
}

/// The item a valid pick request selects, or `None` when BDS ignores it.
pub(super) fn picked_item(
    world: &World,
    entity: Entity,
    pk: &BlockPickRequestPacket,
) -> Option<ItemStack> {
    if !in_reach(world, entity, pk)? {
        return None;
    }
    let at = (pk.position.x, pk.position.y, pk.position.z);
    let runtime_id = super::super::blocks::block_at(world, at)?;
    if runtime_id == *blocks::AIR {
        return None;
    }
    let block = world
        .get_resource::<super::super::types::BlockRegistryResource>()?
        .0
        .get_by_runtime_id(runtime_id)?;
    let table = unastar_data::block_picks::vanilla();
    if table.no_item.contains(&block.string_id) {
        return None;
    }
    let measured = table.blocks.get(&block.string_id);
    let item = measured.map_or(&block.string_id, |pick| &pick.item);
    let stack = match creative_item(world, item) {
        Some(stack) => stack,
        None if measured.is_some() => super::super::world_stack(world, item, 1)?,
        None => return None,
    };
    let stack = match super::super::utility::bed::colour(world, at.into()) {
        Some(colour) => stack.with_damage(colour),
        None => stack,
    };
    let secret = OperatorBlock::of(block.block_id()).is_some();
    if !pk.with_data || secret {
        return Some(stack);
    }
    let shows = measured.map(|pick| pick.with_data.is_some());
    Some(match block_data(world, at.into(), shows) {
        Some(tags) => super::actor_pick::with_data(stack, tags),
        None => stack,
    })
}

/// One of `item` as the creative inventory first lists it, without the user data
/// that entry has (a banner its pattern).
fn creative_item(world: &World, item: &str) -> Option<ItemStack> {
    let items = &world
        .get_resource::<super::super::types::ItemRegistryResource>()?
        .0;
    let network_id = items.get_by_name(item)?.network_id();
    let template = world.get_resource::<super::super::types::ServerWorldTemplate>()?;
    let creative_net_id = template
        .0
        .creative_content
        .entries
        .iter()
        .find(|entry| entry.item_instance.id == network_id)?
        .creative_net_id
        .id;
    super::creative_stack(
        items,
        template,
        creative_net_id,
        super::super::types::block_network_ids(world),
    )
    .map(|stack| stack.with_raw_nbt(None))
}

/// What of a block actor says where it is or whom it belongs with.
const PLACE_KEYS: [&str; 8] = [
    "id",
    "x",
    "y",
    "z",
    "isMovable",
    "pairlead",
    "pairx",
    "pairz",
];

/// The data of the block actor at `at` that an item carries. `shows` is whether
/// BDS gives data for this block, when that was measured.
fn block_data(world: &World, at: IVec3, shows: Option<bool>) -> Option<HashMap<String, NBTTag>> {
    if shows == Some(false) {
        return None;
    }
    let actor = super::super::containers::saved_actor(world, at)
        .or_else(|| super::super::block_actors::read(world, at));
    let mut tags = match actor {
        Some(actor) => actor.0,
        None if shows == Some(true) => HashMap::new(),
        None => return None,
    };
    tags.retain(|key, _| !PLACE_KEYS.contains(&key.as_str()));
    tags.entry("BlockEntityVersion".to_owned())
        .or_insert_with(|| super::super::block_actors::int(0));
    Some(tags)
}

/// The `GuiDataPickItem` name of a picked block's `item`: the measured one of what BDS
/// was asked for (`unastar_data::pick_names`). Of the others a block item has
/// the measured translation key of its block (`tile.log.oak.name`; seven
/// blocks of the `pick` and `pick-data` runs, stone among them). An item of
/// its own has its native name key (`item.flower_pot.name`, `item.sign.name`,
/// and the minecarts and the end crystal of the actor picks) when the vanilla
/// language file knows it, and a bed or banner that of its colour (`item.bed.red.name`).
/// `None` when there is none: no name is sent then.
pub(super) fn item_name(item: &ItemStack) -> Option<String> {
    let entry = item.item()?;
    if let Some(coloured) = super::super::utility::bed::name(item) {
        return Some(coloured);
    }
    if let Some(name) = unastar_data::pick_names::vanilla().get(entry.identifier()) {
        return Some(name.clone());
    }
    if let Some(Some(block)) = unastar_data::item_blocks::item_blocks().get(entry.identifier()) {
        return unastar_data::block_names::name_key(&block.block).map(str::to_owned);
    }
    let key = format!("{}.name", entry.data().description_id);
    unastar_data::lang::en_us().get(&key).map(|_| key)
}

/// Same item, aux value and user data: the slot a pick reuses instead of
/// adding a new stack.
fn same_item(slot: &ItemStack, item: &ItemStack) -> bool {
    !slot.is_empty()
        && slot.item_id() == item.item_id()
        && slot.damage == item.damage
        && slot.nbt() == item.nbt()
}

fn item_locked(stack: &ItemStack) -> bool {
    crate::item::enchant::item_tag(stack).is_some_and(
        |tag| matches!(tag.0.get("minecraft:item_lock"), Some(NBTTag::Byte(value)) if value.0 == 1),
    )
}

/// Put a picked `item` in the player's hand under the module rules (select,
/// swap or, in Creative, create); nothing is sent when it fails. With a
/// `name`, `GuiDataPickItem` announces it first (BDS order: the name, the
/// inventory, the hotbar).
pub(super) fn select_item(
    entity: Entity,
    item: ItemStack,
    name: Option<&str>,
    player: &mut PlayerInventoryItem<'_, '_>,
    events: &mut ResMut<InventoryEvents>,
    block_ids: crate::registry::block::BlockNetworkIds,
) {
    let main = &mut player.main.0;
    let held = usize::from(player.held_slot.0);
    let found = (0..main.size()).find(|&slot| same_item(main.item(slot).unwrap(), &item));
    let empty = main.first_empty();
    let empty_hotbar = empty.filter(|&slot| slot < HOTBAR);
    let held_locked = || item_locked(main.item(held).unwrap());
    let target = match found {
        Some(slot) if slot < HOTBAR => slot,
        Some(slot) => {
            let target = match empty_hotbar {
                Some(target) => target,
                None if held_locked() => return,
                None => held,
            };
            main.swap(slot, target).expect("inventory slots");
            target
        }
        None if *player.mode != GameMode::Creative => return,
        None => {
            let target = match empty_hotbar {
                Some(target) => target,
                None if held_locked() => return,
                None => {
                    if let Some(empty) = empty {
                        main.swap(held, empty).expect("inventory slots");
                    }
                    held
                }
            };
            main.set_item(target, item.into_slot())
                .expect("hotbar slot");
            target
        }
    };
    let old_slot = player.held_slot.0;
    let new_slot = target as u8;
    if old_slot != new_slot {
        player.held_slot.set(new_slot);
        events.0.push(ServerEvent::PlayerHeldSlotChange {
            entity,
            old_slot,
            new_slot,
        });
    }
    if let Some(name) = name {
        let _ = player.session.send(McpePacket::from(GuiDataPickItemPacket {
            item_name: name.into(),
            item_effect_name: "".into(),
            slot: i32::from(new_slot),
        }));
    }
    send_inventory(main, player.session, block_ids);
    let _ = player.session.send(McpePacket::from(select(new_slot)));
}

/// Tells a client which hotbar slot is selected.
pub(super) fn select(slot: u8) -> PlayerHotbarPacket {
    PlayerHotbarPacket {
        selected_slot: u32::from(slot),
        container_id: INVENTORY_WINDOW,
        shouldselectslot: true,
    }
}

#[cfg(test)]
mod tests {
    use bevy_ecs::system::SystemState;

    use super::*;
    use crate::entity::components::{
        ArmourInventory, ContainerWindows, HeldSlot, MainInventory, OffhandSlot, PlayerSession,
        PlayerUi,
    };
    use crate::item::test_support::stack;
    use crate::item::user_data::stored_user_data;
    use crate::world::ecs::{ChunkData, ChunkManager};
    use jolyne::valentine::McpePacketData;

    use super::super::actor_pick::tests::Pick;
    use super::super::{PlayerInventory, RequestIdAssignments};

    struct Picker {
        world: World,
        entity: Entity,
        rx: crate::network::outbound::Receiver,
    }

    impl Picker {
        fn new(mode: GameMode, held: u8, slots: &[(usize, ItemStack)]) -> Self {
            let mut world = World::new();
            world.insert_resource(InventoryEvents::default());
            let (tx, rx) = crate::network::outbound::channel(8);
            let mut main = MainInventory::default();
            for (slot, item) in slots {
                main.0.set_item(*slot, item.clone().into_slot()).unwrap();
            }
            let entity = world
                .spawn((
                    mode,
                    main,
                    ArmourInventory::default(),
                    OffhandSlot::default(),
                    PlayerUi::default(),
                    HeldSlot(held),
                    ContainerWindows::default(),
                    RequestIdAssignments::default(),
                    PlayerSession::new(1, "test".into(), None, None, tx),
                    Position::new(0.5, 65.62, 0.5),
                ))
                .id();
            Self { world, entity, rx }
        }

        fn pick(&mut self, item: ItemStack) {
            let mut state: SystemState<(Query<PlayerInventory>, ResMut<InventoryEvents>)> =
                SystemState::new(&mut self.world);
            let (mut players, mut events) = state.get_mut(&mut self.world);
            let mut player = players.get_mut(self.entity).unwrap();
            select_item(
                self.entity,
                item,
                None,
                &mut player,
                &mut events,
                crate::registry::block::BlockNetworkIds::Hashed,
            );
        }

        fn slot(&self, slot: usize) -> &ItemStack {
            self.world
                .get::<MainInventory>(self.entity)
                .unwrap()
                .0
                .item(slot)
                .unwrap()
        }

        fn held(&self) -> u8 {
            self.world.get::<HeldSlot>(self.entity).unwrap().0
        }

        /// The packets sent for the last pick: inventory content then the
        /// hotbar selection, or nothing.
        fn sent(&mut self) -> Option<u32> {
            let first = self.rx.try_recv().ok()?;
            let McpePacketData::InventoryContentPacket(content) = first.data else {
                panic!("whole inventory first");
            };
            assert_eq!((content.container_id, content.slots.len()), (0, 36));
            let McpePacketData::PlayerHotbarPacket(hotbar) = self.rx.try_recv().unwrap().data
            else {
                panic!("hotbar selection");
            };
            assert_eq!(hotbar.container_id, 0);
            assert!(hotbar.shouldselectslot);
            assert!(self.rx.try_recv().is_err());
            Some(hotbar.selected_slot)
        }
    }

    fn fill_hotbar() -> Vec<(usize, ItemStack)> {
        (0..HOTBAR)
            .map(|slot| (slot, stack("minecraft:dirt", 1)))
            .collect()
    }

    #[test]
    fn survival_selects_hotbar_matches_and_swaps_main_matches_into_the_hotbar() {
        let mut picker = Picker::new(
            GameMode::Survival,
            0,
            &[
                (0, stack("minecraft:dirt", 1)),
                (4, stack("minecraft:stone", 3)),
            ],
        );
        picker.pick(stack("minecraft:stone", 1));
        assert_eq!((picker.held(), picker.sent()), (4, Some(4)));

        // First empty hotbar slot (1) takes the main-inventory stack.
        let mut picker = Picker::new(
            GameMode::Survival,
            0,
            &[
                (0, stack("minecraft:dirt", 1)),
                (20, stack("minecraft:stone", 3)),
            ],
        );
        let id = picker.slot(20).net_id;
        picker.pick(stack("minecraft:stone", 1));
        assert_eq!((picker.held(), picker.sent()), (1, Some(1)));
        assert_eq!((picker.slot(1).count, picker.slot(1).net_id), (3, id));
        assert!(picker.slot(20).is_empty());

        // Full hotbar: swap with the held slot.
        let mut slots = fill_hotbar();
        slots.push((20, stack("minecraft:stone", 3)));
        let mut picker = Picker::new(GameMode::Survival, 6, &slots);
        picker.pick(stack("minecraft:stone", 1));
        assert_eq!((picker.held(), picker.sent()), (6, Some(6)));
        assert_eq!(picker.slot(6).item_id(), "minecraft:stone");
        assert_eq!(picker.slot(20).item_id(), "minecraft:dirt");
    }

    #[test]
    fn survival_without_the_item_and_different_aux_or_data_change_nothing() {
        let mut picker = Picker::new(
            GameMode::Survival,
            2,
            &[(5, stack("minecraft:stone", 1).with_damage(1))],
        );
        picker.pick(stack("minecraft:stone", 1));
        let named = stack("minecraft:stone", 1).with_nbt(
            stored_user_data(
                "minecraft:stone",
                &[0xff, 0xff, 1, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            )
            .unwrap(),
        );
        picker.pick(named);
        assert_eq!((picker.held(), picker.sent()), (2, None));
        assert_eq!(picker.slot(5).damage, 1);
    }

    #[test]
    fn creative_places_new_items_in_an_empty_hotbar_slot_or_moves_the_held_item_aside() {
        let mut picker = Picker::new(GameMode::Creative, 0, &[(0, stack("minecraft:dirt", 1))]);
        picker.pick(stack("minecraft:stone", 1));
        assert_eq!((picker.held(), picker.sent()), (1, Some(1)));
        assert_eq!(
            (picker.slot(1).item_id(), picker.slot(1).count),
            ("minecraft:stone", 1)
        );
        assert!(picker.slot(1).net_id > 0);

        let mut picker = Picker::new(GameMode::Creative, 3, &fill_hotbar());
        let held_id = picker.slot(3).net_id;
        picker.pick(stack("minecraft:stone", 1));
        assert_eq!((picker.held(), picker.sent()), (3, Some(3)));
        assert_eq!(picker.slot(3).item_id(), "minecraft:stone");
        assert_eq!(
            (picker.slot(9).item_id(), picker.slot(9).net_id),
            ("minecraft:dirt", held_id)
        );

        // A full inventory overwrites the held item.
        let full: Vec<_> = (0..36)
            .map(|slot| (slot, stack("minecraft:dirt", 1)))
            .collect();
        let mut picker = Picker::new(GameMode::Creative, 3, &full);
        picker.pick(stack("minecraft:stone", 1));
        assert_eq!(picker.sent(), Some(3));
        assert_eq!(picker.slot(3).item_id(), "minecraft:stone");
    }

    #[test]
    fn a_locked_held_item_is_never_displaced() {
        let locked = crate::item::enchant::with_item_tag(
            &stack("minecraft:dirt", 1),
            zuri_nbt::tag::Compound(
                [(
                    "minecraft:item_lock".to_owned(),
                    NBTTag::Byte(zuri_nbt::tag::Byte(1)),
                )]
                .into_iter()
                .collect(),
            ),
        );
        let mut slots: Vec<_> = (0..HOTBAR).map(|slot| (slot, locked.clone())).collect();
        slots.push((20, stack("minecraft:stone", 3)));
        for mode in [GameMode::Survival, GameMode::Creative] {
            let mut picker = Picker::new(mode, 4, &slots);
            picker.pick(stack("minecraft:stone", 1));
            assert_eq!(picker.sent(), None);
            assert_eq!(picker.slot(4).item_id(), "minecraft:dirt");
            assert_eq!(picker.slot(20).item_id(), "minecraft:stone");
        }
        // A free hotbar slot does not displace the held item, so it is allowed.
        let mut picker = Picker::new(GameMode::Creative, 0, &[(0, locked)]);
        picker.pick(stack("minecraft:stone", 1));
        assert_eq!(picker.sent(), Some(1));
    }

    const RUN: &str = "pick/pick";

    /// The name, inventory and hotbar packets a pick sent, checked against
    /// the BDS `GuiDataPickItem` and `PlayerHotbar` recorded as `gui` and
    /// `hotbar`; the item in the selected slot.
    fn named_like_bds(sent: &[McpePacketData], gui: u32, hotbar: u32) -> i16 {
        use crate::server::game::client_packets::tests::{encode, payload};
        let [
            McpePacketData::GuiDataPickItemPacket(name),
            McpePacketData::InventoryContentPacket(inventory),
            McpePacketData::PlayerHotbarPacket(selected),
        ] = sent
        else {
            panic!("{gui}: {sent:?}");
        };
        let file = format!("{RUN}/{gui:05}-GuiDataPickItemPacket.bin");
        assert_eq!(encode(name), payload(&file), "{file}");
        let file = format!("{RUN}/{hotbar:05}-PlayerHotbarPacket.bin");
        assert_eq!(encode(selected), payload(&file), "{file}");
        inventory.slots[selected.selected_slot as usize].id
    }

    /// Creative block picks on an empty inventory (`pick` run): each block's
    /// item in slot 0 under the name BDS shows, byte for byte. The sign and
    /// the flower pot give the item IDs of the `pick-data` run.
    #[test]
    fn creative_block_picks_are_named_like_bds() {
        use crate::server::game::client_packets::tests::decode;
        use jolyne::valentine::InventoryContentPacket;
        let mut pick = Pick::new(GameMode::Creative);
        for (block, gui, hotbar, inventory) in [
            ("minecraft:chest", 11109, 11111, None),
            ("minecraft:oak_log", 11218, 11220, None),
            ("minecraft:red_wool", 11329, 11331, None),
            ("minecraft:furnace", 11440, 11442, None),
            ("minecraft:oak_stairs", 11550, 11552, None),
            ("minecraft:bed", 11662, 11664, None),
            ("minecraft:flower_pot", 11771, 11773, Some(2873)),
            ("minecraft:standing_sign", 11883, 11885, Some(2761)),
            ("minecraft:stone", 12128, 12130, None),
        ] {
            pick.set_inventory(&[]);
            let at = pick.place(block);
            let sent = pick.block(at, false);
            let item = named_like_bds(&sent, gui, hotbar);
            if let Some(seq) = inventory {
                let bds: InventoryContentPacket = decode(&format!(
                    "pick-data/pick-data/{seq:05}-InventoryContentPacket.bin"
                ));
                assert_eq!(item, bds.slots[0].id, "{block}");
            }
        }
    }

    /// Every block BDS was asked for (`block_picks.json`: the hidden ones and a
    /// few others), picked with an empty inventory: the item that comes, and with
    /// data the lore `(+DATA)` for those and only those that have it on BDS.
    #[test]
    fn creative_block_picks_give_what_bds_gives() {
        let table = unastar_data::block_picks::vanilla();
        let mut pick = Pick::new(GameMode::Creative);
        let mut wrong = Vec::new();
        let none = table.no_item.iter().map(|block| (block, None));
        for (block, want) in table
            .blocks
            .iter()
            .map(|(block, pick)| (block, Some(pick)))
            .chain(none)
        {
            for with_data in [false, true] {
                pick.set_inventory(&[]);
                let at = pick.place(block);
                let sent = pick.block(at, with_data);
                let got = sent.iter().find_map(|packet| match packet {
                    McpePacketData::InventoryContentPacket(content) => {
                        content.slots.iter().find(|slot| slot.id != 0)
                    }
                    _ => None,
                });
                let got = got.map(|slot| {
                    let lore = slot
                        .user_data_buffer
                        .windows(7)
                        .any(|text| text == b"(+DATA)");
                    (i32::from(slot.id), slot.stacksize, lore)
                });
                let want = want.map(|pick| {
                    let items = &crate::item::test_support::VANILLA;
                    let item = items.get_by_name(&pick.item).unwrap();
                    let lore = with_data && pick.with_data.is_some();
                    (item.network_id(), 1, lore)
                });
                if got != want {
                    wrong.push(format!("{block} (data {with_data}): {got:?}, BDS {want:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Data of a command block would hand out its command (decision 0111): the
    /// pick gives the plain block or nothing.
    #[test]
    fn a_pick_with_data_never_copies_a_command() {
        let mut pick = Pick::new(GameMode::Creative);
        pick.set_inventory(&[]);
        let at = pick.place("minecraft:command_block");
        for packet in pick.block(at, true) {
            if let McpePacketData::InventoryContentPacket(content) = packet {
                assert!(content.slots.iter().all(|slot| slot.id == 0));
            }
        }
    }

    /// Survival picks (`pick` run, stone in slot 0, a chest in the first main
    /// slot, red wool in slot 6): the chest moves to slot 1, the wool is
    /// selected, and a log the player does not have gets no answer.
    #[test]
    fn survival_block_picks_are_named_like_bds() {
        let mut pick = Pick::new(GameMode::Survival);
        pick.set_inventory(&[
            (0, stack("minecraft:stone", 1)),
            (6, stack("minecraft:red_wool", 1)),
            (9, stack("minecraft:chest", 1)),
        ]);
        let at = pick.place("minecraft:chest");
        named_like_bds(&pick.block(at, false), 12370, 12372);
        let at = pick.place("minecraft:red_wool");
        named_like_bds(&pick.block(at, false), 12452, 12454);
        let at = pick.place("minecraft:oak_log");
        assert!(pick.block(at, false).is_empty());
    }

    /// What a pick of each block BDS was asked for gives has the name BDS sent.
    #[test]
    fn picked_items_are_named_like_bds() {
        for (item, name) in unastar_data::pick_names::vanilla() {
            // The bed that was picked on BDS was red.
            let red = if item == "minecraft:bed" { 14 } else { 0 };
            let picked = stack(item, 1).with_damage(red);
            assert_eq!(item_name(&picked).as_ref(), Some(name), "{item}");
        }
        let banner = |colour| item_name(&stack("minecraft:banner", 1).with_damage(colour));
        let names: std::collections::BTreeSet<_> = (0..16).map(banner).collect();
        assert!(names.len() == 16 && !names.contains(&None), "{names:?}");
    }

    /// Every colour of bed has a name the client knows.
    #[test]
    fn beds_are_named_by_their_colour() {
        let name = |colour| item_name(&stack("minecraft:bed", 1).with_damage(colour));
        let names: std::collections::BTreeSet<_> = (0..16).map(name).collect();
        assert_eq!(names.len(), 16);
        assert!(!names.contains(&None));
        assert_eq!(name(3).as_deref(), Some("item.bed.lightBlue.name"));
        assert_eq!(name(8).as_deref(), Some("item.bed.silver.name"));
        assert_eq!(
            item_name(&stack("minecraft:barrel", 1)).as_deref(),
            Some("tile.barrel.name")
        );
    }

    /// The block side of a pick against the real server resources (item
    /// registry, advertised creative content) and a loaded chunk.
    #[test]
    fn picked_item_is_the_creative_block_item_within_reach_of_a_living_player() {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let _guard = runtime.enter();
                let mut config = crate::world::WorldConfig::void_spawn_platform(1);
                config.generation_threads = 1;
                let mut server = crate::GameServer::with_config(crate::ServerConfig {
                    default_gamemode: GameMode::Creative,
                    world: config,
                    ..Default::default()
                });
                let (tx, _rx) = crate::network::outbound::channel(64);
                let player = server
                    .spawn_player(crate::PlayerSpawnData {
                        session_id: 12,
                        display_name: "pick".into(),
                        xuid: None,
                        uuid: Some(uuid::Uuid::from_u128(12).to_string()),
                        runtime_id: 42,
                        position: glam::DVec3::new(1.5, 66.62, 1.5),
                        saved_data: None,
                        outbound_tx: tx,
                        chunk_radius: 0,
                    })
                    .unwrap();
                let request = |x, y, z, with_data| BlockPickRequestPacket {
                    position: jolyne::valentine::BlockPos { x, y, z },
                    with_data,
                    max_slots: 9,
                };
                let world = server.ecs.world_mut();
                let sign = crate::registry::BlockRegistry::vanilla()
                    .default_state_id_by_name("minecraft:standing_sign")
                    .unwrap();
                let mut chunk = crate::world::chunk::Chunk::new(0, 0);
                chunk.set_block(1, 64, 1, *blocks::STONE);
                chunk.set_block(2, 64, 1, sign);
                let chunk = world.spawn(ChunkData::new(chunk)).id();
                world
                    .resource_mut::<ChunkManager>()
                    .insert(crate::world::ecs::ChunkPosition::new(0, 0), chunk);

                let stone = picked_item(world, player, &request(1, 64, 1, false)).unwrap();
                assert_eq!(
                    (stone.item_id(), stone.count, stone.damage),
                    ("minecraft:stone", 1, 0)
                );
                assert!(
                    picked_item(world, player, &request(1, 65, 1, false)).is_none(),
                    "air"
                );
                // The internal standing_sign item is not handed out.
                let sign = picked_item(world, player, &request(2, 64, 1, false)).unwrap();
                assert_eq!(sign.item_id(), "minecraft:oak_sign");

                // 8.7 blocks outside creative, 14 in creative, to the corner.
                world.get_mut::<Position>(player).unwrap().0 = glam::DVec3::new(1.0, 64.0, 14.9);
                assert!(picked_item(world, player, &request(1, 64, 1, true)).is_some());
                world.get_mut::<Position>(player).unwrap().0 = glam::DVec3::new(1.0, 64.0, 15.1);
                assert!(picked_item(world, player, &request(1, 64, 1, false)).is_none());
                *world.get_mut::<GameMode>(player).unwrap() = GameMode::Survival;
                world.get_mut::<Position>(player).unwrap().0 = glam::DVec3::new(1.0, 64.0, 9.6);
                assert!(picked_item(world, player, &request(1, 64, 1, false)).is_some());
                world.get_mut::<Position>(player).unwrap().0 = glam::DVec3::new(1.0, 64.0, 9.8);
                assert!(picked_item(world, player, &request(1, 64, 1, false)).is_none());

                world.get_mut::<Position>(player).unwrap().0 = glam::DVec3::new(1.5, 66.62, 1.5);
                world.get_mut::<Health>(player).unwrap().current = 0.0;
                assert!(
                    picked_item(world, player, &request(1, 64, 1, false)).is_none(),
                    "dead"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
