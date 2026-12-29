//! What a villager sells: its offers, their prices and uses, and its trade
//! level (`minecraft:economy_trade_table`). The trade screen is
//! `server::game::trading`; saved traders are in [`record`].
//!
//! A trader's offers of every tier are drawn from its table
//! ([`unastar_rules::trade`]) when it takes up its work, or when someone first opens
//! its screen, and kept with it. Those above its tier are shown and refused.
//!
//! A cartographer's explorer map is made when someone first opens its screen
//! ([`make_maps`]) and saved in its offer: every buyer gets a copy of the same map,
//! which is to lead to the place nearest to who sees it first. A villager that nobody
//! looks at makes none, however often it changes its work. Provisional, no trade of BDS
//! is captured. A map to a structure the world's generator does not make is not offered.
//!
//! # Prices
//!
//! Only the first item wanted changes its price, as BDS 1.26.51 shows it
//! (`measured/technical/trading.json`, and `cure.json` for what a cure leaves):
//!
//! `count + ⌊count × multiplier × max(0, demand)⌋ − ⌊multiplier × gossip⌋ − hero`,
//! at least 1 and at most a stack, where `gossip` is what cures left on the
//! trader (the minor kind once, the major kind [`MAJOR_GOSSIP_WEIGHT`]
//! times) and `hero` is 30% of the count and 6.25% more for each level of
//! Hero of the Village after the first, at least 1. The component's
//! `hero_demand_discount` has no part in BDS's prices.
//!
//! A cure also earns the traders within [`NEIGHBOUR_REACH`] blocks minor gossip
//! (`nearby_cured_discount`).
//!
//! # Restocking and tiers
//!
//! `minecraft:trade_resupply`, which a villager's work gives it, clears the
//! uses and moves each demand by the uses made less those left, never below 0
//! (measured). A trader that
//! has the experience for its next tier reaches it [`LEVEL_UP_TICKS`] after
//! its customer left, with ten seconds of regeneration.

pub mod record;

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::world::EntityWorldMut;
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::EnumsActorEvent;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use tracing::warn;
use unastar_rules::loot::LootDrop;
use unastar_rules::trade::{DrawnCost, DrawnTrade};
use zuri_nbt::{NBTTag, tag};

use super::components::village::EconomyTradeConfig;
use super::constants::DYE_ITEMS;
use super::events::MobFacts;
use super::interaction::interact::broadcast_actor_event;
use super::state::Dead;
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{ActiveEffect, EffectType, Effects, Position};
use crate::entity::definition::metadata::EntityMetadata;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::server::game::maps::{explorer_map, leads_somewhere, unmade, unmade_leads_to};
use crate::server::game::types::ItemRegistryResource;
use crate::server::game::{LootContext, loot_stacks};

/// How far from a cured villager others hear of it. Provisional: the component
/// says "nearby".
const NEIGHBOUR_REACH: f64 = 16.0;
/// How much a point of major positive gossip counts beside a minor one.
const MAJOR_GOSSIP_WEIGHT: i32 = 5;
/// Hero of the Village: the share of a price it takes off, and the share each
/// level after the first adds.
const HERO_DISCOUNT: f64 = 0.3;
const HERO_DISCOUNT_PER_LEVEL: f64 = 0.0625;
/// Ticks from the end of a trade to the trader's next tier.
pub const LEVEL_UP_TICKS: u64 = 40;
/// Ticks of regeneration a new tier gives.
const LEVEL_UP_REGENERATION: u32 = 200;
/// The most offers a trader holds, whatever its table or its record says: a
/// bound on what one screen costs.
pub const MAX_OFFERS: usize = 64;

/// An item an offer wants.
#[derive(Debug, Clone, PartialEq)]
pub struct Cost {
    /// The item, at the count it costs before any change.
    pub item: ItemStack,
    /// Any data value of the item will do (saved as 32767).
    pub any_data: bool,
    pub price_multiplier: f32,
}

impl Cost {
    /// Whether `stack` is the item wanted. Its count and user data are not
    /// looked at.
    pub fn accepts(&self, stack: &ItemStack) -> bool {
        !stack.is_empty()
            && stack.item_id() == self.item.item_id()
            && (self.any_data || stack.damage == self.item.damage)
    }
}

/// One offer.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub wants: Cost,
    /// The second item wanted; its price never changes.
    pub also: Option<Cost>,
    pub gives: ItemStack,
    pub tier: usize,
    pub uses: u32,
    pub max_uses: u32,
    pub trader_exp: u32,
    /// The player gets experience for it.
    pub reward_exp: bool,
    pub demand: i32,
}

impl Offer {
    /// The count the first item costs a player with Hero of the Village at
    /// `hero` (its amplifier) from a trader with `gossip`.
    pub fn price(&self, gossip: i32, hero: Option<u8>) -> u8 {
        let count = f64::from(self.wants.item.count);
        let multiplier = f64::from(self.wants.price_multiplier);
        let raised = (count * multiplier * f64::from(self.demand.max(0))).floor();
        let known = (multiplier * f64::from(gossip.max(0))).floor();
        let thanked = hero.map_or(0.0, |level| {
            let share = HERO_DISCOUNT + HERO_DISCOUNT_PER_LEVEL * f64::from(level);
            (count * share).floor().max(1.0)
        });
        let most = f64::from(self.wants.item.max_stack_size().max(1));
        (count + raised - known - thanked).clamp(1.0, most) as u8
    }

    pub fn uses_left(&self) -> u32 {
        self.max_uses.saturating_sub(self.uses)
    }
}

/// A trader's offers and level.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Trades {
    /// The table the offers were drawn from. A mob whose
    /// `minecraft:economy_trade_table` names another one, or that has none (a
    /// zombie villager), does not trade them.
    pub path: Arc<str>,
    pub offers: Vec<Offer>,
    pub tier: usize,
    pub experience: u32,
    /// The experience that unlocks each tier.
    pub requirements: Vec<u32>,
    /// The minor and major gossip of cures, negative as they are saved.
    pub cured: [i32; 2],
}

impl Trades {
    /// The gossip that lowers prices.
    pub fn gossip(&self) -> i32 {
        let [minor, major] = self.cured;
        major
            .saturating_mul(MAJOR_GOSSIP_WEIGHT)
            .saturating_add(minor)
            .saturating_neg()
    }

    /// The offers can be used again; what sold well costs more from now on.
    pub fn restock(&mut self) {
        for offer in &mut self.offers {
            let used = i32::try_from(offer.uses).unwrap_or(i32::MAX);
            let left = i32::try_from(offer.uses_left()).unwrap_or(i32::MAX);
            let demand = offer.demand.saturating_add(used).saturating_sub(left);
            offer.demand = demand.max(0);
            offer.uses = 0;
        }
    }

    /// The offer at `index` was used `times` times.
    pub fn sold(&mut self, index: usize, times: u32) {
        if let Some(offer) = self.offers.get_mut(index) {
            offer.uses = offer.uses.saturating_add(times).min(offer.max_uses);
            let earned = offer.trader_exp.saturating_mul(times);
            self.experience = self.experience.saturating_add(earned);
        }
    }

    /// Whether the trader has the experience for its next tier.
    pub fn outgrown_tier(&self) -> bool {
        self.requirements
            .get(self.tier + 1)
            .is_some_and(|needed| self.experience >= *needed)
    }

    /// The tier its experience is enough for, which its screen shows and sells
    /// before the villager celebrates it.
    pub fn reached_tier(&self) -> usize {
        let earned = self
            .requirements
            .iter()
            .rposition(|needed| self.experience >= *needed);
        earned.unwrap_or(0).max(self.tier)
    }

    /// Whether anyone ever traded with it: until then a villager may change
    /// its profession.
    pub fn is_novice(&self) -> bool {
        self.tier == 0 && self.experience == 0
    }
}

/// The player a trader has its screen open for, and the prices it was shown.
/// One at a time: nobody else is served meanwhile.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Customer {
    pub player: Entity,
    /// The count of the first item of each offer.
    pub prices: Vec<u8>,
    /// The tick the screen opened.
    pub since: u64,
}

/// The tick a trader reaches its next tier.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LevelUpAt(pub u64);

/// Show viewers the level of a trader: its tier (the badge), the tiers there
/// are and its experience.
pub fn show_level(entity: &mut EntityWorldMut<'_>) {
    let most = entity
        .get::<EconomyTradeConfig>()
        .map_or(0, |config| config.table.tiers.len().saturating_sub(1));
    let (tier, experience) = entity
        .get::<Trades>()
        .map_or((0, 0), |trades| (trades.tier, trades.experience));
    let Some(mut metadata) = entity.get_mut::<EntityMetadata>() else {
        return;
    };
    metadata.set_int(ids::TRADE_TIER, tier as i32);
    metadata.set_int(ids::MAX_TRADE_TIER, most as i32);
    metadata.set_int(ids::TRADE_EXPERIENCE, experience as i32);
}

/// Whether `mob` trades: with its offers drawn if they were not yet.
pub fn stock(world: &mut World, mob: Entity) -> bool {
    let Some(config) = world.get::<EconomyTradeConfig>(mob).cloned() else {
        return false;
    };
    if world
        .get::<Trades>(mob)
        .is_some_and(|trades| trades.path == config.path)
    {
        return true;
    }
    let seed = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<u64>();
    let mut rng = StdRng::seed_from_u64(seed);
    let items = world
        .get_resource::<ItemRegistryResource>()
        .map(|items| items.0.clone());
    let context = LootContext {
        items: items.as_deref(),
        ..LootContext::default()
    };
    let facts = MobFacts {
        world,
        entity: mob,
        other: None,
    };
    let maps = |to: &str| leads_somewhere(world, to);
    let drawn = match unastar_rules::trade::draw(config.table, &facts, &context, &maps, &mut rng) {
        Ok(drawn) => drawn,
        Err(error) => {
            warn!(table = %config.path, %error, "trade table cannot be drawn from");
            return false;
        }
    };
    let offers = drawn
        .into_iter()
        .take(MAX_OFFERS)
        .filter_map(|trade| offer(world, trade))
        .collect();
    let mut entity = world.entity_mut(mob);
    entity.insert(Trades {
        path: config.path.clone(),
        offers,
        tier: 0,
        experience: 0,
        requirements: requirements(&config),
        cured: [0; 2],
    });
    show_level(&mut entity);
    true
}

/// Make the explorer maps `mob` offers that are not made yet. One this world cannot
/// make is not offered any more.
pub fn make_maps(world: &mut World, mob: Entity) {
    let Some(trades) = world.get::<Trades>(mob) else {
        return;
    };
    let mut missing = trades.offers.iter().map(|offer| &offer.gives);
    if !missing.any(|gives| unmade_leads_to(gives).is_some()) {
        return;
    }
    let offers = trades.offers.iter().filter_map(|offer| {
        let mut offer = offer.clone();
        if let Some(destination) = unmade_leads_to(&offer.gives) {
            offer.gives = explorer_map(world, destination)?;
        }
        Some(offer)
    });
    let offers = offers.collect();
    if let Some(mut trades) = world.get_mut::<Trades>(mob) {
        trades.offers = offers;
    }
}

/// The experience each tier of the config's table asks for.
pub fn requirements(config: &EconomyTradeConfig) -> Vec<u32> {
    config
        .table
        .tiers
        .iter()
        .map(|tier| tier.total_exp_required)
        .collect()
}

fn offer(world: &World, trade: DrawnTrade) -> Option<Offer> {
    let DrawnTrade {
        tier,
        wants,
        gives,
        dye,
        trader_exp,
        max_uses,
        reward_exp,
    } = trade;
    let mut costs = wants.into_iter().map(|want| cost(world, want));
    let wants = costs.next()??;
    let also = match costs.next() {
        Some(second) => Some(second?),
        None => None,
    };
    let map = gives.explorer_map.as_deref();
    let map = map.map(|destination| unmade(world, destination));
    let mut gives = match map {
        Some(map) => map?,
        None => stack(world, gives)?,
    };
    if let Some(colour) = dye {
        gives = dyed(&gives, colour);
    }
    Some(Offer {
        wants,
        also,
        gives,
        tier,
        uses: 0,
        max_uses,
        trader_exp,
        reward_exp,
        demand: 0,
    })
}

fn cost(world: &World, want: DrawnCost) -> Option<Cost> {
    Some(Cost {
        item: stack(world, want.item)?,
        any_data: want.any_data,
        price_multiplier: want.price_multiplier,
    })
}

/// One stack of what was drawn, at most a full one.
fn stack(world: &World, drop: LootDrop) -> Option<ItemStack> {
    loot_stacks(world, vec![drop])
        .into_iter()
        .next()
        .filter(|stack| !stack.is_empty())
}

/// `stack` (leather armour) in the colour of dye `colour`.
fn dyed(stack: &ItemStack, colour: u8) -> ItemStack {
    let Some(argb) = DYE_ITEMS
        .get(usize::from(colour))
        .and_then(|dye| crate::server::game::signs::dye_color(dye))
    else {
        return stack.clone();
    };
    let mut compound = item_tag(stack).unwrap_or_default();
    compound
        .0
        .insert("customColor".to_owned(), NBTTag::Int(tag::Int(argb)));
    with_item_tag(stack, compound)
}

/// The prices of every offer of `mob` for `player`.
pub fn prices_for(world: &World, mob: Entity, player: Entity) -> Vec<u8> {
    let Some(trades) = world.get::<Trades>(mob) else {
        return Vec::new();
    };
    let hero = EffectType::from_name("village_hero")
        .and_then(|effect| world.get::<Effects>(player)?.get(effect))
        .map(|active| active.level);
    let gossip = trades.gossip();
    trades
        .offers
        .iter()
        .map(|offer| offer.price(gossip, hero))
        .collect()
}

/// A trader whose customer left: it may have earned its next tier.
pub fn served(world: &mut World, mob: Entity) {
    if world.get::<Trades>(mob).is_some_and(Trades::outgrown_tier) {
        let now = world.resource::<TickCounter>().current;
        world
            .entity_mut(mob)
            .insert(LevelUpAt(now + LEVEL_UP_TICKS));
    }
}

/// The living traders nobody trades with, that wait for their next tier.
type IdleTraders = QueryState<(Entity, &'static LevelUpAt), (Without<Customer>, Without<Dead>)>;

/// System (exclusive, `EntityLogicSet`): traders reach their next tier.
pub fn tick_level_ups(world: &mut World, traders: &mut IdleTraders, mut due: Local<Vec<Entity>>) {
    let now = world.resource::<TickCounter>().current;
    due.extend(
        traders
            .iter(world)
            .filter(|(_, at)| at.0 <= now)
            .map(|(mob, _)| mob),
    );
    for mob in due.drain(..) {
        let mut entity = world.entity_mut(mob);
        entity.remove::<LevelUpAt>();
        let Some(mut trades) = entity.get_mut::<Trades>() else {
            continue;
        };
        if !trades.outgrown_tier() {
            continue;
        }
        trades.tier += 1;
        show_level(&mut entity);
        broadcast_actor_event(world, mob, EnumsActorEvent::VillagerHappy, 0);
        crate::entity::effects::give(
            world,
            mob,
            EffectType::REGENERATION,
            ActiveEffect::new(0, LEVEL_UP_REGENERATION),
        );
        // A trade can earn two tiers at once.
        served(world, mob);
    }
}

/// What trading leaves on `mob` when it turns into `into`: its offers and
/// level, for a trader that keeps them (`persist_trades`) and for a zombie
/// villager that was one. A zombie villager that turns into a trader was
/// cured, and that is worth its discounts, also when it never traded.
pub fn carry_over(world: &mut World, mob: Entity, into: Entity) {
    let before = world
        .get::<EconomyTradeConfig>(mob)
        .map(|config| config.persist_trades);
    let kept = world
        .get::<Trades>(mob)
        .filter(|_| before != Some(false))
        .cloned();
    let now = world.get::<EconomyTradeConfig>(into).cloned();
    if let Some(trades) = kept
        && now.as_ref().is_none_or(|config| config.path == trades.path)
    {
        world.entity_mut(into).insert(trades);
    }
    if let Some(config) = now
        && before.is_none()
        && stock(world, into)
        && let Some(mut trades) = world.get_mut::<Trades>(into)
    {
        for kind in 0..2 {
            trades.cured[kind] = trades.cured[kind]
                .saturating_add(config.cured_discount[kind])
                .max(config.max_cured_discount[kind]);
        }
        tell_neighbours(world, into);
    }
    show_level(&mut world.entity_mut(into));
}

/// The traders near the cured `villager` thank its healer too.
fn tell_neighbours(world: &mut World, villager: Entity) {
    let Some(at) = world.get::<Position>(villager).map(|position| position.0) else {
        return;
    };
    let mut traders =
        world.query_filtered::<(Entity, &Position), (With<EconomyTradeConfig>, Without<Dead>)>();
    let near: Vec<Entity> = traders
        .iter(world)
        .filter(|(mob, place)| *mob != villager && place.0.distance(at) <= NEIGHBOUR_REACH)
        .map(|(mob, _)| mob)
        .collect();
    for mob in near {
        if !stock(world, mob) {
            continue;
        }
        let Some([each, most]) = world
            .get::<EconomyTradeConfig>(mob)
            .map(|config| config.nearby_cured_discount)
        else {
            continue;
        };
        if let Some(mut trades) = world.get_mut::<Trades>(mob) {
            // Its own cure may have earned it more.
            let minor = trades.cured[0];
            trades.cured[0] = minor.saturating_add(each).max(most).min(minor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::test_support::stack;

    fn offer(count: u8, multiplier: f32) -> Offer {
        Offer {
            wants: Cost {
                item: stack("minecraft:emerald", count),
                any_data: true,
                price_multiplier: multiplier,
            },
            also: None,
            gives: stack("minecraft:bread", 6),
            tier: 0,
            uses: 0,
            max_uses: 16,
            trader_exp: 2,
            reward_exp: true,
            demand: 0,
        }
    }

    fn trades(offers: Vec<Offer>) -> Trades {
        Trades {
            path: Arc::from("test"),
            offers,
            tier: 0,
            experience: 0,
            requirements: vec![0, 10, 70],
            cured: [0; 2],
        }
    }

    #[test]
    fn prices_follow_demand_gossip_and_heroes_within_a_stack() {
        let mut offer = offer(20, 0.05);
        assert_eq!(offer.price(0, None), 20);
        offer.demand = 4;
        assert_eq!(offer.price(0, None), 24);
        offer.demand = -40;
        assert_eq!(offer.price(0, None), 20);
        // A cure: 25 minor and 20 major gossip.
        let mut cured = trades(vec![offer.clone()]);
        cured.cured = [-25, -20];
        assert_eq!(cured.gossip(), 125);
        assert_eq!(offer.price(cured.gossip(), None), 14);
        assert_eq!(offer.price(0, Some(0)), 14);
        assert_eq!(offer.price(0, Some(4)), 9);
        offer.demand = i32::MAX;
        assert_eq!(offer.price(0, None), 64);
        offer.demand = 0;
        assert_eq!(offer.price(i32::MAX, Some(255)), 1);
    }

    #[test]
    fn restocking_frees_the_uses_and_moves_the_demand() {
        let mut trades = trades(vec![offer(20, 0.05), offer(1, 0.2)]);
        trades.sold(0, 12);
        assert_eq!((trades.offers[0].uses_left(), trades.experience), (4, 24));
        trades.restock();
        assert_eq!((trades.offers[0].uses, trades.offers[0].demand), (0, 8));
        assert_eq!(trades.offers[1].demand, 0, "never below");
        // More uses than there are count as all of them.
        trades.sold(0, 1000);
        assert_eq!(trades.offers[0].uses, 16);
    }

    /// What a cured fletcher asked its healer for each offer, two sessions: 6 less
    /// than before, whatever it cost, and at least 1.
    #[test]
    fn a_cure_takes_off_what_bds_takes_off() {
        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../unastar-data/data/measured/technical/cure.json"
        ))
        .unwrap();
        let mut prices = 0;
        for run in recorded["cases"]["screens"]["only"].as_array().unwrap() {
            for screen in run.as_array().unwrap() {
                let cured = screen[0] == "cured";
                let mut trader = trades(Vec::new());
                trader.cured = if cured { [-25, -20] } else { [0; 2] };
                for recipe in screen[2]["data"]["Recipes"].as_array().unwrap() {
                    let count = recipe["buyCountA"].as_u64().unwrap() as u8;
                    let multiplier = recipe["priceMultiplierA"].as_f64().unwrap() as f32;
                    let ours = offer(count, multiplier).price(trader.gossip(), None);
                    let shown = recipe["buyA"]["Count"].as_u64().unwrap();
                    assert_eq!(u64::from(ours), shown, "{count}, cured: {cured}");
                    prices += 1;
                }
            }
        }
        assert_eq!(prices, 2 * 2 * 10);
    }

    /// Every price, demand and tier on the screens of BDS 1.26.51's fletcher.
    #[test]
    fn prices_are_those_of_bds() {
        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../unastar-data/data/measured/technical/trading.json"
        ))
        .unwrap();
        let mut prices = 0;
        for run in recorded["cases"]["screens"]["only"].as_array().unwrap() {
            let mut used = Vec::new();
            let mut experience = 0;
            for screen in run.as_array().unwrap() {
                let label = screen[0].as_str().unwrap();
                let hero = ["I", "II", "III", "IV", "V"]
                    .iter()
                    .position(|level| label == format!("hero {level}"))
                    .map(|level| level as u8);
                let recipes = screen[2]["data"]["Recipes"].as_array().unwrap();
                let number = |recipe: &serde_json::Value, name: &str| {
                    recipe[name].as_i64().unwrap_or_else(|| panic!("{name}"))
                };
                let offers = recipes.iter().map(|recipe| Offer {
                    demand: number(recipe, "demand") as i32,
                    uses: number(recipe, "uses") as u32,
                    max_uses: number(recipe, "maxUses") as u32,
                    trader_exp: number(recipe, "traderExp") as u32,
                    tier: number(recipe, "tier") as usize,
                    ..offer(
                        number(recipe, "buyCountA") as u8,
                        recipe["priceMultiplierA"].as_f64().unwrap() as f32,
                    )
                });
                let mut trades = Trades {
                    requirements: vec![0, 10, 70, 150, 250],
                    ..trades(offers.collect())
                };
                for (offer, recipe) in trades.offers.iter().zip(recipes) {
                    let shown = number(&recipe["buyA"], "Count");
                    assert_eq!(i64::from(offer.price(0, hero)), shown, "{label}");
                    prices += 1;
                }
                let earned: u32 = trades
                    .offers
                    .iter()
                    .map(|offer| offer.uses * offer.trader_exp)
                    .sum();
                let tier = screen[2]["trader_tier"].as_str().unwrap();
                if label.starts_with("after") {
                    trades.experience = earned;
                    experience = earned;
                    assert_eq!(trades.reached_tier().to_string(), tier, "{label}");
                    trades.restock();
                    used = trades.offers.iter().map(|offer| offer.demand).collect();
                } else if label == "restocked" {
                    let demand: Vec<i32> = trades.offers.iter().map(|offer| offer.demand).collect();
                    assert_eq!(demand, used);
                    // Flint and string were sold since the last screen.
                    trades.experience = experience + 10 + 20;
                    assert_eq!(trades.reached_tier().to_string(), tier);
                }
            }
        }
        assert_eq!(prices, 2 * 12 * 10);
    }

    #[test]
    fn a_tier_opens_with_its_experience_and_the_last_one_never_grows() {
        let mut trades = trades(vec![offer(1, 0.05)]);
        assert!(trades.is_novice() && !trades.outgrown_tier());
        trades.sold(0, 5);
        assert!(trades.outgrown_tier() && !trades.is_novice());
        trades.tier = 2;
        trades.experience = u32::MAX;
        assert!(!trades.outgrown_tier());
    }
}
