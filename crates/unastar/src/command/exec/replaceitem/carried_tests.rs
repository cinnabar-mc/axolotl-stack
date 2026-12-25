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

/// What BDS answered for a tame horse and donkey, line by line (`tamed-slots`), and what they
/// carry then: a stone is no saddle, whatever the answer.
#[test]
fn tame_mounts_answer_like_bds() {
    const HORSE: &str = "minecraft:horse";
    let mut h = Harness::new();
    let player = h.player("Holder", true);
    for mob in ["horse", "donkey"] {
        let summoned = h.run(
            player,
            &format!("summon {mob} 8 64 8 0 0 minecraft:on_tame"),
        );
        assert!(summoned.is_success(), "{summoned:?}");
    }
    let (done, exception) = (
        "commands.replaceitem.success.entity",
        "commands.generic.exception",
    );
    let bad_slot = "commands.replaceitem.badSlotNumber";
    for (line, answer) in [
        ("horse,c=1] slot.saddle 0 saddle", done),
        ("horse,c=1] slot.armor 0 iron_horse_armor", done),
        ("horse,c=1] slot.saddle 0 stone", done),
        ("horse,c=1] slot.equippable 1 golden_horse_armor", exception),
        ("donkey,c=1] slot.chest 0 chest", bad_slot),
        ("donkey,c=1] slot.inventory 1 diamond 3", done),
        ("donkey,c=1] slot.saddle 0 saddle", done),
    ] {
        let output = h.run(player, &format!("replaceitem entity @e[type={line}"));
        let keys: Vec<_> = output.messages.iter().map(|said| &*said.key).collect();
        assert_eq!(keys, [answer], "{line}");
        if answer == bad_slot {
            let told: Vec<_> = output.messages[0]
                .parameters
                .iter()
                .map(ToString::to_string)
                .collect();
            assert_eq!(told, ["0", "0", "-1"]);
        }
    }
    let one = |item: &str| Some((format!("minecraft:{item}"), 1));
    assert_eq!(carried(&mut h, HORSE, 0), one("saddle"));
    assert_eq!(carried(&mut h, HORSE, 1), one("iron_horse_armor"));
    assert_eq!(carried(&mut h, "minecraft:donkey", 0), one("saddle"));
    // `keep` leaves what it wears.
    let kept = "replaceitem entity @e[type=horse] slot.saddle 0 keep saddle";
    assert!(!h.run(player, kept).is_success());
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

/// The chest of a donkey is filled once it carries one.
#[test]
fn a_donkeys_chest_is_filled() {
    const DONKEY: &str = "minecraft:donkey";
    let mut h = Harness::new();
    let player = h.player("Holder", true);
    let put = "replaceitem entity @e[type=donkey] slot.inventory 0 diamond 3";
    let mut found = |lines: &[&str]| {
        for line in lines {
            let output = h.run(player, line);
            assert!(output.is_success(), "{line}: {output:?}");
        }
        (0..20).find_map(|slot| carried(&mut h, DONKEY, slot))
    };
    // It answers so without a chest, too, and has nothing.
    let summon = "summon donkey 8 64 8 0 0 minecraft:on_tame";
    assert_eq!(found(&[summon, put]), None);
    let chest = "event entity @e[type=donkey] minecraft:on_chest";
    let diamonds = Some(("minecraft:diamond".to_owned(), 3));
    assert_eq!(found(&[chest, put]), diamonds);
}
