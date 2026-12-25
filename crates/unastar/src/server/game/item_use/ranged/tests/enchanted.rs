//! Enchanted bows and crossbows and tipped arrows, shot through the item-use
//! queue at mobs that stand still. The numbers are the provisional ones of
//! `entity::projectile::enchanted`.

use super::*;
use crate::entity::components::{EffectType, Effects};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::fire;
use crate::entity::projectile::ProjectileFlight;
use crate::item::enchant::with_enchantments;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;

fn enchanted(item: &str, enchants: &[(Enchantment, u8)]) -> ItemStack {
    with_enchantments(&stack(item, 1), enchants.iter().copied())
}

impl Range {
    /// The player holds `weapon` and has `arrows` in the next slot.
    fn arm(&mut self, weapon: ItemStack, arrows: ItemStack) {
        let player = self.player;
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(0, weapon).unwrap();
        main.0.set_item(1, arrows).unwrap();
    }

    /// Look down by `pitch` degrees.
    fn pitch(&mut self, pitch: f32) {
        let player = self.player;
        self.world().get_mut::<Rotation>(player).unwrap().pitch = pitch;
    }

    /// A cow without a brain and with 100 health, its feet at `z`.
    fn target(&mut self, z: f64) -> Entity {
        let cow = self.cow(DVec3::new(4.5, 64.0, z));
        self.world()
            .entity_mut(cow)
            .insert(Health {
                current: 100.0,
                max: 100.0,
            })
            .remove::<MobBrain>();
        cow
    }

    fn lost(&mut self, mob: Entity) -> f32 {
        100.0 - self.world().get::<Health>(mob).unwrap().current
    }

    /// Draw the bow for `ticks` and let go, then let the arrow fly.
    fn shoot(&mut self, ticks: usize) {
        self.send(UseRequest::UseAir);
        self.ticks(ticks - 1);
        self.send(UseRequest::Release);
        self.ticks(8);
    }

    /// Load the crossbow and fire it, without letting the arrows fly on.
    fn load_and_fire(&mut self) {
        self.send(UseRequest::UseAir);
        for _ in 0..=CROSSBOW_LOAD_TICKS {
            if charged(&self.slot(0)) {
                break;
            }
            self.ticks(1);
        }
        assert!(charged(&self.slot(0)), "loaded");
        self.send(UseRequest::UseAir);
    }
}

/// A bow drawn half a second shoots at 1.25 blocks a tick for 3; Power V
/// makes 2.5 times the speed damage of it, 6 or 7 by the arrow's spread.
#[test]
fn power_raises_the_damage_and_punch_the_push() {
    let outcome = |enchants: &[(Enchantment, u8)]| {
        let mut r = range(&[]);
        r.arm(
            enchanted("minecraft:bow", enchants),
            stack("minecraft:arrow", 1),
        );
        r.pitch(15.0);
        let cow = r.target(5.5);
        r.ticks(1);
        r.shoot(10);
        let lost = r.lost(cow);
        r.ticks(20);
        let z = r.world().get::<Position>(cow).unwrap().0.z;
        (lost, z - 5.5)
    };
    let (plain, pushed) = outcome(&[]);
    assert_eq!(plain, 3.0);
    let (power, _) = outcome(&[(Enchantment::Power, 5)]);
    assert!((6.0..=7.0).contains(&power), "{power}");
    let (punch, punched) = outcome(&[(Enchantment::Punch, 2)]);
    assert_eq!(punch, plain, "Punch adds no damage");
    assert!(punched > pushed + 1.0, "{punched} and {pushed} blocks");
}

#[test]
fn flame_sets_the_target_alight_unless_the_arrow_got_wet() {
    let flame = enchanted("minecraft:bow", &[(Enchantment::Flame, 1)]);
    for wet in [false, true] {
        let mut r = range(&[]);
        r.arm(flame.clone(), stack("minecraft:arrow", 1));
        r.pitch(6.0);
        let cow = r.target(9.5);
        if wet {
            let chunk = r
                .world()
                .resource::<ChunkManager>()
                .get_by_coords(0, 0)
                .unwrap();
            let mut data = r.world().get_mut::<ChunkData>(chunk).unwrap();
            for (y, z) in [(64, 5), (65, 5), (64, 6), (65, 6)] {
                data.inner.set_block(4, y, z, *blocks::WATER);
            }
        }
        r.ticks(1);
        r.shoot(20);
        assert!(r.lost(cow) > 0.0, "wet {wet}: the arrow hits");
        assert_eq!(fire::is_burning(r.world(), cow), !wet, "wet {wet}");
    }
}

/// A flaming arrow lights the campfire it hits, an ordinary one does not.
#[test]
fn a_flaming_arrow_lights_a_campfire() {
    let campfire = BlockRegistry::vanilla()
        .get_by_name("minecraft:campfire")
        .unwrap();
    let state = |out: u8| {
        campfire
            .with_state_value(
                campfire.default_state_id,
                "extinguished",
                StateValue::Byte(out),
            )
            .unwrap()
    };
    let (lit, out) = (state(0), state(1));
    for flame in [true, false] {
        let mut r = range(&[]);
        let bow = if flame {
            enchanted("minecraft:bow", &[(Enchantment::Flame, 1)])
        } else {
            stack("minecraft:bow", 1)
        };
        r.arm(bow, stack("minecraft:arrow", 1));
        r.pitch(6.0);
        let chunk = r
            .world()
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        let cells: Vec<(i16, u8)> = (64..67)
            .flat_map(|y| (8..12).map(move |z| (y, z)))
            .collect();
        let mut data = r.world().get_mut::<ChunkData>(chunk).unwrap();
        for (y, z) in &cells {
            data.inner.set_block(4, *y, *z, out);
        }
        r.ticks(1);
        r.shoot(20);
        r.ticks(10);
        let data = r.world().get::<ChunkData>(chunk).unwrap();
        let burning = cells
            .iter()
            .filter(|(y, z)| data.inner.get_block(4, *y, *z) == lit);
        assert_eq!(burning.count(), usize::from(flame), "flame {flame}");
    }
}

#[test]
fn a_piercing_arrow_goes_through_as_many_mobs_as_its_level() {
    let mut r = range(&[]);
    r.arm(
        enchanted("minecraft:crossbow", &[(Enchantment::Piercing, 1)]),
        stack("minecraft:arrow", 1),
    );
    r.pitch(8.0);
    let cows = [6.5, 8.5, 10.5].map(|z| r.target(z));
    r.ticks(1);
    r.load_and_fire();
    r.ticks(8);
    let lost = cows.map(|cow| r.lost(cow));
    assert!(lost[0] > 0.0 && lost[1] > 0.0, "{lost:?}");
    assert_eq!(lost[2], 0.0, "it stops at the second");
}

/// A player whose absorption hearts soak the arrow up loses no health, but
/// the arrow hurt it: it burns, and the arrow flies on into the cow behind.
#[test]
fn absorption_does_not_stop_a_flaming_piercing_arrow() {
    use crate::entity::player_life::environment::Burning;
    use crate::server::game::attributes::Absorption;
    let mut r = range(&[]);
    r.arm(
        enchanted(
            "minecraft:crossbow",
            &[(Enchantment::Piercing, 1), (Enchantment::Flame, 1)],
        ),
        stack("minecraft:arrow", 1),
    );
    r.pitch(8.0);
    let eye = DVec3::new(4.5, 64.0 + crate::entity::PLAYER_EYE_HEIGHT, 6.5);
    let rival = r
        .world()
        .spawn((
            Player,
            Position(eye),
            Rotation::default(),
            GameMode::Survival,
            Health::default(),
            PlayerInput::default(),
            PlayerState::default(),
            RuntimeEntityId(2),
            Absorption(100.0),
        ))
        .id();
    let cow = r.target(8.5);
    r.ticks(1);
    r.load_and_fire();
    r.ticks(8);
    let world = r.world();
    assert_eq!(world.get::<Health>(rival).unwrap().current, 20.0);
    assert!(world.get::<Absorption>(rival).unwrap().0 < 100.0);
    assert!(world.get::<Burning>(rival).is_some(), "Flame");
    assert!(r.lost(cow) > 0.0, "Piercing");
}

#[test]
fn multishot_fires_three_arrows_for_one() {
    let mut r = range(&[]);
    r.arm(
        enchanted("minecraft:crossbow", &[(Enchantment::Multishot, 1)]),
        stack("minecraft:arrow", 3),
    );
    r.load_and_fire();
    assert_eq!(r.slot(1).count, 2, "one arrow is used");
    assert_eq!(durability_damage(&r.slot(0)), 3, "a point for each arrow");
    let world = r.world();
    let arrows = world
        .query_filtered::<(), With<ProjectileFlight>>()
        .iter(world)
        .count();
    let collectable = world
        .query_filtered::<(), (With<ProjectileFlight>, With<ProjectileItem>)>()
        .iter(world)
        .count();
    assert_eq!((arrows, collectable), (3, 1));
}

#[test]
fn quick_charge_loads_five_ticks_faster_a_level() {
    for (level, ticks) in [(1u8, 20), (3, 10), (255, 10)] {
        let mut r = range(&[]);
        r.arm(
            enchanted("minecraft:crossbow", &[(Enchantment::QuickCharge, level)]),
            stack("minecraft:arrow", 1),
        );
        // As a plain crossbow is loaded 25 ticks after the use's own.
        r.send(UseRequest::UseAir);
        r.ticks(ticks - 2);
        assert!(!charged(&r.slot(0)), "level {level}");
        r.ticks(2);
        assert!(charged(&r.slot(0)), "level {level}");
    }
}

/// Infinity spares a plain arrow and uses a tipped one up, which poisons
/// what it hits (data value 26: poison) and comes back tipped.
#[test]
fn infinity_keeps_plain_arrows_and_tipped_arrows_carry_their_potion() {
    let bow = enchanted("minecraft:bow", &[(Enchantment::Infinity, 1)]);
    let mut r = range(&[]);
    r.arm(bow.clone(), stack("minecraft:arrow", 1));
    r.shoot(20);
    assert_eq!(r.slot(1).count, 1);

    let mut r = range(&[]);
    r.arm(bow, stack("minecraft:arrow", 2).with_damage(26));
    r.pitch(10.0);
    let cow = r.target(7.5);
    r.ticks(1);
    r.shoot(20);
    assert_eq!(r.slot(1).count, 1, "a tipped arrow is used up");
    let effects = r.world().get::<Effects>(cow).expect("effects");
    assert!(effects.has(EffectType::POISON));

    // A crossbow keeps the potion while it is loaded.
    let mut r = range(&[]);
    r.arm(
        stack("minecraft:crossbow", 1),
        stack("minecraft:arrow", 1).with_damage(26),
    );
    r.load_and_fire();
    let world = r.world();
    let back: Vec<i16> = world
        .query::<&ProjectileItem>()
        .iter(world)
        .map(|item| item.0.damage)
        .collect();
    assert_eq!(back, [26]);
}
