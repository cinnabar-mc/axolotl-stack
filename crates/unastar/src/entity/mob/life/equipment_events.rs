//! `minecraft:on_equipment_changed`: a mob whose slot has something else in
//! it since the last look fires the slot's event: `on_equip` when it holds
//! something now, whether or not it did before, `on_unequip` when it is empty.
//!
//! That a swap fires `on_equip` alone is provisional. The sulfur cube's
//! definition is made for it: each event `on_block_absorbed` triggers takes
//! the groups of all the other blocks away.

use bevy_ecs::prelude::*;

use crate::entity::mob::MobKind;
use crate::entity::mob::components::equipment_events::{OnEquipmentChanged, SeenGear};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear::{MobEquipment, worn};
use crate::entity::mob::state::Dead;
use crate::item::ItemStack;

type Watched = (
    With<MobKind>,
    With<OnEquipmentChanged>,
    Without<Dead>,
    Or<(Changed<MobEquipment>, Without<SeenGear>)>,
);

fn same_item(a: &ItemStack, b: &ItemStack) -> bool {
    a.is_empty() && b.is_empty() || a.item_id() == b.item_id() && a.damage == b.damage
}

/// System (exclusive): fire the events of the slots that changed.
pub fn fire_equipment_events(
    world: &mut World,
    mobs: &mut QueryState<Entity, Watched>,
    mut changed: Local<Vec<Entity>>,
) {
    changed.extend(mobs.iter(world));
    for mob in changed.drain(..) {
        let Some(config) = world.get::<OnEquipmentChanged>(mob).cloned() else {
            continue;
        };
        let now: Vec<ItemStack> = config
            .0
            .iter()
            .map(|entry| worn(world, mob, entry.slot).cloned().unwrap_or_default())
            .collect();
        let before = world
            .get_mut::<SeenGear>(mob)
            .map(|mut seen| std::mem::replace(&mut seen.0, now.clone()));
        let Some(before) = before else {
            world.entity_mut(mob).insert(SeenGear(now));
            continue;
        };
        for (index, entry) in config.0.iter().enumerate() {
            let old = before.get(index).cloned().unwrap_or_default();
            if same_item(&old, &now[index]) {
                continue;
            }
            let event = if now[index].is_empty() {
                &entry.on_unequip
            } else {
                &entry.on_equip
            };
            if let Some(event) = event {
                fire_named(world, mob, event, None, "on_equipment_changed");
            }
        }
    }
}
