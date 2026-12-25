//! `/replaceitem` on what a mob carries: saddles, horse armour and chests.

use crate::command::exec::test_support::Harness;
use crate::entity::mob::MobKind;
use crate::entity::mob::gear::inventory::MobInventory;

/// What the mob `identifier` has in its inventory slot `slot`: item and count.
fn carried(h: &mut Harness, identifier: &str, slot: usize) -> Option<(String, u8)> {
    let world = h.world();
    let mut mobs = world.query::<(&MobKind, &MobInventory)>();
    let (_, inventory) = mobs
        .iter(world)
        .find(|(kind, _)| &*kind.0.identifier == identifier)?;
    let stack = inventory.slots().get(slot)?;
    (!stack.is_empty()).then(|| (stack.item_id().to_owned(), stack.count))
}

/// A tame horse takes a saddle and horse armour in their own slots, one of each,
/// and nothing else there; `keep` leaves what it wears.
#[test]
fn a_horse_is_saddled_and_armoured() {
    const HORSE: &str = "minecraft:horse";
    let mut h = Harness::new();
    let player = h.player("Holder", true);
    let summoned = h.run(player, "summon horse 8 64 8 0 0 minecraft:on_tame");
    assert!(summoned.is_success(), "{summoned:?}");
    let mut replace = |rest: &str| {
        let line = format!("replaceitem entity @e[type=horse] {rest}");
        h.run(player, &line).is_success()
    };
    assert!(!replace("slot.saddle 0 stone"));
    assert!(!replace("slot.armor 0 saddle"));
    assert!(replace("slot.saddle 0 saddle"));
    assert!(replace("slot.armor 0 iron_horse_armor"));
    assert!(!replace("slot.saddle 0 keep saddle"));
    assert!(replace("slot.equippable 1 golden_horse_armor"));
    assert!(!replace("slot.equippable 7 saddle"));
    assert!(!replace("slot.equippable -1 saddle"));
    // An untouched wild horse carries no chest.
    assert!(!replace("slot.inventory 0 dirt"));
    let saddle = Some(("minecraft:saddle".to_owned(), 1));
    assert_eq!(carried(&mut h, HORSE, 0), saddle);
    let armour = Some(("minecraft:golden_horse_armor".to_owned(), 1));
    assert_eq!(carried(&mut h, HORSE, 1), armour);
}

/// A wild horse and a donkey have no slots of their own yet: BDS's answers, line by line.
#[test]
fn a_wild_horse_has_no_slots_like_bds() {
    let mut h = Harness::new();
    let player = h.player("Holder", true);
    for mob in ["horse", "donkey"] {
        assert!(h.run(player, &format!("summon {mob} 8 64 8")).is_success());
    }
    for line in [
        "@e[type=horse,c=1] slot.saddle 0 saddle 1",
        "@e[type=horse,c=1] slot.saddle 0 saddle 1 0",
        "@e[type=horse,c=1] slot.saddle 0 keep saddle",
        "@e[type=horse,c=1] slot.saddle 0 destroy saddle",
        "@e[type=horse,c=1] slot.armor 0 leather_horse_armor 1 0",
        "@e[type=horse,c=1] slot.inventory 0 saddle",
        "@e[type=horse,c=1] slot.equippable 0 saddle",
        "@e[type=donkey,c=1] slot.inventory 0 saddle",
        "@e[type=donkey,c=1] slot.chest 0 chest",
    ] {
        let output = h.run(player, &format!("replaceitem entity {line}"));
        let keys: Vec<_> = output.messages.iter().map(|said| &*said.key).collect();
        assert_eq!(keys, ["commands.generic.exception"], "{line}");
    }
}

/// A chest in a minecart takes anything, in the slots it has.
#[test]
fn a_minecarts_chest_is_filled() {
    const CART: &str = "minecraft:chest_minecart";
    let mut h = Harness::new();
    let player = h.player("Holder", true);
    let summoned = h.run(player, "summon chest_minecart 8 64 8");
    assert!(summoned.is_success(), "{summoned:?}");
    let mut replace = |rest: &str| {
        let line = format!("replaceitem entity @e[type=chest_minecart] {rest}");
        h.run(player, &line).is_success()
    };
    assert!(replace("slot.inventory 26 dirt 40"));
    for wrong in [
        "slot.inventory 27 dirt",
        "slot.inventory -1 dirt",
        "slot.inventory 2147483647 dirt",
        "slot.saddle 0 saddle",
    ] {
        assert!(!replace(wrong), "{wrong}");
    }
    let dirt = Some(("minecraft:dirt".to_owned(), 40));
    assert_eq!(carried(&mut h, CART, 26), dirt);
    assert_eq!(carried(&mut h, CART, 0), None);
}

/// A donkey takes a chest once, and then things in it; a horse takes none.
#[test]
fn a_donkey_gets_a_chest() {
    const DONKEY: &str = "minecraft:donkey";
    let mut h = Harness::new();
    let player = h.player("Holder", true);
    for mob in ["donkey", "horse"] {
        let summoned = h.run(
            player,
            &format!("summon {mob} 8 64 8 0 0 minecraft:on_tame"),
        );
        assert!(summoned.is_success(), "{summoned:?}");
    }
    let mut replace = |mob: &str, rest: &str| {
        let line = format!("replaceitem entity @e[type={mob}] {rest}");
        h.run(player, &line).is_success()
    };
    assert!(!replace("horse", "slot.chest 0 chest"));
    assert!(!replace("donkey", "slot.chest 0 stone"));
    assert!(!replace("donkey", "slot.chest 1 chest"));
    assert!(replace("donkey", "slot.chest 0 chest"));
    assert!(!replace("donkey", "slot.chest 0 chest"));
    assert!(replace("donkey", "slot.inventory 0 diamond 3"));
    let slots = 0..20;
    let mut found = slots.filter_map(|slot| carried(&mut h, DONKEY, slot));
    assert_eq!(found.next(), Some(("minecraft:diamond".to_owned(), 3)));
}
