//! Animals a player tames by riding, saddles and steers: the horse family,
//! and whatever else authors the same components.
//!
//! - [`temper`]: feeding and riding a wild mount until it is tame.
//! - [`storage`]: what a mount wears and carries, from every side that
//!   changes it; [`screen`]: the window a player sees it in.
//! - [`steer`]: the keys, the view and the jump of the player that drives,
//!   and the corrections of a client that predicts its mount. The goals are
//!   `mob::ai::ride_tamed`.
//! - [`stats`]: health, speed and jump a mount drew for itself, saved and
//!   handed on to its foals.
//! - [`buoyancy`]: floating on liquids, and riders of a mount under water.
//! - [`trap`]: the skeleton horse that is a trap.
//!
//! The components are `mob::components::{mount, storage, buoyant}`. Nothing
//! here names a mob: the definitions decide who does what. The horses' own
//! class (they rear) is `NativeTraits::rears`.

pub mod buoyancy;
pub mod screen;
pub mod stats;
pub mod steer;
pub mod storage;
pub mod temper;
pub mod trap;

use bevy_ecs::prelude::*;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use crate::ecs::resources::TickCounter;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::net::sound;

/// How long a horse stands on its hind legs. Provisional: Java Edition's; a
/// public BDS 1.26.51 capture only shows the flag cleared "a few ticks later".
const REAR_TICKS: u64 = 20;

/// The rows only the horse classes' native summons carry beyond the other
/// living mobs' (the horse, donkey, mule, zombie and skeleton horse of BDS
/// 1.26.51), all empty. The protocol names these keys after what other actors
/// keep there; what a horse keeps in them is not known, and nothing here
/// changes them.
pub fn actor_data(metadata: &mut EntityMetadata) {
    metadata.set_long(ids::DISPLAY_TILE_RUNTIME_ID, 0);
    metadata.set_int(ids::USING_ITEM, 0);
    metadata.set_string(ids::BASE_RUNTIME_ID, "");
}

/// The mount rears, or is angry, until this tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Rearing {
    pub until_tick: u64,
}

/// A horse stands on its hind legs (`STANDING`); any other mob does not show
/// it.
pub fn rear(world: &mut World, mount: Entity) {
    let Some(rears) = world.get::<MobKind>(mount).map(|kind| kind.0.native.rears) else {
        return;
    };
    let until_tick = world.resource::<TickCounter>().current + REAR_TICKS;
    let mut mount = world.entity_mut(mount);
    mount.insert(Rearing { until_tick });
    if rears {
        set_flag(&mut mount, actor_flags::STANDING, true);
    }
}

/// `mount` is angry with a player: it rears and says so (`mad`), once until it
/// comes down again, however often it is offended.
pub fn anger(world: &mut World, mount: Entity) {
    if world.get::<Rearing>(mount).is_some() {
        return;
    }
    rear(world, mount);
    if let Some(centre) = sound::body_centre(world, mount) {
        sound::play_level_sound(world, Some(mount), centre, "mad", -1);
    }
}

/// System (exclusive): horses that reared long enough come down again.
pub fn end_rearing(
    world: &mut World,
    rearing: &mut QueryState<(Entity, &Rearing)>,
    mut done: Local<Vec<Entity>>,
) {
    let now = world.resource::<TickCounter>().current;
    done.extend(
        rearing
            .iter(world)
            .filter(|(_, rearing)| now >= rearing.until_tick)
            .map(|(mount, _)| mount),
    );
    for mount in done.drain(..) {
        let mut mount = world.entity_mut(mount);
        mount.remove::<Rearing>();
        set_flag(&mut mount, actor_flags::STANDING, false);
    }
}
