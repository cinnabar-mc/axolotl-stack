//! `minecraft:behavior.charge_held_item`: a mob with a target loads its
//! crossbow, then its ranged goal may shoot it (`mob::ai::ranged`), then it
//! loads again.
//!
//! Measured on BDS 1.26.71 (`mob/ai/testdata/bds-1.26.71-pillager.json`,
//! `docs/research/illagers-bds-1.26.71.md`): it loads only with a target. From the
//! first tick on it shows `USINGITEM` and in `CHARGE_AMOUNT` the share it has loaded,
//! of 127. The player's loading sounds come one tick before a fifth, three fifths and
//! the whole of the crossbow's [`load_ticks`]; then the loaded crossbow
//! (`item_use::ranged::with_charge`) is in its hand and it shows `CHARGED`, until it
//! shoots. A tick later `USINGITEM` and the amount are gone.
//!
//! Provisional: a crossbow with Quick Charge keeps those shares.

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
    /// So much of 127 is loaded, and the sound of this tick.
    Loading(i8, Option<&'static str>),
    Loaded,
    /// It holds the crossbow as before, loaded or not.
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
    }

    pub(super) fn load_tick(&mut self) {
        if let Some(target) = self.loading_target() {
            self.look.look_at(target.eye, LOOK_AT_PLAYER_HEAD_TURN);
        }
        self.states.crossbow.ticks += 1;
        let ticks = self.states.crossbow.ticks;
        let Some(held) = mainhand(self.world, self.entity) else {
            return;
        };
        let full = load_ticks(held).max(1);
        self.effects.crossbow = Some(if ticks >= full {
            CrossbowWork::Loaded
        } else {
            CrossbowWork::Loading(charge_amount(ticks, full), loading_sound(held, ticks + 1))
        });
    }

    pub(super) fn load_stop(&mut self) {
        self.effects.crossbow = Some(CrossbowWork::Stop);
    }
}

/// How much of a crossbow is loaded after `ticks` of `full`, of 127.
fn charge_amount(ticks: u64, full: u64) -> i8 {
    let share = ticks.min(full) * i8::MAX as u64 / full;
    i8::try_from(share).unwrap_or(i8::MAX)
}

/// Do the charge goal's `work` for `mob`, after the AI tick that asked for
/// it.
pub(super) fn finish(world: &mut World, mob: Entity, work: CrossbowWork) {
    match work {
        CrossbowWork::Loading(amount, sound) => {
            show_loading(world, mob, Some(amount));
            if let Some(sound) = sound {
                play(world, mob, sound);
            }
        }
        CrossbowWork::Loaded => {
            // A plain arrow: it takes none, so none is tipped.
            if replace_held(world, mob, Some(0)) {
                show_loading(world, mob, Some(i8::MAX));
                super::set_flag(&mut world.entity_mut(mob), actor_flags::CHARGED, true);
            }
        }
        CrossbowWork::Stop => show_loading(world, mob, None),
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
        super::set_flag(&mut world.entity_mut(mob), actor_flags::CHARGED, false);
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

/// Show `mob` loading its crossbow, so much of 127, or no more.
fn show_loading(world: &mut World, mob: Entity, amount: Option<i8>) {
    let mut entity = world.entity_mut(mob);
    super::set_flag(&mut entity, actor_flags::USINGITEM, amount.is_some());
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_byte(ids::CHARGE_AMOUNT, amount.unwrap_or(0));
    }
}

/// A loading sound: BDS names nobody with it.
fn play(world: &World, mob: Entity, sound: &str) {
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, None, centre, sound, -1);
    }
}
