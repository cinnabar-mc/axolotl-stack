//! Player actions aimed at a mob or another player (`InventoryTransaction`
//! item-use-on-actor).
//!
//! Packet ingress pushes each transaction to [`MobActionQueue`]; the
//! exclusive [`apply_mob_actions`] system resolves the target by runtime ID
//! and dispatches attacks on mobs to `mob::combat`, attacks on players to
//! `player_life::pvp` and interactions to [`super::interact`].

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    ItemUseOnActorInventoryTransaction,
};

use crate::entity::components::RuntimeId;
use crate::entity::mob::MobKind;
use crate::entity::player_life::pvp;

/// Item-use-on-actor transactions received this tick, by player.
#[derive(Resource, Default)]
pub struct MobActionQueue(pub Vec<(Entity, ItemUseOnActorInventoryTransaction)>);

/// The mob with this runtime ID, if it is one.
pub fn mob_by_runtime_id(world: &mut World, runtime_id: u64) -> Option<Entity> {
    let mut query = world.query_filtered::<(Entity, &RuntimeId), With<MobKind>>();
    query
        .iter(world)
        .find(|(_, id)| id.0 as u64 == runtime_id)
        .map(|(entity, _)| entity)
}

/// Apply queued player-on-mob actions, when it is their turn (`packet_apply`).
pub fn apply_mob_actions(world: &mut World) {
    let Some(mut queue) = world.get_resource_mut::<MobActionQueue>() else {
        return;
    };
    let actions = std::mem::take(&mut queue.0);
    for (player, transaction) in actions {
        let runtime_id = transaction.runtime_id.actor_runtime_id;
        let Some(target) = mob_by_runtime_id(world, runtime_id) else {
            if let Some(knot) = crate::entity::mob::leash::knot::by_runtime_id(world, runtime_id) {
                match transaction.action_type {
                    ActionType::Attack => super::leash::use_knot(world, player, knot, true),
                    ActionType::Interact => super::leash::use_knot(world, player, knot, false),
                    ActionType::Iteminteract | ActionType::Unknown(_) => {}
                }
                continue;
            }
            if let Some(painting) = crate::entity::painting::by_runtime_id(world, runtime_id) {
                if transaction.action_type == ActionType::Attack {
                    crate::entity::painting::hit(world, player, painting);
                }
                continue;
            }
            if transaction.action_type == ActionType::Attack
                && let Some(swing) = pvp::Swing::now(world, player)
            {
                let _ = pvp::attack(world, player, &transaction, swing);
            }
            continue;
        };
        match transaction.action_type {
            ActionType::Attack
                if world
                    .get::<crate::entity::components::Projectile>(target)
                    .is_some() =>
            {
                crate::entity::projectile::reflect::struck_by_player(world, player, target);
            }
            // As for a hit on a player, one that names another slot or item than the held
            // one does nothing (BDS 1.26.51, `pvp-race-switch-attack-cow`).
            ActionType::Attack => {
                if pvp::holds_claimed_item(world, player, &transaction) {
                    crate::entity::mob::combat::player_attack(world, player, target, &transaction);
                }
            }
            ActionType::Interact => crate::entity::mob::interaction::interact::player_interact(
                world,
                player,
                target,
                &transaction,
            ),
            ActionType::Iteminteract | ActionType::Unknown(_) => {}
        }
    }
}
