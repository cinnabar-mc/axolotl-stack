//! `minecraft:behavior.summon_entity` and `minecraft:behavior.send_event`:
//! the evoker's spells.
//!
//! A goal picks among its spells that are off cooldown, have the target in
//! range and pass their filter, by `weight`; one that would summon past its
//! `summon_cap` is left out. The caster then stands and faces the target,
//! plays the start sound and holds its casting pose (`CASTING`, with the
//! spell's colour in `DATA_SPELL_CASTING_COLOR`) for `cast_duration`. Each
//! step begins `base_delay` after the one before, plays its sound and
//! summons its actors `delay_per_summon` apart: a circle around the caster,
//! or a line from it toward the target, `size` long.
//!
//! The numbers are the vanilla pack's; no evoker was swept. Provisional, as
//! Java Edition's evoker casts the same spells: a cooldown runs from the
//! start of the cast; a line places its actors at equal steps, the last one
//! `size` away; fangs stand on the highest ground between one block above
//! the higher and one below the lower of caster and target, and none rises
//! where there is none. A cast whose target is gone before its first step
//! ends without effect. The `mobGriefing` rule stops `behavior.send_event`
//! (the vanilla definition has no such filter).

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::body::{SummonShape, SummonTarget};
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::NBTTag;

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{PhysicsBody, Position};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::evocation_fang::spawn_fang;
use crate::entity::mob::components::spell::{SpellBase, SummonStep, Summoned};
use crate::entity::mob::components::{SendEventGoal, SummonEntityGoal};
use crate::entity::mob::constants::SPELL_HEAD_TURN;
use crate::entity::mob::events::{MobFacts, fire_event};
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::persistence::{ActorDecodeError, MobUniqueId, unique_id};
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::systems::physics::collect_block_boxes;
use crate::registry::collision::Aabb;
use crate::world::rules::GameRules;

/// A mob summoned by a spell and the mob that cast it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SummonedBy(pub Entity);

/// The unique id of the mob that cast it, by which the two find each other again after
/// a reload.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Summoner(pub i64);

/// Of ours: how BDS saves whose vex it is is not known.
const SUMMONER: &str = "UnastarSummoner";
/// Ticks between two looks for the summoners that are not here.
const FIND_TICKS: u64 = 20;

pub fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let summoner = world.get::<Summoner>(mob)?;
    Some((SUMMONER, NBTTag::Long(summoner.0.into())))
}

pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    match fields.get(SUMMONER) {
        None => {}
        Some(NBTTag::Long(id)) => {
            world.entity_mut(mob).insert(Summoner(id.0));
        }
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: SUMMONER,
                kind: "a Long",
            });
        }
    }
    Ok(())
}

/// System (exclusive, `EntityLogicSet`): summoned mobs whose summoner is loaded again,
/// or that are themselves, belong to it. Nothing to do while nobody was summoned.
pub fn find_summoners(
    world: &mut World,
    summoned: &mut QueryState<(Entity, &Summoner, Option<&SummonedBy>)>,
    mobs: &mut QueryState<(Entity, &MobUniqueId), With<MobKind>>,
) {
    let now = world.resource::<TickCounter>().current;
    if !now.is_multiple_of(FIND_TICKS) {
        return;
    }
    let lost: Vec<(Entity, i64)> = summoned
        .iter(world)
        .filter(|(_, _, by)| by.is_none_or(|by| world.get_entity(by.0).is_err()))
        .map(|(mob, summoner, _)| (mob, summoner.0))
        .collect();
    if lost.is_empty() {
        return;
    }
    let wanted: HashSet<i64> = lost.iter().map(|(_, id)| *id).collect();
    let here: HashMap<i64, Entity> = mobs
        .iter(world)
        .filter(|(_, id)| wanted.contains(&id.0))
        .map(|(mob, id)| (id.0, mob))
        .collect();
    for (mob, id) in lost {
        if let Some(&summoner) = here.get(&id) {
            belong(world, mob, summoner);
        }
    }
}

/// `mob` was summoned by `caster`, which clients see in its `OWNER`.
fn belong(world: &mut World, mob: Entity, caster: Entity) {
    let owner = super::wire_actor_id(world, caster);
    let mut entity = world.entity_mut(mob);
    entity.insert(SummonedBy(caster));
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::OWNER, owner);
    }
}

/// A spell being cast.
#[derive(Debug, Clone, Copy)]
struct Cast {
    spell: usize,
    target: Entity,
    /// Ticks since it began.
    ticks: u32,
    /// Where the current step's shape is and the way it points.
    aim: Option<Aim>,
}

#[derive(Debug, Clone, Copy)]
struct Aim {
    centre: DVec3,
    /// Radians from +x toward +z.
    angle: f64,
    /// The feet of the lower and the higher of caster and target.
    feet_y: (f64, f64),
}

/// Runtime state of one spell goal.
#[derive(Debug, Default)]
pub struct SpellState {
    /// The tick each spell may be cast again.
    ready: Vec<u64>,
    staged: Option<(usize, Entity)>,
    cast: Option<Cast>,
}

/// What a spell goal asks of the world this tick, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum SpellWork {
    /// Take the casting pose with particles of this colour, or drop it.
    Pose(Option<i32>),
    Sound(&'static str),
    Fang {
        at: DVec3,
        feet_y: (f64, f64),
        yaw: f32,
        life_ticks: u64,
    },
    Mob {
        actor: ActorType,
        at: DVec3,
        event: Option<Arc<str>>,
        cap: Option<(usize, f64)>,
    },
    Event {
        target: Entity,
        event: Arc<str>,
    },
}

impl SpellState {
    fn cooled_down(&self, spell: usize, tick: u64) -> bool {
        self.ready.get(spell).is_none_or(|ready| tick >= *ready)
    }

    /// Begin the staged spell.
    fn begin(&mut self, tick: u64, cooldown: impl Fn(usize) -> u64) -> Option<usize> {
        let (spell, target) = self.staged.take()?;
        if self.ready.len() <= spell {
            self.ready.resize(spell + 1, 0);
        }
        self.ready[spell] = tick + cooldown(spell);
        self.cast = Some(Cast {
            spell,
            target,
            ticks: 0,
            aim: None,
        });
        Some(spell)
    }
}

/// Pick an index of `weights` (index, weight) by weight.
fn weighted(weights: &[(usize, f32)], roll: f32) -> Option<usize> {
    let total: f32 = weights.iter().map(|(_, weight)| weight).sum();
    let mut left = roll * total;
    for &(index, weight) in weights {
        if left < weight {
            return Some(index);
        }
        left -= weight;
    }
    None
}

/// Where the `index`-th of `step`'s actors appears.
fn placed(step: &SummonStep, aim: &Aim, index: u32) -> (DVec3, f64) {
    let count = f64::from(step.count.max(1));
    match step.shape {
        SummonShape::Circle => {
            let angle = aim.angle + TAU * f64::from(index) / count;
            (aim.centre + ray(angle) * step.size, angle)
        }
        SummonShape::Line => {
            let along = step.size * f64::from(index + 1) / count;
            (aim.centre + ray(aim.angle) * along, aim.angle)
        }
    }
}

fn ray(angle: f64) -> DVec3 {
    DVec3::new(angle.cos(), 0.0, angle.sin())
}

impl GoalContext<'_> {
    /// Whether `base` may be cast at `target` this tick.
    fn castable(&self, base: &SpellBase, target: &Candidate) -> bool {
        let distance = self.body.feet.distance(target.pos);
        base.weight > 0.0
            && (base.min_range..=base.max_range).contains(&distance)
            && base.filter.evaluate(&MobFacts {
                world: self.world,
                entity: self.entity,
                other: Some(target.entity),
            })
    }

    /// Whether `step` may summon one more of its mob.
    fn under_cap(&self, step: &SummonStep) -> bool {
        let (Summoned::Mob(actor), Some((cap, radius))) = (&step.summons, step.cap) else {
            return true;
        };
        let near = self
            .nearby
            .mobs_in(self.aabb().inflate(DVec3::splat(radius)))
            .filter(|mob| {
                !mob.dead
                    && mob.feet.distance(self.body.feet) <= radius
                    && is_actor(self.world, mob.entity, *actor)
            })
            .take(cap)
            .count();
        near < cap
    }

    pub(super) fn summon_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<SummonEntityGoal>() else {
            return false;
        };
        let target = self
            .states
            .targets
            .target
            .and_then(|target| Candidate::of(self.world, target));
        let Some(target) = target else {
            return false;
        };
        let weights: Vec<(usize, f32)> = goal
            .spells
            .iter()
            .enumerate()
            .filter(|(index, spell)| {
                self.states.summon.cooled_down(*index, self.tick)
                    && self.castable(&spell.base, &target)
                    && spell.steps.iter().all(|step| self.under_cap(step))
            })
            .map(|(index, spell)| (index, spell.base.weight))
            .collect();
        let chosen = weighted(&weights, self.rng.r#gen());
        self.states.summon.staged = chosen.map(|spell| (spell, target.entity));
        chosen.is_some()
    }

    pub(super) fn summon_start(&mut self) {
        let Some(goal) = self.config::<SummonEntityGoal>() else {
            return;
        };
        let cooldown = |spell: usize| goal.spells[spell].base.cooldown_ticks;
        if let Some(spell) = self.states.summon.begin(self.tick, cooldown) {
            self.begin_cast(&goal.spells[spell].base);
        }
    }

    fn begin_cast(&mut self, base: &SpellBase) {
        self.nav.stop(self.movement);
        let work = &mut self.effects.spells;
        work.extend(base.colour.map(|colour| SpellWork::Pose(Some(colour))));
        work.extend(base.start_sound.map(SpellWork::Sound));
    }

    pub(super) fn summon_can_continue(&self) -> bool {
        let (Some(goal), Some(cast)) = (
            self.config::<SummonEntityGoal>(),
            self.states.summon.cast.as_ref(),
        ) else {
            return false;
        };
        let Some(spell) = goal.spells.get(cast.spell) else {
            return false;
        };
        let last = spell
            .steps
            .iter()
            .map(|step| step.at_tick + step.ticks_apart * step.count.saturating_sub(1))
            .max()
            .unwrap_or(0)
            .max(spell.base.cast_ticks);
        cast.ticks <= last
            && (cast.aim.is_some() || Candidate::of(self.world, cast.target).is_some())
    }

    pub(super) fn summon_tick(&mut self) {
        let (Some(goal), Some(mut cast)) =
            (self.config::<SummonEntityGoal>(), self.states.summon.cast)
        else {
            return;
        };
        let Some(spell) = goal.spells.get(cast.spell) else {
            return;
        };
        let target = Candidate::of(self.world, cast.target);
        if let Some(target) = &target {
            self.look.look_at(target.eye, SPELL_HEAD_TURN);
        }
        for step in spell.steps.iter() {
            let Some(since) = cast.ticks.checked_sub(step.at_tick) else {
                continue;
            };
            if since == 0 {
                self.effects.spells.extend(step.sound.map(SpellWork::Sound));
                cast.aim = self.aim(step, target.as_ref()).or(cast.aim);
            }
            let Some(aim) = &cast.aim else {
                continue;
            };
            for index in due(since, step) {
                let (at, angle) = placed(step, aim, index);
                self.effects.spells.push(match &step.summons {
                    Summoned::Fangs { life_ticks } => SpellWork::Fang {
                        at,
                        feet_y: aim.feet_y,
                        yaw: (angle.to_degrees() - 90.0) as f32,
                        life_ticks: *life_ticks,
                    },
                    Summoned::Mob(actor) => SpellWork::Mob {
                        actor: *actor,
                        at,
                        event: step.event.clone(),
                        cap: step.cap,
                    },
                });
            }
        }
        if cast.ticks == spell.base.cast_ticks && spell.base.colour.is_some() {
            self.effects.spells.push(SpellWork::Pose(None));
        }
        cast.ticks += 1;
        self.states.summon.cast = Some(cast);
    }

    /// Where `step` centres its shape now and which way it points.
    fn aim(&self, step: &SummonStep, target: Option<&Candidate>) -> Option<Aim> {
        let target = target?.feet();
        let feet = self.body.feet;
        let toward = target - feet;
        Some(Aim {
            centre: match step.centre {
                SummonTarget::SelfValue => feet,
                SummonTarget::Target => target,
            },
            angle: toward.z.atan2(toward.x),
            feet_y: (feet.y.min(target.y), feet.y.max(target.y)),
        })
    }

    pub(super) fn summon_stop(&mut self) {
        if self.states.summon.cast.take().is_some() {
            self.effects.spells.push(SpellWork::Pose(None));
        }
    }

    // ----- behavior.send_event -----

    /// Whether mobs may change others (`mobGriefing`).
    fn griefing(&self) -> bool {
        self.world
            .get_resource::<GameRules>()
            .is_none_or(|rules| rules.mob_griefing)
    }

    pub(super) fn send_event_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<SendEventGoal>() else {
            return false;
        };
        if !self.griefing() {
            return false;
        }
        let mut found: Vec<(usize, Entity, f32)> = Vec::new();
        for (index, spell) in goal.spells.iter().enumerate() {
            if !self.states.send_event.cooled_down(index, self.tick) {
                continue;
            }
            let reach = DVec3::splat(spell.base.max_range);
            let feet = self.body.feet;
            let nearest = self
                .nearby
                .mobs_in(self.aabb().inflate(reach))
                .filter(|mob| mob.entity != self.entity && !mob.dead)
                .filter_map(|mob| Candidate::of(self.world, mob.entity))
                .filter(|mob| self.castable(&spell.base, mob))
                .min_by(|a, b| {
                    a.pos
                        .distance_squared(feet)
                        .total_cmp(&b.pos.distance_squared(feet))
                });
            found.extend(nearest.map(|mob| (index, mob.entity, spell.base.weight)));
        }
        let weights: Vec<(usize, f32)> = found
            .iter()
            .enumerate()
            .map(|(at, (_, _, weight))| (at, *weight))
            .collect();
        let chosen = weighted(&weights, self.rng.r#gen()).map(|at| (found[at].0, found[at].1));
        self.states.send_event.staged = chosen;
        chosen.is_some()
    }

    pub(super) fn send_event_start(&mut self) {
        let Some(goal) = self.config::<SendEventGoal>() else {
            return;
        };
        let cooldown = |spell: usize| goal.spells[spell].base.cooldown_ticks;
        if let Some(spell) = self.states.send_event.begin(self.tick, cooldown) {
            self.begin_cast(&goal.spells[spell].base);
        }
    }

    pub(super) fn send_event_can_continue(&self) -> bool {
        let (Some(goal), Some(cast)) = (
            self.config::<SendEventGoal>(),
            self.states.send_event.cast.as_ref(),
        ) else {
            return false;
        };
        let Some(spell) = goal.spells.get(cast.spell) else {
            return false;
        };
        let last = spell.steps.iter().map(|step| step.at_tick).max();
        cast.ticks <= last.unwrap_or(0).max(spell.base.cast_ticks)
            && self.griefing()
            && Candidate::of(self.world, cast.target).is_some()
    }

    pub(super) fn send_event_tick(&mut self) {
        let (Some(goal), Some(mut cast)) =
            (self.config::<SendEventGoal>(), self.states.send_event.cast)
        else {
            return;
        };
        let Some(spell) = goal.spells.get(cast.spell) else {
            return;
        };
        if let Some(target) = Candidate::of(self.world, cast.target) {
            self.look.look_at(target.eye, SPELL_HEAD_TURN);
        }
        for step in spell.steps.iter().filter(|step| step.at_tick == cast.ticks) {
            let work = &mut self.effects.spells;
            work.extend(step.sound.map(SpellWork::Sound));
            work.push(SpellWork::Event {
                target: cast.target,
                event: Arc::clone(&step.event),
            });
        }
        cast.ticks += 1;
        self.states.send_event.cast = Some(cast);
    }

    pub(super) fn send_event_stop(&mut self) {
        if self.states.send_event.cast.take().is_some() {
            self.effects.spells.push(SpellWork::Pose(None));
        }
    }
}

/// The actors of `step` due `since` ticks after it began.
fn due(since: u32, step: &SummonStep) -> std::ops::Range<u32> {
    match step.ticks_apart {
        0 if since == 0 => 0..step.count,
        0 => 0..0,
        apart if since.is_multiple_of(apart) && since / apart < step.count => {
            since / apart..since / apart + 1
        }
        _ => 0..0,
    }
}

fn is_actor(world: &World, mob: Entity, actor: ActorType) -> bool {
    world
        .get::<MobKind>(mob)
        .is_some_and(|kind| kind.0.actor_type == Some(actor))
}

/// Do a spell goal's `work` for `caster`, after the AI tick that asked for
/// it.
pub(super) fn finish(world: &mut World, caster: Entity, work: SpellWork) {
    match work {
        SpellWork::Pose(colour) => {
            let mut entity = world.entity_mut(caster);
            super::set_flag(&mut entity, actor_flags::CASTING, colour.is_some());
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_int(ids::DATA_SPELL_CASTING_COLOR, colour.unwrap_or(0));
            }
        }
        SpellWork::Sound(sound) => {
            if let Some(centre) = body_centre(world, caster) {
                play_level_sound(world, Some(caster), centre, sound, -1);
            }
        }
        SpellWork::Fang {
            at,
            feet_y,
            yaw,
            life_ticks,
        } => {
            if let Some(ground) = fang_ground(world, at, feet_y) {
                spawn_fang(world, Some(caster), ground, yaw, life_ticks);
            }
        }
        SpellWork::Mob {
            actor,
            at,
            event,
            cap,
        } => summon(world, caster, actor, at, event.as_deref(), cap),
        SpellWork::Event { target, event } => send(world, target, &event, caster),
    }
}

/// Where fangs rise at `at`: in the highest block space whose floor is a
/// full block top, from one block above the higher feet down to one below
/// the lower, on top of what stands in it.
fn fang_ground(world: &World, at: DVec3, (low, high): (f64, f64)) -> Option<DVec3> {
    let mut boxes = Vec::new();
    let edge = DVec3::splat(1.0e-4);
    // The highest collision top of the block at `y` under the point.
    let mut top = |y: i32| {
        boxes.clear();
        let cell = Aabb::new(
            at.with_y(f64::from(y)) + edge * DVec3::new(-1.0, 1.0, -1.0),
            at.with_y(f64::from(y + 1)) + edge * DVec3::new(1.0, -1.0, 1.0),
        );
        collect_block_boxes(world, cell, &mut boxes);
        boxes.iter().map(|b| b.max.y).reduce(f64::max)
    };
    let (lowest, highest) = (low.floor() as i32 - 1, high.floor() as i32 + 1);
    (lowest..=highest).rev().find_map(|y| {
        let floor = f64::from(y);
        top(y - 1).filter(|ground| *ground >= floor)?;
        Some(at.with_y(top(y).map_or(floor, |raised| raised.max(floor))))
    })
}

/// Summon one mob for `caster`, unless `cap` of them are around it already.
fn summon(
    world: &mut World,
    caster: Entity,
    actor: ActorType,
    at: DVec3,
    event: Option<&str>,
    cap: Option<(usize, f64)>,
) {
    if world.get::<Dead>(caster).is_some() {
        return;
    }
    let Some(feet) = world.get::<Position>(caster).map(|p| p.0) else {
        return;
    };
    if let Some((cap, radius)) = cap {
        let near = world
            .query_filtered::<(&Position, &MobKind), (With<PhysicsBody>, Without<Dead>)>()
            .iter(world)
            .filter(|(position, kind)| {
                kind.0.actor_type == Some(actor) && position.0.distance(feet) <= radius
            })
            .take(cap)
            .count();
        if near >= cap {
            return;
        }
    }
    let yaw = world
        .get::<crate::entity::components::Rotation>(caster)
        .map_or(0.0, |rotation| rotation.yaw);
    let mob = match spawn_mob(world, actor.name(), at, yaw, SpawnCause::Spawned) {
        Ok(mob) => mob,
        Err(error) => {
            warn!(%error, actor = actor.name(), "A spell's mob cannot be summoned");
            return;
        }
    };
    belong(world, mob, caster);
    let id = unique_id(world, caster);
    world.entity_mut(mob).insert(Summoner(id));
    if let Some(event) = event {
        send(world, mob, event, caster);
        apply_pending_definitions(world);
    }
}

/// Fire `event` on `target` with `caster` as `other`.
fn send(world: &mut World, target: Entity, event: &str, caster: Entity) {
    let Some(handle) = world
        .get::<MobKind>(target)
        .and_then(|kind| kind.0.events.event(event))
    else {
        warn!(%event, "A spell names an event its target does not define");
        return;
    };
    if let Err(error) = fire_event(world, target, &handle, Some(caster)) {
        warn!(%event, %error, "A spell's event failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spell_is_picked_by_weight() {
        let weights = [(0, 3.0), (2, 1.0)];
        assert_eq!(weighted(&weights, 0.0), Some(0));
        assert_eq!(weighted(&weights, 0.74), Some(0));
        assert_eq!(weighted(&weights, 0.76), Some(2));
        assert_eq!(weighted(&[], 0.5), None);
    }
}
