//! A player's hands and armour as its viewers see them.
//!
//! A new viewer gets the held item in `AddPlayer` and, when the player has
//! any, its off hand (`MobEquipment`) and armour (`MobArmorEquipment`) right
//! after. BDS 1.26.51 sends nothing after the `AddPlayer` of a player that
//! carries nothing (`protocol/relay`, `relay-first` and `abilities` host
//! timelines).
//!
//! When something changes, who tells the viewers (decision 0096)?
//!
//! - **The held item** follows its client: a client reports its hand
//!   (`MobEquipment`) when it selects a slot or what it holds changes, and
//!   that report is what viewers are told of ([`HandReport`]). A change the
//!   client has not reported is not shown: BDS sends the others nothing when
//!   `/replaceitem` changes the held item of a client that reports none
//!   (`protocol/relay` and `relay-first`, one change each).
//! - **Off hand and armour** follow the server's inventory. A client has no
//!   packet for its armour, so it cannot be the one to tell.
//!
//! Either way viewers are shown the server's item, never the one a client
//! names, and at most one packet of each kind a tick, however often a client swaps
//! armour; of its hand they are told at once for the first few switches of a tick
//! (`server::game::packet_apply`) and then once at its end. The packets' slots are
//! the ones a client sends for its hotbar and the ones BDS sends for a mob's off hand (`entity::mob::gear::replicate`); how BDS names them
//! for a player was not measured.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    ActorRuntimeId, CerealizerNetworkItemStackDescriptorSerializedData as WireItem,
};
use jolyne::valentine::{McpePacket, MobArmorEquipmentPacket, MobEquipmentPacket};

use crate::entity::components::{
    ActorViewers, ArmourInventory, HeldSlot, MainInventory, OffhandSlot, Player, PlayerSession,
    RuntimeEntityId,
};
use crate::entity::mob::constants::GEAR_OFFHAND_CONTAINER;
use crate::entity::mob::gear::GearSlot;
use crate::item::ItemStack;
use crate::item::user_data::network_user_data;
use crate::network::outbound::SharedPacket;
use crate::registry::ItemRegistry;
use crate::registry::block::BlockNetworkIds;
use crate::server::game::client_packets::limits;
use crate::server::game::item_descriptor;
use crate::server::game::types::{ItemRegistryResource, ServerConfigResource};

/// Item user data over this many bytes is not shown to viewers, who get the
/// plain item instead: a written book's pages or a shulker box's contents
/// change nothing they can see, and a client flipping between two such items
/// would send them to everyone around it 20 times a second. The limit is
/// ours.
pub const MAX_SHOWN_USER_DATA: usize = 2048;

/// A player's hands and armour at the end of the last tick, as they go on
/// the wire.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub struct ShownEquipment {
    /// The selected hotbar slot.
    slot: u8,
    main: WireItem,
    offhand: WireItem,
    /// Head, chest, legs, feet.
    armour: [WireItem; 4],
    told: ToldHand,
}

/// The hand viewers were last told of: its slot, item and count. The wear of a sword that
/// hits is not told (BDS 1.26.51, `pvp-race-switch-attack`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ToldHand(u8, i16, u16);

impl ToldHand {
    fn of(slot: u8, item: &WireItem) -> Self {
        Self(slot, item.id, item.stacksize)
    }

    fn is_empty(self) -> bool {
        self.1 == 0
    }
}

/// `stack` as those around whoever wears or holds it are shown it, a player or a mob.
pub(crate) fn shown(
    stack: &ItemStack,
    items: &ItemRegistry,
    block_ids: BlockNetworkIds,
) -> WireItem {
    let Some(mut item) = item_descriptor(stack, items, block_ids) else {
        tracing::warn!(item = %stack.item_id(), "Equipment item has no network form");
        return WireItem::default();
    };
    if item.user_data_buffer.len() > MAX_SHOWN_USER_DATA {
        item.user_data_buffer = network_user_data(stack.item_id(), None);
    }
    item
}

impl ShownEquipment {
    fn of(
        held: HeldSlot,
        main: &MainInventory,
        offhand: &OffhandSlot,
        armour: &ArmourInventory,
        items: &ItemRegistry,
        block_ids: BlockNetworkIds,
    ) -> Self {
        let wire = |stack: &ItemStack| shown(stack, items, block_ids);
        Self {
            slot: held.0,
            main: main
                .0
                .item(usize::from(held.0))
                .map_or_else(WireItem::default, wire),
            offhand: wire(&offhand.0),
            armour: std::array::from_fn(|slot| {
                armour.slot(slot).map_or_else(WireItem::default, wire)
            }),
            told: ToldHand::default(),
        }
    }

    /// The held item, for `AddPlayer`, reported or not.
    pub fn held(&self) -> &WireItem {
        &self.main
    }

    /// What a new viewer gets after `AddPlayer`: the off hand and the armour,
    /// each only when there is something to show.
    pub fn after_add_player(&self, runtime_id: i64) -> impl Iterator<Item = McpePacket> + use<> {
        let empty = WireItem::default();
        let offhand = (self.offhand != empty).then(|| self.offhand_packet(runtime_id));
        let armour = self
            .armour
            .iter()
            .any(|piece| *piece != empty)
            .then(|| self.armour_packet(runtime_id));
        offhand.into_iter().chain(armour)
    }

    /// The packets for the off hand and armour that changed since `before`.
    fn changes(&self, before: &Self, runtime_id: i64) -> impl Iterator<Item = McpePacket> + use<> {
        let offhand = (self.offhand != before.offhand).then(|| self.offhand_packet(runtime_id));
        let armour = (self.armour != before.armour).then(|| self.armour_packet(runtime_id));
        offhand.into_iter().chain(armour)
    }

    fn offhand_packet(&self, runtime_id: i64) -> McpePacket {
        hand_packet(
            runtime_id,
            &self.offhand,
            GearSlot::Offhand as u8,
            GEAR_OFFHAND_CONTAINER,
        )
    }

    fn armour_packet(&self, runtime_id: i64) -> McpePacket {
        let [head, torso, legs, feet] = self.armour.clone();
        McpePacket::from(MobArmorEquipmentPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id as u64,
            },
            head,
            torso,
            legs,
            feet,
            body: WireItem::default(),
        })
    }
}

fn hand_packet(runtime_id: i64, item: &WireItem, slot: u8, container_id: u8) -> McpePacket {
    McpePacket::from(MobEquipmentPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        item: item.clone(),
        slot,
        selected_slot: slot,
        container_id,
    })
}

type Worn = (
    &'static RuntimeEntityId,
    &'static HeldSlot,
    &'static MainInventory,
    &'static OffhandSlot,
    &'static ArmourInventory,
    Option<&'static ActorViewers>,
    &'static mut ShownEquipment,
);

/// A player whose hands or armour may look different from last tick.
type Touched = (
    With<Player>,
    Or<(
        Added<ShownEquipment>,
        Changed<HeldSlot>,
        Changed<MainInventory>,
        Changed<OffhandSlot>,
        Changed<ArmourInventory>,
    )>,
);

/// The player's client reported its hand (`MobEquipment`) this tick: its
/// viewers are told what the server has there, at the end of this tick and
/// again after the next one if that changed it, because the item of a placed
/// block is taken only once the tick that read its packets is over.
#[derive(Component, Debug)]
#[component(storage = "SparseSet")]
pub struct HandReport {
    ticks_left: u8,
}

impl Default for HandReport {
    fn default() -> Self {
        Self { ticks_left: 2 }
    }
}

/// `player`'s switch of the hand is carried out: its viewers are told now, so that they
/// see it before the hits that follow and after those that went before, as on BDS 1.26.51
/// (`pvp-race-switch-attack`). An empty hand reported again is told to nobody
/// (`pvp-race-silent`).
pub fn show_hand(world: &mut World, player: Entity) {
    if world.get::<HandReport>(player).is_none() {
        return;
    }
    let (Some(items), Some(config)) = (
        world.get_resource::<ItemRegistryResource>(),
        world.get_resource::<ServerConfigResource>(),
    ) else {
        return;
    };
    let (Some(slot), Some(main), Some(runtime_id)) = (
        world.get::<HeldSlot>(player).map(|held| held.0),
        world.get::<MainInventory>(player),
        world.get::<RuntimeEntityId>(player).map(|id| id.0),
    ) else {
        return;
    };
    let item = main.0.item(usize::from(slot));
    let item = item.map_or_else(WireItem::default, |stack| {
        shown(stack, &items.0, config.0.block_network_ids)
    });
    let hand = ToldHand::of(slot, &item);
    if let Some(mut shown) = world.get_mut::<ShownEquipment>(player) {
        let told = std::mem::replace(&mut shown.told, hand);
        if told == hand && hand.is_empty() {
            return;
        }
    }
    let packet = SharedPacket::new(hand_packet(runtime_id, &item, slot, 0));
    for &viewer in crate::entity::player_life::player_viewers(world, player) {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.share(&packet);
        }
    }
}

/// System (`NetworkSendSet`, after [`sync_player_equipment`]): tell the
/// viewers of every player that reported its hand what they were not told yet.
pub fn show_reported_hands(
    mut commands: Commands,
    mut players: Query<(
        Entity,
        &RuntimeEntityId,
        &mut ShownEquipment,
        Option<&ActorViewers>,
        &mut HandReport,
    )>,
    sessions: Query<&PlayerSession>,
) {
    for (player, runtime_id, mut shown, viewers, mut report) in &mut players {
        let hand = ToldHand::of(shown.slot, &shown.main);
        if shown.told != hand {
            let packet = SharedPacket::new(hand_packet(runtime_id.0, &shown.main, shown.slot, 0));
            for viewer in viewers.map_or(&[][..], |viewers| viewers.viewers.as_slice()) {
                if let Ok(session) = sessions.get(*viewer) {
                    let _ = session.share(&packet);
                }
            }
            shown.told = hand;
        }
        report.ticks_left -= 1;
        if report.ticks_left == 0 {
            commands.entity(player).remove::<HandReport>();
        }
    }
}

/// System (`NetworkSendSet`, before new viewers are sent `AddPlayer`): send
/// each player's changed off hand and armour to the players that see it.
pub fn sync_player_equipment(
    mut players: Query<Worn, Touched>,
    sessions: Query<&PlayerSession>,
    items: Res<ItemRegistryResource>,
    config: Res<ServerConfigResource>,
) {
    for (runtime_id, held, main, offhand, armour, viewers, mut shown) in &mut players {
        let mut now = ShownEquipment::of(
            *held,
            main,
            offhand,
            armour,
            &items.0,
            config.0.block_network_ids,
        );
        now.told = shown.told;
        if now == *shown {
            continue;
        }
        let viewers: &[Entity] = viewers.map_or(&[], |viewers| viewers.viewers.as_slice());
        if !viewers.is_empty() {
            for packet in now.changes(&shown, runtime_id.0).map(SharedPacket::new) {
                for viewer in viewers {
                    if let Ok(session) = sessions.get(*viewer) {
                        let _ = session.share(&packet);
                    }
                }
            }
        }
        *shown = now;
    }
}

/// The armour slots (bits 0 to 3, from the head) and the off hand (bit 4) a
/// player filled this tick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filled(u8);

impl Filled {
    const OFFHAND: u8 = 1 << 4;

    /// Adds the slots a committed item stack request changed.
    pub fn add(&mut self, armour: &[usize], offhand: bool) {
        for slot in armour.iter().filter(|slot| **slot < 4) {
            self.0 |= 1 << slot;
        }
        if offhand {
            self.0 |= Self::OFFHAND;
        }
    }

    pub fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// The equip sounds of what `player` put on through its inventory, each slot
/// once a tick however often it was changed and out of the player's relay
/// budget: the sounds and places BDS 1.26.51 plays for `/replaceitem`. That a move in the inventory screen
/// sounds the same is not measured.
pub fn play_equip_sounds(world: &mut World, player: Entity, filled: Filled) {
    for (index, slot) in GearSlot::ARMOUR
        .into_iter()
        .chain([GearSlot::Offhand])
        .enumerate()
    {
        if filled.0 & (1 << index) == 0 {
            continue;
        }
        let stack = if slot == GearSlot::Offhand {
            world.get::<OffhandSlot>(player).map(|hand| hand.0.clone())
        } else {
            world
                .get::<ArmourInventory>(player)
                .and_then(|armour| armour.slot(index).cloned())
        };
        if let Some(stack) = stack.filter(|stack| !stack.is_empty())
            && limits::take(world, player, 0)
        {
            crate::command::exec::play_equip_sound(world, player, slot, &stack);
        }
    }
}
