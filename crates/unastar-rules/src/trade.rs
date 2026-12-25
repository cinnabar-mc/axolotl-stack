//! Trade tables (`trading/economy_trades/*.json`) and the offers drawn from
//! them. Like the loot engine this knows no items and no world: the caller
//! answers filters ([`FilterContext`]) and item facts ([`LootContext`]).
//!
//! # Table
//!
//! `tiers[]` hold `groups[]` (or `trades[]` at once), each with the trades it
//! draws `num_to_select` of; 0, a negative number or none offers all of them
//! (the stonemason writes -1, the fisherman's last tier leaves it out). A
//! trade `wants` one or two items and `gives` one; an item is written out or
//! is a `choice` of items whose `filters` pass for the trader.
//!
//! # Prices that depend on what is sold
//!
//! Two functions of the item given also set the price of the first item
//! wanted: `enchant_book_for_trading` names its cost formula, and
//! `enchant_with_levels` adds the enchanting level drawn (the tables ask one
//! emerald for an iron axe enchanted at level 5 to 19, which public price
//! lists give as 6 to 20 emeralds). Neither is captured from BDS.

use rand::Rng;
use serde_json::Value;

use crate::filter::{Filter, FilterContext, FilterRegistry};
use crate::ids::Enchantment;
use crate::loot::{
    LootContext, LootDrop, LootError, LootFunction, LootFunctionKind, LootNumber, apply_functions,
    bounded, decode_function, sample_int,
};
use crate::{Diagnostics, ParseError};

type Result<T, E = ParseError> = std::result::Result<T, E>;

/// The uses of a trade that names no `max_uses` (Microsoft's trade table
/// guide).
const DEFAULT_MAX_USES: u32 = 12;
/// The most a priced book costs: a full stack of emeralds.
const MAX_BOOK_COST: u32 = 64;
/// How often a treasure enchantment costs the usual price.
const TREASURE_COST_FACTOR: u32 = 2;
/// The colours `random_dye` picks from: the 16 dyes.
pub const DYE_COLOURS: u8 = 16;

/// A trade table: what a trader of each tier offers.
#[derive(Debug, Clone, PartialEq)]
pub struct TradeTable {
    pub tiers: Vec<TradeTier>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TradeTier {
    /// The trader's experience that unlocks the tier.
    pub total_exp_required: u32,
    pub groups: Vec<TradeGroup>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TradeGroup {
    /// How many of the trades are offered; `None` for all of them.
    pub select: Option<usize>,
    pub trades: Vec<Trade>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    /// One or two items, each a choice of at least one.
    pub wants: Vec<Vec<TradeItem>>,
    pub gives: Vec<TradeItem>,
    pub trader_exp: u32,
    pub max_uses: u32,
    /// The player gets experience for the trade.
    pub reward_exp: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TradeItem {
    pub item: String,
    /// The data value written after the name (`minecraft:coal:0`).
    pub data: Option<i16>,
    pub quantity: LootNumber,
    pub price_multiplier: f32,
    pub functions: Vec<TradeFunction>,
    pub filter: Option<Filter>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TradeFunction {
    Loot(LootFunction),
    /// `random_dye`: the item in one of the [`DYE_COLOURS`].
    RandomDye,
    /// `enchant_book_for_trading` with a cost formula: any enchantment at any
    /// of its levels.
    PricedBook {
        base_cost: u32,
        base_random_cost: u32,
        per_level_random_cost: u32,
        per_level_cost: u32,
    },
}

/// One offer of a trader.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnTrade {
    /// Index of the tier it belongs to.
    pub tier: usize,
    /// One or two items.
    pub wants: Vec<DrawnCost>,
    pub gives: LootDrop,
    /// The dye colour of the item given (`random_dye`).
    pub dye: Option<u8>,
    pub trader_exp: u32,
    pub max_uses: u32,
    pub reward_exp: bool,
}

/// An item a drawn trade wants.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnCost {
    pub item: LootDrop,
    /// Any data value of the item will do.
    pub any_data: bool,
    pub price_multiplier: f32,
}

fn uint(value: &Value, path: &str) -> Result<u32> {
    value
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| ParseError::new(path, format!("expected u32, got {value}")))
}

fn uint_or(object: &Value, key: &str, default: u32, path: &str) -> Result<u32> {
    object.get(key).map_or(Ok(default), |v| uint(v, path))
}

fn list<'a>(object: &'a Value, key: &str, path: &str) -> Result<&'a [Value]> {
    match object.get(key) {
        Some(Value::Array(items)) => Ok(items),
        other => Err(ParseError::new(
            path,
            format!("{key} must be an array, got {other:?}"),
        )),
    }
}

fn function(value: &Value, path: &str) -> Result<TradeFunction> {
    let name = value["function"]
        .as_str()
        .ok_or_else(|| ParseError::new(path, "function has no name"))?;
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    if name == "random_dye" {
        return Ok(TradeFunction::RandomDye);
    }
    if name == "enchant_book_for_trading" && value.get("enchantments").is_none() {
        let cost = |key| uint_or(value, key, 0, path);
        return Ok(TradeFunction::PricedBook {
            base_cost: cost("base_cost")?,
            base_random_cost: cost("base_random_cost")?,
            per_level_random_cost: cost("per_level_random_cost")?,
            per_level_cost: cost("per_level_cost")?,
        });
    }
    let function = decode_function(value, path)?;
    if let LootFunctionKind::Other { name, .. } = &function.kind {
        return Err(ParseError::new(path, format!("unknown function {name}")));
    }
    Ok(TradeFunction::Loot(function))
}

fn item(value: &Value, path: &str) -> Result<TradeItem> {
    let name = value["item"]
        .as_str()
        .ok_or_else(|| ParseError::new(path, format!("item has no name: {value}")))?;
    // A trailing number is the data value: `minecraft:coal:0`.
    let (name, data) = match name.rsplit_once(':') {
        Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => {
            let data = tail
                .parse()
                .map_err(|_| ParseError::new(path, format!("data value of {name}")))?;
            (head, Some(data))
        }
        _ => (name, None),
    };
    let quantity = match value.get("quantity") {
        None => LootNumber::Constant(1.0),
        Some(range @ Value::Object(_)) => LootNumber::Uniform {
            min: uint_or(range, "min", 1, path)? as f32,
            max: uint_or(range, "max", 1, path)? as f32,
        },
        Some(count) => LootNumber::Constant(uint(count, path)? as f32),
    };
    let functions = value
        .get("functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|f| function(f, path))
        .collect::<Result<_>>()?;
    let filter = value
        .get("filters")
        .map(|filters| {
            let mut diagnostics = Diagnostics::default();
            let filter = Filter::parse(
                filters,
                FilterRegistry::vanilla(),
                &format!("{path}/filters"),
                &mut diagnostics,
            )?;
            match diagnostics.items.first() {
                Some(found) => Err(ParseError::new(&found.path, &found.message)),
                None => Ok(filter),
            }
        })
        .transpose()?;
    Ok(TradeItem {
        item: name.to_owned(),
        data,
        quantity,
        price_multiplier: value
            .get("price_multiplier")
            .and_then(Value::as_f64)
            .map_or(Ok(0.0), |n| bounded(n, path))?,
        functions,
        filter,
    })
}

/// An item written out, or a `choice` of items.
fn choice(value: &Value, path: &str) -> Result<Vec<TradeItem>> {
    match value.get("choice") {
        None => Ok(vec![item(value, path)?]),
        Some(Value::Array(items)) if !items.is_empty() => {
            items.iter().map(|entry| item(entry, path)).collect()
        }
        Some(other) => Err(ParseError::new(path, format!("empty choice {other}"))),
    }
}

fn trade(value: &Value, path: &str) -> Result<Trade> {
    let wants = list(value, "wants", path)?
        .iter()
        .map(|want| choice(want, path))
        .collect::<Result<Vec<_>>>()?;
    let [gives] = list(value, "gives", path)? else {
        return Err(ParseError::new(path, "a trade gives exactly one item"));
    };
    if !(1..=2).contains(&wants.len()) {
        return Err(ParseError::new(path, "a trade wants one or two items"));
    }
    Ok(Trade {
        wants,
        gives: choice(gives, path)?,
        trader_exp: uint_or(value, "trader_exp", 1, path)?,
        max_uses: uint_or(value, "max_uses", DEFAULT_MAX_USES, path)?,
        reward_exp: value
            .get("reward_exp")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}

fn group(value: &Value, path: &str) -> Result<TradeGroup> {
    let trades = list(value, "trades", path)?
        .iter()
        .enumerate()
        .map(|(i, entry)| trade(entry, &format!("{path}/trades/{i}")))
        .collect::<Result<_>>()?;
    Ok(TradeGroup {
        select: value
            .get("num_to_select")
            .and_then(Value::as_i64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n > 0),
        trades,
    })
}

/// Decode a trade table; `name` is its place in the pack, for errors.
pub fn decode_table(name: &str, value: &Value) -> Result<TradeTable> {
    let tiers = list(value, "tiers", name)?
        .iter()
        .enumerate()
        .map(|(index, tier)| {
            let path = format!("{name}/tiers/{index}");
            let groups = if tier.get("groups").is_some() {
                list(tier, "groups", &path)?
                    .iter()
                    .enumerate()
                    .map(|(i, entry)| group(entry, &format!("{path}/groups/{i}")))
                    .collect::<Result<_>>()?
            } else {
                vec![group(tier, &path)?]
            };
            Ok(TradeTier {
                total_exp_required: uint_or(tier, "total_exp_required", index as u32, &path)?,
                groups,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if tiers.is_empty() {
        return Err(ParseError::new(name, "a trade table needs a tier"));
    }
    Ok(TradeTable { tiers })
}

/// Draw the offers of a new trader, those of every tier at once (a saved BDS
/// villager of the first tier holds the offers of all five). A trade that cannot
/// be made is passed over for another of its group: no choice passes its filter,
/// or it gives an explorer map ([`LootDrop::explorer_map`]) to a destination for
/// which `leads_to` says that the world has none.
pub fn draw(
    table: &TradeTable,
    trader: &dyn FilterContext,
    items: &dyn LootContext,
    leads_to: &dyn Fn(&str) -> bool,
    rng: &mut impl Rng,
) -> Result<Vec<DrawnTrade>, LootError> {
    let mut out = Vec::new();
    for (tier, tier_trades) in table.tiers.iter().enumerate() {
        for group in &tier_trades.groups {
            let mut left: Vec<&Trade> = group.trades.iter().collect();
            let mut wanted = group.select.unwrap_or(left.len());
            while wanted > 0 && !left.is_empty() {
                let index = match group.select {
                    Some(_) => rng.gen_range(0..left.len()),
                    None => 0,
                };
                let trade = left.remove(index);
                if let Some(drawn) = draw_trade(trade, tier, trader, items, leads_to, rng)? {
                    out.push(drawn);
                    wanted -= 1;
                }
            }
        }
    }
    Ok(out)
}

/// One of the items whose filter passes, all equally likely.
fn pick<'a>(
    choices: &'a [TradeItem],
    trader: &dyn FilterContext,
    rng: &mut impl Rng,
) -> Option<&'a TradeItem> {
    let passing: Vec<&TradeItem> = choices
        .iter()
        .filter(|item| item.filter.as_ref().is_none_or(|f| f.evaluate(trader)))
        .collect();
    (!passing.is_empty()).then(|| passing[rng.gen_range(0..passing.len())])
}

fn draw_trade(
    trade: &Trade,
    tier: usize,
    trader: &dyn FilterContext,
    items: &dyn LootContext,
    leads_to: &dyn Fn(&str) -> bool,
    rng: &mut impl Rng,
) -> Result<Option<DrawnTrade>, LootError> {
    let Some(given) = pick(&trade.gives, trader, rng) else {
        return Ok(None);
    };
    let sold = make(given, items, rng)?;
    let nowhere = sold
        .item
        .explorer_map
        .as_deref()
        .is_some_and(|to| !leads_to(to));
    if sold.item.count == 0 || nowhere {
        return Ok(None);
    }
    let mut wants = Vec::with_capacity(trade.wants.len());
    for choices in &trade.wants {
        let Some(wanted) = pick(choices, trader, rng) else {
            return Ok(None);
        };
        let mut cost = make(wanted, items, rng)?.item;
        if wants.is_empty() {
            cost.count = match sold.price {
                Price::Table => cost.count,
                Price::Extra(levels) => cost.count + levels,
                Price::Fixed(count) => count,
            };
        }
        if cost.count == 0 {
            return Ok(None);
        }
        wants.push(DrawnCost {
            item: cost,
            any_data: wanted.data.is_none() && wanted.functions.is_empty(),
            price_multiplier: wanted.price_multiplier,
        });
    }
    Ok(Some(DrawnTrade {
        tier,
        wants,
        gives: sold.item,
        dye: sold.dye,
        trader_exp: trade.trader_exp,
        max_uses: trade.max_uses,
        reward_exp: trade.reward_exp,
    }))
}

/// How an item sold changes the price of the first item wanted.
enum Price {
    Table,
    Extra(u32),
    Fixed(u32),
}

struct Made {
    item: LootDrop,
    dye: Option<u8>,
    price: Price,
}

fn make(item: &TradeItem, items: &dyn LootContext, rng: &mut impl Rng) -> Result<Made, LootError> {
    let data = item.data.unwrap_or(0);
    let mut made = Made {
        item: LootDrop {
            item_id: items
                .data_alias(&item.item, data)
                .or_else(|| items.item_alias(&item.item))
                .unwrap_or(&item.item)
                .to_owned(),
            count: u32::try_from(sample_int(item.quantity, rng)).unwrap_or(0),
            data,
            ..LootDrop::default()
        },
        dye: None,
        price: Price::Table,
    };
    for function in &item.functions {
        match function {
            TradeFunction::RandomDye => made.dye = Some(rng.gen_range(0..DYE_COLOURS)),
            TradeFunction::PricedBook {
                base_cost,
                base_random_cost,
                per_level_random_cost,
                per_level_cost,
            } => {
                let (enchantment, level) = tradeable(rng);
                let levels = u32::from(level);
                let spread =
                    base_random_cost.saturating_add(per_level_random_cost.saturating_mul(levels));
                let random = if spread > 0 {
                    rng.gen_range(0..spread)
                } else {
                    0
                };
                let mut cost = base_cost
                    .saturating_add(random)
                    .saturating_add(per_level_cost.saturating_mul(levels));
                if enchantment.definition().treasure_only {
                    cost = cost.saturating_mul(TREASURE_COST_FACTOR);
                }
                made.item.enchantments = vec![(enchantment, level).into()];
                made.price = Price::Fixed(cost.clamp(1, MAX_BOOK_COST));
            }
            TradeFunction::Loot(function) => {
                let mut function = function.clone();
                if let LootFunctionKind::EnchantWithLevels { levels, .. } = &mut function.kind {
                    let level = sample_int(*levels, rng).max(0);
                    *levels = LootNumber::Constant(level as f32);
                    made.price = Price::Extra(level as u32);
                }
                apply_functions(
                    std::slice::from_ref(&function),
                    &mut made.item,
                    &item.item,
                    items,
                    rng,
                )?;
            }
        }
    }
    Ok(made)
}

/// An enchantment a librarian sells, treasure included, all equally likely, at
/// one of its levels. Those no table offers at random (soul speed, swift
/// sneak, wind burst) are not sold.
fn tradeable(rng: &mut impl Rng) -> (Enchantment, u8) {
    let choices: Vec<Enchantment> = Enchantment::ALL
        .into_iter()
        .filter(|enchantment| enchantment.definition().discoverable)
        .collect();
    let enchantment = choices[rng.gen_range(0..choices.len())];
    (
        enchantment,
        rng.gen_range(1..=enchantment.max_level().max(1)),
    )
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;

    use super::*;
    use crate::enchanting::{ItemEnchanting, slot};
    use crate::filter::{Fact, FilterTest, Subject};
    use crate::loot::LootStateValue;

    /// A trader of the given mark variant, in the overworld.
    struct Trader(f64);

    impl FilterContext for Trader {
        fn fact(&self, _: Subject, test: &FilterTest) -> Option<Fact> {
            match test.name.as_str() {
                "is_mark_variant" => Some(Fact::Number(self.0)),
                "in_overworld" => Some(Fact::Bool(true)),
                _ => None,
            }
        }
    }

    struct Items;

    impl LootContext for Items {
        fn tool_item(&self) -> Option<&str> {
            None
        }
        fn enchantment_level(&self, _: Enchantment) -> u8 {
            0
        }
        fn block_state_matches(&self, _: &str, _: &LootStateValue) -> bool {
            false
        }
        fn killed_by_player(&self) -> bool {
            false
        }
        fn looting(&self) -> u8 {
            0
        }
        fn item_enchanting(&self, _: &str) -> Result<ItemEnchanting, LootError> {
            Ok(ItemEnchanting {
                slots: slot::AXE,
                value: 14,
            })
        }
    }

    fn one(trades: Value, select: Value) -> TradeTable {
        let group = json!({"num_to_select": select, "trades": trades});
        decode_table("test", &json!({"tiers": [{"groups": [group]}]})).unwrap()
    }

    fn drawn(table: &TradeTable, seed: u64) -> Vec<DrawnTrade> {
        draw(
            table,
            &Trader(4.0),
            &Items,
            &|to| to == "mansion",
            &mut StdRng::seed_from_u64(seed),
        )
        .unwrap()
    }

    fn simple(gives: Value) -> Value {
        json!({"wants": [{"item": "minecraft:emerald", "quantity": 1}], "gives": [gives]})
    }

    #[test]
    fn a_group_offers_distinct_trades_or_all_of_them() {
        let trades = json!([
            simple(json!({"item": "a:a"})),
            simple(json!({"item": "a:b"})),
            simple(json!({"item": "a:c"}))
        ]);
        let two = one(trades.clone(), json!(2));
        for seed in 0..50 {
            let drawn = drawn(&two, seed);
            assert_eq!(drawn.len(), 2);
            assert_ne!(drawn[0].gives.item_id, drawn[1].gives.item_id);
        }
        for all in [json!(-1), json!(0), json!(9)] {
            assert_eq!(drawn(&one(trades.clone(), all), 1).len(), 3);
        }
    }

    #[test]
    fn choices_follow_the_trader_and_an_impossible_trade_is_passed_over() {
        let filtered = |value: i32| json!({"test": "is_mark_variant", "value": value});
        let table = one(
            json!([
                simple(json!({"item": "a:map", "functions": [
                    {"function": "exploration_map", "destination": "monument"}]})),
                simple(json!({"choice": [
                    {"item": "a:oak", "filters": filtered(0)},
                    {"item": "a:spruce", "filters": filtered(4)}]})),
            ]),
            json!(1),
        );
        for seed in 0..30 {
            let drawn = drawn(&table, seed);
            assert_eq!(drawn.len(), 1);
            assert_eq!(drawn[0].gives.item_id, "a:spruce");
        }
    }

    #[test]
    fn a_map_to_a_place_the_world_has_is_sold() {
        let map = |to: &str| {
            simple(json!({"item": "a:map", "functions": [
                {"function": "exploration_map", "destination": to}]}))
        };
        let table = one(json!([map("monument"), map("mansion")]), json!(2));
        let drawn = drawn(&table, 1);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].gives.explorer_map.as_deref(), Some("mansion"));
    }

    #[test]
    fn an_enchanted_item_costs_its_enchanting_level_more() {
        let table = one(
            json!([simple(json!({"item": "minecraft:iron_axe", "functions": [
                {"function": "enchant_with_levels", "treasure": false,
                 "levels": {"min": 5, "max": 19}}]}))]),
            json!(1),
        );
        let prices: Vec<u32> = (0..400)
            .map(|seed| drawn(&table, seed)[0].wants[0].item.count)
            .collect();
        assert_eq!(prices.iter().min(), Some(&6));
        assert_eq!(prices.iter().max(), Some(&20));
        assert!(!drawn(&table, 3)[0].gives.enchantments.is_empty());
    }

    #[test]
    fn a_book_is_priced_by_its_level_and_twice_that_for_treasure() {
        let table = one(
            json!([simple(json!({"item": "minecraft:book", "functions": [
                {"function": "enchant_book_for_trading", "base_cost": 2,
                 "base_random_cost": 5, "per_level_random_cost": 10,
                 "per_level_cost": 3}]}))]),
            json!(1),
        );
        for seed in 0..400 {
            let trade = &drawn(&table, seed)[0];
            let [sold] = trade.gives.enchantments[..] else {
                panic!("one enchantment");
            };
            let rules = sold.enchantment.definition();
            assert!(rules.discoverable);
            let level = u32::from(sold.level);
            let factor = if rules.treasure_only { 2 } else { 1 };
            let least = ((2 + 3 * level) * factor).min(64);
            let most = ((2 + 4 + 10 * level + 3 * level) * factor).min(64);
            let price = trade.wants[0].item.count;
            assert!((least..=most).contains(&price), "{sold:?} for {price}");
        }
    }

    #[test]
    fn a_written_data_value_must_match_and_no_other_does() {
        let table = one(
            json!([{"wants": [{"item": "minecraft:coal:0", "quantity": 15},
                              {"item": "minecraft:stick"}],
                    "gives": [{"item": "minecraft:emerald"}]}]),
            json!(1),
        );
        let trade = &drawn(&table, 1)[0];
        assert_eq!(trade.wants[0].item.item_id, "minecraft:coal");
        assert!(!trade.wants[0].any_data);
        assert!(trade.wants[1].any_data);
        assert_eq!((trade.max_uses, trade.trader_exp), (12, 1));
        assert!(trade.reward_exp);
    }

    /// No price a table can ask for is too large to add up.
    #[test]
    fn a_book_that_costs_more_than_can_be_counted_costs_the_most() {
        let book = json!({"function": "enchant_book_for_trading",
            "base_cost": u32::MAX, "base_random_cost": u32::MAX,
            "per_level_random_cost": u32::MAX, "per_level_cost": u32::MAX});
        let table = one(
            json!([{"wants": [{"item": "minecraft:emerald"}],
                    "gives": [{"item": "minecraft:book", "functions": [book]}]}]),
            json!(1),
        );
        for seed in 0..20 {
            assert_eq!(drawn(&table, seed)[0].wants[0].item.count, MAX_BOOK_COST);
        }
    }

    #[test]
    fn malformed_trades_are_refused() {
        let gives = json!([{"item": "a:a"}]);
        for trade in [
            json!({"wants": [], "gives": gives}),
            json!({"wants": gives, "gives": []}),
            json!({"wants": [{"quantity": 1}], "gives": gives}),
            json!({"wants": gives, "gives": [{"item": "a:a",
                "functions": [{"function": "make_coffee"}]}]}),
            json!({"wants": [{"item": "a:a", "price_multiplier": 1e39}], "gives": gives}),
        ] {
            let table = json!({"tiers": [{"trades": [trade]}]});
            assert!(decode_table("test", &table).is_err(), "{table}");
        }
        assert!(decode_table("test", &json!({"tiers": []})).is_err());
    }
}
