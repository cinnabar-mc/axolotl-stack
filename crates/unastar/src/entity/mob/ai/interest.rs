//! `minecraft:behavior.trade_interest`: a trader looks at a player who holds
//! something it buys, and holds up what it would give for it.
//!
//! Where several offers take the item it shows one after the other, as the
//! published component says. The item it holds up is only shown
//! (`MobEquipment::show`): it is not there to drop, to save or to take along
//! when the trader turns into something else.
//!
//! Provisional: an offer counts when either of its two prices is the item held
//! and the trader can serve it now, and a trader looks for a player twice a
//! second.

use bevy_ecs::prelude::*;

use super::goals::GoalContext;
use super::nearby::PlayerView;
use crate::entity::components::GameMode;
use crate::entity::mob::components::trader::TradeInterestGoal;
use crate::entity::mob::components::village::EconomyTradeConfig;
use crate::entity::mob::constants::LOOK_AT_PLAYER_HEAD_TURN;
use crate::entity::mob::events::held_item;
use crate::entity::mob::gear::MobEquipment;
use crate::entity::mob::trade::{self, Trades};

/// Ticks between two looks for a player.
const LOOK_TICKS: u64 = 10;
/// The most players near it that one look asks what they hold.
const PLAYERS_A_LOOK: usize = 8;

/// Runtime state of the trade-interest goal.
#[derive(Debug, Default)]
pub struct InterestState {
    player: Option<Entity>,
    /// Ticks it has gone on, and since the player last held what it buys.
    ran: u32,
    idle: u32,
    /// The offer whose item it shows, and for how long.
    shown: Option<usize>,
    shown_for: u32,
    /// The next tick it may start.
    ready_at: u64,
}

/// What the goal asks of the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterestWork {
    /// Draw the trader's offers: nobody has asked for them yet.
    Stock,
    /// Hold up what this offer gives.
    Show(usize),
    PutAway,
}

/// The offers of `trader` that take what `player` holds.
fn offers_for(world: &World, trader: Entity, player: Entity) -> Vec<usize> {
    let (Some(trades), Some(held)) = (world.get::<Trades>(trader), held_item(world, player)) else {
        return Vec::new();
    };
    let offers = trades.offers.iter().enumerate();
    offers
        .filter(|(_, offer)| {
            let takes = offer.wants.accepts(held)
                || offer.also.as_ref().is_some_and(|cost| cost.accepts(held));
            takes && offer.tier <= trades.tier && offer.uses_left() > 0
        })
        .map(|(index, _)| index)
        .collect()
}

impl GoalContext<'_> {
    /// Whether the mob is free to show something.
    fn may_show(&self) -> bool {
        !self.trading()
            && !self.states.potion.drinking()
            && self.config::<EconomyTradeConfig>().is_some()
    }

    pub(super) fn interest_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<TradeInterestGoal>() else {
            return false;
        };
        if self.tick < self.states.interest.ready_at || !self.may_show() {
            return false;
        }
        self.states.interest.ready_at = self.tick + LOOK_TICKS;
        let (world, feet) = (self.world, self.body.feet);
        let mut near: Vec<&PlayerView> = self
            .nearby
            .players_within(feet, goal.radius)
            .filter(|player| {
                held_item(world, player.entity).is_some()
                    && world.get::<GameMode>(player.entity) != Some(&GameMode::Spectator)
            })
            .collect();
        if near.is_empty() {
            return false;
        }
        if self.config::<Trades>().is_none() {
            self.effects.interest = Some(InterestWork::Stock);
            return false;
        }
        near.sort_by(|a, b| {
            let distance = |player: &PlayerView| player.feet.distance_squared(feet);
            distance(a).total_cmp(&distance(b))
        });
        let customer = near
            .iter()
            .take(PLAYERS_A_LOOK)
            .map(|player| player.entity)
            .find(|&player| !offers_for(world, self.entity, player).is_empty());
        self.states.interest.player = customer;
        customer.is_some()
    }

    pub(super) fn interest_start(&mut self) {
        let state = &mut self.states.interest;
        (state.ran, state.idle, state.shown) = (0, 0, None);
    }

    pub(super) fn interest_can_continue(&self) -> bool {
        let state = &self.states.interest;
        self.config::<TradeInterestGoal>().is_some_and(|goal| {
            state.player.is_some()
                && state.ran < goal.interest_ticks
                && state.idle < goal.remove_ticks
        }) && self.may_show()
    }

    pub(super) fn interest_tick(&mut self) {
        let (Some(goal), Some(player)) = (
            self.config::<TradeInterestGoal>(),
            self.states.interest.player,
        ) else {
            return;
        };
        let view = PlayerView::of(self.world, player)
            .filter(|view| view.feet.distance(self.body.feet) <= goal.radius);
        let offers = match view {
            Some(view) => {
                self.look.look_at(view.eye, LOOK_AT_PLAYER_HEAD_TURN);
                offers_for(self.world, self.entity, player)
            }
            None => Vec::new(),
        };
        let state = &mut self.states.interest;
        state.ran += 1;
        let Some(&first) = offers.first() else {
            state.idle += 1;
            return;
        };
        state.idle = 0;
        state.shown_for += 1;
        let next = match state.shown {
            Some(shown) if offers.contains(&shown) && state.shown_for < goal.switch_ticks => return,
            Some(shown) => offers.iter().copied().find(|offer| *offer > shown),
            None => None,
        }
        .unwrap_or(first);
        state.shown_for = 0;
        if state.shown.replace(next) != Some(next) {
            self.effects.interest = Some(InterestWork::Show(next));
        }
    }

    pub(super) fn interest_stop(&mut self) {
        let cooldown = self
            .config::<TradeInterestGoal>()
            .map_or(0, |goal| goal.cooldown_ticks);
        let state = &mut self.states.interest;
        state.player = None;
        state.ready_at = self.tick + cooldown;
        if state.shown.take().is_some() {
            self.effects.interest = Some(InterestWork::PutAway);
        }
    }
}

/// Do the goal's `work` for `mob`, after the AI tick that asked for it.
pub(super) fn finish(world: &mut World, mob: Entity, work: InterestWork) {
    let shown = match work {
        InterestWork::Stock => {
            trade::stock(world, mob);
            return;
        }
        InterestWork::Show(index) => world
            .get::<Trades>(mob)
            .and_then(|trades| trades.offers.get(index))
            .map(|offer| offer.gives.clone()),
        InterestWork::PutAway => None,
    };
    let mut entity = world.entity_mut(mob);
    let mut equipment = entity.take::<MobEquipment>().unwrap_or_default();
    equipment.show(shown);
    entity.insert(equipment);
}
