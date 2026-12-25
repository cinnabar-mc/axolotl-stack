//! A mob's life cycle besides combat: growing up ([`ageing`]), mating
//! ([`breeding`]), egg laying ([`spawn_entity`]), environment sensors and
//! timers ([`sensors`]), anger ([`anger`]), natural despawning
//! ([`despawn`]), transformations ([`transformation`]), silverfish
//! hiding in and leaving infested blocks ([`infested`]), slimes splitting
//! when they die ([`split`]), the enderman's stare ([`looked_at`]) and
//! teleports ([`teleport`]), genes ([`genetics`]), sensing nearby actors
//! ([`entity_sensor`]), the pause between attacks ([`attack_cooldown`]), the
//! piglin's guarded blocks ([`block_sensor`]) and hunt celebrations
//! ([`celebrate`]), what the wild animals save ([`wild_records`]), who owns a
//! tamed mob ([`pets`]), whom a fox trusts ([`trust`]) and what it does when
//! ([`scheduler`]), the bee's pollination ([`grows_crop`]), where a mob
//! belongs ([`home`]), mobs that go at once ([`instant_despawn`]), what mobs
//! hear ([`hearing`]), whom a warden is angry at ([`suspicion`]), dancing to a
//! jukebox ([`dancing`]), imitating other mobs ([`imitation`]), what the allay
//! class does by itself ([`allay`]) and the shulker's shell ([`shulker`]).

pub mod ageing;
pub mod allay;
pub mod anger;
pub mod attack_cooldown;
pub mod block_sensor;
pub mod breeding;
pub mod celebrate;
pub mod dancing;
pub mod despawn;
pub mod drying;
pub mod entity_sensor;
pub mod equipment_events;
pub mod genetics;
pub mod grows_crop;
pub mod happy_ghast;
pub mod hearing;
pub mod home;
pub mod imitation;
pub mod infested;
pub mod instant_despawn;
pub mod looked_at;
pub mod pets;
pub mod scheduler;
pub mod sensors;
pub mod shore_records;
pub(crate) mod shulker;
pub mod spawn_entity;
pub mod split;
pub mod suspicion;
pub mod teleport;
pub mod trail;
pub mod trample;
pub mod transformation;
pub mod trust;
pub mod wild_records;
