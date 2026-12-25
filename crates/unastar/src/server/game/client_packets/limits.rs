//! How much of what one client sends may reach the others.
//!
//! A relayed packet costs the server one packet per player near the sender,
//! so a client that repeats a packet, or sends a long one, floods everyone
//! around it. Every relay takes from one budget per player ([`take`]); a
//! client over it is not heard until the budget has refilled, and nothing is
//! queued.
//!
//! The numbers are ours: what BDS 1.26.51 does with a client that swings,
//! emotes or talks faster was not measured. No setting changes them; a client
//! over its budget is reported ([`Exploit::RelayFlood`]).

use bevy_ecs::prelude::{Component, Entity, World};

use crate::protection::{Exploit, report};

/// Relays a player may have sent on at once.
pub const RELAY_BURST: i64 = 40;
/// Relays a player gets back per tick (40 a second: above any arm swing or
/// eating cadence of a real client).
pub const RELAY_PER_TICK: i64 = 2;
/// Bytes that cost one relay more. One long packet always passes when there
/// is anything left, and is paid off in silence: the longest chat message BDS
/// takes (64 KiB) in three seconds.
pub const RELAY_BYTES: usize = 512;

/// What is left of a player's relays; below zero after a long packet.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayBudget {
    left: i64,
    /// The tick `left` was last refilled in.
    tick: u64,
}

/// `player`'s budget with what the ticks since its last relay gave back.
fn refilled(world: &World, player: Entity) -> RelayBudget {
    let now = world
        .get_resource::<crate::ecs::resources::TickCounter>()
        .map_or(0, |tick| tick.current);
    let budget = world
        .get::<RelayBudget>(player)
        .copied()
        .unwrap_or(RelayBudget {
            left: RELAY_BURST,
            tick: now,
        });
    let ticks = i64::try_from(now.saturating_sub(budget.tick)).unwrap_or(i64::MAX);
    RelayBudget {
        left: budget
            .left
            .saturating_add(ticks.saturating_mul(RELAY_PER_TICK))
            .min(RELAY_BURST),
        tick: now,
    }
}

/// Whether `player` has a relay left, without taking it: for one whose size
/// is only known once it is made.
pub fn any_left(world: &World, player: Entity) -> bool {
    refilled(world, player).left > 0
}

/// Takes a relay of `bytes` from `player`'s budget: whether its packet may
/// be sent on.
pub fn take(world: &mut World, player: Entity, bytes: usize) -> bool {
    let mut budget = refilled(world, player);
    let allowed = budget.left > 0;
    if allowed {
        let more = i64::try_from(bytes / RELAY_BYTES).unwrap_or(i64::MAX);
        budget.left = budget.left.saturating_sub(1).saturating_sub(more);
    }
    let Ok(mut sender) = world.get_entity_mut(player) else {
        return false;
    };
    sender.insert(budget);
    if !allowed {
        report(world, player, Exploit::RelayFlood);
    }
    allowed
}
