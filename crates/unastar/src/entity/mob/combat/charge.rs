//! What a mob's charge through the water does to its target
//! (`mob::ai::aquatic_charge`): the mob's attack damage, and `knockback_force`
//! times the knockback of a common hit. Provisional: how BDS scales that force.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::ActorDamageCause;

use super::enchant::{WeaponHit, deal};
use super::{Hit, melee};
use crate::ecs::resources::TickCounter;
use crate::entity::components::Position;
use crate::entity::mob::components::{AquaticChargeGoal, AttackConfig, KnockbackPower};
use crate::entity::mob::life::anger;
use crate::entity::mob::state::{Dead, LastAttack};

/// `mob` ran into `target`.
pub fn hit(world: &mut World, mob: Entity, target: Entity) {
    let (Some(goal), Some(attack), Some(feet)) = (
        world.get::<AquaticChargeGoal>(mob).copied(),
        world.get::<AttackConfig>(mob).cloned(),
        world.get::<Position>(mob).map(|position| position.0),
    ) else {
        return;
    };
    if world.get::<Dead>(mob).is_some()
        || world.get_entity(target).is_err()
        || world.get::<Dead>(target).is_some()
    {
        return;
    }
    // An angry mob stays angry for its full span after every hit.
    anger::restart_on_attack(world, mob);
    let hit = Hit {
        damage: melee::attack_damage(world, mob, &attack, target),
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(mob),
        by_player: false,
        knockback_from: Some(feet),
        knockback_power: KnockbackPower {
            horizontal: KnockbackPower::DEFAULT.horizontal * goal.knockback,
            ..KnockbackPower::DEFAULT
        },
    };
    if deal(world, target, hit, WeaponHit::default()) > 0.0 {
        let tick = world.resource::<TickCounter>().current;
        world.entity_mut(mob).insert(LastAttack { tick, target });
    }
}
