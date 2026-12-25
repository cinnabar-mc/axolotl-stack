//! How much of what one client sends may reach the others.
//!
//! A relayed packet costs the server one packet per player near the sender,
//! so a client that repeats a small packet floods everyone around it. Every
//! relay takes from one budget per player ([`take`]); a client over it is
//! not heard until the budget has refilled, and nothing is queued.
//!
//! The numbers are ours: what BDS 1.26.51 does with a client that swings or
//! emotes faster was not measured.

use bevy_ecs::prelude::{Component, Entity, World};

/// Relays a player may have sent on at once.
pub const RELAY_BURST: u32 = 40;
/// Relays a player gets back per tick (40 a second: above any arm swing or
/// eating cadence of a real client).
pub const RELAY_PER_TICK: u32 = 2;

/// What is left of a player's relays.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayBudget {
    left: u32,
    /// The tick `left` was last refilled in.
    tick: u64,
}

/// Takes one relay from `player`'s budget: whether its packet may be sent on.
pub fn take(world: &mut World, player: Entity) -> bool {
    let now = world
        .get_resource::<crate::ecs::resources::TickCounter>()
        .map_or(0, |tick| tick.current);
    let Ok(mut player) = world.get_entity_mut(player) else {
        return false;
    };
    let mut budget = player.get::<RelayBudget>().copied().unwrap_or(RelayBudget {
        left: RELAY_BURST,
        tick: now,
    });
    let refill = now
        .saturating_sub(budget.tick)
        .saturating_mul(u64::from(RELAY_PER_TICK))
        .min(u64::from(RELAY_BURST)) as u32;
    budget.tick = now;
    budget.left = (budget.left + refill).min(RELAY_BURST);
    let allowed = budget.left > 0;
    budget.left = budget.left.saturating_sub(1);
    player.insert(budget);
    allowed
}
