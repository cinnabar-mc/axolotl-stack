//! What repairs an item, and by how much.
//!
//! An item's `minecraft:repairable` component lists the items that repair it,
//! itself included, with the durability each gives back. The vanilla packs
//! carry one for the spears only. The other tools and the armour of a spear's
//! tier take that spear's material (`unastar_data::stations`: captured for the
//! iron pickaxe), items without such a tier the material the same file lists
//! (public reference), and two of the same item give both remaining
//! durabilities plus the bonus of a captured crafting-grid repair.

use std::collections::HashMap;
use std::sync::Arc;

use unastar_data::item_components::{ItemDescriptor, RepairItem};
use unastar_data::stations;
use unastar_rules::molang::eval::{self, MolangContext, Value};
use unastar_rules::molang::{
    self, BuiltinQuery, Expr, QueryContext, QueryId, QueryRegistry, Scope,
};

use super::RuleError;
use crate::crafting::execution::tag_expression_items;
use crate::crafting::special::Made;
use crate::item::ItemStack;
use crate::item::enchant::{durability_damage, with_durability_damage};
use crate::registry::ItemRegistry;
use crate::registry::item::ItemEntry;
use crate::server::game::durability::max_durability;

/// Durability an item gives back when it repairs another.
#[derive(Debug, Clone)]
enum Amount {
    Fixed(i32),
    Molang(Arc<Expr>),
}

/// One `repair_items` row.
#[derive(Debug, Clone)]
struct Rule {
    /// Network IDs of the items it is about.
    with: Arc<[i32]>,
    amount: Amount,
}

/// The repair rules of every item, by network ID.
#[derive(Debug, Default)]
pub struct Repairs {
    rules: HashMap<i32, Arc<[Rule]>>,
}

/// Maximum and remaining durability of a stack.
#[derive(Debug, Clone, Copy)]
struct Durability {
    max: i32,
    remaining: i32,
}

impl Durability {
    fn of(stack: &ItemStack) -> Self {
        let max = stack.item().map_or(0, max_durability);
        Self {
            max,
            remaining: (max - durability_damage(stack)).clamp(0, max),
        }
    }
}

impl Repairs {
    pub fn compile(items: &ItemRegistry) -> Result<Self, RuleError> {
        let shared = stations::repair();
        let mut rules: HashMap<i32, Arc<[Rule]>> = HashMap::new();
        let mut tiers: HashMap<&str, Arc<[Rule]>> = HashMap::new();
        for item in items.iter() {
            let Some(repairable) = &item.components().repairable else {
                continue;
            };
            let own = item.network_id();
            let compiled = repairable
                .repair_items
                .iter()
                .map(|row| Rule::compile(item, row, items))
                .collect::<Result<Vec<_>, _>>()?;
            let materials: Arc<[Rule]> = compiled
                .iter()
                .filter(|rule| !rule.with.contains(&own))
                .cloned()
                .collect();
            for tier in shared.tiers.iter().filter(|tier| item.has_tag(tier)) {
                tiers
                    .entry(tier.as_str())
                    .or_insert_with(|| materials.clone());
            }
            rules.insert(own, compiled.into());
        }
        for item in items.iter() {
            if rules.contains_key(&item.network_id()) || max_durability(item) == 0 {
                continue;
            }
            let listed = shared
                .materials
                .iter()
                .find(|rule| rule.items.iter().any(|name| name == item.identifier()));
            if let Some(listed) = listed {
                let rule = Rule::compile(item, &listed.with, items)?;
                rules.insert(item.network_id(), Arc::new([rule]));
                continue;
            }
            let tier = shared.tiers.iter().find(|tier| item.has_tag(tier));
            if let Some(materials) = tier.and_then(|tier| tiers.get(tier.as_str())) {
                rules.insert(item.network_id(), materials.clone());
            }
        }
        Ok(Self { rules })
    }

    fn amount(&self, target: &ItemStack, other: &ItemStack) -> Option<i32> {
        let with = other.item()?.network_id();
        let rule = self
            .rules
            .get(&target.item()?.network_id())?
            .iter()
            .find(|rule| rule.with.contains(&with))?;
        Some(rule.amount.evaluate(target, other).max(0))
    }

    /// Durability one `material`, another item, gives back to `target`; `None`
    /// when it does not repair it.
    pub fn by_material(&self, target: &ItemStack, material: &ItemStack) -> Option<i32> {
        (target.item()?.network_id() != material.item()?.network_id())
            .then(|| self.amount(target, material))
            .flatten()
            .filter(|amount| *amount > 0)
    }

    /// Damage left on `target` once `other`, one of the same item, is worked
    /// into it.
    pub fn combined_damage(&self, target: &ItemStack, other: &ItemStack) -> i32 {
        let given = self.amount(target, other).unwrap_or_else(|| {
            let Durability { max, remaining } = Durability::of(other);
            remaining + max * stations::repair().combine_bonus_percent / 100
        });
        (durability_damage(target) - given).max(0)
    }
}

/// The crafting grid's item repair.
impl Repairs {
    /// One item of the two in `grid`, which are of one kind and wear: with both
    /// durabilities and the bonus, and without enchantments, a name or other
    /// data. `None` for any other grid and for more than one craft, which such
    /// items do not stack for.
    pub fn in_grid(&self, grid: &[&ItemStack], crafts: u8) -> Option<Made> {
        let used: Vec<usize> = (0..grid.len())
            .filter(|cell| !grid[*cell].is_empty())
            .collect();
        let [first, second] = used[..] else {
            return None;
        };
        let (first, second) = (grid[first], grid[second]);
        let item = first.item_type()?;
        if crafts != 1
            || first.count != 1
            || second.count != 1
            || item.network_id() != second.item()?.network_id()
            || max_durability(item) == 0
        {
            return None;
        }
        let damage = self.combined_damage(first, second);
        let output = with_durability_damage(&ItemStack::new(item.clone(), 1), damage);
        Some(Made { output, used })
    }
}

impl Rule {
    fn compile(
        item: &ItemEntry,
        row: &RepairItem,
        items: &ItemRegistry,
    ) -> Result<Self, RuleError> {
        let error = |reason: String| RuleError::Repair {
            item: item.identifier().to_owned(),
            reason,
        };
        let mut with = Vec::new();
        for descriptor in &row.items {
            match descriptor {
                ItemDescriptor::Name(name) => with.push(
                    items
                        .get_by_name(name)
                        .ok_or_else(|| error(format!("unknown item {name}")))?
                        .network_id(),
                ),
                ItemDescriptor::Tags { tags } => with.extend(
                    tag_expression_items(tags, items)
                        .map_err(error)?
                        .into_iter()
                        .map(ItemEntry::network_id),
                ),
            }
        }
        Ok(Self {
            with: with.into(),
            amount: Amount::compile(&row.repair_amount).map_err(error)?,
        })
    }
}

impl Amount {
    fn compile(source: &serde_json::Value) -> Result<Self, String> {
        if let Some(amount) = source.as_i64() {
            return i32::try_from(amount)
                .map(Self::Fixed)
                .map_err(|_| format!("repair_amount {amount} is out of range"));
        }
        let source = source
            .as_str()
            .ok_or_else(|| format!("repair_amount {source} is neither a number nor Molang"))?;
        let mut expression =
            molang::parse(source).map_err(|reason| format!("repair_amount: {reason}"))?;
        // Only durability can be answered here; nothing else is read as zero.
        let mut unsupported = false;
        expression.walk(&mut |node| {
            unsupported |= match node {
                Expr::Query(query, args) => {
                    !args.is_empty()
                        || !matches!(
                            query.name.as_ref(),
                            "max_durability" | "remaining_durability"
                        )
                }
                Expr::Var(scope, name) => *scope != Scope::Context || name.as_ref() != "other",
                Expr::Math(function, _) => function.is_random(),
                Expr::This | Expr::Assign(..) | Expr::Loop(..) | Expr::Break | Expr::Continue => {
                    true
                }
                _ => false,
            };
        });
        if unsupported {
            return Err(format!(
                "repair_amount {source:?} needs more than durability"
            ));
        }
        expression.bind(QueryRegistry::vanilla(), QueryContext::Runtime)?;
        Ok(Self::Molang(Arc::new(expression)))
    }

    fn evaluate(&self, target: &ItemStack, other: &ItemStack) -> i32 {
        match self {
            Self::Fixed(amount) => *amount,
            Self::Molang(expression) => {
                let mut context = RepairContext {
                    items: [Durability::of(target), Durability::of(other)],
                    current: vec![TARGET],
                };
                // Bound and free of loops since `compile`, so it cannot fail.
                eval::evaluate_num(expression, &mut context).unwrap_or(0.0) as i32
            }
        }
    }
}

/// Handles of the two items in a repair expression.
const TARGET: u64 = 0;
const OTHER: u64 = 1;

/// The repaired item is the current one, the item that repairs it
/// `context.other`.
struct RepairContext {
    items: [Durability; 2],
    current: Vec<u64>,
}

impl MolangContext for RepairContext {
    fn query(&mut self, id: QueryId, _: &[Value]) -> Option<Value> {
        let item = self.items[usize::from(self.current.last() == Some(&OTHER))];
        let value = match BuiltinQuery::from_id(id)? {
            BuiltinQuery::MaxDurability => item.max,
            BuiltinQuery::RemainingDurability => item.remaining,
            _ => return None,
        };
        Some(Value::Num(value as f32))
    }

    fn variable(&self, _: &str) -> Option<Value> {
        None
    }

    fn set_variable(&mut self, _: &str, _: Value) {}

    fn context(&self, name: &str) -> Option<Value> {
        (name == "other").then_some(Value::Actor(OTHER))
    }

    fn this(&self) -> Value {
        Value::Actor(TARGET)
    }

    fn enter(&mut self, item: u64) -> bool {
        self.current.push(item);
        true
    }

    fn leave(&mut self) {
        self.current.pop();
    }

    fn random(&mut self) -> f32 {
        0.0
    }
}
