//! End-to-end mob tests through a real `GameServer`: spawning and the
//! AddActor wire form ([`spawn`]), the chicken and its egg ([`chicken`]),
//! the bat replayed against BDS sweeps ([`bat`]),
//! the creeper's fuse sensor replayed against BDS sweeps ([`creeper`]),
//! player interactions ([`interaction`]), leads and name tags replayed
//! against a BDS recording ([`leads`]), the other passive mobs
//! ([`passive`]), the zombie ([`zombie`]), the other hostile mobs
//! ([`hostile`]), door breaking ([`doors`]), environment sensors and
//! timers ([`sensors`]), anger replayed against BDS captures ([`anger`]),
//! projectile actors replayed against BDS captures ([`projectiles`]), the
//! silverfish replayed against BDS sweeps ([`silverfish`]), the polar bear
//! replayed against BDS sweeps ([`polar_bear`]), the slime and
//! magma cube replayed against BDS sweeps ([`slime`]), the enderman's
//! stare, teleports and carried blocks against BDS sweeps ([`enderman`]),
//! and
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
mod facets;
mod hostile;
mod interaction;
mod leads;
mod passive;
mod polar_bear;
mod projectiles;
mod sensors;
mod silverfish;
mod slime;
mod spawn;
mod spawnable_facets;
mod spider;
mod vex;
mod zombie;
