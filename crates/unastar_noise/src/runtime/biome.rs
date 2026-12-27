//! Reuse the AOT builder's stable splits and keep equal-fitness winners across a fill.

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

/// Compact 64-byte, cache-line-aligned R-tree node in preorder layout.
#[repr(C, align(64))]
struct Branch {
    space: [(i32, i32); 7],
    end: u32,
    biome: u32,
}

const _: () = assert!(std::mem::size_of::<Branch>() == 64 && std::mem::align_of::<Branch>() == 64);

/// Quantize a climate coordinate to the clamped domain used by R-tree distances.
///
/// The clamped range `[-1_000_000_000, 1_000_000_000]` fits losslessly in `i32`.
#[inline]
pub(super) fn quantize_clamped(v: f64) -> i32 {
    quantize(v as f32).clamp(-1_000_000_000, 1_000_000_000) as i32
}

#[inline(always)]
fn axis_gap_sq(lo: i32, hi: i32, v: i32) -> i64 {
    let v = i64::from(v);
    let gap = (i64::from(lo) - v).max(v - i64::from(hi)).max(0);
    gap * gap
}

#[inline(always)]
fn distance_7(space: &[(i32, i32); 7], target: &[i32; 7]) -> i64 {
    axis_gap_sq(space[0].0, space[0].1, target[0])
        + axis_gap_sq(space[1].0, space[1].1, target[1])
        + axis_gap_sq(space[2].0, space[2].1, target[2])
        + axis_gap_sq(space[3].0, space[3].1, target[3])
        + axis_gap_sq(space[4].0, space[4].1, target[4])
        + axis_gap_sq(space[5].0, space[5].1, target[5])
        + axis_gap_sq(space[6].0, space[6].1, target[6])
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

    /// Search at raw floating-point climate coordinates, retaining `previous` on equal fitness.
    pub(super) fn find(&self, climate: [f64; 6], previous: &mut Option<usize>) -> &str {
        let mut target = [0i32; 7];
        for (out, v) in target.iter_mut().zip(climate) {
            *out = quantize_clamped(v);
        }
        self.find_quantized(&target, previous)
    }

    /// Return the biome name for an already-selected leaf node index.
    #[inline]
    pub(super) fn leaf_name(&self, leaf: usize) -> &str {
        &self.names[self.nodes[leaf].biome as usize]
    }

    /// Stateful search at pre-quantized 7D coordinates, retaining `previous` on equal fitness.
    #[inline]
    pub(super) fn find_quantized(&self, target: &[i32; 7], previous: &mut Option<usize>) -> &str {
        let mut best = match *previous {
            Some(idx) => {
                let d = distance_7(&self.nodes[idx].space, target);
                if d == 0 {
                    return self.leaf_name(idx);
                }
                d
            }
            None => i64::MAX,
        };
        let mut i = 0;
        let len = self.nodes.len();
        while i < len {
            let node = &self.nodes[i];
            let d = distance_7(&node.space, target);
            if d >= best {
                i = node.end as usize;
                continue;
            }
            if node.biome != INTERNAL_BIOME {
                best = d;
                *previous = Some(i);
                if best == 0 {
                    break;
                }
            }
            i += 1;
        }
        let winner = previous.expect("nonempty tree always selects a leaf");
        self.leaf_name(winner)
    }
}
