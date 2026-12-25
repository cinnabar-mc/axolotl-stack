//! A mob's life cycle besides combat: growing up ([`ageing`]), mating
//! ([`breeding`]), egg laying ([`spawn_entity`]), environment sensors and
//! timers ([`sensors`]), anger ([`anger`]), natural despawning
//! ([`despawn`]), transformations ([`transformation`]), silverfish
//! hiding in and leaving infested blocks ([`infested`]), slimes splitting
//! when they die ([`split`]), the enderman's stare ([`looked_at`]) and
//! teleports ([`teleport`]), the hoglin's and piglin's rests from attacking
//! ([`attack_cooldown`]), and the piglin's guarded blocks ([`block_sensor`])
//! and hunt celebrations ([`celebrate`]).

pub mod ageing;
pub mod anger;
pub mod attack_cooldown;
pub mod block_sensor;
pub mod breeding;
pub mod celebrate;
pub mod despawn;
pub mod infested;
pub mod looked_at;
pub mod sensors;
pub mod spawn_entity;
pub mod split;
pub mod teleport;
pub mod transformation;
