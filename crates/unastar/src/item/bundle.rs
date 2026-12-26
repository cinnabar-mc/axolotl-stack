//! Bundles and other items that hold items (`minecraft:storage_item`).
//!
//! What a bundle holds is in its own user data, under [`CONTENT`]: a list of
//! items as containers save them, each with its `Slot`. So whatever moves, saves,
//! drops or dyes the bundle moves what is in it, and an item is never in two
//! places. The names of the two entries follow public server implementations; no
//! capture shows a bundle with something in it.
//!
//! A client is not sent that list. The item names a container (`bundle_id`),
//! whose slots are sent apart to who may look into it
//! (`server::game::inventory::bundles`). The id is the stack network ID, which no
//! two stacks share.
//!
//! What fits is the packs' data: `storage_item` (slots, nesting, banned items),
//! `storage_weight_limit` and `storage_weight_modifier`. An item without the last
//! weighs its share of a stack of 64.

use std::collections::HashMap;

use bytes::Bytes;
use unastar_data::item_components::StorageItem;
use zuri_nbt::{NBTTag, tag};

use super::ItemStack;
use super::enchant::{item_tag, try_with_item_tag};
use super::user_data::{MAX_SHOWN_BYTES, fits, with_int};
use crate::block_entity::{is_shulker_box, item_from_nbt, item_to_nbt};
use crate::registry::item::ItemEntry;
use crate::registry::{BlockRegistry, ItemRegistry};

/// The slots of the container a client is sent, however few of them the item
/// lets be used.
pub const SLOTS: usize = 64;
/// The most `storage_weight_limit` can be, and what it is when not given.
const MAX_WEIGHT: u32 = 64;
/// Where the user data keeps the held items.
const CONTENT: &str = "storage_item_component_content";
/// Where a client reads which container shows them.
const CONTAINER_ID: &str = "bundle_id";
/// The old name the packs ban, which stands for every dyed box.
const DYED_BOX: &str = "minecraft:shulker_box";
/// Empty NBT without lists: what a bundle with nothing in it must not keep, or it
/// would not equal a new one.
const NOTHING: [u8; 15] = [0xff, 0xff, 1, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn storage(stack: &ItemStack) -> Option<&StorageItem> {
    stack.item()?.components().storage_item.as_ref()
}

/// Whether `stack` is an item that holds items.
pub fn is_bundle(stack: &ItemStack) -> bool {
    !stack.is_empty() && storage(stack).is_some()
}

/// The slots of the bundle `stack` that may be used.
pub fn usable_slots(stack: &ItemStack) -> usize {
    storage(stack).map_or(0, |storage| (storage.max_slots as usize).min(SLOTS))
}

/// The most what is in the bundle `stack` may weigh.
pub fn weight_limit(stack: &ItemStack) -> u32 {
    let limit = stack.item().and_then(|item| {
        let limit = item.components().storage_weight_limit.as_ref()?;
        Some(limit.max_weight_limit)
    });
    limit.unwrap_or(MAX_WEIGHT).min(MAX_WEIGHT)
}

/// What one of `item` weighs without what is in it; 0 for an item that goes into
/// no bundle.
fn own_weight(item: &ItemEntry) -> u32 {
    match &item.components().storage_weight_modifier {
        Some(modifier) => modifier.weight_in_storage_item,
        None => MAX_WEIGHT / u32::from(item.max_stack_size().max(1)),
    }
}

fn entries(tag: &tag::Compound) -> &[NBTTag] {
    match tag.0.get(CONTENT) {
        Some(NBTTag::List(list)) => &list.0,
        _ => &[],
    }
}

/// The item an entry of a bundle's list names and how many of it; `None` for an
/// empty slot, which the list may name too.
fn named(entry: &tag::Compound) -> Option<(&str, u8)> {
    match (entry.0.get("Name"), entry.0.get("Count")) {
        (Some(NBTTag::String(name)), Some(NBTTag::Byte(count)))
            if count.0 != 0 && !name.0.is_empty() =>
        {
            Some((name.0.as_str(), count.0))
        }
        _ => None,
    }
}

/// What one of `stack` weighs in a bundle, with everything in it. An item the
/// registry does not know weighs more than any bundle carries.
pub fn unit_weight(stack: &ItemStack, items: &ItemRegistry) -> u32 {
    let Some(item) = stack.item() else {
        return 0;
    };
    let mut weight = own_weight(item);
    if !is_bundle(stack) {
        return weight;
    }
    let Some(root) = item_tag(stack) else {
        return weight;
    };
    // The items still to be weighed, and how many there are of what holds them.
    let mut open: Vec<(&NBTTag, u32)> = entries(&root).iter().map(|entry| (entry, 1)).collect();
    while let Some((entry, times)) = open.pop() {
        let NBTTag::Compound(entry) = entry else {
            return u32::MAX;
        };
        let Some((name, count)) = named(entry) else {
            continue;
        };
        let Some(item) = items.get_by_name(name) else {
            return u32::MAX;
        };
        let times = times.saturating_mul(u32::from(count));
        weight = weight.saturating_add(own_weight(item).saturating_mul(times));
        if item.components().storage_item.is_some()
            && let Some(NBTTag::Compound(tag)) = entry.0.get("tag")
        {
            open.extend(entries(tag).iter().map(|entry| (entry, times)));
        }
    }
    weight
}

/// What `held` weighs together.
pub fn total_weight<'a>(
    held: impl IntoIterator<Item = &'a ItemStack>,
    items: &ItemRegistry,
) -> u32 {
    held.into_iter()
        .filter(|stack| !stack.is_empty())
        .fold(0, |total: u32, stack| {
            let count = u32::from(stack.count);
            total.saturating_add(unit_weight(stack, items).saturating_mul(count))
        })
}

/// Whether the bundle `bundle` takes `stack` at all, however full it is.
pub fn takes(bundle: &ItemStack, stack: &ItemStack) -> bool {
    let (Some(storage), Some(item)) = (storage(bundle), stack.item()) else {
        return false;
    };
    let id = item.identifier();
    let is = |name: &String| name == id || name == DYED_BOX && is_shulker_box(id);
    !stack.is_empty()
        && own_weight(item) > 0
        && (storage.allow_nested_storage_items || !is_bundle(stack))
        && !storage.banned_items.iter().any(is)
        && (storage.allowed_items.is_empty() || storage.allowed_items.iter().any(is))
}

/// The [`SLOTS`] slots of the bundle `stack`. `None` when something in it cannot
/// be read (an item of another version): such a bundle keeps what it has and is
/// not opened, or the first change would lose it.
pub fn contents(
    stack: &ItemStack,
    items: &ItemRegistry,
    blocks: &BlockRegistry,
) -> Option<Vec<ItemStack>> {
    let mut slots = vec![ItemStack::empty(); SLOTS];
    let Some(tag) = item_tag(stack) else {
        return Some(slots);
    };
    for (index, entry) in entries(&tag).iter().enumerate() {
        let NBTTag::Compound(entry) = entry else {
            return None;
        };
        if named(entry).is_none() {
            continue;
        }
        let slot = match entry.0.get("Slot") {
            Some(NBTTag::Byte(slot)) => usize::from(slot.0),
            _ => index,
        };
        let held = item_from_nbt(entry, items, blocks)?;
        if held.is_empty() || held.count > held.max_stack_size() {
            return None;
        }
        let slot = slots.get_mut(slot).filter(|slot| slot.is_empty())?;
        *slot = held;
    }
    Some(slots)
}

/// The bundle `stack` with `slots` in it. `None` when that is more data than an
/// item may have (ours: [`MAX_SHOWN_BYTES`], and the depth of
/// [`super::user_data`]).
pub fn with_contents(stack: &ItemStack, slots: &[ItemStack]) -> Option<ItemStack> {
    let mut held = Vec::new();
    for (slot, stack) in slots.iter().enumerate() {
        if stack.is_empty() {
            continue;
        }
        let mut entry = item_to_nbt(stack);
        let slot = u8::try_from(slot).ok()?;
        entry.0.insert("Slot".into(), NBTTag::Byte(tag::Byte(slot)));
        held.push(NBTTag::Compound(entry));
    }
    let mut tag = item_tag(stack).unwrap_or_else(|| tag::Compound(HashMap::new()));
    if held.is_empty() {
        tag.0.remove(CONTENT);
    } else {
        tag.0.insert(CONTENT.into(), NBTTag::List(tag::List(held)));
    }
    let filled = try_with_item_tag(stack, &tag).ok()?;
    let data = filled.nbt()?;
    if data[..] == NOTHING {
        return Some(filled.with_raw_nbt(None));
    }
    fits(data, MAX_SHOWN_BYTES).then_some(filled)
}

/// The user data a client is sent for the bundle `stack`, `None` for any other
/// item. One that is in no slot yet names no container, as BDS 1.26.51 describes
/// a given one (`command/exec/testdata/bds-give.json`).
pub(super) fn wire_user_data(stack: &ItemStack) -> Option<Bytes> {
    if !is_bundle(stack) || stack.nbt().is_none() && stack.net_id == 0 {
        return None;
    }
    let stored = stack.nbt().map_or(&[][..], |data| &data[..]);
    let id = (stack.net_id != 0).then_some(stack.net_id);
    with_int(stored, CONTENT, CONTAINER_ID, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::enchant::{durability_damage, with_durability_damage};
    use crate::item::test_support::{VANILLA, stack};

    fn blocks() -> &'static BlockRegistry {
        BlockRegistry::vanilla()
    }

    fn holding(held: &[ItemStack]) -> ItemStack {
        with_contents(&stack("minecraft:bundle", 1), held).expect("fits")
    }

    #[test]
    fn contents_come_back_and_an_emptied_bundle_is_a_new_one() {
        let sword = with_durability_damage(&stack("minecraft:diamond_sword", 1), 7);
        let held = [stack("minecraft:stone", 12), ItemStack::empty(), sword];
        let bundle = holding(&held);
        let read = contents(&bundle, &VANILLA, blocks()).unwrap();
        assert_eq!(read.len(), SLOTS);
        assert_eq!(read[0].count, 12);
        assert!(read[1].is_empty());
        let worn = (read[2].item_id(), durability_damage(&read[2]));
        assert_eq!(worn, (held[2].item_id(), 7));
        let emptied = with_contents(&bundle, &[]).unwrap();
        assert_eq!(emptied, stack("minecraft:bundle", 1));
    }

    /// The packs: a bundle carries 64, weighs 4 in another one with what is in it,
    /// and takes no shulker box of any colour.
    #[test]
    fn weight_and_bans_follow_the_packs() {
        let weigh = |stack: &ItemStack| unit_weight(stack, &VANILLA);
        let bundle = stack("minecraft:bundle", 1);
        assert_eq!((weight_limit(&bundle), usable_slots(&bundle)), (64, 64));
        assert_eq!(weigh(&stack("minecraft:stone", 1)), 1);
        assert_eq!(weigh(&stack("minecraft:ender_pearl", 1)), 4);
        assert_eq!(weigh(&stack("minecraft:diamond_sword", 1)), 64);
        assert_eq!(weigh(&bundle), 4);
        let inner = holding(&[
            stack("minecraft:stone", 5),
            stack("minecraft:ender_pearl", 2),
        ]);
        assert_eq!(weigh(&inner), 4 + 5 + 8);
        let outer = holding(&[inner.clone(), stack("minecraft:stone", 1)]);
        assert_eq!(weigh(&outer), 4 + 17 + 1);
        assert_eq!(total_weight([&outer, &inner], &VANILLA), 22 + 17);
        for (item, taken) in [
            ("minecraft:stone", true),
            ("minecraft:red_bundle", true),
            ("minecraft:undyed_shulker_box", false),
            ("minecraft:red_shulker_box", false),
        ] {
            assert_eq!(takes(&bundle, &stack(item, 1)), taken, "{item}");
        }
        assert!(!takes(&stack("minecraft:chest", 1), &bundle));
    }

    /// Weight alone ends the nesting: each bundle adds 4.
    #[test]
    fn nesting_ends_within_what_user_data_may_have() {
        let mut bundle = stack("minecraft:bundle", 1);
        let mut deep = 1;
        while unit_weight(&bundle, &VANILLA) <= weight_limit(&bundle) {
            bundle = holding(&[bundle]);
            deep += 1;
        }
        assert_eq!(deep, 17);
        assert!(contents(&bundle, &VANILLA, blocks()).is_some());
    }

    #[test]
    fn a_client_is_told_the_container_and_not_what_is_in_it() {
        let bundle = holding(&[stack("minecraft:stone", 3)]);
        let id = |stack: &ItemStack| {
            let shown = stack.clone().with_nbt(stack.user_data());
            let tag = item_tag(&shown).unwrap();
            assert!(!tag.0.contains_key(CONTENT));
            tag.0.get(CONTAINER_ID).cloned()
        };
        assert_eq!(id(&bundle), None);
        let held = bundle.into_slot();
        assert_eq!(id(&held), Some(NBTTag::Int(tag::Int(held.net_id))));
        assert_eq!(stack("minecraft:bundle", 1).user_data()[..], [0; 10]);
        assert!(id(&stack("minecraft:bundle", 1).into_slot()).is_some());
    }

    /// What another version or a made-up item left there stays as it is.
    #[test]
    fn a_bundle_with_something_unreadable_is_not_opened() {
        let filled = holding(&[stack("minecraft:stone", 3)]);
        let changed = |change: &dyn Fn(&mut tag::Compound)| {
            let mut tag = item_tag(&filled).unwrap();
            let Some(NBTTag::List(list)) = tag.0.get_mut(CONTENT) else {
                panic!("a list")
            };
            let NBTTag::Compound(entry) = &mut list.0[0] else {
                panic!("an item")
            };
            change(entry);
            contents(
                &try_with_item_tag(&filled, &tag).unwrap(),
                &VANILLA,
                blocks(),
            )
        };
        let set = |key: &'static str, value: NBTTag| {
            changed(&move |entry| {
                entry.0.insert(key.into(), value.clone());
            })
        };
        let name = |name: &str| NBTTag::String(tag::String(name.into()));
        assert!(changed(&|_| {}).is_some());
        // One nobody registers is kept, and can be taken out.
        let gone = changed(&|entry| {
            entry.0.insert("Name".into(), name("addon:gone"));
            // It would say that it is stone.
            entry.0.remove("Block").expect("stone is saved with it");
        });
        let gone = gone.unwrap();
        assert_eq!((gone[0].item_id(), gone[0].count), ("addon:gone", 3));
        assert!(set("Count", NBTTag::Byte(tag::Byte(200))).is_none());
        assert!(set("Slot", NBTTag::Byte(tag::Byte(64))).is_none());
        // An empty slot, which BDS may name too.
        assert!(set("Name", name("")).is_some());
    }
}
