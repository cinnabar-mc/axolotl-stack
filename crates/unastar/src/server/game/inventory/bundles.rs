//! Showing a player what is in the bundles it can look into.
//!
//! A bundle's item only names a container ([`crate::item::bundle`]). Its slots go
//! to the player in an `InventoryContent` of their own: window 125 and the
//! container name `DynamicContainer` with the bundle's id. That happens at the end
//! of the tick in which the bundle came into the player's inventory, its cursor or
//! grid or the window it has open, and again when something but the player's own
//! requests changed what is in it (somebody else at the same chest). A bundle that
//! is gone from all of these is taken back with `ContainerRegistryCleanup`.
//!
//! Window, name, cleanup and that the client needs a bundle's inside to work with
//! it follow public server and proxy implementations; no capture shows them.
//!
//! With `bundle_dropper_duplication` open, a bundle that a dropper passed into a container
//! stays with those who were looking into it ([`ShownBundles::leave`]), as on BDS 1.26.51
//! (`technical/bundle_dropper.json`, `bundle_dropper_late.json`).
//!
//! What a client may ask for is bounded: at most [`MAX_SHOWN`] bundles, and about
//! [`BYTES_PER_TICK`] of their items a tick; the rest waits for the next.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy_ecs::prelude::*;
use bytes::Bytes;
use jolyne::valentine::{
    ContainerRegistryCleanupPacket, EnumsContainerEnumName as Name, FullContainerName,
    InventoryContentPacket, McpePacket,
};

use super::super::types::{BlockRegistryResource, ItemRegistryResource, block_network_ids};
use super::engine::RequestIdAssignments;
use super::wire_item;
use crate::entity::components::{
    ContainerWindows, MainInventory, OffhandSlot, PlayerSession, PlayerUi, ScreenKind,
};
use crate::entity::mob::mounts;
use crate::item::{ItemStack, bundle};

/// The window all bundles are shown in.
const BUNDLE_WINDOW: u32 = 125;
/// The most bundles a player is shown the inside of, those in other bundles too:
/// a full double chest, inventory and grid of them with some to spare.
const MAX_SHOWN: usize = 1024;
/// User data of bundled items a player is sent in a tick before the rest waits.
const BYTES_PER_TICK: usize = 64 * 1024;

/// The most bundles left with a player, the last ones (ours; a safety limit).
const MAX_LEFT: usize = 16;

/// The bundles a client was shown the inside of, by their id.
#[derive(Debug, Default)]
pub struct ShownBundles {
    views: HashMap<i32, View>,
    /// Some bundles had to wait for the next tick.
    waiting: bool,
    /// Bundles that are elsewhere by now, whose copies the client still works in.
    left: Vec<ItemStack>,
}

#[derive(Debug)]
struct View {
    /// The user data of the bundle when it was shown.
    data: Option<Bytes>,
    /// Its slots with the stack IDs the client knows; `None` for a bundle that
    /// cannot be opened.
    slots: Option<Vec<ItemStack>>,
}

impl ShownBundles {
    /// The slots of `bundle` as the client knows them, if it knows them as they
    /// are.
    pub fn inside(&self, bundle: &ItemStack) -> Option<&[ItemStack]> {
        self.view(bundle)?.slots.as_deref()
    }

    fn view(&self, bundle: &ItemStack) -> Option<&View> {
        let view = self.views.get(&bundle.net_id)?;
        (view.data.as_ref() == bundle.nbt()).then_some(view)
    }

    /// `bundle` goes on into another container, and if the client was looking into it, it
    /// may still take what was inside: a duplication of BDS's. Whether it was.
    pub fn leave(&mut self, bundle: &ItemStack) -> bool {
        if bundle.net_id == 0 || self.inside(bundle).is_none() {
            return false;
        }
        if self.left.len() == MAX_LEFT {
            self.left.remove(0);
        }
        self.left.push(bundle.clone());
        true
    }

    #[cfg(test)]
    pub(in crate::server::game) fn left(&self) -> &[ItemStack] {
        &self.left
    }

    pub(super) fn take_left(&mut self) -> Vec<ItemStack> {
        std::mem::take(&mut self.left)
    }

    pub(super) fn put_left(&mut self, left: Vec<ItemStack>) {
        self.left = left;
    }

    /// The client is shown the inside of the bundle `id` anew before it can work
    /// in it again.
    pub fn forget(&mut self, id: i32) {
        self.views.remove(&id);
    }

    /// The client knows `slots` to be in `bundle`.
    pub fn remember(&mut self, bundle: &ItemStack, slots: Option<Vec<ItemStack>>) {
        let data = bundle.nbt().cloned();
        self.views.insert(bundle.net_id, View { data, slots });
    }
}

fn container(id: i32) -> FullContainerName {
    FullContainerName {
        container_name: Name::Dynamiccontainer,
        // A stack network ID, counted from 1.
        dynamic_id: u32::try_from(id).ok(),
    }
}

/// The parts of a player that say whether its bundles have to be looked at.
type Players = QueryState<
    (
        Entity,
        Ref<'static, MainInventory>,
        Ref<'static, OffhandSlot>,
        Ref<'static, PlayerUi>,
        Ref<'static, ContainerWindows>,
        &'static RequestIdAssignments,
    ),
    With<PlayerSession>,
>;

/// System (exclusive, end of the tick): show players the inside of bundles that
/// are new to them or changed.
pub fn show_bundles(world: &mut World, players: &mut Players) {
    let due: Vec<Entity> = players
        .iter(world)
        .filter(|(_, main, offhand, ui, windows, ids)| {
            main.is_changed()
                || offhand.is_changed()
                || ui.is_changed()
                || windows.is_changed()
                || ids.bundles.waiting
                // What is in the block or the mount changes without the player.
                || matches!(windows.screen(), ScreenKind::Block(_) | ScreenKind::Mount(_))
        })
        .map(|(player, ..)| player)
        .collect();
    for player in due {
        show(world, player);
    }
}

/// The bundles in the slots `player` sees.
fn in_reach(world: &mut World, player: Entity) -> VecDeque<ItemStack> {
    let mut found = VecDeque::new();
    each_seen(world, player, |stacks| {
        let bundles = stacks.iter().filter(|stack| bundle::is_bundle(stack));
        found.extend(bundles.cloned());
    });
    found
}

/// Every stack `player` can name by its id: in the slots it sees, and in the bundles
/// there and in those, as it knows them.
#[cfg(test)]
pub(in crate::server::game) fn all_named(world: &mut World, player: Entity) -> Vec<ItemStack> {
    let mut found = Vec::new();
    each_seen(world, player, |stacks| found.extend(stacks.iter().cloned()));
    let ids = world.get::<RequestIdAssignments>(player);
    let mut next = 0;
    while let Some(stack) = found.get(next) {
        assert!(found.len() < 1 << 20, "a bundle is in itself");
        let inside = ids
            .filter(|_| bundle::is_bundle(stack) && stack.net_id != 0)
            .and_then(|ids| ids.bundles.inside(stack));
        let inside = inside.unwrap_or_default().to_vec();
        found.extend(inside);
        next += 1;
    }
    found.retain(|stack| !stack.is_empty() && stack.net_id != 0);
    found
}

/// The slots `player` sees, a container at a time.
fn each_seen(world: &mut World, player: Entity, mut add: impl FnMut(&[ItemStack])) {
    if let Some(main) = world.get::<MainInventory>(player) {
        add(main.0.slots());
    }
    if let Some(offhand) = world.get::<OffhandSlot>(player) {
        add(std::slice::from_ref(&offhand.0));
    }
    if let Some(ui) = world.get::<PlayerUi>(player) {
        add(ui.0.slots());
    }
    let screen = world.get::<ContainerWindows>(player).map(|w| w.screen());
    let window = match screen {
        Some(ScreenKind::Block(screen)) => {
            super::super::containers::window_slots(world, player, screen)
        }
        Some(ScreenKind::Mount(screen)) => mounts::screen::window_slots(world, player, screen),
        _ => None,
    };
    if let Some(window) = window {
        add(window.slots());
    }
}

fn show(world: &mut World, player: Entity) {
    let mut open = in_reach(world, player);
    let Some(mut ids) = world.get_mut::<RequestIdAssignments>(player) else {
        return;
    };
    open.extend(ids.bundles.left.iter().cloned());
    if open.is_empty() && ids.bundles.views.is_empty() {
        return;
    }
    let mut shown = std::mem::take(&mut ids.bundles);
    shown.waiting = false;
    let mut packets: Vec<McpePacket> = Vec::new();
    let mut seen = HashSet::new();
    let mut bytes = 0;
    let block_ids = block_network_ids(world);
    let items = &world.resource::<ItemRegistryResource>().0;
    let blocks = &world.resource::<BlockRegistryResource>().0;
    while let Some(stack) = open.pop_front() {
        if stack.net_id == 0 || seen.len() == MAX_SHOWN || !seen.insert(stack.net_id) {
            continue;
        }
        if shown.view(&stack).is_none() {
            if bytes >= BYTES_PER_TICK {
                shown.waiting = true;
                continue;
            }
            let slots = bundle::contents(&stack, items, blocks).map(|slots| {
                let slots = slots.into_iter().map(ItemStack::into_slot);
                slots.collect::<Vec<_>>()
            });
            bytes += stack.nbt().map_or(0, Bytes::len);
            let wire = slots.as_deref().and_then(|slots| {
                let slots = slots.iter().map(|held| wire_item(held, block_ids));
                slots.collect::<Option<Vec<_>>>()
            });
            if let (Some(slots), Some(storage_item)) = (wire, wire_item(&stack, block_ids)) {
                packets.push(
                    InventoryContentPacket {
                        container_id: BUNDLE_WINDOW,
                        slots,
                        full_container_name: container(stack.net_id),
                        storage_item,
                    }
                    .into(),
                );
            }
            shown.remember(&stack, slots);
        }
        // A client weighs a bundle in a bundle with what is in it.
        let inside = shown.inside(&stack).unwrap_or_default();
        open.extend(
            inside
                .iter()
                .filter(|held| bundle::is_bundle(held))
                .cloned(),
        );
    }
    let gone: Vec<i32> = shown
        .views
        .keys()
        .copied()
        .filter(|id| !seen.contains(id))
        .collect();
    if !gone.is_empty() {
        for id in &gone {
            shown.views.remove(id);
        }
        packets.push(
            ContainerRegistryCleanupPacket {
                removed_containers: gone.into_iter().map(container).collect(),
            }
            .into(),
        );
    }
    if let Some(session) = world.get::<PlayerSession>(player) {
        for packet in packets {
            let _ = session.send(packet);
        }
    }
    if let Some(mut ids) = world.get_mut::<RequestIdAssignments>(player) {
        ids.bundles = shown;
    }
}
