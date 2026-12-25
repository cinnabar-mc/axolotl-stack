//! Shared loot data and evaluator (D2/D10). Vanilla canonical JSON is embedded
//! by unastar-data and decoded once; the engine has no ECS/item dependency.
//! Historical block-table extensions retain their recorded Java semantic
//! deviations. Function guards and recipe-backed furnace transformations share
//! this engine; native RNG/draw-order calibration remains separate work.

mod decode;
mod enchant;
mod evaluate;
mod potion;

use crate::ids::Enchantment;
pub use decode::decode_table;
pub(crate) use decode::function as decode_function;
pub use evaluate::{LootContext, LootDrop, LootError, roll};
pub(crate) use evaluate::{apply_functions, sample_int};
use std::collections::{BTreeMap, BTreeSet};

/// Level difficulty as loot conditions read it (`random_difficulty_chance`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

/// Borrowed canonical recipe output. Smelting preserves the loot count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmeltedItem<'a> {
    pub identifier: &'a str,
    pub data: i16,
}

/// Startup-compiled furnace lookup supplied by the caller's recipe registry.
pub trait FurnaceSmelt {
    fn smelt(&self, identifier: &str, data: i16) -> Option<SmeltedItem<'_>>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LootNumber {
    Constant(f32),
    Uniform { min: f32, max: f32 },
    Binomial { n: u32, p: f32 },
}

/// A `match_tool` enchantment: the tool's level must lie in the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnchantmentRequirement {
    pub enchantment: Enchantment,
    pub min_level: u8,
    pub max_level: u8,
}

/// One enchantment of `specific_enchants` or `enchant_book_for_trading`, at a
/// level in `min..=max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpecificEnchant {
    pub enchantment: Enchantment,
    pub min_level: u8,
    pub max_level: u8,
}

/// An armour trim (`set_armor_trim`): bare material and pattern ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmorTrim {
    pub material: String,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LootStateValue {
    Int(i32),
    Str(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BonusFormula {
    OreDrops,
    UniformBonusCount { bonus_multiplier: f32 },
    BinomialWithBonusCount { extra: u32, probability: f32 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum LootCondition {
    RandomChance {
        chance: f32,
    },
    RandomChanceWithLooting {
        chance: f32,
        looting_multiplier: f32,
    },
    KilledByPlayer,
    /// The killer is a player or a tamed mob a player owns.
    KilledByPlayerOrPets,
    MatchTool {
        item: Option<String>,
        enchantments: Vec<EnchantmentRequirement>,
    },
    TableBonus {
        enchantment: Enchantment,
        chances: Vec<f32>,
    },
    BlockStateProperty {
        properties: Vec<(String, LootStateValue)>,
    },
    Inverted(Box<LootCondition>),
    /// The supplied THIS actor's fire state; an absent actor does not match.
    ThisOnFire(bool),
    /// The THIS actor is a baby; an absent actor does not match.
    IsBaby,
    /// The THIS actor's mark variant is `value`; an absent actor does not
    /// match.
    HasMarkVariant {
        value: i32,
    },
    /// The killer is an actor of this identifier (namespaced); a projectile
    /// kill counts for its shooter.
    KilledByEntity {
        entity_type: String,
    },
    /// The actor that dealt THIS its last damage itself has this identifier
    /// (namespaced): the projectile, not its shooter.
    DamagedByEntity {
        entity_type: String,
    },
    /// The actor THIS killed has this identifier (namespaced); without a
    /// killed actor it does not match.
    EntityKilled {
        entity_type: String,
    },
    /// The THIS actor's variant is `value`; an absent actor does not match.
    HasVariant {
        value: i32,
    },
    /// The THIS actor's boolean property holds `value`; an actor without the
    /// property does not match.
    BoolProperty {
        property: String,
        value: bool,
    },
    /// The biome at the roll has the tag (`present`), or lacks it.
    BiomeHasTag {
        tag: String,
        present: bool,
    },
    /// The THIS actor rides an actor of this identifier (namespaced).
    PassengerOfEntity {
        entity_type: String,
    },
    /// Random chance per level difficulty, indexed by [`Difficulty`].
    RandomDifficultyChance {
        chances: [f32; 4],
    },
    /// Random chance of `max_chance` scaled by the clamped regional
    /// difficulty.
    RandomRegionalDifficultyChance {
        max_chance: f32,
    },
    Other {
        name: String,
        json: serde_json::Value,
    },
}

/// Conditions guard one action, including its context access and RNG draws.
#[derive(Debug, Clone, PartialEq)]
pub struct LootFunction {
    pub conditions: Vec<LootCondition>,
    pub kind: LootFunctionKind,
}

/// A typed function action; its source conditions live in [`LootFunction`].
#[derive(Debug, Clone, PartialEq)]
pub enum LootFunctionKind {
    SetCount {
        count: LootNumber,
        add: bool,
    },
    /// The item's data value: `set_data`, `random_aux_value`, and
    /// `set_ominous_bottle_amplifier` (an ominous bottle's data value is its
    /// amplifier).
    SetData {
        data: LootNumber,
    },
    /// `set_stew_effect`: one of these data values, all equally likely.
    SetStewEffect {
        effects: Vec<i16>,
    },
    /// `set_potion`: the potion's data value (a tipped arrow's is one more).
    SetPotion {
        potion: i16,
    },
    /// `set_damage`: the part of its durability a wearing item has left, 1
    /// unworn. Items that do not wear stay as they are.
    SetDamage {
        remaining: LootNumber,
    },
    SetArmorTrim(ArmorTrim),
    /// `set_banner_details`: the banner's type (1: the illager banner).
    SetBannerType {
        kind: i32,
    },
    /// One enchantment the item takes, each equally likely, at any of its
    /// levels; treasure enchantments only when `treasure`.
    EnchantRandomly {
        treasure: bool,
    },
    /// The enchantments of an enchanting level, as the enchanting table draws
    /// them; treasure enchantments only when `treasure`.
    EnchantWithLevels {
        levels: LootNumber,
        treasure: bool,
    },
    /// One of these enchantments, all equally likely.
    EnchantBookForTrading {
        enchantments: Vec<SpecificEnchant>,
    },
    /// `exploration_map`: refused. The server neither locates structures nor
    /// draws maps, so the entry gives no item (see [`LootTable::refused`]).
    ExplorationMap {
        destination: String,
    },
    LootingEnchant {
        count: LootNumber,
        limit: u32,
    },
    ApplyBonus {
        enchantment: Enchantment,
        formula: BonusFormula,
    },
    LimitCount {
        min: Option<f32>,
        max: Option<f32>,
    },
    ExplosionDecay,
    FurnaceSmelt,
    /// Data value from the THIS actor's palette colour; a legacy name that
    /// picks its item by data value (`minecraft:wool`) becomes that item.
    SetDataFromColorIndex,
    /// With `chance` × clamped regional difficulty, randomly enchant a
    /// single item at level `5 + clamped regional difficulty × nextInt(18)`.
    EnchantRandomGear {
        chance: f32,
    },
    /// Put all of these enchantments on the item. They are not checked
    /// against each other: vanilla lists several protections for one piece.
    SpecificEnchants {
        enchants: Vec<SpecificEnchant>,
    },
    Other {
        name: String,
        json: serde_json::Value,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum LootEntryKind {
    Item(String),
    Table(String),
    Empty,
    Alternatives(Vec<LootEntry>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LootEntry {
    pub kind: LootEntryKind,
    pub weight: u32,
    pub quality: i32,
    pub conditions: Vec<LootCondition>,
    pub functions: Vec<LootFunction>,
    /// Pools rolled after this entry created an item (`pools` inside an
    /// entry; the `armor_set_*` tables chain armour pieces this way).
    pub nested_pools: Vec<LootPool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LootPool {
    pub rolls: LootNumber,
    pub bonus_rolls: f32,
    pub conditions: Vec<LootCondition>,
    pub entries: Vec<LootEntry>,
    /// `tiers` replace `rolls`: one entry picked by tier index.
    pub tiers: Option<LootTiers>,
}

/// Pool `tiers`: the entry at a uniform index in `0..initial_range` plus one for
/// each of `bonus_rolls` draws below `bonus_chance` (no entry when past the
/// end). Entry conditions and weights are not consulted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootTiers {
    pub initial_range: i32,
    pub bonus_rolls: i32,
    pub bonus_chance: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LootTable {
    pub name: String,
    pub source: String,
    pub source_note: Option<String>,
    pub pools: Vec<LootPool>,
    /// Complete source table, retained for features not projected yet.
    pub canonical: serde_json::Value,
}

impl LootTable {
    /// The functions and conditions of this table that a roll refuses:
    /// `exploration_map` gives no item, anything else unknown fails the roll.
    /// Tables it references are not followed.
    pub fn refused(&self) -> BTreeSet<&str> {
        fn conditions<'a>(conditions: &'a [LootCondition], refused: &mut BTreeSet<&'a str>) {
            for mut condition in conditions {
                while let LootCondition::Inverted(inner) = condition {
                    condition = inner;
                }
                if let LootCondition::Other { name, .. } = condition {
                    refused.insert(name);
                }
            }
        }
        let mut refused = BTreeSet::new();
        let mut pools: Vec<&LootPool> = self.pools.iter().collect();
        while let Some(pool) = pools.pop() {
            conditions(&pool.conditions, &mut refused);
            let mut entries: Vec<&LootEntry> = pool.entries.iter().collect();
            while let Some(entry) = entries.pop() {
                conditions(&entry.conditions, &mut refused);
                for function in &entry.functions {
                    conditions(&function.conditions, &mut refused);
                    match &function.kind {
                        LootFunctionKind::ExplorationMap { .. } => {
                            refused.insert("exploration_map");
                        }
                        LootFunctionKind::Other { name, .. } => {
                            refused.insert(name);
                        }
                        _ => {}
                    }
                }
                pools.extend(&entry.nested_pools);
                if let LootEntryKind::Alternatives(children) = &entry.kind {
                    entries.extend(children);
                }
            }
        }
        refused
    }
}

/// Identifier-keyed builder/registry. Load vanilla, apply addon rows, then
/// share it immutably after startup. Nested table references use this same set.
#[derive(Debug, Default)]
pub struct LootTables {
    tables: BTreeMap<String, LootTable>,
}

impl LootTables {
    pub fn insert(&mut self, table: LootTable) -> Option<LootTable> {
        self.tables.insert(table.name.clone(), table)
    }

    pub fn get(&self, name: &str) -> Option<&LootTable> {
        self.tables.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = &LootTable> {
        self.tables.values()
    }

    pub fn len(&self) -> usize {
        self.tables.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }
}

#[cfg(test)]
mod tests;
