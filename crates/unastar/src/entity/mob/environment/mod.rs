//! What the world around a mob does to it: the air it can breathe, or not
//! ([`breath`]), and the blocks that freeze or prick it ([`exposure`]).
//!
//! How blocks hold, slow and carry a mob is part of its move
//! (`entity::systems::physics::contact`); lava, water and sunlight hurt
//! through the definition's own components (`mob::combat`).

pub mod breath;
pub mod exposure;

use unastar_data::actor_components::body::ActorDamageCause;

use super::combat::Hit;
use super::components::KnockbackPower;

/// Damage the world deals: no attacker, no knockback.
pub(crate) fn environment_hit(damage: f32, cause: ActorDamageCause) -> Hit {
    Hit {
        damage,
        cause,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}
