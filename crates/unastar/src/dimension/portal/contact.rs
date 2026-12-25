//! Waiting in a portal (Q6).
//!
//! A survival or adventure player waits [`WAIT`] ticks, a creative one none, a
//! spectator goes nowhere. Outside the portal the wait runs down four times as
//! fast. A player that came out of a portal, or that appears in one, has to be
//! out of it for [`COOLDOWN`] ticks before one takes it again.
//!
//! A player that rides counts as outside: BDS sends neither a boat with a pig
//! in it nor the pig (Q7); with a player in it nobody has looked.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::link::Passage;
use super::{axis_of, frame, is_portal, leads_to};
use crate::dimension::travel::{self, Arrival};
use crate::entity::components::{GameMode, Rotation};
use crate::entity::riding;
use crate::entity::systems::BlockSource;

/// Ticks a survival player waits.
pub const WAIT: u32 = 80;
/// How many ticks of waiting one tick outside takes back.
const RUNS_DOWN: u32 = 4;
/// Ticks outside of any portal before one works again.
pub const COOLDOWN: u32 = 10;

/// A player and portals.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortalWait {
    /// Ticks it has waited.
    waited: u32,
    /// Ticks it still has to be outside.
    cooldown: u32,
}

/// The tick of a living `player` with its feet at `feet`; `portal` is a portal
/// block its box reaches into.
pub(crate) fn tick(world: &mut World, player: Entity, feet: DVec3, portal: Option<IVec3>) {
    let portal = portal.filter(|_| riding::mount_of(world, player).is_none());
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    let Some(mut wait) = world.get_mut::<PortalWait>(player) else {
        // New in this world: a portal it stands in brought it here.
        let cooldown = if portal.is_some() { COOLDOWN } else { 0 };
        world.entity_mut(player).insert(PortalWait {
            waited: 0,
            cooldown,
        });
        return;
    };
    let Some(portal) = portal else {
        if wait.waited > 0 || wait.cooldown > 0 {
            wait.waited = wait.waited.saturating_sub(RUNS_DOWN);
            wait.cooldown = wait.cooldown.saturating_sub(1);
        }
        return;
    };
    if wait.cooldown > 0 {
        wait.cooldown = COOLDOWN;
        return;
    }
    let needed = match mode {
        GameMode::Spectator => return,
        GameMode::Creative => 1,
        GameMode::Survival | GameMode::Adventure => WAIT,
    };
    wait.waited = (wait.waited + 1).min(needed);
    if wait.waited < needed {
        return;
    }
    let Some(to) = leads_to(world) else {
        return;
    };
    let Some(passage) = passage(world, player, feet, portal) else {
        return;
    };
    if travel::begin(world, player, to, Arrival::NetherPortal(passage)).is_ok()
        && let Some(mut wait) = world.get_mut::<PortalWait>(player)
    {
        // If the other side does not load, it has to step out first.
        *wait = PortalWait {
            waited: 0,
            cooldown: COOLDOWN,
        };
    }
}

/// How `player`, or any other actor, goes into the portal whose block is at `cell`.
pub(super) fn passage(world: &World, player: Entity, feet: DVec3, cell: IVec3) -> Option<Passage> {
    let axis = axis_of(world.block_at(cell)?);
    let along = axis.along();
    let portal = |cell| world.block_at(cell).is_some_and(is_portal);
    let steps = |step: IVec3| {
        (1..*frame::WIDTHS.end())
            .take_while(|&far| portal(cell + step * far))
            .count() as i32
    };
    let before = steps(-along);
    let width = before + 1 + steps(along);
    let from = (feet - (cell - along * before).as_dvec3()).dot(along.as_dvec3());
    let look = world.get::<Rotation>(player).copied().unwrap_or_default();
    Some(Passage {
        feet,
        axis,
        share: (from / f64::from(width)).clamp(0.0, 1.0),
        yaw: look.yaw,
        pitch: look.pitch,
    })
}
