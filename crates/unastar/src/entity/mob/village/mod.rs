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
//! 2. without a bed it claims the nearest free one. The places of a villager that is not
//!    loaded are not free ([`saved::is_kept`]);
//! 3. with a bed, an adult that is no nitwit claims the nearest free job
//!    site. Until someone traded with it any will do, and it takes up that
//!    site's profession; later only one of its own profession;
//! 4. with a bed it picks the nearest bell.
//!
//! A villager that loses its job site before anyone traded with it is
//! unskilled again and its offers are forgotten; one that has traded keeps its
//! profession and looks for another site of it.
//!
//! What it does not find in its own reach it gets from its village, at most 64 blocks
//! outside whose bounds it stands: a village knows every place one of its villagers ever had in reach, also when that one
//! is gone.
//!
//! The reach of a search, which is one block shorter to the east, the south and up, and
//! that a job needs a bed are BDS 1.26.51's (`measured/technical/village_reach.json`), and
//! so is what a village knows (`village_pool.json`). BDS deals the known places out in no
//! order we can see; here the nearest free one is taken. A villager is not asked for a
//! way to the place, as the Minecraft Wiki has it.
//!
//! With its claims a villager joins or founds a village ([`settlement`]). One
//! without a bed belongs to the village it stands in or near. An iron golem a village
//! made belongs to the one it stands in, until it strays [`GOLEM_LEASH`] blocks from it. What
//! villages count is in [`census`], what they think of players in
//! [`standing`], and what makes villagers hide in [`alarm`]. Raids on villages are
//! `mob::raid`.

pub mod alarm;
pub mod bed;
pub mod census;
pub mod love;
pub mod poi;
pub mod record;
pub mod saved;
pub mod settlement;
pub mod standing;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;
use tracing::warn;

use self::census::LastWorked;
use self::poi::{Claims, Poi, PointsOfInterest, Search, set_claims, settle};
use self::saved::{Look, Trade};
use self::settlement::{Member, Role, VillageId, Villages, enrol};
use super::MobKind;
use super::ai::villager::work_sound;
use super::archetype::MobArchetype;
use super::components::SelfEvent;
use super::components::village::{DwellerConfig, DwellerRole};
use super::events::{fire_event, fire_named, is_family};
use super::interaction::interact::broadcast_actor_event;
use super::state::Dead;
use super::trade::{self, Customer, Trades};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{Player, Position};
use crate::entity::definition::events::EventHandle;
use crate::entity::definition::flags::ActorFlags;

/// How far (sideways, up and down) a villager looks for a bed, a job site and a bell
/// ([`PointsOfInterest::nearest`]).
pub const PLACE_REACH: (i32, i32) = (16, 4);
/// Villagers that look around in one tick; the others wait for the next.
const LOOKS_PER_TICK: usize = 8;
/// How near a player must be. A guess: BDS's villager took a job with one 128
/// blocks away and none with one 144 away. That a raid asks for the same distance is
/// a guess too: it went on with one near and stood still with one 600 blocks off.
const WATCH_REACH: f64 = 136.0;
/// Ticks until a look that found the columns around it unread is repeated.
const LOOK_AGAIN_TICKS: u64 = 5;
/// How far a village's golem or cat strays before it belongs to it no longer.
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

/// The villager has lived in a village: one that is loaded again belongs to it at
/// once (`record`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Settled;

/// Whether `mob` is a child.
pub(in crate::entity::mob) fn is_child(world: &World, mob: Entity) -> bool {
    world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false))
}

/// The event that gives a mob of `kind` the profession `profession`.
pub fn becomes(kind: &MobArchetype, profession: &str) -> Option<EventHandle> {
    kind.events.event(&event_of(profession))
}

fn event_of(profession: &str) -> String {
    let (shepherd, event) = SHEPHERD;
    if profession == shepherd {
        return event.to_owned();
    }
    format!("minecraft:become_{profession}")
}

/// System (exclusive, `EntityLogicSet`): villagers whose time has come look
/// for a bed, a job site and a bell, and golems and cats for their village.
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
            DwellerRole::Defender | DwellerRole::Passive => true,
            DwellerRole::Hostile => false,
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
                stay_near(world, mob, Role::Defender);
                true
            }
            DwellerRole::Passive => {
                stay_near(world, mob, Role::Cat);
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
    let watched = is_watched(world, feet);
    saved::adopt(world);
    let mut claims = before;
    let mut site = None;
    let read = world.resource_scope(|world, mut points: Mut<PointsOfInterest>| {
        let world = &*world;
        let holds = |points: &PointsOfInterest, place: IVec3, fits: &dyn Fn(Poi) -> bool| {
            points.holder(place).is_none_or(|holder| holder == mob)
                && poi::at(world, points, place).is_none_or(|point| point.is_some_and(fits))
        };
        let is_free = |points: &PointsOfInterest, place: IVec3| {
            points.holder(place).is_none() && !saved::is_kept(world, place)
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
        let own = home(world, claims, feet);
        if claims.bed.is_none() {
            match search(world, &mut points, feet, own, |points, place, kind| {
                kind == Poi::Bed && is_free(points, place)
            }) {
                Search::Found(place, _) => claims.bed = Some(place),
                Search::Nothing => {}
                Search::Later => return false,
            }
        }
        if claims.bed.is_none() {
            return true;
        }
        if works && claims.job.is_none() && watched {
            match search(world, &mut points, feet, own, |points, place, kind| {
                matches!(kind, Poi::Job(gives) if settled.is_none_or(|own| own == gives))
                    && is_free(points, place)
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
            match search(world, &mut points, feet, own, |_, _, kind| {
                kind == Poi::Bell
            }) {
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
    if claims == before {
        settle(world, claims);
    } else {
        set_claims(world, mob, claims);
    }
    if claims != before {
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
    if let Some(village) = village {
        let seen = world.resource_scope(|world, mut points: Mut<PointsOfInterest>| {
            points.seen(world, feet, PLACE_REACH)
        });
        if let Some(village) = world.resource_mut::<Villages>().get_mut(village) {
            village.learn(seen);
        }
    }
    let trade = claims.job.and_then(|job| trade_at(world, job));
    let look = Look {
        role: Role::Villager,
        feet,
        claims,
        trade: trade.as_ref(),
        worked: world.get::<LastWorked>(mob).map(|worked| worked.0),
    };
    saved::note(world, mob, village, &look);
    if let Some(village) = village
        && world.get::<Settled>(mob).is_none()
    {
        world.entity_mut(mob).insert(Settled);
        if let Some(village) = world.resource_mut::<Villages>().get_mut(village) {
            village.standings.welcome(config.first_reward);
        }
    }
    if claims.job.is_some() {
        // Those of every tier, whether anybody clicks it or not, as BDS 1.26.51's. The
        // trade a site gives applies after this look: then with the next one.
        trade::stock(world, mob);
    }
    if let Some(profession) = site {
        take_up(world, mob, profession);
    } else if read && novice && before.job.is_some() && claims.job.is_none() {
        lose_profession(world, mob);
    }
    read
}

/// Whether a player is near enough to `block` for a village to live: BDS 1.26.51's
/// villager takes a job with a player 128 blocks away and none with one 144 away,
/// in chunks that tick all the same (`measured/technical/village_player.json`).
/// It walks, finds a bed and sleeps without one.
pub fn is_watched(world: &mut World, block: IVec3) -> bool {
    let mut players = world.query_filtered::<&Position, With<Player>>();
    players
        .iter(world)
        .any(|eyes| eyes.0.distance(block.as_dvec3()) <= WATCH_REACH)
}

/// The village of a villager with `claims` that stands at `feet`.
fn home(world: &World, claims: Claims, feet: IVec3) -> Option<VillageId> {
    let villages = world.resource::<Villages>();
    let bed = claims.bed.and_then(|bed| villages.of_place(bed));
    bed.or_else(|| villages.around(feet))
}

/// The nearest place `wanted` accepts in the reach of a villager that stands at `feet`,
/// else the nearest of those its `village` knows.
fn search(
    world: &World,
    points: &mut PointsOfInterest,
    feet: IVec3,
    village: Option<VillageId>,
    wanted: impl Fn(&PointsOfInterest, IVec3, Poi) -> bool,
) -> Search {
    let found = points.nearest(world, feet, PLACE_REACH, &wanted);
    if found != Search::Nothing {
        return found;
    }
    let points = &*points;
    village
        .and_then(|village| world.resource::<Villages>().get(village))
        .into_iter()
        .flat_map(|village| village.known())
        .filter_map(|place| Some((place, poi::at(world, points, place)??)))
        .filter(|&(place, kind)| wanted(points, place, kind))
        .min_by_key(|(place, _)| (place.distance_squared(feet), place.to_array()))
        .map_or(Search::Nothing, |(place, kind)| Search::Found(place, kind))
}

/// The golem or cat `mob` belongs to the village it stands in.
fn stay_near(world: &mut World, mob: Entity, role: Role) {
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
    enrol(world, mob, village.map(|village| Member { village, role }));
    let look = Look {
        role,
        feet,
        claims: Claims::default(),
        trade: None,
        worked: None,
    };
    saved::note(world, mob, village, &look);
}

/// The trade the job site at `job` gives.
fn trade_at(world: &World, job: IVec3) -> Option<Trade> {
    let points = world.resource::<PointsOfInterest>();
    let Some(Some(Poi::Job(name))) = poi::at(world, points, job) else {
        return None;
    };
    Some(Trade {
        name,
        event: event_of(name),
        sound: work_sound(name).unwrap_or("undefined"),
        weight: saved::weight_of(name),
    })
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
