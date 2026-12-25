//! `minecraft:behavior.charge_held_item`: a mob with a target and an
//! unloaded crossbow in its main hand loads it (`USINGITEM`, the player's
//! load time and loading sounds), and its ranged attack waits for the
//! loaded weapon. The bolt sits in the item's `chargedItem`, which the
//! client's piglin draws, and goes with the shot (`crossbow.shoot`).
//!
//! Not measured: a mob's load time and sounds, and whether it may walk
//! while it loads (it may here). Quick Charge does not shorten the load.

use bevy_ecs::prelude::*;

use super::goals::GoalContext;
use crate::entity::mob::components::ChargeHeldItemGoal;
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::server::game::item_use::ranged::{
    CROSSBOW_LOAD_TICKS, Drawn, charged, drawn, with_charge,
};

impl GoalContext<'_> {
    /// The mob holds a crossbow, loaded or not.
    fn crossbow_loaded(&self) -> Option<bool> {
        let stack = mainhand(self.world, self.entity)?;
        (drawn(stack.item_id()) == Some(Drawn::Crossbow)).then(|| charged(stack))
    }

    /// Whether the ranged attack may shoot: a mob that charges its weapon
    /// needs it charged.
    pub(super) fn weapon_ready(&self) -> bool {
        self.config::<ChargeHeldItemGoal>().is_none() || self.crossbow_loaded() == Some(true)
    }

    pub(super) fn charge_item_can_start(&self) -> bool {
        self.config::<ChargeHeldItemGoal>().is_some()
            && self.states.targets.target.is_some()
            && self.crossbow_loaded() == Some(false)
    }

    pub(super) fn charge_item_start(&mut self) {
        self.states.charge_item_ticks = 0;
        self.effects.using_item = Some(true);
    }

    pub(super) fn charge_item_tick(&mut self) {
        self.states.charge_item_ticks += 1;
        let sound = match self.states.charge_item_ticks {
            5 => "crossbow.loading.start",
            15 => "crossbow.loading.middle",
            CROSSBOW_LOAD_TICKS => {
                self.effects.hand = Some(super::HandWork::Load);
                "crossbow.loading.end"
            }
            _ => return,
        };
        self.effects.sounds.push(sound.into());
    }

    pub(super) fn charge_item_stop(&mut self) {
        self.effects.using_item = Some(false);
    }
}

/// Put a bolt on the crossbow in `mob`'s main hand, or take it off;
/// returns whether that changed the weapon.
pub(crate) fn set_loaded(world: &mut World, mob: Entity, loaded: bool) -> bool {
    let Some(mut equipment) = world.get_mut::<MobEquipment>(mob) else {
        return false;
    };
    let held = equipment.item(GearSlot::Mainhand).clone();
    if drawn(held.stack.item_id()) != Some(Drawn::Crossbow) || charged(&held.stack) == loaded {
        return false;
    }
    equipment.set(
        GearSlot::Mainhand,
        with_charge(&held.stack, loaded),
        held.picked_up,
    );
    true
}

/// `shooter` shot: a loaded crossbow is empty again and heard.
pub(crate) fn fired(world: &mut World, shooter: Entity) {
    if set_loaded(world, shooter, false)
        && let Some(centre) = body_centre(world, shooter)
    {
        play_level_sound(world, Some(shooter), centre, "crossbow.shoot", -1);
    }
}
