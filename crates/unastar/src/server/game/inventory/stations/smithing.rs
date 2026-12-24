//! What a smithing table makes, once the request engine matched a smithing
//! recipe to its three slots (BDS 1.26.51, `testdata/bds-smithing.jsonl`).

use std::collections::HashMap;

use jolyne::valentine::TrimDataPacket;
use zuri_nbt::{NBTTag, tag};

use super::RuleError;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::registry::ItemRegistry;

/// Armour trim patterns by template item and trim materials by material item,
/// from the `TrimData` BDS sends every client.
#[derive(Debug)]
pub struct Trims {
    patterns: HashMap<i32, String>,
    materials: HashMap<i32, String>,
}

impl Trims {
    pub fn compile(data: &TrimDataPacket, items: &ItemRegistry) -> Result<Self, RuleError> {
        let network_id = |name: &str| {
            items
                .get_by_name(name)
                .map(|item| item.network_id())
                .ok_or_else(|| RuleError::TrimItem(name.to_owned()))
        };
        Ok(Self {
            patterns: data
                .trim_pattern_list
                .iter()
                .map(|row| Ok((network_id(&row.item_name)?, (*row.pattern_id).to_owned())))
                .collect::<Result<_, RuleError>>()?,
            materials: data
                .trim_material_list
                .iter()
                .map(|row| Ok((network_id(&row.item_name)?, (*row.material_id).to_owned())))
                .collect::<Result<_, RuleError>>()?,
        })
    }

    /// One `base` trimmed with the pattern of `template` in `material`; `None`
    /// when either is no trim item.
    pub fn trimmed(
        &self,
        base: &ItemStack,
        template: &ItemStack,
        material: &ItemStack,
    ) -> Option<ItemStack> {
        let pattern = self.patterns.get(&template.item()?.network_id())?;
        let material = self.materials.get(&material.item()?.network_id())?;
        let string = |value: &str| NBTTag::String(tag::String(value.to_owned()));
        let trim = [("Material", material), ("Pattern", pattern)]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), string(value)))
            .collect();
        let mut compound = item_tag(base).unwrap_or_default();
        compound
            .0
            .insert("Trim".to_owned(), NBTTag::Compound(tag::Compound(trim)));
        Some(with_item_tag(&base.clone().with_count(1), compound))
    }
}

/// One of a transform's `result` with the user data of `base`: its name,
/// damage, enchantments and trim.
pub fn transformed(result: &ItemStack, base: &ItemStack) -> ItemStack {
    result.clone().with_count(1).with_nbt(base.user_data())
}
