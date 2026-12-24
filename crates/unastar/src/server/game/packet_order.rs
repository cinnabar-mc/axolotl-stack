//! The order in which BDS 1.26.51 applies client packets, as a scheduling model.
//!
//! Measured black-box with `tools/bds-sweep/pvp_race.py` (three scripted players in one
//! process; fixtures `testdata/pvp-race-*.jsonl`, rows in `docs/quirks/bds.md`). One
//! server update is:
//!
//! 1. **Network pass.** Every session's packets, oldest first. Commands, chat, swings and
//!    opening the inventory take effect at once. A `PlayerAuthInput` is queued for its
//!    player. An attack (`InventoryTransaction` use-on-actor) or an
//!    item use in the air (`InventoryTransaction` item use) is held until that player's
//!    next `PlayerAuthInput` arrives and is queued with it. The other kinds (item
//!    release, use on a block, hotbar and stack requests, ...) were not measured:
//!    [`Timing::Unmeasured`].
//! 2. **Player pass.** Players in reverse join order (the latest joiner first,
//!    [`PlayerOrder`]); each consumes every input it has queued, oldest first: the
//!    actions held for an input are applied with the player's state from before that
//!    input (its sprint and fall state come from the inputs before it), then the input's
//!    own flags and movement.
//! 3. **Flush.** What both passes sent goes out in one batch per session.
//!
//! This module is the model only: it classifies packets and keeps the per-player input
//! queues, so the packet systems can be driven in this order by one exclusive system.
//! Wiring it into the schedule is the `ordered-packet-apply` OpenSpec change
//! (decision 0045, accepted).

use std::collections::VecDeque;

use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::{
    EnumsAnimatePacketPayloadAction as AnimateAction,
    EnumsInteractPacketPayloadAction as InteractAction,
    EnumsItemUseInventoryTransactionActionType as UseAction,
    EnumsItemUseOnActorInventoryTransactionActionType as OnActorAction,
    InventoryTransactionPacketTransaction as Transaction,
};

use crate::network::inbound::MAX_PACKETS_PER_SESSION_PER_TICK;

/// Actions one player may have waiting for its next input; the newest over it are dropped.
///
/// A client that sends attacks and no inputs would otherwise add a tick's packet budget to
/// the queue every tick and have all of it resolved in one tick. One tick's budget is more
/// than a client that sends its inputs has waiting, and what BDS does with more was not
/// measured: the limit is ours.
pub const MAX_HELD_ACTIONS: usize = MAX_PACKETS_PER_SESSION_PER_TICK;

/// When a client packet takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
    /// In the network pass, as it arrives.
    OnArrival,
    /// A movement input: queued, consumed in the player pass.
    Input,
    /// Held until the player's next input arrives, then applied with it.
    WithNextInput,
    /// No capture says when BDS applies it, so the passes don't place it: it keeps the
    /// timing it has today until it is measured.
    Unmeasured,
}

/// The timing of a packet: the kinds the BDS captures placed, one by one. Everything else
/// is [`Timing::Unmeasured`], other actions of a listed packet included (an item release,
/// a use on a block, `Interact` mouse-over). Measure a kind before listing it.
pub fn timing(packet: &McpePacketData) -> Timing {
    match packet {
        McpePacketData::PlayerAuthInputPacket(_) => Timing::Input,
        McpePacketData::CommandRequestPacket(_) | McpePacketData::TextPacket(_) => {
            Timing::OnArrival
        }
        McpePacketData::AnimatePacket(animate) if animate.action == AnimateAction::Swing => {
            Timing::OnArrival
        }
        McpePacketData::InteractPacket(interact)
            if interact.action == InteractAction::Openinventory =>
        {
            Timing::OnArrival
        }
        McpePacketData::InventoryTransactionPacket(packet) => match &packet.transaction {
            Transaction::ItemUseOnActorInventoryTransaction(on_actor)
                if on_actor.action_type == OnActorAction::Attack =>
            {
                Timing::WithNextInput
            }
            Transaction::ItemUseInventoryTransaction(item_use)
                if item_use.action_type == UseAction::Use =>
            {
                Timing::WithNextInput
            }
            _ => Timing::Unmeasured,
        },
        _ => Timing::Unmeasured,
    }
}

/// An action waiting for its player's next input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held<P> {
    pub action: P,
    /// The server tick its packet arrived in. A player's hurt window counts from it, not
    /// from the tick the hit resolves in (`player_life::pvp::resolve_held_attack`).
    pub arrived: u64,
}

/// One queued input and the actions held for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedInput<P> {
    /// Actions that arrived after the previous input, in arrival order.
    pub held: Vec<Held<P>>,
    pub input: P,
}

/// What the network pass does with an arriving packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrived<P> {
    /// Apply it now.
    Apply(P),
    /// Queued (an input) or held (an action waiting for the next input).
    Queued,
    /// Not placed by the passes ([`Timing::Unmeasured`]); the caller applies it when it
    /// applies today.
    Unmeasured(P),
    /// Over [`MAX_HELD_ACTIONS`]: never applied.
    Dropped,
}

/// One player's packets between arrival and the player pass. Meant to be kept on the
/// player's entity, so that what a leaving player still has waiting goes with it and is
/// never applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerQueue<P> {
    held: Vec<Held<P>>,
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
    /// A packet arrives in the network pass of server tick `tick`.
    pub fn arrive(&mut self, timing: Timing, packet: P, tick: u64) -> Arrived<P> {
        match timing {
            Timing::OnArrival => Arrived::Apply(packet),
            Timing::Unmeasured => Arrived::Unmeasured(packet),
            Timing::WithNextInput if self.held.len() >= MAX_HELD_ACTIONS => Arrived::Dropped,
            Timing::WithNextInput => {
                self.held.push(Held {
                    action: packet,
                    arrived: tick,
                });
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

    /// The player pass takes every queued input, oldest first, one at a time: applying one
    /// can kill a player, whose other held actions then go ([`Self::drop_held`]). Actions
    /// still waiting for an input stay held.
    pub fn next_input(&mut self) -> Option<QueuedInput<P>> {
        self.inputs.pop_front()
    }

    /// The player died: its held actions are dropped, those already queued with an input
    /// included, so none of them applies after a respawn. Its inputs stay queued. (The
    /// actions of an input already taken by [`Self::next_input`] are the caller's to stop.)
    pub fn drop_held(&mut self) {
        self.held.clear();
        for input in &mut self.inputs {
            input.held.clear();
        }
    }

    /// Actions held for an input that has not arrived yet.
    pub fn held(&self) -> &[Held<P>] {
        &self.held
    }

    /// Inputs waiting for the player pass.
    pub fn queued_inputs(&self) -> usize {
        self.inputs.len()
    }
}

/// The order in which each pass visits players: the latest joiner first.
///
/// In the BDS pair captures (every pair of three players at one health hitting each other
/// in one tick, four join orders) the later joiner's attack resolved first in 251 of 280
/// races; the rest coincided with input arriving while BDS's pass was running, which a
/// pass over a whole tick's packets never sees. A player who rejoins is the latest joiner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerOrder<K> {
    joined: Vec<K>,
}

impl<K> Default for PlayerOrder<K> {
    fn default() -> Self {
        Self { joined: Vec::new() }
    }
}

impl<K: Copy + PartialEq> PlayerOrder<K> {
    /// `player` joined (again): it goes first from now on.
    pub fn join(&mut self, player: K) {
        self.leave(player);
        self.joined.push(player);
    }

    pub fn leave(&mut self, player: K) {
        self.joined.retain(|joined| *joined != player);
    }

    /// Players in pass order.
    pub fn iter(&self) -> impl Iterator<Item = K> + '_ {
        self.joined.iter().rev().copied()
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
