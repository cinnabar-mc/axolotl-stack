//! `minecraft:behavior.charge_held_item`: a mob with a target loads its
//! crossbow, then its ranged goal may shoot it (`mob::ai::ranged`), then it
//! loads again.
//!
//! Loading takes the crossbow's [`load_ticks`] with the player's loading
//! sounds (measured on BDS 1.26.51 players for one without Quick Charge),
//! and the loaded crossbow is the
//! player's (`item_use::ranged::with_charge`), which is what viewers see in
//! the mob's hand.
//!
//! Provisional (no pillager was swept): the mob stands and faces its target
//! as it loads, loads only with a target, and shows it in the `CHARGING`,
//! `USINGITEM` and `CHARGED` flags and the `CHARGE_AMOUNT` actor data as
//! public Java-to-Bedrock bridges set them for the client's pillager.

use bevy_ecs::prelude::*;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use super::goals::GoalContext;
use super::targeting::Candidate;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::{ChargeHeldItemGoal, RangedAttackGoal};
use crate::entity::mob::constants::LOOK_AT_PLAYER_HEAD_TURN;
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::item::ItemStack;
use crate::server::game::item_use::ranged::{
    Drawn, charged, drawn, load_ticks, loading_sound, with_charge,
};

/// Runtime state of the charge goal.
#[derive(Debug, Default)]
pub struct CrossbowState {
    /// Ticks the mob has been loading.
    ticks: u64,
}

/// What the charge goal asks of the world this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossbowWork {
    Start,
    /// A loading sound.
    Sound(&'static str),
    /// Loaded, with the sound that ends the loading.
    Loaded(&'static str),
    /// Interrupted before it was loaded.
    Stop,
}

/// Whether `mob` holds a loaded crossbow; `None` when it holds none.
fn held_crossbow(world: &World, mob: Entity) -> Option<bool> {
    let held = mainhand(world, mob)?;
    (drawn(held.item_id()) == Some(Drawn::Crossbow)).then(|| charged(held))
}

impl GoalContext<'_> {
    /// Whether the ranged goal may shoot: a mob that loads a crossbow only
    /// with a loaded one in hand.
    pub(super) fn weapon_ready(&self) -> bool {
        self.config::<ChargeHeldItemGoal>().is_none()
            || held_crossbow(self.world, self.entity) == Some(true)
    }

    fn loading_target(&self) -> Option<Candidate> {
        Candidate::of(self.world, self.states.targets.target?)
    }

    pub(super) fn load_can_start(&self) -> bool {
        self.config::<ChargeHeldItemGoal>().is_some()
            && self.config::<RangedAttackGoal>().is_some()
            && held_crossbow(self.world, self.entity) == Some(false)
            && self.loading_target().is_some()
    }

    pub(super) fn load_start(&mut self) {
        self.nav.stop(self.movement);
        self.states.crossbow.ticks = 0;
        self.effects.crossbow = Some(CrossbowWork::Start);
    }

    pub(super) fn load_tick(&mut self) {
        if let Some(target) = self.loading_target() {
            self.look.look_at(target.eye, LOOK_AT_PLAYER_HEAD_TURN);
        }
        let ticks = self.states.crossbow.ticks;
        self.states.crossbow.ticks += 1;
        let Some(held) = mainhand(self.world, self.entity) else {
            return;
        };
        let loaded = ticks >= load_ticks(held);
        if let Some(sound) = loading_sound(held, ticks) {
            self.effects.crossbow = Some(if loaded {
                CrossbowWork::Loaded(sound)
            } else {
                CrossbowWork::Sound(sound)
            });
        }
    }

    pub(super) fn load_stop(&mut self) {
        if held_crossbow(self.world, self.entity) != Some(true) {
            self.effects.crossbow = Some(CrossbowWork::Stop);
        }
    }
}

/// Do the charge goal's `work` for `mob`, after the AI tick that asked for
/// it.
pub(super) fn finish(world: &mut World, mob: Entity, work: CrossbowWork) {
    match work {
        CrossbowWork::Start => show(world, mob, Shown::Loading),
        CrossbowWork::Sound(sound) => play(world, mob, sound),
        CrossbowWork::Loaded(sound) => {
            // A plain arrow: it takes none, so none is tipped.
            if replace_held(world, mob, Some(0)) {
                play(world, mob, sound);
                show(world, mob, Shown::Loaded);
            }
        }
        CrossbowWork::Stop => show(world, mob, Shown::Empty),
    }
}

/// The loaded crossbow in the mob's hand, if it holds one.
pub(crate) fn loaded(world: &World, mob: Entity) -> Option<ItemStack> {
    if held_crossbow(world, mob) != Some(true) {
        return None;
    }
    mainhand(world, mob).cloned()
}

/// The mob shot its loaded crossbow: unload it.
pub(crate) fn unload(world: &mut World, mob: Entity) {
    if replace_held(world, mob, None) {
        show(world, mob, Shown::Empty);
    }
}

/// Load the crossbow in the mob's hand with an arrow of data value `arrow`,
/// or unload it.
fn replace_held(world: &mut World, mob: Entity, arrow: Option<i16>) -> bool {
    if held_crossbow(world, mob).is_none() {
        return false;
    }
    let Some(mut equipment) = world.get_mut::<MobEquipment>(mob) else {
        return false;
    };
    let held = equipment.item(GearSlot::Mainhand).clone();
    let stack: ItemStack = with_charge(&held.stack, arrow);
    equipment.set(GearSlot::Mainhand, stack, held.picked_up);
    true
}

/// How the crossbow shows in the mob's actor data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Empty,
    Loading,
    Loaded,
}

fn show(world: &mut World, mob: Entity, shown: Shown) {
    let mut entity = world.entity_mut(mob);
    for (flag, on) in [
        (actor_flags::USINGITEM, shown != Shown::Empty),
        (actor_flags::CHARGING, shown == Shown::Loading),
        (actor_flags::CHARGED, shown == Shown::Loaded),
    ] {
        super::set_flag(&mut entity, flag, on);
    }
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        let amount = if shown == Shown::Loaded { i8::MAX } else { 0 };
        metadata.set_byte(ids::CHARGE_AMOUNT, amount);
    }
}

fn play(world: &World, mob: Entity, sound: &str) {
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, Some(mob), centre, sound, -1);
    }
}
