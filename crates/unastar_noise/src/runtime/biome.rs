//! Reuse the AOT builder's stable splits and keep equal-fitness winners across a fill.

use super::parameters::{BiomeParameters, Node, Point, Span, build, quantize};
use serde::Deserialize;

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

struct Branch {
    space: [Span; 7],
    end: usize,
    biome: Option<usize>,
}

/// Preorder layout lets a failed bound skip the entire subtree.
fn flatten(node: Node, nodes: &mut Vec<Branch>) {
    let at = nodes.len();
    nodes.push(Branch {
        space: *node.space(),
        end: 0,
        biome: None,
    });
    match node {
        Node::Leaf(point) => nodes[at].biome = Some(point.biome),
        Node::Sub { children, .. } => {
            for child in children {
                flatten(child, nodes);
            }
        }
    }
    nodes[at].end = nodes.len();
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
        );
        Ok(Self {
            names: table.biomes,
            nodes,
        })
    }

    /// A cold search starts with no previous leaf.
    pub(super) fn find(&self, climate: [f64; 6], previous: &mut Option<usize>) -> &str {
        let mut target = [0; 7];
        for (out, v) in target.iter_mut().zip(climate) {
            *out = quantize(v as f32).clamp(-1_000_000_000, 1_000_000_000);
        }
        let distance = |index: usize| {
            let mut total = 0;
            for (&(lo, hi), v) in self.nodes[index].space.iter().zip(target) {
                let gap = (lo - v).max(v - hi).max(0);
                total += gap * gap;
            }
            total
        };
        let mut best = previous.map_or(i64::MAX, distance);
        let mut i = 0;
        while i < self.nodes.len() && best > 0 {
            let node = &self.nodes[i];
            let d = distance(i);
            if d >= best {
                i = node.end;
                continue;
            }
            if node.biome.is_some() {
                best = d;
                *previous = Some(i);
            }
            i += 1;
        }
        let winner = previous.expect("nonempty tree always selects a leaf");
        &self.names[self.nodes[winner].biome.expect("leaf has biome")]
    }
}
