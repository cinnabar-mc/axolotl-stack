//! The wandering trader's visits.
//!
//! A world counts the days since a trader was announced. At its first tick, and then
//! every 24,000 ticks whether somebody plays or not, it looks whether to announce one,
//! with a chance of 25 percent for each day, 75 at most; else it is one more day. An
//! announced trader waits, and no look takes place meanwhile, until a player is near a
//! bell that villagers claimed. Then it stands beside the bell with room for it. Its
//! llamas, its goods and when it leaves again are its definition's (`spawn_entity`,
//! `economy_trade_table`, `timer`, `despawn`); the event `minecraft:scheduled` marks it
//! as one the world sent.
//!
//! `/mobevent minecraft:wandering_trader_event`, `/mobevent events_enabled` and
//! `doMobSpawning` turn the visits off. Only the overworld has any.
//!
//! All this is saved as BDS saves it (`schedulerWT`, [`TraderVisits::to_record`]). The
//! two steps, the chance, what each does to the record, that a bell and villagers are needed and how
//! near to the bell the trader stands are those of 171 looks of BDS 1.26.51
//! (`measured/technical/trader_visits.json`).
//!
//! Provisional: that the bell is within 48 blocks of the player (36 was seen); how often
//! an announced one looks for a player; and that it waits while one that came before is
//! loaded without a name tag: BDS was not watched long enough to tell, and one look of its
//! (the thirteenth, a bell 36 blocks away) ended with four llamas and a record that one
//! visit does not leave, so a second trader may have come at once.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;

use crate::command::exec::MobEvents;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{GameMode, Player, Position};
use crate::entity::mob::components::trader::SentByTheWorld;
use crate::entity::mob::interaction::naming::CustomName;
use crate::entity::mob::persistence::unique_id;
use crate::entity::mob::state::Dead;
use crate::entity::mob::village::census::highest_floor;
use crate::entity::mob::village::poi::Claims;
use crate::entity::mob::{ActorReference, SpawnCause, spawn_mob_as};
use crate::entity::systems::physics::{collides_with_blocks, living_liquid};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::registry::collision::Aabb;
use crate::storage::level::nbt::{Compound, Tag, read_record, write_record};
use crate::world::ecs::ChunkManager;
use crate::world::weather::rule_on;

/// Ticks between two looks.
const ATTEMPT_TICKS: u64 = 24_000;
/// The chance for each day without a visit, and the highest, in percent.
const DAILY_CHANCE: u32 = 25;
const MAX_CHANCE: u32 = 75;
/// How often an announced trader looks for a player.
const ARRIVAL_TICKS: u64 = 20;
/// How far from a player the bell may be, on every axis.
const RANGE: i32 = 48;
/// How far from the bell it appears: so many blocks sideways, but not on it, and up or
/// down.
const BESIDE: f64 = 4.0;
const STEP: i32 = 4;
/// Random columns tried.
const COLUMNS: usize = 20;
/// The room it needs: its collision box.
const ROOM: DVec3 = DVec3::new(0.6, 1.9, 0.6);
const EVENT: &str = "minecraft:wandering_trader_event";
const TRADER: (&str, &str) = ("minecraft:wandering_trader", "minecraft:scheduled");

const DAYS: &str = "daysSinceLastWTSpawn";
const COMING: &str = "isSpawningWT";
const NEXT: &str = "nextWTSpawnCheckTick";
const HERE: &str = "existingWT";

/// When the next attempt is, and how likely it is.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TraderVisits {
    /// The tick of the world of the next look.
    pub next: u64,
    /// The days counted since a trader was announced.
    pub days: u32,
    /// One is announced: it comes to the next player near a village with a bell.
    pub coming: bool,
    /// The unique id of the last one that came.
    pub last: Option<i64>,
}

impl TraderVisits {
    /// The record `schedulerWT`.
    pub fn to_record(self) -> Vec<u8> {
        let days = i32::try_from(self.days).unwrap_or(i32::MAX);
        let next = i64::try_from(self.next).unwrap_or(i64::MAX);
        let mut fields = Compound::from([
            (DAYS.to_owned(), Tag::Int(days)),
            (COMING.to_owned(), Tag::Byte(i8::from(self.coming))),
            (NEXT.to_owned(), Tag::Long(next)),
        ]);
        if let Some(last) = self.last {
            fields.insert(HERE.to_owned(), Tag::Long(last));
        }
        write_record(&fields)
    }

    /// `None` when `record` is not one.
    pub fn from_record(record: &[u8]) -> Option<Self> {
        let fields = read_record(record).ok()?;
        let (Tag::Int(days), Tag::Byte(coming), Tag::Long(next)) =
            (fields.get(DAYS)?, fields.get(COMING)?, fields.get(NEXT)?)
        else {
            return None;
        };
        let last = match fields.get(HERE) {
            None => None,
            Some(Tag::Long(id)) => Some(*id),
            Some(_) => return None,
        };
        let known = 3 + usize::from(last.is_some());
        (fields.len() == known).then_some(Self {
            next: u64::try_from(*next).ok()?,
            days: u32::try_from(*days).ok()?,
            coming: *coming != 0,
            last,
        })
    }
}

/// System (exclusive, `EntityLogicSet`): announce a trader when its day has come, and
/// have an announced one arrive where a player is near a village.
pub fn send_traders(
    world: &mut World,
    players: &mut QueryState<(&Position, Option<&GameMode>), With<Player>>,
    mut hosts: Local<Vec<DVec3>>,
) {
    let now = world.resource::<TickCounter>().current;
    let Some(&visits) = world.get_resource::<TraderVisits>() else {
        return;
    };
    let looks = !visits.coming && now >= visits.next;
    let arrives = visits.coming && now.is_multiple_of(ARRIVAL_TICKS);
    if !looks && !arrives {
        return;
    }
    hosts.clear();
    hosts.extend(
        players
            .iter(world)
            .filter(|(_, mode)| *mode != Some(&GameMode::Spectator))
            .map(|(eyes, _)| eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT),
    );
    if looks {
        announce(world, visits, now, hosts.len());
    } else {
        if hosts.is_empty() || !allowed(world) || one_is_here(world) {
            return;
        }
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let host = hosts[random.gen_range(0..hosts.len())];
        if let Some(trader) = visit(world, host) {
            let last = Some(unique_id(world, trader));
            let mut visits = world.resource_mut::<TraderVisits>();
            visits.coming = false;
            visits.last = last;
        }
    }
}

/// The look of a day: a trader is announced, or it is one more day without.
///
/// Every world looks at its first tick, so what this takes from the random numbers all
/// mobs share decides what they do afterwards. The seeds of the mobs' tests go with a
/// look that takes none in an empty world and two while someone plays, so it does: the
/// second one, once the player to visit, is not used.
fn announce(world: &mut World, visits: TraderVisits, now: u64, players: usize) {
    let chance = visits.days.saturating_mul(DAILY_CHANCE).min(MAX_CHANCE);
    let mut coming = false;
    if allowed(world) && (chance > 0 || players > 0) {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        coming = random.gen_range(0..100) < chance;
        if players > 0 {
            let _ = random.gen_range(0..players);
        }
    }
    world.insert_resource(TraderVisits {
        next: now.saturating_add(ATTEMPT_TICKS),
        days: if coming {
            0
        } else {
            visits.days.saturating_add(1)
        },
        coming,
        last: visits.last,
    });
}

/// Whether a living trader the world sent is loaded that nobody named.
fn one_is_here(world: &mut World) -> bool {
    let mut traders =
        world.query_filtered::<(), (With<SentByTheWorld>, Without<Dead>, Without<CustomName>)>();
    traders.iter(world).next().is_some()
}

fn allowed(world: &World) -> bool {
    let events = world
        .get_resource::<MobEvents>()
        .copied()
        .unwrap_or_default();
    let overworld = world
        .get_resource::<ChunkManager>()
        .is_some_and(|chunks| chunks.dimension() == 0);
    events.allows(EVENT) && overworld && rule_on(world, "domobspawning")
}

/// Have a trader appear beside the bell of a village near the player who stands at
/// `host`, if one of the columns tried has a place for it.
fn visit(world: &mut World, host: DVec3) -> Option<Entity> {
    let bell = bell_near(world, host.floor().as_ivec3())?;
    let (feet, yaw) = (0..COLUMNS).find_map(|_| place(world, bell))?;
    let (identifier, event) = TRADER;
    let reference = ActorReference {
        identifier: identifier.into(),
        event: Some(event.into()),
    };
    spawn_mob_as(world, &reference, feet, yaw, SpawnCause::Spawned)
        .inspect_err(|error| warn!(%error, "the wandering trader did not appear"))
        .ok()
}

/// The nearest bell villagers meet at within [`RANGE`] of `host`.
fn bell_near(world: &mut World, host: IVec3) -> Option<IVec3> {
    let mut villagers = world.query::<&Claims>();
    villagers
        .iter(world)
        .filter_map(|claims| claims.bell)
        .filter(|bell| (*bell - host).abs().cmple(IVec3::splat(RANGE)).all())
        .min_by_key(|bell| bell.distance_squared(host))
}

/// Try one random column around the `bell`: where a trader's feet can be there,
/// and which way it faces.
fn place(world: &mut World, bell: IVec3) -> Option<(DVec3, f32)> {
    let random = &mut world.resource_mut::<EntityRandom>().0;
    let reach = BESIDE as i32;
    let aside = IVec3::new(
        random.gen_range(-reach..=reach),
        0,
        random.gen_range(-reach..=reach),
    );
    if aside == IVec3::ZERO || aside.as_dvec3().length() > BESIDE {
        return None;
    }
    let top = bell + aside + IVec3::Y * STEP;
    let yaw = random.gen_range(0.0f32..360.0);
    let ground = highest_floor(world, top, 2 * STEP + 1)?;
    let feet = ground.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
    let half = ROOM.with_y(0.0) / 2.0;
    let room = Aabb::new(feet - half, feet + half + DVec3::Y * ROOM.y);
    let free = !collides_with_blocks(&*world, room) && living_liquid(&*world, room).is_none();
    free.then_some((feet, yaw))
}
