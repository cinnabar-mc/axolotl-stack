//! What the weapon's and the armour's enchantments do to a player's hit on a
//! mob. The numbers BDS 1.26.51 measured on players (Protection, the
//! Knockback push) are the same ones here; the others are the provisional
//! ones of `mob::combat::enchant`.

use unastar_rules::ids::Enchantment;

use super::*;
use crate::entity::components::{EffectType, Effects, PlayerInput};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::fire;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::player_life::environment::PlayerFall;
use crate::item::enchant::with_enchantments;
use crate::item::test_support::stack;

const AT: DVec3 = DVec3::new(8.5, 64.0, 8.5);

fn enchanted(item: &str, enchants: &[(Enchantment, u8)]) -> ItemStack {
    with_enchantments(&stack(item, 1), enchants.iter().copied())
}

fn base(item: &str) -> f32 {
    unastar_data::melee::attack_damage(Some(item))
}

impl Harness {
    /// An adult `mob` with 100 health, no brain and nothing on, at [`AT`].
    fn dummy(&mut self, mob: &str) -> Entity {
        let world = self.world();
        let entity = loop {
            let entity = spawn_mob(world, mob, AT, 0.0, SpawnCause::Event).unwrap();
            crate::entity::definition::apply_pending_definitions(world);
            let baby = world
                .get::<crate::entity::definition::flags::ActorFlags>(entity)
                .is_some_and(|flags| {
                    flags
                        .get(jolyne::valentine::actor_flags::BABY)
                        .unwrap_or(false)
                });
            if !baby {
                break entity;
            }
            world.despawn(entity);
        };
        world
            .entity_mut(entity)
            .insert((
                MobEquipment::default(),
                crate::entity::mob::attributes::KnockbackResistance::NONE,
                Velocity::default(),
                Health {
                    current: 100.0,
                    max: 100.0,
                },
            ))
            .remove::<MobBrain>();
        entity
    }

    /// An adult cow at [`AT`] with `health` left and no brain. It went through
    /// its spawn event, which a [`Self::dummy`] did not: the adult group pays
    /// the experience.
    fn paying_cow(&mut self, health: f32) -> Entity {
        let cow = self.cow(AT);
        let mut entity = self.world().entity_mut(cow);
        entity.remove::<MobBrain>();
        entity.get_mut::<Health>().unwrap().current = health;
        cow
    }

    fn hold_stack(&mut self, stack: ItemStack) {
        let player = self.player;
        self.world()
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, stack)
            .unwrap();
    }

    /// The health one hit with `weapon` takes from a fresh `mob`.
    fn loss(&mut self, mob: &str, weapon: ItemStack) -> f32 {
        let target = self.dummy(mob);
        self.hold_stack(weapon);
        self.attack(target);
        let lost = 100.0 - self.health(target);
        self.world().despawn(target);
        lost
    }

    /// Whether an experience orb appears, or the player collects one, within
    /// `ticks`.
    fn pays_experience(&mut self, ticks: u32) -> bool {
        let player = self.player;
        (0..ticks).any(|_| {
            self.server.tick();
            let earned = self.world().get::<Experience>(player).unwrap().progress > 0.0;
            earned || !self.orbs().is_empty()
        })
    }

    /// Put the player `fall` blocks into a fall.
    fn falling(&mut self, fall: f64) {
        let player = self.player;
        let mut state = PlayerFall::default();
        state.fall.distance = fall;
        self.world()
            .entity_mut(player)
            .insert((state, PlayerInput::default()));
    }
}

#[test]
fn smite_and_bane_of_arthropods_hurt_only_their_kind() {
    let mut h = harness(41);
    let sword = "minecraft:iron_sword";
    let base = base(sword);
    let smite = enchanted(sword, &[(Enchantment::Smite, 5)]);
    let bane = enchanted(sword, &[(Enchantment::BaneOfArthropods, 5)]);
    for (mob, smite_adds, bane_adds) in [
        ("minecraft:zombie", 12.0, 0.0),
        ("minecraft:spider", 0.0, 12.0),
        ("minecraft:cow", 0.0, 0.0),
    ] {
        assert_eq!(h.loss(mob, smite.clone()), base + smite_adds, "{mob}");
        assert_eq!(h.loss(mob, bane.clone()), base + bane_adds, "{mob}");
    }

    let spider = h.dummy("minecraft:spider");
    h.hold_stack(bane);
    h.attack(spider);
    let slowness = h
        .world()
        .get::<Effects>(spider)
        .and_then(|effects| effects.get(EffectType::SLOWNESS))
        .cloned()
        .expect("an arthropod is slowed");
    assert_eq!(slowness.level, 3);
    assert!((20..70).contains(&slowness.duration_ticks), "{slowness:?}");
}

#[test]
fn a_level_beyond_vanilla_counts_as_the_highest() {
    let mut h = harness(42);
    let sword = "minecraft:iron_sword";
    let crafted = enchanted(
        sword,
        &[(Enchantment::Sharpness, 255), (Enchantment::Knockback, 255)],
    );
    let vanilla = enchanted(
        sword,
        &[(Enchantment::Sharpness, 5), (Enchantment::Knockback, 2)],
    );
    let mut hit = |weapon: ItemStack| {
        let cow = h.dummy("minecraft:cow");
        h.hold_stack(weapon);
        h.attack(cow);
        let velocity = h.world().get::<Velocity>(cow).unwrap().0;
        let lost = 100.0 - h.health(cow);
        h.world().despawn(cow);
        (lost, velocity)
    };
    let expected = hit(vanilla);
    // Knockback II: 0.4, then half of it kept and 0.4 x 2.3 added, as BDS
    // pushes a player.
    assert!((expected.1.x - 1.12).abs() < 1e-6, "{}", expected.1);
    assert_eq!(hit(crafted), expected);
}

#[test]
fn impaling_needs_the_target_in_water() {
    let mut h = harness(43);
    let trident = enchanted("minecraft:trident", &[(Enchantment::Impaling, 5)]);
    let base = base("minecraft:trident");
    assert_eq!(h.loss("minecraft:cow", trident.clone()), base);
    let world = h.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    world
        .get_mut::<ChunkData>(chunk)
        .unwrap()
        .inner
        .set_block(8, 64, 8, *blocks::WATER);
    assert_eq!(h.loss("minecraft:cow", trident), base + 12.0);
}

/// Fire Aspect burns 4 seconds a level: 4 x level - 1 burns of 1 land, and a
/// mob that burns to death after the hit is still the player's kill.
#[test]
fn fire_aspect_burns_and_the_kill_stays_the_players() {
    let mut h = harness(44);
    let sword = "minecraft:wooden_sword";
    for level in [1u8, 2] {
        let cow = h.dummy("minecraft:cow");
        h.hold_stack(enchanted(sword, &[(Enchantment::FireAspect, level)]));
        h.attack(cow);
        assert!(fire::is_burning(h.world(), cow));
        for _ in 0..80 * u32::from(level) + 1 {
            h.server.tick();
        }
        assert!(!fire::is_burning(h.world(), cow));
        let burnt = 4.0 * f32::from(level) - 1.0;
        assert_eq!(h.health(cow), 100.0 - base(sword) - burnt, "level {level}");
        h.world().despawn(cow);
    }

    let cow = h.paying_cow(base(sword) + 2.0);
    h.attack(cow);
    assert!(
        h.pays_experience(120),
        "the burn's kill pays its experience"
    );
    assert!(h.world().get_entity(cow).is_err(), "burned to death");
}

/// A kill in the last ticks a player's hit counts is the player's, and still is
/// when the experience comes 20 ticks later: by then the hit no longer counts.
#[test]
fn a_late_kill_still_pays_experience() {
    for (left, pays) in [(5, true), (0, false)] {
        let mut h = harness(48);
        let sword = "minecraft:wooden_sword";
        let cow = h.paying_cow(base(sword) + 4.0);
        h.hold_stack(enchanted(sword, &[(Enchantment::FireAspect, 2)]));
        h.attack(cow);
        assert!(h.world().get::<Dead>(cow).is_none());
        let world = h.world();
        world.resource_mut::<TickCounter>().current += constants::LAST_HIT_BY_PLAYER_TICKS - left;
        let drowned = Hit {
            damage: 100.0,
            cause: ActorDamageCause::Drowning,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        hurt_mob(world, cow, drowned);
        assert!(world.get::<Dead>(cow).is_some(), "it drowned");
        assert_eq!(h.pays_experience(40), pays, "{left} ticks left");
    }
}

/// An enchanted book only stores its enchantments: it hits like the hand.
#[test]
fn an_enchanted_book_is_no_weapon() {
    let mut h = harness(49);
    let book = enchanted(
        "minecraft:enchanted_book",
        &[
            (Enchantment::Sharpness, 5),
            (Enchantment::Smite, 5),
            (Enchantment::Knockback, 2),
            (Enchantment::FireAspect, 2),
        ],
    );
    let zombie = h.dummy("minecraft:zombie");
    h.hold_stack(book);
    h.attack(zombie);
    let hand = unastar_data::melee::attack_damage(None);
    assert_eq!(h.health(zombie), 100.0 - hand);
    assert!(!fire::is_burning(h.world(), zombie));
    let velocity = h.world().get::<Velocity>(zombie).unwrap().0;
    assert!((velocity.x - 0.4).abs() < 1e-6, "{velocity}");
}

/// Four diamond pieces leave 2.24 of a diamond sword's 8, and Protection IV
/// on each 0.8064 (the BDS 1.26.51 PvP sweep's numbers, on a player).
#[test]
fn a_mobs_armour_and_protection_reduce_a_hit() {
    let mut h = harness(45);
    let sword = || stack("minecraft:diamond_sword", 1);
    for (protection, expected) in [(0u8, 2.24f32), (4, 0.8064)] {
        let zombie = h.dummy("minecraft:zombie");
        let mut gear = MobEquipment::default();
        for (slot, item) in GearSlot::ARMOUR.into_iter().zip([
            "minecraft:diamond_helmet",
            "minecraft:diamond_chestplate",
            "minecraft:diamond_leggings",
            "minecraft:diamond_boots",
        ]) {
            let piece = enchanted(item, &[(Enchantment::Protection, protection)]);
            gear.set(slot, piece, false);
        }
        h.world().entity_mut(zombie).insert(gear);
        h.hold_stack(sword());
        h.attack(zombie);
        let lost = 100.0 - h.health(zombie);
        assert!((lost - expected).abs() < 1e-4, "{protection}: {lost}");

        // Breach IV gives back 60 of the armour's 74 % against a mace's 6.
        if protection == 0 {
            h.world().get_mut::<Health>(zombie).unwrap().current = 100.0;
            h.world().entity_mut(zombie).remove::<HurtTimer>();
            h.hold_stack(enchanted("minecraft:mace", &[(Enchantment::Breach, 4)]));
            h.attack(zombie);
            let lost = 100.0 - h.health(zombie);
            assert!((lost - 5.16).abs() < 1e-4, "Breach: {lost}");
        }
        h.world().despawn(zombie);
    }
}

#[test]
fn a_mace_turns_the_fall_into_damage_once() {
    let mut h = harness(46);
    let player = h.player;
    let mace = |enchants: &[(Enchantment, u8)]| enchanted("minecraft:mace", enchants);
    let mut smash = |fall: f64, weapon: ItemStack| {
        let cow = h.dummy("minecraft:cow");
        h.hold_stack(weapon);
        h.falling(fall);
        h.attack(cow);
        let cause = h.world().get::<LastHurt>(cow).unwrap().cause;
        let result = (100.0 - h.health(cow), cause);
        // The fall is spent: the next hit of the tick is a plain one.
        h.world().entity_mut(cow).remove::<HurtTimer>();
        h.world().get_mut::<Health>(cow).unwrap().current = 100.0;
        h.attack(cow);
        let next = 100.0 - h.health(cow);
        h.world().despawn(cow);
        (result, next)
    };
    // 1.4 blocks are a critical hit, 6 x 1.5; its fall is not spent.
    assert_eq!(
        smash(1.4, mace(&[])),
        ((9.0, ActorDamageCause::EntityAttack), 9.0)
    );
    // 10 blocks: (6 + 12 + 10 + 2) x 1.5, with Density V 25 more.
    assert_eq!(
        smash(10.0, mace(&[])),
        ((45.0, ActorDamageCause::MaceSmash), 6.0)
    );
    assert_eq!(
        smash(10.0, mace(&[(Enchantment::Density, 5)])),
        ((82.5, ActorDamageCause::MaceSmash), 6.0)
    );
    // Any other weapon only crits.
    let sword = stack("minecraft:iron_sword", 1);
    let crit = base("minecraft:iron_sword") * 1.5;
    assert_eq!(
        smash(10.0, sword),
        ((crit, ActorDamageCause::EntityAttack), crit)
    );

    smash(10.0, mace(&[(Enchantment::WindBurst, 3)]));
    let fall = h.world().get::<PlayerFall>(player).unwrap().fall.distance;
    assert_eq!(fall, 0.0, "the smash ended the fall");
    let velocity = h.world().get::<PlayerInput>(player).unwrap().velocity;
    assert_eq!(velocity.y, 2.2, "Wind Burst III throws the attacker up");
    let feet = crate::entity::geometry::feet_position(h.world(), player).unwrap();
    let counted = |h: &mut Harness, below: f64| {
        let at = feet - DVec3::Y * below;
        crate::entity::projectile::wind::fall_after_burst(h.world(), player, at, 24.0)
    };
    assert_eq!(counted(&mut h, 0.0), 0.0, "and spares the fall back");
    assert_eq!(counted(&mut h, 5.0), 5.0, "but not a deeper one");
}

/// A smash pushes who stands beside its target, away from it and up, a pig four
/// blocks off not at all; a plain hit pushes nobody else.
#[test]
fn a_smash_pushes_those_around_its_target() {
    let mut h = harness(47);
    let cow = h.dummy("minecraft:cow");
    let mut beside = |away: f64| {
        let pig = h.dummy("minecraft:pig");
        let world = h.world();
        world.get_mut::<Position>(pig).unwrap().0 = AT + DVec3::X * away;
        world.get_mut::<Velocity>(pig).unwrap().0 = DVec3::ZERO;
        pig
    };
    let (near, far) = (beside(2.0), beside(4.0));
    let speed = |h: &mut Harness, pig| h.world().get::<Velocity>(pig).unwrap().0;
    h.hold_stack(stack("minecraft:mace", 1));
    h.falling(0.5);
    h.attack(cow);
    assert_eq!(speed(&mut h, near), DVec3::ZERO);
    h.world().entity_mut(cow).remove::<HurtTimer>();
    h.falling(3.0);
    h.attack(cow);
    let pushed = speed(&mut h, near);
    assert!(
        (pushed - DVec3::new(1.05, 0.7, 0.0)).length() < 1e-6,
        "{pushed}"
    );
    assert_eq!(speed(&mut h, far), DVec3::ZERO);
}

/// A smash raises dust at the feet of a target on the ground, not of one in the
/// air, and a plain hit none (level event 9815 of Mojang's protocol docs).
#[test]
fn a_smash_on_the_ground_raises_dust() {
    let mut h = harness(47);
    let cow = h.dummy("minecraft:cow");
    h.hold_stack(stack("minecraft:mace", 1));
    for (fall, grounded, raised) in [(0.5, true, 0), (3.0, true, 1), (3.0, false, 0)] {
        h.world().entity_mut(cow).remove::<HurtTimer>();
        h.world()
            .entity_mut(cow)
            .insert(crate::entity::components::OnGround(grounded));
        h.falling(fall);
        h.drain();
        h.attack(cow);
        let dust = h
            .drain()
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::LevelEventPacket(event) if event.event_id == 9815)
            })
            .count();
        assert_eq!(dust, raised, "{fall} blocks, on the ground: {grounded}");
    }
}

#[test]
fn a_mobs_thorns_strike_the_player_back() {
    let mut h = harness(47);
    let player = h.player;
    h.world()
        .insert_resource(crate::world::rules::Difficulty::Normal);
    let zombie = h.dummy("minecraft:zombie");
    let mut gear = MobEquipment::default();
    let chest = enchanted("minecraft:iron_chestplate", &[(Enchantment::Thorns, 3)]);
    gear.set(GearSlot::Chest, chest, false);
    h.world().entity_mut(zombie).insert(gear);
    h.hold(None);
    // 45 % a hit: a run of 200 without one does not happen.
    for _ in 0..200 {
        h.world().entity_mut(zombie).remove::<HurtTimer>();
        h.attack(zombie);
        let hurt = h.world().get::<LastHurt>(player).copied();
        if let Some(hurt) = hurt {
            assert_eq!(
                (hurt.cause, hurt.attacker),
                (ActorDamageCause::Thorns, Some(zombie))
            );
            let lost = 20.0 - h.world().get::<Health>(player).unwrap().current;
            assert!((1.0..5.0).contains(&lost), "{lost}");
            return;
        }
    }
    panic!("Thorns III never struck back");
}
