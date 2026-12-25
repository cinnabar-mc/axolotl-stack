//! Firework rockets loaded from the off hand and shot. The numbers are the
//! provisional ones of `entity::projectile::firework`.

use super::*;
use crate::entity::mob::ai::MobBrain;
use crate::entity::projectile::firework::{Rocket, Star};
use zuri_nbt::NBTTag;

/// `count` rockets of flight 1 with one star.
fn rockets(count: u8) -> ItemStack {
    let fireworks = Fireworks {
        flight: 1,
        stars: vec![Star::default()],
    };
    let NBTTag::Compound(tag) = fireworks.tag() else {
        unreachable!()
    };
    with_item_tag(&stack(ROCKET, count), tag)
}

impl Range {
    fn offhand(&mut self) -> ItemStack {
        let player = self.player;
        self.world().get::<OffhandSlot>(player).unwrap().0.clone()
    }

    fn give_offhand(&mut self, stack: ItemStack) {
        let player = self.player;
        self.world().get_mut::<OffhandSlot>(player).unwrap().0 = stack;
    }

    fn flying(&mut self) -> usize {
        let world = self.world();
        world.query::<&Rocket>().iter(world).count()
    }

    /// Use the crossbow until it is loaded, or for longer than it takes.
    fn load(&mut self) -> bool {
        self.send(UseRequest::UseAir);
        for _ in 0..=CROSSBOW_LOAD_TICKS {
            if charged(&self.slot(0)) {
                return true;
            }
            self.ticks(1);
        }
        false
    }
}

/// The off hand's rocket goes before the arrows, flies straight ahead and
/// goes off at the cow in its way, whose loss is the player's doing.
#[test]
fn a_crossbow_shoots_the_rocket_of_the_off_hand() {
    let mut r = range(&[("minecraft:crossbow", 1), ("minecraft:arrow", 3)]);
    r.give_offhand(rockets(2));
    let cow = r.cow(DVec3::new(4.5, 64.0, 10.5));
    r.world().entity_mut(cow).remove::<MobBrain>();
    let player = r.player;
    r.world().get_mut::<Rotation>(player).unwrap().pitch = 5.0;
    assert!(r.load());
    assert_eq!(r.offhand().count, 1, "one rocket is loaded");
    assert_eq!(r.slot(1).count, 3, "and no arrow");
    let loaded = charged_rocket(&r.slot(0)).expect("a rocket").expect("data");
    assert_eq!((loaded.flight, loaded.stars.len()), (1, 1));

    r.send(UseRequest::UseAir);
    assert!(!charged(&r.slot(0)));
    assert_eq!(durability_damage(&r.slot(0)), ROCKET_WEAR);
    // Eight blocks at 1.6 a tick, long before its time is over.
    r.ticks(8);
    assert_eq!(r.flying(), 0, "it went off at the cow");
    let health = r.world().get::<Health>(cow).map_or(0.0, |h| h.current);
    assert!(health < 10.0, "{health}");
    assert_eq!(r.world().get::<Health>(player).unwrap().current, 20.0);
}

/// Only the off hand's rockets are loaded, and Multishot makes three of one.
#[test]
fn rockets_in_the_inventory_are_not_loaded_and_multishot_shoots_three() {
    let mut r = range(&[("minecraft:crossbow", 1), (ROCKET, 5)]);
    assert!(!r.load());
    assert_eq!(r.slot(1).count, 5);

    let mut r = range(&[]);
    let crossbow = crate::item::enchant::with_enchantments(
        &stack("minecraft:crossbow", 1),
        [(Enchantment::Multishot, 1)],
    );
    let player = r.player;
    let mut main = r.world().get_mut::<MainInventory>(player).unwrap();
    main.0.set_item(0, crossbow).unwrap();
    r.give_offhand(rockets(1));
    assert!(r.load());
    assert!(r.offhand().is_empty(), "the last one is used up");
    r.send(UseRequest::UseAir);
    assert_eq!(r.flying(), 3);
    assert_eq!(durability_damage(&r.slot(0)), 3 * ROCKET_WEAR);
    // The load is spent: nothing is left to shoot or load.
    r.send(UseRequest::UseAir);
    assert_eq!(r.flying(), 3);
}
