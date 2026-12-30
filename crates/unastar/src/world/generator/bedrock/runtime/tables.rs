//! Bind the worldgen IR to this server's block and biome registries once.

use crate::world::generator::bedrock::{BiomeSet, world::OUT_OF_BOUNDS};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;
use unastar_bedrock_codegen::blocks::{BlockPalette, IdSet, StateValue, parse_descriptor};
use unastar_bedrock_codegen::ir::{self, Biome, Feature, Obj, Scatter};
use unastar_bedrock_codegen::model::{Dimension, Model};
use unastar_bedrock_codegen::molang::Expr;
use unastar_bedrock_codegen::runtime::{self, TemplateFeature, Unbound, Version};
use unastar_bedrock_codegen::structures::Template;
use unastar_data::blocks::{ALL_BLOCKS, BlockId, StateValue as Value};
use unastar_noise::block_class;

pub(super) static CLASSES: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut flags = Vec::new();
    for b in &ALL_BLOCKS {
        let mut bits = 0;
        if b.id == BlockId::AIR.0 {
            bits |= block_class::AIR;
        }
        if b.liquid {
            bits |= block_class::FLUID;
        }
        if b.id == BlockId::WATER.0 || b.id == BlockId::FLOWING_WATER.0 {
            bits |= block_class::WATER;
        }
        if b.blocks_motion {
            bits |= block_class::BLOCKS_MOTION;
        }
        if b.tags.contains(&"leaves") {
            bits |= block_class::LEAVES;
        }
        for id in b.min_state_id..=b.max_state_id {
            let floor = crate::registry::collision::block_collision_aabbs(id).any(|aabb| {
                aabb.max.y == 1.0
                    && aabb.min.x <= 0.0
                    && aabb.min.z <= 0.0
                    && aabb.max.x >= 1.0
                    && aabb.max.z >= 1.0
            });
            flags.push(if floor {
                bits | block_class::FULL_TOP_FACE
            } else {
                bits
            });
        }
    }
    flags
});

/// Preserve the canonical ordinal of every state, including non-default permutations.
fn palette() -> anyhow::Result<BlockPalette> {
    let mut states = Vec::new();
    let mut tags = BTreeMap::new();
    for b in &ALL_BLOCKS {
        anyhow::ensure!(
            states.len() == b.min_state_id as usize,
            "non-contiguous block registry at {}",
            b.identifier
        );
        for id in b.min_state_id..=b.max_state_id {
            let mut properties = BTreeMap::new();
            for p in b.properties {
                let value = match b.state_value(id, p.name) {
                    Some(Value::Byte(v)) => StateValue::Int(v.into()),
                    Some(Value::Int(v)) => StateValue::Int(v),
                    Some(Value::Str(v)) => StateValue::Str(v.to_owned()),
                    None => anyhow::bail!("{} has no {} at {id}", b.identifier, p.name),
                };
                properties.insert(p.name.to_owned(), value);
            }
            states.push((b.identifier.to_owned(), properties));
        }
        tags.insert(
            b.identifier.to_owned(),
            b.tags.iter().map(|s| (*s).to_owned()).collect(),
        );
    }
    Ok(BlockPalette::from_parts(states, tags)?)
}

/// Only allocate words spanning the predicate's first and last states.
pub(super) struct BlockSet {
    first_word: u32,
    words: Box<[u64]>,
}

impl From<IdSet> for BlockSet {
    fn from(set: IdSet) -> Self {
        let ranges = set.ranges();
        let first_word = ranges.first().map_or(0, |r| r.start() / 64);
        let end = ranges.last().map_or(0, |r| r.end() / 64 + 1);
        let mut words = vec![0; (end - first_word) as usize];
        for id in set.iter() {
            words[(id / 64 - first_word) as usize] |= 1 << (id % 64);
        }
        Self {
            first_word,
            words: words.into_boxed_slice(),
        }
    }
}

impl BlockSet {
    /// Unknown states, including out-of-region reads, never match.
    #[inline]
    pub(super) fn contains(&self, id: u32) -> bool {
        let word = (id / 64).wrapping_sub(self.first_word);
        self.words
            .get(word as usize)
            .is_some_and(|bits| bits & (1 << (id % 64)) != 0)
    }
}

/// Predicates and surfaces use the solid flag of the enclosing block.
pub(super) fn solid(id: u32) -> bool {
    static SOLID: LazyLock<BlockSet> = LazyLock::new(|| {
        IdSet::from_ids(
            ALL_BLOCKS
                .iter()
                .filter(|b| b.solid)
                .flat_map(|b| b.min_state_id..=b.max_state_id),
        )
        .into()
    });
    SOLID.contains(id)
}

pub(super) struct Replacements {
    first: u32,
    states: Box<[u32]>,
    fallback: Option<u32>,
}

impl Replacements {
    /// Earlier rules win, including an unconditional replacement anywhere in the list.
    fn new(rules: &[(Option<IdSet>, u32)]) -> Self {
        let ranges = rules
            .iter()
            .filter_map(|(s, _)| s.as_ref())
            .flat_map(IdSet::ranges);
        let first = ranges.clone().map(|r| *r.start()).min().unwrap_or(0);
        let end = ranges.map(|r| r.end() + 1).max().unwrap_or(0);
        let mut states = vec![OUT_OF_BOUNDS; (end - first) as usize];
        let mut fallback = None;
        for (set, replacement) in rules {
            let Some(set) = set else {
                fallback = Some(*replacement);
                break;
            };
            for id in set.iter() {
                let slot = &mut states[(id - first) as usize];
                if *slot == OUT_OF_BOUNDS {
                    *slot = *replacement;
                }
            }
        }
        Self {
            first,
            states: states.into_boxed_slice(),
            fallback,
        }
    }

    /// Preserve the unconditional rule for states outside the indexed range.
    pub(super) fn get(&self, id: u32) -> Option<u32> {
        self.states
            .get(id.wrapping_sub(self.first) as usize)
            .copied()
            .filter(|&state| state != OUT_OF_BOUNDS)
            .or(self.fallback)
    }
}

pub(super) struct Tables {
    pub version: Option<Version>,
    pub digest: [u8; 32],
    pub templates: Vec<Template>,
    pub default_biomes: [u16; Dimension::ALL.len()],
    pub rules: Vec<Rule>,
    pub features: Vec<Placement>,
    biomes: Vec<Biome>,
    biome_indices: Vec<Option<usize>>,
}

pub(super) struct Rule {
    pub dimension: Dimension,
    pub biomes: BiomeSet,
    pub hash: u32,
    pub feature: usize,
    pub scatter: Scatter,
}

pub(super) enum Placement {
    Block {
        candidates: Vec<(u32, i32)>,
        replace: Option<BlockSet>,
        support: Option<BlockSet>,
    },
    Ore {
        count: i32,
        discard: f32,
        replacements: Replacements,
    },
    Template(TemplateFeature, Option<(BlockSet, bool)>),
    Scatter(Box<Scatter>, usize),
    Weighted(Vec<(usize, f32)>, bool),
    Group(Vec<usize>, Order),
    Conditional(Vec<(Option<Expr>, usize)>, EarlyOut),
    Threshold(i32, usize),
    Snap {
        range: i32,
        dy: i32,
        embed: bool,
        allowed: Option<BlockSet>,
        child: usize,
    },
    Unavailable,
}

#[derive(PartialEq, Eq)]
pub(super) enum EarlyOut {
    None,
    ConditionSuccess,
    PlacementSuccess,
}

#[derive(PartialEq, Eq)]
pub(super) enum Order {
    All,
    Sequence,
    FirstSuccess,
    FirstFailure,
}

/// Resolve the packs of the install at `path` as far as that needs no installed base data.
pub(in crate::world::generator) fn read_packs(path: &Path) -> Result<Unbound, String> {
    let packs = || Ok::<_, anyhow::Error>(runtime::read(path, palette()?)?);
    packs().map_err(|e| e.to_string())
}

/// Keep only shapes used by placement, sharing one index across features.
fn bound_templates(
    source: Vec<Template>,
    features: &mut [Placement],
) -> anyhow::Result<Vec<Template>> {
    let mut indices = BTreeMap::new();
    for feature in features.iter() {
        if let Placement::Template(t, _) = feature {
            indices.insert(usize::from(t.template), 0);
        }
    }
    let mut templates = Vec::with_capacity(indices.len());
    for (i, shape) in source.into_iter().enumerate() {
        if let Some(index) = indices.get_mut(&i) {
            *index = u16::try_from(templates.len())?;
            templates.push(shape);
        }
    }
    for feature in features {
        if let Placement::Template(t, _) = feature {
            t.template = indices[&usize::from(t.template)];
        }
    }
    Ok(templates)
}

impl Tables {
    /// Store typed operations and numeric targets. Chunk workers never traverse JSON.
    pub(super) fn bind(packs: Unbound) -> anyhow::Result<Self> {
        let ids = unastar_data::biomes::iter()
            .map(|b| Ok((b.identifier.clone(), u16::try_from(b.id)?)))
            .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
        let data = packs.bind(&ids)?;
        let m = &data.model;
        let mut biome_indices = Vec::new();
        for (index, biome) in m.biomes.iter().enumerate() {
            let id = usize::from(biome.id);
            if id >= biome_indices.len() {
                biome_indices.resize(id + 1, None);
            }
            biome_indices[id] = Some(index);
        }
        let indices: HashMap<_, _> = m
            .features
            .keys()
            .enumerate()
            .map(|(i, k)| (k.as_str(), i))
            .collect();
        let lookup = |key: &str| indices.get(key).copied().unwrap_or(indices.len());
        let mut features = Vec::with_capacity(indices.len() + 1);
        let mut unsupported = BTreeMap::new();
        for feature in m.features.values() {
            let op = bind(m, feature, &lookup)?;
            if matches!(op, Placement::Unavailable) {
                *unsupported.entry(&feature.kind).or_insert(0usize) += 1;
            }
            features.push(op);
        }
        features.push(Placement::Unavailable);
        let mut rules = Vec::new();
        let mut unavailable = 0;
        let mut default_biomes = [0; Dimension::ALL.len()];
        for dimension in Dimension::ALL {
            let fallback = m.biomes_in(dimension).next().unwrap_or(&m.biomes[0]);
            default_biomes[dimension as usize] = m
                .biomes_in(dimension)
                .find(|b| b.id == crate::world::chunk::DEFAULT_BIOME_ID as u16)
                .unwrap_or(fallback)
                .id;
            let mut active = m.active_rules_in(dimension);
            active.sort_by_key(|r| r.pass);
            for r in active {
                let feature = lookup(&r.places_feature);
                if matches!(features[feature], Placement::Unavailable) {
                    unavailable += 1;
                    continue;
                }
                let mut mask = BiomeSet::default();
                for b in m.biomes_in(dimension) {
                    if r.biome_filter.as_ref().is_none_or(|f| f.matches(&b.tags)) {
                        anyhow::ensure!(b.id < 256, "biome {} outside the rule mask", b.identifier);
                        mask.insert(b.id);
                    }
                }
                rules.push(Rule {
                    dimension,
                    biomes: mask,
                    hash: runtime::rule_hash(&r.identifier),
                    feature,
                    scatter: r.scatter.clone(),
                });
            }
        }
        if !unsupported.is_empty() || unavailable > 0 || !data.unbound_biomes.is_empty() {
            tracing::warn!(?unsupported, skipped_rules=unavailable, unbound_biomes=?data.unbound_biomes.iter().map(|b| &b.identifier).collect::<Vec<_>>(),"BDS definitions without runtime bindings");
        }
        let templates = bound_templates(data.model.structures.templates, &mut features)?;
        tracing::info!(
            version = ?data.version,
            biomes = data.model.biomes.len(),
            rules = rules.len(),
            features = data.model.features.len(),
            templates = templates.len(),
            "Loaded BDS world generation"
        );
        Ok(Self {
            version: data.version,
            digest: data.digest,
            templates,
            biomes: data.model.biomes,
            default_biomes,
            biome_indices,
            features,
            rules,
        })
    }

    /// The biome from the winning pack, if the server can address it.
    pub(super) fn biome(&self, id: u16) -> Option<&Biome> {
        self.biome_indices
            .get(usize::from(id))?
            .map(|i| &self.biomes[i])
    }
}

/// Compile composition edges to indices and block predicates to bitsets.
fn bind(
    m: &Model,
    feature: &Feature,
    lookup: &impl Fn(&str) -> usize,
) -> anyhow::Result<Placement> {
    let origin = feature.source.as_str();
    let o = Obj::new(origin, &feature.body)?;
    let palette = &m.palette;
    let set = |v: &serde_json::Value| ir::block_set(palette, origin, v).map(BlockSet::from);
    Ok(match feature.kind.as_str() {
        "minecraft:structure_template_feature" => {
            let mut template = runtime::template_feature(m, &o)?;
            let intersection = template
                .intersection
                .take()
                .map(|(set, motion)| (set.into(), motion));
            Placement::Template(template, intersection)
        }
        "minecraft:single_block_feature" => {
            let candidates = match o.req("places_block")? {
                serde_json::Value::Array(items) => {
                    let mut total = 0i32;
                    let mut choices = Vec::new();
                    for item in items {
                        let e = Obj::new(origin, item)?;
                        let weight = e.i32("weight")?;
                        anyhow::ensure!(weight > 0, "{origin}: invalid block weight");
                        total = total
                            .checked_add(weight)
                            .ok_or_else(|| anyhow::anyhow!("{origin}: weights overflow"))?;
                        choices.push((ir::block(palette, origin, e.req("block")?)?, total));
                    }
                    anyhow::ensure!(!choices.is_empty(), "{origin}: empty block choices");
                    choices
                }
                value => {
                    let block = parse_descriptor(origin, value)?;
                    if !palette.has_block(&block.name) {
                        return Ok(Placement::Unavailable);
                    }
                    vec![(palette.resolve(origin, &block)?, 1)]
                }
            };
            let support = o
                .opt("may_attach_to")
                .and_then(|a| a.get("bottom"))
                .map(set)
                .transpose()?;
            if o.bool_or("enforce_survivability_rules", false)?
                || o.bool_or("enforce_placement_rules", false)?
                || o.bool_or("randomize_rotation", false)?
                || o.opt("may_not_attach_to").is_some()
                || o.opt("may_attach_to").is_some_and(|a| {
                    a.as_object().is_none_or(|m| {
                        m.keys()
                            .any(|k| !matches!(k.as_str(), "bottom" | "auto_rotate"))
                    })
                })
            {
                return Ok(Placement::Unavailable);
            }
            Placement::Block {
                candidates,
                replace: o.opt("may_replace").map(set).transpose()?,
                support,
            }
        }
        "minecraft:ore_feature" => {
            let count = o.i32("count")?;
            anyhow::ensure!((1..=256).contains(&count), "{origin}: invalid vein size");
            let discard = o.f32_or("discard_chance_on_air_exposure", 0.)?;
            anyhow::ensure!(
                (0.0..=1.0).contains(&discard),
                "{origin}: invalid discard chance"
            );
            let mut replacements = Vec::new();
            for item in o.array("replace_rules")? {
                let r = Obj::new(origin, item)?;
                replacements.push((
                    r.opt("may_replace")
                        .map(|v| ir::block_set(palette, origin, v))
                        .transpose()?,
                    ir::block(palette, origin, r.req("places_block")?)?,
                ));
            }
            anyhow::ensure!(!replacements.is_empty(), "{origin}: empty ore replacements");
            Placement::Ore {
                count,
                discard,
                replacements: Replacements::new(&replacements),
            }
        }
        "minecraft:scatter_feature" => {
            let d = Obj::new(origin, o.opt("distribution").unwrap_or(&feature.body))?;
            Placement::Scatter(
                Box::new(Scatter::from_pack(&d)?),
                lookup(o.str("places_feature")?),
            )
        }
        "minecraft:aggregate_feature" | "minecraft:sequence_feature" => {
            let order = if feature.kind == "minecraft:sequence_feature" {
                Order::Sequence
            } else {
                match o.str_or("early_out", "none")? {
                    "none" => Order::All,
                    "first_failure" => Order::FirstFailure,
                    "first_success" => Order::FirstSuccess,
                    other => anyhow::bail!("{origin}: unknown early_out {other}"),
                }
            };
            let mut children = Vec::new();
            for item in o.array("features")? {
                children.push(lookup(item.as_str().ok_or_else(|| {
                    anyhow::anyhow!("{origin}: expected a feature name")
                })?));
            }
            anyhow::ensure!(!children.is_empty(), "{origin}: empty feature list");
            Placement::Group(children, order)
        }
        "minecraft:weighted_random_feature" => {
            let mut total = 0.;
            let mut integral = true;
            let mut choices = Vec::new();
            for item in o.array("features")? {
                let Some([id, w]) = item.as_array().map(Vec::as_slice) else {
                    anyhow::bail!("{origin}: invalid feature weight")
                };
                let weight = ir::num(origin, "weight", w)?;
                integral &= weight.fract() == 0.;
                total += weight;
                anyhow::ensure!(
                    weight >= 0. && total.is_finite(),
                    "{origin}: invalid weight"
                );
                choices.push((
                    lookup(
                        id.as_str()
                            .ok_or_else(|| anyhow::anyhow!("{origin}: invalid feature name"))?,
                    ),
                    total,
                ));
            }
            anyhow::ensure!(total > 0., "{origin}: no weighted features");
            Placement::Weighted(choices, integral)
        }
        "minecraft:conditional_list" => {
            let early_out = match o.str_or("early_out_scheme", "none")? {
                "none" => EarlyOut::None,
                "condition_success" => EarlyOut::ConditionSuccess,
                "placement_success" => EarlyOut::PlacementSuccess,
                value => anyhow::bail!("{origin}: unknown early_out_scheme {value:?}"),
            };
            let mut items = Vec::new();
            for item in o.array("conditional_features")? {
                let child = Obj::new(origin, item)?;
                items.push((
                    child
                        .opt("condition")
                        .map(|v| ir::expr(origin, v))
                        .transpose()?,
                    lookup(child.str("places_feature")?),
                ));
            }
            Placement::Conditional(items, early_out)
        }
        "minecraft:surface_relative_threshold_feature" => Placement::Threshold(
            o.i32("minimum_distance_below_surface")?,
            lookup(o.str("feature_to_place")?),
        ),
        "minecraft:snap_to_surface_feature" => {
            let dy = match o.str("surface")? {
                "floor" => -1,
                "ceiling" => 1,
                _ => return Ok(Placement::Unavailable),
            };
            if !o.bool_or("allow_air_placement", true)?
                || o.bool_or("allow_underwater_placement", false)?
            {
                return Ok(Placement::Unavailable);
            }
            let range = if o.opt("vertical_search_range").is_some() {
                o.i32("vertical_search_range")?
            } else {
                o.i32("search_range")?
            };
            anyhow::ensure!(range >= 0, "{origin}: negative search range");
            Placement::Snap {
                range,
                dy,
                embed: o.bool_or("embed_in_surface", false)?,
                allowed: o.opt("allowed_surface_blocks").map(set).transpose()?,
                child: lookup(o.str("feature_to_snap")?),
            }
        }
        _ => Placement::Unavailable,
    })
}

#[test]
fn compiled_predicates_match_ranges_and_first_ore_replacement() {
    let rules = [
        (Some(IdSet::from_ids([63, 64, 65, 130])), 8),
        (Some(IdSet::from_ids([64, 66, 128])), 9),
        (None, 10),
        (Some(IdSet::from_ids([129])), 11),
    ];
    for prefix in 1..=rules.len() {
        let rules = &rules[..prefix];
        let replacements = Replacements::new(rules);
        let sets: Vec<_> = rules
            .iter()
            .filter_map(|(set, _)| set.as_ref())
            .map(|s| (s, BlockSet::from(s.clone())))
            .collect();
        for id in (0..=140).chain([OUT_OF_BOUNDS]) {
            for (set, compiled) in &sets {
                assert_eq!(compiled.contains(id), set.contains(id));
            }
            let expected = rules
                .iter()
                .find(|(set, _)| set.as_ref().is_none_or(|s| s.contains(id)))
                .map(|&(_, state)| state);
            assert_eq!(replacements.get(id), expected);
        }
    }
    assert!(!BlockSet::from(IdSet::default()).contains(0));
}
