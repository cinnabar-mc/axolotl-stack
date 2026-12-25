//! What a player does to an armor stand by using it.
//!
//! Sneaking, it changes the pose. Standing, it gives the stand what it holds,
//! one item: armour to where it is worn, a shield to the off hand, anything
//! else to the main hand; what was there comes back into the player's hand,
//! if that is empty after. An empty hand takes the piece the player looks at.
//!
//! Every use reads and writes the slots at once, one use after the other, so
//! of two players in one tick the second finds what the first left. No item
//! is ever in two places: what goes into a slot left the hand in the same
//! step.
//!
//! Provisional, after public descriptions of both editions: all of the above,
//! and the heights of the pieces ([`aimed`]).

use bevy_ecs::prelude::*;

use super::{ArmorStand, next_pose};
use crate::entity::components::{
    GameMode, HeldSlot, MainInventory, PhysicsBody, PlayerState, Position, Rotation,
};
use crate::entity::mob::gear::{GearSlot, MobEquipment, held_slot, worn_slot};
use crate::entity::mob::interaction::interact::swing_arm;
use crate::entity::mob::interaction::naming::NAME_TAG;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::player_life::pvp::CREATIVE_REACH;
use crate::entity::projectile::flight::segment_entry;
use crate::entity::projectile::launch::view_direction;
use crate::item::ItemStack;
use crate::registry::collision::Aabb;
use crate::server::game::send_slot;

/// The pieces by the height above the feet they are taken at, the first that
/// is there and reaches it.
const HEIGHTS: [(GearSlot, f64, f64); 4] = [
    (GearSlot::Feet, 0.1, 0.55),
    (GearSlot::Chest, 0.9, 1.6),
    (GearSlot::Legs, 0.4, 1.2),
    (GearSlot::Head, 1.6, f64::INFINITY),
];

/// `player` uses `stand` with `held`, the item in its hand. Returns whether
/// that was the stand's to answer: always, but for a name tag.
pub(in crate::entity::mob) fn interact(
    world: &mut World,
    player: Entity,
    stand: Entity,
    held: Option<&ItemStack>,
) -> bool {
    if world.get::<ArmorStand>(stand).is_none()
        || held.is_some_and(|held| held.item_id() == NAME_TAG)
    {
        return false;
    }
    let sneaking = world
        .get::<PlayerState>(player)
        .is_some_and(|state| state.sneaking);
    if sneaking {
        next_pose(world, stand);
        swing_arm(world, player, "interact");
    } else if exchange(world, player, stand, held) {
        swing_arm(world, player, "interact");
    }
    true
}

/// Give `held` to `stand`, or take a piece with an empty hand. Returns
/// whether anything changed places.
fn exchange(world: &mut World, player: Entity, stand: Entity, held: Option<&ItemStack>) -> bool {
    let equipment = world
        .get::<MobEquipment>(stand)
        .cloned()
        .unwrap_or_default();
    let slot = match held {
        Some(held) => slot_for(held),
        None => aimed(world, player, stand, &equipment),
    };
    let there = equipment.get(slot);
    let creative = world.get::<GameMode>(player) == Some(&GameMode::Creative);
    let (given, kept) = match held {
        None if there.is_empty() => return false,
        None => (ItemStack::empty(), there.clone()),
        // A creative player's hand keeps what it gives.
        Some(held) if creative && there.is_empty() => (one(held), held.clone()),
        Some(held) if held.count == 1 => (held.clone(), there.clone()),
        // The rest of the stack is in the way of what is there.
        Some(_) if !there.is_empty() => return false,
        Some(held) => (one(held), held.grow(-1)),
    };
    let Some(index) = world
        .get::<HeldSlot>(player)
        .map(|slot| usize::from(slot.0))
    else {
        return false;
    };
    let Some(mut inventory) = world.get_mut::<MainInventory>(player) else {
        return false;
    };
    if inventory.0.set_item(index, kept).is_err() {
        return false;
    }
    let shown = inventory.0.item(index).cloned().unwrap_or_default();
    let sound = given.item().and_then(|item| item.equipment.equip_sound);
    let mut equipment = equipment;
    equipment.set(slot, given, false);
    world.entity_mut(stand).insert(equipment);
    send_slot(world, player, index, &shown);
    if let (Some(sound), Some(position)) = (sound, world.get::<Position>(stand)) {
        play_level_sound(world, Some(stand), position.0, sound, -1);
    }
    true
}

/// Put one of the armour piece `stack` on a stand in `cell` that wears
/// nothing there: a dispenser fired it.
pub(crate) fn dress(world: &mut World, cell: &Aabb, stack: &ItemStack) -> bool {
    let slot = slot_for(stack);
    if slot.is_hand() {
        return false;
    }
    let mut stands = world.query_filtered::<
        (Entity, &Position, &PhysicsBody, Option<&MobEquipment>),
        With<ArmorStand>,
    >();
    let stand = stands
        .iter(world)
        .find(|(_, position, body, equipment)| {
            Aabb::from_feet(position.0, body.width, body.height).intersects(cell)
                && equipment.is_none_or(|equipment| equipment.get(slot).is_empty())
        })
        .map(|(stand, ..)| stand);
    let Some(stand) = stand else {
        return false;
    };
    let mut stand = world.entity_mut(stand);
    let mut equipment = stand.take::<MobEquipment>().unwrap_or_default();
    equipment.set(slot, one(stack), false);
    stand.insert(equipment);
    true
}

/// One of `stack`, as an item of its own.
fn one(stack: &ItemStack) -> ItemStack {
    stack.clone().with_count(1).with_net_id(0)
}

/// Where a stand wears or holds `item`.
fn slot_for(item: &ItemStack) -> GearSlot {
    item.item()
        .and_then(worn_slot)
        .unwrap_or_else(|| held_slot(item.item_id()))
}

/// The slot `player` looks at on `stand`. A player whose view goes past it,
/// as a touch screen's may, gets the first piece from the head down.
fn aimed(world: &World, player: Entity, stand: Entity, equipment: &MobEquipment) -> GearSlot {
    let there = |slot: GearSlot| !equipment.get(slot).is_empty();
    let hands = [GearSlot::Mainhand, GearSlot::Offhand];
    let in_hand = hands.into_iter().find(|slot| there(*slot));
    let first = || {
        let worn = GearSlot::ARMOUR.into_iter().find(|slot| there(*slot));
        worn.or(in_hand).unwrap_or(GearSlot::Mainhand)
    };
    let Some(height) = height_seen(world, player, stand) else {
        return first();
    };
    HEIGHTS
        .into_iter()
        .find(|(slot, from, to)| (*from..*to).contains(&height) && there(*slot))
        .map(|(slot, ..)| slot)
        .or(in_hand)
        .unwrap_or(GearSlot::Mainhand)
}

/// How far above the feet of `stand` the view of `player` meets its box: the
/// server's own copy of both, not what the client says it clicked.
fn height_seen(world: &World, player: Entity, stand: Entity) -> Option<f64> {
    let eye = world.get::<Position>(player)?.0;
    let view = world.get::<Rotation>(player)?;
    let feet = world.get::<Position>(stand)?.0;
    let body = world.get::<PhysicsBody>(stand)?;
    let line = view_direction(view.yaw, view.pitch) * CREATIVE_REACH;
    let aabb = Aabb::from_feet(feet, body.width, body.height);
    let share = segment_entry(&aabb, eye, line)?;
    Some(eye.y + line.y * share - feet.y)
}
