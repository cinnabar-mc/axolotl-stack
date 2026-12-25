//! `/damage` for every cause against every measured set of armour and
//! enchantments (BDS 1.26.51,
//! `unastar-data/data/measured/armor_causes.json`).

use std::collections::BTreeMap;

use serde::Deserialize;
use unastar_rules::ids::Enchantment;

use crate::command::exec::test_support::Harness;
use crate::entity::components::{ArmourInventory, Health};
use crate::entity::mob::combat::HurtTimer;
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::item::test_support::stack;

#[derive(Deserialize)]
struct Table {
    /// The cause, and per set worn the damage dealt; none where BDS refuses
    /// the command.
    rows: Vec<(String, BTreeMap<String, Option<f32>>)>,
}

/// Far more than any hit takes.
const HEALTH: f32 = 2_000.0;

/// The four slots of a measured set.
fn set(name: &str) -> [ItemStack; 4] {
    let level_four = match name {
        "protection" => Some(Enchantment::Protection),
        "fire_protection" => Some(Enchantment::FireProtection),
        "blast_protection" => Some(Enchantment::BlastProtection),
        "projectile_protection" => Some(Enchantment::ProjectileProtection),
        "feather_falling" => Some(Enchantment::FeatherFalling),
        "none" | "diamond" | "helmet" | "no_helmet" => None,
        other => panic!("unknown set {other}"),
    };
    let pieces = ["helmet", "chestplate", "leggings", "boots"];
    std::array::from_fn(|slot| {
        let worn = match name {
            "none" => false,
            "helmet" => slot == 0,
            "no_helmet" => slot != 0,
            _ => true,
        };
        if !worn {
            return ItemStack::empty();
        }
        let piece = stack(&format!("minecraft:diamond_{}", pieces[slot]), 1);
        match level_four {
            // Feather Falling goes on boots only.
            Some(Enchantment::FeatherFalling) if slot != 3 => piece,
            Some(enchantment) => with_enchantments(&piece, [(enchantment, 4)]),
            None => piece,
        }
    })
}

#[test]
fn every_cause_meets_armour_and_protection_as_on_bds() {
    let table: Table = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/armor_causes.json"
    )))
    .unwrap();
    assert_eq!(table.rows.len(), 36);
    let mut h = Harness::new();
    let operator = h.player("Op", true);
    let player = h.player("Holder", false);
    let mut wrong = Vec::new();
    for (cause, sets) in &table.rows {
        for (name, bds) in sets {
            let world = h.world();
            world
                .entity_mut(player)
                .remove::<HurtTimer>()
                .insert(Health::new(HEALTH));
            let mut armour = world.get_mut::<ArmourInventory>(player).unwrap();
            for (slot, piece) in set(name).into_iter().enumerate() {
                armour.set_slot(slot, piece).unwrap();
            }
            let done = h.run(operator, &format!("/damage Holder 40 {cause}"));
            let left = h.world().get::<Health>(player).unwrap().current;
            let ours = done.is_success().then_some(HEALTH - left);
            let same = match (ours, bds) {
                (Some(ours), Some(bds)) => (ours - bds).abs() < 0.005,
                (ours, bds) => ours.is_none() && bds.is_none(),
            };
            if !same {
                wrong.push(format!("{cause}, {name}: BDS {bds:?}, ours {ours:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
