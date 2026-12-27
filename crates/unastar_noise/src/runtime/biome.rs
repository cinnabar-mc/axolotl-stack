//! Reuse the AOT builder's stable splits with cache-friendly nodes and per-column R-tree search.

use super::parameters::{BiomeParameters, Node, Point, Span, build, quantize};
use serde::Deserialize;

const INTERNAL_BIOME: u32 = u32::MAX;

#[derive(Deserialize)]
struct Report {
    biomes: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    biome: String,
    parameters: Climate,
}
#[derive(Deserialize)]
struct Climate {
    temperature: Axis,
    humidity: Axis,
    continentalness: Axis,
    erosion: Axis,
    depth: Axis,
    weirdness: Axis,
    offset: f32,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Axis {
    Value(f32),
    Range([f32; 2]),
}

impl Axis {
    /// Quantize in float precision before building the tree.
    fn span(self) -> Result<Span, String> {
        let [a, b] = match self {
            Self::Value(v) => [v, v],
            Self::Range(pair) => pair,
        };
        if !(-2.0..=2.0).contains(&a) || !(a..=2.0).contains(&b) {
            return Err("invalid biome parameter range".into());
        }
        Ok((quantize(a), quantize(b)))
    }
}

/// Accept the original report or the importer's decimal-string projection.
fn parse(bytes: &[u8]) -> Result<BiomeParameters, String> {
    if let Ok(report) = serde_json::from_slice::<Report>(bytes) {
        let mut biomes = Vec::new();
        let mut points = Vec::new();
        for entry in report.biomes {
            let p = entry.parameters;
            let space = [
                p.temperature.span()?,
                p.humidity.span()?,
                p.continentalness.span()?,
                p.erosion.span()?,
                p.depth.span()?,
                p.weirdness.span()?,
                Axis::Value(p.offset).span()?,
            ];
            points.push(Point {
                space,
                biome: biomes.len(),
            });
            biomes.push(entry.biome);
        }
        Ok(BiomeParameters { biomes, points })
    } else {
        BiomeParameters::parse(bytes)
    }
}

pub(super) struct Tree {
    pub(super) names: Vec<String>,
    nodes: Vec<Branch>,
}

/// Compact 64-byte (single cache line) R-tree node in preorder layout.
#[repr(C)]
struct Branch {
    space: [(i32, i32); 7],
    end: u32,
    biome: u32,
}

const _: () = assert!(std::mem::size_of::<Branch>() == 64);

/// Quantize a climate coordinate to the clamped `i64` domain used by R-tree distances.
#[inline]
pub(super) fn quantize_clamped(v: f64) -> i64 {
    quantize(v as f32).clamp(-1_000_000_000, 1_000_000_000)
}

#[inline(always)]
fn axis_gap_sq(lo: i32, hi: i32, v: i64) -> i64 {
    let gap = (i64::from(lo) - v).max(v - i64::from(hi)).max(0);
    gap * gap
}

#[inline(always)]
fn distance_7(space: &[(i32, i32); 7], target: &[i64; 7]) -> i64 {
    axis_gap_sq(space[0].0, space[0].1, target[0])
        + axis_gap_sq(space[1].0, space[1].1, target[1])
        + axis_gap_sq(space[2].0, space[2].1, target[2])
        + axis_gap_sq(space[3].0, space[3].1, target[3])
        + axis_gap_sq(space[4].0, space[4].1, target[4])
        + axis_gap_sq(space[5].0, space[5].1, target[5])
        + axis_gap_sq(space[6].0, space[6].1, target[6])
}

#[inline]
fn distance_except(space: &[(i32, i32); 7], target: &[i64; 7], skip_axis: usize) -> i64 {
    let mut total = 0;
    for dim in 0..7 {
        if dim != skip_axis {
            total += axis_gap_sq(space[dim].0, space[dim].1, target[dim]);
        }
    }
    total
}

fn compact_space(space: &[Span; 7]) -> Result<[(i32, i32); 7], String> {
    let mut out = [(0i32, 0i32); 7];
    for (dst, &(a, b)) in out.iter_mut().zip(space) {
        let lo = i32::try_from(a).map_err(|_| "biome parameter out of range")?;
        let hi = i32::try_from(b).map_err(|_| "biome parameter out of range")?;
        *dst = (lo, hi);
    }
    Ok(out)
}

/// Preorder layout lets a failed bound skip the entire subtree.
fn flatten(node: Node, nodes: &mut Vec<Branch>) -> Result<(), String> {
    let at = nodes.len();
    let space = compact_space(node.space())?;
    nodes.push(Branch {
        space,
        end: 0,
        biome: INTERNAL_BIOME,
    });
    match node {
        Node::Leaf(point) => {
            nodes[at].biome =
                u32::try_from(point.biome).map_err(|_| "too many biomes in parameter table")?;
        }
        Node::Sub { children, .. } => {
            for child in children {
                flatten(child, nodes)?;
            }
        }
    }
    nodes[at].end = u32::try_from(nodes.len()).map_err(|_| "biome R-tree exceeds node limit")?;
    Ok(())
}

impl Tree {
    /// Bound the build and reject malformed points before sorting.
    pub(super) fn load(bytes: &[u8]) -> Result<Self, String> {
        let table = parse(bytes).map_err(|e| format!("Overworld biome parameters: {e}"))?;
        if !(1..=65536).contains(&table.points.len())
            || table
                .points
                .iter()
                .any(|point| point.space.iter().any(|(a, b)| a > b))
            || table.biomes.iter().any(|s| s.is_empty())
        {
            return Err("invalid Overworld biome parameters".into());
        }
        let mut nodes = Vec::new();
        flatten(
            build(table.points.into_iter().map(Node::Leaf).collect()),
            &mut nodes,
        )?;
        Ok(Self {
            names: table.biomes,
            nodes,
        })
    }

    /// Cold search at raw floating-point climate coordinates (exact preorder tie-breaking).
    pub(super) fn find(&self, climate: [f64; 6]) -> &str {
        let mut target = [0i64; 7];
        for (out, v) in target.iter_mut().zip(climate) {
            *out = quantize_clamped(v);
        }
        self.find_seeded_quantized(&target, None).1
    }

    /// Seeded search at pre-quantized 7D coordinates.
    ///
    /// Uses the previous winning leaf as an initial upper bound while strictly preserving
    /// exact preorder tie-breaking parity with an uncached cold search (`seed = None`):
    /// a tying subtree at index `i` is pruned only when `i >= winner`.
    #[inline]
    pub(super) fn find_seeded_quantized(
        &self,
        target: &[i64; 7],
        seed: Option<usize>,
    ) -> (usize, &str) {
        let (winner, best) = match seed {
            Some(idx) => (idx, distance_7(&self.nodes[idx].space, target)),
            None => (usize::MAX, i64::MAX),
        };
        self.search_from(target, winner, best)
    }

    #[inline]
    fn search_from(&self, target: &[i64; 7], mut winner: usize, mut best: i64) -> (usize, &str) {
        let mut i = 0;
        let len = self.nodes.len();
        while i < len {
            let node = &self.nodes[i];
            let d = distance_7(&node.space, target);
            if d > best || (d == best && i >= winner) {
                i = node.end as usize;
                continue;
            }
            if node.biome != INTERNAL_BIOME {
                best = d;
                winner = i;
            }
            i += 1;
        }
        let biome = self.nodes[winner].biome as usize;
        (winner, &self.names[biome])
    }

    /// Search an entire vertical quart column where 5 climate axes are constant and only
    /// `var_axis` varies with Y.
    ///
    /// Reuses the previous `qy`'s winning leaf as a search seed, caches its constant-axis
    /// distance, and short-circuits repeated values and root-clamped sky/deep bands in O(1),
    /// while preserving 100% exact tie-breaking parity with cold `Tree::find`.
    pub(super) fn find_column_1d(
        &self,
        fixed_target: [i64; 7],
        var_axis: usize,
        ys: &[i64],
        mut visit: impl FnMut(usize, &str),
    ) {
        let root_span = self.nodes[0].space[var_axis];
        let root_lo = i64::from(root_span.0);
        let root_hi = i64::from(root_span.1);
        let mut target = fixed_target;
        let mut prev_leaf: Option<usize> = None;
        let mut prev_v: i64 = 0;
        let mut prev_base_dist: i64 = i64::MAX;
        let mut prev_var_lo: i64 = 0;
        let mut prev_var_hi: i64 = 0;

        for (qy, &v) in ys.iter().enumerate() {
            if let Some(leaf) = prev_leaf {
                let same_value = v == prev_v;
                let clamped_sky = prev_v <= root_lo
                    && v <= root_lo
                    && prev_base_dist == 0
                    && prev_var_lo == root_lo;
                let clamped_deep = prev_v >= root_hi
                    && v >= root_hi
                    && prev_base_dist == 0
                    && prev_var_hi == root_hi;
                if same_value || clamped_sky || clamped_deep {
                    prev_v = v;
                    let biome = self.nodes[leaf].biome as usize;
                    visit(qy, &self.names[biome]);
                    continue;
                }
            }

            target[var_axis] = v;
            let (winner, name) = if let Some(leaf) = prev_leaf {
                let gap = (prev_var_lo - v).max(v - prev_var_hi).max(0);
                let seed_dist = prev_base_dist + gap * gap;
                self.search_from(&target, leaf, seed_dist)
            } else {
                self.search_from(&target, usize::MAX, i64::MAX)
            };

            if prev_leaf != Some(winner) {
                prev_leaf = Some(winner);
                let space = &self.nodes[winner].space;
                prev_var_lo = i64::from(space[var_axis].0);
                prev_var_hi = i64::from(space[var_axis].1);
                prev_base_dist = distance_except(space, &target, var_axis);
            }
            prev_v = v;
            visit(qy, name);
        }
    }
}
