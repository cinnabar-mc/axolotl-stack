//! The slots inside a bundle, as a request names them (`DynamicContainer` with
//! the bundle's id).
//!
//! A request changes them in an [`OpenBundle`]. They are written into the bundle
//! itself before the bundle is moved or crafted with ([`Request::settle`]) and
//! when the request ends, so that what moves with it is what was put into it. A
//! bundle inside another one is not open: only one that lies in a slot of the
//! player's or of the open window has slots here.
//!
//! No capture shows BDS doing this. That an item goes to the slot the client
//! names, holes included, and that a full bundle answers as any full slot does
//! (`CannotPlaceItem`) are ours.

use bytes::Bytes;
use jolyne::valentine::{EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status};

use super::super::bundles::ShownBundles;
use super::super::containers::{ContainerRule, SlotKind, Store};
use super::{EMPTY, Request, Slot, Stores};
use crate::item::{ItemStack, bundle};

/// The most bundles one request may name (ours; a client's names one or two).
const MAX_OPEN: usize = 8;

/// A bundle whose slots a request named.
pub(super) struct OpenBundle {
    id: i32,
    /// The slot it lies in, and its user data as it was opened or last written
    /// there. A stack elsewhere with its id and other data is not this bundle.
    home: (Store, usize),
    data: Option<Bytes>,
    slots: Vec<ItemStack>,
    /// One bit for each slot the request changed.
    changed: u64,
    /// The bundle's item does not have the last change yet.
    stale: bool,
}

impl OpenBundle {
    fn is_changed(&self, index: usize) -> bool {
        self.changed & (1 << index) != 0
    }

    /// The changed slots with the stack IDs they have now.
    pub(super) fn changed_ids(&self) -> impl Iterator<Item = ((Store, usize), i32)> + '_ {
        (0..self.slots.len())
            .filter(|index| self.is_changed(*index))
            .map(|index| ((Store::Bundle(self.id), index), self.slots[index].net_id))
    }
}

impl Request<'_, '_> {
    /// The slot the bundle `id` lies in now. `None` also when two stacks have that
    /// id, which must never be: neither of them is worked in then.
    fn home(&self, id: i32) -> Option<(Store, usize)> {
        let mut homes = self.stores.keys().filter(|key| {
            let stack = self.staging.get(self.stores, *key);
            stack.net_id == id && !stack.is_empty()
        });
        let home = homes.next();
        home.filter(|_| homes.next().is_none())
    }

    /// The bundle `id` itself.
    fn bundle(&self, id: i32) -> Option<&ItemStack> {
        Some(self.staging.get(self.stores, self.home(id)?))
    }

    /// The slot `requested` of the bundle a client calls `id`; `None` when that is
    /// not a bundle it may reach and was shown the inside of as it is.
    pub(super) fn resolve_in_bundle(&mut self, name: Name, id: u32, requested: u8) -> Option<Slot> {
        if name != Name::Dynamiccontainer {
            return None;
        }
        // Only a screen with a cursor shows what is in a bundle.
        self.ctx.screen.rule(Name::Cursorcontainer)?;
        let id = i32::try_from(id).ok()?;
        let home = self.home(id)?;
        let bundle = self.staging.get(self.stores, home);
        let len = u8::try_from(bundle::usable_slots(bundle)).ok()?;
        if let Some(open) = self.bundles.iter_mut().find(|open| open.id == id) {
            // It may have been moved since, with all that was put into it.
            if bundle.nbt() != open.data.as_ref() || open.stale && open.home != home {
                return None;
            }
            open.home = home;
        } else {
            if self.bundles.len() == MAX_OPEN {
                return None;
            }
            let slots = self.cache.bundles.inside(bundle)?.to_vec();
            self.bundles.push(OpenBundle {
                id,
                home,
                data: bundle.nbt().cloned(),
                slots,
                changed: 0,
                stale: false,
            });
        }
        let store = Store::Bundle(id);
        (requested < len).then_some(Slot {
            rule: ContainerRule {
                store,
                first: 0,
                len,
                kind: SlotKind::Bundle,
            },
            requested,
            key: Some((store, usize::from(requested))),
        })
    }

    pub(super) fn in_bundle(&self, id: i32, index: usize) -> &ItemStack {
        let open = self.bundles.iter().find(|open| open.id == id);
        open.and_then(|open| open.slots.get(index))
            .unwrap_or(&EMPTY)
    }

    pub(super) fn put_in_bundle(&mut self, id: i32, index: usize, stack: ItemStack) {
        let open = self.bundles.iter_mut().find(|open| open.id == id);
        if let Some(open) = open
            && let Some(slot) = open.slots.get_mut(index)
        {
            *slot = stack.into_slot();
            open.changed |= 1 << index;
            open.stale = true;
        }
    }

    /// Whether the request changed the slot `key`.
    pub(super) fn changed(&self, key: (Store, usize)) -> bool {
        let (Store::Bundle(id), index) = key else {
            return self.staging.changed(key);
        };
        self.bundles
            .iter()
            .any(|open| open.id == id && open.is_changed(index))
    }

    /// Whether the bundle `slot` is in takes `stack`, which is not that bundle.
    pub(super) fn bundle_takes(&self, slot: &Slot, stack: &ItemStack) -> bool {
        let Store::Bundle(id) = slot.rule.store else {
            return false;
        };
        stack.net_id != id
            && self
                .bundle(id)
                .is_some_and(|bundle| bundle::takes(bundle, stack))
    }

    /// What more the bundle `id` can carry.
    fn free_weight(&self, id: i32) -> u32 {
        let limit = self.bundle(id).map_or(0, bundle::weight_limit);
        let open = self.bundles.iter().find(|open| open.id == id);
        let held = open.map_or(limit, |open| {
            bundle::total_weight(&open.slots, self.ctx.station.items)
        });
        limit.saturating_sub(held)
    }

    /// The most of `from` that can go from `src` to `dst` without overfilling a
    /// bundle.
    pub(super) fn bundle_room(&self, src: &Slot, dst: &Slot, from: &ItemStack) -> u8 {
        let Store::Bundle(id) = dst.rule.store else {
            return u8::MAX;
        };
        if src.rule.store == dst.rule.store {
            return u8::MAX;
        }
        let unit = bundle::unit_weight(from, self.ctx.station.items).max(1);
        u8::try_from(self.free_weight(id) / unit).unwrap_or(u8::MAX)
    }

    /// Whether the bundles `src` and `dst` are in carry each other's stacks.
    pub(super) fn bundles_take_swap(&self, src: &Slot, dst: &Slot) -> bool {
        let items = self.ctx.station.items;
        src.rule.store == dst.rule.store
            || [(src, dst), (dst, src)].into_iter().all(|(here, there)| {
                let Store::Bundle(id) = here.rule.store else {
                    return true;
                };
                let leaves = bundle::total_weight([self.stack(here)], items);
                let comes = bundle::total_weight([self.stack(there)], items);
                comes <= self.free_weight(id).saturating_add(leaves)
            })
    }

    /// Write what was changed in the bundle that lies in `slot`, if one does, into
    /// it: it is about to go somewhere.
    pub(super) fn settle(&mut self, slot: &Slot) -> Result<(), Status> {
        let id = self.stack(slot).net_id;
        match self.bundles.iter().position(|open| open.id == id) {
            Some(open) => self.store_bundle(open),
            None => Ok(()),
        }
    }

    /// Write what was changed in all open bundles into them.
    pub(super) fn store_bundles(&mut self) -> Result<(), Status> {
        (0..self.bundles.len()).try_for_each(|open| self.store_bundle(open))
    }

    fn store_bundle(&mut self, open: usize) -> Result<(), Status> {
        let open = &self.bundles[open];
        if !open.stale {
            return Ok(());
        }
        // It is settled before it goes, so one that was changed still lies where it
        // was opened, as it was then.
        let (id, home) = (open.id, open.home);
        let bundle = self.staging.get(self.stores, home);
        if self.home(id) != Some(home) || bundle.nbt() != open.data.as_ref() {
            return Err(Status::Error);
        }
        // More data than an item may have.
        let filled = bundle::with_contents(bundle, &open.slots).ok_or(Status::Cannotplaceitem)?;
        let data = filled.nbt().cloned();
        self.staging.set(home, filled);
        for open in self.bundles.iter_mut().filter(|open| open.id == id) {
            open.data.clone_from(&data);
            open.stale = false;
        }
        Ok(())
    }
}

/// After a request is committed: the client knows the inside of the bundles it
/// opened. One that is not in reach any more, inside another bundle or thrown, is
/// forgotten: a view of what it held before would name stacks that left it, and
/// the same data can come back with other stacks in it.
pub(super) fn remember(bundles: Vec<OpenBundle>, stores: &Stores<'_>, shown: &mut ShownBundles) {
    for open in bundles {
        let mut here = stores
            .keys()
            .map(|(store, index)| stores.get(store, index))
            .filter(|stack| stack.net_id == open.id && !stack.is_empty());
        match (here.next(), here.next()) {
            (Some(bundle), None) if bundle.nbt() == open.data.as_ref() => {
                shown.remember(bundle, Some(open.slots));
            }
            _ => shown.forget(open.id),
        }
    }
}
