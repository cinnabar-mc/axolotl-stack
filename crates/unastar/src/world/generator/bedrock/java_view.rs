//! Java's features and structures on Bedrock blocks.
//!
//! BDS ships no definition of the Nether's built-in features, and its packs do
//! not say at all how ores, glowstone or fortresses get into its Nether.
//! `unastar_noise` has Java's algorithms for them. They work in Java block
//! states on a [`FeatureWorld`]; [`JavaView`] is one over any [`BlockWorld`],
//! so the Bedrock-style Nether stays in Bedrock states throughout.

use std::sync::LazyLock;

use unastar_noise::features::eval::BlockEntityData;
use unastar_noise::features::generated::{BIOME_COUNT, NETHER_BIOMES};
use unastar_noise::features::java_blocks::states;
use unastar_noise::features::random::RegionRandom;
use unastar_noise::features::{BlockPos as JavaPos, FeatureWorld, Heightmap, JavaState};
use unastar_noise::java_biomes::JavaBiome;
use unastar_noise::nether_settings as nether;

use super::world::{BlockPos, BlockWorld, OUT_OF_BOUNDS};
use crate::world::block_entity::BlockEntity;
use crate::world::generator::features::has_native_actor;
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

/// A Bedrock world of the Nether as Java's features see it.
pub(super) struct JavaView<'a, W: BlockWorld> {
    world: &'a mut W,
    seed: i64,
    random: RegionRandom,
}

impl<'a, W: BlockWorld> JavaView<'a, W> {
    /// The view of features that decorate the chunk (`chunk_x`, `chunk_z`).
    pub(super) fn new(world: &'a mut W, seed: i64, chunk_x: i32, chunk_z: i32) -> Self {
        Self {
            world,
            seed,
            random: RegionRandom::new(seed, nether::LEGACY_RANDOM_SOURCE, chunk_x, chunk_z),
        }
    }

    /// Put `actor` into the world as a Bedrock one.
    fn place_actor(&mut self, mut actor: BlockEntity) {
        actor
            .convert_to_bedrock()
            .expect("the Nether's block entities exist in Bedrock");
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
        nether::SEA_LEVEL
    }

    /// Nothing is lit yet, and the Nether has no sky.
    fn raw_brightness(&mut self, _pos: JavaPos, _sky_darken: i32) -> i32 {
        0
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
        java_nether_biome(self.world.biome(to_bedrock(pos)))
            .expect("a Nether feature asked for the biome of a place outside the Nether")
    }

    fn schedule_tick(&mut self, _pos: JavaPos) {}

    fn region_random(&mut self) -> &mut RegionRandom {
        &mut self.random
    }

    fn gen_depth(&self) -> i32 {
        nether::HEIGHT
    }

    /// The data of the block just placed at `pos`; each block gets it once.
    fn set_block_entity(&mut self, pos: JavaPos, data: BlockEntityData) {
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
