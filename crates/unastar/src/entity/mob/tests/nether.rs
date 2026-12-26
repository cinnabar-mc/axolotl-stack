//! The hoglin, the piglin and the piglin brute, each through server ticks
//! or the packet's own handler: their summons against BDS's, the hoglin's
//! blow, both mobs' fears, breeding, zombification, the piglin's trades,
//! grudges, crossbow and hunts, and the brute's targets and home.
//!
//! Outside the nether these mobs turn undead 15 seconds after they spawn.
//! Tests that take longer remove the sensor that starts it.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use serde_json::json;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::facets::{Arena, SURFACE, arena_of, block, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::raiders;
use crate::ecs::TickCounter;
use crate::ecs::events::ServerEvent;
use crate::entity::components::{
    ArmourInventory, BlockScreen, ContainerWindows, GameMode, Health, MainInventory, OffhandSlot,
    Position, ScreenKind, Tags, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::admire::Admiring;
use crate::entity::mob::ai::barter::roll;
use crate::entity::mob::combat::HurtTimer;
use crate::entity::mob::combat::melee::melee_attack;
use crate::entity::mob::components::prioritized;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{
    AttackCooldown, EnvironmentSensorConfig, FindMountGoal, GoHomeGoal, Home, KnockbackPower,
    OnTargetAcquired, RandomLookAroundGoal, RandomStrollGoal,
};
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{GearSlot, MobEquipment, PendingEquip};
use crate::entity::mob::life::celebrate::Celebrating;
use crate::entity::mob::state::{AttackTarget, Dead, InLove, LastHurt, LastPlayerHit, Persistent};
use crate::entity::mob::*;
use crate::entity::riding::{Boarding, Refusal, can_ride, mount, mount_of};
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::server::game::item_use::ranged::charged;
use crate::server::game::{commit_block_event, world_stack};
use crate::world::ChunkManager;
use crate::world::rules::Difficulty;

const HOGLIN: &str = "minecraft:hoglin";
const PIGLIN: &str = "minecraft:piglin";
const BRUTE: &str = "minecraft:piglin_brute";
const GOLD: &str = "minecraft:gold_ingot";

fn at(x: f64) -> DVec3 {
    DVec3::new(x, SURFACE, 0.5)
}

/// In a creative player's reach of the mobs a test feeds.
const NEAR: DVec3 = DVec3::new(2.5, SURFACE, 4.5);
/// Too far for a piglin to see a player without gold.
const FAR: DVec3 = DVec3::new(28.5, SURFACE, 0.5);

/// The player uses what it holds on `mob` from two blocks away, and is out of
/// its sight again before anything ticks.
fn offer(a: &mut Arena, mob: Entity) {
    let feet = a.feet(mob);
    a.move_player(feet + DVec3::X * 2.0);
    a.interact(mob);
    a.move_player(FAR);
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    a.world()
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(index).unwrap())
}

fn target(a: &mut Arena, mob: Entity) -> Option<Entity> {
    a.world().get::<AttackTarget>(mob).map(|target| target.0)
}

/// An adult that neither wanders nor turns undead.
pub(super) fn settled(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    settle(a, mob);
    mob
}

fn settle(a: &mut Arena, mob: Entity) {
    a.world().entity_mut(mob).remove::<(
        RandomStrollGoal,
        RandomLookAroundGoal,
        EnvironmentSensorConfig,
    )>();
}

/// A settled piglin with a crossbow (`VARIANT` 0) or a melee weapon (1), in
/// the attack cooldown every adult spawns with.
fn piglin(a: &mut Arena, variant: i32, feet: DVec3) -> Entity {
    loop {
        let mob = settled(a, PIGLIN, feet);
        let world = a.world();
        if appearance_id(world.get::<EntityMetadata>(mob).unwrap(), ids::VARIANT) == Some(variant) {
            assert!(world.get::<AttackCooldown>(mob).is_some());
            return mob;
        }
        world.despawn(mob);
    }
}

fn end_rest(a: &mut Arena, mob: Entity) {
    if let Some(mut rest) = a.world().get_mut::<AttackCooldown>(mob) {
        rest.until_tick = 0;
    }
    a.ticks(2);
    assert!(a.world().get::<AttackCooldown>(mob).is_none());
}

/// Tick until `done`, at most `ticks` times.
fn until(a: &mut Arena, ticks: u64, mut done: impl FnMut(&mut Arena) -> bool) -> bool {
    for _ in 0..ticks {
        if done(a) {
            return true;
        }
        a.ticks(1);
    }
    done(a)
}

fn mobs_of(a: &mut Arena, identifier: &str) -> Vec<Entity> {
    let world = a.world();
    world
        .query_filtered::<(Entity, &MobKind), Without<Dead>>()
        .iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == identifier)
        .map(|(mob, _)| mob)
        .collect()
}

fn sounds(packets: &[McpePacketData], name: &str) -> usize {
    packets
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if &*sound.sound_event == name)
        })
        .count()
}

fn held(a: &mut Arena, slot: usize) -> ItemStack {
    let player = a.player;
    a.world()
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .item(slot)
        .unwrap()
        .clone()
}

/// Each mob's `AddActor` equals its BDS 1.26.51 summon's: the captured
/// hoglin is a baby, the piglin carries a crossbow (`VARIANT` 0) and an
/// inventory of eight slots, and both piglins are door openers.
#[test]
fn summons_match_the_native_ones() {
    let captures: [(&str, bool, i32, &[u8]); 3] = [
        (
            HOGLIN,
            true,
            0,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/hoglin.bin"
            ),
        ),
        (
            PIGLIN,
            false,
            0,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/piglin.bin"
            ),
        ),
        (
            BRUTE,
            false,
            1,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/piglin_brute.bin"
            ),
        ),
    ];
    let mut a = floor(201, Difficulty::Easy, GameMode::Creative);
    for (identifier, baby, variant, bytes) in captures {
        let native = native(bytes);
        let feet = DVec3::new(
            f64::from(native.position.x),
            f64::from(native.position.y),
            f64::from(native.position.z),
        );
        let mob = loop {
            let mob = a.spawn(identifier, feet, baby);
            let world = a.world();
            let shown = appearance_id(world.get::<EntityMetadata>(mob).unwrap(), ids::VARIANT);
            if shown == Some(variant) {
                break mob;
            }
            world.despawn(mob);
        };
        assert_add_actor_matches(a.world(), identifier, mob, &native);
    }
}

/// A hoglin's hit has plain knockback, 0.4 up and 0.4 away: 42 of hoglins and
/// 318 of zoglins on BDS 1.26.51 lifted a villager like 316 of husks
/// (`measured/mobs/clutches.json`).
#[test]
fn a_hoglins_blow_throws_like_any_other() {
    for baby in [false, true] {
        let mut a = floor(202, Difficulty::Normal, GameMode::Survival);
        let hoglin = a.spawn(HOGLIN, at(0.5), baby);
        let cow = a.adult("minecraft:cow", at(2.0));
        for _ in 0..10 {
            let world = a.world();
            world.get_mut::<Health>(cow).unwrap().current = 10.0;
            world.entity_mut(cow).remove::<HurtTimer>();
            world.get_mut::<Velocity>(cow).unwrap().0 = DVec3::ZERO;
            melee_attack(world, hoglin, cow);
            let thrown = world.get::<Velocity>(cow).unwrap().0;
            assert!((thrown.x - 0.4).abs() < 1e-6 && (thrown.y - 0.4).abs() < 1e-6);
        }
    }
}

/// `behavior.avoid_block`: each mob leaves a block it fears, heard
/// retreating; the hoglin then rests from attacking until its cooldown runs
/// out.
#[test]
fn hoglins_flee_warped_fungus_and_piglins_soul_lanterns() {
    for (identifier, feared) in [
        (HOGLIN, "minecraft:warped_fungus"),
        (PIGLIN, "minecraft:soul_lantern"),
    ] {
        let mut a = floor(203, Difficulty::Normal, GameMode::Creative);
        let mob = settled(&mut a, identifier, at(0.5));
        a.world().entity_mut(mob).remove::<AttackCooldown>();
        a.ticks(20);
        assert!((a.feet(mob) - at(0.5)).length() < 0.5, "{identifier} left");
        a.packets();
        a.set_block(IVec3::new(2, 64, 0), feared);
        let fled = until(&mut a, 400, |a| {
            a.feet(mob).distance(DVec3::new(2.5, 64.5, 0.5)) >= 8.0
        });
        assert!(fled, "{identifier} at {}", a.feet(mob));
        assert!(sounds(&a.packets(), "retreat") > 0, "{identifier}");
        if identifier == HOGLIN {
            let rests = until(&mut a, 200, |a| {
                a.world().get::<AttackCooldown>(mob).is_some()
            });
            assert!(rests, "the hoglin does not rest after its flight");
            end_rest(&mut a, mob);
        }
    }
}

/// `group_size` and `check_if_outnumbered`: a hoglin flees piglins that are
/// after it when they are more than the hoglins, not when they are as many.
#[test]
fn an_outnumbered_hoglin_flees_hunting_piglins() {
    for piglins in [1, 3] {
        let mut a = floor(204, Difficulty::Normal, GameMode::Creative);
        let hoglin = settled(&mut a, HOGLIN, at(0.5));
        for index in 0..piglins {
            let feet = at(4.5) + DVec3::Z * f64::from(index);
            let piglin = settled(&mut a, PIGLIN, feet);
            a.world().entity_mut(piglin).insert(AttackTarget(hoglin));
        }
        let fled = until(&mut a, 200, |a| a.feet(hoglin).distance(at(4.5)) >= 9.0);
        assert_eq!(fled, piglins > 1, "{piglins} piglins: {}", a.feet(hoglin));
    }
}

/// `breedable` with `love_filters`, `behavior.breed`: two hoglins fed crimson
/// fungus have a baby; one that rests from attacking cannot be fed.
#[test]
fn hoglins_breed_on_crimson_fungus_unless_they_rest() {
    let mut a = floor(205, Difficulty::Normal, GameMode::Creative);
    a.move_player(NEAR);
    let parents = [at(0.5), at(3.5)].map(|feet| settled(&mut a, HOGLIN, feet));
    a.hold("minecraft:crimson_fungus", 8);
    let escaped = |a: &mut Arena, mob: Entity| {
        let event = a
            .world()
            .get::<MobKind>(mob)
            .unwrap()
            .0
            .events
            .event("escaped_event");
        events::fire_event(a.world(), mob, &event.unwrap(), None).unwrap();
        a.ticks(1);
    };
    escaped(&mut a, parents[0]);
    a.interact(parents[0]);
    assert!(a.world().get::<InLove>(parents[0]).is_none(), "resting");
    end_rest(&mut a, parents[0]);
    for parent in parents {
        a.interact(parent);
        assert!(a.world().get::<InLove>(parent).is_some());
    }
    let born = until(&mut a, 500, |a| mobs_of(a, HOGLIN).len() == 3);
    assert!(born, "no baby hoglin");
    let baby = mobs_of(&mut a, HOGLIN)
        .into_iter()
        .find(|mob| !parents.contains(mob))
        .unwrap();
    assert!(flag(&mut a, baby, actor_flags::BABY));
}

/// `environment_sensor`, `is_shaking`, `timer`, `transformation`: outside the
/// nether each mob shakes and 15 seconds later is its undead kind, as old as
/// it was, with the weapon it held; what a piglin carried falls.
#[test]
fn they_turn_undead_outside_the_nether() {
    for (identifier, baby, into) in [
        (HOGLIN, false, "minecraft:zoglin"),
        (HOGLIN, true, "minecraft:zoglin"),
        (PIGLIN, false, "minecraft:zombie_pigman"),
        (BRUTE, false, "minecraft:zombie_pigman"),
    ] {
        let mut a = floor(206, Difficulty::Normal, GameMode::Creative);
        let mob = a.spawn(identifier, at(0.5), baby);
        let nuggets = world_stack(a.world(), "minecraft:gold_nugget", 7).unwrap();
        if let Some(mut inventory) = a.world().get_mut::<MobInventory>(mob) {
            inventory.add(nuggets);
        }
        let weapon = |a: &mut Arena, mob: Entity| {
            a.world()
                .get::<MobEquipment>(mob)
                .map(|gear| gear.get(GearSlot::Mainhand).item_id().to_owned())
        };
        let held = weapon(&mut a, mob);
        a.ticks(20);
        assert!(flag(&mut a, mob, actor_flags::SHAKING), "{identifier}");
        a.ticks(270);
        assert!(mobs_of(&mut a, into).is_empty(), "{identifier}: too early");
        let turned = until(&mut a, 20, |a| !mobs_of(a, into).is_empty());
        assert!(turned, "{identifier} stayed alive");
        let undead = mobs_of(&mut a, into)[0];
        assert!(a.world().get_entity(mob).is_err(), "{identifier}");
        assert_eq!(
            flag(&mut a, undead, actor_flags::BABY),
            baby,
            "{identifier}"
        );
        if identifier != HOGLIN {
            assert_eq!(weapon(&mut a, undead), held, "{identifier}");
        }
        let fallen = a.take_drops();
        let carried = [("minecraft:gold_nugget".to_owned(), 7)];
        let expected: &[(String, u32)] = if identifier == PIGLIN { &carried } else { &[] };
        assert_eq!(fallen, expected, "{identifier}");
    }
}

/// In a world that is the nether (`dimension = 1`) none of them turns.
#[test]
fn they_stay_alive_in_the_nether() {
    let mut a = floor(221, Difficulty::Normal, GameMode::Creative);
    a.world().resource_mut::<ChunkManager>().set_dimension(1);
    let mobs = [(HOGLIN, 0.5), (PIGLIN, 4.5), (BRUTE, 8.5)]
        .map(|(identifier, x)| (identifier, a.adult(identifier, at(x))));
    for (_, mob) in mobs {
        a.world().entity_mut(mob).remove::<RandomStrollGoal>();
    }
    a.ticks(330);
    for (identifier, mob) in mobs {
        assert!(a.world().get_entity(mob).is_ok(), "{identifier}");
        assert!(!flag(&mut a, mob, actor_flags::SHAKING), "{identifier}");
    }
}

/// A piglin that never despawns, as one that took a player's armour does not,
/// is a zombified piglin that never despawns either, with the armour. Its tags
/// are gone, as on BDS.
#[test]
fn a_converted_piglin_keeps_what_it_took_and_stays() {
    let mut a = floor(222, Difficulty::Normal, GameMode::Creative);
    let piglin = a.adult(PIGLIN, at(0.5));
    let helmet = world_stack(a.world(), "minecraft:diamond_helmet", 1).unwrap();
    let mut mob = a.world().entity_mut(piglin);
    mob.insert((Persistent, Tags(vec!["mine".into()])));
    mob.get_mut::<MobEquipment>()
        .unwrap()
        .set(GearSlot::Head, helmet, true);
    let into = "minecraft:zombie_pigman";
    assert!(until(&mut a, 320, |a| !mobs_of(a, into).is_empty()));
    let undead = mobs_of(&mut a, into)[0];
    let world = a.world();
    assert!(world.get::<Persistent>(undead).is_some());
    assert_eq!(world.get::<Tags>(undead), None);
    let gear = world.get::<MobEquipment>(undead).unwrap();
    assert_eq!(
        gear.get(GearSlot::Head).item_id(),
        "minecraft:diamond_helmet"
    );
}

/// `interact` with `admire` and `barter`, `behavior.admire_item`,
/// `behavior.barter`: an adult piglin takes one ingot into its off hand, looks
/// at it for eight seconds, then throws one roll of the barter table.
#[test]
fn a_piglin_trades_for_a_gold_ingot_after_eight_seconds() {
    let mut a = floor(207, Difficulty::Normal, GameMode::Survival);
    a.move_player(FAR);
    let piglin = settled(&mut a, PIGLIN, at(0.5));
    a.hold(GOLD, 3);
    a.packets();
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 2, "one ingot is used");
    assert!(flag(&mut a, piglin, actor_flags::ADMIRING));
    let hand = |a: &mut Arena| {
        let gear = a.world().get::<MobEquipment>(piglin).unwrap();
        gear.get(GearSlot::Offhand).item_id().to_owned()
    };
    assert_eq!(hand(&mut a), GOLD);
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 2, "it is busy");
    a.ticks(158);
    assert!(a.take_drops().is_empty(), "too early");
    assert!(sounds(&a.packets(), "admire") > 0);
    a.ticks(6);
    assert!(!a.take_drops().is_empty(), "nothing traded");
    assert!(!flag(&mut a, piglin, actor_flags::ADMIRING));
    assert_ne!(hand(&mut a), GOLD);
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 1, "it trades again");
}

/// The client of the player it throws to is told of the trade as BDS tells it; one that
/// only watches or is out of its reach is not.
#[test]
fn a_piglins_customer_is_told_of_the_trade() {
    let trade = |mode: GameMode, away: f64| {
        let mut a = floor(213, Difficulty::Normal, GameMode::Survival);
        a.move_player(FAR);
        let piglin = settled(&mut a, PIGLIN, at(0.5));
        a.hold(GOLD, 1);
        offer(&mut a, piglin);
        a.ticks(157);
        let player = a.player;
        a.world().entity_mut(player).insert(mode);
        let feet = a.feet(piglin);
        a.move_player(feet + DVec3::X * away);
        a.packets();
        a.ticks(7);
        assert!(!a.take_drops().is_empty(), "nothing traded");
        crate::server::game::telemetry::tests::told_as_bds(&a.packets())
    };
    assert_eq!(trade(GameMode::Creative, 6.0), ["Piglinbarter"]);
    assert!(trade(GameMode::Spectator, 6.0).is_empty());
    assert!(trade(GameMode::Creative, 17.0).is_empty());
}

/// What a piglin refuses: a baby and a brute any ingot, a piglin hurt in the
/// last 20 seconds, and a player that holds something else in the hand it
/// pays from, gold or not, whatever its off hand shows. A piglin hurt while it
/// admires trades nothing.
#[test]
fn piglins_refuse_trades_they_should_not_make() {
    let mut a = floor(208, Difficulty::Normal, GameMode::Survival);
    a.move_player(FAR);
    a.hold(GOLD, 3);
    let baby = a.spawn(PIGLIN, at(-6.5), true);
    let brute = settled(&mut a, BRUTE, at(-3.5));
    let piglin = settled(&mut a, PIGLIN, at(0.5));
    for mob in [baby, brute] {
        offer(&mut a, mob);
        assert_eq!(held(&mut a, 0).count, 3);
    }
    let player = a.player;
    let hurt = |a: &mut Arena, mob: Entity| {
        let tick = a.world().resource::<TickCounter>().current;
        a.world().entity_mut(mob).insert(LastHurt {
            tick,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(player),
            by_player: true,
        });
    };
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 2);
    a.ticks(5);
    hurt(&mut a, piglin);
    a.ticks(170);
    assert!(a.world().get::<Admiring>(piglin).is_none());
    assert!(a.take_drops().is_empty(), "a hurt piglin traded");
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 2, "hurt 170 ticks ago");
    // A sword's Fire Aspect: its last hurt is the fire, which no one deals.
    let tick = a.world().resource::<TickCounter>().current;
    a.world().entity_mut(piglin).insert((
        LastHurt {
            tick,
            cause: ActorDamageCause::FireTick,
            attacker: None,
            by_player: false,
        },
        LastPlayerHit { tick },
    ));
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 2, "it burns from the player's hit");
    a.world()
        .entity_mut(piglin)
        .remove::<(LastHurt, LastPlayerHit)>();
    let ingot = world_stack(a.world(), GOLD, 1).unwrap();
    a.world().entity_mut(player).insert(OffhandSlot(ingot));
    a.hold("minecraft:dirt", 5);
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 5, "dirt bought something");
    a.hold("minecraft:golden_sword", 1);
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 1, "it took the sword for nothing");
    assert!(a.world().get::<Admiring>(piglin).is_none());
}

/// A piglin that lost its admiring state, as one saved and loaded with an
/// ingot in its off hand has, trades for the ingot and takes the next one.
#[test]
fn a_reloaded_piglin_finishes_its_trade() {
    let mut a = floor(220, Difficulty::Normal, GameMode::Survival);
    a.move_player(FAR);
    let piglin = settled(&mut a, PIGLIN, at(0.5));
    a.hold(GOLD, 2);
    offer(&mut a, piglin);
    a.ticks(5);
    a.world().entity_mut(piglin).remove::<Admiring>();
    a.ticks(5);
    assert!(!a.take_drops().is_empty(), "nothing traded");
    offer(&mut a, piglin);
    assert_eq!(held(&mut a, 0).count, 0, "it takes the next ingot");
}

/// A piglin that dies in the tick between admiring a helmet and wearing it
/// drops the helmet with what it carries, but for an item with Curse of
/// Vanishing.
#[test]
fn a_dying_piglin_drops_the_helmet_it_was_about_to_wear() {
    let mut a = floor(224, Difficulty::Normal, GameMode::Creative);
    let piglin = settled(&mut a, PIGLIN, at(0.5));
    let world = a.world();
    let [helmet, nuggets, sword] = [
        ("minecraft:diamond_helmet", 1),
        ("minecraft:gold_nugget", 7),
        ("minecraft:diamond_sword", 1),
    ]
    .map(|(item, count)| world_stack(world, item, count).unwrap());
    let cursed = with_enchantments(&sword, [(Enchantment::Vanishing, 1)]);
    let mut inventory = world.get_mut::<MobInventory>(piglin).unwrap();
    assert!(inventory.set(0, nuggets) && inventory.set(1, cursed));
    world.entity_mut(piglin).insert(PendingEquip(helmet));
    combat::hurt_mob(
        world,
        piglin,
        raiders::hit(100.0, ActorDamageCause::EntityAttack, None),
    );
    let mut fallen = a.take_drops();
    fallen.sort();
    let expected = [
        ("minecraft:diamond_helmet", 1),
        ("minecraft:gold_nugget", 7),
    ]
    .map(|(item, count)| (item.to_owned(), count));
    assert_eq!(fallen, expected);
}

/// Every entry of the vanilla barter table comes out as an item: the book
/// enchanted, the potions with their type, legacy names resolved.
#[test]
fn every_barter_entry_can_be_thrown() {
    let mut a = floor(209, Difficulty::Normal, GameMode::Creative);
    let entries = unastar_data::loot::get("entities/piglin_barter")
        .unwrap()
        .pools[0]
        .entries
        .len();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..4000 {
        let stacks = roll(a.world(), "entities/piglin_barter");
        assert!(!stacks.is_empty());
        seen.extend(
            stacks
                .iter()
                .map(|stack| (stack.item_id().to_owned(), stack.damage)),
        );
    }
    assert_eq!(seen.len(), entries, "{seen:?}");
    for (item, data) in [
        ("minecraft:enchanted_book", 0),
        ("minecraft:fire_charge", 0),
        ("minecraft:potion", 0),
        ("minecraft:potion", 12),
        ("minecraft:splash_potion", 12),
    ] {
        assert!(seen.contains(&(item.to_owned(), data)), "{item}:{data}");
    }
}

/// `shareables` with `admire`, `stored_in_inventory` and `pickup_limit`: a
/// piglin takes one gold block of two from the ground and carries it after
/// admiring it, a stack of nuggets at once and whole, and leaves dirt.
#[test]
fn piglins_collect_gold() {
    for (item, count, taken, admired) in [
        ("minecraft:gold_block", 2, 1, true),
        ("minecraft:gold_nugget", 20, 20, false),
        ("minecraft:dirt", 4, 0, false),
    ] {
        let mut a = floor(210, Difficulty::Normal, GameMode::Creative);
        let piglin = settled(&mut a, PIGLIN, at(0.5));
        let stack = world_stack(a.world(), item, count).unwrap();
        spawn_item_drop(a.world(), at(4.5), stack, None).unwrap();
        let admires = until(&mut a, 150, |a| a.world().get::<Admiring>(piglin).is_some());
        assert_eq!(admires, admired, "{item}");
        let carried = |a: &mut Arena| -> u8 {
            let inventory = a.world().get::<MobInventory>(piglin).unwrap();
            inventory
                .items()
                .filter(|stack| stack.item_id() == item)
                .map(|stack| stack.count)
                .sum()
        };
        if taken > 0 {
            assert!(until(&mut a, 170, |a| carried(a) == taken), "{item}");
        } else {
            assert_eq!(carried(&mut a), 0, "{item}");
        }
    }
}

/// `nearest_attackable_target`: a piglin leaves a player in one piece of gold
/// armour alone, until gold is broken near it (`block_sensor`) or the player
/// opens a chest near it (`has_container_open`).
#[test]
fn gold_armour_calms_piglins_until_their_gold_is_touched() {
    use crate::block_entity::ContainerKind as Kind;
    // BDS: the tick of the first blow after each deed, none in some rounds.
    type Blows = std::collections::BTreeMap<String, Vec<Option<u32>>>;
    let table: std::collections::BTreeMap<String, Blows> =
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/gilded.json"
        )))
        .unwrap();
    let angers = |deed: &str| table["first_blow"][deed].iter().any(Option::is_some);
    let opened = [
        ("chest", Kind::Chest),
        ("trapped_chest", Kind::TrappedChest),
        ("ender_chest", Kind::EnderChest),
        ("copper_chest", Kind::CopperChest),
        ("barrel", Kind::Barrel),
        ("undyed_shulker_box", Kind::ShulkerBox),
        ("furnace", Kind::Furnace),
        ("hopper", Kind::Hopper),
        ("dispenser", Kind::Dispenser),
        ("brewing_stand", Kind::BrewingStand),
    ];
    let provocations = ["none", "gold ore", "stone", "blown up"]
        .into_iter()
        .chain(opened.iter().map(|(name, _)| *name));
    for provocation in provocations {
        let mut a = floor(211, Difficulty::Normal, GameMode::Survival);
        a.move_player(at(6.5));
        let player = a.player;
        let boots = world_stack(a.world(), "minecraft:golden_boots", 1).unwrap();
        let mut armour = ArmourInventory::new();
        armour.set_boots(boots).unwrap();
        a.world()
            .entity_mut(player)
            .insert((armour, ContainerWindows::default()));
        let piglin = piglin(&mut a, 1, at(0.5));
        a.ticks(25);
        assert_eq!(target(&mut a, piglin), None, "gold armour");
        let ore = IVec3::new(8, 64, 0);
        match provocation {
            "blown up" => {
                a.set_block(ore, "minecraft:gold_ore");
                let state = block("minecraft:gold_ore");
                crate::server::game::blocks::destroyed(a.world(), ore, state);
            }
            "gold ore" | "stone" => {
                let name = if provocation == "stone" {
                    "minecraft:stone"
                } else {
                    "minecraft:gold_ore"
                };
                a.set_block(ore, name);
                commit_block_event(
                    a.world(),
                    &ServerEvent::BlockBreak {
                        entity: player,
                        player_id: "steve".into(),
                        position: (ore.x, ore.y, ore.z),
                        block_id: block(name),
                    },
                );
            }
            name => {
                if let Some(&(_, kind)) = opened.iter().find(|(opened, _)| *opened == name) {
                    let mut windows = a.world().get_mut::<ContainerWindows>(player).unwrap();
                    windows.open(ScreenKind::Block(BlockScreen {
                        kind,
                        at: ore,
                        size: 27,
                    }));
                }
            }
        }
        let angry = until(&mut a, 30, |a| target(a, piglin) == Some(player));
        let deed = match provocation {
            "none" => "wears golden_boots".to_owned(),
            "gold ore" => "breaks nether_gold_ore".to_owned(),
            "stone" => "breaks stone".to_owned(),
            "blown up" => "chest, blown up by nobody".to_owned(),
            opened => format!("opens {opened}"),
        };
        assert_eq!(angry, angers(&deed), "{provocation}");
    }
}

/// `angry`, `on_target_acquired`, `behavior.charge_held_item`,
/// `behavior.ranged_attack`, `shooter`: a piglin that just spawned takes a
/// player without gold for its target once and stays angry at it, attack
/// cooldown or not; it loads its crossbow and shoots, and the crossbow is
/// empty again.
#[test]
fn a_fresh_piglin_loads_its_crossbow_and_shoots() {
    let mut a = floor(212, Difficulty::Normal, GameMode::Survival);
    a.move_player(at(6.5));
    let player = a.player;
    let piglin = piglin(&mut a, 0, at(0.5));
    raiders::plain_weapon(&mut a, piglin);
    let loaded = |a: &mut Arena| {
        let gear = a.world().get::<MobEquipment>(piglin).unwrap();
        charged(gear.get(GearSlot::Mainhand))
    };
    a.packets();
    assert!(until(&mut a, 40, |a| target(a, piglin) == Some(player)));
    for _ in 0..60 {
        a.ticks(1);
        assert_eq!(target(&mut a, piglin), Some(player), "it let go");
        if loaded(&mut a) {
            break;
        }
        assert!(mobs_of(&mut a, "minecraft:arrow").is_empty(), "shot empty");
    }
    assert!(loaded(&mut a), "never loaded");
    assert!(flag(&mut a, piglin, actor_flags::ANGRY));
    assert!(a.world().get::<AttackCooldown>(piglin).is_some());
    let shot = until(&mut a, 60, |a| !mobs_of(a, "minecraft:arrow").is_empty());
    assert!(shot, "never shot");
    assert!(!loaded(&mut a), "the bolt is gone");
    a.ticks(1);
    let packets = a.packets();
    for sound in ["crossbow.loading.end", "crossbow.shoot"] {
        assert!(sounds(&packets, sound) > 0, "{sound}");
    }
    assert_eq!(
        sounds(&packets, "mob.warning"),
        1,
        "one target, one warning"
    );
}

/// `attack_cooldown`, `celebrate_hunt`: a melee piglin leaves an adult hoglin
/// alone until its cooldown is over, then hunts it down; it and the piglins
/// around it celebrate, and stop when the time is up.
#[test]
fn piglins_celebrate_a_hunted_hoglin() {
    let mut a = floor(213, Difficulty::Normal, GameMode::Creative);
    let hunter = piglin(&mut a, 1, at(0.5));
    let friend = settled(&mut a, PIGLIN, at(-6.5));
    // The hoglin would run from two piglins; it stands still instead.
    let hoglin = settled(&mut a, HOGLIN, at(4.5));
    a.world().entity_mut(hoglin).remove::<ai::MobBrain>();
    a.world().get_mut::<Health>(hoglin).unwrap().current = 1.0;
    a.ticks(30);
    assert_eq!(target(&mut a, hunter), None, "it hunts while it rests");
    end_rest(&mut a, hunter);
    let killed = until(&mut a, 250, |a| a.world().get::<Dead>(hoglin).is_some());
    assert!(killed, "the hunt failed");
    a.packets();
    a.ticks(3);
    assert!(sounds(&a.packets(), "celebrate") > 0);
    for piglin in [hunter, friend] {
        let claps = flag(&mut a, piglin, actor_flags::CELEBRATING);
        let dances = flag(&mut a, piglin, actor_flags::CELEBRATING_SPECIAL);
        assert!(claps != dances, "{claps} {dances}");
        a.world().get_mut::<Celebrating>(piglin).unwrap().until_tick = 0;
    }
    a.ticks(1);
    for piglin in [hunter, friend] {
        assert!(!flag(&mut a, piglin, actor_flags::CELEBRATING));
        assert!(!flag(&mut a, piglin, actor_flags::CELEBRATING_SPECIAL));
    }
}

/// `behavior.avoid_mob_type`: a piglin runs from a zombified piglin.
#[test]
fn a_piglin_flees_a_zombified_piglin() {
    let mut a = floor(214, Difficulty::Normal, GameMode::Creative);
    let piglin = settled(&mut a, PIGLIN, at(0.5));
    let undead = settled(&mut a, "minecraft:zombie_pigman", at(3.5));
    let fled = until(&mut a, 300, |a| {
        let gap = a.feet(piglin).distance(a.feet(undead));
        gap >= 9.0
    });
    assert!(fled, "still at {}", a.feet(piglin));
}

/// `behavior.nearest_prioritized_attackable_target`: a brute goes for the
/// player, gold armour or not, before a nearer wither skeleton (`wither`
/// family, a later priority), and for the skeleton when the player cannot
/// be attacked.
#[test]
fn a_brute_attacks_players_before_nearer_withers() {
    for mode in [GameMode::Survival, GameMode::Creative] {
        let mut a = floor(215, Difficulty::Normal, mode);
        a.move_player(at(8.5));
        let player = a.player;
        let helmet = world_stack(a.world(), "minecraft:golden_helmet", 1).unwrap();
        let mut armour = ArmourInventory::new();
        armour.set_helmet(helmet).unwrap();
        a.world().entity_mut(player).insert(armour);
        let brute = settled(&mut a, BRUTE, at(0.5));
        let wither = a.adult("minecraft:wither_skeleton", at(-3.5));
        a.world().entity_mut(wither).remove::<ai::MobBrain>();
        assert!(until(&mut a, 30, |a| target(a, brute).is_some()));
        let expected = if mode == GameMode::Survival {
            player
        } else {
            wither
        };
        assert_eq!(target(&mut a, brute), Some(expected), "{mode:?}");
    }
}

/// `home`, `behavior.go_home`: a brute walks back to where it spawned over
/// more than one path; one that is walled in gives up for good.
#[test]
fn a_brute_goes_home_or_gives_up() {
    for walled in [false, true] {
        let mut a = floor(216, Difficulty::Normal, GameMode::Creative);
        let brute = settled(&mut a, BRUTE, at(-9.5));
        assert_eq!(a.world().get::<Home>(brute), Some(&Home(at(-9.5))));
        a.world().get_mut::<Position>(brute).unwrap().0 = at(18.5);
        a.world().get_mut::<GoHomeGoal>(brute).unwrap().interval = 1;
        if walled {
            for x in 17..=19 {
                for z in -1..=1 {
                    for y in 64..=66 {
                        if (x, z) != (18, 0) {
                            a.set_block(IVec3::new(x, y, z), "minecraft:stone");
                        }
                    }
                }
            }
        }
        let ticks = if walled { 60 } else { 900 };
        let home = until(&mut a, ticks, |a| a.feet(brute).distance(at(-9.5)) <= 4.0);
        assert_eq!(home, !walled, "walled {walled}: {}", a.feet(brute));
        assert_eq!(a.world().get::<GoHomeGoal>(brute).is_none(), walled);
    }
}

/// `mob` takes one damage from `attacker`, without knockback.
fn hurt_by(a: &mut Arena, mob: Entity, attacker: Entity) {
    combat::hurt_mob(
        a.world(),
        mob,
        combat::Hit {
            damage: 1.0,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(attacker),
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
}

fn cow(a: &mut Arena, feet: DVec3) -> Entity {
    let cow = a.adult("minecraft:cow", feet);
    a.world().entity_mut(cow).remove::<ai::MobBrain>();
    cow
}

/// `behavior.hurt_by_target`: each adult turns on the cow that hurt it and
/// stays on it, the piglin during its attack cooldown too.
#[test]
fn hurt_adults_turn_on_their_attacker() {
    for identifier in [HOGLIN, PIGLIN, BRUTE] {
        let mut a = floor(217, Difficulty::Normal, GameMode::Creative);
        let mob = settled(&mut a, identifier, at(0.5));
        let cow = cow(&mut a, at(4.5));
        a.ticks(5);
        assert_eq!(target(&mut a, mob), None, "{identifier} unprovoked");
        hurt_by(&mut a, mob, cow);
        a.ticks(2);
        for _ in 0..15 {
            assert_eq!(target(&mut a, mob), Some(cow), "{identifier}");
            a.ticks(1);
        }
    }
}

/// `on_target_acquired`, `angry`: a hurt adult is angry while it has its
/// attacker, sounds so, and passes the anger on: a hoglin when it turns angry
/// (`broadcast_anger`), a brute when it is hit
/// (`broadcast_anger_on_being_attacked`). Without a target a brute, whose anger
/// has `filters`, calms at once, and a hoglin when its 10 seconds are over.
#[test]
fn hurt_hoglins_and_brutes_are_angry_and_pass_it_on() {
    for (identifier, lasts) in [(HOGLIN, 200), (BRUTE, 5)] {
        let mut a = floor(230, Difficulty::Normal, GameMode::Creative);
        let mob = settled(&mut a, identifier, at(0.5));
        let kin = settled(&mut a, identifier, at(8.5));
        let cow = cow(&mut a, at(4.5));
        a.world().entity_mut(cow).insert(Health::new(10_000.0));
        a.ticks(5);
        let angry = |a: &mut Arena| [mob, kin].map(|mob| flag(a, mob, actor_flags::ANGRY));
        assert_eq!(angry(&mut a), [false, false], "{identifier} unprovoked");
        a.packets();
        hurt_by(&mut a, mob, cow);
        // Past the hurt timer, so that the brute is hit while it is angry.
        let mut sounded = 0;
        for tick in 0..30 {
            if tick == 15 {
                hurt_by(&mut a, mob, cow);
            }
            a.ticks(1);
            sounded += sounds(&a.packets(), "angry");
        }
        assert_eq!(angry(&mut a), [true, true], "{identifier}");
        assert_eq!(target(&mut a, kin), Some(cow), "{identifier}");
        assert!(sounded > 0, "{identifier} is silent");
        a.world().despawn(cow);
        let calm = until(&mut a, lasts, |a| angry(a) == [false, false]);
        assert!(calm, "{identifier} stays angry");
    }
}

/// `behavior.equip_item`, `equip_item`: a piglin wears the iron helmet it
/// picks up.
#[test]
fn a_piglin_wears_the_helmet_it_finds() {
    let mut a = floor(231, Difficulty::Normal, GameMode::Creative);
    let piglin = settled(&mut a, PIGLIN, at(0.5));
    a.world().entity_mut(piglin).insert(MobEquipment::default());
    let helmet = world_stack(a.world(), "minecraft:iron_helmet", 1).unwrap();
    spawn_item_drop(a.world(), at(3.5), helmet, None).unwrap();
    let worn = |a: &mut Arena| {
        let gear = a.world().get::<MobEquipment>(piglin).unwrap();
        gear.get(GearSlot::Head).item_id() == "minecraft:iron_helmet"
    };
    assert!(until(&mut a, 400, worn), "it goes bareheaded");
    assert!(a.take_drops().is_empty(), "the helmet is there twice");
}

/// `behavior.find_mount` of the one baby piglin in ten that looks for a mount:
/// it walks to a baby hoglin and sits on it.
#[test]
fn a_baby_piglin_jockey_mounts_a_baby_hoglin() {
    let mut a = floor(232, Difficulty::Normal, GameMode::Creative);
    let piglin = (0..500)
        .find_map(|_| {
            let piglin = a.spawn(PIGLIN, at(0.5), true);
            let jockey = a.world().get::<FindMountGoal>(piglin).is_some();
            if !jockey {
                a.world().despawn(piglin);
            }
            jockey.then_some(piglin)
        })
        .expect("a jockey among 500 baby piglins");
    settle(&mut a, piglin);
    let hoglin = a.spawn(HOGLIN, at(5.5), true);
    settle(&mut a, hoglin);
    a.world().entity_mut(hoglin).remove::<ai::MobBrain>();
    let on = |a: &mut Arena| mount_of(a.world(), piglin) == Some(hoglin);
    assert!(until(&mut a, 1200, on), "it is at {}", a.feet(piglin));
}

/// `behavior.panic`: a hurt baby of each kind runs.
#[test]
fn hurt_babies_panic() {
    for identifier in [HOGLIN, PIGLIN] {
        let mut a = floor(218, Difficulty::Normal, GameMode::Creative);
        let baby = a.spawn(identifier, at(0.5), true);
        settle(&mut a, baby);
        let cow = cow(&mut a, at(3.5));
        a.ticks(20);
        assert!(a.feet(baby).distance(at(0.5)) < 0.5, "{identifier} left");
        hurt_by(&mut a, baby, cow);
        let ran = until(&mut a, 60, |a| a.feet(baby).distance(at(0.5)) > 1.5);
        assert!(ran, "{identifier} at {}", a.feet(baby));
    }
}

/// `behavior.follow_parent` and `ageable`: a baby hoglin walks to the adult
/// near it, and ten crimson fungi make it an adult piglins hunt.
#[test]
fn a_baby_hoglin_follows_an_adult_and_grows_up_on_fungus() {
    let mut a = floor(219, Difficulty::Normal, GameMode::Creative);
    a.move_player(NEAR);
    let adult = settled(&mut a, HOGLIN, at(0.5));
    let baby = a.spawn(HOGLIN, at(7.5), true);
    settle(&mut a, baby);
    let follows = until(&mut a, 200, |a| a.feet(baby).distance(at(0.5)) < 4.0);
    assert!(follows, "still at {}", a.feet(baby));
    assert!(a.feet(adult).distance(at(0.5)) < 1.0);
    a.hold("minecraft:crimson_fungus", 1);
    for _ in 0..10 {
        assert!(flag(&mut a, baby, actor_flags::BABY));
        a.interact(baby);
    }
    a.ticks(3);
    assert!(!flag(&mut a, baby, actor_flags::BABY));
    assert!(events::is_family(a.world(), baby, "hoglin_huntable"));
}

/// `rideable`: a baby hoglin seats three baby piglins and no player; an adult
/// seats no one.
#[test]
fn a_baby_hoglin_seats_three_baby_piglins() {
    let mut a = floor(225, Difficulty::Normal, GameMode::Creative);
    let hoglin = a.spawn(HOGLIN, at(0.5), true);
    let adult = a.adult(HOGLIN, at(4.5));
    let piglins = [(); 4].map(|()| a.spawn(PIGLIN, at(0.5), true));
    let player = a.player;
    let world = a.world();
    assert_eq!(can_ride(world, player, hoglin), Err(Refusal::Family));
    assert_eq!(
        can_ride(world, piglins[0], adult),
        Err(Refusal::NotRideable)
    );
    for piglin in &piglins[..3] {
        assert_eq!(mount(world, *piglin, hoglin, Boarding::Placed), Ok(()));
    }
    assert_eq!(can_ride(world, piglins[3], hoglin), Err(Refusal::Full));
}

/// `behavior.nearest_prioritized_attackable_target` with entries like the
/// witch's: a second priority with a `cooldown`, and no `within_radius`. The
/// cooldown of the second priority does not hold back the first, and the
/// target is kept as far as the mob's own `follow_range` (64) and the entry's
/// `max_dist` allow, not the default 16.
#[test]
fn a_priority_cooldown_holds_back_its_own_entry_only() {
    let mut a = arena_of(223, Difficulty::Normal, GameMode::Creative, 2, |_| None);
    a.move_player(at(8.5));
    let player = a.player;
    let brute = settled(&mut a, BRUTE, at(0.5));
    let family = |name: &str| json!({"test": "is_family", "subject": "other", "value": name});
    let body = json!({"priority": 2, "entity_types": [
        {"filters": family("player"), "max_dist": 30, "priority": 1},
        {"filters": family("cow"), "max_dist": 30, "priority": 2, "cooldown": 10}
    ]});
    let goal = prioritized::compile(serde_json::from_value(body).unwrap()).unwrap();
    // Without its anger the brute keeps one composition: a new one would
    // rebuild the goal and forget its cooldowns.
    a.world()
        .entity_mut(brute)
        .remove::<OnTargetAcquired>()
        .insert(goal);
    let first = cow(&mut a, at(-4.5));
    assert!(until(&mut a, 15, |a| target(a, brute) == Some(first)));
    a.world().despawn(first);
    cow(&mut a, at(-4.5));
    a.ticks(30);
    assert_eq!(target(&mut a, brute), None, "within the cow's cooldown");
    a.world().entity_mut(player).insert(GameMode::Survival);
    assert!(until(&mut a, 15, |a| target(a, brute) == Some(player)));
    let feet = a.feet(brute);
    a.move_player(feet + DVec3::X * 24.0);
    for _ in 0..10 {
        a.ticks(1);
        assert_eq!(target(&mut a, brute), Some(player), "24 blocks away");
    }
}

/// `behavior.nearest_attackable_target` of the brute's
/// `important_block_destroyed_event`, which only a command gives it: it then goes
/// for a player beyond the 12 blocks it looks at by itself.
#[test]
fn a_brute_told_of_a_broken_block_hunts_farther() {
    for told in [true, false] {
        let mut a = arena_of(233, Difficulty::Normal, GameMode::Survival, 2, |_| None);
        a.move_player(at(14.5));
        let player = a.player;
        let brute = settled(&mut a, BRUTE, at(0.5));
        if told {
            super::villager::fire(&mut a, brute, "important_block_destroyed_event");
        }
        let hunts = until(&mut a, 60, |a| target(a, brute) == Some(player));
        assert_eq!(hunts, told);
    }
}
