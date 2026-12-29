//! End gateways: where one leads, and going through.
//!
//! A gateway is a block with an actor that says where it leads (`ExitPortal`),
//! as BDS 1.26.51 saves it. BDS has no mark for an exit that is exact, so none
//! is: who lands somewhere without room comes out on the highest block beside.
//!
//! One without an exit, as the dragon leaves them, gets one when somebody first
//! goes in, one the dragon leaves as soon as it opens ([`opened`], [`Search`]): the
//! edge of the outer islands is looked for 1,024 blocks out, a chunk at a time, and
//! a second gateway is built there that leads back. BDS had both in the world 25
//! seconds after the dragon's death.
//!
//! Nobody is between two places: until the exit is in memory a traveller stands
//! in the gateway, and then one call moves it. What a stop interrupts begins
//! again with the next that goes in, and builds the same.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec2, DVec3, IVec3};
use jolyne::valentine::types::{ActorRuntimeId, PlayerInputTick, Vec3};
use jolyne::valentine::{BlockEventPacket, McpePacket, SetActorMotionPacket};
use zuri_nbt::{NBTTag, tag};

use crate::dimension::Dimension;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    FallDistance, GameMode, Player, Position, RuntimeEntityId, Velocity, input_tick_of,
};
use crate::entity::dragon::fight::raise_gateway;
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::persistence::{self, MobUniqueId};
use crate::entity::riding;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::registry::block::BlockId;
use crate::registry::collision::Aabb;
use crate::server::game::block_actors;
use crate::server::game::blocks::set_block_batched;
use crate::server::game::item_use::{TeleportCause, teleport};
use crate::server::game::placement::placed_boxes;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{
    ChunkData, ChunkManager, ColumnRequest, request_column, world_to_chunk_coords,
    world_to_local_coords,
};
use crate::world::{ChunkPos, WorldBounds};

/// How far out the outer islands are looked for first.
const OUT: f64 = 1024.0;
/// How far one step of the search goes, and how many it takes each way.
const STEP: f64 = 16.0;
const STEPS: i32 = 16;
/// How far around a place the highest block is looked for: when an exit is
/// chosen, and when somebody comes out where there is no room.
const WIDE: i32 = 16;
const NARROW: i32 = 5;
/// The way back stands so far over the highest block.
const GATE_ABOVE: i32 = 10;
/// Without an island, one is made at this height.
const ISLAND_Y: i32 = 75;
/// Ticks a gateway rests after it took somebody (Java Edition's).
const REST: u64 = 40;
/// Ticks until one asks again whose search came to a chunk that cannot be read.
const UNREADABLE_REST: u64 = 400;
/// Ticks a new gateway shows its beam. A client counts them from the actor's `Age`,
/// so that is brought up to date once they are over.
const BEAM: u64 = 200;
/// Exits looked for at once; the others wait.
const SEARCHES: usize = 8;
/// The exits farther out than this are nobody's.
const EDGE: u32 = 29_999_000;
/// `BlockEvent` of a gateway that took somebody.
const TOOK: i32 = 1;

const ID: &str = "EndGateway";
const EXIT: &str = "ExitPortal";

/// The search for the exit of a gateway: back towards the middle while there is
/// land, then outwards until there is some.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
    Back(i32),
    Forward {
        at: i32,
        last: i32,
    },
    /// At this step; the columns around it have to be loaded.
    Chosen(i32),
}

/// The gateways of the End that are at work.
#[derive(Resource, Debug, Default)]
pub struct Gateways {
    searches: HashMap<IVec3, Search>,
    /// Until which tick each rests.
    resting: HashMap<IVec3, u64>,
    /// The new ones, until their beam is over.
    young: HashMap<IVec3, u64>,
}

#[cfg(test)]
impl Gateways {
    pub(crate) fn is_searching(&self, gate: IVec3) -> bool {
        self.searches.contains_key(&gate)
    }
}

/// The exit the actor of the gateway at `gate` names.
fn exit_of(world: &World, gate: IVec3) -> Option<IVec3> {
    let compound = block_actors::read(world, gate)?;
    let Some(NBTTag::List(list)) = compound.0.get(EXIT) else {
        return None;
    };
    let mut place = [0; 3];
    if list.0.len() != place.len() {
        return None;
    }
    for (value, tag) in place.iter_mut().zip(&list.0) {
        let NBTTag::Int(number) = tag else {
            return None;
        };
        *value = number.0;
    }
    let exit = IVec3::from_array(place);
    let level = world.build_range().contains(&exit.y);
    let near = |at: i32| at.unsigned_abs() <= EDGE;
    (level && near(exit.x) && near(exit.z)).then_some(exit)
}

/// The dragon left a gateway at `gate`: its exit is looked for at once.
pub(crate) fn opened(world: &mut World, gate: IVec3) {
    let Some(mut gateways) = world.get_resource_mut::<Gateways>() else {
        return;
    };
    if gateways.searches.len() < SEARCHES {
        gateways.searches.entry(gate).or_insert(Search::Back(0));
    }
}

/// The actor of a gateway that is new.
fn new_actor(gate: IVec3) -> tag::Compound {
    let mut fields = block_actors::header(ID, gate);
    fields.insert("Age".into(), block_actors::int(0));
    fields.insert("BlockEntityVersion".into(), block_actors::int(0));
    fields.insert("EndGatewayBadPosChecked".into(), block_actors::byte(1));
    tag::Compound(fields)
}

/// The ticks the beam of a gateway with this `actor`, or with none yet, still shows; `None`
/// when it is over.
fn beam_left(actor: Option<&tag::Compound>) -> Option<u64> {
    let age = match actor.and_then(|actor| actor.0.get("Age")) {
        Some(NBTTag::Int(age)) => u64::try_from(age.0).unwrap_or(0),
        _ => 0,
    };
    BEAM.checked_sub(age).filter(|left| *left > 0)
}

/// Observer: the gateways of a chunk that loads whose beam was not over when they were
/// saved, or that a server saved which never counted.
pub(crate) fn note_loaded(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    ticks: Option<Res<TickCounter>>,
    gateways: Option<ResMut<Gateways>>,
) {
    let (Ok(chunk), Some(ticks), Some(mut gateways)) = (chunks.get(added.entity), ticks, gateways)
    else {
        return;
    };
    for actor in chunk.inner.block_entities() {
        let named = actor
            .bedrock_bytes()
            .is_some_and(|nbt| nbt.windows(ID.len()).any(|bytes| bytes == ID.as_bytes()));
        if !named {
            continue;
        }
        let Some(Ok(actor_data)) = actor.bedrock_compound() else {
            continue;
        };
        let gate = matches!(actor_data.0.get("id"), Some(NBTTag::String(id)) if id.0 == ID);
        if let Some(left) = beam_left(Some(&actor_data)).filter(|_| gate) {
            let until = ticks.current + left;
            let pos = IVec3::from_array(actor.position());
            gateways.young.entry(pos).or_insert(until);
        }
    }
}

/// The beams that are over: who sees such a gateway for the first time from now on
/// is shown none.
fn grow_up(world: &mut World) {
    let now = world.resource::<TickCounter>().current;
    let young = &world.resource::<Gateways>().young;
    // One whose chunk is away waits for it.
    let grown: Vec<IVec3> = young
        .iter()
        .filter(|(gate, until)| now >= **until && world.block_at(**gate).is_some())
        .map(|(gate, _)| *gate)
        .collect();
    for gate in grown {
        world.resource_mut::<Gateways>().young.remove(&gate);
        if is_gateway(world, gate)
            && let Some(mut actor) = block_actors::read(world, gate)
        {
            actor.0.insert("Age".into(), block_actors::int(BEAM as i32));
            block_actors::write(world, gate, actor);
        }
    }
}

/// Says in the actor of the gateway at `gate` that it leads to `exit`. What else
/// it says stays.
fn lead_to(world: &mut World, gate: IVec3, exit: IVec3) {
    let known = block_actors::read(world, gate);
    if let Some(left) = beam_left(known.as_ref()) {
        let until = world.resource::<TickCounter>().current + left;
        let mut gateways = world.resource_mut::<Gateways>();
        gateways.young.entry(gate).or_insert(until);
    }
    let mut compound = known.unwrap_or_else(|| new_actor(gate));
    let place = exit.to_array().map(block_actors::int);
    compound
        .0
        .insert(EXIT.into(), NBTTag::List(tag::List(place.into())));
    if let Some(actor) = block_actors::write(world, gate, compound) {
        let packet = block_actors::data_packet(gate, &actor);
        block_actors::broadcast(world, gate, &packet, None);
    }
}

/// `actor` reaches into the gateway at `gate` of the End.
pub(crate) fn touched(world: &mut World, actor: Entity, gate: IVec3) {
    if Dimension::of(world) != Dimension::TheEnd {
        return;
    }
    let player = world.get::<Player>(actor).is_some();
    if player
        && (world.get::<GameMode>(actor) == Some(&GameMode::Spectator)
            || riding::mount_of(world, actor).is_some())
    {
        return;
    }
    let now = world.resource::<TickCounter>().current;
    let resting = &world.resource::<Gateways>().resting;
    if resting.get(&gate).is_some_and(|&until| now < until) {
        return;
    }
    let Some(exit) = exit_of(world, gate) else {
        let mut gateways = world.resource_mut::<Gateways>();
        if gateways.searches.len() < SEARCHES {
            gateways.searches.entry(gate).or_insert(Search::Back(0));
        }
        return;
    };
    if around(world, exit, NARROW) != ColumnRequest::Loaded {
        return;
    }
    let (exit, feet) = landing(world, exit);
    let mut gateways = world.resource_mut::<Gateways>();
    gateways.resting.retain(|_, until| *until > now);
    gateways.resting.insert(gate, now + REST);
    if player {
        stop(world, actor);
        teleport(world, actor, feet, TeleportCause::Gateway);
    } else {
        put(world, actor, feet);
    }
    let took = McpePacket::from(BlockEventPacket {
        block_position: block_actors::block_pos(gate),
        event_type: TOOK,
        event_value: 0,
    });
    block_actors::broadcast(world, gate, &took, None);
    lead_to(world, gate, exit);
}

/// Tells the client of `player` that it stands still, as BDS does first.
fn stop(world: &World, player: Entity) {
    let Some(id) = world.get::<RuntimeEntityId>(player) else {
        return;
    };
    let zero = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let tick: PlayerInputTick = input_tick_of(world, player);
    let packet = SetActorMotionPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: id.0 as u64,
        },
        motion: zero,
        tick,
    };
    block_actors::send(world, player, packet);
}

/// Puts an actor that is no player at `feet`, at rest. Its old chunk and its new
/// one are saved in one pass, so that a crash finds it in one of them.
fn put(world: &mut World, actor: Entity, feet: DVec3) {
    if let Some(id) = world.get::<MobUniqueId>(actor).map(|id| id.0) {
        persistence::left_dimension(world, actor, id);
        persistence::mark_exchanged(world, actor);
    }
    let mut actor = world.entity_mut(actor);
    actor.insert(Position(feet));
    if let Some(mut velocity) = actor.get_mut::<Velocity>() {
        velocity.0 = DVec3::ZERO;
    }
    if let Some(mut fall) = actor.get_mut::<FallDistance>() {
        *fall = FallDistance::default();
    }
    if let Some(mut net) = actor.get_mut::<MobNetState>() {
        net.teleported();
    }
}

/// Where the columns up to `reach` blocks from `at` are, the worst of them. Asks
/// for those that are not in memory.
fn around(world: &mut World, at: IVec3, reach: i32) -> ColumnRequest {
    let (west, north) = world_to_chunk_coords(at.x - reach, at.z - reach);
    let (east, south) = world_to_chunk_coords(at.x + reach, at.z + reach);
    let mut worst = ColumnRequest::Loaded;
    for x in west..=east {
        for z in north..=south {
            worst = worst.max(request_column(world, (x, z)));
        }
    }
    worst
}

/// Where who goes to `exit` comes out: in the middle of its block when there is
/// room for a player, else on the highest block beside it, which is the exit
/// from then on.
fn landing(world: &World, exit: IVec3) -> (IVec3, DVec3) {
    let feet = |cell: IVec3| cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let room = |cell: IVec3| {
        let body = Aabb::from_feet(feet(cell), PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT)
            .inflate(DVec3::splat(-1.0e-6));
        !collides_with_blocks(world, body)
    };
    let stands = |cell: IVec3| room(cell) && !room(cell - IVec3::Y);
    // BDS names the block to stand on once a gateway was used, and the cell over
    // it before.
    let named = [exit, exit + IVec3::Y].into_iter().find(|&at| stands(at));
    let beside = || highest(world, exit, NARROW).map(|block| block + IVec3::Y);
    match named.or_else(beside) {
        Some(cell) if named == Some(cell) => (exit, feet(cell)),
        Some(cell) => (cell, feet(cell)),
        // Over nothing at all: the exit itself, as it is.
        None => (exit, feet(exit)),
    }
}

/// The highest full block, bedrock aside, up to `reach` from `around`: the first
/// of them from the west and then from the north, as on BDS.
fn highest(world: &World, around: IVec3, reach: i32) -> Option<IVec3> {
    let build = world.build_range();
    let mut best: Option<IVec3> = None;
    for x in around.x - reach..=around.x + reach {
        for z in around.z - reach..=around.z + reach {
            let floor = best.map_or(build.start, |best| best.y + 1);
            let found = (floor..top_of(world, x, z).min(build.end - 2))
                .rev()
                .map(|y| IVec3::new(x, y, z))
                .find(|&cell| ground(world, cell));
            best = found.or(best);
        }
    }
    best
}

/// Whether somebody can stand on the block at `cell` that is no part of a
/// gateway.
fn ground(world: &World, cell: IVec3) -> bool {
    let Some(state) = world.block_at(cell).filter(|state| *state != *AIR) else {
        return false;
    };
    let registry = world.registry();
    !registry.is(state, BlockId::BEDROCK)
        && !registry.is(state, BlockId::END_GATEWAY)
        && matches!(placed_boxes(registry, cell, state)[..], [ref whole]
            if (whole.max - whole.min).abs_diff_eq(DVec3::ONE, 1.0e-6))
}

/// The place `step` steps beyond [`OUT`] in the direction of `gate`, inside of
/// the world.
fn place(world: &World, gate: IVec3, step: i32) -> IVec3 {
    let way = DVec2::new(f64::from(gate.x), f64::from(gate.z));
    let way = way.try_normalize().unwrap_or(DVec2::X);
    let at = way * (OUT + STEP * f64::from(step));
    let block = IVec3::new(at.x.floor() as i32, ISLAND_Y, at.y.floor() as i32);
    let bounds = world
        .get_resource::<ChunkManager>()
        .map_or(WorldBounds::Infinite, |manager| {
            manager.world_config().bounds
        });
    let (x, z) = world_to_chunk_coords(block.x, block.z);
    let nearest = bounds.clamp(ChunkPos::new(x, z));
    if (nearest.x, nearest.z) == (x, z) {
        block
    } else {
        IVec3::new(nearest.x * 16 + 8, ISLAND_Y, nearest.z * 16 + 8)
    }
}

/// Whether there is any block to stand on in the chunk of `at`.
fn land(world: &World, at: IVec3) -> bool {
    let (west, north) = (at.x & !15, at.z & !15);
    (west..west + 16).any(|x| {
        (north..north + 16).any(|z| {
            let highest = IVec3::new(x, top_of(world, x, z) - 1, z);
            world.block_at(highest).is_some_and(|state| state != *AIR)
        })
    })
}

/// The height over the highest block of a column; the bottom of the world where
/// there is none or no chunk.
fn top_of(world: &World, x: i32, z: i32) -> i32 {
    let column = IVec3::new(x, 0, z);
    let (x, _, z) = world_to_local_coords(x, 0, z);
    block_actors::chunk_entity(world, column)
        .and_then(|chunk| world.get::<ChunkData>(chunk))
        .map_or(world.build_range().start, |chunk| {
            i32::from(chunk.inner.height_map().at(x, z))
        })
}

/// System (exclusive, after [`super::end::tick`]): goes on with the exits that
/// are looked for, a chunk each, and builds one at most.
pub fn search(world: &mut World) {
    if !world.resource::<Gateways>().young.is_empty() {
        grow_up(world);
    }
    let mut searches: Vec<(IVec3, Search)> = {
        let gateways = world.resource::<Gateways>();
        let searches = gateways.searches.iter();
        searches.map(|(gate, search)| (*gate, *search)).collect()
    };
    // Only one is built: the same one in every run of a seed.
    searches.sort_unstable_by_key(|(gate, _)| gate.to_array());
    let mut built = false;
    for (gate, search) in searches {
        let next = match search {
            // Gone meanwhile, or out of memory: who comes next asks again.
            _ if !is_gateway(world, gate) => None,
            Search::Chosen(step) => {
                let at = place(world, gate, step);
                match around(world, at, WIDE).max(around(world, gate, NARROW)) {
                    ColumnRequest::Loading => continue,
                    ColumnRequest::Failed => give_up(world, gate),
                    ColumnRequest::Loaded if built => continue,
                    ColumnRequest::Loaded => {
                        built = true;
                        open(world, gate, at);
                    }
                }
                None
            }
            Search::Back(step) | Search::Forward { at: step, .. } => {
                let at = place(world, gate, step);
                match request_column(world, world_to_chunk_coords(at.x, at.z)) {
                    ColumnRequest::Loading => continue,
                    ColumnRequest::Failed => {
                        give_up(world, gate);
                        None
                    }
                    ColumnRequest::Loaded => Some(after(search, land(world, at))),
                }
            }
        };
        let mut gateways = world.resource_mut::<Gateways>();
        match next {
            Some(next) => gateways.searches.insert(gate, next),
            None => gateways.searches.remove(&gate),
        };
    }
}

/// The search for the exit of `gate` came to a chunk that cannot be read. The
/// gateway rests, so that it does not hold the place of others.
fn give_up(world: &mut World, gate: IVec3) {
    tracing::warn!(%gate, "An End gateway finds no exit: the terrain there cannot be read");
    let until = world.resource::<TickCounter>().current + UNREADABLE_REST;
    world.resource_mut::<Gateways>().resting.insert(gate, until);
}

/// Where a search goes on that found `land` or none.
fn after(search: Search, land: bool) -> Search {
    match search {
        Search::Back(step) if land && step > -STEPS => Search::Back(step - 1),
        Search::Back(step) => Search::Forward {
            at: step,
            last: step + STEPS,
        },
        Search::Forward { at, last } if !land && at < last => Search::Forward { at: at + 1, last },
        Search::Forward { at, .. } | Search::Chosen(at) => Search::Chosen(at),
    }
}

fn is_gateway(world: &World, gate: IVec3) -> bool {
    world
        .block_at(gate)
        .is_some_and(|state| world.registry().is(state, BlockId::END_GATEWAY))
}

/// Gives the gateway at `gate` its exit near `at`, and the way back. Both are
/// written in one tick; done again, it builds the same at the same place.
fn open(world: &mut World, gate: IVec3, at: IVec3) {
    let block = highest(world, at, WIDE).unwrap_or_else(|| {
        island(world, at);
        at
    });
    let top = world.build_range().end - 3;
    let back = block.with_y((block.y + GATE_ABOVE).min(top));
    raise_gateway(world, back);
    let home = highest(world, gate, NARROW).unwrap_or(gate);
    lead_to(world, back, home + IVec3::Y);
    lead_to(world, gate, block + IVec3::Y);
}

/// A small island of end stone whose top is at `top`, where nothing is.
fn island(world: &mut World, top: IVec3) {
    let Some(stone) = world
        .registry()
        .get(BlockId::END_STONE.0)
        .map(|entry| entry.default_state_id)
    else {
        return;
    };
    for (down, reach) in [4, 3, 2, 1].into_iter().enumerate() {
        for x in -reach..=reach {
            for z in -reach..=reach {
                let cell = top + IVec3::new(x, -(down as i32), z);
                if x * x + z * z <= reach * reach && world.block_at(cell) == Some(*AIR) {
                    set_block_batched(world, cell, stone);
                }
            }
        }
    }
}

/// Adds the gateways in `swept` to the `boxes` a pearl hits: bodies pass one, but
/// a pearl stops at its side (BDS 1.26.51, 3 of 3).
pub(crate) fn stop_pearl(world: &World, swept: &Aabb, boxes: &mut Vec<Aabb>) {
    if Dimension::of(world) != Dimension::TheEnd {
        return;
    }
    let min = swept.min.floor().as_ivec3();
    let max = swept.max.floor().as_ivec3();
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let cell = IVec3::new(x, y, z);
                if is_gateway(world, cell) {
                    let corner = cell.as_dvec3();
                    boxes.push(Aabb::new(corner, corner + DVec3::ONE));
                }
            }
        }
    }
}

/// Whether what stopped at `at` hit the side of a gateway.
pub(crate) fn beside(world: &World, at: DVec3) -> bool {
    const NEAR: f64 = 1.0e-3;
    [DVec3::X, DVec3::Y, DVec3::Z].into_iter().any(|axis| {
        [NEAR, -NEAR]
            .into_iter()
            .any(|far| is_gateway(world, (at + axis * far).floor().as_ivec3()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dimension::tests::{join, server};
    use crate::dimension::within;
    use crate::server::game::blocks::set_block;

    /// The edge of the island BDS 1.26.51 found from the first gateway of seed
    /// 12345, five blocks around where it put the exit: the row at each z starts so
    /// far east, all equally high. The first column from the west, and there from
    /// the north, is the one it took.
    #[test]
    fn the_exit_is_on_the_block_bds_took() {
        const ROWS: [(i32, i32); 9] = [
            (-3, 3),
            (-2, 2),
            (-1, 1),
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (4, 0),
            (5, 0),
        ];
        let mut server = server();
        join(&mut server, 1, Dimension::TheEnd);
        let taken = IVec3::new(4, 40, 4);
        let found = within(server.ecs.world_mut(), Dimension::TheEnd, |world| {
            let id = |block: BlockId| world.registry().get(block.0).unwrap().default_state_id;
            let (stone, bedrock) = (id(BlockId::END_STONE), id(BlockId::BEDROCK));
            for (z, east) in ROWS {
                for x in east..=5 {
                    set_block(world, taken + IVec3::new(x, 0, z), stone, false);
                }
            }
            // Bedrock is no place to stand, however high.
            set_block(world, taken + IVec3::new(2, 9, 2), bedrock, false);
            highest(world, taken, NARROW)
        });
        assert_eq!(found, Some(Some(taken)));
    }

    /// Whatever land there is, a search looks at no more than 32 chunks.
    #[test]
    fn a_search_ends() {
        for pattern in 0..4u32 {
            let mut search = Search::Back(0);
            let mut looks = 0;
            while !matches!(search, Search::Chosen(_)) {
                looks += 1;
                assert!(looks <= 2 * STEPS + 1, "{pattern}");
                let land = match pattern {
                    0 => false,
                    1 => true,
                    2 => looks % 2 == 0,
                    _ => looks < 9,
                };
                search = after(search, land);
            }
        }
    }
}
