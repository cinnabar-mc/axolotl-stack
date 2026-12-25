//! What the dragon does, phase by phase.
//!
//! - **Circling**: rounds from point to point ([`flight`]), on the outer ring
//!   while crystals stand on it. At the end of a way it comes down to perch, one
//!   time in three and rarer with every crystal, or turns on the player nearest
//!   to its centre, likelier the nearer they are; a player who destroys a crystal
//!   it turns on at once.
//! - **Strafing**: towards the player until it has them ahead and in sight, then
//!   it spits a fireball and flies on.
//! - **Approaching**, **landing**: in over the side away from the players and
//!   down onto the ground at its centre.
//! - **Scanning**: perched, it turns to a player near it. If one stays it
//!   **roars**, breathes ([`Phase::Flaming`]) and looks again; after the breaths
//!   its goal counts, or a quarter of its health in damage, it **takes off**. If
//!   nobody comes it takes off and **charges** at the nearest player.
//! - **Dying**: struck down, it flies to its centre with a last point of health.
//!   There it **fades** for ten seconds and leaves its experience. `/kill` makes it
//!   fade where it is.
//!
//! Whom it is about to roar at, shoot or charge at its viewers are told, and hear it
//! warn them a tick later. The ticks of a perch are BDS 1.26.51's
//! (`testdata/bds-1.26.51-perch.json`).

use std::collections::VecDeque;

use bevy_ecs::prelude::*;
use glam::{DVec2, DVec3, IVec3};
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::EnumsActorEvent;

use super::flight::{self, Pace, Turning, heading, wrap, yaw_along};
use super::{
    Dragon, GROWL_SOUND, LATER_EXPERIENCE, Stage, WARNING_SOUND, crystals, draw, facing, fight,
    ground, heard, heard_ahead, one_in, perch,
};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{Health, Player, Position};
use crate::entity::definition::apply_pending_definition;
use crate::entity::mob::ai::sensing::can_see;
use crate::entity::mob::ai::{set_flag, target_centre, untargetable_player};
use crate::entity::mob::combat::ranged::shoot_from;
use crate::entity::mob::combat::{on_hurt, send_actor_event};
use crate::entity::mob::components::dragon::{
    DragonCharge, DragonDeath, DragonFlaming, DragonHoldingPattern, DragonLanding, DragonScanning,
    DragonStrafe, DragonTakeoff,
};
use crate::entity::mob::components::ranged::ShooterConfig;
use crate::entity::mob::components::{FlyingSpeed, OnDeath, OnStartLanding, OnStartTakeoff};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Dead;
use crate::entity::projectile::cloud::{self, Breath};
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::spawn_experience;
use crate::world::chunk::blocks::AIR;
use crate::world::rules::GameRules;

/// It passes a point of its way within the first of these, and gives it up
/// beyond the second (the published `target_zone` of its other goals).
const ZONE: (f64, f64) = (10.0, 150.0);
/// The points of its ways are at least this high over its centre, and it
/// flies up to `STRAY` blocks above them.
const LOWEST: f64 = 10.0;
const STRAY: f64 = 20.0;
/// How it turns when no goal says (the published `turn_speed` of the others).
const TURN: f64 = 0.7;
/// The chance that a round goes the other way, without the strafing goal, whose
/// published default this is.
const SWITCH: f64 = 0.125;
/// Crystals this near its centre count: they stand in a ring of 43 blocks.
const CRYSTAL_RANGE: f64 = 64.0;
/// How far from its centre it looks for players.
const PLAYER_RANGE: f64 = 150.0;
/// Its chance to turn on a player is one in this more than the square of their
/// distance from its centre over [`NEARNESS`].
const MERCY: f64 = 2.0;
const NEARNESS: f64 = 512.0;

/// The steepest climb as it comes down, and as it flies to its death.
const LANDING_CLIMB: f64 = 1.5;
const DYING_CLIMB: f64 = 3.0;
/// It has landed this near its perch.
const LANDED: f64 = 1.0;
/// It gives up a landing, or the flight to its death, after this many ticks. A
/// bound of ours: neither takes half as long.
const LOST: u32 = 600;
/// On its perch it sees players this near, and no higher or lower than half of
/// that.
const SCAN_RANGE: f64 = 20.0;
/// Ticks it looks at a player before it sets its eyes on them, to roar in the
/// next, and without one before it leaves.
const SCAN_ROAR: u32 = 25;
const SCAN_LEAVE: u32 = 100;
/// It turns to a player more than this far off its heading, at most so fast.
const FACING: f64 = 10.0;
const SCAN_TURN: f64 = 100.0;
/// The ticks of its breathing in which it is told, after the roar's last.
const PUFFS: [u32; 3] = [2, 4, 6];
/// The cloud lies this far ahead of the dragon (BDS 1.26.51: 8.4 to 8.6 in four
/// landings), on the ground at most so far below it.
const BREATH_AHEAD: f64 = 8.5;
const BREATH_DROP: i32 = 32;
/// A fireball comes from this far above the dragon's feet, and so far towards its
/// target (BDS 1.26.51, every one of 24).
const MUZZLE: (f64, f64) = (2.5, 1.0);

/// Ticks it fades for.
pub(super) const FADING: u32 = 200;
/// After this tick every fifth leaves 8% of its experience, and the last one 20%
/// more, as orbs of their own.
const PAID_FROM: u32 = 150;
const PAID_EVERY: u32 = 5;
const PAID: (u32, u32) = (8, 20);

/// Its health on the way to its death.
const LAST_HEALTH: f32 = 1.0;
/// It is heard dying in this tick of its fading.
const DEATH_SOUND: &str = "death";
const DEATH_HEARD: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Phase {
    /// It just appeared, or was loaded.
    #[default]
    Waking,
    Circling,
    Strafing {
        target: Entity,
        /// Ticks it has had the target in sight.
        seen: u32,
    },
    Approaching,
    /// Coming down, for so many ticks.
    Landing(u32),
    Scanning(u32),
    Roaring(u32),
    Flaming(u32),
    TakingOff {
        charge: Option<DVec3>,
    },
    Charging {
        /// Ticks since it was out of the zone it charges in.
        past: u32,
    },
    /// Flying to its death, for so many ticks.
    Dying(u32),
    /// Dying, for so many ticks.
    Fading(u32),
}

impl Phase {
    pub fn perched(self) -> bool {
        matches!(
            self,
            Self::Scanning(_) | Self::Roaring(_) | Self::Flaming(_)
        )
    }

    fn dying(self) -> bool {
        matches!(self, Self::Dying(_) | Self::Fading(_))
    }
}

/// How the dragon flies in `phase`; `None` when it does not.
pub(super) fn pace(world: &World, dragon: Entity, phase: Phase) -> Option<Pace> {
    let wide = |climb, turn| {
        Some(Pace {
            climb,
            turn: Turning::Wide(turn),
        })
    };
    match phase {
        Phase::Circling | Phase::Approaching | Phase::TakingOff { .. } => {
            let speed = world.get::<FlyingSpeed>(dragon)?.0;
            wide(f64::from(speed), TURN)
        }
        Phase::Strafing { .. } => {
            let strafe = world.get::<DragonStrafe>(dragon)?;
            wide(strafe.speed, strafe.turn)
        }
        Phase::Charging { .. } => {
            let charge = world.get::<DragonCharge>(dragon)?;
            wide(charge.speed, charge.turn)
        }
        Phase::Landing(_) => Some(Pace {
            climb: LANDING_CLIMB,
            turn: Turning::Tight,
        }),
        Phase::Dying(_) => wide(DYING_CLIMB, TURN),
        _ => None,
    }
}

/// The dragon sets its eyes on `target`, whom it warns a tick later, or on nobody.
fn watch(state: &mut Dragon, target: Option<Entity>) {
    state.warns = target.is_some();
    state.target = target;
}

fn warn(world: &World, dragon: Entity, state: &Dragon, feet: DVec3) {
    let at = heard_ahead(feet, state.flight.yaw);
    play_level_sound(world, Some(dragon), at, WARNING_SOUND, -1);
}

fn growl(world: &World, dragon: Entity, feet: DVec3) {
    play_level_sound(world, Some(dragon), heard(feet), GROWL_SOUND, -1);
}

/// Nothing is loaded where the dragon was about to fly: it leaves off what it was
/// at and makes for its centre.
pub(super) fn turn_back(state: &mut Dragon) {
    state.flight.motion = DVec3::ZERO;
    if let Some(stage) = state.stage {
        state.flight.aim = Some(stage.centre + DVec3::Y * LOWEST);
        state.flight.set_off(VecDeque::new());
    }
    if !matches!(state.phase, Phase::Landing(_) | Phase::Dying(_)) {
        watch(state, None);
        state.phase = Phase::Circling;
    }
}

/// One tick of the dragon's phase.
pub(super) fn think(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) {
    if state.phase == Phase::Waking || state.stage.is_none() {
        wake(world, dragon, state, feet);
    }
    if world.get::<Dead>(dragon).is_some() && !state.phase.dying() {
        die(world, dragon, state, feet);
        return;
    }
    if std::mem::take(&mut state.warns) {
        warn(world, dragon, state, feet);
    }
    let Some(stage) = state.stage else {
        return;
    };
    if std::mem::take(&mut state.driven_off) && state.phase.perched() {
        leave(world, dragon, state, None);
        return;
    }
    match state.phase {
        Phase::Waking => {}
        Phase::Circling => circle(world, dragon, state, stage, feet),
        Phase::Strafing { target, seen } => {
            state.phase = strafe(world, dragon, state, stage, feet, (target, seen));
            if state.phase == Phase::Circling {
                watch(state, None);
            }
        }
        Phase::Approaching => approach(world, dragon, state, stage, feet),
        Phase::Landing(ticks) => land(world, dragon, state, stage, (feet, ticks)),
        Phase::Scanning(ticks) => scan(world, dragon, state, feet, ticks + 1),
        Phase::Roaring(ticks) => roar(world, dragon, state, feet, ticks + 1),
        Phase::Flaming(ticks) => flame(world, dragon, state, feet, ticks + 1),
        Phase::TakingOff { charge } => take_off(world, dragon, state, stage, (feet, charge)),
        Phase::Charging { past } => charge(world, dragon, state, feet, past),
        Phase::Dying(ticks) => {
            let perch = perch(world, stage.centre);
            state.flight.straight_to(perch);
            if (ZONE.0..=ZONE.1).contains(&perch.distance(feet)) && ticks < LOST {
                state.phase = Phase::Dying(ticks + 1);
            } else {
                set_health(world, dragon, 0.0);
                state.phase = Phase::Fading(0);
            }
        }
        Phase::Fading(ticks) => {
            let last = ticks + 1 >= FADING || world.get::<DragonDeath>(dragon).is_none();
            if last && !fight::may_end(world, dragon) {
                return;
            }
            state.phase = Phase::Fading(ticks + 1);
            if ticks == 0 && !state.killed {
                send_actor_event(world, dragon, EnumsActorEvent::DragonStartDeathAnim, 0);
            }
            fade(world, dragon, stage, feet, ticks + 1);
            if last {
                fight::slain(world, dragon);
                world.despawn(dragon);
            }
        }
    }
}

/// The first tick: (0, 0) is its centre if no fight gave it one. It goes on by the
/// groups it has.
fn wake(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) {
    state.stage.get_or_insert(Stage {
        centre: perch(world, DVec3::new(0.5, feet.y, 0.5)),
        experience: LATER_EXPERIENCE,
    });
    state.flight.yaw = facing(world, dragon);
    if state.phase == Phase::Waking {
        state.phase = if world.get::<DragonLanding>(dragon).is_some() {
            Phase::Landing(0)
        } else {
            Phase::Circling
        };
    }
}

/// Where the dragon is from its centre.
fn out(stage: Stage, feet: DVec3) -> DVec2 {
    DVec2::new(feet.x - stage.centre.x, feet.z - stage.centre.z)
}

/// The place of a point of its ways.
fn place(world: &World, stage: Stage, point: usize) -> DVec3 {
    let (out, lift) = flight::point(point);
    let at = stage.centre + DVec3::new(out.x, 0.0, out.y);
    let lowest = stage.centre.y + LOWEST;
    at.with_y(ground(world, at).map_or(lowest, |ground| lowest.max(ground + lift)))
}

/// The way from the point nearest to the dragon to `to`, which it does not pass
/// again, and on to `last`.
fn route(
    world: &World,
    stage: Stage,
    feet: DVec3,
    (to, first): (usize, usize),
    last: Option<DVec3>,
) -> VecDeque<DVec3> {
    let from = flight::nearest(out(stage, feet), first);
    flight::way(from, to, first)
        .into_iter()
        .skip(1)
        .map(|point| place(world, stage, point))
        .chain(last)
        .collect()
}

fn next_point(world: &mut World, state: &mut Dragon) {
    let lift = draw(world) * STRAY;
    state.flight.next(lift);
}

/// How many crystals stand around the centre.
fn count(world: &mut World, stage: Stage) -> usize {
    crystals::all(world)
        .into_iter()
        .filter(|&(_, at)| out(stage, at).length() <= CRYSTAL_RANGE)
        .count()
}

/// Set off on the next part of a round, if the last one is flown.
fn fly_round(world: &mut World, dragon: Entity, state: &mut Dragon, stage: Stage, feet: DVec3) {
    if state.flight.idle() {
        let switch = world
            .get::<DragonStrafe>(dragon)
            .map_or(SWITCH, |strafe| strafe.switch);
        let across = draw(world) < switch;
        state.flight.clockwise ^= across;
        let first = flight::first_point(count(world, stage));
        let to = flight::round(out(stage, feet), state.flight.clockwise, across, first);
        let way = route(world, stage, feet, (to, first), None);
        state.flight.set_off(way);
    }
    next_point(world, state);
}

/// The player nearest to `near` a dragon may attack, and their feet.
fn prey(world: &mut World, near: DVec3, range: f64) -> Option<(Entity, DVec3)> {
    let mut players = world.query_filtered::<(Entity, &Position, &Health), With<Player>>();
    let world: &World = world;
    players
        .iter(world)
        .filter(|(player, _, health)| !health.is_dead() && !untargetable_player(world, *player))
        .map(|(player, eyes, _)| (player, eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT))
        .filter(|(_, feet)| feet.distance_squared(near) <= range * range)
        .min_by(|a, b| {
            a.1.distance_squared(near)
                .total_cmp(&b.1.distance_squared(near))
        })
}

/// Where `player` stands, while a dragon may attack them.
fn quarry(world: &World, player: Entity) -> Option<DVec3> {
    let alive = world.get::<Health>(player).is_some_and(|h| !h.is_dead());
    let eyes = world.get::<Position>(player)?.0;
    (alive && !untargetable_player(world, player)).then(|| eyes - DVec3::Y * PLAYER_EYE_HEIGHT)
}

fn circle(world: &mut World, dragon: Entity, state: &mut Dragon, stage: Stage, feet: DVec3) {
    if world.get::<DragonHoldingPattern>(dragon).is_none() {
        state.flight.aim = None;
        return;
    }
    if let Some(player) = state.provoked.take()
        && let Some(at) = quarry(world, player)
    {
        turn_on(world, state, stage, feet, (player, at));
        return;
    }
    if !state.flight.passed(feet, ZONE) {
        return;
    }
    if state.flight.arrived() {
        let crystals = count(world, stage);
        if one_in(world, crystals + 3) {
            state.phase = Phase::Approaching;
            return;
        }
        if let Some((player, at)) = prey(world, stage.centre, PLAYER_RANGE) {
            let odds = at.distance_squared(stage.centre) / NEARNESS + MERCY;
            if one_in(world, odds as usize) || one_in(world, crystals + 2) {
                turn_on(world, state, stage, feet, (player, at));
                return;
            }
        }
    }
    fly_round(world, dragon, state, stage, feet);
}

/// Fly at `player`, who stands `at`.
fn turn_on(
    world: &mut World,
    state: &mut Dragon,
    stage: Stage,
    feet: DVec3,
    (player, at): (Entity, DVec3),
) {
    let first = flight::first_point(count(world, stage));
    let to = flight::nearest(out(stage, at), first);
    let way = route(world, stage, feet, (to, first), Some(above(at, feet)));
    state.flight.set_off(way);
    next_point(world, state);
    watch(state, Some(player));
    state.phase = Phase::Strafing {
        target: player,
        seen: 0,
    };
}

/// A little over a target at `at`, the higher the farther it is.
fn above(at: DVec3, feet: DVec3) -> DVec3 {
    let across = (at - feet).with_y(0.0).length();
    at + DVec3::Y * (across / 80.0 - 0.6).min(10.0)
}

/// Fly at the target until a fireball is spat at it; the phase after this tick.
fn strafe(
    world: &mut World,
    dragon: Entity,
    state: &mut Dragon,
    stage: Stage,
    feet: DVec3,
    (target, seen): (Entity, u32),
) -> Phase {
    let Some(rules) = world.get::<DragonStrafe>(dragon).copied() else {
        return Phase::Circling;
    };
    let Some(at) = quarry(world, target) else {
        return Phase::Circling;
    };
    if state.flight.arrived() {
        state.flight.aim = Some(above(at, feet));
    }
    if state.flight.passed(feet, rules.zone) {
        fly_round(world, dragon, state, stage, feet);
    }
    let head = head(state, feet);
    let eyes = at + DVec3::Y * PLAYER_EYE_HEIGHT;
    let in_sight = at.distance(feet) < rules.range && can_see(world, head, eyes);
    let seen = if in_sight {
        seen + 1
    } else {
        seen.saturating_sub(1)
    };
    let off = wrap(yaw_along(at - feet) - state.flight.yaw).abs();
    if in_sight && seen >= rules.seen && off < rules.view {
        spit(world, dragon, feet, target);
        // The way is flown: it decides anew.
        state.flight.set_off(VecDeque::new());
        return Phase::Circling;
    }
    Phase::Strafing { target, seen }
}

/// The middle of the dragon's head.
fn head(state: &Dragon, feet: DVec3) -> DVec3 {
    let (_, aabb) = state.pose(feet).parts()[0];
    (aabb.min + aabb.max) / 2.0
}

/// Shoot what its `shooter` names at `target`.
fn spit(world: &mut World, dragon: Entity, feet: DVec3, target: Entity) {
    let projectile = world
        .get::<ShooterConfig>(dragon)
        .map(|shooter| shooter.projectile.clone());
    if let (Some(projectile), Some(at)) = (projectile, target_centre(world, target)) {
        let (up, towards) = MUZZLE;
        let aside = (at - feet).with_y(0.0).normalize_or_zero() * towards;
        let muzzle = feet + DVec3::Y * up + aside;
        shoot_from(world, dragon, &projectile, muzzle, at);
    }
}

fn approach(world: &mut World, dragon: Entity, state: &mut Dragon, stage: Stage, feet: DVec3) {
    if !state.flight.passed(feet, ZONE) {
        return;
    }
    if state.flight.idle() {
        // It comes in from the side the nearest player is not on.
        let away = prey(world, stage.centre, PLAYER_RANGE).map_or(DVec2::X, |(_, at)| {
            -out(stage, at).normalize_or(DVec2::NEG_X)
        });
        let first = flight::first_point(count(world, stage));
        let to = flight::nearest(away * 40.0, first);
        let last = perch(world, stage.centre);
        let way = route(world, stage, feet, (to, first), Some(last));
        state.flight.set_off(way);
    }
    next_point(world, state);
    if state.flight.arrived() {
        let landing = world.get::<OnStartLanding>(dragon).map(|on| on.0.clone());
        if let Some(landing) = landing {
            on_hurt::run(world, dragon, &landing, None);
        }
        state.phase = Phase::Landing(0);
    }
}

fn land(
    world: &mut World,
    dragon: Entity,
    state: &mut Dragon,
    stage: Stage,
    (feet, ticks): (DVec3, u32),
) {
    let perch = perch(world, stage.centre);
    state.flight.straight_to(perch);
    if perch.distance(feet) < LANDED {
        state.breaths = 0;
        state.borne = 0.0;
        state.flight.turning = 0.0;
        state.phase = Phase::Scanning(0);
        sit(world, dragon, true);
    } else if ticks >= LOST {
        leave(world, dragon, state, None);
    } else {
        state.phase = Phase::Landing(ticks + 1);
    }
}

/// `SITTING`, which the client's animation folds the dragon by.
fn sit(world: &mut World, dragon: Entity, on: bool) {
    set_flag(&mut world.entity_mut(dragon), actor_flags::SITTING, on);
}

fn scan(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3, ticks: u32) {
    if world.get::<DragonScanning>(dragon).is_none() {
        leave(world, dragon, state, None);
        return;
    }
    state.phase = Phase::Scanning(ticks);
    let near =
        prey(world, feet, SCAN_RANGE).filter(|(_, at)| (at.y - feet.y).abs() <= SCAN_RANGE / 2.0);
    if let Some((player, at)) = near {
        let roars = ticks >= SCAN_ROAR && world.get::<DragonFlaming>(dragon).is_some();
        if roars && state.target.is_some() {
            state.phase = Phase::Roaring(0);
            growl(world, dragon, feet);
            return;
        }
        if roars {
            watch(state, Some(player));
        }
        face(state, feet, at);
    } else if ticks + 1 >= SCAN_LEAVE {
        let range = world
            .get::<DragonCharge>(dragon)
            .map_or(PLAYER_RANGE, |charge| charge.zone.1);
        let target = prey(world, feet, range);
        if ticks < SCAN_LEAVE {
            watch(state, target.map(|(player, _)| player));
            return;
        }
        if target.is_some() {
            growl(world, dragon, feet);
        }
        leave(world, dragon, state, target.map(|(_, at)| at));
    }
}

/// Turn on the perch towards a player `at`.
fn face(state: &mut Dragon, feet: DVec3, at: DVec3) {
    let flight = &mut state.flight;
    if wrap(yaw_along(at - feet) - flight.yaw).abs() <= FACING {
        return;
    }
    let head = feet + heading(flight.yaw) * 6.5;
    let to = at - head;
    let off = wrap(yaw_along(to) - flight.yaw).clamp(-SCAN_TURN, SCAN_TURN);
    let far = to.with_y(0.0).length() + 1.0;
    flight.turning = flight.turning * 0.8 + off * TURN / far.min(40.0) / far;
    flight.yaw = wrap(flight.yaw + flight.turning);
}

fn roar(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3, ticks: u32) {
    let Some(rules) = world.get::<DragonFlaming>(dragon).copied() else {
        leave(world, dragon, state, None);
        return;
    };
    if ticks < rules.roar {
        state.phase = Phase::Roaring(ticks);
        growl(world, dragon, feet);
        return;
    }
    state.breaths += 1;
    state.phase = Phase::Flaming(0);
    send_actor_event(world, dragon, EnumsActorEvent::Puke, 0);
}

fn flame(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3, ticks: u32) {
    let Some(rules) = world.get::<DragonFlaming>(dragon).copied() else {
        leave(world, dragon, state, None);
        return;
    };
    state.phase = Phase::Flaming(ticks);
    if PUFFS.contains(&ticks) {
        send_actor_event(world, dragon, EnumsActorEvent::Puke, 0);
    }
    if ticks == rules.flame.saturating_sub(1).max(1) {
        breathe(world, dragon, state, feet, &rules);
    }
    if ticks + 1 == rules.cycle {
        watch(state, None);
    }
    if state.breaths >= rules.count && ticks >= rules.cycle {
        leave(world, dragon, state, None);
    } else if ticks > rules.cycle {
        watch(state, None);
        state.phase = Phase::Scanning(0);
    }
}

/// A cloud of breath on the ground before it.
fn breathe(world: &mut World, dragon: Entity, state: &Dragon, feet: DVec3, rules: &DragonFlaming) {
    let mouth = feet + heading(state.flight.yaw) * BREATH_AHEAD;
    let from = mouth.with_y(feet.y + 1.0).floor().as_ivec3();
    let floor = (0..BREATH_DROP)
        .map(|down| from - IVec3::Y * down)
        .find(|&cell| world.block_at(cell) != Some(*AIR))
        .map_or(from.y, |cell| cell.y + 1);
    let breath = Breath {
        radius: rules.cloud_radius,
        ticks: rules.cloud_ticks,
        colour: rules.cloud_colour,
    };
    cloud::breathe(world, dragon, mouth.with_y(f64::from(floor)), &breath);
}

/// Leave the perch, to charge at `charge` if there is someone to charge at.
fn leave(world: &mut World, dragon: Entity, state: &mut Dragon, charge: Option<DVec3>) {
    let takeoff = world.get::<OnStartTakeoff>(dragon).map(|on| on.0.clone());
    if let Some(takeoff) = takeoff {
        on_hurt::run(world, dragon, &takeoff, None);
    }
    sit(world, dragon, false);
    watch(state, None);
    state.borne = 0.0;
    state.flight.aim = None;
    state.flight.route = None;
    state.flight.turning = 0.0;
    state.phase = Phase::TakingOff { charge };
}

/// From the tick after [`leave`], when the definition's flying goals are back.
fn take_off(
    world: &mut World,
    dragon: Entity,
    state: &mut Dragon,
    stage: Stage,
    (feet, charge): (DVec3, Option<DVec3>),
) {
    if let Some(at) = charge
        && world.get::<DragonCharge>(dragon).is_some()
    {
        state.flight.straight_to(at);
        state.phase = Phase::Charging { past: 0 };
        return;
    }
    let far = perch(world, stage.centre).distance(feet) > ZONE.0;
    if far || world.get::<DragonTakeoff>(dragon).is_none() {
        state.phase = Phase::Circling;
        return;
    }
    if state.flight.aim.is_none() {
        // Off it goes the way it looks.
        let ahead = heading(state.flight.yaw);
        let first = flight::first_point(count(world, stage));
        let to = flight::nearest(DVec2::new(ahead.x, ahead.z) * 40.0, first);
        let way = route(
            world,
            stage,
            feet,
            (to, first),
            Some(place(world, stage, to)),
        );
        state.flight.set_off(way);
        next_point(world, state);
    }
}

fn charge(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3, past: u32) {
    let Some(rules) = world.get::<DragonCharge>(dragon).copied() else {
        state.phase = Phase::Circling;
        return;
    };
    let past = if past > 0 || state.flight.passed(feet, rules.zone) {
        past + 1
    } else {
        0
    };
    state.phase = if past > rules.give_up {
        Phase::Circling
    } else {
        Phase::Charging { past }
    };
}

fn set_health(world: &mut World, dragon: Entity, points: f32) {
    if let Some(mut health) = world.get_mut::<Health>(dragon) {
        health.current = points;
    }
}

/// Its health is gone.
fn die(world: &mut World, dragon: Entity, state: &mut Dragon, feet: DVec3) {
    send_actor_event(world, dragon, EnumsActorEvent::Death, 0);
    state.phase = if state.killed {
        Phase::Fading(0)
    } else {
        let killer = world
            .get::<crate::entity::mob::state::LastHurt>(dragon)
            .and_then(|hurt| {
                hurt.attacker
                    .filter(|_| hurt.by_player)
                    .zip(Some(hurt.cause))
            });
        // BDS tells it twice, and the killer of both.
        if let Some((player, cause)) = killer {
            crate::server::game::telemetry::killed(world, player, dragon, cause);
        }
        send_actor_event(world, dragon, EnumsActorEvent::Death, 0);
        if let Some((player, _)) = killer {
            crate::server::game::telemetry::boss_killed(world, player, dragon);
        }
        set_health(world, dragon, LAST_HEALTH);
        // It warns the nearest player at once.
        let target = prey(world, feet, PLAYER_RANGE).map(|(player, _)| player);
        watch(state, target);
        if std::mem::take(&mut state.warns) {
            warn(world, dragon, state, feet);
        }
        Phase::Dying(0)
    };
    let death = world.get::<OnDeath>(dragon).map(|on| on.0.clone());
    if let Some(death) = death {
        on_hurt::run(world, dragon, &death, None);
        // The next tick asks for its death goal.
        apply_pending_definition(world, dragon);
    }
    sit(world, dragon, false);
}

/// The tick `ticks` of its fading.
fn fade(world: &mut World, dragon: Entity, stage: Stage, feet: DVec3, ticks: u32) {
    if ticks == DEATH_HEARD {
        play_level_sound(world, Some(dragon), heard(feet), DEATH_SOUND, -1);
    }
    let shares: &[u32] = if world.get::<DragonDeath>(dragon).is_none() {
        // Without its goal there is no show: this tick is the last.
        &[100]
    } else if ticks >= FADING {
        &[PAID.0, PAID.1]
    } else if ticks > PAID_FROM && ticks.is_multiple_of(PAID_EVERY) {
        &[PAID.0]
    } else {
        &[]
    };
    let pays = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.do_mob_loot);
    if pays {
        for share in shares {
            spawn_experience(world, feet, stage.experience * share / 100);
        }
    }
}
