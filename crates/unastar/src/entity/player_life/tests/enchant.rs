//! Enchantments on what a player wears and holds: the protection
//! enchantments, Thorns, the curse of vanishing, Mending, a mace and Fire
//! Aspect against a player, and the turtle helmet.

use jolyne::valentine::types::ItemUseOnActorInventoryTransaction;
use unastar_rules::ids::Enchantment;

use super::*;
use crate::entity::components::{
    ArmourInventory, EffectType, Effects, Experience, HeldSlot, MainInventory, PlayerInput,
};
use crate::entity::mob::combat::HurtTimer;
use crate::entity::mob::state::LastHurt;
use crate::entity::player_life::breath::PlayerBreath;
use crate::entity::player_life::environment::{Burning, PlayerFall};
use crate::entity::player_life::pvp::{self, Swing};
use crate::item::ItemStack;
use crate::item::enchant::{durability_damage, with_durability_damage, with_enchantments};
use crate::item::test_support::stack;
use crate::server::game::attributes::Absorption;

fn enchanted(item: &str, enchants: &[(Enchantment, u8)]) -> ItemStack {
    with_enchantments(&stack(item, 1), enchants.iter().copied())
}

impl Harness {
    fn wear(&mut self, slot: usize, piece: ItemStack) {
        let player = self.player;
        self.world()
            .get_mut::<ArmourInventory>(player)
            .unwrap()
            .set_slot(slot, piece)
            .unwrap();
    }

    /// The health 10 damage of `cause` from nobody takes from the player at
    /// full health.
    fn ten(&mut self, cause: ActorDamageCause) -> f32 {
        let player = self.player;
        let world = self.world();
        world.entity_mut(player).remove::<HurtTimer>();
        world.get_mut::<Health>(player).unwrap().current = 20.0;
        let hit = Hit {
            damage: 10.0,
            cause,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        super::super::hurt_player(world, player, &hit)
    }

    fn now(&mut self) -> u64 {
        self.world()
            .resource::<crate::ecs::resources::TickCounter>()
            .current
    }

    /// The health the player at 20 loses to `attacker`'s hit with `weapon`,
    /// `fall` blocks into a fall (0: standing).
    fn struck_by(&mut self, attacker: Entity, weapon: ItemStack, fall: f64) -> f32 {
        let victim = self.player;
        let now = self.now();
        let world = self.world();
        let id = weapon.item().unwrap().network_id();
        world
            .get_mut::<MainInventory>(attacker)
            .unwrap()
            .0
            .set_item(0, weapon)
            .unwrap();
        world.get_mut::<HeldSlot>(attacker).unwrap().0 = 0;
        *world.get_mut::<GameMode>(attacker).unwrap() = GameMode::Survival;
        world.entity_mut(victim).remove::<HurtTimer>();
        world.get_mut::<Health>(victim).unwrap().current = 20.0;
        let eye = world.get::<Position>(attacker).unwrap().0;
        let transaction = ItemUseOnActorInventoryTransaction {
            slot: 0,
            item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
                id: id as i16,
                ..Default::default()
            },
            from_position: Vec3 {
                x: eye.x as f32,
                y: eye.y as f32,
                z: eye.z as f32,
            },
            ..Default::default()
        };
        let swing = Swing {
            eye,
            on_ground: fall == 0.0,
            falling: fall > 0.0,
            sprinting: false,
            fall_distance: fall,
        };
        pvp::player_hits_player(world, attacker, victim, swing, &transaction, now).unwrap()
    }
}

fn close(ours: f32, expected: f32, what: &str) {
    assert!((ours - expected).abs() < 1e-4, "{what}: {ours}");
}

#[test]
fn each_protection_enchantment_works_against_its_own_causes() {
    use ActorDamageCause as Cause;
    let mut h = harness(Difficulty::Normal);
    // Leather boots: 1 armour point, which only some causes meet.
    let armoured = |damage: f32| unastar_data::armour::damage_after_armour(damage, 1.0, 0.0);
    for (enchantment, level, cause, expected) in [
        (Enchantment::Protection, 4, Cause::Fall, 8.4),
        (Enchantment::Protection, 4, Cause::Magic, 8.4),
        (Enchantment::Protection, 4, Cause::Starve, 10.0),
        (Enchantment::FireProtection, 4, Cause::FireTick, 6.8),
        (Enchantment::FireProtection, 4, Cause::Fall, 10.0),
        (Enchantment::FeatherFalling, 4, Cause::Fall, 5.2),
        (Enchantment::FeatherFalling, 4, Cause::FireTick, 10.0),
        (
            Enchantment::BlastProtection,
            4,
            Cause::EntityExplosion,
            armoured(10.0) * 0.68,
        ),
        (
            Enchantment::ProjectileProtection,
            2,
            Cause::Projectile,
            armoured(10.0) * 0.84,
        ),
        (
            Enchantment::ProjectileProtection,
            4,
            Cause::EntityAttack,
            armoured(10.0),
        ),
    ] {
        h.wear(
            3,
            enchanted("minecraft:leather_boots", &[(enchantment, level)]),
        );
        let lost = h.ten(cause);
        close(lost, expected, &format!("{enchantment} against {cause:?}"));
    }

    // Four pieces of Protection IV and Feather Falling IV would be 112 %;
    // the points stop at 80 %, crafted levels too.
    for level in [4, 255] {
        for (slot, piece) in ["helmet", "chestplate", "leggings", "boots"]
            .into_iter()
            .enumerate()
        {
            let enchants = [
                (Enchantment::Protection, level),
                (Enchantment::FeatherFalling, level),
            ];
            h.wear(
                slot,
                enchanted(&format!("minecraft:leather_{piece}"), &enchants),
            );
        }
        close(h.ten(Cause::Fall), 2.0, "the cap");
    }
}

#[test]
fn thorns_strike_a_mob_back_and_wear_the_piece() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    h.wear(
        1,
        enchanted("minecraft:iron_chestplate", &[(Enchantment::Thorns, 3)]),
    );
    let cow = h.cow();
    let worn = |h: &mut Harness| {
        let armour = h.world().get::<ArmourInventory>(player).unwrap();
        durability_damage(armour.chestplate())
    };
    // 45 % a hit: a run of 100 without one does not happen.
    for _ in 0..100 {
        h.world().entity_mut(player).remove::<HurtTimer>();
        h.world().get_mut::<Health>(player).unwrap().current = 20.0;
        let before = worn(&mut h);
        assert!(h.hit_from(cow, 3.0) > 0.0);
        let wear = worn(&mut h) - before;
        let Some(hurt) = h.world().get::<LastHurt>(cow).copied() else {
            assert_eq!(wear, 1, "a hit that Thorns did not answer");
            continue;
        };
        assert_eq!(
            (hurt.cause, hurt.attacker, hurt.by_player),
            (ActorDamageCause::Thorns, Some(player), true)
        );
        assert_eq!(wear, 3, "the hit's 1 and Thorns' 2");
        let lost = 10.0 - h.world().get::<Health>(cow).unwrap().current;
        assert!((1.0..5.0).contains(&lost), "{lost}");
        return;
    }
    panic!("Thorns III never struck back");
}

#[test]
fn curse_of_vanishing_destroys_the_item_on_death() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    let cursed = [(Enchantment::Vanishing, 1)];
    {
        let mut main = h.world().get_mut::<MainInventory>(player).unwrap();
        main.0
            .set_item(0, enchanted("minecraft:iron_sword", &cursed))
            .unwrap();
        main.0.set_item(1, stack("minecraft:diamond", 3)).unwrap();
    }
    h.wear(0, enchanted("minecraft:iron_helmet", &cursed));
    assert!(super::super::kill_player(h.world(), player));
    assert_eq!(h.drops(), [("minecraft:diamond".to_owned(), 3)]);
    let world = h.world();
    assert!(world.get::<MainInventory>(player).unwrap().0.is_empty());
    assert!(world.get::<ArmourInventory>(player).unwrap().is_empty());
}

/// An orb repairs two durability a point before it is experience; without a
/// damaged Mending item all of it is experience.
#[test]
fn mending_takes_an_orb_before_the_experience_bar() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    let mending = [(Enchantment::Mending, 1)];
    let held = |h: &mut Harness| {
        let world = h.world();
        let main = world.get::<MainInventory>(player).unwrap();
        let experience = world.get::<Experience>(player).unwrap();
        (
            durability_damage(main.0.item(0).unwrap()),
            experience.level,
            (experience.progress * 7.0).round() as i32,
        )
    };
    for (damage, value, left, points) in [(20, 7, 6, 0), (6, 7, 0, 4), (0, 3, 0, 3)] {
        let sword = with_durability_damage(&enchanted("minecraft:iron_sword", &mending), damage);
        {
            let world = h.world();
            let mut main = world.get_mut::<MainInventory>(player).unwrap();
            main.0.set_item(0, sword).unwrap();
            *world.get_mut::<Experience>(player).unwrap() = Experience::default();
        }
        let at = h.feet();
        let orb = crate::entity::xp_orb::spawn_orb(h.world(), at, value);
        for _ in 0..60 {
            if h.world().get_entity(orb).is_err() {
                break;
            }
            h.tick();
        }
        assert!(h.world().get_entity(orb).is_err(), "collected");
        assert_eq!(held(&mut h), (left, 0, points), "{damage} damage, {value}");
    }
}

/// A second player's hits on Steve: a mace's smash with its own death
/// message, and Fire Aspect.
#[test]
fn a_mace_and_fire_aspect_reach_another_player() {
    let mut h = harness(Difficulty::Normal);
    let victim = h.player;
    let viewer = h.viewer();
    let sword = enchanted("minecraft:wooden_sword", &[(Enchantment::FireAspect, 1)]);
    assert!(h.struck_by(viewer.entity, sword, 0.0) > 0.0);
    let now = h.now();
    let burning = h.world().get::<Burning>(victim).copied().expect("alight");
    assert_eq!(burning.until_tick, now + 80);

    h.drain();
    // (6 + 4 x 2) x 1.5 = 21 kills from 20.
    let mace = stack("minecraft:mace", 1);
    assert_eq!(h.struck_by(viewer.entity, mace, 2.0), 20.0);
    assert!(h.dead());
    let packets = h.drain();
    let keys: Vec<String> = death_infos(&packets)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    assert_eq!(keys, ["death.attack.maceSmash.player"]);
}

/// Absorption hearts that soak a hit up do not undo it: a 10-block smash on
/// Protection IV netherite deals 45, of which 25.2 pass the armour and 9.072
/// the enchantments, less than 16 absorption. No health goes, but the smash
/// ends the attacker's fall and throws it up again, Fire Aspect burns and the
/// mace wears.
#[test]
fn a_smash_that_absorption_soaks_up_still_lands() {
    let mut h = harness(Difficulty::Normal);
    let victim = h.player;
    for (slot, piece) in ["helmet", "chestplate", "leggings", "boots"]
        .into_iter()
        .enumerate()
    {
        let piece = format!("minecraft:netherite_{piece}");
        h.wear(slot, enchanted(&piece, &[(Enchantment::Protection, 4)]));
    }
    let viewer = h.viewer();
    let attacker = viewer.entity;
    h.world().entity_mut(victim).insert(Absorption(16.0));
    h.world()
        .get_mut::<PlayerFall>(attacker)
        .unwrap()
        .fall
        .distance = 10.0;
    let mace = enchanted(
        "minecraft:mace",
        &[(Enchantment::WindBurst, 3), (Enchantment::FireAspect, 2)],
    );
    assert_eq!(h.struck_by(attacker, mace, 10.0), 0.0, "no health goes");
    assert_eq!(h.health(), 20.0);
    let world = h.world();
    close(
        world.get::<Absorption>(victim).unwrap().0,
        16.0 - 9.072,
        "absorption left",
    );
    assert_eq!(
        world.get::<PlayerFall>(attacker).unwrap().fall.distance,
        0.0
    );
    assert_eq!(world.get::<PlayerInput>(attacker).unwrap().velocity.y, 2.2);
    assert!(world.get::<Burning>(victim).is_some(), "Fire Aspect");
    let main = world.get::<MainInventory>(attacker).unwrap();
    assert_eq!(durability_damage(main.0.item(0).unwrap()), 1);
}

#[test]
fn thorns_answer_a_hit_that_absorption_soaks_up() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    h.wear(
        1,
        enchanted("minecraft:iron_chestplate", &[(Enchantment::Thorns, 3)]),
    );
    let cow = h.cow();
    // 45 % a hit: a run of 100 without one does not happen.
    for _ in 0..100 {
        h.world()
            .entity_mut(player)
            .remove::<HurtTimer>()
            .insert(Absorption(16.0));
        assert_eq!(h.hit_from(cow, 3.0), 0.0, "no health goes");
        if h.world().get::<LastHurt>(cow).is_some() {
            return;
        }
    }
    panic!("Thorns III never struck back");
}

/// How the player of [`only_a_free_fall_becomes_a_smash`] comes down.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Descent {
    Free,
    SlowFalling,
    Vines,
    /// Sliding down the side of honey blocks.
    Honey,
    /// Sinking in water, in creative mode.
    CreativeWater,
    /// A free fall that ends in a teleport.
    Teleported,
}

/// Four blocks down, then a mace hit: only the free fall makes a smash. The
/// slow and the held descents hurt nobody at the ground either.
#[test]
fn only_a_free_fall_becomes_a_smash() {
    let state = |name: &str| {
        crate::registry::BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .unwrap()
    };
    for descent in [
        Descent::Free,
        Descent::SlowFalling,
        Descent::Vines,
        Descent::Honey,
        Descent::CreativeWater,
        Descent::Teleported,
    ] {
        let mut h = harness(Difficulty::Normal);
        let player = h.player;
        let mut top = HOME + DVec3::Y * 12.0;
        let column = |h: &mut Harness, east: i32, block: u32| {
            for y in 0..15 {
                h.set_block(HOME.floor().as_ivec3() + IVec3::new(east, y, 0), block);
            }
        };
        match descent {
            Descent::Free | Descent::Teleported => {}
            Descent::SlowFalling => {
                crate::entity::effects::give(
                    h.world(),
                    player,
                    EffectType::SLOW_FALLING,
                    crate::entity::components::ActiveEffect::new(0, 6000),
                );
            }
            Descent::Vines => column(&mut h, 0, state("minecraft:vine")),
            Descent::Honey => {
                // The box reaches 0.05 into the honey's cell, whose side
                // stands 0.0625 back.
                top.x += 0.25;
                column(&mut h, 1, state("minecraft:honey_block"));
            }
            Descent::CreativeWater => {
                h.set_mode(GameMode::Creative);
                column(&mut h, 0, *blocks::WATER);
            }
        }
        h.put(top);
        let mut ticks = 0;
        while h.feet().y > top.y - 4.0 {
            h.idle();
            ticks += 1;
            assert!(ticks < 300, "{descent:?}: at {}", h.feet());
        }
        if descent == Descent::Teleported {
            use crate::server::game::item_use::{TeleportCause, teleport};
            let to = h.feet() + DVec3::Y * 2.0;
            teleport(h.world(), player, to, TeleportCause::ChorusFruit);
            h.tick();
        }

        let feet = h.feet();
        let world = h.world();
        let cow = spawn_mob(
            world,
            "minecraft:cow",
            feet - DVec3::X * 2.0,
            0.0,
            SpawnCause::Spawned,
        )
        .unwrap();
        *world.get_mut::<Health>(cow).unwrap() = Health {
            current: 100.0,
            max: 100.0,
        };
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, stack("minecraft:mace", 1))
            .unwrap();
        crate::entity::mob::combat::player_attack(world, player, cow, &Default::default());
        let cause = world.get::<LastHurt>(cow).expect("the hit landed").cause;
        let lost = 100.0 - world.get::<Health>(cow).unwrap().current;
        if descent == Descent::Free {
            assert_eq!(cause, ActorDamageCause::MaceSmash);
            continue;
        }
        assert_eq!(
            (cause, lost),
            (ActorDamageCause::EntityAttack, 6.0),
            "{descent:?}"
        );
        world.despawn(cow);
        if matches!(
            descent,
            Descent::SlowFalling | Descent::Vines | Descent::Honey
        ) {
            let landed = (0..400).any(|_| h.idle());
            assert!(landed, "{descent:?} never landed");
            h.idle();
            assert_eq!(h.health(), 20.0, "{descent:?} lands unhurt");
        }
    }
}

/// On land the helmet keeps ten seconds of Water Breathing up; under water
/// they run out once and only then does the air drop.
#[test]
fn a_turtle_helmet_adds_ten_seconds_of_air() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    h.wear(0, stack("minecraft:turtle_helmet", 1));
    let left = |h: &mut Harness| {
        h.world()
            .get::<Effects>(player)
            .and_then(|effects| effects.get(EffectType::WATER_BREATHING))
            .map_or(0, |effect| effect.duration_ticks)
    };
    // The air fills after the join, then the effect stays up on land.
    h.ticks(40);
    for _ in 0..60 {
        h.tick();
        let left = left(&mut h);
        assert!((179..=200).contains(&left), "{left}");
    }
    let feet = HOME.floor().as_ivec3();
    for y in 0..2 {
        h.set_block(feet + IVec3::Y * y, *blocks::WATER);
    }
    let full = h.world().get::<PlayerBreath>(player).unwrap().air;
    let mut dived = 0;
    while h.world().get::<PlayerBreath>(player).unwrap().air == full {
        h.tick();
        dived += 1;
        assert!(dived < 300, "the helmet's effect never ran out");
    }
    assert!((179..=202).contains(&dived), "{dived} ticks");
    assert_eq!(left(&mut h), 0, "not given again under water");
}
