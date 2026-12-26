//! `minecraft:behavior.drink_potion`: the witch drinks what helps it, the
//! wandering trader what hides it. `minecraft:behavior.drink_milk`: the trader
//! drinks milk by day, which ends its effects.
//!
//! Measured on BDS 1.26.51 (`docs/research/witch-bds-1.26.51.md`): the mob
//! holds the potion in its main hand for [`DRINK_TICKS`], then an empty
//! hand, and only then gets the potion's effects. Every first drink of the
//! sweep began 17, 23, 29 or 191 ticks after the witch spawned: 5 more than
//! a multiple of 6. So the goal looks for a potion every
//! [`DRINK_SEARCH_INTERVAL_TICKS`] of the mob's age and rolls the `chance`
//! of each potion whose filters pass, in authored order. A drink holds up a
//! `magic` shooter's reload without restarting it (`mob::ai::ranged`): two
//! throws around a drink were 94 ticks apart, 61 and 33.
//!
//! Provisional: the `speed_modifier` is added to the movement speed, so a
//! witch (0.25 − 0.25) stands still while it drinks (the swept witch was
//! frozen); a witch killed as it drinks never drops the potion. Milk takes as
//! long as a potion and is looked for as often. A trader killed as it drinks
//! drops the drink one time in four (Minecraft Wiki), and is heard to vanish and
//! to come back: the vanilla resource pack gives it sounds for both.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::EnumsActorEvent;
use rand::Rng;
use tracing::warn;

use super::goals::GoalContext;
use crate::entity::components::{ActiveEffect, Age, EffectType, Effects};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::DrinkPotionGoal;
use crate::entity::mob::components::trader::DrinkMilkGoal;
use crate::entity::mob::components::village::EconomyTradeConfig;
use crate::entity::mob::constants::{
    APPEAR_SOUND, DRINK_SEARCH_INTERVAL_TICKS, DRINK_SEARCH_PHASE, DRINK_SOUND, DRINK_TICKS,
    MILK_ITEM, MILK_SOUND, POTION_ITEM, TRADER_DRINK_DROP, VANISH_SOUND,
};
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::interaction::interact::broadcast_actor_event;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::item::ItemStack;
use crate::server::game::item_use::food::potion_effects;

/// What a mob drinks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drink {
    /// The potion of this data value.
    Potion(i16),
    Milk,
}

/// Runtime state of the drink goals.
#[derive(Debug, Default)]
pub struct DrinkState {
    /// The drink a goal chose.
    staged: Option<Drink>,
    /// What is being drunk and the ticks left.
    drinking: Option<(Drink, u32)>,
    speed_modifier: f32,
    /// The next tick the mob may look for milk.
    milk_at: u64,
    /// Which ticks of its age it looks for a drink on, once it had one.
    phase: Option<u64>,
}

impl DrinkState {
    pub(super) fn drinking(&self) -> bool {
        self.drinking.is_some()
    }

    /// What drinking adds to the movement speed.
    pub(super) fn speed_modifier(&self) -> f32 {
        if self.drinking() {
            self.speed_modifier
        } else {
            0.0
        }
    }
}

/// What the drink goal asks of the world this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PotionWork {
    /// Take the drink in hand.
    Hold(Drink),
    /// Nearly empty: its viewers see a trader finish it.
    Finishing(Drink),
    /// It is empty: put it away and feel its effects.
    Drunk(Drink),
    /// Interrupted: put it away.
    PutAway,
}

impl GoalContext<'_> {
    /// Whether the mob, which drinks nothing yet, looks for a drink this tick.
    fn looks_for_a_drink(&mut self) -> bool {
        let age = self.config::<Age>().map_or(0, |age| age.0);
        let phase = self.states.potion.phase.unwrap_or(DRINK_SEARCH_PHASE);
        if self.states.potion.drinking() || age % DRINK_SEARCH_INTERVAL_TICKS != phase {
            return false;
        }
        // A mob saved as it drank comes back with the drink in hand.
        if mainhand(self.world, self.entity)
            .is_some_and(|held| [POTION_ITEM, MILK_ITEM].contains(&held.item_id()))
        {
            self.effects.potion = Some(PotionWork::PutAway);
        }
        true
    }

    pub(super) fn drink_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<DrinkPotionGoal>() else {
            return false;
        };
        if !self.looks_for_a_drink() {
            return false;
        }
        for choice in goal.potions.iter() {
            if choice.filter.evaluate(&self.own_facts()) && self.rng.r#gen::<f32>() < choice.chance
            {
                self.states.potion.staged = Some(Drink::Potion(choice.potion));
                return true;
            }
        }
        false
    }

    pub(super) fn milk_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<DrinkMilkGoal>() else {
            return false;
        };
        let wants = self.tick >= self.states.potion.milk_at
            && self.looks_for_a_drink()
            && goal.filter.evaluate(&self.own_facts());
        if wants {
            self.states.potion.staged = Some(Drink::Milk);
        }
        wants
    }

    pub(super) fn drink_start(&mut self) {
        let modifier = self
            .config::<DrinkPotionGoal>()
            .map_or(0.0, |goal| goal.speed_modifier);
        let state = &mut self.states.potion;
        let Some(drink) = state.staged.take() else {
            return;
        };
        state.drinking = Some((drink, DRINK_TICKS));
        state.speed_modifier = match drink {
            Drink::Potion(_) => modifier,
            Drink::Milk => 0.0,
        };
        self.effects.potion = Some(PotionWork::Hold(drink));
    }

    pub(super) fn drink_can_continue(&self) -> bool {
        matches!(self.states.potion.drinking, Some((Drink::Potion(_), _)))
            && self.config::<DrinkPotionGoal>().is_some()
    }

    pub(super) fn milk_can_continue(&self) -> bool {
        matches!(self.states.potion.drinking, Some((Drink::Milk, _)))
            && self.config::<DrinkMilkGoal>().is_some()
    }

    pub(super) fn drink_tick(&mut self) {
        let Some((drink, left)) = &mut self.states.potion.drinking else {
            return;
        };
        if *left > 0 {
            if *left == FINISH_TICKS {
                self.effects.potion = Some(PotionWork::Finishing(*drink));
            }
            *left -= 1;
            return;
        }
        self.effects.potion = Some(PotionWork::Drunk(*drink));
        self.states.potion.drinking = None;
        let age = self.config::<Age>().map_or(0, |age| age.0);
        self.states.potion.phase =
            Some((age + DRINK_SEARCH_AFTER_TICKS) % DRINK_SEARCH_INTERVAL_TICKS);
    }

    pub(super) fn drink_stop(&mut self) {
        if self.states.potion.drinking.take().is_some() {
            self.effects.potion = Some(PotionWork::PutAway);
        }
    }

    pub(super) fn milk_stop(&mut self) {
        self.drink_stop();
        let rest = self
            .config::<DrinkMilkGoal>()
            .map_or(0, |goal| goal.cooldown_ticks);
        self.states.potion.milk_at = self.tick + rest;
    }
}

/// After a drink the first look for another comes this much later, and then every
/// [`DRINK_SEARCH_INTERVAL_TICKS`] again (BDS 1.26.71: the second and third drinks of 60
/// hurt witches ended 2 and 4 ticks later in the rhythm of six than their first,
/// `mob/ai/testdata/bds-1.26.71-witch.json`).
const DRINK_SEARCH_AFTER_TICKS: u64 = 5;

/// A trader's drink sends its actor event this long before its effects (BDS
/// 1.26.51: 29 for a potion 92 ms before the trader vanished, 78 for milk 92 ms
/// before it was back, each recorded once). No recorded witch sent one.
const FINISH_TICKS: u32 = 2;

fn is_hidden(world: &World, mob: Entity) -> bool {
    world
        .get::<Effects>(mob)
        .is_some_and(|effects| effects.has(EffectType::INVISIBILITY))
}

fn say(world: &World, mob: Entity, sound: &str) {
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, sound, -1);
    }
}

/// Do a drink goal's `work` for `mob`, after the AI tick that asked for it.
pub(super) fn finish(world: &mut World, mob: Entity, work: PotionWork) {
    if let PotionWork::Finishing(drink) = work {
        if world.get::<EconomyTradeConfig>(mob).is_some() {
            let event = match drink {
                Drink::Potion(_) => EnumsActorEvent::DrinkPotion,
                Drink::Milk => EnumsActorEvent::DrinkMilk,
            };
            broadcast_actor_event(world, mob, event, 0);
        }
        return;
    }
    let (stack, using) = match work {
        PotionWork::Hold(drink) => {
            let (item, data) = match drink {
                Drink::Potion(potion) => (POTION_ITEM, potion),
                Drink::Milk => (MILK_ITEM, 0),
            };
            let Some(mut stack) = crate::server::game::world_stack(world, item, 1) else {
                warn!("{item} is not in the item registry");
                return;
            };
            stack.damage = data;
            (stack, true)
        }
        PotionWork::Drunk(_) | PotionWork::PutAway | PotionWork::Finishing(_) => {
            (ItemStack::empty(), false)
        }
    };
    let trades = world.get::<EconomyTradeConfig>(mob).is_some();
    let drops = if trades { TRADER_DRINK_DROP } else { 0.0 };
    let mut entity = world.entity_mut(mob);
    let mut equipment = entity.take::<MobEquipment>().unwrap_or_default();
    equipment.set_drop_chance(GearSlot::Mainhand, using.then_some(drops));
    equipment.set(GearSlot::Mainhand, stack, false);
    entity.insert(equipment);
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_byte(ids::USING_ITEM, i8::from(using));
    }
    match work {
        PotionWork::Hold(Drink::Potion(_)) => say(world, mob, DRINK_SOUND),
        PotionWork::Hold(Drink::Milk) => say(world, mob, MILK_SOUND),
        PotionWork::Drunk(drink) if world.get::<Dead>(mob).is_none() => {
            feel(world, mob, drink, trades);
        }
        PotionWork::Drunk(_) | PotionWork::PutAway | PotionWork::Finishing(_) => {}
    }
}

/// `mob` has emptied `drink`.
fn feel(world: &mut World, mob: Entity, drink: Drink, trades: bool) {
    let hidden = is_hidden(world, mob);
    match drink {
        Drink::Potion(potion) => {
            for &(effect, level, ticks) in potion_effects(potion) {
                crate::entity::effects::give_from_item(
                    world,
                    mob,
                    effect,
                    ActiveEffect::new(level, ticks),
                );
            }
        }
        Drink::Milk => {
            crate::entity::effects::clear(world, mob);
        }
    }
    match (hidden, is_hidden(world, mob)) {
        (false, true) if trades => say(world, mob, VANISH_SOUND),
        (true, false) if trades => say(world, mob, APPEAR_SOUND),
        _ => {}
    }
}
