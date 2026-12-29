//! The bee and the phantom, and the flying they share with every other mob
//! that carries its components: their native `AddActor`s, hovering, flying
//! around walls, landing, seeking flowers and the hive, sheltering, pollinating,
//! stinging, circling, diving, and the phantoms sent to players who do not
//! sleep. What bees do to their hive is tested in `server::game::utility`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};

use super::drowned::pool;
use super::facets::{Arena, SURFACE, arena, arena_of, block, floor};
use super::golems::set_biome;
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{
    EffectType, Effects, GameMode, Health, PhysicsBody, Position, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{
    AirNavigation, FloatWanderGoal, GoHomeGoal, GrowsCrop, Home, MoveToBlockGoal, RandomFlyGoal,
    RandomHoverGoal, SelfEvent,
};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::mob::*;
use crate::entity::spawning::insomnia::{InsomniaClock, TimeSinceRest};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::entity::xp_orb::XpOrb;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::weather::WeatherLevels;

const BEE: &str = "minecraft:bee";
const PHANTOM: &str = "minecraft:phantom";
const CAT: &str = "minecraft:cat";
const MORNING: i64 = 1_000;
/// Two blocks over the floor, away from the player at (12.5, 12.5).
const ALOFT: DVec3 = DVec3::new(0.5, SURFACE + 2.0, 0.5);

/// A bee in a morning meadow that looks for no flowers. The ground is thicker
/// than a bee looks for places down: it would try to reach the air below.
fn idle_bee(seed: u64, build: impl Fn(IVec3) -> Option<u32>) -> (Arena, Entity) {
    let stone = block("minecraft:stone");
    let mut a = arena(seed, Difficulty::Normal, GameMode::Creative, |pos| {
        build(pos).or_else(|| (pos.y < 63).then_some(stone))
    });
    crate::world::clock::set_time(a.world(), MORNING);
    set_biome(&mut a, "minecraft:plains");
    let bee = a.adult(BEE, ALOFT);
    a.world().entity_mut(bee).remove::<MoveToBlockGoal>();
    (a, bee)
}

fn fire(a: &mut Arena, mob: Entity, event: &str) {
    fire_named(a.world(), mob, &SelfEvent(event.into()), None, "test");
}

fn inside_blocks(a: &mut Arena, mob: Entity) -> bool {
    let feet = a.feet(mob);
    let world = a.world();
    let body = *world.get::<PhysicsBody>(mob).unwrap();
    collides_with_blocks(world, Aabb::from_feet(feet, body.width, body.height))
}

fn has_nectar(world: &World, bee: Entity) -> bool {
    let properties = world.get::<ActorProperties>(bee).unwrap();
    properties.named_values().any(|(name, value)| {
        name == "minecraft:has_nectar" && matches!(value, NamedPropertyValue::Bool(true))
    })
}

/// Tick until `done`, at most `ticks` times; whether it was.
fn until(a: &mut Arena, ticks: u32, mut done: impl FnMut(&mut Arena) -> bool) -> bool {
    (0..ticks).any(|_| {
        a.ticks(1);
        done(a)
    })
}

/// Every flag, attribute, property and actor data entry of the two summons is
/// BDS's: the bee has gravity and no fall damage, neither walks, and only the
/// bee is marked as a flyer.
#[test]
fn bee_and_phantom_add_actors_match_the_native_summons() {
    for (identifier, bytes) in [
        (
            BEE,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/bee.bin"
            )[..],
        ),
        (
            PHANTOM,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/phantom.bin"
            )[..],
        ),
    ] {
        let native = native(bytes);
        let mut a = floor(401, Difficulty::Easy, GameMode::Creative);
        let feet = DVec3::new(
            f64::from(native.position.x),
            f64::from(native.position.y),
            f64::from(native.position.z),
        );
        let mob = a.adult(identifier, feet);
        assert_add_actor_matches(a.world(), identifier, mob, &native);
    }
}

/// `navigation.hover`, `movement.hover`, `flying_speed`, `behavior.random_hover`,
/// `physics`: a bee with nothing to do flies about, one to four blocks over the
/// ground, never through a block, and stays up although it has gravity.
#[test]
fn an_idle_bee_hovers_close_above_the_ground() {
    let (mut a, bee) = idle_bee(402, |_| None);
    let mut flown = 0.0;
    let mut last = a.feet(bee);
    for tick in 0..600 {
        a.ticks(1);
        let feet = a.feet(bee);
        flown += feet.distance(last);
        last = feet;
        let height = feet.y - SURFACE;
        // It overshoots the cell it drops or climbs to by up to a block.
        assert!((0.0..7.0).contains(&height), "tick {tick}: {height} up");
        assert!(!inside_blocks(&mut a, bee), "tick {tick}: in a block");
    }
    assert!(flown > 20.0, "it flew {flown} blocks");
    a.world().entity_mut(bee).remove::<RandomHoverGoal>();
    a.ticks(300);
    let rest = a.feet(bee);
    a.ticks(60);
    assert!(a.feet(bee).distance(rest) < 0.05, "it hangs in the air");
}

/// `navigation.hover`, `behavior.tempt`: a bee behind a wall finds a way over
/// or around it to a player holding a flower.
#[test]
fn a_bee_flies_around_a_wall_to_a_flower() {
    let stone = block("minecraft:stone");
    let (mut a, bee) = idle_bee(403, |pos| {
        (pos.x == 8 && (-3..=3).contains(&pos.z) && (64..=67).contains(&pos.y)).then_some(stone)
    });
    a.world().entity_mut(bee).remove::<RandomHoverGoal>();
    a.world().get_mut::<Position>(bee).unwrap().0 = DVec3::new(5.5, SURFACE + 1.0, 0.5);
    a.move_player(DVec3::new(12.5, SURFACE, 0.5));
    a.ticks(40);
    assert!(a.feet(bee).x < 8.0, "nothing draws it yet");
    a.hold("minecraft:dandelion", 1);
    let there = until(&mut a, 400, |a| a.feet(bee).x > 9.5);
    assert!(there, "it is at {}", a.feet(bee));
}

/// `navigation.fly`, `behavior.random_fly`: with the parrot's components a mob
/// flies from place to place and comes down on each.
#[test]
fn a_flying_mob_lands_where_it_goes() {
    let (mut a, bee) = idle_bee(404, |_| None);
    let goal = {
        let world = a.world();
        let hover = *world.get::<RandomHoverGoal>(bee).unwrap();
        RandomFlyGoal {
            priority: hover.priority,
            controls: hover.controls,
            speed_multiplier: 1.0,
            xz_dist: 8,
            y_dist: 2,
            y_offset: 0,
            can_land_on_trees: true,
        }
    };
    a.world()
        .entity_mut(bee)
        .remove::<RandomHoverGoal>()
        .insert((goal, AirNavigation::Fly));
    // The goals are read when the composition changes.
    fire(&mut a, bee, "find_hive_event");
    a.ticks(2);
    a.world().entity_mut(bee).remove::<MoveToBlockGoal>();
    let start = a.feet(bee);
    let mut landed = std::collections::BTreeSet::new();
    for _ in 0..2_400 {
        a.ticks(1);
        let feet = a.feet(bee);
        if feet.y - SURFACE < 0.01 {
            landed.insert((feet.x.floor() as i32, feet.z.floor() as i32));
        }
    }
    assert!(landed.len() > 3, "from {start} it landed at {landed:?}");
}

/// `behavior.move_to_block`, `can_fly`: a bee finds a flower, stays at it and
/// has nectar, with which it wants home (`behavior.go_home`) and can grow ten
/// crops (`grows_crop`). A waterlogged flower does not count.
#[test]
fn a_bee_takes_nectar_from_a_flower() {
    let flower = block("minecraft:dandelion");
    let mut a = arena(405, Difficulty::Normal, GameMode::Creative, |pos| {
        (pos.y == 64 && pos.x.abs() == 3 && pos.z.abs() <= 3).then_some(flower)
    });
    crate::world::clock::set_time(a.world(), MORNING);
    set_biome(&mut a, "minecraft:plains");
    let bee = a.adult(BEE, ALOFT);
    a.ticks(1);
    let world = a.world();
    assert!(!has_nectar(world, bee) && world.get::<GoHomeGoal>(bee).is_none());
    let found = until(&mut a, 2_000, |a| has_nectar(a.world(), bee));
    assert!(found, "it is at {}", a.feet(bee));
    a.ticks(2);
    let world = a.world();
    assert!(world.get::<GoHomeGoal>(bee).is_some());
    assert_eq!(
        world.get::<GrowsCrop>(bee).map(|crop| crop.charges),
        Some(10)
    );
}

/// `grows_crop`: a bee with pollen has ten stages to give, one at a time and
/// never two in a row to one plant (BDS 1.26.71: over one wheat it grew one
/// stage, over two in turn ten, over fourteen ten).
#[test]
fn a_bee_with_pollen_grows_the_wheat_below() {
    let (mut a, bee) = idle_bee(406, |_| None);
    let plants = [IVec3::new(0, 64, 0), IVec3::new(2, 64, 0)];
    for plant in plants {
        a.set_block(plant - IVec3::Y, "minecraft:farmland");
        a.set_block(plant, "minecraft:wheat");
    }
    a.world().entity_mut(bee).remove::<MobBrain>();
    a.world().get_mut::<Position>(bee).unwrap().0 = DVec3::new(8.5, 66.0, 8.5);
    fire(&mut a, bee, "collected_nectar");
    a.ticks(2);
    a.world().get_mut::<GrowsCrop>(bee).unwrap().chance = 1.0;
    let growth = |a: &mut Arena, plant| {
        let world = a.world();
        let state = world.block_at(plant).unwrap();
        let wheat = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        wheat.state_value(state, "growth").unwrap()
    };
    let over = |a: &mut Arena, plant: IVec3| {
        let feet = plant.as_dvec3() + DVec3::new(0.5, 1.2, 0.5);
        a.world().get_mut::<Position>(bee).unwrap().0 = feet;
        a.ticks(5);
    };
    for stage in 1..=5 {
        for plant in plants {
            over(&mut a, plant);
            assert_eq!(growth(&mut a, plant), StateValue::Int(stage));
        }
    }
    over(&mut a, plants[0]);
    assert_eq!(growth(&mut a, plants[0]), StateValue::Int(5));
    assert_eq!(a.world().get::<GrowsCrop>(bee).unwrap().charges, 0);
}

/// `environment_sensor` with `weather`: by day under a clear sky a bee stays
/// out; at night or in the rain it wants home, and out again after it.
#[test]
fn a_bee_seeks_shelter_at_night_and_in_the_rain() {
    let wants_home = |a: &mut Arena, bee| {
        a.ticks(3);
        a.world().get::<GoHomeGoal>(bee).is_some()
    };
    for rain in [false, true] {
        let (mut a, bee) = idle_bee(407, |_| None);
        assert!(!wants_home(&mut a, bee), "a fine morning");
        let world = a.world();
        let now = world.resource::<crate::ecs::TickCounter>().current;
        if rain {
            world.insert_resource(WeatherLevels::holding(now, 1.0, 0.0));
        } else {
            crate::world::clock::set_time(world, 18_000);
        }
        // It is where it spawned, so arriving there may come at once: what it
        // does then is look for a hive.
        a.world().get_mut::<Home>(bee).unwrap().0 += DVec3::new(9.0, 0.0, 0.0);
        assert!(wants_home(&mut a, bee), "rain: {rain}");
    }
}

/// `home`: a bee keeps to the 22 blocks around its hive, and comes back from
/// farther away (`behavior.move_towards_home_restriction`); without a hive
/// where its home is it does not.
#[test]
fn a_bee_comes_back_to_the_neighbourhood_of_its_hive() {
    for (hive, returns) in [("minecraft:bee_nest", true), ("minecraft:stone", false)] {
        let mut a = arena_of(408, Difficulty::Normal, GameMode::Creative, 2, |_| None);
        crate::world::clock::set_time(a.world(), MORNING);
        set_biome(&mut a, "minecraft:plains");
        a.move_player(DVec3::new(0.5, SURFACE, 30.5));
        let bee = a.adult(BEE, ALOFT);
        a.set_block(IVec3::new(-30, 64, 0), hive);
        a.world()
            .entity_mut(bee)
            .insert(Home(DVec3::new(-29.5, 64.0, 0.5)))
            .remove::<(MoveToBlockGoal, RandomHoverGoal)>();
        a.ticks(200);
        let away = a.feet(bee).distance(DVec3::new(-29.5, 64.0, 0.5));
        assert_eq!(away < 23.0, returns, "{hive}: {away} blocks away");
    }
}

/// The home of a mob is saved with it.
#[test]
fn a_bees_home_comes_back_with_it() {
    let (mut a, bee) = idle_bee(409, |_| None);
    let home = Home(DVec3::new(3.5, 70.0, -4.5));
    let world = a.world();
    world.entity_mut(bee).insert(home);
    let record = persistence::encode_for_tests(world, bee);
    world.despawn(bee);
    let bee = persistence::restore_mob(world, &record).unwrap();
    assert_eq!(world.get::<Home>(bee), Some(&home));
}

/// `angry`, `on_target_acquired`, `behavior.melee_box_attack`, `mark_variant`,
/// `timer`, `attack`: a disturbed bee stings a survival player once, which
/// poisons it, loses its sting and dies of it within the minute.
#[test]
fn a_bee_stings_once_and_dies() {
    let mut a = floor(410, Difficulty::Normal, GameMode::Survival);
    crate::world::clock::set_time(a.world(), MORNING);
    a.move_player(DVec3::new(4.5, SURFACE, 0.5));
    let player = a.player;
    a.world()
        .entity_mut(player)
        .insert((Health::new(10_000.0), Effects::default()));
    let bee = a.adult(BEE, ALOFT);
    fire(&mut a, bee, "hive_destroyed");
    let stung = until(&mut a, 400, |a| {
        let world = a.world();
        world.get::<Health>(player).unwrap().current < 10_000.0
    });
    assert!(stung, "the bee is at {}", a.feet(bee));
    let poisoned = |a: &mut Arena| {
        let effects = a.world().get::<Effects>(player).unwrap();
        effects.has(EffectType::POISON)
    };
    assert!(poisoned(&mut a));
    a.ticks(2);
    let world = a.world();
    let metadata = world.get::<EntityMetadata>(bee).unwrap();
    assert_eq!(appearance_id(metadata, ids::MARK_VARIANT), Some(1));
    let gone = until(&mut a, 60 * 20 + 40, |a| {
        let world = a.world();
        world.get_entity(bee).is_err() || world.get::<Dead>(bee).is_some()
    });
    assert!(gone, "a bee without its sting lives on");
}

/// `damage_sensor` with `is_block`: the thorns of a grown sweet berry bush hurt
/// a cow that moves through it and not a bee.
#[test]
fn a_bee_flies_through_a_berry_bush_unhurt() {
    let bush = BlockRegistry::vanilla()
        .get_by_name("minecraft:sweet_berry_bush")
        .unwrap();
    let grown = bush
        .with_state_value(bush.default_state_id, "growth", StateValue::Int(3))
        .unwrap();
    for (identifier, hurt) in [(BEE, false), ("minecraft:cow", true)] {
        let mut a = arena(420, Difficulty::Normal, GameMode::Creative, |pos| {
            (pos == IVec3::new(0, 64, 0)).then_some(grown)
        });
        let mob = a.adult(identifier, DVec3::new(0.5, SURFACE, 0.5));
        a.world().entity_mut(mob).remove::<MobBrain>();
        for tick in 0..30 {
            let x = 0.4 + 0.2 * f64::from(tick % 2);
            a.world().get_mut::<Position>(mob).unwrap().0 = DVec3::new(x, SURFACE, 0.5);
            a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::new(0.05, 0.0, 0.0);
            a.ticks(1);
        }
        let health = a.world().get::<Health>(mob).unwrap();
        assert_eq!(health.current < health.max, hurt, "{identifier}");
    }
}

/// `behavior.hurt_by_target`: a bee that a player hits goes for the player.
#[test]
fn a_hit_bee_turns_on_the_player() {
    let mut a = floor(416, Difficulty::Normal, GameMode::Survival);
    crate::world::clock::set_time(a.world(), MORNING);
    let bee = a.adult(BEE, ALOFT);
    a.move_player(ALOFT - DVec3::new(2.0, 2.0, 0.0));
    let player = a.player;
    combat::player_attack(a.world(), player, bee, &Default::default());
    let turned = until(&mut a, 20, |a| {
        let target = a.world().get::<AttackTarget>(bee);
        target.is_some_and(|target| target.0 == player)
    });
    assert!(turned);
}

/// `interact`, `spell_effects`: a bee takes a wither rose or an open
/// eyeblossom from a player, and it does the bee no good.
#[test]
fn a_bee_is_poisoned_by_the_flowers_that_poison() {
    for (flower, effect) in [
        ("minecraft:wither_rose", EffectType::WITHER),
        ("minecraft:open_eyeblossom", EffectType::POISON),
    ] {
        let mut a = floor(417, Difficulty::Normal, GameMode::Survival);
        let bee = a.adult(BEE, ALOFT);
        a.move_player(ALOFT - DVec3::new(2.0, 2.0, 0.0));
        a.hold(flower, 2);
        a.interact(bee);
        a.ticks(2);
        let player = a.player;
        let world = a.world();
        let sick = world.get::<Effects>(bee).is_some_and(|e| e.has(effect));
        assert!(sick, "{flower}");
        let left = crate::entity::mob::events::held_item(world, player).unwrap();
        assert_eq!(left.count, 1, "{flower} is used up");
    }
}

/// `behavior.float`: a bee sunk in water comes up again.
#[test]
fn a_bee_comes_up_from_under_water() {
    let mut a = pool(418, GameMode::Creative, false);
    let bee = a.adult(BEE, DVec3::new(11.5, 65.0, 0.5));
    a.world()
        .entity_mut(bee)
        .remove::<(RandomHoverGoal, MoveToBlockGoal, GoHomeGoal)>();
    let up = until(&mut a, 200, |a| a.feet(bee).y > 70.0);
    assert!(up, "it is at {}", a.feet(bee));
}

/// `behavior.float`: what flies by no path is pushed up in water too, though it
/// has no gravity to sink by.
#[test]
fn floating_mobs_rise_in_water() {
    for (seed, identifier) in ["minecraft:ghast", "minecraft:bat", "minecraft:happy_ghast"]
        .into_iter()
        .enumerate()
    {
        // Twenty blocks of water from the floor of the arena up.
        let water = block("minecraft:water");
        let mut a = arena(
            430 + seed as u64,
            Difficulty::Normal,
            GameMode::Creative,
            move |pos| (64..=80).contains(&pos.y).then_some(water),
        );
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let mob = a.adult(identifier, DVec3::new(0.5, 66.0, 0.5));
        a.world()
            .entity_mut(mob)
            .remove::<(FloatWanderGoal, RandomHoverGoal)>();
        let from = a.feet(mob).y;
        a.ticks(40);
        let risen = a.feet(mob).y - from;
        assert!(risen > 3.0, "{identifier} rose {risen}");
    }
}

/// `breedable`, `behavior.breed`, `offspring`, `experience_reward`,
/// `is_baby`, `behavior.follow_parent`, `ageable`: two bees fed a flower each
/// meet in the air and have a baby, which keeps to a grown bee and grows up.
#[test]
fn bees_have_a_baby_that_follows_them_and_grows_up() {
    let (mut a, one) = idle_bee(419, |_| None);
    let other = a.adult(BEE, ALOFT + DVec3::X * 4.0);
    let parents = [one, other];
    for parent in parents {
        a.world()
            .entity_mut(parent)
            .remove::<(RandomHoverGoal, MoveToBlockGoal)>();
        let feet = a.feet(parent);
        a.move_player(feet - DVec3::new(0.0, 2.0, 2.0));
        a.hold("minecraft:dandelion", 1);
        a.interact(parent);
        assert!(a.world().get::<state::InLove>(parent).is_some());
    }
    a.hold("minecraft:stone", 1);
    let born = |a: &mut Arena| {
        let world = a.world();
        let mut mobs = world.query_filtered::<Entity, With<MobKind>>();
        mobs.iter(world).find(|mob| !parents.contains(mob))
    };
    assert!(until(&mut a, 590, |a| born(a).is_some()), "no baby");
    let baby = born(&mut a).unwrap();
    let is_baby = |a: &mut Arena| {
        let flags = a.world().get::<ActorFlags>(baby).unwrap();
        flags.get(actor_flags::BABY).unwrap()
    };
    assert!(is_baby(&mut a));
    let world = a.world();
    let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
    assert!((1..=7).contains(&orbs), "{orbs}");

    a.world()
        .entity_mut(baby)
        .remove::<(RandomHoverGoal, MoveToBlockGoal)>();
    let parent = a.feet(one);
    a.world().get_mut::<Position>(baby).unwrap().0 = parent + DVec3::X * 7.0;
    let gap = |a: &mut Arena| parents.map(|p| a.feet(p).distance(a.feet(baby)));
    let near = until(&mut a, 300, |a| gap(a).into_iter().any(|gap| gap < 3.5));
    assert!(near, "{:?} from its parents", gap(&mut a));

    let now = a.world().resource::<crate::ecs::TickCounter>().current;
    a.world()
        .entity_mut(baby)
        .insert(life::ageing::BabyAge::Growing { grow_tick: now + 2 });
    a.ticks(5);
    assert!(!is_baby(&mut a));
}

/// A phantom at `feet` over a survival player at (8.5, 8.5) who survives it, at
/// midnight.
fn hunted(seed: u64, feet: DVec3) -> (Arena, Entity) {
    let mut a = arena_of(seed, Difficulty::Normal, GameMode::Survival, 2, |_| None);
    a.move_player(DVec3::new(8.5, SURFACE, 8.5));
    let player = a.player;
    // No other monster joins the hunt.
    let world = a.world();
    let mut rules = world.resource_mut::<crate::world::rules::GameRules>();
    rules.do_mob_spawning = false;
    *a.world().get_mut::<Health>(player).unwrap() = Health::new(10_000.0);
    let phantom = a.adult(PHANTOM, feet);
    (a, phantom)
}

/// The ticks the player was hurt in, and the highest `mob` flew.
fn watch(a: &mut Arena, mob: Entity, ticks: usize) -> (Vec<usize>, f64) {
    let player = a.player;
    let health = |a: &mut Arena| a.world().get::<Health>(player).unwrap().current;
    let (mut hurt, mut highest, mut left) = (Vec::new(), 0.0, health(a));
    for tick in 0..ticks {
        a.ticks(1);
        let now = health(a);
        if now < left {
            hurt.push(tick);
        }
        left = now;
        highest = f64::max(highest, a.feet(mob).y);
    }
    (hurt, highest)
}

/// `movement.glide`, `behavior.circle_around_anchor`, `behavior.swoop_attack`,
/// `behavior.nearest_attackable_target`, `attack`: a phantom dives at a player
/// at once, hits it, and climbs to circle high above it. Now and then it dives
/// again.
#[test]
fn a_phantom_circles_above_a_player_and_dives_at_it() {
    let (mut a, phantom) = hunted(411, DVec3::new(8.5, 89.0, 16.5));
    let (hurt, _) = watch(&mut a, phantom, 200);
    assert_eq!(hurt.len(), 1, "hurt in ticks {hurt:?}");
    // Until before dawn.
    let (again, highest) = watch(&mut a, phantom, 4_500);
    assert!(again.len() <= 8, "hurt in ticks {again:?}");
    assert!(highest >= SURFACE + 16.0, "it climbed to {highest}");
}

/// `behavior.avoid_mob_type`: no phantom reaches a player with a cat beside it.
#[test]
fn a_cat_keeps_phantoms_from_diving() {
    let (mut a, phantom) = hunted(412, DVec3::new(8.5, 90.0, 8.5));
    let cat = a.adult(CAT, DVec3::new(9.5, SURFACE, 8.5));
    a.world().entity_mut(cat).remove::<MobBrain>();
    let (hurt, _) = watch(&mut a, phantom, 1_600);
    assert!(hurt.is_empty(), "hurt in ticks {hurt:?}");
}

/// A phantom without a target circles where it is (`behavior.circle_around_anchor`).
#[test]
fn a_phantom_without_a_target_circles_where_it_is() {
    let mut a = arena_of(413, Difficulty::Normal, GameMode::Creative, 2, |_| None);
    let start = DVec3::new(8.5, 90.0, 8.5);
    let phantom = a.adult(PHANTOM, start);
    let mut flown = 0.0;
    let mut last = start;
    for _ in 0..600 {
        a.ticks(1);
        let feet = a.feet(phantom);
        flown += feet.distance(last);
        last = feet;
        assert!(feet.distance(start) < 32.0, "it left for {feet}");
    }
    assert!(flown > 60.0, "it flew {flown} blocks");
    assert!(a.world().get::<AttackTarget>(phantom).is_none());
}

/// How many phantoms there are, each 20 to 34 blocks above the player and
/// within 10 to the side.
fn phantoms(a: &mut Arena) -> usize {
    let world = a.world();
    let mut mobs = world.query::<(&MobKind, &Position)>();
    let found: Vec<DVec3> = mobs
        .iter(world)
        .filter(|(kind, _)| &*kind.0.identifier == PHANTOM)
        .map(|(_, position)| position.0)
        .collect();
    for feet in &found {
        let way = *feet - DVec3::new(8.5, SURFACE, 8.5);
        assert!((18.0..36.0).contains(&way.y), "{feet}");
        assert!(way.x.abs() < 12.0 && way.z.abs() < 12.0, "{feet}");
    }
    found.len()
}

/// Make an attempt now, for a player awake this many ticks.
fn attempt(a: &mut Arena, awake: u32) {
    let player = a.player;
    let world = a.world();
    world.entity_mut(player).insert(TimeSinceRest(awake));
    world.resource_mut::<InsomniaClock>().next = 0;
    a.ticks(1);
}

/// Phantoms come at night to a player outdoors who has not slept for three
/// days, no more than their spawn rule allows, and to nobody else.
#[test]
fn phantoms_come_to_players_who_do_not_sleep() {
    const TEN_YEARS: u32 = 10 * 365 * 24_000;
    let sleepless = |build: fn(IVec3) -> Option<u32>| {
        let mut a = arena(414, Difficulty::Hard, GameMode::Survival, build);
        a.move_player(DVec3::new(8.5, SURFACE, 8.5));
        a
    };
    let open: fn(IVec3) -> Option<u32> = |_| None;
    let mut a = sleepless(open);
    attempt(&mut a, TEN_YEARS);
    assert!((1..=4).contains(&phantoms(&mut a)));
    for _ in 0..8 {
        attempt(&mut a, TEN_YEARS);
    }
    assert_eq!(phantoms(&mut a), 5);

    let mut rested = sleepless(open);
    attempt(&mut rested, 3 * 24_000 - 2);
    assert_eq!(phantoms(&mut rested), 0, "two ticks short of three days");

    let mut roofed = sleepless(|pos| (pos.y == 70).then(|| block("minecraft:stone")));
    attempt(&mut roofed, TEN_YEARS);
    assert_eq!(phantoms(&mut roofed), 0, "under a roof");

    let mut morning = sleepless(open);
    crate::world::clock::set_time(morning.world(), MORNING);
    attempt(&mut morning, TEN_YEARS);
    assert_eq!(phantoms(&mut morning), 0, "by day");

    let mut ruled = sleepless(open);
    let off = unastar_data::game_rules::GameRuleValue::Bool(false);
    ruled
        .world()
        .resource_mut::<crate::world::rules::GameRules>()
        .set_value("doinsomnia", off);
    attempt(&mut ruled, TEN_YEARS);
    assert_eq!(phantoms(&mut ruled), 0, "with doInsomnia off");
}

/// The time awake counts up and starts anew when the player dies.
#[test]
fn a_death_counts_as_rest() {
    let mut a = floor(415, Difficulty::Normal, GameMode::Survival);
    let player = a.player;
    a.ticks(10);
    let awake = |a: &mut Arena| a.world().get::<TimeSinceRest>(player).unwrap().0;
    let before = awake(&mut a);
    a.ticks(5);
    assert_eq!(awake(&mut a), before + 5);
    a.world().entity_mut(player).insert(Dead);
    a.ticks(1);
    assert_eq!(awake(&mut a), 0);
}

/// `behavior.panic` (`force`): a bee smoked out of its hive by fire darts about
/// for as long as it has the goal; one without it stays where it is.
#[test]
fn a_bee_that_left_a_burning_hive_panics() {
    for panics in [true, false] {
        let (mut a, bee) = idle_bee(430, |_| None);
        a.world()
            .entity_mut(bee)
            .remove::<(RandomHoverGoal, GoHomeGoal)>();
        if panics {
            fire(&mut a, bee, "minecraft:exited_hive_on_fire");
            crate::entity::definition::apply_pending_definitions(a.world());
        }
        let start = a.feet(bee);
        let fled = until(&mut a, 300, |a| {
            (a.feet(bee) - start).with_y(0.0).length() > 3.0
        });
        assert_eq!(fled, panics);
    }
}
