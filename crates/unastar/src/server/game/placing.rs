//! `/place` with the features, feature rules and jigsaw structures of the game's packs:
//! the Bedrock-style generator's, run on the live world. Only builds with
//! `bedrock-worldgen` have them.
//!
//! The generator works on an [`Overlay`]: it reads the loaded blocks and keeps what it
//! writes, which then goes into the world in one go. Measured on BDS 1.26.51
//! (`command/exec/testdata/bds-place.json`, `tools/bds-sweep/place.py`):
//!
//! - a rule runs in every biome and at any height, for the chunk of the place, and does the
//!   same in every chunk until the server stops;
//! - features go round chests, structures replace them;
//! - a structure is placed also where nothing is loaded. Here its chunks are loaded first
//!   and it follows when they are there ([`tick`]); those that wait end with the server.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use bevy_ecs::prelude::*;
use glam::IVec3;
use rand::RngCore;
use unastar_noise::features::random::LegacyRandom;
use zuri_nbt::tag;

use super::block_actors;
use super::block_update::world_changed;
use super::blocks::{block_at, layer_at, queue_update, store_layer};
use super::liquids::holds_water;
use crate::entity::EntityRandom;
use crate::registry::BlockRegistry;
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::blocks::{AIR, FLOWING_WATER, WATER};
use crate::world::ecs::{
    BlockBroadcastEvent, ChunkData, ChunkLoadConfig, ChunkManager, ChunkPendingUnload, ColumnLoads,
    ColumnRequest, request_column,
};
use crate::world::generator::bedrock::generated;
use crate::world::generator::bedrock::molang_noise::MolangNoise;
use crate::world::generator::bedrock::rng::BedrockRandom;
use crate::world::generator::bedrock::structures::{
    Adaptation, Anchor, NONE, NotStarted, Piece, Structure, Tables, place_pieces, start_at,
    top_for_commands,
};
use crate::world::generator::bedrock::world::{BlockPos, BlockWorld, Ctx, OUT_OF_BOUNDS};

/// Structures of one dimension that may wait for their chunks. Ours: a command block can
/// ask in every tick.
const MOST: usize = 16;
/// Ticks one waits for its chunks (5 minutes); then it goes where they are.
const LONGEST_WAIT: u32 = 6000;
/// No chunk is farther out (as for `/structure load`), and no piece near it may reach the
/// end of the numbers.
const FARTHEST: i32 = 30_000_000;
/// A structure started farther than this above or below the world lies outside of it, as
/// high as it may be: its height is taken for this one.
const FAR_OUTSIDE: i32 = 1024;
/// How far a feature that is a piece of a structure may reach.
const FEATURE_REACH: i32 = 8;
/// How far the pieces of `/place jigsaw` go from the first (Java Edition's; not measured).
const JIGSAW_REACH: i32 = 128;

/// Why nothing was placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotPlaced {
    /// This build has nothing of that name.
    Unknown,
    /// It does not fit there.
    NoRoom,
    /// A structure that cannot start there.
    NotStarted,
    /// All of a structure would lie outside the world.
    OutOfBounds,
    /// Its place is not loaded, and it cannot wait for it.
    NotLoaded,
}

fn position(pos: BlockPos) -> IVec3 {
    IVec3::new(pos.x, pos.y, pos.z)
}

/// The live blocks under what a feature wrote.
struct Overlay<'w> {
    world: &'w World,
    heights: Range<i32>,
    cells: HashMap<IVec3, [u32; 2]>,
    /// The cells written, each once, in order.
    written: Vec<IVec3>,
    actors: HashMap<IVec3, tag::Compound>,
    /// A rule's own biomes: outside of them it finds itself in the first.
    biomes: Option<[u64; 4]>,
    /// Blocks that hold something stay.
    goes_round: bool,
    /// It looked at a place that is not loaded: BDS builds no feature there.
    unloaded: Cell<bool>,
}

/// What an [`Overlay`] has to write.
struct Changes {
    blocks: Vec<(IVec3, [u32; 2])>,
    actors: Vec<(IVec3, tag::Compound)>,
}

impl<'w> Overlay<'w> {
    fn new(world: &'w World) -> Self {
        let chunks = world.get_resource::<ChunkManager>();
        Self {
            world,
            heights: chunks.map_or(0..0, ChunkManager::build_range),
            cells: HashMap::new(),
            written: Vec::new(),
            actors: HashMap::new(),
            biomes: None,
            goes_round: false,
            unloaded: Cell::new(false),
        }
    }

    fn finish(mut self) -> Changes {
        let cells = &self.cells;
        let blocks = self.written.iter().map(|pos| (*pos, cells[pos]));
        let blocks: Vec<_> = blocks.collect();
        // In the order of the blocks, so that the same comes out each time.
        let actors = self.written.iter();
        let actors = actors.filter_map(|pos| Some((*pos, self.actors.remove(pos)?)));
        Changes {
            actors: actors.collect(),
            blocks,
        }
    }

    fn top(&self, x: i32, z: i32, counts: impl Fn([u32; 2]) -> bool) -> i32 {
        let mut ys = self.heights.clone().rev();
        let top = ys.find(|&y| {
            let pos = BlockPos::new(x, y, z);
            let layers = [self.get(pos), self.get_layer(pos, 1)];
            layers[0] != OUT_OF_BOUNDS && counts(layers)
        });
        top.map_or(self.heights.start, |y| y + 1)
    }
}

impl BlockWorld for Overlay<'_> {
    fn min_y(&self) -> i32 {
        self.heights.start
    }

    fn max_y(&self) -> i32 {
        self.heights.end
    }

    fn get(&self, pos: BlockPos) -> u32 {
        self.get_layer(pos, 0)
    }

    fn get_layer(&self, pos: BlockPos, layer: u8) -> u32 {
        if layer > 1 || !self.heights.contains(&pos.y) {
            return OUT_OF_BOUNDS;
        }
        let at = position(pos);
        if let Some(cell) = self.cells.get(&at) {
            return cell[usize::from(layer)];
        }
        let state = match layer {
            0 => block_at(self.world, (at.x, at.y, at.z)),
            _ => layer_at(self.world, at),
        };
        self.unloaded.set(self.unloaded.get() || state.is_none());
        state.unwrap_or(OUT_OF_BOUNDS)
    }

    fn set(&mut self, pos: BlockPos, id: u32) -> bool {
        self.set_layers(pos, id, None)
    }

    fn set_layers(&mut self, pos: BlockPos, primary: u32, secondary: Option<u32>) -> bool {
        if self.get(pos) == OUT_OF_BOUNDS {
            return false;
        }
        let at = position(pos);
        if self.goes_round
            && !self.cells.contains_key(&at)
            && block_actors::read(self.world, at).is_some()
        {
            return false;
        }
        let cell = [primary, secondary.unwrap_or(*AIR)];
        if self.cells.insert(at, cell).is_none() {
            self.written.push(at);
        }
        // Its actor comes after the block.
        self.actors.remove(&at);
        true
    }

    fn set_block_entity(&mut self, entity: BlockEntity) -> bool {
        let at = IVec3::from_array(entity.position());
        let Some(Ok(actor)) = entity.bedrock_compound() else {
            return false;
        };
        let is_written = self.cells.contains_key(&at);
        if is_written {
            self.actors.insert(at, actor);
        }
        is_written
    }

    fn biome(&self, pos: BlockPos) -> u16 {
        let chunks = self.world.get_resource::<ChunkManager>();
        let y = pos.y.clamp(
            self.heights.start,
            self.heights.end.saturating_sub(1).max(self.heights.start),
        );
        let here = chunks
            .and_then(|chunks| chunks.get_by_coords(pos.x >> 4, pos.z >> 4))
            .and_then(|chunk| self.world.get::<ChunkData>(chunk))
            .and_then(|chunk| {
                let (x, z) = ((pos.x & 15) as u8, (pos.z & 15) as u8);
                chunk.inner.biome_at(x, y as i16, z)
            })
            .and_then(|biome| u16::try_from(biome).ok());
        let Some(own) = self.biomes else {
            return here.unwrap_or(u16::MAX);
        };
        let has = |id: u16| {
            own.get(usize::from(id) / 64)
                .is_some_and(|bits| bits >> (id % 64) & 1 == 1)
        };
        here.filter(|&id| has(id))
            .or_else(|| (0..256).find(|&id| has(id)))
            .unwrap_or(u16::MAX)
    }

    fn heightmap(&mut self, x: i32, z: i32) -> i32 {
        self.top(x, z, |layers| layers != [*AIR; 2])
    }

    fn above_top_solid(&mut self, x: i32, z: i32) -> i32 {
        self.top(x, z, |layers| generated::props::is_solid(layers[0]))
    }
}

/// Puts `changes` into the world: all blocks, then everything around looks at them.
/// `waterlogs`: whether a block that can hold water keeps what it is put into; `None` for
/// a feature, which says itself where water is.
fn commit(world: &mut World, changes: Changes, waterlogs: Option<bool>) {
    let registry = BlockRegistry::vanilla();
    let mut liquids = Vec::new();
    for &(at, [block, liquid]) in &changes.blocks {
        let in_water = || {
            block_at(world, (at.x, at.y, at.z)) == Some(*WATER)
                || layer_at(world, at).is_some_and(|l| l == *WATER || l == *FLOWING_WATER)
        };
        let keeps =
            liquid == *AIR && waterlogs == Some(true) && holds_water(registry, block) && in_water();
        liquids.push((at, if keeps { *WATER } else { liquid }));
    }
    let blocks: Vec<_> = changes
        .blocks
        .iter()
        .map(|&(at, [block, _])| (at, block))
        .collect();
    let pasted = block_actors::paste(world, &blocks, changes.actors);
    for (at, liquid) in liquids {
        if layer_at(world, at) != Some(liquid) && store_layer(world, at, liquid).is_some() {
            queue_update(world, at, 1, BlockBroadcastEvent::COPIED);
        }
    }
    block_actors::send_pasted(world, pasted.actors);
    for at in pasted.written {
        world_changed(world, at, true);
    }
}

fn draw(world: &mut World) -> u64 {
    world.get_resource_or_init::<EntityRandom>().0.next_u64()
}

/// Places the feature `name` at `at`, or nothing.
pub(crate) fn feature(world: &mut World, name: &str, at: IVec3) -> Result<(), NotPlaced> {
    let seed = draw(world);
    let mut overlay = Overlay::new(world);
    overlay.goes_round = true;
    let mut ctx = Ctx {
        world: &mut overlay,
        rng: &mut BedrockRandom::new(seed as u32),
        noise: &MolangNoise,
        seed: seed as i64,
    };
    let placed = generated::place_feature(name, &mut ctx, BlockPos::new(at.x, at.y, at.z));
    let placed = placed.map_err(|_| NotPlaced::Unknown)?;
    if placed.is_none() || overlay.unloaded.get() {
        return Err(NotPlaced::NoRoom);
    }
    let changes = overlay.finish();
    commit(world, changes, None);
    Ok(())
}

/// The seed of the rules `/place` runs, drawn when the first one does: the same rule does
/// the same in every chunk until the server stops.
#[derive(Resource)]
struct RuleSeed(u32);

/// Runs the feature rule `name` for the chunk of `at`.
pub(crate) fn rule(world: &mut World, name: &str, at: IVec3) -> Result<(), NotPlaced> {
    if !world.contains_resource::<RuleSeed>() {
        let seed = draw(world) as u32;
        world.insert_resource(RuleSeed(seed));
    }
    let seed = world.resource::<RuleSeed>().0;
    // One that runs in no biome places nothing.
    let mut rules = generated::RULES.iter();
    let info = rules.find(|rule| rule.identifier == name);
    let info = info.ok_or(NotPlaced::NoRoom)?;
    let mut overlay = Overlay::new(world);
    overlay.goes_round = true;
    overlay.biomes = Some(info.biomes);
    let origin = BlockPos::new(at.x & !15, 0, at.z & !15);
    let noise = &MolangNoise;
    let placed = generated::run_rule(name, &mut overlay, noise, i64::from(seed), origin, seed);
    if !matches!(placed, Ok(Some(_))) || overlay.unloaded.get() {
        return Err(NotPlaced::NoRoom);
    }
    let changes = overlay.finish();
    commit(world, changes, None);
    Ok(())
}

/// How `/place` was asked to build a structure.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked {
    pub at: IVec3,
    /// The first piece stands at the height of `at`, not at the structure's own.
    pub at_height: bool,
    /// Blocks that can hold water keep what they are put into.
    pub waterlogs: bool,
}

struct Waiting {
    pieces: Vec<Piece>,
    waterlogs: bool,
    seed: u64,
    columns: BTreeSet<(i32, i32)>,
    waited: u32,
}

/// Structures of this dimension that wait for their chunks.
#[derive(Resource, Default)]
pub(crate) struct Placings(Vec<Waiting>);

impl Placings {
    /// Whether none waits: a dimension with one goes on ticking.
    pub(crate) fn is_idle(&self) -> bool {
        self.0.is_empty()
    }
}

/// Places the jigsaw structure `name`.
pub(crate) fn structure(world: &mut World, name: &str, asked: Asked) -> Result<(), NotPlaced> {
    let mut structures = generated::JIGSAW_STRUCTURES.iter();
    match structures.find(|structure| structure.identifier == name) {
        Some(structure) => started(world, structure, None, asked),
        // Trial chambers: the game has their pieces built in, not in its files.
        None => Err(NotPlaced::Unknown),
    }
}

/// Assembles the pool `pool` down to `depth`, its first piece with the connector `target`
/// at the place.
pub(crate) fn jigsaw(
    world: &mut World,
    pool: &str,
    target: &str,
    depth: u8,
    asked: Asked,
) -> Result<(), NotPlaced> {
    let find = |names: &[(&str, u16)], name: &str| {
        let index = names.binary_search_by(|(known, _)| (*known).cmp(name));
        index.map(|index| names[index].1)
    };
    let (Ok(start_pool), Ok(anchor)) = (
        find(&generated::POOL_NAMES, pool),
        find(&generated::CONNECTOR_NAMES, target),
    ) else {
        return Err(NotPlaced::NotStarted);
    };
    let structure = Structure {
        identifier: "",
        start_pool,
        max_depth: depth,
        horizontal: JIGSAW_REACH,
        vertical: JIGSAW_REACH,
        start_height: Anchor::Absolute(0),
        project_to_surface: false,
        padding_bottom: 0,
        padding_top: 0,
        adaptation: Adaptation::None,
        step: 0,
        biome: |_| true,
        reach: 0,
    };
    started(world, &structure, Some(anchor), asked)
}

fn started(
    world: &mut World,
    structure: &Structure,
    anchor: Option<u16>,
    asked: Asked,
) -> Result<(), NotPlaced> {
    let Asked { at, .. } = asked;
    // As unsigned: the lowest number has no positive.
    if at.x.unsigned_abs().max(at.z.unsigned_abs()) >= FARTHEST as u32 {
        return Err(NotPlaced::NotLoaded);
    }
    let seed = draw(world);
    let pieces = {
        let Range {
            start: min_y,
            end: max_y,
        } = Overlay::new(world).heights;
        let is_loaded = |x: i32, z: i32| block_at(world, (x, min_y, z)).is_some();
        let y = at.y.clamp(
            min_y - FAR_OUTSIDE,
            top_for_commands(min_y, max_y).max(max_y) + FAR_OUTSIDE,
        );
        let own = structure.start_height.resolve(min_y, max_y);
        let ground = |x: i32, z: i32| match (asked.at_height, structure.project_to_surface) {
            (true, _) => Some(y),
            (false, false) => Some(own),
            (false, true) => is_loaded(x, z).then(|| Overlay::new(world).heightmap(x, z) + own),
        };
        if !asked.at_height && structure.project_to_surface && !is_loaded(at.x, at.z) {
            return Err(NotPlaced::NotLoaded);
        }
        let mut random = LegacyRandom::new(seed as i64);
        let (tables, at) = (Tables::vanilla(), (at.x, at.z));
        start_at(
            tables,
            structure,
            anchor,
            &mut random,
            at,
            &ground,
            min_y,
            max_y,
        )
    };
    let pieces = pieces.map_err(|error| match error {
        NotStarted::OutOfBounds => NotPlaced::OutOfBounds,
        NotStarted::NoStart | NotStarted::TooNear => NotPlaced::NotStarted,
    })?;
    let mut columns = BTreeSet::new();
    for piece in &pieces {
        let reach = if piece.feature == NONE {
            0
        } else {
            FEATURE_REACH
        };
        let (min, max) = (piece.bbox.min, piece.bbox.max);
        let x = (min.x - reach) >> 4..=(max.x + reach) >> 4;
        let z = (min.z - reach) >> 4..=(max.z + reach) >> 4;
        columns.extend(x.flat_map(|x| z.clone().map(move |z| (x, z))));
    }
    place_or_wait(
        world,
        Waiting {
            pieces,
            waterlogs: asked.waterlogs,
            seed,
            columns,
            waited: 0,
        },
    )
}

/// Places a structure now, or when its chunks are there.
fn place_or_wait(world: &mut World, waiting: Waiting) -> Result<(), NotPlaced> {
    let missing = world.get_resource::<ChunkManager>().is_some_and(|chunks| {
        (waiting.columns.iter()).any(|&(x, z)| !chunks.contains_coords(x, z))
    });
    // Only a server that loads chunks can wait for one.
    if missing
        && world.contains_resource::<ColumnLoads>()
        && world.contains_resource::<ChunkLoadConfig>()
    {
        let mut placings = world.get_resource_or_init::<Placings>();
        if placings.0.len() >= MOST {
            return Err(NotPlaced::NotLoaded);
        }
        placings.0.push(waiting);
        return Ok(());
    }
    place(world, waiting);
    Ok(())
}

fn place(world: &mut World, waiting: Waiting) {
    let mut overlay = Overlay::new(world);
    let mut ctx = Ctx {
        world: &mut overlay,
        rng: &mut BedrockRandom::new(waiting.seed as u32),
        noise: &MolangNoise,
        seed: waiting.seed as i64,
    };
    place_pieces(&mut ctx, &waiting.pieces);
    let changes = overlay.finish();
    commit(world, changes, Some(waiting.waterlogs));
}

/// Lets the chunk at `column`, which nobody may see, not unload before those a structure
/// still waits for are there too: its grace begins anew.
fn keep(world: &mut World, column: (i32, i32)) {
    let grace = world
        .get_resource::<ChunkLoadConfig>()
        .map_or(0, |config| config.unload_grace_ticks);
    let chunk = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(column.0, column.1));
    if let Some(chunk) = chunk
        && let Some(mut pending) = world.get_mut::<ChunkPendingUnload>(chunk)
    {
        pending.ticks_remaining = pending.ticks_remaining.max(grace).max(2);
    }
}

/// System (exclusive): places the structures whose chunks are there.
pub(crate) fn tick(world: &mut World) {
    if world
        .get_resource::<Placings>()
        .is_none_or(Placings::is_idle)
    {
        return;
    }
    let all = std::mem::take(&mut world.resource_mut::<Placings>().0);
    let mut left = Vec::new();
    for mut waiting in all {
        let mut is_loading = false;
        for &column in &waiting.columns {
            // One that cannot be read stays away; the others need not wait for it.
            is_loading |= request_column(world, column) == ColumnRequest::Loading;
            keep(world, column);
        }
        if is_loading && waiting.waited < LONGEST_WAIT {
            waiting.waited += 1;
            left.push(waiting);
        } else {
            place(world, waiting);
        }
    }
    let mut placings = world.resource_mut::<Placings>();
    left.append(&mut placings.0);
    placings.0 = left;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{CommandSource, execute};
    use crate::server::game::test_support::tick_until_loaded;
    use crate::server::game::{GameServer, ServerConfig};

    /// A server that loads chunks, with none loaded but at its home.
    fn server() -> GameServer {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        assert!(run(&mut server, "tickingarea add 0 0 0 0 0 0 home").1);
        tick_until_loaded(&mut server, &[IVec3::ZERO], GameServer::tick);
        server
    }

    fn run(server: &mut GameServer, line: &str) -> (String, bool) {
        let answer = execute(server.ecs.world_mut(), CommandSource::server(), line);
        (answer.messages[0].key.clone(), answer.is_success())
    }

    fn camp(server: &mut GameServer, x: i32) -> (String, bool) {
        let line = format!("place structure abandoned_camp_forest {x} 60 2008 true");
        run(server, &line)
    }

    /// Ticks until no structure waits.
    fn tick_until_placed(server: &mut GameServer) {
        for _ in 0..5000 {
            if server.ecs.world().resource::<Placings>().is_idle() {
                return;
            }
            server.tick();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("the structures never got their chunks");
    }

    /// Where nobody is a camp succeeds at once and stands there when its chunks came, by the
    /// server's own ticks.
    #[test]
    fn a_camp_far_away_is_built_when_its_chunks_come() {
        let mut server = server();
        assert_eq!(
            camp(&mut server, 2008),
            ("commands.place.success".into(), true)
        );
        let world = server.ecs.world();
        assert!(block_at(world, (2008, 60, 2008)).is_none());
        assert!(!world.resource::<Placings>().is_idle());
        tick_until_placed(&mut server);
        let cells = (0..40 * 40 * 20).map(|i| (1988 + i % 40, 55 + i / 1600, 1988 + i / 40 % 40));
        let world = server.ecs.world();
        let stands = |&at: &(i32, i32, i32)| block_at(world, at).is_some_and(|at| at != *AIR);
        let built: Vec<_> = cells.filter(stands).collect();
        assert!(built.len() > 100, "{}", built.len());
        assert_eq!(built.iter().map(|at| at.1).min(), Some(59));
    }

    /// One more than may wait says that its place is not loaded, and is not placed later.
    #[test]
    fn structures_that_wait_are_bounded() {
        let mut server = server();
        for i in 0..MOST as i32 {
            assert!(camp(&mut server, 2008 + 160 * i).1, "{i}");
        }
        let refused = "commands.place.chunknotloaded.error".to_owned();
        assert_eq!(camp(&mut server, 9008), (refused, false));
        assert_eq!(server.ecs.world().resource::<Placings>().0.len(), MOST);
        tick_until_placed(&mut server);
        assert!(block_at(server.ecs.world(), (9008, 60, 2008)).is_none());
        // There is room again.
        assert!(camp(&mut server, 9008).1);
    }

    /// The chunks that are there wait for the others: they do not unload meanwhile.
    #[test]
    fn loaded_chunks_are_kept_for_a_structure_that_waits() {
        let mut server = server();
        let world = server.ecs.world_mut();
        let grace = world.resource::<ChunkLoadConfig>().unload_grace_ticks;
        let there = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        world.entity_mut(there).insert(ChunkPendingUnload {
            ticks_remaining: 1,
            failed_saves: 3,
        });
        world.get_resource_or_init::<Placings>().0.push(Waiting {
            pieces: Vec::new(),
            waterlogs: true,
            seed: 0,
            columns: BTreeSet::from([(0, 0), (500, 500)]),
            waited: 0,
        });
        tick(world);
        assert!(!world.resource::<Placings>().is_idle());
        let pending = world.get::<ChunkPendingUnload>(there).unwrap();
        assert_eq!((pending.ticks_remaining, pending.failed_saves), (grace, 3));
    }
}
