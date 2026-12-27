//! Shared behaviour, checked on the spawnable mobs [`facets`](super::facets)
//! does not cover: the polar bear, the drowned, the skeleton family, the
//! slime and magma cube, the vex, the bat, the golems, the blaze and the
//! ghast, and the projectiles and primed TNT.
//! Each test runs one behaviour for every mob in its list, with the values of
//! that mob's vanilla definition, so a parity sub-row `<mob>/<component>`
//! names a test that exercises that mob.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, BlockPos, DataItemEntryPayload, EnumsActorEvent,
    EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::{pool, summon};
use super::facets::{Arena, SURFACE, arena, arena_of, block, floor};
use super::hostile::native;
use crate::entity::components::{
    ActiveEffect, DroppedItem, EffectType, Effects, GameMode, Health, ItemEntityStack,
    MainInventory, OnGround, PhysicsBody, Position, Rotation, RuntimeId, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::fire;
use crate::entity::mob::components::doors::BreakDoorConfig;
use crate::entity::mob::components::warden::DigGoal;
use crate::entity::mob::components::{
    AgeableConfig, AvoidMobTypeGoal, FleeSunGoal, HopMovementConfig, HurtByTargetGoal,
    KnockbackPower, MeleeAttackGoal, Pushable, RandomFlyGoal, RandomHoverGoal,
    RandomLookAroundGoal, RandomStrollGoal, RangedAttackGoal, SpawnEntityConfig, SpawnEntityTimers,
    TeleportConfig, Timer, TrailConfig,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::gear::{CanPickUpLoot, GearSlot, MobEquipment};
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt, Persistent};
use crate::entity::mob::*;
use crate::entity::projectile::Stuck;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::entity::xp_orb::XpOrb;
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::registry::collision::{Aabb, block_collision_boxes};
use crate::server::game::blocks::set_block;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

const POLAR_BEAR: &str = "minecraft:polar_bear";
const DROWNED: &str = "minecraft:drowned";
const SKELETON: &str = "minecraft:skeleton";
const STRAY: &str = "minecraft:stray";
const BOGGED: &str = "minecraft:bogged";
const PARCHED: &str = "minecraft:parched";
const SLIME: &str = "minecraft:slime";
const MAGMA_CUBE: &str = "minecraft:magma_cube";
const VEX: &str = "minecraft:vex";
const BAT: &str = "minecraft:bat";
const BEE: &str = "minecraft:bee";
const ALLAY: &str = "minecraft:allay";
const WARDEN: &str = "minecraft:warden";
const PARROT: &str = "minecraft:parrot";
const HAPPY_GHAST: &str = "minecraft:happy_ghast";
const PHANTOM: &str = "minecraft:phantom";
const SILVERFISH: &str = "minecraft:silverfish";
const COW: &str = "minecraft:cow";
const PIG: &str = "minecraft:pig";
const WOLF: &str = "minecraft:wolf";
const CAT: &str = "minecraft:cat";
const OCELOT: &str = "minecraft:ocelot";
const TNT: &str = "minecraft:tnt";
const VILLAGER: &str = "minecraft:villager_v2";
const WANDERING_TRADER: &str = "minecraft:wandering_trader";
const HORSE: &str = "minecraft:horse";
const DONKEY: &str = "minecraft:donkey";
const MULE: &str = "minecraft:mule";
const ZOMBIE_HORSE: &str = "minecraft:zombie_horse";
const SKELETON_HORSE: &str = "minecraft:skeleton_horse";
const SNOW_GOLEM: &str = "minecraft:snow_golem";
const IRON_GOLEM: &str = "minecraft:iron_golem";
const BLAZE: &str = "minecraft:blaze";
const GHAST: &str = "minecraft:ghast";
const STRIDER: &str = "minecraft:strider";
const CAMEL: &str = "minecraft:camel";
const CAMEL_HUSK: &str = "minecraft:camel_husk";
const SMALL_FIREBALL: &str = "minecraft:small_fireball";
const FIREBALL: &str = "minecraft:fireball";
const WITHER_SKULL: &str = "minecraft:wither_skull";
const WITHER_SKULL_DANGEROUS: &str = "minecraft:wither_skull_dangerous";
const DRAGON_FIREBALL: &str = "minecraft:dragon_fireball";
const SPLASH_POTION: &str = "minecraft:splash_potion";
const THROWN_TRIDENT: &str = "minecraft:thrown_trident";
const SHULKER: &str = "minecraft:shulker";
const SHULKER_BULLET: &str = "minecraft:shulker_bullet";
const ENDER_CRYSTAL: &str = "minecraft:ender_crystal";
const BREEZE: &str = "minecraft:breeze";
const BREEZE_WIND_CHARGE: &str = "minecraft:breeze_wind_charge_projectile";

/// The spawn events of the slime and magma cube sizes, with their `VARIANT`.
const SIZES: [(&str, u32); 3] = [("spawn_small", 1), ("spawn_medium", 2), ("spawn_large", 4)];

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const NOON: i64 = 6_000;

fn flag(world: &World, mob: Entity, index: u32) -> bool {
    world.get::<ActorFlags>(mob).unwrap().get(index).unwrap()
}

fn target(world: &World, mob: Entity) -> Option<Entity> {
    world.get::<AttackTarget>(mob).map(|target| target.0)
}

fn without<T: Component>(a: &mut Arena, mob: Entity) {
    a.world().entity_mut(mob).remove::<T>();
}

/// Drop the goals that move an idle mob around at random.
fn settle(a: &mut Arena, mob: Entity) {
    without::<RandomStrollGoal>(a, mob);
    without::<RandomLookAroundGoal>(a, mob);
    without::<RandomHoverGoal>(a, mob);
    without::<RandomFlyGoal>(a, mob);
}

/// An actor of `identifier` with its AI removed, which does not teleport.
fn still(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let actor = spawn_mob(world, identifier, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{identifier}: {error}"));
    world
        .entity_mut(actor)
        .remove::<(MobBrain, TeleportConfig)>();
    actor
}

/// A hit without knockback; one with an attacker can be retaliated for.
fn hit(damage: f32, cause: ActorDamageCause, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

/// Tick up to `ticks` times with `mob` put back at rest at `feet` before
/// every tick, until it is dead.
fn hold(a: &mut Arena, mob: Entity, feet: DVec3, ticks: u64) {
    for _ in 0..ticks {
        let world = a.world();
        if world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some() {
            return;
        }
        world.get_mut::<Position>(mob).unwrap().0 = feet;
        world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
        a.ticks(1);
    }
}

/// Every dropped item's name, once per item, removing them from the world.
fn take_drops(a: &mut Arena) -> Vec<String> {
    let world = a.world();
    let drops: Vec<(Entity, String, u8)> = world
        .query_filtered::<(Entity, &ItemEntityStack), With<DroppedItem>>()
        .iter(world)
        .map(|(entity, stack)| (entity, stack.0.item_id().to_owned(), stack.0.count))
        .collect();
    let mut names = Vec::new();
    for (entity, name, count) in drops {
        world.despawn(entity);
        names.extend(std::iter::repeat_n(name, usize::from(count)));
    }
    names
}

/// The experience of every orb, removing them from the world.
fn take_experience(a: &mut Arena) -> u32 {
    let world = a.world();
    let orbs: Vec<(Entity, u32)> = world
        .query::<(Entity, &XpOrb)>()
        .iter(world)
        .map(|(entity, orb)| (entity, orb.value))
        .collect();
    orbs.into_iter()
        .map(|(entity, value)| {
            world.despawn(entity);
            value
        })
        .sum()
}

fn despawn_mobs(a: &mut Arena) {
    let world = a.world();
    let mobs: Vec<Entity> = world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .collect();
    for mob in mobs {
        world.despawn(mob);
    }
}

/// The player, two blocks west of `mob`, punches it with less health left
/// than a punch deals through any armour.
fn kill_by_player(a: &mut Arena, mob: Entity) {
    let feet = a.feet(mob);
    a.move_player(feet - DVec3::X * 2.0);
    let player = a.player;
    let world = a.world();
    world.get_mut::<Health>(mob).unwrap().current = 0.1;
    combat::player_attack(world, player, mob, &Default::default());
    assert!(world.get::<Dead>(mob).is_some());
}

fn hold_item(a: &mut Arena, stack: ItemStack) {
    let player = a.player;
    a.world()
        .get_mut::<MainInventory>(player)
        .unwrap()
        .0
        .set_item(0, stack)
        .unwrap();
}

fn held_item(a: &mut Arena) -> ItemStack {
    let player = a.player;
    a.world()
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .item(0)
        .unwrap()
        .clone()
}

/// The player uses its held item on `mob`.
fn interact(a: &mut Arena, mob: Entity) {
    let player = a.player;
    let world = a.world();
    let transaction = ItemUseOnActorInventoryTransaction {
        runtime_id: ActorRuntimeId {
            actor_runtime_id: world.get::<RuntimeId>(mob).unwrap().0 as u64,
        },
        action_type: ActionType::Interact,
        slot: 0,
        ..Default::default()
    };
    interaction::interact::player_interact(world, player, mob, &transaction);
    apply_pending_definitions(world);
}

/// Keep the player alive through many hits.
fn tough_player(a: &mut Arena) {
    let player = a.player;
    *a.world().get_mut::<Health>(player).unwrap() = Health::new(10_000.0);
}

fn player_health(a: &mut Arena) -> f32 {
    let player = a.player;
    a.world().get::<Health>(player).unwrap().current
}

fn set_player_mode(a: &mut Arena, mode: GameMode) {
    let player = a.player;
    *a.world().get_mut::<GameMode>(player).unwrap() = mode;
}

fn horizontal(a: DVec3, b: DVec3) -> f64 {
    (a - b).with_y(0.0).length()
}

fn body(world: &World, mob: Entity) -> PhysicsBody {
    *world.get::<PhysicsBody>(mob).unwrap()
}

// ----- health, damage and death -----

/// `health`: each mob survives one point less than its authored health and
/// dies of the last one.
#[test]
fn mobs_die_of_exactly_their_authored_health() {
    for (identifier, health) in [
        (BOGGED, 16.0),
        (PARCHED, 16.0),
        (STRAY, 20.0),
        (VEX, 14.0),
        (SNOW_GOLEM, 4.0),
        (IRON_GOLEM, 100.0),
        (BLAZE, 20.0),
        (GHAST, 10.0),
        (BEE, 10.0),
        (ALLAY, 20.0),
        (WARDEN, 500.0),
        (PARROT, 6.0),
        (HAPPY_GHAST, 20.0),
        (PHANTOM, 20.0),
        (WOLF, 8.0),
        (CAT, 10.0),
        (OCELOT, 10.0),
        ("minecraft:enderman", 40.0),
        (VILLAGER, 20.0),
        (WANDERING_TRADER, 20.0),
        (BREEZE, 30.0),
        (STRIDER, 20.0),
        (CAMEL, 32.0),
        (CAMEL_HUSK, 32.0),
        (ZOMBIE_HORSE, 25.0),
        (SKELETON_HORSE, 15.0),
    ] {
        let mut a = floor(101, Difficulty::Easy, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        let world = a.world();
        let first = hit(health - 1.0, ActorDamageCause::EntityAttack, None);
        assert_eq!(
            combat::hurt_mob(world, mob, first),
            health - 1.0,
            "{identifier}"
        );
        assert!(world.get::<Dead>(mob).is_none(), "{identifier} died early");
        // `override` ignores the hurt timer the first hit started.
        combat::hurt_mob(world, mob, hit(1.0, ActorDamageCause::Override, None));
        assert!(world.get::<Dead>(mob).is_some(), "{identifier} survived");
    }
}

/// `hurt_on_condition` (lava, 4 per tick): a mob kept in lava is hurt by the
/// lava cause and dies of it.
#[test]
fn mobs_kept_in_lava_die_of_it() {
    for identifier in [
        DROWNED,
        SLIME,
        BAT,
        POLAR_BEAR,
        SNOW_GOLEM,
        WOLF,
        CAT,
        OCELOT,
        BEE,
        PHANTOM,
        ALLAY,
        PARROT,
        HAPPY_GHAST,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        SKELETON_HORSE,
        VILLAGER,
        WANDERING_TRADER,
    ] {
        let mut a = floor(102, Difficulty::Easy, GameMode::Creative);
        a.set_block(IVec3::new(0, 64, 0), "minecraft:lava");
        let mob = a.adult(identifier, GROUND);
        hold(&mut a, mob, GROUND, 2);
        let world = a.world();
        let health = world.get::<Health>(mob).unwrap();
        assert!(health.current < health.max, "{identifier} is unhurt");
        assert_eq!(
            world.get::<LastHurt>(mob).map(|hurt| hurt.cause),
            Some(ActorDamageCause::Lava),
            "{identifier}"
        );
        hold(&mut a, mob, GROUND, 200);
        let world = a.world();
        assert!(
            world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some(),
            "{identifier} survived the lava"
        );
    }
}

/// `fire_immune`: the vex, magma cube, blaze, ghast and strider take no damage
/// from the causes BDS's fire-immune mobs ignore, and never catch fire.
#[test]
fn fire_immune_mobs_ignore_fire_and_never_burn() {
    for identifier in [VEX, MAGMA_CUBE, BLAZE, GHAST, STRIDER, WARDEN, SHULKER] {
        let mut a = floor(103, Difficulty::Easy, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        let world = a.world();
        for &cause in constants::FIRE_IMMUNE_CAUSES {
            assert_eq!(
                combat::hurt_mob(world, mob, hit(1.0, cause, None)),
                0.0,
                "{identifier} was hurt by {cause:?}"
            );
        }
        fire::ignite(world, mob, 100);
        assert!(!fire::is_burning(world, mob), "{identifier} caught fire");
        assert!(!flag(world, mob, actor_flags::ONFIRE), "{identifier}");
        assert!(
            combat::hurt_mob(world, mob, hit(1.0, ActorDamageCause::EntityAttack, None)) > 0.0,
            "{identifier} ignores every hit"
        );
    }
}

/// `damage_sensor` (`cause: fall`, `deals_damage: no`): a fall never hurts
/// the bat, the magma cube, the golems, the blaze, the ghasts, the bee or the
/// parrot, any other hit does; the slime, without the sensor, is hurt by both.
#[test]
fn the_fall_sensor_cancels_only_falls() {
    for (identifier, by_fall) in [
        (BAT, 0.0),
        (MAGMA_CUBE, 0.0),
        (SNOW_GOLEM, 0.0),
        (IRON_GOLEM, 0.0),
        (BLAZE, 0.0),
        (GHAST, 0.0),
        (BEE, 0.0),
        (PARROT, 0.0),
        (HAPPY_GHAST, 0.0),
        (SLIME, 1.0),
    ] {
        for (cause, dealt) in [
            (ActorDamageCause::Fall, by_fall),
            (ActorDamageCause::EntityAttack, 1.0),
        ] {
            let mut a = floor(104, Difficulty::Easy, GameMode::Creative);
            let mob = a.adult(identifier, GROUND);
            assert_eq!(
                combat::hurt_mob(a.world(), mob, hit(1.0, cause, None)),
                dealt,
                "{identifier} by {cause:?}"
            );
        }
    }
}

/// `burns_in_daylight`: at noon under the open sky the skeleton, stray,
/// bogged and drowned catch fire and lose health. The parched, without the
/// component, does not burn, nor does the magma cube, which has it but is
/// fire immune.
#[test]
fn undead_with_the_component_burn_at_noon() {
    for (identifier, burns) in [
        (SKELETON, true),
        (STRAY, true),
        (BOGGED, true),
        (DROWNED, true),
        (PHANTOM, true),
        (ZOMBIE_HORSE, true),
        (SKELETON_HORSE, false),
        (PARCHED, false),
        (MAGMA_CUBE, false),
    ] {
        // On Easy no skeleton spawns with a helmet.
        let mut a = floor(105, Difficulty::Easy, GameMode::Creative);
        crate::world::clock::set_time(a.world(), NOON);
        let mob = a.adult(identifier, GROUND);
        a.ticks(6);
        let world = a.world();
        assert_eq!(fire::is_burning(world, mob), burns, "{identifier}");
        assert_eq!(flag(world, mob, actor_flags::ONFIRE), burns, "{identifier}");
        a.ticks(41);
        let health = a.world().get::<Health>(mob).unwrap();
        assert_eq!(health.current < health.max, burns, "{identifier}");
    }
}

/// `behavior.flee_sun`: a burning mob in the open walks under a leaf canopy;
/// without the goal it burns where it stands. The parched does not burn in
/// daylight, so it is set alight here.
#[test]
fn burning_mobs_flee_the_sun_under_cover() {
    let leaves = block("minecraft:oak_leaves");
    let covered = |feet: DVec3| (4.0..9.0).contains(&feet.x) && (-2.0..3.0).contains(&feet.z);
    for identifier in [SKELETON, STRAY, BOGGED, DROWNED, PARCHED] {
        for flees in [true, false] {
            let mut a = arena(106, Difficulty::Easy, GameMode::Creative, move |pos| {
                ((4..=8).contains(&pos.x) && (-2..=2).contains(&pos.z) && pos.y == 66)
                    .then_some(leaves)
            });
            crate::world::clock::set_time(a.world(), NOON);
            a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
            let mob = a.adult(identifier, GROUND);
            settle(&mut a, mob);
            if !flees {
                without::<FleeSunGoal>(&mut a, mob);
            }
            fire::ignite(a.world(), mob, 400);
            let mut reached = false;
            for _ in 0..300 {
                a.ticks(1);
                if a.world().get_entity(mob).is_err() {
                    break;
                }
                if covered(a.feet(mob)) {
                    reached = true;
                    break;
                }
            }
            assert_eq!(reached, flees, "{identifier}, flee_sun: {flees}");
        }
    }
}

/// `mob_effect_immunity`: the parched takes no weakness, the slime no oozing
/// and the silverfish no infestation, while a skeleton takes each of them.
#[test]
fn immune_mobs_never_get_their_effect() {
    for (identifier, effect) in [
        (PARCHED, "weakness"),
        (SLIME, "oozing"),
        (SILVERFISH, "infested"),
    ] {
        let effect = EffectType::from_name(effect).expect(effect);
        let mut a = floor(107, Difficulty::Easy, GameMode::Creative);
        let immune = a.adult(identifier, GROUND);
        let control = a.adult(SKELETON, GROUND + DVec3::X * 4.0);
        let world = a.world();
        for (mob, takes) in [(immune, false), (control, true)] {
            crate::entity::effects::give(world, mob, effect, ActiveEffect::new(0, 200));
            let has = world.get::<Effects>(mob).is_some_and(|e| e.has(effect));
            assert_eq!(has, takes, "{identifier}: {effect:?}");
        }
    }
}

/// `experience_reward`, `loot`: killed by the player without equipment, each
/// mob drops only items of its loot table, the common one at least once over
/// the kills, and twenty ticks later its authored experience.
#[test]
fn mobs_drop_their_loot_and_experience_when_killed_by_a_player() {
    // Identifier, spawn event, loot table, experience.
    type Case = (
        &'static str,
        Option<&'static str>,
        &'static [&'static str],
        std::ops::RangeInclusive<u32>,
    );
    let mut cases: Vec<Case> = vec![
        (
            DROWNED,
            None,
            &["minecraft:rotten_flesh", "minecraft:copper_ingot"],
            5..=5,
        ),
        (
            POLAR_BEAR,
            None,
            &["minecraft:cod", "minecraft:salmon"],
            1..=3,
        ),
        (VEX, None, &[], 5..=5),
        (BLAZE, None, &["minecraft:blaze_rod"], 10..=10),
        (
            GHAST,
            None,
            &["minecraft:ghast_tear", "minecraft:gunpowder"],
            5..=5,
        ),
        (SNOW_GOLEM, None, &["minecraft:snowball"], 0..=0),
        (
            IRON_GOLEM,
            None,
            &["minecraft:iron_ingot", "minecraft:poppy"],
            0..=0,
        ),
        (WOLF, None, &[], 1..=3),
        (CAT, None, &["minecraft:string"], 1..=3),
        (OCELOT, None, &[], 1..=3),
        (BEE, None, &[], 1..=3),
        (PARROT, None, &["minecraft:feather"], 1..=3),
        (HAPPY_GHAST, None, &[], 1..=3),
        (PHANTOM, None, &["minecraft:phantom_membrane"], 5..=5),
        (WARDEN, None, &["minecraft:sculk_catalyst"], 5..=5),
        (HORSE, None, &["minecraft:leather"], 1..=3),
        (DONKEY, None, &["minecraft:leather"], 1..=3),
        (MULE, None, &["minecraft:leather"], 1..=3),
        (ZOMBIE_HORSE, None, &["minecraft:rotten_flesh"], 1..=3),
        (SKELETON_HORSE, None, &["minecraft:bone"], 1..=3),
        (SHULKER, None, &["minecraft:shulker_shell"], 5..=5),
    ];
    for (event, variant) in SIZES {
        // Only the smallest slime and the two larger magma cubes have loot.
        let slime: &[&str] = if variant == 1 {
            &["minecraft:slime_ball"]
        } else {
            &[]
        };
        let magma: &[&str] = if variant == 1 {
            &[]
        } else {
            &["minecraft:magma_cream"]
        };
        cases.push((SLIME, Some(event), slime, variant..=variant));
        cases.push((MAGMA_CUBE, Some(event), magma, variant..=variant));
    }
    for (identifier, event, table, experience) in cases {
        let mut a = floor(108, Difficulty::Normal, GameMode::Survival);
        // The children of a split slime may touch it.
        tough_player(&mut a);
        let name = format!("{identifier} {event:?}");
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..30 {
            let mob = match event {
                Some(event) => summon(&mut a, identifier, event, GROUND, 0.0),
                None => a.adult(identifier, GROUND),
            };
            without::<MobEquipment>(&mut a, mob);
            take_drops(&mut a);
            kill_by_player(&mut a, mob);
            for item in take_drops(&mut a) {
                assert!(table.contains(&item.as_str()), "{name} dropped {item}");
                seen.insert(item);
            }
            assert_eq!(take_experience(&mut a), 0, "{name}: experience at once");
            a.ticks(u64::from(constants::DEATH_TICKS) + 1);
            assert!(a.world().get_entity(mob).is_err(), "{name} stayed");
            let dropped = take_experience(&mut a);
            assert!(
                experience.contains(&dropped),
                "{name}: {dropped} experience"
            );
            despawn_mobs(&mut a);
        }
        // Copper is a rare drop; every other item falls in most kills.
        for item in table.iter().filter(|item| !item.contains("copper")) {
            assert!(seen.contains(*item), "{name} never dropped {item}");
        }
    }
}

/// `experience_reward` of the skeletons that drop tipped arrows: 5 without
/// equipment.
#[test]
fn skeleton_kin_give_five_experience() {
    for identifier in [STRAY, BOGGED, PARCHED] {
        let mut a = floor(109, Difficulty::Normal, GameMode::Survival);
        let mob = a.adult(identifier, GROUND);
        without::<MobEquipment>(&mut a, mob);
        kill_by_player(&mut a, mob);
        a.ticks(u64::from(constants::DEATH_TICKS) + 1);
        assert_eq!(take_experience(&mut a), 5, "{identifier}");
    }
}

/// `loot` of the same skeletons when no player killed them: arrows and bones
/// only. (A player's kill also rolls a tipped arrow:
/// `server/game/loot/tests.rs::skeleton_kinds_drop_their_tipped_arrows_to_players`.)
#[test]
fn skeleton_kin_drop_arrows_and_bones_when_no_player_killed_them() {
    for identifier in [STRAY, BOGGED, PARCHED] {
        let mut a = floor(110, Difficulty::Normal, GameMode::Creative);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..30 {
            let mob = a.adult(identifier, GROUND);
            without::<MobEquipment>(&mut a, mob);
            combat::hurt_mob(
                a.world(),
                mob,
                hit(100.0, ActorDamageCause::EntityAttack, None),
            );
            seen.extend(take_drops(&mut a));
            despawn_mobs(&mut a);
        }
        let seen: Vec<&str> = seen.iter().map(String::as_str).collect();
        assert_eq!(seen, ["minecraft:arrow", "minecraft:bone"], "{identifier}");
    }
}

/// `loot` with `furnace_smelt`: a polar bear that dies burning drops its
/// fish cooked.
#[test]
fn a_burning_polar_bear_drops_cooked_fish() {
    let mut a = floor(111, Difficulty::Normal, GameMode::Creative);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..30 {
        let bear = a.adult(POLAR_BEAR, GROUND);
        let world = a.world();
        fire::ignite(world, bear, 100);
        combat::hurt_mob(
            world,
            bear,
            hit(100.0, ActorDamageCause::EntityAttack, None),
        );
        seen.extend(take_drops(&mut a));
        despawn_mobs(&mut a);
    }
    let seen: Vec<&str> = seen.iter().map(String::as_str).collect();
    assert_eq!(seen, ["minecraft:cooked_cod", "minecraft:cooked_salmon"]);
}

// ----- targets, anger and attacks -----

/// `behavior.hurt_by_target`: each mob, ignoring the creative player, turns
/// on the cow that hurt it.
#[test]
fn hurt_mobs_turn_on_the_cow_that_hurt_them() {
    for identifier in [
        SKELETON,
        STRAY,
        BOGGED,
        PARCHED,
        DROWNED,
        VEX,
        POLAR_BEAR,
        IRON_GOLEM,
        BLAZE,
        GHAST,
        WOLF,
        "minecraft:creeper",
        BREEZE,
        SHULKER,
    ] {
        let mut a = floor(112, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        settle(&mut a, mob);
        let cow = still(&mut a, COW, GROUND + DVec3::X * 3.0);
        a.ticks(5);
        assert_eq!(target(a.world(), mob), None, "{identifier} unprovoked");
        combat::hurt_mob(
            a.world(),
            mob,
            hit(1.0, ActorDamageCause::EntityAttack, Some(cow)),
        );
        a.ticks(2);
        assert_eq!(target(a.world(), mob), Some(cow), "{identifier}");
    }
}

/// `behavior.nearest_attackable_target`: the vex and the polar bear cub
/// target a survival player eight blocks away, and never a creative one.
#[test]
fn a_vex_and_a_polar_bear_cub_target_only_survival_players() {
    for (identifier, baby) in [(VEX, false), (POLAR_BEAR, true)] {
        for (mode, targeted) in [(GameMode::Survival, true), (GameMode::Creative, false)] {
            let mut a = floor(113, Difficulty::Normal, mode);
            tough_player(&mut a);
            a.move_player(GROUND + DVec3::X * 8.0);
            let mob = a.spawn(identifier, GROUND, baby);
            let player = a.player;
            let mut took = false;
            for _ in 0..60 {
                a.ticks(1);
                took |= target(a.world(), mob) == Some(player);
            }
            assert_eq!(took, targeted, "{identifier}, {mode:?}");
        }
    }
}

/// `behavior.nearest_attackable_target` of the adult polar bear: a fox
/// within 16 blocks, even behind a wall (`must_see: false`), and no cow.
#[test]
fn an_adult_polar_bear_hunts_foxes_it_cannot_see() {
    let stone = block("minecraft:stone");
    for (fox, distance, hunted) in [(true, 8.0, true), (false, 8.0, false), (true, 20.0, false)] {
        let mut a = arena(114, Difficulty::Normal, GameMode::Creative, move |pos| {
            (pos.x == 4 && (64..=66).contains(&pos.y)).then_some(stone)
        });
        let bear = a.adult(POLAR_BEAR, GROUND);
        settle(&mut a, bear);
        let prey = if fox { "minecraft:fox" } else { COW };
        let prey = still(&mut a, prey, GROUND + DVec3::X * distance);
        a.ticks(40);
        assert_eq!(
            target(a.world(), bear),
            hunted.then_some(prey),
            "fox {fox} at {distance}"
        );
    }
}

/// `follow_range` (48): a polar bear keeps the player that hit it 40 blocks
/// away and lets it go beyond 48.
#[test]
fn a_polar_bear_keeps_its_target_within_its_follow_range() {
    for (distance, kept) in [(40.0, true), (52.0, false)] {
        let mut a = arena_of(115, Difficulty::Normal, GameMode::Survival, 4, |_| None);
        a.move_player(GROUND + DVec3::Z * distance);
        let bear = a.adult(POLAR_BEAR, GROUND);
        settle(&mut a, bear);
        let player = a.player;
        a.ticks(1);
        combat::hurt_mob(
            a.world(),
            bear,
            hit(1.0, ActorDamageCause::EntityAttack, Some(player)),
        );
        a.ticks(10);
        assert_eq!(
            target(a.world(), bear),
            kept.then_some(player),
            "{distance} blocks"
        );
    }
}

/// `angry`, `on_target_acquired`, `on_friendly_anger` of the polar bear: an
/// adult leaves a survival player alone until a cub sees the player. The cub
/// is scared (angry for its one second) and spreads its anger to the adult,
/// which turns hostile and hits the player for its `attack` damage of 6.
#[test]
fn an_adult_polar_bear_defends_a_scared_cub() {
    let mut a = floor(116, Difficulty::Normal, GameMode::Survival);
    tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 6.0);
    let adult = a.adult(POLAR_BEAR, GROUND - DVec3::X * 5.0);
    settle(&mut a, adult);
    a.ticks(60);
    let world = a.world();
    assert_eq!(target(world, adult), None, "calm without a cub");
    assert!(!flag(world, adult, actor_flags::ANGRY));
    assert!(world.get::<MeleeAttackGoal>(adult).is_none());

    let cub = a.spawn(POLAR_BEAR, GROUND + DVec3::Z * 6.0, true);
    settle(&mut a, cub);
    let player = a.player;
    let (mut scared, mut calmed, mut hurt) = (None, None, None);
    for tick in 0..900u64 {
        a.ticks(1);
        let angry = flag(a.world(), cub, actor_flags::ANGRY);
        if angry && scared.is_none() {
            scared = Some(tick);
        }
        if !angry && scared.is_some() && calmed.is_none() {
            calmed = Some(tick);
        }
        let lost = 10_000.0 - player_health(&mut a);
        if lost > 0.0 {
            hurt = Some(lost);
            break;
        }
    }
    let world = a.world();
    assert_eq!(target(world, adult), Some(player));
    assert!(flag(world, adult, actor_flags::ANGRY), "the adult is angry");
    let scared = scared.expect("the cub is scared of the player");
    let calmed = calmed.expect("the cub calms");
    assert!(
        (18..=21).contains(&(calmed - scared)),
        "angry from {scared} to {calmed}, one second authored"
    );
    assert_eq!(hurt, Some(6.0), "the adult's hit");
}

/// `behavior.melee_box_attack`, `attack`: a skeleton without its bow walks up
/// to a survival player and hits it for its authored damage on the attack
/// cooldown; the stray's hit also slows the player for ten seconds.
#[test]
fn skeletons_without_a_bow_hit_for_their_authored_damage() {
    for (identifier, damage, slows) in [
        (SKELETON, 2.0, false),
        (STRAY, 3.0, true),
        (BOGGED, 3.0, false),
        (PARCHED, 2.0, false),
    ] {
        let mut a = floor(117, Difficulty::Normal, GameMode::Survival);
        tough_player(&mut a);
        a.move_player(GROUND + DVec3::X * 6.0);
        let mob = a.adult(identifier, GROUND);
        a.world().entity_mut(mob).insert(MobEquipment::default());
        let player = a.player;
        let mut hits = Vec::new();
        let mut health = player_health(&mut a);
        for tick in 0..600u64 {
            a.ticks(1);
            let now = player_health(&mut a);
            if now < health {
                if hits.is_empty() {
                    assert_eq!(health - now, damage, "{identifier}");
                    let slowness = a
                        .world()
                        .get::<Effects>(player)
                        .and_then(|effects| effects.get(EffectType::SLOWNESS).cloned());
                    assert_eq!(slowness.is_some(), slows, "{identifier}");
                    if let Some(slowness) = slowness {
                        assert_eq!(slowness.level, 0, "{identifier}");
                        assert!(
                            (198..=200).contains(&slowness.duration_ticks),
                            "{identifier}: {} ticks",
                            slowness.duration_ticks
                        );
                    }
                }
                hits.push(tick);
            }
            health = now;
            if hits.len() == 3 {
                break;
            }
        }
        assert_eq!(target(a.world(), mob), Some(player), "{identifier}");
        assert_eq!(hits.len(), 3, "{identifier}: hits at {hits:?}");
        assert!(
            hits.windows(2).all(|pair| pair[1] - pair[0] >= 20),
            "{identifier}: hits at {hits:?}"
        );
    }
}

/// `target_nearby_sensor` of the drowned that throws tridents: it switches to
/// its melee attack with the target within 3 blocks and back to throwing
/// beyond 5.
#[test]
fn a_trident_drowned_switches_to_melee_beside_its_target() {
    let mut a = floor(118, Difficulty::Normal, GameMode::Survival);
    tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 9.0);
    let mob = summon(&mut a, DROWNED, "minecraft:as_ranged_adult", GROUND, 0.0);
    settle(&mut a, mob);
    let attacks = |a: &mut Arena| {
        let world = a.world();
        (
            world.get::<RangedAttackGoal>(mob).is_some(),
            world.get::<MeleeAttackGoal>(mob).is_some(),
        )
    };
    let player = a.player;
    a.ticks(20);
    assert_eq!(target(a.world(), mob), Some(player));
    assert_eq!(attacks(&mut a), (true, false), "9 blocks away");
    let beside = a.feet(mob) + DVec3::X * 2.0;
    a.move_player(beside);
    a.ticks(3);
    assert_eq!(attacks(&mut a), (false, true), "2 blocks away");
    let away = a.feet(mob) + DVec3::X * 8.0;
    a.move_player(away);
    a.ticks(3);
    assert_eq!(attacks(&mut a), (true, false), "8 blocks away");
}

/// `on_target_escape` of the drowned: it swims up at a survival player on a
/// pillar, and once the player turns creative it forgets the player, no
/// longer swims and sinks back to the pool's floor.
#[test]
fn a_drowned_that_loses_its_target_sinks_again() {
    let mut a = pool(119, GameMode::Survival, true);
    a.move_player(DVec3::new(4.5, 70.0, 0.5));
    let mob = summon(
        &mut a,
        DROWNED,
        "minecraft:as_adult",
        DVec3::new(16.5, SURFACE, 0.5),
        90.0,
    );
    let player = a.player;
    a.ticks(120);
    let feet = a.feet(mob);
    assert_eq!(target(a.world(), mob), Some(player));
    assert!(feet.y > SURFACE + 1.0, "it swims up at the player: {feet}");
    set_player_mode(&mut a, GameMode::Creative);
    let mut lowest = f64::MAX;
    for _ in 0..200 {
        a.ticks(1);
        lowest = lowest.min(a.feet(mob).y);
    }
    assert_eq!(target(a.world(), mob), None);
    assert!(lowest < SURFACE + 0.1, "it only sank to {lowest}");
}

/// Ground ticks of each hop from landing to leaving the ground, over `ticks`.
fn hop_waits(a: &mut Arena, mob: Entity, ticks: u32) -> Vec<u32> {
    let mut waits = Vec::new();
    let mut landed = None;
    let mut before = true;
    for tick in 0..ticks {
        a.ticks(1);
        let on_ground = a.world().get::<OnGround>(mob).unwrap().0;
        match (before, on_ground) {
            (false, true) => landed = Some(tick),
            (true, false) => waits.extend(landed.take().map(|at| tick - at)),
            _ => {}
        }
        before = on_ground;
    }
    waits
}

/// `on_target_acquired`, `on_target_escape` of the slime and magma cube:
/// with a target they hop after their aggressive group's delays, and after
/// their calm ones once the target turned creative.
#[test]
fn slimes_hop_faster_while_they_have_a_target() {
    for (identifier, aggressive, calm) in [
        (SLIME, (0.16, 0.5), (0.5, 1.5)),
        (MAGMA_CUBE, (0.667, 2.0), (2.0, 6.0)),
    ] {
        let mut a = floor(120, Difficulty::Normal, GameMode::Survival);
        tough_player(&mut a);
        a.move_player(GROUND + DVec3::X * 12.0);
        let mob = summon(&mut a, identifier, "spawn_medium", GROUND, 0.0);
        let delays = |a: &mut Arena| *a.world().get::<HopMovementConfig>(mob).unwrap();
        assert_eq!(delays(&mut a).delay_seconds, calm, "{identifier}");
        a.ticks(20);
        let player = a.player;
        assert_eq!(target(a.world(), mob), Some(player), "{identifier}");
        assert_eq!(delays(&mut a).delay_seconds, aggressive, "{identifier}");
        // The first wait may have been drawn in the other mood; a landing
        // that settles over two ticks counts one more.
        let check = |config: HopMovementConfig, waits: &[u32], mood: &str| {
            let waits = &waits[1..];
            let range = config.delay_ticks(0.0)..=config.delay_ticks(0.99999) + 1;
            assert!(waits.len() >= 2, "{identifier} {mood}: {waits:?}");
            assert!(
                waits.iter().all(|wait| range.contains(wait)),
                "{identifier} {mood}: {waits:?} outside {range:?}"
            );
        };
        let waits = hop_waits(&mut a, mob, 300);
        check(delays(&mut a), &waits, "aggressive");

        set_player_mode(&mut a, GameMode::Creative);
        a.ticks(5);
        assert_eq!(target(a.world(), mob), None, "{identifier}");
        assert_eq!(delays(&mut a).delay_seconds, calm, "{identifier}");
        let waits = hop_waits(&mut a, mob, 900);
        check(delays(&mut a), &waits, "calm");
    }
}

// ----- moving about -----

/// `behavior.random_stroll`, `movement.basic`, `navigation.walk`: the mob
/// strolls more than once, each stroll ends within the goal's range of its
/// start, and it never enters a block of the pillars around it.
#[test]
fn mobs_stroll_within_their_range_around_obstacles() {
    let stone = block("minecraft:stone");
    for identifier in [
        DROWNED,
        POLAR_BEAR,
        BLAZE,
        WOLF,
        CAT,
        OCELOT,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        SKELETON_HORSE,
        WARDEN,
    ] {
        let mut a = arena(121, Difficulty::Normal, GameMode::Creative, move |pos| {
            let pillar = matches!((pos.x, pos.z), (3, 1) | (-2, 4) | (1, -3));
            (pillar && (64..=66).contains(&pos.y)).then_some(stone)
        });
        let mob = a.adult(identifier, GROUND);
        // A cat that strolls near the player would flee, and a warden left
        // alone digs itself in.
        without::<AvoidMobTypeGoal>(&mut a, mob);
        without::<DigGoal>(&mut a, mob);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let range = f64::from(a.world().get::<RandomStrollGoal>(mob).unwrap().xz_dist);
        let mut start = None;
        let mut strolls = 0;
        for _ in 0..2400 {
            a.ticks(1);
            let feet = a.feet(mob);
            let world = a.world();
            let size = body(world, mob);
            assert!(
                !collides_with_blocks(world, Aabb::from_feet(feet, size.width, size.height)),
                "{identifier} is inside a block at {feet}"
            );
            let walking = world.get::<MobBrain>(mob).unwrap().is_navigating();
            match (start, walking) {
                (None, true) => start = Some(feet),
                (Some(from), false) => {
                    let travelled = (feet - from).abs();
                    assert!(
                        travelled.x <= range + 1.0 && travelled.z <= range + 1.0,
                        "{identifier}: stroll from {from} ended at {feet}"
                    );
                    strolls += 1;
                    start = None;
                }
                _ => {}
            }
            if strolls >= 2 {
                break;
            }
        }
        assert!(strolls >= 2, "{identifier}: only {strolls} strolls");
    }
}

/// `movement` (0.25): a strolling polar bear's fastest tick is the steady
/// ground speed of that value on grass, `0.98 s² / (1 - 0.546)` blocks (the
/// ground push and drag replayed against BDS cows in `ai::control`).
#[test]
fn a_polar_bear_strolls_at_its_authored_speed() {
    let speed = 0.25_f64;
    let steady = f64::from(constants::MOVE_INPUT_DECAY) * speed * speed
        / (1.0 - constants::NORMAL_GROUND_FRICTION);
    let mut a = floor(122, Difficulty::Normal, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let bear = a.adult(POLAR_BEAR, GROUND);
    // It may stroll more than 32 blocks away from the player.
    a.world().entity_mut(bear).insert(Persistent);
    let (mut fastest, mut before) = (0.0f64, GROUND);
    for _ in 0..2400 {
        a.ticks(1);
        let feet = a.feet(bear);
        fastest = fastest.max(horizontal(feet, before));
        before = feet;
    }
    assert!(
        (fastest - steady).abs() < 1e-3,
        "fastest tick {fastest}, expected {steady}"
    );
}

/// `behavior.look_at_player`: with its other idle goals removed the mob turns
/// its head, not its body, toward a creative player four blocks east.
#[test]
fn mobs_turn_their_heads_toward_a_nearby_player() {
    for identifier in [
        DROWNED,
        POLAR_BEAR,
        WOLF,
        CAT,
        OCELOT,
        ALLAY,
        PARROT,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        SKELETON_HORSE,
        SHULKER,
        "minecraft:copper_golem",
    ] {
        let mut a = floor(123, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        settle(&mut a, mob);
        without::<AvoidMobTypeGoal>(&mut a, mob);
        a.move_player(GROUND + DVec3::X * 4.0);
        let mut turned = false;
        for _ in 0..2400 {
            a.ticks(1);
            let rotation = *a.world().get::<Rotation>(mob).unwrap();
            // East is yaw -90.
            if (rotation.head_yaw + 90.0).abs() < 1.0 {
                assert!(rotation.yaw.abs() < 1e-6, "{identifier}: {rotation:?}");
                turned = true;
                break;
            }
        }
        assert!(turned, "{identifier} never looked at the player");
    }
}

/// `behavior.random_look_around`: an idle mob turns its head within the
/// goal's angle range of its body without moving.
#[test]
fn idle_mobs_look_around_within_the_angle_range() {
    for identifier in [
        DROWNED,
        POLAR_BEAR,
        BLAZE,
        ALLAY,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        SKELETON_HORSE,
        WARDEN,
        SHULKER,
        "minecraft:copper_golem",
    ] {
        let mut a = floor(124, Difficulty::Normal, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let mob = a.adult(identifier, GROUND);
        without::<RandomStrollGoal>(&mut a, mob);
        without::<RandomHoverGoal>(&mut a, mob);
        without::<DigGoal>(&mut a, mob);
        let goal = a.world().get::<RandomLookAroundGoal>(mob).cloned();
        let (min, max) = goal.expect(identifier).angle_range;
        a.ticks(5);
        let start = a.feet(mob);
        let mut largest = 0.0f32;
        for _ in 0..1200 {
            a.ticks(1);
            let rotation = *a.world().get::<Rotation>(mob).unwrap();
            let off = (rotation.head_yaw - rotation.yaw + 540.0).rem_euclid(360.0) - 180.0;
            assert!(
                (min - 1e-3..=max + 1e-3).contains(&off),
                "{identifier}: head {off}° off the body, range {min}..{max}"
            );
            largest = largest.max(off.abs());
        }
        assert!(largest > 5.0, "{identifier}: the head never turned");
        assert!(horizontal(a.feet(mob), start) < 1e-6, "{identifier} moved");
    }
}

/// `jump.static`: a drowned in a one-block pit jumps out of it to a stroll
/// target.
#[test]
fn a_drowned_jumps_out_of_a_pit() {
    let grass = block("minecraft:grass_block");
    let mut a = arena(125, Difficulty::Normal, GameMode::Creative, move |pos| {
        let pit = (-1..=1).contains(&pos.x) && (-1..=1).contains(&pos.z);
        (pos.y == 64 && !pit).then_some(grass)
    });
    a.move_player(DVec3::new(-14.5, SURFACE + 1.0, -14.5));
    let mob = a.adult(DROWNED, GROUND);
    let climbed = (0..2400).any(|_| {
        a.ticks(1);
        a.feet(mob).y >= SURFACE + 1.0 - 1e-9
    });
    assert!(climbed, "still in the pit at {}", a.feet(mob));
}

/// `jump.static` of the silverfish, which never strolls: from a one-block pit
/// it jumps up to a survival player standing above it.
#[test]
fn a_silverfish_jumps_out_of_a_pit_at_a_player() {
    let grass = block("minecraft:grass_block");
    let mut a = arena(126, Difficulty::Normal, GameMode::Survival, move |pos| {
        let pit = (-1..=1).contains(&pos.x) && (-1..=1).contains(&pos.z);
        (pos.y == 64 && !pit).then_some(grass)
    });
    tough_player(&mut a);
    a.move_player(DVec3::new(3.5, SURFACE + 1.0, 0.5));
    let mob = a.adult(SILVERFISH, GROUND);
    // It looks for a target about once in 200 ticks.
    let climbed = (0..2400).any(|_| {
        a.ticks(1);
        a.feet(mob).y >= SURFACE + 1.0 - 1e-9
    });
    assert!(climbed, "still in the pit at {}", a.feet(mob));
}

/// `behavior.float`: a mob sunk in deep water swims up to the surface. The
/// pool's floor is glass, which no silverfish merges into.
#[test]
fn mobs_float_up_in_water() {
    let (glass, water) = (block("minecraft:glass"), block("minecraft:water"));
    for identifier in [
        POLAR_BEAR,
        SILVERFISH,
        BLAZE,
        WOLF,
        CAT,
        OCELOT,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        WARDEN,
    ] {
        let mut a = arena(
            127,
            Difficulty::Normal,
            GameMode::Creative,
            move |pos| match pos.y {
                52 => Some(glass),
                53..=63 => Some(water),
                _ => None,
            },
        );
        let mob = a.adult(identifier, DVec3::new(0.5, 56.0, 0.5));
        a.ticks(160);
        let feet = a.feet(mob);
        assert!(feet.y > 61.5, "{identifier} still sunk at {feet}");
    }
}

/// `behavior.panic` (`ignore_mob_damage`, fire causes): a polar bear hit by
/// a cow stays put, and one on fire runs, faster than it ever strolls.
#[test]
fn a_burning_polar_bear_panics_and_a_hit_one_does_not() {
    let mut a = floor(128, Difficulty::Normal, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let bear = a.adult(POLAR_BEAR, GROUND);
    settle(&mut a, bear);
    // It would retaliate.
    without::<HurtByTargetGoal>(&mut a, bear);
    let cow = still(&mut a, COW, GROUND + DVec3::X * 4.0);
    a.ticks(5);
    let start = a.feet(bear);
    combat::hurt_mob(
        a.world(),
        bear,
        hit(1.0, ActorDamageCause::EntityAttack, Some(cow)),
    );
    a.ticks(40);
    assert!(
        horizontal(a.feet(bear), start) < 1e-6,
        "it ran from the cow"
    );

    a.world().despawn(cow);
    fire::ignite(a.world(), bear, 100);
    let (mut fastest, mut before) = (0.0f64, start);
    for _ in 0..140 {
        a.ticks(1);
        let feet = a.feet(bear);
        fastest = fastest.max(horizontal(feet, before));
        before = feet;
    }
    // Strolling tops out at 0.135 (above); 1.25 times the speed at 0.211.
    assert!((0.15..0.212).contains(&fastest), "fastest tick {fastest}");
}

/// `behavior.follow_parent`: a polar bear cub walks to the adult near it.
#[test]
fn a_polar_bear_cub_follows_an_adult() {
    let mut a = floor(129, Difficulty::Normal, GameMode::Creative);
    let adult = a.adult(POLAR_BEAR, GROUND);
    let cub = a.spawn(POLAR_BEAR, GROUND + DVec3::X * 7.0, true);
    settle(&mut a, adult);
    settle(&mut a, cub);
    a.ticks(200);
    let distance = horizontal(a.feet(cub), a.feet(adult));
    assert!(distance < 4.0, "the cub is {distance} blocks away");
}

/// `pushable_by_entity`: two overlapping mobs of one kind (and size) push
/// each other until their boxes no longer overlap.
#[test]
fn overlapping_mobs_push_each_other_apart() {
    let mut cases = vec![
        (DROWNED, "minecraft:as_adult"),
        (POLAR_BEAR, ""),
        (SNOW_GOLEM, ""),
        (IRON_GOLEM, ""),
        (BLAZE, ""),
        (WOLF, ""),
        (CAT, ""),
        (BEE, ""),
        (ALLAY, ""),
        (WARDEN, ""),
        (PARROT, ""),
        (PHANTOM, ""),
        (HORSE, ""),
        (DONKEY, ""),
        (MULE, ""),
        (ZOMBIE_HORSE, ""),
        (SKELETON_HORSE, ""),
        ("minecraft:copper_golem", ""),
        // A kitten: an adult may bring kittens of its own.
        (OCELOT, "minecraft:entity_born"),
        (GHAST, ""),
        ("minecraft:cod", ""),
        ("minecraft:salmon", ""),
        ("minecraft:tropicalfish", ""),
        ("minecraft:pufferfish", ""),
        ("minecraft:squid", ""),
        ("minecraft:glow_squid", ""),
    ];
    for (event, _) in SIZES {
        cases.push((SLIME, event));
        cases.push((MAGMA_CUBE, event));
    }
    for (identifier, event) in cases {
        let mut a = floor(130, Difficulty::Normal, GameMode::Creative);
        let mut mobs = [0.4, 0.6].map(|x| {
            let feet = DVec3::new(x, SURFACE, 0.5);
            let mob = if event.is_empty() {
                a.adult(identifier, feet)
            } else {
                summon(&mut a, identifier, event, feet, 0.0)
            };
            without::<MobBrain>(&mut a, mob);
            mob
        });
        mobs.sort_by(|m, n| a.feet(*m).x.total_cmp(&a.feet(*n).x));
        a.ticks(120);
        let gap = a.feet(mobs[1]).x - a.feet(mobs[0]).x;
        let width = body(a.world(), mobs[0]).width;
        assert!(
            gap >= width - 0.05,
            "{identifier} {event}: {gap} apart with width {width}"
        );
    }
}

/// `despawn` (`despawn_from_distance` defaults): each mob is removed at once
/// when the only player is 200 blocks away, and kept while one is near.
#[test]
fn mobs_despawn_far_from_players_and_stay_near_them() {
    for identifier in [
        DROWNED,
        VEX,
        BAT,
        POLAR_BEAR,
        BLAZE,
        GHAST,
        WOLF,
        CAT,
        OCELOT,
        PHANTOM,
        PARROT,
        HAPPY_GHAST,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        SKELETON_HORSE,
        "minecraft:sulfur_cube",
    ] {
        let mut a = floor(131, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        without::<RandomStrollGoal>(&mut a, mob);
        without::<RandomFlyGoal>(&mut a, mob);
        a.move_player(DVec3::new(16.5, SURFACE, 16.5));
        a.ticks(100);
        assert!(a.world().get_entity(mob).is_ok(), "{identifier} near");
        a.move_player(DVec3::new(200.5, SURFACE, 0.5));
        a.ticks(1);
        assert!(a.world().get_entity(mob).is_err(), "{identifier} far");
    }
}

// ----- identity, babies and interactions -----

/// `type_family`: each actor answers `is_family` for every family its
/// definition gives it, and not for one it lacks.
#[test]
fn actors_belong_to_their_authored_families() {
    let cases: [(&str, &[&str], &str); 33] = [
        (SHULKER, &["shulker", "monster", "mob"], "undead"),
        (SHULKER_BULLET, &["projectile", "shulker_bullet"], "mob"),
        (
            DROWNED,
            &["drowned", "zombie", "undead", "monster", "mob"],
            "baby_undead",
        ),
        (VEX, &["vex", "monster", "mob"], "undead"),
        (BAT, &["bat", "mob"], "monster"),
        (BEE, &["bee", "mob", "arthropod"], "pacified"),
        (ALLAY, &["allay", "mob"], "monster"),
        (WARDEN, &["warden", "monster", "mob"], "undead"),
        (PARROT, &["parrot_wild", "mob"], "parrot_tame"),
        (HAPPY_GHAST, &["happy_ghast", "mob"], "ghast"),
        (PHANTOM, &["phantom", "undead", "monster", "mob"], "bat"),
        (POLAR_BEAR, &["polarbear", "mob"], "monster"),
        (WOLF, &["wolf", "mob"], "monster"),
        (CAT, &["cat", "mob"], "ocelot"),
        (OCELOT, &["ocelot", "mob"], "cat"),
        (HORSE, &["horse", "mob"], "donkey"),
        (DONKEY, &["donkey", "mob"], "horse"),
        (MULE, &["mule", "mob"], "horse"),
        (ZOMBIE_HORSE, &["zombiehorse", "undead", "mob"], "zombie"),
        (
            SKELETON_HORSE,
            &["skeletonhorse", "undead", "mob"],
            "skeleton",
        ),
        (SPLASH_POTION, &["projectile", "splash_potion"], "mob"),
        (THROWN_TRIDENT, &["projectile", "thrown_trident"], "mob"),
        (TNT, &["tnt", "inanimate"], "mob"),
        (SNOW_GOLEM, &["snowgolem", "mob"], "monster"),
        (IRON_GOLEM, &["irongolem", "mob"], "monster"),
        (BLAZE, &["blaze", "monster", "mob"], "undead"),
        (GHAST, &["ghast", "monster", "mob"], "undead"),
        (SMALL_FIREBALL, &["projectile", "small_fireball"], "mob"),
        (FIREBALL, &["projectile", "fireball"], "mob"),
        (WITHER_SKULL, &["projectile", "wither_skull"], "mob"),
        (
            WITHER_SKULL_DANGEROUS,
            &["projectile", "wither_skull_dangerous"],
            "mob",
        ),
        (DRAGON_FIREBALL, &["projectile", "dragon_fireball"], "mob"),
        ("minecraft:ender_dragon", &["dragon", "mob"], "monster"),
    ];
    let mut a = floor(132, Difficulty::Normal, GameMode::Creative);
    for (identifier, families, absent) in cases {
        let actor = a.adult(identifier, GROUND);
        let world = a.world();
        for family in families {
            assert!(
                is_family(world, actor, family),
                "{identifier} is no {family}"
            );
        }
        assert!(
            !is_family(world, actor, absent),
            "{identifier} is a {absent}"
        );
        world.despawn(actor);
    }
}

/// The scale an actor's viewers are told.
fn shown_scale(world: &World, mob: Entity) -> f32 {
    match world
        .get::<EntityMetadata>(mob)
        .unwrap()
        .get(ids::RESERVED_038)
    {
        Some(DataItemEntryPayload::DataItemFloatPayload(scale)) => scale.value,
        other => panic!("scale {other:?}"),
    }
}

/// `is_baby`, `scale`: a baby is flagged, shown at half scale and gets a
/// smaller box.
#[test]
fn babies_are_flagged_half_scale_and_small() {
    for identifier in [
        DROWNED,
        POLAR_BEAR,
        WOLF,
        OCELOT,
        BEE,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        SKELETON_HORSE,
    ] {
        let mut a = floor(133, Difficulty::Normal, GameMode::Creative);
        let adult = a.adult(identifier, GROUND);
        let baby = a.spawn(identifier, GROUND - DVec3::X * 4.0, true);
        let world = a.world();
        assert!(flag(world, baby, actor_flags::BABY), "{identifier}");
        assert!(!flag(world, adult, actor_flags::BABY), "{identifier}");
        assert_eq!(shown_scale(world, adult), 1.0, "{identifier}");
        assert_eq!(shown_scale(world, baby), 0.5, "{identifier}");
        let (big, small) = (body(world, adult), body(world, baby));
        assert!(
            small.width < big.width && small.height < big.height,
            "{identifier}: {small:?} vs {big:?}"
        );
    }
}

/// `ageable` of the polar bear: a cub grows up 1200 seconds after its birth;
/// a golden dandelion stops its growth and another lets it go on; grown, it
/// has the adult's size and is no longer ageable.
#[test]
fn a_polar_bear_cub_grows_up_unless_a_golden_dandelion_stops_it() {
    let mut a = floor(134, Difficulty::Normal, GameMode::Creative);
    a.move_player(GROUND + DVec3::X * 2.0);
    let world = a.world();
    let cub = spawn_mob(world, POLAR_BEAR, GROUND, 0.0, SpawnCause::Born).unwrap();
    let now = |a: &mut Arena| a.world().resource::<crate::ecs::TickCounter>().current;
    let age = |a: &mut Arena| *a.world().get::<BabyAge>(cub).unwrap();
    settle(&mut a, cub);
    assert!(flag(a.world(), cub, actor_flags::BABY));
    let born = now(&mut a);
    let grow_tick = born + 1200 * 20;
    assert_eq!(age(&mut a), BabyAge::Growing { grow_tick });

    let dandelion = world_stack(a.world(), "minecraft:golden_dandelion", 2).unwrap();
    hold_item(&mut a, dandelion);
    interact(&mut a, cub);
    assert_eq!(
        age(&mut a),
        BabyAge::Paused {
            remaining: 1200 * 20
        }
    );
    a.ticks(10);
    interact(&mut a, cub);
    assert_eq!(
        age(&mut a),
        BabyAge::Growing {
            grow_tick: grow_tick + 10
        },
        "ten ticks paused"
    );

    let soon = now(&mut a) + 3;
    a.world()
        .entity_mut(cub)
        .insert(BabyAge::Growing { grow_tick: soon });
    a.ticks(3);
    assert!(flag(a.world(), cub, actor_flags::BABY), "too early");
    a.ticks(2);
    let world = a.world();
    assert!(!flag(world, cub, actor_flags::BABY), "grown");
    assert_eq!(shown_scale(world, cub), 1.0);
    assert!(world.get::<AgeableConfig>(cub).is_none());
}

/// `spawn_egg_interaction`, `offspring`: the mob's own spawn egg used on it
/// spawns a baby of its kind at its feet and uses one egg.
#[test]
fn mobs_have_a_baby_from_their_own_spawn_egg() {
    for identifier in [
        DROWNED,
        POLAR_BEAR,
        WOLF,
        CAT,
        OCELOT,
        HORSE,
        DONKEY,
        MULE,
        ZOMBIE_HORSE,
        SKELETON_HORSE,
    ] {
        let mut a = floor(135, Difficulty::Normal, GameMode::Survival);
        let mob = a.adult(identifier, GROUND);
        let egg = world_stack(a.world(), &format!("{identifier}_spawn_egg"), 2).unwrap();
        hold_item(&mut a, egg);
        a.move_player(GROUND + DVec3::X * 2.0);
        interact(&mut a, mob);
        assert_eq!(held_item(&mut a).count, 1, "{identifier}: one egg used");
        let world = a.world();
        let babies: Vec<(Entity, DVec3)> = world
            .query::<(Entity, &MobKind, &Position)>()
            .iter(world)
            .filter(|(entity, kind, _)| *entity != mob && &*kind.0.identifier == identifier)
            .map(|(entity, _, position)| (entity, position.0))
            .collect();
        assert_eq!(babies.len(), 1, "{identifier}");
        assert!(flag(world, babies[0].0, actor_flags::BABY), "{identifier}");
        assert_eq!(babies[0].1, GROUND, "{identifier}");
    }
}

/// `interact`, `is_sheared` of the bogged: shears cut two mushrooms off it
/// once, wear by one and mark it sheared; a sheared bogged gives nothing.
#[test]
fn a_bogged_is_sheared_once_for_two_mushrooms() {
    let mut a = floor(136, Difficulty::Normal, GameMode::Survival);
    let bogged = a.adult(BOGGED, GROUND);
    let shears = world_stack(a.world(), "minecraft:shears", 1).unwrap();
    hold_item(&mut a, shears);
    a.move_player(GROUND + DVec3::X * 2.0);
    assert!(!flag(a.world(), bogged, actor_flags::SHEARED));
    interact(&mut a, bogged);
    let drops = take_drops(&mut a);
    assert_eq!(drops.len(), 2, "{drops:?}");
    assert!(
        drops
            .iter()
            .all(|item| item == "minecraft:brown_mushroom" || item == "minecraft:red_mushroom"),
        "{drops:?}"
    );
    assert!(flag(a.world(), bogged, actor_flags::SHEARED));
    let wear = |a: &mut Arena| crate::item::enchant::durability_damage(&held_item(a));
    assert_eq!(wear(&mut a), 1);
    a.ticks(1);
    interact(&mut a, bogged);
    assert_eq!(take_drops(&mut a), Vec::<String>::new());
    assert_eq!(wear(&mut a), 1, "a sheared bogged does not wear the shears");
}

/// `behavior.pickup_items`, `behavior.equip_item`, `equip_item`,
/// `shareables`: a mob allowed to pick items up takes the iron sword beside
/// it into its hand and drops the wooden sword it held.
#[test]
fn mobs_swap_a_wooden_sword_for_an_iron_one() {
    for identifier in [SKELETON, STRAY, BOGGED, PARCHED, DROWNED] {
        let mut a = floor(137, Difficulty::Easy, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        settle(&mut a, mob);
        let world = a.world();
        let wooden = world_stack(world, "minecraft:wooden_sword", 1).unwrap();
        let iron = world_stack(world, "minecraft:iron_sword", 1).unwrap();
        let mut gear = MobEquipment::default();
        gear.set(GearSlot::Mainhand, wooden, false);
        world.entity_mut(mob).insert((gear, CanPickUpLoot(true)));
        let item =
            crate::entity::spawn_item_drop(world, GROUND + DVec3::X * 0.8, iron, None).unwrap();
        let held = |a: &mut Arena| {
            let gear = a.world().get::<MobEquipment>(mob).unwrap();
            gear.get(GearSlot::Mainhand).item_id().to_owned()
        };
        let equipped = (0..300).any(|_| {
            a.ticks(1);
            held(&mut a) == "minecraft:iron_sword"
        });
        assert!(equipped, "{identifier} holds {}", held(&mut a));
        let world = a.world();
        assert!(world.get_entity(item).is_err(), "{identifier}: item left");
        assert!(world.get::<Persistent>(mob).is_some(), "{identifier}");
        let drops = take_drops(&mut a);
        assert!(
            drops.iter().any(|item| item == "minecraft:wooden_sword"),
            "{identifier}: {drops:?}"
        );
    }
}

/// The name an actor's viewers play its ambient sounds by.
fn ambient_sound(world: &World, mob: Entity) -> String {
    match world
        .get::<EntityMetadata>(mob)
        .unwrap()
        .get(ids::AMBIENT_SOUND_EVENT_NAME)
    {
        Some(DataItemEntryPayload::DataItemStringPayload(name)) => name.value.to_string(),
        other => panic!("ambient sound {other:?}"),
    }
}

/// A drowned sounds different with its head under water, from as many ticks
/// after its summon on as on BDS 1.26.51; water at its feet changes nothing
/// (`testdata/bds-1.26.51-drowned-ambient.json`).
#[test]
fn a_drowned_under_water_changes_its_sound_when_bds_does() {
    #[derive(serde::Deserialize)]
    struct Fixture {
        rows: Vec<Row>,
    }
    #[derive(serde::Deserialize)]
    struct Row {
        depth: i32,
        /// `[packet, name, tick, how many drowned]`.
        names: Vec<(String, String, u64, u32)>,
    }
    /// The drowned were summoned about this long before the capture's tick 0.
    const SUMMONED: u64 = 10;
    let fixture: Fixture =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-drowned-ambient.json")).unwrap();
    assert_eq!(fixture.rows.len(), 8);
    for row in &fixture.rows {
        let mut a = floor(138, Difficulty::Normal, GameMode::Creative);
        for y in 64..64 + row.depth {
            a.set_block(IVec3::new(0, y, 0), "minecraft:water");
        }
        let drowned = a.adult(DROWNED, GROUND);
        assert_eq!(ambient_sound(a.world(), drowned), "ambient");
        let ours = (1..=120).find(|_| {
            hold(&mut a, drowned, GROUND, 1);
            ambient_sound(a.world(), drowned) == "ambient.in.water"
        });
        let bds = row
            .names
            .iter()
            .find(|(_, name, ..)| name == "ambient.in.water")
            .map(|(_, _, tick, _)| tick + SUMMONED);
        let same = match (ours, bds) {
            (Some(ours), Some(bds)) => bds.abs_diff(ours) <= 2,
            (ours, bds) => ours == bds,
        };
        assert!(same, "{} deep: BDS {bds:?}, ours {ours:?}", row.depth);
    }
}

/// `ambient_sound_interval` with `event_names`: a cub, a pup and a kitten sound
/// different from adults.
#[test]
fn ambient_sounds_follow_their_conditions() {
    let mut a = floor(138, Difficulty::Normal, GameMode::Creative);
    for identifier in [POLAR_BEAR, WOLF, CAT, HORSE] {
        for (baby, name) in [(false, "ambient"), (true, "ambient.baby")] {
            let mob = a.spawn(identifier, GROUND + DVec3::X * 6.0, baby);
            // A foal's interval is 12 seconds, so it is told after 120 ticks.
            a.ticks(130);
            assert_eq!(
                ambient_sound(a.world(), mob),
                name,
                "{identifier}, baby {baby}"
            );
            a.world().despawn(mob);
        }
    }
    // BDS 1.26.71 told of every young animal's voice 60 ticks after its birth.
    for identifier in [
        POLAR_BEAR,
        WOLF,
        CAT,
        "minecraft:pig",
        "minecraft:panda",
        "minecraft:chicken",
    ] {
        let mob = a.spawn(identifier, GROUND + DVec3::X * 6.0, true);
        let mut waited = 0;
        while ambient_sound(a.world(), mob) != "ambient.baby" {
            a.ticks(1);
            waited += 1;
            assert!(waited < 90, "{identifier} never");
        }
        assert!((59..=62).contains(&waited), "{identifier} after {waited}");
        a.world().despawn(mob);
    }
}

/// `timer` and `transformation` of the skeleton in powder snow: it shakes
/// there for the authored 20 seconds, then its `become_stray_event` fires and
/// it is a stray holding the skeleton's bow; one that leaves the snow first
/// stops shaking and its timer goes.
#[test]
fn a_skeleton_in_powder_snow_times_out_after_twenty_seconds() {
    for leaves in [false, true] {
        let mut a = floor(139, Difficulty::Easy, GameMode::Creative);
        let mob = a.adult(SKELETON, GROUND);
        for y in 64..66 {
            a.set_block(IVec3::new(0, y, 0), "minecraft:powder_snow");
        }
        hold(&mut a, mob, GROUND, 3);
        let timer = a.world().get::<Timer>(mob).cloned().expect("a timer");
        assert_eq!(timer.span_ticks, 400);
        assert!(flag(a.world(), mob, actor_flags::SHAKING));
        let strays = |a: &mut Arena| {
            let world = a.world();
            world
                .query::<(&MobKind, &MobEquipment)>()
                .iter(world)
                .filter(|(kind, gear)| {
                    &*kind.0.identifier == STRAY
                        && gear.get(GearSlot::Mainhand).item_id() == "minecraft:bow"
                })
                .count()
        };
        if leaves {
            for y in 64..66 {
                a.set_block(IVec3::new(0, y, 0), "minecraft:air");
            }
            hold(&mut a, mob, GROUND, 3);
            assert!(a.world().get::<Timer>(mob).is_none(), "the timer stops");
            assert!(!flag(a.world(), mob, actor_flags::SHAKING));
        }
        let now = a.world().resource::<crate::ecs::TickCounter>().current;
        hold(&mut a, mob, GROUND, timer.deadline - now - 2);
        assert_eq!(strays(&mut a), 0, "too early");
        hold(&mut a, mob, GROUND, 6);
        assert_eq!(strays(&mut a), usize::from(!leaves), "left: {leaves}");
        assert_eq!(a.world().get_entity(mob).is_ok(), leaves);
    }
}

// ----- doors, pistons, projectiles and eggs -----

/// A half of a closed oak door across the x axis, its panel on the west side
/// of the cell.
fn oak_door(upper: bool) -> u32 {
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:wooden_door")
        .unwrap();
    let mut boxes: Vec<Aabb> = Vec::new();
    let closed = ["north", "south", "east", "west"]
        .into_iter()
        .map(|direction| {
            entry
                .with_state_value(
                    entry.default_state_id,
                    "minecraft:cardinal_direction",
                    StateValue::Str(direction),
                )
                .unwrap()
        })
        .find(|&state| {
            boxes.clear();
            block_collision_boxes(state, &mut boxes);
            boxes[0].max.x <= 0.5
        })
        .unwrap();
    entry
        .with_state_value(closed, "upper_block_bit", StateValue::Byte(u8::from(upper)))
        .unwrap()
}

/// The lower and upper half of [`oak_door`].
pub(super) fn oak_door_halves() -> (u32, u32) {
    (oak_door(false), oak_door(true))
}

/// `annotation.break_door` of the drowned (one spawn in ten): on Hard one
/// that hunts a player behind a closed oak door breaks it, no faster than the
/// twelve seconds a break takes, and walks through; one that did not draw the
/// annotation leaves the door alone.
#[test]
fn a_door_breaking_drowned_breaks_an_oak_door_on_hard() {
    const DOOR: IVec3 = IVec3::new(3, 64, 0);
    let stone = block("minecraft:stone");
    let (lower, upper) = (oak_door(false), oak_door(true));
    for breaker in [true, false] {
        let mut a = arena(140, Difficulty::Hard, GameMode::Survival, move |pos| {
            if pos.x != DOOR.x || !(64..=66).contains(&pos.y) {
                return None;
            }
            Some(match (pos.z, pos.y) {
                (0, 64) => lower,
                (0, 65) => upper,
                _ => stone,
            })
        });
        tough_player(&mut a);
        a.move_player(GROUND + DVec3::X * 8.0);
        let mob = (0..400)
            .find_map(|_| {
                let mob = a.adult(DROWNED, GROUND);
                let world = a.world();
                let wanted = world.get::<BreakDoorConfig>(mob).is_some() == breaker
                    && world.get::<RangedAttackGoal>(mob).is_none();
                if !wanted {
                    world.despawn(mob);
                }
                wanted.then_some(mob)
            })
            .expect("a melee drowned");
        let player = a.player;
        combat::hurt_mob(
            a.world(),
            mob,
            hit(1.0, ActorDamageCause::EntityAttack, Some(player)),
        );
        let mut broken = None;
        let mut east = f64::MIN;
        for tick in 1..=900u64 {
            a.ticks(1);
            east = east.max(a.feet(mob).x);
            if broken.is_none() && a.world().block_at(DOOR) != Some(lower) {
                broken = Some(tick);
            }
        }
        if breaker {
            let broken = broken.expect("the door breaks");
            assert!(broken > 240, "broken after {broken} ticks");
            assert!(east > 4.0, "it stays behind the broken door: {east}");
        } else {
            assert_eq!(broken, None, "no annotation");
            assert!(east < 3.0, "it passed the door: {east}");
        }
    }
}

/// The x position of `actor` before and after each move a piston at
/// (1, 64, 0) facing east makes it do, once a redstone block powers it.
pub(super) fn piston_moves(a: &mut Arena, piston: &str, actor: Entity) -> Vec<f64> {
    power_piston(a, piston);
    let mut moves = vec![a.feet(actor).x];
    for _ in 0..12 {
        a.ticks(1);
        let x = a.feet(actor).x;
        if (x - moves.last().unwrap()).abs() > 1e-9 {
            moves.push(x);
        }
    }
    moves
}

/// Place a piston at (1, 64, 0) facing east and power it.
pub(super) fn power_piston(a: &mut Arena, piston: &str) {
    let entry = BlockRegistry::vanilla().get_by_name(piston).unwrap();
    // `facing_direction` 4 extends east, as in the measured circuits.
    let facing_east = entry
        .with_state_value(
            entry.default_state_id,
            "facing_direction",
            StateValue::Int(4),
        )
        .unwrap();
    set_block(a.world(), IVec3::new(1, 64, 0), facing_east, false);
    a.ticks(4);
    let power = block("minecraft:redstone_block");
    set_block(a.world(), IVec3::new(0, 64, 0), power, false);
}

pub(super) fn assert_moves(name: &str, ours: &[f64], expected: &[f64], tolerance: f64) {
    assert!(
        ours.len() == expected.len()
            && ours
                .iter()
                .zip(expected)
                .all(|(ours, expected)| (ours - expected).abs() < tolerance),
        "{name}: moved through {ours:?}, expected {expected:?}"
    );
}

/// `pushable_by_block`: a piston pushes the pig in front of it exactly as it
/// pushed BDS's (`front_pig` of `pistons_entities.json`).
#[test]
fn a_piston_pushes_a_pig_like_bds() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/pistons/pistons_entities.json"
    ))
    .unwrap();
    let mut compared = 0;
    for row in fixture["rows"].as_array().unwrap() {
        if row[0][0] != "front_pig" {
            continue;
        }
        let piston = format!("minecraft:{}", row[0][1].as_str().unwrap());
        // `actors`: `[tick, [[id, type, dx, dy, dz, ...]]]`.
        let bds: Vec<f64> = row[5]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry[1][0][2].as_f64())
            .collect();
        assert_eq!(bds.len(), 3, "{piston}: BDS moved the pig twice");
        let mut a = floor(141, Difficulty::Normal, GameMode::Creative);
        let pig = still(&mut a, PIG, DVec3::new(bds[0], SURFACE, 0.5));
        let ours = piston_moves(&mut a, &piston, pig);
        assert_moves(&piston, &ours, &bds, 1e-3);
        compared += 1;
    }
    assert_eq!(compared, 2, "the piston and the sticky piston");
}

/// `pushable_by_block`: a piston extending at each mob (and at primed TNT)
/// pushes its box ahead of the head: to half a block in the move's first
/// tick, a whole one in its second, the rule BDS moved its pig, armour stand
/// and item by.
#[test]
fn a_piston_pushes_every_pushable_mob_ahead_of_its_head() {
    for identifier in [
        BOGGED,
        DROWNED,
        "minecraft:endermite",
        "minecraft:hoglin",
        "minecraft:husk",
        MAGMA_CUBE,
        PARCHED,
        "minecraft:piglin",
        "minecraft:piglin_brute",
        SILVERFISH,
        SKELETON,
        SLIME,
        STRAY,
        "minecraft:wither_skeleton",
        "minecraft:zoglin",
        "minecraft:zombie",
        "minecraft:zombie_pigman",
        "minecraft:zombie_villager_v2",
        "minecraft:chicken",
        COW,
        "minecraft:mooshroom",
        PIG,
        POLAR_BEAR,
        "minecraft:sheep",
        IRON_GOLEM,
        BLAZE,
        "minecraft:rabbit",
        "minecraft:goat",
        "minecraft:armadillo",
        "minecraft:fox",
        "minecraft:panda",
        "minecraft:sniffer",
        STRIDER,
        CAMEL,
        CAMEL_HUSK,
        "minecraft:llama",
        "minecraft:trader_llama",
        "minecraft:copper_golem",
        "minecraft:sulfur_cube",
        "minecraft:cod",
        "minecraft:salmon",
        "minecraft:tropicalfish",
        "minecraft:pufferfish",
        "minecraft:tadpole",
        "minecraft:squid",
        "minecraft:glow_squid",
        "minecraft:dolphin",
        "minecraft:axolotl",
        "minecraft:turtle",
        "minecraft:frog",
        "minecraft:guardian",
        "minecraft:elder_guardian",
        "minecraft:nautilus",
        "minecraft:zombie_nautilus",
        WOLF,
        CAT,
        OCELOT,
        SNOW_GOLEM,
        GHAST,
        "minecraft:spider",
        "minecraft:cave_spider",
        "minecraft:creeper",
        "minecraft:enderman",
        "minecraft:witch",
        "minecraft:vindicator",
        "minecraft:pillager",
        "minecraft:ravager",
        "minecraft:evocation_illager",
        VILLAGER,
        WANDERING_TRADER,
        BEE,
        PHANTOM,
        ALLAY,
        WARDEN,
        PARROT,
        HAPPY_GHAST,
        "minecraft:wither",
        BREEZE,
        "minecraft:creaking",
        TNT,
        ENDER_CRYSTAL,
        "minecraft:boat",
        "minecraft:minecart",
        "minecraft:tnt_minecart",
        "minecraft:command_block_minecart",
        "minecraft:chest_minecart",
        "minecraft:hopper_minecart",
        "minecraft:chest_boat",
        "minecraft:armor_stand",
    ] {
        let mut a = floor(142, Difficulty::Normal, GameMode::Creative);
        let mob = still(&mut a, identifier, DVec3::new(8.5, SURFACE, 0.5));
        let world = a.world();
        // No snow in the piston's way, and no kittens beside it.
        world
            .entity_mut(mob)
            .remove::<(TrailConfig, SpawnEntityConfig, SpawnEntityTimers)>();
        assert!(
            world.get::<Pushable>(mob).is_some_and(|p| p.by_block),
            "{identifier} has the component"
        );
        let half = body(world, mob).width / 2.0;
        // Its west side just in front of the piston.
        let start = 2.05 + half;
        world.get_mut::<Position>(mob).unwrap().0.x = start;
        let ours = piston_moves(&mut a, "minecraft:piston", mob);
        assert_moves(identifier, &ours, &[start, 2.5 + half, 3.0 + half], 1e-6);
    }
}

/// The native summon's actor data of the keys that carry an actor's
/// collision box and scale.
fn native_box(bytes: &[u8]) -> Vec<jolyne::valentine::types::DataItemEntry> {
    let entries: Vec<_> = native(bytes)
        .actor_data
        .data
        .into_iter()
        .filter(|entry| {
            [ids::RESERVED_038, ids::RESERVED_053, ids::RESERVED_054].contains(&entry.id)
        })
        .collect();
    assert_eq!(entries.len(), 3);
    entries
}

/// `collision_box` of the splash potion and primed TNT: their viewers get the
/// box BDS sends in its summons' `AddActor`; the TNT's is its physics box.
#[test]
fn splash_potion_and_tnt_boxes_match_the_native_summons() {
    for (identifier, bytes) in [
        (
            SPLASH_POTION,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/splash_potion.bin"
            )[..],
        ),
        (
            TNT,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/tnt.bin"
            )[..],
        ),
    ] {
        let mut a = floor(143, Difficulty::Normal, GameMode::Creative);
        let actor = still(&mut a, identifier, GROUND);
        let world = a.world();
        let metadata = world.get::<EntityMetadata>(actor).unwrap();
        for entry in native_box(bytes) {
            assert_eq!(
                metadata.get(entry.id),
                Some(&entry.payload),
                "{identifier}: actor data {}",
                entry.id
            );
        }
        if identifier == TNT {
            let size = body(world, actor);
            assert!((size.width - 0.98).abs() < 1e-6 && (size.height - 0.98).abs() < 1e-6);
        }
    }
}

/// `physics`, `collision_box` of the projectiles and primed TNT: gravity and
/// collision are replicated, and dropped from six blocks up the trident
/// sticks in the floor, the splash potion breaks on it and the TNT lands and
/// stays on it.
#[test]
fn dropped_projectiles_and_tnt_meet_the_floor() {
    for identifier in [THROWN_TRIDENT, SPLASH_POTION, TNT] {
        let mut a = floor(144, Difficulty::Normal, GameMode::Creative);
        let actor = still(&mut a, identifier, GROUND + DVec3::Y * 6.0);
        let world = a.world();
        for index in [actor_flags::HAS_GRAVITY, actor_flags::HAS_COLLISION] {
            assert!(flag(world, actor, index), "{identifier}: flag {index}");
        }
        let mut lowest = a.feet(actor).y;
        // Shorter than the TNT's fuse.
        for _ in 0..60 {
            a.ticks(1);
            let Some(position) = a.world().get::<Position>(actor) else {
                break;
            };
            assert!(
                position.0.y <= lowest + 1e-9 && position.0.y > SURFACE - 1e-6,
                "{identifier} at {} after {lowest}",
                position.0.y
            );
            lowest = position.0.y;
        }
        let world = a.world();
        if identifier == SPLASH_POTION {
            assert!(world.get_entity(actor).is_err(), "the potion breaks");
            continue;
        }
        assert!(
            (lowest - SURFACE).abs() < 1e-3,
            "{identifier} rests at {lowest}"
        );
        if identifier == THROWN_TRIDENT {
            assert!(world.get::<Stuck>(actor).is_some(), "the trident sticks");
            let shown = |key| match world.get::<EntityMetadata>(actor).unwrap().get(key) {
                Some(DataItemEntryPayload::DataItemFloatPayload(size)) => size.value,
                other => panic!("box {other:?}"),
            };
            assert_eq!(
                (shown(ids::RESERVED_053), shown(ids::RESERVED_054)),
                (0.25, 0.35)
            );
        }
    }
}

/// `conditional_bandwidth_optimization`: a viewer 44 blocks from a steadily
/// moving actor gets one position update in every `44 / 80` of the actor's
/// maximum dropped ticks (10 by default, 7 for the trident, 5 for the thrown
/// bottles and TNT), rounded down, and each update names that number. The
/// nautiluses have no such component (0): they are sent every tick. The
/// rule is replayed against BDS cows, eggs, snowballs, arrows and orbs in
/// `net::bds_replication`.
#[test]
fn far_viewers_get_each_actors_moves_at_its_own_cadence() {
    for (identifier, dropped) in [
        ("minecraft:chicken", 5),
        (POLAR_BEAR, 5),
        (WOLF, 5),
        (CAT, 5),
        (OCELOT, 5),
        ("minecraft:fox", 5),
        ("minecraft:panda", 5),
        ("minecraft:sniffer", 5),
        ("minecraft:copper_golem", 5),
        ("minecraft:sulfur_cube", 5),
        (DROWNED, 5),
        (SKELETON, 5),
        (STRAY, 5),
        (BOGGED, 5),
        (PARCHED, 5),
        (SLIME, 5),
        (MAGMA_CUBE, 5),
        (VEX, 5),
        (BAT, 5),
        (BEE, 5),
        (ALLAY, 5),
        (PARROT, 5),
        (HAPPY_GHAST, 5),
        (PHANTOM, 5),
        (SILVERFISH, 5),
        (SNOW_GOLEM, 5),
        (IRON_GOLEM, 5),
        (BLAZE, 5),
        (GHAST, 5),
        (VILLAGER, 5),
        (WANDERING_TRADER, 5),
        ("minecraft:wither", 5),
        (BREEZE, 5),
        (BREEZE_WIND_CHARGE, 3),
        ("minecraft:dolphin", 5),
        ("minecraft:turtle", 5),
        ("minecraft:guardian", 5),
        ("minecraft:elder_guardian", 5),
        ("minecraft:nautilus", 0),
        ("minecraft:zombie_nautilus", 0),
        (HORSE, 5),
        (DONKEY, 5),
        (MULE, 5),
        (ZOMBIE_HORSE, 5),
        (SKELETON_HORSE, 5),
        (THROWN_TRIDENT, 3),
        (SMALL_FIREBALL, 3),
        (FIREBALL, 3),
        (WITHER_SKULL, 3),
        (WITHER_SKULL_DANGEROUS, 3),
        (SHULKER_BULLET, 3),
        (ENDER_CRYSTAL, 5),
        (DRAGON_FIREBALL, 3),
        (SPLASH_POTION, 2),
        ("minecraft:xp_bottle", 2),
        ("minecraft:llama_spit", 3),
        ("minecraft:wind_charge_projectile", 3),
        (TNT, 2),
    ] {
        let mut a = arena_of(145, Difficulty::Normal, GameMode::Creative, 2, |_| None);
        a.move_player(DVec3::new(-20.5, SURFACE, 0.5));
        let base = DVec3::new(23.5, SURFACE, 0.5);
        let actor = still(&mut a, identifier, base);
        // The nautiluses despawn past 40 blocks.
        a.world().entity_mut(actor).insert(Persistent);
        // A projectile would break on the floor.
        let lift = if a.world().get::<PhysicsBody>(actor).is_some() {
            0.0
        } else {
            2.0
        };
        let id = a.world().get::<RuntimeId>(actor).unwrap().0 as u64;
        let mut updates = Vec::new();
        for tick in 0..60u32 {
            let world = a.world();
            world.get_mut::<Position>(actor).unwrap().0 =
                base + DVec3::new(0.0, lift, 0.05 * f64::from(tick));
            world.get_mut::<Velocity>(actor).unwrap().0 = DVec3::ZERO;
            a.packets();
            a.ticks(1);
            updates.extend(a.packets().into_iter().filter_map(|packet| match packet {
                McpePacketData::MoveActorDeltaPacket(delta)
                    if delta.move_data.actor_runtime_id.actor_runtime_id == id =>
                {
                    Some((tick, delta.move_data.ticks))
                }
                _ => None,
            }));
        }
        // The first updates also carry the spawn's change of ground contact.
        updates.retain(|(tick, _)| *tick >= 10);
        assert!(updates.len() >= 8, "{identifier}: {updates:?}");
        assert!(
            updates
                .windows(2)
                .all(|pair| pair[1].0 - pair[0].0 == dropped.max(1)),
            "{identifier}: updates at {updates:?}, expected {dropped} dropped"
        );
        assert!(
            updates
                .iter()
                .all(|(_, ticks)| *ticks == u64::from(dropped)),
            "{identifier}: {updates:?}"
        );
    }
}

/// Every spawn egg whose mob the server can spawn, apart from the cow, pig,
/// chicken and zombie (replayed against BDS in `item_use::bucket_tests`) and the
/// sheep: used on
/// the top of a grass block it spawns its mob standing there, tells the player
/// and uses one egg.
#[test]
fn spawn_eggs_spawn_their_mob_on_the_clicked_block() {
    for name in [
        "allay",
        "bat",
        "bee",
        "blaze",
        "bogged",
        "breeze",
        "camel",
        "camel_husk",
        "cat",
        "cave_spider",
        "creaking",
        "copper_golem",
        "creeper",
        "donkey",
        "drowned",
        "ender_dragon",
        "enderman",
        "endermite",
        "evoker",
        "ghast",
        "happy_ghast",
        "hoglin",
        "horse",
        "husk",
        "iron_golem",
        "llama",
        "magma_cube",
        "mooshroom",
        "mule",
        "npc",
        "parched",
        "parrot",
        "phantom",
        "pillager",
        "piglin",
        "piglin_brute",
        "polar_bear",
        "ravager",
        "shulker",
        "silverfish",
        "skeleton",
        "skeleton_horse",
        "slime",
        "snow_golem",
        "spider",
        "stray",
        "trader_llama",
        "vex",
        "villager",
        "vindicator",
        "wandering_trader",
        "warden",
        "witch",
        "wither",
        "wither_skeleton",
        "wolf",
        "zoglin",
        "zombie_horse",
        "zombie_pigman",
        "zombie_villager",
    ] {
        let mut a = floor(146, Difficulty::Easy, GameMode::Survival);
        a.move_player(DVec3::new(5.5, SURFACE, 5.5));
        let egg = world_stack(a.world(), &format!("minecraft:{name}_spawn_egg"), 2).unwrap();
        let id = i16::try_from(egg.item().unwrap().network_id()).unwrap();
        hold_item(&mut a, egg);
        a.ticks(1);
        a.packets();
        let click = jolyne::valentine::ItemUseInventoryTransaction {
            position: BlockPos { x: 7, y: 63, z: 8 },
            face: 1,
            slot: 0,
            item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
                id,
                stacksize: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        let player = a.player;
        a.world()
            .resource_mut::<BlockPacketQueue>()
            .0
            .push((player, BlockAction::BlockClick(click)));
        a.ticks(1);
        let world = a.world();
        let mut spawned: Vec<(String, DVec3)> = world
            .query::<(&MobKind, &Position)>()
            .iter(world)
            .map(|(kind, position)| (kind.0.identifier.to_string(), position.0))
            .collect();
        if name == "wandering_trader" {
            // The two it brings (`super::wanderer`).
            spawned.retain(|(identifier, _)| identifier != "minecraft:trader_llama");
        }
        // Both villagers name the actor BDS spawns as a `_v2`.
        let actor = match name {
            "villager" | "zombie_villager" => format!("minecraft:{name}_v2"),
            "evoker" => "minecraft:evocation_illager".to_owned(),
            _ => format!("minecraft:{name}"),
        };
        assert_eq!(spawned.len(), 1, "{name}: {spawned:?}");
        assert_eq!(spawned[0].0, actor);
        let feet = spawned[0].1;
        // By day an enderman may teleport away in the tick it appears in.
        assert!(
            name == "enderman" || (feet - DVec3::new(7.5, SURFACE, 8.5)).abs().max_element() < 0.1,
            "{name} at {feet}"
        );
        assert_eq!(held_item(&mut a).count, 1, "{name}: one egg used");
        let told = a
            .packets()
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::PlayerSpawnedMob)
            })
            .count();
        assert_eq!(told, 1, "{name}: the player is told");
    }
}

/// `minecraft:spawn_egg`, the old egg `/give` still hands out, names no mob: used on
/// a block it spawns nothing and is kept.
#[test]
fn the_old_spawn_egg_spawns_nothing() {
    let mut a = floor(146, Difficulty::Easy, GameMode::Survival);
    a.move_player(DVec3::new(5.5, SURFACE, 5.5));
    let egg = world_stack(a.world(), "minecraft:spawn_egg", 2).unwrap();
    let id = i16::try_from(egg.item().unwrap().network_id()).unwrap();
    hold_item(&mut a, egg);
    a.ticks(1);
    let click = jolyne::valentine::ItemUseInventoryTransaction {
        position: BlockPos { x: 7, y: 63, z: 8 },
        face: 1,
        slot: 0,
        item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
            id,
            stacksize: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let player = a.player;
    a.world()
        .resource_mut::<BlockPacketQueue>()
        .0
        .push((player, BlockAction::BlockClick(click)));
    a.ticks(1);
    let world = a.world();
    assert_eq!(world.query::<&MobKind>().iter(world).count(), 0);
    assert_eq!(held_item(&mut a).count, 2);
}
