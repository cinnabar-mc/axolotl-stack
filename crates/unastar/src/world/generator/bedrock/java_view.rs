//! Java's features and structures on Bedrock blocks.
//!
//! BDS ships no definition of the Nether's built-in features, and its packs do
//! not say at all how ores, glowstone or fortresses get into its Nether, or
//! chorus plants into its End. `unastar_noise` has Java's algorithms for them.
//! They work in Java block states on a [`FeatureWorld`]; [`JavaView`] is one over
//! any [`BlockWorld`], so the Bedrock-style dimensions stay in Bedrock states
//! throughout.

use std::sync::LazyLock;

use unastar_noise::features::decorate::{BiomeSet, NoStructures, StepHook, decorate_chunk};
use unastar_noise::features::eval::{self, BlockEntityData};
use unastar_noise::features::generated::{
    BIOME_COUNT, DimensionFeatures, NETHER_BIOMES, PLACED_NAMES,
};
use unastar_noise::features::java_blocks::states;
use unastar_noise::features::random::RegionRandom;
use unastar_noise::features::{
    BlockPos as JavaPos, Direction, FeatureRandom, FeatureWorld, Heightmap, JavaState,
};
use unastar_noise::java_biomes::JavaBiome;
use unastar_noise::structures::template::is_randomizable_container;

use super::JavaDimension;
use super::generated::bb;
use super::rng::BedrockRandom;
use super::world::{BlockPos, BlockWorld, OUT_OF_BOUNDS};
use crate::world::ChunkPos;
use crate::world::block_entity::BlockEntity;
use crate::world::generator::features::{
    DimensionDecoration, dimension_decoration, has_native_actor,
};
use crate::world::generator::structures::{JavaStructures, NativeStructureSource};
use crate::world::inhabitants::Inhabitant;
use crate::world::java_states::{as_bedrock, as_java};

/// The Nether's biomes as `(Bedrock id, Java index)`.
static NETHER_BIOME_INDICES: LazyLock<Vec<(u16, u8)>> = LazyLock::new(|| {
    (0..BIOME_COUNT as u8)
        .filter(|index| NETHER_BIOMES >> index & 1 == 1)
        .map(|index| {
            let biome = JavaBiome::from_index(index.into()).expect("the biome tables agree");
            let id = biome.data().bedrock_id;
            (
                u16::try_from(id).expect("Bedrock biome ids fit 16 bits"),
                index,
            )
        })
        .collect()
});

/// Java's index of the Nether biome with the Bedrock id `id`.
pub(super) fn java_nether_biome(id: u16) -> Option<u8> {
    NETHER_BIOME_INDICES
        .iter()
        .find(|(bedrock, _)| *bedrock == id)
        .map(|&(_, index)| index)
}

pub(super) fn to_java(pos: BlockPos) -> JavaPos {
    JavaPos::new(pos.x, pos.y, pos.z)
}

pub(super) fn to_bedrock(pos: JavaPos) -> BlockPos {
    BlockPos::new(pos.x, pos.y, pos.z)
}

/// Java's Nether biome for the Bedrock id at a place, as a [`BiomeOf`].
pub(super) fn nether_biome_of(id: u16, _x: i32, _z: i32) -> u8 {
    java_nether_biome(id).expect("the Bedrock-style Nether has the Nether's biomes")
}

/// Java's biome index from the Bedrock id at a place and its x and z.
pub(super) type BiomeOf<'a> = &'a dyn Fn(u16, i32, i32) -> u8;

/// `features` without the placed features `names`. The others keep their
/// indices, and with them Java's random streams.
pub(super) fn without(features: &DimensionFeatures, names: &[&str]) -> DimensionFeatures {
    let kept = |step: usize, index: u16| {
        let id = features.steps[step][usize::from(index)];
        !names.contains(&PLACED_NAMES[usize::from(id)])
    };
    DimensionFeatures {
        steps: features.steps,
        biome_steps: std::array::from_fn(|biome| {
            std::array::from_fn(|step| {
                let of_biome = features.biome_steps[biome][step].iter().copied();
                let kept: Vec<u16> = of_biome.filter(|&index| kept(step, index)).collect();
                &*kept.leak()
            })
        }),
    }
}

/// Java's generation steps.
const STEPS: usize = 11;

/// Place the pieces of Java's `structures` that lie in the chunk `origin` or up
/// to `margin` blocks around it.
///
/// Java goes step by step, structures first. In the Nether and the End no
/// feature of an earlier step meets a structure, so here they all come first.
pub(super) fn place_structures<W: BlockWorld, S: NativeStructureSource>(
    world: &mut JavaView<'_, W>,
    structures: &JavaStructures,
    source: &S,
    origin: ChunkPos,
    margin: i32,
) {
    let context = structures.context(world.seed, source);
    // A piece that draws its blocks as BDS does draws the seeds of its chests too.
    let draws_blocks = structures.manager.draws_blocks();
    let mut structures = structures
        .manager
        .decoration_hook(&context, origin.x, origin.z)
        .with_margin(margin);
    let population_seed = super::decorate::population_seed(world.seed, origin);
    world.loot = (!draws_blocks).then(|| (origin, BedrockRandom::new(population_seed)));
    let mut rng = FeatureRandom::new(0);
    let seed = rng.set_decoration_seed(world.seed, origin.x * 16, origin.z * 16);
    for step in 0..STEPS {
        structures.place_structures(world, &mut rng, seed, step);
    }
    world.loot = None;
}

/// Place Java's `features` in the chunk `origin`; `biomes` are Java's of it and
/// the eight chunks around.
pub(super) fn decorate<W: BlockWorld>(
    world: &mut JavaView<'_, W>,
    features: &DimensionFeatures,
    origin: ChunkPos,
    biomes: BiomeSet,
) {
    // As an object, so that Java's features are not compiled once more.
    let world: &mut dyn FeatureWorld = world;
    let (x, z) = (origin.x, origin.z);
    decorate_chunk(world, features, x, z, biomes, &mut NoStructures);
}

/// A Bedrock world as Java's features see it.
pub(super) struct JavaView<'a, W: BlockWorld> {
    world: &'a mut W,
    seed: i64,
    settings: DimensionDecoration,
    biome_of: BiomeOf<'a>,
    random: RegionRandom,
    /// The chunk whose structures are placed and the random of their chests.
    loot: Option<(ChunkPos, BedrockRandom)>,
}

impl<'a, W: BlockWorld> JavaView<'a, W> {
    /// The view of features that decorate the chunk `origin` of `dimension`.
    pub(super) fn new(
        world: &'a mut W,
        dimension: JavaDimension,
        seed: i64,
        origin: ChunkPos,
        biome_of: BiomeOf<'a>,
    ) -> Self {
        let settings = dimension_decoration(dimension);
        let random = RegionRandom::new(seed, settings.legacy_random, origin.x, origin.z);
        Self {
            world,
            seed,
            settings,
            biome_of,
            random,
            loot: None,
        }
    }

    /// The seed of a structure's chest at `pos`: BDS takes them from the start of
    /// the chunk's population random, one per chest in the order of the pieces. An
    /// end city's chest takes two, one as a block and one for its loot. 179 of the
    /// 179 chests saved in 1.26.51 captures have it, but not those of ruined
    /// portals.
    fn loot_seed(&mut self, pos: JavaPos) -> Option<i64> {
        if !is_randomizable_container(self.get_state(pos)) {
            return None;
        }
        let (chunk, rng) = self.loot.as_mut()?;
        ((pos.x >> 4, pos.z >> 4) == (chunk.x, chunk.z))
            .then(|| i64::from(rng.next_non_negative_int()))
    }

    /// Put `actor` into the world as a Bedrock one.
    fn place_actor(&mut self, mut actor: BlockEntity) {
        actor
            .convert_to_bedrock()
            .expect("the block entities of both dimensions exist in Bedrock");
        self.world.set_block_entity(actor);
    }
}

impl<W: BlockWorld> FeatureWorld for JavaView<'_, W> {
    fn min_y(&self) -> i32 {
        self.world.min_y()
    }

    fn height(&self) -> i32 {
        self.world.max_y() - self.world.min_y()
    }

    fn sea_level(&self) -> i32 {
        self.settings.sea_level
    }

    /// Nothing is lit yet but the sky.
    fn raw_brightness(&mut self, _pos: JavaPos, sky_darken: i32) -> i32 {
        if self.settings.has_skylight {
            (15 - sky_darken).max(0)
        } else {
            0
        }
    }

    fn seed(&self) -> i64 {
        self.seed
    }

    fn get_state(&mut self, pos: JavaPos) -> JavaState {
        if self.is_outside_build_height(pos.y) {
            return states::VOID_AIR;
        }
        match self.world.get(to_bedrock(pos)) {
            OUT_OF_BOUNDS => states::AIR,
            state => as_java(state),
        }
    }

    fn set_state(&mut self, pos: JavaPos, state: JavaState) -> bool {
        // When the chunks' decorations are merged, a thin block does not bury a solid
        // one, which may be another chunk's. This one is ours: a ladder in place of
        // a stair, a head after the barrier Java's templates put first. So it goes.
        if !state.is_air() && !state.blocks_motion() && self.get_state(pos).blocks_motion() {
            self.world.set(to_bedrock(pos), as_bedrock(states::AIR));
        }
        let placed = self.world.set(to_bedrock(pos), as_bedrock(state));
        if placed && has_native_actor(state) {
            self.place_actor(BlockEntity::pending_java(
                [pos.x, pos.y, pos.z],
                state.block().name(),
            ));
        }
        placed
    }

    fn get_height(&mut self, kind: Heightmap, x: i32, z: i32) -> i32 {
        (self.min_y()..self.max_y())
            .rev()
            .find(|&y| kind.is_opaque(self.get_state(JavaPos::new(x, y, z))))
            .map_or(self.min_y(), |y| y + 1)
    }

    fn biome(&mut self, pos: JavaPos) -> u8 {
        (self.biome_of)(self.world.biome(to_bedrock(pos)), pos.x, pos.z)
    }

    fn schedule_tick(&mut self, _pos: JavaPos) {}

    fn region_random(&mut self) -> &mut RegionRandom {
        &mut self.random
    }

    fn gen_depth(&self) -> i32 {
        self.settings.gen_depth
    }

    fn add_inhabitant(&mut self, inhabitant: eval::Inhabitant) {
        if let Some(inhabitant) = Inhabitant::from_java(inhabitant) {
            self.world.add_inhabitant(inhabitant);
        }
    }

    /// Bedrock's item frames are blocks.
    fn hang_elytra(&mut self, pos: JavaPos, facing: Direction) {
        let frame = match facing {
            Direction::North => bb::FRAME_NORTH,
            Direction::South => bb::FRAME_SOUTH,
            Direction::West => bb::FRAME_WEST,
            Direction::East => bb::FRAME_EAST,
            Direction::Down | Direction::Up => return,
        };
        if self.world.set(to_bedrock(pos), frame) {
            let actor = BlockEntity::elytra_frame([pos.x, pos.y, pos.z]);
            self.world.set_block_entity(actor);
        }
    }

    /// The data of the block just placed at `pos`; each block gets it once.
    fn set_block_entity(&mut self, pos: JavaPos, mut data: BlockEntityData) {
        if let Some(seed) = self.loot_seed(pos) {
            data.loot = data.loot.map(|(table, _)| (table, seed));
        }
        let state = self.get_state(pos);
        if !has_native_actor(state) {
            return;
        }
        let (position, name) = ([pos.x, pos.y, pos.z], state.block().name());
        self.place_actor(if data.template_nbt.is_none() {
            BlockEntity::pending_java(position, name).with_java_feature_data(data)
        } else {
            BlockEntity::generated_java(position, name, data)
        });
    }
}
