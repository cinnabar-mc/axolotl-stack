//! Structure starts, references and per-chunk placement
//! (Java `ChunkGenerator.createStructures`, `createReferences` and the
//! structure half of `applyBiomeDecoration`).
//!
//! Geometry is rebuilt from the original biome choices. Live references pin
//! their shared placement state until all the workers using it have finished.

mod cache;

use super::context::StructureContext;
use super::placement::is_structure_chunk;
use super::rings::RingPositions;
use super::start::{GenContext, Placed, StructureStart};
use super::transform::BoundingBox;
use crate::features::decorate::StepHook;
use crate::features::random::{FeatureRandom, LegacyRandom};
use crate::features::{BlockPos, FeatureWorld};
use std::sync::{Arc, Mutex};

/// Starts that originate in one chunk, in set order.
pub type ChunkStarts = Arc<Vec<StructureStart>>;

/// What starts in a chunk of a structure set: seed, name of the set, chunk x and
/// z.
pub type PlacementRule = fn(i64, &str, i32, i32) -> Option<Placed>;

/// Structure generation state of one dimension.
pub struct StructureManager {
    /// Bit per structure set: sets that can generate in this dimension.
    pub(super) possible_sets: Vec<usize>,
    pub(super) rings: RingPositions,
    cache: Mutex<cache::Cache>,
    /// Most queried chunks have no starts; share that immutable result.
    empty_starts: ChunkStarts,
    /// Structure indices per generation step, in registry order.
    step_structures: [Vec<u16>; 11],
    /// Another edition's placement (see [`Self::placed_by`]).
    placement: Option<PlacementRule>,
}

impl StructureManager {
    /// `possible_biomes`: biomes of the dimension's biome source.
    pub fn new(possible_biomes: u128) -> Self {
        let sets = &super::generated::STRUCTURE_SETS;
        let structures = &super::generated::STRUCTURES;
        let possible_sets = (0..sets.len())
            .filter(|&i| {
                sets[i]
                    .structures
                    .iter()
                    .any(|(s, _)| structures[*s as usize].biomes & possible_biomes != 0)
            })
            .collect();
        let mut step_structures: [Vec<u16>; 11] = Default::default();
        for (i, s) in structures.iter().enumerate() {
            step_structures[s.step as usize].push(i as u16);
        }
        Self {
            possible_sets,
            rings: RingPositions::new(sets.len()),
            cache: Mutex::new(cache::Cache::new()),
            empty_starts: Arc::new(Vec::new()),
            step_structures,
            placement: None,
        }
    }

    /// Starts structures where `rule` says in place of Java's own placement.
    pub fn placed_by(mut self, rule: PlacementRule) -> Self {
        self.placement = Some(rule);
        self
    }

    /// The chunk of the nearest stronghold to a block, by the placement alone;
    /// `None` in a dimension without any.
    pub fn nearest_stronghold(
        &self,
        ctx: &dyn StructureContext,
        x: i32,
        z: i32,
    ) -> Option<(i32, i32)> {
        let set =
            self.possible_sets.iter().copied().find(|&set| {
                super::generated::STRUCTURE_SETS[set].name == "minecraft:strongholds"
            })?;
        self.rings.nearest(set, ctx, x, z)
    }

    /// `createStructures` for one chunk: at most one start per set.
    pub fn starts_in_chunk(&self, ctx: &dyn StructureContext, cx: i32, cz: i32) -> ChunkStarts {
        let pos = (cx, cz);
        let (slot, failure) = self.cache.lock().expect("structure cache").slot(pos);
        if let Some(((x, z), error)) = failure {
            tracing::warn!(x, z, %error, "Keeping structure starts in memory after checkpoint failure");
        }
        slot.get_or_init(|| {
            let history = self.cache.lock().expect("structure cache").load(pos);
            match history {
                Ok(history) => self.build(ctx, cx, cz, history),
                Err(error) => {
                    // This slot is pinned until initialization finishes. Retry on the next lookup.
                    self.cache.lock().expect("structure cache").slots.pop(&pos);
                    tracing::warn!(cx, cz, %error, "Skipping starts with an unreadable structure checkpoint");
                    cache::Entry { starts: self.empty_starts.clone(), biomes: Vec::new() }
                }
            }
        })
        .starts
        .clone()
    }

    /// Only biome queries made by the start itself are replayed. Ring positions
    /// already keep their own answers for the life of this dimension.
    fn build(
        &self,
        ctx: &dyn StructureContext,
        cx: i32,
        cz: i32,
        history: Option<cache::History>,
    ) -> cache::Entry {
        let samples = cache::Samples {
            source: ctx,
            replay: history.as_ref().map(|h| h.biomes.as_slice()),
            seen: Mutex::default(),
        };
        let _stage = crate::profile::scope(crate::profile::Stage::StructureStarts);
        let mut out = Vec::new();
        for &set in &self.possible_sets {
            let def = &super::generated::STRUCTURE_SETS[set];
            if let Some(rule) = self.placement {
                let start = rule(ctx.seed(), def.name, cx, cz).and_then(|placed| {
                    let index = (super::generated::STRUCTURES.iter())
                        .position(|structure| structure.name == placed.structure)
                        .unwrap_or_else(|| panic!("no structure is named {}", placed.structure));
                    try_generate(&samples, index as u16, cx, cz, Some(placed))
                });
                out.extend(start);
                continue;
            }
            if !is_structure_chunk(&self.rings, set, ctx, cx, cz) {
                continue;
            }
            out.extend(start_of_set(&samples, set, cx, cz));
        }
        let biomes = samples.seen.into_inner().expect("structure biome samples");
        if let Some(history) = history {
            assert_eq!(biomes, history.biomes, "structure biome sequence changed");
            let mut states = history.pieces.into_iter().peekable();
            for (i, piece) in out.iter_mut().flat_map(|s| &mut s.pieces).enumerate() {
                if let Some((_, state)) = states.next_if(|(index, _)| *index == i) {
                    piece.restore_placement(state);
                }
            }
            assert!(states.next().is_none(), "structure lost a placed piece");
        }
        let starts = if out.is_empty() {
            self.empty_starts.clone()
        } else {
            Arc::new(out)
        };
        cache::Entry { starts, biomes }
    }

    /// Chunks whose starts are kept.
    #[cfg(test)]
    pub(super) fn known_chunks(&self) -> usize {
        self.cache.lock().expect("structure cache").slots.len()
    }

    /// Starts whose box intersects chunk (`cx`, `cz`), from chunks within 8
    /// (`createReferences`), as (structure, start) pairs grouped by structure.
    pub fn references(
        &self,
        ctx: &dyn StructureContext,
        cx: i32,
        cz: i32,
    ) -> Vec<(ChunkStarts, usize)> {
        let _stage = crate::profile::scope(crate::profile::Stage::StructureReferences);
        let (x0, z0) = (cx * 16, cz * 16);
        let mut out = Vec::new();
        for i in cx - 8..=cx + 8 {
            for j in cz - 8..=cz + 8 {
                let starts = self.starts_in_chunk(ctx, i, j);
                for (k, s) in starts.iter().enumerate() {
                    if s.bbox.intersects_xz(x0, z0, x0 + 15, z0 + 15) {
                        out.push((starts.clone(), k));
                    }
                }
            }
        }
        out
    }

    /// Decoration hook placing the structures of each step in chunk (`cx`, `cz`).
    pub fn decoration_hook<'a>(
        &'a self,
        ctx: &'a dyn StructureContext,
        cx: i32,
        cz: i32,
    ) -> StructureStepHook<'a> {
        let mut refs = self.references(ctx, cx, cz);
        // Decoration requests one structure at a time. Its references are a
        // native LongOpenHashSet, not the createReferences insertion scan.
        // Stable grouping retains that scan before reproducing set traversal.
        refs.sort_by_key(|(starts, index)| starts[*index].structure);
        let mut begin = 0;
        while begin < refs.len() {
            let structure = refs[begin].0[refs[begin].1].structure;
            let end = begin
                + refs[begin..]
                    .partition_point(|(starts, index)| starts[*index].structure == structure);
            sort_native_reference_set(&mut refs[begin..end], |(starts, index)| {
                let start = &starts[*index];
                u64::from(start.chunk_x as u32) | (u64::from(start.chunk_z as u32) << 32)
            });
            begin = end;
        }
        StructureStepHook {
            manager: self,
            ctx,
            chunk: (cx, cz),
            margin: 0,
            refs,
        }
    }
}

/// The start of structure set `set` in a chunk its placement picked: the first
/// of its structures, drawn by weight, that can stand there.
pub(super) fn start_of_set(
    ctx: &dyn StructureContext,
    set: usize,
    cx: i32,
    cz: i32,
) -> Option<StructureStart> {
    let def = &super::generated::STRUCTURE_SETS[set];
    if let [(structure, _)] = def.structures {
        return try_generate(ctx, *structure, cx, cz, None);
    }
    let mut entries: Vec<(u16, i32)> = def.structures.to_vec();
    let mut random = LegacyRandom::new(0);
    random.set_large_feature_seed(ctx.seed(), cx, cz);
    let mut total: i32 = entries.iter().map(|e| e.1).sum();
    while !entries.is_empty() {
        let mut roll = random.next_int_bounded(total);
        let mut k = 0;
        for (i, e) in entries.iter().enumerate() {
            k = i;
            roll -= e.1;
            if roll < 0 {
                break;
            }
        }
        let (structure, weight) = entries[k];
        if let Some(start) = try_generate(ctx, structure, cx, cz, None) {
            return Some(start);
        }
        entries.remove(k);
        total -= weight;
    }
    None
}

/// `tryGenerateStructure`: run the structure's generator for this chunk.
fn try_generate(
    ctx: &dyn StructureContext,
    structure: u16,
    cx: i32,
    cz: i32,
    placed: Option<Placed>,
) -> Option<StructureStart> {
    let def = &super::generated::STRUCTURES[structure as usize];
    let mut g = GenContext::new(ctx, def, cx, cz);
    let at_corner = placed.as_ref().is_some_and(|placed| placed.biome_at_corner);
    g.placed = placed;
    let stub = super::kinds::find_generation_point(&mut g)?;
    let mut p = stub.position;
    if at_corner {
        (p.x, p.z) = (cx * 16, cz * 16);
    }
    let biome = ctx.noise_biome(p.x >> 2, p.y >> 2, p.z >> 2);
    if def.biomes & (1u128 << biome) == 0 {
        return None;
    }
    let pieces = (stub.build)(&mut g);
    StructureStart::new(structure, cx, cz, pieces)
}

/// [`StepHook`] placing structure pieces during decoration.
pub struct StructureStepHook<'a> {
    manager: &'a StructureManager,
    ctx: &'a dyn StructureContext,
    chunk: (i32, i32),
    /// Blocks around the chunk that are placed too.
    margin: i32,
    refs: Vec<(ChunkStarts, usize)>,
}

impl StructureStepHook<'_> {
    /// Also places what lies up to `margin` blocks around the chunk, for a caller
    /// that decorates chunks one by one and keeps only the chunk's own blocks: a
    /// piece settles the shapes at the border as if it stood there whole.
    pub fn with_margin(mut self, margin: i32) -> Self {
        self.margin = margin;
        self
    }
}

impl<W: FeatureWorld> StepHook<W> for StructureStepHook<'_> {
    fn place_structures(
        &mut self,
        world: &mut W,
        rng: &mut FeatureRandom,
        decoration_seed: i64,
        step: usize,
    ) {
        let _stage = crate::profile::scope(crate::profile::Stage::StructurePieces);
        let (cx, cz) = self.chunk;
        // `getWritableArea`: the chunk column from min_y + 1.
        let chunk_box = BoundingBox::new(
            cx * 16 - self.margin,
            world.min_y() + 1,
            cz * 16 - self.margin,
            cx * 16 + 15 + self.margin,
            world.max_y() - 1,
            cz * 16 + 15 + self.margin,
        );
        for (m, &structure) in self.manager.step_structures[step].iter().enumerate() {
            rng.set_feature_seed(decoration_seed, m as i32, step as i32);
            for (starts, k) in &self.refs {
                let start = &starts[*k];
                if start.structure != structure {
                    continue;
                }
                place_in_chunk(start, world, self.ctx, rng, &chunk_box, self.chunk);
            }
        }
    }
}

/// Fastutil's default LongOpenHashSet: 32 slots at load factor .75, linear
/// probing, zero first, then occupied slots descending. Rehashing traverses
/// the old table backwards as well, so sorting only final hash values is not
/// sufficient when collisions or growth occur.
fn sort_native_reference_set<T>(references: &mut [T], key: impl Fn(&T) -> u64) {
    if references.len() < 2 {
        return;
    }
    fn slot(value: u64, table: &[u64]) -> usize {
        let mut hash = value.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        hash ^= hash >> 32;
        hash ^= hash >> 16;
        let mut index = hash as usize & (table.len() - 1);
        while table[index] != 0 && table[index] != value {
            index = (index + 1) & (table.len() - 1);
        }
        index
    }
    let mut table = vec![0; 32];
    for (count, reference) in references.iter().enumerate() {
        let value = key(reference);
        if value != 0 {
            let index = slot(value, &table);
            table[index] = value;
        }
        if count + 1 > table.len() * 3 / 4 {
            let mut grown = vec![0; table.len() * 2];
            for &value in table.iter().rev().filter(|&&value| value != 0) {
                let index = slot(value, &grown);
                grown[index] = value;
            }
            table = grown;
        }
    }
    references.sort_unstable_by_key(|reference| {
        let value = key(reference);
        std::cmp::Reverse(if value == 0 {
            table.len()
        } else {
            slot(value, &table)
        })
    });
}

/// `StructureStart.placeInChunk`.
pub fn place_in_chunk<W: FeatureWorld>(
    start: &StructureStart,
    world: &mut W,
    ctx: &dyn StructureContext,
    rng: &mut FeatureRandom,
    chunk_box: &BoundingBox,
    chunk: (i32, i32),
) {
    let _coverage = crate::coverage::scope(crate::coverage::Kind::Structure, start.def().name);
    let Some(first) = start.pieces.first() else {
        return;
    };
    let bb = first.bbox();
    let c = bb.center();
    let pivot = BlockPos::new(c.x, bb.min_y, c.z);
    let world: &mut dyn FeatureWorld = world;
    for piece in &start.pieces {
        if piece.bbox().intersects(chunk_box) {
            piece.post_process(world, ctx, rng, chunk_box, chunk, pivot);
        }
    }
    super::kinds::after_place(
        start.def(),
        world,
        ctx,
        rng,
        chunk_box,
        chunk,
        &start.pieces,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::decorate::{BiomeSet, decorate_chunk};
    use crate::features::generated::{OVERWORLD_BIOMES, OVERWORLD_FEATURES, biome_index};
    use crate::features::java_blocks::states;
    use crate::features::test_world::TestWorld;
    use crate::features::{Heightmap, JavaState};
    use crate::structures::template_data::TEMPLATES_EMBEDDED;

    #[test]
    fn pinned_native_reference_sets_preserve_decoration_iteration_order() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/data/native_reference_order_1_21_11.json"
        ))
        .unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 9);
        for case in cases {
            let native: Vec<_> = case["native_order"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_i64().unwrap() as u64)
                .collect();
            let mut insertion = native.clone();
            insertion.sort_by_key(|&packed| (packed as i32, (packed >> 32) as i32));
            assert_ne!(
                insertion, native,
                "fixture must expose an ordering difference"
            );
            sort_native_reference_set(&mut insertion, |&packed| packed);
            assert_eq!(
                insertion, native,
                "{} / {}",
                case["profile"], case["capture"]
            );
        }
    }

    #[test]
    fn pinned_native_reference_set_zero_collisions_and_rehash_boundaries() {
        let capture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/data/native_structure_primitives_1_21_11.json"
        ))
        .unwrap();
        let cases = capture["result"]["reference_sets"].as_array().unwrap();
        assert_eq!(cases.len(), 9);
        for case in cases {
            let read = |name: &str| -> Vec<u64> {
                case[name]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|value| value.as_i64().unwrap() as u64)
                    .collect()
            };
            let mut insertion = read("insertion");
            let native = read("native_iteration");
            sort_native_reference_set(&mut insertion, |&packed| packed);
            assert_eq!(
                insertion,
                native,
                "native set with {} references",
                native.len()
            );
        }
    }

    /// Actual native createForNormal possibleStructureSets observations:
    /// native-column-corpus-20261027/structure-order-{dimension}-seed0.json.
    #[test]
    fn possible_sets_match_native_dimension_sources() {
        use crate::features::generated::{END_BIOMES, NETHER_BIOMES};
        let cases: [(u128, &[&str]); 3] = [
            (
                OVERWORLD_BIOMES,
                &[
                    "minecraft:ancient_cities",
                    "minecraft:buried_treasures",
                    "minecraft:desert_pyramids",
                    "minecraft:igloos",
                    "minecraft:jungle_temples",
                    "minecraft:mineshafts",
                    "minecraft:ocean_monuments",
                    "minecraft:ocean_ruins",
                    "minecraft:pillager_outposts",
                    "minecraft:ruined_portals",
                    "minecraft:shipwrecks",
                    "minecraft:strongholds",
                    "minecraft:swamp_huts",
                    "minecraft:trail_ruins",
                    "minecraft:trial_chambers",
                    "minecraft:villages",
                    "minecraft:woodland_mansions",
                ],
            ),
            (
                NETHER_BIOMES,
                &[
                    "minecraft:nether_complexes",
                    "minecraft:nether_fossils",
                    "minecraft:ruined_portals",
                ],
            ),
            (END_BIOMES, &["minecraft:end_cities"]),
        ];
        for (biomes, expected) in cases {
            let manager = StructureManager::new(biomes);
            let actual: Vec<_> = manager
                .possible_sets
                .iter()
                .map(|&index| super::super::generated::STRUCTURE_SETS[index].name)
                .collect();
            assert_eq!(actual, expected);
        }
    }

    /// applyBiomeDecoration seeds by the entire native registry's step order,
    /// not a dimension-filtered structure index. Observed by structure-order.
    #[test]
    fn structure_feature_seed_indices_keep_native_registry_order() {
        use crate::features::generated::{END_BIOMES, NETHER_BIOMES};
        for biomes in [OVERWORLD_BIOMES, NETHER_BIOMES, END_BIOMES] {
            let manager = StructureManager::new(biomes);
            let name = |step: usize, index: usize| {
                super::super::generated::STRUCTURES[manager.step_structures[step][index] as usize]
                    .name
            };
            assert_eq!(name(4, 0), "minecraft:bastion_remnant");
            assert_eq!(name(4, 2), "minecraft:end_city");
            assert_eq!(name(4, 14), "minecraft:ruined_portal_nether");
            assert_eq!(name(7, 0), "minecraft:ancient_city");
            assert_eq!(name(7, 1), "minecraft:fortress");
            assert_eq!(name(7, 2), "minecraft:nether_fossil");
        }
    }

    /// Flat plains at y 64 (top block y 63).
    struct Plains {
        seed: i64,
        biome: u8,
    }

    #[test]
    fn native_world_lifetime_retains_start_identity_beyond_former_cache_limit() {
        let manager = StructureManager::new(0);
        let ctx = Plains { seed: 0, biome: 0 };
        let first = manager.starts_in_chunk(&ctx, 0, 0);
        for x in 1..=5000 {
            manager.starts_in_chunk(&ctx, x, 0);
        }
        assert!(Arc::ptr_eq(&first, &manager.starts_in_chunk(&ctx, 0, 0)));
        assert!(
            manager.known_chunks() <= cache::CAPACITY,
            "{} cached starts",
            manager.known_chunks()
        );
    }

    /// Only the origin can start a hut, so the surrounding scans evict it reliably.
    fn swamp_hut() -> (StructureManager, Plains) {
        let ctx = Plains {
            seed: 7,
            biome: biome_index("minecraft:swamp").unwrap(),
        };
        let manager = StructureManager::new(OVERWORLD_BIOMES).placed_by(|_, set, x, z| {
            (set == "minecraft:swamp_huts" && (x, z) == (0, 0)).then(|| Placed {
                structure: "minecraft:swamp_hut",
                random: Box::new(LegacyRandom::new(1)),
                quarter_turns: 0,
                first: 0,
                biome_at_corner: false,
            })
        });
        (manager, ctx)
    }

    #[test]
    fn checkpoint_write_failure_keeps_the_live_hut_until_retry() {
        let (manager, ctx) = swamp_hut();
        let original = Arc::downgrade(&manager.starts_in_chunk(&ctx, 0, 0));
        let path = manager.cache.lock().unwrap().checkpoint_path((0, 0));
        // A directory in place of the file blocks writes even when running as root.
        std::fs::create_dir(&path).unwrap();
        for x in 1..=cache::CAPACITY as i32 {
            manager.starts_in_chunk(&ctx, x, 0);
        }
        assert!(Arc::ptr_eq(
            &original.upgrade().unwrap(),
            &manager.starts_in_chunk(&ctx, 0, 0)
        ));
        assert!(manager.known_chunks() <= cache::CAPACITY);
        std::fs::remove_dir(&path).unwrap();
        for x in 1..=cache::CAPACITY as i32 {
            manager.starts_in_chunk(&ctx, x, 1);
        }
        assert!(original.upgrade().is_none());
        assert!(path.is_file());
        assert_eq!(manager.starts_in_chunk(&plains(ctx.seed), 0, 0).len(), 1);
    }

    #[test]
    fn checkpoint_read_failure_does_not_cache_a_missing_hut() {
        let (manager, ctx) = swamp_hut();
        manager.starts_in_chunk(&ctx, 0, 0);
        for x in 1..=cache::CAPACITY as i32 {
            manager.starts_in_chunk(&ctx, x, 0);
        }
        let path = manager.cache.lock().unwrap().checkpoint_path((0, 0));
        let saved = std::fs::read(&path).unwrap();
        std::fs::write(&path, b"{").unwrap();
        assert!(manager.starts_in_chunk(&ctx, 0, 0).is_empty());
        assert!(manager.starts_in_chunk(&ctx, -1, 0).is_empty());
        std::fs::write(&path, saved).unwrap();
        assert_eq!(manager.starts_in_chunk(&plains(ctx.seed), 0, 0).len(), 1);
    }

    #[test]
    fn an_evicted_hut_keeps_its_level_and_biome_choice() {
        let (manager, ctx) = swamp_hut();
        let starts = manager.starts_in_chunk(&ctx, 0, 0);
        let before = starts[0].pieces[0].bbox();
        let mut world = TestWorld::flat(62);
        place_in_chunk(
            &starts[0],
            &mut world,
            &ctx,
            &mut FeatureRandom::new(0),
            &BoundingBox::new(0, -64, 0, 15, 319, 15),
            (0, 0),
        );
        let placed = starts[0].pieces[0].bbox();
        assert_ne!(before, placed);
        for x in 1..=5000 {
            manager.starts_in_chunk(&ctx, x, 0);
        }
        assert!(Arc::ptr_eq(&starts, &manager.starts_in_chunk(&ctx, 0, 0)));
        let old = Arc::downgrade(&starts);
        drop(starts);
        for x in 1..=5000 {
            manager.starts_in_chunk(&ctx, x, 1);
        }
        assert!(old.upgrade().is_none(), "idle geometry was retained");
        let rebuilt = manager.starts_in_chunk(&plains(ctx.seed), 0, 0);
        assert_eq!(rebuilt[0].pieces[0].bbox(), placed);
    }

    impl StructureContext for Plains {
        fn seed(&self) -> i64 {
            self.seed
        }
        fn min_y(&self) -> i32 {
            -64
        }
        fn height(&self) -> i32 {
            384
        }
        fn sea_level(&self) -> i32 {
            63
        }
        fn noise_biome(&self, _: i32, _: i32, _: i32) -> u8 {
            self.biome
        }
        fn base_height(&self, _: i32, _: i32, _: Heightmap) -> i32 {
            64
        }
        fn base_column(&self, _: i32, _: i32, out: &mut [JavaState]) {
            for (i, s) in out.iter_mut().enumerate() {
                *s = if i < 128 { states::STONE } else { states::AIR };
            }
        }
    }

    fn plains(seed: i64) -> Plains {
        Plains {
            seed,
            biome: biome_index("minecraft:plains").unwrap(),
        }
    }

    fn name(s: &StructureStart) -> &'static str {
        s.def().name
    }

    /// A rule of its own decides alone where and which structure starts.
    #[test]
    fn another_placement_takes_the_place_of_javas() {
        use crate::features::generated::NETHER_BIOMES;
        let ctx = Plains {
            seed: 12345,
            biome: biome_index("minecraft:nether_wastes").unwrap(),
        };
        let manager = StructureManager::new(NETHER_BIOMES).placed_by(|_, set, x, z| {
            (set == "minecraft:nether_complexes" && (x, z) == (3, -2)).then(|| Placed {
                structure: "minecraft:fortress",
                random: Box::new(LegacyRandom::new(1)),
                quarter_turns: 0,
                first: 0,
                biome_at_corner: false,
            })
        });
        for cx in -40..40 {
            for cz in -40..40 {
                let starts = manager.starts_in_chunk(&ctx, cx, cz);
                let names: Vec<_> = starts.iter().map(name).collect();
                let expected: &[&str] = match (cx, cz) {
                    (3, -2) => &["minecraft:fortress"],
                    _ => &[],
                };
                assert_eq!(names, expected, "({cx}, {cz})");
            }
        }
    }

    /// Over a 12x12 region grid of chunks, plains villages appear about once per
    /// 34-chunk village region and every start's chunk is its set's placement chunk.
    #[test]
    fn plains_starts_follow_placement() {
        if !TEMPLATES_EMBEDDED {
            return;
        }
        let ctx = plains(12345);
        let manager = StructureManager::new(OVERWORLD_BIOMES);
        let mut villages = 0;
        for cx in -48..48 {
            for cz in -48..48 {
                for s in manager.starts_in_chunk(&ctx, cx, cz).iter() {
                    assert!(!s.pieces.is_empty());
                    if name(s) == "minecraft:village_plains" {
                        villages += 1;
                        let set = super::super::generated::STRUCTURE_SETS
                            .iter()
                            .find(|d| d.name == "minecraft:villages")
                            .unwrap();
                        assert_eq!(set.placement.potential_chunk(ctx.seed, cx, cz), (cx, cz));
                    }
                }
            }
        }
        // 96x96 chunks / 34x34 regions: up to 9 regions fully inside.
        assert!((3..=16).contains(&villages), "{villages} villages");
    }

    /// Decorating a chunk next to a village with the structure hook writes
    /// structure blocks, deterministically.
    #[test]
    fn village_chunk_decorates_with_structures() {
        if !TEMPLATES_EMBEDDED {
            return;
        }
        let ctx = plains(12345);
        let manager = StructureManager::new(OVERWORLD_BIOMES);
        let mut found = None;
        'outer: for cx in -48..48 {
            for cz in -48..48 {
                for s in manager.starts_in_chunk(&ctx, cx, cz).iter() {
                    if name(s) == "minecraft:village_plains" {
                        found = Some((cx, cz));
                        break 'outer;
                    }
                }
            }
        }
        let (cx, cz) = found.expect("a plains village in range");
        let run = || {
            let mut w = TestWorld::flat(64);
            w.seed = ctx.seed;
            w.biome = ctx.biome;
            w.writable = Some((cx * 16 - 16, cz * 16 - 16, cx * 16 + 31, cz * 16 + 31));
            let mut set = BiomeSet::default();
            set.insert(ctx.biome);
            let mut hook = manager.decoration_hook(&ctx, cx, cz);
            decorate_chunk(&mut w, &OVERWORLD_FEATURES, cx, cz, set, &mut hook);
            w
        };
        let a = run();
        let b = run();
        assert_eq!(a.blocks, b.blocks);
        let structure_blocks = a
            .blocks
            .values()
            .filter(|s| {
                s.is(crate::features::java_blocks::blocks::OAK_PLANKS)
                    || s.is(crate::features::java_blocks::blocks::DIRT_PATH)
            })
            .count();
        assert!(structure_blocks > 0, "no village blocks in the start chunk");
    }
}
