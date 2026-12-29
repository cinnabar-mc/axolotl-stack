//! What a mount wears and carries, whoever changes it.
//!
//! The slots are the mob's `minecraft:inventory` (`gear::inventory`), some of
//! them equipment (`minecraft:equippable`): number 0 the saddle,
//! [`BODY_SLOT`] the horse armour or the carpet. Every change goes through
//! [`change`], which fires the `on_equip` and `on_unequip` events of the slots
//! that filled or emptied (the saddle's give the mount its controls) and shows
//! the change to every player that has the screen open. The items are only ever
//! in this one place: they drop when the mount dies, and are saved with it.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::ActorRuntimeId;
use jolyne::valentine::{McpePacket, MobArmorEquipmentPacket, actor_flags};

use super::screen;
use crate::entity::components::{ActorViewers, PlayerSession, Position, RuntimeId};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::components::{EquippableConfig, ItemMatcher, SelfEvent};
use crate::entity::mob::gear::body::BodyGear;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::interaction::fire_self_event;
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;
use crate::server::game::types::{ItemRegistryResource, block_network_ids};
use crate::server::game::{item_descriptor, world_stack};

/// The number of the equipment slot worn on the body: horse armour, a llama's
/// carpet. A horse, which has a saddle slot too, keeps it in the inventory slot
/// of the same number.
pub const BODY_SLOT: usize = 1;

/// What a mount with `minecraft:is_chested` was given.
const CHEST: &str = "minecraft:chest";

/// The horse armour, carpet or harness `mob` wears.
pub fn body_armour(world: &World, mob: Entity) -> Option<&ItemStack> {
    if let Some(gear) = world.get::<BodyGear>(mob) {
        return Some(&gear.0);
    }
    let equip = world
        .get::<EquippableConfig>(mob)?
        .numbered(BODY_SLOT as i32)?;
    world
        .get::<MobInventory>(mob)?
        .slots()
        .get(equip.slot)
        .filter(|stack| !stack.is_empty())
}

/// Whether `mob` carries an item `want` matches (`has_equipment` with the
/// domain `inventory`).
pub fn carries(world: &World, mob: Entity, want: &ItemMatcher) -> bool {
    world.get::<MobInventory>(mob).is_some_and(|inventory| {
        inventory
            .items()
            .any(|stack| want.matches(stack.item_id(), stack.damage))
    })
}

/// Whether `mob` carries an item with the item tag `tag`.
pub fn carries_tagged(world: &World, mob: Entity, tag: &str) -> bool {
    world
        .get::<MobInventory>(mob)
        .is_some_and(|inventory| inventory.items().any(|stack| has_tag(stack, tag)))
}

pub fn has_tag(stack: &ItemStack, tag: &str) -> bool {
    stack.item().is_some_and(|item| item.has_tag(tag))
}

/// Put `stack` into the empty equipment slot `slot`, if it belongs there.
pub fn equip(world: &mut World, mob: Entity, slot: usize, stack: ItemStack) -> bool {
    let belongs = world
        .get::<EquippableConfig>(mob)
        .and_then(|config| config.slot(slot))
        .is_some_and(|equip| equip.takes(&stack));
    let free = world
        .get::<MobInventory>(mob)
        .and_then(|inventory| inventory.slots().get(slot))
        .is_some_and(ItemStack::is_empty);
    if belongs && free {
        change(world, mob, None, |inventory| {
            inventory.set(slot, stack);
        });
    }
    belongs && free
}

/// Take what is in `slot` out.
pub fn take_out(world: &mut World, mob: Entity, slot: usize) -> Option<ItemStack> {
    let stack = world
        .get::<MobInventory>(mob)?
        .slots()
        .get(slot)
        .filter(|stack| !stack.is_empty())?
        .clone();
    change(world, mob, None, |inventory| {
        inventory.set(slot, ItemStack::empty());
    });
    Some(stack)
}

/// Edit `mob`'s inventory, and tell whoever has to know. `by` is a player
/// whose own client already shows the change.
pub fn change(
    world: &mut World,
    mob: Entity,
    by: Option<Entity>,
    edit: impl FnOnce(&mut MobInventory),
) {
    let Some(mut inventory) = world.get_mut::<MobInventory>(mob) else {
        return;
    };
    let before = inventory.slots().to_vec();
    edit(&mut inventory);
    let after = inventory.slots().to_vec();
    let same = |a: &ItemStack, b: &ItemStack| {
        a.is_empty() && b.is_empty() || a.same_kind(b) && a.count == b.count && a.net_id == b.net_id
    };
    if before.iter().zip(&after).all(|(a, b)| same(a, b)) {
        return;
    }
    for event in equipment_events(world, mob, &before, &after) {
        fire_self_event(world, mob, &event, by);
    }
    screen::refresh(world, mob, by);
}

/// The chest a dying mount carried falls with what was in it. Provisional:
/// Minecraft Wiki "Donkey"; the loot tables do not name it.
pub fn drop_chest(world: &mut World, mob: Entity) {
    let chested = world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::CHESTED).unwrap_or(false));
    if chested
        && let Some(feet) = world.get::<Position>(mob).map(|position| position.0)
        && let Some(chest) = world_stack(world, CHEST, 1)
    {
        spawn_item_drop(world, feet, chest, None);
    }
}

/// The events of the equipment slots that changed, taking off before putting
/// on.
fn equipment_events(
    world: &World,
    mob: Entity,
    before: &[ItemStack],
    after: &[ItemStack],
) -> Vec<SelfEvent> {
    let Some(config) = world.get::<EquippableConfig>(mob) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for equip in config.0.iter() {
        let (Some(was), Some(now)) = (before.get(equip.slot), after.get(equip.slot)) else {
            continue;
        };
        if was.is_empty() && now.is_empty() || was.same_kind(now) {
            continue;
        }
        if !was.is_empty() {
            events.extend(equip.on_unequip.clone());
        }
        if !now.is_empty() {
            events.extend(equip.on_equip.clone());
        }
    }
    events
}

/// The horse armour or harness viewers were last shown, and which viewers know. One whose
/// outbound queue was full does not. Empty: some still have to be told that it came off.
#[derive(Component, Debug, Default)]
#[component(storage = "SparseSet")]
pub struct ArmourShown {
    stack: ItemStack,
    viewers: Vec<Entity>,
}

impl ArmourShown {
    /// `viewer` was sent the mob's other armour again, which took this off for it.
    pub fn forget(&mut self, viewer: Entity) {
        self.viewers.retain(|known| *known != viewer);
    }
}

type ArmourWearer = (Entity, &'static ActorViewers, Option<&'static ArmourShown>);
/// Who wears something on its body, can, or did.
type MayWear = Or<(With<EquippableConfig>, With<BodyGear>, With<ArmourShown>)>;

/// System (exclusive, after the mobs were shown to their new viewers): send
/// the horse armour or harness of each mount to the viewers that do not know it, as
/// `MobArmorEquipment` with only the body slot filled. Provisional: that BDS
/// sends it this way.
pub fn show_body_armour(
    world: &mut World,
    mounts: &mut QueryState<ArmourWearer, MayWear>,
    mut stale: Local<Vec<Entity>>,
) {
    stale.extend(
        mounts
            .iter(world)
            .filter(|(mount, viewers, shown)| {
                let worn = body_armour(world, *mount);
                match shown {
                    None => worn.is_some(),
                    Some(shown) => {
                        worn.map_or(!shown.stack.is_empty(), |worn| {
                            !worn.same_kind(&shown.stack)
                        }) || viewers.viewers != shown.viewers
                    }
                }
            })
            .map(|(mount, ..)| mount),
    );
    for mount in stale.drain(..) {
        show_armour_of(world, mount);
    }
}

fn show_armour_of(world: &mut World, mount: Entity) {
    let worn = body_armour(world, mount).cloned().unwrap_or_default();
    let mut told = world
        .get::<ActorViewers>(mount)
        .map(|viewers| viewers.viewers.clone())
        .unwrap_or_default();
    let viewers = told.len();
    let shown = world
        .entity_mut(mount)
        .take::<ArmourShown>()
        .unwrap_or_default();
    let changed = if worn.is_empty() || shown.stack.is_empty() {
        worn.is_empty() != shown.stack.is_empty()
    } else {
        !worn.same_kind(&shown.stack)
    };
    if let (Some(runtime_id), Some(items)) = (
        world.get::<RuntimeId>(mount),
        world.get_resource::<ItemRegistryResource>(),
    ) {
        let packet = McpePacket::from(MobArmorEquipmentPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id.0 as u64,
            },
            body: item_descriptor(&worn, &items.0, block_network_ids(world)).unwrap_or_default(),
            ..Default::default()
        });
        // Who has no room for it is told in a later tick.
        told.retain(|viewer| {
            !changed && shown.viewers.contains(viewer)
                || world
                    .get::<PlayerSession>(*viewer)
                    .is_none_or(|session| session.has_room() && session.send(packet.clone()))
        });
    }
    if !worn.is_empty() || told.len() < viewers {
        world.entity_mut(mount).insert(ArmourShown {
            stack: worn,
            viewers: told,
        });
    }
}
