//! Actors moved by pistons, as BDS 1.26.51 moves them (measured with
//! `tools/bds-sweep/pistons.py`, `data/measured/pistons/pistons_entities.json`
//! and `pistons_riding.json`; replayed in `redstone/tests.rs` from the
//! measured actor positions).
//!
//! A move takes two ticks (the head at half and then full extension). In
//! each tick an actor is moved along the move's direction by:
//!
//! - **Pushing**: an actor whose box overlaps a pusher is moved until its
//!   back face meets the pusher's front face. The head pushes in both ticks
//!   (from its half-way box, then its full box); the blocks it moves push
//!   only in the second tick, from where they land. So an actor just in
//!   front of a pushed block does not move in the first tick and jumps the
//!   whole way in the second.
//! - **Carrying** (sideways moves): in the first tick an actor standing on
//!   the head (at half-way) or on a moving block (anywhere from where it
//!   started to half-way) is carried half a block once for every one of them
//!   under it, so an armour stand over the head and a pushed block, or over
//!   two pushed blocks, moves a whole block; a block a sticky piston pulls
//!   back carries a whole block in that tick. In the second tick an actor
//!   still standing on the move is carried half a block once. A rider that
//!   lands off the moving blocks falls (they hold up only what is over where
//!   they were), and the second tick's push sends it out of the landed block.
//!
//! Several pushers moving one actor: it takes the farthest push.
//!
//! Two blocks do otherwise, measured on players (`tools/movement-diff/corpus-moved.json`,
//! where BDS moves its own copy of the player by the rules above): **slime** throws what
//! it pushes on at a block a tick, and **honey** pushes only out of its own
//! shape, takes what stands on it half a block along in all, and holds it up meanwhile;
//! pulled back, it leaves it where it is. A player inside a block that is pulled back, in
//! the hole it fell into as the block came, goes along like one on top of it
//! (`carry_stone_sticky`); whether others do is not measured.
//!
//! Between two ticks of a move its head is solid to a player where it is, and a block
//! where it lands ([`Motion::solids`]).
//!
//! Some do otherwise (`data/measured/mobs/pushed.json`): a bat and an NPC take the
//! shortest way out of a pusher, to a side too ([`squeezed`]); what sticks in a block is
//! moved clear of it first ([`way_out`]), and goes along with one that is moved under it
//! ([`stuck_along`]); a cushion breaks where a pusher touches it
//! ([`touched`]); a shulker jumps when the head comes into its cell
//! ([`ActorPush::head`], `mob::life::shulker`).

use glam::{DVec3, IVec3};

use crate::registry::collision::Aabb;

/// How close an actor's bottom must be to a carrier's top to stand on it.
const STANDING: f64 = 1e-4;
/// How much narrower than a block honey is on each side.
const HONEY_INSET: f64 = 0.0625;

/// What a moved block does to actors beside what every block does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Touch {
    Plain,
    Slime,
    Honey,
}

/// A box of a move, and what it is of.
type Part = (Aabb, Touch);

/// What one piston move does to actors in one tick.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ActorPush {
    /// The move's direction (a unit axis).
    pub dir: IVec3,
    /// The cell the head comes into, in the first tick alone.
    pub head: Option<IVec3>,
    /// Boxes that push what they overlap out ahead of them.
    pub pushers: Vec<Part>,
    /// Boxes that carry what stands on them `carry` (each, or once in all
    /// with `carry_once`).
    pub carriers: Vec<Part>,
    pub carry: f64,
    pub carry_once: bool,
}

/// One piston move as actors feel it.
#[derive(Debug, Clone)]
pub(crate) struct Motion {
    /// The tick the move started (its first tick).
    pub start: u64,
    pub dir: IVec3,
    /// Where the head ends (an extension).
    pub head: Option<IVec3>,
    /// Where the moved blocks land.
    pub blocks: Vec<(IVec3, Touch)>,
}

/// The box of a block landing at `dest` moving along `dir`, `progress` of
/// the way there.
fn moving_box(dest: IVec3, dir: IVec3, progress: f64) -> Aabb {
    let min = dest.as_dvec3() - dir.as_dvec3() * (1.0 - progress);
    Aabb::new(min, min + DVec3::ONE)
}

/// The space a block landing at `dest` sweeps from `from` to `to` of the
/// way there.
fn swept_box(dest: IVec3, dir: IVec3, from: f64, to: f64) -> Aabb {
    let (a, b) = (moving_box(dest, dir, from), moving_box(dest, dir, to));
    Aabb::new(a.min.min(b.min), a.max.max(b.max))
}

impl Motion {
    /// What the move does to actors at `now`, if it is one of its two ticks.
    pub(crate) fn push(&self, now: u64) -> Option<ActorPush> {
        let first = match now.checked_sub(self.start)? {
            0 => true,
            1 => false,
            _ => return None,
        };
        let progress = if first { 0.5 } else { 1.0 };
        let mut pushers: Vec<Part> = self
            .head
            .iter()
            .map(|head| (moving_box(*head, self.dir, progress), Touch::Plain))
            .collect();
        let mut carriers = Vec::new();
        let sideways = self.dir.y == 0;
        if first {
            if sideways {
                let head = self.head.iter();
                carriers.extend(head.map(|at| (moving_box(*at, self.dir, 0.5), Touch::Plain)));
                carriers.extend(
                    self.blocks
                        .iter()
                        .map(|(at, touch)| (swept_box(*at, self.dir, 0.0, 0.5), *touch)),
                );
            }
        } else {
            pushers.extend(self.blocks.iter().map(|(at, touch)| {
                let pusher = shape(moving_box(*at, self.dir, 1.0), *touch);
                (pusher, *touch)
            }));
            if sideways {
                let head = self.head.iter().map(|at| (*at, Touch::Plain));
                carriers.extend(
                    head.chain(self.blocks.iter().copied())
                        .map(|(at, touch)| (swept_box(at, self.dir, 0.5, 1.0), touch)),
                );
            }
        }
        // A pull (no head) carries a whole block in its first tick.
        let carry = if first && self.head.is_none() {
            1.0
        } else {
            0.5
        };
        Some(ActorPush {
            dir: self.dir,
            head: self.head.filter(|_| first),
            pushers,
            carriers,
            carry,
            carry_once: !first,
        })
    }
}

/// Where a block that is `touch` pushes or stands, of the cell `cell`.
fn shape(mut cell: Aabb, touch: Touch) -> Aabb {
    if touch == Touch::Honey {
        cell.min += DVec3::new(HONEY_INSET, 0.0, HONEY_INSET);
        cell.max -= DVec3::new(HONEY_INSET, 0.0, HONEY_INSET);
    }
    cell
}

impl Motion {
    /// What a player stands on and runs into of the move after its tick `now`, and
    /// whether only the top of it is solid. BDS 1.26.51 keeps one on a head half way up
    /// (`up_head_sticky`) and before one half way out (`walk_side_head`), and one on a
    /// stone that was pushed up (`up_stone_*`), which is no block of the world yet; a
    /// block under way holds nobody (`carry_stone_*`) but honey (`carry_honey_*`).
    pub(crate) fn solids(&self, now: u64) -> Vec<(Aabb, bool)> {
        let first = match now.checked_sub(self.start) {
            Some(0) => true,
            Some(1) => false,
            _ => return Vec::new(),
        };
        let mut solids = Vec::new();
        if first {
            let head = self.head.iter();
            solids.extend(head.map(|at| (moving_box(*at, self.dir, 0.5), false)));
        }
        for (at, touch) in &self.blocks {
            if !first {
                solids.push((shape(moving_box(*at, self.dir, 1.0), *touch), false));
            }
            if *touch == Touch::Honey {
                solids.push((swept_box(*at, self.dir, 0.0, 1.0), true));
            }
        }
        solids
    }
}

fn overlaps(a: &Aabb, b: &Aabb) -> bool {
    a.min.x < b.max.x
        && a.max.x > b.min.x
        && a.min.y < b.max.y
        && a.max.y > b.min.y
        && a.min.z < b.max.z
        && a.max.z > b.min.z
}

fn stands_on(actor: &Aabb, carrier: &Aabb) -> bool {
    (actor.min.y - carrier.max.y).abs() < STANDING
        && actor.min.x < carrier.max.x
        && actor.max.x > carrier.min.x
        && actor.min.z < carrier.max.z
        && actor.max.z > carrier.min.z
}

/// How far `push` moves an actor with box `actor`, which is a `player` or not.
fn displacement(actor: &Aabb, push: &ActorPush, player: bool) -> DVec3 {
    let dir = push.dir.as_dvec3();
    let pulls = push.pushers.is_empty();
    let inside = |(carrier, touch): &Part| {
        player && pulls && *touch != Touch::Honey && overlaps(actor, carrier)
    };
    let under: Vec<Touch> = push
        .carriers
        .iter()
        .filter(|part| stands_on(actor, &part.0) || inside(part))
        .map(|(_, touch)| *touch)
        .collect();
    let carried = if under.contains(&Touch::Honey) {
        // Once, in the first of the two ticks, and not on a pull (`carry_honey_sticky`).
        if push.carry_once || pulls { 0.0 } else { 0.5 }
    } else if push.carry_once {
        under.len().min(1) as f64 * push.carry
    } else {
        under.len() as f64 * push.carry
    };
    // Along `dir`: the actor's back face and each pusher's front face.
    let back = if dir.element_sum() > 0.0 {
        actor.min.dot(dir)
    } else {
        actor.max.dot(dir)
    };
    let pushed = push
        .pushers
        .iter()
        .filter(|(pusher, _)| overlaps(actor, pusher))
        .map(|(pusher, _)| {
            let front = if dir.element_sum() > 0.0 {
                pusher.max.dot(dir)
            } else {
                pusher.min.dot(dir)
            };
            (front - back).max(0.0)
        })
        .fold(0.0, f64::max);
    dir * (carried + pushed)
}

/// Whether one of `pushes` pushes at an actor with box `actor`.
pub(crate) fn touched(actor: &Aabb, pushes: &[ActorPush]) -> bool {
    let mut pushers = pushes.iter().flat_map(|push| &push.pushers);
    pushers.any(|(pusher, _)| overlaps(actor, pusher))
}

/// The shortest way to a side by which `actor` gets clear of all of `boxes`, or nothing
/// when it touches none of them.
fn aside(actor: &Aabb, boxes: &[&Aabb], sides: &[DVec3]) -> DVec3 {
    let way = |side: &DVec3| {
        let far = |of: &Aabb| of.min.dot(*side).max(of.max.dot(*side));
        let near = actor.min.dot(*side).min(actor.max.dot(*side));
        let steps = boxes.iter().map(|other| far(other) - near);
        *side * steps.fold(0.0, f64::max)
    };
    let ways = sides.iter().map(way);
    ways.min_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .unwrap_or_default()
}

const LEVEL: [DVec3; 4] = [DVec3::X, DVec3::NEG_X, DVec3::Z, DVec3::NEG_Z];

/// [`moved`] for a bat and an NPC: ahead, or level to a side of the move when that is
/// the shorter way out. Up and down to a side were not measured, and are not taken.
pub(crate) fn squeezed(actor: &Aabb, pushes: &[ActorPush]) -> DVec3 {
    pushes.iter().fold(DVec3::ZERO, |total, push| {
        let actor = actor.offset(total);
        let ahead = displacement(&actor, push, false);
        let pushers: Vec<&Aabb> = push
            .pushers
            .iter()
            .map(|(pusher, _)| pusher)
            .filter(|pusher| overlaps(&actor, pusher))
            .collect();
        if pushers.is_empty() {
            return total + ahead;
        }
        let dir = push.dir.as_dvec3();
        let sides: Vec<DVec3> = LEVEL
            .into_iter()
            .filter(|side| side.dot(dir) == 0.0)
            .collect();
        let aside = aside(&actor, &pushers, &sides);
        let shorter = aside.length_squared() < ahead.length_squared();
        total + if shorter { aside } else { ahead }
    })
}

/// The shortest level way out of `block` for an actor with box `actor` that is in it.
pub(crate) fn way_out(actor: &Aabb, block: &Aabb) -> DVec3 {
    if overlaps(actor, block) {
        aside(actor, &[block], &LEVEL)
    } else {
        DVec3::ZERO
    }
}

/// How far the moves `pushes` of one tick move an actor with box `actor`,
/// one after the other (each from where the last left it).
pub(crate) fn moved(actor: &Aabb, pushes: &[ActorPush]) -> DVec3 {
    pushes.iter().fold(DVec3::ZERO, |total, push| {
        total + displacement(&actor.offset(total), push, false)
    })
}

/// How far the moves `pushes` of one tick take what sticks at `at` in the top of a block
/// along with it. BDS 1.26.51 (`data/measured/contraptions.json`, `a trident in a pushed
/// block`, 56 throws) carries it as anybody who stands there, with two differences: the
/// point it sticks at counts and not its box, and a move east or south carries it in the
/// first tick alone. So it goes a block or a half one east and south, a block or one and
/// a half west and north. A pull is not measured.
pub(crate) fn stuck_along(at: DVec3, pushes: &[ActorPush]) -> DVec3 {
    pushes.iter().fold(DVec3::ZERO, |total, push| {
        if push.carry_once && push.dir.element_sum() > 0 {
            return total;
        }
        let point = Aabb::from_feet(at + total, 0.0, 0.0);
        total + displacement(&point, push, false)
    })
}

/// [`moved`] of a player, and how fast it goes on if slime pushes it out of itself: a
/// block a tick along the move, whatever its speed was before, along the move or not.
pub(crate) fn player_moved(player: &Aabb, pushes: &[ActorPush]) -> (DVec3, Option<DVec3>) {
    let mut thrown = None;
    let mut total = DVec3::ZERO;
    for push in pushes {
        let aabb = player.offset(total);
        let slime = |(pusher, touch): &Part| *touch == Touch::Slime && overlaps(&aabb, pusher);
        if push.pushers.iter().any(slime) {
            thrown = Some(push.dir.as_dvec3());
        }
        total += displacement(&aabb, push, true);
    }
    (total, thrown)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far each tick of the move moves a player with its feet at `feet`, and how fast
    /// slime throws it. The piston stands at z 1 and pushes south, or at y 98 or 99 and
    /// pushes up.
    fn pushed(motion: &Motion, mut feet: DVec3) -> Vec<(DVec3, Option<DVec3>)> {
        (0..2)
            .map(|tick| {
                let player = Aabb::from_feet(feet, 0.6, 1.8);
                let pushes: Vec<ActorPush> = motion.push(tick).into_iter().collect();
                let (way, thrown) = player_moved(&player, &pushes);
                feet += way;
                (way, thrown)
            })
            .collect()
    }

    /// The steps BDS 1.26.51 moves a player by (`corpus-moved.json`, `side_*`, `up_*` and
    /// `carry_honey_*`; what is carried on stone meets the floor, which is not here).
    #[test]
    fn players_are_moved_as_recorded() {
        let south = |cell: i32, block: Option<Touch>| Motion {
            start: 0,
            dir: IVec3::Z,
            head: Some(IVec3::new(0, 100, 2)),
            blocks: block
                .map(|touch| (IVec3::new(0, 100, cell), touch))
                .into_iter()
                .collect(),
        };
        let up = |head: i32, block: Option<Touch>| Motion {
            start: 0,
            dir: IVec3::Y,
            head: Some(IVec3::new(0, head, 3)),
            blocks: block
                .map(|touch| (IVec3::new(0, 100, 3), touch))
                .into_iter()
                .collect(),
        };
        let on_honey = Motion {
            start: 0,
            dir: IVec3::Z,
            head: Some(IVec3::new(0, 99, 3)),
            blocks: vec![(IVec3::new(0, 99, 4), Touch::Honey)],
        };
        let pulled_honey = Motion {
            start: 0,
            dir: -IVec3::Z,
            head: None,
            blocks: vec![(IVec3::new(0, 99, 3), Touch::Honey)],
        };
        let at = |z: f64| DVec3::new(0.5, 100.0, z);
        let (z, y) = (DVec3::Z, DVec3::Y);
        for (name, motion, feet, steps, speed) in [
            (
                "side_head_in",
                south(3, None),
                at(2.5),
                [z * 0.3, z * 0.5],
                None,
            ),
            (
                "side_head_edge",
                south(3, None),
                at(3.2),
                [z * 0.0, z * 0.1],
                None,
            ),
            (
                "side_stone_in",
                south(3, Some(Touch::Plain)),
                at(3.5),
                [z * 0.0, z * 0.8],
                None,
            ),
            (
                "side_honey_in",
                south(3, Some(Touch::Honey)),
                at(3.5),
                [z * 0.0, z * 0.7375],
                None,
            ),
            (
                "side_honey_edge",
                south(3, Some(Touch::Honey)),
                at(4.2),
                [z * 0.0, z * 0.0375],
                None,
            ),
            (
                "side_slime_in",
                south(3, Some(Touch::Slime)),
                at(3.5),
                [z * 0.0, z * 0.8],
                Some(z),
            ),
            (
                "side_slime_edge",
                south(3, Some(Touch::Slime)),
                at(4.2),
                [z * 0.0, z * 0.1],
                Some(z),
            ),
            ("up_head", up(100, None), at(3.5), [y * 0.5, y * 0.5], None),
            (
                "up_stone",
                up(99, Some(Touch::Plain)),
                at(3.5),
                [y * 0.0, y],
                None,
            ),
            (
                "up_slime",
                up(99, Some(Touch::Slime)),
                at(3.5),
                [y * 0.0, y],
                Some(y),
            ),
            ("carry_honey", on_honey, at(3.5), [z * 0.5, z * 0.0], None),
            (
                "carry_honey_sticky, pulled",
                pulled_honey,
                at(4.0),
                [z * 0.0, z * 0.0],
                None,
            ),
        ] {
            let ours = pushed(&motion, feet);
            for (tick, step) in steps.into_iter().enumerate() {
                assert!((ours[tick].0 - step).length() < 1e-9, "{name}: {ours:?}");
            }
            assert_eq!(ours[1].1, speed, "{name}");
        }
    }
}
