//! The shulker: a mob that sits on the side of a block in a shell.
//!
//! BDS 1.26.51's summon gives the actor data it starts with ([`actor_data`]) and
//! the pack its health, goals, colours and shot. What the shell does is described
//! nowhere and not measured; it follows Java Edition:
//!
//! - It fills its block and does not move. The block at its face holds it, by a
//!   whole side, and the cell it opens into must have no collision. When either
//!   goes it turns to another side that fits, else it teleports.
//! - Without a target it opens a little now and then to look around. While it has
//!   one it is wide open, and shoots (`mob::ai::ranged`,
//!   `entity::projectile::homing`).
//! - Shut, it has [`SHELL_ARMOUR`] armour points and arrows and tridents bounce
//!   off it.
//! - In a boat or minecart it opens and shuts all the same and nothing holds it;
//!   it teleports out of one.
//! - A piston's head that comes into its cell makes it jump one cell ahead, and one that
//!   comes up from below one cell down, into the piston, where it stays (BDS 1.26.51,
//!   `data/measured/mobs/pushed.json`). A head beside it and the blocks a piston moves
//!   do not move it; one that lands in its cell hurts it, and then it teleports (BDS: 1
//!   and 5 ticks after the first hurt, here 1). Provisional: that a head from above sends
//!   it ahead too, and that it does not jump into a cell that is taken.
//! - Teleporting tries [`TELEPORT_TRIES`] random cells near it. A hit that leaves
//!   it under half its health makes it try one time in four.
//! - A shulker's bullet that hits an open one makes it teleport and leave another
//!   of its colour behind, less likely the more shulkers are around: that keeps
//!   their number in bounds.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::NBTTag;

use crate::dimension::build_range;
use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{FallDistance, Health, Position, Rotation, Velocity};
use crate::entity::definition::DefinitionState;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::drop_target;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::components::{PeekConfig, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::ActorDecodeError;
use crate::entity::mob::state::{AttackTarget, Dead, StruckBy};
use crate::entity::mob::{Inherited, MobKind, spawn_offspring};
use crate::entity::player_life::authority::push_players_out;
use crate::entity::riding::{Leave, Riding, dismount};
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::registry::collision::block_collision_aabbs;
use crate::server::game::block_update::support::{Face, face_covered};
use crate::server::game::redstone::Redstone;
use crate::server::game::redstone::kinds::FACES;
use crate::world::chunk::blocks;

/// The armour points of a shut shell.
pub(crate) const SHELL_ARMOUR: f32 = 20.0;
/// How far it opens to look around and to shoot, in percent, and how fast.
const IDLE_PEEK: u8 = 30;
const ATTACK_PEEK: u8 = 100;
const LID_STEP: u8 = 5;
/// It looks around one tick in this many, for one to three times [`IDLE_TICKS`].
const IDLE_CHANCE: u32 = 40;
const IDLE_TICKS: u32 = 20;
const TELEPORT_TRIES: usize = 5;
/// How far it teleports, in blocks on each axis.
const TELEPORT_REACH: i32 = 8;
/// Hurt below this share of its health, it teleports one time in
/// [`FLEE_CHANCE`].
const FLEE_HEALTH: f32 = 0.5;
const FLEE_CHANCE: u32 = 4;
/// Every other shulker this near takes a fifth off the chance that a bullet
/// makes one more.
const CROWD_RANGE: f64 = 8.0;
const CROWD: f32 = 5.0;

const OPEN_SOUND: &str = "shulker.open";
const CLOSE_SOUND: &str = "shulker.close";
const TELEPORT_SOUND: &str = "teleport";

/// The side it sits on, as Java Edition's records name it.
const FACE_TAG: &str = "AttachFace";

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

fn middle(feet: DVec3) -> DVec3 {
    feet + DVec3::Y * 0.5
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

fn fits([own, holder, opens_into]: [u32; 3], face: Face) -> bool {
    own == *blocks::AIR
        && face_covered(holder, face.opposite(), [0.0, 1.0, 0.0, 1.0])
        && block_collision_aabbs(opens_into).next().is_none()
}

/// The first side of `cell` a shell fits on.
fn side_to_hold(world: &World, cell: IVec3) -> Option<Face> {
    FACES
        .into_iter()
        .find(|&face| surroundings(world, cell, face).is_some_and(|around| fits(around, face)))
}

/// A shulker, whether it has a target and whether it rides.
type Shelled = (
    Entity,
    Has<AttackTarget>,
    Has<Riding>,
    Option<&'static MobNetState>,
);

/// System (exclusive, `PhysicsSet`, between the AI and the move): keep every
/// shulker in its place, unless it rides, and open and shut its shell. One that
/// has just appeared waits for the next tick.
pub(crate) fn tick_shulkers(
    world: &mut World,
    shulkers: &mut QueryState<Shelled, (With<Shell>, Without<Dead>)>,
    mut due: Local<Vec<(Entity, bool, bool)>>,
) {
    due.extend(
        shulkers
            .iter(world)
            .filter(|(_, _, _, net)| !net.is_some_and(MobNetState::in_spawn_tick))
            .map(|(mob, hunting, rides, _)| (mob, hunting, rides)),
    );
    if due.is_empty() {
        return;
    }
    let heads: Vec<(IVec3, IVec3)> = world
        .get_resource::<Redstone>()
        .map(Redstone::actor_pushes)
        .into_iter()
        .flatten()
        .filter_map(|push| Some((push.head?, push.dir)))
        .collect();
    for (mob, hunting, rides) in due.drain(..) {
        tick(world, mob, hunting, rides, &heads);
    }
}

/// Where a shulker in `cell` is after the piston heads `heads`, each with its way, came
/// out in this tick.
fn after_pistons(world: &World, cell: IVec3, heads: &[(IVec3, IVec3)]) -> IVec3 {
    let Some((_, way)) = heads.iter().find(|(head, _)| *head == cell) else {
        return cell;
    };
    let to = if *way == IVec3::Y {
        cell - *way
    } else {
        cell + *way
    };
    let free = world
        .block_at(to)
        .is_some_and(|state| state == *blocks::AIR || is_piston(world, state));
    if free { to } else { cell }
}

fn is_piston(world: &World, state: u32) -> bool {
    let blocks = world.registry();
    blocks.is(state, BlockId::PISTON) || blocks.is(state, BlockId::STICKY_PISTON)
}

/// Whether a shell held at `face` stays where it is. A block that came into its own cell
/// does not move it, only hurt it ([`after_hurt`]); in a piston it stays whatever is over
/// it. Out of water and lava it goes at once: BDS 1.26.51's were gone after 3 to 12 ticks
/// (`technical.py run shulkers`) and never drowned (`data/measured/mobs/surroundings.json`).
fn stays(world: &World, [own, holder, opens_into]: [u32; 3], face: Face) -> bool {
    world.registry().liquid_state(own).is_none()
        && face_covered(holder, face.opposite(), [0.0, 1.0, 0.0, 1.0])
        && (is_piston(world, own) || block_collision_aabbs(opens_into).next().is_none())
}

fn tick(world: &mut World, mob: Entity, hunting: bool, rides: bool, heads: &[(IVec3, IVec3)]) {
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
        cell = after_pistons(world, cell, heads);
        if let Some(around) = surroundings(world, cell, shell.face)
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

    let peek = next_peek(world, &mut shell, hunting);
    if peek != shell.peek {
        shell.peek = peek;
        turn_lid(world, mob, peek, middle(feet));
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
            shell.idle = IDLE_TICKS * rng.gen_range(1..=3);
        }
    }
    if shell.idle > 0 { IDLE_PEEK } else { 0 }
}

/// The shell starts to open to `peek`, or to shut.
fn turn_lid(world: &mut World, mob: Entity, peek: u8, at: DVec3) {
    let sound = if peek == 0 { CLOSE_SOUND } else { OPEN_SOUND };
    play_level_sound(world, Some(mob), at, sound, -1);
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

/// Teleport `mob` to a cell near it that fits; whether it found one.
pub(crate) fn teleport(world: &mut World, mob: Entity) -> bool {
    let Some(from) = world.get::<Position>(mob).map(|position| position.0) else {
        return false;
    };
    let start = cell_of(from);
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
            play_level_sound(world, Some(mob), middle(from), TELEPORT_SOUND, -1);
            settle(world, mob, cell, face);
            return true;
        }
    }
    false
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

/// Whether `mob` is a shulker in a shut shell.
pub(crate) fn is_shut(world: &World, mob: Entity) -> bool {
    world.get::<Shell>(mob).is_some_and(|shell| shell.lid == 0)
}

/// The projectile that hits `actor` this tick.
fn struck_by(world: &World, actor: Entity) -> Option<ActorType> {
    let now = world.resource::<TickCounter>().current;
    world
        .get::<StruckBy>(actor)
        .filter(|struck| struck.tick == now)
        .and_then(|struck| struck.actor_type)
}

/// Whether a hit of `cause` bounces off the shut shell of `mob`: an arrow's or a
/// trident's.
pub(crate) fn deflects(world: &World, mob: Entity, cause: ActorDamageCause) -> bool {
    cause == ActorDamageCause::Projectile
        && is_shut(world, mob)
        && matches!(
            struck_by(world, mob),
            Some(ActorType::Arrow | ActorType::ThrownTrident)
        )
}

/// `hit` hurt `mob` and it lives: a shulker may teleport away.
pub(crate) fn after_hurt(world: &mut World, mob: Entity, hit: &Hit) {
    if world.get::<Shell>(mob).is_none() {
        return;
    }
    let weak = world
        .get::<Health>(mob)
        .is_some_and(|health| health.current < health.max * FLEE_HEALTH);
    let flees = weak
        && world
            .resource_mut::<EntityRandom>()
            .0
            .gen_range(0..FLEE_CHANCE)
            == 0;
    if flees {
        teleport(world, mob);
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

/// A bullet hit an open shulker: it teleports, and another may take its place.
fn multiply(world: &mut World, mob: Entity) {
    if is_shut(world, mob) {
        return;
    }
    let (Some(from), Some(identifier)) = (
        world.get::<Position>(mob).map(|position| position.0),
        world
            .get::<MobKind>(mob)
            .map(|kind| kind.0.identifier.clone()),
    ) else {
        return;
    };
    // Its colour is the group it was given last.
    let colour = world.get::<DefinitionState>(mob).and_then(|state| {
        state
            .group_history()
            .filter(|(_, added)| *added)
            .last()
            .map(|(group, _)| group.to_owned())
    });
    if !teleport(world, mob) {
        return;
    }
    let near = world
        .query_filtered::<&Position, (With<Shell>, Without<Dead>)>()
        .iter(world)
        .filter(|position| (position.0 - from).abs().max_element() <= CROWD_RANGE + 1.0)
        .count();
    let roll: f32 = world.resource_mut::<EntityRandom>().0.r#gen();
    if roll < near.saturating_sub(1) as f32 / CROWD {
        return;
    }
    let inherited = Inherited {
        groups: [colour.as_deref(), None, None],
        owner: None,
    };
    if let Err(error) = spawn_offspring(world, &identifier, from, inherited) {
        warn!(%error, "a bullet could not make another shulker");
    }
}

/// The tags of a shulker's record.
pub(crate) fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let shell = world.get::<Shell>(mob)?;
    Some((FACE_TAG, NBTTag::Byte((shell.face as u8).into())))
}

/// Give a restored shulker the side its record names. It comes back shut.
pub(crate) fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let number = match fields.get(FACE_TAG) {
        None => return Ok(()),
        Some(NBTTag::Byte(value)) => value.0,
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: FACE_TAG,
                kind: "a Byte",
            });
        }
    };
    let Some(cell) = world
        .get::<Position>(mob)
        .map(|position| cell_of(position.0))
    else {
        return Ok(());
    };
    // A side that is none, or no longer holds it, is found out at its first tick.
    let Some(face) = FACES.get(usize::from(number)).copied() else {
        return Ok(());
    };
    let shell = world.get_mut::<Shell>(mob).map(|mut shell| {
        shell.face = face;
        *shell
    });
    if let (Some(shell), Some(mut metadata)) = (shell, world.get_mut::<EntityMetadata>(mob)) {
        show(&mut metadata, &shell, cell);
    }
    Ok(())
}
