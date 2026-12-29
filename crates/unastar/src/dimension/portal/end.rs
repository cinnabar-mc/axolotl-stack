//! End portals: the ring of twelve frames, going through, the platform a
//! traveller arrives on and the way home.
//!
//! As BDS 1.26.51 does it (`docs/research/dimensions-bds-1.26.51.md`, Q20):
//!
//! - The eye that completes a ring of frames, each facing its middle, opens the
//!   portal in the same tick. A ring that faces outwards stays shut.
//! - Whoever reaches into a portal block goes without a wait: from the End to
//!   where it respawns, from anywhere else to [`PLACE`] in the End.
//! - Every arrival makes the platform there new.
//! - The first time a player leaves the End it is shown the credits, and stays
//!   until its client says that they are over ([`credits_over`]).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::ActorRuntimeId;
use jolyne::valentine::{McpePacket, ShowCreditsPacket};

use super::gateway;
use super::passers::CameThrough;
use crate::dimension::travel::{self, Arrival, Departing};
use crate::dimension::{Dimension, home, runs};
use crate::ecs::resources::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    DroppedItem, GameMode, Player, PlayerSession, Position, Projectile, RuntimeEntityId,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::player_life::anchor_spawn::AnchorSpawn;
use crate::entity::player_life::respawn::{PlayerSpawnPoint, WorldSpawn, feet_block, point_blocks};
use crate::entity::player_life::{respawn, sleep};
use crate::entity::riding;
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::XpOrb;
use crate::registry::block::{BlockId, StateValue};
use crate::server::game::blocks::together::together;
use crate::server::game::blocks::{replace_block, set_block};
use crate::server::game::item_use::{held, set_slot};
use crate::server::game::placement::Horizontal;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::BlockChanged;

/// Where everybody arrives in the End: at this block's corner, not its middle.
const PLACE: IVec3 = IVec3::new(100, 50, 0);
/// The platform reaches this far around [`PLACE`], under it.
const PLATFORM: i32 = 2;
/// The layers over the platform that are cleared: a stone 2 and one 3 blocks
/// over it were gone.
const CLEARED: i32 = 3;
const EYE: &str = "end_portal_eye_bit";
const FACING: &str = "minecraft:cardinal_direction";
/// `ShowCredits`: the server has them shown, and the client is done with them.
const CREDITS_START: i32 = 0;
const CREDITS_OVER: i32 = 1;
/// Ticks after which a player that left the exit portal is not taken home by the
/// end of its credits any more.
const CREDITS_REACH: u64 = 100;

const SIDES: [Horizontal; 4] = [
    Horizontal::South,
    Horizontal::West,
    Horizontal::North,
    Horizontal::East,
];

/// The step from the middle of a ring towards a side of it.
fn step(side: Horizontal) -> IVec3 {
    match side {
        Horizontal::South => IVec3::Z,
        Horizontal::West => IVec3::NEG_X,
        Horizontal::North => IVec3::NEG_Z,
        Horizontal::East => IVec3::X,
    }
}

/// The twelve places around `middle` and the way a frame there has to face.
fn ring(middle: IVec3) -> impl Iterator<Item = (IVec3, Horizontal)> {
    SIDES.into_iter().flat_map(move |side| {
        (-1..=1).map(move |along| {
            let cell = middle + step(side) * 2 + step(side.clockwise()) * along;
            (cell, side.opposite())
        })
    })
}

fn inside(middle: IVec3) -> impl Iterator<Item = IVec3> {
    (-1..=1).flat_map(move |x| (-1..=1).map(move |z| middle + IVec3::new(x, 0, z)))
}

/// The way a frame of this state faces and whether it has its eye; `None` for
/// any other block.
fn frame(blocks: &impl BlockSource, state: u32) -> Option<(Horizontal, bool)> {
    let registry = blocks.registry();
    if !registry.is(state, BlockId::END_PORTAL_FRAME) {
        return None;
    }
    let entry = registry.get_by_runtime_id(state)?;
    let Some(StateValue::Str(name)) = entry.state_value(state, FACING) else {
        return None;
    };
    let facing = SIDES.into_iter().find(|side| side.cardinal() == name)?;
    let filled = entry.state_value(state, EYE) == Some(StateValue::Byte(1));
    Some((facing, filled))
}

/// The middle of the full ring that has a frame facing `facing` at `pos`. The
/// frames in `lost` count as if they still stood.
fn ring_around(
    blocks: &impl BlockSource,
    pos: IVec3,
    facing: Horizontal,
    lost: &HashMap<IVec3, Horizontal>,
) -> Option<IVec3> {
    (-1..=1)
        .map(|along| pos + step(facing) * 2 + step(facing.clockwise()) * along)
        .find(|&middle| {
            ring(middle).all(|(cell, wanted)| {
                lost.get(&cell) == Some(&wanted)
                    || blocks
                        .block_at(cell)
                        .and_then(|state| frame(blocks, state))
                        .is_some_and(|found| found == (wanted, true))
            })
        })
}

/// `player` used the block at `pos`: an eye of ender goes into a frame without
/// one. `None` when the click is none of a frame's business.
pub(crate) fn used(world: &mut World, player: Entity, pos: IVec3) -> Option<bool> {
    let state = world.block_at(pos)?;
    let (facing, filled) = frame(&*world, state)?;
    let (slot, stack) = held(world, player)?;
    if filled || stack.item_id() != "minecraft:ender_eye" {
        return None;
    }
    let full = world
        .registry()
        .get_by_runtime_id(state)?
        .with_state_value(state, EYE, StateValue::Byte(1))?;
    set_block(world, pos, full, false);
    let over = |cell: IVec3| cell.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
    if let Some(middle) = ring_around(&*world, pos, facing, &HashMap::new()) {
        let portal = world
            .registry()
            .get(BlockId::END_PORTAL.0)?
            .default_state_id;
        together(world, |world| {
            for cell in inside(middle) {
                // What stood in the ring gives back what it held.
                replace_block(world, cell, portal);
            }
        });
        play_level_sound(world, None, over(middle), "block.end_portal.spawn", -1);
    }
    play_level_sound(world, None, over(pos), "block.end_portal_frame.fill", -1);
    if world.get::<GameMode>(player) != Some(&GameMode::Creative) {
        set_slot(world, player, slot, stack.grow(-1));
    }
    Some(false)
}

/// The frames that went or lost their eye in this tick, with the way they faced
/// when it began.
#[derive(Resource, Debug, Default)]
pub struct LostFrames(HashMap<IVec3, Horizontal>);

/// Observer: a frame with an eye in it is another block now.
pub(crate) fn note_frame(changed: On<BlockChanged>, mut lost: ResMut<LostFrames>) {
    let vanilla = Vanilla;
    let Some((facing, true)) = frame(&vanilla, changed.old_block) else {
        return;
    };
    if frame(&vanilla, changed.new_block) != Some((facing, true)) {
        lost.0.entry(changed.block_pos).or_insert(facing);
    }
}

/// The vanilla block registry, for reading a state without a world.
struct Vanilla;

impl BlockSource for Vanilla {
    fn block_at(&self, _: IVec3) -> Option<u32> {
        None
    }

    fn registry(&self) -> &crate::registry::BlockRegistry {
        crate::registry::BlockRegistry::vanilla()
    }
}

/// System (exclusive): the portal of a ring that lost a frame goes out, however
/// many it lost at once. One that is whole again stays.
pub fn close(world: &mut World) {
    let lost = std::mem::take(&mut world.resource_mut::<LostFrames>().0);
    // In the same order in every run of a seed.
    let mut frames: Vec<(IVec3, Horizontal)> = lost.iter().map(|(at, to)| (*at, *to)).collect();
    frames.sort_unstable_by_key(|(at, _)| at.to_array());
    for (pos, facing) in frames {
        let Some(middle) = ring_around(&*world, pos, facing, &lost) else {
            continue;
        };
        if ring_around(&*world, pos, facing, &HashMap::new()) == Some(middle) {
            continue;
        }
        together(world, |world| {
            for cell in inside(middle) {
                if is_portal(world, cell) {
                    set_block(world, cell, *AIR, false);
                }
            }
        });
    }
}

fn is_portal(world: &World, cell: IVec3) -> bool {
    world
        .block_at(cell)
        .is_some_and(|state| world.registry().is(state, BlockId::END_PORTAL))
}

/// Where an End portal of the current dimension leads; `None` when the server
/// does not run it.
fn leads_to(world: &World) -> Option<(Dimension, Arrival)> {
    let (to, arrival) = match Dimension::of(world) {
        Dimension::TheEnd => (home(world), Arrival::EndExit),
        Dimension::Overworld | Dimension::Nether => (Dimension::TheEnd, Arrival::EndPlatform),
    };
    (to != Dimension::of(world) && runs(world, to)).then_some((to, arrival))
}

/// The player has been shown the credits and its client is not done with them.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct WatchingCredits {
    /// The last tick it reached into the exit portal.
    touched: u64,
}

/// The player has seen the credits: it is never shown them again.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeenCredits;

/// A living `player` reaches into an End portal block. One that rides goes
/// nowhere, as with a nether portal.
pub(crate) fn touched(world: &mut World, player: Entity) {
    if world.get::<Departing>(player).is_some()
        || world.get::<GameMode>(player) == Some(&GameMode::Spectator)
        || riding::mount_of(world, player).is_some()
    {
        return;
    }
    let Some((to, arrival)) = leads_to(world) else {
        return;
    };
    if arrival == Arrival::EndExit && world.get::<SeenCredits>(player).is_none() {
        let now = world.resource::<TickCounter>().current;
        let watching = WatchingCredits { touched: now };
        if let Some(mut before) = world.get_mut::<WatchingCredits>(player) {
            *before = watching;
        } else {
            world.entity_mut(player).insert(watching);
            show_credits(world, player);
        }
        return;
    }
    let _ = travel::begin(world, player, to, arrival);
}

fn show_credits(world: &World, player: Entity) {
    let (Some(session), Some(id)) = (
        world.get::<PlayerSession>(player),
        world.get::<RuntimeEntityId>(player),
    ) else {
        return;
    };
    let _ = session.send(McpePacket::from(ShowCreditsPacket {
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: id.0 as u64,
        },
        credits_state: CREDITS_START,
    }));
}

/// `player`'s client says something about the credits. It counts only from one
/// that was shown them and stands in the exit portal, or did until just now, and
/// once: they are no way out of a fight. Who answers later is shown them again.
pub(crate) fn credits_over(world: &mut World, player: Entity, packet: &ShowCreditsPacket) {
    if packet.credits_state != CREDITS_OVER {
        return;
    }
    let Some(watched) = world.entity_mut(player).take::<WatchingCredits>() else {
        return;
    };
    let now = world.resource::<TickCounter>().current;
    if now.saturating_sub(watched.touched) > CREDITS_REACH {
        return;
    }
    let Some((to, arrival)) = leads_to(world) else {
        return;
    };
    // One that died meanwhile respawns instead, and is shown them another time.
    if travel::begin(world, player, to, arrival).is_ok() {
        world.entity_mut(player).insert(SeenCredits);
    }
}

/// The blocks whose columns the platform is in.
pub(in crate::dimension) fn platform_blocks() -> Vec<IVec3> {
    let corners = [(-1, -1), (-1, 1), (1, -1), (1, 1)];
    corners
        .into_iter()
        .map(|(x, z)| PLACE + IVec3::new(x, 0, z) * PLATFORM)
        .collect()
}

/// Makes the platform new and says where the feet of who arrives go. What a
/// block in its way held falls there as items.
pub(in crate::dimension) fn platform(world: &mut World) -> DVec3 {
    let obsidian = super::BLOCKS.obsidian;
    for y in -1..CLEARED {
        for x in -PLATFORM..=PLATFORM {
            for z in -PLATFORM..=PLATFORM {
                let cell = PLACE + IVec3::new(x, y, z);
                let wanted = if y < 0 { obsidian } else { *AIR };
                if world.block_at(cell).is_some_and(|state| state != wanted) {
                    replace_block(world, cell, wanted);
                }
            }
        }
    }
    PLACE.as_dvec3()
}

/// The respawn point `player` leaves the End for. One that a respawn anchor set
/// is not: it is in another dimension and costs a charge. Such a player comes
/// out at the world spawn and keeps its point (ours, not measured).
pub(in crate::dimension) fn home_point(
    point: Option<PlayerSpawnPoint>,
    anchor: Option<AnchorSpawn>,
) -> Option<PlayerSpawnPoint> {
    point.filter(|point| anchor.is_none_or(|spawn| point.bed != Some(spawn.anchor)))
}

/// The blocks in the home dimension that the way home depends on.
pub(in crate::dimension) fn home_blocks(
    world: &World,
    point: Option<&PlayerSpawnPoint>,
) -> Vec<IVec3> {
    match point {
        Some(point) => point_blocks(point),
        None => vec![feet_block(world.resource::<WorldSpawn>().0)],
    }
}

/// Where the feet of an actor that is no player come out of the exit portal.
pub(in crate::dimension) fn way_out(world: &World) -> DVec3 {
    world.resource::<WorldSpawn>().0 - DVec3::Y * PLAYER_EYE_HEIGHT
}

/// Where the eyes of `player`, in the home dimension, go when it came home from
/// the End ([`home_point`]): a point of `/spawnpoint` is its block's corner, which a
/// death makes the middle.
pub(in crate::dimension) fn home_place(world: &mut World, player: Entity) -> DVec3 {
    if AnchorSpawn::of(world, player).is_some() {
        return world.resource::<WorldSpawn>().0;
    }
    sleep::check_spawn_bed(world, player);
    let place = respawn::respawn_position(world, player);
    match world.get::<PlayerSpawnPoint>(player) {
        Some(point) if point.bed.is_none() => DVec3::new(place.x.floor(), place.y, place.z.floor()),
        _ => place,
    }
}

/// What End portals and gateways look at besides players. A projectile hits a
/// gateway like any block, and an End portal takes one with the mobs.
type Passer = (
    Or<(With<MobKind>, With<DroppedItem>, With<XpOrb>)>,
    Without<Player>,
    Without<Departing>,
    Without<CameThrough>,
);

/// System (exclusive, after [`super::passers::tick`]): sends on what is no
/// player and has its feet in an End portal or a gateway. That is one block to
/// read for each actor.
pub fn tick(
    world: &mut World,
    passers: &mut QueryState<(Entity, &Position, Has<Projectile>), Passer>,
    mut found: Local<Vec<(Entity, IVec3, bool)>>,
) {
    let in_the_end = Dimension::of(world) == Dimension::TheEnd;
    let way = leads_to(world);
    if way.is_none() && !in_the_end {
        return;
    }
    found.extend(passers.iter(world).filter_map(|(actor, at, projectile)| {
        let cell = at.0.floor().as_ivec3();
        let state = world.block_at(cell)?;
        let registry = world.registry();
        let gate = registry.is(state, BlockId::END_GATEWAY);
        let door = gate && in_the_end && !projectile
            || registry.is(state, BlockId::END_PORTAL) && way.is_some();
        door.then_some((actor, cell, gate))
    }));
    for (actor, cell, gate) in found.drain(..) {
        if !travel::may_go(world, actor) {
            continue;
        }
        if gate {
            gateway::touched(world, actor, cell);
        } else if let Some((to, arrival)) = way {
            travel::send_through(world, actor, to, arrival);
        }
    }
}

#[cfg(test)]
mod tests;
