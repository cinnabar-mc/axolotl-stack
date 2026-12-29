//! `minecraft:anger_level` and `minecraft:suspect_tracking`: whom a warden is
//! angry at, how much, and where it was last disturbed.
//!
//! The definition says how much a disturbance angers it, how fast it forgets
//! (a point a second), from where on it is angry and who can be a nuisance.
//! The rest is measured on BDS 1.26.71 (`measured/mobs/warden.json`,
//! `docs/research/warden-bds-1.26.71.md`):
//!
//! - A hurt makes it angry at once ([`hurt`]); who it walks into disturbs it,
//!   once a second ([`TOUCH_TICKS`]).
//! - The first projectile somebody shoots near it angers it little; another
//!   within [`PROJECTILE_TICKS`] counts in full.
//! - After it took a vibration it is deaf for [`DEAF_TICKS`], those the
//!   vibration was on its way included.
//! - Where it was disturbed it remembers until it has been there.
//! - Of those it is angry at it turns on a player first, else on who angers it
//!   most.
//! - Emerging and digging it hears nothing and nothing hurts it.
//!
//! Saved as `Nuisances`, a list of `ActorId` (Long), `Anger` (Int) and
//! `Priority` (Byte), players and mobs alike, as BDS does (`mobs/records.json`
//! has the mobs of three wardens). Somebody who is not there is remembered
//! until its anger runs out.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::SeedableRng;
use rand::rngs::StdRng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::molang::Expr;
use unastar_rules::molang::eval::evaluate_num;
use zuri_nbt::{NBTTag, tag};

use crate::ecs::TickCounter;
use crate::entity::components::{Player, Position};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::{self, Candidate, untargetable_player};
use crate::entity::mob::combat::death::{RewardMolang, last_hit_by_player};
use crate::entity::mob::combat::{Hit, send_actor_event};
use crate::entity::mob::components::warden::{
    AngerConfig, DigGoal, HeartbeatConfig, SniffGoal, SuspectTracking,
};
use crate::entity::mob::constants::{
    ENTITY_PUSH_MIN_DISTANCE, ENTITY_PUSH_REACH, TICKS_PER_SECOND,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::life::anger::head;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::{ActorDecodeError, MobUniqueId, unique_id};
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::server::game::vibration::Heard;
use crate::world::scoreboard::PlayerUniqueId;

/// Ticks it hears nothing from when it took a vibration.
const DEAF_TICKS: u64 = 40;
/// Ticks a projectile is remembered, and how near its shooter must be.
const PROJECTILE_TICKS: u64 = 100;
const SHOOTER_RANGE: f64 = 30.0;
/// Ticks between two touches that anger it.
const TOUCH_TICKS: u64 = 20;
/// No mob farther off than this stands against another.
const WIDEST: f64 = 20.0;
/// It strikes back at once at an attacker this near: BDS did at 4 blocks and not
/// at 6, where between them it stops is a guess.
const STRIKE_BACK_RANGE: f64 = 5.0;
/// Nuisances it keeps apart; the least annoying one makes room. A bound of
/// ours.
const MOST_SUSPECTS: usize = 64;

const NUISANCES: &str = "Nuisances";
const ACTOR: &str = "ActorId";
const ANGER: &str = "Anger";
/// 0 for a player, 1 for a mob.
const PRIORITY: &str = "Priority";

/// The unique id somebody is saved under, by which it is known when it comes
/// back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SavedAs {
    id: i64,
    player: bool,
}

/// Somebody the mob is angry at.
#[derive(Debug, Clone, Copy)]
struct Suspect {
    actor: Entity,
    id: Option<SavedAs>,
    anger: i32,
}

/// What the mob holds against others.
#[derive(Component, Debug, Clone, Default)]
pub struct Suspicion {
    suspects: Vec<Suspect>,
    /// Those who are not here.
    absent: Vec<(SavedAs, i32)>,
    next_decrement: u64,
    /// The last tick anything disturbed it; `None` until its first tick.
    disturbed_at: Option<u64>,
    /// Where it was disturbed.
    place: Option<DVec3>,
    deaf_until: u64,
    projectile_until: u64,
    touch_from: u64,
    /// The anger its heart beats to.
    beats_to: Option<i32>,
}

impl Suspicion {
    fn anger_at(&self, actor: Entity) -> i32 {
        self.suspects
            .iter()
            .find(|suspect| suspect.actor == actor)
            .map_or(0, |suspect| suspect.anger)
    }

    /// Raise its anger at `actor`, saved as `id`, by `amount`;
    /// what it is then.
    fn raise(&mut self, actor: Entity, id: Option<SavedAs>, amount: i32, max: i32) -> i32 {
        let raised = |anger: i32| anger.saturating_add(amount).clamp(0, max.max(0));
        if let Some(known) = self.suspects.iter_mut().find(|known| known.actor == actor) {
            known.anger = raised(known.anger);
            return known.anger;
        }
        if self.suspects.len() == MOST_SUSPECTS
            && let Some(least) = (0..MOST_SUSPECTS).min_by_key(|&at| self.suspects[at].anger)
        {
            self.suspects.swap_remove(least);
        }
        self.suspects.push(Suspect {
            actor,
            id,
            anger: raised(0),
        });
        raised(0)
    }

    /// Remember `anger` at `id`, who is not here; the least annoying
    /// one makes room.
    fn miss(&mut self, id: SavedAs, anger: i32) {
        if self.absent.len() >= MOST_SUSPECTS
            && let Some(least) = (0..self.absent.len()).min_by_key(|&at| self.absent[at].1)
        {
            self.absent.swap_remove(least);
        }
        self.absent.push((id, anger));
    }

    /// Where it was disturbed, if it has not looked there yet.
    pub(crate) fn place(&self) -> Option<DVec3> {
        self.place
    }

    /// Whether nothing disturbed it for more than `ticks` ticks.
    pub(crate) fn undisturbed_for(&self, ticks: u64, tick: u64) -> bool {
        self.disturbed_at.is_some_and(|at| tick > at + ticks)
    }
}

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// Whether `mob` is on its way out of the ground or into it.
pub(crate) fn is_underground(world: &World, mob: Entity) -> bool {
    world.get::<ActorFlags>(mob).is_some_and(|flags| {
        [actor_flags::EMERGING, actor_flags::DIGGING]
            .into_iter()
            .any(|flag| flags.get(flag).unwrap_or(false))
    })
}

/// Whether nothing hurts `target` now: only the void and `/kill` reach a
/// warden in the ground.
pub(crate) fn shrugs_off(world: &World, target: Entity, cause: ActorDamageCause) -> bool {
    !matches!(cause, ActorDamageCause::Override | ActorDamageCause::Void)
        && is_underground(world, target)
}

/// Whether `actor` can be a nuisance to `mob`: alive, not beyond harm, and
/// somebody its definition lets it be angry at.
pub(crate) fn can_suspect(world: &World, mob: Entity, actor: Entity) -> bool {
    let Some(config) = world.get::<AngerConfig>(mob) else {
        return false;
    };
    let facts = MobFacts {
        world,
        entity: mob,
        other: Some(actor),
    };
    actor != mob
        && Candidate::of(world, actor).is_some_and(|candidate| {
            !(candidate.player && untargetable_player(world, candidate.entity))
        })
        && config.nuisance.evaluate(&facts)
}

/// Whom `mob` is angriest at, and how much: somebody it is angry enough at to
/// attack before the others, a player before a mob.
pub(crate) fn angriest(world: &World, mob: Entity) -> Option<(Entity, i32)> {
    let threshold = world.get::<AngerConfig>(mob)?.angry_threshold;
    world
        .get::<Suspicion>(mob)?
        .suspects
        .iter()
        .map(|suspect| (suspect.actor, suspect.anger))
        .filter(|&(suspect, _)| can_suspect(world, mob, suspect))
        .max_by_key(|&(suspect, anger)| {
            let player = world.get::<Player>(suspect).is_some();
            (anger >= threshold, player, anger)
        })
}

/// `query.anger_level`: how angry `mob` is at whom it is angriest at.
pub(crate) fn level(world: &World, mob: Entity) -> i32 {
    angriest(world, mob).map_or(0, |(_, anger)| anger)
}

/// Whom `mob` is angry enough at to attack.
pub(crate) fn enemy(world: &World, mob: Entity) -> Option<Entity> {
    let threshold = world.get::<AngerConfig>(mob)?.angry_threshold;
    angriest(world, mob)
        .filter(|(_, anger)| *anger >= threshold)
        .map(|(suspect, _)| suspect)
}

/// Whether `mob` is still angry enough at `actor` to attack it.
pub(crate) fn is_enemy(world: &World, mob: Entity, actor: Entity) -> bool {
    let threshold = world
        .get::<AngerConfig>(mob)
        .map(|config| config.angry_threshold);
    let anger = world.get::<Suspicion>(mob).map(|held| held.anger_at(actor));
    threshold.is_some() && anger >= threshold && can_suspect(world, mob, actor)
}

/// A number of `mob` as Molang works it out, for its sounds and its heart.
fn evaluate(world: &World, mob: Entity, expr: &Expr) -> Option<f32> {
    let mut context = RewardMolang {
        world,
        mob,
        last_hit_by_player: last_hit_by_player(world, mob),
        // No vanilla sound or heart draws.
        rng: StdRng::seed_from_u64(mob.to_bits()),
    };
    evaluate_num(expr, &mut context).ok()
}

/// Sensory events apply their own dig settings, even when they also raise anger.
pub(crate) enum Provocation {
    Combat,
    Sensed,
}

/// Raises anger and plays the matching sound for a sensed nuisance.
pub(crate) fn provoke(
    world: &mut World,
    mob: Entity,
    actor: Entity,
    amount: i32,
    cause: Provocation,
) {
    if !can_suspect(world, mob, actor) {
        return;
    }
    let Some(config) = world.get::<AngerConfig>(mob).cloned() else {
        return;
    };
    let tick = now(world);
    let id = match world.get::<PlayerUniqueId>(actor) {
        Some(id) => Some((id.0, true)),
        None if world.get::<MobKind>(actor).is_some() => Some((unique_id(world, actor), false)),
        None => None,
    };
    let id = id.map(|(id, player)| SavedAs { id, player });
    let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) else {
        return;
    };
    let before = suspicion.anger_at(actor);
    let anger = suspicion.raise(actor, id, amount, config.max_anger);
    if matches!(cause, Provocation::Combat) {
        suspicion.disturbed_at = Some(tick);
    }
    // A player it turns on is worth more than the mob it hunts.
    let turns = before < config.angry_threshold && anger >= config.angry_threshold;
    let hunts_a_mob = world
        .get::<AttackTarget>(mob)
        .is_some_and(|target| world.get::<Player>(target.0).is_none());
    if turns && hunts_a_mob && world.get::<Player>(actor).is_some() {
        ai::drop_target(world, mob);
    }
    if matches!(cause, Provocation::Combat) {
        return;
    }
    let sound = config.sounds.iter().find(|(condition, _)| {
        condition.as_deref().is_none_or(|condition| {
            evaluate(world, mob, condition).is_some_and(|value| value != 0.0)
        })
    });
    if let Some((_, sound)) = sound
        && let Some(at) = head(world, mob)
    {
        play_level_sound(world, Some(mob), at, sound, -1);
    }
}

/// `mob` turns to look for what disturbed it at `place`, unless it has
/// somebody to hunt.
pub(crate) fn disturb(world: &mut World, mob: Entity, place: DVec3) {
    let delays_dig = world
        .get::<DigGoal>(mob)
        .is_some_and(|goal| goal.suspicions_disturb);
    remember_place(world, mob, place, delays_dig);
}

/// A vibration sets the idle clock when heard, independently of location tracking.
fn remember_place(world: &mut World, mob: Entity, place: DVec3, delays_dig: bool) {
    if world.get::<SuspectTracking>(mob).is_none()
        || world.get::<AttackTarget>(mob).is_some()
        || enemy(world, mob).is_some()
    {
        return;
    }
    let tick = now(world);
    if let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) {
        suspicion.place = Some(place);
        if delays_dig {
            suspicion.disturbed_at = Some(tick);
        }
    }
}

/// `mob` comes out of the ground where a shrieker called it: the nearest player
/// within the near radius of its sniff angers it at once.
pub(crate) fn rouse(world: &mut World, mob: Entity) {
    let (Some(goal), Some(config), Some(own)) = (
        world.get::<SniffGoal>(mob).copied(),
        world.get::<AngerConfig>(mob),
        feet(world, mob),
    ) else {
        return;
    };
    let amount = config.annoyingness;
    let mut players = world.query_filtered::<Entity, With<Player>>();
    let nearest = players
        .iter(world)
        .filter_map(|player| Some((player, Candidate::of(world, player)?.pos)))
        .filter(|(player, at)| goal.is_near(own, *at) && can_suspect(world, mob, *player))
        .min_by(|a, b| {
            let distance = |at: DVec3| at.distance_squared(own);
            distance(a.1).total_cmp(&distance(b.1))
        });
    if let Some((player, _)) = nearest {
        provoke(world, mob, player, amount, Provocation::Sensed);
    }
}

/// `mob` looked where it was disturbed.
pub(crate) fn settle(world: &mut World, mob: Entity) {
    if let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) {
        suspicion.place = None;
    }
}

/// Whether `mob` listens now, and to `source`.
pub(crate) fn listens(world: &World, mob: Entity, source: Option<Entity>) -> bool {
    let hears = world
        .get::<Suspicion>(mob)
        .is_some_and(|suspicion| now(world) >= suspicion.deaf_until);
    // Somebody it cannot be angry at is as good as silent; a projectile or an
    // item is not somebody.
    let nobody = source.is_some_and(|source| {
        Candidate::of(world, source).is_some() && !can_suspect(world, mob, source)
    });
    hears && !nobody && !is_underground(world, mob)
}

fn feet(world: &World, actor: Entity) -> Option<DVec3> {
    Candidate::of(world, actor).map(|candidate| candidate.feet())
}

/// Ticks from when a vibration came about to its arrival over `distance` blocks.
fn travelled(distance: f64) -> u64 {
    (distance.ceil() as u64).max(1)
}

/// A vibration reached `mob`.
pub(crate) fn heard(world: &mut World, mob: Entity, heard: Heard) {
    if is_underground(world, mob) || world.get::<Dead>(mob).is_some() {
        return;
    }
    let Some(config) = world.get::<AngerConfig>(mob).cloned() else {
        return;
    };
    let tick = now(world);
    let delays_dig = world
        .get::<DigGoal>(mob)
        .is_some_and(|goal| goal.vibrations_disturb);
    let second = {
        let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) else {
            return;
        };
        if delays_dig {
            suspicion.disturbed_at = Some(tick);
        }
        suspicion.deaf_until = (tick + 1 + DEAF_TICKS).saturating_sub(travelled(heard.distance));
        tick < suspicion.projectile_until
    };
    send_actor_event(world, mob, EnumsActorEvent::VibrationDetected, 0);
    let source = heard.vibration.source;
    let mut place = heard.vibration.at;
    let shot = heard.shooter.is_some();
    if let Some(shooter) = heard.shooter {
        let near = feet(world, mob)
            .zip(feet(world, shooter))
            .filter(|(own, other)| own.distance(*other) <= SHOOTER_RANGE);
        if let Some((_, shooter_feet)) = near {
            if second && can_suspect(world, mob, shooter) {
                place = shooter_feet;
            }
            let amount = if second {
                config.annoyingness
            } else {
                config.projectile_annoyingness
            };
            provoke(world, mob, shooter, amount, Provocation::Sensed);
        }
    } else if let Some(source) = source {
        provoke(world, mob, source, config.annoyingness, Provocation::Sensed);
    }
    if shot && let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) {
        suspicion.projectile_until = tick + PROJECTILE_TICKS;
    }
    // Somebody else it minds more keeps its attention.
    let minds = angriest(world, mob).map(|(suspect, _)| suspect);
    if shot || minds.is_none() || minds == source {
        remember_place(world, mob, place, false);
    }
}

/// `hit` hurt `mob`: it is angry at whoever dealt it, and strikes back at once
/// at one who is near.
pub(crate) fn hurt(world: &mut World, mob: Entity, hit: &Hit) {
    let (Some(config), Some(attacker)) = (world.get::<AngerConfig>(mob), hit.attacker) else {
        return;
    };
    let amount = config.angry_threshold.saturating_add(config.angry_boost);
    provoke(world, mob, attacker, amount, Provocation::Combat);
    let near = hit.cause == ActorDamageCause::EntityAttack
        || feet(world, mob)
            .zip(feet(world, attacker))
            .is_some_and(|(own, other)| own.distance(other) <= STRIKE_BACK_RANGE);
    if near
        && world.get::<AttackTarget>(mob).is_none()
        && world.get::<Dead>(mob).is_none()
        && can_suspect(world, mob, attacker)
    {
        ai::provoke(world, mob, attacker);
    }
}

type Suspicious = (With<AngerConfig>, Without<Dead>);
type Bodies = (With<MobKind>, Without<Dead>);

/// System (exclusive, `EntityLogicSet`): anger fades, who touches a warden
/// annoys it, a target it calmed down about is let go, and its heart beats to
/// its anger. Visits only the mobs that have `minecraft:anger_level`.
pub fn tick_suspicion(
    world: &mut World,
    mobs: &mut QueryState<Entity, Suspicious>,
    players: &mut QueryState<(Entity, Option<&PlayerUniqueId>), With<Player>>,
    others: &mut QueryState<(Entity, &MobUniqueId), Without<Dead>>,
    bodies: &mut QueryState<(Entity, &Position), Bodies>,
    mut suspicious: Local<Vec<Entity>>,
) {
    suspicious.extend(mobs.iter(world));
    if suspicious.is_empty() {
        return;
    }
    let tick = now(world);
    let present: Vec<(Entity, Option<i64>)> = players
        .iter(world)
        .map(|(player, id)| (player, id.map(|id| id.0)))
        .collect();
    for mob in suspicious.drain(..) {
        let Some(config) = world.get::<AngerConfig>(mob).cloned() else {
            continue;
        };
        forget(world, mob, &config, tick, &present, others);
        let emerging = world
            .get::<ActorFlags>(mob)
            .is_some_and(|flags| flags.get(actor_flags::EMERGING) == Ok(true));
        if emerging && let Some(mut held) = world.get_mut::<Suspicion>(mob) {
            // Its peace begins when it is out.
            held.disturbed_at = Some(tick + 1);
        }
        if !is_underground(world, mob) {
            touch(world, mob, &config, tick, &present, bodies);
        }
        let calm = world.get::<AttackTarget>(mob).is_some_and(|target| {
            !can_suspect(world, mob, target.0)
                || world
                    .get::<Suspicion>(mob)
                    .is_none_or(|held| held.anger_at(target.0) < config.angry_threshold)
        });
        if calm && config.drops_calm_targets {
            ai::drop_target(world, mob);
        }
        beat(world, mob);
    }
}

/// A point of anger is forgotten when it is time; a mob that is gone and
/// whoever can no longer be hurt is forgiven. A player who left is remembered
/// by its id and known again when it comes back.
fn forget(
    world: &mut World,
    mob: Entity,
    config: &AngerConfig,
    tick: u64,
    present: &[(Entity, Option<i64>)],
    others: &mut QueryState<(Entity, &MobUniqueId), Without<Dead>>,
) {
    let Some(mut held) = world.get::<Suspicion>(mob).cloned() else {
        return;
    };
    let first = held.disturbed_at.is_none();
    if !first && tick < held.next_decrement {
        return;
    }
    if first {
        held.disturbed_at = Some(tick);
    }
    held.next_decrement = tick + config.decrement_ticks;
    let fades = i32::from(!first);
    let absent = std::mem::take(&mut held.absent);
    // Mobs that came back with their chunk.
    let mut back: HashMap<i64, Entity> = HashMap::new();
    if !absent.is_empty() {
        let known = |id: i64| {
            let mut mobs = absent.iter().filter(|(other, _)| !other.player);
            mobs.any(|(other, _)| other.id == id)
        };
        back.extend(
            others
                .iter(world)
                .filter(|(_, id)| known(id.0))
                .map(|(other, id)| (id.0, other)),
        );
    }
    for (id, anger) in absent {
        // The ids of players and mobs are apart: the same number may be both.
        let actor = if id.player {
            let mut players = present.iter();
            players
                .find(|(_, known)| *known == Some(id.id))
                .map(|(player, _)| *player)
        } else {
            back.get(&id.id).copied()
        };
        match actor {
            Some(actor) => {
                held.raise(actor, Some(id), anger, config.max_anger);
            }
            None if anger > fades => held.absent.push((id, anger - fades)),
            None => {}
        }
    }
    for mut suspect in std::mem::take(&mut held.suspects) {
        suspect.anger -= fades;
        if suspect.anger <= 0 {
            continue;
        }
        // To the server's mobs somebody who left is no player any more.
        let here = present.iter().any(|(player, _)| *player == suspect.actor)
            || world.get::<MobKind>(suspect.actor).is_some();
        match suspect.id {
            Some(id) if !here => held.miss(id, suspect.anger),
            _ if can_suspect(world, mob, suspect.actor) => held.suspects.push(suspect),
            _ => {}
        }
    }
    if let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) {
        *suspicion = held;
    }
}

/// Whether `own` and `other` push each other: as near as
/// [`ai::push_mobs`] says, and not in the very same place.
fn pushes(own: &Candidate, other: &Candidate) -> bool {
    let reach = DVec3::new(ENTITY_PUSH_REACH, 0.0, ENTITY_PUSH_REACH);
    let apart = (own.feet() - other.feet()).abs();
    own.aabb.inflate(reach).intersects(&other.aabb)
        && apart.x.max(apart.z) >= ENTITY_PUSH_MIN_DISTANCE
}

/// Who pushes `mob`, or is pushed by it, annoys it: a player, or else a mob.
fn touch(
    world: &mut World,
    mob: Entity,
    config: &AngerConfig,
    tick: u64,
    present: &[(Entity, Option<i64>)],
    bodies: &mut QueryState<(Entity, &Position), Bodies>,
) {
    let ready = world
        .get::<Suspicion>(mob)
        .is_some_and(|held| tick >= held.touch_from);
    let Some(own) = Candidate::of(world, mob).filter(|_| ready) else {
        return;
    };
    let touches = |other: Entity| {
        Candidate::of(world, other)
            .filter(|other| pushes(&own, other) && can_suspect(world, mob, other.entity))
    };
    let player = present.iter().find_map(|(player, _)| touches(*player));
    // The goals' index of who is near (`ai::nearby`) lives only while they
    // think. Wardens are few, so each looks at every mob, by distance first;
    // the widest is 16 blocks.
    let other = player.or_else(|| {
        let near = |feet: DVec3| (feet - own.feet()).abs().max_element() <= WIDEST;
        bodies
            .iter(world)
            .filter(|(_, position)| near(position.0))
            .find_map(|(other, _)| touches(other))
    });
    let Some(other) = other else {
        return;
    };
    if let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) {
        suspicion.touch_from = tick + TOUCH_TICKS;
    }
    provoke(
        world,
        mob,
        other.entity,
        config.annoyingness,
        Provocation::Sensed,
    );
    disturb(world, mob, other.feet());
}

/// The time between two beats of the heart of `mob` follows its anger.
fn beat(world: &mut World, mob: Entity) {
    let anger = level(world, mob);
    let known = world.get::<Suspicion>(mob).and_then(|held| held.beats_to);
    if known == Some(anger) {
        return;
    }
    let Some(heart) = world.get::<HeartbeatConfig>(mob).cloned() else {
        return;
    };
    let seconds = heart
        .0
        .and_then(|interval| evaluate(world, mob, &interval))
        .unwrap_or(1.0);
    let mut entity = world.entity_mut(mob);
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        // BDS shows 14 for 14.5 and 30 for 29.5; a half has to be one, without
        // what single precision adds to it.
        let ticks = f64::from(seconds * TICKS_PER_SECOND);
        let ticks = ((ticks * 1e3).round() / 1e3).round_ties_even() as i32;
        metadata.set_int(ids::HEARTBEAT_INTERVAL_TICKS, ticks);
    }
    if let Some(mut suspicion) = entity.get_mut::<Suspicion>() {
        suspicion.beats_to = Some(anger);
    }
}

/// The tag of what `mob` holds against others, if anything.
pub fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let held = world.get::<Suspicion>(mob)?;
    let here = held
        .suspects
        .iter()
        .filter_map(|suspect| Some((suspect.id?, suspect.anger)));
    let nuisances: Vec<NBTTag> = here
        .chain(held.absent.iter().copied())
        .map(|(id, anger)| {
            let nuisance = tag::Compound::builder()
                .with_long(ACTOR, id.id)
                .with_int(ANGER, anger)
                .with_byte(PRIORITY, u8::from(!id.player));
            NBTTag::Compound(nuisance.build())
        })
        .collect();
    (!nuisances.is_empty()).then_some((NUISANCES, NBTTag::List(tag::List(nuisances))))
}

/// Give a restored `mob` its grudges back, at most as many as it keeps.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let wrong = |name, kind| ActorDecodeError::WrongType { name, kind };
    let nuisances = match fields.get(NUISANCES) {
        None => return Ok(()),
        Some(NBTTag::List(nuisances)) => &nuisances.0,
        Some(_) => return Err(wrong(NUISANCES, "a List")),
    };
    let max = world.get::<AngerConfig>(mob).map_or(0, |c| c.max_anger);
    let mut absent = Vec::new();
    for nuisance in nuisances.iter().take(MOST_SUSPECTS) {
        let NBTTag::Compound(nuisance) = nuisance else {
            return Err(wrong(NUISANCES, "a List of Compound"));
        };
        let (Some(NBTTag::Long(id)), Some(NBTTag::Int(anger))) =
            (nuisance.0.get(ACTOR), nuisance.0.get(ANGER))
        else {
            return Err(wrong(NUISANCES, "ActorId (Long) and Anger (Int)"));
        };
        // Records of ours from before had players only.
        let player =
            !matches!(nuisance.0.get(PRIORITY), Some(NBTTag::Byte(priority)) if priority.0 != 0);
        let id = SavedAs { id: id.0, player };
        absent.push((id, anger.0.clamp(0, max.max(0))));
    }
    if let Some(mut suspicion) = world.get_mut::<Suspicion>(mob) {
        suspicion.absent = absent;
    }
    Ok(())
}
