//! The hoglin's throw: an adult hoglin's or zoglin's melee hit
//! (`NativeTraits::throws_target`) sends its target up and farther away than
//! plain knockback does.
//!
//! The pack does not describe it. That it happens is public knowledge (the
//! Minecraft Wiki: hoglins fling their target into the air); how hard is not
//! measured on BDS, so the strength is Java Edition's
//! ([`THROW_AWAY_MIN`](constants::THROW_AWAY_MIN) and its neighbours), added to
//! the knockback of the hit. Knockback resistance scales it with the rest.
//!
//! An iron golem's blow (`NativeTraits::tosses_target`) always adds
//! [`GOLEM_TOSS`](constants::GOLEM_TOSS) upwards to what its rules give, over
//! their cap, and pushes by their `horizontal_power` itself, not by that share of an
//! ordinary push, as the drowned's do in water. Both measured on BDS 1.26.71.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use rand::Rng;

use crate::entity::EntityRandom;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants;

/// The knockback of a hit by `attacker`, whose rules give `power`, with its
/// throw added.
pub fn thrown(world: &mut World, attacker: Entity, power: KnockbackPower) -> KnockbackPower {
    let tosses = world
        .get::<MobKind>(attacker)
        .is_some_and(|kind| kind.0.native.tosses_target);
    if tosses {
        return KnockbackPower {
            horizontal: power.horizontal / constants::KNOCKBACK_HORIZONTAL,
            vertical: power.vertical + constants::GOLEM_TOSS / constants::KNOCKBACK_VERTICAL_SCALE,
            vertical_cap: power.vertical_cap + constants::GOLEM_TOSS,
            ..power
        };
    }
    let throws = world
        .get::<MobKind>(attacker)
        .is_some_and(|kind| kind.0.native.throws_target)
        && !world
            .get::<ActorFlags>(attacker)
            .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false));
    if !throws {
        return power;
    }
    let mut random = world.resource_mut::<EntityRandom>();
    let rng = &mut random.0;
    let away = rng.gen_range(constants::THROW_AWAY_MIN..constants::THROW_AWAY_MAX);
    let up = rng.gen_range(0.0..constants::THROW_UP_MAX);
    KnockbackPower {
        horizontal: power.horizontal + away / constants::KNOCKBACK_HORIZONTAL,
        vertical: power.vertical + up / constants::KNOCKBACK_VERTICAL_SCALE,
        vertical_cap: power.vertical_cap + up,
        ..power
    }
}
