//! What a trader adds to a mob's saved record (`mob::persistence`):
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `Offers` | Compound | `Recipes`, a List of Compound (below), and `TierExpRequirements`, a List of `{"<tier>": Int}` |
//! | `persistingOffers` | Compound | the same, of a mob that keeps offers it does not trade: a zombie villager that was a trader |
//! | `TradeTier`, `TradeExperience` | Int | its level |
//! | `TradeTablePath` | String | the table the offers were drawn from |
//! | `LowTierCuredDiscount`, `HighTierCuredDiscount` | Int | what cures left on it, negative |
//! | `NearbyCuredDiscount`, `NearbyCuredDiscountTimeStamp`, `Riches` | Int | not used here: as it was read, else 0 |
//! | `HasResupplied` | Byte | only while the villager may resupply (`minecraft:trade_resupply`), and not used here: as it was read, else 1 once it has worked |
//!
//! A recipe holds `buyA`, `buyB` (left out for one item) and `sell`, item
//! compounds as equipment has them; `buyCountA` and `buyCountB`, the counts
//! before any price change; `priceMultiplierA`, `priceMultiplierB` (Float);
//! `tier`, `uses`, `maxUses`, `traderExp`, `demand` (Int) and `rewardExp`
//! (Byte). A wanted item with `Damage` 32767 takes any data value.
//!
//! Names, types and meanings are those the public description of Bedrock's
//! level format and a published dump of a BDS villager give, and those of the villagers
//! BDS 1.26.51 saved (`measured/technical/village_world.json`).

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use tracing::warn;
use unastar_data::actor_components::ActorComponent;
use zuri_nbt::{NBTTag, tag};

use super::{Cost, MAX_OFFERS, Offer, Trades, requirements, show_level};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{
    DefinitionState, GroupChange, apply_pending_definition, queue_group_change,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::village::{DwellerConfig, DwellerRole, EconomyTradeConfig};
use crate::entity::mob::gear::GearItem;
use crate::entity::mob::gear::persist::{item_nbt, read_item};
use crate::entity::mob::persistence::ActorDecodeError;
use crate::entity::mob::village::census::LastWorked;
use crate::item::ItemStack;
use crate::registry::tables::Tables;

const OFFERS: &str = "Offers";
const KEPT_OFFERS: &str = "persistingOffers";
const RECIPES: &str = "Recipes";
const REQUIREMENTS: &str = "TierExpRequirements";
const TIER: &str = "TradeTier";
const EXPERIENCE: &str = "TradeExperience";
const TABLE: &str = "TradeTablePath";
const CURED: [&str; 2] = ["LowTierCuredDiscount", "HighTierCuredDiscount"];
const VARIANT: &str = "Variant";
/// Appearance ids a villager's record holds beside its component groups.
const LOOKS: [(&str, u32); 2] = [("MarkVariant", ids::MARK_VARIANT), ("SkinID", ids::SKIN_ID)];
/// The data value of an item that may have any.
const ANY_DATA: i16 = i16::MAX;

type Fields = HashMap<String, NBTTag>;

/// Tags of a trader that BDS writes and this server does nothing with.
const UNUSED: [&str; 4] = [
    "HasResupplied",
    "NearbyCuredDiscount",
    "NearbyCuredDiscountTimeStamp",
    "Riches",
];

/// The value of each of [`UNUSED`] in the record the mob was loaded from: it goes back
/// as it was.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub struct Unused([Option<NBTTag>; UNUSED.len()]);

/// The value of `UNUSED[index]` of a trader that did not come with one: whether a
/// villager has resupplied since it may (`minecraft:trade_resupply`).
fn unused(index: usize, worked: bool) -> NBTTag {
    match index {
        0 => NBTTag::Byte(tag::Byte(u8::from(worked))),
        _ => int(0),
    }
}

fn int(value: impl TryInto<i32>) -> NBTTag {
    NBTTag::Int(tag::Int(value.try_into().unwrap_or(i32::MAX)))
}

fn item(stack: &ItemStack) -> NBTTag {
    item_nbt(&GearItem {
        stack: stack.clone(),
        picked_up: false,
    })
}

/// A wanted item at the count `count`.
fn wanted(cost: &Cost, count: u8) -> NBTTag {
    let stack = cost.item.clone().with_count(count);
    item(&if cost.any_data {
        stack.with_damage(ANY_DATA)
    } else {
        stack
    })
}

/// One offer as a record and the trade screen hold it, its first item at
/// `price`.
pub fn recipe(offer: &Offer, price: u8) -> tag::Compound {
    let also = offer.also.as_ref();
    let mut fields: Fields = [
        ("buyA", wanted(&offer.wants, price)),
        ("buyCountA", int(offer.wants.item.count)),
        ("buyCountB", int(also.map_or(0, |cost| cost.item.count))),
        ("demand", int(offer.demand)),
        ("maxUses", int(offer.max_uses)),
        (
            "priceMultiplierA",
            NBTTag::Float(tag::Float(offer.wants.price_multiplier)),
        ),
        (
            "priceMultiplierB",
            NBTTag::Float(tag::Float(also.map_or(0.0, |cost| cost.price_multiplier))),
        ),
        (
            "rewardExp",
            NBTTag::Byte(tag::Byte(u8::from(offer.reward_exp))),
        ),
        ("sell", item(&offer.gives)),
        ("tier", int(offer.tier)),
        ("traderExp", int(offer.trader_exp)),
        ("uses", int(offer.uses)),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    if let Some(cost) = also {
        fields.insert("buyB".to_owned(), wanted(cost, cost.item.count));
    }
    tag::Compound(fields)
}

/// The `Offers` compound of `recipes` and the experience each tier needs.
pub fn offers(recipes: Vec<tag::Compound>, requirements: &[u32]) -> tag::Compound {
    let compounds =
        |items: Vec<tag::Compound>| tag::List(items.into_iter().map(NBTTag::Compound).collect());
    let tiers = requirements
        .iter()
        .enumerate()
        .map(|(tier, needed)| tag::Compound([(tier.to_string(), int(*needed))].into()))
        .collect();
    tag::Compound(
        [
            (RECIPES.to_owned(), NBTTag::List(compounds(recipes))),
            (REQUIREMENTS.to_owned(), NBTTag::List(compounds(tiers))),
        ]
        .into(),
    )
}

/// The trade tags of `mob`; of a villager without offers its level alone.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let Some(trades) = world.get::<Trades>(mob) else {
        let dwells = world.get::<DwellerConfig>(mob);
        let level = dwells.filter(|config| config.role == DwellerRole::Inhabitant);
        return level.map_or_else(Vec::new, |_| vec![(TIER, int(0)), (EXPERIENCE, int(0))]);
    };
    let recipes = trades
        .offers
        .iter()
        .map(|offer| recipe(offer, offer.wants.item.count))
        .collect();
    let name = if world.get::<EconomyTradeConfig>(mob).is_some() {
        OFFERS
    } else {
        KEPT_OFFERS
    };
    let mut out = vec![
        (
            name,
            NBTTag::Compound(offers(recipes, &trades.requirements)),
        ),
        (TIER, int(trades.tier)),
        (EXPERIENCE, int(trades.experience)),
        (TABLE, NBTTag::String(tag::String(trades.path.to_string()))),
    ];
    out.extend(CURED.into_iter().zip(trades.cured.map(int)));
    if name == OFFERS {
        let read = world.get::<Unused>(mob);
        let worked = world.get::<LastWorked>(mob).is_some();
        let resupplies = world
            .get::<DefinitionState>(mob)
            .is_some_and(|state| state.has_actor_component(ActorComponent::TradeResupply));
        let tags = UNUSED.into_iter().enumerate();
        let tags = tags.filter(|(index, _)| *index != 0 || resupplies);
        out.extend(tags.map(|(index, name)| {
            let read = read.and_then(|read| read.0[index].clone());
            (name, read.unwrap_or_else(|| unused(index, worked)))
        }));
    }
    out
}

fn wrong(name: &'static str, kind: &'static str) -> ActorDecodeError {
    ActorDecodeError::WrongType { name, kind }
}

/// The Int `name`, 0 when it is missing.
fn number(fields: &Fields, name: &'static str) -> Result<i32, ActorDecodeError> {
    match fields.get(name) {
        None => Ok(0),
        Some(NBTTag::Int(value)) => Ok(value.0),
        Some(_) => Err(wrong(name, "an Int")),
    }
}

fn count(fields: &Fields, name: &'static str) -> Result<u32, ActorDecodeError> {
    Ok(u32::try_from(number(fields, name)?).unwrap_or(0))
}

/// An offer of a record; `None` for one that lacks an item.
fn read_offer(world: &World, recipe: &NBTTag) -> Result<Option<Offer>, ActorDecodeError> {
    let NBTTag::Compound(tag::Compound(fields)) = recipe else {
        return Err(wrong(RECIPES, "a list of Compounds"));
    };
    let stack = |name: &'static str| match fields.get(name) {
        None => Ok(None),
        Some(item) => match read_item(world, item, name) {
            Ok((stack, _)) => Ok((!stack.is_empty()).then_some(stack)),
            Err(error) => Err(ActorDecodeError::from(error)),
        },
    };
    let multiplier = |name: &'static str| match fields.get(name) {
        Some(NBTTag::Float(value)) if value.0.is_finite() => value.0,
        _ => 0.0,
    };
    let cost = |name, counted, scale| -> Result<Option<Cost>, ActorDecodeError> {
        let base = u8::try_from(count(fields, counted)?).unwrap_or(0);
        Ok(stack(name)?.map(|stack: ItemStack| {
            let any_data = stack.damage == ANY_DATA;
            let base = if base == 0 { stack.count } else { base };
            let stack = stack.with_count(base);
            Cost {
                item: if any_data {
                    stack.with_damage(0)
                } else {
                    stack
                },
                any_data,
                price_multiplier: multiplier(scale),
            }
        }))
    };
    let also = cost("buyB", "buyCountB", "priceMultiplierB")?;
    if also.is_none() && count(fields, "buyCountB")? > 0 {
        return Ok(None);
    }
    let (Some(wants), Some(gives)) = (
        cost("buyA", "buyCountA", "priceMultiplierA")?,
        stack("sell")?,
    ) else {
        return Ok(None);
    };
    let max_uses = count(fields, "maxUses")?;
    Ok(Some(Offer {
        wants,
        also,
        gives,
        tier: count(fields, "tier")? as usize,
        uses: count(fields, "uses")?.min(max_uses),
        max_uses,
        trader_exp: count(fields, "traderExp")?,
        reward_exp: matches!(fields.get("rewardExp"), Some(NBTTag::Byte(value)) if value.0 != 0),
        demand: number(fields, "demand")?,
    }))
}

/// Give a restored `mob` the offers and level `fields` has.
pub fn restore(world: &mut World, mob: Entity, fields: &Fields) -> Result<(), ActorDecodeError> {
    if UNUSED.iter().any(|name| fields.contains_key(*name)) {
        let read = std::array::from_fn(|index| {
            let read = fields.get(UNUSED[index])?;
            let fits = match index {
                0 => matches!(read, NBTTag::Byte(_)),
                _ => matches!(read, NBTTag::Int(_)),
            };
            fits.then(|| read.clone())
        });
        world.entity_mut(mob).insert(Unused(read));
    }
    if world.get::<DwellerConfig>(mob).is_some() {
        take_up_profession(world, mob, number(fields, VARIANT)?, fields);
    }
    let config = world.get::<EconomyTradeConfig>(mob).cloned();
    let saved = match fields.get(OFFERS).or_else(|| fields.get(KEPT_OFFERS)) {
        None => return Ok(()),
        Some(NBTTag::Compound(offers)) => &offers.0,
        Some(_) => return Err(wrong(OFFERS, "a Compound")),
    };
    let recipes = match saved.get(RECIPES) {
        None => return Ok(()),
        Some(NBTTag::List(recipes)) => &recipes.0,
        Some(_) => return Err(wrong(OFFERS, "a Compound with a list")),
    };
    let path: Arc<str> = match (fields.get(TABLE), &config) {
        (Some(NBTTag::String(path)), _) => Arc::from(path.0.as_str()),
        (Some(_), _) => return Err(wrong(TABLE, "a String")),
        (None, Some(config)) => config.path.clone(),
        // Offers of nobody knows which trade.
        (None, None) => return Ok(()),
    };
    let offers = recipes
        .iter()
        .take(MAX_OFFERS)
        .filter_map(|recipe| match read_offer(world, recipe) {
            // It costs the offer, unless that has things nobody knows here.
            Err(error @ ActorDecodeError::WrongType { .. }) => {
                tracing::warn!(%error, "A villager comes back without one of its offers");
                None
            }
            offer => offer.transpose(),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let requirements = match &config {
        Some(config) if config.path == path => requirements(config),
        _ => Tables::of(world)
            .trades
            .get(&*path)
            .map(|table| {
                let tiers = table.tiers.iter();
                tiers.map(|tier| tier.total_exp_required).collect()
            })
            .unwrap_or_default(),
    };
    let mut cured = [0; 2];
    for (kind, name) in cured.iter_mut().zip(CURED) {
        *kind = number(fields, name)?.min(0);
    }
    let last_tier = requirements.len().saturating_sub(1);
    let trades = Trades {
        path,
        offers,
        tier: (count(fields, TIER)? as usize).min(last_tier),
        experience: count(fields, EXPERIENCE)?,
        requirements,
        cured,
    };
    let mut entity = world.entity_mut(mob);
    entity.insert(trades);
    show_level(&mut entity);
    Ok(())
}

/// A record can name the base definition alone (the published villager does)
/// and its profession only by `Variant`: the mob takes up the profession
/// whose component group shows that variant, and its looks.
fn take_up_profession(world: &mut World, mob: Entity, variant: i32, fields: &Fields) {
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        for (name, key) in LOOKS {
            if let Some(NBTTag::Int(value)) = fields.get(name) {
                metadata.set_int(key, value.0);
            }
        }
    }
    let shown = world
        .get::<DefinitionState>(mob)
        .is_none_or(|state| state.has_actor_component(ActorComponent::Variant));
    if shown || !fields.contains_key(VARIANT) {
        return;
    }
    let Some(kind) = world.get::<MobKind>(mob).map(|kind| Arc::clone(&kind.0)) else {
        return;
    };
    let group = kind.source.component_groups.iter().find(|(_, body)| {
        body.get(ActorComponent::Variant.name())
            .and_then(|shown| shown.get("value")?.as_i64())
            == Some(i64::from(variant))
    });
    let Some((name, body)) = group else {
        return;
    };
    let profession = body
        .get(ActorComponent::Dweller.name())
        .and_then(|dweller| dweller.get("preferred_profession")?.as_str());
    let event = profession.and_then(|name| crate::entity::mob::village::becomes(&kind, name));
    match (event, kind.definition.group(name)) {
        (Some(event), _) => {
            if let Err(error) = crate::entity::mob::events::fire_event(world, mob, &event, None) {
                warn!(%error, "a restored villager cannot take up its profession");
            }
        }
        (None, Some(group)) => {
            let _ = queue_group_change(world, mob, GroupChange::Add(group));
        }
        (None, None) => {}
    }
    apply_pending_definition(world, mob);
}
