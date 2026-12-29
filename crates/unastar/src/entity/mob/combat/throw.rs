//! The iron golem's throw: its melee hit (`NativeTraits::golem_blow`) sends
//! the target higher and farther than its knockback rules alone do.
//!
//! It adds [`GOLEM_TOSS`](constants::GOLEM_TOSS) upwards to what they give, over
//! their cap, and pushes by their `horizontal_power` itself, not by that share of
//! an ordinary push, as the drowned's do in water. The pack describes neither; both
//! are measured on BDS 1.26.71 (`testdata/bds-1.26.71-golems.json`, `blows`).
//! Knockback resistance scales all of it.

use bevy_ecs::prelude::*;

use crate::entity::mob::MobKind;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants;

/// The knockback of a hit by `attacker`, whose rules give `power`, with its
/// throw added.
pub fn thrown(world: &World, attacker: Entity, power: KnockbackPower) -> KnockbackPower {
    let tosses = world
        .get::<MobKind>(attacker)
        .is_some_and(|kind| kind.0.native.golem_blow);
    if !tosses {
        return power;
    }
    KnockbackPower {
        horizontal: power.horizontal / constants::KNOCKBACK_HORIZONTAL,
        vertical: power.vertical + constants::GOLEM_TOSS / constants::KNOCKBACK_VERTICAL_SCALE,
        vertical_cap: power.vertical_cap + constants::GOLEM_TOSS,
        ..power
    }
}
