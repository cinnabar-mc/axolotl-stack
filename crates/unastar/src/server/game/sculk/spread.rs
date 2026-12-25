//! How a catalyst's charge spreads: cursors wander over sculk and veins, turn
//! the ground under a vein into sculk for a point each, cover what is around it
//! with veins, and now and then spend ten on a sensor or a shrieker.
//!
//! The rules and numbers are Java Edition's, not measured on BDS. The world
//! generators grow their patches the same way with other numbers. Two things
//! are left out: veins and growths do not go into water, and charge in a chunk
//! that unloads, or whose catalyst breaks, is lost.

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};

use super::{Block, Sculk, SculkKind};
use crate::entity::EntityRandom;
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_update::support::{Face, full_face_holds, multiface_bits};
use crate::server::game::blocks::set_block;
use crate::server::game::redstone::kinds::FACES;
use crate::server::game::vibration;
use crate::world::chunk::blocks;

/// Cursors of one catalyst, and the charge of one; more is lost or split.
const MOST_CURSORS: usize = 32;
const MOST_CHARGE: i32 = 1000;
/// Cursors moved in a tick, of all catalysts; the others wait. A bound of ours.
const MOVES_PER_TICK: usize = 256;

/// What a sensor or shrieker costs, and how far from the catalyst they begin.
const GROWTH_COST: i32 = 10;
const NO_GROWTH_RADIUS: i32 = 4;
/// The distance at which a point of charge fades fastest.
const FADES_FASTEST: f32 = 24.0;
/// One move in this many on sculk spends or loses charge, and one in this many
/// of those that cannot spend loses some.
const SPENDS: i32 = 10;
const FADES: i32 = 5;
/// One growth in this many is a shrieker.
const SHRIEKERS: i32 = 11;
/// Growths allowed in the 9 x 3 x 9 blocks over a place for another.
const MOST_GROWTHS: usize = 2;

/// Blocks sculk grows into (Java Edition's `sculk_replaceable` tag by Bedrock
/// names).
const REPLACEABLE: [BlockId; 48] = [
    BlockId::STONE,
    BlockId::GRANITE,
    BlockId::DIORITE,
    BlockId::ANDESITE,
    BlockId::TUFF,
    BlockId::DEEPSLATE,
    BlockId::DIRT,
    BlockId::COARSE_DIRT,
    BlockId::GRASS_BLOCK,
    BlockId::PODZOL,
    BlockId::MYCELIUM,
    BlockId::DIRT_WITH_ROOTS,
    BlockId::MOSS_BLOCK,
    BlockId::PALE_MOSS_BLOCK,
    BlockId::MUD,
    BlockId::MUDDY_MANGROVE_ROOTS,
    BlockId::HARDENED_CLAY,
    BlockId::WHITE_TERRACOTTA,
    BlockId::ORANGE_TERRACOTTA,
    BlockId::MAGENTA_TERRACOTTA,
    BlockId::LIGHT_BLUE_TERRACOTTA,
    BlockId::YELLOW_TERRACOTTA,
    BlockId::LIME_TERRACOTTA,
    BlockId::PINK_TERRACOTTA,
    BlockId::GRAY_TERRACOTTA,
    BlockId::LIGHT_GRAY_TERRACOTTA,
    BlockId::CYAN_TERRACOTTA,
    BlockId::PURPLE_TERRACOTTA,
    BlockId::BLUE_TERRACOTTA,
    BlockId::BROWN_TERRACOTTA,
    BlockId::GREEN_TERRACOTTA,
    BlockId::RED_TERRACOTTA,
    BlockId::BLACK_TERRACOTTA,
    BlockId::CRIMSON_NYLIUM,
    BlockId::WARPED_NYLIUM,
    BlockId::NETHERRACK,
    BlockId::BASALT,
    BlockId::BLACKSTONE,
    BlockId::SAND,
    BlockId::RED_SAND,
    BlockId::GRAVEL,
    BlockId::SOUL_SAND,
    BlockId::SOUL_SOIL,
    BlockId::CALCITE,
    BlockId::SMOOTH_BASALT,
    BlockId::CLAY,
    BlockId::DRIPSTONE_BLOCK,
    BlockId::END_STONE,
];
/// The rest of the tag: its sandstones.
const SANDSTONES: [BlockId; 2] = [BlockId::SANDSTONE, BlockId::RED_SANDSTONE];

/// A share of a catalyst's charge on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cursor {
    pos: IVec3,
    charge: i32,
    /// Moves it keeps its charge away from sculk.
    keeps: i32,
    /// Ticks until its next move.
    waits: i32,
    /// The faces of the sculk it was last on; `None` before the first.
    faces: Option<i32>,
}

/// Add `experience` at `at` to a catalyst's `cursors`.
pub(super) fn charge(cursors: &mut Vec<Cursor>, at: IVec3, experience: u32) {
    let mut left = i32::try_from(experience).unwrap_or(i32::MAX);
    while left > 0 && cursors.len() < MOST_CURSORS {
        let charge = left.min(MOST_CHARGE);
        left -= charge;
        cursors.push(Cursor {
            pos: at,
            charge,
            keeps: 1,
            waits: 0,
            faces: None,
        });
    }
}

/// Move the cursors of this tick.
pub(super) fn tick(world: &mut World) {
    let mut charges = std::mem::take(&mut world.resource_mut::<Sculk>().charges);
    if charges.is_empty() {
        return;
    }
    let vein = super::registry(world)
        .and_then(|registry| registry.get(BlockId::SCULK_VEIN.0).cloned())
        .and_then(|entry| {
            let (property, faces) = multiface_bits(&entry)?;
            Some((entry, property, faces))
        });
    let Some((vein, property, faces)) = vein else {
        return;
    };
    let seed = world.resource_mut::<EntityRandom>().0.r#gen::<u64>();
    let mut moves = MOVES_PER_TICK;
    charges.retain(|&origin, cursors| {
        let origin = IVec3::from_array(origin);
        let stands =
            Block::at(world, origin).is_some_and(|block| block.kind == SculkKind::Catalyst);
        if !stands {
            return false;
        }
        if moves < cursors.len() {
            return true;
        }
        moves -= cursors.len();
        let place = origin.x ^ origin.y.rotate_left(10) ^ origin.z.rotate_left(20);
        let mut patch = Patch {
            world: &mut *world,
            origin,
            vein: &vein,
            property,
            faces,
            rng: StdRng::seed_from_u64(seed ^ u64::from(place.unsigned_abs())),
        };
        patch.spread(cursors);
        !cursors.is_empty()
    });
    world.resource_mut::<Sculk>().charges = charges;
}

/// What a cursor stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    Sculk,
    /// A vein with these faces.
    Vein(i32),
    Other,
}

/// The spreading of one catalyst in one tick.
struct Patch<'a> {
    world: &'a mut World,
    origin: IVec3,
    vein: &'a BlockEntry,
    /// The vein's property and its bit for each face.
    property: &'static str,
    faces: &'static [(Face, i32)],
    rng: StdRng,
}

impl Patch<'_> {
    fn spread(&mut self, cursors: &mut Vec<Cursor>) {
        for mut cursor in std::mem::take(cursors) {
            self.advance(&mut cursor);
            if cursor.charge <= 0 {
                continue;
            }
            // Cursors that meet go on as one.
            let met = cursors.iter_mut().find(|other| {
                other.pos == cursor.pos && other.charge + cursor.charge <= MOST_CHARGE
            });
            match met {
                Some(other) => {
                    other.charge += cursor.charge;
                    other.waits = other.waits.min(cursor.waits);
                }
                None => cursors.push(cursor),
            }
        }
    }

    fn block(&self, pos: IVec3) -> Option<BlockId> {
        self.world.registry().block_id(self.world.block_at(pos)?)
    }

    fn ground(&self, pos: IVec3) -> Ground {
        match self.block(pos) {
            Some(BlockId::SCULK) => Ground::Sculk,
            Some(BlockId::SCULK_VEIN) => {
                let state = self.world.block_at(pos).unwrap_or_default();
                match self.vein.state_value(state, self.property) {
                    Some(StateValue::Int(faces)) => Ground::Vein(faces),
                    _ => Ground::Vein(0),
                }
            }
            _ => Ground::Other,
        }
    }

    fn is_air(&self, pos: IVec3) -> bool {
        self.block(pos) == Some(BlockId::AIR)
    }

    fn is_replaceable(&self, pos: IVec3) -> bool {
        self.block(pos)
            .is_some_and(|block| REPLACEABLE.contains(&block) || SANDSTONES.contains(&block))
    }

    /// Whether the block at `pos` has a whole side at `face`.
    fn is_sturdy(&self, pos: IVec3, face: Face) -> bool {
        self.world
            .block_at(pos)
            .is_some_and(|state| full_face_holds(&*self.world, state, face))
    }

    fn set(&mut self, pos: IVec3, block: BlockId) {
        let state = self
            .world
            .registry()
            .get(block.0)
            .map(|entry| entry.default_state_id);
        if let Some(state) = state {
            set_block(self.world, pos, state, false);
        }
    }

    fn set_vein(&mut self, pos: IVec3, faces: i32) {
        let state = if faces == 0 {
            Some(*blocks::AIR)
        } else {
            let value = StateValue::Int(faces);
            self.vein
                .with_state_value(self.vein.default_state_id, self.property, value)
        };
        if let Some(state) = state {
            set_block(self.world, pos, state, false);
        }
    }

    fn bit(&self, face: Face) -> i32 {
        self.faces
            .iter()
            .find(|(known, _)| *known == face)
            .map_or(0, |(_, bit)| *bit)
    }

    /// Cover the block on side `face` of the cell `pos` from that cell; whether
    /// a vein grew. Neither sculk nor a catalyst is covered.
    fn cover(&mut self, pos: IVec3, face: Face) -> bool {
        let faces = match self.ground(pos) {
            Ground::Vein(faces) => faces,
            Ground::Other if self.is_air(pos) => 0,
            _ => return false,
        };
        let bit = self.bit(face);
        let holder = pos + face.offset();
        if faces & bit != 0
            || matches!(
                self.block(holder),
                Some(BlockId::SCULK | BlockId::SCULK_CATALYST | BlockId::MOVING_BLOCK)
            )
            || !self.is_sturdy(holder, face.opposite())
        {
            return false;
        }
        self.set_vein(pos, faces | bit);
        true
    }

    /// Grow veins from the faces `from` of the block at `pos` in every
    /// direction: on in the same cell, beside it, or around the corner.
    fn creep(&mut self, pos: IVec3, from: i32) -> bool {
        let mut grew = false;
        for face in FACES {
            if from & self.bit(face) == 0 {
                continue;
            }
            for way in FACES {
                if way == face || way == face.opposite() {
                    continue;
                }
                let beside = pos + way.offset();
                let corner = beside + face.offset();
                // A whole block at the corner is in the way.
                let blocked = self.is_sturdy(beside, way.opposite());
                grew |= self.cover(pos, way)
                    || self.cover(beside, face)
                    || (!blocked && self.cover(corner, way.opposite()));
            }
        }
        grew
    }

    /// The bits of all faces.
    fn all(&self) -> i32 {
        self.faces.iter().map(|(_, bit)| bit).sum()
    }

    /// A move of `cursor`.
    fn advance(&mut self, cursor: &mut Cursor) {
        if self.world.block_at(cursor.pos).is_none() {
            cursor.charge = 0;
            return;
        }
        if cursor.waits > 0 {
            cursor.waits -= 1;
            return;
        }
        if self.grow_veins(cursor) {
            let at = vibration::centre(cursor.pos);
            let sound = "block.sculk.spread";
            crate::entity::mob::net::sound::play_level_sound(self.world, None, at, sound, -1);
        }
        let ground = self.ground(cursor.pos);
        cursor.charge = self.spend(cursor, ground);
        if cursor.charge <= 0 {
            self.leave(cursor.pos);
            return;
        }
        if let Some(next) = self.way_on(cursor.pos) {
            self.leave(cursor.pos);
            cursor.pos = next;
        }
        cursor.keeps = match self.ground(cursor.pos) {
            Ground::Sculk => {
                cursor.faces = Some(0);
                1
            }
            Ground::Vein(faces) => {
                cursor.faces = Some(faces);
                1
            }
            Ground::Other => (cursor.keeps - 1).max(0),
        };
        cursor.waits = 1;
    }

    fn grow_veins(&mut self, cursor: &Cursor) -> bool {
        let pos = cursor.pos;
        match (self.ground(pos), cursor.faces) {
            (Ground::Sculk, _) => self.creep(pos, self.all()),
            (Ground::Vein(faces), _) => self.creep(pos, faces),
            // Fresh from the dead: on every side of the cell it starts in.
            (Ground::Other, None) => self.cover_each(pos, FACES),
            (Ground::Other, Some(0)) => self.creep(pos, self.all()),
            // The vein it was on is gone.
            (Ground::Other, Some(faces)) => {
                let on = FACES
                    .into_iter()
                    .filter(|&face| faces & self.bit(face) != 0)
                    .collect::<Vec<_>>();
                self.cover_each(pos, on)
            }
        }
    }

    /// Cover every one of `faces` at `pos`; whether any grew.
    fn cover_each(&mut self, pos: IVec3, faces: impl IntoIterator<Item = Face>) -> bool {
        let mut grew = false;
        for face in faces {
            grew |= self.cover(pos, face);
        }
        grew
    }

    /// What is left of the charge of `cursor` after this move.
    fn spend(&mut self, cursor: &Cursor, ground: Ground) -> i32 {
        let charge = cursor.charge;
        match ground {
            Ground::Other if cursor.keeps > 0 => charge,
            Ground::Other => 0,
            Ground::Vein(faces) => {
                if self.turn_to_sculk(cursor.pos, faces) {
                    charge - 1
                } else if self.rng.gen_range(0..SPENDS) == 0 {
                    charge / 2
                } else {
                    charge
                }
            }
            Ground::Sculk => {
                if self.rng.gen_range(0..SPENDS) != 0 {
                    return charge;
                }
                let apart = (cursor.pos - self.origin).length_squared();
                let near = apart < NO_GROWTH_RADIUS * NO_GROWTH_RADIUS;
                if !near && self.has_room_above(cursor.pos) {
                    if self.rng.gen_range(0..GROWTH_COST) < charge {
                        // What grows here can never summon.
                        let growth = if self.rng.gen_range(0..SHRIEKERS) == 0 {
                            BlockId::SCULK_SHRIEKER
                        } else {
                            BlockId::SCULK_SENSOR
                        };
                        self.set(cursor.pos + IVec3::Y, growth);
                    }
                    return (charge - GROWTH_COST).max(0);
                }
                if self.rng.gen_range(0..FADES) != 0 {
                    charge
                } else if near {
                    charge - 1
                } else {
                    charge - faded(apart, charge)
                }
            }
        }
    }

    /// Turn the ground behind a face of the vein at `pos` into sculk; whether
    /// there was any.
    fn turn_to_sculk(&mut self, pos: IVec3, faces: i32) -> bool {
        let mut sides = FACES;
        sides.shuffle(&mut self.rng);
        let ground = sides
            .into_iter()
            .find(|&face| faces & self.bit(face) != 0 && self.is_replaceable(pos + face.offset()));
        let Some(face) = ground else {
            return false;
        };
        let target = pos + face.offset();
        self.set(target, BlockId::SCULK);
        self.creep(target, self.all());
        for side in FACES {
            if side != face.opposite() {
                self.leave(target + side.offset());
            }
        }
        true
    }

    /// The vein at `pos`, if there is one, lets go of what is sculk now.
    fn leave(&mut self, pos: IVec3) {
        let Ground::Vein(faces) = self.ground(pos) else {
            return;
        };
        let kept = FACES
            .into_iter()
            .filter(|face| self.ground(pos + face.offset()) != Ground::Sculk)
            .fold(0, |kept, face| kept | (faces & self.bit(face)));
        if kept != faces {
            self.set_vein(pos, kept);
        }
    }

    /// Whether a sensor or shrieker fits on the sculk at `pos`.
    fn has_room_above(&self, pos: IVec3) -> bool {
        if !self.is_air(pos + IVec3::Y) {
            return false;
        }
        let grown = (0..9 * 9 * 3)
            .map(|cell| pos + IVec3::new(cell % 9 - 4, cell / 81, cell / 9 % 9 - 4))
            .filter(|&at| {
                matches!(
                    self.block(at),
                    Some(BlockId::SCULK_SENSOR | BlockId::SCULK_SHRIEKER)
                )
            });
        grown.take(MOST_GROWTHS + 1).count() <= MOST_GROWTHS
    }

    /// Where a cursor at `pos` goes: some sculk or vein beside it or over an
    /// edge, best a vein with ground to turn.
    fn way_on(&mut self, pos: IVec3) -> Option<IVec3> {
        let mut around: Vec<IVec3> = (0..27)
            .map(|cell| IVec3::new(cell % 3 - 1, cell / 9 - 1, cell / 3 % 3 - 1))
            .filter(|way| (1..=2).contains(&way.abs().element_sum()))
            .collect();
        around.shuffle(&mut self.rng);
        let mut found = None;
        for way in around {
            let to = pos + way;
            let ground = self.ground(to);
            if ground == Ground::Other || !self.is_open(pos, way) {
                continue;
            }
            found = Some(to);
            if let Ground::Vein(faces) = ground
                && FACES.into_iter().any(|face| {
                    faces & self.bit(face) != 0 && self.is_replaceable(to + face.offset())
                })
            {
                break;
            }
        }
        found
    }

    /// Whether the step `way` from `pos` is not walled off: one of the two
    /// blocks it passes at an edge is open.
    fn is_open(&self, pos: IVec3, way: IVec3) -> bool {
        let passes = || {
            FACES
                .into_iter()
                .filter(move |face| face.offset().dot(way) > 0)
        };
        passes().count() == 1
            || passes().any(|face| !self.is_sturdy(pos + face.offset(), face.opposite()))
    }
}

/// What a cursor of `charge` loses `apart` (squared) from its catalyst: the
/// farther the more, half of it at most.
fn faded(apart: i32, charge: i32) -> i32 {
    let radius = NO_GROWTH_RADIUS as f32;
    let beyond = (apart as f32).sqrt() - radius;
    let span = FADES_FASTEST - radius;
    let share = (beyond * beyond / (span * span)).min(1.0);
    ((charge as f32 * share * 0.5) as i32).max(1)
}
