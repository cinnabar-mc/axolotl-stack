//! Compilation of the typed spawn rules into [`SpawnEntry`]s and per-biome
//! candidate pools.
//!
//! Every `conditions[]` element of a spawn rule file is one entry with its
//! own weight. An entry is in a biome's pool when its `biome_filter` accepts
//! the biome's tags; the spawn cycle draws from the pool among the entries
//! whose conditions the spawn position meets. Entries fall in three groups:
//!
//! - **spawnable**: every condition is implemented and at least one of the
//!   mobs the entry spawns (its own mob and its `permute_type` targets) can
//!   be built and has a modelled native spawn check;
//! - **blocked**: none of its mobs can spawn, so when it is drawn nothing spawns. It
//!   keeps its share of the weighted draw, as the phantom's rule must, whose mobs come
//!   another way ([`super::insomnia`]). Only a broken rule of a pack
//!   ([`SpawnEntry::broken`]) is in no biome's pool, where it would take the draws of
//!   all others;
//! - **unsupported**: a condition cannot be evaluated, so the entry is left
//!   out of every pool.
//!
//! A spawnable entry may still have targets that cannot spawn: such a
//! target keeps its permutation weight, and a herd member drawn as it
//! spawns nothing.
//!
//! An entry with a `delay_filter` (the pillager patrols) is in no pool either:
//! it has a clock of its own ([`super::delayed`]).
//!
//! Blocked entries, blocked targets and unsupported entries carry their
//! reason and are logged once when the rules are installed.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use unastar_data::spawn_rules::{SpawnRuleFile, body};
use unastar_rules::filter::{
    BuiltinTest, Fact, Filter, FilterContext, FilterRegistry, FilterTest, Subject,
};

use super::spawn_check::NativeSpawnBlocks;
use crate::entity::mob::constants::{
    DEFAULT_SPAWN_DISTANCE_MAX, DEFAULT_SPAWN_DISTANCE_MIN, DEFAULT_SPAWN_WEIGHT,
    LEGACY_BLOCK_NAMES, SNOW_TEMPERATURE, SPAWN_DISTANCE_CAP, TICKS_PER_SECOND,
};
use crate::entity::mob::native::SpawnClass;
use crate::entity::mob::{ActorReference, MobRegistry};
use crate::registry::BlockRegistry;
use crate::world::rules::Difficulty;

/// A `population_control` category with a population cap. The order is the
/// index into the cap tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Animal,
    Monster,
    WaterAnimal,
    Villager,
    Ambient,
    Cat,
    Pillager,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Self::Animal,
        Self::Monster,
        Self::WaterAnimal,
        Self::Villager,
        Self::Ambient,
        Self::Cat,
        Self::Pillager,
    ];

    /// The category a `population_control` names (case-insensitive). Other
    /// names have no cap: such mobs are never counted and never spawn.
    pub fn from_population_control(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "animal" => Self::Animal,
            "monster" => Self::Monster,
            "water_animal" => Self::WaterAnimal,
            "villager" => Self::Villager,
            "ambient" => Self::Ambient,
            "cat" => Self::Cat,
            "pillager" => Self::Pillager,
            _ => return None,
        })
    }

    /// The category a definition's `spawn_category` stands for. The names are
    /// not those of `population_control`; `misc` has no cap.
    fn from_spawn_category(name: &str) -> Option<Self> {
        Some(match name {
            "creature" => Self::Animal,
            "monster" => Self::Monster,
            "water_creature" | "underground_water_creature" | "water_ambient" | "axolotls" => {
                Self::WaterAnimal
            }
            "ambient" => Self::Ambient,
            _ => return None,
        })
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// `difficulty_filter` bounds as the world difficulty they compare with.
fn difficulty(value: body::SpawnDifficultyLegacy) -> Difficulty {
    match value {
        body::SpawnDifficultyLegacy::Peaceful => Difficulty::Peaceful,
        body::SpawnDifficultyLegacy::Easy => Difficulty::Easy,
        body::SpawnDifficultyLegacy::Normal => Difficulty::Normal,
        body::SpawnDifficultyLegacy::Hard => Difficulty::Hard,
    }
}

/// One `minecraft:herd` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Herd {
    pub min_size: i32,
    pub max_size: i32,
    /// Fired on every herd member from index `event_skip_count` on.
    pub event: Option<String>,
    pub event_skip_count: usize,
    /// Fired on the first `initial_event_count` members.
    pub initial_event: Option<String>,
    pub initial_event_count: usize,
}

impl Herd {
    /// The herd used when a condition authors none.
    pub const SINGLE: Herd = Herd {
        min_size: 1,
        max_size: 1,
        event: None,
        event_skip_count: 0,
        initial_event: None,
        initial_event_count: 0,
    };
}

/// One `minecraft:permute_type` entry: herd members beyond the guaranteed
/// ones become `entity_type` (or the rule's own mob when it is `None`) with
/// probability `weight / Σ weight`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permutation {
    pub weight: u32,
    pub min_guaranteed: u32,
    pub entity_type: Option<Arc<str>>,
    /// What `entity_type` spawns (unused when `entity_type` is `None`).
    pub target: SpawnTarget,
}

/// A mob a spawn entry spawns: the rule's own mob or a `permute_type`
/// target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnTarget {
    Mob {
        actor: Arc<str>,
        /// The archetype's native natural-spawn check.
        class: SpawnClass,
        /// The wither effect cannot affect the archetype's native class.
        immune_to_wither: bool,
        /// The event it spawns with instead of `minecraft:entity_spawned`.
        event: Option<Arc<str>>,
    },
    /// The target cannot spawn, and why; a herd member drawn as it spawns
    /// nothing.
    Blocked(String),
}

impl SpawnTarget {
    pub(super) fn resolve(name: &str, mobs: &MobRegistry) -> Self {
        let reference = name.parse::<ActorReference>().ok();
        let Some(ActorReference { identifier, event }) = reference else {
            return Self::Blocked(format!("{name} names no actor"));
        };
        let Some(archetype) = mobs.get(&identifier) else {
            return Self::Blocked(match mobs.unsupported_reason(&identifier) {
                Some(reason) => format!("{name} is not supported yet: {reason}"),
                None => format!("{name} is not a mob definition"),
            });
        };
        if let Some(event) = &event
            && archetype.events.event(event).is_none()
        {
            return Self::Blocked(format!("{name}: there is no such event"));
        }
        let native = archetype.native;
        // A pack's mob without a vanilla class has no check of its own: only its
        // rule asks for anything (provisional).
        let without_class = archetype.actor_type.is_none().then_some(SpawnClass::Mob);
        match native.spawn_class.or(without_class) {
            Some(class) => Self::Mob {
                actor: Arc::clone(&archetype.identifier),
                class,
                immune_to_wither: native.immune_to_wither,
                event,
            },
            None => Self::Blocked(format!(
                "the native spawn check of {name}'s class {} is not modelled",
                archetype
                    .actor_type
                    .map_or("of its own", |class| class.name())
            )),
        }
    }

    pub fn blocked(&self) -> Option<&str> {
        match self {
            Self::Mob { .. } => None,
            Self::Blocked(reason) => Some(reason),
        }
    }
}

/// `minecraft:delay_filter`: when the entry's clock rings, and the chance in
/// percent that something spawns then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delay {
    /// Ticks between two attempts, at least and at most.
    pub ticks: (u32, u32),
    pub chance: u32,
}

/// `minecraft:player_in_village_filter`: a player within `tolerance` blocks of a
/// village keeps the entry `distance` away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InVillage {
    pub distance: i32,
    pub tolerance: i32,
}

/// Block runtime-id ranges a block descriptor matches.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BlockSet {
    ranges: Vec<(u32, u32)>,
    names: Vec<String>,
}

impl BlockSet {
    /// The blocks `names` name; a name no block has never matches.
    pub fn named(blocks: &BlockRegistry, names: &[&str]) -> Self {
        let mut set = Self::default();
        for &name in names {
            if let Some(entry) = blocks.get_by_name(name) {
                set.ranges.push((entry.min_state_id, entry.max_state_id));
            }
            set.names.push(name.to_owned());
        }
        set
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn contains(&self, runtime_id: u32) -> bool {
        self.ranges
            .iter()
            .any(|&(min, max)| (min..=max).contains(&runtime_id))
    }
}

/// A compiled spawn condition.
#[derive(Debug, Clone)]
pub struct SpawnEntry {
    /// The spawn rule's `description.identifier`.
    pub identifier: Arc<str>,
    /// Pack entry and condition index, for reports.
    pub source: String,
    pub category: Option<Category>,
    pub weight: u32,
    /// `minecraft:weight.rarity`: a drawn entry spawns 1 in `rarity` times.
    pub rarity: u32,
    pub herds: Vec<Herd>,
    pub surface: bool,
    pub underground: bool,
    pub underwater: bool,
    pub lava: bool,
    /// Not in a bubble column (`disallow_spawns_in_bubble`).
    pub avoids_bubbles: bool,
    pub brightness: (i32, i32),
    /// `adjust_for_weather`: the brightness is judged under a rainy sky.
    pub adjust_for_weather: bool,
    pub height: (i32, i32),
    pub difficulty: (Difficulty, Difficulty),
    pub distance: (i32, i32),
    /// World age bounds in seconds.
    pub world_age: (u64, u64),
    /// `minecraft:density_limit` (surface, underground); negative is no limit.
    pub density: [i32; 2],
    pub on_blocks: BlockSet,
    pub prevented_blocks: BlockSet,
    pub above_blocks: Option<(BlockSet, i32)>,
    pub permutations: Vec<Permutation>,
    pub persistent: bool,
    /// `minecraft:spawn_event`: fired on every member after the herd's own
    /// events (the stray's turns one in five back into a skeleton).
    /// Provisional: that it comes on top of `minecraft:entity_spawned`,
    /// without which a stray would have no bow attack.
    pub spawn_event: Option<String>,
    pub delay: Option<Delay>,
    /// `minecraft:mob_event_filter`: the `/mobevent` switch that must be on.
    pub mob_event: Option<Arc<str>>,
    pub in_village: Option<InVillage>,
    /// What the rule's own mob spawns as (permutations without an
    /// `entity_type`, or every member when there are no permutations).
    pub own: SpawnTarget,
    /// Why a drawn entry spawns nothing: none of its targets can spawn
    /// (see the module docs).
    pub blocked: Option<String>,
    /// It is blocked because it says nothing that could be: it names no category, or an
    /// entity nobody defines. No vanilla rule does.
    pub broken: bool,
}

impl SpawnEntry {
    /// What a herd member drawn as `permutation` spawns as.
    pub fn target<'a>(&'a self, permutation: &'a Permutation) -> &'a SpawnTarget {
        if permutation.entity_type.is_some() {
            &permutation.target
        } else {
            &self.own
        }
    }
}

/// A spawn rule condition left out of every pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedEntry {
    pub identifier: String,
    pub source: String,
    pub reason: String,
}

/// The compiled natural spawn rules.
#[derive(bevy_ecs::prelude::Resource, Debug, Clone, Default)]
pub struct NaturalSpawnRules {
    pub entries: Vec<SpawnEntry>,
    /// Bedrock biome id → indices into `entries`, in rule order.
    pub pools: HashMap<u32, Vec<usize>>,
    /// The entries with a clock of their own (indices into `entries`) and the
    /// biomes each spawns in.
    pub delayed: Vec<(usize, HashSet<u32>)>,
    /// Mob type → population category (from its spawn rule, from the rule
    /// whose `permute_type` spawns it, or from its definition).
    pub categories: HashMap<Arc<str>, Category>,
    pub unsupported: Vec<UnsupportedEntry>,
    /// The blocks the native spawn checks test.
    pub native_blocks: NativeSpawnBlocks,
    /// What spawns inside each structure, by its name.
    pub structures: HashMap<Arc<str>, Vec<SpawnEntry>>,
}

/// Why a condition cannot be compiled.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    #[error("{0} is not implemented")]
    Unimplemented(&'static str),
    #[error("biome filter: {0}")]
    BiomeFilterParse(#[from] unastar_rules::ParseError),
    #[error("biome filter: {0:?}")]
    BiomeFilterDiagnostics(Vec<unastar_rules::Diagnostic>),
    #[error("biome filter: test {0} is not implemented")]
    BiomeFilterTest(String),
}

/// The most a weight, a rarity and the seconds of a delay are, and the largest herd
/// (ours; vanilla ends at 240, 3, 660 and 8).
const MAX_WEIGHT: u32 = 1_000_000;
const MAX_HERD: i32 = 100;

/// The weights together, as [`super::cycle::random_int`] takes them.
pub(super) fn total_weight(weights: impl Iterator<Item = u32>) -> i32 {
    let total = weights.fold(0, u32::saturating_add);
    i32::try_from(total).unwrap_or(i32::MAX)
}

impl NaturalSpawnRules {
    /// Compile `files` against the mob and block registries.
    pub fn compile(files: &[SpawnRuleFile], mobs: &MobRegistry, blocks: &BlockRegistry) -> Self {
        let mut rules = Self {
            native_blocks: NativeSpawnBlocks::resolve(blocks),
            ..Self::default()
        };
        let mut filters = Vec::new();
        for file in files {
            let identifier: Arc<str> = Arc::from(file.identifier());
            let category = Category::from_population_control(
                &file.document.spawn_rules.description.population_control,
            );
            if let Some(category) = category
                && mobs.get(&identifier).is_some()
            {
                rules.categories.insert(Arc::clone(&identifier), category);
            }
            for (index, condition) in file.document.spawn_rules.conditions.iter().enumerate() {
                let source = format!("{}#{index}", file.source);
                match compile_entry(&identifier, &source, category, condition, mobs, blocks) {
                    Ok((mut entry, filter)) => {
                        if category.is_none() {
                            entry.blocked = Some(format!(
                                "population_control {:?} is none of animal, monster, water_animal, villager, ambient, cat and pillager",
                                file.document.spawn_rules.description.population_control
                            ));
                        }
                        let is_known = mobs.get(&identifier).is_some()
                            || mobs.unsupported_reason(&identifier).is_some();
                        entry.broken = category.is_none() || (entry.blocked.is_some() && !is_known);
                        rules.entries.push(entry);
                        filters.push(filter);
                    }
                    Err(error) => rules.unsupported.push(UnsupportedEntry {
                        identifier: identifier.to_string(),
                        source,
                        reason: error.to_string(),
                    }),
                }
            }
        }
        // A permutation target without a spawn rule of its own (the zombie
        // villager, a zombie herd member) counts in the census of the rule
        // that spawns it.
        for entry in &rules.entries {
            let Some(category) = entry.category else {
                continue;
            };
            for permutation in &entry.permutations {
                if let SpawnTarget::Mob { actor, .. } = &permutation.target {
                    rules
                        .categories
                        .entry(Arc::clone(actor))
                        .or_insert(category);
                }
            }
        }
        // A mob no rule spawns (the zombie nautilus a drowned brings) counts by
        // the `spawn_category` of its definition. Provisional: which cap BDS
        // counts such a mob toward is not measured.
        for identifier in mobs.identifiers() {
            let category = mobs
                .get(identifier)
                .and_then(|mob| mob.source.description.spawn_category.as_deref())
                .and_then(Category::from_spawn_category);
            if let Some(category) = category {
                rules
                    .categories
                    .entry(Arc::from(identifier))
                    .or_insert(category);
            }
        }
        rules.delayed = (0..rules.entries.len())
            .filter(|&index| rules.entries[index].delay.is_some())
            .map(|index| (index, HashSet::new()))
            .collect();
        for biome in unastar_data::biomes::iter() {
            let facts = BiomeFacts(biome);
            let mut pool: Vec<usize> = filters
                .iter()
                .enumerate()
                .filter(|(_, filter)| filter.as_ref().is_none_or(|f| f.evaluate(&facts)))
                .map(|(index, _)| index)
                .collect();
            for (index, biomes) in &mut rules.delayed {
                if pool.contains(index) {
                    biomes.insert(biome.id);
                }
            }
            pool.retain(|&index| {
                let entry = &rules.entries[index];
                entry.delay.is_none() && !entry.broken
            });
            if !pool.is_empty() {
                rules.pools.insert(biome.id, pool);
            }
        }
        rules
    }

    /// Adds what spawns inside structures. No biome draws these entries.
    pub fn add_structures<'a>(
        &mut self,
        structures: impl IntoIterator<Item = (&'a String, &'a Vec<SpawnRuleFile>)>,
        mobs: &MobRegistry,
        blocks: &BlockRegistry,
    ) {
        for (structure, files) in structures {
            let mut rules = Self::compile(files, mobs, blocks);
            self.unsupported.append(&mut rules.unsupported);
            self.structures
                .insert(Arc::from(structure.as_str()), rules.entries);
        }
    }

    /// The population category of a mob type.
    pub fn category(&self, actor: &str) -> Option<Category> {
        self.categories.get(actor).copied()
    }

    /// Entries that can spawn a mob.
    pub fn spawnable(&self) -> impl Iterator<Item = &SpawnEntry> {
        self.entries.iter().filter(|entry| entry.blocked.is_none())
    }
}

/// A biome as the filter context of a `biome_filter`.
struct BiomeFacts<'a>(&'a unastar_data::biomes::BiomeData);

impl FilterContext for BiomeFacts<'_> {
    fn fact(&self, _subject: Subject, test: &FilterTest) -> Option<Fact> {
        match test.builtin()? {
            BuiltinTest::HasBiomeTag => {
                let want = test.value.as_str()?;
                Some(Fact::Matches(self.0.tags.iter().any(|tag| tag == want)))
            }
            // Provisional: decided by the biome alone, as for a mob.
            BuiltinTest::IsSnowCovered => Some(Fact::Bool(
                self.0.climate.as_ref()?.temperature < SNOW_TEMPERATURE,
            )),
            _ => None,
        }
    }
}

fn compile_entry(
    identifier: &Arc<str>,
    source: &str,
    category: Option<Category>,
    condition: &body::SpawnBiomeConditions,
    mobs: &MobRegistry,
    blocks: &BlockRegistry,
) -> Result<(SpawnEntry, Option<Filter>), RuleError> {
    if condition.is_experimental.is_some() {
        return Err(RuleError::Unimplemented(
            "minecraft:is_experimental (experimental gameplay is off, the condition never applies)",
        ));
    }
    let delay = condition.delay_filter.as_ref().map(|delay| {
        let ticks = |seconds: i32| {
            let seconds = u32::try_from(seconds).unwrap_or(0).min(MAX_WEIGHT);
            seconds * TICKS_PER_SECOND as u32
        };
        let least = ticks(delay.min);
        Delay {
            ticks: (least, ticks(delay.max).max(least)),
            chance: u32::try_from(delay.spawn_chance).unwrap_or(0),
        }
    });
    // Only entries with a clock of their own ask for these.
    for (present, name) in [
        (
            delay.is_none() && condition.mob_event_filter.is_some(),
            "minecraft:mob_event_filter",
        ),
        (
            delay.is_none() && condition.player_in_village_filter.is_some(),
            "minecraft:player_in_village_filter",
        ),
    ] {
        if present {
            return Err(RuleError::Unimplemented(name));
        }
    }
    let filter = condition
        .biome_filter
        .as_ref()
        .map(compile_biome_filter)
        .transpose()?;
    let weight = condition.weight.as_ref();
    let herds = match &condition.herd {
        body::SpawnBiomeConditionsHerd::List(list) => list.iter().map(herd).collect(),
        body::SpawnBiomeConditionsHerd::SpawnHerd(one) => vec![herd(one)],
    };
    let permutations = match &condition.permute_type {
        body::SpawnBiomeConditionsPermuteType::List(list) => {
            list.iter().map(|p| permutation(p, mobs)).collect()
        }
        body::SpawnBiomeConditionsPermuteType::SpawnPermuteType(one) => {
            vec![permutation(one, mobs)]
        }
    };
    let on_blocks = block_set(blocks, on_block_list(&condition.spawns_on_block_filter))?;
    let prevented_blocks = block_set(
        blocks,
        prevented_block_list(&condition.spawns_on_block_prevented_filter),
    )?;
    let above = &condition.spawns_above_block_filter;
    let above_set = block_set(
        blocks,
        match &above.blocks {
            body::SpawnSpawnAboveBlockFilterBlocks::List(list) => list.iter().collect(),
            body::SpawnSpawnAboveBlockFilterBlocks::BlockDescriptor(one) => vec![one],
        },
    )?;
    let distance = condition.distance_filter.as_ref().map_or(
        (DEFAULT_SPAWN_DISTANCE_MIN, DEFAULT_SPAWN_DISTANCE_MAX),
        |d| (d.min.max(0), d.max.min(SPAWN_DISTANCE_CAP)),
    );
    let world_age = condition
        .world_age_filter
        .as_ref()
        .map_or((0, u64::MAX), |age| {
            (
                u64::try_from(age.min).unwrap_or(0),
                u64::try_from(age.max).unwrap_or(u64::MAX),
            )
        });
    let mut entry = SpawnEntry {
        identifier: Arc::clone(identifier),
        source: source.to_owned(),
        category,
        weight: weight.map_or(DEFAULT_SPAWN_WEIGHT, |w| {
            u32::try_from(w.default).unwrap_or(0).min(MAX_WEIGHT)
        }),
        rarity: weight.map_or(0, |w| u32::try_from(w.rarity).unwrap_or(0).min(MAX_WEIGHT)),
        herds,
        surface: condition.spawns_on_surface.is_some(),
        underground: condition.spawns_underground.is_some(),
        underwater: condition.spawns_underwater.is_some(),
        lava: condition.spawns_lava.is_some(),
        avoids_bubbles: condition.disallow_spawns_in_bubble.is_some(),
        brightness: condition
            .brightness_filter
            .as_ref()
            .map_or((0, 15), |b| (b.min, b.max)),
        adjust_for_weather: condition
            .brightness_filter
            .as_ref()
            .is_some_and(|b| b.adjust_for_weather),
        height: condition
            .height_filter
            .as_ref()
            .map_or((i32::MIN, i32::MAX), |h| (h.min, h.max)),
        difficulty: condition
            .difficulty_filter
            .as_ref()
            .map_or((Difficulty::Peaceful, Difficulty::Hard), |d| {
                (difficulty(d.min), difficulty(d.max))
            }),
        distance,
        world_age,
        density: condition
            .density_limit
            .as_ref()
            .map_or([-1, -1], |d| [d.surface, d.underground]),
        on_blocks,
        prevented_blocks,
        above_blocks: (!above_set.is_empty()).then_some((above_set, above.distance)),
        permutations,
        persistent: condition.is_persistent.is_some(),
        spawn_event: text(&condition.spawn_event.event),
        delay,
        mob_event: condition
            .mob_event_filter
            .as_ref()
            .map(|filter| Arc::from(filter.event.as_str())),
        in_village: condition.player_in_village_filter.as_ref().map(|filter| {
            let blocks = |blocks: u32| i32::try_from(blocks).unwrap_or(i32::MAX);
            InVillage {
                distance: blocks(filter.distance).min(SPAWN_DISTANCE_CAP),
                tolerance: blocks(filter.village_border_tolerance).min(SPAWN_DISTANCE_CAP),
            }
        }),
        own: SpawnTarget::resolve(identifier, mobs),
        blocked: None,
        broken: false,
    };
    entry.blocked = blocked_reason(&entry);
    Ok((entry, filter))
}

/// Why none of the targets a drawn entry can spawn spawns, if none does.
fn blocked_reason(entry: &SpawnEntry) -> Option<String> {
    let own_drawn = entry.permutations.iter().all(|p| p.weight == 0)
        || entry
            .permutations
            .iter()
            .any(|p| p.entity_type.is_none() && p.weight > 0);
    let permuted = entry
        .permutations
        .iter()
        .filter(|p| p.entity_type.is_some() && (p.weight > 0 || p.min_guaranteed > 0))
        .map(|p| &p.target);
    let mut reasons = Vec::new();
    for target in own_drawn.then_some(&entry.own).into_iter().chain(permuted) {
        match target.blocked() {
            None => return None,
            Some(reason) => reasons.push(reason),
        }
    }
    Some(reasons.join("; "))
}

fn compile_biome_filter(json: &serde_json::Value) -> Result<Filter, RuleError> {
    let mut diagnostics = unastar_rules::Diagnostics::default();
    let filter = Filter::parse(
        json,
        FilterRegistry::vanilla(),
        "biome_filter",
        &mut diagnostics,
    )?;
    if !diagnostics.items.is_empty() {
        return Err(RuleError::BiomeFilterDiagnostics(diagnostics.items));
    }
    let mut failure = None;
    filter.for_each_test(&mut |test| {
        let known = matches!(
            test.builtin(),
            Some(BuiltinTest::HasBiomeTag | BuiltinTest::IsSnowCovered)
        );
        if failure.is_none() && !known {
            failure = Some(test.name.clone());
        }
    });
    match failure {
        Some(test) => Err(RuleError::BiomeFilterTest(test)),
        None => Ok(filter),
    }
}

fn text(authored: &str) -> Option<String> {
    (!authored.is_empty()).then(|| authored.to_owned())
}

fn herd(herd: &body::SpawnHerd) -> Herd {
    Herd {
        min_size: herd.min_size.clamp(0, MAX_HERD),
        max_size: herd.max_size.clamp(0, MAX_HERD),
        event: text(&herd.event),
        event_skip_count: usize::try_from(herd.event_skip_count).unwrap_or(0),
        initial_event: text(&herd.initial_event),
        initial_event_count: usize::try_from(herd.initial_event_count).unwrap_or(0),
    }
}

fn permutation(permutation: &body::SpawnPermuteType, mobs: &MobRegistry) -> Permutation {
    let entity_type: Option<Arc<str>> =
        (!permutation.entity_type.is_empty()).then(|| Arc::from(permutation.entity_type.as_str()));
    let target = SpawnTarget::resolve(&permutation.entity_type, mobs);
    Permutation {
        weight: u32::try_from(permutation.weight)
            .unwrap_or(0)
            .min(MAX_WEIGHT),
        min_guaranteed: u32::try_from(permutation.min_guaranteed)
            .unwrap_or(0)
            .min(MAX_HERD as u32),
        entity_type,
        target,
    }
}

fn on_block_list(
    filter: &body::SpawnBiomeConditionsSpawnsOnBlockFilter,
) -> Vec<&body::BlockDescriptor> {
    match filter {
        body::SpawnBiomeConditionsSpawnsOnBlockFilter::List(list) => list.iter().collect(),
        body::SpawnBiomeConditionsSpawnsOnBlockFilter::BlockDescriptor(one) => vec![one],
    }
}

fn prevented_block_list(
    filter: &body::SpawnBiomeConditionsSpawnsOnBlockPreventedFilter,
) -> Vec<&body::BlockDescriptor> {
    match filter {
        body::SpawnBiomeConditionsSpawnsOnBlockPreventedFilter::List(list) => list.iter().collect(),
        body::SpawnBiomeConditionsSpawnsOnBlockPreventedFilter::BlockDescriptor(one) => vec![one],
    }
}

/// Resolve block descriptors by name. A name no block has never matches.
fn block_set(
    blocks: &BlockRegistry,
    descriptors: Vec<&body::BlockDescriptor>,
) -> Result<BlockSet, RuleError> {
    let mut set = BlockSet::default();
    for descriptor in descriptors {
        let name = match descriptor {
            body::BlockDescriptor::String(name) => name.as_str(),
            body::BlockDescriptor::BlockDescriptorProxy(proxy) => {
                if !proxy.states.is_empty() || !proxy.tags.is_empty() {
                    return Err(RuleError::Unimplemented(
                        "block descriptors with states or tags",
                    ));
                }
                proxy.name.as_str()
            }
        };
        let name = if name.contains(':') {
            name.to_owned()
        } else {
            format!("minecraft:{name}")
        };
        let name = LEGACY_BLOCK_NAMES
            .iter()
            .find(|(legacy, _)| *legacy == name)
            .map_or(name, |(_, current)| (*current).to_owned());
        if let Some(entry) = blocks.get_by_name(&name) {
            set.ranges.push((entry.min_state_id, entry.max_state_id));
        }
        set.names.push(name);
    }
    Ok(set)
}
