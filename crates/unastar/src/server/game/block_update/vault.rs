//! Vaults wake while a player is near. BDS 1.26.51 has one `active` within four
//! ticks of a survival player's click two to four blocks away
//! (`crates/unastar-data/data/measured/block_clicks.json`).
//!
//! The range, the second between two looks and that spectators do not count are
//! Java Edition's, not measured. What a key
//! does, that a vault does not wake for those it paid, and what one that is awake
//! shows, is in `utility::vault`. A vault waits for
//! its next look with a scheduled block tick; one whose wait a restart forgot
//! goes on when a block beside it changes.

use bevy_ecs::prelude::World;
use glam::{DVec3, IVec3};

use super::NEIGHBOURS;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, Health, Player, Position, RuntimeEntityId};
use crate::entity::mob::net::sound::level_event;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::blocks::write_block;
use crate::server::game::scheduled::{is_scheduled, schedule};
use crate::server::game::utility::{
    pay_from_vault, put_vault_to_sleep, rewarded_by_vault, show_vault,
};
use crate::world::scoreboard::PlayerUniqueId;

const EVERY: u64 = 20;
const STATE: &str = "vault_state";
/// `LevelEvent` of a vault that wakes, at its corner, before the block (BDS 1.26.51).
const WAKING: i32 = 9811;
/// From the middle of the block to the feet of the player, in blocks: nearer
/// than the first wakes it, farther than the second lets it sleep.
const WAKES: f64 = 4.0;
const SLEEPS: f64 = 4.5;

/// The block at `pos` changed: a vault there or beside it that waits for no look
/// takes one in the next tick.
pub(super) fn changed(world: &mut World, pos: IVec3) {
    for at in NEIGHBOURS
        .into_iter()
        .map(|offset| pos + offset)
        .chain([pos])
    {
        let there = world
            .block_at(at)
            .is_some_and(|state| world.registry().is(state, BlockId::VAULT));
        if there && !is_scheduled(world, at) {
            schedule(world, at, 1);
        }
    }
}

/// The look due at `pos`, where `state` of `entry` stands. Whether it is a vault.
pub(super) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if entry.block_id() != BlockId::VAULT {
        return false;
    }
    if pay_from_vault(world, pos, entry, state) {
        return true;
    }
    if !is_scheduled(world, pos) {
        schedule(world, pos, EVERY);
    }
    let (range, turned) = match entry.state_value(state, STATE) {
        Some(StateValue::Str("inactive")) => (WAKES, "active"),
        Some(StateValue::Str("active")) => (SLEEPS, "inactive"),
        _ => return true,
    };
    let paid = rewarded_by_vault(world, pos);
    let near = players_within(world, pos.as_dvec3() + 0.5, range, &paid);
    if near.is_empty() != (turned == "active")
        && let Some(next) = entry.with_state_value(state, STATE, StateValue::Str(turned))
    {
        if turned == "active" {
            level_event(world, pos.as_dvec3(), WAKING, 0);
        }
        write_block(world, pos, next, false);
        if turned == "inactive" {
            put_vault_to_sleep(world, pos);
        }
    }
    if !near.is_empty() {
        show_vault(world, pos, entry, state, &near);
    }
    true
}

/// The players other than those of `but` within `range` of `middle`, by the ids their
/// clients know them by.
fn players_within(world: &mut World, middle: DVec3, range: f64, but: &[i64]) -> Vec<i64> {
    let mut players = world.query_filtered::<(
        &Position,
        &GameMode,
        &Health,
        Option<&PlayerUniqueId>,
        Option<&RuntimeEntityId>,
    ), bevy_ecs::prelude::With<Player>>();
    players
        .iter(world)
        .filter(|(at, mode, health, id, _)| {
            let feet = at.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
            **mode != GameMode::Spectator
                && !id.is_some_and(|id| but.contains(&id.0))
                && health.current > 0.0
                && feet.distance_squared(middle) <= range * range
        })
        .map(|(.., id)| id.map_or(0, |id| id.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::registry::BlockRegistry;
    use crate::server::game::blocks::set_block;
    use crate::server::game::chunk_work::tick_chunks;
    use jolyne::valentine::McpePacketData;

    /// A vault sleeps while nobody is near, wakes for a player that comes and
    /// sleeps again when it goes, but not for a spectator.
    #[test]
    fn a_vault_wakes_for_a_player_near_it() {
        let mut h = Harness::new();
        let player = h.player("Visitor", false);
        h.view_chunk(player);
        let world = h.world();
        let at = IVec3::new(3, 64, 3);
        let vault = BlockRegistry::vanilla()
            .get_by_name("minecraft:vault")
            .unwrap();
        let mut state_with = |mode: GameMode, away: f64| {
            let eye = at.as_dvec3() + DVec3::new(0.5 + away, 0.5 + PLAYER_EYE_HEIGHT, 0.5);
            *world.get_mut::<Position>(player).unwrap() = Position(eye);
            *world.get_mut::<GameMode>(player).unwrap() = mode;
            if world.block_at(at) != Some(vault.default_state_id)
                && !world
                    .registry()
                    .is(world.block_at(at).unwrap(), BlockId::VAULT)
            {
                set_block(world, at, vault.default_state_id, false);
            }
            for _ in 0..=EVERY {
                tick_chunks(world);
            }
            vault.state_value(world.block_at(at).unwrap(), STATE)
        };
        let (asleep, awake) = (
            Some(StateValue::Str("inactive")),
            Some(StateValue::Str("active")),
        );
        assert_eq!(state_with(GameMode::Survival, 5.0), asleep);
        assert_eq!(state_with(GameMode::Spectator, 3.0), asleep);
        assert_eq!(state_with(GameMode::Survival, 3.9), awake);
        assert_eq!(state_with(GameMode::Survival, 4.4), awake);
        assert_eq!(state_with(GameMode::Survival, 4.6), asleep);
        // It woke once, seen at its corner.
        let woke: Vec<_> = h
            .sent(player)
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelEventPacket(event) if event.event_id == WAKING => {
                    let corner = [event.position.x, event.position.y, event.position.z];
                    Some((corner, event.data))
                }
                _ => None,
            })
            .collect();
        assert_eq!(woke, [([3.0, 64.0, 3.0], 0)]);
    }
}
