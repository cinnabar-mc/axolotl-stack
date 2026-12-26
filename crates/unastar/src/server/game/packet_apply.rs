//! Applies what the clients sent this tick, in the order BDS 1.26.51 does
//! ([`super::packet_order`], decision 0045).
//!
//! Routing puts what a player does (its inputs, attacks, uses, clicks and hotbar
//! switches) into the queue of that player, [`PlayerPackets`]. [`apply_client_packets`]
//! then takes one player after the other, the latest joiner first, and applies its queue
//! in the order it was sent up to its last input. What was sent after that waits for the
//! next one, in a later tick. What works on an open window is applied on arrival, before
//! all of that.
//!
//! The domains keep their queues and functions: a packet is handed to its domain and the
//! domain applied before the next one's turn. Inputs of players with nothing waiting go
//! through the movement system together, so a tick in which nobody acts costs one run of
//! it.
//!
//! A client cannot store up more than [`MAX_HELD_ACTIONS`] actions, nor keep them longer
//! than [`HELD_TICKS`] without an input; most of what it says of its items is dropped when
//! they are queued, so they take little memory. They end when their player dies,
//! leaves or changes dimension. No item moves before an action is applied, so none is
//! lost with it; its client, which showed the block placed and the item gone, is told how
//! things are ([`Owed`]).

use std::cmp::Reverse;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy_ecs::prelude::*;
use bevy_ecs::system::IntoSystem;
use glam::IVec3;
use jolyne::valentine::types::{
    EnumsHandSlot, InventoryTransactionPacketTransaction as Transaction,
    ItemUseInventoryTransaction, ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{
    CerealizerNetworkItemStackDescriptorSerializedData as NamedItem, McpePacketData,
    PlayerActionPacket, PlayerAuthInputPacket,
};
use tracing::{debug, error};

use super::item_use::{ItemUseQueue, UseRequest};
use super::packet_order::{Arrived, MAX_HELD_ACTIONS, PlayerQueue, Timing};
use super::packet_queues::{
    BlockAction, BlockPacketQueue, InventoryAction, InventoryPacketQueue, MovementInput,
    MovementPacketQueue,
};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{HeldSlot, MainInventory};
use crate::entity::mob::interaction::actions::{MobActionQueue, apply_mob_actions};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::{motion, pvp};
use crate::entity::projectile::trident;

/// Ticks what a player did waits for its next input: 30 seconds. BDS 1.26.51 kept
/// attacks for the 440 ticks they were recorded for; the end is ours.
pub const HELD_TICKS: u64 = 600;

/// One thing a player's client sent that has its turn in the player's queue.
pub enum Step {
    Input(Box<PlayerAuthInputPacket>),
    /// An attack on, or a use of, a mob, a player or another actor.
    Actor(ItemUseOnActorInventoryTransaction),
    /// A use of the item in the named slot in the air.
    Use(UseRequest, Option<NamedSlot>),
    /// A click on a block.
    Click(ItemUseInventoryTransaction),
    /// Another hotbar slot is selected, by a switch or by picking a block or an actor.
    Hand(InventoryAction),
    /// A movement action outside an input (sprint, sneak, glide).
    Toggle(PlayerActionPacket),
}

impl Step {
    /// The step `packet` is; `None` for one that has no turn in the queue
    /// ([`super::packet_order::timing`]).
    pub fn of(packet: McpePacketData) -> Option<Self> {
        Some(match packet {
            McpePacketData::PlayerAuthInputPacket(input) => Self::Input(input),
            McpePacketData::MobEquipmentPacket(mut switch) => {
                switch.item = NamedItem::default();
                Self::Hand(InventoryAction::MobEquipment(switch))
            }
            McpePacketData::BlockPickRequestPacket(pick) => {
                Self::Hand(InventoryAction::BlockPick(pick))
            }
            McpePacketData::ActorPickRequestPacket(pick) => {
                Self::Hand(InventoryAction::ActorPick(pick))
            }
            McpePacketData::InventoryTransactionPacket(packet) => {
                if let Some(request) = super::packets::air_use(&packet.transaction) {
                    return Some(Self::Use(request, NamedSlot::of(&packet.transaction)));
                }
                match packet.transaction {
                    Transaction::ItemUseInventoryTransaction(click) => {
                        let mut click = *click;
                        click.actions = Default::default();
                        Self::Click(click)
                    }
                    Transaction::ItemUseOnActorInventoryTransaction(mut action) => {
                        action.actions = Default::default();
                        action.item = NamedItem {
                            id: action.item.id,
                            ..NamedItem::default()
                        };
                        Self::Actor(action)
                    }
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn timing(&self) -> Timing {
        match self {
            Self::Input(_) => Timing::Input,
            _ => Timing::WithNextInput,
        }
    }

    /// Whether the dead still do it: they turn no hand against anybody, but what slot
    /// they select and how they move is theirs when they are back.
    fn outlives_its_player(&self) -> bool {
        matches!(self, Self::Input(_) | Self::Hand(_) | Self::Toggle(_))
    }
}

/// Bytes of user data that wait with a click.
const MAX_USER_DATA: usize = 1024;

/// The user data a click says its item has, which has to be that of the held stack for a
/// block to be placed, without the packet: a part of one keeps all of it in memory. A
/// little is copied. More (a hive with bees, a banner with many patterns) is shared with
/// the stack of the player that has it, or is nobody's and dropped: it would wait in up
/// to 2 MiB with every click.
fn without_packet(world: &World, player: Entity, said: &bytes::Bytes) -> bytes::Bytes {
    if said.len() <= MAX_USER_DATA {
        return bytes::Bytes::copy_from_slice(said);
    }
    let main = world.get::<MainInventory>(player);
    main.and_then(|main| {
        (0..main.0.size())
            .filter_map(|slot| main.0.item(slot)?.nbt())
            .find(|stored| *stored == said)
            .cloned()
    })
    .unwrap_or_default()
}

/// What a player's client sent and that has not had its turn.
#[derive(Component)]
pub struct PlayerPackets {
    /// Its place among the players: the later it joined, the higher.
    joined: u64,
    queue: PlayerQueue<Step>,
    /// The tick the oldest action that waits for an input came in.
    since: u64,
    /// The tick the last input came in.
    heard: u64,
    /// The tick its moves were last settled in.
    settled: Option<u64>,
    /// The tick viewers were last told of its hand in, and how often.
    hands: (u64, u8),
    owed: Owed,
}

/// How many switches of one player and tick its viewers are told of as they happen. Who
/// scrolls faster is shown what it ends with; the limit is ours.
const SHOWN_HANDS: u8 = 4;

/// What a client has to be told because something it did was dropped: it has shown the
/// result already, and nothing else would take that back.
#[derive(Debug, Default, PartialEq, Eq)]
struct Owed {
    /// Clicked blocks and faces: a block may show there that is none. As many as may wait.
    clicks: Vec<(IVec3, u8)>,
    items: bool,
    selected: bool,
}

impl Owed {
    fn add(&mut self, dropped: &Step) {
        match dropped {
            Step::Click(click) => {
                let at = (
                    IVec3::new(click.position.x, click.position.y, click.position.z),
                    click.face,
                );
                if self.clicks.len() < MAX_HELD_ACTIONS && !self.clicks.contains(&at) {
                    self.clicks.push(at);
                }
                self.items = true;
            }
            Step::Use(..) | Step::Actor(_) => self.items = true,
            Step::Hand(_) => (self.items, self.selected) = (true, true),
            Step::Input(_) | Step::Toggle(_) => {}
        }
    }

    fn is_empty(&self) -> bool {
        self.clicks.is_empty() && !self.items && !self.selected
    }

    fn tell(self, world: &World, player: Entity) {
        for (at, face) in self.clicks {
            super::blocks::click_corrections(world, player, at, face);
        }
        if self.items {
            super::inventory::resync_inventory(world, player);
        }
        if self.selected {
            super::inventory::resync_selected(world, player);
        }
    }
}

impl PlayerPackets {
    /// The queue of a player that joins now.
    pub fn joined() -> Self {
        static JOINED: AtomicU64 = AtomicU64::new(0);
        Self {
            joined: JOINED.fetch_add(1, Ordering::Relaxed),
            queue: PlayerQueue::default(),
            since: 0,
            heard: 0,
            settled: None,
            hands: (0, 0),
            owed: Owed::default(),
        }
    }

    /// The players' order in everything that goes one player after the other: ascending
    /// in this, the latest joiner is the first.
    pub fn turn(&self) -> Reverse<u64> {
        Reverse(self.joined)
    }

    /// Whether `step` has its place in the queue.
    fn push(&mut self, step: Step, tick: u64) -> bool {
        if self.queue.held().is_empty() {
            self.since = tick;
        }
        if matches!(step, Step::Input(_)) {
            self.heard = tick;
        }
        let Arrived::Dropped(step) = self.queue.arrive(step.timing(), step) else {
            return true;
        };
        self.owed.add(&step);
        false
    }

    /// Tests: end the player's turn as its next input would, without one.
    #[cfg(test)]
    pub(super) fn end_turn(&mut self) {
        if !self.queue.held().is_empty() {
            let nothing = Step::Toggle(PlayerActionPacket::default());
            let _ = self.queue.arrive(Timing::Input, nothing);
        }
    }

    fn may_show_hand(&mut self, tick: u64) -> bool {
        if self.hands.0 != tick {
            self.hands = (tick, 0);
        }
        self.hands.1 = self.hands.1.saturating_add(1);
        self.hands.1 <= SHOWN_HANDS
    }

    /// Everything goes: the player is somewhere else now.
    pub fn clear(&mut self) {
        self.queue = PlayerQueue::default();
        self.owed = Owed::default();
    }
}

/// `player`'s client sent `step`.
pub(super) fn queue(world: &mut World, player: Entity, mut step: Step) {
    if let Step::Click(click) = &mut step {
        let said = &mut click.item.user_data_buffer;
        *said = without_packet(world, player, said);
    }
    let tick = now(world);
    let Some(mut packets) = world.get_mut::<PlayerPackets>(player) else {
        return;
    };
    if !packets.push(step, tick) {
        debug!(
            ?player,
            "Dropped an action over the limit of what waits for an input"
        );
    }
}

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// System (exclusive, `PacketApplySet`): apply what the clients sent, in BDS's order.
pub fn apply_client_packets(world: &mut World) {
    // Last tick's player hits are heard now, before this tick's.
    pvp::play_hit_sounds(world);
    super::blocks::resume_block_actions(world);
    run(world, super::movement::begin_inputs);
    run(world, super::inventory::apply_inventory);
    trident::disarm_all_without_trident(world);

    let mut players = world.query::<(Entity, &PlayerPackets)>();
    let mut turns: Vec<(Reverse<u64>, Entity)> = players
        .iter(world)
        .filter(|(_, packets)| packets.queue.queued_inputs() > 0)
        .map(|(player, packets)| (packets.turn(), player))
        .collect();
    turns.sort_unstable();
    for (_, player) in turns {
        take_turn(world, player);
    }
    apply_moves(world);
    // Whose inputs were settled this tick has its next step in the next one.
    let tick = now(world);
    for player in motion::unsettled(world) {
        let packets = world.get::<PlayerPackets>(player);
        if packets.is_none_or(|packets| packets.settled != Some(tick)) {
            motion::settle(world, player);
        }
    }
    // What was put into a domain's queue by something else than a player's.
    apply_mob_actions(world);
    apply_uses(world);
    end_waiting(world);
}

/// Everything `player` sent up to its last input.
fn take_turn(world: &mut World, player: Entity) {
    // Who is kicked is gone, although its connection closes a little later.
    if world.get::<crate::command::exec::Kicked>(player).is_some() {
        if let Some(mut packets) = world.get_mut::<PlayerPackets>(player) {
            packets.clear();
        }
        return;
    }
    while let Some(turn) = world
        .get_mut::<PlayerPackets>(player)
        .and_then(|mut packets| packets.queue.next_input())
    {
        for (at, step) in turn.held.into_iter().enumerate() {
            if at == 0 {
                // The moves so far, its own and those of the players before it.
                apply_moves(world);
                apply_uses(world);
            }
            act(world, player, step);
        }
        if let Step::Input(input) = turn.input
            && let Some(mut moves) = world.get_resource_mut::<MovementPacketQueue>()
        {
            moves.0.push((player, MovementInput::AuthInput(input)));
        }
    }
}

/// `player` does `step`, with the world as it is now.
fn act(world: &mut World, player: Entity, step: Step) {
    if world.get::<Dead>(player).is_some() && !step.outlives_its_player() {
        if let Some(mut packets) = world.get_mut::<PlayerPackets>(player) {
            packets.owed.add(&step);
        }
        return;
    }
    if world.get_entity(player).is_err()
        || world.get::<crate::command::exec::Kicked>(player).is_some()
    {
        return;
    }
    match step {
        Step::Input(_) => {}
        Step::Actor(action) => {
            // Who asked to leave its mount left it before it uses another.
            run(world, crate::entity::riding::requests::apply_requests);
            if let Some(mut queue) = world.get_resource_mut::<MobActionQueue>() {
                queue.0.push((player, action));
            }
            apply_mob_actions(world);
        }
        Step::Use(request, slot) => {
            let slot = slot.and_then(|slot| slot.held_by(world, player));
            with_slot(world, player, slot, |world| {
                world
                    .get_resource_or_init::<ItemUseQueue>()
                    .0
                    .push((player, request));
                apply_uses(world);
            });
        }
        Step::Click(click) => {
            if let Some(mut queue) = world.get_resource_mut::<BlockPacketQueue>() {
                queue.0.push((player, BlockAction::BlockClick(click)));
            }
            super::blocks::apply_block_actions(world);
        }
        Step::Hand(action) => {
            if let Some(mut queue) = world.get_resource_mut::<InventoryPacketQueue>() {
                queue.0.push((player, action));
            }
            run(world, super::inventory::apply_inventory);
            trident::disarm_without_trident(world, player);
            let tick = now(world);
            let shows = world
                .get_mut::<PlayerPackets>(player)
                .is_some_and(|mut packets| packets.may_show_hand(tick));
            if shows {
                super::appearance::equipment::show_hand(world, player);
            }
        }
        Step::Toggle(action) => super::movement::apply_player_action(world, player, &action),
    }
}

/// The hotbar slot a use or a click names, and the item its client sees there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedSlot {
    slot: u8,
    item: i16,
}

impl NamedSlot {
    fn of(transaction: &Transaction) -> Option<Self> {
        match transaction {
            Transaction::ItemUseInventoryTransaction(used) => Self::of_click(used),
            _ => None,
        }
    }

    pub(super) fn of_click(click: &ItemUseInventoryTransaction) -> Option<Self> {
        let slot = u8::try_from(click.slot)
            .ok()
            .filter(|slot| *slot < HOTBAR)?;
        (click.hand == EnumsHandSlot::Mainhand).then_some(Self {
            slot,
            item: click.item.id,
        })
    }

    /// The slot, if `player` has that item in it: a use and a placement are done with
    /// the slot they name, whatever slot is selected (BDS 1.26.51). When something else or
    /// nothing is there, which no capture has, a use is done with what the player holds,
    /// and a click places nothing (`blocks::click_names_held_stack`).
    pub(super) fn held_by(self, world: &World, player: Entity) -> Option<u8> {
        let inventory = world.get::<MainInventory>(player)?;
        let there = inventory.0.item(usize::from(self.slot))?.item()?;
        (there.network_id() == i32::from(self.item)).then_some(self.slot)
    }
}

const HOTBAR: u8 = 9;

/// Do `act` as if `player` had `slot` selected.
pub(super) fn with_slot(
    world: &mut World,
    player: Entity,
    slot: Option<u8>,
    act: impl FnOnce(&mut World),
) {
    let selected = world.get::<HeldSlot>(player).map(|held| held.0);
    let (Some(slot), Some(selected)) = (slot, selected) else {
        return act(world);
    };
    if slot == selected {
        return act(world);
    }
    let select = |world: &mut World, slot| {
        if let Some(mut held) = world.get_mut::<HeldSlot>(player) {
            held.0 = slot;
        }
    };
    select(world, slot);
    act(world);
    select(world, selected);
}

/// The inputs handed over so far, with what each brings along: the state they leave the
/// player in, the trident a spin takes, the blocks they break. Costs as much as there
/// are players among them, not on the server: a client can ask for it often.
fn apply_moves(world: &mut World) {
    let mut moved: Vec<Entity> = world
        .get_resource::<MovementPacketQueue>()
        .map(|moves| moves.0.iter().map(|(player, _)| *player).collect())
        .unwrap_or_default();
    if !moved.is_empty() {
        moved.sort_unstable();
        moved.dedup();
        run(world, super::movement::apply_movement);
        let tick = now(world);
        for player in moved {
            motion::settle(world, player);
            if let Some(mut packets) = world.get_mut::<PlayerPackets>(player) {
                packets.settled = Some(tick);
            }
            trident::pay_for_spin(world, player);
        }
    }
    super::blocks::apply_block_actions(world);
}

fn apply_uses(world: &mut World) {
    super::item_use::apply_item_use(world);
    crate::entity::projectile::apply_throws(world);
}

/// What still waits for an input ends with its player's life or its time. A client is
/// told of what was dropped when it is heard of again, or at once if nothing else waits:
/// one that floods and sends no input is answered once.
fn end_waiting(world: &mut World) {
    let now = now(world);
    let mut told = Vec::new();
    let mut players = world.query::<(Entity, &mut PlayerPackets, Has<Dead>)>();
    for (player, mut packets, dead) in players.iter_mut(world) {
        if packets.queue.held().is_empty() && packets.owed.is_empty() {
            continue;
        }
        let packets = &mut *packets;
        let over = now.saturating_sub(packets.since) > HELD_TICKS;
        if over || dead {
            let keep = |step: &Step| !over && step.outlives_its_player();
            for step in packets.queue.drop_held(keep) {
                debug!(?player, over, "Dropped what waited for an input");
                packets.owed.add(&step);
            }
        }
        let heard = packets.heard == now || packets.queue.held().is_empty();
        if heard && !packets.owed.is_empty() {
            told.push((player, std::mem::take(&mut packets.owed)));
        }
    }
    for (player, owed) in told {
        owed.tell(world, player);
    }
}

/// Run `system` now.
fn run<Marker: 'static, S>(world: &mut World, system: S)
where
    S: IntoSystem<(), (), Marker> + 'static,
{
    if let Err(error) = world.run_system_cached(system) {
        error!(%error, "a step of the clients' packets could not run");
    }
}

#[cfg(test)]
#[path = "packet_apply_tests.rs"]
mod tests;
