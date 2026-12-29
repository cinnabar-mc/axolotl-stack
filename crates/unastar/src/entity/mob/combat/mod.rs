//! Mob combat: hits and the hurt rule ([`hit`]), knockback resistance
//! ([`knockback`]), damage sensors ([`damage_sensor`]), fall damage
//! ([`fall`]), fire ([`fire`]), mob melee hits ([`melee`]), contact damage
//! ([`area_attack`]), the guardians' beam and spikes ([`beam`]), the nautilus'
//! dash ([`charge`]), charges ([`ram`]), spears ([`spear`]), a mace's smash (`smash`),
//! the iron golem's throw ([`throw`]), the ravager's roar ([`roar`]),
//! weapon and armour enchantments ([`enchant`], [`enchant_armour`]), death
//! ([`death`]) and fuses ([`explode`]).
//!
//! Every damage source goes through [`hurt_mob`]; the component
//! configuration these systems read lives in `mob::components`.

pub mod area_attack;
pub mod beam;
pub mod charge;
pub mod damage_sensor;
pub mod death;
pub mod enchant;
pub mod enchant_armour;
pub mod explode;
pub mod fall;
pub mod fire;
pub mod hit;
mod launch;
pub mod melee;
pub mod on_hurt;
pub mod ram;
pub mod ranged;
mod regeneration;
pub mod roar;
mod smash;
pub mod spear;
pub mod throw;

#[cfg(test)]
mod bds_knockback;
#[cfg(test)]
mod bds_ranged;

pub(crate) use hit::kill_mob;
pub use hit::{
    DamageOverTimeClock, Hit, HurtTimer, damage_over_time, fire_immune, hurt_mob, hurt_mob_quietly,
    hurt_on_condition, knockback_power_of, knockback_velocity, player_attack, send_actor_event,
};
