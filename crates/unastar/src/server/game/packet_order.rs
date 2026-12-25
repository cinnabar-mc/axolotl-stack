//! The order in which BDS 1.26.51 applies client packets.
//!
//! Measured black-box with `tools/bds-sweep/pvp_race.py` (three scripted players in one
//! process; fixtures `testdata/pvp-race-*.jsonl`, rows in `docs/quirks/bds.md`,
//! `docs/research/technical-bds-1.26.51.md`, "The order of one client's packets"). One
//! server update is:
//!
//! 1. **Network pass.** Every session's packets, oldest first. Commands, chat, swings and
//!    opening the inventory take effect at once. What the player does, its
//!    `PlayerAuthInput`s among it, goes into the player's queue in the order it was sent.
//! 2. **Player pass.** Players in reverse join order, the latest joiner first; each
//!    empties its queue up to its last input. So an attack, a use, a click or a hotbar
//!    switch waits for the player's next input and then happens before it, with the
//!    player where its earlier inputs left it and what it holds by then.
//! 3. **Flush.** What both passes sent goes out in one batch per session.
//!
//! Nothing counts from a packet's arrival: a hurt window starts and ends by the ticks in
//! which attacks are carried out.
//!
//! This module says which packets wait and keeps one player's queue;
//! [`super::packet_apply`] drives the server with it (decision 0045).

use std::collections::VecDeque;

use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::{
    EnumsAnimatePacketPayloadAction as AnimateAction,
    EnumsInteractPacketPayloadAction as InteractAction,
    EnumsItemUseInventoryTransactionActionType as UseAction,
    InventoryTransactionPacketTransaction as Transaction,
};

use crate::network::inbound::MAX_PACKETS_PER_SESSION_PER_TICK;

/// Actions one player may have waiting for its next input; the newest over it are dropped.
///
/// A client that sends attacks and no inputs would otherwise add a tick's packet budget to
/// the queue every tick and have all of it resolved in one tick. BDS kept 60 attacks, the
/// most that were tried; the limit is ours.
pub const MAX_HELD_ACTIONS: usize = MAX_PACKETS_PER_SESSION_PER_TICK;

/// When a client packet takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
    /// In the network pass, as it arrives.
    OnArrival,
    /// A movement input: queued, consumed in the player pass.
    Input,
    /// Waits in the player's queue for the next input and is applied before it.
    WithNextInput,
    /// No capture says when BDS applies it. It is applied on arrival.
    Unmeasured,
}

/// The timing of a packet. Captures placed commands, chat, swings, the opened inventory,
/// stack requests (a swap overtakes an attack that waits and changes what it hits with),
/// inputs, attacks, uses in the air, clicks on blocks and hotbar switches. The other
/// things a player does with what it holds (letting a bow go, using a mob, picking a
/// block, sneaking by an action of its own) wait with them, or they would overtake a
/// switch or a use sent before them.
pub fn timing(packet: &McpePacketData) -> Timing {
    match packet {
        McpePacketData::PlayerAuthInputPacket(_) => Timing::Input,
        McpePacketData::CommandRequestPacket(_)
        | McpePacketData::TextPacket(_)
        | McpePacketData::ItemStackRequestPacket(_) => Timing::OnArrival,
        McpePacketData::AnimatePacket(animate) if animate.action == AnimateAction::Swing => {
            Timing::OnArrival
        }
        McpePacketData::InteractPacket(interact)
            if interact.action == InteractAction::Openinventory =>
        {
            Timing::OnArrival
        }
        McpePacketData::MobEquipmentPacket(_)
        | McpePacketData::BlockPickRequestPacket(_)
        | McpePacketData::ActorPickRequestPacket(_) => Timing::WithNextInput,
        McpePacketData::PlayerActionPacket(action)
            if super::movement::does_something(&action.action) =>
        {
            Timing::WithNextInput
        }
        McpePacketData::InventoryTransactionPacket(packet) => match &packet.transaction {
            Transaction::ItemUseOnActorInventoryTransaction(_) => Timing::WithNextInput,
            Transaction::ItemUseInventoryTransaction(click)
                if click.action_type == UseAction::Place =>
            {
                Timing::WithNextInput
            }
            other if super::packets::air_use(other).is_some() => Timing::WithNextInput,
            _ => Timing::Unmeasured,
        },
        _ => Timing::Unmeasured,
    }
}

/// One queued input and the actions held for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedInput<P> {
    /// Actions that arrived after the previous input, in arrival order.
    pub held: Vec<P>,
    pub input: P,
}

/// What the network pass does with an arriving packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrived<P> {
    /// Apply it now.
    Apply(P),
    /// Queued (an input) or held (an action waiting for the next input).
    Queued,
    /// Over [`MAX_HELD_ACTIONS`]: never applied.
    Dropped(P),
}

/// One player's packets between arrival and the player pass. Kept on the player's entity,
/// so that what a leaving player still has waiting goes with it and is never applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerQueue<P> {
    held: Vec<P>,
    inputs: VecDeque<QueuedInput<P>>,
}

impl<P> Default for PlayerQueue<P> {
    fn default() -> Self {
        Self {
            held: Vec::new(),
            inputs: VecDeque::new(),
        }
    }
}

impl<P> PlayerQueue<P> {
    /// A packet arrives.
    pub fn arrive(&mut self, timing: Timing, packet: P) -> Arrived<P> {
        match timing {
            Timing::OnArrival | Timing::Unmeasured => Arrived::Apply(packet),
            Timing::WithNextInput if self.held.len() >= MAX_HELD_ACTIONS => {
                Arrived::Dropped(packet)
            }
            Timing::WithNextInput => {
                self.held.push(packet);
                Arrived::Queued
            }
            Timing::Input => {
                self.inputs.push_back(QueuedInput {
                    held: std::mem::take(&mut self.held),
                    input: packet,
                });
                Arrived::Queued
            }
        }
    }

    /// The player pass takes every queued input, oldest first, one at a time. Actions
    /// still waiting for an input stay held.
    pub fn next_input(&mut self) -> Option<QueuedInput<P>> {
        self.inputs.pop_front()
    }

    /// Takes the actions out that wait for an input that has not arrived, but for those
    /// `keep` says stay.
    pub fn drop_held(&mut self, keep: impl FnMut(&P) -> bool) -> Vec<P> {
        let held = std::mem::take(&mut self.held);
        let (kept, dropped) = held.into_iter().partition(keep);
        self.held = kept;
        dropped
    }

    /// Actions held for an input that has not arrived yet.
    pub fn held(&self) -> &[P] {
        &self.held
    }

    /// Inputs waiting for the player pass.
    pub fn queued_inputs(&self) -> usize {
        self.inputs.len()
    }
}

#[cfg(test)]
#[path = "packet_order_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "packet_order_bench.rs"]
mod bench;

#[cfg(test)]
#[path = "packet_order_replay.rs"]
mod replay;
