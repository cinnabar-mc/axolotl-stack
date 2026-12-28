//! The shulker: a mob that sits on the side of a block in a shell.
//!
//! BDS 1.26.51's summon gives the actor data it starts with ([`actor_data`]) and
//! the pack its health, goals, colours and shot. What the shell does is measured on
//! BDS 1.26.71 (`docs/research/shulker-bds-1.26.71.md`):
//!
//! - It fills its cell and does not move. The block at its face holds it if it is one
//!   that does ([`holds`]), and one that does not may be before its opening. When its
//!   holder goes or it is shut in it turns to the first other side that fits, else it
//!   teleports. A liquid in its cell makes it teleport as well.
//! - Without a target it opens a little now and then to look around. While it has
//!   one it is wide open, and shoots (`mob::ai::ranged`,
//!   `entity::projectile::homing`).
//! - Shut, it has [`SHELL_ARMOUR`] armour points and no projectile hurts it.
//! - In a boat or minecart it opens and shuts all the same and nothing holds it.
//! - A piston's head or a block it moves that comes into its cell takes it one cell along
//!   ([`after_pistons`]). A block that gets there otherwise hurts it, and the tick after it
//!   teleports.
//! - Teleporting tries [`TELEPORT_TRIES`] random cells near it. A hit that leaves
//!   it under half its health makes it try one time in four, but it comes back at once
//!   ([`flee`]).
//! - A shulker's bullet that hits an open one makes another without a colour, less likely
//!   the more shulkers are around ([`multiply`]): that keeps their number in bounds.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;

use crate::dimension::build_range;
use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{FallDistance, Health, Position, Rotation, RuntimeId, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::drop_target;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::components::{PeekConfig, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::net::sound::{play_level_sound, queue_synced_sound};
use crate::entity::mob::state::{AttackTarget, Dead, StruckBy};
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::player_life::authority::push_players_out;
use crate::entity::riding::{Leave, Riding, dismount};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::block_update::support::Face;
use crate::server::game::redstone::Redstone;
use crate::server::game::redstone::kinds::FACES;
use crate::world::chunk::blocks;

/// The armour points of a shut shell.
pub(crate) const SHELL_ARMOUR: f32 = 20.0;
/// How far it opens to look around and to shoot, in percent, and how fast.
const IDLE_PEEK: u8 = 30;
const ATTACK_PEEK: u8 = 100;
const LID_STEP: u8 = 5;
/// It looks around one tick in this many, for one to three times [`IDLE_TICKS`] less
/// the tick it opens in: 19, 39 or 59.
const IDLE_CHANCE: u32 = 40;
const IDLE_TICKS: u32 = 20;
const TELEPORT_TRIES: usize = 5;
/// How far it teleports, in blocks on each axis.
const TELEPORT_REACH: i32 = 8;
/// Hurt below this share of its health, in whole points rounded up, it teleports one time
/// in [`FLEE_CHANCE`].
const FLEE_HEALTH: f32 = 0.5;
const FLEE_CHANCE: u32 = 4;
/// Every shulker this near, but for the one that was hit and one more, takes a fifth off
/// the chance that a bullet makes another. To the side 4 blocks count and 5 do not, over
/// it 8 do and 9 do not.
const CROWD_REACH: f64 = 4.5;
const CROWD_HEIGHT: f64 = 8.0;
const CROWD: f32 = 5.0;

const OPEN_SOUND: &str = "shulker.open";
const CLOSE_SOUND: &str = "shulker.close";
const TELEPORT_SOUND: &str = "teleport";

/// The shell of a shulker.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shell {
    /// Where the block that holds it is.
    pub(crate) face: Face,
    /// How far it is to be open, in percent.
    peek: u8,
    /// How far it is open.
    lid: u8,
    /// Ticks it still looks around.
    idle: u32,
    /// The states of its own cell, its holder and the cell it opens into when it
    /// last was found to fit: while they stay, so does it.
    fits: Option<[u32; 3]>,
    /// The tick from which on it teleports, because a block choked it.
    leaves: Option<u64>,
    /// The tick a piston last came at it in: a move takes two, and only one counts.
    pushed: Option<u64>,
    /// A hit just shut it ([`flee`]): it stays shut for the next tick of its own.
    fled: bool,
}

/// How wide and high a shut shell is to a player: it lands 0.98 over the floor and stops
/// 0.4999 before the middle (BDS 1.26.51, `on_shulker` and `into_shulker` of
/// `corpus-moved.json`).
const SOLID_WIDTH: f32 = 0.9998;
const SOLID_HEIGHT: f32 = 0.98;

impl Shell {
    /// How far the lid stands out: half a block, on Java Edition's curve, by which BDS
    /// 1.26.51 lifts a player that stands on it (`on_shulker`: 0.0245, 0.03, 0.041).
    fn stands_out(&self) -> f32 {
        let turn = (0.5 + f32::from(self.lid) / 100.0) * std::f32::consts::PI;
        0.5 - turn.sin() * 0.5
    }

    /// What a player stands on and runs into of a shulker at `feet`: its shell with the
    /// lid. Measured on one that sits on the floor.
    pub(crate) fn solid_box(&self, feet: DVec3) -> unastar_rules::movement::Aabb {
        let feet = feet.as_vec3().to_array();
        let mut aabb = unastar_rules::movement::Aabb::from_feet(feet, SOLID_WIDTH, SOLID_HEIGHT);
        let opens = -self.face.offset();
        for axis in 0..3 {
            let out = opens[axis] as f32 * self.stands_out();
            if out > 0.0 {
                aabb.max[axis] += out;
            } else {
                aabb.min[axis] += out;
            }
        }
        aabb
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            face: Face::Down,
            peek: 0,
            lid: 0,
            idle: 0,
            fits: None,
            leaves: None,
            pushed: None,
            fled: false,
        }
    }
}

/// The cell a shulker at `feet` is in.
fn cell_of(feet: DVec3) -> IVec3 {
    (feet + DVec3::Y * 0.5).floor().as_ivec3()
}

/// Where a shulker in `cell` stands.
fn feet_in(cell: IVec3) -> DVec3 {
    cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

/// The rows a new shulker has besides every living mob's (BDS 1.26.51's summon,
/// also in mid-air: shut, on the block below it).
pub(crate) fn actor_data(metadata: &mut EntityMetadata, feet: DVec3) {
    metadata.set_short(ids::ATTACHED, 1);
    show(metadata, &Shell::default(), cell_of(feet));
}

fn show(metadata: &mut EntityMetadata, shell: &Shell, cell: IVec3) {
    metadata.set_int(ids::PEEK_ID, i32::from(shell.peek));
    metadata.set_byte(ids::ATTACH_FACE, shell.face as i8);
    metadata.set_block_pos(ids::ATTACH_POS, cell);
}

/// The states a shell in `cell` held at `face` depends on; `None` where a chunk
/// is not loaded.
fn surroundings(world: &World, cell: IVec3, face: Face) -> Option<[u32; 3]> {
    let step = face.offset();
    Some([
        world.block_at(cell)?,
        world.block_at(cell + step)?,
        world.block_at(cell - step)?,
    ])
}

/// Solid blocks that hold no shulker all the same, and others that do (BDS 1.26.71, 1,227
/// blocks in their default state).
const HOLDS_NOT: [&str; 5] = [
    "minecraft:beacon",
    "minecraft:glowstone",
    "minecraft:honey_block",
    "minecraft:sea_lantern",
    "minecraft:tnt",
];
const HOLDS_TOO: [&str; 7] = [
    "minecraft:chorus_flower",
    "minecraft:chorus_plant",
    "minecraft:farmland",
    "minecraft:grass_path",
    "minecraft:mangrove_roots",
    "minecraft:piston",
    "minecraft:sticky_piston",
];
/// So do the copper grates, of every age and waxed.
const GRATE: &str = "copper_grate";

/// Whether a block of `state` holds a shulker at any of its sides and, before the opening
/// of one, shuts it in. Its shape does not count: glass, leaves and top slabs do neither.
pub(crate) fn holds(world: &World, state: u32) -> bool {
    world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| {
            let name = entry.string_id.as_str();
            HOLDS_TOO.contains(&name)
                || name.ends_with(GRATE)
                || (entry.data.solid && !HOLDS_NOT.contains(&name))
        })
}

/// Whether a block of `state` holds a shulker whose side `face` it is at. A piston holds
/// none on top of it; a sticky one does. (Every block was asked about its top and,
/// for what shuts a shulker in, its underside. That the other sides hold alike is
/// provisional.)
pub(crate) fn holds_at(world: &World, state: u32, face: Face) -> bool {
    holds(world, state) && !(face == Face::Down && world.registry().is(state, BlockId::PISTON))
}

fn fits(world: &World, [own, holder, opens_into]: [u32; 3], face: Face) -> bool {
    own == *blocks::AIR && holds_at(world, holder, face) && !holds(world, opens_into)
}

/// The first side of `cell` a shell fits on.
fn side_to_hold(world: &World, cell: IVec3) -> Option<Face> {
    FACES.into_iter().find(|&face| {
        surroundings(world, cell, face).is_some_and(|around| fits(world, around, face))
    })
}

/// A shulker, whether it has a target and whether it rides.
type Shelled = (
    Entity,
    Has<AttackTarget>,
    Has<Riding>,
    Option<&'static MobNetState>,
    &'static Position,
    &'static RuntimeId,
);

/// One that is due: its id, whether it has a target and whether it rides.
type Due = (i64, Entity, bool, bool);

/// System (exclusive, `PhysicsSet`, between the AI and the move): keep every
/// shulker in its place, unless it rides, and open and shut its shell. One that
/// has just appeared waits for the next tick. One that shares its cell with another tries to
/// teleport until it is alone, the newest first.
pub(crate) fn tick_shulkers(
    world: &mut World,
    shulkers: &mut QueryState<Shelled, (With<Shell>, Without<Dead>)>,
    mut due: Local<Vec<Due>>,
) {
    let mut cells: HashMap<IVec3, u32> = HashMap::new();
    for (mob, hunting, rides, net, position, id) in shulkers.iter(world) {
        if !rides {
            *cells.entry(cell_of(position.0)).or_default() += 1;
        }
        if !net.is_some_and(MobNetState::in_spawn_tick) {
            due.push((id.0, mob, hunting, rides));
        }
    }
    if due.is_empty() {
        return;
    }
    let comers: Vec<Comer> = world
        .get_resource::<Redstone>()
        .map(Redstone::actor_pushes)
        .into_iter()
        .flatten()
        .flat_map(|push| {
            // A head comes in the first tick of a move, the blocks before it land in the
            // second.
            let landed = push.carry_once.then_some(push.pushers);
            let landed = landed.into_iter().flatten();
            let landed = landed.map(|(aabb, _)| (aabb.min.floor().as_ivec3(), false));
            let heads = push.head.map(|cell| (cell, true));
            let cells: Vec<(IVec3, bool)> = heads.into_iter().chain(landed).collect();
            let way = push.dir;
            cells
                .into_iter()
                .map(move |(cell, head)| Comer { cell, way, head })
        })
        .collect();
    due.sort_unstable_by_key(|(id, ..)| std::cmp::Reverse(*id));
    for (_, mob, hunting, rides) in due.drain(..) {
        let cell = world.get::<Position>(mob).map(|at| cell_of(at.0));
        if !rides
            && let Some(sharing) = cell.and_then(|cell| cells.get_mut(&cell))
            && *sharing > 1
            && teleport(world, mob)
        {
            *sharing -= 1;
            continue;
        }
        tick(world, mob, hunting, rides, &comers);
    }
}

/// What a piston brings into a cell in this tick.
#[derive(Debug, Clone, Copy)]
struct Comer {
    cell: IVec3,
    way: IVec3,
    /// The head, not a block before it.
    head: bool,
}

/// Where a shulker in `cell`, held at `face`, is after pistons moved `comers`: one cell
/// along. If that is taken a head lifts it on top of what is there, leaves it on the way
/// west and down, and puts it into the block on the way up, which it then leaves. A block
/// comes into its cell and hurts it, but to the west and north it gets under what is ahead,
/// unless it sat on the ground. (BDS 1.26.71, three of each and alike but for one, which stayed
/// where two climbed. Provisional: the way up, of which the recorded table has nothing.)
fn after_pistons(world: &World, cell: IVec3, face: Face, comers: &[Comer]) -> IVec3 {
    let Some(comer) = comers.iter().find(|comer| comer.cell == cell) else {
        return cell;
    };
    let free = |cell: IVec3| world.block_at(cell) == Some(*blocks::AIR);
    let ahead = cell + comer.way;
    let instead = match (comer.head, comer.way) {
        (_, _) if free(ahead) => return ahead,
        (true, IVec3::Y) => return ahead,
        (true, IVec3::X | IVec3::Z | IVec3::NEG_Z) => ahead + IVec3::Y,
        (false, IVec3::NEG_X | IVec3::NEG_Z) if face != Face::Down => ahead - IVec3::Y,
        _ => return cell,
    };
    if free(instead) { instead } else { cell }
}

/// Whether the block at `cell` is one a piston moves right now.
fn on_the_way(world: &World, cell: IVec3) -> bool {
    world.block_at(cell).is_some_and(|state| {
        let entry = world.registry().get_by_runtime_id(state);
        entry.is_some_and(|entry| entry.string_id == "minecraft:moving_block")
    })
}

/// Whether a shell stays where it is. Of what came into its own cell only a liquid moves it;
/// a block does not, only hurts it ([`after_hurt`]).
fn stays(world: &World, [own, holder, opens_into]: [u32; 3], face: Face) -> bool {
    holds_at(world, holder, face)
        && !holds(world, opens_into)
        && world.registry().liquid_state(own).is_none()
}

fn tick(world: &mut World, mob: Entity, hunting: bool, rides: bool, comers: &[Comer]) {
    let (Some(mut feet), Some(mut shell)) = (
        world.get::<Position>(mob).map(|position| position.0),
        world.get::<Shell>(mob).copied(),
    ) else {
        return;
    };
    let mut cell = cell_of(feet);
    // Frozen until its chunk loads, as every mob is.
    if world.block_at(cell).is_none() {
        return;
    }
    let now = world.resource::<TickCounter>().current;
    if shell.leaves.is_some_and(|from| now >= from) {
        if teleport(world, mob) {
            return;
        }
        shell.leaves = None;
    }
    if !rides {
        let from = cell;
        let pushed_before = shell.pushed.is_some_and(|tick| tick + 1 == now);
        if !pushed_before && comers.iter().any(|comer| comer.cell == cell) {
            cell = after_pistons(world, cell, shell.face, comers);
            shell.pushed = Some(now);
        }
        // One that was pushed looks for a hold in the next tick, and one whose holder is on
        // its way, or a block into its own cell, waits for it.
        if cell == from
            && ![cell, cell + shell.face.offset()]
                .into_iter()
                .any(|cell| on_the_way(world, cell))
            && let Some(around) = surroundings(world, cell, shell.face)
            && shell.fits != Some(around)
        {
            if stays(world, around, shell.face) {
                shell.fits = Some(around);
            } else if let Some(face) = side_to_hold(world, cell) {
                shell = Shell {
                    face,
                    fits: None,
                    ..shell
                };
            } else if teleport(world, mob) {
                return;
            }
        }
        feet = feet_in(cell);
        hold_still(world, mob, feet);
    }

    let peek = if std::mem::take(&mut shell.fled) {
        0
    } else {
        next_peek(world, &mut shell, hunting)
    };
    if peek != shell.peek {
        shell.peek = peek;
        turn_lid(world, mob, peek, feet);
    }
    let was = shell.lid;
    shell.lid = if shell.lid < peek {
        (shell.lid + LID_STEP).min(peek)
    } else {
        shell.lid.saturating_sub(LID_STEP).max(peek)
    };
    if shell.lid > was {
        let filled = shell.solid_box(feet);
        push_players_out(world, &filled, -shell.face.offset().as_dvec3());
    }
    if let Some(mut stored) = world.get_mut::<Shell>(mob) {
        stored.set_if_neq(shell);
    }
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        show(&mut metadata, &shell, cell);
    }
}

/// Nothing its goals, a push or a hit did moves it, and its body does not turn.
fn hold_still(world: &mut World, mob: Entity, home: DVec3) {
    if let Some(mut position) = world.get_mut::<Position>(mob)
        && position.0 != home
    {
        position.0 = home;
    }
    if let Some(mut velocity) = world.get_mut::<Velocity>(mob)
        && velocity.0 != DVec3::ZERO
    {
        velocity.0 = DVec3::ZERO;
    }
    if let Some(mut rotation) = world.get_mut::<Rotation>(mob)
        && rotation.yaw != 0.0
    {
        rotation.yaw = 0.0;
    }
}

/// How far the shell is to be open this tick.
fn next_peek(world: &mut World, shell: &mut Shell, hunting: bool) -> u8 {
    if hunting {
        shell.idle = 0;
        return ATTACK_PEEK;
    }
    if shell.idle > 0 {
        shell.idle -= 1;
    } else {
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        if rng.gen_range(0..IDLE_CHANCE) == 0 {
            shell.idle = IDLE_TICKS * rng.gen_range(1..=3) - 1;
        }
    }
    if shell.idle > 0 { IDLE_PEEK } else { 0 }
}

/// The shell starts to open to `peek`, or to shut. It is heard a tick later, at its feet.
fn turn_lid(world: &mut World, mob: Entity, peek: u8, at: DVec3) {
    let sound = if peek == 0 { CLOSE_SOUND } else { OPEN_SOUND };
    queue_synced_sound(world, Some(mob), at, sound, -1);
    let Some(config) = world.get::<PeekConfig>(mob).cloned() else {
        return;
    };
    let events: &[SelfEvent] = match peek {
        0 => &config.on_close,
        ATTACK_PEEK => &config.on_target_open,
        _ => &config.on_open,
    };
    for event in events {
        let defined = world
            .get::<MobKind>(mob)
            .is_some_and(|kind| kind.0.events.event(&event.0).is_some());
        if defined {
            fire_named(world, mob, event, None, "minecraft:peek");
        }
    }
}

/// A cell near `mob` that fits, and the side of it to sit on, if a few tries find one.
fn place_near(world: &mut World, mob: Entity) -> Option<(IVec3, Face)> {
    let start = cell_of(world.get::<Position>(mob)?.0);
    let taken: Vec<IVec3> = world
        .query_filtered::<&Position, With<Shell>>()
        .iter(world)
        .map(|position| cell_of(position.0))
        .filter(|cell| (*cell - start).abs().max_element() <= TELEPORT_REACH)
        .collect();
    for _ in 0..TELEPORT_TRIES {
        let step = {
            let rng = &mut world.resource_mut::<EntityRandom>().0;
            let mut axis = || rng.gen_range(-TELEPORT_REACH..=TELEPORT_REACH);
            IVec3::new(axis(), axis(), axis())
        };
        let cell = start + step;
        if cell.y <= build_range(world).start || taken.contains(&cell) {
            continue;
        }
        if let Some(face) = side_to_hold(world, cell) {
            return Some((cell, face));
        }
    }
    None
}

/// Teleport `mob` to a cell near it that fits; whether it found one.
pub(crate) fn teleport(world: &mut World, mob: Entity) -> bool {
    let Some(from) = world.get::<Position>(mob).map(|position| position.0) else {
        return false;
    };
    let Some((cell, face)) = place_near(world, mob) else {
        return false;
    };
    play_level_sound(world, Some(mob), from, TELEPORT_SOUND, -1);
    settle(world, mob, cell, face);
    true
}

/// A hit makes `mob` teleport, and it comes back in the same tick: on BDS 1.26.71 its
/// teleport is heard, its viewers are told that it is shut, without the sound of that, and it
/// has not moved. (1.26.51's was elsewhere afterwards.) They are told of the other cell and
/// side in that tick as well, which this server leaves out. Provisional: that one with a
/// target opens again a tick later.
fn flee(world: &mut World, mob: Entity) -> bool {
    let Some(from) = world.get::<Position>(mob).map(|position| position.0) else {
        return false;
    };
    if place_near(world, mob).is_none() {
        return false;
    }
    play_level_sound(world, Some(mob), from, TELEPORT_SOUND, -1);
    if let Some(mut shell) = world.get_mut::<Shell>(mob) {
        shell.peek = 0;
        shell.idle = 0;
        shell.fled = true;
    }
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        metadata.set_int(ids::PEEK_ID, 0);
    }
    true
}

/// `mob` is in `cell` from now on, off whatever it rode, shutting, with nobody in
/// its sights.
fn settle(world: &mut World, mob: Entity, cell: IVec3, face: Face) {
    drop_target(world, mob);
    dismount(world, mob, Leave::Moved);
    let mut entity = world.entity_mut(mob);
    entity.insert((Position(feet_in(cell)), Velocity(DVec3::ZERO)));
    // It leaves the fall of a boat it was in behind.
    if let Some(mut fall) = entity.get_mut::<FallDistance>() {
        *fall = FallDistance::default();
    }
    let shell = Shell {
        face,
        lid: entity.get::<Shell>().map_or(0, |shell| shell.lid),
        ..Shell::default()
    };
    entity.insert(shell);
    if let Some(mut net) = entity.get_mut::<MobNetState>() {
        net.teleported();
    }
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        show(&mut metadata, &shell, cell);
    }
}

/// Whether `mob` is a shulker in a shut shell: from the tick it starts to shut to the
/// tick it starts to open, wherever its lid is.
pub(crate) fn is_shut(world: &World, mob: Entity) -> bool {
    world.get::<Shell>(mob).is_some_and(|shell| shell.peek == 0)
}

/// The projectile that hits `actor` this tick.
fn struck_by(world: &World, actor: Entity) -> Option<ActorType> {
    let now = world.resource::<TickCounter>().current;
    world
        .get::<StruckBy>(actor)
        .filter(|struck| struck.tick == now)
        .and_then(|struck| struck.actor_type)
}

/// Whether a hit of `cause` does nothing to `mob`, because its shell is shut: no projectile
/// gets through one.
pub(crate) fn deflects(world: &World, mob: Entity, cause: ActorDamageCause) -> bool {
    cause == ActorDamageCause::Projectile && is_shut(world, mob)
}

/// `hit` hurt `mob` and it lives: a shulker may teleport away.
pub(crate) fn after_hurt(world: &mut World, mob: Entity, hit: &Hit) {
    if world.get::<Shell>(mob).is_none() {
        return;
    }
    let weak = world
        .get::<Health>(mob)
        .is_some_and(|health| health.current.ceil() < health.max * FLEE_HEALTH);
    let flees = weak
        && world
            .resource_mut::<EntityRandom>()
            .0
            .gen_range(0..FLEE_CHANCE)
            == 0;
    if flees {
        flee(world, mob);
    } else if hit.cause == ActorDamageCause::Suffocation {
        // A block in its cell chokes it.
        let next = world.resource::<TickCounter>().current + 1;
        if let Some(mut shell) = world.get_mut::<Shell>(mob) {
            shell.leaves.get_or_insert(next);
        }
    } else if hit.cause == ActorDamageCause::Projectile
        && struck_by(world, mob) == Some(ActorType::ShulkerBullet)
    {
        multiply(world, mob);
    }
}

/// A bullet hit an open shulker: it teleports as from any hit, back to where it is
/// ([`flee`]), and another without its colour comes into the same cell, which one
/// of them leaves ([`tick_shulkers`]).
fn multiply(world: &mut World, mob: Entity) {
    if is_shut(world, mob) {
        return;
    }
    let (Some(at), Some(identifier)) = (
        world.get::<Position>(mob).map(|position| position.0),
        world
            .get::<MobKind>(mob)
            .map(|kind| kind.0.identifier.clone()),
    ) else {
        return;
    };
    if !flee(world, mob) {
        return;
    }
    let near = world
        .query_filtered::<&Position, (With<Shell>, Without<Dead>)>()
        .iter(world)
        .filter(|position| {
            let away = (position.0 - at).abs();
            away.x.max(away.z) <= CROWD_REACH && away.y <= CROWD_HEIGHT
        })
        .count();
    // Neither the one that was hit nor the first beside it counts.
    let crowd = near.saturating_sub(2) as f32;
    let roll: f32 = world.resource_mut::<EntityRandom>().0.r#gen();
    if roll < crowd / CROWD {
        return;
    }
    if let Err(error) = spawn_mob(world, &identifier, at, 0.0, SpawnCause::Spawned) {
        warn!(%error, "a bullet could not make another shulker");
    }
}
