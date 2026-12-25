//! Living in a village: the bed, job site and bell a villager claims
//! ([`poi`], decision 0103), the profession its job site gives it and the
//! hours it keeps (`minecraft:dweller`, `minecraft:scheduler`). What it does
//! at those places are goals (`mob::ai::villager`).
//!
//! # Claims
//!
//! A mob whose dweller may find points looks around every `update_interval`
//! ticks ([`look_around`]):
//! 1. a claim whose block is gone, or that another mob holds, is dropped. One
//!    in an unloaded chunk is kept;
//! 2. without a bed it claims the nearest free one;
//! 3. with a bed, an adult that is no nitwit claims the nearest free job
//!    site. Until someone traded with it any will do, and it takes up that
//!    site's profession; later only one of its own profession;
//! 4. with a bed it picks the nearest bell.
//!
//! A villager that loses its job site before anyone traded with it is
//! unskilled again and its offers are forgotten; one that has traded keeps its
//! profession and looks for another site of it.
//!
//! The reach of a search and that a job needs a bed are the Minecraft Wiki's
//! account of Bedrock; a villager is not asked for a way to the place, as
//! that account has it. None of it is measured.
//!
//! With its claims a villager joins or founds a village ([`settlement`]). One
//! without a bed belongs to the village it stands in, and so does an iron
//! golem a village made, until it strays [`GOLEM_LEASH`] blocks from it. What
//! villages count is in [`census`], what they think of players in
//! [`standing`]. Raids do not exist.
//!
//! # The day
//!
//! The first event of a scheduler whose filter passes is what the mob should
//! do now. When that changes it follows between `min_delay_secs` and
//! `max_delay_secs` later, so a village does not move as one.

pub mod bed;
pub mod census;
pub mod love;
pub mod poi;
pub mod record;
pub mod settlement;
pub mod standing;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;
use tracing::warn;

use self::poi::{Claims, Poi, PointsOfInterest, Search, set_claims};
use self::settlement::{Member, Role, VillageId, Villages, enrol};
use super::MobKind;
use super::archetype::MobArchetype;
use super::components::SelfEvent;
use super::components::village::{DwellerConfig, DwellerRole, SchedulerConfig};
use super::events::{MobFacts, fire_event, fire_named, is_family};
use super::interaction::interact::broadcast_actor_event;
use super::state::Dead;
use super::trade::{Customer, Trades};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{Position, RuntimeId};
use crate::entity::definition::events::EventHandle;
use crate::entity::definition::flags::ActorFlags;

/// How far (sideways, up and down) a villager looks for a bed or a job site,
/// and for a bell.
pub const PLACE_REACH: (i32, i32) = (16, 4);
pub const BELL_REACH: (i32, i32) = (32, 12);
/// Villagers that look around in one tick; the others wait for the next.
const LOOKS_PER_TICK: usize = 8;
/// Ticks until a look that found the columns around it unread is repeated.
const LOOK_AGAIN_TICKS: u64 = 5;
/// Ticks between two looks at the clock.
const SCHEDULE_TICKS: u64 = 20;
/// How far a village's golem strays before it belongs to it no longer.
const GOLEM_LEASH: i32 = 16;
/// The family of villagers that never work.
const NITWIT: &str = "nitwit";
/// The event of a villager that lost its profession.
const UNSKILLED: &str = "minecraft:become_unskilled";
/// The packs' event for the shepherd is misspelt.
const SHEPHERD: (&str, &str) = ("shepherd", "minecraft:become_sheperd");

/// The tick a mob looks for points again.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct NextLook(pub u64);

/// The villager has lived in a village: founding another one earns players
/// nothing (`first_founding_reward`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Settled;

/// Which event of its scheduler a mob follows, and the one it is about to.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct DayPlan {
    current: Option<usize>,
    /// The tick it fires.
    due: Option<u64>,
}

/// Whether `mob` is a child.
fn is_child(world: &World, mob: Entity) -> bool {
    world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false))
}

/// The event that gives a mob of `kind` the profession `profession`.
pub fn becomes(kind: &MobArchetype, profession: &str) -> Option<EventHandle> {
    let (shepherd, event) = SHEPHERD;
    if profession == shepherd {
        return kind.events.event(event);
    }
    kind.events.event(&format!("minecraft:become_{profession}"))
}

/// System (exclusive, `EntityLogicSet`): villagers whose time has come look
/// for a bed, a job site and a bell, and golems for their village.
#[allow(clippy::type_complexity)]
pub fn tick_dwellers(
    world: &mut World,
    dwellers: &mut QueryState<
        (Entity, &DwellerConfig, Option<&NextLook>),
        (With<MobKind>, Without<Dead>, Without<Customer>),
    >,
    mut fresh: Local<Vec<(Entity, u64)>>,
    mut due: Local<Vec<(Entity, DwellerConfig)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (mob, config, next) in dwellers.iter(world) {
        let looks = match config.role {
            DwellerRole::Inhabitant => config.can_find_poi,
            DwellerRole::Defender => true,
            DwellerRole::Other => false,
        };
        if !looks {
            continue;
        }
        match next {
            None => fresh.push((mob, config.interval)),
            Some(next) if next.0 <= now && due.len() < LOOKS_PER_TICK => {
                due.push((mob, config.clone()));
            }
            Some(_) => {}
        }
    }
    for (mob, interval) in fresh.drain(..) {
        // Villagers that appear together do not all look at once.
        let wait = world
            .resource_mut::<EntityRandom>()
            .0
            .gen_range(1..=interval);
        world.entity_mut(mob).insert(NextLook(now + wait));
    }
    for (mob, config) in due.drain(..) {
        let done = match config.role {
            DwellerRole::Defender => {
                stand_guard(world, mob);
                true
            }
            _ => look_around(world, mob, &config),
        };
        let wait = if done {
            let spread = world
                .resource_mut::<EntityRandom>()
                .0
                .gen_range(0..=config.interval_spread);
            config.interval + spread
        } else {
            LOOK_AGAIN_TICKS
        };
        world.entity_mut(mob).insert(NextLook(now + wait));
    }
}

/// `mob` checks its claims and looks for those it lacks. Returns `false` when
/// the blocks around it were not all read yet and it must look again.
fn look_around(world: &mut World, mob: Entity, config: &DwellerConfig) -> bool {
    let Some(feet) = world.get::<Position>(mob).map(|p| p.0.floor().as_ivec3()) else {
        return true;
    };
    let works = !is_child(world, mob) && !is_family(world, mob, NITWIT);
    let novice = world.get::<Trades>(mob).is_none_or(Trades::is_novice);
    // Its profession is settled once someone traded with it.
    let settled = config.profession.as_deref().filter(|_| !novice);
    let before = world.get::<Claims>(mob).copied().unwrap_or_default();
    let mut claims = before;
    let mut site = None;
    let read = world.resource_scope(|world, mut points: Mut<PointsOfInterest>| {
        let world = &*world;
        let holds = |points: &PointsOfInterest, place: IVec3, fits: &dyn Fn(Poi) -> bool| {
            points.holder(place).is_none_or(|holder| holder == mob)
                && poi::at(world, points, place).is_none_or(|point| point.is_some_and(fits))
        };
        claims.bed = claims
            .bed
            .filter(|&bed| holds(&points, bed, &|kind| kind == Poi::Bed));
        claims.job = claims.job.filter(|&job| {
            holds(&points, job, &|kind| {
                matches!(kind, Poi::Job(gives) if config.profession.as_deref() == Some(gives))
            })
        });
        claims.bell = claims.bell.filter(|&bell| {
            poi::at(world, &points, bell).is_none_or(|point| point == Some(Poi::Bell))
        });
        if claims.bed.is_none() {
            match points.nearest(world, feet, PLACE_REACH, |points, place, kind| {
                kind == Poi::Bed && points.holder(place).is_none()
            }) {
                Search::Found(place, _) => claims.bed = Some(place),
                Search::Nothing => {}
                Search::Later => return false,
            }
        }
        if claims.bed.is_none() {
            return true;
        }
        if works && claims.job.is_none() {
            match points.nearest(world, feet, PLACE_REACH, |points, place, kind| {
                matches!(kind, Poi::Job(gives) if settled.is_none_or(|own| own == gives))
                    && points.holder(place).is_none()
            }) {
                Search::Found(place, Poi::Job(gives)) => {
                    claims.job = Some(place);
                    site = Some(gives);
                }
                Search::Found(..) | Search::Nothing => {}
                Search::Later => return false,
            }
        }
        if claims.bell.is_none() {
            match points.nearest(world, feet, BELL_REACH, |_, _, kind| kind == Poi::Bell) {
                Search::Found(place, _) => claims.bell = Some(place),
                Search::Nothing => {}
                Search::Later => return false,
            }
        }
        true
    });
    if !read && claims.job.is_none() {
        // Whether its trade goes with a lost job site is decided by the look
        // that has seen everything: until then it counts as claimed.
        claims.job = before.job;
    }
    if claims == before && world.resource::<PointsOfInterest>().lacks(claims) {
        // A restored villager whose bed or job site another one held, which
        // has left since.
        set_claims(world, mob, claims);
    }
    if claims != before {
        let founded = set_claims(world, mob, claims);
        if let Some(village) = founded
            && config.first_founding_reward > 0
            && world.get::<Settled>(mob).is_none()
        {
            standing::founded(world, village, config.first_founding_reward);
        }
        let gained = [
            (before.bed, claims.bed),
            (before.job, claims.job),
            (before.bell, claims.bell),
        ]
        .into_iter()
        .any(|(old, new)| new.is_some() && new != old);
        let event = if gained {
            EnumsActorEvent::VillagerHappy
        } else {
            EnumsActorEvent::VillagerAngry
        };
        broadcast_actor_event(world, mob, event, 0);
    }
    let village = home(world, claims, feet);
    enrol(
        world,
        mob,
        village.map(|village| Member {
            village,
            role: Role::Villager,
        }),
    );
    if village.is_some() && world.get::<Settled>(mob).is_none() {
        world.entity_mut(mob).insert(Settled);
    }
    if let Some(profession) = site {
        take_up(world, mob, profession);
    } else if read && novice && before.job.is_some() && claims.job.is_none() {
        lose_profession(world, mob);
    }
    read
}

/// The village of a villager with `claims` that stands at `feet`.
fn home(world: &World, claims: Claims, feet: IVec3) -> Option<VillageId> {
    let villages = world.resource::<Villages>();
    let bed = claims.bed.and_then(|bed| villages.of_place(bed));
    bed.or_else(|| villages.at(feet))
}

/// The golem `mob` belongs to the village it stands in.
fn stand_guard(world: &mut World, mob: Entity) {
    let Some(feet) = world.get::<Position>(mob).map(|p| p.0.floor().as_ivec3()) else {
        return;
    };
    let villages = world.resource::<Villages>();
    let stays = |id: &VillageId| {
        let village = villages.get(*id);
        village.is_some_and(|village| village.bounds().grown(GOLEM_LEASH).contains(feet))
    };
    let village = world
        .get::<Member>(mob)
        .map(|member| member.village)
        .filter(stays)
        .or_else(|| villages.at(feet));
    enrol(
        world,
        mob,
        village.map(|village| Member {
            village,
            role: Role::Defender,
        }),
    );
}

/// `mob` works at a site of `profession` from now on.
fn take_up(world: &mut World, mob: Entity, profession: &str) {
    let event = world
        .get::<MobKind>(mob)
        .and_then(|kind| becomes(&kind.0, profession));
    let Some(event) = event else {
        warn!(
            profession,
            "a job site gives a profession the mob does not know"
        );
        return;
    };
    if let Err(error) = fire_event(world, mob, &event, None) {
        warn!(profession, %error, "a villager could not take up its profession");
    }
}

fn lose_profession(world: &mut World, mob: Entity) {
    world.entity_mut(mob).remove::<Trades>();
    let known = world
        .get::<MobKind>(mob)
        .is_some_and(|kind| kind.0.events.event(UNSKILLED).is_some());
    if known {
        fire_named(world, mob, &SelfEvent(UNSKILLED.into()), None, "dweller");
    }
}

/// System (exclusive, `EntityLogicSet`): mobs with a scheduler do what the
/// hour asks for.
#[allow(clippy::type_complexity)]
pub fn tick_schedulers(
    world: &mut World,
    mobs: &mut QueryState<
        (Entity, &RuntimeId, &SchedulerConfig, Option<&DayPlan>),
        (With<MobKind>, Without<Dead>),
    >,
    mut due: Local<Vec<(Entity, SchedulerConfig, DayPlan)>>,
) {
    let now = world.resource::<TickCounter>().current;
    due.extend(
        mobs.iter(world)
            .filter(|(_, id, _, plan)| {
                // Each mob looks at the clock on its own tick.
                (id.0 as u64)
                    .wrapping_add(now)
                    .is_multiple_of(SCHEDULE_TICKS)
                    || plan.is_some_and(|plan| plan.due.is_some_and(|at| at <= now))
            })
            .map(|(mob, _, config, plan)| (mob, config.clone(), plan.copied().unwrap_or_default())),
    );
    for (mob, config, mut plan) in due.drain(..) {
        let before = plan;
        let facts = MobFacts {
            world,
            entity: mob,
            other: None,
        };
        let asked = config
            .events
            .iter()
            .position(|(filter, _)| filter.as_ref().is_none_or(|filter| filter.evaluate(&facts)));
        if asked != plan.current {
            let (least, most) = config.delay_ticks;
            let wait = world
                .resource_mut::<EntityRandom>()
                .0
                .gen_range(least..=most);
            plan = DayPlan {
                current: asked,
                due: asked.map(|_| now + wait),
            };
        }
        let fires = plan.due.is_some_and(|at| at <= now);
        if fires {
            plan.due = None;
        }
        if plan != before {
            world.entity_mut(mob).insert(plan);
        }
        if fires && let Some((_, event)) = plan.current.and_then(|index| config.events.get(index)) {
            fire_named(world, mob, event, None, "scheduler");
        }
    }
}
