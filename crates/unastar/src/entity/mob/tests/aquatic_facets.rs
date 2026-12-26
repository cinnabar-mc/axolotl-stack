//! What the water mobs share with other mobs, checked on each of them: loot
//! and experience, lava, air, despawning, fleeing, food and babies.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use rand::SeedableRng;
use rand::rngs::StdRng;
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::pool;
use super::environment::set_layers;
use super::facets::{Arena, SURFACE, arena, block, floor};
use crate::ecs::TickCounter;
use crate::entity::components::{AirSupply, GameMode, Health, PhysicsBody, Position};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::control::Body;
use crate::entity::mob::ai::nearby::{MobView, Nearby};
use crate::entity::mob::ai::swim_flock::FlockState;
use crate::entity::mob::components::swim::{
    FlockingConfig, RandomSwimGoal, SquidDiveGoal, SquidIdleGoal, SquidLeaveGroundGoal,
    SquidStrandedGoal, SwimIdleGoal, SwimWanderGoal,
};
use crate::entity::mob::components::{AvoidMobTypeGoal, KnockbackPower, PanicGoal, TemptGoal};
use crate::entity::mob::events::is_family;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::mob::*;
use crate::entity::xp_orb::XpOrb;
use crate::registry::block::LiquidKind;
use crate::world::rules::Difficulty;

const FISH: [&str; 4] = [
    "minecraft:cod",
    "minecraft:salmon",
    "minecraft:tropicalfish",
    "minecraft:pufferfish",
];
const TADPOLE: &str = "minecraft:tadpole";
const SQUIDS: [&str; 2] = ["minecraft:squid", "minecraft:glow_squid"];

fn water_mobs() -> impl Iterator<Item = &'static str> {
    FISH.into_iter().chain(SQUIDS).chain([TADPOLE])
}

/// The player, two blocks west of `mob`, punches it.
fn punch(a: &mut Arena, mob: Entity) {
    let feet = a.feet(mob);
    a.move_player(feet - DVec3::X * 2.0);
    let player = a.player;
    combat::player_attack(a.world(), player, mob, &Default::default());
}

/// A hit from the player that neither harms nor pushes `mob`: a knockback
/// alone carries a swimmer two blocks.
fn nudge(a: &mut Arena, mob: Entity) {
    let hit = combat::Hit {
        damage: 0.0,
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(a.player),
        by_player: true,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    combat::hurt_mob(a.world(), mob, hit);
}

/// Leave a swimmer only the goals a test is about.
fn drift(a: &mut Arena, mob: Entity) {
    a.world()
        .entity_mut(mob)
        .remove::<(RandomSwimGoal, SwimWanderGoal, FlockingConfig)>();
}

/// `loot`, `experience_reward`: over many kills by a player each mob drops
/// its food or ink, a fish now and then a bone, and 1 to 3 experience.
#[test]
fn water_mobs_drop_their_loot_and_experience() {
    for (identifier, item) in [
        ("minecraft:cod", "minecraft:cod"),
        ("minecraft:salmon", "minecraft:salmon"),
        ("minecraft:tropicalfish", "minecraft:tropical_fish"),
        ("minecraft:pufferfish", "minecraft:pufferfish"),
        ("minecraft:squid", "minecraft:ink_sac"),
        ("minecraft:glow_squid", "minecraft:glow_ink_sac"),
    ] {
        let mut a = floor(110, Difficulty::Normal, GameMode::Survival);
        let mut dropped = false;
        for _ in 0..15 {
            let mob = a.adult(identifier, DVec3::new(0.5, SURFACE, 0.5));
            a.world().get_mut::<Health>(mob).unwrap().current = 1.0;
            punch(&mut a, mob);
            assert!(a.world().get::<Dead>(mob).is_some(), "{identifier}");
            for (drop, _) in a.take_drops() {
                let bone = FISH.contains(&identifier) && drop == "minecraft:bone";
                assert!(drop == item || bone, "{identifier} dropped {drop}");
                dropped |= drop == item;
            }
            a.ticks(u64::from(constants::DEATH_TICKS) + 1);
            assert!(a.world().get_entity(mob).is_err(), "{identifier} stayed");
            let world = a.world();
            let orbs: Vec<(Entity, u32)> = world
                .query::<(Entity, &XpOrb)>()
                .iter(world)
                .map(|(orb, xp)| (orb, xp.value))
                .collect();
            let experience: u32 = orbs.iter().map(|(_, value)| value).sum();
            assert!((1..=3).contains(&experience), "{identifier}: {experience}");
            for (orb, _) in orbs {
                world.despawn(orb);
            }
        }
        assert!(dropped, "{identifier} never dropped {item}");
    }
}

/// `hurt_on_condition`: lava kills every water mob.
#[test]
fn lava_kills_water_mobs() {
    for identifier in water_mobs() {
        let mut a = floor(111, Difficulty::Easy, GameMode::Creative);
        a.move_player(DVec3::new(-12.5, SURFACE, -12.5));
        for x in 0..=2 {
            for z in 0..=2 {
                a.set_block(IVec3::new(x, 64, z), "minecraft:lava");
            }
        }
        let mob = a.spawn(
            identifier,
            DVec3::new(1.5, SURFACE, 1.5),
            identifier == TADPOLE,
        );
        let dead = (0..200).any(|_| {
            a.ticks(1);
            let world = a.world();
            world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some()
        });
        assert!(dead, "{identifier} lived in lava");
    }
}

/// `breathable`: on land a water mob holds its breath and is hurt once its
/// `total_supply` is used up; in kelp it breathes, with the water BDS keeps in
/// the block's second layer or without, as older Bedrock-style worlds have it.
#[test]
fn water_mobs_dry_out_on_land_but_not_in_kelp() {
    let kelp = block("minecraft:kelp");
    let layers = [
        None,
        Some(block("minecraft:water")),
        Some(block("minecraft:air")),
    ];
    for (identifier, kept) in water_mobs().flat_map(|id| layers.map(|kept| (id, kept))) {
        let supply = if identifier == TADPOLE { 160 } else { 300 };
        let mut a = floor(120, Difficulty::Easy, GameMode::Creative);
        a.move_player(DVec3::new(-10.5, SURFACE, -10.5));
        for y in 64..=65 {
            if let Some(kept) = kept {
                set_layers(&mut a, IVec3::new(0, y, 0), kelp, kept);
            }
        }
        let feet = DVec3::new(0.5, SURFACE, 0.5);
        let mob = a.spawn(identifier, feet, identifier == TADPOLE);
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        // The tick of its `AddActor` is no breath yet.
        a.ticks(6);
        let air = |a: &mut Arena| a.world().get::<AirSupply>(mob).unwrap().current_ticks;
        let lost = if kept.is_some() { 0 } else { 5 };
        assert_eq!(air(&mut a), supply - lost, "{identifier} {kept:?}");
        a.world().get_mut::<AirSupply>(mob).unwrap().current_ticks = 1;
        a.ticks(1);
        let hurt = a.world().get::<LastHurt>(mob).map(|hurt| hurt.cause);
        let dried_out = kept.is_none().then_some(ActorDamageCause::Suffocation);
        assert_eq!(hurt, dried_out, "{identifier} {kept:?}");
        let left = if kept.is_some() { supply } else { 0 };
        assert_eq!(air(&mut a), left, "{identifier} {kept:?}");
    }
}

/// A beached cod flops about unhurt for the 15 seconds its air lasts.
#[test]
fn a_beached_cod_is_hurt_when_its_air_is_gone() {
    let mut a = floor(121, Difficulty::Easy, GameMode::Creative);
    a.move_player(DVec3::new(-10.5, SURFACE, -10.5));
    let cod = a.adult("minecraft:cod", DVec3::new(0.5, SURFACE, 0.5));
    let hurt = (1..=400).find(|_| {
        a.ticks(1);
        a.world().get::<LastHurt>(cod).is_some()
    });
    assert!(
        hurt.is_some_and(|tick| (300..=302).contains(&tick)),
        "{hurt:?}"
    );
}

/// A kelp forest is water to a cod: it swims through it and keeps its air.
#[test]
fn a_cod_swims_and_breathes_in_kelp() {
    let kelp = block("minecraft:kelp");
    for kept in ["minecraft:water", "minecraft:air"] {
        let mut a = pool(122, GameMode::Creative, false);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        for x in 3..=19 {
            for y in 64..=70 {
                for z in -7..=7 {
                    set_layers(&mut a, IVec3::new(x, y, z), kelp, block(kept));
                }
            }
        }
        let cod = a.adult("minecraft:cod", DVec3::new(11.5, 66.0, 0.5));
        let mut last = a.feet(cod);
        let mut travelled = 0.0;
        for _ in 0..1500 {
            a.ticks(1);
            let feet = a.feet(cod);
            travelled += feet.distance(last);
            last = feet;
            assert!((64.0..=71.0).contains(&feet.y), "{kept}: {feet}");
            if travelled > 6.0 {
                break;
            }
        }
        assert!(travelled > 6.0, "{kept}: it swam {travelled} blocks");
        let air = a.world().get::<AirSupply>(cod).unwrap().current_ticks;
        assert!(air > 290, "{kept}: {air} ticks of air left");
    }
}

/// `despawn`: far from every player they go, unless they are persistent.
#[test]
fn water_mobs_despawn_far_from_players() {
    for identifier in water_mobs() {
        let mut a = floor(112, Difficulty::Easy, GameMode::Creative);
        let feet = DVec3::new(0.5, SURFACE, 0.5);
        let mob = a.spawn(identifier, feet, identifier == TADPOLE);
        let kept = a.spawn(identifier, feet, identifier == TADPOLE);
        a.world().entity_mut(kept).insert(state::Persistent);
        a.ticks(5);
        assert!(a.world().get_entity(mob).is_ok(), "{identifier} near");
        a.move_player(DVec3::new(300.5, SURFACE, 0.5));
        a.ticks(5);
        assert!(a.world().get_entity(mob).is_err(), "{identifier} far");
        assert!(a.world().get_entity(kept).is_ok(), "{identifier} kept");
    }
}

/// `avoid_mob_type`: a fish swims away from a player that comes close, a
/// salmon only from within 3 blocks.
#[test]
fn fish_flee_from_a_player() {
    for identifier in FISH {
        let gap = if identifier == "minecraft:salmon" {
            2.0
        } else {
            4.0
        };
        for flees in [true, false] {
            let mut a = pool(113, GameMode::Creative, false);
            let player = DVec3::new(4.5, 66.0, 0.5);
            a.move_player(player);
            let mob = a.adult(identifier, player + DVec3::X * gap);
            drift(&mut a, mob);
            a.world()
                .entity_mut(mob)
                .remove::<crate::entity::mob::components::Pushable>();
            if !flees {
                a.world().entity_mut(mob).remove::<AvoidMobTypeGoal>();
            }
            let fled = (0..600).any(|_| {
                a.ticks(1);
                a.feet(mob).distance(player) > gap + 3.0
            });
            assert_eq!(fled, flees, "{identifier}");
        }
    }
}

/// `tempt`: a tadpole swims to a player holding a slime ball, and only then.
#[test]
fn a_tadpole_follows_a_slime_ball() {
    for tempted in [true, false] {
        let mut a = pool(114, GameMode::Creative, false);
        let player = DVec3::new(16.5, 66.0, 0.5);
        a.move_player(player);
        if tempted {
            a.hold("minecraft:slime_ball", 1);
        }
        let mob = a.spawn(TADPOLE, DVec3::new(8.5, 66.0, 0.5), true);
        drift(&mut a, mob);
        assert!(a.world().get::<TemptGoal>(mob).is_some());
        let came = (0..400).any(|_| {
            a.ticks(1);
            a.feet(mob).distance(player) < 3.5
        });
        assert_eq!(came, tempted);
    }
}

/// `panic`: a tadpole that is hurt darts off, and without the goal it stays.
#[test]
fn a_hurt_tadpole_swims_away() {
    let start = DVec3::new(11.5, 66.0, 0.5);
    for panics in [true, false] {
        let mut a = pool(115, GameMode::Survival, false);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        let mob = a.spawn(TADPOLE, start, true);
        drift(&mut a, mob);
        if !panics {
            a.world().entity_mut(mob).remove::<PanicGoal>();
        }
        a.ticks(40);
        assert!(a.feet(mob).distance(start) < 0.1, "it moved unhurt");
        let mut farthest: f64 = 0.0;
        // Several flights, so that one to a near point does not decide.
        for _ in 0..5 {
            nudge(&mut a, mob);
            for _ in 0..20 {
                a.ticks(1);
                farthest = farthest.max(a.feet(mob).distance(start));
            }
        }
        if panics {
            assert!(farthest > 1.5, "it only got {farthest} blocks away");
        } else {
            assert!(farthest < 0.1, "it left by {farthest} without the goal");
        }
    }
}

/// `spawn_egg_interaction`, `is_baby`, `scale` and `ageable`: a squid's egg
/// used on a squid makes a baby half its box, which grows up.
#[test]
fn a_squid_egg_on_a_squid_makes_a_baby_that_grows_up() {
    for identifier in SQUIDS {
        let mut a = floor(116, Difficulty::Easy, GameMode::Creative);
        a.move_player(DVec3::new(2.5, SURFACE, 0.5));
        let parent = a.adult(identifier, DVec3::new(0.5, SURFACE, 0.5));
        a.hold(&format!("{identifier}_spawn_egg"), 1);
        a.interact(parent);
        let world = a.world();
        let young: Vec<Entity> = world
            .query_filtered::<Entity, (With<MobKind>, With<Position>)>()
            .iter(world)
            .filter(|&mob| mob != parent)
            .collect();
        assert_eq!(young.len(), 1, "{identifier}");
        let baby = young[0];
        let is_baby = |a: &mut Arena| {
            let flags = a.world().get::<ActorFlags>(baby).unwrap();
            flags.get(actor_flags::BABY).unwrap()
        };
        assert!(is_baby(&mut a), "{identifier}");
        assert_eq!(a.world().get::<PhysicsBody>(baby).unwrap().width, 0.5);
        let world = a.world();
        let now = world.resource::<TickCounter>().current;
        world
            .entity_mut(baby)
            .insert(BabyAge::Growing { grow_tick: now });
        a.ticks(3);
        assert!(!is_baby(&mut a), "{identifier}");
        let width = a.world().get::<PhysicsBody>(baby).unwrap().width;
        assert!((width - 0.8).abs() < 1e-6, "{identifier}: {width}");
    }
}

/// `swim_wander`: with nothing else to do a fish swims on by itself, turning
/// off from the walls (the salmon's authored speed is a crawl); without the
/// goal it stays where it is.
#[test]
fn a_wandering_fish_swims_on_and_stays_in_the_water() {
    for (identifier, wanders) in FISH.into_iter().flat_map(|id| [(id, true), (id, false)]) {
        let mut a = pool(117, GameMode::Creative, false);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        let mob = a.adult(identifier, DVec3::new(11.5, 66.0, 0.5));
        a.world()
            .entity_mut(mob)
            .remove::<(RandomSwimGoal, SwimIdleGoal, FlockingConfig)>();
        if !wanders {
            a.world().entity_mut(mob).remove::<SwimWanderGoal>();
        }
        let mut last = a.feet(mob);
        let mut travelled = 0.0;
        let ticks = if wanders { 1000 } else { 100 };
        for _ in 0..ticks {
            a.ticks(1);
            let feet = a.feet(mob);
            travelled += feet.distance(last);
            last = feet;
            assert!((3.0..=20.0).contains(&feet.x) && (-7.0..=8.0).contains(&feet.z));
            assert!((feet.y - 66.0).abs() < 0.1, "{identifier}: {feet}");
        }
        if !wanders {
            assert!(travelled < 0.01, "{identifier} drifted {travelled}");
            continue;
        }
        let least = if identifier == "minecraft:salmon" {
            0.05
        } else {
            3.0
        };
        assert!(travelled > least, "{identifier}: {travelled}");
    }
}

/// `squid_out_of_water`: a stranded squid falls, lies where it fell and gives
/// up its course: back in the water it does not swim on, as it does without
/// the goal.
#[test]
fn a_stranded_squid_lies_still() {
    let middle = DVec3::new(11.5, 66.0, 0.5);
    for (identifier, strands) in SQUIDS.into_iter().flat_map(|id| [(id, true), (id, false)]) {
        let mut a = pool(118, GameMode::Creative, false);
        let mob = a.adult(identifier, middle);
        // Before its first tick, which reads its goals: what it is left
        // with sets no new course.
        a.world()
            .entity_mut(mob)
            .remove::<(SquidIdleGoal, SquidDiveGoal, SquidLeaveGroundGoal)>();
        if !strands {
            a.world().entity_mut(mob).remove::<SquidStrandedGoal>();
        }
        // Fleeing from a hit gives it a course; then the player is out of
        // the flee range.
        a.move_player(middle - DVec3::X * 2.0);
        nudge(&mut a, mob);
        a.ticks(3);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        a.world().get_mut::<Position>(mob).unwrap().0 = DVec3::new(-6.5, SURFACE + 3.0, -6.5);
        a.ticks(60);
        let feet = a.feet(mob);
        assert!(
            feet.distance(DVec3::new(-6.5, SURFACE, -6.5)) < 1.0e-6,
            "{identifier}: {feet}"
        );
        a.world().get_mut::<Position>(mob).unwrap().0 = middle;
        // Longer than a stroke takes at its slowest.
        a.ticks(100);
        let moved = a.feet(mob).distance(middle);
        if strands {
            assert!(moved < 0.01, "{identifier} swam on by {moved}");
        } else {
            assert!(moved > 0.5, "{identifier} has no course to give up");
        }
    }
}

/// `squid_move_away_from_ground`, `squid_dive`: a squid driven to the ground
/// by a hit from above rises again, turns round under the surface and comes
/// back down. Without the first goal it stays on the ground, without the second
/// at the surface.
#[test]
fn a_squid_rises_off_the_ground_and_dives_under_the_surface() {
    let middle = DVec3::new(11.5, 66.0, 0.5);
    for (identifier, rises, dives) in SQUIDS
        .into_iter()
        .flat_map(|id| [(id, true, true), (id, true, false), (id, false, true)])
    {
        let mut a = pool(119, GameMode::Creative, false);
        let mob = a.adult(identifier, middle);
        // Before its first tick, which reads its goals.
        a.world().entity_mut(mob).remove::<SquidIdleGoal>();
        if !rises {
            a.world().entity_mut(mob).remove::<SquidLeaveGroundGoal>();
        }
        if !dives {
            a.world().entity_mut(mob).remove::<SquidDiveGoal>();
        }
        a.move_player(middle + DVec3::Y * 3.0);
        nudge(&mut a, mob);
        a.ticks(60);
        // Out of the flee range.
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        let (mut surfaced, mut lowest) = (false, f64::MAX);
        for _ in 0..500 {
            a.ticks(1);
            let y = a.feet(mob).y;
            surfaced |= y >= SURFACE + 5.0;
            if surfaced {
                lowest = lowest.min(y);
            }
        }
        let feet = a.feet(mob);
        assert_eq!(surfaced, rises, "{identifier} at {feet}");
        if rises {
            let back = lowest < SURFACE + 2.0;
            assert_eq!(back, dives, "{identifier} came down to {lowest}");
        }
    }
}

/// `type_family`: each water mob belongs to the families its definition
/// gives it; the fish are no `mob`, the family the pufferfish puffs up at.
#[test]
fn water_mobs_belong_to_their_authored_families() {
    let cases: [(&str, &[&str], &str); 7] = [
        ("minecraft:cod", &["aquatic", "cod", "fish"], "mob"),
        ("minecraft:salmon", &["aquatic", "salmon", "fish"], "mob"),
        (
            "minecraft:tropicalfish",
            &["aquatic", "tropicalfish", "fish"],
            "mob",
        ),
        (
            "minecraft:pufferfish",
            &["aquatic", "pufferfish", "fish"],
            "mob",
        ),
        (TADPOLE, &["aquatic", "tadpole", "mob"], "fish"),
        ("minecraft:squid", &["aquatic", "squid", "mob"], "fish"),
        ("minecraft:glow_squid", &["aquatic", "squid", "mob"], "fish"),
    ];
    let mut a = floor(119, Difficulty::Easy, GameMode::Creative);
    for (identifier, families, absent) in cases {
        let feet = DVec3::new(0.5, SURFACE, 0.5);
        let mob = a.spawn(identifier, feet, identifier == TADPOLE);
        let world = a.world();
        for family in families {
            assert!(is_family(world, mob, family), "{identifier} is no {family}");
        }
        assert!(!is_family(world, mob, absent), "{identifier} is a {absent}");
        world.despawn(mob);
    }
}

/// `pushable_by_entity`: two tadpoles in one place push each other apart.
#[test]
fn overlapping_tadpoles_push_each_other_apart() {
    let mut a = floor(120, Difficulty::Easy, GameMode::Creative);
    let pair = [0.4, 0.6].map(|x| {
        let mob = a.spawn(TADPOLE, DVec3::new(x, SURFACE, 0.5), true);
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        mob
    });
    a.ticks(120);
    let gap = (a.feet(pair[1]).x - a.feet(pair[0]).x).abs();
    assert!(gap >= 0.75, "{gap} apart");
}

/// `behavior.look_at_player`: a tadpole turns its head to a player four blocks
/// away, and not without the goal.
#[test]
fn a_tadpole_looks_at_a_player() {
    use crate::entity::components::Rotation;
    use crate::entity::mob::components::LookAtPlayerGoal;
    let feet = DVec3::new(11.5, 66.0, 0.5);
    for looks in [true, false] {
        let mut a = pool(121, GameMode::Creative, false);
        a.move_player(feet + DVec3::X * 4.0);
        let mob = a.spawn(TADPOLE, feet, true);
        drift(&mut a, mob);
        if !looks {
            a.world().entity_mut(mob).remove::<LookAtPlayerGoal>();
        }
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            let yaw = a.world().get::<Rotation>(mob).unwrap().head_yaw;
            // East is yaw -90.
            ((yaw + 90.0 + 540.0).rem_euclid(360.0) - 180.0).abs() < 5.0
        });
        assert_eq!(looked, looks);
    }
}

/// `ageable`: a tadpole is a frog after twenty minutes, a tenth of what is left
/// sooner for a slime ball.
#[test]
fn slime_balls_bring_a_tadpole_on() {
    let mut a = pool(122, GameMode::Creative, false);
    let feet = DVec3::new(11.5, 66.0, 0.5);
    let mob = a.spawn(TADPOLE, feet, true);
    drift(&mut a, mob);
    a.move_player(feet - DVec3::X * 2.0);
    let left = |a: &mut Arena| {
        let world = a.world();
        let now = world.resource::<TickCounter>().current;
        world.get::<BabyAge>(mob).unwrap().remaining(now).unwrap()
    };
    assert_eq!(left(&mut a), 24_000);
    a.hold("minecraft:slime_ball", 1);
    a.interact(mob);
    assert_eq!(left(&mut a), 21_600);
    let world = a.world();
    let now = world.resource::<TickCounter>().current;
    world
        .entity_mut(mob)
        .insert(BabyAge::Growing { grow_tick: now });
    a.ticks(3);
    let world = a.world();
    let kinds: Vec<String> = world
        .query::<&MobKind>()
        .iter(world)
        .map(|kind| kind.0.identifier.to_string())
        .collect();
    assert_eq!(kinds, ["minecraft:frog"]);
}

/// `nameable`: a renamed name tag names a tadpole.
#[test]
fn a_name_tag_names_a_tadpole() {
    let mut a = pool(123, GameMode::Creative, false);
    let feet = DVec3::new(11.5, 66.0, 0.5);
    let mob = a.spawn(TADPOLE, feet, true);
    a.move_player(feet - DVec3::X * 2.0);
    a.hold("minecraft:name_tag", 1);
    let player = a.player;
    let mut inventory = a
        .world()
        .get_mut::<crate::entity::components::MainInventory>(player)
        .unwrap();
    let tag = inventory.0.item(0).unwrap().clone();
    let tag = crate::item::enchant::with_custom_name(&tag, Some("Tad"));
    inventory.0.set_item(0, tag).unwrap();
    a.interact(mob);
    let name = crate::command::context::name_tag(a.world(), mob);
    assert_eq!(name.as_deref(), Some("Tad"));
}

/// A swimmer of `identifier` with its feet at `feet`, as its school sees it.
fn swimmer(feet: DVec3) -> Body {
    Body {
        feet,
        width: 0.5,
        height: 0.5,
        step_height: 0.0,
        on_ground: false,
        liquid: Some(LiquidKind::Water),
        movement: 0.1,
        underwater: 0.1,
        lava: 0.02,
        lava_walker: false,
        climb_speed: None,
        jump_scale: 1.0,
    }
}

/// `flocking` of every kind that has it, with its own numbers: a school pulls a
/// swimmer that is too far from it; three are too few for one; and how high over
/// the ground it swims bends its way.
#[test]
fn every_flocking_swimmer_keeps_to_its_school() {
    let water = block("minecraft:water");
    for (seed, identifier) in FISH.into_iter().chain(["minecraft:dolphin"]).enumerate() {
        // 16 deep over the floor at 64.
        let mut a = arena(
            810 + seed as u64,
            Difficulty::Normal,
            GameMode::Creative,
            move |pos| {
                let pool = pos.x.abs() <= 14 && pos.z.abs() <= 14;
                (pool && (64..80).contains(&pos.y)).then_some(water)
            },
        );
        let own = DVec3::new(0.5, 70.0, 0.5);
        let fish: Vec<Entity> = (0..4)
            .map(|k| a.adult(identifier, own + DVec3::X * f64::from(k) * 0.4))
            .collect();
        // Tropical fish of one look keep together.
        let look = a.world().get::<EntityMetadata>(fish[0]).unwrap().clone();
        for other in &fish[1..] {
            a.world().entity_mut(*other).insert(look.clone());
        }
        let config = *a.world().get::<FlockingConfig>(fish[0]).unwrap();
        let world = a.world();
        let views = |count: usize| {
            fish[..count]
                .iter()
                .map(|mob| MobView::of(world, *mob, 0).unwrap())
                .collect::<Vec<_>>()
        };
        let saw = |count: usize, feet: DVec3| {
            let mut nearby = Nearby::default();
            nearby.rebuild(std::iter::empty(), views(count).into_iter());
            let mut state = FlockState::default();
            state.look(world, &nearby, fish[0], &config, &swimmer(feet));
            state.seen()
        };
        assert!(saw(4, own).0.is_some(), "{identifier}: four are a school");
        assert_eq!(saw(3, own), (None, None), "{identifier}: three are none");
        // Six blocks of water under it.
        let height = saw(4, own).1.unwrap();
        assert!(
            height >= config.heights.1.min(6.0),
            "{identifier}: {height}"
        );

        let nearby = Nearby::default();
        let mut rng = StdRng::seed_from_u64(1);
        let mut way = |school: DVec3, height: f64, goal: DVec3| {
            FlockState::with_school(school, Some(height)).course(
                world,
                &nearby,
                fish[0],
                &config,
                &swimmer(own),
                goal,
                0,
                &mut rng,
            )
        };
        let (least, most) = config.heights;
        let level = (least + most) / 2.0;
        let far = own + DVec3::Z * (config.cohesion_threshold + 1.0);
        assert!(way(far, level, DVec3::X).z > 0.3, "{identifier}: no pull");
        let near = own + DVec3::Z * (config.inner_cohesion_threshold * 0.5);
        assert!(
            way(near, level, DVec3::X).z.abs() < 1.0e-9,
            "{identifier}: pulled though near"
        );
        assert!(way(near, level, DVec3::Y).y > 0.9, "{identifier}");
        assert!(way(near, most + 1.0, DVec3::Y).y <= 0.0, "{identifier}");
        assert!(way(near, level, DVec3::NEG_Y).y < -0.9, "{identifier}");
        assert!(
            way(near, least - 1.0, DVec3::NEG_Y).y >= 0.0,
            "{identifier}"
        );
    }
}

/// `swim_idle`: a fish with nowhere to go stays where it is, for the idle time.
#[test]
fn fish_idle_when_they_have_nowhere_to_go() {
    for (seed, identifier) in [
        "minecraft:cod",
        "minecraft:salmon",
        "minecraft:tropicalfish",
    ]
    .into_iter()
    .enumerate()
    {
        let mut a = pool(820 + seed as u64, GameMode::Creative, false);
        a.move_player(DVec3::new(-4.5, SURFACE, 12.5));
        let fish = a.adult(identifier, DVec3::new(11.5, 66.0, 0.5));
        let mut entity = a.world().entity_mut(fish);
        entity.remove::<(RandomSwimGoal, SwimWanderGoal)>();
        let mut goal = entity.get_mut::<SwimIdleGoal>().unwrap();
        goal.success_rate = 1.0;
        assert!(goal.idle_ticks > 0, "{identifier}");
        a.ticks(2);
        let brain = a.world().get::<ai::MobBrain>(fish).unwrap();
        assert!(brain.idles_in_water(), "{identifier}");
        // The push of its spawn, if any, is gone.
        a.ticks(40);
        let before = a.feet(fish);
        a.ticks(20);
        assert!(a.feet(fish).distance(before) < 0.05, "{identifier} swims");
    }
}
