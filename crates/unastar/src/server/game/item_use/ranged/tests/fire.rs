//! What Flame and Fire Aspect light, what Fire and Blast Protection spare, and
//! the enchanted bow of a mob. The numbers are the provisional ones of the
//! parity row `crafting.enchantments`.

use super::*;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{ArmourInventory, Velocity};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::{enchant_armour, fire};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::player_life::environment::{Burning, ignite_player};
use crate::entity::systems::BlockSource;
use crate::item::enchant::with_enchantments;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::item_use::on_block::use_on_block;
use glam::IVec3;

const TOP: u8 = 1;

fn enchanted(item: &str, enchantment: Enchantment, level: u8) -> ItemStack {
    with_enchantments(&stack(item, 1), [(enchantment, level)])
}

impl Range {
    fn put(&mut self, pos: IVec3, name: &str, state: Option<(&str, u8)>) {
        let world = self.world();
        let registry = world.registry();
        let entry = registry.get_by_name(name).unwrap();
        let id = entry.default_state_id;
        let id = state.map_or(id, |(property, value)| {
            entry
                .with_state_value(id, property, StateValue::Byte(value))
                .unwrap()
        });
        set_block(world, pos, id, false);
    }

    fn state(&mut self, pos: IVec3, property: &str) -> Option<StateValue> {
        let world = self.world();
        let state = world.block_at(pos)?;
        let entry = world.registry().get_by_runtime_id(state)?;
        entry.state_value(state, property)
    }

    fn count(&mut self, identifier: &str) -> usize {
        let world = self.world();
        world
            .query::<&MobKind>()
            .iter(world)
            .filter(|kind| kind.0.identifier.as_ref() == identifier)
            .count()
    }

    fn hold(&mut self, slot: usize, stack: ItemStack) {
        let player = self.player;
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(slot, stack).unwrap();
    }

    fn wear(&mut self, slot: usize, piece: ItemStack) {
        let player = self.player;
        let mut armour = self.world().get_mut::<ArmourInventory>(player).unwrap();
        armour.set_slot(slot, piece).unwrap();
    }
}

/// A flaming arrow primes the TNT and lights the campfire it hits, one without
/// Flame does neither.
#[test]
fn flaming_arrows_light_tnt_and_campfires() {
    let target = IVec3::new(4, 65, 8);
    for flame in [true, false] {
        for block in ["minecraft:tnt", "minecraft:campfire"] {
            let mut r = range(&[("minecraft:bow", 1), ("minecraft:arrow", 1)]);
            if flame {
                r.hold(0, enchanted("minecraft:bow", Enchantment::Flame, 1));
            }
            let campfire = block == "minecraft:campfire";
            r.put(target, block, campfire.then_some(("extinguished", 1)));
            let player = r.player;
            // From 65.5 down to the lower half of the block six blocks away.
            r.world().get_mut::<Rotation>(player).unwrap().pitch = 3.0;
            r.ticks(1);
            r.send(UseRequest::UseAir);
            r.ticks(24);
            r.send(UseRequest::Release);
            r.ticks(6);
            if campfire {
                let unlit = r.state(target, "extinguished");
                assert_eq!(unlit, Some(StateValue::Byte(u8::from(!flame))));
            } else {
                assert_eq!(r.count("minecraft:tnt"), usize::from(flame));
                let gone = r.state(target, "explode_bit").is_none();
                assert_eq!(gone, flame, "the block is there or the primed TNT is");
            }
        }
    }
}

/// A sword with Fire Aspect lights TNT, a campfire and a candle for a point of
/// wear each, sets no fire on stone, and one without it lights nothing.
#[test]
fn fire_aspect_lights_blocks_but_sets_no_fire() {
    let at = IVec3::new(4, 64, 5);
    let sword = "minecraft:iron_sword";
    let mut r = range(&[(sword, 1)]);
    let player = r.player;
    r.put(at, "minecraft:candle", None);
    assert!(!use_on_block(r.world(), player, at, TOP));

    r.hold(0, enchanted(sword, Enchantment::FireAspect, 1));
    assert!(use_on_block(r.world(), player, at, TOP));
    assert_eq!(r.state(at, "lit"), Some(StateValue::Byte(1)));
    assert!(!use_on_block(r.world(), player, at, TOP), "it burns");
    r.put(at, "minecraft:campfire", Some(("extinguished", 1)));
    assert!(use_on_block(r.world(), player, at, TOP));
    assert_eq!(r.state(at, "extinguished"), Some(StateValue::Byte(0)));
    r.put(at, "minecraft:tnt", None);
    assert!(use_on_block(r.world(), player, at, TOP));
    assert_eq!(r.count("minecraft:tnt"), 1);
    assert_eq!(durability_damage(&r.slot(0)), 3);

    r.put(at, "minecraft:stone", None);
    assert!(!use_on_block(r.world(), player, at, TOP));
    let world = r.world();
    let above = world.block_at(at + IVec3::Y).unwrap();
    assert!(
        world
            .registry()
            .is(above, crate::registry::block::BlockId::AIR)
    );
}

/// The levels worn add up: level IV beside level I burns for a quarter of the time
/// (BDS 1.26.51: 40 ticks of 160). A cow in nothing burns all of it.
#[test]
fn fire_protection_shortens_burning() {
    let mut r = range(&[]);
    let player = r.player;
    r.world()
        .entity_mut(player)
        .insert(ArmourInventory::default());
    let helmet = |level| enchanted("minecraft:iron_helmet", Enchantment::FireProtection, level);
    let boots = enchanted("minecraft:iron_boots", Enchantment::FireProtection, 1);
    r.wear(0, helmet(4));
    r.wear(3, boots);
    let now = r.world().resource::<TickCounter>().current;
    ignite_player(r.world(), player, now, 200);
    let until = r.world().get::<Burning>(player).unwrap().until_tick;
    assert_eq!(until - now, 50);

    let cow = r.cow(DVec3::new(4.5, 64.0, 9.5));
    fire::ignite(r.world(), cow, 200);
    let until = r.world().get::<fire::Burning>(cow).unwrap().until_tick;
    assert_eq!(until - now, 200);
}

/// The same blast throws a zombie in Blast Protection IV with two fifths of the
/// push on top of its hurt knockback.
#[test]
fn blast_protection_lessens_the_push() {
    let thrown = |level: u8| {
        let mut r = range(&[]);
        let world = r.world();
        let zombie = spawn_mob(
            world,
            "minecraft:zombie",
            DVec3::new(8.5, 64.0, 8.5),
            0.0,
            SpawnCause::Spawned,
        )
        .unwrap();
        world.entity_mut(zombie).remove::<MobBrain>();
        let mut gear = world.get_mut::<MobEquipment>(zombie).unwrap();
        for slot in GearSlot::ARMOUR {
            gear.set(slot, ItemStack::EMPTY, false);
        }
        let piece = enchanted("minecraft:iron_boots", Enchantment::BlastProtection, level);
        gear.set(GearSlot::Feet, piece, false);
        assert!((enchant_armour::blast_push(world, zombie) - 0.4).abs() < 1e-9 || level != 4);
        let centre = DVec3::new(5.5, 64.5, 8.5);
        let blast = Blast {
            centre,
            damage_centre: centre,
            power: 4.0,
            source: None,
            breaks_blocks: false,
            causes_fire: false,
            max_resistance: f32::MAX,
            damage_scaling: 0.0,
            knockback_scaling: 1.0,
            drop_chance: 1.0,
            sound: "explode".into(),
        };
        explode(world, &blast);
        world.get::<Velocity>(zombie).unwrap().0.x
    };
    let (low, high) = (thrown(1), thrown(4));
    assert!(high < low, "{high} and {low}");
}

/// A skeleton's bow gives its arrows what a player's would.
#[test]
fn a_skeletons_enchanted_bow_shoots_enchanted_arrows() {
    let mut r = range(&[]);
    let world = r.world();
    world
        .resource_mut::<crate::world::rules::GameRules>()
        .do_mob_spawning = false;
    crate::world::clock::set_time(world, 18_000);
    let skeleton = spawn_mob(
        world,
        "minecraft:skeleton",
        DVec3::new(4.5, 64.0, 11.5),
        180.0,
        SpawnCause::Spawned,
    )
    .unwrap();
    let bow = enchanted("minecraft:bow", Enchantment::Power, 3);
    let mut gear = world.get_mut::<MobEquipment>(skeleton).unwrap();
    gear.set(GearSlot::Mainhand, bow, false);
    for _ in 0..300 {
        r.ticks(1);
        let world = r.world();
        let powers: Vec<u8> = world
            .query_filtered::<Option<&ArrowEnchants>, With<crate::entity::projectile::ProjectileFlight>>()
            .iter(world)
            .map(|enchants| enchants.map_or(0, |enchants| enchants.power))
            .collect();
        if let Some(power) = powers.first() {
            assert_eq!(*power, 3);
            return;
        }
    }
    panic!("it never shot");
}
