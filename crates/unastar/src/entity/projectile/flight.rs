//! Projectile flight: one tick of movement, collision and hit resolution.

use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_identifiers::ActorType;

use super::enchanted;
use super::hit::on_hit;
use super::launch::heading;
use super::{ProjectileConfig, ProjectileFlight, ProjectileRules};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    GameMode, Health, PhysicsBody, Player, Position, Projectile, Rotation, Velocity,
};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::constants::{
    DISAPPEARED_SOUND, PROJECTILE_HIT_INFLATE_DELAY, PROJECTILE_HIT_INFLATE_MAX,
    PROJECTILE_HIT_INFLATE_STEP, PROJECTILE_ROTATION_SMOOTHING, PROJECTILE_VISIBLE_TICK,
    REAPPEARED_SOUND,
};
use crate::entity::mob::net::sound::queue_synced_sound;
use crate::entity::mob::persistence::chunk_at;
use crate::entity::mob::state::Dead;
use crate::entity::systems::OUT_OF_WORLD_DEPTH;
use crate::entity::systems::physics::{collect_block_boxes, living_liquid};
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;
use crate::server::game::player_box;

/// How far every target's box is grown on a projectile's `ticks`-th flight.
fn target_growth(ticks: u64) -> f64 {
    ((ticks as f64 - PROJECTILE_HIT_INFLATE_DELAY) * PROJECTILE_HIT_INFLATE_STEP)
        .clamp(0.0, PROJECTILE_HIT_INFLATE_MAX)
}

/// Where a projectile's flight segment meets `aabb`: the fraction of the
/// segment, 0 when it starts inside.
pub(crate) fn segment_entry(aabb: &Aabb, from: DVec3, delta: DVec3) -> Option<f64> {
    let (mut enter, mut exit) = (0.0f64, 1.0f64);
    for axis in 0..3 {
        let (start, step, min, max) = (from[axis], delta[axis], aabb.min[axis], aabb.max[axis]);
        if step.abs() < 1e-12 {
            if start < min || start > max {
                return None;
            }
            continue;
        }
        let (mut near, mut far) = ((min - start) / step, (max - start) / step);
        if near > far {
            std::mem::swap(&mut near, &mut far);
        }
        enter = enter.max(near);
        exit = exit.min(far);
        if enter > exit {
            return None;
        }
    }
    Some(enter)
}

/// What a projectile hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Target {
    Block,
    Actor(Entity),
}

/// The mobs by the chunk they stand in, so that a projectile looks at those
/// near it only. Made once in a tick with projectiles; one that moves or is
/// gone since is looked up again, one that came is hit from the next tick on.
#[derive(Default)]
struct MobColumns {
    columns: HashMap<(i32, i32), Vec<(usize, Entity)>>,
    /// The widest mob, in blocks.
    widest: f64,
}

impl MobColumns {
    fn fill<'a>(&mut self, mobs: impl Iterator<Item = (Entity, &'a Position, &'a PhysicsBody)>) {
        self.columns.clear();
        self.widest = 0.0;
        for (index, (mob, position, body)) in mobs.enumerate() {
            let column = self.columns.entry(chunk_at(position)).or_default();
            column.push((index, mob));
            self.widest = self.widest.max(body.width);
        }
    }

    /// The mobs whose boxes, grown by `grow`, may reach into `swept`, in the
    /// order they were given.
    fn near(&self, swept: &Aabb, grow: f64, out: &mut Vec<(usize, Entity)>) {
        out.clear();
        let reach = self.widest / 2.0 + grow;
        let column = |at: f64| (at.floor() as i32) >> 4;
        let xs = column(swept.min.x - reach)..=column(swept.max.x + reach);
        let zs = column(swept.min.z - reach)..=column(swept.max.z + reach);
        // One as fast as nothing in the game crosses more columns than there
        // are with mobs in them.
        let across = |range: &RangeInclusive<i32>| i64::from(range.end() - range.start()) + 1;
        if across(&xs) * across(&zs) > self.columns.len() as i64 {
            for ((x, z), mobs) in &self.columns {
                if xs.contains(x) && zs.contains(z) {
                    out.extend(mobs);
                }
            }
        } else {
            for x in xs {
                for z in zs.clone() {
                    out.extend(self.columns.get(&(x, z)).into_iter().flatten());
                }
            }
        }
        out.sort_unstable();
    }
}

/// Reused per-tick buffers.
#[derive(Default)]
pub struct ProjectileScratch {
    due: Vec<(Entity, Arc<ProjectileRules>)>,
    mobs: MobColumns,
    near: Vec<(usize, Entity)>,
    boxes: Vec<Aabb>,
    hits: Vec<(f64, Target)>,
}

/// System (exclusive, `PhysicsSet`, after the living physics step): fly
/// every projectile one tick and resolve its hits.
#[allow(clippy::type_complexity)]
pub fn tick_projectiles(
    world: &mut World,
    projectiles: &mut QueryState<(Entity, &ProjectileConfig), With<Projectile>>,
    mobs: &mut QueryState<
        (Entity, &Position, &PhysicsBody, &MobKind),
        (Without<Dead>, Without<Projectile>),
    >,
    players: &mut QueryState<(Entity, &Position, Option<&GameMode>, Option<&Health>), With<Player>>,
    mut scratch: Local<ProjectileScratch>,
) {
    let scratch = &mut *scratch;
    let mut due = std::mem::take(&mut scratch.due);
    due.extend(
        projectiles
            .iter(world)
            .map(|(entity, config)| (entity, Arc::clone(&config.0))),
    );
    if !due.is_empty() {
        let mobs = mobs.iter(world);
        scratch
            .mobs
            .fill(mobs.map(|(mob, position, body, _)| (mob, position, body)));
    }
    for (projectile, rules) in due.drain(..) {
        step(world, projectile, &rules, mobs, players, scratch);
    }
    scratch.due = due;
}

#[allow(clippy::type_complexity)]
fn step(
    world: &mut World,
    projectile: Entity,
    rules: &ProjectileRules,
    mobs: &mut QueryState<
        (Entity, &Position, &PhysicsBody, &MobKind),
        (Without<Dead>, Without<Projectile>),
    >,
    players: &mut QueryState<(Entity, &Position, Option<&GameMode>, Option<&Health>), With<Player>>,
    scratch: &mut ProjectileScratch,
) {
    use crate::entity::systems::physics::BlockSource;
    let (Some(from), Some(velocity), Some(flight)) = (
        world.get::<Position>(projectile).map(|p| p.0),
        world.get::<Velocity>(projectile).map(|v| v.0),
        world.get::<ProjectileFlight>(projectile).copied(),
    ) else {
        return;
    };
    // Frozen until its chunk loads, like every physics body; a stuck
    // projectile no longer flies.
    let loaded = world.block_at(from.floor().as_ivec3()).is_some();
    let expected = super::pearl::waits(world, projectile, loaded);
    if left_the_world(from.y, &world.build_range(), loaded || expected, rules) {
        world.despawn(projectile);
        return;
    }
    if !loaded || world.get::<super::Stuck>(projectile).is_some() {
        return;
    }
    let now = world.resource::<TickCounter>().current;
    let ticks = now.saturating_sub(flight.launched_tick) + 1;

    let ProjectileScratch {
        mobs: columns,
        near,
        boxes,
        hits,
        ..
    } = scratch;
    hits.clear();
    let to = from + velocity;
    let swept = Aabb::new(from.min(to), from.max(to)).inflate(DVec3::splat(1e-7));
    boxes.clear();
    collect_block_boxes(world, swept, boxes);
    if let Some(t) = boxes
        .iter()
        .filter_map(|b| segment_entry(b, from, velocity))
        .min_by(f64::total_cmp)
    {
        hits.push((t, Target::Block));
    }
    let grow = target_growth(ticks);
    let pierced = enchanted::pierced(world, projectile);
    let candidate = |entity: Entity, actor: ActorType| {
        entity != projectile
            && Some(entity) != flight.owner
            && !rules.ignored.contains(&actor)
            && !pierced.contains(&entity)
    };
    columns.near(&swept, grow, near);
    for &(_, mob) in near.iter() {
        let Ok((entity, position, body, kind)) = mobs.get(world, mob) else {
            continue;
        };
        if !candidate(entity, kind.0.actor_type) {
            continue;
        }
        let aabb = Aabb::from_feet(position.0, body.width, body.height).inflate(DVec3::splat(grow));
        if let Some(t) = segment_entry(&aabb, from, velocity) {
            hits.push((t, Target::Actor(entity)));
        }
    }
    for (entity, eye, mode, health) in players.iter(world) {
        if !candidate(entity, ActorType::Player)
            || mode == Some(&GameMode::Spectator)
            || health.is_some_and(Health::is_dead)
        {
            continue;
        }
        let aabb = player_box(eye.0).inflate(DVec3::splat(grow));
        if let Some(t) = segment_entry(&aabb, from, velocity) {
            hits.push((t, Target::Actor(entity)));
        }
    }
    // Fractions of one segment order like distances from its start.
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut removed = false;
    for &(t, target) in hits.iter() {
        // A mob that teleports from projectiles dodges this one: it flies on.
        if let Target::Actor(actor) = target
            && crate::entity::mob::life::teleport::dodge_projectile(world, actor)
        {
            continue;
        }
        // The effects happen where the segment meets the target: BDS
        // 1.26.51 sends an xp bottle's splash event, orbs and hit sound at
        // the top of the block it fell on.
        let at = from + velocity * t;
        removed |= on_hit(world, projectile, flight.owner, rules, from, at, target);
        // A piercing arrow flies on through an actor it hurt.
        let through = matches!(target, Target::Actor(actor)
            if enchanted::pierced(world, projectile).contains(&actor));
        if removed || !(rules.multiple_targets || through) {
            break;
        }
    }
    // It exploded, which removes it.
    if world.get_entity(projectile).is_err() {
        return;
    }
    if removed {
        // One that breaks before it showed shows where it hit: BDS 1.26.51
        // plays its `reappeared` there, after the hit sound (throwables
        // capture: a snowball thrown at the floor).
        if let Some(&(t, _)) = hits.first()
            && ticks <= PROJECTILE_VISIBLE_TICK
        {
            world
                .entity_mut(projectile)
                .insert(Position(from + velocity * t));
            set_invisible(world, projectile, false);
        }
        world.despawn(projectile);
        return;
    }
    if world.get::<super::Stuck>(projectile).is_some() {
        // It stays where it stuck.
        show_from_visible_tick(world, projectile, ticks);
        return;
    }

    let (width, height) = world
        .get::<RawCollisionBox>(projectile)
        .map_or((0.0, 0.0), |b| (f64::from(b.width), f64::from(b.height)));
    let in_water =
        living_liquid(world, Aabb::from_feet(from, width, height)) == Some(LiquidKind::Water);
    if in_water {
        enchanted::douse(world, projectile);
    }
    let mut next = velocity
        * if in_water {
            rules.liquid_inertia
        } else {
            rules.inertia
        };
    next.y -= rules.gravity;
    if rules.teleport_owner {
        next.y = super::pearl::lift(world, from, velocity.y, next.y);
    }
    let (yaw, pitch) = heading(velocity);
    let mut entity = world.entity_mut(projectile);
    entity.insert((Position(to), Velocity(next)));
    // The head yaw stays as spawned (0): BDS 1.26.51 never sends a
    // projectile's head yaw in its position updates.
    if let Some(mut rotation) = entity.get_mut::<Rotation>() {
        rotation.yaw = lerp_rotation(rotation.yaw, yaw);
        rotation.pitch = lerp_rotation(rotation.pitch, pitch);
    }
    show_from_visible_tick(world, projectile, ticks);
}

/// Whether a projectile at height `y` never comes back: it fell out of the
/// world like any other actor (`despawn_out_of_world`), or nothing pulls it
/// down and it flew over the world or out of the loaded chunks. Without this
/// each would stay in memory for good. A pearl has its chunk loaded, so one that
/// has waited too long for it ends there as well.
fn left_the_world(y: f64, build: &Range<i32>, loaded: bool, rules: &ProjectileRules) -> bool {
    let bottom = f64::from(build.start);
    let top = f64::from(build.end);
    let floats = rules.gravity <= 0.0;
    y < bottom - OUT_OF_WORLD_DEPTH
        || (!loaded && (floats || rules.teleport_owner))
        || (floats && y > top + OUT_OF_WORLD_DEPTH)
}

/// At the end of every flight tick from [`PROJECTILE_VISIBLE_TICK`] on, the
/// projectile is made visible (a change only the first time).
fn show_from_visible_tick(world: &mut World, projectile: Entity, ticks: u64) {
    if ticks >= PROJECTILE_VISIBLE_TICK {
        set_invisible(world, projectile, false);
    }
}

/// Turn `current` towards `target` (degrees) by the smoothing fraction, the
/// short way round.
fn lerp_rotation(current: f32, target: f32) -> f32 {
    let mut delta = (target - current).rem_euclid(360.0);
    if delta >= 180.0 {
        delta -= 360.0;
    }
    current + delta * PROJECTILE_ROTATION_SMOOTHING
}

/// Turn an actor (a projectile, or a mob under invisibility) invisible or
/// visible, as BDS does for any actor: when the state changes, `INVISIBLE`
/// follows `on`, `CAN_SHOW_NAME` the opposite, and the actor plays the
/// synchronised `disappeared` or `reappeared` sound at the centre of its box
/// (data -1).
pub(crate) fn set_invisible(world: &mut World, projectile: Entity, on: bool) {
    let mut entity = world.entity_mut(projectile);
    let Some(mut flags) = entity.get_mut::<ActorFlags>() else {
        return;
    };
    if flags
        .get(actor_flags::INVISIBLE)
        .expect("catalogue flag index")
        == on
    {
        return;
    }
    for (flag, value) in [
        (actor_flags::INVISIBLE, on),
        (actor_flags::CAN_SHOW_NAME, !on),
    ] {
        flags.update(flag, value).expect("catalogue flag index");
    }
    let word = flags.snapshot().words()[0];
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::RESERVED_0, word as i64);
    }
    let Some(feet) = entity.get::<Position>().map(|p| p.0) else {
        return;
    };
    let height = entity
        .get::<RawCollisionBox>()
        .map_or(0.0, |b| f64::from(b.height.max(0.0)));
    let sound = if on {
        DISAPPEARED_SOUND
    } else {
        REAPPEARED_SOUND
    };
    queue_synced_sound(
        world,
        Some(projectile),
        feet + DVec3::Y * (height / 2.0),
        sound,
        -1,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shot of the BDS 1.26.51 ranged sweep that hurt the player, flown
    /// from its measured start and velocity: whenever our rule hits, it hits
    /// on BDS's tick, the first flight being on the tick of the shot. (With
    /// boxes that grow a flight earlier 20 of them hit a tick too soon.)
    #[test]
    fn arrows_hit_on_the_tick_they_did_on_bds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../mob/combat/testdata/bds-1.26.51-ranged.json"
        ))
        .unwrap();
        let vector = |value: &serde_json::Value| {
            DVec3::from_array([0, 1, 2].map(|axis| value[axis].as_f64().unwrap()))
        };
        let (mut same, mut missed) = (0, 0);
        let runs = fixture["runs"].as_object().unwrap().values();
        for (key, item) in runs.flat_map(|items| items.as_object().unwrap()) {
            for shot in item["shots"].as_array().unwrap() {
                let shot_at = shot["t"].as_u64().unwrap();
                let hurt = item["damage"].as_array().unwrap().iter();
                let Some(hit_at) = hurt
                    .map(|hit| hit["t"].as_u64().unwrap())
                    .find(|at| (shot_at..=shot_at + 30).contains(at))
                else {
                    continue;
                };
                let mut at = vector(&shot["position"]);
                let mut velocity = vector(&shot["velocity"]);
                let player = Aabb::from_feet(vector(&shot["player_feet"]), 0.6, 1.8);
                let flight = (1..=30u64).find(|&ticks| {
                    let grown = player.inflate(DVec3::splat(target_growth(ticks)));
                    let hits = segment_entry(&grown, at, velocity).is_some();
                    at += velocity;
                    velocity = velocity * 0.99 - DVec3::Y * 0.05;
                    hits
                });
                match flight {
                    Some(flight) => {
                        assert_eq!(shot_at + flight - 1, hit_at, "{key}: {shot}");
                        same += 1;
                    }
                    None => missed += 1,
                }
            }
        }
        assert!(same >= 480 && missed <= 10, "{same} hits, {missed} misses");
    }
}
