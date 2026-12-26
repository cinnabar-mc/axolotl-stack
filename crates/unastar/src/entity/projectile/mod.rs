//! `minecraft:projectile`: thrown actors (the egg).
//!
//! Launch ([`launch`]): the projectile actor is created at the thrower's eye,
//! moved by the definition's `offset` (x/z turned by the thrower's yaw,
//! stopped by blocks) and sent along the thrower's view direction (pitch
//! plus `angle_offset × cos(pitch)`) at `power` blocks per tick; the
//! thrower's own velocity is not added. It first moves in the tick after
//! the throw. Every projectile actor starts invisible and shows at the end
//! of its second tick of flight; each change sets `INVISIBLE` and the
//! opposite `CAN_SHOW_NAME` and plays the synchronised `disappeared` /
//! `reappeared` sound at the centre of its box (measured on BDS 1.26.51 xp
//! bottles).
//!
//! Flight ([`tick_projectiles`]): each tick the segment from the position to
//! position + velocity is tested against block collision boxes and against
//! the boxes of mobs and players, grown by `(ticks in flight - 3) × 0.05`
//! (at most 0.3). The owner is not hit, unless the projectile bounced off a mob
//! ([`reflect`]); one a player hit back belongs to that player. Hits run
//! nearest first, only the first unless `multiple_targets`. Then the
//! projectile moves by its velocity without collision, its velocity is
//! scaled by `inertia` (`liquid_inertia` in water) and loses `gravity`, and
//! its rotation turns 20 % of the way to its heading. One without gravity (a
//! fireball) that leaves the loaded chunks or flies over the world is
//! removed; any other waits, frozen, until its chunk loads again.
//!
//! On a hit the `on_hit` effects run in alphabetical order, at the point
//! where the flight segment meets the target:
//! - `catch_fire` ([`incendiary`]): an actor the hit hurt burns, a block is
//!   lit.
//! - `douse_fire` ([`potion`]).
//! - `grant_xp`: the potion-splash level event in the default potion
//!   colour, then `minXP + random(maxXP - minXP)` experience as orbs.
//! - `impact_damage`: a hit mob takes the rolled damage (cause projectile,
//!   even 0), pushed away from where the projectile flew from this tick by
//!   the projectile's knockback rules; players have no hurt path on this
//!   server and only stop the projectile.
//! - `mob_effect` ([`incendiary`]).
//! - `particle_on_hit`: level events at the hit.
//! - `remove_on_hit`.
//! - `spawn_aoe_cloud` ([`cloud`]).
//! - `spawn_chance`: one roll for the first group and, only when that
//!   succeeded, one for the second; the spawns appear at the hit (raised
//!   out of a block it is inside, turned to its yaw) and get the
//!   `on_spawn` events whose filters pass, with the projectile as `other`.
//! - `stick_in_ground`: the projectile stays at the hit.
//! - `teleport_owner` ([`pearl`]).
//! - `thrown_potion_effect` ([`potion`]).
//! - `wind_burst_on_hit` ([`wind`]).
//!
//! What breaks chorus flowers, pots and dripstone is in [`breaks`].
//!
//! `definition_event` runs last ([`incendiary`]), so that a fireball hurts
//! what it hit before it explodes there.
//!
//! Then the hit sound plays (on the next tick, attributed to no actor;
//! `undefined` for a block hit without one) and a removed projectile
//! despawns.
//!
//! The shulker's bullet steers itself to its target and breaks when it is hit
//! ([`homing`]).
//!
//! An arrow keeps what its bow or crossbow was enchanted with
//! ([`enchanted`]): Power and Punch act in `impact_damage`, Flame sets the
//! hurt target alight, a piercing arrow flies on.
//!
//! The area effect cloud, the firework rocket ([`firework`]) and the thrown
//! eye of ender ([`eye`]) have no `minecraft:projectile`. They spawn and
//! replicate as projectiles do, and systems of their own move and end them
//! (decision 0094).
//!
//! Layout: [`config`] compiles the component, [`launch`] throws,
//! [`flight`] moves and collides, [`hit`] runs the `on_hit` effects.

mod breaks;
pub mod cloud;
pub mod config;
pub mod enchanted;
pub mod eye;
pub mod firework;
pub mod firework_boost;
pub mod flight;
pub mod hit;
pub(crate) mod homing;
mod incendiary;
pub mod launch;
pub(crate) mod neighbours;
pub(crate) mod ominous;
pub mod pearl;
pub mod pickup;
pub mod potion;
pub mod reflect;
pub mod riptide;
pub mod trident;
pub mod wind;

use bevy_ecs::prelude::*;

use crate::entity::components::Player;
use crate::entity::mob::persistence::loose::{SavedOwner, remember_owner};
use crate::server::game::nature::zones::Doer;

pub(crate) use config::check_spawns;
pub use config::{
    Anchor, ImpactDamage, OnSpawn, ParticleOnHit, ProjectileConfig, ProjectileError,
    ProjectileRules, SpawnChance, register_component_kinds,
};
pub use flight::tick_projectiles;
pub(crate) use flight::{segment_entry, set_invisible as set_actor_invisible};
#[cfg(test)]
pub(crate) use hit::spawn_count;
pub use launch::{
    LaunchError, LaunchSpec, apply_throws, heading, launch, launch_with, thrown_by,
    thrown_by_pack_item,
};
pub(crate) use launch::{derive_projectile, gaussian, launch_dispensed, view_direction};
pub use pickup::pick_up_stuck_projectiles;

/// A cloud, rocket, eye or item spawner without the state that ends it.
type Stray = (
    With<crate::entity::components::Projectile>,
    With<crate::entity::mob::MobKind>,
    Without<ProjectileConfig>,
    Without<cloud::AreaEffectCloud>,
    Without<firework::Rocket>,
    Without<eye::ThrownEye>,
    Without<ominous::ItemSpawner>,
);

/// System: remove the free actors no item made (a summoned cloud or eye, one
/// restored from a stored record): nothing would ever end them.
pub fn end_strays(mut commands: Commands, strays: Query<Entity, Stray>) {
    for stray in &strays {
        commands.entity(stray).despawn();
    }
}

/// Flight state of a projectile actor.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct ProjectileFlight {
    pub owner: Option<Entity>,
    /// The mob it last bounced off ([`reflect`]), which it does not hit again.
    /// From then on it can hit its owner.
    pub bounced_off: Option<Entity>,
    /// The server tick of its first flight tick.
    pub launched_tick: u64,
    /// A fully drawn bow or a crossbow shot: speed damage gets the
    /// critical bonus.
    pub critical: bool,
}

/// What the owner of a projectile is. It stays when the owner dies, leaves or is not
/// in the world the projectile was loaded into or went to; one without it was
/// nobody's.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub enum OwnerKind {
    Player,
    Mob,
}

/// `projectile` is `owner`'s, which is in the world, from now on, also in its record:
/// one that was returned never goes back to who shot it.
pub(crate) fn own(world: &mut World, projectile: Entity, owner: Entity) {
    let kind = if world.get::<Player>(owner).is_some() {
        OwnerKind::Player
    } else {
        OwnerKind::Mob
    };
    let mut entity = world.entity_mut(projectile);
    entity.insert(kind);
    if let Some(mut flight) = entity.get_mut::<ProjectileFlight>() {
        flight.owner = Some(owner);
    }
    entity.remove::<SavedOwner>();
    remember_owner(world, projectile, owner);
}

/// Who is behind the blocks `projectile` changes. An owner of a kind nobody kept (a
/// record of another server) counts as a player that is gone.
pub(crate) fn doer(world: &World, projectile: Entity) -> Doer {
    let owner = world
        .get::<ProjectileFlight>(projectile)
        .and_then(|flight| flight.owner);
    if let Some(owner) = owner.filter(|owner| world.get_entity(*owner).is_ok()) {
        return Doer::of(world, owner);
    }
    match world.get::<OwnerKind>(projectile) {
        Some(OwnerKind::Player) => Doer::Player(None),
        Some(OwnerKind::Mob) => Doer::Mob,
        None if owner.is_some() || world.get::<SavedOwner>(projectile).is_some() => {
            Doer::Player(None)
        }
        None => Doer::Nobody,
    }
}

/// A projectile that stuck in a block (`on_hit.stick_in_ground`), since
/// this server tick. It no longer moves or hits.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Stuck {
    pub since: u64,
}

/// A stuck projectile that was seen to touch a block: once it touches none, it falls.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub(crate) struct HoldsOn;

/// The item a player gets back by walking into the stuck projectile
/// (arrows shot and tridents thrown in survival).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ProjectileItem(pub crate::item::ItemStack);

/// The data value of the potion a thrown potion carries.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectilePotion(pub i16);

/// The most blocks per tick a projectile flies, whatever threw it, and the bound of
/// what a definition says of its flight: a flight looks at every block of the box
/// around its way. Vanilla's fastest starts with 4.
pub const MAX_POWER: f64 = 32.0;
/// The most of a definition's uncertainty, whose vanilla values end at 16.
const MAX_UNCERTAINTY: f32 = 100.0;
/// The furthest a projectile starts from its place, on each axis.
const MAX_OFFSET: f64 = 16.0;

/// Players that used a throwable item this tick (queued by the inventory
/// system, thrown by [`apply_throws`]).
#[derive(Resource, Default)]
pub struct ThrowQueue(pub Vec<Entity>);

/// A tipped arrow's aux value (its potion id plus one), shot by a mob's
/// `minecraft:shooter` `aux_val` or from a player's tipped arrows; the
/// arrow's `arrow_effect` applies the potion's effect to an actor it hits.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrowPotion(pub u8);
