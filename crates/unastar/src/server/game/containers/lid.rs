//! The opening lid of a shulker box pushes what lies or stands before it, and carries a
//! player for as long as it is open.
//!
//! Measured on players (BDS 1.26.51, `shulker_box_up` and `shulker_box_side` of
//! `tools/movement-diff/corpus-moved.json`): the lid moves half a block in [`TICKS`]
//! ticks, fast at first, and takes along whatever collides with blocks, as far as there
//! is room. It goes back by the same steps, and is solid all the while. That it takes
//! other actors along by the same steps is not measured; they do not stand on it.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::BlockContainers;
use crate::entity::components::{PhysicsBody, Player, Position};
use crate::entity::player_life::authority::{movable_players, move_player};
use crate::entity::solid::{room, way_out};
use crate::registry::collision::Aabb;
use crate::server::game::placement::face_offset;

const TICKS: u8 = 20;
/// How far an open lid stands out.
const HEIGHT: f64 = 0.5;

/// A lid that is not shut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lid {
    /// How many ticks it is open by: [`TICKS`] when it is wide open.
    ticks: u8,
    opens: bool,
}

/// The lids that are not shut, by their box.
#[derive(Debug, Default)]
pub(super) struct Lids(HashMap<IVec3, Lid>);

impl Lids {
    /// The lid of the box at `pos` opens, or shuts.
    pub(super) fn turn(&mut self, pos: IVec3, opens: bool) {
        if opens {
            let shut = Lid { ticks: 0, opens };
            self.0.entry(pos).or_insert(shut).opens = true;
        } else if let Some(lid) = self.0.get_mut(&pos) {
            lid.opens = false;
        }
    }

    /// What the lids fill, of the boxes that look to where `facing` says. A box that is
    /// gone has none.
    pub(super) fn solids(&self, facing: impl Fn(IVec3) -> Option<IVec3>) -> Vec<Aabb> {
        let lids = self.0.iter();
        lids.filter_map(|(pos, lid)| Some(filled(*pos, facing(*pos)?, lid.ticks)))
            .collect()
    }
}

/// How far a lid stands out `ticks` after it began to open.
fn stands_out(ticks: u8) -> f64 {
    let left = 1.0 - f64::from(ticks) / f64::from(TICKS);
    HEIGHT * (1.0 - left * left * left)
}

/// What the lid of the box at `pos` fills `ticks` after it began to open to
/// `step`, beyond the box.
fn filled(pos: IVec3, step: IVec3, ticks: u8) -> Aabb {
    let out = step.as_dvec3() * stands_out(ticks);
    let block = Aabb::new(pos.as_dvec3(), (pos + IVec3::ONE).as_dvec3());
    // The box itself without all but its front face.
    let back = step.as_dvec3();
    Aabb::new(
        block.min + back.max(DVec3::ZERO) + out.min(DVec3::ZERO),
        block.max + back.min(DVec3::ZERO) + out.max(DVec3::ZERO),
    )
}

/// Open and shut the lids a tick further.
pub(super) fn tick(world: &mut World) {
    let mut containers = world.resource_mut::<BlockContainers>();
    if containers.lids.0.is_empty() {
        return;
    }
    let BlockContainers { lids, live, .. } = &mut *containers;
    let mut opened = Vec::new();
    lids.0.retain(|pos, lid| {
        let Some(step) = live.get(pos).and_then(|of| face_offset(of.facing)) else {
            return false;
        };
        if lid.opens && lid.ticks < TICKS {
            lid.ticks += 1;
            opened.push((filled(*pos, step, lid.ticks), step));
        } else if !lid.opens {
            lid.ticks = lid.ticks.saturating_sub(1);
        }
        lid.opens || lid.ticks > 0
    });
    let lids = opened;
    if lids.is_empty() {
        return;
    }
    let out_of_lid = |body: &Aabb| {
        let (lid, step) = lids.iter().find(|(lid, _)| lid.intersects(body))?;
        Some(way_out(body, lid, step.as_dvec3()))
    };
    for (player, body) in movable_players(world) {
        if let Some(way) = out_of_lid(&body) {
            move_player(world, player, way, None);
        }
    }
    let mut bodies = world.query_filtered::<(Entity, &Position, &PhysicsBody), Without<Player>>();
    let pushed: Vec<(Entity, Aabb, DVec3)> = bodies
        .iter(world)
        .filter(|(_, _, body)| body.collides)
        .filter_map(|(entity, position, body)| {
            let body = Aabb::from_feet(position.0, body.width, body.height);
            Some((entity, body, out_of_lid(&body)?))
        })
        .collect();
    for (entity, body, way) in pushed {
        let moved = room(world, body, way, &[], false);
        if let Some(mut position) = world.get_mut::<Position>(entity) {
            position.0 += moved;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps BDS 1.26.51 lifts a player on a box by, and pushes one a tenth of a block
    /// before it: `shulker_box_up` and `shulker_box_side`, in both recorded sessions.
    #[test]
    fn a_lid_opens_as_recorded() {
        let up = [0.0713, 0.0642, 0.0574, 0.0511, 0.0451, 0.0394, 0.0342];
        for (tick, step) in (1..).zip(up) {
            let ours = stands_out(tick) - stands_out(tick - 1);
            assert!(
                (ours - step).abs() < 1.0e-4,
                "tick {tick}: {ours}, BDS {step}"
            );
        }
        assert_eq!(stands_out(TICKS), HEIGHT);
        // It goes back by the same.
        for (tick, height) in [(18, 0.4995), (15, 0.4922), (13, 0.4786), (7, 0.3627)] {
            assert!((stands_out(tick) - height).abs() < 1.0e-4, "tick {tick}");
        }
        let feet = DVec3::new(0.5, 100.0, 3.4);
        let mut body = Aabb::from_feet(feet, 0.6, 1.8);
        let mut steps = Vec::new();
        for tick in 1..=3 {
            let lid = filled(IVec3::new(0, 100, 2), IVec3::Z, tick);
            let way = way_out(&body, &lid, DVec3::Z);
            steps.push(way.z);
            body = body.offset(way);
        }
        for (ours, bds) in steps.iter().zip([0.0, 0.0355, 0.0574]) {
            assert!((ours - bds).abs() < 1.0e-4, "{steps:?}");
        }
    }
}
