//! Explosions: which blocks an explosion breaks and how hard it hits the
//! actors around it, as BDS 1.26.51 does (measured with the TNT sweeps in
//! `crates/unastar-data/data/measured/explosions/`, `tools/bds-sweep/tnt.py`;
//! `explosion/tests.rs` compares by distribution and per hit).
//!
//! - **Blocks.** One ray leaves the centre through each cell on the outer
//!   shell of a 16 x 16 x 16 grid (1352 rays). A ray starts with
//!   `power x (0.7 + 0.6 U)` and walks in 0.3-block steps; in every block
//!   that is not air it loses `(resistance + 0.3) x 0.3` and breaks the
//!   block while it still has strength; every step costs 0.225 more. A
//!   waterlogged block costs its water's resistance and never breaks
//!   (`tnt_logged.json`). An explosion whose source actor is in water
//!   breaks nothing (`tnt_water.json`).
//! - **Drops.** Every broken block drops what it drops by hand, without
//!   the correct tool, each dropped stack kept with a chance of one in the
//!   power (one per block for single-drop blocks like dirt; a
//!   TNT's always, unless `tntExplosionDropDecay` is on: `tnt_decay.json`).
//!   The drops are gathered over the whole explosion first: a drop joins
//!   the first gathered stack of its item with room, where room is 16 items
//!   and 16 more for every ten stacks gathered (`tnt_drops.json`); each
//!   stack pops after every block is cleared, at the block that started it.
//!   A container's windows close and its contents fall after them, none of
//!   them decayed (BDS's own container drops are not measured).
//! - **Fire.** An explosion that causes fire sets one in three of the cells
//!   its rays reached that are air afterwards on fire, where fire can stand
//!   (`tnt_anchor.json`: fire shows only on a solid block).
//! - **Actors.** A mob's distance is from the exploding actor's middle to
//!   the mob's feet less half its width, a player's the plain distance to
//!   its feet; within twice the power the impact is
//!   `(1 - distance / (2 x power)) x exposure`, the share of points on its
//!   box ([`EXPOSURE_LIFT`] higher than evenly spaced) that see the blast
//!   centre, and it takes
//!   `(impact^2 + impact) / 2 x 7 x 2 x power + 1` damage (none when the
//!   source is in water) as a hurt with the usual hurt knockback away from
//!   the actor that lit it, else the exploding actor. Then it is pushed by
//!   `impact x (1 - knockback resistance)`, worn armour's included, from the
//!   centre towards its eyes (a mob's: [`PUSH_HEIGHT_RATIO`] of its height)
//!   (`tnt_knock.json`, `tnt_player.json`). A player is not hurt by an
//!   explosion with a source actor at peaceful, but still pushed.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;

use super::block_drops::{as_own, pop_resource, popped_drops};
use super::blocks::together::together;
use super::client_packets::permissions::may_hurt;
use super::containers;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{PhysicsBody, Player, Position, Velocity};
use crate::entity::loose_harm::{self, Harm};
use crate::entity::mob::MobKind;
use crate::entity::mob::attributes::worn_knockback_resistance;
use crate::entity::mob::combat::enchant_armour::blast_push;
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::state::Dead;
use crate::entity::painting;
use crate::entity::player_life::sleep::SLEEP_EYE_HEIGHT;
use crate::entity::systems::{BlockSource, LayeredBlocks};
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::registry::collision::Aabb;
use crate::server::game::vibration::{GameEvent, Vibration, emit};
use crate::world::rules::{Difficulty, GameRules};

mod cells;
mod targets;
mod viewers;

pub(crate) use cells::Sight;
use cells::{CellCache, SightScratch};
pub(crate) use targets::BlastIndex;
pub(crate) use viewers::fire_charge_lit;

#[cfg(test)]
mod tests;

/// Rays per edge of the ray grid.
const GRID: usize = 16;
/// A ray's starting strength is `power x (BASE + SPREAD x U)`.
const RAY_BASE: f32 = 0.7;
const RAY_SPREAD: f32 = 0.6;
/// Length of one ray step, in blocks.
const STEP: f32 = 0.3;
/// Strength a ray loses on every step.
const STEP_COST: f32 = 0.225;
/// A block costs `(resistance + OFFSET) x FACTOR` per step inside it.
const RESISTANCE_OFFSET: f32 = 0.3;
const RESISTANCE_FACTOR: f32 = 0.3;
/// Damage of an impact of 1 per block of radius, before the constant 1.
const DAMAGE_FACTOR: f64 = 7.0;
/// Drops gather into stacks of this many items, and this many more for
/// every [`GATHER_STEP`] stacks gathered (BDS 1.26.51, `tnt_drops.json`:
/// 210 dirt drops make four stacks of 32, one of 17, four of 16 and one of
/// 1, the 32s and the 17 started by the first blocks broken).
const GATHER_STACK: u32 = 16;
const GATHER_STEP: usize = 10;
/// An explosion pushes a mob towards this fraction of its height above its
/// feet (BDS 1.26.51 `tnt_knock.json`: pigs and husks, from the push's
/// direction; a player is pushed towards its eyes, 1.62 of 1.8). Not the
/// mobs' eye height of their sounds, 0.85.
pub(crate) const PUSH_HEIGHT_RATIO: f64 = 0.9;
/// How far above its even spacing up a target's box each exposure point
/// lies, whatever the box's height (BDS 1.26.51 `tnt_raised.json`,
/// `tnt_edge.json`: the exposures of 100 pigs on the floor, blocks, slabs and
/// ledges, 6 of them babies, all follow from a lift of 0.100 to 0.102, and
/// the iron golems of `tnt_hits.json` from 0.10 to 0.13; without it a point
/// at the feet sees nothing over the block the target stands on).
const EXPOSURE_LIFT: f64 = 0.1;
/// One reached cell in this many catches fire (`tnt_anchor.json`: 254 of
/// 709 cells on a solid block).
const FIRE_CHANCE: u32 = 3;

/// The random source of explosions (ray strengths, the sampled block
/// particles, drops and fire, a primed TNT's direction), its own: drawing
/// them from [`crate::entity::EntityRandom`] moved every later entity roll
/// whenever something exploded. Seeded from entropy.
#[derive(Resource)]
pub(crate) struct ExplosionRandom(pub(crate) StdRng);

impl Default for ExplosionRandom {
    fn default() -> Self {
        Self(StdRng::from_entropy())
    }
}

impl ExplosionRandom {
    pub(crate) fn seeded(seed: u64) -> Self {
        Self(StdRng::seed_from_u64(seed))
    }
}

/// The blocks explosions test, resolved against the block registry once
/// ([`Self::of`] caches them in the world).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExplosionBlocks {
    air: u32,
    /// The fire explosions set.
    fire: Option<u32>,
    /// TNT's block states (first, last): primed instead of dropped.
    tnt: Option<(u32, u32)>,
    /// The block a piston moves something as.
    moving: Option<u32>,
}

impl ExplosionBlocks {
    /// The blocks in `registry`; `None` when it has no air.
    pub(crate) fn resolve(registry: &BlockRegistry) -> Option<Self> {
        Some(Self {
            air: registry.default_state_id_by_name("minecraft:air")?,
            fire: registry.default_state_id_by_name("minecraft:fire"),
            tnt: registry
                .get_by_name("minecraft:tnt")
                .map(|entry| (entry.min_state_id, entry.max_state_id)),
            moving: registry.default_state_id_by_name("minecraft:moving_block"),
        })
    }

    /// The blocks of the world's registry, resolved on first use.
    pub(crate) fn of(world: &mut World) -> Option<Self> {
        if let Some(blocks) = world.get_resource::<Self>() {
            return Some(*blocks);
        }
        let blocks = Self::resolve(world.registry())?;
        world.insert_resource(blocks);
        Some(blocks)
    }

    pub(crate) fn is_tnt(&self, state: u32) -> bool {
        self.tnt
            .is_some_and(|(first, last)| (first..=last).contains(&state))
    }
}

/// The directions of the rays: from the centre through every cell on the
/// grid's outer shell.
fn ray_directions() -> impl Iterator<Item = glam::Vec3> {
    let last = (GRID - 1) as f32;
    (0..GRID).flat_map(move |i| {
        (0..GRID).flat_map(move |j| {
            (0..GRID).filter_map(move |k| {
                let shell = [i, j, k].iter().any(|&n| n == 0 || n == GRID - 1);
                shell.then(|| {
                    (glam::Vec3::new(i as f32, j as f32, k as f32) / last * 2.0 - glam::Vec3::ONE)
                        .normalize()
                })
            })
        })
    })
}

/// What a ray meets in one cell: the resistance it pays, and whether the
/// cell breaks while the ray is still strong (a waterlogged block never
/// does).
fn cell_cost(blocks: &impl LayeredBlocks, cell: IVec3, air: u32) -> Option<(f32, bool)> {
    let registry = blocks.registry();
    let resistance_of = |state: u32| {
        registry
            .get_by_runtime_id(state)
            .map_or(f32::MAX, |entry| entry.resistance)
    };
    let Some(state) = blocks.block_at(cell) else {
        return Some((f32::MAX, false));
    };
    if state == air {
        return None;
    }
    let water = blocks
        .second_layer_at(cell)
        .filter(|layer| registry.liquid_state(*layer).is_some());
    Some(match water {
        Some(water) => (resistance_of(state).max(resistance_of(water)), false),
        None => (resistance_of(state), true),
    })
}

#[derive(Clone, Copy, Default)]
struct RayCell {
    cost: Option<(f32, bool)>,
    broken: u32,
    reached: u32,
}

#[derive(Default)]
struct Rays {
    stamp: u32,
    costs: CellCache<RayCell>,
    outside: rustc_hash::FxHashMap<IVec3, RayCell>,
    broken: Vec<IVec3>,
}

/// The blocks an explosion of `power` at `centre` breaks, in the order the
/// rays reach them (each once), and every cell the rays reached (`reached`,
/// where fire can catch).
pub(crate) fn blasted_blocks(
    blocks: &impl LayeredBlocks,
    ids: &ExplosionBlocks,
    centre: DVec3,
    power: f32,
    max_resistance: f32,
    rng: &mut impl Rng,
    reached: Option<&mut Vec<IVec3>>,
) -> Vec<IVec3> {
    let mut rays = Rays::default();
    rays.costs.reset(centre, ray_length(power));
    rays.trace(blocks, ids, centre, power, max_resistance, rng, reached);
    rays.broken
}

/// The strongest ray in the open, with a step to spare.
fn ray_length(power: f32) -> f64 {
    f64::from(power * (RAY_BASE + RAY_SPREAD) / STEP_COST * STEP + STEP)
}

impl Rays {
    /// Record cells in first-hit order even when several rays reach them.
    #[allow(clippy::too_many_arguments)]
    fn trace(
        &mut self,
        blocks: &impl LayeredBlocks,
        ids: &ExplosionBlocks,
        centre: DVec3,
        power: f32,
        max_resistance: f32,
        rng: &mut impl Rng,
        mut reached: Option<&mut Vec<IVec3>>,
    ) {
        let start = centre.as_vec3();
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.costs.reset(centre, ray_length(power));
            self.stamp = 1;
        }
        self.broken.clear();
        self.outside.clear();
        static DIRECTIONS: std::sync::LazyLock<Vec<glam::Vec3>> =
            std::sync::LazyLock::new(|| ray_directions().collect());
        for &direction in DIRECTIONS.iter() {
            let mut strength = power * (RAY_BASE + RAY_SPREAD * rng.r#gen::<f32>());
            let step = direction * STEP;
            let mut point = start;
            while strength > 0.0 {
                let cell = point.floor().as_ivec3();
                let read = || RayCell {
                    cost: cell_cost(blocks, cell, ids.air),
                    ..Default::default()
                };
                let visited = self
                    .costs
                    .entry(cell, read)
                    .unwrap_or_else(|| self.outside.entry(cell).or_insert_with(read));
                let loss = visited.cost.map(|(resistance, breaks)| {
                    (
                        (resistance.min(max_resistance) + RESISTANCE_OFFSET) * RESISTANCE_FACTOR,
                        breaks,
                    )
                });
                // Keep the two f32 subtractions and the rounded position of every step.
                loop {
                    if let Some((cost, breaks)) = loss {
                        strength -= cost;
                        if breaks && strength > 0.0 && visited.broken != self.stamp {
                            visited.broken = self.stamp;
                            self.broken.push(cell);
                        }
                    }
                    if strength > 0.0
                        && visited.reached != self.stamp
                        && let Some(reached) = reached.as_deref_mut()
                    {
                        visited.reached = self.stamp;
                        reached.push(cell);
                    }
                    point += step;
                    strength -= STEP_COST;
                    if !(strength > 0.0 && point.floor().as_ivec3() == cell) {
                        break;
                    }
                }
            }
        }
    }
}

/// The exposure grid's last point need not be the upper corner of the body.
struct Samples {
    min: DVec3,
    size: DVec3,
    step: DVec3,
    offset: DVec3,
}

impl Samples {
    /// Keep the horizontal centring and vertical lift of the traced points.
    fn new(aabb: &Aabb) -> Self {
        let size = aabb.max - aabb.min;
        let step = DVec3::ONE / (size * 2.0 + DVec3::ONE);
        let shift = |step: f64| (1.0 - (1.0 / step).floor() * step) / 2.0;
        Self {
            min: aabb.min,
            size,
            step,
            offset: DVec3::new(shift(step.x), EXPOSURE_LIFT, shift(step.z)),
        }
    }

    /// Both the certificate and the ray must round the point the same way.
    fn point(&self, t: DVec3) -> DVec3 {
        self.min + self.size * t + self.offset
    }

    /// Repeated addition can land either side of an integer boundary.
    fn span(&self) -> Option<(IVec3, IVec3)> {
        if !self.step.is_finite() || self.step.min_element() <= 0.0 {
            return None;
        }
        let last = |step: f64| {
            let mut t = 0.0;
            while t + step <= 1.0 {
                t += step;
            }
            t
        };
        let first = self.point(DVec3::ZERO);
        let last = self.point(self.step.map(last));
        (first.is_finite() && last.is_finite()).then(|| {
            (
                first.min(last).floor().as_ivec3(),
                first.max(last).floor().as_ivec3(),
            )
        })
    }

    /// The exact fraction of unobstructed grid points.
    fn trace(&self, mut clear: impl FnMut(DVec3) -> bool) -> f64 {
        let (mut seen, mut total) = (0u32, 0u32);
        let mut x = 0.0;
        while x <= 1.0 {
            let mut y = 0.0;
            while y <= 1.0 {
                let mut z = 0.0;
                while z <= 1.0 {
                    if clear(self.point(DVec3::new(x, y, z))) {
                        seen += 1;
                    }
                    total += 1;
                    z += self.step.z;
                }
                y += self.step.y;
            }
            x += self.step.x;
        }
        f64::from(seen) / f64::from(total)
    }
}

/// Try one certificate for the whole group before checking individual targets.
fn open_blast(sight: &mut Sight<'_, impl BlockSource>, centre: DVec3, targets: &[Target]) -> bool {
    let mut min = centre.floor().as_ivec3();
    let mut max = min;
    for target in targets {
        let Some((first, last)) = Samples::new(&target.aabb).span() else {
            return false;
        };
        min = min.min(first);
        max = max.max(last);
    }
    centre.is_finite() && sight.open(min, max)
}

/// The share of sample points on `aabb` with a clear line to `centre`.
pub(crate) fn exposure(sight: &mut Sight<'_, impl BlockSource>, centre: DVec3, aabb: &Aabb) -> f64 {
    let samples = Samples::new(aabb);
    let Some((first, last)) = samples.span() else {
        return 0.0;
    };
    let cell = centre.floor().as_ivec3();
    if centre.is_finite() && sight.open(first.min(cell), last.max(cell)) {
        return 1.0;
    }
    samples.trace(|point| sight.clear(point, centre))
}

/// The impact on an actor `distance` blocks from an explosion of `power`
/// that sees `exposure` of it; 0 out of reach.
pub(crate) fn impact(distance: f64, power: f32, exposure: f64) -> f64 {
    let radius = 2.0 * f64::from(power);
    if distance > radius {
        return 0.0;
    }
    (1.0 - distance / radius) * exposure
}

/// The damage an actor takes from an explosion of `power` with `impact`.
pub(crate) fn damage(impact: f64, power: f32) -> f32 {
    let radius = 2.0 * f64::from(power);
    ((impact * impact + impact) / 2.0 * DAMAGE_FACTOR * radius + 1.0) as f32
}

/// Where an actor `height` tall with its feet at `feet` explodes: a
/// sixteenth of its height above its feet. The rays, the lines of sight and
/// the push start here (BDS 1.26.51: the TNT blast sweep's destroyed counts,
/// the explosion packets and every push of `tnt_player.json` fit this point
/// and not the feet or the middle of the actor); the distances do not
/// ([`damage_centre`]).
pub(crate) fn blast_centre(feet: DVec3, height: f64) -> DVec3 {
    feet + DVec3::Y * (height / 16.0)
}

/// Where the distances to the targets of an exploding actor are measured
/// from: its middle (BDS 1.26.51 `tnt_knock.json`, `tnt_player.json`: every
/// damage in the open fits it within 0.01, while from the blast centre each
/// comes out 0.1 to 0.6 too high).
pub(crate) fn damage_centre(feet: DVec3, height: f64) -> DVec3 {
    feet + DVec3::Y * (height / 2.0)
}

/// How far above its feet a creeper's distances are measured from, not from
/// its middle, 0.9 up (BDS 1.26.51 `creeper_hits.json`, `creeper_player.json`:
/// 88 damages of normal and charged creepers on pigs and the player).
pub(crate) const CREEPER_DAMAGE_HEIGHT: f64 = 1.62;

/// A mob's distance for its impact: from `centre` to its feet, less half
/// its width. A player's is the plain distance to its feet
/// ([`Target::distance`]; BDS 1.26.51 `tnt_player.json`).
pub(crate) fn distance(centre: DVec3, feet: DVec3, width: f64) -> f64 {
    (centre.distance(feet) - width / 2.0).max(0.0)
}

/// The push an explosion gives an actor with `impact` whose eyes are at
/// `eyes`: from the centre towards the eyes, `impact x (1 - resistance)`
/// long (BDS 1.26.51 `tnt_knock.json`, `tnt_player.json`: each first
/// motion is the hurt knockback plus this push).
pub(crate) fn push(centre: DVec3, eyes: DVec3, impact: f64, resistance: f32) -> DVec3 {
    let share = (1.0 - f64::from(resistance)).max(0.0);
    (eyes - centre).normalize_or_zero() * impact * share
}

/// The actor an explosion comes from (removed once it exploded).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BlastSource {
    pub entity: Entity,
    /// Where it stood: the hurt knockback of an actor nobody lit pushes
    /// away from here.
    pub feet: DVec3,
    /// It was in water: the explosion breaks no blocks and deals no damage.
    pub in_water: bool,
    /// The player who lit it: the hurt's attacker, its knockback pushes
    /// away from them.
    pub igniter: Option<Entity>,
}

/// The player who lit a primed TNT (flint and steel, a fire charge).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Igniter(pub Entity);

/// One explosion in the live world.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Blast {
    /// Where it explodes: the rays, the lines of sight and the push start
    /// here ([`blast_centre`] of an exploding actor).
    pub centre: DVec3,
    /// Where the distances to its targets are measured from
    /// ([`damage_centre`] of an exploding actor, [`CREEPER_DAMAGE_HEIGHT`] up a
    /// creeper, else the centre).
    pub damage_centre: DVec3,
    pub power: f32,
    /// The actor that exploded: its explosion is an entity explosion;
    /// without one it is a block explosion.
    pub source: Option<BlastSource>,
    pub breaks_blocks: bool,
    pub causes_fire: bool,
    /// Cap on a block's explosion resistance.
    pub max_resistance: f32,
    pub damage_scaling: f32,
    pub knockback_scaling: f32,
    /// The chance each drop of a broken block is kept.
    pub drop_chance: f32,
    /// The level sound viewers hear.
    pub sound: std::sync::Arc<str>,
}

impl Blast {
    /// The chance a drop survives an explosion of `power` that is not a
    /// TNT's (or a TNT's with `tntExplosionDropDecay` on): one in the power
    /// (BDS 1.26.51 `tnt_decay.json`: 879 of 3453 blocks at power 4).
    pub(crate) fn decayed_drops(power: f32) -> f32 {
        if power > 0.0 {
            (1.0 / power).min(1.0)
        } else {
            1.0
        }
    }

    fn in_water(&self) -> bool {
        self.source.is_some_and(|source| source.in_water)
    }

    /// How far it reaches actors.
    fn reach(&self) -> f64 {
        2.0 * f64::from(self.power)
    }
}

/// The width and height of a sleeping player's box (`actor_data`).
const SLEEPER_BOX: f64 = 0.2;
/// The height of a bed's collision box.
const MATTRESS_HEIGHT: f64 = 0.5625;

/// A target of the actor pass: where it stands, its box and the point the
/// push aims at (a player's eyes, [`PUSH_HEIGHT_RATIO`] of a mob's height).
pub(crate) struct Target {
    pub(crate) entity: Entity,
    pub(crate) feet: DVec3,
    pub(crate) eyes: DVec3,
    width: f64,
    pub(crate) aabb: Aabb,
    player: bool,
    /// A dropped item or an orb.
    loose: bool,
}

impl Target {
    /// The player `entity` with its eyes at `eyes` (its `Position`).
    pub(crate) fn player(entity: Entity, eyes: DVec3) -> Self {
        let feet = eyes - DVec3::Y * PLAYER_EYE_HEIGHT;
        Self {
            entity,
            feet,
            eyes,
            width: PLAYER_BOX_WIDTH,
            aabb: Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT),
            player: true,
            loose: false,
        }
    }

    /// The player `entity` asleep with its `Position` at `eyes`: the box
    /// its viewers are sent, lying on the mattress. Not measured on BDS.
    pub(crate) fn sleeper(entity: Entity, eyes: DVec3) -> Self {
        let feet = eyes - DVec3::Y * (SLEEP_EYE_HEIGHT - MATTRESS_HEIGHT);
        Self {
            entity,
            feet,
            eyes,
            width: SLEEPER_BOX,
            aabb: Aabb::from_feet(feet, SLEEPER_BOX, SLEEPER_BOX),
            player: true,
            loose: false,
        }
    }

    /// The mob `entity` standing at `feet` with `body`.
    pub(crate) fn mob(entity: Entity, feet: DVec3, body: &PhysicsBody) -> Self {
        Self {
            entity,
            feet,
            eyes: feet + DVec3::Y * body.height * PUSH_HEIGHT_RATIO,
            width: body.width,
            aabb: Aabb::from_feet(feet, body.width, body.height),
            player: false,
            loose: false,
        }
    }

    /// The dropped item or orb `entity`, hit as a mob of its size would be (not
    /// measured on BDS).
    fn loose(entity: Entity, feet: DVec3, body: &PhysicsBody) -> Self {
        Self {
            loose: true,
            ..Self::mob(entity, feet, body)
        }
    }

    /// Its distance for the impact: a player's plain distance to its feet
    /// (BDS 1.26.51 `tnt_player.json`), a mob's less half its width.
    pub(crate) fn distance(&self, centre: DVec3) -> f64 {
        if self.player {
            centre.distance(self.feet)
        } else {
            distance(centre, self.feet, self.width)
        }
    }
}

/// Buffers are borrowed for one blast, including all the block updates it fires.
#[derive(Resource, Default)]
struct ExplosionScratch {
    rays: Rays,
    reached: Vec<IVec3>,
    near: Vec<Entity>,
    targets: Vec<Target>,
    exposures: Vec<f64>,
    sight: SightScratch,
    particles: Vec<IVec3>,
    debris: Debris,
}

#[derive(Default)]
struct Debris {
    changed: Vec<IVec3>,
    drops: GatheredDrops,
    spilled: Vec<(IVec3, containers::BrokenContainer)>,
    held: Vec<(IVec3, super::utility::Broken)>,
}

/// Run `blast`: hurt and push the actors around it, tell the viewers, then
/// break the blocks its rays reach (each drops what it drops by hand,
/// without the correct tool, and ore its experience; an infested block lets
/// its silverfish out, whatever the explosion's drops decay to; TNT among them
/// is primed) and set its fire.
pub(crate) fn explode(world: &mut World, blast: &Blast) {
    if blast.power <= 0.0 {
        return;
    }
    let ids = if (blast.breaks_blocks || blast.causes_fire) && !blast.in_water() {
        ExplosionBlocks::of(world)
    } else {
        None
    };
    // A nested explosion can borrow its own buffers while these are in use.
    let mut scratch = std::mem::take(&mut *world.get_resource_or_init::<ExplosionScratch>());
    scratch.reached.clear();
    scratch.rays.broken.clear();
    if let Some(ids) = &ids {
        world.init_resource::<ExplosionRandom>();
        world.resource_scope(|world, mut rng: Mut<ExplosionRandom>| {
            scratch
                .rays
                .costs
                .reuse(world, blast.centre, ray_length(blast.power));
            scratch.rays.trace(
                &*world,
                ids,
                blast.centre,
                blast.power,
                blast.max_resistance,
                &mut rng.0,
                blast.causes_fire.then_some(&mut scratch.reached),
            );
        });
    }
    let blocks = &mut scratch.rays.broken;
    if !blast.breaks_blocks {
        blocks.clear();
    }
    if let Some(ids) = &ids
        && !tnt_explodes(world)
    {
        blocks.retain(|&pos| world.block_at(pos).is_none_or(|state| !ids.is_tnt(state)));
    }
    let heard = Vibration {
        event: GameEvent::Explode,
        at: blast.centre,
        source: None,
    };
    emit(world, heard, None);
    hurt_actors(world, blast, &mut scratch);
    take_paintings_down(world, blast, &mut scratch);
    viewers::explosion(world, blast, &scratch.rays.broken, &mut scratch.particles);
    if let Some(ids) = ids {
        together(world, |world| {
            break_blocks(
                world,
                &ids,
                blast,
                &scratch.rays.broken,
                &scratch.reached,
                &mut scratch.debris,
            );
        });
    }
    *world.resource_mut::<ExplosionScratch>() = scratch;
}

/// The hurt an actor `distance` from the blast, seeing `seen` of it, takes,
/// and the impact that pushes it (scaled by the blast's knockback scaling;
/// the damage uses the unscaled impact). An explosion whose source is in
/// water deals no damage, still hurting (BDS 1.26.51 `tnt_water.json`: a
/// 0 damage event with its knockback).
fn hit_for(world: &World, blast: &Blast, distance: f64, seen: f64) -> (Hit, f64) {
    let impact = impact(distance, blast.power, seen);
    // A player who lit the TNT and has left since is no attacker: the TNT
    // then hurts as one nobody lit.
    let igniter = blast
        .source
        .and_then(|source| source.igniter)
        .filter(|igniter| world.get::<Player>(*igniter).is_some());
    let knockback_from = blast.source.map(|source| {
        igniter
            .and_then(|igniter| crate::entity::geometry::feet_position(world, igniter))
            .unwrap_or(source.feet)
    });
    let hit = Hit {
        damage: if blast.in_water() {
            0.0
        } else {
            damage(impact, blast.power) * blast.damage_scaling
        },
        cause: if blast.source.is_some() {
            ActorDamageCause::EntityExplosion
        } else {
            ActorDamageCause::BlockExplosion
        },
        attacker: igniter.or_else(|| own_attacker(world, blast)),
        by_player: igniter.is_some(),
        knockback_from,
        knockback_power: KnockbackPower::DEFAULT,
    };
    (hit, impact * f64::from(blast.knockback_scaling))
}

/// The exploding actor as the attacker of an explosion no player answers for:
/// a creeper, whose damage to players then goes by the difficulty as any mob's
/// does (BDS 1.26.51 `creeper_player.json`). BDS names a TNT too, but does not
/// scale its damage (`tnt_player.json`); here it stays unnamed.
fn own_attacker(world: &World, blast: &Blast) -> Option<Entity> {
    let source = blast.source?.entity;
    world
        .get::<MobKind>(source)
        .is_some_and(|kind| kind.0.native.explodes_at_feet)
        .then_some(source)
}

/// Healthless vehicles and cushions still react to hits. Shells and crystals resist pushes.
fn push_only(world: &World, entity: Entity) -> bool {
    use crate::entity::components::{ArmourInventory, Health};
    use crate::entity::mob::attributes::KnockbackResistance;
    use crate::entity::mob::gear::MobEquipment;

    let Ok(actor) = world.get_entity(entity) else {
        return false;
    };
    !actor.contains::<Health>()
        && !actor.contains::<crate::entity::vehicle::Vehicle>()
        && !actor.contains::<crate::entity::cushion::Cushion>()
        && !actor.contains::<crate::entity::mob::life::shulker::Shell>()
        && !actor.contains::<crate::entity::end_crystal::EndCrystal>()
        && !actor.contains::<KnockbackResistance>()
        && !actor.contains::<ArmourInventory>()
        && !actor.contains::<MobEquipment>()
        && crate::entity::mob::mounts::storage::body_armour(world, entity).is_none()
}

#[cfg(test)]
thread_local! {
    static MOB_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Damage and push every actor within reach. How much of each the blast
/// sees is worked out for all of them first, on the blocks as they stand
/// when it goes off.
fn hurt_actors(world: &mut World, blast: &Blast, scratch: &mut ExplosionScratch) {
    use crate::entity::player_life::hurt;
    // BDS 1.26.51 `tnt_player.json`: at peaceful a TNT hurts no player,
    // while a respawn anchor's explosion does (`tnt_anchor.json`).
    let spares_players = blast.source.is_some()
        && world
            .get_resource::<Difficulty>()
            .is_some_and(|difficulty| *difficulty == Difficulty::Peaceful);
    BlastIndex::targets(world, blast, &mut scratch.near, &mut scratch.targets);
    if scratch.targets.is_empty() {
        return;
    }
    let mut sight = Sight::reuse(
        &*world,
        blast.centre,
        blast.reach(),
        std::mem::take(&mut scratch.sight),
    );
    scratch.exposures.clear();
    if open_blast(&mut sight, blast.centre, &scratch.targets) {
        scratch.exposures.resize(scratch.targets.len(), 1.0);
    } else {
        scratch.exposures.extend(
            scratch
                .targets
                .iter()
                .map(|target| exposure(&mut sight, blast.centre, &target.aabb)),
        );
    }
    scratch.sight = sight.scratch;
    for (target, &seen) in scratch.targets.iter().zip(&scratch.exposures) {
        let distance = target.distance(blast.damage_centre);
        let (hit, impact) = hit_for(world, blast, distance, seen);
        // It spares whom the player who lit it may not hurt.
        let lit = hit.attacker.filter(|_| hit.by_player);
        if lit.is_some_and(|igniter| !may_hurt(world, igniter, target.entity)) {
            continue;
        }
        if target.loose {
            if !loose_harm::hurt(world, target.entity, hit.damage, Harm::Blast)
                && let Some(mut velocity) = world.get_mut::<Velocity>(target.entity)
            {
                velocity.0 += push(blast.centre, target.eyes, impact, 0.0);
            }
            continue;
        }
        let resistance = if target.player {
            if !spares_players {
                if hit.attacker == Some(target.entity) {
                    hurt::hurt_player_by_own_act(world, target.entity, &hit);
                } else {
                    // Beds and anchors: a dragon respawn has no actor either, but
                    // lights nothing.
                    let extras = hurt::PlayerHit {
                        by_bed: blast.source.is_none() && blast.causes_fire,
                        ..Default::default()
                    };
                    hurt::apply_player_hit(world, target.entity, &hit, extras);
                }
            }
            hurt::worn_knockback_resistance(world, target.entity)
        } else if push_only(world, target.entity) {
            if let Some(mut velocity) = world.get_mut::<Velocity>(target.entity) {
                velocity.0 += push(blast.centre, target.eyes, impact, 0.0);
            }
            continue;
        } else {
            #[cfg(test)]
            MOB_HITS.set(MOB_HITS.get() + 1);
            hurt_mob(world, target.entity, hit);
            worn_knockback_resistance(world, target.entity)
        };
        let push = push(blast.centre, target.eyes, impact, resistance.value())
            * blast_push(world, target.entity);
        if target.player {
            if world.get::<Dead>(target.entity).is_none() {
                hurt::push_player(world, target.entity, push);
            }
        } else if let Some(mut velocity) = world.get_mut::<Velocity>(target.entity) {
            velocity.0 += push;
        }
    }
}

/// Paintings the blast reaches and sees come off their walls (as other actors
/// it hurts; not measured on BDS). In water it hurts nothing.
fn take_paintings_down(world: &mut World, blast: &Blast, scratch: &mut ExplosionScratch) {
    if blast.in_water() {
        return;
    }
    let near = painting::within(world, blast.damage_centre, blast.reach());
    if near.is_empty() {
        return;
    }
    let mut sight = Sight::reuse(
        &*world,
        blast.centre,
        blast.reach(),
        std::mem::take(&mut scratch.sight),
    );
    scratch.near.clear();
    scratch.near.extend(
        near.into_iter()
            .filter(|(_, aabb)| exposure(&mut sight, blast.centre, aabb) > 0.0)
            .map(|(painting, _)| painting),
    );
    scratch.sight = sight.scratch;
    for &painting in &scratch.near {
        painting::take_down(world, painting, true);
    }
}

/// The drops of one explosion, gathered before they pop: each stack and
/// the block that started it.
#[derive(Debug, Default)]
pub(crate) struct GatheredDrops(Vec<(IVec3, ItemStack)>);

impl GatheredDrops {
    /// Add `stack`, dropped by the block at `pos`: into the first gathered
    /// stack of the same item with room for it, else as a new stack.
    pub(crate) fn add(&mut self, pos: IVec3, stack: ItemStack) {
        let room = GATHER_STACK * (1 + (self.0.len() / GATHER_STEP) as u32);
        for (_, gathered) in &mut self.0 {
            let cap = room.min(u32::from(gathered.max_stack_size()));
            if gathered.comparable(&stack)
                && u32::from(gathered.count) + u32::from(stack.count) <= cap
            {
                gathered.count += stack.count;
                return;
            }
        }
        self.0.push((pos, stack));
    }

    #[cfg(test)]
    pub(crate) fn into_stacks(self) -> Vec<(IVec3, ItemStack)> {
        self.0
    }
}

/// Whether fire can stand on the block under `pos`: its collision covers
/// the whole top face (BDS 1.26.51 `tnt_anchor.json`: explosion fire shows
/// on dirt and grass, never over air).
fn fire_can_stand(world: &World, pos: IVec3) -> bool {
    let Some(below) = world.block_at(pos - IVec3::Y) else {
        return false;
    };
    crate::registry::collision::block_collision_aabbs(below).any(|aabb| {
        aabb.min.x <= 0.0
            && aabb.min.z <= 0.0
            && aabb.max.x >= 1.0
            && aabb.max.z >= 1.0
            && aabb.max.y >= 1.0
    })
}

/// Break the blasted blocks: TNT is primed (with its short fuse), every
/// other block becomes air and its drops are gathered; then the fire is
/// set, the gathered stacks and the contents of the broken containers pop
/// and the block updates of every change run.
///
/// Provisional: a block in motion stays and lands with what it holds. What BDS
/// makes of one is not measured; here its contents were gone without a trace.
fn break_blocks(
    world: &mut World,
    ids: &ExplosionBlocks,
    blast: &Blast,
    blocks: &[IVec3],
    reached: &[IVec3],
    debris: &mut Debris,
) {
    let Debris {
        changed,
        drops,
        spilled,
        held,
    } = debris;
    for &pos in blocks {
        let Some(state) = world
            .block_at(pos)
            .filter(|state| *state != ids.air && Some(*state) != ids.moving)
        else {
            continue;
        };
        // A container closes its windows, leaves its double chest and hands
        // its contents over before its actor goes with the block.
        let contents = containers::breaking(world, pos);
        let whole = containers::BrokenContainer::is_whole(contents.as_ref());
        spilled.extend(contents.map(|contents| (pos, contents)));
        let broken = crate::server::game::utility::breaking(world, pos);
        crate::server::game::blocks::write_block(world, pos, ids.air, false);
        if ids.is_tnt(state) {
            prime_tnt(world, pos, Some(FROM_EXPLOSION));
        } else if !whole {
            for stack in popped_drops(world, state) {
                let kept = blast.drop_chance >= 1.0
                    || world
                        .get_resource_or_init::<ExplosionRandom>()
                        .0
                        .r#gen::<f32>()
                        < blast.drop_chance;
                if kept {
                    drops.add(pos, as_own(stack, broken.own.as_ref()));
                }
            }
            crate::server::game::blocks::break_other_half(world, pos, state);
            crate::server::game::blocks::destroyed(world, pos, state);
        }
        held.push((pos, broken));
        changed.push(pos);
    }
    if blast.causes_fire
        && let Some(fire) = ids.fire
    {
        for &pos in reached {
            let catches = world
                .get_resource_or_init::<ExplosionRandom>()
                .0
                .gen_range(0..FIRE_CHANCE)
                == 0;
            if catches && world.block_at(pos) == Some(ids.air) && fire_can_stand(world, pos) {
                crate::server::game::blocks::write_block(world, pos, fire, false);
                changed.push(pos);
            }
        }
    }
    for (pos, stack) in drops.0.drain(..) {
        pop_resource(world, pos, stack);
    }
    for (pos, contents) in spilled.drain(..) {
        containers::drop_contents(world, pos, contents);
    }
    for (pos, broken) in held.drain(..) {
        broken.spill(world, pos);
    }
    for pos in changed.drain(..) {
        crate::server::game::block_update::world_changed(world, pos, false);
    }
}

/// Whether the actor standing at `feet` is in water (its block or the
/// water a waterlogged block holds there).
pub(crate) fn in_water(world: &World, feet: DVec3) -> bool {
    let cell = feet.floor().as_ivec3();
    let registry = world.registry();
    [world.block_at(cell), world.second_layer_at(cell)]
        .into_iter()
        .flatten()
        .filter_map(|state| registry.liquid_state(state))
        .any(|liquid| liquid.kind == crate::registry::block::LiquidKind::Water)
}

/// The primed TNT actor.
pub(crate) const PRIMED_TNT: ActorType = ActorType::Tnt;
/// The event that gives a TNT primed by an explosion its short fuse.
const FROM_EXPLOSION: &str = "from_explosion";
/// A newly primed TNT moves off at this horizontal speed in a random
/// direction, and up at [`PRIME_LIFT`] (BDS 1.26.51, `tnt_prime.json`:
/// |(vx, vz)| = 0.02 and vy = 0.2 at the first read).
pub(crate) const PRIME_SPEED: f64 = 0.02;
pub(crate) const PRIME_LIFT: f64 = 0.2;

/// Whether TNT blocks can be primed, by a player, power or an explosion:
/// the `tntExplodes` game rule. With it off each of them leaves the block
/// standing (BDS with the rule off is not measured).
pub(crate) fn tnt_explodes(world: &World) -> bool {
    world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.tnt_explodes)
}

/// Light the TNT block at `pos` for `igniter` (flint and steel or a fire
/// charge): it becomes air and a primed TNT carrying the igniter takes its
/// place (BDS 1.26.51 `tnt_lit.json`: the explosion's hurts name the
/// player as attacker). `false` when `pos` holds no TNT or TNT cannot be
/// primed ([`tnt_explodes`]).
pub(crate) fn light_tnt(world: &mut World, pos: IVec3, igniter: Entity) -> bool {
    let Some(ids) = ExplosionBlocks::of(world) else {
        return false;
    };
    let lit = world.block_at(pos).is_some_and(|state| ids.is_tnt(state)) && tnt_explodes(world);
    if !lit {
        return false;
    }
    crate::server::game::blocks::write_block(world, pos, ids.air, false);
    if let Some(tnt) = prime_tnt(world, pos, None) {
        world.entity_mut(tnt).insert(Igniter(igniter));
    }
    crate::server::game::block_update::world_changed(world, pos, false);
    true
}

/// Whether the TNT `state` goes off when a survival player breaks it: its
/// `explode_bit` is set (Java Edition's unstable TNT; not measured on BDS).
pub(crate) fn goes_off_broken(world: &mut World, state: u32) -> bool {
    use crate::registry::block::StateValue;
    ExplosionBlocks::of(world).is_some_and(|ids| ids.is_tnt(state))
        && tnt_explodes(world)
        && world
            .registry()
            .get_by_runtime_id(state)
            .and_then(|tnt| tnt.state_value(state, "explode_bit"))
            == Some(StateValue::Byte(1))
}

/// Prime the TNT `player` just broke at `pos`.
pub(crate) fn prime_broken(world: &mut World, pos: IVec3, player: Entity) {
    if let Some(tnt) = prime_tnt(world, pos, None) {
        world.entity_mut(tnt).insert(Igniter(player));
    }
}

/// Spawn a primed TNT at the bottom centre of `pos` (the TNT block there is
/// already gone), moving off in a random direction; `event` replaces the
/// spawn event. TNT lit by power plays the fuse sound there first.
pub(crate) fn prime_tnt(world: &mut World, pos: IVec3, event: Option<&str>) -> Option<Entity> {
    use crate::entity::mob::{MobRegistry, SpawnCause, spawn_mob};
    let feet = DVec3::new(
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    );
    let handle = event.and_then(|name| {
        world
            .get_resource::<MobRegistry>()
            .and_then(|registry| registry.get(PRIMED_TNT.name()))
            .and_then(|archetype| archetype.events.event(name))
    });
    let cause = if handle.is_some() {
        SpawnCause::Loaded
    } else {
        SpawnCause::Spawned
    };
    if handle.is_none() {
        let heard = Vibration {
            event: GameEvent::PrimeFuse,
            at: feet,
            source: None,
        };
        emit(world, heard, None);
        viewers::fuse(world, feet);
    }
    let tnt = match spawn_mob(world, PRIMED_TNT.name(), feet, 0.0, cause) {
        Ok(tnt) => tnt,
        Err(error) => {
            tracing::warn!(%error, "primed TNT could not spawn");
            return None;
        }
    };
    if let Some(handle) = handle {
        if let Err(error) = crate::entity::mob::events::fire_event(world, tnt, &handle, None) {
            tracing::warn!(?error, "primed TNT event failed");
        }
        crate::entity::definition::apply_pending_definitions(world);
    }
    let angle = world
        .get_resource_or_init::<ExplosionRandom>()
        .0
        .r#gen::<f64>()
        * std::f64::consts::TAU;
    let motion = DVec3::new(
        -angle.sin() * PRIME_SPEED,
        PRIME_LIFT,
        -angle.cos() * PRIME_SPEED,
    );
    if let Some(mut velocity) = world.get_mut::<Velocity>(tnt) {
        velocity.0 = motion;
    }
    Some(tnt)
}
