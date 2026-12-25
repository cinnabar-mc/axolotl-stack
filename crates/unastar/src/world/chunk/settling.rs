//! What the liquids of new terrain have to do in their first ticks.
//!
//! BDS 1.26.51 leaves nearly all of them alone (`liquids_settling.json`: 110 of 128
//! chunks nobody had seen change nothing): a source with air beside or under it stays as
//! it is. Only what the generator left running goes on, and plain water over magma and
//! soul sand becomes a bubble column from below.
//!
//! The generator finds those cells here while it makes the chunk, off the tick thread,
//! and leaves them as the ticks the chunk waits for ([`PendingTicks`]), as a saved chunk
//! has them. A chunk with none costs its first tick nothing. One that comes from storage
//! is never looked at: it is no new terrain.

use glam::IVec3;

use super::pending_ticks::{MAX_TICKS, PendingTick, PendingTicks};
use super::{Chunk, blocks};
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, LiquidKind};
use crate::world::ecs::world_to_local_coords;

/// Below and the four sides: where a liquid runs.
const WAYS: [IVec3; 5] = [IVec3::NEG_Y, IVec3::NEG_X, IVec3::X, IVec3::NEG_Z, IVec3::Z];

/// The block at `pos`; `None` in another chunk or outside the heights of this one.
fn block_at(chunk: &Chunk, pos: IVec3) -> Option<u32> {
    let here = (pos.x >> 4, pos.z >> 4) == (chunk.x, chunk.z);
    (here && chunk.block_bounds().contains(&pos.y)).then(|| {
        let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
        chunk.get_block(x, y, z)
    })
}

/// Have the liquids that the generator left running in `chunk`, and the sources it
/// started ([`Chunk::start_liquid`]), run on in the chunk's first tick.
pub(crate) fn settle(chunk: &mut Chunk) {
    let registry = BlockRegistry::vanilla();
    let mut running = std::mem::take(&mut chunk.started);
    let chunk_ref = &*chunk;
    // A spring that something else was built into has gone, and one that was closed has
    // nowhere to run. Nobody knows here what is beside the chunk.
    running.retain(|&pos| {
        let is_liquid = |state| registry.liquid_state(state).is_some();
        block_at(chunk_ref, pos).is_some_and(is_liquid)
            && WAYS.iter().any(|&way| {
                block_at(chunk_ref, pos + way).is_none_or(|state| state == *blocks::AIR)
            })
    });
    let flows = |state| {
        let liquid = registry.liquid_state(state);
        liquid.is_some_and(|liquid| liquid.depth > 0)
    };
    chunk.for_each_block(flows, |pos, _| running.push(pos));
    let bubbles = |state| {
        matches!(
            registry.block_id(state),
            Some(BlockId::MAGMA | BlockId::SOUL_SAND)
        )
    };
    chunk.for_each_block(bubbles, |pos, _| {
        let above = block_at(chunk_ref, pos + IVec3::Y);
        let still_water = above
            .and_then(|state| registry.liquid_state(state))
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water && liquid.depth == 0);
        if still_water {
            running.push(pos);
        }
    });
    if running.is_empty() {
        return;
    }
    running.sort_unstable_by_key(|pos| (pos.y, pos.z, pos.x));
    running.dedup();
    running.truncate(MAX_TICKS);
    let queued = running
        .into_iter()
        .filter_map(|pos| {
            let state = block_at(chunk_ref, pos)?;
            let ticks = 1;
            Some(PendingTick { pos, state, ticks })
        })
        .collect();
    chunk.set_pending_ticks(PendingTicks {
        queued,
        random: Vec::new(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(chunk: &mut Chunk, pos: IVec3, state: u32) {
        let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
        chunk.set_block(x, y, z, state).unwrap();
    }

    fn liquid(name: &str, depth: i32) -> u32 {
        let registry = BlockRegistry::vanilla();
        let entry = registry.get_by_name(name).unwrap();
        let depth = crate::registry::block::StateValue::Int(depth);
        entry
            .with_state_value(entry.default_state_id, "liquid_depth", depth)
            .unwrap()
    }

    fn waits(chunk: &Chunk) -> Vec<(IVec3, i64)> {
        let queued = &chunk.pending_ticks().queued;
        queued.iter().map(|tick| (tick.pos, tick.ticks)).collect()
    }

    /// Sources stay, wherever they could run; a spring with a way out, a flow and what
    /// bubbles go on in the first tick.
    #[test]
    fn only_what_the_generator_left_running_goes_on() {
        let mut chunk = Chunk::new(-1, 2);
        let at = |x: i32, y: i32, z: i32| IVec3::new(-16 + x, y, 32 + z);
        let water = *blocks::WATER;
        // An open source, and a pool.
        put(&mut chunk, at(3, 40, 3), water);
        settle(&mut chunk);
        assert!(chunk.pending_ticks().is_empty());

        let spring = at(8, 20, 8);
        let closed = at(4, 10, 4);
        for shut in [spring, closed] {
            put(&mut chunk, shut, *blocks::LAVA);
            for way in WAYS {
                put(&mut chunk, shut + way, *blocks::STONE);
            }
            chunk.start_liquid(shut);
        }
        put(&mut chunk, spring + IVec3::X, *blocks::AIR);
        // Built over since.
        let gone = at(1, 60, 1);
        chunk.start_liquid(gone);
        let flow = at(12, 5, 2);
        put(&mut chunk, flow, liquid("minecraft:water", 3));
        let magma = at(6, -20, 6);
        let magma_state = blocks::get_block_id("minecraft:magma");
        put(&mut chunk, magma, magma_state);
        put(&mut chunk, magma + IVec3::Y, water);
        // Dry, it bubbles nothing.
        put(&mut chunk, at(9, -30, 9), magma_state);
        settle(&mut chunk);
        assert_eq!(waits(&chunk), [(magma, 1), (flow, 1), (spring, 1)]);
        assert!(chunk.started.is_empty());
    }

    /// What new chunks wait for: most of them nothing, none much. The numbers are printed
    /// for whoever asks what new terrain costs.
    fn costs(generator: std::sync::Arc<dyn crate::world::generator::Generator>) {
        use crate::world::ChunkPos;
        use crate::world::generator::ChunkPipeline;
        use std::io::Write;
        let pipeline = ChunkPipeline::new(generator);
        const SIDE: i32 = 6;
        let (mut still, mut kinds) = (0, [0; 3]);
        let mut most = 0;
        for (x, z) in (0..SIDE).flat_map(|x| (0..SIDE).map(move |z| (100 + x, -80 + z))) {
            let chunk = pipeline.generate(ChunkPos::new(x, z)).unwrap();
            let queued = &chunk.pending_ticks().queued;
            assert!(chunk.pending_ticks().random.is_empty() && chunk.started.is_empty());
            still += usize::from(queued.is_empty());
            most = most.max(queued.len());
            for tick in queued {
                assert_eq!(tick.ticks, 1);
                let kind = match BlockRegistry::vanilla().liquid_state(tick.state) {
                    None => 0,
                    Some(liquid) if liquid.depth == 0 => 1,
                    Some(_) => 2,
                };
                kinds[kind] += 1;
            }
        }
        let [bubbles, springs, flows] = kinds;
        let chunks = SIDE * SIDE;
        // Past the harness, which keeps to itself what a test that passes prints.
        let _ = writeln!(
            std::io::stderr(),
            "{chunks} new chunks: {still} wait for nothing, {most} at most; \
             {bubbles} columns, {springs} springs, {flows} flows"
        );
        assert!(most < 200, "{most}");
        assert!(springs > 0, "springs run");
    }

    #[test]
    fn new_java_terrain_waits_for_little() {
        use crate::world::generator::{JavaGenerationOptions, JavaGenerator};
        use unastar_noise::structures::template_data::TEMPLATES_EMBEDDED;
        let options = JavaGenerationOptions {
            // A build without the server jar has none.
            generate_structures: TEMPLATES_EMBEDDED,
            ..Default::default()
        };
        costs(std::sync::Arc::new(JavaGenerator::with_options(
            12_345, options,
        )));
    }

    #[cfg(feature = "bedrock-worldgen")]
    #[test]
    fn new_bedrock_terrain_waits_for_little() {
        costs(crate::world::WorldGenerator::bedrock(12_345).build());
    }

    /// Nobody knows what is beside the chunk: a spring at its edge is asked.
    #[test]
    fn a_spring_at_the_edge_is_asked() {
        let mut chunk = Chunk::new(0, 0);
        let edge = IVec3::new(15, 30, 7);
        put(&mut chunk, edge, *blocks::WATER);
        for way in WAYS.into_iter().filter(|way| way.x != 1) {
            put(&mut chunk, edge + way, *blocks::STONE);
        }
        chunk.start_liquid(edge);
        settle(&mut chunk);
        assert_eq!(waits(&chunk), [(edge, 1)]);
    }
}
