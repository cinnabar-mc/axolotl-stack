//! `minecraft:behavior.drink_potion`: the witch drinks what helps it.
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
//! frozen); a witch killed as it drinks never drops the potion.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use tracing::warn;

use super::goals::GoalContext;
use crate::entity::components::{ActiveEffect, Age};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::DrinkPotionGoal;
use crate::entity::mob::constants::{
    DRINK_SEARCH_INTERVAL_TICKS, DRINK_SEARCH_PHASE, DRINK_SOUND, DRINK_TICKS, POTION_ITEM,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::item::ItemStack;
use crate::server::game::item_use::food::potion_effects;

/// Runtime state of the drink goal.
#[derive(Debug, Default)]
pub struct DrinkState {
    /// The potion `can_start` chose.
    staged: Option<i16>,
    /// The potion being drunk and the ticks left.
    drinking: Option<(i16, u32)>,
    speed_modifier: f32,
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
    /// Take the potion in hand.
    Hold(i16),
    /// It is empty: put it away and feel its effects.
    Drunk(i16),
    /// Interrupted: put it away.
    PutAway,
}

impl GoalContext<'_> {
    pub(super) fn drink_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<DrinkPotionGoal>() else {
            return false;
        };
        let age = self.config::<Age>().map_or(0, |age| age.0);
        if age % DRINK_SEARCH_INTERVAL_TICKS != DRINK_SEARCH_PHASE {
            return false;
        }
        // A mob saved as it drank comes back with the potion in hand.
        if mainhand(self.world, self.entity).is_some_and(|held| held.item_id() == POTION_ITEM) {
            self.effects.potion = Some(PotionWork::PutAway);
        }
        for choice in goal.potions.iter() {
            let wanted = choice.filter.evaluate(&MobFacts {
                world: self.world,
                entity: self.entity,
                other: None,
            });
            if wanted && self.rng.r#gen::<f32>() < choice.chance {
                self.states.potion.staged = Some(choice.potion);
                return true;
            }
        }
        false
    }

    pub(super) fn drink_start(&mut self) {
        let modifier = self
            .config::<DrinkPotionGoal>()
            .map_or(0.0, |goal| goal.speed_modifier);
        let state = &mut self.states.potion;
        let Some(potion) = state.staged.take() else {
            return;
        };
        state.drinking = Some((potion, DRINK_TICKS));
        state.speed_modifier = modifier;
        self.effects.potion = Some(PotionWork::Hold(potion));
    }

    pub(super) fn drink_can_continue(&self) -> bool {
        self.states.potion.drinking() && self.config::<DrinkPotionGoal>().is_some()
    }

    pub(super) fn drink_tick(&mut self) {
        let Some((potion, left)) = &mut self.states.potion.drinking else {
            return;
        };
        if *left > 0 {
            *left -= 1;
            return;
        }
        self.effects.potion = Some(PotionWork::Drunk(*potion));
        self.states.potion.drinking = None;
    }

    pub(super) fn drink_stop(&mut self) {
        if self.states.potion.drinking.take().is_some() {
            self.effects.potion = Some(PotionWork::PutAway);
        }
    }
}

/// Do the drink goal's `work` for `mob`, after the AI tick that asked for it.
pub(super) fn finish(world: &mut World, mob: Entity, work: PotionWork) {
    let (stack, using) = match work {
        PotionWork::Hold(potion) => {
            let Some(mut stack) = crate::server::game::world_stack(world, POTION_ITEM, 1) else {
                warn!("{POTION_ITEM} is not in the item registry");
                return;
            };
            stack.damage = potion;
            (stack, true)
        }
        PotionWork::Drunk(_) | PotionWork::PutAway => (ItemStack::empty(), false),
    };
    let mut entity = world.entity_mut(mob);
    let mut equipment = entity.take::<MobEquipment>().unwrap_or_default();
    equipment.set_drop_chance(GearSlot::Mainhand, using.then_some(0.0));
    equipment.set(GearSlot::Mainhand, stack, false);
    entity.insert(equipment);
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_byte(ids::USING_ITEM, i8::from(using));
    }
    match work {
        PotionWork::Hold(_) => {
            if let Some(centre) = body_centre(world, mob) {
                play_level_sound(world, Some(mob), centre, DRINK_SOUND, -1);
            }
        }
        PotionWork::Drunk(potion) if world.get::<Dead>(mob).is_none() => {
            for &(effect, level, ticks) in potion_effects(potion) {
                crate::entity::effects::give_from_item(
                    world,
                    mob,
                    effect,
                    ActiveEffect::new(level, ticks),
                );
            }
        }
        PotionWork::Drunk(_) | PotionWork::PutAway => {}
    }
}
