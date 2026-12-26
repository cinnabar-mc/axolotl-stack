//! Pistons and sticky pistons, timed like BDS 1.26.51.
//!
//! Measured with the piston sweeps in `crates/unastar-data/data/measured/pistons/`
//! (`tools/bds-sweep/pistons.py`); `pistons/tests.rs` replays them tick by
//! tick. What BDS does, as seen from outside:
//!
//! - A piston is a block power acts on: it reads its power in the update
//!   (from every side but its face; no power through the block above it) and
//!   moves a tick later. It only reads its power while it is not moving: a
//!   move takes two ticks, so a short pulse still runs the whole extension,
//!   and the earliest retraction comes two updates after the extension.
//! - Extending: the head (`piston_arm_collision`) appears in front, every
//!   pushed block becomes a `moving_block` at its destination (its old place
//!   air), blocks that break are removed with their drops; two ticks later
//!   the moving blocks land. Retracting: the head goes; a sticky piston pulls
//!   the block in front of the head (and what sticks to it) the same way.
//! - At most 12 blocks move; slime and honey drag the blocks beside them
//!   (but not each other, and nothing that only pushes); a block that holds
//!   (obsidian, an extended piston, a moving block, ...) stops the push.
//! - Which blocks move, break or hold is measured per block
//!   (`unastar_data::pistons`).
//! - A piston that lost its head breaks a tick later and drops itself, one that lost its
//!   base loses its head without a drop ([`Pistons::part_gone`]). A head that goes in the
//!   tick it comes out leaves the piston extended without one: it works on until anything
//!   is set in the head's place (`technical/piston_heads.json`).

use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{IVec3, Vec3};
use unastar_data::pistons::Movement;
use zuri_nbt::{NBTTag, tag};

use super::Circuit;
use super::kinds::{Consumer, FACES, Facts, Glue, Kind, Table, piston_facing_value};
use super::piston_actors::{ActorPush, Motion, Touch};
use super::turns::ByChunk;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::server::game::block_actors;
use crate::server::game::block_update::support::Face;
use crate::server::game::chunk_work::Column;

/// The most blocks one piston moves.
pub(crate) const PUSH_LIMIT: usize = 12;
/// Ticks from the start of a move to the moved blocks landing.
pub(crate) const MOVE_TICKS: u64 = 2;

/// The piston actor's `State`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArmState {
    Retracted = 0,
    Extending = 1,
    Extended = 2,
    Retracting = 3,
}

#[derive(Debug, Clone, Copy)]
struct Arm {
    /// Extended or extending.
    extended: bool,
    /// The tick its last move ends; it reads its power again after it.
    busy_until: u64,
    /// Extended, but the head went in the tick it came out.
    headless: bool,
}

/// A block in motion, landing at its destination.
#[derive(Debug, Clone)]
struct Moving {
    state: u32,
    actor: Option<tag::Compound>,
    piston: IVec3,
    /// The order the move took it in (BDS lands blocks in that order).
    order: usize,
}

/// The pistons of a circuit between ticks.
#[derive(Debug, Default)]
pub(crate) struct Pistons {
    arms: HashMap<IVec3, Arm>,
    /// Moves decided at an update, made a tick later: (piston, extend).
    due: BTreeMap<u64, Vec<(IVec3, bool)>>,
    /// Moves ending: (piston, extended).
    ends: BTreeMap<u64, Vec<(IVec3, bool)>>,
    /// The pistons in `due`: one that waits in a chunk that does not tick is decided
    /// about in every update.
    awaited: HashSet<IVec3>,
    /// The moves that start and end in the running tick, by the chunk whose turn they
    /// come in ([`Self::begin`]).
    starting: ByChunk<(IVec3, bool)>,
    ending: ByChunk<(IVec3, bool)>,
    /// Blocks in motion by destination.
    moving: HashMap<IVec3, Moving>,
    /// The moves actors feel (`super::piston_actors`), dropped after their
    /// second tick.
    motions: Vec<Motion>,
}

/// A move that a chunk was saved in the middle of, as its block actors tell it.
#[derive(Debug, Clone)]
pub(crate) enum Unfinished {
    /// The piston at `pos` was on its way out or back in.
    Arm { pos: IVec3, extending: bool },
    /// A block was on its way to `pos`.
    Block {
        pos: IVec3,
        state: u32,
        actor: Option<tag::Compound>,
        piston: IVec3,
        extending: bool,
    },
}

fn stored_int(actor: &tag::Compound, key: &str) -> Option<i32> {
    match actor.0.get(key)? {
        NBTTag::Int(value) => Some(value.0),
        _ => None,
    }
}

fn stored_byte(actor: &tag::Compound, key: &str) -> Option<u8> {
    match actor.0.get(key)? {
        NBTTag::Byte(value) => Some(value.0),
        _ => None,
    }
}

impl Unfinished {
    /// Read a block actor at `pos`: `None` when it is no part of a move, and for a
    /// block this version does not know.
    pub(crate) fn read(
        registry: &BlockRegistry,
        pos: IVec3,
        actor: &tag::Compound,
    ) -> Option<Self> {
        let Some(NBTTag::String(id)) = actor.0.get("id") else {
            return None;
        };
        match id.0.as_str() {
            "PistonArm" => {
                let state = stored_byte(actor, "State")?;
                let extending = state == ArmState::Extending as u8;
                (extending || state == ArmState::Retracting as u8)
                    .then_some(Self::Arm { pos, extending })
            }
            "MovingBlock" => {
                let state = match block_actors::state_of(registry, actor.0.get("movingBlock")?) {
                    Ok(state) => state,
                    Err(error) => {
                        tracing::warn!(?pos, %error, "a block in motion cannot land");
                        return None;
                    }
                };
                let held = match actor.0.get("movingEntity") {
                    Some(NBTTag::Compound(held)) if !held.0.is_empty() => Some(held.clone()),
                    _ => None,
                };
                Some(Self::Block {
                    pos,
                    state,
                    actor: held,
                    piston: IVec3::new(
                        stored_int(actor, "pistonPosX")?,
                        stored_int(actor, "pistonPosY")?,
                        stored_int(actor, "pistonPosZ")?,
                    ),
                    extending: stored_byte(actor, "expanding")? != 0,
                })
            }
            _ => None,
        }
    }
}

/// The blocks one move takes: `moved` in the order BDS moves them, and
/// `broken` (removed as the move starts).
#[derive(Debug, Default)]
pub(crate) struct Structure {
    pub moved: Vec<IVec3>,
    pub broken: Vec<IVec3>,
}

/// What the blocks at `moved` do to actors, asked before they leave.
fn touches(world: &(impl Circuit + ?Sized), table: &Table, moved: &[IVec3]) -> Vec<Touch> {
    let touch = |at: &IVec3| match world.block_at(*at).and_then(|state| table.get(state).glue) {
        Some(Glue::Slime) => Touch::Slime,
        Some(Glue::Honey) => Touch::Honey,
        None => Touch::Plain,
    };
    moved.iter().map(touch).collect()
}

/// Where the blocks at `moved` land, going along `dir`, with what each does to actors.
fn touched(moved: &[IVec3], touches: &[Touch], dir: IVec3) -> Vec<(IVec3, Touch)> {
    let landed = moved.iter().map(|at| *at + dir);
    landed.zip(touches.iter().copied()).collect()
}

/// Finds what a piston at `piston` takes along when it moves blocks from
/// `start` in direction `dir` (`facing` is the piston's own facing;
/// `ignore` reads as air: the head a retracting piston removes first).
struct Resolver<'a, W: Circuit + ?Sized> {
    world: &'a W,
    table: &'a Table,
    air: u32,
    piston: IVec3,
    dir: IVec3,
    facing: IVec3,
    ignore: Option<IVec3>,
    moved: Vec<IVec3>,
    broken: Vec<IVec3>,
}

impl<W: Circuit + ?Sized> Resolver<'_, W> {
    fn state(&self, pos: IVec3) -> Option<u32> {
        if Some(pos) == self.ignore {
            return Some(self.air);
        }
        self.world.block_at(pos)
    }

    fn facts(&self, pos: IVec3) -> Option<Facts> {
        self.state(pos).map(|state| self.table.get(state))
    }

    fn air(&self, pos: IVec3) -> bool {
        self.state(pos) == Some(self.air)
    }

    /// How the block at `pos` moves: its measured class, except that an
    /// extended piston holds.
    fn movement(&self, pos: IVec3) -> Movement {
        let Some(facts) = self.facts(pos) else {
            return Movement::Immovable;
        };
        if let Kind::Consumer(Consumer::Piston { facing, .. }) = facts.kind
            && self
                .facts(pos + facing.offset())
                .is_some_and(|front| front.head)
        {
            return Movement::Immovable;
        }
        facts.movement
    }

    /// Whether the block at `pos` can move in this move, reached along
    /// `along` (the line direction, or a slime block's side); breaking
    /// blocks count only where `destroy`.
    fn pushable(&self, pos: IVec3, along: IVec3, destroy: bool) -> bool {
        match self.movement(pos) {
            Movement::Immovable => false,
            Movement::Breaks => destroy,
            // Moves only away from the piston, reached along the line.
            Movement::PushOnly => self.dir == self.facing && along == self.dir,
            Movement::PushPull => true,
        }
    }

    fn glue(&self, pos: IVec3) -> Option<Glue> {
        self.facts(pos).and_then(|facts| facts.glue)
    }

    fn resolve(mut self, start: IVec3) -> Option<Structure> {
        if self.air(start) {
            return Some(Structure::default());
        }
        if !self.pushable(start, self.dir, false) {
            if self.dir == self.facing && self.movement(start) == Movement::Breaks {
                self.broken.push(start);
                return Some(self.finish());
            }
            return None;
        }
        if !self.line(start, self.dir) {
            return None;
        }
        let mut i = 0;
        while i < self.moved.len() {
            let pos = self.moved[i];
            if self.glue(pos).is_some() && !self.branches(pos) {
                return None;
            }
            i += 1;
        }
        Some(self.finish())
    }

    fn finish(self) -> Structure {
        let dir = self.dir;
        let mut moved: Vec<(usize, IVec3)> = self.moved.into_iter().enumerate().collect();
        // Farthest along the move first, then in the order found.
        moved.sort_by_key(|(index, pos)| (-pos.dot(dir), *index));
        Structure {
            moved: moved.into_iter().map(|(_, pos)| pos).collect(),
            broken: self.broken,
        }
    }

    /// The glued blocks behind `origin` (away from the move) that come
    /// along with it, counting `origin`; `None` past the push limit.
    fn stuck_behind(&self, origin: IVec3) -> Option<usize> {
        let mut count = 1;
        let mut glue = self.glue(origin);
        while glue.is_some() {
            let back = origin - self.dir * count as i32;
            let next = self.glue(back);
            if self.air(back)
                || !Glue::sticks_to(glue, next)
                || !self.pushable(back, -self.dir, false)
                || back == self.piston
            {
                break;
            }
            count += 1;
            if count + self.moved.len() > PUSH_LIMIT {
                return None;
            }
            glue = next;
        }
        Some(count)
    }

    /// Add the line through `origin`: the blocks stuck behind it, it, and
    /// what it pushes in front.
    fn line(&mut self, origin: IVec3, along: IVec3) -> bool {
        if self.air(origin)
            || !self.pushable(origin, along, false)
            || origin == self.piston
            || self.moved.contains(&origin)
        {
            return true;
        }
        if 1 + self.moved.len() > PUSH_LIMIT {
            return false;
        }
        let Some(count) = self.stuck_behind(origin) else {
            return false;
        };
        for i in (0..count).rev() {
            self.moved.push(origin - self.dir * i as i32);
        }
        let mut added = count;
        let mut j = 1;
        loop {
            let front = origin + self.dir * j;
            if let Some(index) = self.moved.iter().position(|pos| *pos == front) {
                self.reorder(added, index);
                return (0..=index + added).all(|k| {
                    k >= self.moved.len()
                        || self.glue(self.moved[k]).is_none()
                        || self.branches(self.moved[k])
                });
            }
            if self.air(front) {
                return true;
            }
            if !self.pushable(front, self.dir, true) || front == self.piston {
                return false;
            }
            if self.movement(front) == Movement::Breaks {
                self.broken.push(front);
                return true;
            }
            if self.moved.len() >= PUSH_LIMIT {
                return false;
            }
            self.moved.push(front);
            added += 1;
            j += 1;
        }
    }

    /// Move the `added` blocks just found in front of the line they ran
    /// into at `index`, so the list stays in push order.
    fn reorder(&mut self, added: usize, index: usize) {
        let len = self.moved.len();
        let found = self.moved.split_off(len - added);
        let rest = self.moved.split_off(index);
        self.moved.extend(found);
        self.moved.extend(rest);
    }

    /// The blocks stuck to the sides of the slime or honey block at `pos`.
    fn branches(&mut self, pos: IVec3) -> bool {
        let glue = self.glue(pos);
        FACES.iter().all(|face| {
            let offset = face.offset();
            if offset == self.dir || offset == -self.dir {
                return true;
            }
            let neighbour = pos + offset;
            !Glue::sticks_to(self.glue(neighbour), glue) || self.line(neighbour, offset)
        })
    }
}

/// What a piston at `piston` facing `facing` moves when it extends (`true`)
/// or a sticky one pulls when it retracts.
pub(crate) fn structure(
    world: &(impl Circuit + ?Sized),
    table: &Table,
    air: u32,
    piston: IVec3,
    facing: Face,
    extend: bool,
) -> Option<Structure> {
    let f = facing.offset();
    let resolver = Resolver {
        world,
        table,
        air,
        piston,
        dir: if extend { f } else { -f },
        facing: f,
        ignore: (!extend).then_some(piston + f),
        moved: Vec::new(),
        broken: Vec::new(),
    };
    resolver.resolve(if extend { piston + f } else { piston + f * 2 })
}

/// The head of a piston that faces `facing`.
fn head_of(
    world: &(impl BlockSource + ?Sized),
    table: &Table,
    facing: Face,
    sticky: bool,
) -> Option<u32> {
    let block = if sticky {
        table.blocks.sticky_piston_arm
    } else {
        table.blocks.piston_arm
    };
    let facing = StateValue::Int(piston_facing_value(facing));
    state_with(world.registry(), block, "facing_direction", facing)
}

/// The piston at `pos`: where it faces and whether it is sticky.
fn piston_at(
    world: &(impl BlockSource + ?Sized),
    table: &Table,
    pos: IVec3,
) -> Option<(Face, bool)> {
    match table.get(world.block_at(pos)?).kind {
        Kind::Consumer(Consumer::Piston { facing, sticky }) => Some((facing, sticky)),
        _ => None,
    }
}

/// The base of the piston whose head `state` is or was at `pos`.
fn base_of(
    world: &(impl BlockSource + ?Sized),
    table: &Table,
    pos: IVec3,
    state: u32,
) -> Option<IVec3> {
    if !table.get(state).head {
        return None;
    }
    FACES.into_iter().find_map(|face| {
        let base = pos - face.offset();
        let (facing, sticky) = piston_at(world, table, base)?;
        (facing == face && head_of(world, table, facing, sticky) == Some(state)).then_some(base)
    })
}

/// What belongs to the part `state` of a piston that was at `pos`: the base of a head,
/// the head of a base that is out. Where, what, and whether it is the base.
pub(crate) fn other_part(
    world: &(impl BlockSource + ?Sized),
    table: &Table,
    pos: IVec3,
    state: u32,
) -> Option<(IVec3, u32, bool)> {
    if let Kind::Consumer(Consumer::Piston { facing, sticky }) = table.get(state).kind {
        let at = pos + facing.offset();
        let head = head_of(world, table, facing, sticky)?;
        return (world.block_at(at) == Some(head)).then_some((at, head, false));
    }
    let base = base_of(world, table, pos, state)?;
    Some((base, world.block_at(base)?, true))
}

/// The default state of block `block` (a registry id) with `property` set.
fn state_with(
    registry: &BlockRegistry,
    block: u32,
    property: &str,
    value: StateValue,
) -> Option<u32> {
    let entry = registry.get(block)?;
    entry.with_state_value(entry.default_state_id, property, value)
}

fn ints(positions: &[IVec3]) -> NBTTag {
    NBTTag::List(tag::List(
        positions
            .iter()
            .flat_map(|pos| [pos.x, pos.y, pos.z])
            .map(block_actors::int)
            .collect(),
    ))
}

fn float(value: f32) -> NBTTag {
    NBTTag::Float(tag::Float(value))
}

/// The piston's `PistonArm` actor as BDS sends it.
fn arm_actor(
    pos: IVec3,
    sticky: bool,
    state: ArmState,
    progress: f32,
    attached: &[IVec3],
    broken: &[IVec3],
) -> tag::Compound {
    let mut compound = block_actors::header("PistonArm", pos);
    compound.insert("AttachedBlocks".into(), ints(attached));
    compound.insert("BlockEntityVersion".into(), block_actors::int(0));
    compound.insert("BreakBlocks".into(), ints(broken));
    compound.insert("LastProgress".into(), float(progress));
    compound.insert("NewState".into(), block_actors::byte(state as u8));
    compound.insert("Progress".into(), float(progress));
    compound.insert("State".into(), block_actors::byte(state as u8));
    compound.insert("Sticky".into(), block_actors::byte(u8::from(sticky)));
    compound.insert(
        "isMovable".into(),
        block_actors::byte(u8::from(state == ArmState::Retracted)),
    );
    tag::Compound(compound)
}

/// The `MovingBlock` actor of a block in motion.
fn moving_actor(
    registry: &BlockRegistry,
    pos: IVec3,
    piston: IVec3,
    state: u32,
    air: u32,
    expanding: bool,
    actor: Option<&tag::Compound>,
) -> tag::Compound {
    let mut compound = block_actors::header("MovingBlock", pos);
    compound.insert("BlockEntityVersion".into(), block_actors::int(0));
    compound.insert("expanding".into(), block_actors::byte(u8::from(expanding)));
    if let Some(entry) = registry.get_by_runtime_id(state) {
        compound.insert("movingBlock".into(), block_actors::block_tag(entry, state));
    }
    if let Some(entry) = registry.get_by_runtime_id(air) {
        compound.insert(
            "movingBlockExtra".into(),
            block_actors::block_tag(entry, air),
        );
    }
    if let Some(actor) = actor {
        compound.insert("movingEntity".into(), NBTTag::Compound(actor.clone()));
    }
    compound.insert("pistonPosX".into(), block_actors::int(piston.x));
    compound.insert("pistonPosY".into(), block_actors::int(piston.y));
    compound.insert("pistonPosZ".into(), block_actors::int(piston.z));
    tag::Compound(compound)
}

/// `actor` moved to `pos`.
fn moved_actor(mut actor: tag::Compound, pos: IVec3) -> tag::Compound {
    actor.insert("x".into(), block_actors::int(pos.x));
    actor.insert("y".into(), block_actors::int(pos.y));
    actor.insert("z".into(), block_actors::int(pos.z));
    actor
}

fn corner(pos: IVec3) -> Vec3 {
    pos.as_vec3()
}

impl Pistons {
    fn arm(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        (facing, sticky): (Face, bool),
    ) -> Arm {
        *self.arms.entry(pos).or_insert_with(|| {
            let front = world.block_at(pos + facing.offset());
            Arm {
                extended: front.is_some() && front == head_of(world, table, facing, sticky),
                busy_until: 0,
                headless: false,
            }
        })
    }

    /// The block at `pos`, which was `old`, changed at the tick `when` outside the
    /// circuit: what a piston does that lost its head or its base by it. Returns the
    /// positions written.
    ///
    /// Ours: a piston out without its head is taken for one that is in once its chunk was
    /// away; what BDS makes of it is not measured.
    pub(crate) fn part_gone(
        &mut self,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        (pos, when): (IVec3, u64),
        old: u32,
    ) -> Vec<IVec3> {
        let mut written = Vec::new();
        let air = table.blocks.air;
        let Some(now) = world.block_at(pos).filter(|now| *now != old) else {
            return written;
        };
        if matches!(table.get(old).kind, Kind::Consumer(Consumer::Piston { .. })) {
            self.arms.remove(&pos);
            if let Some((head, ..)) = other_part(world, table, pos, old) {
                world.write(head, air);
                written.push(head);
            }
        }
        let lost = base_of(world, table, pos, old);
        if let Some(base) = lost
            && now == air
            && let Some(arm) = self.arms.get_mut(&base)
            && arm.extended
            && arm.busy_until == when + MOVE_TICKS
        {
            arm.headless = true;
            return written;
        }
        let lost = lost.filter(|base| self.arms.get(base).is_none_or(|arm| arm.extended));
        let filled = || {
            FACES.into_iter().find_map(|face| {
                let base = pos - face.offset();
                let headless = self.arms.get(&base)?.headless;
                let (facing, _) = piston_at(world, table, base)?;
                (headless && facing == face && now != air).then_some(base)
            })
        };
        if let Some(base) = lost.or_else(filled) {
            self.arms.remove(&base);
            world.break_block(base);
            written.push(base);
        }
        written
    }

    /// The piston at `pos` is gone: what it was moving is set down at once where it was
    /// going. Returns the positions written.
    pub(crate) fn base_gone(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
    ) -> Vec<IVec3> {
        let landed = self.set_down(registry, world, table, pos);
        self.motions
            .retain(|motion| !motion.blocks.iter().any(|(at, _)| landed.contains(at)));
        landed
    }

    /// Something else took the place of the block in motion at `pos`: what it was, with
    /// its block actor.
    pub(crate) fn take_moving(&mut self, pos: IVec3) -> Option<(u32, Option<tag::Compound>)> {
        let moving = self.moving.remove(&pos)?;
        let actor = moving.actor.map(|actor| moved_actor(actor, pos));
        Some((moving.state, actor))
    }

    /// The update read the piston at `pos` as `powered`: a piston that is
    /// not moving starts a move a tick later when its power and its arm
    /// disagree.
    pub(crate) fn powered(
        &mut self,
        world: &(impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        piston: (Face, bool),
        powered: bool,
        now: u64,
    ) {
        let arm = self.arm(world, table, pos, piston);
        if now <= arm.busy_until || arm.extended == powered {
            return;
        }
        if self.awaited.insert(pos) {
            self.due.entry(now + 1).or_default().push((pos, powered));
        }
    }

    /// What is solid of the moves after their tick `now` ([`Motion::solids`]).
    pub(crate) fn solids(&self, now: u64) -> Vec<(Aabb, bool)> {
        self.motions
            .iter()
            .flat_map(|motion| motion.solids(now))
            .collect()
    }

    /// Where the heads of the moves under way come to stand.
    pub(crate) fn moving_heads(&self) -> Vec<IVec3> {
        self.motions
            .iter()
            .filter_map(|motion| motion.head)
            .collect()
    }

    /// What the moves under way do to actors at `now`.
    pub(crate) fn actor_pushes(&self, now: u64) -> Vec<ActorPush> {
        self.motions
            .iter()
            .filter_map(|motion| motion.push(now))
            .collect()
    }

    /// Forget what is not where it `stays`. The actors of a move tell the rest
    /// ([`Self::finish`]), and a piston that had yet to start is decided about anew.
    pub(crate) fn forget(&mut self, stays: impl Fn(&IVec3) -> bool) {
        self.arms.retain(|pos, _| stays(pos));
        self.moving.retain(|pos, _| stays(pos));
        self.awaited.retain(&stays);
        for queue in [&mut self.due, &mut self.ends] {
            queue.retain(|_, these| {
                these.retain(|(pos, _)| stays(pos));
                !these.is_empty()
            });
        }
    }

    /// How many moves are yet to start and yet to end.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> [usize; 2] {
        [&self.due, &self.ends].map(|queue| queue.values().map(Vec::len).sum())
    }

    /// Forget a piston that is no longer there.
    pub(crate) fn removed(&mut self, pos: IVec3) {
        self.arms.remove(&pos);
    }

    /// End the `unfinished` moves of a chunk that loaded at `now`: BDS has their
    /// blocks landed after the first tick (`technical/restart.json`).
    pub(crate) fn finish(&mut self, unfinished: Vec<Unfinished>, now: u64) {
        for (order, part) in unfinished.into_iter().enumerate() {
            let (piston, extending) = match part {
                Unfinished::Arm { pos, extending } => (pos, extending),
                // Still known: it lands in its own time.
                Unfinished::Block { pos, .. } if self.moving.contains_key(&pos) => continue,
                Unfinished::Block {
                    pos,
                    state,
                    actor,
                    piston,
                    extending,
                } => {
                    let moving = Moving {
                        state,
                        actor,
                        piston,
                        order,
                    };
                    self.moving.insert(pos, moving);
                    (piston, extending)
                }
            };
            let known = |ends: &Vec<(IVec3, bool)>| ends.iter().any(|(at, _)| *at == piston);
            if !self.ends.values().any(known) {
                self.ends.entry(now).or_default().push((piston, extending));
            }
        }
    }

    /// Two pistons that push into one cell in the same tick: either may go first,
    /// each as often as the other (`technical/races.json`: 46 to 50, whichever was
    /// placed or powered first).
    #[cfg(test)]
    pub(crate) fn draw_first(
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        due: &mut [(IVec3, bool)],
    ) {
        if due.len() < 2 {
            return;
        }
        let mut goals: Vec<Vec<IVec3>> = due
            .iter()
            .map(|(pos, extend)| {
                let kind = world.block_at(*pos).map(|state| table.get(state).kind);
                let (true, Some(Kind::Consumer(Consumer::Piston { facing, .. }))) = (*extend, kind)
                else {
                    return Vec::new();
                };
                let dir = facing.offset();
                structure(world, table, table.blocks.air, *pos, facing, true)
                    .map(|found| found.moved.iter().map(|at| *at + dir).collect())
                    .map(|mut goals: Vec<IVec3>| {
                        goals.push(*pos + dir);
                        goals
                    })
                    .unwrap_or_default()
            })
            .collect();
        for second in 1..due.len() {
            for first in 0..second {
                let race = goals[first].iter().any(|goal| goals[second].contains(goal));
                if race && world.coin() {
                    due.swap(first, second);
                    goals.swap(first, second);
                }
            }
        }
    }

    /// Tick `now` begins: forget the moves actors felt in both their ticks, and sort
    /// those that start and end now by chunk.
    pub(crate) fn begin(&mut self, now: u64) {
        self.motions.retain(|motion| motion.start + 1 >= now);
        let at = |queue: &mut BTreeMap<u64, Vec<(IVec3, bool)>>| {
            ByChunk::new(queue.remove(&now).unwrap_or_default(), |(pos, _)| *pos)
        };
        self.starting = at(&mut self.due);
        self.ending = at(&mut self.ends);
    }

    /// Whether a piston of `chunk` starts or ends a move in the running tick.
    pub(crate) fn move_in(&self, chunk: Column) -> bool {
        self.starting.has(chunk) || self.ending.has(chunk)
    }

    /// Take the moves of `chunk` that start in the running tick, all of them without
    /// one. Each is for [`Self::start`].
    pub(crate) fn take_starting(&mut self, chunk: Option<Column>) -> Vec<(IVec3, bool)> {
        self.starting.take(chunk)
    }

    /// The pistons still to move at `now` stand in chunks that do not tick: they go on
    /// once those do.
    pub(crate) fn put_off(&mut self, now: u64) {
        for (left, queue) in [
            (&mut self.starting, &mut self.due),
            (&mut self.ending, &mut self.ends),
        ] {
            let late = left.take(None);
            if !late.is_empty() {
                queue.entry(now + 1).or_default().extend(late);
            }
        }
    }

    /// Start the move of the piston at `pos`; returns the positions written.
    pub(crate) fn start(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        (pos, extend): (IVec3, bool),
        now: u64,
    ) -> Vec<IVec3> {
        let mut written = Vec::new();
        self.awaited.remove(&pos);
        let Some(state) = world.block_at(pos) else {
            return written;
        };
        let Kind::Consumer(Consumer::Piston { facing, sticky }) = table.get(state).kind else {
            self.arms.remove(&pos);
            return written;
        };
        if extend {
            self.extend(
                registry,
                world,
                table,
                pos,
                facing,
                sticky,
                now,
                &mut written,
            );
        } else {
            self.retract(
                registry,
                world,
                table,
                pos,
                facing,
                sticky,
                now,
                &mut written,
            );
        }
        written
    }

    #[allow(clippy::too_many_arguments)]
    fn extend(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        facing: Face,
        sticky: bool,
        now: u64,
        written: &mut Vec<IVec3>,
    ) {
        let air = table.blocks.air;
        let Some(structure) = structure(world, table, air, pos, facing, true) else {
            return;
        };
        let dir = facing.offset();
        // BDS's order: the piston's actor, the blocks, the moving blocks'
        // actors, the sound.
        world.put_actor(
            pos,
            arm_actor(
                pos,
                sticky,
                ArmState::Extending,
                0.0,
                &structure.moved,
                &structure.broken,
            ),
        );
        for broken in &structure.broken {
            world.break_block(*broken);
            written.push(*broken);
        }
        let touches = touches(world, table, &structure.moved);
        let actors = self.shift(
            registry,
            world,
            table,
            pos,
            &structure.moved,
            dir,
            true,
            written,
        );
        self.motions.push(Motion {
            start: now,
            dir,
            head: Some(pos + dir),
            blocks: touched(&structure.moved, &touches, dir),
        });
        if let Some(arm) = head_of(world, table, facing, sticky) {
            world.write(pos + dir, arm);
            written.push(pos + dir);
        }
        for (at, actor) in actors {
            world.put_actor(at, actor);
        }
        world.sound("piston.out", corner(pos));
        self.arms.insert(
            pos,
            Arm {
                extended: true,
                busy_until: now + MOVE_TICKS,
                headless: false,
            },
        );
        self.ends
            .entry(now + MOVE_TICKS)
            .or_default()
            .push((pos, true));
    }

    #[allow(clippy::too_many_arguments)]
    fn retract(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        pos: IVec3,
        facing: Face,
        sticky: bool,
        now: u64,
        written: &mut Vec<IVec3>,
    ) {
        let dir = facing.offset();
        let head = pos + dir;
        let air = table.blocks.air;
        let own = head_of(world, table, facing, sticky);
        let there = world.block_at(head);
        // Something came into the head's place, in this very tick or by another piston:
        // [`Self::part_gone`] was not asked. A piston never draws back over it.
        if there.is_some_and(|there| there != air) && there != own {
            self.arms.remove(&pos);
            world.break_block(pos);
            written.push(pos);
            return;
        }
        let mut attached = Vec::new();
        let pulled = if sticky {
            let front = pos + dir * 2;
            world
                .block_at(front)
                .filter(|state| table.get(*state).movement == Movement::PushPull)
                .and_then(|_| structure(world, table, air, pos, facing, false))
        } else {
            None
        };
        if let Some(pulled) = &pulled {
            attached.clone_from(&pulled.moved);
        }
        world.put_actor(
            pos,
            arm_actor(pos, sticky, ArmState::Retracting, 1.0, &attached, &[]),
        );
        if there.is_some() && there == own {
            world.write(head, air);
            written.push(head);
        }
        let actors = match pulled {
            Some(pulled) => {
                self.motions.push(Motion {
                    start: now,
                    dir: -dir,
                    head: None,
                    blocks: touched(&pulled.moved, &touches(world, table, &pulled.moved), -dir),
                });
                self.shift(
                    registry,
                    world,
                    table,
                    pos,
                    &pulled.moved,
                    -dir,
                    false,
                    written,
                )
            }
            None => Vec::new(),
        };
        for (at, actor) in actors {
            world.put_actor(at, actor);
        }
        world.sound("piston.in", corner(pos));
        self.arms.insert(
            pos,
            Arm {
                extended: false,
                busy_until: now + MOVE_TICKS,
                headless: false,
            },
        );
        self.ends
            .entry(now + MOVE_TICKS)
            .or_default()
            .push((pos, false));
    }

    /// Move `blocks` one step in `dir`: each becomes a moving block at its
    /// destination and its place air, in order. Returns the moving blocks'
    /// actors, which BDS sends after all the blocks.
    #[allow(clippy::too_many_arguments)]
    fn shift(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        piston: IVec3,
        blocks: &[IVec3],
        dir: IVec3,
        expanding: bool,
        written: &mut Vec<IVec3>,
    ) -> Vec<(IVec3, tag::Compound)> {
        let air = table.blocks.air;
        let moving_block = table.blocks.moving_block;
        let taken: Vec<(IVec3, u32, Option<tag::Compound>)> = blocks
            .iter()
            .map(|source| {
                let state = world.block_at(*source).unwrap_or(air);
                (*source, state, world.take_actor(*source))
            })
            .collect();
        let mut actors = Vec::new();
        for (order, (source, state, actor)) in taken.into_iter().enumerate() {
            let dest = source + dir;
            world.write(dest, moving_block);
            actors.push((
                dest,
                moving_actor(
                    registry,
                    dest,
                    piston,
                    state,
                    air,
                    expanding,
                    actor.as_ref(),
                ),
            ));
            world.write(source, air);
            written.push(dest);
            written.push(source);
            self.moving.insert(
                dest,
                Moving {
                    state,
                    actor,
                    piston,
                    order,
                },
            );
        }
        actors
    }

    /// Land the blocks of the moves in `chunk` that end in the running tick, of all
    /// without one; returns the positions written.
    pub(crate) fn end_due(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        chunk: Option<Column>,
    ) -> Vec<IVec3> {
        let mut written = Vec::new();
        for (piston, extended) in self.ending.take(chunk) {
            let headless = self.arms.get(&piston).is_some_and(|arm| arm.headless);
            // BDS's order: the piston's actor, the landed blocks, their
            // actors.
            if let Some(state) = world.block_at(piston)
                && let Kind::Consumer(Consumer::Piston { facing, sticky }) = table.get(state).kind
                // A saved move may tell of a head that is not there.
                && world
                    .block_at(piston + facing.offset())
                    .is_some_and(|front| headless || table.get(front).head == extended)
            {
                let (arm, progress) = if extended {
                    (ArmState::Extended, 1.0)
                } else {
                    (ArmState::Retracted, 0.0)
                };
                world.put_actor(piston, arm_actor(piston, sticky, arm, progress, &[], &[]));
            }
            written.extend(self.set_down(registry, world, table, piston));
        }
        written
    }

    /// Set the blocks down that `piston` is moving, where they were going, in the order
    /// the move took them in; returns the positions written.
    fn set_down(
        &mut self,
        registry: &BlockRegistry,
        world: &mut (impl Circuit + ?Sized),
        table: &Table,
        piston: IVec3,
    ) -> Vec<IVec3> {
        let mut written = Vec::new();
        let mut landing: Vec<(usize, IVec3)> = self
            .moving
            .iter()
            .filter(|(_, moving)| moving.piston == piston)
            .map(|(dest, moving)| (moving.order, *dest))
            .collect();
        landing.sort_unstable_by_key(|(order, _)| *order);
        let mut actors = Vec::new();
        for (_, dest) in landing {
            let Some(moving) = self.moving.remove(&dest) else {
                continue;
            };
            if world.block_at(dest) != Some(table.blocks.moving_block) {
                continue;
            }
            let mut state = moving.state;
            // An observer lands powered and pulses (BDS 1.26.51).
            if matches!(table.get(state).kind, Kind::Observer { .. }) {
                state = registry
                    .get_by_runtime_id(state)
                    .and_then(|entry| {
                        entry.with_state_value(state, "powered_bit", StateValue::Byte(1))
                    })
                    .unwrap_or(state);
            }
            world.take_actor(dest);
            world.land(dest, state);
            written.push(dest);
            if let Some(actor) = moving.actor {
                actors.push((dest, moved_actor(actor, dest)));
            }
        }
        for (at, actor) in actors {
            world.put_actor(at, actor);
        }
        written
    }
}
