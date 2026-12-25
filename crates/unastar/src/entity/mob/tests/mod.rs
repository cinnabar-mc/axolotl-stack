//! End-to-end mob tests through a real `GameServer`: spawning and the
//! AddActor wire form ([`spawn`]), the chicken and its egg ([`chicken`]),
//! the bat replayed against BDS sweeps ([`bat`]),
//! the creeper's fuse sensor replayed against BDS sweeps ([`creeper`]),
//! player interactions ([`interaction`]), the other passive mobs
//! ([`passive`]), the zombie ([`zombie`]), the other hostile mobs
//! ([`hostile`]), door breaking ([`doors`]), environment sensors and
//! timers ([`sensors`]), anger replayed against BDS captures ([`anger`]),
//! projectile actors replayed against BDS captures ([`projectiles`]), the
//! silverfish replayed against BDS sweeps ([`silverfish`]), the polar bear
//! replayed against BDS sweeps ([`polar_bear`]), the slime and
//! magma cube replayed against BDS sweeps ([`slime`]), the enderman's
//! stare, teleports and carried blocks against BDS sweeps ([`enderman`]),
//! and
//! the raiders ([`raiders`]) and what each does alone: the witch against
//! BDS sweeps ([`witch`]), the vindicator and pillager ([`illagers`]) and
//! the evoker with its fangs ([`evoker`]), and
//! shared behaviour checked mob by mob for every spawnable mob that uses it
//! ([`facets`], [`spawnable_facets`]).

mod anger;
mod bat;
mod bds_mob;
mod chicken;
mod creeper;
mod doors;
mod drowned;
mod enderman;
mod evoker;
mod facets;
mod hostile;
mod illagers;
mod interaction;
mod passive;
mod polar_bear;
mod projectiles;
mod raiders;
mod sensors;
mod silverfish;
mod slime;
mod spawn;
mod spawnable_facets;
mod spider;
mod vex;
mod witch;
mod zombie;
