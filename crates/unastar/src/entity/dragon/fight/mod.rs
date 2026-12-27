//! The fight around the ender dragon, in the End's own world
//! (`openspec/changes/dimensions/dragon-fight.md`).
//!
//! The first player in the End finds a dragon, a crystal on each tower and a
//! closed exit portal. The dragon's death opens the portal and a gateway, and
//! leaves an egg the first time. Four crystals on the rim of the portal bring a
//! dragon back ([`respawn`]). All of that is measured on BDS 1.26.51.
//!
//! [`DragonFight`] is the state, saved as BDS 1.26.51 saves it
//! ([`StoredEnd`]). Its rules keep anything from happening twice:
//!
//! - The fight's dragon is the one with the unique id of the record. A dragon of a
//!   command or an egg is nothing to the fight.
//! - While somebody is in the End the arena stays loaded, so its dragon is never
//!   missing for being out of sight. One that is lost all the same comes back with
//!   the id it had, so the lost one can no more be loaded beside it.
//! - What a death leaves is written in one tick, the last of the dragon's fading.
//! - A crash can leave the chunks and the record from two moments. After a start
//!   what is built and who is there decides ([`settle`]).

mod build;
mod places;
mod respawn;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use tracing::{info, warn};
use unastar_data::actor_identifiers::ActorType;

use self::respawn::Respawn;
use super::{
    Dragon, FIRST_EXPERIENCE, HealsDragons, LATER_EXPERIENCE, Stage, crystals, draw, enter, ground,
    heard_ahead,
};
use crate::command::exec::MobEvents;
use crate::dimension::portal::gateway;
use crate::dimension::{Dimension, worlds};
use crate::entity::components::{Player, Position};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::{MobUniqueId, unique_id};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::storage::level::records::StoredEnd;
use crate::world::WorldGenerator;
use crate::world::ecs::{
    ChunkManager, ColumnRequest, PendingActorRestore, request_column, world_to_chunk_coords,
};
use crate::world::level_data::LevelStorage;
use crate::world::rules::GameRules;

pub use respawn::crystal_placed;

pub(super) use respawn::crystal_lost;

/// The columns on each side of the middle that hold the towers, and those that
/// stay loaded: 112 blocks, which has the gateways and the dragon's rounds in it.
const SITE: i32 = 3;
const ARENA: i32 = 7;
/// A dragon farther out than this is brought back once nobody is in the End.
const HOME: f64 = 80.0;
/// Ticks the dragon may be missing before another comes (Java Edition).
const MISSING_TICKS: u32 = 1_200;
/// The version BDS writes for a fight it loaded; a new one's is 0.
const LOADED_VERSION: i8 = 1;
const SPAWN_SOUND: &str = "spawn";

/// The fight of an End.
#[derive(Resource, Debug)]
pub struct DragonFight {
    seed: i64,
    /// What a save writes.
    saved: StoredEnd,
    /// The level data was asked for the record.
    read: bool,
    /// What is built was compared with the record.
    settled: bool,
    /// The fight's dragon, while it is in the world.
    dragon: Option<Entity>,
    /// A dragon that is dead by the record was loaded.
    ghost: bool,
    /// Ticks the dragon was missing.
    missing: u32,
    respawn: Option<Respawn>,
}

impl DragonFight {
    /// The fight of a world with this seed that nobody has started.
    pub fn new(seed: i64) -> Self {
        Self {
            seed,
            saved: StoredEnd {
                gateways: places::gateways(seed).to_vec(),
                ..StoredEnd::default()
            },
            read: false,
            settled: false,
            dragon: None,
            ghost: false,
            missing: 0,
            respawn: None,
        }
    }

    /// The fight of an End that is generated so; a platform in the void has none.
    pub fn of(generator: &WorldGenerator) -> Option<Self> {
        match *generator {
            WorldGenerator::Java { seed }
            | WorldGenerator::RuntimeOverworld { seed }
            | WorldGenerator::Bedrock { seed, .. } => Some(Self::new(seed)),
            WorldGenerator::SuperFlat | WorldGenerator::RaisedFlat => Some(Self::new(0)),
            WorldGenerator::VoidSpawnPlatform { .. } => None,
        }
    }

    /// Its state as it is saved.
    pub fn saved(&self) -> &StoredEnd {
        &self.saved
    }

    fn origin(&self) -> Option<IVec3> {
        self.saved.exit_portal.map(IVec3::from_array)
    }

    fn stage(&self) -> Option<Stage> {
        Some(Stage {
            centre: self.origin()?.as_dvec3() + DVec3::new(0.5, 0.0, 0.5),
            experience: if self.saved.killed_before {
                LATER_EXPERIENCE
            } else {
                FIRST_EXPERIENCE
            },
        })
    }
}

/// The record a save writes, from any world of the server; `None` while the End
/// was not entered since the start, whose record stays as it is.
pub fn record(world: &World) -> Option<StoredEnd> {
    let end = worlds(world).find(|world| Dimension::of(world) == Dimension::TheEnd)?;
    let fight = end.get_resource::<DragonFight>()?;
    fight.read.then(|| fight.saved.clone())
}

/// Build a gateway in its frame around `middle`; its block actor is the caller's.
pub(crate) fn raise_gateway(world: &mut World, middle: IVec3) {
    build::gateway(world, middle);
}

/// The exit portal and whether it is open, once there is one.
pub fn exit_portal(world: &World) -> Option<(IVec3, bool)> {
    let origin = world.get_resource::<DragonFight>()?.origin()?;
    Some((origin, build::portal_open(world, origin)))
}

fn columns(reach: i32) -> impl Iterator<Item = (i32, i32)> {
    (-reach..reach).flat_map(move |x| (-reach..reach).map(move |z| (x, z)))
}

/// The dragons, by the ids they are saved under.
type Dragons = (Entity, &'static MobUniqueId);
type Crystals = QueryState<&'static Position, With<HealsDragons>>;

/// System (exclusive, `EntityLogicSet`, before [`super::tick_dragons`]): a tick of
/// the fight.
pub fn tick(
    world: &mut World,
    players: &mut QueryState<(), With<Player>>,
    dragons: &mut QueryState<Dragons, With<Dragon>>,
    crystals: &mut Crystals,
) {
    if !world.contains_resource::<DragonFight>() {
        return;
    }
    take_over_record(world);
    find(world, dragons);
    if players.iter(world).next().is_none() {
        rest(world);
        return;
    }
    keep_arena(world);
    if !world.resource::<DragonFight>().settled && !settle(world, dragons) {
        return;
    }
    // In the End a crystal lights the air it stands in, on BDS 1.26.51 too.
    let burning: Vec<IVec3> = crystals
        .iter(world)
        .map(|at| at.0.floor().as_ivec3())
        .collect();
    for cell in burning {
        build::light_air(world, cell);
    }
    let saved = &world.resource::<DragonFight>().saved;
    if !saved.spawned {
        arrive(world);
    } else if saved.killed {
        respawn::tick(world);
    } else {
        mind_dragon(world);
    }
}

fn take_over_record(world: &mut World) {
    if world.resource::<DragonFight>().read {
        return;
    }
    let stored = world
        .get_resource::<LevelStorage>()
        .and_then(LevelStorage::end)
        .cloned();
    let mut fight = world.resource_mut::<DragonFight>();
    fight.read = true;
    if let Some(stored) = stored {
        fight.saved = StoredEnd {
            version: LOADED_VERSION,
            ..stored
        };
    }
}

/// Look for the fight's dragon. One that just came into the world gets its part in
/// the fight, or goes, if the record has it dead.
fn find(world: &mut World, dragons: &mut QueryState<Dragons, With<Dragon>>) {
    let wanted = world.resource::<DragonFight>().saved.dragon;
    let found = dragons
        .iter(world)
        .find(|(_, id)| id.0 == wanted)
        .map(|(dragon, _)| dragon);
    let mut fight = world.resource_mut::<DragonFight>();
    let known = std::mem::replace(&mut fight.dragon, found);
    let Some(dragon) = found.filter(|_| known != found) else {
        return;
    };
    if fight.saved.killed {
        fight.dragon = None;
        fight.ghost = true;
        world.despawn(dragon);
    } else if let Some(stage) = fight.stage() {
        enter(world, dragon, stage);
    }
}

/// Nobody is in the End: it may fall asleep. A dragon that followed somebody far
/// out goes back to the middle, to be found there by the next.
fn rest(world: &mut World) {
    world.resource_mut::<ChunkManager>().keep(BTreeSet::new());
    let fight = world.resource::<DragonFight>();
    let (Some(dragon), Some(stage)) = (fight.dragon, fight.stage()) else {
        return;
    };
    let far = world
        .get::<Position>(dragon)
        .is_some_and(|at| at.0.x.abs().max(at.0.z.abs()) > HOME);
    if far && ground(world, places::DRAGON).is_some() {
        world.entity_mut(dragon).insert(Position(places::DRAGON));
        enter(world, dragon, stage);
    }
}

/// Keep the arena loaded, and what is around the dragon.
fn keep_arena(world: &mut World) {
    let around = world
        .resource::<DragonFight>()
        .dragon
        .and_then(|dragon| world.get::<Position>(dragon))
        .map(|at| world_to_chunk_coords(at.0.x.floor() as i32, at.0.z.floor() as i32));
    let mut kept: BTreeSet<(i32, i32)> = columns(ARENA).collect();
    if let Some((x, z)) = around {
        kept.extend(places::square(1).map(|(dx, dz)| (x + dx, z + dz)));
    }
    world.resource_mut::<ChunkManager>().keep(kept);
}

/// Whether the columns up to `reach` are there with what is saved in them. Asks
/// for them; does not wait for one that cannot be read.
fn ready(world: &mut World, reach: i32) -> bool {
    let mut ready = true;
    // Every one is asked for, also after one that is not there.
    for column in columns(reach) {
        ready &= here(world, column);
    }
    ready
}

fn here(world: &mut World, column: (i32, i32)) -> bool {
    match request_column(world, column) {
        ColumnRequest::Loading => false,
        ColumnRequest::Failed => true,
        ColumnRequest::Loaded => world
            .resource::<ChunkManager>()
            .get_by_coords(column.0, column.1)
            .is_none_or(|chunk| world.get::<PendingActorRestore>(chunk).is_none()),
    }
}

/// [`here`] for the columns within `reach` blocks of `at`.
fn here_around(world: &mut World, at: IVec3, reach: i32) -> bool {
    let corners = [(-1, -1), (-1, 1), (1, -1), (1, 1)];
    corners.into_iter().fold(true, |ready, (x, z)| {
        here(
            world,
            world_to_chunk_coords(at.x + x * reach, at.z + z * reach),
        ) && ready
    })
}

/// Compare the record with what is built, once after a start; whether that is done.
/// They differ when a crash fell between the writes of the chunks and of the record,
/// or a server saved one of them only. What is built and who is there counts:
///
/// - An open exit portal, or a gateway the record does not know, is a dragon's
///   death. If the fight's dragon is there all the same, or the portal is not, those
///   columns are older than the death, and nobody can have the egg.
/// - Beside a closed portal, a dragon the record does not name is the fight's: a
///   respawn, or the first arrival, that was not recorded.
/// - Four crystals on a closed portal without a dragon are a respawn.
///
/// Where that leaves a doubt the first reward and the egg count as given.
fn settle(world: &mut World, dragons: &mut QueryState<Dragons, With<Dragon>>) -> bool {
    if !ready(world, ARENA) {
        return false;
    }
    let opened = strike_off(world);
    let strangers = strangers(world, dragons);
    let stranger = strangers.first().copied();
    let fight = world.resource::<DragonFight>();
    let saved = &fight.saved;
    let (killed, spawned) = (saved.killed, saved.spawned);
    let first = if killed {
        saved.gateways.len() + 1 == places::GATEWAYS
    } else {
        !saved.killed_before
    };
    let named = fight.dragon.is_some() || fight.ghost;
    let unnamed = saved.dragon == StoredEnd::NO_DRAGON;
    let origin = fight.origin().or_else(|| build::portal_built(world));
    let Some(origin) = origin else {
        if opened > 0 {
            dismiss(world, &strangers);
            win(world, first, false);
        } else if let Some(dragon) = stranger.filter(|_| !spawned) {
            adopt(world, dragon);
        }
        world.resource_mut::<DragonFight>().settled = true;
        return true;
    };
    let open = build::portal_open(world, origin);
    let egg = build::egg_there(world, origin);
    let stands = build::portal_stands(world, origin);
    let crystals = respawn::on_rim(world, origin).is_some();
    let mut fight = world.resource_mut::<DragonFight>();
    fight.saved.exit_portal = Some(origin.to_array());
    fight.saved.spawned = true;
    if open {
        if !killed {
            dismiss(world, &strangers);
            win(world, false, opened == 0);
            info!("The dragon was dead already: its exit portal is open");
        }
    } else if crystals && !named && (killed || stranger.is_none()) {
        fight.saved.killed = true;
        fight.saved.killed_before = true;
        fight.saved.respawning = true;
        if !killed && opened == 0 {
            open_next(world);
        }
    } else if let Some(dragon) = stranger.filter(|_| !named) {
        // The one the record names is gone: it died before this one came.
        let died = opened > 0 || egg || !unnamed;
        fight.saved.killed_before |= killed || died;
        adopt(world, dragon);
        if !killed && died && opened == 0 {
            open_next(world);
        }
        info!("The dragon of the End is one its record does not know");
    } else if killed || opened > 0 || egg && !named {
        win(world, first && (named || !stands), !killed && opened == 0);
        info!("Built the exit portal of a won fight again");
    }
    restore_gateways(world);
    world.resource_mut::<DragonFight>().settled = true;
    true
}

/// Strike the next gateways off the record that are open already; how many.
fn strike_off(world: &mut World) -> usize {
    let mut opened = 0;
    while let Some(&next) = world.resource::<DragonFight>().saved.gateways.last()
        && build::gateway_there(world, places::gateway(next))
    {
        world.resource_mut::<DragonFight>().saved.gateways.pop();
        opened += 1;
    }
    opened
}

/// Open the gateways again that the record has open and the chunks do not.
fn restore_gateways(world: &mut World) {
    let unopened = world.resource::<DragonFight>().saved.gateways.clone();
    for number in (0..places::GATEWAYS as i32).filter(|number| !unopened.contains(number)) {
        let middle = places::gateway(number);
        if !build::gateway_there(world, middle) {
            build::gateway(world, middle);
        }
    }
}

/// The dragons in the End that the record does not name, the nearest to the middle
/// first.
fn strangers(
    world: &mut World,
    dragons: &mut QueryState<Dragons, With<Dragon>>,
) -> Vec<(Entity, i64)> {
    let world: &World = world;
    let named = world.resource::<DragonFight>().saved.dragon;
    let mut found: Vec<(f64, (Entity, i64))> = dragons
        .iter(world)
        .filter(|(_, id)| id.0 != named)
        .filter_map(|(dragon, id)| {
            let at = world.get::<Position>(dragon)?.0;
            Some((at.with_y(0.0).length_squared(), (dragon, id.0)))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, dragon)| dragon).collect()
}

fn dismiss(world: &mut World, dragons: &[(Entity, i64)]) {
    for &(dragon, _) in dragons {
        world.despawn(dragon);
    }
}

/// `dragon` is the fight's from now on.
fn adopt(world: &mut World, (dragon, id): (Entity, i64)) {
    let mut fight = world.resource_mut::<DragonFight>();
    fight.saved.dragon = id;
    fight.saved.killed = false;
    fight.saved.respawning = false;
    fight.dragon = Some(dragon);
    if let Some(stage) = fight.stage() {
        enter(world, dragon, stage);
    }
}

/// The first player is in the End. Everything appears in one tick, once towers
/// stand; where none do, one is raised a tick.
fn arrive(world: &mut World) {
    let on = world
        .get_resource::<MobEvents>()
        .is_none_or(|events| events.enabled && events.ender_dragon);
    if !on {
        return;
    }
    let Some(origin) = build::portal_place(world) else {
        return;
    };
    let towers = build::towers(world, world.resource::<DragonFight>().seed);
    let missing = towers.iter().find(|tower| !build::stands(world, **tower));
    if let Some(&tower) = missing {
        build::raise(world, tower);
        return;
    }
    for tower in towers {
        crown(world, tower);
    }
    build::portal(world, origin, false);
    let mut fight = world.resource_mut::<DragonFight>();
    fight.saved.exit_portal = Some(origin.to_array());
    fight.saved.spawned = true;
    // It may be there already, from before a crash ([`settle`]).
    match fight.dragon {
        Some(dragon) => {
            let id = fight.saved.dragon;
            adopt(world, (dragon, id));
        }
        None => bring_dragon(world, None),
    }
}

/// The crystal on `tower`, put there if there is none. On BDS 1.26.51 the game rule
/// that stops mobs from spawning stops these too, but not the dragon.
fn crown(world: &mut World, tower: places::Tower) -> Option<Entity> {
    let place = tower.crystal();
    let standing = crystals::all(world)
        .into_iter()
        .find(|(_, at)| at.distance(place) < 1.0);
    if let Some((crystal, _)) = standing {
        return Some(crystal);
    }
    let allowed = world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.do_mob_spawning);
    if !allowed {
        return None;
    }
    let yaw = (draw(world) * 360.0) as f32;
    let name = ActorType::EnderCrystal.name();
    match spawn_mob(world, name, place, yaw, SpawnCause::Spawned) {
        Ok(crystal) => {
            crystals::show_bottom(world, crystal);
            Some(crystal)
        }
        Err(error) => {
            warn!(%error, "a tower has no crystal");
            None
        }
    }
}

/// A dragon appears, under the unique id `id` if it takes the place of a lost one.
fn bring_dragon(world: &mut World, id: Option<i64>) {
    let name = ActorType::EnderDragon.name();
    let dragon = match spawn_mob(world, name, places::DRAGON, 0.0, SpawnCause::Spawned) {
        Ok(dragon) => dragon,
        Err(error) => {
            warn!(%error, "no dragon could be spawned");
            return;
        }
    };
    if let Some(id) = id {
        world.entity_mut(dragon).insert(MobUniqueId(id));
    }
    let id = unique_id(world, dragon);
    adopt(world, (dragon, id));
    let head = heard_ahead(places::DRAGON, 0.0);
    play_level_sound(world, Some(dragon), head, SPAWN_SOUND, -1);
}

/// The dragon lives: if it stays away for too long another takes its place.
fn mind_dragon(world: &mut World) {
    if world.resource::<DragonFight>().dragon.is_some() {
        world.resource_mut::<DragonFight>().missing = 0;
        return;
    }
    if !ready(world, ARENA) {
        return;
    }
    let mut fight = world.resource_mut::<DragonFight>();
    fight.missing += 1;
    if fight.missing < MISSING_TICKS {
        return;
    }
    fight.missing = 0;
    let id = Some(fight.saved.dragon).filter(|&id| id != StoredEnd::NO_DRAGON);
    warn!(
        ?id,
        "The dragon of the End is lost; another takes its place"
    );
    bring_dragon(world, id);
}

/// Whether the last tick of `dragon`'s fading may come: what its death opens is
/// loaded.
pub(super) fn may_end(world: &mut World, dragon: Entity) -> bool {
    let Some(fight) = world
        .get_resource::<DragonFight>()
        .filter(|fight| fight.dragon == Some(dragon))
    else {
        return true;
    };
    let gateway = fight.saved.gateways.last().copied().map(places::gateway);
    let portal = fight.origin();
    [(portal, 3), (gateway, 1)]
        .into_iter()
        .filter_map(|(at, reach)| Some((at?, reach)))
        .fold(true, |ready, (at, reach)| {
            here_around(world, at, reach) && ready
        })
}

/// `dragon` has faded. If it is the fight's, the fight is won.
pub(super) fn slain(world: &mut World, dragon: Entity) {
    let ours = world
        .get_resource::<DragonFight>()
        .filter(|fight| fight.dragon == Some(dragon));
    if let Some(fight) = ours {
        let first = !fight.saved.killed_before;
        win(world, first, true);
    }
}

/// The exit portal opens; `egg`: with the egg on it; `next`: and the next gateway.
fn win(world: &mut World, egg: bool, next: bool) {
    let mut fight = world.resource_mut::<DragonFight>();
    fight.dragon = None;
    fight.missing = 0;
    let saved = &mut fight.saved;
    saved.killed = true;
    saved.killed_before = true;
    saved.respawning = false;
    saved.spawned = true;
    let origin = fight.origin().or_else(|| build::portal_place(world));
    if let Some(origin) = origin {
        world.resource_mut::<DragonFight>().saved.exit_portal = Some(origin.to_array());
        build::portal(world, origin, true);
        if egg {
            build::egg(world, origin);
        }
    }
    if next {
        open_next(world);
    }
}

/// The next gateway opens.
fn open_next(world: &mut World) {
    let next = world.resource_mut::<DragonFight>().saved.gateways.pop();
    if let Some(number) = next {
        let middle = places::gateway(number);
        build::gateway(world, middle);
        gateway::opened(world, middle);
    }
}
