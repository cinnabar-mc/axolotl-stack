//! Where the new items of packs stand in the creative inventory.
//!
//! Provisional: an item goes to the end of the group its document names, or into
//! a nameless group at the end of its tab, as vanilla has for what belongs to no
//! group.

use jolyne::valentine::CreativeContentPacket;
use jolyne::valentine::types::{
    CerealizerNetworkItemInstanceDescriptorSerializedData as ItemInstance,
    CreativeGroupInfoPayload, CreativeItemEntryPayload,
    EnumsSharedTypesCreativeItemCategory as Tab,
    TypedServerNetIdstructCreativeItemNetIdTag as EntryId,
};

use crate::registry::item::ItemEntry;

/// The number of the tab of spawn eggs, and their group.
pub(super) const NATURE: i32 = 2;
pub(super) const EGGS: &str = "itemGroup.name.mobEgg";

/// A new item and the place its document gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub item: String,
    /// The number of its tab; others than 1 to 4 have none.
    pub category: i32,
    /// `minecraft:itemGroup.name.slab`, or nothing.
    pub group: String,
}

fn tab(category: i32) -> Option<Tab> {
    Some(match category {
        1 => Tab::Construction,
        NATURE => Tab::Nature,
        3 => Tab::Equipment,
        4 => Tab::Items,
        _ => return None,
    })
}

/// Adds `item`, whose stack describes the block with the network number `block`.
pub(super) fn add(
    content: &mut CreativeContentPacket,
    shown: &Shown,
    item: &ItemEntry,
    block: Option<u32>,
) {
    let Some(tab) = tab(shown.category) else {
        return;
    };
    // The packs write the namespace, the packet does not.
    let name = shown.group.trim_start_matches("minecraft:");
    let named = |group: &CreativeGroupInfoPayload| {
        group.creative_category == tab && !name.is_empty() && &*group.name == name
    };
    // The nameless group is the last one, which is made for the first item.
    let last =
        |group: &CreativeGroupInfoPayload| group.creative_category == tab && group.name.is_empty();
    let vanilla = vanilla_groups();
    let index = content.groups.iter().position(named).or_else(|| {
        let ours = content.groups.get(vanilla..).unwrap_or_default();
        ours.iter().position(last).map(|index| vanilla + index)
    });
    let index = index.unwrap_or_else(|| {
        content.groups.push(CreativeGroupInfoPayload {
            creative_category: tab,
            name: "".into(),
            group_icon_item: ItemInstance::default(),
        });
        content.groups.len() - 1
    });
    let last_id = content.entries.iter().map(|entry| entry.creative_net_id.id);
    let id = last_id.max().unwrap_or(0) + 1;
    content.entries.push(CreativeItemEntryPayload {
        creative_net_id: EntryId { id },
        item_instance: ItemInstance {
            id: item.network_id(),
            stacksize: 1,
            auxvalue: 0,
            block_runtime_id: block.unwrap_or(0) as i32,
            user_data_buffer: crate::item::user_data::network_user_data(item.identifier(), None),
        },
        group_index: index as u32,
    });
}

/// How many groups BDS sends.
fn vanilla_groups() -> usize {
    let tabs = super::super::CreativeInventoryData::load().all_groups_ordered();
    tabs.iter().map(|(_, groups)| groups.len()).sum()
}
