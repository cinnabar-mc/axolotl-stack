//! The dimensions of one server: every dimension is an ECS world of its own
//! (decision 0102, `openspec/changes/dimensions`).
//!
//! Code that is given a `World` is in one dimension. The blocks, actors and
//! block timers it can reach are that dimension's, so it is right without
//! asking which one it is. Only what is in this module holds two worlds.
//!
//! - [`within`] runs code in another dimension. The *server-wide* state (the
//!   clock, the rules, the registries; `scope.rs` lists it) moves there with
//!   it, so `&mut World` functions work in every dimension.
//! - [`ActorRef`] names an actor outside its world. An `Entity` alone does
//!   not: two worlds hand out equal ones.
//! - [`broadcast`] reaches every player, wherever it is. A query reaches the
//!   players of one dimension.
//! - [`travel`] takes an actor from one dimension to another, and [`portal`]
//!   is a way there.
//! - Between ticks the *home* world is the current one: the Overworld, or the
//!   one dimension of a server configured to run only that.

mod online;
pub mod portal;
mod rules;
mod scope;
pub mod travel;
mod worlds;

#[cfg(test)]
mod bench;
#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod scope_tests;
#[cfg(test)]
mod tests;

use std::fmt;
use std::str::FromStr;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityRef;

pub use online::OnlinePlayers;
pub use rules::{
    AnchorRule, BedRule, DimensionRules, FireRule, LavaRule, NETHER_SCALE, WaterRule, build_range,
    rules,
};
pub use worlds::{
    Everyone, ParkedWorlds, at_home, awake, broadcast, each_world, home, is_home, opened, runs,
    within, worlds,
};
pub(crate) use worlds::{Home, enter};

/// A dimension. As a resource it says which one a world is.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dimension {
    #[default]
    Overworld,
    Nether,
    TheEnd,
}

impl Dimension {
    pub const ALL: [Self; 3] = [Self::Overworld, Self::Nether, Self::TheEnd];

    /// The dimension `world` is. A world without one (a tool's or a unit
    /// test's) is the Overworld.
    pub fn of(world: &World) -> Self {
        world.get_resource::<Self>().copied().unwrap_or_default()
    }

    /// The id in packets and storage keys.
    pub const fn wire(self) -> i32 {
        match self {
            Self::Overworld => 0,
            Self::Nether => 1,
            Self::TheEnd => 2,
        }
    }

    /// Blocks of the Overworld to one of this dimension, on x and z.
    pub const fn scale(self) -> f64 {
        match self {
            Self::Nether => NETHER_SCALE as f64,
            Self::Overworld | Self::TheEnd => 1.0,
        }
    }

    /// The name `/execute in` takes.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Overworld => "overworld",
            Self::Nether => "nether",
            Self::TheEnd => "the_end",
        }
    }
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Not the id or the name of a dimension.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no dimension: 0 is the Overworld, 1 the Nether, 2 the End")]
pub struct UnknownDimension(String);

impl TryFrom<i32> for Dimension {
    type Error = UnknownDimension;

    fn try_from(wire: i32) -> Result<Self, UnknownDimension> {
        Self::ALL
            .into_iter()
            .find(|dimension| dimension.wire() == wire)
            .ok_or_else(|| UnknownDimension(wire.to_string()))
    }
}

impl FromStr for Dimension {
    type Err = UnknownDimension;

    fn from_str(name: &str) -> Result<Self, UnknownDimension> {
        Self::ALL
            .into_iter()
            .find(|dimension| dimension.name() == name)
            .ok_or_else(|| UnknownDimension(name.to_owned()))
    }
}

/// An actor and the dimension it is in: what server-wide state holds in place
/// of an `Entity`. A player that changes dimension or joins again is another
/// actor; its session and its unique id stay ([`OnlinePlayers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActorRef {
    dimension: Dimension,
    entity: Entity,
}

impl ActorRef {
    /// `entity` of `world`.
    pub fn of(world: &World, entity: Entity) -> Self {
        Self::new(Dimension::of(world), entity)
    }

    pub const fn new(dimension: Dimension, entity: Entity) -> Self {
        Self { dimension, entity }
    }

    pub const fn dimension(self) -> Dimension {
        self.dimension
    }

    /// The actor in its own dimension's world, for code that runs there.
    /// Anywhere else it is another actor's: ask [`Self::entity_in`].
    pub const fn entity(self) -> Entity {
        self.entity
    }

    /// The actor's entity, if `world` is its dimension.
    pub fn entity_in(self, world: &World) -> Option<Entity> {
        (Dimension::of(world) == self.dimension).then_some(self.entity)
    }

    /// The world the actor is or was in, for reading components.
    pub fn world(self, world: &World) -> Option<&World> {
        worlds(world).find(|world| Dimension::of(world) == self.dimension)
    }

    /// The actor's components, wherever it is; `None` when it is gone.
    pub fn get(self, world: &World) -> Option<EntityRef<'_>> {
        self.world(world)?.get_entity(self.entity).ok()
    }

    /// The actor's components to change, wherever it is; `None` when it is
    /// gone. Its world does not become the current one, so a hook of these
    /// components finds nothing server-wide.
    pub fn get_mut(self, world: &mut World) -> Option<EntityWorldMut<'_>> {
        worlds::world_mut(world, self.dimension)?
            .get_entity_mut(self.entity)
            .ok()
    }

    /// Runs `f` in the actor's dimension ([`within`]); `None` when the actor
    /// is gone.
    pub fn within<R>(
        self,
        world: &mut World,
        f: impl FnOnce(&mut World, Entity) -> R,
    ) -> Option<R> {
        self.get(world)?;
        within(world, self.dimension, |world| f(world, self.entity))
    }
}
