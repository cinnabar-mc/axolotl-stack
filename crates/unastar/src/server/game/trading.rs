//! The trade screen of a villager, and what a trade does (`mob::trade` has
//! the offers and their prices).
//!
//! A click opens the screen with `UpdateTrade`: container type 15, the
//! trader, the player and every offer of every tier, each with a `netId`, its
//! place in the list counted from 1. The two items a trade takes lie in slots
//! 4 and 5 of the player's UI container. To trade, the client sends an
//! `ItemStackRequest` with `CraftRecipe` (or `CraftRecipeAuto`, which pays
//! from the inventory) naming that number, takes the price and moves what it
//! gets (`inventory::engine`).
//!
//! The client is only believed about which offer it wants, how often, and
//! where the items are. Prices are those of the [`Customer`] the server keeps
//! with the trader, uses and tiers those of the trader itself.
//!
//! A trader serves one player at a time. The screen closes, and the items in
//! it go back to the player, when either of them dies, leaves or goes too far
//! away, when the trader is hurt, or when it may not trade any more
//! (`behavior.trade_with_player`).
//!
//! The offers, prices, tiers and the experience of a trade are those of BDS
//! 1.26.51 (`measured/technical/trading.json`), which does not send the screen
//! again while it is open. What ends a trade follows the Minecraft Wiki.

use std::cell::Cell;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::bedrock::codec::Nbt;
use jolyne::valentine::{ActorUniqueId, ContainerClosePacket, McpePacket, UpdateTradePacket};
use rand::Rng;
use tracing::warn;
use zuri_nbt::encoding::NetworkLittleEndian;
use zuri_nbt::{NBTTag, tag};

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{ContainerWindows, GameMode, Player, PlayerSession, ScreenKind};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::{target_feet, wire_actor_id};
use crate::entity::mob::components::village::{EconomyTradeConfig, TradeWithPlayerGoal};
use crate::entity::mob::components::village_life::ReceiveLoveGoal;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::interaction::interact::swing_arm;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::state::{Dead, LastHurt, Persistent};
use crate::entity::mob::trade::{self, Cost, Customer, Trades, record};
use crate::entity::mob::village::bed::{Asleep, get_up};
use crate::entity::mob::village::love::Willing;
use crate::entity::mob::village::standing;
use crate::entity::xp_orb::spawn_experience;
use crate::item::ItemStack;
use crate::protection::{Exploit, Protection};

/// `ContainerType` of a trade window.
pub(crate) const TRADE_WINDOW: u8 = 15;
/// Experience of one trade, and what a new tier adds.
const TRADE_EXPERIENCE: std::ops::RangeInclusive<u32> = 3..=6;
const TIER_EXPERIENCE: u32 = 5;
/// The first use of an offer makes a villager want children, and of the others
/// one in this many.
const WILLING_CHANCE: u32 = 5;
/// The sounds of a trader that is addressed and one that sold something
/// (named in the packs' sounds).
const GREETING: &str = "haggle";
const SOLD: &str = "haggle.yes";

/// An offer of the open screen as the engine checks requests against it.
#[derive(Debug)]
pub struct OpenOffer {
    /// What one trade takes: each item and its count.
    pub costs: Vec<(Cost, u8)>,
    pub gives: ItemStack,
    /// The trader has reached the offer's tier, or the world sells the others
    /// too ([`Exploit::LockedOffers`]).
    pub unlocked: bool,
    /// Trades left, counted down by the requests of one packet.
    pub uses_left: Cell<u32>,
}

/// Whether `mob` may trade with `player`: both live, the player is near
/// enough and no spectator, and the mob passes its trade goal's filter.
fn may_trade(world: &World, mob: Entity, player: Entity) -> bool {
    let Some(goal) = world.get::<TradeWithPlayerGoal>(mob) else {
        return false;
    };
    if world.get::<Dead>(mob).is_some()
        || world.get::<EconomyTradeConfig>(mob).is_none()
        || world.get::<Player>(player).is_none()
        || world.get::<GameMode>(player) == Some(&GameMode::Spectator)
    {
        return false;
    }
    // Neither has feet when it is dead.
    let (Some(trader), Some(customer)) = (target_feet(world, mob), target_feet(world, player))
    else {
        return false;
    };
    trader.distance(customer) <= goal.max_distance
        && goal.filter.as_ref().is_none_or(|filter| {
            filter.evaluate(&MobFacts {
                world,
                entity: mob,
                other: Some(player),
            })
        })
}

/// `player` clicked `mob`: open its trade screen. Returns whether the click
/// was one on a trader, also when it cannot serve the player now.
pub(crate) fn open(world: &mut World, player: Entity, mob: Entity) -> bool {
    if world.get::<EconomyTradeConfig>(mob).is_none() {
        return false;
    }
    let busy = world.get::<Customer>(mob).is_some()
        || world
            .get::<ContainerWindows>(player)
            .is_none_or(|windows| windows.open_id().is_some());
    if busy || !may_trade(world, mob, player) {
        return true;
    }
    // Asleep it opens nothing and gets up: BDS 1.26.51's did so each of six times.
    if world.get::<Asleep>(mob).is_some() {
        get_up(world, mob);
        return true;
    }
    if !trade::stock(world, mob) {
        return true;
    }
    trade::make_maps(world, mob);
    let prices = trade::prices_for(world, mob, player);
    if prices.is_empty() {
        return true;
    }
    let since = world.resource::<TickCounter>().current;
    let customer_id = wire_actor_id(world, player);
    let mut trader = world.entity_mut(mob);
    trader.insert((
        Customer {
            player,
            prices,
            since,
        },
        Persistent,
    ));
    if let Some(mut metadata) = trader.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::TRADE_TARGET, customer_id);
    }
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, GREETING, -1);
    }
    let Some(container_id) = world
        .get_mut::<ContainerWindows>(player)
        .map(|mut windows| windows.open(ScreenKind::Trade(mob)))
    else {
        return true;
    };
    if let Some(packet) = offers_packet(world, mob, container_id)
        && let Some(session) = world.get::<PlayerSession>(player)
    {
        let _ = session.send(McpePacket::from(packet));
        // BDS 1.26.51 swings the customer's arm once the offers are out.
        swing_arm(world, player, "interact");
    }
    true
}

/// The offers of `mob` for its customer.
fn offers_packet(world: &World, mob: Entity, container_id: u8) -> Option<UpdateTradePacket> {
    let customer = world.get::<Customer>(mob)?;
    let trades = world.get::<Trades>(mob)?;
    let config = world.get::<EconomyTradeConfig>(mob)?;
    let recipes = trades
        .offers
        .iter()
        .zip(&customer.prices)
        .zip(1..)
        .map(|((offer, price), net_id)| {
            let mut recipe = record::recipe(offer, *price);
            recipe
                .0
                .insert("netId".to_owned(), NBTTag::Int(tag::Int(net_id)));
            recipe
        })
        .collect();
    let mut data = Vec::new();
    let offers = NBTTag::Compound(record::offers(recipes, &trades.requirements));
    if let Err(error) = offers.write(&mut data, NetworkLittleEndian) {
        warn!(?error, "trade offers cannot be written");
        return None;
    }
    Some(UpdateTradePacket {
        container_id,
        type_: TRADE_WINDOW,
        size: 0,
        trader_tier: trades.reached_tier() as i32,
        entity_unique_id: ActorUniqueId {
            actor_unique_id: wire_actor_id(world, mob),
        },
        last_trading_player: ActorUniqueId {
            actor_unique_id: wire_actor_id(world, customer.player),
        },
        display_name: config.display_name.as_ref().into(),
        use_new_trade_screen: true,
        using_economy_trade: true,
        data: Nbt(data.into()),
    })
}

/// The trader whose screen `player` has open.
fn trader_of(world: &World, player: Entity) -> Option<Entity> {
    match world.get::<ContainerWindows>(player)?.screen() {
        ScreenKind::Trade(trader) => Some(trader),
        _ => None,
    }
}

/// The offers `player` may use now; none when its trader is gone or serves
/// someone else.
pub(crate) fn open_offers(world: &World, player: Entity) -> Vec<OpenOffer> {
    let Some(mob) = trader_of(world, player) else {
        return Vec::new();
    };
    let (Some(customer), Some(trades)) = (world.get::<Customer>(mob), world.get::<Trades>(mob))
    else {
        return Vec::new();
    };
    if customer.player != player || !may_trade(world, mob, player) {
        return Vec::new();
    }
    let any_tier = Protection::of(world).allows(Exploit::LockedOffers);
    trades
        .offers
        .iter()
        .zip(&customer.prices)
        .map(|(offer, price)| {
            let also = offer
                .also
                .iter()
                .map(|cost| (cost.clone(), cost.item.count));
            OpenOffer {
                costs: std::iter::once((offer.wants.clone(), *price))
                    .chain(also)
                    .collect(),
                gives: offer.gives.clone(),
                unlocked: any_tier || offer.tier <= trades.reached_tier(),
                uses_left: Cell::new(offer.uses_left()),
            }
        })
        .collect()
}

/// `player` used the offer at `index` `times` times: a committed request took
/// the price and gave the item.
pub(crate) fn sold(world: &mut World, player: Entity, index: usize, times: u32) {
    let Some(mob) = trader_of(world, player) else {
        return;
    };
    let Ok(mut trader) = world.get_entity_mut(mob) else {
        return;
    };
    let Some(mut trades) = trader.get_mut::<Trades>() else {
        return;
    };
    let had_outgrown = trades.outgrown_tier();
    let first_use = trades
        .offers
        .get(index)
        .is_some_and(|offer| offer.uses == 0);
    trades.sold(index, times);
    let new_tier = !had_outgrown && trades.outgrown_tier();
    let next_tier = trades.tier + 1;
    let trading = jolyne::valentine::types::EnumsMinecraftEventingInteractionType::Trading;
    let rewards = trades
        .offers
        .get(index)
        .is_some_and(|offer| offer.reward_exp);
    trade::show_level(&mut trader);
    mark_exchanged(world, mob);
    crate::entity::mob::interaction::leash::interaction_event(world, player, mob, trading);
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let willing = first_use || rng.gen_ratio(1, WILLING_CHANCE);
    if willing && world.get::<ReceiveLoveGoal>(mob).is_some() {
        world.entity_mut(mob).insert(Willing);
    }
    if rewards {
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        let mut experience: u32 = (0..times).map(|_| rng.gen_range(TRADE_EXPERIENCE)).sum();
        if new_tier {
            experience += TIER_EXPERIENCE;
        }
        if let Some(feet) = target_feet(world, mob) {
            spawn_experience(world, feet + glam::DVec3::Y * 0.5, experience);
        }
    }
    if new_tier {
        standing::taught(world, player, mob, next_tier);
    }
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, SOLD, -1);
    }
}

/// The trader's customer is gone: it is free for the next.
pub(crate) fn end(world: &mut World, mob: Entity) {
    let Ok(mut trader) = world.get_entity_mut(mob) else {
        return;
    };
    if trader.take::<Customer>().is_none() {
        return;
    }
    if let Some(mut metadata) = trader.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::TRADE_TARGET, 0);
    }
    trade::served(world, mob);
}

/// System (exclusive, `EntityLogicSet`): close the screens of trades that
/// cannot go on, and free traders whose customer is gone.
pub(crate) fn close_ended_trades(
    world: &mut World,
    traders: &mut QueryState<(Entity, &Customer, Option<&LastHurt>)>,
    windows: &mut QueryState<(Entity, &ContainerWindows)>,
) {
    let open: Vec<(Entity, Entity)> = windows
        .iter(world)
        .filter_map(|(player, windows)| match windows.screen() {
            ScreenKind::Trade(trader) => Some((player, trader)),
            _ => None,
        })
        .collect();
    let served: Vec<(Entity, Entity, bool)> = traders
        .iter(world)
        .map(|(mob, customer, hurt)| {
            let hurt = hurt.is_some_and(|hurt| hurt.tick > customer.since);
            (mob, customer.player, hurt)
        })
        .collect();
    let goes_on = |world: &World, player: Entity, mob: Entity| {
        served.contains(&(mob, player, false)) && may_trade(world, mob, player)
    };
    for &(player, mob) in &open {
        if !goes_on(world, player, mob) {
            close(world, player);
        }
    }
    for &(mob, player, _) in &served {
        if !open.contains(&(player, mob)) || !goes_on(world, player, mob) {
            end(world, mob);
        }
    }
}

/// Close `player`'s trade screen; the items in it stay in its slots.
fn close(world: &mut World, player: Entity) {
    let Some(container_id) = world
        .get_mut::<ContainerWindows>(player)
        .and_then(|mut windows| windows.close())
    else {
        return;
    };
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(McpePacket::from(ContainerClosePacket {
            container_id,
            container_type: TRADE_WINDOW,
            server_initiated_close: true,
        }));
    }
}
